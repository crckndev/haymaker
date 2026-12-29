//! Letters and shapes, drawn with Direct2D into textures.

use crate::model::*;
use gpu::{Error, Gpu, Result};
use std::mem::ManuallyDrop;
use std::sync::{Arc, Mutex};
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::{IDXGIDevice, IDXGISurface};
use windows::Win32::System::Com::IStream;
use windows::Win32::UI::Shell::SHCreateMemStream;
use windows::core::{BOOL, HSTRING, IUnknown, Interface, PCWSTR, Ref, implement, w};

const MISSING: Error = Error::Unsupported("drawing text");

/// A finished drawing. Its size is in pixels of the canvas it was made for.
pub struct Drawing {
    pub view: ID3D11ShaderResourceView,
    pub size: (f32, f32),
    /// Room at each side for glows and shadows, which does not count as part of the thing.
    pub edge: f32,
}

pub struct Pen {
    gpu: Gpu,
    context: ID2D1DeviceContext5,
    factory: ID2D1Factory1,
    letters: IDWriteFactory,
}

fn color(c: Color) -> D2D1_COLOR_F {
    let [r, g, b, a] = c.to_floats();
    D2D1_COLOR_F { r, g, b, a }
}

fn spot(x: f32, y: f32) -> windows_numerics::Vector2 {
    windows_numerics::Vector2 { x, y }
}

fn moved(x: f32, y: f32) -> windows_numerics::Matrix3x2 {
    windows_numerics::Matrix3x2::translation(x, y)
}

impl Pen {
    pub fn new(gpu: &Gpu) -> Result<Self> {
        unsafe {
            let factory: ID2D1Factory1 = D2D1CreateFactory(D2D1_FACTORY_TYPE_MULTI_THREADED, None)?;
            let device = factory.CreateDevice(&gpu.device.cast::<IDXGIDevice>()?)?;
            let context = device.CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)?;
            context.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            Ok(Self {
                gpu: gpu.clone(),
                context: context.cast()?,
                factory,
                letters: DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?,
            })
        }
    }

    /// Runs `draw` on an empty picture of this size.
    fn picture(
        &self,
        size: (f32, f32),
        edge: f32,
        draw: impl FnOnce(&ID2D1DeviceContext5) -> Result<()>,
    ) -> Result<Drawing> {
        let desc = D3D11_TEXTURE2D_DESC {
            Width: (size.0.ceil() as u32).clamp(1, 8192),
            Height: (size.1.ceil() as u32).clamp(1, 8192),
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: (D3D11_BIND_RENDER_TARGET | D3D11_BIND_SHADER_RESOURCE).0 as u32,
            ..Default::default()
        };
        let (mut texture, mut view) = (None, None);
        unsafe {
            self.gpu
                .device
                .CreateTexture2D(&desc, None, Some(&mut texture))?;
            let texture: ID3D11Texture2D = texture.ok_or(MISSING)?;
            self.gpu
                .device
                .CreateShaderResourceView(&texture, None, Some(&mut view))?;
            let bitmap = D2D1_BITMAP_PROPERTIES1 {
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                },
                dpiX: 96.,
                dpiY: 96.,
                bitmapOptions: D2D1_BITMAP_OPTIONS_TARGET | D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
                colorContext: ManuallyDrop::new(None),
            };
            let surface: IDXGISurface = texture.cast()?;
            let target = self
                .context
                .CreateBitmapFromDxgiSurface(&surface, Some(&bitmap))?;
            let _turn = self.gpu.turn();
            self.context.SetTarget(&target);
            self.context.BeginDraw();
            self.context.SetTransform(&moved(0., 0.));
            self.context.Clear(None);
            let drawn = draw(&self.context);
            let ended = self.context.EndDraw(None, None);
            self.context.SetTarget(None);
            drawn?;
            ended?;
        }
        Ok(Drawing {
            view: view.ok_or(MISSING)?,
            size: (desc.Width as f32, desc.Height as f32),
            edge,
        })
    }

    fn brush(&self, fill: Fill, area: (f32, f32, f32, f32)) -> Result<ID2D1Brush> {
        unsafe {
            Ok(match fill {
                Fill::Color(c) => self
                    .context
                    .CreateSolidColorBrush(&color(c), None)?
                    .cast()?,
                Fill::Gradient(from, to, angle) => {
                    let stops = [
                        D2D1_GRADIENT_STOP {
                            position: 0.,
                            color: color(from),
                        },
                        D2D1_GRADIENT_STOP {
                            position: 1.,
                            color: color(to),
                        },
                    ];
                    let context: ID2D1RenderTarget = self.context.cast()?;
                    let stops = context.CreateGradientStopCollection(
                        &stops,
                        D2D1_GAMMA_2_2,
                        D2D1_EXTEND_MODE_CLAMP,
                    )?;
                    let (x, y, w, h) = area;
                    let (sin, cos) = angle.to_radians().sin_cos();
                    let reach = (w * cos.abs() + h * sin.abs()) / 2.;
                    let middle = (x + w / 2., y + h / 2.);
                    let line = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
                        startPoint: spot(middle.0 - cos * reach, middle.1 - sin * reach),
                        endPoint: spot(middle.0 + cos * reach, middle.1 + sin * reach),
                    };
                    context
                        .CreateLinearGradientBrush(&line, None, &stops)?
                        .cast()?
                }
            })
        }
    }

    /// Draws a shape made of outlines with everything a style can have, from back to front.
    fn dress(
        &self,
        context: &ID2D1DeviceContext5,
        shape: &ID2D1Geometry,
        em: f32,
        outline: Option<Outline>,
        shadow: Option<Shadow>,
        glow: Option<Glow>,
    ) -> Result<()> {
        unsafe {
            let round = D2D1_STROKE_STYLE_PROPERTIES {
                lineJoin: D2D1_LINE_JOIN_ROUND,
                startCap: D2D1_CAP_STYLE_ROUND,
                endCap: D2D1_CAP_STYLE_ROUND,
                miterLimit: 1.,
                ..Default::default()
            };
            let factory: ID2D1Factory = self.factory.cast()?;
            let style = factory.CreateStrokeStyle(&round, None)?;
            let width = outline.map_or(0., |o| o.width * em);
            let solid = |c: Color| -> Result<ID2D1Brush> {
                Ok(context.CreateSolidColorBrush(&color(c), None)?.cast()?)
            };
            let soft = |c: Color, blur: f32, x: f32, y: f32, grow: f32| -> Result<()> {
                // The shape is drawn into a list first, and Direct2D blurs that.
                let list = context.CreateCommandList()?;
                let before = context.GetTarget()?;
                context.SetTarget(&list);
                let brush = solid(Color([c.0[0], c.0[1], c.0[2], 255]))?;
                context.FillGeometry(shape, &brush, None);
                if width + grow > 0. {
                    context.DrawGeometry(shape, &brush, (width + grow) * 2., &style);
                }
                context.SetTarget(&before);
                list.Close()?;
                let effect = context.CreateEffect(&CLSID_D2D1Shadow)?;
                effect.SetInput(0, &list, true);
                let [r, g, b, a] = c.to_floats();
                let tint = [r, g, b, a];
                let bytes = std::slice::from_raw_parts(tint.as_ptr().cast::<u8>(), 16);
                effect.SetValue(
                    D2D1_SHADOW_PROP_BLUR_STANDARD_DEVIATION.0 as u32,
                    D2D1_PROPERTY_TYPE_UNKNOWN,
                    &(blur.max(0.01) / 2.).to_ne_bytes(),
                )?;
                effect.SetValue(
                    D2D1_SHADOW_PROP_COLOR.0 as u32,
                    D2D1_PROPERTY_TYPE_UNKNOWN,
                    bytes,
                )?;
                let image = effect.GetOutput()?;
                context.DrawImage(
                    &image,
                    Some(&spot(x, y)),
                    None,
                    D2D1_INTERPOLATION_MODE_LINEAR,
                    D2D1_COMPOSITE_MODE_SOURCE_OVER,
                );
                Ok(())
            };
            if let Some(shadow) = shadow {
                soft(
                    shadow.color,
                    shadow.blur * em,
                    shadow.x * em,
                    shadow.y * em,
                    0.,
                )?;
            }
            if let Some(glow) = glow {
                soft(glow.color, glow.size * em, 0., 0., glow.size * em * 0.08)?;
                soft(glow.color, glow.size * em * 0.4, 0., 0., 0.)?;
            }
            if let Some(outline) = outline {
                context.DrawGeometry(shape, &solid(outline.color)?, width * 2., &style);
            }
        }
        Ok(())
    }

    /// Draws text for a canvas of this size. `now` is the time since the item's start, for
    /// spoken words. `visible` limits how many letters show, for typing.
    pub fn text(
        &self,
        text: &Text,
        canvas: (f32, f32),
        scale: f32,
        now: Time,
        visible: Option<usize>,
    ) -> Result<Drawing> {
        let style = &text.style;
        let em = (style.size * canvas.1 * scale).max(2.);
        let shown = if style.caps {
            text.text.to_uppercase()
        } else {
            text.text.clone()
        };
        let wide: Vec<u16> = shown.encode_utf16().collect();
        unsafe {
            let slant = if style.italic {
                DWRITE_FONT_STYLE_ITALIC
            } else {
                DWRITE_FONT_STYLE_NORMAL
            };
            let weight = DWRITE_FONT_WEIGHT(i32::from(style.weight.clamp(100, 900)));
            let format = self.letters.CreateTextFormat(
                &HSTRING::from(&style.font),
                None,
                weight,
                slant,
                DWRITE_FONT_STRETCH_NORMAL,
                em,
                w!("en-us"),
            )?;
            let room = (style.width.clamp(0.05, 4.) * canvas.0 * scale).max(em);
            let layout = self
                .letters
                .CreateTextLayout(&wide, &format, room, 100_000.)?;
            layout.SetTextAlignment(match style.align {
                Align::Left => DWRITE_TEXT_ALIGNMENT_LEADING,
                Align::Center => DWRITE_TEXT_ALIGNMENT_CENTER,
                Align::Right => DWRITE_TEXT_ALIGNMENT_TRAILING,
            })?;
            let line = em * style.line;
            layout.SetLineSpacing(DWRITE_LINE_SPACING_METHOD_UNIFORM, line, line * 0.8)?;
            let all = DWRITE_TEXT_RANGE {
                startPosition: 0,
                length: wide.len() as u32,
            };
            if style.spacing != 0. {
                let space = style.spacing * em;
                layout.cast::<IDWriteTextLayout1>()?.SetCharacterSpacing(
                    space / 2.,
                    space / 2.,
                    0.,
                    all,
                )?;
            }
            let mut metrics = DWRITE_TEXT_METRICS::default();
            layout.GetMetrics(&mut metrics)?;
            let padding = style.plate.map_or(0., |p| p.padding * em);
            let extra = style
                .outline
                .map_or(0., |o| o.width * em)
                .max(style.glow.map_or(0., |g| g.size * em * 1.6))
                .max(
                    style
                        .shadow
                        .map_or(0., |s| (s.blur * 1.5 + s.x.abs().max(s.y.abs())) * em),
                )
                .max(padding)
                + em * 0.16;
            let size = (
                metrics.widthIncludingTrailingWhitespace + 2. * extra,
                metrics.height + 2. * extra,
            );
            let (x, y) = (extra - metrics.left, extra - metrics.top);
            self.picture(size, extra - padding - em * 0.06, |context| {
                if let Some(plate) = style.plate {
                    let area = D2D_RECT_F {
                        left: extra - padding,
                        top: extra - padding * 0.6,
                        right: size.0 - extra + padding,
                        bottom: size.1 - extra + padding * 0.6,
                    };
                    let corner = plate.corner * em;
                    let brush = context.CreateSolidColorBrush(&color(plate.color), None)?;
                    context.FillRoundedRectangle(
                        &D2D1_ROUNDED_RECT {
                            rect: area,
                            radiusX: corner,
                            radiusY: corner,
                        },
                        &brush,
                    );
                }
                let part = |from: usize, to: usize| DWRITE_TEXT_RANGE {
                    startPosition: from as u32,
                    length: to.saturating_sub(from) as u32,
                };
                if let Some((spoken, word)) = style.spoken.zip(word_range(text, now)) {
                    if let Some(back) = spoken.plate {
                        let mut found = [DWRITE_HIT_TEST_METRICS::default(); 4];
                        let mut count = 0;
                        let _ = layout.HitTestTextRange(
                            word.0 as u32,
                            (word.1 - word.0) as u32,
                            x,
                            y,
                            Some(&mut found),
                            &mut count,
                        );
                        let brush = context.CreateSolidColorBrush(&color(back), None)?;
                        for hit in &found[..(count as usize).min(4)] {
                            let grow = em * 0.12;
                            let area = D2D_RECT_F {
                                left: hit.left - grow,
                                top: hit.top + line * 0.02,
                                right: hit.left + hit.width + grow,
                                bottom: hit.top + hit.height,
                            };
                            context.FillRoundedRectangle(
                                &D2D1_ROUNDED_RECT {
                                    rect: area,
                                    radiusX: em * 0.18,
                                    radiusY: em * 0.18,
                                },
                                &brush,
                            );
                        }
                    }
                    let brush = context.CreateSolidColorBrush(&color(spoken.color), None)?;
                    layout.SetDrawingEffect(&brush, part(word.0, word.1))?;
                }
                let letters = visible.map(|count| {
                    shown
                        .chars()
                        .take(count)
                        .map(char::len_utf16)
                        .sum::<usize>()
                });
                if let Some(end) = letters {
                    let nothing = context.CreateSolidColorBrush(&color(Color([0; 4])), None)?;
                    layout.SetDrawingEffect(&nothing, part(end, wide.len()))?;
                }
                if style.outline.is_some() || style.shadow.is_some() || style.glow.is_some() {
                    let shape = self.outlines(&layout, x, y, letters)?;
                    self.dress(context, &shape, em, style.outline, style.shadow, style.glow)?;
                }
                let plain: ID2D1RenderTarget = context.cast()?;
                let brush = self.brush(
                    style.fill,
                    (extra, extra, size.0 - 2. * extra, size.1 - 2. * extra),
                )?;
                plain.DrawTextLayout(
                    spot(x, y),
                    &layout,
                    &brush,
                    D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT,
                );
                Ok(())
            })
        }
    }

    /// The outlines of all letters up to `end`.
    fn outlines(
        &self,
        layout: &IDWriteTextLayout,
        x: f32,
        y: f32,
        end: Option<usize>,
    ) -> Result<ID2D1Geometry> {
        unsafe {
            let path = self.factory.CreatePathGeometry()?;
            let sink = path.Open()?;
            sink.SetFillMode(D2D1_FILL_MODE_WINDING);
            let found = Arc::new(Mutex::new(Vec::new()));
            let tracer: IDWriteTextRenderer = Tracer {
                factory: self.factory.clone(),
                found: found.clone(),
                end,
            }
            .into();
            layout.Draw(None, &tracer, x, y)?;
            for (glyphs, x, y) in found.lock().unwrap().drain(..) {
                let place = moved(x, y);
                glyphs.Simplify(
                    D2D1_GEOMETRY_SIMPLIFICATION_OPTION_CUBICS_AND_LINES,
                    Some(&place),
                    0.1,
                    &sink,
                )?;
            }
            sink.Close()?;
            Ok(path.cast()?)
        }
    }

    /// Draws a shape as tall as `height` pixels.
    pub fn shape(&self, shape: &Shape, height: f32) -> Result<Drawing> {
        let (outlines, aspect) = shape_paths(&shape.kind);
        let em = height;
        let extra = shape
            .outline
            .map_or(0., |o| o.width * em)
            .max(shape.glow.map_or(0., |g| g.size * em * 1.6))
            .max(
                shape
                    .shadow
                    .map_or(0., |s| (s.blur * 1.5 + s.x.abs().max(s.y.abs())) * em),
            )
            + 2.;
        let size = (height * aspect + 2. * extra, height + 2. * extra);
        self.picture(size, extra, |context| unsafe {
            // Direct2D reads SVG by itself, and its paths can be drawn like any other shape.
            let svg = "<svg xmlns=\"http://www.w3.org/2000/svg\"/>";
            let stream: IStream = SHCreateMemStream(Some(svg.as_bytes())).ok_or(MISSING)?;
            let document = context.CreateSvgDocument(
                &stream,
                D2D_SIZE_F {
                    width: 1.,
                    height: 1.,
                },
            )?;
            let path = self.factory.CreatePathGeometry()?;
            let sink = path.Open()?;
            sink.SetFillMode(D2D1_FILL_MODE_ALTERNATE);
            let grow = height / 256.;
            let place = windows_numerics::Matrix3x2 {
                m11: grow,
                m12: 0.,
                m21: 0.,
                m22: grow,
                m31: extra,
                m32: extra,
            };
            for outline in outlines {
                let (numbers, commands) = path_numbers(&outline);
                let data = document.CreatePathData(Some(&numbers), Some(&commands))?;
                let part = data.CreatePathGeometry(D2D1_FILL_MODE_WINDING)?;
                part.Simplify(
                    D2D1_GEOMETRY_SIMPLIFICATION_OPTION_CUBICS_AND_LINES,
                    Some(&place),
                    0.1,
                    &sink,
                )?;
            }
            sink.Close()?;
            let path: ID2D1Geometry = path.cast()?;
            self.dress(context, &path, em, shape.outline, shape.shadow, shape.glow)?;
            if let Some(fill) = shape.fill {
                let brush = self.brush(fill, (extra, extra, height * aspect, height))?;
                context.FillGeometry(&path, &brush, None);
            }
            Ok(())
        })
    }
}

/// The outlines of a shape in a box 256 units tall, and its width divided by its height.
fn shape_paths(kind: &ShapeKind) -> (Vec<String>, f32) {
    let own = |path: &str, aspect: f32| (vec![path.to_owned()], aspect);
    match kind {
        ShapeKind::Rectangle => own("M0,0 L455,0 L455,256 L0,256 Z", 455. / 256.),
        ShapeKind::Rounded => own(
            "M40,0 L415,0 A40,40,0,0,1,455,40 L455,216 A40,40,0,0,1,415,256 L40,256 A40,40,0,0,1,0,216 L0,40 A40,40,0,0,1,40,0 Z",
            455. / 256.,
        ),
        ShapeKind::Ellipse => own("M0,128 A128,128,0,0,1,256,128 A128,128,0,0,1,0,128 Z", 1.),
        ShapeKind::Ring => own(
            "M0,128 A128,128,0,0,1,256,128 A128,128,0,0,1,0,128 Z M26,128 A102,102,0,0,0,230,128 A102,102,0,0,0,26,128 Z",
            1.,
        ),
        ShapeKind::Line => own(
            "M14,114 L498,114 A14,14,0,0,1,498,142 L14,142 A14,14,0,0,1,14,114 Z",
            2.,
        ),
        ShapeKind::Arrow => own(
            "M0,92 L290,92 L290,20 L455,128 L290,236 L290,164 L0,164 Z",
            455. / 256.,
        ),
        ShapeKind::Icon(name) => {
            let paths = icons::outlines(&format!("{name}-fill"));
            (paths.into_iter().map(str::to_owned).collect(), 1.)
        }
    }
}

/// Splits an SVG path into the numbers and commands Direct2D wants. Relative commands become
/// absolute ones.
fn path_numbers(path: &str) -> (Vec<f32>, Vec<D2D1_SVG_PATH_COMMAND>) {
    let (mut numbers, mut commands) = (Vec::new(), Vec::new());
    let (mut x, mut y, mut start) = (0f32, 0f32, (0f32, 0f32));
    let mut rest = path;
    let mut command = 'M';
    let number = |rest: &mut &str, flag: bool| -> Option<f32> {
        *rest = rest.trim_start_matches([' ', ',', '\n', '\t']);
        if flag {
            let value = rest.chars().next()?.to_digit(2)? as f32;
            *rest = &rest[1..];
            return Some(value);
        }
        let bytes = rest.as_bytes();
        let mut end = usize::from(matches!(bytes.first(), Some(b'-' | b'+')));
        let mut dot = false;
        while end < bytes.len() {
            match bytes[end] {
                b'0'..=b'9' => {}
                b'.' if !dot => dot = true,
                b'e' | b'E' if matches!(bytes.get(end + 1), Some(b'-' | b'0'..=b'9')) => end += 1,
                _ => break,
            }
            end += 1;
        }
        let value = rest[..end].parse().ok()?;
        *rest = &rest[end..];
        Some(value)
    };
    loop {
        rest = rest.trim_start_matches([' ', ',', '\n', '\t']);
        let Some(first) = rest.chars().next() else {
            break;
        };
        if first.is_ascii_alphabetic() {
            command = first;
            rest = &rest[1..];
        }
        let relative = command.is_ascii_lowercase();
        let (bx, by) = if relative { (x, y) } else { (0., 0.) };
        let kind = command.to_ascii_uppercase();
        let count = match kind {
            'M' | 'L' | 'T' => 2,
            'H' | 'V' => 1,
            'C' => 6,
            'S' | 'Q' => 4,
            'A' => 7,
            'Z' => 0,
            _ => return (numbers, commands),
        };
        let mut n = [0f32; 7];
        for (index, slot) in n.iter_mut().enumerate().take(count) {
            let flag = kind == 'A' && (index == 3 || index == 4);
            let Some(value) = number(&mut rest, flag) else {
                return (numbers, commands);
            };
            *slot = value;
        }
        match kind {
            'H' => (n[0], n[1]) = (n[0] + bx, y),
            'V' => (n[0], n[1]) = (x, n[0] + by),
            'A' => (n[5], n[6]) = (n[5] + bx, n[6] + by),
            _ => (0..count).for_each(|i| n[i] += if i % 2 == 0 { bx } else { by }),
        }
        let (sent, id) = match kind {
            'M' => (2, D2D1_SVG_PATH_COMMAND_MOVE_ABSOLUTE),
            'C' => (6, D2D1_SVG_PATH_COMMAND_CUBIC_ABSOLUTE),
            'S' => (4, D2D1_SVG_PATH_COMMAND_CUBIC_SMOOTH_ABSOLUTE),
            'Q' => (4, D2D1_SVG_PATH_COMMAND_QUADRADIC_ABSOLUTE),
            'T' => (2, D2D1_SVG_PATH_COMMAND_QUADRADIC_SMOOTH_ABSOLUTE),
            'A' => (7, D2D1_SVG_PATH_COMMAND_ARC_ABSOLUTE),
            'Z' => (0, D2D1_SVG_PATH_COMMAND_CLOSE_PATH),
            _ => (2, D2D1_SVG_PATH_COMMAND_LINE_ABSOLUTE),
        };
        numbers.extend(&n[..sent]);
        commands.push(id);
        (x, y) = if sent == 0 {
            start
        } else {
            (n[sent - 2], n[sent - 1])
        };
        if kind == 'M' {
            start = (x, y);
            // More pairs after a move are lines.
            command = if relative { 'l' } else { 'L' };
        }
    }
    (numbers, commands)
}

/// The place in the text (in UTF-16 units) of the word that is spoken at a time.
fn word_range(text: &Text, now: Time) -> Option<(usize, usize)> {
    let index = text.words.iter().rposition(|word| word.from <= now)?;
    let mut at = 0;
    let mut words = 0;
    for piece in text.text.split_inclusive(char::is_whitespace) {
        let length = piece.encode_utf16().count();
        let word = piece.trim_end().encode_utf16().count();
        if word > 0 {
            if words == index {
                return Some((at, at + word));
            }
            words += 1;
        }
        at += length;
    }
    None
}

/// Collects the outlines of glyphs while DirectWrite lays them out.
#[implement(IDWriteTextRenderer)]
struct Tracer {
    factory: ID2D1Factory1,
    found: Arc<Mutex<Vec<(ID2D1PathGeometry1, f32, f32)>>>,
    end: Option<usize>,
}

impl IDWritePixelSnapping_Impl for Tracer_Impl {
    fn IsPixelSnappingDisabled(&self, _: *const core::ffi::c_void) -> windows::core::Result<BOOL> {
        Ok(true.into())
    }

    fn GetCurrentTransform(
        &self,
        _: *const core::ffi::c_void,
        transform: *mut DWRITE_MATRIX,
    ) -> windows::core::Result<()> {
        unsafe {
            *transform = DWRITE_MATRIX {
                m11: 1.,
                m22: 1.,
                ..Default::default()
            }
        };
        Ok(())
    }

    fn GetPixelsPerDip(&self, _: *const core::ffi::c_void) -> windows::core::Result<f32> {
        Ok(1.)
    }
}

impl IDWriteTextRenderer_Impl for Tracer_Impl {
    fn DrawGlyphRun(
        &self,
        _: *const core::ffi::c_void,
        x: f32,
        y: f32,
        _: DWRITE_MEASURING_MODE,
        run: *const DWRITE_GLYPH_RUN,
        about: *const DWRITE_GLYPH_RUN_DESCRIPTION,
        _: Ref<'_, IUnknown>,
    ) -> windows::core::Result<()> {
        unsafe {
            let (run, about) = (&*run, &*about);
            let mut count = run.glyphCount;
            if let Some(end) = self.end {
                // Letters and glyphs are the same thing in nearly every title.
                let left = end.saturating_sub(about.textPosition as usize) as u32;
                if left == 0 {
                    return Ok(());
                }
                if left < about.stringLength {
                    count = u32::from(*about.clusterMap.add(left as usize)).min(count);
                }
            }
            let Some(face) = &*run.fontFace else {
                return Ok(());
            };
            let path = self.factory.CreatePathGeometry()?;
            let sink = path.Open()?;
            let offsets = (!run.glyphOffsets.is_null()).then_some(run.glyphOffsets);
            let sink2: ID2D1SimplifiedGeometrySink = sink.cast()?;
            face.GetGlyphRunOutline(
                run.fontEmSize,
                run.glyphIndices,
                Some(run.glyphAdvances),
                offsets,
                count,
                run.isSideways.as_bool(),
                run.bidiLevel % 2 == 1,
                &sink2,
            )?;
            sink.Close()?;
            self.found.lock().unwrap().push((path, x, y));
        }
        Ok(())
    }

    fn DrawUnderline(
        &self,
        _: *const core::ffi::c_void,
        _: f32,
        _: f32,
        _: *const DWRITE_UNDERLINE,
        _: Ref<'_, IUnknown>,
    ) -> windows::core::Result<()> {
        Ok(())
    }

    fn DrawStrikethrough(
        &self,
        _: *const core::ffi::c_void,
        _: f32,
        _: f32,
        _: *const DWRITE_STRIKETHROUGH,
        _: Ref<'_, IUnknown>,
    ) -> windows::core::Result<()> {
        Ok(())
    }

    fn DrawInlineObject(
        &self,
        _: *const core::ffi::c_void,
        _: f32,
        _: f32,
        _: Ref<'_, IDWriteInlineObject>,
        _: BOOL,
        _: BOOL,
        _: Ref<'_, IUnknown>,
    ) -> windows::core::Result<()> {
        Ok(())
    }
}

/// Names of the fonts on this PC.
pub fn fonts() -> Vec<String> {
    let read = || -> windows::core::Result<Vec<String>> {
        unsafe {
            let factory: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
            let mut all = None;
            factory.GetSystemFontCollection(&mut all, false)?;
            let Some(all) = all else {
                return Ok(Vec::new());
            };
            let mut names = Vec::new();
            for index in 0..all.GetFontFamilyCount() {
                let family = all.GetFontFamily(index)?.GetFamilyNames()?;
                let (mut place, mut found) = (0, BOOL(0));
                family.FindLocaleName(PCWSTR(w!("en-us").as_ptr()), &mut place, &mut found)?;
                let place = if found.as_bool() { place } else { 0 };
                let mut name = vec![0u16; family.GetStringLength(place)? as usize + 1];
                family.GetString(place, &mut name)?;
                names.push(String::from_utf16_lossy(&name[..name.len() - 1]));
            }
            names.sort_by_key(|name| name.to_lowercase());
            Ok(names)
        }
    };
    read().unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_every_sticker() {
        for name in icons::stickers() {
            for outline in icons::outlines(&format!("{name}-fill")) {
                let (numbers, commands) = path_numbers(outline);
                assert!(
                    !commands.is_empty() && numbers.iter().all(|n| n.is_finite()),
                    "{name}"
                );
                assert!(
                    numbers.iter().all(|n| n.abs() < 400.),
                    "{name} stays in its box"
                );
            }
        }
    }

    #[test]
    fn finds_the_spoken_word() {
        let word = |from, text: &str| Word {
            from,
            to: from + 5,
            text: text.into(),
        };
        let text = Text {
            text: "you did not".into(),
            words: vec![word(0, "you"), word(10, "did"), word(20, "not")],
            ..Default::default()
        };
        assert_eq!(word_range(&text, 12), Some((4, 7)));
        assert_eq!(word_range(&text, 99), Some((8, 11)));
        assert_eq!(word_range(&text, -1), None);
    }
}
