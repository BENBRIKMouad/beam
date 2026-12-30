//! When things may move, and a measurement of how evenly they do.
use crate::{Theme, native};
use i_slint_core::{MotionPreference, window::WindowInner};
use slint::winit_030::{
    EventResult, WinitWindowAccessor,
    winit::{self, event::WindowEvent},
};
use slint::{ComponentHandle, Global, RenderingState, Timer, TimerMode};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};
use windows_sys::Win32::UI::WindowsAndMessaging::{SPI_GETCLIENTAREAANIMATION, SystemParametersInfoW};

/// None is as Windows. It can change while there are windows.
pub type Light = Rc<Cell<Option<bool>>>;

/// Makes a window dark or light, with its frame once it has one.
pub fn dress<T: ComponentHandle>(window: &T, light: Option<bool>)
where
    for<'a> Theme<'a>: Global<'a, T>,
{
    window.global::<Theme>().set_dark(!light.unwrap_or_else(windows_is_light));
    let frame = light.map(|l| if l { winit::window::Theme::Light } else { winit::window::Theme::Dark });
    window.window().with_winit_window(|w| w.set_theme(frame));
}

/// Whether things may move at all.
#[derive(Clone, Copy, PartialEq, clap::ValueEnum)]
pub enum Motion {
    /// As Windows is set under "Animation effects"
    Windows,
    Always,
    Never,
}

impl Motion {
    pub fn wanted(self) -> bool {
        match self {
            Motion::Windows => {
                let mut on = 1i32;
                unsafe { SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, (&raw mut on).cast(), 0) };
                on != 0
            }
            Motion::Always => true,
            Motion::Never => false,
        }
    }

    /// Slint looks at Windows by itself, each time a window is chosen, so it has to be told afterwards.
    fn tell<T: ComponentHandle>(self, window: &T) {
        let preference = if self.wanted() { MotionPreference::NoPreference } else { MotionPreference::Reduced };
        WindowInner::from_pub(window.window()).context().set_motion_preference(preference);
    }

    /// Lets a window move, unless `calm` says no while another window is used: then somebody shares, and all of
    /// the graphics card belongs to what they do there. It is as `light` as this says.
    pub fn allow<T: ComponentHandle + 'static>(self, window: &T, light: &Light, calm: impl Fn(&T) -> bool + 'static)
    where
        for<'a> Theme<'a>: Global<'a, T>,
    {
        self.allow_and(window, light, calm, |_| {});
    }

    /// The same, and `also` hears of everything that happens to the window: Slint tells only one place of it.
    pub fn allow_and<T: ComponentHandle + 'static>(
        self,
        window: &T,
        light: &Light,
        calm: impl Fn(&T) -> bool + 'static,
        also: impl Fn(&WindowEvent) + 'static,
    ) where
        for<'a> Theme<'a>: Global<'a, T>,
    {
        let calm = Rc::new(calm);
        let weak = window.as_weak();
        dress(window, light.get());
        let light = light.clone();
        window.window().on_winit_window_event(move |_, event| {
            also(event);
            if let (WindowEvent::ThemeChanged(_), None, Some(window)) = (event, light.get(), weak.upgrade()) {
                window.global::<Theme>().set_dark(!windows_is_light());
            }
            if let WindowEvent::Focused(used) = *event {
                let (weak, calm) = (weak.clone(), calm.clone());
                Timer::single_shot(Duration::ZERO, move || {
                    if let Some(window) = weak.upgrade() {
                        self.tell(&window);
                        window.global::<Theme>().set_still(!self.wanted() || !used && calm(&window));
                    }
                });
            }
            EventResult::Propagate
        });
    }
}

/// What is set under "Choose your mode" for programs. Light if nobody ever chose.
fn windows_is_light() -> bool {
    native::set_in_windows("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize", "AppsUseLightTheme") != 0
}

/// Calls `act` every 300 ms, and says how long the pictures took that were drawn while something moved.
pub fn measure<T: ComponentHandle + 'static>(window: &T, acts: u32, act: impl Fn(u32) + 'static) -> anyhow::Result<()>
where
    for<'a> Theme<'a>: Global<'a, T>,
{
    #[derive(Default)]
    struct Seen {
        started: Option<Instant>,
        /// Start of the one before, if something still moved after it.
        before: Option<Instant>,
        between: Vec<f64>,
        work: Vec<f64>,
        drawn: usize,
    }
    let seen = Rc::new(RefCell::new(Seen::default()));
    let (noting, weak) = (seen.clone(), window.as_weak());
    let noted = window.window().set_rendering_notifier(move |state, _| {
        let mut seen = noting.borrow_mut();
        match state {
            RenderingState::BeforeRendering => {
                let now = Instant::now();
                if let Some(before) = seen.before {
                    seen.between.push((now - before).as_secs_f64() * 1000.0);
                }
                seen.started = Some(now);
                seen.drawn += 1;
            }
            RenderingState::AfterRendering => {
                let started = seen.started;
                seen.work.extend(started.map(|s| s.elapsed().as_secs_f64() * 1000.0));
                seen.before = started.filter(|_| weak.upgrade().is_some_and(|w| w.window().has_active_animations()));
            }
            _ => {}
        }
    });
    noted.map_err(|e| anyhow::anyhow!("nothing says when a picture is drawn: {e}"))?;
    window.show()?;
    Motion::Always.tell(window);
    window.global::<Theme>().set_still(false);
    let (timer, mut turn, weak) = (Timer::default(), 0, window.as_weak());
    timer.start(TimerMode::Repeated, Duration::from_millis(300), move || {
        // Slint has looked at Windows again since then.
        weak.upgrade().inspect(|w| Motion::Always.tell(w));
        if turn == acts {
            _ = slint::quit_event_loop();
        } else {
            act(turn);
        }
        turn += 1;
    });
    slint::run_event_loop()?;
    let rate = window
        .window()
        .with_winit_window(|w| w.current_monitor().and_then(|m| m.refresh_rate_millihertz()))
        .flatten()
        .map_or(0.0, |r| f64::from(r) / 1000.0);
    let seen = &mut *seen.borrow_mut();
    let line = |name: &str, values: &mut Vec<f64>| {
        values.sort_by(f64::total_cmp);
        let at =
            |part: f64| values.get(((values.len() as f64 * part) as usize).min(values.len().max(1) - 1)).copied().unwrap_or(0.0);
        println!("{name}: median {:.2}, p95 {:.2}, p99 {:.2}, longest {:.2} ms", at(0.5), at(0.95), at(0.99), at(1.0));
    };
    println!(
        "monitor {rate:.0} Hz, so {:.2} ms. {} pictures, {} of them while something moved",
        1000.0 / rate,
        seen.drawn,
        seen.between.len()
    );
    line("from one to the next", &mut seen.between);
    line("work for each", &mut seen.work);
    let late = seen.between.iter().filter(|b| **b > 1500.0 / rate).count();
    println!("late by a picture or more: {late}, {:.2}%", 100.0 * late as f64 / seen.between.len().max(1) as f64);
    Ok(())
}
