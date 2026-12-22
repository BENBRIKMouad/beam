//! The sharing side: a steady clock pulls pictures from the source and encodes them.
use crate::codec::{Encoder, Format, Packet};
use crate::gpu::{Gpu, Pass, ToNv12, texture_desc};
use crate::telemetry::{Stage, Telemetry, now};
use anyhow::Result;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::System::Threading::*;
use windows::core::s;

/// Generated high-motion pictures with the frame number burned in.
pub struct Synthetic {
    pass: Pass,
    target: ID3D11RenderTargetView,
    view: ID3D11ShaderResourceView,
    size: (u32, u32),
}

impl Synthetic {
    pub fn new(gpu: &Gpu, w: u32, h: u32) -> Result<Self> {
        let texture = gpu.texture(&texture_desc(
            w,
            h,
            DXGI_FORMAT_B8G8R8A8_UNORM,
            D3D11_BIND_RENDER_TARGET | D3D11_BIND_SHADER_RESOURCE,
        ))?;
        let mut view = None;
        unsafe {
            gpu.device
                .CreateShaderResourceView(&texture, None, Some(&mut view))?
        };
        Ok(Self {
            pass: Pass::new(gpu, s!("ps_synth"))?,
            target: gpu.target(&texture, DXGI_FORMAT_B8G8R8A8_UNORM)?,
            view: view.unwrap(),
            size: (w, h),
        })
    }

    #[cfg(test)]
    pub fn texture(&self) -> ID3D11Texture2D {
        use windows::core::Interface;
        unsafe { self.view.GetResource().unwrap().cast().unwrap() }
    }

    pub fn picture(&self, gpu: &Gpu, number: u32) -> &ID3D11ShaderResourceView {
        let (w, h) = self.size;
        self.pass.draw(
            gpu,
            &[None],
            [w, h, number, 0],
            &self.target,
            [0.0, 0.0, w as f32, h as f32],
        );
        &self.view
    }
}

/// Encodes `frames` pictures at a steady rate. `send` returns false to stop early.
pub fn run(
    gpu: &Gpu,
    source: &Synthetic,
    format: Format,
    frames: u32,
    telemetry: &Telemetry,
    mut send: impl FnMut(Packet) -> bool,
) -> Result<()> {
    unsafe { _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_HIGHEST) };
    let mut encoder = Encoder::new(gpu, format)?;
    let convert = ToNv12::new(gpu)?;
    let clock = Clock::new()?;
    let start = Instant::now();
    let mut number = 0;
    while number < frames {
        let due = Duration::from_secs(1) * number / format.fps;
        clock.sleep(due.saturating_sub(start.elapsed()));

        telemetry.mark(number, Stage::Start, now());
        let picture = source.picture(gpu, number);
        let frame = encoder.frame()?;
        convert.run(
            gpu,
            picture,
            &frame.texture(),
            (format.width, format.height),
        )?;
        let packet = encoder.encode(frame, number, number == 0)?;
        telemetry.mark(number, Stage::Encoded, now());
        if !send(packet) {
            break;
        }
        // After a stall, continue from the present: the pictures in between are lost.
        let current = (start.elapsed().as_secs_f64() * format.fps as f64) as u32;
        number = current.max(number + 1);
    }
    Ok(())
}

/// Sleeps to well under a millisecond, which `thread::sleep` does not promise.
struct Clock(HANDLE);

impl Clock {
    fn new() -> Result<Self> {
        Ok(Self(unsafe {
            CreateWaitableTimerExW(
                None,
                None,
                CREATE_WAITABLE_TIMER_HIGH_RESOLUTION,
                TIMER_ALL_ACCESS.0,
            )?
        }))
    }

    fn sleep(&self, time: Duration) {
        let due = -((time.as_nanos() / 100) as i64);
        unsafe {
            if due < 0 && SetWaitableTimer(self.0, &due, 0, None, None, false).is_ok() {
                WaitForSingleObject(self.0, INFINITE);
            }
        }
    }
}

impl Drop for Clock {
    fn drop(&mut self) {
        unsafe { _ = CloseHandle(self.0) };
    }
}
