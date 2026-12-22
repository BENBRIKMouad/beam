//! Words over the picture, drawn with Direct2D.
use crate::gpu::Gpu;
use anyhow::Result;
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::Graphics::Dxgi::{IDXGIDevice, IDXGISurface, IDXGISwapChain3};
use windows::core::{Interface, w};

pub struct Text {
    context: ID2D1DeviceContext,
    fonts: IDWriteFactory,
    format: IDWriteTextFormat,
    white: ID2D1SolidColorBrush,
    shade: ID2D1SolidColorBrush,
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
            let brush = |r, a| context.CreateSolidColorBrush(&D2D1_COLOR_F { r, g: r, b: r, a }, None);
            Ok(Self { white: brush(1.0, 1.0)?, shade: brush(0.0, 0.65)?, context, fonts, format })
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

    pub fn draw(&self, words: &str) -> Result<()> {
        if words.is_empty() {
            return Ok(());
        }
        let words: Vec<u16> = words.encode_utf16().collect();
        unsafe {
            let layout = self.fonts.CreateTextLayout(&words, &self.format, 1200.0, 400.0)?;
            let mut size = DWRITE_TEXT_METRICS::default();
            layout.GetMetrics(&mut size)?;
            let (x, y) = (16.0, 12.0);
            let back = D2D_RECT_F { left: x - 8.0, top: y - 5.0, right: x + size.width + 8.0, bottom: y + size.height + 6.0 };
            self.context.BeginDraw();
            self.context.FillRectangle(&back, &self.shade);
            self.context.DrawTextLayout(windows_numerics::Vector2 { x, y }, &layout, &self.white, D2D1_DRAW_TEXT_OPTIONS_NONE);
            self.context.EndDraw(None, None)?;
        }
        Ok(())
    }
}
