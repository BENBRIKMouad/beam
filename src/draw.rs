//! Words over the picture, drawn with Direct2D.
use crate::gpu::Gpu;
use crate::viewer::{Stats, Words};
use anyhow::Result;
use std::f32::consts::TAU;
use std::sync::Arc;
use std::time::Instant;
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_R8G8B8A8_UNORM;
use windows::Win32::Graphics::Dxgi::{IDXGIDevice, IDXGISurface, IDXGISwapChain3};
use windows::core::{Interface, w};
use windows_numerics::{Matrix3x2, Vector2};

pub struct Text {
    context: ID2D1DeviceContext,
    fonts: IDWriteFactory,
    format: IDWriteTextFormat,
    tabular: IDWriteTypography,
    round_stroke: ID2D1StrokeStyle,
    spinner_arc: ID2D1PathGeometry,
    started: Instant,
    white: ID2D1SolidColorBrush,
    shade: ID2D1SolidColorBrush,
    overlay: Option<Overlay>,
    tint: ID2D1SolidColorBrush,
    panel: Option<Panel>,
}

struct Panel {
    stats: Arc<Stats>,
    width: f32,
    height: f32,
    divider: f32,
    before_y: Option<f32>,
    route_center_y: f32,
    labels: Vec<(IDWriteTextLayout, Vector2, D2D1_COLOR_F)>,
}

struct Run {
    layout: IDWriteTextLayout,
    width: f32,
    height: f32,
    baseline: f32,
}

const fn color(r: u8, g: u8, b: u8, a: u8) -> D2D1_COLOR_F {
    D2D1_COLOR_F { r: r as f32 / 255., g: g as f32 / 255., b: b as f32 / 255., a: a as f32 / 255. }
}

const BG: D2D1_COLOR_F = color(20, 21, 23, 224);
const BORDER: D2D1_COLOR_F = color(255, 255, 255, 31);
const RULE: D2D1_COLOR_F = color(255, 255, 255, 23);
const WHITE: D2D1_COLOR_F = color(241, 241, 243, 255);
const TIMES: D2D1_COLOR_F = color(140, 144, 153, 255);
const FPS_UNIT: D2D1_COLOR_F = color(200, 203, 211, 255);
const MUTED: D2D1_COLOR_F = color(196, 199, 206, 255);
const UNIT: D2D1_COLOR_F = color(168, 171, 178, 255);
const ROUTE_SWITCH: D2D1_COLOR_F = color(184, 188, 196, 255);
const DASH: D2D1_COLOR_F = color(124, 128, 138, 255);
const DOT_SEP: D2D1_COLOR_F = color(255, 255, 255, 77);
const GREEN: D2D1_COLOR_F = color(74, 222, 128, 255);
const AMBER: D2D1_COLOR_F = color(245, 165, 36, 255);
const WARN: D2D1_COLOR_F = color(247, 184, 85, 255);
const WARN_UNIT: D2D1_COLOR_F = color(247, 184, 85, 209);
const HIGH: D2D1_COLOR_F = color(253, 164, 175, 255);
const HIGH_UNIT: D2D1_COLOR_F = color(253, 164, 175, 209);
const TRACK: D2D1_COLOR_F = color(184, 188, 196, 68);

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
            let tabular = fonts.CreateTypography()?;
            tabular.AddFontFeature(DWRITE_FONT_FEATURE { nameTag: DWRITE_FONT_FEATURE_TAG_TABULAR_FIGURES, parameter: 1 })?;
            let factory = context.GetFactory()?;
            let round_stroke = factory.CreateStrokeStyle(
                &D2D1_STROKE_STYLE_PROPERTIES {
                    startCap: D2D1_CAP_STYLE_ROUND,
                    endCap: D2D1_CAP_STYLE_ROUND,
                    lineJoin: D2D1_LINE_JOIN_ROUND,
                    ..Default::default()
                },
                None,
            )?;
            let spinner_arc = factory.CreatePathGeometry()?;
            let sink = spinner_arc.Open()?;
            sink.BeginFigure(Vector2 { x: 0.0, y: -4.0 }, D2D1_FIGURE_BEGIN_HOLLOW);
            sink.AddArc(&D2D1_ARC_SEGMENT {
                point: Vector2 { x: 4.0, y: 0.0 },
                size: D2D_SIZE_F { width: 4.0, height: 4.0 },
                rotationAngle: 0.0,
                sweepDirection: D2D1_SWEEP_DIRECTION_CLOCKWISE,
                arcSize: D2D1_ARC_SIZE_SMALL,
            });
            sink.EndFigure(D2D1_FIGURE_END_OPEN);
            sink.Close()?;
            let brush = |r, a| context.CreateSolidColorBrush(&D2D1_COLOR_F { r, g: r, b: r, a }, None);
            Ok(Self {
                white: brush(1.0, 1.0)?,
                shade: brush(0.0, 0.65)?,
                tint: brush(1.0, 1.0)?,
                context,
                fonts,
                format,
                tabular,
                round_stroke,
                spinner_arc,
                started: Instant::now(),
                overlay: None,
                panel: None,
            })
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

    fn measure(&self, value: &str, size: f32, weight: DWRITE_FONT_WEIGHT) -> Result<Run> {
        let wide: Vec<_> = value.encode_utf16().collect();
        unsafe {
            let layout = self.fonts.CreateTextLayout(&wide, &self.format, 1200.0, 100.0)?;
            let all = DWRITE_TEXT_RANGE { startPosition: 0, length: wide.len() as u32 };
            layout.SetFontSize(size, all)?;
            layout.SetFontWeight(weight, all)?;
            layout.SetTypography(&self.tabular, all)?;
            let mut metrics = DWRITE_TEXT_METRICS::default();
            layout.GetMetrics(&mut metrics)?;
            let mut line = DWRITE_LINE_METRICS::default();
            let mut count = 0;
            layout.GetLineMetrics(Some(std::slice::from_mut(&mut line)), &mut count)?;
            Ok(Run { layout, width: metrics.width.ceil(), height: metrics.height, baseline: line.baseline })
        }
    }

    fn panel(&self, stats: &Arc<Stats>) -> Result<Panel> {
        let pad_x = 14.;
        let top_y = 10.;

        // Row 1 left: resolution ("1280" "×" "720")
        let mut size_runs = Vec::with_capacity(3);
        let size_w;
        let top_h;
        let top_base;
        if let Some((w_part, h_part)) = stats.size.split_once(" × ") {
            let a = self.measure(w_part, 16., DWRITE_FONT_WEIGHT_SEMI_BOLD)?;
            let x_sep = self.measure("×", 15., DWRITE_FONT_WEIGHT_REGULAR)?;
            let b = self.measure(h_part, 16., DWRITE_FONT_WEIGHT_SEMI_BOLD)?;
            top_h = a.height.max(b.height);
            top_base = a.baseline;
            let mut cursor = 0.;
            size_runs.push((a.layout, cursor, 0., WHITE));
            cursor += a.width + 3.;
            size_runs.push((x_sep.layout, cursor, top_base - x_sep.baseline, TIMES));
            cursor += x_sep.width + 3.;
            size_runs.push((b.layout, cursor, top_base - b.baseline, WHITE));
            size_w = cursor + b.width;
        } else {
            let r = self.measure(&stats.size, 16., DWRITE_FONT_WEIGHT_SEMI_BOLD)?;
            size_w = r.width;
            top_h = r.height;
            top_base = r.baseline;
            size_runs.push((r.layout, 0., 0., WHITE));
        }

        // Row 1 right: frame rate ("60" + "fps", same scale, no box)
        let mut fps_runs = Vec::with_capacity(2);
        let fps_w;
        if let Some((num, unit)) = stats.fps.rsplit_once(' ') {
            let n = self.measure(num, 16., DWRITE_FONT_WEIGHT_SEMI_BOLD)?;
            let u = self.measure(unit, 14., DWRITE_FONT_WEIGHT_MEDIUM)?;
            fps_runs.push((n.layout, 0., top_base - n.baseline, WHITE));
            fps_runs.push((u.layout, n.width + 4., top_base - u.baseline, FPS_UNIT));
            fps_w = n.width + 4. + u.width;
        } else {
            let r = self.measure(&stats.fps, 16., DWRITE_FONT_WEIGHT_SEMI_BOLD)?;
            fps_w = r.width;
            fps_runs.push((r.layout, 0., top_base - r.baseline, WHITE));
        }

        // Optional Row 2: downscale ("↘ Down from 1920 × 1080")
        let mut before_run = None;
        let mut before_w = 0.;
        let mut before_y = None;
        let mut after_top = top_y + top_h;
        if !stats.before.is_empty() {
            let b = self.measure(&stats.before, 12., DWRITE_FONT_WEIGHT_MEDIUM)?;
            let y = after_top + 3.;
            before_y = Some(y + b.height / 2.);
            before_w = 16. + b.width; // 11px icon + 5px gap
            after_top = y + b.height;
            before_run = Some((b.layout, y));
        }

        let divider = (after_top + 8.).round();
        let row_y = divider + 8.;

        // Row 3 left: route status
        let (route_weight, route_color) = match stats.relayed {
            Some(_) => (DWRITE_FONT_WEIGHT_SEMI_BOLD, WHITE),
            None => (DWRITE_FONT_WEIGHT_MEDIUM, ROUTE_SWITCH),
        };
        let route = self.measure(&stats.route, 12., route_weight)?;
        let route_x = pad_x + 15.; // 9px indicator slot + 6px gap
        let row_base = route.baseline;
        let route_center_y = row_y + route.height / 2.;

        // Row 3 right: delay · bitrate (right-aligned as a group)
        let mut right_runs = Vec::with_capacity(5);
        let mut cursor = 0.;
        let (delay_weight, delay_color, delay_unit_color) = match stats.delay_ms {
            Some(ms) if ms > 250 => (DWRITE_FONT_WEIGHT_SEMI_BOLD, HIGH, HIGH_UNIT),
            Some(ms) if ms > 100 => (DWRITE_FONT_WEIGHT_SEMI_BOLD, WARN, WARN_UNIT),
            Some(_) => (DWRITE_FONT_WEIGHT_MEDIUM, MUTED, UNIT),
            None => (DWRITE_FONT_WEIGHT_MEDIUM, DASH, DASH),
        };
        if let Some((val, unit)) = stats.delay.rsplit_once(' ') {
            let v = self.measure(val, 12., delay_weight)?;
            let u = self.measure(unit, 11., DWRITE_FONT_WEIGHT_MEDIUM)?;
            right_runs.push((v.layout, cursor, row_base - v.baseline, delay_color));
            cursor += v.width + 3.;
            right_runs.push((u.layout, cursor, row_base - u.baseline, delay_unit_color));
            cursor += u.width;
        } else {
            let v = self.measure(&stats.delay, 12., delay_weight)?;
            right_runs.push((v.layout, cursor, row_base - v.baseline, delay_color));
            cursor += v.width;
        }

        let sep = self.measure("·", 12., DWRITE_FONT_WEIGHT_SEMI_BOLD)?;
        cursor += 6.;
        right_runs.push((sep.layout, cursor, row_base - sep.baseline, DOT_SEP));
        cursor += sep.width + 6.;

        if let Some((val, unit)) = stats.rate.rsplit_once(' ') {
            let v = self.measure(val, 12., DWRITE_FONT_WEIGHT_MEDIUM)?;
            let u = self.measure(unit, 11., DWRITE_FONT_WEIGHT_MEDIUM)?;
            right_runs.push((v.layout, cursor, row_base - v.baseline, MUTED));
            cursor += v.width + 3.;
            right_runs.push((u.layout, cursor, row_base - u.baseline, UNIT));
            cursor += u.width;
        } else {
            let v = self.measure(&stats.rate, 12., DWRITE_FONT_WEIGHT_MEDIUM)?;
            right_runs.push((v.layout, cursor, row_base - v.baseline, MUTED));
            cursor += v.width;
        }
        let right_w = cursor;

        let width = 248_f32
            .max(pad_x + size_w + 20. + fps_w + pad_x)
            .max(pad_x + before_w + pad_x)
            .max(route_x + route.width + 14. + right_w + pad_x);
        let height = (row_y + route.height + 10.).ceil();

        let mut labels = Vec::with_capacity(12);
        for (layout, dx, dy, ink) in size_runs {
            labels.push((layout, Vector2 { x: pad_x + dx, y: top_y + dy }, ink));
        }
        let fps_x = width - pad_x - fps_w;
        for (layout, dx, dy, ink) in fps_runs {
            labels.push((layout, Vector2 { x: fps_x + dx, y: top_y + dy }, ink));
        }
        if let Some((layout, y)) = before_run {
            labels.push((layout, Vector2 { x: pad_x + 16., y }, WARN));
        }
        labels.push((route.layout, Vector2 { x: route_x, y: row_y }, route_color));
        let right_x = width - pad_x - right_w;
        for (layout, dx, dy, ink) in right_runs {
            labels.push((layout, Vector2 { x: right_x + dx, y: row_y + dy }, ink));
        }

        Ok(Panel { stats: stats.clone(), width, height, divider, before_y, route_center_y, labels })
    }

    pub fn draw(&mut self, words: &Words) -> Result<()> {
        let mut top = 12.;
        if !words.text.is_empty() {
            top += self.notice(&words.text)? + 14.;
        }
        let Some(stats) = &words.stats else { return Ok(()) };
        if self.panel.as_ref().is_none_or(|p| p.stats != *stats) {
            self.panel = Some(self.panel(stats)?);
        }
        let panel = self.panel.as_ref().unwrap();
        let (width, height) = (panel.width, panel.height);
        let ctx = &self.context;
        unsafe {
            let room = ctx.GetSize();
            let scale = ((room.width - 24.) / width).min((room.height - top - 8.) / height).min(1.);
            if scale <= 0. {
                return Ok(());
            }
            let base = Matrix3x2::scale(scale, scale) * Matrix3x2::translation(12., top);
            ctx.BeginDraw();
            ctx.SetTransform(&base);

            // Card fill + subtle 1px edge border so it stays distinct on dark video.
            let rect = D2D_RECT_F { left: 0., top: 0., right: width, bottom: height };
            self.tint.SetColor(&BG);
            ctx.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect, radiusX: 10., radiusY: 10. }, &self.tint);
            let rim = D2D_RECT_F { left: 0.5, top: 0.5, right: width - 0.5, bottom: height - 0.5 };
            self.tint.SetColor(&BORDER);
            ctx.DrawRoundedRectangle(&D2D1_ROUNDED_RECT { rect: rim, radiusX: 9.5, radiusY: 9.5 }, &self.tint, 1.0, None);

            // Optional downscale vector arrow (↘)
            if let Some(cy) = panel.before_y {
                self.tint.SetColor(&WARN);
                let (x0, y0) = (15.5, cy - 3.5);
                let (x1, y1) = (22.0, cy + 3.0);
                ctx.DrawLine(Vector2 { x: x0, y: y0 }, Vector2 { x: x1, y: y1 }, &self.tint, 1.4, &self.round_stroke);
                ctx.DrawLine(Vector2 { x: x1, y: y1 - 4.0 }, Vector2 { x: x1, y: y1 }, &self.tint, 1.4, &self.round_stroke);
                ctx.DrawLine(Vector2 { x: x1 - 4.0, y: y1 }, Vector2 { x: x1, y: y1 }, &self.tint, 1.4, &self.round_stroke);
            }

            // Hairline divider
            let y = panel.divider;
            self.tint.SetColor(&RULE);
            ctx.FillRectangle(&D2D_RECT_F { left: 14., right: width - 14., top: y, bottom: y + 1. }, &self.tint);

            // Route status indicator (solid dot for Direct/Relay, ring + arc for Switching)
            let point = Vector2 { x: 18.5, y: panel.route_center_y };
            match stats.relayed {
                Some(false) => {
                    self.tint.SetColor(&GREEN);
                    ctx.FillEllipse(&D2D1_ELLIPSE { point, radiusX: 3.5, radiusY: 3.5 }, &self.tint);
                }
                Some(true) => {
                    self.tint.SetColor(&AMBER);
                    ctx.FillEllipse(&D2D1_ELLIPSE { point, radiusX: 3.5, radiusY: 3.5 }, &self.tint);
                }
                None => {
                    self.tint.SetColor(&TRACK);
                    ctx.DrawEllipse(&D2D1_ELLIPSE { point, radiusX: 4.0, radiusY: 4.0 }, &self.tint, 1.5, None);
                    let angle = if crate::viewer::moves() { (self.started.elapsed().as_secs_f32() * TAU) % TAU } else { 0.0 };
                    let (s, c) = angle.sin_cos();
                    let spin = Matrix3x2 { m11: c, m12: s, m21: -s, m22: c, m31: point.x, m32: point.y } * base;
                    ctx.SetTransform(&spin);
                    self.tint.SetColor(&FPS_UNIT);
                    ctx.DrawGeometry(&self.spinner_arc, &self.tint, 1.5, &self.round_stroke);
                    ctx.SetTransform(&base);
                }
            }

            for (layout, at, ink) in &panel.labels {
                self.tint.SetColor(ink);
                ctx.DrawTextLayout(*at, layout, &self.tint, D2D1_DRAW_TEXT_OPTIONS_NONE);
            }
            ctx.SetTransform(&Matrix3x2::identity());
            ctx.EndDraw(None, None)?;
        }
        Ok(())
    }

    fn notice(&mut self, words: &str) -> Result<f32> {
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
            Ok(size.height)
        }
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
    fn stats_rows_fit_the_panel_with_and_without_a_previous_size() {
        let mut text = Text::new(&Gpu::new().unwrap()).unwrap();
        let cases = [
            ("", Some(false), "Direct", "≈ 36 ms", Some(36)),
            ("Down from 5120 × 2160", Some(true), "Relais", "≈ 148 ms", Some(148)),
            ("Down from 5120 × 2160", Some(true), "Relais", "≈ 1234 ms", Some(1234)),
            ("", None, "Switching…", "—", None),
            ("Down from 1920 × 1080", None, "Changement…", "—", None),
        ];
        for (before, relayed, route, delay, delay_ms) in cases {
            let stats = Arc::new(Stats {
                size: "3440 × 1440".into(),
                fps: "120 fps".into(),
                before: before.into(),
                relayed,
                route: route.into(),
                delay: delay.into(),
                delay_ms,
                rate: "123.4 Mbit/s".into(),
            });
            let words = Words { text: String::new(), stats: Some(stats) };
            for (width, height) in [(480, 135), (200, 84)] {
                let props = D2D1_BITMAP_PROPERTIES1 {
                    pixelFormat: D2D1_PIXEL_FORMAT {
                        format: DXGI_FORMAT_R8G8B8A8_UNORM,
                        alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                    },
                    bitmapOptions: D2D1_BITMAP_OPTIONS_TARGET,
                    ..Default::default()
                };
                unsafe {
                    let bitmap = text.context.CreateBitmap(D2D_SIZE_U { width, height }, None, 0, &props).unwrap();
                    text.context.SetTarget(&bitmap);
                }
                text.draw(&words).unwrap();
            }
            let panel = text.panel.take().unwrap();
            assert_eq!(panel.before_y.is_some(), !before.is_empty());
            assert!(panel.width >= 248.);
            let mut last = (0., 0.);
            for (layout, at, _) in panel.labels {
                let mut size = DWRITE_TEXT_METRICS::default();
                unsafe { layout.GetMetrics(&mut size).unwrap() };
                assert_eq!(size.lineCount, 1);
                assert!(at.x + size.width <= panel.width - 14. + 1.);
                if (at.y - last.0).abs() < 4. {
                    assert!(at.x >= last.1 + 1.5, "overlap on same row: {} < {}", at.x, last.1);
                }
                last = (at.y, at.x + size.width);
            }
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
