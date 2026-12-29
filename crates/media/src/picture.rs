use crate::Decoded;
use crate::scale::{Scaler, bgra_texture};
use gpu::{Error, Gpu, Result};
use std::time::Duration;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::IDXGIResource;
use windows::core::Interface;

struct Picture {
    texture: ID3D11Texture2D,
    shared: isize,
}

/// A few BGRA pictures that another device on the same GPU can show.
///
/// Each new picture goes into the one shown longest ago, so the one on screen is never
/// written to.
pub struct PictureChain {
    gpu: Gpu,
    scaler: Scaler,
    scaled: ID3D11Texture2D,
    view: ID3D11VideoProcessorOutputView,
    pictures: Vec<Picture>,
    next: usize,
    finished: ID3D11Query,
}

impl PictureChain {
    pub fn new(gpu: &Gpu, source: (u32, u32), size: (u32, u32)) -> Result<Self> {
        let scaler = Scaler::new(gpu, source, size)?;
        let scaled = bgra_texture(gpu, size, false)?;
        let view = scaler.output(&scaled)?;
        let mut pictures = Vec::new();
        for _ in 0..3 {
            let texture = bgra_texture(gpu, size, true)?;
            let shared = unsafe { texture.cast::<IDXGIResource>()?.GetSharedHandle()? }.0 as isize;
            pictures.push(Picture { texture, shared });
        }
        let mut finished = None;
        let desc = D3D11_QUERY_DESC {
            Query: D3D11_QUERY_EVENT,
            MiscFlags: 0,
        };
        unsafe { gpu.device.CreateQuery(&desc, Some(&mut finished))? };
        let finished = finished.ok_or(Error::Unsupported("GPU queries"))?;
        Ok(Self {
            gpu: gpu.clone(),
            scaler,
            scaled,
            view,
            pictures,
            next: 0,
            finished,
        })
    }

    /// Converts and scales a decoded picture, and returns its shared handle once it is done.
    pub fn show(&mut self, decoded: &Decoded) -> Result<isize> {
        let picture = &self.pictures[self.next];
        self.scaler.run(decoded, &self.view)?;
        // The other device must not read the picture before the GPU has finished it.
        let context = &self.gpu.context;
        let mut done = 0u32;
        unsafe {
            context.CopyResource(&picture.texture, &self.scaled);
            context.End(&self.finished);
            context.Flush();
            while done == 0 {
                context.GetData(&self.finished, Some((&raw mut done).cast()), 4, 0)?;
                if done == 0 {
                    std::thread::sleep(Duration::from_micros(500));
                }
            }
        }
        self.next = (self.next + 1) % self.pictures.len();
        Ok(picture.shared)
    }

    /// Converts and scales a decoded picture and brings it back to normal memory.
    pub fn read(&mut self, decoded: &Decoded) -> Result<image::RgbaImage> {
        self.scaler.run(decoded, &self.view)?;
        let (mut desc, mut copy) = (D3D11_TEXTURE2D_DESC::default(), None);
        unsafe {
            self.scaled.GetDesc(&mut desc);
            desc.Usage = D3D11_USAGE_STAGING;
            desc.BindFlags = 0;
            desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
            self.gpu
                .device
                .CreateTexture2D(&desc, None, Some(&mut copy))?;
            let copy = copy.ok_or(Error::Unsupported("picture memory"))?;
            let context = &self.gpu.context;
            context.CopyResource(&copy, &self.scaled);
            let mut map = D3D11_MAPPED_SUBRESOURCE::default();
            context.Map(&copy, 0, D3D11_MAP_READ, 0, Some(&mut map))?;
            let mut pixels = Vec::with_capacity((desc.Width * desc.Height * 4) as usize);
            for y in 0..desc.Height {
                let line = map.pData.cast::<u8>().add((y * map.RowPitch) as usize);
                let line = std::slice::from_raw_parts(line, desc.Width as usize * 4);
                pixels.extend(
                    line.as_chunks::<4>()
                        .0
                        .iter()
                        .flat_map(|&[b, g, r, _]| [r, g, b, 255]),
                );
            }
            context.Unmap(&copy, 0);
            image::RgbaImage::from_raw(desc.Width, desc.Height, pixels)
                .ok_or(Error::Unsupported("picture memory"))
        }
    }
}
