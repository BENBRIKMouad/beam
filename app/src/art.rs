//! Made-up pictures for the demo, so that no real screen has to be shown anywhere.
use slint::{Image, Rgba8Pixel, SharedPixelBuffer};

type Colour = [f32; 3];

fn hex(c: u32) -> Colour {
    [(c >> 16 & 255) as f32, (c >> 8 & 255) as f32, (c & 255) as f32]
}

fn mix(a: Colour, b: Colour, t: f32) -> Colour {
    let t = t.clamp(0.0, 1.0);
    [0, 1, 2].map(|i| a[i] + (b[i] - a[i]) * t)
}

fn paint(w: u32, h: u32, colour: impl Fn(f32, f32) -> Colour) -> Image {
    let mut buffer = SharedPixelBuffer::<Rgba8Pixel>::new(w, h);
    let k = h as f32;
    for (i, pixel) in buffer.make_mut_slice().iter_mut().enumerate() {
        // Four looks at each pixel, for smooth edges.
        let (x, y) = ((i as u32 % w) as f32, (i as u32 / w) as f32);
        let mut sum = [0.0; 3];
        for (dx, dy) in [(0.25, 0.25), (0.75, 0.25), (0.25, 0.75), (0.75, 0.75)] {
            let c = colour((x + dx) / k, (y + dy) / k);
            sum = [0, 1, 2].map(|i| sum[i] + c[i] / 4.0);
        }
        *pixel = Rgba8Pixel::new(sum[0] as u8, sum[1] as u8, sum[2] as u8, 255);
    }
    Image::from_rgba8(buffer)
}

/// Heights between 0 and 1 are measured from the top.
fn in_box(x: f32, y: f32, l: f32, t: f32, w: f32, h: f32) -> bool {
    x >= l && x < l + w && y >= t && y < t + h
}

/// A game: an evening over a mountain lake, with a glider and a few signs.
pub fn game(w: u32, h: u32) -> Image {
    let wide = w as f32 / h as f32;
    let ridge = |x: f32, seed: f32, rough: f32| {
        let mut height = 0.0;
        for i in 1..6 {
            let f = i as f32 * 1.9;
            height += ((x * f + seed * f).sin() + 0.5 * (x * f * 2.7 + seed).sin()) / f;
        }
        height * rough
    };
    paint(w, h, move |x, y| {
        let sky = |y: f32| mix(mix(hex(0x16324f), hex(0xd9775a), y * 1.7), hex(0xf6c98a), (y - 0.38) * 5.0);
        let sun = ((x - wide * 0.66).powi(2) + (y - 0.4).powi(2)).sqrt();
        let land = |x: f32, y: f32| {
            let mut c = sky(y);
            if sun < 0.075 {
                c = hex(0xfff0cf);
            }
            for (seed, base, rough, near) in
                [(1.3, 0.44, 0.10, 0xa8604f_u32), (4.1, 0.50, 0.13, 0x6e4350), (7.7, 0.57, 0.09, 0x3b2f45)]
            {
                if y > base - ridge(x, seed, rough) {
                    c = hex(near);
                }
            }
            c
        };
        let mut c = if y < 0.64 {
            land(x, y)
        } else {
            // The lake shows it upside down, broken up by waves.
            let wave = (y * 260.0 + (x * 9.0).sin() * 2.0).sin() * 0.012 * (y - 0.6) * 4.0;
            mix(land(x + wave, 1.28 - y), hex(0x142235), 0.35 + (y - 0.64))
        };
        if y > 0.93 - ridge(x, 2.2, 0.05) {
            c = hex(0x0f1420);
        }
        // The glider.
        let (gx, gy) = (x - wide * 0.4, y - 0.47);
        if gy > -0.05 + gx.abs() * 0.42 && gy < -0.005 + gx.abs() * 0.18 && gx.abs() < 0.19 {
            c = if gx < 0.0 { hex(0xf4f1ea) } else { hex(0xd5cfc4) };
        }
        // What games write over their picture.
        if in_box(x, y, 0.05, 0.06, 0.36, 0.018) {
            c = if x < 0.29 { hex(0xf4f1ea) } else { mix(c, hex(0), 0.45) };
        }
        let map = ((x - wide + 0.14).powi(2) + (y - 0.14).powi(2)).sqrt();
        if map < 0.09 {
            c = if map > 0.084 { hex(0xf4f1ea) } else { mix(c, hex(0x0f1420), 0.6) };
        }
        c
    })
}

/// A program with text in it.
pub fn text(w: u32, h: u32, paper: u32, ink: u32, accent: u32, side: bool) -> Image {
    paint(w, h, move |x, y| {
        let mut c = hex(paper);
        let start = if side { 0.42 } else { 0.12 };
        if side && x < 0.34 {
            c = mix(hex(paper), hex(ink), 0.07);
        }
        if y < 0.09 {
            return mix(hex(paper), hex(ink), 0.13);
        }
        let row = ((y - 0.16) / 0.062).floor();
        let within = (y - 0.16) / 0.062 - row;
        let long = |n: f32| 0.35 + 0.65 * ((n * 12.9898).sin() * 43758.547).fract().abs();
        if (0.0..13.0).contains(&row) && (0.25..0.6).contains(&within) {
            let blank = row as i32 % 5 == 4;
            if x > start && x < start + long(row + 1.0) * 1.05 && !blank {
                c = if row == 0.0 { hex(accent) } else { mix(hex(paper), hex(ink), 0.55) };
            }
            if side && x > 0.05 && x < 0.05 + long(row + 20.0) * 0.22 {
                c = mix(hex(paper), hex(ink), 0.4);
            }
        }
        c
    })
}

/// A page with pictures on it.
pub fn page(w: u32, h: u32) -> Image {
    let wide = w as f32 / h as f32;
    paint(w, h, move |x, y| {
        if y < 0.1 {
            return if in_box(x, y, 0.25, 0.03, wide - 0.5, 0.045) { hex(0xffffff) } else { hex(0xdfe3e6) };
        }
        let (column, row) = (((x - 0.08) / 0.54).floor(), ((y - 0.17) / 0.42).floor());
        let (inx, iny) = ((x - 0.08) - column * 0.54, (y - 0.17) - row * 0.42);
        if (0.0..3.0).contains(&column) && (0.0..2.0).contains(&row) && inx < 0.48 {
            let tone = [0x5f8f86, 0xc98a5b, 0x7a86a8, 0xb9a15c, 0x8b6f7d, 0x5c7d5a][(column + row * 3.0) as usize];
            if iny < 0.27 {
                let hill = 0.17 - 0.05 * (inx * 11.0 + column * 2.0 + row).sin();
                return if iny > hill { hex(tone) } else { mix(hex(tone), hex(0xffffff), 0.55) };
            }
            if in_box(inx, iny, 0.0, 0.3, 0.32, 0.022) {
                return hex(0x4b5257);
            }
        }
        hex(0xf7f8f8)
    })
}

/// A whole monitor, with windows and a taskbar.
pub fn desktop(w: u32, h: u32, light: bool) -> Image {
    let wide = w as f32 / h as f32;
    let (back, bar) = if light { (0x8fb0b8, 0xe9eef0) } else { (0x263744, 0x11181e) };
    paint(w, h, move |x, y| {
        if y > 0.93 {
            let dot = ((x - wide / 2.0) / 0.06 + 3.0).floor();
            let near = (((x - wide / 2.0) / 0.06).fract().abs() - 0.5).abs() < 0.25 && (y - 0.965).abs() < 0.016;
            return if (0.0..6.0).contains(&dot) && near { hex(0x7f98a3) } else { hex(bar) };
        }
        if in_box(x, y, wide * 0.08, 0.12, wide * 0.42, 0.62) {
            return if y < 0.18 { hex(0x2d2d33) } else { hex(0x1b1b1f) };
        }
        if in_box(x, y, wide * 0.55, 0.22, wide * 0.36, 0.5) {
            return if y < 0.28 { hex(0xd9dde0) } else { hex(0xf7f8f8) };
        }
        mix(hex(back), hex(0x0f1420), (y - x * 0.15).max(0.0) * 0.5)
    })
}
