use crate::Decoded;
use gpu::{Error, Gpu, Result};
use std::mem::ManuallyDrop;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::core::Interface;

/// Turns decoded pictures into BGRA of another size, on the GPU.
pub(crate) struct Scaler {
    device: ID3D11VideoDevice,
    context: ID3D11VideoContext1,
    enumerator: ID3D11VideoProcessorEnumerator,
    processor: ID3D11VideoProcessor,
}

impl Scaler {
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
            // The decoder pads pictures to whole blocks. Leave the padding out.
            let picture = windows::Win32::Foundation::RECT {
                right: source.0 as i32,
                bottom: source.1 as i32,
                ..Default::default()
            };
            context.VideoProcessorSetStreamSourceRect(&processor, 0, true, Some(&picture));
            Ok(Self {
                device,
                context,
                enumerator,
                processor,
            })
        }
    }

    pub fn output(&self, texture: &ID3D11Texture2D) -> Result<ID3D11VideoProcessorOutputView> {
        let desc = D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC {
            ViewDimension: D3D11_VPOV_DIMENSION_TEXTURE2D,
            ..Default::default()
        };
        let mut view = None;
        unsafe {
            self.device.CreateVideoProcessorOutputView(
                texture,
                &self.enumerator,
                &desc,
                Some(&mut view),
            )?
        };
        view.ok_or(Error::Unsupported("video output"))
    }

    /// Scales into `output`. This runs on the GPU's video unit, which ordinary queries do not
    /// watch. Copy the result on the same context before waiting for it.
    pub fn run(&self, decoded: &Decoded, output: &ID3D11VideoProcessorOutputView) -> Result<()> {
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
                .VideoProcessorBlt(&self.processor, output, 0, streams);
            ManuallyDrop::drop(&mut stream.pInputSurface);
            Ok(result?)
        }
    }
}

pub(crate) fn bgra_texture(gpu: &Gpu, size: (u32, u32), shared: bool) -> Result<ID3D11Texture2D> {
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
    let mut texture = None;
    unsafe {
        gpu.device
            .CreateTexture2D(&desc, None, Some(&mut texture))?
    };
    texture.ok_or(Error::Unsupported("picture memory"))
}
