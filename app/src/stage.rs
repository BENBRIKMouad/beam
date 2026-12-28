//! Moves everything in the room: which windows stand beside each other, how bright the light is, and who gets it.
//! What it looks like is up to scene.rs, which draws it below everything that Slint draws.
use crate::light::{Blur, pale, vivid};
use crate::scene::{Card, Eye, PEOPLE, Room as Drawn, Scene};
use crate::{Both, Is, MainWindow, Page, Room, Shape, Theme};
use slint::{Color, ComponentHandle, GraphicsAPI, Image, Model, RenderingState, Rgba8Pixel, SharedPixelBuffer};
use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

/// So many windows can be seen on each side of the chosen one.
const BESIDE: i32 = 2;
/// How long it takes until the light has reached somebody.
const COMES: f32 = 0.6;
/// The first page has a screen of its own, which is only light.
const HELLO: &str = "hello";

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
    fn at(value: f32) -> Self {
        Self { now: value, to: value, speed: 0.0 }
    }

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

/// A window that hangs in the room, or that is just leaving it.
struct Hung {
    key: String,
    /// Its number in the row.
    place: f32,
    there: Glide,
    /// The mouse is on it.
    near: Glide,
    shown: Option<Image>,
    blur: Blur,
    /// The light that it gives: how it is now, how it should be, and whether that is for a dark room.
    light: Option<Blur>,
    to: Blur,
    lit: Option<bool>,
    /// Width by height.
    shape: f32,
}

#[derive(Default)]
struct Painter {
    shape: Option<Shape>,
    scene: Option<Scene>,
    hung: Vec<Hung>,
    /// Which place in the row is in the middle.
    at: Glide,
    /// The light of the last one in the middle. A little of it stays when nothing hangs there.
    last: Blur,
    glow: Glide,
    mirror: Glide,
    light: Glide,
    /// 1 on the wall of a share, where nothing hangs beside the screen.
    alone: Glide,
    /// A short flash, when something new is shown.
    flash: Glide,
    eye: [Glide; 2],
    rays: Vec<(f32, f32)>,
    was_live: bool,
    was_shown: i32,
    /// What was chosen before the share began. It stays where it is then.
    names: [String; 2],
    past: Option<Instant>,
    begun: bool,
}

/// From now on, the room of this window has light.
pub fn connect(window: &MainWindow) {
    let painter = Rc::new(RefCell::new(Painter::default()));
    let room = window.global::<Room>();
    room.set_hello(hello());
    let act = {
        let (weak, painter) = (window.as_weak(), painter.clone());
        move |shape: Option<Shape>| {
            if shape.is_some() {
                painter.borrow_mut().shape = shape;
            }
            weak.upgrade().inspect(|w| w.window().request_redraw());
        }
    };
    let look = act.clone();
    room.on_look(move || look(None));
    room.on_shape(move |shape| act(Some(shape)));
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
                // Whatever was shown in a window before this one is gone with it.
                painter.hung.iter_mut().for_each(|h| h.shown = None);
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

/// What hangs there: its name, its picture, and its place in the row.
struct Wanted {
    key: String,
    picture: Image,
    place: i32,
}

impl Painter {
    /// What should hang there now, and which place is in the middle.
    fn wanted(&mut self, window: &MainWindow, shape: &Shape) -> (Vec<Wanted>, i32) {
        let page = window.get_page();
        let room = window.global::<Room>();
        if page == Page::Welcome {
            return (vec![Wanted { key: HELLO.into(), picture: room.get_hello(), place: 0 }], 0);
        }
        let both = window.global::<Both>();
        if page == Page::Sharing {
            let shown = both.get_shown().clamp(1, 2) - 1;
            for (name, own) in self.names.iter_mut().zip(["first", "second"]) {
                if name.is_empty() {
                    *name = own.into();
                }
            }
            let mut all = vec![Wanted { key: self.names[shown as usize].clone(), picture: shape.picture.clone(), place: shown }];
            if both.get_there() {
                let other = 1 - shown;
                all.push(Wanted { key: self.names[other as usize].clone(), picture: both.get_other().picture, place: other });
            }
            return (all, shown);
        }
        if page != Page::Home {
            return (Vec::new(), self.at.to as i32);
        }
        let (windows, monitors) = (window.get_windows(), window.get_monitors());
        let count = windows.row_count() as i32;
        let source = |n: i32| {
            let row = |n: i32| usize::try_from(n).ok();
            if n < count { windows.row_data(row(n)?) } else { monitors.row_data(row(n - count)?) }
        };
        let (chosen, second) = (window.get_chosen(), both.get_second());
        let mut all = Vec::new();
        self.names = Default::default();
        for place in chosen - BESIDE..=chosen + BESIDE {
            // The second of two things is right beside the first one, wherever it is in the list.
            let from = match place - chosen {
                0 => chosen,
                1 if second >= 0 => second,
                _ if second >= 0 && place == second => continue,
                _ => place,
            };
            let Some(found) = (chosen >= 0).then(|| source(from)).flatten() else { continue };
            let sharp = place == chosen && room.get_sharp_id() == found.id && room.get_sharp().size().width > 0;
            let picture = if sharp { room.get_sharp() } else { found.picture };
            if place == chosen {
                self.names[0] = found.id.to_string();
            } else if from == second {
                self.names[1] = found.id.to_string();
            }
            all.push(Wanted { key: found.id.to_string(), picture, place });
        }
        if all.is_empty() {
            all.push(Wanted { key: "nothing".into(), picture: Image::default(), place: 0 });
            return (all, 0);
        }
        (all, chosen)
    }

    /// Takes over what is new. The pictures go to the graphics card only when they are others, and one at a time, so that
    /// nothing gets stuck meanwhile. True if some of them still have to.
    fn hang(&mut self, mut wanted: Vec<Wanted>, middle: i32, still: bool) -> bool {
        wanted.sort_by_key(|w| (w.place - middle).abs());
        let (mut taken, mut waits) = (false, false);
        // If the same one is in the middle under another number, the whole row moves along with it.
        let chosen = wanted.iter().find(|w| w.place == middle);
        if let Some(old) = chosen.and_then(|c| self.hung.iter().find(|h| h.key == c.key && h.there.to > 0.0)) {
            let by = middle as f32 - old.place;
            // During a share, the two swap their places, and that can be seen.
            if by != 0.0 && !self.was_live {
                self.at.now += by;
                self.hung.iter_mut().for_each(|h| h.place += by);
            }
        }
        // From one far end to the other, only the last part of the way is worth seeing.
        self.at.to = middle as f32;
        self.at.now = self.at.now.clamp(self.at.to - 1.6, self.at.to + 1.6);
        for old in &mut self.hung {
            if !wanted.iter().any(|w| w.key == old.key) {
                old.there.to = 0.0;
            }
        }
        for new in wanted {
            let place = new.place as f32;
            let hung = match self.hung.iter().position(|h| h.key == new.key) {
                Some(n) => &mut self.hung[n],
                None => {
                    let shape = 16.0 / 9.0;
                    self.hung.push(Hung {
                        key: new.key,
                        place,
                        there: Glide::at(0.0),
                        near: Glide::at(0.0),
                        shown: None,
                        blur: Blur::default(),
                        light: None,
                        to: Blur::default(),
                        lit: None,
                        shape,
                    });
                    self.hung.last_mut().expect("just added")
                }
            };
            (hung.place, hung.there.to) = (place, 1.0);
            if hung.shown.as_ref() != Some(&new.picture) {
                if taken && !still {
                    waits = true;
                    continue;
                }
                taken = true;
                if let (Some(scene), Some(pixels)) = (&mut self.scene, new.picture.to_rgba8()) {
                    let size = (pixels.width(), pixels.height());
                    scene.picture(&hung.key, size, pixels.as_bytes());
                    hung.blur = Blur::of(size, pixels.as_bytes());
                    hung.shape = size.0.max(1) as f32 / size.1.max(1) as f32;
                }
                hung.shown = Some(new.picture);
                hung.lit = None;
            }
        }
        if still {
            self.at.jump();
            self.hung.iter_mut().for_each(|h| h.there.jump());
        }
        let scene = &mut self.scene;
        self.hung.retain(|h| {
            let stays = h.there.to > 0.0 || h.there.now > 0.01;
            if !stays && let Some(scene) = scene {
                scene.forget(&h.key);
            }
            stays
        });
        waits
    }

    /// Draws everything as it is right now. True if something still moves.
    fn draw(&mut self, window: &MainWindow) -> bool {
        let Some(shape) = self.shape.clone() else { return false };
        let (room, theme) = (window.global::<Room>(), window.global::<Theme>());
        let (dark, paused, still, live) = (theme.get_dark(), theme.get_paused(), theme.get_still(), shape.live);
        let scale = window.window().scale_factor();
        let size = window.window().size();
        let past = self.past.map_or(0.0, |t| t.elapsed().as_secs_f32().min(0.05));
        self.past = Some(Instant::now());

        let shown = window.global::<Both>().get_shown();
        if (live && !self.was_live) || (live && shown != self.was_shown) {
            self.flash.now = if still || !self.begun { 0.0 } else { 1.0 };
        }
        let (wanted, middle) = self.wanted(window, &shape);
        let waits = self.hang(wanted, middle, still || !self.begun);
        (self.was_live, self.was_shown) = (live, shown);

        // The light goes on in the first moment, and then follows what is on the screen.
        self.glow.to = match () {
            _ if !shape.on => 0.10,
            _ if paused => 0.20,
            _ if live => 0.66,
            _ if shape.bright => 0.40,
            _ => 0.34,
        } * if dark { 1.0 } else { 0.62 };
        self.mirror.to = match () {
            _ if !shape.on => 0.0,
            _ if paused => 0.34,
            _ if live => 0.62,
            _ if shape.bright => 0.30,
            _ => 0.55,
        } * if dark { 1.0 } else { 0.7 };
        self.light.to = match () {
            _ if !shape.on => 0.0,
            _ if paused => 0.50,
            // There are words on it.
            _ if shape.bright => 0.34,
            _ if dark => 0.95,
            _ => 0.75,
        };
        self.alone.to = live as u8 as f32;
        // Whoever looks from the left sees a little more of what is on the right.
        let eye = if live || !shape.on { (0.0, 0.0) } else { (shape.mouse_x - 0.5, shape.mouse_y - 0.5) };
        (self.eye[0].to, self.eye[1].to) = eye;
        for hung in &mut self.hung {
            hung.near.to = (hung.place - self.at.to == shape.near as f32 && shape.near != 0) as u8 as f32;
        }
        let begins = !self.begun;
        self.begun = true;
        if begins {
            self.names = Default::default();
            [&mut self.glow, &mut self.mirror].into_iter().for_each(|g| g.now = 0.0);
            self.light.jump();
            self.alone.jump();
        }
        let mut moves = self.flash.step(past, 0.55) | waits;
        // Quick enough that nobody has to wait for it.
        moves |= self.at.step(past, 1.2);
        for hung in &mut self.hung {
            moves |= hung.there.step(past, 0.8);
            moves |= hung.near.step(past, 1.6);
        }
        for (glide, quick) in [(&mut self.glow, 0.5), (&mut self.mirror, 0.6), (&mut self.light, 0.8), (&mut self.alone, 0.62)] {
            moves |= glide.step(past, quick);
        }
        for glide in &mut self.eye {
            moves |= glide.step(past, 0.7);
        }
        moves |= self.shine(dark, past, still);
        moves |= self.reach(window, live, past, still);
        if still {
            let all = [&mut self.at, &mut self.glow, &mut self.mirror, &mut self.light, &mut self.alone, &mut self.flash];
            all.into_iter().chain(&mut self.eye).for_each(Glide::jump);
            self.hung.iter_mut().for_each(|h| (h.there.jump(), h.near.jump()).1);
            moves = false;
        }
        let Some(scene) = &self.scene else { return false };

        // Now everything has its place. From here on, it is in pixels of the screen.
        let (width, height) = (size.width as f32, size.height as f32);
        let (side, base) = (shape.side * scale, (shape.base * scale).round());
        let box_high = side * 9.0 / 16.0;
        let fit = |shape: f32| {
            let wide = (side * 1.16).min(box_high * shape).round();
            (wide, (wide / shape.max(0.1)).round())
        };
        let (rim, wall) = (rgb(theme.get_rim()), rgb(theme.get_wall()));
        let amber = theme.get_turned().clamp(0.0, 1.0);
        let mut cards: Vec<(f32, Card)> = Vec::new();
        // How much of the light in the room comes from any of them.
        let mut sum = 0.0;
        for hung in &self.hung {
            let away = hung.place - self.at.now;
            let (far, way) = (away.abs(), away.signum());
            // How it is in the middle, beside it, and beside that.
            let between = |a: f32, b: f32, c: f32| {
                let smooth = |t: f32| t * t * (3.0 - 2.0 * t);
                if far < 1.0 { a + (b - a) * smooth(far) } else { b + (c - b) * (far - 1.0).min(1.5) }
            };
            let (wide, high) = fit(hung.shape);
            let there = hung.there.now.clamp(0.0, 1.0);
            // During a share, only the second thing is beside the screen, and waits in the dark.
            let apart = 1.0 + 0.12 * self.alone.now;
            let x = way * between(0.0, 0.72, 1.10) * side * apart;
            let y = base - high / 2.0
                + between(0.0, box_high * 0.06 - (box_high - high) / 2.0, box_high * 0.06 - (box_high - high) / 2.0);
            let dim = if dark { between(1.0, 0.62, 0.40) } else { between(1.0, 0.95, 0.90) };
            let near = hung.near.now;
            // Only the one in the middle gives light. While they change places, both do, each where it is.
            let part = (1.0 - far).max(0.0);
            let gives = part * (2.0 - part) * there;
            sum += gives;
            let zoom = between(1.0, 0.62, 0.46) * (0.90 + 0.10 * there) * (1.0 + 0.04 * near);
            let line = if live || shape.bright { 2.0 } else { 1.2 };
            let edge = between(if live || shape.bright { 1.0 } else { 0.30 }, 0.20, 0.12);
            let color = if far < 0.5 { mix(rim, [0.96, 0.65, 0.14], amber) } else { rim };
            let on = if shape.on { 1.0 } else { 0.0 };
            cards.push((
                far,
                Card {
                    key: hung.key.clone(),
                    middle: ((width / 2.0 + x).round_when(far < 0.001), y),
                    size: (wide, high),
                    zoom,
                    turn: -way * between(0.0, 34.0, 38.0_f32).to_radians(),
                    bright: (dim * (1.0 + 0.45 * near * far.min(1.0)) + self.flash.now * 0.35 * (1.0 - far).max(0.0)).min(1.4),
                    there: there * (3.0 - far).clamp(0.0, 1.0) * on,
                    haze: 1.0 - between(1.0, 0.86, 0.45),
                    line: line * scale,
                    rim: [color[0], color[1], color[2], (edge + 0.35 * near).min(1.0)],
                    plain: rgb(theme.get_raised()),
                    gives,
                    light: hung.light.clone().unwrap_or_default(),
                },
            ));
        }
        // The one in the middle is before all others.
        cards.sort_by(|a, b| b.0.total_cmp(&a.0));
        if sum < 1.0 {
            let size = fit(16.0 / 9.0);
            let middle = (width / 2.0, base - size.1 / 2.0);
            let light = self.last.clone();
            cards.push((0.0, Card { middle, size, zoom: 1.0, gives: 1.0 - sum, light, ..Card::default() }));
        }
        room.set_sharp_wide(fit(self.hung.iter().find(|h| h.place == self.at.to).map_or(16.0 / 9.0, |h| h.shape)).0 as i32);
        // On the first page nobody is there yet, and three beams of light wait for them.
        let (first, pitch, half, rays) = if shape.bright {
            (width / 2.0 - side * 0.62, side * 0.62, side * 0.20, vec![self.light.now / 0.34; 3])
        } else {
            (shape.first * scale, shape.pitch * scale, 46.0 * scale, self.rays.iter().map(|r| r.0).collect())
        };
        let drawn = Drawn {
            size: (width, height),
            scale,
            base,
            wall,
            floor: rgb(theme.get_floor()),
            dark,
            glow: self.glow.now * (1.0 + 0.6 * self.flash.now),
            mirror: self.mirror.now * (1.0 + 0.5 * self.flash.now),
            light: self.light.now,
            halo: !shape.bright as u8 as f32,
            reach: (if shape.bright { height / scale - 110.0 } else { shape.people + 40.0 }) * scale - base,
            faces: (shape.people + 30.0) * scale,
            half,
            rays: rays.into_iter().enumerate().map(|(n, light)| (first + n as f32 * pitch, light)).collect(),
            amber,
        };
        let eye = Eye { at: (width * (0.5 + self.eye[0].now * 0.14), height * (0.5 + self.eye[1].now * 0.10)), far: side * 2.05 };
        let cards: Vec<Card> = cards.into_iter().map(|c| c.1).collect();
        scene.draw(&drawn, &cards, eye);
        moves
    }

    /// The colours of each light follow the picture that it comes from.
    fn shine(&mut self, dark: bool, past: f32, still: bool) -> bool {
        let mut moves = false;
        for hung in self.hung.iter_mut().filter(|h| h.shown.is_some()) {
            if hung.lit != Some(dark) {
                hung.to = if dark { vivid(&hung.blur) } else { pale(&hung.blur) };
                hung.lit = Some(dark);
            }
            let part = if still { 1.0 } else { 1.0 - (-past * 7.0).exp() };
            moves |= hung.light.get_or_insert_with(|| hung.to.clone()).follow(&hung.to, part);
            if hung.place == self.at.to && hung.there.to > 0.0 {
                self.last.clone_from(hung.light.as_ref().expect("just set"));
            }
        }
        moves
    }

    /// How much light is on each of them.
    fn reach(&mut self, window: &MainWindow, live: bool, past: f32, still: bool) -> bool {
        let wanted: Vec<f32> = if live {
            let light = |v: crate::Viewer| match () {
                _ if v.leaving || v.is != Is::Watching => 0.0,
                _ if v.mark <= 1 => 0.42,
                _ => 1.0,
            };
            window.get_viewers().iter().take(PEOPLE).map(light).collect()
        } else {
            Vec::new()
        };
        self.rays.resize(wanted.len(), (0.0, 0.0));
        let mut moves = false;
        for (ray, wanted) in self.rays.iter_mut().zip(wanted) {
            ray.1 = wanted;
            let step = if still { 1.0 } else { past / COMES };
            ray.0 += (ray.1 - ray.0).clamp(-step, step);
            moves |= ray.0 != ray.1;
        }
        moves
    }
}

trait RoundWhen {
    fn round_when(self, really: bool) -> Self;
}

impl RoundWhen for f32 {
    /// What rests should lie on whole pixels, and what moves should not jump between them.
    fn round_when(self, really: bool) -> Self {
        if really { self.round() } else { self }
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
