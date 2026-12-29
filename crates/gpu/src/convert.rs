use crate::{Error, Gpu, Result};
use std::mem::ManuallyDrop;
use windows::Win32::Graphics::Direct3D::D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::core::Interface;

macro_rules! shader {
    ($name:literal) => {
        include_bytes!(concat!(env!("OUT_DIR"), "/", $name, ".cso"))
    };
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Method {
    /// Two draws, one per plane.
    Pixel,
    /// One compute dispatch that writes both planes.
    Compute,
    /// The driver's own video processor.
    Video,
}

/// An encoder input picture and the views needed to write it.
pub struct Nv12Texture {
    pub texture: ID3D11Texture2D,
    pub width: u32,
    pub height: u32,
    luma: Option<ID3D11RenderTargetView>,
    chroma: Option<ID3D11RenderTargetView>,
    luma_uav: Option<ID3D11UnorderedAccessView>,
    chroma_uav: Option<ID3D11UnorderedAccessView>,
    video_out: Option<ID3D11VideoProcessorOutputView>,
}

#[repr(C)]
#[derive(Clone, Copy, Default, PartialEq)]
struct Params {
    uv_scale: [f32; 2],
    texel: [f32; 2],
    out_size: [u32; 2],
    to_white: f32,
    pad: u32,
}

struct VideoPath {
    device: ID3D11VideoDevice,
    context: ID3D11VideoContext1,
    enumerator: ID3D11VideoProcessorEnumerator,
    processor: ID3D11VideoProcessor,
}

pub struct Converter {
    gpu: Gpu,
    method: Method,
    vertex: ID3D11VertexShader,
    ps_luma: ID3D11PixelShader,
    ps_chroma: ID3D11PixelShader,
    compute: ID3D11ComputeShader,
    sampler: ID3D11SamplerState,
    constants: ID3D11Buffer,
    params: Params,
    to_white: f32,
    video: Option<VideoPath>,
    /// Views of the few textures the capture side cycles through.
    sources: Vec<(ID3D11Texture2D, ID3D11ShaderResourceView)>,
}

impl Converter {
    pub fn new(gpu: &Gpu, method: Method, source: (u32, u32), output: (u32, u32)) -> Result<Self> {
        let device = &gpu.device;
        let (mut vertex, mut ps_luma, mut ps_chroma) = (None, None, None);
        let (mut compute, mut sampler, mut constants) = (None, None, None);
        unsafe {
            device.CreateVertexShader(shader!("vs_fullscreen"), None, Some(&mut vertex))?;
            device.CreatePixelShader(shader!("ps_luma"), None, Some(&mut ps_luma))?;
            device.CreatePixelShader(shader!("ps_chroma"), None, Some(&mut ps_chroma))?;
            device.CreateComputeShader(shader!("cs_nv12"), None, Some(&mut compute))?;
            let desc = D3D11_SAMPLER_DESC {
                Filter: D3D11_FILTER_MIN_MAG_LINEAR_MIP_POINT,
                AddressU: D3D11_TEXTURE_ADDRESS_CLAMP,
                AddressV: D3D11_TEXTURE_ADDRESS_CLAMP,
                AddressW: D3D11_TEXTURE_ADDRESS_CLAMP,
                ComparisonFunc: D3D11_COMPARISON_NEVER,
                MaxLOD: f32::MAX,
                ..Default::default()
            };
            device.CreateSamplerState(&desc, Some(&mut sampler))?;
            let desc = D3D11_BUFFER_DESC {
                ByteWidth: size_of::<Params>() as u32,
                Usage: D3D11_USAGE_DEFAULT,
                BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
                ..Default::default()
            };
            device.CreateBuffer(&desc, None, Some(&mut constants))?;
        }
        let video = match method {
            Method::Video => Some(video_path(gpu, source, output)?),
            _ => None,
        };
        Ok(Self {
            gpu: gpu.clone(),
            method,
            vertex: vertex.expect("vertex shader"),
            ps_luma: ps_luma.expect("luma shader"),
            ps_chroma: ps_chroma.expect("chroma shader"),
            compute: compute.expect("compute shader"),
            sampler: sampler.expect("sampler"),
            constants: constants.expect("constants"),
            params: Params::default(),
            to_white: 0.,
            video,
            sources: Vec::new(),
        })
    }

    /// Creates an output picture this converter can write and the encoder can read.
    pub fn create_output(&self, width: u32, height: u32) -> Result<Nv12Texture> {
        if width % 2 != 0 || height % 2 != 0 {
            return Err(Error::Unsupported("odd video size"));
        }
        let mut bind = D3D11_BIND_RENDER_TARGET;
        if self.method == Method::Compute {
            bind |= D3D11_BIND_UNORDERED_ACCESS;
        }
        let desc = D3D11_TEXTURE2D_DESC {
            Width: width,
            Height: height,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_NV12,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: bind.0 as u32,
            ..Default::default()
        };
        let device = &self.gpu.device;
        let mut texture = None;
        unsafe { device.CreateTexture2D(&desc, None, Some(&mut texture))? };
        let texture: ID3D11Texture2D = texture.expect("texture");
        let mut out = Nv12Texture {
            texture,
            width,
            height,
            luma: None,
            chroma: None,
            luma_uav: None,
            chroma_uav: None,
            video_out: None,
        };
        match self.method {
            Method::Pixel => {
                out.luma = Some(self.target(&out.texture, DXGI_FORMAT_R8_UNORM)?);
                out.chroma = Some(self.target(&out.texture, DXGI_FORMAT_R8G8_UNORM)?);
            }
            Method::Compute => {
                out.luma_uav = Some(self.storage(&out.texture, DXGI_FORMAT_R8_UNORM)?);
                out.chroma_uav = Some(self.storage(&out.texture, DXGI_FORMAT_R8G8_UNORM)?);
            }
            Method::Video => {
                let video = self.video.as_ref().expect("video path");
                let desc = D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC {
                    ViewDimension: D3D11_VPOV_DIMENSION_TEXTURE2D,
                    ..Default::default()
                };
                unsafe {
                    video.device.CreateVideoProcessorOutputView(
                        &out.texture,
                        &video.enumerator,
                        &desc,
                        Some(&mut out.video_out),
                    )?;
                }
            }
        }
        Ok(out)
    }

    fn target(
        &self,
        texture: &ID3D11Texture2D,
        format: DXGI_FORMAT,
    ) -> Result<ID3D11RenderTargetView> {
        let desc = D3D11_RENDER_TARGET_VIEW_DESC {
            Format: format,
            ViewDimension: D3D11_RTV_DIMENSION_TEXTURE2D,
            ..Default::default()
        };
        let mut view = None;
        unsafe {
            self.gpu
                .device
                .CreateRenderTargetView(texture, Some(&desc), Some(&mut view))?
        };
        Ok(view.expect("render target view"))
    }

    fn storage(
        &self,
        texture: &ID3D11Texture2D,
        format: DXGI_FORMAT,
    ) -> Result<ID3D11UnorderedAccessView> {
        let desc = D3D11_UNORDERED_ACCESS_VIEW_DESC {
            Format: format,
            ViewDimension: D3D11_UAV_DIMENSION_TEXTURE2D,
            ..Default::default()
        };
        let mut view = None;
        unsafe {
            self.gpu
                .device
                .CreateUnorderedAccessView(texture, Some(&desc), Some(&mut view))?
        };
        Ok(view.expect("storage view"))
    }

    fn source_view(&mut self, texture: &ID3D11Texture2D) -> Result<ID3D11ShaderResourceView> {
        if let Some((_, view)) = self.sources.iter().find(|(t, _)| t == texture) {
            return Ok(view.clone());
        }
        let mut view = None;
        unsafe {
            self.gpu
                .device
                .CreateShaderResourceView(texture, None, Some(&mut view))?
        };
        let view: ID3D11ShaderResourceView = view.expect("source view");
        if self.sources.len() == 4 {
            self.sources.remove(0);
        }
        self.sources.push((texture.clone(), view.clone()));
        Ok(view)
    }

    /// Pictures come from an HDR screen, as linear light in which 1 is 80 nits. `white` is how
    /// bright Windows shows the white of normal programs, in nits.
    pub fn expect_light(&mut self, white: f32) {
        self.to_white = 80. / white.max(80.);
    }

    /// Sends everything that was queued to the GPU. After that, the sources can be given back.
    pub fn flush(&self) {
        unsafe { self.gpu.context.Flush() };
    }

    /// Forgets cached views, for when the capture side replaces its textures.
    pub fn reset_sources(&mut self) {
        self.sources.clear();
    }

    /// Queues the conversion of the top-left `size` part of `source` into `out`.
    pub fn convert(
        &mut self,
        source: &ID3D11Texture2D,
        size: (u32, u32),
        out: &Nv12Texture,
    ) -> Result<()> {
        if self.method == Method::Video {
            return self.convert_video(source, size, out);
        }
        let mut desc = D3D11_TEXTURE2D_DESC::default();
        unsafe { source.GetDesc(&mut desc) };
        let (tex_w, tex_h) = (desc.Width as f32, desc.Height as f32);
        let params = Params {
            uv_scale: [size.0 as f32 / tex_w, size.1 as f32 / tex_h],
            texel: [1.0 / tex_w, 1.0 / tex_h],
            out_size: [out.width, out.height],
            to_white: self.to_white,
            pad: 0,
        };
        let view = self.source_view(source)?;
        let gpu = self.gpu.clone();
        let _turn = gpu.turn();
        let context = &gpu.context;
        unsafe {
            if params != self.params {
                let data = std::ptr::from_ref(&params).cast();
                context.UpdateSubresource(&self.constants, 0, None, data, 0, 0);
            }
            let constants = [Some(self.constants.clone())];
            let samplers = [Some(self.sampler.clone())];
            let views = [Some(view)];
            if self.method == Method::Pixel {
                context.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
                // Others may have drawn with settings of their own.
                context.OMSetBlendState(None, None, u32::MAX);
                context.OMSetDepthStencilState(None, 0);
                context.RSSetState(None);
                context.VSSetShader(&self.vertex, None);
                context.VSSetConstantBuffers(0, Some(&constants));
                context.PSSetConstantBuffers(0, Some(&constants));
                context.PSSetSamplers(0, Some(&samplers));
                context.PSSetShaderResources(0, Some(&views));
                self.draw(out.luma.as_ref(), &self.ps_luma, out.width, out.height);
                self.draw(
                    out.chroma.as_ref(),
                    &self.ps_chroma,
                    out.width / 2,
                    out.height / 2,
                );
                context.OMSetRenderTargets(None, None);
                context.PSSetShaderResources(0, Some(&[None]));
            } else {
                context.CSSetShader(&self.compute, None);
                context.CSSetConstantBuffers(0, Some(&constants));
                context.CSSetSamplers(0, Some(&samplers));
                context.CSSetShaderResources(0, Some(&views));
                let targets = [out.luma_uav.clone(), out.chroma_uav.clone()];
                context.CSSetUnorderedAccessViews(0, 2, Some(targets.as_ptr()), None);
                context.Dispatch(out.width.div_ceil(16), out.height.div_ceil(16), 1);
                let none = [None, None];
                context.CSSetUnorderedAccessViews(0, 2, Some(none.as_ptr()), None);
                context.CSSetShaderResources(0, Some(&[None]));
            }
        }
        self.params = params;
        Ok(())
    }

    unsafe fn draw(
        &self,
        target: Option<&ID3D11RenderTargetView>,
        shader: &ID3D11PixelShader,
        w: u32,
        h: u32,
    ) {
        let context = &self.gpu.context;
        let viewport = D3D11_VIEWPORT {
            Width: w as f32,
            Height: h as f32,
            MaxDepth: 1.0,
            ..Default::default()
        };
        unsafe {
            context.OMSetRenderTargets(Some(&[target.cloned()]), None);
            context.RSSetViewports(Some(&[viewport]));
            context.PSSetShader(shader, None);
            context.Draw(3, 0);
        }
    }

    fn convert_video(
        &mut self,
        source: &ID3D11Texture2D,
        size: (u32, u32),
        out: &Nv12Texture,
    ) -> Result<()> {
        let video = self.video.as_ref().expect("video path");
        let desc = D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC {
            ViewDimension: D3D11_VPIV_DIMENSION_TEXTURE2D,
            ..Default::default()
        };
        let mut input = None;
        let rect = windows::Win32::Foundation::RECT {
            right: size.0 as i32,
            bottom: size.1 as i32,
            ..Default::default()
        };
        unsafe {
            video.device.CreateVideoProcessorInputView(
                source,
                &video.enumerator,
                &desc,
                Some(&mut input),
            )?;
            video
                .context
                .VideoProcessorSetStreamSourceRect(&video.processor, 0, true, Some(&rect));
            let mut stream = D3D11_VIDEO_PROCESSOR_STREAM {
                Enable: true.into(),
                pInputSurface: ManuallyDrop::new(input),
                ..Default::default()
            };
            let target = out
                .video_out
                .as_ref()
                .ok_or(Error::Unsupported("video output view"))?;
            let result = video.context.VideoProcessorBlt(
                &video.processor,
                target,
                0,
                std::slice::from_ref(&stream),
            );
            ManuallyDrop::drop(&mut stream.pInputSurface);
            result?;
        }
        Ok(())
    }
}

fn video_path(gpu: &Gpu, source: (u32, u32), output: (u32, u32)) -> Result<VideoPath> {
    let device: ID3D11VideoDevice = gpu.device.cast()?;
    let context: ID3D11VideoContext1 = gpu.context.cast()?;
    let rate = DXGI_RATIONAL {
        Numerator: 60,
        Denominator: 1,
    };
    let desc = D3D11_VIDEO_PROCESSOR_CONTENT_DESC {
        InputFrameFormat: D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE,
        InputFrameRate: rate,
        InputWidth: source.0,
        InputHeight: source.1,
        OutputFrameRate: rate,
        OutputWidth: output.0,
        OutputHeight: output.1,
        Usage: D3D11_VIDEO_USAGE_OPTIMAL_SPEED,
    };
    unsafe {
        let enumerator = device.CreateVideoProcessorEnumerator(&desc)?;
        let processor = device.CreateVideoProcessor(&enumerator, 0)?;
        context.VideoProcessorSetStreamAutoProcessingMode(&processor, 0, false);
        context.VideoProcessorSetStreamColorSpace1(
            &processor,
            0,
            DXGI_COLOR_SPACE_RGB_FULL_G22_NONE_P709,
        );
        context.VideoProcessorSetOutputColorSpace1(
            &processor,
            DXGI_COLOR_SPACE_YCBCR_STUDIO_G22_LEFT_P709,
        );
        Ok(VideoPath {
            device,
            context,
            enumerator,
            processor,
        })
    }
}
