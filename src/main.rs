//! The command line of beam: reads what is asked for, and puts what happens into words.
use anyhow::{Context, Result, bail, ensure};
use beam::care::{Aim, Care};
use beam::codec::{Engine, Format};
use beam::engine::{self, Control, DISCORD, Host, Limits, Options, Pairing, Remote, Share, Watch, Who};
use beam::event::{Back, By, Event, Failure, Invitation, NoAnswer, Place, Tell, Unasked, Viewer};
use beam::friends::{Asks, Book};
use beam::jukebox::Sounds;
use beam::net::{Net, Route};
use beam::nudge::Hello;
use beam::pause::{self, Pause};
use beam::{bench, capture, code, far, gifs, moving, private};
use clap::{Args, Parser, Subcommand};
use iroh::RelayUrl;
use std::io::IsTerminal;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

/// Share a window or monitor from the terminal, or watch a share by entering its code.
#[derive(Parser)]
#[command(version, args_conflicts_with_subcommands = true)]
struct Cli {
    #[command(subcommand)]
    command: Option<Command>,
    /// Code of the share to watch, like copper-otter-lantern-walnut-quill
    #[arg(num_args = 1.., conflicts_with_all = ["monitor", "window", "list", "size", "fps", "bitrate", "prefer", "coarse", "log", "no_audio", "max_viewers", "no_ask", "no_away", "gif"])]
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
    /// Output video dimensions, such as 1920x1080 [default: the source's original dimensions]
    #[arg(long, value_name = "WxH", value_parser = parse_size)]
    size: Option<(u32, u32)>,
    #[command(flatten)]
    video: Video,
    /// Choose what encodes and decodes the video on this PC. The other person can use a different one
    #[arg(long, value_name = "ENGINE", value_enum, global = true, default_value = "ffmpeg")]
    engine: Engine,
    /// Choose what the stream preserves when bandwidth is limited: auto lowers frame rate before picture size; motion
    /// aims for at least 30 fps by reducing detail and size; text preserves detail and lowers frame rate first, with
    /// full colour where every PC supports it [default: auto]
    #[arg(long, value_name = "WHAT", value_enum)]
    prefer: Option<Care>,
    /// How much picture detail may be reduced before beam lowers the frame rate, or for text the picture size (1-50).
    /// Lower values preserve more detail [default: 32 for auto, 42 for motion, 45 for text]
    #[arg(long, value_name = "N", value_parser = clap::value_parser!(u8).range(1..=50))]
    coarse: Option<u8>,
    /// Say how the stream changes: its size, fps, bitrate and coding
    #[arg(long)]
    log: bool,
    /// Share video without audio
    #[arg(long)]
    no_audio: bool,
    /// Maximum number of people allowed to join this share. Once this many people have been admitted, the code cannot
    /// admit anyone else [default: 4]
    #[arg(long, value_name = "N")]
    max_viewers: Option<usize>,
    /// Let anyone with the share code join immediately, without approval. Anyone the code is forwarded to can also join
    #[arg(long)]
    no_ask: bool,
    /// Continue sharing while this PC is locked. Otherwise, sharing pauses and viewers see a GIF with no shared audio
    /// until you return
    #[arg(long)]
    no_away: bool,
    /// Show viewers this GIF during a pause, instead of the one from beam
    #[arg(long, value_name = "FILE")]
    gif: Option<PathBuf>,
    /// URL of a custom iroh relay to use when a direct connection cannot be established. Configure the same relay on
    /// both PCs
    #[arg(long, value_name = "URL")]
    relay: Option<RelayUrl>,
    /// Use only Tailscale or the local network; public discovery and relay servers are not used. To watch, run the full
    /// command shown by the person sharing, including its network address
    #[arg(long, value_name = "ADDRESS", num_args = 0..=1, require_equals = true, conflicts_with = "relay")]
    private: Option<Option<String>>,
    /// What it asked for is always so now: the video is decoded in a locked-down process
    #[arg(long = "sandbox", hide = true)]
    _sandbox: bool,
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
    /// Maximum video frame rate, in frames per second (fps)
    #[arg(long, default_value_t = 120, value_parser = clap::value_parser!(u32).range(1..=240))]
    fps: u32,
    /// Maximum video bitrate for each viewer, in megabits per second (Mbps) [default: based on picture size, frame rate
    /// and --prefer]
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
        /// What counts when there is no room for everything
        #[arg(long, value_enum, default_value = "motion", conflicts_with = "capture")]
        prefer: Care,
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
        #[arg(long, value_enum, default_value = "motion")]
        prefer: Care,
    },
    #[command(hide = true)]
    Clicks {
        seconds: u32,
        #[arg(long)]
        detach: bool,
    },
    /// Shares the pictures of `bench` with viewers on other PCs, who use `far-watch`
    #[command(hide = true)]
    FarHost {
        code: String,
        #[arg(value_parser = parse_size)]
        size: (u32, u32),
        fps: u32,
        seconds: u32,
        viewers: usize,
        /// Two pictures at once
        #[arg(long)]
        two: bool,
        #[arg(long, value_enum, default_value = "motion")]
        prefer: Care,
    },
    /// Watches them, and checks every picture
    #[command(hide = true)]
    FarWatch {
        code: String,
        #[arg(value_parser = parse_size)]
        size: (u32, u32),
        fps: u32,
        seconds: u32,
        /// The second picture
        #[arg(long)]
        other: bool,
    },
    #[command(hide = true)]
    MovingPicture { work_ms: f32 },
}

fn parse_size(text: &str) -> Result<(u32, u32)> {
    let (w, h) = text.split_once('x').context("expected a size like 3440x1440")?;
    Ok((w.parse()?, h.parse()?))
}

fn main() -> std::process::ExitCode {
    beam::begin();
    match run(Cli::parse()) {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e:#}");
            std::process::ExitCode::FAILURE
        }
    }
}

fn run(cli: Cli) -> Result<()> {
    cli.engine.choose();
    let bitrate = |video: &Video| video.bitrate.map(|m| m * 1_000_000);
    let format = |size, video: &Video| engine::format(size, video.fps, bitrate(video));
    match cli.command {
        Some(Command::MovingPicture { work_ms }) => moving::run(work_ms),
        Some(Command::Clicks { seconds, detach }) => bench::click(seconds, detach),
        Some(Command::BenchHost { code, size: (width, height), fps, bitrate, seconds, clicker, relay, prefer }) => {
            bench::host_process(&code, Format { width, height, fps, bitrate }, prefer, seconds, clicker, relay)
        }
        Some(Command::FarHost { code, size, fps, seconds, viewers, two, prefer }) => {
            far::host(&code, engine::format(size, fps, None), prefer, seconds, viewers, two)
        }
        Some(Command::FarWatch { code, size, fps, seconds, other }) => {
            far::watch(&code, engine::format(size, fps, None), seconds, other)
        }
        Some(Command::Bench { video, capture: true, load, seconds, .. }) => {
            bench::captured(video.fps, bitrate(&video), seconds, load)
        }
        Some(Command::Bench { video, size, seconds, link: Some(kind), hevc, sandbox, prefer, .. }) => {
            bench::networked(format(size, &video), prefer, seconds, kind, hevc, sandbox)
        }
        Some(Command::Bench { video, size, seconds, sandbox, prefer, .. }) => {
            bench::synthetic(format(size, &video), prefer, seconds, sandbox)
        }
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
                println!("{}", Failure::NoFriends);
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
            let visiting = !cli.code.is_empty();
            let code = if visiting { typed(&cli.code)? } else { code::generate() };
            let (net, address) = network(cli.relay, cli.private, visiting)?;
            pair(net, &code, visiting, address)
        }
        None if cli.watch.is_some() => {
            let friend = Book::open()?.find(&cli.watch.unwrap_or_default())?;
            let (net, address) = network(cli.relay, cli.private, true)?;
            watch(net, address, Host::friend(&friend))
        }
        None if !cli.code.is_empty() => {
            let code = typed(&cli.code)?;
            let (net, address) = network(cli.relay, cli.private, true)?;
            watch(net, address, Host::code(&code))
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
            let (net, _) = network(cli.relay, cli.private, false)?;
            let who = if cli.paired {
                Who::Paired(Book::open()?.friends()?)
            } else {
                ensure!(
                    cli.no_ask || std::io::stdin().is_terminal(),
                    "beam asks you before it lets someone in, which needs a terminal. With --no-ask, everyone who has the \
                     code gets in."
                );
                Who::Code { code: code::generate(), ask: !cli.no_ask, recognise: false }
            };
            let options = Options {
                name: target.name.clone(),
                target,
                second: None,
                let_choose: false,
                swap_key: pause::Key::SWAP,
                limits: Limits {
                    size: cli.size,
                    longest: None,
                    bitrate: bitrate(&cli.video),
                    aim: Aim { care: cli.prefer.unwrap_or_default(), coarse: cli.coarse },
                },
                fps: cli.video.fps,
                sound: !cli.no_audio,
                people: cli.max_viewers,
                who,
                asks: Asks::Each,
                without_key: "Go on in the terminal",
                pause_key: pause::Key::USUAL,
                when_away: !cli.no_away,
                gif: cli.gif.as_deref().map(gifs::load).transpose()?,
                // Only the app has buttons to play them.
                sounds: Sounds::default(),
                leave_out: DISCORD,
                upload: None,
                tell_friends: false,
                expects: None,
                hello: Hello::Everyone,
            };
            share(net, options, cli.log)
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
        (None, _) => Ok((Net::Internet { relay, ports: true }, None)),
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

fn share(net: Net, options: Options, log: bool) -> Result<()> {
    let name = options.target.name.clone();
    let whole_monitor = options.target.program().is_none();
    let asks = !matches!(options.who, Who::Code { ask: false, .. } | Who::Both { ask: false, .. });
    let first = match &options.who {
        Who::Paired(friends) | Who::Both { friends, .. } => friends.iter().filter(|f| f.ask).map(|f| f.name.clone()).collect(),
        Who::Code { .. } => Vec::new(),
    };
    let tell: Tell = Arc::new(move |event| match event {
        Event::Open => println!("Sharing {name}. Ctrl+C stops."),
        Event::Invitation(Invitation::Code { code, places }) => {
            if let Some(places) = places {
                println!("  Private: no public server is used. Your friend runs this whole command:");
                invite(&format!("beam {code}"), Some(places));
            } else {
                println!("  Code: {code}{}", copied(&code));
            }
            if !asks {
                println!("  Everyone who has the code gets in, without asking you.");
            }
        }
        Event::Invitation(Invitation::Friends(friends)) => {
            println!("  These friends can watch, without a question. They run beam --watch and your name.");
            for (friend, places) in friends {
                println!("    {friend}{}", if first.contains(&friend) { ", but only after a question" } else { "" });
                for place in places {
                    println!("      private, so they have to add --private={}    {}", place.address, network_of(&place));
                }
            }
        }
        Event::Looks(look) if log => aside(format!("    {look}")),
        event => say(event),
    });
    let share = Share::open(net, options, tell)?;
    let control = share.control();
    on_ctrl_c({
        let control = control.clone();
        move || control.stop()
    });
    if whole_monitor {
        println!("  Everything on this monitor can be seen, also messages and passwords that pop up.");
        println!("  To share a single window instead: beam --window \"part of its title\"");
    }
    println!("  To pause: {}.", how_to_pause());
    std::thread::spawn(move || {
        let input = std::io::stdin();
        loop {
            let mut line = String::new();
            match input.read_line(&mut line) {
                // In a terminal this is only Ctrl+Z or a strange character, and more can follow.
                Ok(0) | Err(_) if input.is_terminal() => std::thread::sleep(Duration::from_millis(200)),
                Ok(0) | Err(_) => return,
                Ok(_) if line.trim().eq_ignore_ascii_case("p") => control.pause(),
                Ok(_) => answer(&control, &line),
            }
        }
    });
    share.run()
}

/// Takes a line that the host typed.
fn answer(control: &Control, line: &str) {
    const GONE: &str = "    There is no question to answer now.";
    const TOO_QUICK: &str = "    That was too quick. Please type y or n again.";
    let Some(question) = control.question() else {
        if !line.trim().is_empty() {
            println!("{GONE}");
        }
        return;
    };
    match yes_or_no(line) {
        _ if control.too_quick() => println!("{TOO_QUICK}"),
        None => println!("    Please type y or n, then Enter."),
        Some(yes) => match control.answer(question.id, yes) {
            Ok(()) => {}
            Err(NoAnswer::Gone) => println!("{GONE}"),
            Err(NoAnswer::TooQuick) => println!("{TOO_QUICK}"),
        },
    }
}

fn yes_or_no(line: &str) -> Option<bool> {
    match line.trim().to_lowercase().as_str() {
        "y" | "yes" => Some(true),
        "n" | "no" => Some(false),
        _ => None,
    }
}

fn watch(net: Net, address: Option<SocketAddr>, host: Host) -> Result<()> {
    let remote = Remote::default();
    let watch = Watch::join(net, address, host, true, &remote, Arc::new(say))?;
    on_ctrl_c(move || remote.stop());
    watch.run(None)
}

/// Until this is called, Ctrl+C ends the program at once.
fn on_ctrl_c(stop: impl FnOnce() + Send + 'static) {
    std::thread::spawn(move || {
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build();
        if runtime.is_ok_and(|r| r.block_on(tokio::signal::ctrl_c()).is_ok()) {
            stop();
            // The program ends when the other side knows. Something that hangs must not keep it.
            std::thread::sleep(Duration::from_secs(5));
            std::process::exit(0);
        }
    });
}

fn pair(net: Net, code: &str, visiting: bool, address: Option<SocketAddr>) -> Result<()> {
    ensure!(std::io::stdin().is_terminal(), "Pairing asks you questions, which needs a terminal.");
    let tell: Tell = Arc::new(|event| match event {
        Event::Invitation(Invitation::Code { code, places }) => {
            println!("To pair, your friend runs this command. Send it privately. It works once, for ten minutes.");
            invite(&format!("beam --pair {code}"), places);
        }
        event => say(event),
    });
    let name = Pairing::open(net, code, visiting, address, Hello::Everyone, tell)?.run(ask_for_name)?;
    println!("You are paired with {name}. No codes are needed any more:");
    println!("  beam --paired          shares with all friends you are paired with");
    println!("  {:<21}  watches when {name} does that", format!("beam --watch {name}"));
    println!("beam asks you before {name} gets in, until you switch that off on their page in the app.");
    Ok(())
}

/// Shows the number, and asks what to call the friend. None if the numbers differ.
async fn ask_for_name(number: String) -> Result<Option<String>> {
    println!("Your number is {number}. Ask your friend for the one on their screen.");
    loop {
        println!("Is it the same? Type y or n, then Enter.");
        forget_typed();
        match yes_or_no(&line().await?) {
            Some(true) => break,
            Some(false) => return Ok(None),
            None => {}
        }
    }
    loop {
        println!("What do you want to call this friend? One word, like anna.");
        let name = line().await?;
        match Pairing::check_name(&name) {
            Ok(()) => {
                println!("Waiting until your friend has answered too.");
                return Ok(Some(name));
            }
            Err(e) => match e.downcast_ref() {
                Some(Failure::BadName) => println!("Please try again: {e}."),
                Some(Failure::NameTaken(_)) => println!("You already have a friend with that name."),
                _ => return Err(e),
            },
        }
    }
}

/// Reads a line that the user types. The thread stays behind if nobody waits any more.
async fn line() -> Result<String> {
    let (tell, typed) = tokio::sync::oneshot::channel();
    std::thread::spawn(move || {
        let mut line = String::new();
        let read = std::io::stdin().read_line(&mut line);
        _ = tell.send(read.map(|n| (n > 0).then(|| line.trim().to_string())));
    });
    typed.await??.context("nothing was typed")
}

/// Forgets what was typed before, because it cannot be an answer to what comes now.
fn forget_typed() {
    use windows::Win32::System::Console::{FlushConsoleInputBuffer, GetStdHandle, STD_INPUT_HANDLE};
    unsafe { _ = GetStdHandle(STD_INPUT_HANDLE).and_then(|h| FlushConsoleInputBuffer(h)) };
}

/// Copies it, and says so if that worked.
fn copied(text: &str) -> &'static str {
    if engine::copy(text).is_ok() { "  (copied to clipboard)" } else { "" }
}

/// Says how a friend gets in. Without a private network, `command` is all they need.
fn invite(command: &str, places: Option<Vec<Place>>) {
    let Some(places) = places else { return println!("    {command}{}", copied(command)) };
    for (n, place) in places.iter().enumerate() {
        let command = format!("{command} --private={}", place.address);
        println!("    {command}    {}{}", network_of(place), if n == 0 { copied(&command) } else { "" });
    }
}

fn network_of(place: &Place) -> String {
    if place.tailscale { "over Tailscale".into() } else { format!("in the local network ({})", place.network) }
}

fn how_to_pause() -> String {
    if Pause::has_key() { format!("{}, or p and Enter here", pause::Key::USUAL) } else { "p and Enter here".into() }
}

/// Puts into words what is the same for everyone.
fn say(event: Event) {
    match event {
        Event::NoRelay => println!("  No relay answered, so only viewers who can reach this PC directly will get in."),
        Event::Asked(question) => {
            let from = question.from.map_or("an unknown address".into(), |ip| ip.to_string());
            let stranger = question.friend.is_none();
            let who = question.friend.unwrap_or("Someone with the code".into());
            // With the bell, because a game may cover the terminal.
            if !stranger {
                println!("\x07  ? {who} wants to watch, from {from}. That is a paired friend.");
            } else {
                println!("\x07  ? {who} wants to watch, from {from}. Their number is {}.", question.number);
                println!("    If your friend already sees a picture, say no: then it is not yours, and somebody is in between.");
            }
            println!("    Let them in? Type y or n, then Enter.");
        }
        Event::Unasked(Unasked::Late) => println!("    No answer, so they were turned away."),
        Event::Unasked(Unasked::Left) => println!("    They left."),
        Event::Shut { refused } => {
            println!("    You said no {refused} times, so nobody new gets in any more. For a new code, share again.");
        }
        Event::Complete { people } => {
            println!("  That was everyone you expected ({people}). Nobody new gets in now.");
        }
        Event::Joined { viewer, route, format, most } => arrived(format!("+ {viewer} joined"), route, format, most),
        Event::Moved { viewer, route, format, most } => arrived(format!("~ {viewer} is now"), route, format, most),
        Event::Left { viewer, too_slow } => goodbye(viewer, too_slow),
        Event::Removed { name } => println!("  - {name} was removed"),
        Event::AsksNow => println!("    From now on you are asked about everyone new."),
        Event::Paused(true) => aside(format!("  || PAUSED. Viewers see a GIF and hear nothing. To go on: {}.", how_to_pause())),
        Event::Paused(false) => aside("  > Sharing again.".into()),
        Event::Away => aside("    Nobody is at this PC. It goes on when you are back.".into()),
        Event::Returned(after, back) => {
            let away = match after.as_secs() / 60 {
                0 => "less than a minute".into(),
                minutes @ 1..60 => format!("{minutes} min"),
                minutes => format!("{} h {} min", minutes / 60, minutes % 60),
            };
            aside(match back {
                Back::GoesOn => format!("    You were away for {away}."),
                Back::Waits => {
                    format!("    You were away for {away}, so it did not go on by itself. To go on: {}.", how_to_pause())
                }
                Back::Stays => format!("    Still paused, because you paused it yourself. To go on: {}.", how_to_pause()),
            })
        }
        Event::StillPaused => aside("    Still paused. To go on, use the left Alt key.".into()),
        Event::Offered(offer) if offer.is_open() => println!("Your friend shares two things. C goes from one to the other."),
        Event::SoundStopped(e) => println!("  Sound stopped: {e:#}. Trying again."),
        Event::Connecting => println!("Connecting. This can take a few seconds."),
        Event::Announced { number } => println!("The host is asked about you now. Your number is {number}."),
        Event::Waiting => println!("Waiting for the host to let you in."),
        Event::Watching(host) => {
            println!("Watching {}x{}@{}. F11 fullscreen, M mute, S stats, Esc quit.", host.width, host.height, host.fps);
        }
        Event::Tampered => println!("Someone may be sitting between you and the host, so beam hung up."),
        Event::Undecodable(e) => eprintln!("  {e}"),
        Event::Overwhelmed => println!("This PC could not keep up with the video at all."),
        Event::Over(why) => println!("{why}"),
        Event::Played(played) => {
            let who = match played.by {
                By::Host => "your friend".into(),
                By::Friend(name) => name,
                By::You | By::Someone => "someone".into(),
            };
            println!("  {} {}, played by {who}", played.label.sign, played.label.name);
        }
        // Only the app has a soundboard.
        Event::Hushed | Event::Buttons(_) | Event::Brought(_) => {}
        // The window shows these.
        Event::HostPaused(_) | Event::Lost | Event::Back | Event::Window(_) | Event::Offered(_) => {}
        // Nothing here asks for the first, and the others are put into words where they are expected.
        Event::NotSwitched(_) | Event::Open | Event::Reachable | Event::Invitation(_) => {}
        // Only the app shares two things.
        Event::NotAdded(_) | Event::Swapped { .. } | Event::Closed { .. } | Event::Calmer(_) => {}
        // Only for those who ask for it.
        Event::Looks(_) => {}
    }
}

fn arrived(what: String, route: Route, Format { width, height, fps, bitrate }: Format, most: u64) {
    println!("  {what}, {}, {width}x{height}@{fps}, up to {} Mbps", route.describe(), most / 1_000_000);
    if most < bitrate {
        println!("    No direct connection was possible. Through a public relay, the picture will be small and slow.");
        println!("    Tailscale on both PCs fixes that: https://tailscale.com. So does your own relay, with --relay.");
    }
}

fn goodbye(viewer: Viewer, too_slow: bool) {
    println!("  - {viewer} {}", if too_slow { "their connection is too slow for this stream" } else { "left" });
}

/// Prints from another thread, because a terminal in which text is being selected keeps programs waiting.
fn aside(text: String) {
    std::thread::spawn(move || println!("{text}"));
}

#[cfg(test)]
mod tests {
    #[test]
    fn only_a_clear_answer_counts() {
        for line in ["", "\n", "maybe", "yn", "y n", "p"] {
            assert_eq!(super::yes_or_no(line), None, "{line:?}");
        }
        assert_eq!(super::yes_or_no(" Yes \r\n"), Some(true));
        assert_eq!(super::yes_or_no("N\n"), Some(false));
    }
}
