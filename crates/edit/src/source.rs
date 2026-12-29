//! Pictures from video and image files, ready to be drawn.

use gpu::{Error, Gpu, Result};
use media::{Decoded, VideoReader};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use windows::Win32::Graphics::Direct3D::D3D11_SRV_DIMENSION_TEXTURE2D;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::*;

const MISSING: Error = Error::Unsupported("picture memory");
/// Pictures further ahead than this are reached by jumping instead of decoding everything
/// between. In 100 ns units.
const NEAR: i64 = 12_000_000;
/// Readers that stay open.
const OPEN: usize = 6;

/// One picture of a video: brightness and color as two textures.
pub struct Film {
    texture: ID3D11Texture2D,
    pub luma: ID3D11ShaderResourceView,
    pub chroma: ID3D11ShaderResourceView,
    /// The part of the texture that holds the picture; the decoder pads it.
    pub used: (f32, f32),
}

fn film(gpu: &Gpu, like: &ID3D11Texture2D, size: (u32, u32)) -> Result<Film> {
    let mut desc = D3D11_TEXTURE2D_DESC::default();
    let mut texture = None;
    unsafe {
        like.GetDesc(&mut desc);
        desc.ArraySize = 1;
        desc.BindFlags = D3D11_BIND_SHADER_RESOURCE.0 as u32;
        desc.MiscFlags = 0;
        gpu.device
            .CreateTexture2D(&desc, None, Some(&mut texture))?;
    }
    let texture = texture.ok_or(MISSING)?;
    let view = |format| -> Result<ID3D11ShaderResourceView> {
        let desc = D3D11_SHADER_RESOURCE_VIEW_DESC {
            Format: format,
            ViewDimension: D3D11_SRV_DIMENSION_TEXTURE2D,
            Anonymous: D3D11_SHADER_RESOURCE_VIEW_DESC_0 {
                Texture2D: D3D11_TEX2D_SRV {
                    MostDetailedMip: 0,
                    MipLevels: 1,
                },
            },
        };
        let mut view = None;
        unsafe {
            gpu.device
                .CreateShaderResourceView(&texture, Some(&desc), Some(&mut view))?
        };
        view.ok_or(MISSING)
    };
    Ok(Film {
        luma: view(DXGI_FORMAT_R8_UNORM)?,
        chroma: view(DXGI_FORMAT_R8G8_UNORM)?,
        used: (
            size.0 as f32 / desc.Width as f32,
            size.1 as f32 / desc.Height as f32,
        ),
        texture,
    })
}

/// A video file that is read at changing places.
struct Reel {
    reader: VideoReader,
    next: Option<Decoded>,
    /// The picture that is shown, and when it starts and ends.
    shown: Option<Film>,
    span: (i64, i64),
    /// Pictures of the last second, for playing backwards.
    kept: Vec<(i64, Film)>,
    used: u64,
}

impl Reel {
    fn copy(&self, gpu: &Gpu, decoded: &Decoded, film: &Film) {
        let from = decoded.slice;
        unsafe {
            gpu.context.CopySubresourceRegion(
                &film.texture,
                0,
                0,
                0,
                0,
                &decoded.texture,
                from,
                None,
            );
        }
    }

    fn seek(&mut self, time: i64) -> Result<()> {
        self.reader.seek(time)?;
        self.next = self.reader.read()?;
        Ok(())
    }

    /// Makes `shown` the picture at `time`, in 100 ns units.
    fn go_to(&mut self, gpu: &Gpu, time: i64, backwards: bool) -> Result<()> {
        if self.shown.is_some() && (self.span.0..self.span.1).contains(&time) {
            return Ok(());
        }
        let frame = (10_000_000. / self.reader.fps.max(1.)) as i64;
        if backwards {
            return self.go_back_to(gpu, time, frame);
        }
        self.kept.clear();
        let ahead = self
            .next
            .as_ref()
            .is_some_and(|next| (next.time - frame..next.time + NEAR).contains(&time));
        if !ahead {
            self.seek(time)?;
        }
        let half = frame / 2;
        while let Some(current) = &self.next
            && current.time + half < time
        {
            match self.reader.read()? {
                Some(later) => self.next = Some(later),
                None => break,
            }
        }
        let Some(current) = self.next.take() else {
            // Past the end: the last picture stays.
            return Ok(());
        };
        let size = (self.reader.width, self.reader.height);
        let film = match self.shown.take() {
            Some(film) => film,
            None => film(gpu, &current.texture, size)?,
        };
        self.copy(gpu, &current, &film);
        self.shown = Some(film);
        self.span = (current.time - half, current.time + frame - half);
        self.next = Some(current);
        Ok(())
    }

    /// Decodes from the keyframe before `time` and keeps those pictures, because the next ones
    /// asked for are before this one.
    fn go_back_to(&mut self, gpu: &Gpu, time: i64, frame: i64) -> Result<()> {
        let half = frame / 2;
        let near = |kept: &[(i64, Film)]| {
            kept.iter()
                .rposition(|k| (k.0 - half..k.0 + frame).contains(&time))
        };
        if near(&self.kept).is_none() {
            self.kept.clear();
            self.seek(time)?;
            let size = (self.reader.width, self.reader.height);
            while let Some(current) = self.next.take() {
                if current.time > time + half {
                    break;
                }
                let copy = film(gpu, &current.texture, size)?;
                self.copy(gpu, &current, &copy);
                self.kept.push((current.time, copy));
                self.next = self.reader.read()?;
            }
        }
        if let Some(index) = near(&self.kept).or(self.kept.len().checked_sub(1)) {
            let (at, film) = self.kept.remove(index);
            self.kept.truncate(index);
            self.shown = Some(film);
            self.span = (at - half, at + frame - half);
        }
        Ok(())
    }
}

/// An image file as a texture, with its size.
pub struct Still {
    pub view: ID3D11ShaderResourceView,
    pub size: (u32, u32),
}

/// Everything that is read from files while drawing.
pub struct Sources {
    gpu: Gpu,
    /// One reader per item, so two items of the same file do not fight over it.
    reels: HashMap<(u64, PathBuf), Reel>,
    stills: HashMap<PathBuf, Option<Still>>,
    clock: u64,
}

impl Sources {
    pub fn new(gpu: &Gpu) -> Self {
        Self {
            gpu: gpu.clone(),
            reels: HashMap::new(),
            stills: HashMap::new(),
            clock: 0,
        }
    }

    /// The picture of a video at a file time in microseconds.
    pub fn film(&mut self, item: u64, file: &Path, time: i64, backwards: bool) -> Result<&Film> {
        self.clock += 1;
        let key = (item, file.to_owned());
        if !self.reels.contains_key(&key) {
            if self.reels.len() >= OPEN {
                let oldest = self
                    .reels
                    .iter()
                    .min_by_key(|r| r.1.used)
                    .map(|r| r.0.clone());
                oldest.map(|key| self.reels.remove(&key));
            }
            let reel = Reel {
                reader: VideoReader::open(&self.gpu, file)?,
                next: None,
                shown: None,
                span: (0, 0),
                kept: Vec::new(),
                used: 0,
            };
            self.reels.insert(key.clone(), reel);
        }
        let reel = self.reels.get_mut(&key).ok_or(MISSING)?;
        reel.used = self.clock;
        reel.go_to(&self.gpu, time * 10, backwards)?;
        reel.shown
            .as_ref()
            .ok_or(Error::Unsupported("an empty video"))
    }

    /// Opens a video ahead of time, so that a cut to it does not stutter.
    pub fn prepare(&mut self, item: u64, file: &Path, time: i64) {
        if !self.reels.contains_key(&(item, file.to_owned())) {
            let _ = self.film(item, file, time, false);
        }
    }

    pub fn still(&mut self, file: &Path) -> Option<&Still> {
        if !self.stills.contains_key(file) {
            let still = std::fs::read(file)
                .ok()
                .and_then(|bytes| image::load_from_memory(&bytes).ok())
                .and_then(|picture| self.upload(&picture.into_rgba8()).ok());
            self.stills.insert(file.to_owned(), still);
        }
        self.stills.get(file)?.as_ref()
    }

    fn upload(&self, picture: &image::RgbaImage) -> Result<Still> {
        // The shaders expect colors multiplied with their opacity.
        let pixels: Vec<u8> = picture
            .pixels()
            .flat_map(|p| {
                let [r, g, b, a] = p.0;
                let part = |c: u8| (u16::from(c) * u16::from(a) / 255) as u8;
                [part(r), part(g), part(b), a]
            })
            .collect();
        let size = picture.dimensions();
        let view = texture_of(&self.gpu, size, &pixels)?;
        Ok(Still { view, size })
    }
}

/// A texture filled with RGBA pixels, with smaller versions of itself for drawing it small.
fn texture_of(gpu: &Gpu, size: (u32, u32), pixels: &[u8]) -> Result<ID3D11ShaderResourceView> {
    let desc = D3D11_TEXTURE2D_DESC {
        Width: size.0,
        Height: size.1,
        MipLevels: 0,
        ArraySize: 1,
        Format: DXGI_FORMAT_R8G8B8A8_UNORM,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Usage: D3D11_USAGE_DEFAULT,
        BindFlags: (D3D11_BIND_SHADER_RESOURCE | D3D11_BIND_RENDER_TARGET).0 as u32,
        MiscFlags: D3D11_RESOURCE_MISC_GENERATE_MIPS.0 as u32,
        ..Default::default()
    };
    let (mut texture, mut view) = (None, None);
    unsafe {
        gpu.device
            .CreateTexture2D(&desc, None, Some(&mut texture))?;
        let texture: ID3D11Texture2D = texture.ok_or(MISSING)?;
        let data = pixels.as_ptr().cast();
        gpu.context
            .UpdateSubresource(&texture, 0, None, data, size.0 * 4, 0);
        gpu.device
            .CreateShaderResourceView(&texture, None, Some(&mut view))?;
        let view: ID3D11ShaderResourceView = view.ok_or(MISSING)?;
        gpu.context.GenerateMips(&view);
        Ok(view)
    }
}
