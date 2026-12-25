//! Asks the router to let friends in while something is shared. iroh asks too, but from no address in particular, and
//! then Windows may ask through an adapter that leads nowhere. This asks from the address that leads to the router.
use crate::net;
use igd_next::aio::Gateway;
use igd_next::aio::tokio::{Tokio, search_gateway};
use igd_next::{PortMappingProtocol::UDP, SearchOptions};
use iroh::Endpoint;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::pin::pin;
use std::time::Duration;
use tokio::time::timeout;

/// The router closes the port by itself after this long, in case we crash.
const LEASE: Duration = Duration::from_secs(20 * 60);
const PATIENCE: Duration = Duration::from_secs(5);

/// A port that the router passes on to an endpoint of ours.
struct Port {
    gateway: Gateway<Tokio>,
    ours: SocketAddr,
    theirs: SocketAddr,
}

/// Keeps a port open until the endpoint closes. Whatever goes wrong only means that friends have to find another way.
pub async fn keep_open(endpoint: Endpoint) {
    let mut closed = pin!(endpoint.closed());
    let mut port: Option<Port> = None;
    loop {
        let good = match &port {
            // This PC may be in another network now.
            Some(port) => own_address().is_some_and(|ip| ip == port.ours.ip()) && port.renew().await,
            None => false,
        };
        if !good {
            if let Some(old) = port.take() {
                endpoint.remove_external_addr(&old.theirs).await;
                old.close().await;
            }
            let found = tokio::select! {
                biased;
                _ = &mut closed => return,
                found = Port::find(&endpoint) => found,
            };
            // Not cut short by the end, because then nobody would know whether it is open.
            if let Some(found) = found
                && found.renew().await
            {
                endpoint.add_external_addr(found.theirs).await;
                port = Some(found);
            }
        }
        tokio::select! {
            _ = &mut closed => break,
            _ = tokio::time::sleep(LEASE / 2) => {}
        }
    }
    if let Some(port) = port {
        port.close().await;
    }
}

fn own_address() -> Option<Ipv4Addr> {
    netdev::get_default_interface().ok()?.ipv4.first().map(|n| n.addr())
}

impl Port {
    /// The port that the router could open. Nothing is open yet.
    async fn find(endpoint: &Endpoint) -> Option<Self> {
        let port = endpoint.bound_sockets().iter().find(|s| s.is_ipv4())?.port();
        let ours = SocketAddr::new(own_address()?.into(), port);
        let mut options = SearchOptions::default();
        options.bind_addr = SocketAddr::new(ours.ip(), 0);
        (options.timeout, options.single_search_timeout) = (Some(PATIENCE), Some(PATIENCE));
        let gateway = search_gateway(options).await.ok()?;
        let outside: IpAddr = timeout(PATIENCE, gateway.get_external_ip()).await.ok()?.ok()?;
        // Behind another router, or one of the provider's, an open port here leads nowhere.
        if !net::public(outside) {
            return None;
        }
        Some(Self { gateway, ours, theirs: SocketAddr::new(outside, port) })
    }

    /// Some routers can only open a port for ever. That would stay behind if we crash, so then there is none.
    async fn renew(&self) -> bool {
        let asked = self.gateway.add_port(UDP, self.theirs.port(), self.ours, LEASE.as_secs() as u32, "beam");
        matches!(timeout(PATIENCE, asked).await, Ok(Ok(())))
    }

    async fn close(self) {
        _ = timeout(PATIENCE, self.gateway.remove_port(UDP, self.theirs.port())).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use iroh::endpoint::presets;

    #[tokio::test(flavor = "multi_thread")]
    async fn the_end_does_not_wait_for_a_search() {
        let endpoint = Endpoint::builder(presets::Minimal).bind().await.unwrap();
        endpoint.close().await;
        timeout(Duration::from_secs(1), keep_open(endpoint)).await.unwrap();
    }

    /// Needs a router that opens ports. Run with `cargo test the_router -- --ignored --nocapture`.
    #[tokio::test(flavor = "multi_thread")]
    #[ignore = "opens a port in the real router"]
    async fn the_router_opens_a_port_and_closes_it() {
        let endpoint = Endpoint::builder(presets::Minimal).bind().await.unwrap();
        let port = endpoint.bound_sockets().iter().find(|s| s.is_ipv4()).unwrap().port();
        let mut options = SearchOptions::default();
        options.bind_addr = SocketAddr::new(own_address().unwrap().into(), 0);
        let gateway = search_gateway(options).await.unwrap();
        let is_open = async || {
            for n in 0..200 {
                let Ok(entry) = gateway.get_generic_port_mapping_entry(n).await else { return false };
                if entry.internal_port == port {
                    println!(
                        "{} -> {}:{}, {} s",
                        entry.external_port, entry.internal_client, entry.internal_port, entry.lease_duration
                    );
                    return true;
                }
            }
            false
        };
        assert!(!is_open().await);
        let keeping = tokio::spawn(keep_open(endpoint.clone()));
        while !endpoint.addr().ip_addrs().any(|a| net::public(a.ip()) && a.port() == port) {
            assert!(!keeping.is_finished());
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        assert!(is_open().await);
        endpoint.close().await;
        keeping.await.unwrap();
        assert!(!is_open().await);
    }
}
