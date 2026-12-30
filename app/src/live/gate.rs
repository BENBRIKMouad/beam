//! Whether the firewall of Windows lets friends come to a private share, and the button for when it does not.
use super::*;
use crate::{Asked, Doorway, Gate, Hello, Panel, Room, Way};
use beam::firewall;

fn doorway(door: Option<&Door>, tailscale: bool) -> Doorway {
    match door {
        None | Some(Door::Open) => Doorway::Open,
        Some(Door::Public) => Doorway::Public,
        // Whoever is on Tailscale is expected, see nudge.rs. Only an older beam does not come from where it should.
        Some(Door::Shut) if tailscale => Doorway::HalfShut,
        Some(Door::Shut) => Doorway::Shut,
    }
}

/// By the address alone. Only our own ones are asked about.
fn is_tailscale(ip: &IpAddr) -> bool {
    matches!(ip, IpAddr::V4(ip) if ip.octets()[0] == 100 && ip.octets()[1] & 0xc0 == 64)
}

impl App {
    pub(super) fn gate(&self) -> Gate<'_> {
        self.window.global()
    }

    /// The addresses in private mode, and whom each is for, if not for everyone.
    pub(super) fn ways<'a>(&self, places: impl Iterator<Item = (&'a str, &'a Place)>) -> ModelRc<Way> {
        let say = self.window.global::<Say>();
        let (doors, mut told) = (self.doors.borrow(), HashSet::new());
        let way = |(friend, place): (&str, &Place)| {
            let name =
                if place.tailscale { say.invoke_tailscale() } else { say.invoke_network(state::plain(&place.network).into()) };
            let name = if friend.is_empty() { name } else { say.invoke_way_of(state::plain(friend).into(), name) };
            let ip = place.address.ip();
            // Friends have the same addresses, so it is enough to say it at the first.
            let door = if told.insert(ip) { doorway(doors.get(&ip), place.tailscale) } else { Doorway::Open };
            Way { name, address: place.address.to_string().into(), door, theirs: !friend.is_empty() }
        };
        ModelRc::new(VecModel::from_iter(places.map(way)))
    }

    /// Looks at the firewall, and says beside each address what it does.
    pub(super) fn look_at_doors<'a>(&self, places: impl Iterator<Item = &'a Place>) {
        let all: Vec<_> = places.map(|p| p.address.ip()).collect::<HashSet<_>>().into_iter().collect();
        if all.is_empty() {
            return;
        }
        self.gate().set_asked(Asked::No);
        std::thread::spawn(move || {
            let doors = firewall::doors(&all).unwrap_or_default();
            later(move |app| app.show_doors(all.into_iter().zip(doors).collect()));
        });
    }

    pub(super) fn show_doors(&self, doors: HashMap<IpAddr, Door>) {
        let is_shut = |doors: &HashMap<IpAddr, Door>| doors.iter().any(|(ip, door)| *door == Door::Shut && !is_tailscale(ip));
        let news = is_shut(&doors);
        let news = !is_shut(&self.doors.replace(doors)) && news;
        if let Some(share) = self.share.borrow().as_ref() {
            self.show_ways(&share.state);
            // Nobody can come before that is solved, and the way to do it is beside the addresses.
            let room = self.window.global::<Room>();
            if news && room.get_panel() == Panel::None {
                room.set_panel(Panel::Invite);
            }
        }
        self.show_pair_ways();
        // The choice of who can join says it too.
        let through = self.doors.borrow().iter().find(|(ip, _)| is_tailscale(ip)).map(|(_, door)| doorway(Some(door), false));
        self.window.global::<Hello>().set_door(through.unwrap_or(Doorway::Open));
    }

    /// The button. Windows asks the user, so this can take long.
    pub(super) fn let_friends_in(&self) {
        if self.gate().get_asked() == Asked::Now {
            return;
        }
        self.gate().set_asked(Asked::Now);
        let all: Vec<_> = self.doors.borrow().keys().copied().collect();
        std::thread::spawn(move || {
            let said = firewall::let_friends_in();
            let doors: HashMap<_, _> = firewall::doors(&all).map(|d| all.into_iter().zip(d).collect()).unwrap_or_default();
            let helped = !doors.is_empty() && doors.values().all(|d| *d != Door::Shut);
            later(move |app| {
                app.gate().set_asked(match said {
                    _ if helped => Asked::Done,
                    Ok(false) => Asked::Refused,
                    _ => Asked::Failed,
                });
                if !doors.is_empty() {
                    app.show_doors(doors);
                }
            });
        });
    }
}
