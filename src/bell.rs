//! "Tell my friends when I share." Whoever wants to hear of it can be reached by their paired friends all the time, see
//! line.rs, and whoever shares calls them. The call stays open for as long as the share runs, so its end says something
//! too. Nothing else goes over it. Versions before 0.3.0 know only this.
use crate::engine::online;
use crate::friends::{Friend, today};
use crate::net::{self, Net};
use crate::pace::Flow;
use anyhow::{Result, ensure};
use iroh::dns::DnsResolver;
use iroh::endpoint::{Connection, IdleTimeout, VarInt};
use iroh::{Endpoint, EndpointAddr, SecretKey};
use std::sync::Arc;
use std::time::Duration;
use tokio::runtime::Runtime;
use tokio::sync::watch;
use tokio::task::JoinSet;
use tokio::time::{sleep, timeout};

/// Its own protocol, so that nothing else can be asked for here.
pub const ALPN: &[u8] = b"beam-bell/1";
/// For someone to prove who they are.
pub const PATIENCE: Duration = Duration::from_secs(5);
/// For a friend to be found, and to answer.
pub const LISTEN: Duration = Duration::from_secs(10);
/// Before a friend who could not be reached is tried again. They may have started their PC by then.
const AGAIN: Duration = Duration::from_secs(45);

/// Hardly anything goes over it, and it stays open for hours.
fn quiet() -> iroh::endpoint::QuicTransportConfig {
    let silence: IdleTimeout = Duration::from_secs(30).try_into().expect("short enough");
    iroh::endpoint::QuicTransportConfig::builder()
        .max_concurrent_uni_streams(VarInt::from_u32(0))
        .max_concurrent_bidi_streams(VarInt::from_u32(1))
        .datagram_receive_buffer_size(None)
        .stream_receive_window(VarInt::from_u32(1 << 10))
        .receive_window(VarInt::from_u32(1 << 10))
        .max_idle_timeout(Some(silence))
        .keep_alive_interval(Duration::from_secs(10))
        .congestion_controller_factory(Flow::new(1_000_000))
        .build()
}

/// Calls friends for as long as it exists.
pub struct Ringing {
    stop: watch::Sender<bool>,
    calls: JoinSet<()>,
}

impl Ringing {
    /// They hear of it once `share` can be found, which knows the servers by the same `names`. `left` says who is not a
    /// friend any more.
    pub fn begin(
        runtime: &Runtime,
        net: &Net,
        share: Endpoint,
        names: DnsResolver,
        friends: Vec<Friend>,
        left: impl Fn(&Friend) -> bool + Send + Sync + 'static,
    ) -> Self {
        let (stop, stopped) = watch::channel(false);
        let left = Arc::new(left);
        let mut calls = JoinSet::new();
        for friend in friends {
            let (net, share, names) = (net.clone(), share.clone(), names.clone());
            let (left, mut stopped) = (left.clone(), stopped.clone());
            let calling = async move {
                online(&net, &share).await;
                call(&net, &names, &friend, &*left).await;
            };
            let gone = async move {
                tokio::select! {
                    _ = stopped.wait_for(|s| *s) => {}
                    _ = calling => {}
                }
            };
            calls.spawn_on(gone, runtime.handle());
        }
        Self { stop, calls }
    }

    /// Lets everyone know that it is over.
    pub async fn end(mut self) {
        _ = self.stop.send(true);
        let gone = async { while self.calls.join_next().await.is_some() {} };
        _ = timeout(Duration::from_secs(2), gone).await;
    }
}

/// Reaches one friend, stays connected, and comes back when that breaks.
async fn call(net: &Net, names: &DnsResolver, friend: &Friend, left: &(dyn Fn(&Friend) -> bool + Send + Sync)) {
    // So that the friend hears of the end at once, and does not find out half a minute later.
    struct Goodbye(Connection);
    impl Drop for Goodbye {
        fn drop(&mut self) {
            self.0.close(0u32.into(), b"");
        }
    }
    while !left(friend) {
        let (day, mut pause) = (today(), AGAIN);
        // Their clock may be ahead or behind.
        for day in [day, day - 1, day + 1] {
            // As new as the call, so that nobody can tell who calls.
            let Ok(endpoint) = net::endpoint_with(net, SecretKey::generate(), 0, Some(names.clone())).await else { break };
            tokio::spawn(net::refuse(endpoint.clone()));
            if let Ok(Ok(connection)) = timeout(LISTEN, ring(&endpoint, friend, day, None)).await {
                let connection = Goodbye(connection);
                while connection.0.close_reason().is_none() && !left(friend) {
                    _ = timeout(Duration::from_secs(1), connection.0.closed()).await;
                }
                drop(connection);
                endpoint.close().await;
                // Perhaps only the network of either side has changed.
                pause = Duration::from_secs(3);
                break;
            }
            endpoint.close().await;
        }
        sleep(pause).await;
    }
}

pub async fn ring(endpoint: &Endpoint, friend: &Friend, day: u64, at: Option<std::net::SocketAddr>) -> Result<Connection> {
    let secrets = friend.bell(true, day);
    let mut address = EndpointAddr::new(secrets.host.public());
    address.addrs.extend(at.map(iroh::TransportAddr::Ip));
    let options = iroh::endpoint::ConnectOptions::new().with_transport_config(quiet());
    let connection = endpoint.connect_with_opts(address, ALPN, options).await?.await?;
    let (mut say, mut hear) = connection.open_bi().await?;
    say.write_all(&secrets.proof(&connection)?).await?;
    say.finish()?;
    let mut answer = [0];
    hear.read_exact(&mut answer).await?;
    ensure!(answer == [net::ENTER], "they said something else");
    Ok(connection)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::friends::tests::friend;

    /// Otherwise each call asks for the names of all servers once more, while the share does so too.
    #[tokio::test(flavor = "multi_thread")]
    async fn calls_ask_for_names_where_the_share_does() {
        let (names, asked) = crate::net::tests::nobody_knows();
        let net = Net::Internet { relay: None, ports: false };
        let anna = friend("anna");
        let calling = call(&net, &names, &anna, &|_| false);
        let heard = async {
            while !asked.lock().unwrap().iter().any(|name| name.starts_with("_iroh.")) {
                sleep(Duration::from_millis(20)).await;
            }
        };
        tokio::select! {
            _ = calling => unreachable!(),
            heard = timeout(Duration::from_secs(5), heard) => heard.expect("it asked somewhere else"),
        }
    }

    /// The other one of the two PCs.
    fn other(friend: &Friend) -> Friend {
        Friend { first: !friend.first, ..friend.clone() }
    }

    #[test]
    fn its_keys_are_for_nothing_else() {
        let (anna, day) = (friend("anna"), today());
        let ids = [
            anna.bell(true, day),
            anna.bell(false, day),
            anna.secrets(true, day),
            anna.secrets(false, day),
            anna.bell(true, day + 1),
            friend("ben").bell(true, day),
        ]
        .map(|s| s.host.public());
        for (i, id) in ids.iter().enumerate() {
            assert!(!ids[..i].contains(id), "{i}");
        }
        assert_eq!(anna.bell(true, day).host.public(), other(&anna).bell(false, day).host.public());
    }
}
