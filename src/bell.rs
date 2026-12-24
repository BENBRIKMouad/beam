//! "Tell my friends when I share." Whoever wants to hear of it can be reached by their paired friends all the time, and
//! whoever shares calls them. The call stays open for as long as the share runs, so its end says something too. Nothing
//! else goes over it.
//!
//! Each friend has a way in of their own, as for a share, whose address changes every day. So strangers cannot find it,
//! and the public servers cannot recognise a PC by it.
use crate::code::Secrets;
use crate::friends::{Book, Friend, today};
use crate::net::{self, Net};
use crate::pace::Flow;
use anyhow::{Result, ensure};
use iroh::endpoint::{Connection, IdleTimeout, VarInt};
use iroh::{Endpoint, EndpointAddr, SecretKey};
use std::sync::Arc;
use std::time::Duration;
use tokio::runtime::Runtime;
use tokio::sync::{Notify, Semaphore, watch};
use tokio::task::{AbortHandle, JoinSet};
use tokio::time::{sleep, timeout};

/// Its own protocol, so that nothing else can be asked for here.
const ALPN: &[u8] = b"beam-bell/1";
/// For someone to prove who they are.
const PATIENCE: Duration = Duration::from_secs(5);
/// Calls that are being checked at once, for each friend.
const STRANGERS: usize = 4;
/// Between two looks at the list of friends and the date.
const LOOK: Duration = Duration::from_secs(20);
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

/// Can be called by every friend, until it is dropped.
pub struct Bell {
    look: Arc<Notify>,
    _runtime: Runtime,
}

impl Bell {
    /// `tell` gets the name of a friend who has begun to share, or stopped.
    pub fn hang(net: Net, book: Book, tell: impl Fn(String, bool) + Send + Sync + 'static) -> Result<Self> {
        let runtime = tokio::runtime::Builder::new_multi_thread().worker_threads(1).enable_all().build()?;
        let look = Arc::new(Notify::new());
        runtime.spawn(attend(net, book, look.clone(), Arc::new(tell)));
        Ok(Self { look, _runtime: runtime })
    }

    /// The list of friends has changed.
    pub fn look(&self) {
        self.look.notify_one();
    }
}

type Heard = Arc<dyn Fn(String, bool) + Send + Sync>;

/// Keeps one way in open for each friend that there is now.
async fn attend(net: Net, book: Book, look: Arc<Notify>, tell: Heard) {
    struct Hung {
        friend: Friend,
        day: u64,
        endpoint: Endpoint,
        task: AbortHandle,
        /// Whether they share.
        shares: watch::Receiver<bool>,
    }
    let mut hung: Vec<Hung> = Vec::new();
    let mut tasks = JoinSet::new();
    loop {
        // A list that cannot be read now stays as it was.
        if let Ok(friends) = book.friends() {
            let day = today();
            for old in hung.extract_if(.., |h| {
                h.day != day || !friends.iter().any(|f| f.secret == h.friend.secret && f.name == h.friend.name)
            }) {
                old.task.abort();
                if *old.shares.borrow() {
                    tell(old.friend.name.clone(), false);
                }
                // Closing says goodbye to whoever is connected.
                tokio::spawn(async move { old.endpoint.close().await });
            }
            for friend in friends {
                if hung.iter().any(|h| h.friend.secret == friend.secret) {
                    continue;
                }
                let secrets = friend.bell(false, day);
                let Ok(endpoint) = net::endpoint(&net, secrets.host.clone()).await else { continue };
                endpoint.set_alpns(vec![ALPN.to_vec()]);
                let (say, shares) = watch::channel(false);
                let task = tasks.spawn(serve(endpoint.clone(), secrets.into(), friend.name.clone(), say, tell.clone()));
                hung.push(Hung { friend, day, endpoint, task, shares });
            }
        }
        while tasks.try_join_next().is_some() {}
        tokio::select! {
            _ = look.notified() => {}
            _ = sleep(LOOK) => {}
        }
    }
}

/// Takes the calls of one friend. Only the newest one counts.
async fn serve(endpoint: Endpoint, secrets: Arc<Secrets>, name: String, shares: watch::Sender<bool>, tell: Heard) {
    let strangers = Arc::new(Semaphore::new(STRANGERS));
    let mut checking = JoinSet::new();
    let mut call: Option<Connection> = None;
    let say = |now: bool| {
        if shares.send_replace(now) != now {
            tell(name.clone(), now);
        }
    };
    loop {
        let over = async {
            match &call {
                Some(call) => _ = call.closed().await,
                None => std::future::pending().await,
            }
        };
        tokio::select! {
            incoming = endpoint.accept() => {
                let Some(incoming) = incoming else { return };
                let Ok(permit) = strangers.clone().try_acquire_owned() else {
                    incoming.refuse();
                    continue;
                };
                let config = endpoint.create_server_config_builder(vec![ALPN.to_vec()]).set_transport_config(quiet());
                let (config, secrets) = (Arc::new(config.build()), secrets.clone());
                checking.spawn(async move {
                    let _permit = permit;
                    let checked = async {
                        let connection = incoming.accept_with(config)?.await?;
                        let (mut say, mut hear) = connection.accept_bi().await?;
                        let mut proof = [0; net::PROOF];
                        hear.read_exact(&mut proof).await?;
                        ensure!(secrets.accepts(&connection, &proof), "somebody else");
                        say.write_all(&[net::ENTER]).await?;
                        say.finish()?;
                        anyhow::Ok(connection)
                    };
                    timeout(PATIENCE, checked).await
                });
            }
            Some(checked) = checking.join_next() => {
                if let Ok(Ok(Ok(connection))) = checked {
                    call = Some(connection);
                    say(true);
                }
            }
            _ = over => {
                call = None;
                say(false);
            }
        }
    }
}

/// Calls friends for as long as it exists.
pub struct Ringing {
    stop: watch::Sender<bool>,
    calls: JoinSet<()>,
}

impl Ringing {
    /// `left` says who is not a friend any more.
    pub fn begin(
        runtime: &Runtime,
        net: &Net,
        friends: Vec<Friend>,
        left: impl Fn(&Friend) -> bool + Send + Sync + 'static,
    ) -> Self {
        let (stop, stopped) = watch::channel(false);
        let left = Arc::new(left);
        let mut calls = JoinSet::new();
        for friend in friends {
            let (net, left, mut stopped) = (net.clone(), left.clone(), stopped.clone());
            let gone = async move {
                tokio::select! {
                    _ = stopped.wait_for(|s| *s) => {}
                    _ = call(&net, &friend, &*left) => {}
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
async fn call(net: &Net, friend: &Friend, left: &(dyn Fn(&Friend) -> bool + Send + Sync)) {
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
            let Ok(endpoint) = net::endpoint(net, SecretKey::generate()).await else { break };
            tokio::spawn(net::refuse(endpoint.clone()));
            if let Ok(Ok(connection)) = timeout(2 * PATIENCE, ring(&endpoint, friend, day, None)).await {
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

async fn ring(endpoint: &Endpoint, friend: &Friend, day: u64, at: Option<std::net::SocketAddr>) -> Result<Connection> {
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
    use std::net::Ipv4Addr;
    use std::sync::Mutex;

    /// One friend's way in, and what is heard there.
    async fn hung(friend: &Friend) -> (Endpoint, Arc<Mutex<Vec<bool>>>) {
        let net = Net::Loopback((Ipv4Addr::LOCALHOST, 0).into());
        let secrets = friend.bell(false, today());
        let endpoint = net::endpoint(&net, secrets.host.clone()).await.unwrap();
        endpoint.set_alpns(vec![ALPN.to_vec()]);
        let heard = Arc::new(Mutex::new(Vec::new()));
        let tell: Heard = Arc::new({
            let heard = heard.clone();
            move |_, shares| heard.lock().unwrap().push(shares)
        });
        tokio::spawn(serve(endpoint.clone(), secrets.into(), friend.name.clone(), watch::channel(false).0, tell));
        (endpoint, heard)
    }

    async fn until(what: &str, done: impl Fn() -> bool) {
        let waiting = async {
            while !done() {
                sleep(Duration::from_millis(10)).await;
            }
        };
        assert!(timeout(Duration::from_secs(5), waiting).await.is_ok(), "waited in vain: {what}");
    }

    /// The other one of the two PCs.
    fn other(friend: &Friend) -> Friend {
        Friend { first: !friend.first, ..friend.clone() }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_friend_hears_of_the_beginning_and_of_the_end() {
        let net = Net::Loopback((Ipv4Addr::LOCALHOST, 0).into());
        let anna = friend("anna");
        let (bell, heard) = hung(&anna).await;
        let at = Some(bell.bound_sockets()[0]);
        let ours = net::endpoint(&net, SecretKey::generate()).await.unwrap();
        let first = ring(&ours, &other(&anna), today(), at).await.unwrap();
        until("the beginning", || *heard.lock().unwrap() == [true]).await;
        // A second call takes the place of the first, and that is no news.
        let second = ring(&ours, &other(&anna), today(), at).await.unwrap();
        sleep(Duration::from_millis(200)).await;
        first.close(0u32.into(), b"");
        sleep(Duration::from_millis(200)).await;
        assert_eq!(*heard.lock().unwrap(), [true]);
        second.close(0u32.into(), b"");
        until("the end", || *heard.lock().unwrap() == [true, false]).await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn nobody_else_can_ring() {
        let net = Net::Loopback((Ipv4Addr::LOCALHOST, 0).into());
        let anna = friend("anna");
        let (bell, heard) = hung(&anna).await;
        let at = bell.bound_sockets()[0];
        let ours = net::endpoint(&net, SecretKey::generate()).await.unwrap();
        // Another friend does not even know the address, and somebody who does has no proof.
        let wrong = timeout(Duration::from_secs(2), ring(&ours, &friend("ben"), today(), Some(at))).await;
        assert!(!matches!(wrong, Ok(Ok(_))));
        let known = EndpointAddr::new(bell.id()).with_ip_addr(at);
        let connection = ours.connect(known.clone(), ALPN).await.unwrap();
        let (mut say, mut hear) = connection.open_bi().await.unwrap();
        say.write_all(&[7; net::PROOF]).await.unwrap();
        assert!(hear.read_exact(&mut [0]).await.is_err());
        // Nor is it a way to watch.
        assert!(ours.connect(known, net::ALPN).await.is_err());
        assert!(heard.lock().unwrap().is_empty());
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
