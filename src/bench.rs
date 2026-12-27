//! `beam bench`: the whole pipeline on this machine, with every frame timed and checked.
use crate::audio::{Heard, RATE, Speaker, Tap};
use crate::capture::{self, Capture};
use crate::care::Care;
use crate::code::{self, Secrets};
use crate::codec::{Coding, Engine, Format, Packet, can_decode};
use crate::event::{Event, Tell};
use crate::gpu::Gpu;
use crate::guest::Guests;
use crate::host::{self, Orders, Source, Synthetic};
use crate::link::{self, Conditions};
use crate::moving::Moving;
use crate::net::Net;
use crate::share::{self, Room};
use crate::sound::{self, Audience};
use crate::telemetry::{STAGES, Stage, Telemetry, micros, now, ticks_per_ms};
use crate::usage::{self, Usage};
use crate::viewer::{self, Feed};
use crate::watch::{Door, Shared};
use anyhow::{Context, Result, anyhow, ensure};
use iroh::{EndpointAddr, SecretKey};
use std::io::{BufRead, BufReader, Write};
use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::mpsc::{Receiver, channel, sync_channel};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use tokio::runtime::Runtime;

/// Prints how the stream changes. Not where the numbers for the other process go.
fn looks() -> Tell {
    let from = Instant::now();
    Arc::new(move |event| {
        if let Event::Looks(look) = event {
            eprintln!("{:6.1} s  {look}", from.elapsed().as_secs_f64());
        }
    })
}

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
pub fn synthetic(format: Format, care: Care, seconds: u32, caged: bool) -> Result<()> {
    ensure!(format.width >= 1024 && format.height >= 64, "bench needs at least 1024x64");
    let telemetry = pipeline(
        format,
        care,
        seconds,
        |gpu| Synthetic::new(gpu, format.width, format.height),
        |gpu, packets, telemetry| {
            viewer::run(
                gpu,
                Feed { packets, shared: None, caged, led: None },
                (format.width, format.height),
                Some(telemetry.clone()),
            )
        },
    )?;
    check(&telemetry);
    Ok(())
}

fn check(telemetry: &Telemetry) {
    let seen = telemetry.seen.lock().unwrap();
    let wrong = seen.iter().filter(|(n, read)| *read != [Some(*n); 2]).count();
    let missed = telemetry.missed.load(Relaxed);
    println!(
        "checked  {wrong} wrong of {} decoded{}",
        seen.len(),
        if missed > 0 { format!(", {missed} not checked") } else { String::new() }
    );
    for (number, read) in seen.iter().filter(|(n, read)| *read != [Some(*n); 2]).take(5) {
        println!("         picture {number} says {read:?}");
    }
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
        viewer::decode_all(gpu, Feed { packets, shared: None, caged: false, led: None }, Some(telemetry), |_| true)
    };
    let telemetry = pipeline(format, Care::Motion, seconds, |gpu| Capture::new(gpu, &target, fps), watch)?;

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
    care: Care,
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
    let orders = Orders { tell: looks(), ..Orders::new(format, true, Default::default()) };
    *orders.aim.lock().unwrap() = care.into();
    orders.full.store(true, Relaxed);
    let (tx, rx) = sync_channel::<Packet>(format.fps as usize);

    let usage = Usage::start()?;
    let usage = std::thread::scope(|scope| -> Result<_> {
        let hosting = scope.spawn({
            let (host_gpu, telemetry, sent, orders) = (&host_gpu, &telemetry, &sent, &orders);
            move || {
                let mut source = source(host_gpu)?;
                let mark = |number, stage, time| telemetry.mark(number, stage, time);
                host::run(
                    host_gpu,
                    &mut source,
                    |_| format,
                    frames,
                    orders,
                    mark,
                    |packet| {
                        sent.lock().unwrap().count(packet.data.len(), packet.key);
                        tx.send(packet).is_ok()
                    },
                )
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
    /// 30 ms round trip, and nothing gets through for 2 seconds, and later for 8
    Outage,
    /// Room for only 4 Mbps, as with a slow upload
    Slow,
    /// Room for only 1 Mbps
    Crawl,
    /// 10 Mbps behind a router that queues two seconds of data
    Queue,
    /// Weak Wi-Fi: short stalls all the time, and 2% of packets lost each way
    Wifi,
    /// 250 ms round trip, and 1% of packets lost each way
    Far,
    /// 8% of packets lost each way
    Storm,
    /// A capacity that changes every 4 seconds, between 3 and 40 Mbps
    Swing,
    /// Through a real public relay on the internet, as when no direct connection is possible
    Relay,
}

/// Generated pictures, sent to a viewer by a separate host process.
pub fn networked(format: Format, care: Care, seconds: u32, kind: LinkKind, hevc: bool, caged: bool) -> Result<()> {
    describe(format, seconds);
    let code = code::generate();
    let size = format!("{}x{}", format.width, format.height);
    // Started by a process that is gone, or its sound would count as this viewer's own.
    let mut starting = Command::new(std::env::current_exe()?)
        .args(["clicks", &(seconds + 5).to_string(), "--detach"])
        .stdout(Stdio::piped())
        .spawn()?;
    // Only one line: the player keeps the pipe open.
    let clicker = BufReader::new(starting.stdout.take().unwrap()).lines().next().context("no clicks")??;
    let clicker: u32 = clicker.parse()?;
    starting.wait()?;
    let numbers = [format.fps as u64, format.bitrate, seconds as u64, clicker as u64].map(|n| n.to_string());
    let mut child = Command::new(std::env::current_exe()?)
        .args(["bench-host", &code, &size])
        .args(numbers)
        .args(["--prefer", care.name(), "--engine", Engine::chosen().name()])
        .args((kind == LinkKind::Relay).then_some("--relay"))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .spawn()?;
    let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
    let host: SocketAddr = lines.next().context("the host process ended early")??.parse()?;
    let reading = std::thread::spawn(move || lines.map_while(|l| l.ok()).collect::<Vec<_>>());

    // Milliseconds one way, percent lost, Mbps, and milliseconds of queue.
    let (delay, loss, rate, buffer) = match kind {
        LinkKind::Lossy => (15, 1, 1000, 100),
        // Just enough for the stream.
        LinkKind::Squeeze => (15, 0, format.bitrate * 5 / 4_000_000, 100),
        LinkKind::Slow => (20, 0, 4, 200),
        LinkKind::Crawl => (30, 0, 1, 300),
        LinkKind::Queue => (20, 0, 10, 2000),
        LinkKind::Wifi => (10, 2, 60, 300),
        LinkKind::Far => (125, 1, 100, 100),
        LinkKind::Storm => (15, 8, 100, 100),
        LinkKind::Swing => (20, 0, 40, 200),
        LinkKind::Clean | LinkKind::Outage | LinkKind::Relay => (15, 0, 1000, 100),
    };
    let conditions = Arc::new(Conditions {
        delay: Duration::from_millis(delay),
        loss: loss as f64 / 100.0,
        rate: AtomicU64::new(rate * 1_000_000),
        buffer: Duration::from_millis(buffer),
        cut: AtomicBool::new(false),
        stalled: Mutex::new(Instant::now()),
    });
    let (address, ours): (SocketAddr, SocketAddr) = match kind {
        LinkKind::Clean | LinkKind::Relay => (host, (Ipv4Addr::LOCALHOST, 0).into()),
        _ => (link::start(host, conditions.clone())?, (Ipv6Addr::LOCALHOST, 0).into()),
    };

    let runtime = Runtime::new()?;
    let secrets = Secrets::derive(&code);
    let to = EndpointAddr::new(secrets.host.public());
    let (net, to) = if kind == LinkKind::Relay { (Net::Relay, to) } else { (Net::Loopback(ours), to.with_ip_addr(address)) };
    let gpu = Gpu::new()?;
    let frames = format.fps * seconds;
    let telemetry = Telemetry::new(&gpu, frames as usize)?;
    _ = telemetry.full.set(format.width);
    let av1 = !hevc && can_decode(&gpu, Coding::Av1, (format.width, format.height));
    println!("{} video", if av1 { Coding::Av1 } else { Coding::Hevc });
    let door = Arc::new(runtime.block_on(Door::new(net, to, secrets, av1, SecretKey::generate()))?);
    let session = runtime.block_on(door.persist(Duration::from_secs(20)))?;
    let mut shared = Shared::new(caged, trouble());
    shared.full = true;

    let listening = Arc::new(AtomicBool::new(true));
    let sounds = [clicker, std::process::id()].map(|pid| clicks_from(pid, listening.clone()));
    let usage = Usage::start()?;
    let (tx, packets) = channel();
    runtime.spawn({
        let (door, shared) = (door.clone(), shared.clone());
        async move { door.stay(session, tx, &shared).await }
    });
    // A third of the time as it was, a third squeezed, a third as it was.
    let squeezed = Arc::new(Mutex::new([0; 2]));
    if kind == LinkKind::Squeeze {
        let conditions = conditions.clone();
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
    if kind == LinkKind::Swing {
        let conditions = conditions.clone();
        std::thread::spawn(move || {
            for mbps in [6, 15, 3, 25, 4, 40, 10].into_iter().cycle() {
                std::thread::sleep(Duration::from_secs(4));
                conditions.rate.store(mbps * 1_000_000, Relaxed);
            }
        });
    }
    if kind == LinkKind::Wifi {
        let conditions = conditions.clone();
        std::thread::spawn(move || {
            loop {
                std::thread::sleep(Duration::from_millis(rand::random_range(200..2000)));
                let stall = Duration::from_millis(rand::random_range(20..200));
                *conditions.stalled.lock().unwrap() = Instant::now() + stall;
            }
        });
    }
    let outages = Arc::new(Mutex::new(Vec::new()));
    if kind == LinkKind::Outage {
        let (outages, quarter) = (outages.clone(), Duration::from_secs(seconds as u64) / 4);
        std::thread::spawn(move || {
            for length in [2, 8].map(Duration::from_secs) {
                std::thread::sleep(quarter);
                conditions.cut.store(true, Relaxed);
                std::thread::sleep(length);
                conditions.cut.store(false, Relaxed);
                outages.lock().unwrap().push((length, now()));
            }
        });
    }
    let feed = Feed { packets, shared: Some(shared), caged, led: None };
    let watched = viewer::run(&gpu, feed, (format.width, format.height), Some(telemetry.clone()));
    let usage = usage.stop();
    runtime.block_on(door.close());
    telemetry.finish();
    watched?;
    listening.store(false, Relaxed);
    let [made, heard] = sounds.map(|s| s.join().unwrap_or_default());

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
    compare_sound(&telemetry, &made, &heard);
    timeline(&telemetry, format.fps, (squeezed[0] != 0).then_some(squeezed));
    let rows = telemetry.frames.lock().unwrap();
    for (length, over) in outages.lock().unwrap().iter() {
        let next = rows.iter().map(|r| r[Stage::Drawn as usize]).filter(|t| t > over).min();
        match next {
            Some(t) => println!(
                "outage   of {length:?}: picture back {:.1} s after the link",
                (t - over) as f64 / ticks_per_ms() / 1000.0
            ),
            None => println!("outage   of {length:?}: the picture never came back"),
        }
    }
    Ok(())
}

/// The other process: hosts generated pictures for one viewer, then prints what it measured.
pub fn host_process(code: &str, format: Format, care: Care, seconds: u32, clicker: u32, relay: bool) -> Result<()> {
    let runtime = Runtime::new()?;
    let room = Room::new(format, 1, false, Guests::anyone(1).telling(looks()));
    *room.orders[0].aim.lock().unwrap() = care.into();
    let net = if relay { Net::Relay } else { Net::Loopback((Ipv4Addr::LOCALHOST, 0).into()) };
    let endpoint = runtime.block_on(share::open(&net, &room, share::Entry::code(Secrets::derive(code))))?;
    let address = endpoint.bound_sockets().into_iter().find(|a| a.is_ipv4());
    println!("{}", address.unwrap_or((Ipv4Addr::LOCALHOST, 0).into()));
    let gpu = Gpu::new()?;
    let mut source = Synthetic::new(&gpu, format.width, format.height)?;
    let sounding = room.clone();
    std::thread::spawn(move || {
        let what = || Some(Audience::Program(clicker));
        sound::share(0, what, || sounding.orders[0].sound(), |piece| sounding.send_sound(0, piece), trouble());
    });
    while !room.orders[0].watched.load(Relaxed) {
        std::thread::sleep(Duration::from_millis(1));
    }
    let usage = Usage::start()?;
    let (marks, sent) = (Mutex::new(Vec::new()), Mutex::new(Vec::new()));
    host::run(
        &gpu,
        &mut source,
        |_| format,
        format.fps * seconds,
        &room.orders[0],
        |number, stage, time| marks.lock().unwrap().push((number, stage as usize, time)),
        |packet| {
            sent.lock().unwrap().push((packet.data.len(), packet.key));
            room.send(0, &packet);
            true
        },
    )?;
    let usage: usage::Report = usage.stop();
    // Let the last frames arrive.
    std::thread::sleep(Duration::from_millis(500));
    runtime.block_on(room.end());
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

/// A very quiet click every second, for the bench to compare with the picture.
pub fn click(seconds: u32, detach: bool) -> Result<()> {
    if detach {
        let mut player = Command::new(std::env::current_exe()?);
        player.args(["clicks", &seconds.to_string()]).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
        println!("{}", player.spawn()?.id());
        return Ok(());
    }
    let (mut speaker, mut n) = (Speaker::open()?, 0);
    while n < (seconds * RATE) as usize {
        speaker.wait();
        speaker.play(
            || 0,
            |_, out| {
                for sample in out {
                    let on = n % (RATE as usize) < 240;
                    *sample = [if on { (n as f32 * 0.13).sin() * 0.01 } else { 0.0 }; 2];
                    n += 1;
                }
            },
        )?;
    }
    Ok(())
}

/// When a program's clicks came out of it, in microseconds.
fn clicks_from(pid: u32, listening: Arc<AtomicBool>) -> JoinHandle<Vec<i64>> {
    std::thread::spawn(move || {
        let mut clicks = Vec::<i64>::new();
        let Ok(tap) = Tap::open(Heard::Only(pid)) else { return clicks };
        while listening.load(Relaxed) {
            let heard = tap.read(|time, samples| {
                if let Some(n) = samples.iter().position(|s| s[0].abs() > 0.003) {
                    let time = time + n as i64 * 1_000_000 / RATE as i64;
                    if clicks.last().is_none_or(|last| time - last > 500_000) {
                        clicks.push(time);
                    }
                }
            });
            if heard.is_err() {
                break;
            }
        }
        clicks
    })
}

/// Compares how long sound and picture took. Zero means exactly as far apart as they started.
fn compare_sound(telemetry: &Telemetry, made: &[i64], heard: &[i64]) {
    let rows = telemetry.frames.lock().unwrap();
    let pictures: Vec<(i64, i64)> = rows
        .iter()
        .filter(|r| r[Stage::Made as usize] != 0 && r[Stage::Shown as usize] != 0)
        .map(|r| (micros(r[Stage::Made as usize]), micros(r[Stage::Shown as usize])))
        .collect();
    let mut late = Vec::new();
    let start = pictures.first().map_or(0, |p| p.0);
    let mut far = String::new();
    for &click in made {
        let Some(out) = heard.iter().find(|h| (0..500_000).contains(&(*h - click))) else { continue };
        let mut near: Vec<i64> =
            pictures.iter().filter(|(at, _)| (at - click).abs() < 100_000).map(|(at, shown)| shown - at).collect();
        if near.is_empty() {
            continue;
        }
        near.sort();
        let off = (out - click - near[near.len() / 2]) as f64 / 1000.0;
        if off.abs() > 50.0 {
            far += &format!(" {off:.0} ms at {:.1} s,", (click - start) as f64 / 1e6);
        }
        late.push(off);
    }
    if late.is_empty() {
        println!("sound    none came through");
        return;
    }
    let middle = |part: &[f64]| {
        let mut part = part.to_vec();
        part.sort_by(f64::total_cmp);
        part[part.len() / 2]
    };
    let (least, most) = late.iter().fold((f64::MAX, f64::MIN), |(a, b), v| (a.min(*v), b.max(*v)));
    let tenth = (late.len() / 10).max(1);
    let close = late.iter().filter(|v| v.abs() <= 50.0).count() * 100 / late.len();
    println!(
        "sound    {:.1} ms after the picture ({least:.1} to {most:.1}) over {} clicks, {close}% within 50 ms; first tenth {:.1}, last tenth {:.1}",
        middle(&late),
        late.len(),
        middle(&late[..tenth]),
        middle(&late[late.len() - tenth..])
    );
    if !far.is_empty() {
        println!("         beyond 50 ms:{}", far.trim_end_matches(','));
    }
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

/// Trouble shows up between the figures.
fn trouble() -> Tell {
    Arc::new(|event| match event {
        Event::Undecodable(e) => eprintln!("  {e}"),
        Event::SoundStopped(e) => println!("  Sound stopped: {e:#}. Trying again."),
        Event::Overwhelmed => println!("This PC could not keep up with the video at all."),
        _ => {}
    })
}
