//! Sharing over Tailscale or the local network only, without any public server.
use crate::net::Net;
use anyhow::{Context, Result, bail, ensure};
use iroh::TransportAddr;
use iroh::endpoint::Connection;
use netdev::ipnet::Ipv4Net;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::time::Duration;

/// A network of this PC that private shares may use: this PC's address there, and who else belongs to it.
#[derive(Clone, Debug, PartialEq)]
pub struct Near {
    pub address: Ipv4Net,
    pub name: String,
    pub tailscale: bool,
}

impl Near {
    pub fn contains(&self, ip: IpAddr) -> bool {
        matches!(ip.to_canonical(), IpAddr::V4(ip) if self.address.contains(&ip))
    }
}

/// Tailscale first, because it also works from elsewhere.
pub fn networks() -> Vec<Near> {
    let mut found: Vec<Near> = netdev::get_interfaces()
        .into_iter()
        .filter(|i| i.is_up())
        .flat_map(|i| {
            let name = i.friendly_name.clone().unwrap_or_default();
            let tailscale = [Some(&name), i.description.as_ref()].into_iter().flatten().any(|n| n.contains("Tailscale"));
            // Virtual machines and the like have networks too, which lead nowhere.
            let leads_on = i.gateway.is_some();
            i.ipv4.into_iter().filter_map(move |a| near(a, &name, tailscale, leads_on)).collect::<Vec<_>>()
        })
        .collect();
    found.sort_by_key(|n| !n.tailscale);
    found
}

fn near(address: Ipv4Net, name: &str, tailscale: bool, leads_on: bool) -> Option<Near> {
    let ip = address.addr();
    let address = if tailscale {
        // Tailscale gives each PC a network of one. All of them are in this range.
        ensure_range(ip)?;
        Ipv4Net::new(ip, 10).ok()?
    } else if ip.is_private() && leads_on && address.prefix_len() >= 8 {
        address
    } else {
        return None;
    };
    Some(Near { address, name: name.into(), tailscale })
}

/// Carriers use the same range for customers, so it only counts on Tailscale's own adapter.
fn ensure_range(ip: Ipv4Addr) -> Option<()> {
    (ip.octets()[0] == 100 && ip.octets()[1] & 0xc0 == 64).then_some(())
}

pub fn host() -> Result<Net> {
    let networks = networks();
    ensure!(
        !networks.is_empty(),
        "--private needs Tailscale or a local network, and this PC is on neither. Is Tailscale switched on?"
    );
    Ok(Net::Private(networks.into()))
}

/// The viewer only uses the network that the host's address is in.
pub fn viewer(host: SocketAddr) -> Result<Net> {
    match networks().into_iter().find(|n| n.contains(host.ip())) {
        Some(near) => Ok(Net::Private([near].into())),
        None if matches!(host.ip(), IpAddr::V4(ip) if ensure_range(ip).is_some()) => {
            bail!("{} is an address in Tailscale, and Tailscale is not switched on here.", host.ip())
        }
        None => bail!(
            "{} is not in the same local network as this PC. If the host has Tailscale, ask for the command with that address.",
            host.ip()
        ),
    }
}

/// Reads what follows `--private` for a viewer.
pub fn address(text: &str) -> Result<SocketAddr> {
    text.parse().ok().filter(SocketAddr::is_ipv4).with_context(|| {
        format!("\"{text}\" is not an address like 100.101.102.103:51234. Copy the whole command that the host sees.")
    })
}

/// Whether someone at this address may take part.
pub fn allows(net: &Net, from: &TransportAddr) -> bool {
    match (net, from) {
        (Net::Private(networks), TransportAddr::Ip(from)) => networks.iter().any(|n| n.contains(from.ip())),
        (Net::Private(_), _) => false,
        _ => true,
    }
}

/// Hangs up when a connection finds a way through another network.
pub async fn guard(net: Net, connection: Connection) {
    while matches!(net, Net::Private(_)) && connection.close_reason().is_none() {
        if connection.paths().iter().any(|p| !allows(&net, p.remote_addr())) {
            return connection.close(0u32.into(), b"");
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::net;
    use iroh::{EndpointAddr, SecretKey};

    fn net_of(text: &str) -> Net {
        Net::Private([Near { address: text.parse().unwrap(), name: "test".into(), tailscale: false }].into())
    }

    fn at(text: &str) -> TransportAddr {
        TransportAddr::Ip(text.parse().unwrap())
    }

    #[test]
    fn only_tailscale_and_home_networks_count() {
        let near =
            |a: &str, tailscale, leads_on| near(a.parse().unwrap(), "", tailscale, leads_on).map(|n| n.address.to_string());
        assert_eq!(near("192.168.1.5/24", false, true).as_deref(), Some("192.168.1.5/24"));
        assert_eq!(near("100.70.1.2/32", true, false).as_deref(), Some("100.70.1.2/10"));
        // A carrier's network, a virtual one, a public address, one that Windows made up, and a strange one.
        assert_eq!(near("100.70.1.2/10", false, true), None);
        assert_eq!(near("172.20.0.1/20", false, false), None);
        assert_eq!(near("203.0.113.7/24", false, true), None);
        assert_eq!(near("169.254.3.4/16", false, true), None);
        assert_eq!(near("203.0.113.7/24", true, true), None);
        assert_eq!(near("10.0.0.1/1", false, true), None);
    }

    #[test]
    fn everyone_else_is_refused() {
        let net = net_of("192.168.1.5/24");
        assert!(allows(&net, &at("192.168.1.77:5000")));
        for other in ["192.168.2.77:5000", "203.0.113.7:5000", "127.0.0.1:5000", "[2001:db8::1]:5000", "100.64.1.2:5000"] {
            assert!(!allows(&net, &at(other)), "{other}");
        }
        assert!(allows(&net, &at("[::ffff:192.168.1.77]:5000")));
        assert!(!allows(&net, &TransportAddr::Relay("https://relay.example".parse().unwrap())));
    }

    #[tokio::test]
    async fn a_private_endpoint_knows_no_server_and_uses_no_other_address() {
        for net in [net_of("127.0.0.1/8"), host().unwrap_or(net_of("127.0.0.1/8"))] {
            let endpoint = net::endpoint(&net, SecretKey::generate()).await.unwrap();
            let sockets = endpoint.bound_sockets();
            assert!(!sockets.is_empty());
            assert!(sockets.iter().all(|s| allows(&net, &TransportAddr::Ip(*s))), "{sockets:?}");
            // Long enough to look for relays and open ports in the router, if it did that.
            tokio::time::sleep(Duration::from_secs(2)).await;
            let address = endpoint.addr();
            assert_eq!(address.relay_urls().count(), 0);
            assert!(address.addrs.iter().all(|a| allows(&net, a)), "{address:?}");
            assert!(endpoint.address_lookup().unwrap().is_empty());
            endpoint.close().await;
        }
    }

    #[tokio::test]
    async fn nothing_is_sent_outside_the_network() {
        // It listens on this PC, but at an address that does not belong to the network.
        let outside = tokio::net::UdpSocket::bind("127.0.0.2:0").await.unwrap();
        let inside = tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let endpoint = net::endpoint(&net_of("127.0.0.1/32"), SecretKey::generate()).await.unwrap();
        for (socket, expected) in [(&outside, false), (&inside, true)] {
            let host = EndpointAddr::new(SecretKey::generate().public()).with_ip_addr(socket.local_addr().unwrap());
            let dialing = tokio::spawn({
                let endpoint = endpoint.clone();
                async move { endpoint.connect(host, net::ALPN).await.map(|_| ()) }
            });
            let heard = tokio::time::timeout(Duration::from_secs(2), socket.recv_from(&mut [0; 2000])).await.is_ok();
            dialing.abort();
            assert_eq!(heard, expected);
        }
    }

    #[test]
    fn addresses_are_read_strictly() {
        assert!(address("100.70.1.2:51234").is_ok());
        for wrong in ["", "100.70.1.2", "maple-orbit", "example.com:80", "[2001:db8::1]:80", "100.70.1.2:99999"] {
            assert!(address(wrong).is_err(), "{wrong}");
        }
    }
}
