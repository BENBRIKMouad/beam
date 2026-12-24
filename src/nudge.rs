//! Opens the way in through this PC's own firewall, for a private share over Tailscale. A firewall lets answers in,
//! even where it blocks the program otherwise. So the host first sends a packet to everyone who could come, and
//! whoever comes from the port that it went to looks like an answer.
use crate::net::{self, Net};
use crate::private::Near;
use crate::tailscale::{self, Person};
use iroh::{Endpoint, EndpointAddr, PublicKey, SecretKey};
use std::collections::{HashMap, HashSet};
use std::net::{IpAddr, Ipv4Addr};
use std::time::Duration;

/// Where viewers come from. Each share that somebody watches needs its own, and one of a friend two while it is looked for.
pub const PORTS: [u16; 4] = [42_326, 42_327, 42_328, 42_329];
/// Firewalls forget where a packet went after a while, and friends switch their PCs on.
const AGAIN: Duration = Duration::from_secs(10);
/// Long enough for one packet to each.
const MOMENT: Duration = Duration::from_millis(300);
/// Nobody has that many friends, but a company may have that many PCs.
const MOST: usize = 100;

/// Who hears from us. They can tell that beam runs here, so it is up to the user.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum Hello {
    #[default]
    Everyone,
    /// By what Tailscale calls them.
    Only(Vec<String>),
}

impl Hello {
    pub fn is_for(&self, person: &Person) -> bool {
        match self {
            Hello::Everyone => true,
            Hello::Only(ids) => ids.contains(&person.id),
        }
    }
}

/// A way in, and for whom it is.
pub struct Way {
    pub endpoint: Endpoint,
    pub hello: Hello,
    /// Whether everybody who is expected is in. Then nobody hears from us.
    pub full: Box<dyn Fn() -> bool + Send + Sync>,
    /// Is told the PCs of everybody else, each time they are looked for.
    pub others: Box<dyn Fn(HashSet<IpAddr>) + Send + Sync>,
}

/// Goes on until the endpoints are closed. Does nothing for shares that are not private.
pub async fn keep_on(net: Net, mut ways: Vec<Way>) {
    let Net::Private(networks) = &net else { return };
    let Some(near) = networks.iter().find(|n| n.tailscale) else { return };
    // The same nobody for each of them every time, because iroh never forgets one.
    let mut nobodies = HashMap::new();
    loop {
        ways.retain(|w| !w.endpoint.is_closed());
        if ways.is_empty() {
            return;
        }
        if ways.iter().any(|w| !(w.full)()) {
            let (tell, told) = tokio::sync::oneshot::channel();
            // Not one of tokio's threads, because the share could not end before those do.
            std::thread::spawn(move || _ = tell.send(tailscale::people()));
            // If Tailscale hangs, it is not asked again.
            let Ok(Ok(people)) = tokio::time::timeout(AGAIN, told).await else { return };
            round(near, &ways, &people.unwrap_or_default(), &mut nobodies);
        }
        tokio::time::sleep(AGAIN).await;
    }
}

/// One packet to everybody who is to get one, and to nobody else.
fn round(near: &Near, ways: &[Way], people: &[Person], nobodies: &mut HashMap<(PublicKey, Ipv4Addr), PublicKey>) {
    for way in ways.iter().filter(|w| !(w.full)()) {
        let (chosen, others): (Vec<_>, Vec<_>) = people.iter().partition(|p| way.hello.is_for(p));
        // If Tailscale did not answer, what it said before still counts.
        if !people.is_empty() {
            (way.others)(others.iter().flat_map(|p| &p.pcs).map(|(ip, _)| IpAddr::V4(*ip)).collect());
        }
        let on = chosen.into_iter().flat_map(|p| &p.pcs).filter(|(ip, on)| *on && near.contains(IpAddr::V4(*ip)));
        for (ip, _) in on.take(MOST) {
            let nobody = *nobodies.entry((way.endpoint.id(), *ip)).or_insert_with(|| SecretKey::generate().public());
            tokio::spawn(nudge(way.endpoint.clone(), nobody, *ip, &PORTS));
        }
    }
}

/// The start of a connection to someone who does not exist, because only the endpoint can send from its port. Nobody
/// has the key for it, so it can never be answered. It says that beam is here, and nothing else.
async fn nudge(endpoint: Endpoint, nobody: PublicKey, ip: Ipv4Addr, ports: &[u16]) {
    let there = ports.iter().fold(EndpointAddr::new(nobody), |a, port| a.with_ip_addr((ip, *port).into()));
    _ = tokio::time::timeout(MOMENT, endpoint.connect(there, net::ALPN)).await;
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::net::UdpSocket;

    #[tokio::test]
    async fn a_nudge_comes_from_the_port_that_viewers_come_to() {
        let near = Near { address: "127.0.0.1/32".parse().unwrap(), name: "test".into(), tailscale: true };
        let host = net::endpoint(&Net::Private([near].into()), SecretKey::generate()).await.unwrap();
        let doors = [UdpSocket::bind("127.0.0.1:0").await.unwrap(), UdpSocket::bind("127.0.0.1:0").await.unwrap()];
        let ports = doors.each_ref().map(|d| d.local_addr().unwrap().port());
        // The second time counts as well, because firewalls forget.
        let nobody = SecretKey::generate().public();
        for _ in 0..2 {
            nudge(host.clone(), nobody, Ipv4Addr::LOCALHOST, &ports).await;
            for door in &doors {
                let mut heard = [0; 2000];
                let come = tokio::time::timeout(Duration::from_secs(2), door.recv_from(&mut heard));
                let (length, from) = come.await.unwrap().unwrap();
                assert_eq!(from, host.bound_sockets()[0]);
                // Whoever listens learns nothing about who shares.
                assert!(!heard[..length].windows(32).any(|w| w == host.id().as_bytes()));
                while door.try_recv_from(&mut heard).is_ok() {}
            }
        }
        host.close().await;
    }

    #[tokio::test]
    async fn viewers_come_from_there_unless_others_do_already() {
        let near = Near { address: "127.0.0.3/32".parse().unwrap(), name: "test".into(), tailscale: true };
        let net = Net::Private([near].into());
        let mut all = Vec::new();
        for _ in 0..PORTS.len() + 1 {
            all.push(net::visitor(&net, SecretKey::generate()).await.unwrap());
        }
        let ports: Vec<_> = all.iter().map(|e| e.bound_sockets()[0].port()).collect();
        assert_eq!(ports[..PORTS.len()], PORTS);
        assert!(!PORTS.contains(&ports[PORTS.len()]));
        for endpoint in all {
            endpoint.close().await;
        }
    }

    #[tokio::test]
    async fn whoever_is_not_chosen_hears_nothing() {
        let near = Near { address: "127.0.0.1/8".parse().unwrap(), name: "test".into(), tailscale: true };
        let endpoint = net::endpoint(&Net::Private([near.clone()].into()), SecretKey::generate()).await.unwrap();
        let mut people = Vec::new();
        let mut doors = Vec::new();
        // The last one is chosen as well, but their PC is off.
        for (n, id) in ["anna", "ben", "cleo"].into_iter().enumerate() {
            let ip = Ipv4Addr::new(127, 0, 0, 11 + n as u8);
            people.push(Person { id: id.into(), name: id.into(), mine: false, pcs: vec![(ip, id != "cleo")] });
            doors.push(UdpSocket::bind((ip, PORTS[1])).await.unwrap());
        }
        for (hello, full, expected) in [
            (Hello::Only(vec!["ben".into(), "cleo".into()]), false, [false, true, false]),
            (Hello::Only(vec![]), false, [false; 3]),
            (Hello::Everyone, true, [false; 3]),
            (Hello::Everyone, false, [true, true, false]),
        ] {
            round(
                &near,
                &[Way { endpoint: endpoint.clone(), hello, full: Box::new(move || full), others: Box::new(|_| ()) }],
                &people,
                &mut HashMap::new(),
            );
            tokio::time::sleep(2 * MOMENT).await;
            let heard = doors.iter().map(|door| {
                let packets = std::iter::from_fn(|| door.try_recv_from(&mut [0; 2000]).ok()).count();
                packets > 0
            });
            assert_eq!(heard.collect::<Vec<_>>(), expected);
        }
        endpoint.close().await;
    }
}
