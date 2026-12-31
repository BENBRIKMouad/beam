//! Words over the picture, drawn with Direct2D.
use crate::gpu::Gpu;
use anyhow::Result;
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_R8G8B8A8_UNORM;
use windows::Win32::Graphics::Dxgi::{IDXGIDevice, IDXGISurface, IDXGISwapChain3};
use windows::core::{Interface, w};

pub struct Text {
    context: ID2D1DeviceContext,
    fonts: IDWriteFactory,
    format: IDWriteTextFormat,
    white: ID2D1SolidColorBrush,
    shade: ID2D1SolidColorBrush,
    overlay: Option<Overlay>,
}

struct Overlay {
    words: String,
    /// How wide the lines may be.
    room: f32,
    layout: IDWriteTextLayout,
    size: DWRITE_TEXT_METRICS,
}

impl Text {
    pub fn new(gpu: &Gpu) -> Result<Self> {
        unsafe {
            let device = D2D1CreateDevice(&gpu.device.cast::<IDXGIDevice>()?, None)?;
            let context = device.CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)?;
            let fonts: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
            let format = fonts.CreateTextFormat(
                w!("Segoe UI"),
                None,
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                15.0,
                w!("en-us"),
            )?;
            // The stats have a tab between a name and its value. All values begin here, behind the longest name.
            format.SetIncrementalTabStop(110.0)?;
            let brush = |r, a| context.CreateSolidColorBrush(&D2D1_COLOR_F { r, g: r, b: r, a }, None);
            Ok(Self { white: brush(1.0, 1.0)?, shade: brush(0.0, 0.65)?, context, fonts, format, overlay: None })
        }
    }

    /// Draws onto this window from now on.
    pub fn on(&self, swap: &IDXGISwapChain3, dpi: f32) -> Result<()> {
        unsafe {
            let surface: IDXGISurface = swap.GetBuffer(0)?;
            self.context.SetTarget(&self.context.CreateBitmapFromDxgiSurface(&surface, None)?);
            self.context.SetDpi(dpi, dpi);
        }
        Ok(())
    }

    /// Lets go of the window, which cannot change size otherwise.
    pub fn release(&self) {
        unsafe { self.context.SetTarget(None) };
    }

    /// A GIF over all of the window, and below its middle a line in large letters and one in small ones.
    pub fn rest(&self, gif: Option<(&[u8], (u32, u32))>, (head, more): &(String, String)) -> Result<()> {
        unsafe {
            let D2D_SIZE_F { width, height } = self.context.GetSize();
            self.context.BeginDraw();
            if let Some((rgba, (w, h))) = gif {
                let format = D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_R8G8B8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED };
                let properties = D2D1_BITMAP_PROPERTIES1 { pixelFormat: format, dpiX: 96.0, dpiY: 96.0, ..Default::default() };
                let size = D2D_SIZE_U { width: w, height: h };
                let bitmap = self.context.CreateBitmap(size, Some(rgba.as_ptr().cast()), w * 4, &properties)?;
                let [left, top, wide, high] = cover((w as f32, h as f32), (width, height));
                let place = D2D_RECT_F { left, top, right: left + wide, bottom: top + high };
                self.context.DrawBitmap(&bitmap, Some(&place), 1.0, D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC, None, None);
            }
            // Smaller in a small window, so that a line fits.
            let scale = (width / 640.0).min(height / 360.0).clamp(0.55, 1.6);
            let line = |words: &str, size: f32| -> Result<(IDWriteTextLayout, f32, f32)> {
                let words: Vec<u16> = words.encode_utf16().collect();
                let layout = self.fonts.CreateTextLayout(&words, &self.format, (width - 32.0).max(80.0), 400.0)?;
                let all = DWRITE_TEXT_RANGE { startPosition: 0, length: words.len() as u32 };
                layout.SetFontSize(size, all)?;
                layout.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER)?;
                let mut metrics = DWRITE_TEXT_METRICS::default();
                layout.GetMetrics(&mut metrics)?;
                Ok((layout, metrics.width, metrics.height))
            };
            let (first, second) = (line(head, 24.0 * scale)?, line(more, 15.0 * scale)?);
            let gap = if more.is_empty() { 0.0 } else { 6.0 * scale };
            let high = first.2 + if more.is_empty() { 0.0 } else { gap + second.2 };
            let wide = first.1.max(second.1);
            let top = (height * 0.76 - high / 2.0).min(height - high - 12.0).max(0.0);
            // So that it can be read on whatever somebody chose.
            let (x, y) = (18.0 * scale, 12.0 * scale);
            let middle = width / 2.0;
            let back = D2D_RECT_F {
                left: middle - wide / 2.0 - x,
                top: top - y,
                right: middle + wide / 2.0 + x,
                bottom: top + high + y,
            };
            let back = D2D1_ROUNDED_RECT { rect: back, radiusX: 10.0 * scale, radiusY: 10.0 * scale };
            self.context.FillRoundedRectangle(&back, &self.shade);
            let left = (width - (width - 32.0).max(80.0)) / 2.0;
            for (layout, y) in [(&first.0, top), (&second.0, top + first.2 + gap)] {
                self.context.DrawTextLayout(
                    windows_numerics::Vector2 { x: left, y },
                    layout,
                    &self.white,
                    D2D1_DRAW_TEXT_OPTIONS_NONE,
                );
            }
            self.context.EndDraw(None, None)?;
        }
        Ok(())
    }

    pub fn draw(&mut self, words: &str) -> Result<()> {
        if words.is_empty() {
            return Ok(());
        }
        unsafe {
            // A line that is too long for the window goes on below.
            let room = (self.context.GetSize().width - 32.0).clamp(80.0, 1200.0);
            let Overlay { layout, size, .. } = match &self.overlay {
                Some(overlay) if overlay.words == words && overlay.room == room => overlay,
                _ => {
                    let wide: Vec<u16> = words.encode_utf16().collect();
                    let layout = self.fonts.CreateTextLayout(&wide, &self.format, room, 400.0)?;
                    let mut size = DWRITE_TEXT_METRICS::default();
                    layout.GetMetrics(&mut size)?;
                    self.overlay.insert(Overlay { words: words.into(), room, layout, size })
                }
            };
            let (x, y) = (16.0, 12.0);
            let back = D2D_RECT_F { left: x - 8.0, top: y - 5.0, right: x + size.width + 8.0, bottom: y + size.height + 6.0 };
            self.context.BeginDraw();
            self.context.FillRectangle(&back, &self.shade);
            self.context.DrawTextLayout(
                windows_numerics::Vector2 { x, y },
                layout,
                &self.white,
                D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT,
            );
            self.context.EndDraw(None, None)?;
        }
        Ok(())
    }
}

/// Where a picture goes: over everything, unless too much of it would be cut off, and then as large as it fits.
fn cover((w, h): (f32, f32), (width, height): (f32, f32)) -> [f32; 4] {
    let (across, down) = (width / w, height / h);
    let most = across.max(down);
    let scale = if most / across.min(down) > 1.4 { across.min(down) } else { most };
    let (w, h) = (w * scale, h * scale);
    [(width - w) / 2.0, (height - h) / 2.0, w, h]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_values_of_the_stats_stand_below_each_other() {
        let text = Text::new(&Gpu::new().unwrap()).unwrap();
        // The longest names in all languages, and a short one.
        for name in [
            "Verzögerung",
            "Connection",
            "Resolution",
            "Frame rate",
            "Fotogramas/s",
            "Tasa de bits",
            "Resolución",
            "Résolution",
            "Delay",
        ] {
            let words: Vec<u16> = format!("{name}\t1").encode_utf16().collect();
            let (mut x, mut y, mut hit) = Default::default();
            unsafe {
                let layout = text.fonts.CreateTextLayout(&words, &text.format, 1200.0, 400.0).unwrap();
                layout.HitTestTextPosition(words.len() as u32 - 1, false, &mut x, &mut y, &mut hit).unwrap();
            }
            assert_eq!(x, 110.0, "{name}");
        }
    }

    #[test]
    fn a_gif_covers_the_window_unless_much_would_be_lost() {
        assert_eq!(cover((16.0, 9.0), (160.0, 90.0)), [0.0, 0.0, 160.0, 90.0]);
        // An ultrawide window cuts off a little above and below.
        assert_eq!(cover((16.0, 9.0), (210.0, 90.0)), [0.0, -14.0625, 210.0, 118.125]);
        // A tall one in a wide window is whole.
        assert_eq!(cover((50.0, 100.0), (160.0, 90.0)), [57.5, 0.0, 45.0, 90.0]);
    }
}
