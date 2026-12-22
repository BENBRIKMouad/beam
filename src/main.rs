mod bench;
mod capture;
mod codec;
mod gpu;
mod host;
mod moving;
mod telemetry;
#[cfg(test)]
mod tests;
mod usage;
mod viewer;

use anyhow::{Context, Result, anyhow, ensure};
use capture::{Capture, Target};
use clap::{Args, Parser, Subcommand};
use codec::Format;
use gpu::Gpu;
use windows::Win32::UI::HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext};

/// croc, but for screen sharing.
#[derive(Parser)]
#[command(version, args_conflicts_with_subcommands = true)]
struct Cli {
    #[command(subcommand)]
    command: Option<Command>,
    /// Monitor to share, as numbered by --list
    #[arg(long, value_name = "N", default_value_t = 1)]
    monitor: usize,
    /// Share the frontmost window with this in its title
    #[arg(long, value_name = "TITLE", conflicts_with = "monitor")]
    window: Option<String>,
    /// List what can be shared
    #[arg(long)]
    list: bool,
    /// Picture size to send, like 1920x1080 [default: the source's own]
    #[arg(long, value_name = "WxH", value_parser = parse_size)]
    size: Option<(u32, u32)>,
    #[command(flatten)]
    video: Video,
}

#[derive(Args)]
struct Video {
    /// Frames per second
    #[arg(long, default_value_t = 120, value_parser = clap::value_parser!(u32).range(1..=240))]
    fps: u32,
    /// Highest bitrate in Mbps [default: from size and fps]
    #[arg(long, value_name = "MBPS", value_parser = clap::value_parser!(u64).range(1..=1000))]
    bitrate: Option<u64>,
}

#[derive(Subcommand)]
enum Command {
    /// Run test video through the whole pipeline and measure it
    Bench {
        #[command(flatten)]
        video: Video,
        /// Size of the generated video
        #[arg(long, value_name = "WxH", value_parser = parse_size, default_value = "5120x2160")]
        size: (u32, u32),
        /// Capture a moving picture from the primary monitor instead of generating video
        #[arg(long)]
        capture: bool,
        /// With --capture, GPU milliseconds the picture burns per frame, like a heavy game
        #[arg(long, value_name = "MS", default_value_t = 0.0, requires = "capture")]
        load: f32,
        #[arg(long, default_value_t = 60, hide = true)]
        seconds: u32,
    },
    #[command(hide = true)]
    MovingPicture { work_ms: f32 },
}

fn parse_size(text: &str) -> Result<(u32, u32)> {
    let (w, h) = text.split_once('x').context("expected a size like 3440x1440")?;
    Ok((w.parse()?, h.parse()?))
}

fn main() -> Result<()> {
    codec::quiet();
    unsafe { _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    let cli = Cli::parse();
    match cli.command {
        Some(Command::MovingPicture { work_ms }) => moving::run(work_ms),
        Some(Command::Bench { video, capture: true, load, seconds, .. }) => {
            bench::captured(video.fps, video.bitrate.map(|m| m * 1_000_000), seconds, load)
        }
        Some(Command::Bench { video, size, seconds, .. }) => bench::synthetic(format(size, &video), seconds),
        None if cli.list => {
            for (n, monitor) in capture::monitors().iter().enumerate() {
                println!("monitor {}  {}", n + 1, monitor.name);
            }
            for window in capture::windows() {
                println!("window     {}", window.name);
            }
            Ok(())
        }
        None => {
            let target = match &cli.window {
                Some(title) => capture::find_window(title)?,
                None => cli
                    .monitor
                    .checked_sub(1)
                    .and_then(|n| capture::monitors().into_iter().nth(n))
                    .with_context(|| format!("there is no monitor {}", cli.monitor))?,
            };
            let (w, h) = cli.size.map_or_else(|| target.size(), Ok)?;
            ensure!(w >= 160 && h >= 90, "{w}x{h} is too small to share");
            preview(&target, format((w & !1, h & !1), &cli.video))
        }
    }
}

fn format((width, height): (u32, u32), video: &Video) -> Format {
    let bitrate = video.bitrate.map(|m| m * 1_000_000).unwrap_or(Format::default_bitrate(width, height, video.fps));
    Format { width, height, fps: video.fps, bitrate }
}

/// Shows what viewers would see, until there is a network to send it over.
fn preview(target: &Target, format: Format) -> Result<()> {
    println!("Sharing over the network comes in phase 3. This is a local preview of {}.", target.name);
    let (host_gpu, viewer_gpu) = (Gpu::new()?, Gpu::new()?);
    let (tx, rx) = std::sync::mpsc::sync_channel(8);
    std::thread::scope(|scope| {
        let hosting = scope.spawn(move || {
            let mut source = Capture::new(&host_gpu, target, format.fps)?;
            host::run(&host_gpu, &mut source, format, u32::MAX, None, |packet| tx.send(packet).is_ok())
        });
        viewer::run(&viewer_gpu, rx, (format.width, format.height), true, None)?;
        hosting.join().map_err(|_| anyhow!("encoder crashed"))?
    })
}
