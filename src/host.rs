//! The sharing side: a steady clock pulls pictures from the source and encodes them.
use crate::codec::{Coding, Encoder, Format, Packet};
use crate::gpu::{Gpu, Pass, ToNv12, go_first, texture_desc};
use crate::telemetry::{Stage, micros, now};
use anyhow::Result;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::System::Threading::*;
use windows::core::s;

/// A picture on the GPU, ready to encode.
#[derive(Clone)]
pub struct Picture {
    pub view: ID3D11ShaderResourceView,
    pub size: (u32, u32),
    /// The part of the texture that holds the picture, as fractions of its width and height.
    pub used: [f32; 2],
    /// When it was made, in performance-counter ticks.
    pub at: i64,
    /// False when it is the same picture as last time.
    pub fresh: bool,
    /// With HDR on, how bright plain white is. Zero without.
    pub white: f32,
}

pub trait Source {
    /// The newest picture. None until there is a first one.
    fn next(&mut self, gpu: &Gpu, number: u32) -> Result<Option<Picture>>;
}

/// Generated high-motion pictures with the frame number burned in.
pub struct Synthetic {
    pass: Pass,
    target: ID3D11RenderTargetView,
    view: ID3D11ShaderResourceView,
    size: (u32, u32),
}

impl Synthetic {
    pub fn new(gpu: &Gpu, w: u32, h: u32) -> Result<Self> {
        let bind = D3D11_BIND_RENDER_TARGET | D3D11_BIND_SHADER_RESOURCE;
        let texture = gpu.texture(&texture_desc(w, h, DXGI_FORMAT_B8G8R8A8_UNORM, bind))?;
        let mut view = None;
        unsafe { gpu.device.CreateShaderResourceView(&texture, None, Some(&mut view))? };
        Ok(Self {
            pass: Pass::new(gpu, s!("ps_synth"))?,
            target: gpu.target(&texture, DXGI_FORMAT_B8G8R8A8_UNORM)?,
            view: view.unwrap(),
            size: (w, h),
        })
    }
}

impl Source for Synthetic {
    fn next(&mut self, gpu: &Gpu, number: u32) -> Result<Option<Picture>> {
        let (at, (w, h)) = (now(), self.size);
        self.pass.draw(gpu, &[None], [w, h, number, 0], &self.target, [0.0, 0.0, w as f32, h as f32]);
        Ok(Some(Picture { view: self.view.clone(), size: (w, h), used: [1.0; 2], at, fresh: true, white: 0.0 }))
    }
}

/// What the viewers need from the encoder.
pub struct Orders {
    pub bitrate: AtomicU64,
    /// Someone is watching. Nothing is encoded otherwise.
    pub watched: AtomicBool,
    /// Someone cannot continue without a keyframe.
    pub key: AtomicBool,
    /// Everyone watching can decode AV1.
    pub av1: AtomicBool,
    /// What the stream looks like now. The bitrate in it is the highest one worth sending.
    pub format: Mutex<Format>,
}

impl Orders {
    pub fn new(format: Format, watched: bool) -> Self {
        Self {
            bitrate: format.bitrate.into(),
            watched: watched.into(),
            key: false.into(),
            av1: false.into(),
            format: format.into(),
        }
    }
}

/// Encodes `source` at a steady rate for `frames` ticks. `mark` is told when each frame reaches a
/// stage. `send` returns false to stop early. `suit` gives the format for pictures of some size.
pub fn run(
    gpu: &Gpu,
    source: &mut impl Source,
    suit: impl Fn((u32, u32)) -> Format,
    frames: u32,
    orders: &Orders,
    mark: impl Fn(u32, Stage, i64),
    mut send: impl FnMut(Packet) -> bool,
) -> Result<()> {
    /// Viewers often ask together, and each keyframe costs quality.
    const KEY_SPACING: Duration = Duration::from_millis(250);
    unsafe { _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_HIGHEST) };
    go_first();
    /// A window being dragged changes size all the time. Wait until it is done.
    const SETTLE: Duration = Duration::from_millis(300);
    let mut format = *orders.format.lock().unwrap();
    let mut av1 = orders.av1.load(Relaxed);
    let open = |format, av1| Encoder::best(gpu, Format { bitrate: orders.bitrate.load(Relaxed), ..format }, av1);
    let mut encoder = open(format, av1)?;
    let mut size = ((format.width, format.height), Instant::now());
    let convert = ToNv12::new(gpu)?;
    let clock = Clock::new()?;
    let start = Instant::now();
    let (mut number, mut last_key) = (0, None::<Instant>);
    // Bytes encoded beyond what the bitrate allows, with a quarter to spare, up to when.
    let (mut excess, mut counted) = (0.0f64, Instant::now());
    while number < frames {
        if !orders.watched.load(Relaxed) {
            // Still look now and then, to notice if the source is gone.
            source.next(gpu, number)?;
            std::thread::sleep(Duration::from_millis(50));
            number = (start.elapsed().as_secs_f64() * format.fps as f64) as u32;
            continue;
        }
        let due = Duration::from_secs(1) * number / format.fps;
        clock.sleep(due.saturating_sub(start.elapsed()));

        // On a hard picture the encoder can miss a low bitrate. Then send fewer pictures.
        let bitrate = orders.bitrate.load(Relaxed);
        excess = (excess - (bitrate * 5 / 4) as f64 / 8.0 * counted.elapsed().as_secs_f64()).max(0.0);
        counted = Instant::now();
        let over = excess > 3.0 * bitrate as f64 / 8.0 / format.fps as f64;

        if let (false, Some(picture)) = (over, source.next(gpu, number)?) {
            if picture.fresh {
                mark(number, Stage::Made, picture.at);
            }
            let taken = now();
            mark(number, Stage::Taken, taken);
            if picture.size != size.0 {
                size = (picture.size, Instant::now());
            }
            let new = suit(picture.size);
            let resized = (new.width, new.height) != (format.width, format.height) && size.1.elapsed() > SETTLE;
            if resized {
                format = new;
                *orders.format.lock().unwrap() = format;
            }
            let wanted = orders.av1.load(Relaxed);
            let changed = resized || wanted != av1;
            if changed || (bitrate != encoder.bitrate() && !encoder.set_bitrate(bitrate)) {
                av1 = wanted;
                // For another bitrate alone, do not try again what this GPU could not do before.
                let coding = if changed { av1 } else { encoder.coding == Coding::Av1 };
                encoder = match open(format, coding) {
                    Ok(new) => new,
                    // Perhaps there was no room for two at a time.
                    Err(_) => {
                        drop(encoder);
                        open(format, coding)?
                    }
                };
                last_key = None;
            }
            let frame = encoder.frame()?;
            convert.run(gpu, &picture, &frame.texture(), (format.width, format.height))?;
            let key = last_key.is_none_or(|t| t.elapsed() > KEY_SPACING && orders.key.load(Relaxed));
            if key {
                // Cleared before encoding, so a request made meanwhile gets the next one.
                orders.key.store(false, Relaxed);
            }
            let packet = encoder.encode(frame, number, key, micros(taken))?;
            excess += packet.data.len() as f64;
            if packet.key {
                last_key = Some(Instant::now());
            }
            mark(number, Stage::Encoded, now());
            if !send(packet) {
                break;
            }
        }
        // After a stall, continue from the present: the pictures in between are lost.
        let current = (start.elapsed().as_secs_f64() * format.fps as f64) as u32;
        number = current.max(number + 1);
    }
    Ok(())
}

/// Sleeps to well under a millisecond, which `thread::sleep` does not promise.
pub struct Clock(HANDLE);

impl Clock {
    pub fn new() -> Result<Self> {
        Ok(Self(unsafe { CreateWaitableTimerExW(None, None, CREATE_WAITABLE_TIMER_HIGH_RESOLUTION, TIMER_ALL_ACCESS.0)? }))
    }

    pub fn sleep(&self, time: Duration) {
        self.sleep_until(time, &[]);
    }

    /// Wakes early when any of `events` is set.
    pub fn sleep_until(&self, time: Duration, events: &[HANDLE]) {
        let due = -((time.as_nanos() / 100) as i64);
        unsafe {
            if due < 0 && SetWaitableTimer(self.0, &due, 0, None, None, false).is_ok() {
                WaitForMultipleObjects(&[&[self.0], events].concat(), false, INFINITE);
            }
        }
    }
}

impl Drop for Clock {
    fn drop(&mut self) {
        unsafe { _ = CloseHandle(self.0) };
    }
}
