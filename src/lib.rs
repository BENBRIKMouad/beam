//! The engine of beam: captures, encodes, sends, receives and shows. It says what happens as `Event`s. Only
//! `bench` and `far` print. The command line is one user of it, and the app another.
mod audio;
mod bell;
pub mod bench;
mod cage;
pub mod capture;
pub mod care;
pub mod clip;
pub mod code;
pub mod codec;
mod detour;
mod draw;
pub mod engine;
pub mod event;
pub mod far;
pub mod firewall;
pub mod friends;
pub mod gifs;
mod gpu;
mod guest;
mod hdr;
mod host;
pub mod jukebox;
mod ladder;
pub mod line;
mod link;
pub mod moving;
pub mod net;
pub mod nudge;
mod pace;
mod pair;
pub mod pause;
pub mod peek;
pub mod private;
pub mod release;
mod router;
mod share;
mod sound;
pub mod speed;
mod strangers;
pub mod tailscale;
mod talk;
mod telemetry;
#[cfg(test)]
mod tests;
mod usage;
mod viewer;
mod watch;

/// Has to come first in every program that uses this. The locked-down decoder is another process of the same
/// program, and does not come back from here.
pub fn begin() {
    codec::quiet();
    keep_pace();
    cage::enter();
    use windows::Win32::UI::HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext};
    unsafe { _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
}

/// Windows slows the clocks of programs that have no window in sight. With its terminal minimized, a share sent 60
/// pictures a second instead of 120.
fn keep_pace() {
    use windows::Win32::System::Threading::*;
    let never = PROCESS_POWER_THROTTLING_STATE {
        Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION,
        ControlMask: PROCESS_POWER_THROTTLING_EXECUTION_SPEED | PROCESS_POWER_THROTTLING_IGNORE_TIMER_RESOLUTION,
        StateMask: 0,
    };
    let size = size_of_val(&never) as u32;
    unsafe { _ = SetProcessInformation(GetCurrentProcess(), ProcessPowerThrottling, (&raw const never).cast(), size) };
}
