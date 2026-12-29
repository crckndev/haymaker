use crate::{Error, Result};
use windows::Win32::Foundation::HMODULE;
use windows::Win32::Graphics::Direct3D::{D3D_DRIVER_TYPE_UNKNOWN, D3D_FEATURE_LEVEL_11_0};
use windows::Win32::Graphics::Direct3D10::ID3D10Multithread;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::*;
use windows::Win32::Graphics::Gdi::HMONITOR;
use windows::core::Interface;

#[derive(Clone, Debug)]
pub struct AdapterInfo {
    pub name: String,
    pub vendor_id: u32,
    pub luid: (i32, u32),
}

/// A device on the GPU that drives a given monitor.
#[derive(Clone)]
pub struct Gpu {
    pub device: ID3D11Device,
    pub context: ID3D11DeviceContext,
    pub adapter: AdapterInfo,
    lock: ID3D10Multithread,
}

/// Until this is dropped, no other thread gets to the device.
pub struct Turn(ID3D10Multithread);

impl Drop for Turn {
    fn drop(&mut self) {
        unsafe { self.0.Leave() };
    }
}

impl Gpu {
    /// Drawing takes several steps that share the state of the device. Whoever draws keeps this
    /// until all of them are done. It also stops threads that Windows has started, such as those
    /// that decode video, which would otherwise change that state in between.
    pub fn turn(&self) -> Turn {
        unsafe { self.lock.Enter() };
        Turn(self.lock.clone())
    }

    /// Finds the adapter whose output is `monitor`, so frames never cross between GPUs.
    pub fn for_monitor(monitor: HMONITOR) -> Result<Self> {
        let factory: IDXGIFactory1 = unsafe { CreateDXGIFactory2(DXGI_CREATE_FACTORY_FLAGS(0))? };
        for index in 0.. {
            let Ok(adapter) = (unsafe { factory.EnumAdapters1(index) }) else {
                break;
            };
            for output in 0.. {
                let Ok(output) = (unsafe { adapter.EnumOutputs(output) }) else {
                    break;
                };
                if unsafe { output.GetDesc()? }.Monitor == monitor {
                    return Self::for_adapter(&adapter);
                }
            }
        }
        Err(Error::Unsupported("no GPU drives this monitor"))
    }

    /// Finds a GPU by the id another program or library reports for it.
    pub fn for_luid(luid: (i32, u32)) -> Result<Self> {
        let factory: IDXGIFactory1 = unsafe { CreateDXGIFactory2(DXGI_CREATE_FACTORY_FLAGS(0))? };
        for index in 0.. {
            let Ok(adapter) = (unsafe { factory.EnumAdapters1(index) }) else {
                break;
            };
            let id = unsafe { adapter.GetDesc1()? }.AdapterLuid;
            if (id.HighPart, id.LowPart) == luid {
                return Self::for_adapter(&adapter);
            }
        }
        Err(Error::Unsupported("this GPU is gone"))
    }

    /// Windows' own software renderer, for PCs without a usable GPU and for tests.
    pub fn software() -> Result<Self> {
        let factory: IDXGIFactory4 = unsafe { CreateDXGIFactory2(DXGI_CREATE_FACTORY_FLAGS(0))? };
        Self::for_adapter(&unsafe { factory.EnumWarpAdapter()? })
    }

    pub fn for_adapter(adapter: &IDXGIAdapter1) -> Result<Self> {
        let desc = unsafe { adapter.GetDesc1()? };
        let end = desc
            .Description
            .iter()
            .position(|&c| c == 0)
            .unwrap_or(desc.Description.len());
        let info = AdapterInfo {
            name: String::from_utf16_lossy(&desc.Description[..end]),
            vendor_id: desc.VendorId,
            luid: (desc.AdapterLuid.HighPart, desc.AdapterLuid.LowPart),
        };
        let base = D3D11_CREATE_DEVICE_BGRA_SUPPORT
            | D3D11_CREATE_DEVICE_PREVENT_INTERNAL_THREADING_OPTIMIZATIONS;
        let (mut device, mut context) = (None, None);
        let mut create = |flags| unsafe {
            D3D11CreateDevice(
                adapter,
                D3D_DRIVER_TYPE_UNKNOWN,
                HMODULE::default(),
                flags,
                Some(&[D3D_FEATURE_LEVEL_11_0]),
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut context),
            )
        };
        // Some drivers refuse a device outright when asked for video support they lack.
        create(base | D3D11_CREATE_DEVICE_VIDEO_SUPPORT).or_else(|_| create(base))?;
        let device: ID3D11Device = device.ok_or(Error::Unsupported("no Direct3D 11 device"))?;
        let context: ID3D11DeviceContext =
            context.ok_or(Error::Unsupported("no Direct3D context"))?;
        // The encoder reads finished frames from a second thread.
        let lock: ID3D10Multithread = context.cast()?;
        let _ = unsafe { lock.SetMultithreadProtected(true) };
        Ok(Self {
            device,
            context,
            adapter: info,
            lock,
        })
    }
}
