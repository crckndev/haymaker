use crate::Decoded;
use gpu::{Error, Gpu, Result};
use std::mem::ManuallyDrop;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::IDXGIResource;
use windows::core::Interface;

struct Picture {
    view: ID3D11VideoProcessorOutputView,
    shared: isize,
}

/// A few BGRA pictures that another device on the same GPU can show.
///
/// Each new picture goes into the one shown longest ago, so the one on screen is never
/// written to.
pub struct PictureChain {
    gpu: Gpu,
    device: ID3D11VideoDevice,
    context: ID3D11VideoContext1,
    enumerator: ID3D11VideoProcessorEnumerator,
    processor: ID3D11VideoProcessor,
    pictures: Vec<Picture>,
    next: usize,
    finished: ID3D11Query,
}

impl PictureChain {
    pub fn new(gpu: &Gpu, source: (u32, u32), size: (u32, u32)) -> Result<Self> {
        let device: ID3D11VideoDevice = gpu.device.cast()?;
        let context: ID3D11VideoContext1 = gpu.context.cast()?;
        let rate = DXGI_RATIONAL {
            Numerator: 60,
            Denominator: 1,
        };
        let content = D3D11_VIDEO_PROCESSOR_CONTENT_DESC {
            InputFrameFormat: D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE,
            InputFrameRate: rate,
            InputWidth: source.0,
            InputHeight: source.1,
            OutputFrameRate: rate,
            OutputWidth: size.0,
            OutputHeight: size.1,
            Usage: D3D11_VIDEO_USAGE_PLAYBACK_NORMAL,
        };
        unsafe {
            let enumerator = device.CreateVideoProcessorEnumerator(&content)?;
            let processor = device.CreateVideoProcessor(&enumerator, 0)?;
            context.VideoProcessorSetStreamAutoProcessingMode(&processor, 0, false);
            let video = DXGI_COLOR_SPACE_YCBCR_STUDIO_G22_LEFT_P709;
            context.VideoProcessorSetStreamColorSpace1(&processor, 0, video);
            context.VideoProcessorSetOutputColorSpace1(
                &processor,
                DXGI_COLOR_SPACE_RGB_FULL_G22_NONE_P709,
            );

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
                MiscFlags: D3D11_RESOURCE_MISC_SHARED.0 as u32,
                ..Default::default()
            };
            let mut pictures = Vec::new();
            for _ in 0..3 {
                let (mut texture, mut view) = (None, None);
                gpu.device
                    .CreateTexture2D(&desc, None, Some(&mut texture))?;
                let texture: ID3D11Texture2D =
                    texture.ok_or(Error::Unsupported("shared pictures"))?;
                let output = D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC {
                    ViewDimension: D3D11_VPOV_DIMENSION_TEXTURE2D,
                    ..Default::default()
                };
                device.CreateVideoProcessorOutputView(
                    &texture,
                    &enumerator,
                    &output,
                    Some(&mut view),
                )?;
                let shared = texture.cast::<IDXGIResource>()?.GetSharedHandle()?.0 as isize;
                let view = view.ok_or(Error::Unsupported("shared pictures"))?;
                pictures.push(Picture { view, shared });
            }
            let mut finished = None;
            let desc = D3D11_QUERY_DESC {
                Query: D3D11_QUERY_EVENT,
                MiscFlags: 0,
            };
            gpu.device.CreateQuery(&desc, Some(&mut finished))?;
            let finished = finished.ok_or(Error::Unsupported("GPU queries"))?;
            Ok(Self {
                gpu: gpu.clone(),
                device,
                context,
                enumerator,
                processor,
                pictures,
                next: 0,
                finished,
            })
        }
    }

    /// Converts and scales a decoded picture, and returns its shared handle once it is done.
    pub fn show(&mut self, decoded: &Decoded) -> Result<isize> {
        let picture = &self.pictures[self.next];
        let desc = D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC {
            ViewDimension: D3D11_VPIV_DIMENSION_TEXTURE2D,
            Anonymous: D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC_0 {
                Texture2D: D3D11_TEX2D_VPIV {
                    MipSlice: 0,
                    ArraySlice: decoded.slice,
                },
            },
            ..Default::default()
        };
        let mut input = None;
        unsafe {
            let (texture, enumerator) = (&decoded.texture, &self.enumerator);
            self.device.CreateVideoProcessorInputView(
                texture,
                enumerator,
                &desc,
                Some(&mut input),
            )?;
            let mut stream = D3D11_VIDEO_PROCESSOR_STREAM {
                Enable: true.into(),
                pInputSurface: ManuallyDrop::new(input),
                ..Default::default()
            };
            let streams = std::slice::from_ref(&stream);
            let result = self
                .context
                .VideoProcessorBlt(&self.processor, &picture.view, 0, streams);
            ManuallyDrop::drop(&mut stream.pInputSurface);
            result?;
            // The other device must not read the picture before the GPU has finished it.
            self.gpu.context.End(&self.finished);
            self.gpu.context.Flush();
            let mut done = 0u32;
            while done == 0 {
                self.gpu
                    .context
                    .GetData(&self.finished, Some((&raw mut done).cast()), 4, 0)?;
                if done == 0 {
                    std::thread::sleep(std::time::Duration::from_micros(500));
                }
            }
        }
        self.next = (self.next + 1) % self.pictures.len();
        Ok(picture.shared)
    }
}
