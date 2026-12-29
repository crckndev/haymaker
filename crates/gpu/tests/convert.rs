//! Converts known colors with every method and compares them with the BT.709 formula, on the
//! first GPU and on Windows' software renderer. Build machines only have the second one.

use gpu::{Converter, Gpu, Method, Nv12Texture};
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::*;

const SIZE: u32 = 128;
/// Red, green, blue, one color per quarter of the picture.
const COLORS: [[u8; 3]; 4] = [[255, 0, 0], [0, 255, 0], [10, 60, 250], [128, 128, 128]];

fn first_gpu() -> Gpu {
    let factory: IDXGIFactory1 =
        unsafe { CreateDXGIFactory2(DXGI_CREATE_FACTORY_FLAGS(0)).unwrap() };
    Gpu::for_adapter(&unsafe { factory.EnumAdapters1(0).unwrap() }).unwrap()
}

fn quarter(x: u32, y: u32) -> usize {
    usize::from(x >= SIZE / 2) + 2 * usize::from(y >= SIZE / 2)
}

fn test_picture(gpu: &Gpu) -> ID3D11Texture2D {
    let mut pixels = Vec::new();
    for y in 0..SIZE {
        for x in 0..SIZE {
            let [r, g, b] = COLORS[quarter(x, y)];
            pixels.extend([b, g, r, 255]);
        }
    }
    let desc = D3D11_TEXTURE2D_DESC {
        Width: SIZE,
        Height: SIZE,
        MipLevels: 1,
        ArraySize: 1,
        Format: DXGI_FORMAT_B8G8R8A8_UNORM,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        BindFlags: (D3D11_BIND_SHADER_RESOURCE | D3D11_BIND_RENDER_TARGET).0 as u32,
        ..Default::default()
    };
    let data = D3D11_SUBRESOURCE_DATA {
        pSysMem: pixels.as_ptr().cast(),
        SysMemPitch: SIZE * 4,
        ..Default::default()
    };
    let mut texture = None;
    unsafe {
        gpu.device
            .CreateTexture2D(&desc, Some(&data), Some(&mut texture))
            .unwrap()
    };
    texture.unwrap()
}

/// Returns luma, blue and red difference in the middle of each quarter.
fn read_back(gpu: &Gpu, picture: &Nv12Texture) -> [[u8; 3]; 4] {
    let mut desc = D3D11_TEXTURE2D_DESC::default();
    unsafe { picture.texture.GetDesc(&mut desc) };
    desc.Usage = D3D11_USAGE_STAGING;
    desc.BindFlags = 0;
    desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
    let mut staging = None;
    let mut map = D3D11_MAPPED_SUBRESOURCE::default();
    let bytes = unsafe {
        gpu.device
            .CreateTexture2D(&desc, None, Some(&mut staging))
            .unwrap();
        let staging: ID3D11Texture2D = staging.unwrap();
        gpu.context.CopyResource(&staging, &picture.texture);
        gpu.context
            .Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut map))
            .unwrap();
        let length = (map.RowPitch * SIZE * 3 / 2) as usize;
        let bytes = std::slice::from_raw_parts(map.pData.cast::<u8>(), length).to_vec();
        gpu.context.Unmap(&staging, 0);
        bytes
    };
    let pitch = map.RowPitch as usize;
    let at = |x: usize, y: usize| {
        let chroma = pitch * SIZE as usize + y / 2 * pitch + (x & !1);
        [bytes[y * pitch + x], bytes[chroma], bytes[chroma + 1]]
    };
    let (near, far) = (SIZE as usize / 4, SIZE as usize * 3 / 4);
    [at(near, near), at(far, near), at(near, far), at(far, far)]
}

fn expected([r, g, b]: [u8; 3]) -> [f64; 3] {
    let [r, g, b] = [r, g, b].map(|v| f64::from(v) / 255.0);
    let luma = 0.2126 * r + 0.7152 * g + 0.0722 * b;
    [
        16.0 + 219.0 * luma,
        128.0 + 224.0 * (b - luma) / 1.8556,
        128.0 + 224.0 * (r - luma) / 1.5748,
    ]
}

fn check(method: Method) {
    check_on(&first_gpu(), method);
    check_on(&Gpu::software().unwrap(), method);
}

fn check_on(gpu: &Gpu, method: Method) {
    let name = &gpu.adapter.name;
    let source = test_picture(gpu);
    let mut converter = match Converter::new(gpu, method, (SIZE, SIZE), (SIZE, SIZE)) {
        Ok(converter) => converter,
        Err(error) => return println!("{method:?} skipped on {name}: {error}"),
    };
    let picture = match converter.create_output(SIZE, SIZE) {
        Ok(picture) => picture,
        Err(error) => return println!("{method:?} skipped on {name}: {error}"),
    };
    converter.convert(&source, (SIZE, SIZE), &picture).unwrap();
    for (color, actual) in COLORS.into_iter().zip(read_back(gpu, &picture)) {
        for (wanted, got) in expected(color).into_iter().zip(actual) {
            let off = (wanted - f64::from(got)).abs();
            assert!(
                off <= 1.5,
                "{method:?}, color {color:?}: wanted {:.1?}, got {actual:?}",
                expected(color)
            );
        }
    }
    println!("{method:?} matches on {name}");
}

#[test]
fn pixel_shader_colors() {
    check(Method::Pixel);
}

#[test]
fn compute_shader_colors() {
    check(Method::Compute);
}

#[test]
fn video_processor_colors() {
    check(Method::Video);
}

/// The bits of a half number, for values that it can hold well.
fn half(value: f32) -> u16 {
    let bits = value.to_bits();
    let power = (bits >> 23 & 255) as i32 - 127 + 15;
    if power <= 0 {
        return 0;
    }
    let rounded = ((bits >> 12 & 0x7ff) + 1) >> 1;
    ((power as u32) << 10) as u16 + rounded as u16
}

/// The same colors as linear light, the way an HDR screen shows them when normal white has
/// `white` nits.
fn light_picture(gpu: &Gpu, white: f32) -> ID3D11Texture2D {
    let light = |value: u8| {
        let v = f32::from(value) / 255.;
        let linear = if v <= 0.04045 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        };
        half(linear * white / 80.)
    };
    let mut pixels: Vec<u16> = Vec::new();
    for y in 0..SIZE {
        for x in 0..SIZE {
            pixels.extend(COLORS[quarter(x, y)].map(light));
            pixels.push(half(1.));
        }
    }
    let desc = D3D11_TEXTURE2D_DESC {
        Width: SIZE,
        Height: SIZE,
        MipLevels: 1,
        ArraySize: 1,
        Format: DXGI_FORMAT_R16G16B16A16_FLOAT,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
        ..Default::default()
    };
    let data = D3D11_SUBRESOURCE_DATA {
        pSysMem: pixels.as_ptr().cast(),
        SysMemPitch: SIZE * 8,
        ..Default::default()
    };
    let mut texture = None;
    unsafe {
        gpu.device
            .CreateTexture2D(&desc, Some(&data), Some(&mut texture))
            .unwrap()
    };
    texture.unwrap()
}

#[test]
fn an_hdr_screen_gives_the_same_colors() {
    for gpu in [first_gpu(), Gpu::software().unwrap()] {
        for white in [80., 200., 480.] {
            let source = light_picture(&gpu, white);
            let whole = (SIZE, SIZE);
            let mut converter = Converter::new(&gpu, Method::Pixel, whole, whole).unwrap();
            converter.expect_light(white);
            let Ok(picture) = converter.create_output(SIZE, SIZE) else {
                continue;
            };
            converter.convert(&source, whole, &picture).unwrap();
            for (color, actual) in COLORS.into_iter().zip(read_back(&gpu, &picture)) {
                for (wanted, got) in expected(color).into_iter().zip(actual) {
                    let off = (wanted - f64::from(got)).abs();
                    assert!(off < 1.6, "{color:?} at {white} nits: {wanted} and {got}");
                }
            }
        }
    }
}
