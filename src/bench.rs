//! `beam bench`: the whole pipeline on this machine, with every frame timed and checked.
use crate::capture::{self, Capture};
use crate::code::{self, Secrets};
use crate::codec::{Format, Packet};
use crate::gpu::Gpu;
use crate::host::{self, Orders, Source, Synthetic};
use crate::link::{self, Conditions};
use crate::moving::Moving;
use crate::net::{self, Net};
use crate::share::{self, Room};
use crate::telemetry::{STAGES, Stage, Telemetry, now, ticks_per_ms};
use crate::usage::{self, Usage};
use crate::viewer::{self, Feed};
use crate::watch::{self, Playout, Shared};
use anyhow::{Context, Result, anyhow, ensure};
use iroh::{EndpointAddr, SecretKey};
use std::io::{BufRead, BufReader, Write};
use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::mpsc::{Receiver, channel, sync_channel};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::runtime::Runtime;

/// What the host did, for the report.
#[derive(Default)]
struct Sent {
    bytes: u64,
    keys: u64,
}

impl Sent {
    fn count(&mut self, bytes: usize, key: bool) {
        self.bytes += bytes as u64;
        self.keys += key as u64;
    }

    fn report(&self, seconds: u32, cores: f64, gpu: &std::collections::BTreeMap<String, f64>) {
        println!("bitrate  {:.1} Mbps, {} keyframes", self.bytes as f64 * 8.0 / seconds as f64 / 1e6, self.keys);
        println!("CPU      {cores:.2} cores");
        for (engine, percent) in gpu {
            println!("GPU      {engine}: {percent:.0}%");
        }
    }
}

/// Generated pictures, shown in a window.
pub fn synthetic(format: Format, seconds: u32) -> Result<()> {
    ensure!(format.width >= 1024 && format.height >= 64, "bench needs at least 1024x64");
    let telemetry = pipeline(
        format,
        seconds,
        |gpu| Synthetic::new(gpu, format.width, format.height),
        |gpu, packets, telemetry| {
            viewer::run(gpu, Feed { packets, shared: None }, (format.width, format.height), Some(telemetry.clone()))
        },
    )?;
    check(&telemetry);
    Ok(())
}

fn check(telemetry: &Telemetry) {
    let seen = telemetry.seen.lock().unwrap();
    let wrong = seen.iter().filter(|(n, read)| *read != [Some(*n); 2]).count();
    println!("checked  {wrong} wrong of {} decoded", seen.len());
}

/// A moving picture on the primary monitor, captured for real. `work_ms` is the GPU time the
/// picture burns per frame, as a demanding game would.
pub fn captured(fps: u32, bitrate: Option<u64>, seconds: u32, work_ms: f32) -> Result<()> {
    let target = capture::monitors().into_iter().next().context("no monitor")?;
    let (width, height) = target.size()?;
    let bitrate = bitrate.unwrap_or(Format::default_bitrate(width, height, fps));
    let format = Format { width, height, fps, bitrate };
    let mut moving = Moving::start(work_ms)?;
    let watch = |gpu: &Gpu, packets, telemetry: &Arc<Telemetry>| {
        viewer::decode_all(gpu, Feed { packets, shared: None }, Some(telemetry), |_| true)
    };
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
    watch: impl FnOnce(&Gpu, Receiver<Packet>, &Arc<Telemetry>) -> Result<()>,
) -> Result<Arc<Telemetry>> {
    describe(format, seconds);
    let frames = format.fps * seconds;
    // Separate devices, as the two sides will have on separate machines.
    let (host_gpu, viewer_gpu) = (Gpu::new()?, Gpu::new()?);
    let telemetry = Telemetry::new(&viewer_gpu, frames as usize)?;
    let sent = Mutex::new(Sent::default());
    let orders = Orders::new(format.bitrate, true);
    let (tx, rx) = sync_channel::<Packet>(format.fps as usize);

    let usage = Usage::start()?;
    let usage = std::thread::scope(|scope| -> Result<_> {
        let hosting = scope.spawn({
            let (host_gpu, telemetry, sent, orders) = (&host_gpu, &telemetry, &sent, &orders);
            move || {
                let mut source = source(host_gpu)?;
                let mark = |number, stage, time| telemetry.mark(number, stage, time);
                host::run(host_gpu, &mut source, format, frames, orders, mark, |packet| {
                    sent.lock().unwrap().count(packet.data.len(), packet.key);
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
    sent.into_inner().unwrap().report(seconds, usage.cpu_cores, &usage.gpu);
    Ok(telemetry)
}

fn describe(format: Format, seconds: u32) {
    println!("{}x{} at {} fps, {} Mbps, {seconds} s", format.width, format.height, format.fps, format.bitrate / 1_000_000);
}

/// The network between the two processes of `beam bench --link`.
#[derive(Clone, Copy, PartialEq, clap::ValueEnum)]
pub enum LinkKind {
    /// As fast as this PC can manage
    Clean,
    /// 30 ms round trip, and 1% of packets lost each way
    Lossy,
    /// 30 ms round trip, and a third of the capacity for a while
    Squeeze,
}

/// Generated pictures, sent to a viewer by a separate host process.
pub fn networked(format: Format, seconds: u32, kind: LinkKind) -> Result<()> {
    describe(format, seconds);
    let code = code::generate();
    let size = format!("{}x{}", format.width, format.height);
    let mut child = Command::new(std::env::current_exe()?)
        .args(["bench-host", &code, &size, &format.fps.to_string(), &format.bitrate.to_string(), &seconds.to_string()])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .spawn()?;
    let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
    let host: SocketAddr = lines.next().context("the host process ended early")??.parse()?;
    let reading = std::thread::spawn(move || lines.map_while(|l| l.ok()).collect::<Vec<_>>());

    let conditions = Arc::new(Conditions {
        delay: Duration::from_millis(15),
        loss: if kind == LinkKind::Lossy { 0.01 } else { 0.0 },
        // Just enough for the stream, or far more than enough.
        rate: AtomicU64::new(if kind == LinkKind::Squeeze { format.bitrate * 5 / 4 } else { 1_000_000_000 }),
        buffer: Duration::from_millis(100),
        cut: AtomicBool::new(false),
    });
    let (address, ours): (SocketAddr, SocketAddr) = match kind {
        LinkKind::Clean => (host, (Ipv4Addr::LOCALHOST, 0).into()),
        _ => (link::start(host, conditions.clone())?, (Ipv6Addr::LOCALHOST, 0).into()),
    };

    let runtime = Runtime::new()?;
    let secrets = Secrets::derive(&code);
    let to = EndpointAddr::new(secrets.host.public()).with_ip_addr(address);
    let gpu = Gpu::new()?;
    let frames = format.fps * seconds;
    let telemetry = Telemetry::new(&gpu, frames as usize)?;
    let endpoint = runtime.block_on(net::endpoint(&Net::Loopback(ours), SecretKey::generate()))?;
    let mut session = runtime.block_on(watch::join(&endpoint, to, &secrets))?;
    let shared =
        Shared { board: Default::default(), playout: Arc::new(Mutex::new(Playout::new())), want_key: Default::default() };

    let usage = Usage::start()?;
    let (tx, packets) = channel();
    runtime.spawn({
        let shared = shared.clone();
        async move { watch::receive(&mut session, &tx, &shared).await }
    });
    // A third of the time as it was, a third squeezed, a third as it was.
    let squeezed = Arc::new(Mutex::new([0; 2]));
    if kind == LinkKind::Squeeze {
        let (squeezed, third) = (squeezed.clone(), Duration::from_secs(seconds as u64) / 3);
        std::thread::spawn(move || {
            let full = conditions.rate.load(Relaxed);
            for (n, rate) in [full / 3, full].into_iter().enumerate() {
                std::thread::sleep(third);
                conditions.rate.store(rate, Relaxed);
                squeezed.lock().unwrap()[n] = now();
            }
        });
    }
    let feed = Feed { packets, shared: Some(shared) };
    let watched = viewer::run(&gpu, feed, (format.width, format.height), Some(telemetry.clone()));
    let usage = usage.stop();
    runtime.block_on(endpoint.close());
    telemetry.finish();
    watched?;

    let mut sent = Sent::default();
    let (mut cores, mut engines) = (usage.cpu_cores, usage.gpu);
    for line in reading.join().unwrap() {
        let words: Vec<&str> = line.split(' ').collect();
        match words[..] {
            ["mark", number, stage, time] => {
                let stage = [Stage::Made, Stage::Taken, Stage::Encoded][stage.parse::<usize>()?];
                telemetry.mark(number.parse()?, stage, time.parse()?);
            }
            ["sent", bytes, key] => sent.count(bytes.parse()?, key == "true"),
            ["cores", used] => cores += used.parse::<f64>()?,
            ["engine", used, ..] => *engines.entry(words[2..].join(" ")).or_default() += used.parse::<f64>()?,
            _ => println!("{line}"),
        }
    }
    child.wait()?;
    report(format, frames, &telemetry);
    sent.report(seconds, cores, &engines);
    check(&telemetry);
    let squeezed = *squeezed.lock().unwrap();
    timeline(&telemetry, format.fps, (squeezed[0] != 0).then_some(squeezed));
    Ok(())
}

/// The other process: hosts generated pictures for one viewer, then prints what it measured.
pub fn host_process(code: &str, format: Format, seconds: u32) -> Result<()> {
    let runtime = Runtime::new()?;
    let room = Room::new(Secrets::derive(code), format, 1, false);
    let endpoint = runtime.block_on(share::open(&Net::Loopback((Ipv4Addr::LOCALHOST, 0).into()), &room))?;
    println!("{}", endpoint.bound_sockets()[0]);
    let gpu = Gpu::new()?;
    let mut source = Synthetic::new(&gpu, format.width, format.height)?;
    while !room.orders.watched.load(Relaxed) {
        std::thread::sleep(Duration::from_millis(1));
    }
    let usage = Usage::start()?;
    let (marks, sent) = (Mutex::new(Vec::new()), Mutex::new(Vec::new()));
    host::run(
        &gpu,
        &mut source,
        format,
        format.fps * seconds,
        &room.orders,
        |number, stage, time| marks.lock().unwrap().push((number, stage as usize, time)),
        |packet| {
            sent.lock().unwrap().push((packet.data.len(), packet.key));
            room.send(&packet);
            true
        },
    )?;
    let usage: usage::Report = usage.stop();
    // Let the last frames arrive.
    std::thread::sleep(Duration::from_millis(500));
    room.close();
    runtime.block_on(endpoint.close());
    let mut out = std::io::stdout().lock();
    for (number, stage, time) in marks.into_inner().unwrap() {
        writeln!(out, "mark {number} {stage} {time}")?;
    }
    for (bytes, key) in sent.into_inner().unwrap() {
        writeln!(out, "sent {bytes} {key}")?;
    }
    writeln!(out, "cores {}", usage.cpu_cores)?;
    for (engine, percent) in usage.gpu {
        writeln!(out, "engine {percent} {engine}")?;
    }
    Ok(())
}

/// How it looked to the viewer over time. `squeezed` is when the link got slower and faster again.
fn timeline(telemetry: &Telemetry, fps: u32, squeezed: Option<[i64; 2]>) {
    let rows = telemetry.frames.lock().unwrap();
    // When each frame reached the window, and how old it was by then, in seconds and ms.
    let start = rows.iter().map(|r| r[Stage::Made as usize]).find(|t| *t != 0).unwrap_or_default();
    let second = |ticks: i64| (ticks - start) as f64 / ticks_per_ms() / 1000.0;
    let shown: Vec<(f64, f64)> = rows
        .iter()
        .filter(|r| r[Stage::Drawn as usize] != 0 && r[Stage::Made as usize] != 0)
        .map(|r| {
            (second(r[Stage::Drawn as usize]), (second(r[Stage::Drawn as usize]) - second(r[Stage::Made as usize])) * 1000.0)
        })
        .collect();
    let longest = shown.windows(2).map(|w| (w[1].0 - w[0].0, w[0].0)).max_by(|a, b| a.0.total_cmp(&b.0)).unwrap_or_default();
    println!("freeze   {:.0} ms at most, at {:.1} s", longest.0 * 1000.0, longest.1);
    let ages = |from: f64, to: f64| {
        let mut ages: Vec<f64> = shown.iter().filter(|(t, _)| (from..to).contains(t)).map(|(_, age)| *age).collect();
        ages.sort_by(f64::total_cmp);
        ages
    };
    println!("\n  second    fps   made to window, ms: p50, max");
    for s in 0..rows.len() / fps as usize {
        let ages = ages(s as f64, s as f64 + 1.0);
        if let (Some(p50), Some(max)) = (ages.get(ages.len() / 2), ages.last()) {
            println!("  {s:6} {:6} {p50:25.0} {max:6.0}", ages.len());
        }
    }
    if let Some([slower, faster]) = squeezed.map(|s| s.map(second)) {
        let before = ages(slower - 3.0, slower);
        let usual = before.get(before.len() * 95 / 100).copied().unwrap_or_default();
        // Recovered from the moment on which nothing is late and nothing is missing.
        let trouble = shown
            .windows(2)
            .filter(|w| (slower..faster).contains(&w[1].0) && (w[1].1 > usual + 50.0 || w[1].0 - w[0].0 > 0.1))
            .map(|w| w[1].0)
            .fold(slower, f64::max);
        println!(
            "\nsqueeze  at {slower:.1} s, frames in time again after {:.2} s (usual p95 {usual:.0} ms, allowing 50 more)",
            trouble - slower
        );
    }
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
