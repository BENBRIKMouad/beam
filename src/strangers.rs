//! Keeps strangers, who have not proven yet that they know the code, from taking the places of everyone else.
use iroh::PublicKey;
use iroh::endpoint::{Incoming, IncomingAddr};
use std::collections::HashMap;
use std::net::{IpAddr, Ipv6Addr};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Being checked at once.
const MOST: usize = 64;
/// Of these, through relays. An identity costs nothing there, and an address does.
const MOST_RELAYED: usize = 32;
/// From one address.
const EACH: usize = 8;
/// From here on, somebody has to show first that they are where they claim to be. That takes them one more round trip,
/// and does not always work while they try several ways at once.
const UNSEEN: usize = 4;
/// So many from one address may fail in `WHILE`. iroh keeps a little of everyone who comes, for good.
const FAILURES: usize = 60;
const WHILE: Duration = Duration::from_secs(60);

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
enum Origin {
    At(IpAddr),
    Relayed(PublicKey),
}

impl Origin {
    fn of(address: IncomingAddr) -> Option<Self> {
        match address {
            IncomingAddr::Ip(address) => Some(Self::At(match address.ip().to_canonical() {
                // Everyone has at least so many of these.
                IpAddr::V6(ip) => Ipv6Addr::from_bits(ip.to_bits() >> 64 << 64).into(),
                ip => ip,
            })),
            IncomingAddr::Relay { endpoint_id, .. } => Some(Self::Relayed(endpoint_id)),
            _ => None,
        }
    }
}

struct Known {
    here: usize,
    failed: usize,
    since: Instant,
}

#[derive(Debug, PartialEq)]
enum Verdict {
    In,
    /// First they have to show that they are there.
    Prove,
    Out,
}

/// For one way in.
#[derive(Clone, Default)]
pub struct Strangers(Arc<Mutex<HashMap<Origin, Known>>>);

impl Strangers {
    /// None if they have to come again, or not at all. They know that already.
    pub fn admit(&self, incoming: Incoming) -> Option<(Incoming, Place)> {
        let origin = Origin::of(incoming.remote_addr());
        match origin.map(|o| (o, self.judge(o, incoming.remote_addr_validated(), Instant::now()))) {
            Some((origin, Verdict::In)) => Some((incoming, Place { all: self.clone(), origin, passed: false })),
            Some((_, Verdict::Prove)) => {
                _ = incoming.retry();
                None
            }
            _ => {
                incoming.refuse();
                None
            }
        }
    }

    fn judge(&self, origin: Origin, seen: bool, now: Instant) -> Verdict {
        let mut all = self.0.lock().unwrap();
        all.retain(|_, k| k.here > 0 || now.duration_since(k.since) < WHILE);
        let here: usize = all.values().map(|k| k.here).sum();
        let relayed = matches!(origin, Origin::Relayed(_));
        if !relayed && !seen && here >= UNSEEN {
            return Verdict::Prove;
        }
        let through_relays: usize = all.iter().filter(|(o, _)| matches!(o, Origin::Relayed(_))).map(|(_, k)| k.here).sum();
        if here >= MOST || (relayed && through_relays >= MOST_RELAYED) {
            return Verdict::Out;
        }
        let known = all.entry(origin).or_insert(Known { here: 0, failed: 0, since: now });
        if now.duration_since(known.since) >= WHILE {
            (known.failed, known.since) = (0, now);
        }
        if known.here >= EACH || known.failed >= FAILURES {
            return Verdict::Out;
        }
        known.here += 1;
        Verdict::In
    }
}

/// Held while somebody is being checked.
pub struct Place {
    all: Strangers,
    origin: Origin,
    passed: bool,
}

impl Place {
    /// They are no stranger.
    pub fn passed(mut self) {
        self.passed = true;
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        if let Some(known) = self.all.0.lock().unwrap().get_mut(&self.origin) {
            known.here -= 1;
            known.failed += !self.passed as usize;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use iroh::SecretKey;

    fn at(n: u8) -> Origin {
        Origin::At([192, 0, 2, n].into())
    }

    /// Like `admit`, for somebody who may have shown that they are there.
    fn come(all: &Strangers, origin: Origin, seen: bool, now: Instant) -> Result<Place, Verdict> {
        match all.judge(origin, seen, now) {
            Verdict::In => Ok(Place { all: all.clone(), origin, passed: false }),
            other => Err(other),
        }
    }

    #[test]
    fn one_address_cannot_take_all_places() {
        let (all, now) = (Strangers::default(), Instant::now());
        let held: Vec<_> = (0..100).filter_map(|_| come(&all, at(1), true, now).ok()).collect();
        assert_eq!(held.len(), EACH);
        assert!(come(&all, at(2), true, now).is_ok());
        drop(held);
        assert!(come(&all, at(1), true, now).is_ok());
    }

    #[test]
    fn made_up_addresses_take_few_places() {
        let (all, now) = (Strangers::default(), Instant::now());
        let held: Vec<_> = (0..100).filter_map(|n| come(&all, at(n), false, now).ok()).collect();
        assert_eq!(held.len(), UNSEEN);
        // Whoever is really there gets in, also at an address that somebody else claims to have.
        assert_eq!(come(&all, at(1), false, now).err(), Some(Verdict::Prove));
        assert!(come(&all, at(1), true, now).is_ok());
    }

    #[test]
    fn relays_leave_places_for_others() {
        let (all, now) = (Strangers::default(), Instant::now());
        let someone = || Origin::Relayed(SecretKey::generate().public());
        let held: Vec<_> = (0..100).filter_map(|_| come(&all, someone(), false, now).ok()).collect();
        assert_eq!(held.len(), MOST_RELAYED);
        assert!(come(&all, at(1), true, now).is_ok());
    }

    #[test]
    fn whoever_fails_too_often_has_to_wait() {
        let (all, now) = (Strangers::default(), Instant::now());
        // Friends who do get in do not count.
        (0..2 * FAILURES).for_each(|_| come(&all, at(1), true, now).unwrap().passed());
        (0..FAILURES).for_each(|_| drop(come(&all, at(1), true, now).unwrap()));
        assert_eq!(come(&all, at(1), true, now).err(), Some(Verdict::Out));
        assert!(come(&all, at(2), true, now).is_ok());
        assert!(come(&all, at(1), true, now + WHILE).is_ok());
        // Nothing is kept for good.
        _ = come(&all, at(3), true, now + 3 * WHILE);
        assert_eq!(all.0.lock().unwrap().len(), 1);
    }

    #[test]
    fn a_whole_network_of_new_addresses_is_one() {
        let of = |text: &str| Origin::of(IncomingAddr::Ip(text.parse().unwrap())).unwrap();
        assert_eq!(of("[2001:db8:1:2::1]:1"), of("[2001:db8:1:2:ffff::9]:2"));
        assert_ne!(of("[2001:db8:1:2::1]:1"), of("[2001:db8:1:3::1]:1"));
        assert_eq!(of("[::ffff:192.0.2.1]:5"), at(1));
        assert_ne!(of("192.0.2.1:5"), of("192.0.2.2:5"));
    }
}
