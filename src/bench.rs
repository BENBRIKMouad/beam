//! `beam bench`: the whole pipeline on this machine, with every frame timed and checked.
use crate::codec::{Format, Packet};
use crate::gpu::Gpu;
use crate::host::{self, Synthetic};
use crate::telemetry::{STAGES, Stage, Telemetry, ticks_per_ms};
use crate::usage::Usage;
use crate::viewer;
use anyhow::{Result, anyhow, ensure};
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::mpsc::sync_channel;

pub fn run(format: Format, seconds: u32) -> Result<()> {
    ensure!(
        format.width >= 1024 && format.height >= 64,
        "bench needs at least 1024x64"
    );
    println!(
        "{}x{} at {} fps, {} Mbps, {seconds} s",
        format.width,
        format.height,
        format.fps,
        format.bitrate / 1_000_000
    );
    let frames = format.fps * seconds;
    // Separate devices, as the two sides will have on separate machines.
    let (host_gpu, viewer_gpu) = (Gpu::new()?, Gpu::new()?);
    let telemetry = Telemetry::new(&viewer_gpu, frames as usize)?;
    let source = Synthetic::new(&host_gpu, format.width, format.height)?;
    let (bytes, keys) = (AtomicU64::new(0), AtomicU64::new(0));
    let (tx, rx) = sync_channel::<Packet>(format.fps as usize);

    let usage = Usage::start()?;
    let usage = std::thread::scope(|scope| -> Result<_> {
        let hosting = scope.spawn({
            let (host_gpu, source, telemetry, bytes, keys) =
                (&host_gpu, &source, &telemetry, &bytes, &keys);
            move || {
                host::run(host_gpu, source, format, frames, telemetry, |packet| {
                    bytes.fetch_add(packet.data.len() as u64, Relaxed);
                    keys.fetch_add(packet.key as u64, Relaxed);
                    tx.send(packet).is_ok()
                })
            }
        });
        let shown = viewer::run(
            &viewer_gpu,
            rx,
            (format.width, format.height),
            Some(telemetry.clone()),
        );
        let usage = usage.stop();
        hosting.join().map_err(|_| anyhow!("encoder crashed"))??;
        shown?;
        Ok(usage)
    })?;
    telemetry.finish();
    report(format, frames, bytes.load(Relaxed), &telemetry, &usage);
    println!("keyframes {}", keys.load(Relaxed));
    Ok(())
}

fn report(
    format: Format,
    frames: u32,
    bytes: u64,
    telemetry: &Telemetry,
    usage: &crate::usage::Report,
) {
    let rows = telemetry.frames.lock().unwrap();
    let count = |stage: Stage| rows.iter().filter(|r| r[stage as usize] != 0).count();
    let seconds = frames as f64 / format.fps as f64;
    let percent = |n: usize| 100.0 * n as f64 / frames as f64;
    let (encoded, decoded, drawn) = (
        count(Stage::Encoded),
        count(Stage::Decoded),
        count(Stage::Drawn),
    );
    let wrong = telemetry.wrong.load(Relaxed);

    println!(
        "\nframes   wanted {frames}, encoded {encoded}, decoded {decoded}, in the window {drawn} ({:.2}%)",
        percent(drawn)
    );
    println!(
        "         {:.1} fps delivered, {} lost, {wrong} wrong of {} checked",
        drawn as f64 / seconds,
        frames as usize - drawn,
        telemetry.checked.load(Relaxed)
    );

    let missing: Vec<usize> = (0..rows.len())
        .filter(|&n| rows[n][Stage::Drawn as usize] == 0)
        .collect();
    for run in missing.chunk_by(|a, b| a + 1 == *b) {
        let place = if rows[run[0]][Stage::Encoded as usize] == 0 {
            "before the encoder"
        } else {
            "after the encoder"
        };
        println!(
            "         lost {} at {:.2} s, {place}",
            run.len(),
            run[0] as f64 / format.fps as f64
        );
    }
    println!("\nlatency, ms                p50     p95     p99     max");
    let gap = |from: Stage, to: Stage| {
        let mut gaps: Vec<f64> = rows
            .iter()
            .filter(|r| r[from as usize] != 0 && r[to as usize] != 0)
            .map(|r| (r[to as usize] - r[from as usize]) as f64 / ticks_per_ms())
            .collect();
        gaps.sort_by(f64::total_cmp);
        gaps
    };
    let line = |name: &str, gaps: &[f64]| {
        if gaps.is_empty() {
            return println!("  {name:<20}  no data");
        }
        let at = |q: f64| gaps[((gaps.len() - 1) as f64 * q).round() as usize];
        println!(
            "  {name:<20} {:7.2} {:7.2} {:7.2} {:7.2}",
            at(0.50),
            at(0.95),
            at(0.99),
            at(1.0)
        );
    };
    line("draw+convert+encode", &gap(Stage::Start, Stage::Encoded));
    line("hand over", &gap(Stage::Encoded, Stage::Received));
    line("decode", &gap(Stage::Received, Stage::Decoded));
    line("wait+draw", &gap(Stage::Decoded, Stage::Drawn));
    line("wait for refresh", &gap(Stage::Drawn, Stage::Shown));
    line("start to drawn", &gap(Stage::Start, Stage::Drawn));
    let shown = gap(Stage::Start, Stage::Shown);
    line("start to on screen", &shown);
    println!(
        "  on-screen time known for {:.1}% of frames",
        percent(shown.len())
    );

    println!("\nbitrate  {:.1} Mbps", bytes as f64 * 8.0 / seconds / 1e6);
    println!("CPU      {:.2} cores", usage.cpu_cores);
    for (engine, percent) in &usage.gpu {
        println!("GPU      {engine}: {percent:.0}%");
    }
    const _: () = assert!(STAGES == Stage::Shown as usize + 1);
}
