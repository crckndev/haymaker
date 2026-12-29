//! Draws an edit at a point in time. The preview and the export both use this, so they look the
//! same.

use crate::model::*;
use crate::source::Sources;
use crate::text::{Drawing, Pen};
use gpu::{Error, Gpu, Result};
use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use windows::Win32::Graphics::Direct3D::D3D_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::*;

const MISSING: Error = Error::Unsupported("drawing edits");

type View = ID3D11ShaderResourceView;

macro_rules! shader {
    ($name:literal) => {
        include_bytes!(concat!(env!("OUT_DIR"), "/", $name, ".cso"))
    };
}

/// Matches the constant buffer of the shaders.
#[repr(C)]
#[derive(Clone, Copy)]
struct Constants {
    place: [[f32; 4]; 4],
    crop: [f32; 4],
    a: [f32; 4],
    b: [f32; 4],
    color: [f32; 4],
    look0: [f32; 4],
    look1: [f32; 4],
    look2: [f32; 4],
    more: [f32; 4],
}

/// A picture to draw into and to read from.
struct Layer {
    view: View,
    target: ID3D11RenderTargetView,
    size: (u32, u32),
}

/// Where an item is and how it looks at one moment, animations included.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Pose {
    x: f32,
    y: f32,
    scale: f32,
    stretch: f32,
    rotation: f32,
    opacity: f32,
    blur: f32,
    /// How much of a text has appeared, from 0 to 1, by letters or by words.
    letters: f32,
    words: f32,
}

pub struct Renderer {
    gpu: Gpu,
    size: (u32, u32),
    vs_quad: ID3D11VertexShader,
    vs_full: ID3D11VertexShader,
    layer: ID3D11PixelShader,
    effect: ID3D11PixelShader,
    half: ID3D11PixelShader,
    area: ID3D11PixelShader,
    transition: ID3D11PixelShader,
    blend: ID3D11PixelShader,
    last: ID3D11PixelShader,
    copy: ID3D11PixelShader,
    over: ID3D11BlendState,
    sampler: ID3D11SamplerState,
    raster: ID3D11RasterizerState,
    constants: ID3D11Buffer,
    canvas: Layer,
    /// Layers of the canvas size that are free right now.
    spare: Vec<Layer>,
    smaller: Vec<Layer>,
    sources: Sources,
    pen: Pen,
    drawings: HashMap<u64, (u64, f32, Drawing)>,
    placed: Vec<(u64, [[f32; 2]; 4])>,
}

impl Renderer {
    pub fn new(gpu: &Gpu, size: (u32, u32)) -> Result<Self> {
        let size = (size.0.max(2), size.1.max(2));
        let d = &gpu.device;
        let vertex = |code: &[u8]| -> Result<ID3D11VertexShader> {
            let mut made = None;
            unsafe { d.CreateVertexShader(code, None, Some(&mut made))? };
            made.ok_or(MISSING)
        };
        let pixel = |code: &[u8]| -> Result<ID3D11PixelShader> {
            let mut made = None;
            unsafe { d.CreatePixelShader(code, None, Some(&mut made))? };
            made.ok_or(MISSING)
        };
        let (mut over, mut sampler, mut raster, mut constants) = (None, None, None, None);
        let mut blend = D3D11_BLEND_DESC::default();
        // Colors are already multiplied with their opacity.
        blend.RenderTarget[0] = D3D11_RENDER_TARGET_BLEND_DESC {
            BlendEnable: true.into(),
            SrcBlend: D3D11_BLEND_ONE,
            DestBlend: D3D11_BLEND_INV_SRC_ALPHA,
            BlendOp: D3D11_BLEND_OP_ADD,
            SrcBlendAlpha: D3D11_BLEND_ONE,
            DestBlendAlpha: D3D11_BLEND_INV_SRC_ALPHA,
            BlendOpAlpha: D3D11_BLEND_OP_ADD,
            RenderTargetWriteMask: D3D11_COLOR_WRITE_ENABLE_ALL.0 as u8,
        };
        let edge = D3D11_TEXTURE_ADDRESS_CLAMP;
        let sampling = D3D11_SAMPLER_DESC {
            Filter: D3D11_FILTER_ANISOTROPIC,
            AddressU: edge,
            AddressV: edge,
            AddressW: edge,
            MaxAnisotropy: 8,
            MaxLOD: D3D11_FLOAT32_MAX,
            ..Default::default()
        };
        let flat = D3D11_RASTERIZER_DESC {
            FillMode: D3D11_FILL_SOLID,
            CullMode: D3D11_CULL_NONE,
            DepthClipEnable: true.into(),
            ..Default::default()
        };
        let buffer = D3D11_BUFFER_DESC {
            ByteWidth: size_of::<Constants>() as u32,
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
            ..Default::default()
        };
        unsafe {
            d.CreateBlendState(&blend, Some(&mut over))?;
            d.CreateSamplerState(&sampling, Some(&mut sampler))?;
            d.CreateRasterizerState(&flat, Some(&mut raster))?;
            d.CreateBuffer(&buffer, None, Some(&mut constants))?;
        }
        let smaller = (1..=4)
            .map(|n| new_layer(gpu, ((size.0 >> n).max(1), (size.1 >> n).max(1))))
            .collect::<Result<_>>()?;
        Ok(Self {
            gpu: gpu.clone(),
            size,
            vs_quad: vertex(shader!("vs_quad"))?,
            vs_full: vertex(shader!("vs_full"))?,
            layer: pixel(shader!("ps_layer"))?,
            effect: pixel(shader!("ps_effect"))?,
            half: pixel(shader!("ps_half"))?,
            area: pixel(shader!("ps_area"))?,
            transition: pixel(shader!("ps_transition"))?,
            blend: pixel(shader!("ps_blend"))?,
            last: pixel(shader!("ps_final"))?,
            copy: pixel(shader!("ps_copy"))?,
            over: over.ok_or(MISSING)?,
            sampler: sampler.ok_or(MISSING)?,
            raster: raster.ok_or(MISSING)?,
            constants: constants.ok_or(MISSING)?,
            canvas: new_layer(gpu, size)?,
            spare: Vec::new(),
            smaller,
            sources: Sources::new(gpu),
            pen: Pen::new(gpu)?,
            drawings: HashMap::new(),
            placed: Vec::new(),
        })
    }

    pub fn size(&self) -> (u32, u32) {
        self.size
    }

    /// Corner points of every visible item in the last picture, topmost first, from 0 to 1.
    pub fn placed(&self) -> Vec<(u64, [[f32; 2]; 4])> {
        self.placed.iter().rev().copied().collect()
    }

    fn constants(&self) -> Constants {
        let (w, h) = (self.size.0 as f32, self.size.1 as f32);
        Constants {
            place: [[0.; 4]; 4],
            crop: [0., 0., 1., 1.],
            a: [0.; 4],
            b: [0., 0., 1. / w, 1. / h],
            color: [0.; 4],
            look0: [0.; 4],
            look1: [0.; 4],
            look2: [0.; 4],
            more: [1., 0., w / h, 0.],
        }
    }

    /// Runs one shader over the target, or over a placed quad when `quad` is set.
    fn pass(
        &self,
        shader: &ID3D11PixelShader,
        quad: bool,
        inputs: [Option<View>; 2],
        target: &ID3D11RenderTargetView,
        size: (u32, u32),
        over: bool,
        constants: &Constants,
    ) {
        let _turn = self.gpu.turn();
        let c = &self.gpu.context;
        let port = D3D11_VIEWPORT {
            Width: size.0 as f32,
            Height: size.1 as f32,
            MaxDepth: 1.,
            ..Default::default()
        };
        unsafe {
            c.UpdateSubresource(
                &self.constants,
                0,
                None,
                (&raw const *constants).cast(),
                0,
                0,
            );
            c.OMSetRenderTargets(Some(&[Some(target.clone())]), None);
            c.OMSetBlendState(over.then_some(&self.over), None, u32::MAX);
            c.OMSetDepthStencilState(None, 0);
            c.RSSetViewports(Some(&[port]));
            c.RSSetState(&self.raster);
            c.IASetInputLayout(None);
            c.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP);
            c.VSSetShader(if quad { &self.vs_quad } else { &self.vs_full }, None);
            c.GSSetShader(None, None);
            c.PSSetShader(shader, None);
            let buffer = [Some(self.constants.clone())];
            c.VSSetConstantBuffers(0, Some(&buffer));
            c.PSSetConstantBuffers(0, Some(&buffer));
            c.PSSetSamplers(0, Some(&[Some(self.sampler.clone())]));
            c.PSSetShaderResources(0, Some(&inputs));
            c.Draw(if quad { 4 } else { 3 }, 0);
            c.PSSetShaderResources(0, Some(&[None, None]));
            c.OMSetRenderTargets(None, None);
        }
    }

    fn take_layer(&mut self) -> Result<Layer> {
        let layer = match self.spare.pop() {
            Some(layer) => layer,
            None => new_layer(&self.gpu, self.size)?,
        };
        unsafe {
            self.gpu
                .context
                .ClearRenderTargetView(&layer.target, &[0.; 4])
        };
        Ok(layer)
    }

    /// Draws the edit at a time into a BGRA texture of this size.
    pub fn draw(
        &mut self,
        project: &Project,
        time: Time,
        target: &ID3D11RenderTargetView,
        size: (u32, u32),
    ) -> Result<()> {
        self.placed.clear();
        unsafe {
            self.gpu
                .context
                .ClearRenderTargetView(&self.canvas.target, &[0.; 4])
        };
        if let Background::Blur(strength) = project.background {
            self.soft_background(project, time, strength)?;
        }
        for track in project.tracks.iter().rev().filter(|track| !track.hidden) {
            let meeting = track.items.iter().enumerate().find_map(|(index, item)| {
                let transition = item.transition?;
                let before = index.checked_sub(1).map(|n| &track.items[n])?;
                let from = item.start - transition.length / 2;
                let inside = (from..from + transition.length).contains(&time);
                let together = before.end() == item.start && item.is_visual() && before.is_visual();
                (inside && together).then_some((before, item, transition, from))
            });
            if let Some((leaving, coming, transition, from)) = meeting {
                let part = (time - from) as f32 / transition.length.max(1) as f32;
                self.meet(project, leaving, coming, transition.kind, part, time)?;
            } else if let Some(item) = track.items.iter().find(|item| item.contains(time)) {
                self.item(project, item, time)?;
            }
        }
        for item in project.tracks.iter().flat_map(|t| &t.items) {
            // Whatever starts within the next second is opened now.
            if (time..time + SECOND).contains(&item.start)
                && let Content::Video(video) = &item.content
            {
                self.sources
                    .prepare(item.id, &video.file, video.file_time(0));
            }
        }
        let mut c = self.constants();
        if let Background::Color(color) = project.background {
            c.color = color.to_floats();
        }
        self.pass(
            &self.last,
            false,
            [Some(self.canvas.view.clone()), None],
            target,
            size,
            false,
            &c,
        );
        Ok(())
    }

    fn soft_background(&mut self, project: &Project, time: Time, strength: f32) -> Result<()> {
        let mut tracks = project.tracks.iter().rev().filter(|track| !track.hidden);
        let lowest = tracks.find_map(|track| {
            track.items.iter().find(|item| {
                item.contains(time) && matches!(item.content, Content::Video(_) | Content::Image(_))
            })
        });
        let Some(item) = lowest else {
            return Ok(());
        };
        let mut wide = item.clone();
        wide.place = Place {
            fit: Fit::Cover,
            crop: item.place.crop,
            ..Place::default()
        };
        let layer = self.take_layer()?;
        let pose = Pose {
            scale: 1.12,
            ..rest()
        };
        self.paint(project, &wide, time, pose, &layer.target)?;
        self.soften(&layer.view);
        let count = ((strength.clamp(0., 1.) * 3.).round() as usize).min(3);
        let mut c = self.constants();
        c.more[0] = 0.62;
        let view = self.smaller[count].view.clone();
        self.pass(
            &self.copy,
            false,
            [Some(view), None],
            &self.canvas.target,
            self.size,
            false,
            &c,
        );
        self.spare.push(layer);
        Ok(())
    }

    /// Fills the chain of ever smaller, softer pictures.
    fn soften(&self, view: &View) {
        let mut from = (view.clone(), self.size);
        for small in &self.smaller {
            let mut c = self.constants();
            c.b = [0., 0., 1. / from.1.0 as f32, 1. / from.1.1 as f32];
            self.pass(
                &self.half,
                false,
                [Some(from.0), None],
                &small.target,
                small.size,
                false,
                &c,
            );
            from = (small.view.clone(), small.size);
        }
    }

    fn meet(
        &mut self,
        project: &Project,
        leaving: &Item,
        coming: &Item,
        kind: TransitionKind,
        part: f32,
        time: Time,
    ) -> Result<()> {
        let (first, second) = (self.take_layer()?, self.take_layer()?);
        self.item_into(project, leaving, time, &first)?;
        self.item_into(project, coming, time, &second)?;
        let mut c = self.constants();
        let number = TransitionKind::ALL
            .iter()
            .position(|&k| k == kind)
            .unwrap_or(0)
            + 1;
        c.a = [
            number as f32,
            part.clamp(0., 1.),
            time as f32 / SECOND as f32,
            1.,
        ];
        let inputs = [Some(first.view.clone()), Some(second.view.clone())];
        self.pass(
            &self.transition,
            false,
            inputs,
            &self.canvas.target,
            self.size,
            true,
            &c,
        );
        self.spare.extend([first, second]);
        Ok(())
    }

    fn item(&mut self, project: &Project, item: &Item, time: Time) -> Result<()> {
        let now = time - item.start;
        match &item.content {
            Content::Sound(_) => return Ok(()),
            Content::Effect(effect) => return self.change_canvas(effect, item, now),
            Content::Area(area) => return self.change_area(project, *area, item, time),
            _ => {}
        }
        let simple = item.blend == Blend::Normal && !item.effects.iter().any(is_pass);
        let pose = self.pose(item, now);
        if simple && pose.blur == 0. {
            let target = self.canvas.target.clone();
            return self.paint(project, item, time, pose, &target);
        }
        let layer = self.take_layer()?;
        self.item_into(project, item, time, &layer)?;
        if item.blend == Blend::Normal {
            let c = self.constants();
            let view = layer.view.clone();
            self.pass(
                &self.copy,
                false,
                [Some(view), None],
                &self.canvas.target,
                self.size,
                true,
                &c,
            );
        } else {
            let result = self.take_layer()?;
            let mut c = self.constants();
            c.a[0] = Blend::ALL
                .iter()
                .position(|&b| b == item.blend)
                .unwrap_or(0) as f32;
            let inputs = [Some(layer.view.clone()), Some(self.canvas.view.clone())];
            self.pass(
                &self.blend,
                false,
                inputs,
                &result.target,
                self.size,
                false,
                &c,
            );
            self.spare.push(std::mem::replace(&mut self.canvas, result));
        }
        self.spare.push(layer);
        Ok(())
    }

    /// Draws an item with its effects into an empty layer.
    fn item_into(
        &mut self,
        project: &Project,
        item: &Item,
        time: Time,
        layer: &Layer,
    ) -> Result<()> {
        let now = time - item.start;
        let pose = self.pose(item, now);
        let effects: Vec<&Effect> = item.effects.iter().filter(|e| is_pass(e)).collect();
        if effects.is_empty() && pose.blur == 0. {
            return self.paint(project, item, time, pose, &layer.target);
        }
        // Effects see the item as it is without being moved, and the result is moved.
        let mut from = self.take_layer()?;
        self.paint(project, item, time, rest(), &from.target)?;
        for effect in effects {
            from = self.run_effect(effect, from, now, item.length)?;
        }
        if pose.blur > 0. {
            let mut blur = Effect::new(EffectKind::Blur);
            blur.amount = Value::fixed(pose.blur);
            from = self.run_effect(&blur, from, now, item.length)?;
        }
        let mut c = self.constants();
        c.place = self.matrix((self.size.0 as f32, self.size.1 as f32), &pose, item);
        c.more[0] = pose.opacity;
        c.a[0] = 0.;
        self.pass(
            &self.layer,
            true,
            [Some(from.view.clone()), None],
            &layer.target,
            self.size,
            true,
            &c,
        );
        self.spare.push(from);
        Ok(())
    }

    /// Runs an effect over a layer and returns the result.
    fn run_effect(
        &mut self,
        effect: &Effect,
        from: Layer,
        now: Time,
        length: Time,
    ) -> Result<Layer> {
        let to = self.take_layer()?;
        let mut c = self.constants();
        effect_constants(effect, now, length, &mut c);
        let mut second = None;
        if effect.kind == EffectKind::Glow {
            self.soften(&from.view);
            second = Some(self.smaller[3].view.clone());
        }
        let inputs = [Some(from.view.clone()), second];
        self.pass(
            &self.effect,
            false,
            inputs,
            &to.target,
            self.size,
            false,
            &c,
        );
        self.spare.push(from);
        Ok(to)
    }

    fn change_canvas(&mut self, effect: &Effect, item: &Item, now: Time) -> Result<()> {
        if !effect.on || effect.kind == EffectKind::ChromaKey {
            return Ok(());
        }
        let empty = self.take_layer()?;
        let canvas = std::mem::replace(&mut self.canvas, empty);
        let result = self.run_effect(effect, canvas, now, item.length)?;
        self.spare.push(std::mem::replace(&mut self.canvas, result));
        Ok(())
    }

    fn change_area(
        &mut self,
        project: &Project,
        area: Area,
        item: &Item,
        time: Time,
    ) -> Result<()> {
        let pose = self.pose(item, time - item.start);
        let height = pose.scale / 3.;
        let ratio = project.width as f32 / project.height.max(1) as f32;
        let width = height * area.aspect * pose.stretch / ratio;
        let result = self.take_layer()?;
        let mut c = self.constants();
        c.a = [area.kind as u8 as f32, area.amount, 0., 0.];
        c.color = [0.5 + pose.x, 0.5 + pose.y, width / 2., height / 2.];
        c.look0[0] = pose.rotation.to_radians();
        c.more = [pose.opacity, f32::from(u8::from(area.round)), 0., 0.];
        self.pass(
            &self.area,
            false,
            [Some(self.canvas.view.clone()), None],
            &result.target,
            self.size,
            false,
            &c,
        );
        self.spare.push(std::mem::replace(&mut self.canvas, result));
        let size = (
            width * self.size.0 as f32 / pose.scale / pose.stretch,
            height * self.size.1 as f32 / pose.scale,
        );
        self.remember(item, size, &pose);
        Ok(())
    }

    /// Draws an item's own content at a pose.
    fn paint(
        &mut self,
        project: &Project,
        item: &Item,
        time: Time,
        pose: Pose,
        target: &ID3D11RenderTargetView,
    ) -> Result<()> {
        let now = time - item.start;
        let (width, height) = (self.size.0 as f32, self.size.1 as f32);
        let mut c = self.constants();
        let crop = item.place.crop;
        let fit = |size: (u32, u32)| {
            let shown = (
                size.0 as f32 * (1. - crop.left - crop.right).max(0.01),
                size.1 as f32 * (1. - crop.top - crop.bottom).max(0.01),
            );
            let (x, y) = (width / shown.0, height / shown.1);
            let grow = if item.place.fit == Fit::Cover {
                x.max(y)
            } else {
                x.min(y)
            };
            (shown.0 * grow, shown.1 * grow)
        };
        c.crop = [crop.left, crop.top, 1. - crop.right, 1. - crop.bottom];
        let mut edge = 0.;
        let (inputs, size) = match &item.content {
            Content::Video(video) => {
                let at = video.file_time(now);
                let film =
                    self.sources
                        .film(item.id, &video.file, at, video.reverse && !video.freeze)?;
                c.more[3] = 1.;
                for (index, side) in c.crop.iter_mut().enumerate() {
                    *side *= if index % 2 == 0 {
                        film.used.0
                    } else {
                        film.used.1
                    };
                }
                (
                    [Some(film.luma.clone()), Some(film.chroma.clone())],
                    fit(video.size),
                )
            }
            Content::Image(picture) => {
                let Some(still) = self.sources.still(&picture.file) else {
                    return Ok(());
                };
                ([Some(still.view.clone()), None], fit(still.size))
            }
            Content::Text(_) | Content::Shape(_) => {
                let (view, size, around) = self.drawing(item, now, &pose)?;
                edge = around;
                c.crop = [0., 0., 1., 1.];
                ([Some(view), None], size)
            }
            _ => return Ok(()),
        };
        let look = &item.look;
        c.look0 = [look.exposure, look.contrast, look.highlights, look.shadows];
        c.look1 = [look.saturation, look.vibrance, look.temperature, look.tint];
        let filter = look
            .filter
            .and_then(|f| Filter::ALL.iter().position(|&g| g == f));
        c.look2 = [
            look.fade,
            look.sharpness,
            filter.map_or(0., |f| (f + 1) as f32),
            look.filter_amount,
        ];
        let key = item
            .effects
            .iter()
            .find(|e| e.on && e.kind == EffectKind::ChromaKey);
        if let Some(key) = key {
            c.a = [28., key.amount.at(now), 0., 0.];
            c.color = key.color.to_floats();
        }
        c.place = self.matrix(size, &pose, item);
        c.more[0] = pose.opacity;
        c.more[1] = item.place.corner;
        c.more[2] = size.0 / size.1.max(1.);
        self.pass(&self.layer, true, inputs, target, self.size, true, &c);
        if project.item(item.id).is_some() {
            let pose = self.pose(item, now);
            self.remember(item, (size.0 - edge * 2., size.1 - edge * 2.), &pose);
        }
        Ok(())
    }

    /// The picture of a text or shape, made again only when something about it changed.
    fn drawing(
        &mut self,
        item: &Item,
        now: Time,
        pose: &Pose,
    ) -> Result<(View, (f32, f32), f32)> {
        // Drawn a little too large instead of again for every step of a growing title.
        let step = (pose.scale.abs().max(0.05).log2() * 2.).ceil();
        let scale = 2f32.powf(step / 2.).clamp(0.05, 8.);
        let mut hasher = DefaultHasher::new();
        serde_json::to_string(&item.content)
            .unwrap_or_default()
            .hash(&mut hasher);
        let mut visible = None;
        if let Content::Text(text) = &item.content {
            let letters = text.text.chars().count();
            if pose.letters < 1. {
                visible = Some((letters as f32 * pose.letters).round() as usize);
            }
            if pose.words < 1. {
                let words = text.text.split_whitespace().count();
                let count = (words as f32 * pose.words).ceil() as usize;
                let ends = text
                    .text
                    .split_inclusive(char::is_whitespace)
                    .filter(|w| !w.trim().is_empty());
                visible = Some(ends.take(count).map(|w| w.chars().count()).sum());
            }
            text.words
                .iter()
                .rposition(|word| word.from <= now)
                .hash(&mut hasher);
        }
        (visible, scale.to_bits(), self.size).hash(&mut hasher);
        let key = hasher.finish();
        let canvas = (self.size.0 as f32, self.size.1 as f32);
        if self.drawings.get(&item.id).is_none_or(|kept| kept.0 != key) {
            let drawing = match &item.content {
                Content::Text(text) => self.pen.text(text, canvas, scale, now, visible)?,
                Content::Shape(shape) => self.pen.shape(shape, canvas.1 / 4. * scale)?,
                _ => return Err(MISSING),
            };
            if self.drawings.len() > 60 {
                self.drawings.clear();
            }
            self.drawings.insert(item.id, (key, scale, drawing));
        }
        let (_, scale, drawing) = self.drawings.get(&item.id).ok_or(MISSING)?;
        Ok((
            drawing.view.clone(),
            (drawing.size.0 / scale, drawing.size.1 / scale),
            drawing.edge / scale,
        ))
    }

    /// Takes the unit square to where a content of this size belongs.
    fn matrix(&self, size: (f32, f32), pose: &Pose, item: &Item) -> [[f32; 4]; 4] {
        let (width, height) = (self.size.0 as f32, self.size.1 as f32);
        let corner = |x: f32, y: f32| {
            let [px, py] = turned(size, pose, item, x, y);
            (
                px / width * 2. + pose.x * 2.,
                -(py / height * 2. + pose.y * 2.),
            )
        };
        let (zero, right, down) = (corner(0., 0.), corner(1., 0.), corner(0., 1.));
        // Written in columns, the way shaders read matrices.
        [
            [right.0 - zero.0, right.1 - zero.1, 0., 0.],
            [down.0 - zero.0, down.1 - zero.1, 0., 0.],
            [0., 0., 1., 0.],
            [zero.0, zero.1, 0., 1.],
        ]
    }

    fn remember(&mut self, item: &Item, size: (f32, f32), pose: &Pose) {
        let (width, height) = (self.size.0 as f32, self.size.1 as f32);
        let corner = |x: f32, y: f32| {
            let [px, py] = turned(size, pose, item, x, y);
            [px / width + 0.5 + pose.x, py / height + 0.5 + pose.y]
        };
        let corners = [
            corner(0., 0.),
            corner(1., 0.),
            corner(1., 1.),
            corner(0., 1.),
        ];
        self.placed.retain(|placed| placed.0 != item.id);
        self.placed.push((item.id, corners));
    }

    fn pose(&self, item: &Item, now: Time) -> Pose {
        pose(item, now)
    }
}

/// A corner of an item in pixels from its middle.
fn turned(size: (f32, f32), pose: &Pose, item: &Item, x: f32, y: f32) -> [f32; 2] {
    let place = &item.place;
    let flip = |on: bool| if on { -1. } else { 1. };
    let px = (x - 0.5) * size.0 * pose.scale * pose.stretch * flip(place.flip_x);
    let py = (y - 0.5) * size.1 * pose.scale * flip(place.flip_y);
    let (sin, cos) = pose.rotation.to_radians().sin_cos();
    [px * cos - py * sin, px * sin + py * cos]
}

fn rest() -> Pose {
    Pose {
        x: 0.,
        y: 0.,
        scale: 1.,
        stretch: 1.,
        rotation: 0.,
        opacity: 1.,
        blur: 0.,
        letters: 1.,
        words: 1.,
    }
}

/// Effects that run over a finished picture. The chroma key works on the source instead.
fn is_pass(effect: &Effect) -> bool {
    effect.on && effect.kind != EffectKind::ChromaKey
}

fn pose(item: &Item, now: Time) -> Pose {
    let place = &item.place;
    let mut pose = Pose {
        x: place.x.at(now),
        y: place.y.at(now),
        scale: place.scale.at(now),
        stretch: place.stretch,
        rotation: place.rotation.at(now),
        opacity: place.opacity.at(now).clamp(0., 1.),
        ..rest()
    };
    let text = matches!(item.content, Content::Text(_));
    if let Some(motion) = item.enter.filter(|m| now < m.length) {
        let part = now.max(0) as f32 / motion.length.max(1) as f32;
        appear(&mut pose, motion.kind, part, 1., text);
    }
    if let Some(motion) = item.leave.filter(|m| now > item.length - m.length) {
        let part = (item.length - now).max(0) as f32 / motion.length.max(1) as f32;
        appear(&mut pose, motion.kind, part, -1., text);
    }
    if let Some(motion) = item.always {
        let turn = now as f32 / motion.length.max(1) as f32;
        let wave = (turn * std::f32::consts::TAU).sin();
        match motion.kind {
            MotionKind::Beat => pose.scale *= 1. + 0.14 * (-(turn.fract() * 7.)).exp(),
            MotionKind::Float => pose.y += wave * 0.012,
            MotionKind::Wiggle => pose.rotation += wave * 4.,
            MotionKind::Swing => {
                pose.rotation += wave * 9.;
                pose.x += wave * 0.012;
            }
            MotionKind::Blink => pose.opacity *= if turn.fract() < 0.5 { 1. } else { 0.12 },
            MotionKind::Turn => pose.rotation += turn * 360.,
            _ => {}
        }
    }
    pose
}

/// Changes a pose for the way in (`part` runs from 0 to 1) or out (from 1 to 0).
fn appear(pose: &mut Pose, kind: MotionKind, part: f32, way: f32, text: bool) {
    let soft = Ease::Out.apply(part);
    let over = Ease::Over.apply(part);
    let quick = (part * 3.).min(1.);
    match kind {
        MotionKind::Pop => {
            pose.scale *= over.max(0.);
            pose.opacity *= quick;
        }
        MotionKind::Zoom => {
            pose.scale *= 1. + (1. - soft) * 1.2;
            pose.opacity *= soft;
            pose.blur = (1. - soft) * 0.5;
        }
        MotionKind::Drop => {
            pose.y -= (1. - over) * 0.35;
            pose.opacity *= quick;
        }
        MotionKind::SlideLeft => pose.x += (1. - soft) * way,
        MotionKind::SlideRight => pose.x -= (1. - soft) * way,
        MotionKind::SlideUp => pose.y += (1. - soft) * way,
        MotionKind::SlideDown => pose.y -= (1. - soft) * way,
        MotionKind::Spin => {
            pose.rotation -= (1. - soft) * 220. * way;
            pose.scale *= soft.max(0.01);
            pose.opacity *= quick;
        }
        MotionKind::Blur => {
            pose.blur = 1. - soft;
            pose.opacity *= soft;
        }
        MotionKind::Stretch => {
            pose.stretch *= 1. + (1. - soft) * 1.6;
            pose.opacity *= soft;
        }
        MotionKind::Type if text => pose.letters = part,
        MotionKind::Words if text => pose.words = part,
        _ => pose.opacity *= part,
    }
}

/// Smooth random numbers from -1 to 1.
fn drift(at: f32, seed: f32) -> f32 {
    let random = |n: f32| ((n * 127.1 + seed * 311.7).sin() * 43758.547).fract().abs() * 2. - 1.;
    let (whole, part) = (at.floor(), at.fract());
    let part = part * part * (3. - 2. * part);
    random(whole) + (random(whole + 1.) - random(whole)) * part
}

fn effect_constants(effect: &Effect, now: Time, length: Time, c: &mut Constants) {
    let time = now as f32 / SECOND as f32;
    let whole = (length as f32 / SECOND as f32).max(0.05);
    let given = effect.amount.at(now).clamp(0., 1.);
    let rate = effect.rate.max(0.05);
    let mut color = effect.color.to_floats();
    let amount = match effect.kind {
        EffectKind::Zoom => {
            let edge = (whole * 0.35).min(0.28);
            let way = (time / edge).min((whole - time) / edge).clamp(0., 1.);
            given * 1.5 * Ease::Smooth.apply(way)
        }
        EffectKind::SlowZoom => given * 0.6 * (time / whole).clamp(0., 1.),
        EffectKind::Pulse => given * 0.36 * (-(time * rate).fract() * 6.).exp(),
        EffectKind::Shake => {
            // Hard at first, then settling, like something heavy landed.
            let calm = if whole < 2. {
                (-time * 3.2 / whole).exp()
            } else {
                1.
            };
            let at = time * 13. * rate;
            let far = given * 0.05 * calm;
            color = [
                drift(at, 1.) * far,
                drift(at, 7.) * far,
                drift(at, 13.) * far * 0.6,
                far * 1.4,
            ];
            given
        }
        EffectKind::Spin => time * rate * given * std::f32::consts::PI,
        EffectKind::Flash => (given * 2. * (-time * 6. / whole.min(1.)).exp()).min(1.),
        _ => given,
    };
    let number = EffectKind::ALL
        .iter()
        .position(|&k| k == effect.kind)
        .unwrap_or(0)
        + 1;
    c.a = [number as f32, amount, time, rate];
    c.b[0] = effect.x;
    c.b[1] = effect.y;
    c.color = color;
}

fn new_layer(gpu: &Gpu, size: (u32, u32)) -> Result<Layer> {
    let desc = D3D11_TEXTURE2D_DESC {
        Width: size.0,
        Height: size.1,
        MipLevels: 1,
        ArraySize: 1,
        Format: DXGI_FORMAT_R16G16B16A16_FLOAT,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Usage: D3D11_USAGE_DEFAULT,
        BindFlags: (D3D11_BIND_RENDER_TARGET | D3D11_BIND_SHADER_RESOURCE).0 as u32,
        ..Default::default()
    };
    let (mut texture, mut view, mut target) = (None, None, None);
    unsafe {
        gpu.device
            .CreateTexture2D(&desc, None, Some(&mut texture))?;
        let texture: ID3D11Texture2D = texture.ok_or(MISSING)?;
        gpu.device
            .CreateShaderResourceView(&texture, None, Some(&mut view))?;
        gpu.device
            .CreateRenderTargetView(&texture, None, Some(&mut target))?;
    }
    Ok(Layer {
        view: view.ok_or(MISSING)?,
        target: target.ok_or(MISSING)?,
        size,
    })
}

/// A BGRA texture that pictures are drawn into, and the way to draw there.
pub struct Canvas {
    pub texture: ID3D11Texture2D,
    pub target: ID3D11RenderTargetView,
    pub size: (u32, u32),
}

impl Canvas {
    pub fn new(gpu: &Gpu, size: (u32, u32), shared: bool) -> Result<Self> {
        let desc = D3D11_TEXTURE2D_DESC {
            Width: size.0,
            Height: size.1,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: (D3D11_BIND_RENDER_TARGET | D3D11_BIND_SHADER_RESOURCE).0 as u32,
            MiscFlags: if shared {
                D3D11_RESOURCE_MISC_SHARED.0 as u32
            } else {
                0
            },
            ..Default::default()
        };
        let (mut texture, mut target) = (None, None);
        unsafe {
            gpu.device
                .CreateTexture2D(&desc, None, Some(&mut texture))?;
            let texture: ID3D11Texture2D = texture.ok_or(MISSING)?;
            gpu.device
                .CreateRenderTargetView(&texture, None, Some(&mut target))?;
            Ok(Self {
                texture,
                target: target.ok_or(MISSING)?,
                size,
            })
        }
    }

    /// Brings the picture back to normal memory.
    pub fn read(&self, gpu: &Gpu) -> Result<image::RgbaImage> {
        let mut desc = D3D11_TEXTURE2D_DESC::default();
        let mut copy = None;
        let mut pixels = Vec::with_capacity((self.size.0 * self.size.1 * 4) as usize);
        unsafe {
            self.texture.GetDesc(&mut desc);
            desc.Usage = D3D11_USAGE_STAGING;
            desc.BindFlags = 0;
            desc.MiscFlags = 0;
            desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
            gpu.device.CreateTexture2D(&desc, None, Some(&mut copy))?;
            let copy = copy.ok_or(MISSING)?;
            gpu.context.CopyResource(&copy, &self.texture);
            let mut map = D3D11_MAPPED_SUBRESOURCE::default();
            gpu.context
                .Map(&copy, 0, D3D11_MAP_READ, 0, Some(&mut map))?;
            for y in 0..self.size.1 {
                let line = map.pData.cast::<u8>().add((y * map.RowPitch) as usize);
                let line = std::slice::from_raw_parts(line, self.size.0 as usize * 4);
                pixels.extend(
                    line.as_chunks::<4>()
                        .0
                        .iter()
                        .flat_map(|&[b, g, r, a]| [r, g, b, a]),
                );
            }
            gpu.context.Unmap(&copy, 0);
        }
        image::RgbaImage::from_raw(self.size.0, self.size.1, pixels).ok_or(MISSING)
    }
}

/// One finished picture of an edit.
pub fn still(
    gpu: &Gpu,
    project: &Project,
    time: Time,
    size: (u32, u32),
) -> Result<image::RgbaImage> {
    let mut renderer = Renderer::new(gpu, size)?;
    let canvas = Canvas::new(gpu, size, false)?;
    renderer.draw(project, time, &canvas.target, size)?;
    canvas.read(gpu)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn motions_end_at_rest() {
        let mut item = Item {
            length: 4 * SECOND,
            content: Content::Text(Text::default()),
            ..Default::default()
        };
        for kind in MotionKind::ENTER {
            let motion = Some(Motion {
                kind,
                length: SECOND,
            });
            (item.enter, item.leave) = (motion, motion);
            assert_eq!(pose(&item, 2 * SECOND), rest(), "{kind:?}");
            assert_ne!(pose(&item, SECOND / 10), rest(), "{kind:?}");
            assert_ne!(pose(&item, 4 * SECOND - SECOND / 10), rest(), "{kind:?}");
        }
    }

    #[test]
    fn draws_layers_in_order() {
        let gpu = Gpu::software().unwrap();
        let square = |color, scale, id| Item {
            id,
            content: Content::Shape(Shape {
                fill: Some(Fill::Color(color)),
                ..Default::default()
            }),
            place: Place {
                scale: Value::fixed(scale),
                ..Default::default()
            },
            ..Default::default()
        };
        let track = |item| Track {
            items: vec![item],
            ..Default::default()
        };
        let (red, green, blue) = (
            Color::hex(0xff0000),
            Color::hex(0x00ff00),
            Color::hex(0x0000ff),
        );
        let mut project = Project {
            background: Background::Color(blue),
            tracks: vec![track(square(red, 1., 1)), track(square(green, 2., 2))],
            ..Default::default()
        };
        let look = |project: &Project, x, y| {
            let p = still(&gpu, project, 0, (160, 90))
                .unwrap()
                .get_pixel(x, y)
                .0;
            [p[0] > 200, p[1] > 200, p[2] > 200]
        };
        assert_eq!(
            look(&project, 80, 45),
            [true, false, false],
            "the first track is on top"
        );
        assert_eq!(look(&project, 80, 60), [false, true, false]);
        assert_eq!(look(&project, 4, 4), [false, false, true], "background");
        project.tracks[0].hidden = true;
        assert_eq!(look(&project, 80, 45), [false, true, false]);
        project.tracks[1].items[0].place.x = Value::fixed(0.5);
        assert_eq!(
            look(&project, 150, 45),
            [false, true, false],
            "moved to the right edge"
        );
        assert_eq!(look(&project, 60, 45), [false, false, true]);
    }
}
