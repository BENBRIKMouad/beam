mod audio;
mod bench;
mod cage;
mod capture;
mod code;
mod codec;
mod draw;
mod friends;
mod gpu;
mod guest;
mod hdr;
mod host;
mod ladder;
mod link;
mod moving;
mod net;
mod pace;
mod pair;
mod pause;
mod private;
mod share;
mod sound;
mod telemetry;
#[cfg(test)]
mod tests;
mod usage;
mod viewer;
mod watch;

use anyhow::{Context, Result, anyhow, bail, ensure};
use capture::{Capture, Target};
use clap::{Args, Parser, Subcommand};
use code::Secrets;
use codec::{Coding, Encoder, Format, can_decode};
use friends::{Book, Friend};
use gpu::Gpu;
use guest::Guests;
use iroh::{Endpoint, EndpointAddr, PublicKey, RelayUrl, SecretKey, TransportAddr};
use net::Net;
use pause::Pause;
use share::{Entry, Room};
use std::io::IsTerminal;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;
use tokio::runtime::Runtime;
use tokio::task::JoinSet;
use watch::{Door, Shared};
use windows::Win32::UI::HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext};

/// croc, but for screen sharing. Without a code it shares, with one it watches.
#[derive(Parser)]
#[command(version, args_conflicts_with_subcommands = true)]
struct Cli {
    #[command(subcommand)]
    command: Option<Command>,
    /// Code of the share to watch, like maple-orbit-tundra-fig-quill
    #[arg(num_args = 1.., conflicts_with_all = ["monitor", "window", "list", "size", "fps", "bitrate", "no_audio", "max_viewers", "no_ask"])]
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
    /// How many friends you expect. Once that many were let in, the code lets in nobody else [default: 4]
    #[arg(long, value_name = "N")]
    max_viewers: Option<usize>,
    /// Let in everyone who has the code, without asking you first
    #[arg(long)]
    no_ask: bool,
    /// Your own iroh relay, for when no direct connection is possible. Give it on both sides
    #[arg(long, value_name = "URL")]
    relay: Option<RelayUrl>,
    /// Only over Tailscale or the local network, without any public server. To watch, use the command that the
    /// host sees, which adds an address
    #[arg(long, value_name = "ADDRESS", num_args = 0..=1, require_equals = true, conflicts_with = "relay")]
    private: Option<Option<String>>,
    /// Watch with the video decoded in a locked-down process that cannot reach your files or the network
    #[arg(long)]
    sandbox: bool,
    /// Pair with a friend's PC, once and with a code. Afterwards no codes are needed
    #[arg(long, conflicts_with_all = ["paired", "watch", "friends", "forget"])]
    pair: bool,
    /// Share with the friends you are paired with, and nobody else
    #[arg(long, conflicts_with_all = ["code", "watch", "friends", "forget", "no_ask"])]
    paired: bool,
    /// Watch a friend you are paired with, who shares with --paired
    #[arg(long, value_name = "FRIEND", conflicts_with_all = ["code", "friends", "forget"])]
    watch: Option<String>,
    /// List the friends you are paired with
    #[arg(long, conflicts_with_all = ["code", "forget"])]
    friends: bool,
    /// Remove a friend. They cannot watch you any more, even if you are sharing right now
    #[arg(long, value_name = "FRIEND", conflicts_with = "code")]
    forget: Option<String>,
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
        /// Decode in a locked-down process
        #[arg(long, conflicts_with = "capture")]
        sandbox: bool,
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
        #[arg(long)]
        relay: bool,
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
    cage::enter();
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
        Some(Command::BenchHost { code, size: (width, height), fps, bitrate, seconds, clicker, relay }) => {
            bench::host_process(&code, Format { width, height, fps, bitrate }, seconds, clicker, relay)
        }
        Some(Command::Bench { video, capture: true, load, seconds, .. }) => {
            bench::captured(video.fps, video.bitrate.map(|m| m * 1_000_000), seconds, load)
        }
        Some(Command::Bench { video, size, seconds, link: Some(kind), hevc, sandbox, .. }) => {
            bench::networked(format(size, &video), seconds, kind, hevc, sandbox)
        }
        Some(Command::Bench { video, size, seconds, sandbox, .. }) => bench::synthetic(format(size, &video), seconds, sandbox),
        None if cli.list => {
            for (n, monitor) in capture::monitors().iter().enumerate() {
                println!("monitor {}  {}", n + 1, monitor.name);
            }
            for window in capture::windows() {
                println!("window     {}", window.name);
            }
            Ok(())
        }
        None if cli.friends => {
            let friends = Book::open()?.friends()?;
            if friends.is_empty() {
                println!("You are not paired with anyone yet. To do that: beam --pair");
            }
            for friend in friends {
                println!("{}", friend.name);
            }
            Ok(())
        }
        None if cli.forget.is_some() => {
            let name = cli.forget.unwrap_or_default();
            Book::open()?.forget(&name)?;
            println!("Removed {name}. They cannot watch you any more, and you cannot watch them.");
            println!("If you paired with the same PC under another name too, remove that as well.");
            Ok(())
        }
        None if cli.pair => {
            let watching = !cli.code.is_empty();
            let code = if watching { typed(&cli.code)? } else { code::generate() };
            let (net, address) = network(cli.relay, cli.private, watching)?;
            pair(&code, &net, watching, address)
        }
        None if cli.watch.is_some() => {
            let friend = Book::open()?.find(&cli.watch.unwrap_or_default())?;
            let (net, address) = network(cli.relay, cli.private, true)?;
            // A share keeps the keys of the day it began on, and clocks differ.
            let today = friends::today();
            let keys = |days: &[u64]| days.iter().map(|d| (SecretKey::generate(), friend.secrets(false, *d))).collect();
            let tries = vec![(keys(&[today]), 6), (keys(&[today - 1, today + 1]), 8), (keys(&[today]), 6)];
            watch(net, address, tries, Some(&friend.name), cli.sandbox)
        }
        None if !cli.code.is_empty() => {
            let secrets = Secrets::derive(&typed(&cli.code)?);
            let (net, address) = network(cli.relay, cli.private, true)?;
            watch(net, address, vec![(vec![(identity(&secrets), secrets)], 20)], None, cli.sandbox)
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
            let suit = |size| format(suitable(cli.size.unwrap_or(size)), &cli.video);
            let (net, _) = network(cli.relay, cli.private, false)?;
            let who = if cli.paired {
                let friends = Book::open()?.friends()?;
                ensure!(!friends.is_empty(), "You are not paired with anyone yet. To do that: beam --pair");
                ensure!(alone("paired share"), "This PC already shares with your paired friends. Stop that one first.");
                Who::Paired(friends)
            } else {
                Who::Code { ask: !cli.no_ask }
            };
            share(&target, suit, !cli.no_audio, cli.max_viewers, net, who)
        }
    }
}

/// The words of a code. An address among them means that a space took the place of the "=".
fn typed(words: &[String]) -> Result<String> {
    if let Some(address) = words.iter().find(|w| w.parse::<SocketAddr>().is_ok()) {
        bail!("Write the address without a space: --private={address}");
    }
    code::parse(&words.join(" "))
}

/// Where to look for the other side, and for a private share its address.
fn network(relay: Option<RelayUrl>, private: Option<Option<String>>, watching: bool) -> Result<(Net, Option<SocketAddr>)> {
    match (private, watching) {
        (None, _) => Ok((Net::Internet { relay }, None)),
        (Some(None), false) => Ok((private::host()?, None)),
        (Some(None), true) => bail!(
            "For the private mode, this side needs an address too. Use the whole command that the other side sees. It ends\n\
             like this: --private=100.101.102.103:51234"
        ),
        (Some(Some(address)), true) => {
            let address = private::address(&address)?;
            Ok((private::viewer(address)?, Some(address)))
        }
        (Some(Some(_)), false) => bail!("To share, use --private without an address. To watch, the code is missing."),
    }
}

/// Where a private endpoint can be reached, in each of its networks.
fn places(networks: &[private::Near], endpoint: &Endpoint) -> Vec<(SocketAddr, String)> {
    let sockets = endpoint.bound_sockets();
    let place = |near: &private::Near| {
        let at = sockets.iter().find(|s| s.ip() == near.address.addr())?;
        Some((*at, if near.tailscale { "over Tailscale".into() } else { format!("in the local network ({})", near.name) }))
    };
    networks.iter().filter_map(place).collect()
}

/// Says how a friend gets in. Without a private network, `command` is all they need.
fn invite(net: &Net, endpoint: &Endpoint, command: &str) {
    let copied = |text: &str| if copy(text).is_ok() { "  (copied to clipboard)" } else { "" };
    let Net::Private(networks) = net else { return println!("    {command}{}", copied(command)) };
    for (n, (at, place)) in places(networks, endpoint).into_iter().enumerate() {
        let command = format!("{command} --private={at}");
        println!("    {command}    {place}{}", if n == 0 { copied(&command) } else { "" });
    }
}

fn pair(code: &str, net: &Net, watching: bool, address: Option<SocketAddr>) -> Result<()> {
    ensure!(std::io::stdin().is_terminal(), "Pairing asks you questions, which needs a terminal.");
    let (book, runtime) = (Book::open()?, Runtime::new()?);
    // Before anybody is asked anything.
    book.check()?;
    let secrets = Secrets::derive(code);
    let (endpoint, host) = if watching {
        println!("Connecting. This can take a few seconds.");
        let mut host = EndpointAddr::new(secrets.host.public());
        host.addrs.extend(address.map(TransportAddr::Ip));
        (runtime.block_on(pair::visitor(net))?, Some(host))
    } else {
        let endpoint = runtime.block_on(pair::open(net, &secrets))?;
        if !matches!(net, Net::Private(_)) {
            _ = runtime.block_on(async { tokio::time::timeout(Duration::from_secs(10), endpoint.online()).await });
        }
        println!("To pair, your friend runs this command. Send it privately. It works once, for ten minutes.");
        invite(net, &endpoint, &format!("beam --pair {code}"));
        (endpoint, None)
    };
    let result = runtime.block_on(pair::run(net, secrets, endpoint, host, &book));
    // A question that nobody waits for any more may still wait for the keyboard.
    runtime.shutdown_background();
    result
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

/// Who may watch.
enum Who {
    Code { ask: bool },
    Paired(Vec<Friend>),
}

fn share(
    target: &Target,
    suit: impl Fn((u32, u32)) -> Format,
    sound: bool,
    max_viewers: Option<usize>,
    net: Net,
    who: Who,
) -> Result<()> {
    let ask = matches!(who, Who::Code { ask: true });
    ensure!(
        !ask || std::io::stdin().is_terminal(),
        "beam asks you before it lets someone in, which needs a terminal. With --no-ask, everyone who has the code gets in."
    );
    let format = suit(target.size()?);
    // First whatever can fail on this PC, then the network.
    let gpu = Gpu::new()?;
    let mut source = Capture::new(&gpu, target, format.fps)?;
    Encoder::new(&gpu, format, Coding::Hevc)?;

    let runtime = Runtime::new()?;
    let most = max_viewers.unwrap_or(match &who {
        Who::Code { .. } => 4,
        Who::Paired(friends) => friends.len(),
    });
    let own_relay = matches!(net, Net::Internet { relay: Some(_) });
    let room = Room::new(format, most, own_relay, if ask { Guests::ask(most) } else { Guests::anyone(most) });
    let online = |endpoint: &Endpoint| {
        let online = async { tokio::time::timeout(Duration::from_secs(10), endpoint.online()).await.is_ok() };
        if !matches!(net, Net::Private(_)) && !runtime.block_on(online) {
            println!("  No relay answered, so only viewers who can reach this PC directly will get in.");
        }
    };
    match who {
        Who::Code { .. } => {
            let code = code::generate();
            let endpoint = runtime.block_on(share::open(&net, &room, Entry::code(Secrets::derive(&code))))?;
            println!("Sharing {}. Ctrl+C stops.", target.name);
            online(&endpoint);
            if matches!(net, Net::Private(_)) {
                println!("  Private: no public server is used. Your friend runs this whole command:");
                invite(&net, &endpoint, &format!("beam {code}"));
            } else {
                let copied = if copy(&code).is_ok() { "  (copied to clipboard)" } else { "" };
                println!("  Code: {code}{copied}");
            }
            if !ask {
                println!("  Everyone who has the code gets in, without asking you.");
            }
        }
        Who::Paired(friends) => {
            // Each friend has a way in of their own. So one who was removed does not even learn that we share.
            let mut entries = Vec::new();
            for friend in friends {
                let entry = Entry::friend(friend.name.clone(), friend.secrets(true, friends::today()));
                let guest = entry.guest();
                entries.push((friend, guest, runtime.block_on(share::open(&net, &room, entry))?));
            }
            println!("Sharing {}. Ctrl+C stops.", target.name);
            online(&entries[0].2);
            println!("  These friends can watch, without a question. They run beam --watch and your name.");
            for (friend, _, endpoint) in &entries {
                println!("    {}", friend.name);
                if let Net::Private(networks) = &net {
                    for (at, place) in places(networks, endpoint) {
                        println!("      private, so they have to add --private={at}    {place}");
                    }
                }
            }
            runtime.spawn(watch_book(Book::open()?, room.clone(), entries));
        }
    }
    runtime.spawn({
        let room = room.clone();
        async move {
            if tokio::signal::ctrl_c().await.is_ok() {
                room.end().await;
                std::process::exit(0);
            }
        }
    });
    if target.program().is_none() {
        println!("  Everything on this monitor can be seen, also messages and passwords that pop up.");
        println!("  To share a single window instead: beam --window \"part of its title\"");
    }
    let pause = Pause::new(room.clone());
    println!("  To pause: {}.", Pause::how());
    std::thread::spawn({
        let room = room.clone();
        move || {
            let input = std::io::stdin();
            loop {
                let mut line = String::new();
                match input.read_line(&mut line) {
                    // In a terminal this is only Ctrl+Z or a strange character, and more can follow.
                    Ok(0) | Err(_) if input.is_terminal() => std::thread::sleep(Duration::from_millis(200)),
                    Ok(0) | Err(_) => return,
                    Ok(_) if line.trim().eq_ignore_ascii_case("p") => pause.press(),
                    Ok(_) => room.guests.answer(&line),
                }
            }
        }
    });
    if sound {
        let room = room.clone();
        let what = target.program().map_or(sound::Audience::Monitor, sound::Audience::Program);
        std::thread::spawn(move || sound::share(what, || room.orders.sound(), |piece| room.send_sound(piece)));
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
    runtime.block_on(room.end());
    ended
}

/// Throws out friends who are removed while we share.
async fn watch_book(book: Book, room: Arc<Room>, mut entries: Vec<(Friend, Option<PublicKey>, Endpoint)>) {
    while !entries.is_empty() {
        tokio::time::sleep(Duration::from_secs(1)).await;
        let Ok(now) = book.friends() else { continue };
        for (friend, guest, endpoint) in entries.extract_if(.., |(f, ..)| !now.iter().any(|n| n.secret == f.secret)) {
            println!("  - {} was removed", friend.name);
            guest.inspect(|g| room.remove(*g));
            endpoint.close().await;
        }
    }
}

/// Whether this is the only beam here that does something. It counts until the program ends.
fn alone(what: &str) -> bool {
    use windows::Win32::Foundation::{ERROR_ALREADY_EXISTS, GetLastError};
    use windows::Win32::System::Threading::CreateMutexW;
    use windows::core::HSTRING;
    let made = unsafe { CreateMutexW(None, true, &HSTRING::from(format!("Local\\beam {what}"))) };
    made.is_ok() && unsafe { GetLastError() } != ERROR_ALREADY_EXISTS
}

/// The same for the same code, so that whoever closes the program can come back. A second viewer on this PC
/// needs another one, because the network knows only one place for each.
fn identity(secrets: &Secrets) -> SecretKey {
    let Ok(pc) = Book::open().and_then(|b| b.this_pc()) else { return SecretKey::generate() };
    let identity = secrets.viewer(&pc);
    if alone(&identity.public().to_string()) { identity } else { SecretKey::generate() }
}

/// Our identity, and the secrets we share with the host.
type Keys = Vec<(SecretKey, Secrets)>;

/// `tries` are keys to try at once, and for how many seconds. `address` is where a private share is.
fn watch(net: Net, address: Option<SocketAddr>, tries: Vec<(Keys, u64)>, friend: Option<&str>, caged: bool) -> Result<()> {
    let gpu = Gpu::new()?;
    // Everyone needs this, whatever the host will send.
    ensure!(
        can_decode(&gpu, Coding::Hevc, (1920, 1080)),
        "{} cannot decode HEVC video, so this PC cannot watch.",
        gpu.maker()?.1
    );
    let runtime = Runtime::new()?;
    if caged {
        // Before anybody is asked to let us in.
        cage::Cage::start("sound")?;
    }
    println!("Connecting. This can take a few seconds.");
    let av1 = can_decode(&gpu, Coding::Av1, (8192, 4320));
    let (door, session) = runtime.block_on(async {
        let mut failed = None;
        for (keys, seconds) in tries {
            let mut joining = JoinSet::new();
            let mut doors = Vec::new();
            for (identity, secrets) in keys {
                let mut host = EndpointAddr::new(secrets.host.public());
                host.addrs.extend(address.map(TransportAddr::Ip));
                let door = Arc::new(Door::new(net.clone(), host, secrets, av1, identity).await?);
                doors.push(door.clone());
                joining.spawn(async move {
                    let session = door.persist(Duration::from_secs(seconds)).await;
                    (door, session)
                });
            }
            let mut result = None;
            while let Some(joined) = joining.join_next().await {
                match joined? {
                    (door, Ok(session)) => {
                        result = Some(Ok((door, session)));
                        break;
                    }
                    (_, Err(e)) if e.is::<net::Bye>() => {
                        result = Some(Err(e));
                        break;
                    }
                    (_, Err(e)) => failed = Some(e),
                }
            }
            joining.abort_all();
            // Those that did not fit should not stay on the network.
            for door in doors {
                if !matches!(&result, Some(Ok((best, _))) if Arc::ptr_eq(best, &door)) {
                    tokio::spawn(async move { door.close().await });
                }
            }
            if let Some(result) = result {
                return result;
            }
        }
        let failed = failed.expect("there is at least one key");
        Err(match friend {
            Some(name) if address.is_none() => anyhow!(
                "Could not reach {name}. They have to share with beam --paired. If they do, they may have removed you, or one of \
                 you has another beam version or a wrong date."
            ),
            _ => failed,
        })
    })?;
    let size = (session.welcome.width, session.welcome.height);
    ensure!(can_decode(&gpu, Coding::Hevc, size), "{} cannot decode video of {}x{}.", gpu.maker()?.1, size.0, size.1);
    println!("Watching {}x{}@{}. F11 fullscreen, M mute, S stats, Esc quit.", size.0, size.1, session.welcome.fps);

    let shared = Shared::new(caged);
    runtime.spawn({
        let door = door.clone();
        async move {
            if tokio::signal::ctrl_c().await.is_ok() {
                door.close().await;
                std::process::exit(0);
            }
        }
    });
    let (frames, packets) = std::sync::mpsc::channel();
    let receiving = runtime.spawn({
        let (door, shared) = (door.clone(), shared.clone());
        async move { door.stay(session, frames, &shared).await }
    });
    let watched = viewer::run(&gpu, viewer::Feed { packets, shared: Some(shared), caged }, size, None);
    if receiving.is_finished()
        && let Ok(Some(reason)) = runtime.block_on(receiving)
    {
        println!("{reason}");
    }
    runtime.block_on(door.close());
    watched
}

/// Copies a share code. It is a key, so Windows should neither remember it nor send it to other devices.
fn copy(text: &str) -> Result<()> {
    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::System::DataExchange::*;
    use windows::Win32::System::Memory::*;
    use windows::core::w;
    const CF_UNICODETEXT: u32 = 13;
    let text: Vec<u16> = text.encode_utf16().chain([0]).collect();
    // Windows owns the memory from here on.
    let put = |format: u32, data: &[u16]| unsafe {
        let memory = GlobalAlloc(GMEM_MOVEABLE, data.len() * 2)?;
        std::ptr::copy_nonoverlapping(data.as_ptr(), GlobalLock(memory) as *mut u16, data.len());
        _ = GlobalUnlock(memory);
        SetClipboardData(format, Some(HANDLE(memory.0))).map(|_| ())
    };
    unsafe {
        OpenClipboard(None)?;
        // Each of these holds a 32-bit zero, for "no".
        let done = EmptyClipboard()
            .and_then(|_| put(RegisterClipboardFormatW(w!("CanIncludeInClipboardHistory")), &[0; 2]))
            .and_then(|_| put(RegisterClipboardFormatW(w!("CanUploadToCloudClipboard")), &[0; 2]))
            .and_then(|_| put(CF_UNICODETEXT, &text));
        CloseClipboard()?;
        done?;
    }
    Ok(())
}
