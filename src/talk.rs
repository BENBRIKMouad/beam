//! What the two sides tell each other next to the picture, on the stream that a viewer opened to get in.
//!
//! A viewer first says that it understands this. Versions before 0.3.0 neither say so nor expect anything here, so they
//! are told nothing, and all they ever hear from a viewer is that it needs a keyframe.
use crate::clip::{self, Clip, Label};
use crate::event::{Button, Buttons, By, Offer, Played};
use anyhow::{Context, Result, bail, ensure};
use iroh::endpoint::SendStream;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::Notify;
use tokio::sync::mpsc::{Receiver, Sender, UnboundedReceiver, UnboundedSender, channel, error::TrySendError, unbounded_channel};

/// The first thing that a viewer says.
pub const UNDERSTAND: u8 = b'G';

/// From the host: a part of its GIF. A whole one without anything in it stands for ours.
pub const GIF: u8 = 1;
/// From the host: what there is to see. See `write_offer`.
pub const OFFER: u8 = 2;
/// From a viewer: the place of what they want to see, or `FOLLOW`.
pub const PICK: u8 = 3;
pub const FOLLOW: u8 = 0xff;
/// From the host: what a viewer can do with the soundboard. See `write_buttons`.
pub const BUTTONS: u8 = 4;
/// From the host: a sound begins. The pieces of it come like all other sound.
pub const PLAYED: u8 = 5;
/// From the host: it is over. The number of its turn follows, and nothing of it may be heard any more.
pub const HUSHED: u8 = 6;
/// From a viewer: the number of the sound that they want to play, or to end if it is theirs.
pub const PLAY: u8 = 7;
/// From a viewer: a part of a sound of their own. See `write_gift`.
pub const GIFT: u8 = 8;
/// From a viewer: they can put pictures with full colours together. See `Packet::full`.
pub const FULL: u8 = 9;
/// From a viewer: whether their window is minimised, 1 or 0. Then only the sound is of use.
pub const HIDDEN: u8 = 10;
/// How many bytes a sound of their own has at most.
pub const HEAVIEST_GIFT: usize = clip::HEAVIEST + 2 * 0xff + 2;
/// How many letters the name of a shared thing may have.
const LONGEST: usize = 60;

/// Its kind and three bytes for its length.
const HEAD: usize = 4;
/// Something large goes in parts of this size, so that it does not keep the rest waiting.
pub const PART: usize = 1 << 13;
/// For the way to a host, which takes in only 1 KB at a time. So whatever else a viewer has to say waits for one round
/// trip at most.
pub const SMALL_PART: usize = 1 << 9;
/// Nobody has to say more at once.
const MOST: usize = PART + 5;
/// So many messages may wait for the other side to read them. Honest ones never come near that before the connection
/// counts as lost.
const MOST_WAITING: usize = 300;

fn message(kind: u8, parts: &[&[u8]]) -> Vec<u8> {
    let length: usize = parts.iter().map(|p| p.len()).sum();
    let mut out = Vec::with_capacity(HEAD + length);
    out.push(kind);
    out.extend(&(length as u32).to_be_bytes()[1..]);
    parts.iter().for_each(|p| out.extend(*p));
    out
}

pub fn write_pick(pick: Option<usize>) -> [u8; 1] {
    [pick.map_or(FOLLOW, |p| p as u8)]
}

/// None for the wish to follow the host.
pub fn read_pick(said: &[u8]) -> Result<Option<usize>> {
    match said {
        [FOLLOW] => Ok(None),
        [place @ 0..2] => Ok(Some(*place as usize)),
        _ => bail!("there are only two places"),
    }
}

/// Whether viewers may choose, what is shown, what this one has chosen, and both names.
pub fn write_offer(offer: &Offer) -> Vec<u8> {
    let mut out = vec![offer.choose as u8, offer.shown as u8, write_pick(offer.pick)[0]];
    for name in &offer.names {
        let name: String = name.iter().flat_map(|n| n.chars()).take(LONGEST).collect();
        out.push(name.len() as u8);
        out.extend(name.as_bytes());
    }
    out
}

pub fn read_offer(said: &[u8]) -> Result<Offer> {
    let (&[choose, shown, pick], mut rest) = said.split_first_chunk().context("half an offer")?;
    ensure!(shown < 2, "there are only two places");
    let mut names = [None, None];
    for name in &mut names {
        let (length, more) = rest.split_first().context("half an offer")?;
        let (letters, more) = more.split_at_checked(*length as usize).context("half a name")?;
        // It is shown over the picture, so it must not look like more than a name.
        let letters = std::str::from_utf8(letters)?.chars().filter(|c| !c.is_control()).take(LONGEST).collect::<String>();
        (*name, rest) = (Some(letters).filter(|n| !n.is_empty()), more);
    }
    Ok(Offer { names, shown: shown as usize, pick: read_pick(&[pick])?, choose: choose == 1 })
}

/// A few letters, with their length before them.
fn put(out: &mut Vec<u8>, text: &str) {
    let text = &text[..text.floor_char_boundary(0xff)];
    out.push(text.len() as u8);
    out.extend(text.as_bytes());
}

fn get<'a>(rest: &mut &'a [u8]) -> Result<&'a str> {
    let (length, more) = rest.split_first().context("no letters")?;
    let (text, more) = more.split_at_checked(*length as usize).context("half a text")?;
    *rest = more;
    Ok(std::str::from_utf8(text)?)
}

fn get_number(rest: &mut &[u8]) -> Result<u32> {
    let (number, more) = rest.split_first_chunk().context("half a number")?;
    *rest = more;
    Ok(u32::from_be_bytes(*number))
}

fn put_label(out: &mut Vec<u8>, label: &Label) {
    put(out, &label.sign);
    put(out, &label.name);
}

fn get_label(rest: &mut &[u8]) -> Result<Label> {
    let sign = get(rest)?;
    Ok(Label::new(get(rest)?, sign))
}

/// Four answers, and then each sound.
pub fn write_buttons(buttons: &Buttons) -> Vec<u8> {
    let Buttons { on, hears, plays, brings, all } = buttons;
    let mut out = [on, hears, plays, brings].map(|yes| *yes as u8).to_vec();
    for button in all {
        out.extend(button.id.to_be_bytes());
        out.push(button.waits as u8);
        put_label(&mut out, &button.label);
    }
    out
}

pub fn read_buttons(said: &[u8]) -> Result<Buttons> {
    let (&answers, mut rest) = said.split_first_chunk::<4>().context("half a soundboard")?;
    let [on, hears, plays, brings] = answers.map(|yes| yes == 1);
    let mut all = Vec::new();
    while !rest.is_empty() {
        let id = get_number(&mut rest)?;
        let (waits, more) = rest.split_first().context("half a button")?;
        rest = more;
        all.push(Button { id, waits: *waits == 1, label: get_label(&mut rest)? });
    }
    Ok(Buttons { on, hears, plays, brings, all })
}

/// Which one, how long it takes, its label, and who played it.
pub fn write_played(turn: u32, played: &Played) -> Vec<u8> {
    let mut out = turn.to_be_bytes().to_vec();
    out.extend(played.id.to_be_bytes());
    out.extend((played.length.as_millis() as u32).to_be_bytes());
    put_label(&mut out, &played.label);
    let (who, name) = match &played.by {
        By::Host => (0, ""),
        By::You => (1, ""),
        By::Friend(name) => (2, name.as_str()),
        By::Someone => (3, ""),
    };
    out.push(who);
    put(&mut out, name);
    out
}

pub fn read_played(mut said: &[u8]) -> Result<(u32, Played)> {
    let rest = &mut said;
    let (turn, id, length) = (get_number(rest)?, get_number(rest)?, get_number(rest)?);
    let label = get_label(rest)?;
    let (&who, more) = rest.split_first().context("nobody played it")?;
    *rest = more;
    let name = get(rest)?.chars().filter(|c| c.is_alphanumeric() || matches!(c, '-' | '_')).take(30).collect();
    let by = match who {
        0 => By::Host,
        1 => By::You,
        2 => By::Friend(name),
        _ => By::Someone,
    };
    let length = Duration::from_millis(length as u64).min(clip::LONGEST);
    Ok((turn, Played { id, label, by, length }))
}

pub fn read_number(mut said: &[u8]) -> Result<u32> {
    get_number(&mut said)
}

/// A label, and then the sound.
pub fn write_gift(label: &Label, clip: &Clip) -> Vec<u8> {
    let mut out = Vec::new();
    put_label(&mut out, label);
    out.extend(clip.to_bytes());
    out
}

/// Nobody has looked at the sound yet.
pub fn read_gift(mut said: &[u8]) -> Result<(Label, &[u8])> {
    let label = get_label(&mut said)?;
    Ok((label, said))
}

/// Puts messages together from what arrives.
#[derive(Default)]
pub struct Ear(Vec<u8>);

impl Ear {
    pub fn hear(&mut self, bytes: &[u8]) {
        self.0.extend(bytes);
    }

    /// The next whole one: its kind, and what it says.
    pub fn next(&mut self) -> Result<Option<(u8, Vec<u8>)>> {
        let Some(head) = self.0.first_chunk::<HEAD>() else { return Ok(None) };
        let (kind, length) = (head[0], u32::from_be_bytes([0, head[1], head[2], head[3]]) as usize);
        ensure!(length <= MOST, "a message that is far too long");
        if self.0.len() < HEAD + length {
            return Ok(None);
        }
        let said = self.0.drain(..HEAD + length).skip(HEAD).collect();
        Ok(Some((kind, said)))
    }
}

/// Something large that comes in parts.
#[derive(Default)]
pub struct Pieces {
    /// How long it will be. None before the first part.
    whole: Option<usize>,
    have: Vec<u8>,
}

impl Pieces {
    /// Takes a part. Returns all of it with the last one. A new one can begin at any time.
    pub fn take(&mut self, part: &[u8], most: usize) -> Result<Option<Vec<u8>>> {
        let part = match part.split_first() {
            Some((1, rest)) => {
                let (length, rest) = rest.split_first_chunk::<4>().ok_or_else(|| anyhow::anyhow!("half a beginning"))?;
                (self.whole, self.have) = (Some(u32::from_be_bytes(*length) as usize), Vec::new());
                rest
            }
            Some((_, rest)) => rest,
            None => &[],
        };
        let Some(whole) = self.whole else { return Ok(None) };
        ensure!(whole <= most && self.have.len() + part.len() <= whole, "more than there may be");
        self.have.extend(part);
        Ok((self.have.len() == whole).then(|| {
            self.whole = None;
            std::mem::take(&mut self.have)
        }))
    }
}

/// Notices a side that says far more than any beam does.
pub struct Count {
    since: Instant,
    said: usize,
}

impl Count {
    const WHILE: Duration = Duration::from_secs(10);

    pub fn new() -> Self {
        Self { since: Instant::now(), said: 0 }
    }

    /// Counts one more. False if there were more than `most` in ten seconds.
    pub fn stays_below(&mut self, most: usize) -> bool {
        if self.since.elapsed() > Self::WHILE {
            *self = Self::new();
        }
        self.said += 1;
        self.said <= most
    }
}

/// Says things to one other side, as long as there is one.
#[derive(Clone)]
pub struct Mouth {
    short: Sender<Vec<u8>>,
    long: UnboundedSender<(u8, Arc<[u8]>)>,
    /// They do not read what we say.
    deaf: Arc<Notify>,
}

impl Mouth {
    /// Something large goes in parts of this size. `rate` is how many bits per second all of this may take.
    pub fn new(mut say: SendStream, part: usize, rate: impl Fn() -> u64 + Send + 'static) -> Self {
        let ((short, news), (long, large)) = (channel(MOST_WAITING), unbounded_channel());
        let deaf = Arc::new(Notify::new());
        tokio::spawn({
            let deaf = deaf.clone();
            async move {
                tokio::select! {
                    _ = speak(&mut say, news, large, part, rate) => {}
                    _ = deaf.notified() => { _ = say.reset(0u32.into()); }
                }
            }
        });
        Self { short, long, deaf }
    }

    /// Never waits. If they have not read hundreds of these, it ends the conversation.
    pub fn say(&self, kind: u8, what: &[u8]) {
        debug_assert!(what.len() <= MOST);
        if let Err(TrySendError::Full(_)) = self.short.try_send(message(kind, &[what])) {
            self.deaf.notify_one();
        }
    }

    /// Something large goes on the side, while there is nothing else to say.
    pub fn give(&self, kind: u8, what: Arc<[u8]>) {
        _ = self.long.send((kind, what));
    }
}

async fn speak(
    say: &mut SendStream,
    mut news: Receiver<Vec<u8>>,
    mut large: UnboundedReceiver<(u8, Arc<[u8]>)>,
    size: usize,
    rate: impl Fn() -> u64,
) {
    // Pictures go first.
    _ = say.set_priority(-1);
    let (mut now, mut next) = (None::<(u8, Arc<[u8]>, usize)>, tokio::time::Instant::now());
    loop {
        let sent = tokio::select! {
            biased;
            short = news.recv() => match short {
                Some(short) => say.write_all(&short).await,
                None => break,
            },
            Some((kind, what)) = large.recv(), if now.is_none() => {
                now = Some((kind, what, 0));
                next = tokio::time::Instant::now();
                Ok(())
            }
            _ = tokio::time::sleep_until(next), if now.is_some() => {
                let Some((kind, what, at)) = now.take() else { continue };
                let part = &what[at..(at + size).min(what.len())];
                let length = (what.len() as u32).to_be_bytes();
                let begun = [&[1][..], &length].concat();
                let written = say.write_all(&message(kind, &[if at == 0 { &begun } else { &[0] }, part])).await;
                next = tokio::time::Instant::now() + Duration::from_secs_f64(part.len() as f64 * 8.0 / rate().max(100_000) as f64);
                let at = at + part.len();
                if at < what.len() {
                    now = Some((kind, what, at));
                }
                written
            }
        };
        if sent.is_err() {
            return;
        }
    }
    // The stream ends with the connection, because a host takes its end for a viewer who left.
    _ = say.stopped().await;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn messages_come_out_as_they_went_in() {
        let (one, two) = (message(7, &[b"ab", b"c"]), message(b'K', &[]));
        let (mut ear, mut heard) = (Ear::default(), Vec::new());
        // In crumbs, as they may arrive.
        for byte in [&one[..], &two, &one].concat() {
            ear.hear(&[byte]);
            while let Some(message) = ear.next().unwrap() {
                heard.push(message);
            }
        }
        let abc = || (7, b"abc".to_vec());
        assert_eq!(heard, [abc(), (b'K', Vec::new()), abc()]);
        ear.hear(&[1, 0xff, 0xff, 0xff]);
        assert!(ear.next().is_err());
    }

    /// A viewer's stream to a host that has yet to read anything, and what it reads from.
    async fn to_a_host() -> (SendStream, iroh::endpoint::RecvStream, [iroh::Endpoint; 2]) {
        use crate::{net, pace::Flow};
        let here = net::Net::Loopback((std::net::Ipv4Addr::LOCALHOST, 0).into());
        let viewer = net::endpoint(&here, iroh::SecretKey::generate()).await.unwrap();
        let host = net::endpoint(&here, iroh::SecretKey::generate()).await.unwrap();
        let address = iroh::EndpointAddr::new(host.id()).with_ip_addr(host.bound_sockets()[0]);
        let config = host.create_server_config_builder(vec![net::ALPN.to_vec()]);
        let config = Arc::new(config.set_transport_config(net::transport(Flow::new(1_000_000), true)).build());
        let (there, here) = tokio::join!(async { viewer.connect(address, net::ALPN).await.unwrap() }, async {
            host.accept().await.unwrap().accept_with(config).unwrap().await.unwrap()
        });
        let (mut say, _) = there.open_bi().await.unwrap();
        say.write_all(b"!").await.unwrap();
        let (_, mut hear) = here.accept_bi().await.unwrap();
        hear.read_exact(&mut [0]).await.unwrap();
        // The connections live as long as the endpoints.
        tokio::spawn(async move { tokio::join!(there.closed(), here.closed()) });
        (say, hear, [viewer, host])
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn whoever_never_reads_is_not_told_for_ever() {
        let (say, mut hear, _ends) = to_a_host().await;
        let mouth = Mouth::new(say, PART, || 1_000_000);
        // A lot at once is fine, in the right order.
        (0..MOST_WAITING as u32 / 2).for_each(|n| mouth.say(PLAY, &n.to_be_bytes()));
        let mut said = [0; HEAD + 4];
        for n in 0..MOST_WAITING as u32 / 2 {
            hear.read_exact(&mut said).await.unwrap();
            assert_eq!(said[HEAD..], n.to_be_bytes());
        }
        // Several times what may wait, and what fits on the way.
        (0..9 * MOST_WAITING).for_each(|_| mouth.say(PLAY, &[0; 4]));
        tokio::time::sleep(Duration::from_millis(200)).await;
        let rest = tokio::time::timeout(Duration::from_secs(3), hear.read_to_end(1 << 20)).await;
        assert!(rest.expect("it ends").is_err());
        assert!(mouth.short.is_closed(), "and nothing is kept for them");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_keyframe_can_be_asked_for_while_a_sound_is_on_its_way() {
        let (say, mut hear, _ends) = to_a_host().await;
        let mouth = Mouth::new(say, SMALL_PART, || 1_000_000);
        let gift: Vec<u8> = (0..5000).map(|n| n as u8).collect();
        mouth.give(GIFT, gift.clone().into());
        // By then the host has as much as it takes, and has read nothing of it.
        tokio::time::sleep(Duration::from_millis(300)).await;
        mouth.say(b'K', &[]);
        let (mut ear, mut pieces, mut before, mut asked) = (Ear::default(), Pieces::default(), 0, None);
        let whole = loop {
            let mut some = [0; 100];
            let length = hear.read(&mut some).await.unwrap().unwrap();
            ear.hear(&some[..length]);
            let mut whole = None;
            while let Some((kind, what)) = ear.next().unwrap() {
                match kind {
                    GIFT => (before, whole) = (before + what.len(), pieces.take(&what, HEAVIEST_GIFT).unwrap()),
                    _ => asked = Some(before),
                }
            }
            if let Some(whole) = whole {
                break whole;
            }
        };
        assert_eq!(whole, gift);
        assert!(asked.expect("it comes before the sound ends") <= 1600, "{asked:?}");
    }

    #[test]
    fn an_offer_comes_out_as_it_went_in() {
        let long = "ä".repeat(LONGEST + 5);
        for (names, shown, pick, choose) in [
            ([Some("Glider".to_string()), Some("Browser".to_string())], 1, Some(0), true),
            ([None, Some("Monitor 1".into())], 1, None, false),
            ([None, None], 0, None, true),
        ] {
            let offer = Offer { names, shown, pick, choose };
            assert_eq!(read_offer(&write_offer(&offer)).unwrap(), offer);
        }
        let offer = Offer { names: [Some(long), Some("a\nb".into())], ..Default::default() };
        let read = read_offer(&write_offer(&offer)).unwrap();
        assert_eq!(read.names, [Some("ä".repeat(LONGEST)), Some("ab".into())]);
        for bad in
            [&[][..], &[1, 2, 0xff, 0, 0], &[1, 0, 2, 0, 0], &[1, 0, 0xff, 3, b'a'], &[1, 0, 0xff, 0], &[1, 0, 0xff, 1, 0xff, 0]]
        {
            assert!(read_offer(bad).is_err(), "{bad:?}");
        }
        assert_eq!((read_pick(&write_pick(Some(1))).unwrap(), read_pick(&write_pick(None)).unwrap()), (Some(1), None));
        assert!(read_pick(&[2]).is_err() && read_pick(&[]).is_err());
    }

    #[test]
    fn a_soundboard_comes_out_as_it_went_in() {
        let label = |name: &str| Label::new(name, "🥁");
        // The longest names that there can be, and as many as there can be.
        let all: Vec<_> = (0..crate::jukebox::MOST_BUTTONS as u32)
            .map(|id| Button { id, label: label(&"\u{10ffff}".repeat(99)), waits: id == 1 })
            .collect();
        let buttons = Buttons { on: true, hears: true, plays: true, brings: false, all };
        let said = write_buttons(&buttons);
        assert!(said.len() <= MOST, "{}", said.len());
        assert_eq!(read_buttons(&said).unwrap(), buttons);
        assert!(read_buttons(&said[..said.len() - 1]).is_err() && read_buttons(&[1, 1]).is_err());

        for by in [By::Host, By::You, By::Friend("anna".into()), By::Someone] {
            let played = Played { id: 7, label: label("Drum roll"), by, length: Duration::from_millis(2700) };
            assert_eq!(read_played(&write_played(9, &played)).unwrap(), (9, played));
        }
        assert!(read_played(&[0; 13]).is_err());
        assert_eq!(read_number(&[0, 0, 1, 0]).unwrap(), 256);
    }

    /// It stands over the picture, and must not look like more than it is.
    #[test]
    fn a_label_says_no_more_than_it_may() {
        let mut out = Vec::new();
        put_label(&mut out, &Label { name: "a\nb\u{202e}c  ".into(), sign: "Click here".into() });
        let label = get_label(&mut &out[..]).unwrap();
        assert_eq!((label.name.as_str(), clip::SIGNS.contains(&label.sign.as_str())), ("abc", true));
    }

    #[test]
    fn something_large_is_put_together_and_never_grows_too_large() {
        let begin = |length: u32, rest: &[u8]| [&[1][..], &length.to_be_bytes(), rest].concat();
        let mut pieces = Pieces::default();
        assert_eq!(pieces.take(&[0, 9], 9).unwrap(), None);
        assert_eq!(pieces.take(&begin(4, b"ab"), 9).unwrap(), None);
        // Another one begins before the first is there.
        assert_eq!(pieces.take(&begin(3, b"x"), 9).unwrap(), None);
        assert_eq!(pieces.take(b"\0yz", 9).unwrap(), Some(b"xyz".to_vec()));
        assert_eq!(pieces.take(&begin(0, b""), 9).unwrap(), Some(Vec::new()));
        assert!(pieces.take(&begin(10, b""), 9).is_err());
        let mut pieces = Pieces::default();
        assert!(pieces.take(&begin(3, b"wxyz"), 9).is_err());
        assert!(pieces.take(&[1, 0], 9).is_err());
    }
}
