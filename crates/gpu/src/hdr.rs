//! Screens that can show more than normal white. Windows then hands out pictures as linear
//! light, in which 1 is 80 nits, and shows normal programs as bright as the user likes.

use windows::Win32::Devices::Display::*;
use windows::Win32::Foundation::ERROR_SUCCESS;
use windows::Win32::Graphics::Dxgi::Common::DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020;
use windows::Win32::Graphics::Dxgi::*;
use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, HMONITOR, MONITORINFOEXW};
use windows::core::Interface;

/// How bright white is if Windows does not say, in nits.
const USUAL: f32 = 200.;

/// How bright a screen shows the white of normal programs, in nits. `None` if HDR is off.
pub fn white_of(monitor: HMONITOR) -> Option<f32> {
    is_on(monitor).then(|| level(monitor).unwrap_or(USUAL))
}

fn is_on(monitor: HMONITOR) -> bool {
    let Ok(factory) =
        (unsafe { CreateDXGIFactory2::<IDXGIFactory1>(DXGI_CREATE_FACTORY_FLAGS(0)) })
    else {
        return false;
    };
    for index in 0.. {
        let Ok(adapter) = (unsafe { factory.EnumAdapters1(index) }) else {
            break;
        };
        for output in 0.. {
            let Ok(output) = (unsafe { adapter.EnumOutputs(output) }) else {
                break;
            };
            let desc = output
                .cast::<IDXGIOutput6>()
                .and_then(|output| unsafe { output.GetDesc1() });
            if let Ok(desc) = desc
                && desc.Monitor == monitor
            {
                return desc.ColorSpace == DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020;
            }
        }
    }
    false
}

/// Finds the level that is set in Windows under "SDR content brightness".
fn level(monitor: HMONITOR) -> Option<f32> {
    unsafe {
        let mut info = MONITORINFOEXW::default();
        info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
        GetMonitorInfoW(monitor, (&raw mut info).cast()).ok().ok()?;
        let (mut paths, mut modes) = (0, 0);
        let flags = QDC_ONLY_ACTIVE_PATHS;
        if GetDisplayConfigBufferSizes(flags, &mut paths, &mut modes) != ERROR_SUCCESS {
            return None;
        }
        let mut path = vec![DISPLAYCONFIG_PATH_INFO::default(); paths as usize];
        let mut mode = vec![DISPLAYCONFIG_MODE_INFO::default(); modes as usize];
        let found = QueryDisplayConfig(
            flags,
            &mut paths,
            path.as_mut_ptr(),
            &mut modes,
            mode.as_mut_ptr(),
            None,
        );
        if found != ERROR_SUCCESS {
            return None;
        }
        for path in &path[..paths as usize] {
            let mut name = DISPLAYCONFIG_SOURCE_DEVICE_NAME {
                header: DISPLAYCONFIG_DEVICE_INFO_HEADER {
                    r#type: DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME,
                    size: size_of::<DISPLAYCONFIG_SOURCE_DEVICE_NAME>() as u32,
                    adapterId: path.sourceInfo.adapterId,
                    id: path.sourceInfo.id,
                },
                ..Default::default()
            };
            if DisplayConfigGetDeviceInfo(&mut name.header) != 0
                || name.viewGdiDeviceName != info.szDevice
            {
                continue;
            }
            let mut white = DISPLAYCONFIG_SDR_WHITE_LEVEL {
                header: DISPLAYCONFIG_DEVICE_INFO_HEADER {
                    r#type: DISPLAYCONFIG_DEVICE_INFO_GET_SDR_WHITE_LEVEL,
                    size: size_of::<DISPLAYCONFIG_SDR_WHITE_LEVEL>() as u32,
                    adapterId: path.targetInfo.adapterId,
                    id: path.targetInfo.id,
                },
                ..Default::default()
            };
            if DisplayConfigGetDeviceInfo(&mut white.header) == 0 && white.SDRWhiteLevel > 0 {
                // 1000 stands for 80 nits.
                return Some(white.SDRWhiteLevel as f32 / 1000. * 80.);
            }
        }
        None
    }
}

/// Turns the bits of a half number into a number.
fn half(bits: u16) -> f32 {
    let sign = if bits >> 15 == 0 { 1. } else { -1. };
    let (power, rest) = (i32::from(bits >> 10 & 31), f32::from(bits & 1023) / 1024.);
    match power {
        0 => sign * rest * 2f32.powi(-14),
        31 => sign * 65_504.,
        _ => sign * (1. + rest) * 2f32.powi(power - 15),
    }
}

/// Turns linear light, four half numbers per pixel, into blue, green, red and nothing with eight
/// bits each. The same as the shader does for video.
pub fn to_visible(light: &[u8], white: f32) -> Vec<u8> {
    let scale = 80. / white.max(80.);
    let mut out = Vec::with_capacity(light.len() / 2);
    for pixel in light.as_chunks::<8>().0 {
        let value = |at: usize| {
            let bits = u16::from_le_bytes([pixel[at * 2], pixel[at * 2 + 1]]);
            (half(bits) * scale).max(0.)
        };
        let mut color = [value(2), value(1), value(0)];
        let most = color.iter().fold(0f32, |a, b| a.max(*b));
        if most > 1. {
            let part = (most.log2() * 0.25).clamp(0., 1.);
            color = color.map(|c| c / most + (1. - c / most) * part);
        }
        out.extend(color.map(|c| {
            let shown = if c <= 0.003_130_8 {
                c * 12.92
            } else {
                1.055 * c.powf(1. / 2.4) - 0.055
            };
            (shown * 255.).round() as u8
        }));
        out.push(255);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_half_numbers() {
        let numbers = [0x0000, 0x3c00, 0x3800, 0x4100, 0xc000, 0x7bff].map(half);
        assert_eq!(numbers, [0., 1., 0.5, 2.5, -2., 65_504.]);
    }

    #[test]
    fn normal_white_stays_white() {
        // White at 200 nits is 2.5 in units of 80.
        let pixel: Vec<u8> = [0x4100u16, 0x4100, 0x4100, 0x3c00]
            .iter()
            .flat_map(|n| n.to_le_bytes())
            .collect();
        assert_eq!(to_visible(&pixel, 200.), [255, 255, 255, 255]);
        // Pure blue at half of that.
        let pixel: Vec<u8> = [0u16, 0, 0x3d00, 0x3c00]
            .iter()
            .flat_map(|n| n.to_le_bytes())
            .collect();
        assert_eq!(to_visible(&pixel, 200.), [188, 0, 0, 255]);
    }

    #[test]
    fn asks_windows_about_the_main_screen() {
        use windows::Win32::Foundation::POINT;
        use windows::Win32::Graphics::Gdi::{MONITOR_DEFAULTTOPRIMARY, MonitorFromPoint};
        let main = unsafe { MonitorFromPoint(POINT::default(), MONITOR_DEFAULTTOPRIMARY) };
        // Whatever the answer is, it has to make sense.
        assert!(white_of(main).is_none_or(|nits| (80. ..=1000.).contains(&nits)));
    }
}
