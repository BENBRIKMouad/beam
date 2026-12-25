//! `beam far-host` and `beam far-watch`: the pictures of `bench` between two PCs, one or two at once.
use crate::code::Secrets;
use crate::codec::{Coding, Format, can_decode};
use crate::event::{Event, Tell};
use crate::gpu::Gpu;
use crate::guest::Guests;
use crate::host::{self, Synthetic};
use crate::net::Net;
use crate::share::{self, Room};
use crate::telemetry::{Stage, Telemetry, ticks_per_ms};
use crate::usage::Usage;
use crate::viewer::{self, Feed};
use crate::watch::{Door, Shared};
use anyhow::Result;
use iroh::{EndpointAddr, SecretKey};
use std::sync::atomic::Ordering::Relaxed;
use std::sync::mpsc::channel;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::runtime::Runtime;

const NET: Net = Net::Internet { relay: None, ports: true };

fn quantiles(name: &str, mut v: Vec<f64>) {
    if v.is_empty() {
        return;
    }
    v.sort_by(f64::total_cmp);
    let at = |q: f64| v[((v.len() - 1) as f64 * q).round() as usize];
    println!("{name:<26} p50 {:6.1}  p95 {:6.1}  p99 {:6.1}  max {:6.1} ms", at(0.5), at(0.95), at(0.99), at(1.0));
}

fn tell(from: Instant) -> Tell {
    Arc::new(move |event| {
        let at = from.elapsed().as_secs_f64();
        match event {
            Event::Calmer(name) => println!("{at:6.1} s  beam says: fewer pictures of {name:?}"),
            Event::Undecodable(e) => println!("{at:6.1} s  cannot decode: {e}"),
            Event::Overwhelmed => println!("{at:6.1} s  this PC cannot keep up at all"),
            _ => {}
        }
    })
}

pub fn host(code: &str, format: Format, seconds: u32, viewers: usize, two: bool, vivid: bool) -> Result<()> {
    let from = Instant::now();
    let runtime = Runtime::new()?;
    let room = Room::new(format, viewers, false, Guests::anyone(viewers).telling(tell(from)));
    room.orders.iter().for_each(|o| o.vivid.store(vivid, Relaxed));
    room.put(0, "first".into());
    if two {
        room.put(1, "second".into());
        room.let_choose(true);
    }
    let _endpoint = runtime.block_on(share::open(&NET, &room, share::Entry::code(Secrets::derive(code))))?;
    println!("open: {}x{} at {} fps, up to {} Mbps", format.width, format.height, format.fps, format.bitrate / 1_000_000);
    runtime.spawn({
        let room = room.clone();
        async move { room.balance().await }
    });
    while room.watchers().len() < viewers {
        std::thread::sleep(Duration::from_millis(20));
        anyhow::ensure!(from.elapsed() < Duration::from_secs(600), "nobody came");
    }
    println!("{:6.1} s  all {viewers} are in", from.elapsed().as_secs_f64());
    std::thread::sleep(Duration::from_secs(1));
    let usage = Usage::start()?;
    let places = if two { 2 } else { 1 };
    let made = [const { Mutex::new(Vec::<(u32, usize, i64)>::new()) }; 2];
    let bytes = [const { Mutex::new((0u64, 0u32)) }; 2];
    std::thread::scope(|scope| -> Result<()> {
        let all: Vec<_> = (0..places)
            .map(|place| {
                let (room, made, bytes) = (&room, &made[place], &bytes[place]);
                scope.spawn(move || -> Result<()> {
                    let gpu = Gpu::new()?;
                    let mut source = Synthetic::new(&gpu, format.width, format.height)?;
                    let (mut size, mut colours) = ((format.width, format.height), false);
                    host::run(
                        &gpu,
                        &mut source,
                        |_| format,
                        format.fps * seconds,
                        &room.orders[place],
                        |number, stage, time| made.lock().unwrap().push((number, stage as usize, time)),
                        |packet| {
                            let mut b = bytes.lock().unwrap();
                            (b.0, b.1) = (b.0 + packet.data.len() as u64, b.1 + packet.key as u32);
                            if packet.vivid != std::mem::replace(&mut colours, packet.vivid) {
                                let at = packet.number as f64 / format.fps as f64;
                                println!("picture {place}: full colour {} from {at:.1} s", if colours { "on" } else { "off" });
                            }
                            if packet.size != size {
                                size = packet.size;
                                let at = packet.number as f64 / format.fps as f64;
                                println!("picture {place}: {}x{} from {at:.1} s", size.0, size.1);
                            }
                            room.send(place, &packet);
                            true
                        },
                    )
                })
            })
            .collect();
        for one in all {
            one.join().expect("the encoder crashed")?;
        }
        Ok(())
    })?;
    let usage = usage.stop();
    std::thread::sleep(Duration::from_millis(500));
    for w in room.watchers() {
        println!(
            "viewer sees {}: {:?}, rate {:?}, held back {}",
            w.sees,
            w.route.map(|r| (r.relayed, r.rtt)),
            w.rate,
            w.held_back
        );
    }
    runtime.block_on(room.end());
    for place in 0..places {
        let marks = made[place].lock().unwrap();
        let taken: std::collections::HashMap<u32, i64> =
            marks.iter().filter(|m| m.1 == Stage::Taken as usize).map(|m| (m.0, m.2)).collect();
        let encode: Vec<f64> = marks
            .iter()
            .filter(|m| m.1 == Stage::Encoded as usize)
            .filter_map(|m| Some((m.2 - taken.get(&m.0)?) as f64 / ticks_per_ms()))
            .collect();
        let (sum, keys) = *bytes[place].lock().unwrap();
        println!(
            "picture {place}: {} encoded, {:.1} a second, {:.1} Mbps, {keys} keyframes",
            encode.len(),
            encode.len() as f64 / seconds as f64,
            sum as f64 * 8.0 / seconds as f64 / 1e6
        );
        quantiles("  convert and encode", encode);
    }
    println!("processor {:.2} cores", usage.cpu_cores);
    for (engine, percent) in usage.gpu {
        println!("graphics {engine}: {percent:.0}%");
    }
    Ok(())
}

pub fn watch(code: &str, format: Format, seconds: u32, other: bool) -> Result<()> {
    let from = Instant::now();
    let runtime = Runtime::new()?;
    let secrets = Secrets::derive(code);
    let to = EndpointAddr::new(secrets.host.public());
    let gpu = Gpu::new()?;
    let telemetry = Telemetry::new(&gpu, (format.fps * seconds) as usize)?;
    _ = telemetry.full.set(format.width);
    let av1 = can_decode(&gpu, Coding::Av1, (format.width, format.height));
    let door = Arc::new(runtime.block_on(Door::new(NET, to, secrets, av1, SecretKey::generate()))?);
    let session = runtime.block_on(door.persist(Duration::from_secs(300)))?;
    println!("in after {:.1} s, {}", from.elapsed().as_secs_f64(), if av1 { "AV1" } else { "HEVC" });
    // Locked down, as in the app.
    let shared = Shared::new(true, tell(from));
    shared.choose(other.then_some(1));
    shared.vivid.0.store(can_decode(&gpu, Coding::Hevc, (8192, 4320)), Relaxed);
    let usage = Usage::start()?;
    let (tx, packets) = channel();
    runtime.spawn({
        let (door, shared) = (door.clone(), shared.clone());
        async move { door.stay(session, tx, &shared).await }
    });
    let feed = Feed { packets, shared: Some(shared), caged: true, led: None };
    let watched = viewer::run(&gpu, feed, (format.width, format.height), Some(telemetry.clone()));
    let usage = usage.stop();
    runtime.block_on(door.close());
    telemetry.finish();
    watched?;
    let seen = telemetry.seen.lock().unwrap();
    // With two pictures, each counts from a start of its own. The number in the picture has to be that of its packet.
    let wrong: Vec<_> = seen.iter().filter(|(n, read)| *read != [Some(*n); 2]).collect();
    println!("checked {} pictures, {} wrong, {} not checked", seen.len(), wrong.len(), telemetry.missed.load(Relaxed));
    for (n, read) in wrong.iter().take(5) {
        println!("  picture {n} says {read:?}");
    }
    let rows = telemetry.frames.lock().unwrap();
    let times = |stage: Stage| -> Vec<(usize, f64)> {
        rows.iter()
            .enumerate()
            .filter(|(_, r)| r[stage as usize] != 0)
            .map(|(n, r)| (n, r[stage as usize] as f64 / ticks_per_ms()))
            .collect()
    };
    let (decoded, drawn) = (times(Stage::Decoded), times(Stage::Drawn));
    let (Some(first), Some(last)) = (drawn.first(), drawn.last()) else {
        println!("no picture was shown");
        return Ok(());
    };
    let long = (last.0 - first.0 + 1) as f64 / format.fps as f64;
    println!(
        "{} decoded and {} shown of {} between the first and the last, {:.1} a second for {long:.1} s",
        decoded.len(),
        drawn.len(),
        last.0 - first.0 + 1,
        drawn.len() as f64 / long
    );
    let mut steps = std::collections::BTreeMap::new();
    drawn.windows(2).for_each(|w| *steps.entry(w[1].0 - w[0].0).or_insert(0) += 1);
    println!("steps from one shown picture to the next: {steps:?}");
    let every = 1000.0 / format.fps as f64;
    let late = |all: &[(usize, f64)]| -> Vec<(usize, f64)> {
        let raw: Vec<_> = all.iter().map(|(n, t)| (*n, t - *n as f64 * every)).collect();
        let least = raw.iter().map(|r| r.1).fold(f64::MAX, f64::min);
        raw.into_iter().map(|(n, t)| (n, t - least)).collect()
    };
    let shown = late(&drawn);
    quantiles("decoded, behind the best", late(&decoded).iter().map(|l| l.1).collect());
    quantiles("shown, behind the best", shown.iter().map(|l| l.1).collect());
    let row = |a: Stage, b: Stage| -> Vec<f64> {
        rows.iter()
            .filter(|r| r[a as usize] != 0 && r[b as usize] != 0)
            .map(|r| (r[b as usize] - r[a as usize]) as f64 / ticks_per_ms())
            .collect()
    };
    quantiles("arrived to decoded", row(Stage::Received, Stage::Decoded));
    quantiles("decoded to shown", row(Stage::Decoded, Stage::Drawn));
    quantiles("between shown pictures", drawn.windows(2).map(|w| w[1].1 - w[0].1).collect());
    let mut gaps: Vec<_> = drawn.windows(2).map(|w| (w[1].1 - w[0].1, w[0].0 as f64 / format.fps as f64)).collect();
    gaps.sort_by(|a, b| b.0.total_cmp(&a.0));
    println!(
        "longest freezes: {}",
        gaps.iter().take(5).map(|(g, at)| format!("{g:.0} ms at {at:.1} s")).collect::<Vec<_>>().join(", ")
    );
    println!("second: shown, most behind in ms");
    let mut line = String::new();
    for s in 0..seconds {
        let of: Vec<f64> = shown.iter().filter(|(n, _)| (*n as u32) / format.fps == s).map(|l| l.1).collect();
        line += &format!("{s}: {}, {:.0} | ", of.len(), of.iter().copied().fold(0.0, f64::max));
    }
    println!("{line}");
    println!("processor {:.2} cores", usage.cpu_cores);
    for (engine, percent) in usage.gpu {
        println!("graphics {engine}: {percent:.0}%");
    }
    Ok(())
}
