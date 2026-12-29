//! Draws one frame of the made-up shooter.

use crate::Result;
use gpu::Gpu;
use windows::Win32::Graphics::Direct3D::Fxc::{D3DCOMPILE_OPTIMIZATION_LEVEL3, D3DCompile};
use windows::Win32::Graphics::Direct3D::{
    D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST, ID3DBlob, ID3DInclude,
};
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::core::PCSTR;

const SOURCE: &str = include_str!("scene.hlsl");

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Place {
    Mirage,
    Ancient,
    Inferno,
    Clubhouse,
    Island,
}

/// Mirrors the constant buffer in `scene.hlsl`.
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Constants {
    time: f32,
    seed: f32,
    size: [f32; 2],
    sky_high: [f32; 3],
    indoor: f32,
    sky_low: [f32; 3],
    wild: f32,
    wall_a: [f32; 3],
    flash: f32,
    wall_b: [f32; 3],
    aim: f32,
    floor_color: [f32; 3],
    fall: f32,
    sun_color: [f32; 3],
    sun_height: f32,
    enemy: [f32; 3],
    weapon: f32,
    feed: [f32; 4],
}

fn look(place: Place) -> Constants {
    let rgb = |hex: u32| [16, 8, 0].map(|shift| (((hex >> shift) & 0xff) as f32 / 255.0).powf(1.9));
    let base = Constants {
        sun_height: 0.75,
        sun_color: [1.0, 0.93, 0.8],
        ..Default::default()
    };
    match place {
        Place::Mirage => Constants {
            sky_high: rgb(0x6fa3cf),
            sky_low: rgb(0xe3d3b4),
            wall_a: rgb(0xe0c08d),
            wall_b: rgb(0xc79a68),
            floor_color: rgb(0xcfae7e),
            ..base
        },
        Place::Ancient => Constants {
            sky_high: rgb(0x86b3ba),
            sky_low: rgb(0xbcd0c4),
            wall_a: rgb(0x8b9f90),
            wall_b: rgb(0x6f8577),
            floor_color: rgb(0x77806a),
            sun_color: [0.92, 0.98, 0.84],
            sun_height: 1.1,
            ..base
        },
        Place::Inferno => Constants {
            sky_high: rgb(0x5f8fc4),
            sky_low: rgb(0xf0cfa8),
            wall_a: rgb(0xd49a72),
            wall_b: rgb(0xb0664a),
            floor_color: rgb(0xa39384),
            sun_color: [1.0, 0.82, 0.62],
            sun_height: 0.45,
            ..base
        },
        Place::Clubhouse => Constants {
            indoor: 1.0,
            sky_high: rgb(0x6d7890),
            sky_low: rgb(0x8b95ad),
            wall_a: rgb(0x9a9187),
            wall_b: rgb(0x77747a),
            floor_color: rgb(0x6d523c),
            sun_color: [1.0, 0.86, 0.66],
            ..base
        },
        Place::Island => Constants {
            wild: 1.0,
            sky_high: rgb(0x3f93e6),
            sky_low: rgb(0xb9dcf7),
            wall_a: rgb(0xc99b5e),
            wall_b: rgb(0x9b7a55),
            floor_color: rgb(0x86a35c),
            sun_height: 0.95,
            ..base
        },
    }
}

/// What happens in a clip: when enemies fall, and with which weapon.
pub struct Story<'a> {
    pub place: Place,
    pub seed: f32,
    pub kills: &'a [f32],
    pub knife: bool,
}

pub struct Scene {
    gpu: Gpu,
    pub texture: ID3D11Texture2D,
    target: ID3D11RenderTargetView,
    vertex: ID3D11VertexShader,
    pixel: ID3D11PixelShader,
    constants: ID3D11Buffer,
    size: (u32, u32),
}

impl Scene {
    pub fn new(gpu: &Gpu, size: (u32, u32)) -> Result<Self> {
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
            BindFlags: (D3D11_BIND_RENDER_TARGET | D3D11_BIND_SHADER_RESOURCE).0 as u32,
            ..Default::default()
        };
        let buffer = D3D11_BUFFER_DESC {
            ByteWidth: size_of::<Constants>() as u32,
            BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
            ..Default::default()
        };
        let (vs, ps) = (compile("vs", "vs_5_0")?, compile("ps", "ps_5_0")?);
        let (mut texture, mut target, mut vertex, mut pixel, mut constants) =
            (None, None, None, None, None);
        unsafe {
            gpu.device
                .CreateTexture2D(&desc, None, Some(&mut texture))?;
            let texture: ID3D11Texture2D = texture.ok_or("texture")?;
            gpu.device
                .CreateRenderTargetView(&texture, None, Some(&mut target))?;
            gpu.device
                .CreateVertexShader(bytes(&vs), None, Some(&mut vertex))?;
            gpu.device
                .CreatePixelShader(bytes(&ps), None, Some(&mut pixel))?;
            gpu.device
                .CreateBuffer(&buffer, None, Some(&mut constants))?;
            Ok(Self {
                gpu: gpu.clone(),
                texture,
                target: target.ok_or("target")?,
                vertex: vertex.ok_or("vertex shader")?,
                pixel: pixel.ok_or("pixel shader")?,
                constants: constants.ok_or("constants")?,
                size,
            })
        }
    }

    pub fn draw(&self, story: &Story, time: f32) {
        let constants = Constants {
            time,
            seed: story.seed,
            size: [self.size.0 as f32, self.size.1 as f32],
            weapon: f32::from(u8::from(story.knife)),
            ..action(story, time, look(story.place))
        };
        let context = &self.gpu.context;
        let viewport = D3D11_VIEWPORT {
            Width: self.size.0 as f32,
            Height: self.size.1 as f32,
            MaxDepth: 1.0,
            ..Default::default()
        };
        unsafe {
            context.UpdateSubresource(
                &self.constants,
                0,
                None,
                std::ptr::from_ref(&constants).cast(),
                0,
                0,
            );
            context.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            context.RSSetViewports(Some(&[viewport]));
            context.OMSetRenderTargets(Some(&[Some(self.target.clone())]), None);
            context.VSSetShader(&self.vertex, None);
            context.PSSetShader(&self.pixel, None);
            context.PSSetConstantBuffers(0, Some(&[Some(self.constants.clone())]));
            context.Draw(3, 0);
            context.OMSetRenderTargets(None, None);
        }
    }
}

/// Places the enemy of the nearest kill and times the shots around it.
fn action(story: &Story, time: f32, base: Constants) -> Constants {
    let mut scene = Constants {
        fall: 9.0,
        feed: [-1.0; 4],
        ..base
    };
    let nearest = |a: &&f32, b: &&f32| (*a - time).abs().total_cmp(&(*b - time).abs());
    if let Some(&kill) = story.kills.iter().min_by(nearest) {
        let age = time - kill;
        let index = story.kills.iter().position(|&k| k == kill).unwrap_or(0);
        let side = [0.9, -1.3, 0.2, 1.5, -0.6][index % 5];
        let ahead = if story.knife {
            3.4
        } else {
            9.0 + 2.0 * (index % 3) as f32
        };
        // The street moves by at this speed in the shader.
        scene.enemy = [side, 0.0, kill * 3.1 + story.seed * 37.0 + ahead];
        scene.fall = if age < 0.0 { 0.0 } else { age / 0.42 };
        scene.aim = (1.0 - ((age + 0.15).abs() - 0.35).max(0.0) * 2.4).clamp(0.0, 1.0);
        scene.aim = scene.aim * scene.aim * (3.0 - 2.0 * scene.aim);
        for shot in shots(kill, story.knife) {
            if time >= shot {
                scene.flash = f32::max(scene.flash, (-(time - shot) * 26.0).exp());
            }
        }
    }
    let past = story
        .kills
        .iter()
        .rev()
        .filter(|&&kill| kill <= time)
        .take(4);
    for (slot, kill) in scene.feed.iter_mut().zip(past) {
        *slot = time - kill;
    }
    scene
}

/// When the shots for a kill are fired. The last one hits.
pub fn shots(kill: f32, knife: bool) -> Vec<f32> {
    if knife {
        vec![kill]
    } else {
        (0..4).rev().map(|n| kill - 0.1 * n as f32).collect()
    }
}

fn compile(entry: &str, target: &str) -> Result<ID3DBlob> {
    let (entry, target) = (format!("{entry}\0"), format!("{target}\0"));
    let (mut code, mut errors): (Option<ID3DBlob>, Option<ID3DBlob>) = (None, None);
    let result = unsafe {
        D3DCompile(
            SOURCE.as_ptr().cast(),
            SOURCE.len(),
            PCSTR::null(),
            None,
            None::<&ID3DInclude>,
            PCSTR(entry.as_ptr()),
            PCSTR(target.as_ptr()),
            D3DCOMPILE_OPTIMIZATION_LEVEL3,
            0,
            &mut code,
            Some(&mut errors),
        )
    };
    match (result, errors) {
        (Err(_), Some(errors)) => Err(String::from_utf8_lossy(bytes(&errors)).into_owned().into()),
        (result, _) => {
            result?;
            Ok(code.ok_or("shader")?)
        }
    }
}

fn bytes(blob: &ID3DBlob) -> &[u8] {
    unsafe { std::slice::from_raw_parts(blob.GetBufferPointer().cast(), blob.GetBufferSize()) }
}
