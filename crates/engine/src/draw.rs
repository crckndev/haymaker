//! Draws small pictures without the graphics card: the icon in the taskbar and notes.

use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::Graphics::GdiPlus::*;
use windows::Win32::UI::WindowsAndMessaging::HICON;
use windows::core::PCWSTR;

/// Windows' pictures as letters, on every version since 10.
const SYMBOLS: PCWSTR = windows::core::w!("Segoe MDL2 Assets");
const TEXT: PCWSTR = windows::core::w!("Segoe UI");

pub struct Painter(usize);

impl Painter {
    pub fn start() -> Self {
        let mut token = 0;
        let input = GdiplusStartupInput {
            GdiplusVersion: 1,
            ..Default::default()
        };
        unsafe { GdiplusStartup(&mut token, &input, std::ptr::null_mut()) };
        Self(token)
    }
}

impl Drop for Painter {
    fn drop(&mut self) {
        unsafe { GdiplusShutdown(self.0) };
    }
}

/// A picture with transparency.
pub struct Canvas {
    bitmap: *mut GpBitmap,
    graphics: *mut GpGraphics,
}

const PREMULTIPLIED: i32 = 0x000E_200B;

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

impl Canvas {
    pub fn new(width: i32, height: i32) -> Self {
        let (mut bitmap, mut graphics) = (std::ptr::null_mut(), std::ptr::null_mut());
        unsafe {
            GdipCreateBitmapFromScan0(width, height, 0, PREMULTIPLIED, None, &mut bitmap);
            GdipGetImageGraphicsContext(bitmap.cast(), &mut graphics);
            GdipSetSmoothingMode(graphics, SmoothingModeAntiAlias);
            GdipSetTextRenderingHint(graphics, TextRenderingHintAntiAliasGridFit);
            GdipSetPixelOffsetMode(graphics, PixelOffsetModeHalf);
        }
        Self { bitmap, graphics }
    }

    /// A filled box with round corners. Colors are 0xAARRGGBB.
    pub fn round_box(&self, (x, y, w, h): (f32, f32, f32, f32), corner: f32, color: u32) {
        unsafe {
            let (mut path, mut brush) = (std::ptr::null_mut(), std::ptr::null_mut());
            GdipCreatePath(FillModeAlternate, &mut path);
            let d = (corner * 2.).min(w).min(h);
            GdipAddPathArc(path, x, y, d, d, 180., 90.);
            GdipAddPathArc(path, x + w - d, y, d, d, 270., 90.);
            GdipAddPathArc(path, x + w - d, y + h - d, d, d, 0., 90.);
            GdipAddPathArc(path, x, y + h - d, d, d, 90., 90.);
            GdipClosePathFigure(path);
            GdipCreateSolidFill(color, &mut brush);
            GdipFillPath(self.graphics, brush.cast(), path);
            GdipDeleteBrush(brush.cast());
            GdipDeletePath(path);
        }
    }

    fn letters(
        &self,
        text: &str,
        font: PCWSTR,
        size: f32,
        bold: bool,
        color: u32,
        area: (f32, f32, f32, f32),
        centered: bool,
    ) {
        unsafe {
            let (mut family, mut made, mut brush, mut format) = (
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            );
            GdipCreateFontFamilyFromName(font, std::ptr::null_mut(), &mut family);
            GdipCreateFont(family, size, i32::from(bold), UnitPixel, &mut made);
            GdipCreateSolidFill(color, &mut brush);
            // One line that ends with dots when it is too long.
            GdipCreateStringFormat(StringFormatFlagsNoWrap.0, 0, &mut format);
            GdipSetStringFormatTrimming(format, StringTrimmingEllipsisCharacter);
            GdipSetStringFormatLineAlign(format, StringAlignmentCenter);
            if centered {
                GdipSetStringFormatAlign(format, StringAlignmentCenter);
            }
            let place = RectF {
                X: area.0,
                Y: area.1,
                Width: area.2,
                Height: area.3,
            };
            let text = wide(text);
            GdipDrawString(
                self.graphics,
                PCWSTR(text.as_ptr()),
                -1,
                made,
                &place,
                format,
                brush.cast(),
            );
            GdipDeleteStringFormat(format);
            GdipDeleteBrush(brush.cast());
            GdipDeleteFont(made);
            GdipDeleteFontFamily(family);
        }
    }

    pub fn text(&self, text: &str, size: f32, bold: bool, color: u32, area: (f32, f32, f32, f32)) {
        self.letters(text, TEXT, size, bold, color, area, false);
    }

    pub fn symbol(&self, symbol: &str, size: f32, color: u32, area: (f32, f32, f32, f32)) {
        self.letters(symbol, SYMBOLS, size, false, color, area, true);
    }

    pub fn icon(&self) -> HICON {
        let mut icon = HICON::default();
        unsafe { GdipCreateHICONFromBitmap(self.bitmap, &mut icon) };
        icon
    }

    /// The picture in the form that see-through windows take.
    pub fn to_gdi(&self) -> HBITMAP {
        let mut made = HBITMAP::default();
        unsafe { GdipCreateHBITMAPFromBitmap(self.bitmap, &mut made, 0) };
        made
    }
}

impl Drop for Canvas {
    fn drop(&mut self) {
        unsafe {
            GdipDeleteGraphics(self.graphics);
            GdipDisposeImage(self.bitmap.cast());
        }
    }
}

/// How large things have to be on the screen that a window is on. 1 is normal.
pub fn scale_of(window: HWND) -> f32 {
    let dpi = unsafe { windows::Win32::UI::HiDpi::GetDpiForWindow(window) };
    if dpi == 0 { 1. } else { dpi as f32 / 96. }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    impl Canvas {
        /// The picture as it is, for tests that want to look at it.
        pub fn pixels(&self) -> image::RgbaImage {
            unsafe {
                let (mut width, mut height) = (0, 0);
                GdipGetImageWidth(self.bitmap.cast(), &mut width);
                GdipGetImageHeight(self.bitmap.cast(), &mut height);
                image::RgbaImage::from_fn(width, height, |x, y| {
                    let mut color = 0;
                    GdipBitmapGetPixel(self.bitmap, x as i32, y as i32, &mut color);
                    let [a, r, g, b] = color.to_be_bytes();
                    image::Rgba([r, g, b, a])
                })
            }
        }
    }

    #[test]
    fn draws_boxes_with_round_corners() {
        let _painter = Painter::start();
        let canvas = Canvas::new(40, 40);
        canvas.round_box((0., 0., 40., 40.), 12., 0xffff_0000);
        let picture = canvas.pixels();
        assert_eq!(picture.get_pixel(20, 20).0, [255, 0, 0, 255]);
        assert_eq!(picture.get_pixel(0, 0).0[3], 0, "corners are clear");
        assert!(!canvas.icon().is_invalid());
    }
}
