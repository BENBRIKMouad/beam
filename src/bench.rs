//! `beam bench`: the whole pipeline on this machine, with every frame timed and checked.
use crate::capture::{self, Capture};
use crate::codec::{Format, Packet};
use crate::gpu::Gpu;
use crate::host::{self, Source, Synthetic};
use crate::moving::Moving;
use crate::telemetry::{STAGES, Stage, Telemetry, ticks_per_ms};
use crate::usage::Usage;
use crate::viewer;
use anyhow::{Context, Result, anyhow, ensure};
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::mpsc::{Receiver, sync_channel};

#[derive(Default)]
struct Sent {
    bytes: AtomicU64,
    keys: AtomicU64,
}

/// Generated pictures, shown in a window.
pub fn synthetic(format: Format, seconds: u32) -> Result<()> {
    ensure!(format.width >= 1024 && format.height >= 64, "bench needs at least 1024x64");
    let telemetry = pipeline(
        format,
        seconds,
        |gpu| Synthetic::new(gpu, format.width, format.height),
        |gpu, packets, telemetry| viewer::run(gpu, packets, (format.width, format.height), false, Some(telemetry.clone())),
    )?;
    let seen = telemetry.seen.lock().unwrap();
    let wrong = seen.iter().filter(|(n, read)| *read != [Some(*n); 2]).count();
    println!("checked  {wrong} wrong of {} decoded", seen.len());
    Ok(())
}

/// A moving picture on the primary monitor, captured for real. `work_ms` is the GPU time the
/// picture burns per frame, as a demanding game would.
pub fn captured(fps: u32, bitrate: Option<u64>, seconds: u32, work_ms: f32) -> Result<()> {
    let target = capture::monitors().into_iter().next().context("no monitor")?;
    let (width, height) = target.size()?;
    let bitrate = bitrate.unwrap_or(Format::default_bitrate(width, height, fps));
    let format = Format { width, height, fps, bitrate };
    let mut moving = Moving::start(work_ms)?;
    let watch =
        |gpu: &Gpu, packets, telemetry: &std::sync::Arc<Telemetry>| viewer::decode_all(gpu, packets, Some(telemetry), |_| true);
    let telemetry = pipeline(format, seconds, |gpu| Capture::new(gpu, &target, fps), watch)?;

    ensure!(moving.running(), "the moving picture was closed before the end, so these numbers mean nothing");

    // The burned-in number counts what the picture drew, so it shows what capture missed. Only the
    // top row, because the taskbar or a notification can cover the bottom one.
    let mut seen = telemetry.seen.lock().unwrap().clone();
    seen.sort();
    let numbers: Vec<u32> = seen.iter().filter_map(|(_, read)| read[0]).collect();
    let steps: Vec<i64> = numbers.windows(2).map(|w| w[1] as i64 - w[0] as i64).collect();
    let new = steps.iter().filter(|s| **s > 0).count();
    let back = steps.iter().filter(|s| **s < 0).count();
    println!("picture  drawn at {:.1} fps", steps.iter().sum::<i64>() as f64 / seconds as f64);
    println!(
        "checked  {:.1} different pictures per second, {back} out of order, {} unreadable",
        new as f64 / seconds as f64,
        seen.len() - numbers.len()
    );
    print!("steps   ");
    for n in 0..=5 {
        print!(
            " {n}{}: {}",
            if n == 5 { "+" } else { "" },
            steps.iter().filter(|s| if n == 5 { **s >= 5 } else { **s == n }).count()
        );
    }
    println!();
    Ok(())
}

fn pipeline<S: Source>(
    format: Format,
    seconds: u32,
    source: impl FnOnce(&Gpu) -> Result<S> + Send,
    watch: impl FnOnce(&Gpu, Receiver<Packet>, &std::sync::Arc<Telemetry>) -> Result<()>,
) -> Result<std::sync::Arc<Telemetry>> {
    println!("{}x{} at {} fps, {} Mbps, {seconds} s\n", format.width, format.height, format.fps, format.bitrate / 1_000_000);
    let frames = format.fps * seconds;
    // Separate devices, as the two sides will have on separate machines.
    let (host_gpu, viewer_gpu) = (Gpu::new()?, Gpu::new()?);
    let telemetry = Telemetry::new(&viewer_gpu, frames as usize)?;
    let sent = Sent::default();
    let (tx, rx) = sync_channel::<Packet>(format.fps as usize);

    let usage = Usage::start()?;
    let usage = std::thread::scope(|scope| -> Result<_> {
        let hosting = scope.spawn({
            let (host_gpu, telemetry, sent) = (&host_gpu, &telemetry, &sent);
            move || {
                let mut source = source(host_gpu)?;
                host::run(host_gpu, &mut source, format, frames, Some(telemetry), |packet| {
                    sent.bytes.fetch_add(packet.data.len() as u64, Relaxed);
                    sent.keys.fetch_add(packet.key as u64, Relaxed);
                    tx.send(packet).is_ok()
                })
            }
        });
        let watched = watch(&viewer_gpu, rx, &telemetry);
        let usage = usage.stop();
        hosting.join().map_err(|_| anyhow!("encoder crashed"))??;
        watched?;
        Ok(usage)
    })?;
    telemetry.finish();
    report(format, frames, &telemetry);
    let rate = sent.bytes.load(Relaxed) as f64 * 8.0 / seconds as f64 / 1e6;
    println!("bitrate  {rate:.1} Mbps, {} keyframes", sent.keys.load(Relaxed));
    println!("CPU      {:.2} cores", usage.cpu_cores);
    for (engine, percent) in &usage.gpu {
        println!("GPU      {engine}: {percent:.0}%");
    }
    Ok(telemetry)
}

fn report(format: Format, frames: u32, telemetry: &Telemetry) {
    let rows = telemetry.frames.lock().unwrap();
    let count = |stage: Stage| rows.iter().filter(|r| r[stage as usize] != 0).count();
    let share = |n: usize| 100.0 * n as f64 / frames as f64;
    let (encoded, decoded, drawn) = (count(Stage::Encoded), count(Stage::Decoded), count(Stage::Drawn));
    // Without a window, a frame is delivered once it is decoded.
    let (last, delivered) = if drawn > 0 { (Stage::Drawn, drawn) } else { (Stage::Decoded, decoded) };
    println!("frames   wanted {frames}, new {}, encoded {encoded}, decoded {decoded}, in the window {drawn}", count(Stage::Made));
    println!("         {:.1} fps delivered ({:.2}%)", delivered as f64 * format.fps as f64 / frames as f64, share(delivered));
    let missing: Vec<usize> = (0..rows.len()).filter(|&n| rows[n][last as usize] == 0).collect();
    let runs: Vec<_> = missing.chunk_by(|a, b| a + 1 == *b).collect();
    for run in runs.iter().take(10) {
        let place = if rows[run[0]][Stage::Encoded as usize] == 0 { "before" } else { "after" };
        println!("         lost {} at {:.2} s, {place} the encoder", run.len(), run[0] as f64 / format.fps as f64);
    }
    if runs.len() > 10 {
        println!("         and {} more gaps", runs.len() - 10);
    }

    println!("\nms                         p50     p95     p99     max");
    let line = |name: &str, mut values: Vec<f64>| {
        if values.is_empty() {
            return;
        }
        values.sort_by(f64::total_cmp);
        let at = |q: f64| values[((values.len() - 1) as f64 * q).round() as usize];
        println!("  {name:<20} {:7.2} {:7.2} {:7.2} {:7.2}", at(0.50), at(0.95), at(0.99), at(1.0));
    };
    let gap = |from: Stage, to: Stage| -> Vec<f64> {
        let (from, to) = (from as usize, to as usize);
        rows.iter().filter(|r| r[from] != 0 && r[to] != 0).map(|r| (r[to] - r[from]) as f64 / ticks_per_ms()).collect()
    };
    line("wait for encoder", gap(Stage::Made, Stage::Taken));
    line("convert+encode", gap(Stage::Taken, Stage::Encoded));
    line("hand over", gap(Stage::Encoded, Stage::Received));
    line("decode", gap(Stage::Received, Stage::Decoded));
    line("wait+draw", gap(Stage::Decoded, Stage::Drawn));
    line("wait for refresh", gap(Stage::Drawn, Stage::Shown));
    line("made to decoded", gap(Stage::Made, Stage::Decoded));
    line("made to on screen", gap(Stage::Made, Stage::Shown));
    let taken: Vec<i64> = rows.iter().map(|r| r[Stage::Taken as usize]).filter(|t| *t != 0).collect();
    line("between frames", taken.windows(2).map(|w| (w[1] - w[0]) as f64 / ticks_per_ms()).collect());
    println!();
    const _: () = assert!(STAGES == Stage::Shown as usize + 1);
}
