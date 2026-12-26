//! What the engine has to say. Whoever uses it finds their own words for it. Those here are for the command line.
use crate::care::Aim;
use crate::clip::{Clip, Label};
use crate::code::LENGTH;
use crate::codec::{Coding, Format};
use crate::net::{Bye, Route, Welcome};
use std::fmt::{Display, Formatter, Result};
use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;

/// Told about everything, on whatever thread it happens. It must neither keep that thread waiting
/// nor ask the engine anything, which may be in the middle of something.
pub type Tell = Arc<dyn Fn(Event) + Send + Sync>;

/// For those who do not want to know.
pub fn silent() -> Tell {
    Arc::new(|_| ())
}

/// There is no `Debug` for this on purpose, because some of it is secret.
pub enum Event {
    // While sharing.
    /// Viewers can come from now on, once they know how. The internet may need a few seconds more to find this PC.
    Open,
    /// By now, they can be told to come.
    Reachable,
    /// No relay answered, so only those get in who can reach this PC directly.
    NoRelay,
    /// How to get in.
    Invitation(Invitation),
    /// Someone wants to watch, and gets nothing until `Control::answer`.
    Asked(Question),
    /// The question is over without an answer.
    Unasked(Unasked),
    /// So many were refused that nobody new gets in any more.
    Shut {
        refused: usize,
    },
    /// Everyone expected is in, so the code lets nobody new in.
    Complete {
        people: usize,
    },
    Joined {
        viewer: Viewer,
        route: Route,
        format: Format,
        most: u64,
    },
    /// Their route is another one now.
    Moved {
        viewer: Viewer,
        route: Route,
        format: Format,
        most: u64,
    },
    Left {
        viewer: Viewer,
        too_slow: bool,
    },
    /// A friend was forgotten, and is out.
    Removed {
        name: String,
    },
    /// Somebody was thrown out of a share where the code was enough. From now on everyone new is asked about.
    AsksNow,
    Paused(bool),
    /// This PC was locked, sleeps soon, or belongs to somebody else for now, so the share is paused.
    Away,
    /// Somebody is back at this PC after that time.
    Returned(Duration, Back),
    /// The key was pressed with the right Alt key, which does not end a pause.
    StillPaused,
    /// It is tried again.
    SoundStopped(anyhow::Error),
    /// Something else could not be shared, so the old one still is.
    NotSwitched(anyhow::Error),
    /// The second thing could not be shared.
    NotAdded(anyhow::Error),
    /// Everybody who did not pick for themselves sees this one of the two things now.
    Swapped {
        to: String,
    },
    /// One of the two things was closed. Friends see the other one, and `now` is its name if they did not before.
    Closed {
        name: String,
        now: Option<String>,
    },
    /// The stream looks like this from now on.
    Looks(Look),
    /// This PC is too slow for two pictures, so there are fewer of this one. None once that is over.
    Calmer(Option<String>),
    /// A paired friend brought a sound. Nobody can play it before `Control::sounds` says so.
    Brought(Brought),

    // While sharing and while watching.
    /// A sound of the soundboard begins.
    Played(Played),
    /// It was cut off. While sharing, this also says that it is over. While watching, it is over after its `length`.
    Hushed,

    // While watching.
    Connecting,
    /// The host is asked about us. They should see the same number.
    Announced {
        number: String,
    },
    /// Nothing comes until the host has decided.
    Waiting,
    Watching(Welcome),
    /// Someone may be sitting in between, so the connection was cut.
    Tampered,
    HostPaused(Rest),
    /// There are two things to see, or not any more, or we see another one.
    Offered(Offer),
    /// These sounds can be played here, or other ones than before.
    Buttons(Buttons),
    /// The connection is lost, and we try to come back.
    Lost,
    Back,
    /// Some frames could not be decoded. The next ones are tried anew.
    Undecodable(anyhow::Error),
    /// This PC could not keep up at all.
    Overwhelmed,
    /// Something was done with the window, if it is `Led`.
    Window(Act),
    /// Why it is over, if not by our choice.
    Over(anyhow::Error),
}

/// What a host shares, as far as a viewer may know. There are two places for it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Offer {
    /// What the things are called. None if there is nothing in that place, or if viewers cannot choose it.
    pub names: [Option<String>; 2],
    /// The place of what everybody sees who did not choose.
    pub shown: usize,
    /// What this viewer has chosen. None if they follow the host.
    pub pick: Option<usize>,
    /// Whether viewers may choose.
    pub choose: bool,
}

impl Offer {
    /// The place of what this viewer sees.
    pub fn seen(&self) -> usize {
        self.pick.unwrap_or(self.shown)
    }

    /// Whether there is something to choose from.
    pub fn is_open(&self) -> bool {
        self.choose && self.names.iter().all(Option::is_some)
    }

    /// What the C key picks: the other thing, or again whatever the host shows. None if there is nothing to choose from.
    pub fn other(&self) -> Option<Option<usize>> {
        self.is_open().then(|| if self.pick.is_some() { None } else { Some(1 - self.shown) })
    }
}

/// Who played a sound.
#[derive(Clone, Debug, PartialEq)]
pub enum By {
    /// Whoever is told about it.
    You,
    /// The person who shares.
    Host,
    /// A paired friend of the person who shares, by the name that they have there.
    Friend(String),
    /// Somebody who came with a code.
    Someone,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Played {
    pub id: u32,
    pub label: Label,
    pub by: By,
    pub length: Duration,
}

/// A sound that a friend brought.
pub struct Brought {
    /// See `Friend::tag`.
    pub tag: String,
    pub friend: String,
    pub label: Label,
    /// Stands for exactly what they sent. See `clip::print`.
    pub print: String,
    pub clip: Clip,
}

/// What someone who watches can do with the soundboard of the person who shares.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Buttons {
    /// There is one.
    pub on: bool,
    pub hears: bool,
    pub plays: bool,
    /// Can bring sounds of their own.
    pub brings: bool,
    pub all: Vec<Button>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Button {
    pub id: u32,
    pub label: Label,
    /// For a yes of the person who shares.
    pub waits: bool,
}

/// Why there is no picture.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Rest {
    /// There is one.
    #[default]
    None,
    /// The person who shares wanted that.
    ByHand,
    /// Nobody is at their PC.
    Away,
}

/// What becomes of a pause when somebody is back at the PC that shares.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Back {
    /// It is over by itself.
    GoesOn,
    /// It took so long that they should say so.
    Waits,
    /// They had paused it themselves before.
    Stays,
}

/// What people do with a window whose controls are not its own.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Act {
    /// It is there. This is its handle.
    Opened(isize),
    /// The mouse moved in it.
    Stirred,
    /// It is somewhere else, has another size, or is in front or not any more.
    Placed,
    /// These keys were pressed. Others do what they always do.
    Escape,
    Tab,
    Figures,
    /// C, which chooses what to see.
    Choose,
    /// M was pressed, and this is how it is now.
    Muted(bool),
}

pub enum Invitation {
    /// The code. For a private share also the addresses, one of which has to go with it.
    Code { code: String, places: Option<Vec<Place>> },
    /// These friends need no code. For a private share, each has addresses of their own.
    Friends(Vec<(String, Vec<Place>)>),
}

/// An address of this PC in one of its own networks.
pub struct Place {
    pub address: SocketAddr,
    pub tailscale: bool,
    /// What Windows calls the network.
    pub network: String,
}

/// Someone who proved that they know the code, or that they are a paired friend.
#[derive(Clone, Debug, PartialEq)]
pub struct Question {
    /// For the answer.
    pub id: u64,
    /// The name of a paired friend, who came without a code.
    pub friend: Option<String>,
    /// None if only a relay's address is known.
    pub from: Option<IpAddr>,
    /// They see the same one.
    pub number: String,
    /// How long there is to answer.
    pub patience: Duration,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Unasked {
    /// Nobody answered in time.
    Late,
    /// They left before.
    Left,
}

/// Why an answer did not count.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum NoAnswer {
    /// The question is not there any more.
    Gone,
    /// Nobody can have read it yet.
    TooQuick,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Viewer {
    /// Counts up during a share. Whoever comes back gets a new one.
    pub id: u64,
    /// The name of a paired friend.
    pub friend: Option<String>,
    /// None if only a relay's address is known.
    pub from: Option<IpAddr>,
}

impl Display for Viewer {
    fn fmt(&self, f: &mut Formatter) -> Result {
        match &self.friend {
            Some(name) => f.write_str(name),
            None => write!(f, "viewer {}", self.id),
        }
    }
}

/// Someone who is watching.
#[derive(Clone, Debug)]
pub struct Watcher {
    pub viewer: Viewer,
    /// None for a moment while it changes.
    pub route: Option<Route>,
    /// Bits per second that their link takes, as far as that was needed. None until that is known.
    pub rate: Option<u64>,
    /// Whether the picture would be better with a better link.
    pub held_back: bool,
    /// The place of the thing they see.
    pub sees: usize,
    /// They have chosen it.
    pub picked: bool,
    /// Whether they hear the soundboard, and whether they may play sounds.
    pub hears: bool,
    pub plays: bool,
}

/// What is sent, and why that.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Look {
    /// With the bitrate that the links allow.
    pub format: Format,
    /// See `Policy::floats`: for how many pictures a second the bits are shared out.
    pub each: Option<u32>,
    pub coding: Coding,
    /// See `Packet::full`.
    pub full: bool,
    pub aim: Aim,
    /// How coarse the last picture came out, from 0 to 51.
    pub coarse: f64,
}

impl Display for Look {
    fn fmt(&self, f: &mut Formatter) -> Result {
        let Format { width, height, fps, bitrate } = self.format;
        let colours = if self.full { "full colours" } else { "usual colours" };
        let (mbps, coding, care, coarse) = (bitrate as f64 / 1e6, self.coding, self.aim.care, self.coarse);
        let moving = self.each.map(|each| format!(", about {each} while all of it moves")).unwrap_or_default();
        write!(f, "{width}x{height} at up to {fps} fps{moving}, {mbps:.1} Mbps, ")?;
        write!(f, "{coding}, {colours}, {care}, coarseness {coarse:.0} of 51")
    }
}

/// How watching goes, updated every second.
#[derive(Clone, Debug)]
pub struct Figures {
    pub size: (u32, u32),
    pub mbps: f64,
    /// None while there is no connection.
    pub route: Option<Route>,
    /// Milliseconds that pictures are held back, so that they come evenly.
    pub buffer: i64,
}

impl Display for Figures {
    fn fmt(&self, f: &mut Formatter) -> Result {
        let route = self.route.as_ref().map_or("no route".into(), Route::describe);
        write!(f, "{}x{}, {:.1} Mbps, {route}, {} ms buffer", self.size.0, self.size.1, self.mbps, self.buffer)
    }
}

/// What can go wrong and has a remedy. Anything else is an error without a type.
#[derive(Debug)]
pub enum Failure {
    NotACode,
    NotAWord(String),

    // Sharing.
    CannotEncode {
        gpu: String,
    },
    NoSuchWindow(String),
    /// The window was closed or the monitor unplugged.
    SourceGone,
    /// Another beam on this PC shares with the paired friends.
    AlreadyShared,
    NobodyExpected,

    // Watching.
    CannotDecode {
        gpu: String,
        size: Option<(u32, u32)>,
    },
    /// Neither the code nor the network led anywhere.
    Unreachable,
    /// The same in a private share, with the host's address and our network there.
    NothingAt {
        address: String,
        tailscale: bool,
        network: String,
    },
    FriendUnreachable(String),
    /// They have another version of beam, and an older one or not.
    OtherVersion {
        older: Option<bool>,
    },
    /// Connections broke off when a number had just been given away, again and again.
    Suspicious,
    /// The connection was lost, and this is why we could not come back.
    LostFor(anyhow::Error),
    /// Nobody was at the PC that shares, and nobody has come back.
    NotBack,
    /// Told to stop before it had begun.
    Stopped,

    // Private mode.
    NoOwnNetwork,
    TailscaleOff(IpAddr),
    OtherNetwork(IpAddr),
    NotAnAddress(String),

    // Friends.
    NoFriends,
    NoSuchFriend {
        name: String,
        friends: String,
    },
    BadName,
    NameTaken(String),
    NobodyCame,
    NotPaired(Unpaired),
    NoPartner,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Unpaired {
    TooLong,
    /// The other side said no or left.
    TheyStopped,
    /// We said no.
    Refused,
}

impl std::error::Error for Failure {}

impl Display for Failure {
    fn fmt(&self, f: &mut Formatter) -> Result {
        match self {
            Self::NotACode => write!(f, "a code is {LENGTH} words, like copper-otter-lantern-walnut-quill"),
            Self::NotAWord(word) => write!(f, "\"{word}\" is not a word that codes use; check the spelling"),
            Self::CannotEncode { gpu } => write!(f, "{gpu} cannot encode video, so this PC cannot share. It can still watch."),
            Self::NoSuchWindow(title) => write!(f, "no open window has \"{title}\" in its title; try `beam --list`"),
            Self::SourceGone => f.write_str("the shared window or monitor is gone"),
            Self::AlreadyShared => f.write_str("This PC already shares with your paired friends. Stop that one first."),
            Self::NobodyExpected => f.write_str("--max-viewers must be at least 1"),
            Self::CannotDecode { gpu, size: None } => {
                write!(f, "{gpu} cannot decode HEVC video, so this PC cannot watch.")
            }
            Self::CannotDecode { gpu, size: Some((w, h)) } => write!(f, "{gpu} cannot decode video of {w}x{h}."),
            // The same words for both, because the command line has always had them.
            Self::Unreachable | Self::OtherVersion { .. } => f.write_str(
                "Could not reach the host. Check the code, that they are still sharing, and that both have the same beam \
                 version.\nIf they share with --private, use the whole command that they see.",
            ),
            Self::NothingAt { address, tailscale, network } => {
                writeln!(
                    f,
                    "Nothing answered at {address}. Check the command, that they are still sharing with --private, and that both \
                     have the same beam version."
                )?;
                if *tailscale {
                    f.write_str(
                        "Both PCs need Tailscale switched on, in one Tailscale network or with one shared to the other.",
                    )?;
                } else {
                    write!(f, "Both PCs have to be in the local network that you reach through {network}.")?;
                }
                f.write_str(" The Windows firewall there may also block beam.")
            }
            Self::FriendUnreachable(name) => write!(
                f,
                "Could not reach {name}. They have to share with beam --paired. If they do, they may have removed you, or one of \
                 you has another beam version or a wrong date."
            ),
            Self::Suspicious => f.write_str(
                "The connection broke off three times just before you were announced. The host may be busy with others, or \
                 someone may be sitting in between. Ask them, and try again.",
            ),
            Self::NotBack => f.write_str("Your friend did not come back within an hour. Join again when they are there."),
            Self::LostFor(why) => write!(f, "The connection was lost. {why}"),
            Self::Stopped => f.write_str("Stopped."),
            Self::NoOwnNetwork => {
                f.write_str("--private needs Tailscale or a local network, and this PC is on neither. Is Tailscale switched on?")
            }
            Self::TailscaleOff(ip) => {
                write!(f, "{ip} is an address in Tailscale, and Tailscale is not switched on here.")
            }
            Self::OtherNetwork(ip) => write!(
                f,
                "{ip} is not in the same local network as this PC. If the host has Tailscale, ask for the command with that address."
            ),
            Self::NotAnAddress(text) => {
                write!(f, "\"{text}\" is not an address like 100.101.102.103:51234. Copy the whole command that the host sees.")
            }
            Self::NoFriends => f.write_str("You are not paired with anyone yet. To do that: beam --pair"),
            Self::NoSuchFriend { name, friends } => {
                write!(f, "You are not paired with \"{name}\". You are with: {friends}.")
            }
            Self::BadName => f.write_str("a name has up to 30 letters, digits, - or _, and no spaces"),
            Self::NameTaken(name) => write!(f, "there is already a friend called {name}"),
            Self::NobodyCame => f.write_str("Nobody came within ten minutes."),
            Self::NotPaired(Unpaired::TooLong) => f.write_str("That took too long, so you are not paired."),
            Self::NotPaired(Unpaired::TheyStopped) => f.write_str("The other side stopped, so you are not paired."),
            Self::NotPaired(Unpaired::Refused) => f.write_str(
                "You are not paired. If the numbers differ, someone else may have the code, so try again with a new one.",
            ),
            Self::NoPartner => {
                f.write_str("Could not reach the other PC. Check the code, and that beam --pair still waits there.")
            }
        }
    }
}

impl Display for Bye {
    fn fmt(&self, f: &mut Formatter) -> Result {
        f.write_str(match self {
            Self::WrongCode => "The host did not accept this code.",
            Self::Full => "This share already has as many viewers as it allows.",
            Self::TooSlow => "Your connection is too slow for this stream, so the host stopped sending.",
            Self::Ended => "The share has ended.",
            Self::Refused => "The host did not let you in.",
            Self::Unanswered => "The host did not answer in time. Tell them you are here, then try again.",
            Self::Used => "This code has been used up: everyone the host expected has joined. Ask them for a new one.",
            Self::Busy => "Several others are waiting for the host's answer already. Try again in a minute.",
            Self::Again => "You joined this share again, so the connection here has ended.",
            Self::NoRoute => {
                "No direct connection to the host was possible, and the public relay is too slow for this stream.\n\
                 Tailscale on both PCs fixes that: https://tailscale.com. So does a relay of your own, with --relay."
            }
        })
    }
}
