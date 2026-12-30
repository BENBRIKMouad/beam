//! Moves the light behind every page: how strong it is, and the screen of the first page that anybody sees.
//! What it looks like is up to scene.rs, which draws it below everything that Slint draws.
use crate::light::{Blur, pale, vivid};
use crate::scene::{Room as Drawn, Scene, Screen};
use crate::{MainWindow, Room, Shape, Theme};
use slint::{Color, ComponentHandle, GraphicsAPI, Image, RenderingState, Rgba8Pixel, SharedPixelBuffer};
use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

/// Told of every step of the drawing, and whether the room still moves. For a measurement.
type Noting = Box<dyn FnMut(&RenderingState, bool)>;

thread_local! {
    static NOTING: RefCell<Option<Noting>> = const { RefCell::new(None) };
}

pub fn note(noting: Noting) {
    NOTING.set(Some(noting));
}

/// Goes to where it should be, quickly at first. It can be sent elsewhere on its way.
#[derive(Clone, Copy, Default)]
struct Glide {
    now: f32,
    to: f32,
    speed: f32,
}

impl Glide {
    /// `quick` says how many times it nearly arrives in a second.
    fn step(&mut self, past: f32, quick: f32) -> bool {
        let away = self.now - self.to;
        if away.abs() < 0.0008 && self.speed.abs() < 0.004 {
            (self.now, self.speed) = (self.to, 0.0);
            return false;
        }
        // A spring that does not swing, calculated exactly, so that slow pictures cannot make it jump.
        let pull = quick * 6.6;
        let (lag, fall) = (self.speed + pull * away, (-pull * past).exp());
        self.now = self.to + (away + lag * past) * fall;
        self.speed = (self.speed - pull * lag * past) * fall;
        true
    }

    fn jump(&mut self) {
        (self.now, self.speed) = (self.to, 0.0);
    }
}

#[derive(Default)]
struct Painter {
    shape: Option<Shape>,
    scene: Option<Scene>,
    /// The graphics card has the picture of the screen.
    hangs: bool,
    /// The few colours of that picture, once it was needed.
    blur: Option<Blur>,
    /// The light that it gives: how it is now, how it should be, and whether that is for a dark room.
    light: Option<Blur>,
    to: Blur,
    lit: Option<bool>,
    there: Glide,
    glow: Glide,
    mirror: Glide,
    beams: Glide,
    past: Option<Instant>,
    begun: bool,
}

/// From now on, the room of this window has light.
pub fn connect(window: &MainWindow) {
    let painter = Rc::new(RefCell::new(Painter::default()));
    let room = window.global::<Room>();
    room.set_hello(hello());
    let (weak, shaped) = (window.as_weak(), painter.clone());
    room.on_shape(move |shape| {
        shaped.borrow_mut().shape = Some(shape);
        weak.upgrade().inspect(|w| w.window().request_redraw());
    });
    let weak = window.as_weak();
    let drawing = window.window().set_rendering_notifier(move |state, api| {
        let Some(window) = weak.upgrade() else { return };
        let mut painter = painter.borrow_mut();
        let mut moves = false;
        match state {
            RenderingState::RenderingSetup => {
                let GraphicsAPI::NativeOpenGL { get_proc_address } = api else { return };
                match Scene::new(get_proc_address) {
                    Ok(scene) => painter.scene = Some(scene),
                    Err(e) => {
                        eprintln!("the room has no light: {e:#}");
                        later_flat(&window);
                    }
                }
                // What a window before this one had is gone with it.
                painter.hangs = false;
            }
            RenderingState::BeforeRendering => {
                moves = painter.draw(&window);
                if moves {
                    window.window().request_redraw();
                }
            }
            RenderingState::RenderingTeardown => _ = painter.scene.take().map(Scene::end),
            _ => {}
        }
        drop(painter);
        NOTING.with_borrow_mut(|noting| _ = noting.as_mut().map(|n| n(&state, moves)));
    });
    // Without a graphics card, as in the tests, Slint shows the picture by itself.
    room.set_flat(drawing.is_err());
}

fn later_flat(window: &MainWindow) {
    let weak = window.as_weak();
    slint::Timer::single_shot(Duration::ZERO, move || _ = weak.upgrade().map(|w| w.global::<Room>().set_flat(true)));
}

impl Painter {
    /// Draws everything as it is right now. True if something still moves.
    fn draw(&mut self, window: &MainWindow) -> bool {
        let Some(shape) = self.shape.clone() else { return false };
        let theme = window.global::<Theme>();
        let (dark, still) = (theme.get_dark(), theme.get_still());
        let scale = window.window().scale_factor();
        let size = window.window().size();
        let past = self.past.map_or(0.0, |t| t.elapsed().as_secs_f32().min(0.05));
        self.past = Some(Instant::now());
        if shape.on {
            self.hang(&window.global::<Room>().get_hello());
        }

        // The light goes on in the first moment. On any other page only the glow is left.
        let on = shape.on as u8 as f32;
        self.there.to = on;
        self.glow.to = (if shape.on { 0.40 } else { 0.10 }) * if dark { 1.0 } else { 0.62 };
        self.mirror.to = on * 0.30 * if dark { 1.0 } else { 0.7 };
        // There are words on it.
        self.beams.to = on * 0.34;
        if !self.begun {
            self.begun = true;
            [&mut self.glow, &mut self.mirror].into_iter().for_each(|g| g.now = 0.0);
            [&mut self.there, &mut self.beams].into_iter().for_each(Glide::jump);
        }
        let mut moves = false;
        // Quick enough that nobody has to wait for it.
        for (glide, quick) in [(&mut self.there, 0.8), (&mut self.glow, 0.5), (&mut self.mirror, 0.6), (&mut self.beams, 0.8)] {
            moves |= glide.step(past, quick);
        }
        moves |= shape.on && self.shine(dark, past, still);
        if still {
            [&mut self.there, &mut self.glow, &mut self.mirror, &mut self.beams].into_iter().for_each(Glide::jump);
            moves = false;
        }
        let Some(scene) = &self.scene else { return false };

        // Now everything has its place. From here on, it is in pixels of the screen.
        let (width, height) = (size.width as f32, size.height as f32);
        let (side, base) = (shape.side * scale, (shape.base * scale).round());
        let (wide, high) = (side.round(), (side * 9.0 / 16.0).round());
        let amber = theme.get_turned().clamp(0.0, 1.0);
        let there = self.there.now.clamp(0.0, 1.0);
        let rim = mix(rgb(theme.get_rim()), [0.96, 0.65, 0.14], amber);
        let screen = Screen {
            middle: ((width / 2.0).round(), base - high / 2.0),
            size: (wide, high),
            zoom: 0.90 + 0.10 * there,
            there: there * on,
            line: 2.0 * scale,
            rim,
            light: self.light.clone().unwrap_or_default(),
        };
        // Nobody is there yet, and three beams of light wait for them.
        let (first, pitch, bright) = (width / 2.0 - side * 0.62, side * 0.62, self.beams.now / 0.34);
        let drawn = Drawn {
            size: (width, height),
            scale,
            base,
            wall: rgb(theme.get_wall()),
            floor: rgb(theme.get_floor()),
            dark,
            glow: self.glow.now,
            mirror: self.mirror.now,
            light: self.beams.now,
            reach: height - 110.0 * scale - base,
            half: side * 0.20,
            rays: std::array::from_fn(|n| (first + n as f32 * pitch, bright)),
            amber,
        };
        scene.draw(&drawn, &screen);
        moves
    }

    /// Takes over the picture of the screen, once.
    fn hang(&mut self, picture: &Image) {
        if self.hangs && self.blur.is_some() {
            return;
        }
        let (Some(scene), Some(pixels)) = (&mut self.scene, picture.to_rgba8()) else { return };
        let size = (pixels.width(), pixels.height());
        scene.picture(size, pixels.as_bytes());
        self.blur.get_or_insert_with(|| Blur::of(size, pixels.as_bytes()));
        self.hangs = true;
    }

    /// The light has the colours of the picture that it comes from.
    fn shine(&mut self, dark: bool, past: f32, still: bool) -> bool {
        let Some(blur) = &self.blur else { return false };
        if self.lit != Some(dark) {
            self.to = if dark { vivid(blur) } else { pale(blur) };
            self.lit = Some(dark);
        }
        let part = if still { 1.0 } else { 1.0 - (-past * 7.0).exp() };
        self.light.get_or_insert_with(|| self.to.clone()).follow(&self.to, part)
    }
}

fn mix(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    std::array::from_fn(|n| a[n] + (b[n] - a[n]) * t)
}

fn rgb(color: Color) -> [f32; 3] {
    [color.red(), color.green(), color.blue()].map(|c| c as f32 / 255.0)
}

/// A screen that is only light: white in the middle, and rose towards its edges.
fn hello() -> Image {
    // The tests open thousands of windows, and never look at this.
    let size = if cfg!(test) { (48_u32, 27_u32) } else { (480, 270) };
    let mut rgba = Vec::with_capacity((size.0 * size.1 * 4) as usize);
    for y in 0..size.1 {
        for x in 0..size.0 {
            let (dx, dy) = (x as f32 / size.0 as f32 * 2.0 - 1.0, y as f32 / size.1 as f32 * 2.0 - 1.0);
            let far = ((dx * dx * 0.55 + dy * dy * 0.6).sqrt() - 0.45).clamp(0.0, 1.0) * 1.5;
            let mix = |to: f32| (255.0 + (to - 255.0) * far.min(1.0)) as u8;
            rgba.extend([255, mix(152.0), mix(176.0), 255]);
        }
    }
    Image::from_rgba8(SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(&rgba, size.0, size.1))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_glides_there_without_going_too_far() {
        for past in [0.001, 0.007, 0.05] {
            let mut glide = Glide { now: 0.0, to: 1.0, speed: 0.0 };
            let (mut last, mut turns) = (0.0, 0);
            while glide.step(past, 0.62) {
                assert!(glide.now >= last && glide.now <= 1.0, "{} after {last}", glide.now);
                last = glide.now;
                turns += 1;
            }
            assert_eq!(glide.now, 1.0);
            assert!((0.8..3.2).contains(&(turns as f32 * past)), "{} s", turns as f32 * past);
        }
    }
}
