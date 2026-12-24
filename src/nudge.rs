//! Opens the way in through this PC's own firewall, for a private share over Tailscale. A firewall lets answers in,
//! even where it blocks the program otherwise. So the host first sends a packet to everyone who could come, and
//! whoever comes from the port that it went to looks like an answer.
use crate::net::{self, Net};
use crate::tailscale;
use iroh::{Endpoint, EndpointAddr, PublicKey, SecretKey};
use std::collections::HashMap;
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

/// Goes on until the endpoints are closed. Does nothing for shares that are not private.
pub async fn keep_on(net: Net, mut from: Vec<Endpoint>) {
    let Net::Private(networks) = &net else { return };
    let Some(near) = networks.iter().find(|n| n.tailscale) else { return };
    // The same nobody for each of them every time, because iroh never forgets one.
    let mut nobodies = HashMap::new();
    loop {
        from.retain(|e| !e.is_closed());
        if from.is_empty() {
            return;
        }
        let (tell, told) = tokio::sync::oneshot::channel();
        // Not one of tokio's threads, because the share could not end before those do.
        std::thread::spawn(move || _ = tell.send(tailscale::others()));
        // If Tailscale hangs, it is not asked again.
        let Ok(Ok(others)) = tokio::time::timeout(AGAIN, told).await else { return };
        let others = others.unwrap_or_default();
        for ip in others.into_iter().filter(|ip| near.contains(IpAddr::V4(*ip))).take(MOST) {
            for endpoint in &from {
                let nobody = *nobodies.entry((endpoint.id(), ip)).or_insert_with(|| SecretKey::generate().public());
                tokio::spawn(nudge(endpoint.clone(), nobody, ip, &PORTS));
            }
        }
        tokio::time::sleep(AGAIN).await;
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
    use crate::private::Near;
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
}
