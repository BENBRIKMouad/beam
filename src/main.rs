mod bench;
mod codec;
mod gpu;
mod host;
mod telemetry;
#[cfg(test)]
mod tests;
mod usage;
mod viewer;

use anyhow::{Context, Result};
use clap::{Args, Parser, Subcommand};
use codec::Format;

/// croc, but for screen sharing.
#[derive(Parser)]
#[command(version)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Run generated video through the whole pipeline and measure it
    Bench {
        #[command(flatten)]
        video: Video,
        #[arg(long, default_value_t = 60, hide = true)]
        seconds: u32,
    },
}

#[derive(Args)]
struct Video {
    /// Frames per second
    #[arg(long, default_value_t = 120, value_parser = clap::value_parser!(u32).range(1..=240))]
    fps: u32,
    /// Picture size, like 3440x1440
    #[arg(long, value_name = "WxH", value_parser = parse_size, default_value = "5120x2160")]
    size: (u32, u32),
    /// Highest bitrate in Mbps [default: from size and fps]
    #[arg(long, value_name = "MBPS", value_parser = clap::value_parser!(u64).range(1..=1000))]
    bitrate: Option<u64>,
}

fn parse_size(text: &str) -> Result<(u32, u32)> {
    let (w, h) = text
        .split_once('x')
        .context("expected a size like 3440x1440")?;
    Ok((w.parse()?, h.parse()?))
}

fn main() -> Result<()> {
    codec::quiet();
    match Cli::parse().command {
        Command::Bench { video, seconds } => {
            let (width, height) = video.size;
            let bitrate = video
                .bitrate
                .map(|m| m * 1_000_000)
                .unwrap_or(Format::default_bitrate(width, height, video.fps));
            bench::run(
                Format {
                    width,
                    height,
                    fps: video.fps,
                    bitrate,
                },
                seconds,
            )
        }
    }
}
