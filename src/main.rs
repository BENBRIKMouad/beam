mod audio;
mod bench;
mod capture;
mod code;
mod codec;
mod draw;
mod gpu;
mod hdr;
mod host;
mod link;
mod moving;
mod net;
mod pace;
mod share;
mod sound;
mod telemetry;
#[cfg(test)]
mod tests;
mod usage;
mod viewer;
mod watch;

use anyhow::{Context, Result, ensure};
use capture::{Capture, Target};
use clap::{Args, Parser, Subcommand};
use code::Secrets;
use codec::{Coding, Encoder, Format, can_decode};
use gpu::Gpu;
use iroh::{EndpointAddr, RelayUrl, SecretKey};
use net::Net;
use share::Room;
use std::sync::atomic::Ordering::Relaxed;
use std::time::Duration;
use tokio::runtime::Runtime;
use watch::{Door, Shared};
use windows::Win32::UI::HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext};

/// croc, but for screen sharing. Without a code it shares, with one it watches.
#[derive(Parser)]
#[command(version, args_conflicts_with_subcommands = true)]
struct Cli {
    #[command(subcommand)]
    command: Option<Command>,
    /// Code of the share to watch, like maple-orbit-tundra-fig
    #[arg(num_args = 1.., conflicts_with_all = ["monitor", "window", "list", "size", "fps", "bitrate", "no_audio", "max_viewers"])]
    code: Vec<String>,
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
    /// Share the picture only
    #[arg(long)]
    no_audio: bool,
    /// How many can watch at once
    #[arg(long, value_name = "N", default_value_t = 4)]
    max_viewers: usize,
    /// Your own iroh relay, for when no direct connection is possible. Give it on both sides
    #[arg(long, value_name = "URL")]
    relay: Option<RelayUrl>,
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
        /// Send it from a separate process over this kind of network
        #[arg(long, value_enum, conflicts_with = "capture")]
        link: Option<bench::LinkKind>,
        /// With --link, as if the viewer could not decode AV1
        #[arg(long, requires = "link", hide = true)]
        hevc: bool,
        #[arg(long, default_value_t = 60, hide = true)]
        seconds: u32,
    },
    #[command(hide = true)]
    BenchHost {
        code: String,
        #[arg(value_parser = parse_size)]
        size: (u32, u32),
        fps: u32,
        bitrate: u64,
        seconds: u32,
        clicker: u32,
    },
    #[command(hide = true)]
    Clicks {
        seconds: u32,
        #[arg(long)]
        detach: bool,
    },
    #[command(hide = true)]
    MovingPicture { work_ms: f32 },
}

fn parse_size(text: &str) -> Result<(u32, u32)> {
    let (w, h) = text.split_once('x').context("expected a size like 3440x1440")?;
    Ok((w.parse()?, h.parse()?))
}

fn main() -> std::process::ExitCode {
    codec::quiet();
    unsafe { _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    match run(Cli::parse()) {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e:#}");
            std::process::ExitCode::FAILURE
        }
    }
}

fn run(cli: Cli) -> Result<()> {
    match cli.command {
        Some(Command::MovingPicture { work_ms }) => moving::run(work_ms),
        Some(Command::Clicks { seconds, detach }) => bench::click(seconds, detach),
        Some(Command::BenchHost { code, size: (width, height), fps, bitrate, seconds, clicker }) => {
            bench::host_process(&code, Format { width, height, fps, bitrate }, seconds, clicker)
        }
        Some(Command::Bench { video, capture: true, load, seconds, .. }) => {
            bench::captured(video.fps, video.bitrate.map(|m| m * 1_000_000), seconds, load)
        }
        Some(Command::Bench { video, size, seconds, link: Some(kind), hevc, .. }) => {
            bench::networked(format(size, &video), seconds, kind, hevc)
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
        None if !cli.code.is_empty() => watch(&code::parse(&cli.code.join(" "))?, cli.relay),
        None => {
            let target = match &cli.window {
                Some(title) => capture::find_window(title)?,
                None => cli
                    .monitor
                    .checked_sub(1)
                    .and_then(|n| capture::monitors().into_iter().nth(n))
                    .with_context(|| format!("there is no monitor {}", cli.monitor))?,
            };
            let suit = |size| format(suitable(cli.size.unwrap_or(size)), &cli.video);
            share(&target, suit, !cli.no_audio, cli.max_viewers, cli.relay)
        }
    }
}

/// The nearest size that every encoder takes.
fn suitable((width, height): (u32, u32)) -> (u32, u32) {
    let shrink = (8192.0 / width.max(height).max(1) as f64).min(1.0);
    let side = |length: u32, least| ((length as f64 * shrink) as u32).max(least) & !1;
    (side(width, 256), side(height, 144))
}

fn format((width, height): (u32, u32), video: &Video) -> Format {
    let bitrate = video.bitrate.map(|m| m * 1_000_000).unwrap_or(Format::default_bitrate(width, height, video.fps));
    Format { width, height, fps: video.fps, bitrate }
}

fn share(
    target: &Target,
    suit: impl Fn((u32, u32)) -> Format,
    sound: bool,
    max_viewers: usize,
    relay: Option<RelayUrl>,
) -> Result<()> {
    let format = suit(target.size()?);
    // First whatever can fail on this PC, then the network.
    let gpu = Gpu::new()?;
    let mut source = Capture::new(&gpu, target, format.fps)?;
    Encoder::new(&gpu, format, Coding::Hevc)?;

    let runtime = Runtime::new()?;
    let code = code::generate();
    let room = Room::new(Secrets::derive(&code), format, max_viewers, relay.is_some());
    let endpoint = runtime.block_on(share::open(&Net::Internet { relay }, &room))?;
    let online = runtime.block_on(async { tokio::time::timeout(Duration::from_secs(10), endpoint.online()).await.is_ok() });
    let copied = if copy(&code).is_ok() { "  (copied to clipboard)" } else { "" };
    println!("Sharing {}. Ctrl+C stops.", target.name);
    println!("  Code: {code}{copied}");
    if !online {
        println!("  No relay answered, so only viewers who can reach this PC directly will get in.");
    }
    runtime.spawn({
        let (room, endpoint) = (room.clone(), endpoint.clone());
        async move {
            if tokio::signal::ctrl_c().await.is_ok() {
                room.close();
                endpoint.close().await;
                std::process::exit(0);
            }
        }
    });
    if sound {
        let room = room.clone();
        let what = target.program().map_or(sound::Audience::Monitor, sound::Audience::Program);
        std::thread::spawn(move || sound::share(what, || room.orders.watched.load(Relaxed), |piece| room.send_sound(piece)));
    }
    let ended = host::run(
        &gpu,
        &mut source,
        suit,
        u32::MAX,
        &room.orders,
        |_, _, _| (),
        |packet| {
            room.send(&packet);
            true
        },
    );
    room.close();
    runtime.block_on(endpoint.close());
    ended
}

fn watch(code: &str, relay: Option<RelayUrl>) -> Result<()> {
    let gpu = Gpu::new()?;
    // Everyone needs this, whatever the host will send.
    ensure!(
        can_decode(&gpu, Coding::Hevc, (1920, 1080)),
        "{} cannot decode HEVC video, so this PC cannot watch.",
        gpu.maker()?.1
    );
    let runtime = Runtime::new()?;
    println!("Connecting. This can take a few seconds.");
    let secrets = Secrets::derive(code);
    let host = EndpointAddr::new(secrets.host.public());
    let endpoint = runtime.block_on(net::endpoint(&Net::Internet { relay }, SecretKey::generate()))?;
    let door = Door { endpoint: endpoint.clone(), host, secrets, av1: can_decode(&gpu, Coding::Av1, (8192, 4320)) };
    let session = runtime.block_on(door.persist(Duration::from_secs(20)))?;
    let size = (session.welcome.width, session.welcome.height);
    ensure!(can_decode(&gpu, Coding::Hevc, size), "{} cannot decode video of {}x{}.", gpu.maker()?.1, size.0, size.1);
    println!("Watching {}x{}@{}. F11 fullscreen, M mute, S stats, Esc quit.", size.0, size.1, session.welcome.fps);

    let shared = Shared::new();
    runtime.spawn({
        let endpoint = endpoint.clone();
        async move {
            if tokio::signal::ctrl_c().await.is_ok() {
                endpoint.close().await;
                std::process::exit(0);
            }
        }
    });
    let (frames, packets) = std::sync::mpsc::channel();
    let receiving = runtime.spawn({
        let shared = shared.clone();
        async move { door.stay(session, frames, &shared).await }
    });
    let watched = viewer::run(&gpu, viewer::Feed { packets, shared: Some(shared) }, size, None);
    if receiving.is_finished()
        && let Ok(Some(reason)) = runtime.block_on(receiving)
    {
        println!("{reason}");
    }
    runtime.block_on(endpoint.close());
    watched
}

fn copy(text: &str) -> Result<()> {
    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::System::DataExchange::*;
    use windows::Win32::System::Memory::*;
    const CF_UNICODETEXT: u32 = 13;
    let text: Vec<u16> = text.encode_utf16().chain([0]).collect();
    unsafe {
        let memory = GlobalAlloc(GMEM_MOVEABLE, text.len() * 2)?;
        std::ptr::copy_nonoverlapping(text.as_ptr(), GlobalLock(memory) as *mut u16, text.len());
        _ = GlobalUnlock(memory);
        OpenClipboard(None)?;
        // Windows owns the memory from here on.
        let done = EmptyClipboard().and_then(|_| SetClipboardData(CF_UNICODETEXT, Some(HANDLE(memory.0))));
        CloseClipboard()?;
        done?;
    }
    Ok(())
}
