//! Images whose pixels the application keeps in shared textures of its own, such as video.
//!
//! The application paints an ordinary image and names a texture to use for it. Everything the
//! renderer can do with an image, like rounded corners, clipping and opacity, then works for
//! video too.

use anyhow::{Context, Result};
use gpui::{
    AtlasTextureId, AtlasTextureKind, AtlasTile, Bounds, DevicePixels, ImageId, Point, Size, TileId,
};
use parking_lot::Mutex;
use std::collections::HashMap;
use windows::Win32::Foundation::HANDLE;
use windows::Win32::Graphics::Direct3D11::{
    D3D11_TEXTURE2D_DESC, ID3D11Device, ID3D11ShaderResourceView, ID3D11Texture2D,
};
use windows::Win32::Graphics::Dxgi::IDXGIDevice;
use windows::core::Interface;

/// Texture numbers from here on belong to the application. The atlas never gets this far.
const FIRST: u32 = 1 << 30;

/// More than a player rotates through, so none is opened twice.
const KEPT: usize = 4;

struct Opened {
    handle: isize,
    view: ID3D11ShaderResourceView,
    size: Size<DevicePixels>,
}

#[derive(Default)]
struct External {
    /// Every texture the application has used for this image. Players rotate through a few.
    opened: Vec<Opened>,
    current: usize,
}

#[derive(Default)]
struct State {
    device: Option<ID3D11Device>,
    images: HashMap<u32, External>,
}

static STATE: Mutex<Option<State>> = Mutex::new(None);

pub(crate) fn device_changed(device: &ID3D11Device) {
    let mut state = STATE.lock();
    let state = state.get_or_insert_default();
    state.device = Some(device.clone());
    // Textures of a lost device cannot be drawn any more.
    state.images.clear();
}

/// Identifies the GPU that draws the windows. Shared textures have to live on the same one.
pub fn adapter_luid() -> Option<(i32, u32)> {
    let device = STATE.lock().as_ref()?.device.clone()?;
    let desc = unsafe { device.cast::<IDXGIDevice>().ok()?.GetAdapter().ok()?.GetDesc().ok()? };
    Some((desc.AdapterLuid.HighPart, desc.AdapterLuid.LowPart))
}

/// Draws a shared BGRA texture wherever `image` is painted, until it is replaced or cleared.
///
/// The window still decides when to redraw.
pub fn set_external_image(image: ImageId, shared_texture: isize) -> Result<()> {
    let mut state = STATE.lock();
    let state = state.get_or_insert_default();
    let device = state.device.as_ref().context("no graphics device yet")?;
    let external = state.images.entry(image.0 as u32).or_default();
    if let Some(index) = external.opened.iter().position(|o| o.handle == shared_texture) {
        external.current = index;
        return Ok(());
    }
    let mut texture: Option<ID3D11Texture2D> = None;
    let mut desc = D3D11_TEXTURE2D_DESC::default();
    let mut view = None;
    unsafe {
        device.OpenSharedResource(HANDLE(shared_texture as *mut _), &mut texture)?;
        let texture = texture.context("shared texture")?;
        texture.GetDesc(&mut desc);
        device.CreateShaderResourceView(&texture, None, Some(&mut view))?;
    }
    let size = Size {
        width: DevicePixels(desc.Width as i32),
        height: DevicePixels(desc.Height as i32),
    };
    let view = view.context("view of a shared texture")?;
    // A player that changes its picture size comes back with new textures. Let go of old ones.
    if external.opened.len() >= KEPT {
        external.opened.remove(0);
    }
    external.opened.push(Opened { handle: shared_texture, view, size });
    external.current = external.opened.len() - 1;
    Ok(())
}

/// Forgets the textures and goes back to the image's own pixels.
pub fn clear_external_image(image: ImageId) {
    if let Some(state) = STATE.lock().as_mut() {
        state.images.remove(&(image.0 as u32));
    }
}

pub(crate) fn tile(image: ImageId) -> Option<AtlasTile> {
    let state = STATE.lock();
    let external = state.as_ref()?.images.get(&(image.0 as u32))?;
    let size = external.opened.get(external.current)?.size;
    Some(AtlasTile {
        texture_id: AtlasTextureId {
            index: FIRST + image.0 as u32,
            kind: AtlasTextureKind::Polychrome,
        },
        tile_id: TileId(0),
        padding: 0,
        bounds: Bounds { origin: Point::default(), size },
    })
}

/// `None` when `id` belongs to the atlas. `Some(None)` when the image has been cleared.
pub(crate) fn view(id: AtlasTextureId) -> Option<Option<ID3D11ShaderResourceView>> {
    let image = id.index.checked_sub(FIRST)?;
    let state = STATE.lock();
    let external = state.as_ref().and_then(|s| s.images.get(&image));
    Some(external.and_then(|e| Some(e.opened.get(e.current)?.view.clone())))
}
