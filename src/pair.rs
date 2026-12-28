//! Pairing: two PCs agree on a secret once, with a code and a look at a number. Afterwards no code is needed.
use crate::code::{self, Secrets};
use crate::event::{Failure, Tell, Unpaired};
use crate::friends::{Book, Friend, check_name};
use crate::net::{self, Net};
use crate::pace::Flow;
use crate::strangers::Strangers;
use crate::{engine, private, watch};
use anyhow::{Context, Result, bail, ensure};
use iroh::endpoint::{Connection, RecvStream, SendStream};
use iroh::{Endpoint, EndpointAddr, SecretKey};
use std::sync::Arc;
use std::time::Duration;
use tokio::task::JoinSet;
use tokio::time::timeout;

/// Its own protocol, so that a code for pairing does not work for watching, and the other way round.
const ALPN: &[u8] = b"beam-pair/1";
/// What each side says once its user agrees.
const AGREED: u8 = b'Y';
/// For a stranger to prove they know the code.
const PATIENCE: Duration = Duration::from_secs(5);
/// For people to compare numbers and think of a name.
const THINKING: Duration = Duration::from_secs(300);

/// The side that shows the code.
pub async fn open(net: &Net, secrets: &Secrets) -> Result<Endpoint> {
    let endpoint = net::endpoint(net, secrets.host.clone()).await?;
    endpoint.set_alpns(vec![ALPN.to_vec()]);
    Ok(endpoint)
}

pub struct Partner {
    connection: Connection,
    talk: (SendStream, RecvStream),
    pub number: String,
    first: bool,
}

/// Waits for the friend. Only the first one with the code gets a try, so nobody can go on guessing the number.
pub async fn wait(net: &Net, endpoint: &Endpoint, secrets: Arc<Secrets>) -> Result<Partner> {
    let (mut arriving, strangers) = (JoinSet::new(), Strangers::default());
    let (connection, mut talk) = loop {
        tokio::select! {
            incoming = endpoint.accept() => {
                let incoming = incoming.context("the network is gone")?;
                if !private::allows(net, &incoming.remote_addr().into()) {
                    incoming.ignore();
                    continue;
                }
                let Some((incoming, place)) = strangers.admit(incoming) else { continue };
                let config = endpoint.create_server_config_builder(vec![ALPN.to_vec()]);
                let config = Arc::new(config.set_transport_config(net::transport(Flow::new(1_000_000), true)).build());
                let secrets = secrets.clone();
                arriving.spawn(timeout(PATIENCE, async move {
                    let connection = incoming.accept_with(config)?.await?;
                    let (say, mut hear) = connection.accept_bi().await?;
                    let mut proof = [0; net::PROOF];
                    hear.read_exact(&mut proof).await?;
                    if !secrets.accepts(&connection, &proof) {
                        net::Bye::WrongCode.say(&connection);
                        bail!("wrong code");
                    }
                    place.passed();
                    Ok((connection, (say, hear)))
                }));
            }
            Some(arrived) = arriving.join_next() => {
                if let Ok(Ok(Ok(friend))) = arrived {
                    break friend;
                }
            }
        }
    };
    tokio::spawn(net::refuse(endpoint.clone()));
    tokio::spawn(private::guard(net.clone(), connection.clone()));
    // See `code::commitment`. The friend's half is `watch::introduce`.
    let (mine, mut theirs): ([u8; 32], _) = (rand::random(), [0; 33]);
    let exchange = async {
        let (mut say, mut hear) = connection.accept_bi().await?;
        say.write_all(&code::commitment(&mine)).await?;
        hear.read_exact(&mut theirs).await?;
        say.write_all(&mine).await?;
        // Tells them that they may ask their user now, and keeps the stream open until it is read.
        talk.0.write_all(&[net::ENTER]).await?;
        say.finish()?;
        anyhow::Ok(())
    };
    timeout(PATIENCE, exchange).await.context("your friend stopped answering")??;
    let number = code::number(&connection, &mine, theirs[1..].try_into().unwrap())?;
    Ok(Partner { connection, talk, number, first: true })
}

/// The side that types the code.
pub async fn join(net: &Net, connection: Connection, secrets: &Secrets, tell: &Tell) -> Result<Partner> {
    let result = async {
        tokio::spawn(private::guard(net.clone(), connection.clone()));
        let (mut say, mut hear) = connection.open_bi().await?;
        say.write_all(&secrets.proof(&connection)?).await?;
        let number = watch::introduce(&connection, connection.open_bi().await?, &[], || (), tell).await?;
        hear.read_exact(&mut [0]).await?;
        Ok(Partner { connection: connection.clone(), talk: (say, hear), number, first: false })
    };
    let result = timeout(3 * PATIENCE, result).await.context("the other PC stopped answering")?;
    result.map_err(|e: anyhow::Error| net::Bye::from(&connection).map_or(e, Into::into))
}

impl Partner {
    /// Both users have to agree. Only then either side gets the secret.
    pub async fn agree(mut self, name: impl Future<Output = Result<Option<String>>>) -> Result<Friend> {
        let left = || Failure::NotPaired(Unpaired::TheyStopped);
        let name = tokio::select! {
            name = timeout(THINKING, name) => name.context(Failure::NotPaired(Unpaired::TooLong))??,
            _ = self.connection.closed() => bail!(left()),
        };
        let Some(name) = name else {
            self.connection.close(0u32.into(), b"");
            bail!(Failure::NotPaired(Unpaired::Refused));
        };
        let mut secret = [0; 32];
        self.connection
            .export_keying_material(&mut secret, b"beam pair secret", b"")
            .map_err(|_| anyhow::anyhow!("no keying material"))?;
        let (say, hear) = &mut self.talk;
        let both = async {
            say.write_all(&[AGREED]).await?;
            let mut word = [0];
            hear.read_exact(&mut word).await?;
            ensure!(word == [AGREED], "they said something else");
            // So that ours has arrived before anybody hangs up.
            say.finish()?;
            _ = timeout(PATIENCE, say.stopped()).await;
            anyhow::Ok(())
        };
        timeout(THINKING, both).await.context(left())?.context(left())?;
        Ok(Friend { name, secret, first: self.first, ask: true })
    }
}

/// The whole conversation, for the first side without `host` and for the other with it. `ask` shows the user the
/// number and returns what to call the friend, or None if the numbers differ. Returns the friend's name.
pub async fn run<A: Future<Output = Result<Option<String>>>>(
    net: &Net,
    secrets: Secrets,
    endpoint: Endpoint,
    host: Option<EndpointAddr>,
    book: &Book,
    tell: &Tell,
    ask: impl FnOnce(String) -> A,
) -> Result<String> {
    let result = async {
        let partner = match host {
            None => {
                let waiting = timeout(Duration::from_secs(600), wait(net, &endpoint, secrets.into()));
                waiting.await.context(Failure::NobodyCame)??
            }
            Some(host) => {
                tokio::spawn(net::refuse(endpoint.clone()));
                let begun = std::time::Instant::now();
                let mut tries = 0;
                loop {
                    let result = match endpoint.connect(host.clone(), ALPN).await {
                        Ok(connection) => {
                            tries += 1;
                            join(net, connection, &secrets, tell).await
                        }
                        Err(e) => Err(e.into()),
                    };
                    match result {
                        Ok(partner) => break partner,
                        Err(e) if e.is::<net::Bye>() => return Err(e),
                        // Someone in between could use each try to look for a number that fits.
                        Err(_) if tries >= watch::TRIES => bail!(Failure::Suspicious),
                        Err(_) if begun.elapsed() > Duration::from_secs(20) => {
                            bail!(Failure::NoPartner)
                        }
                        Err(_) => tokio::time::sleep(Duration::from_secs(1)).await,
                    }
                }
            }
        };
        let number = partner.number.clone();
        let origin = net::Route::origin(&partner.connection);
        let friend = partner
            .agree(async {
                let name = ask(number).await?;
                // Before the other side hears a yes, because saving it later must not fail.
                if let Some(name) = &name {
                    check_name(name)?;
                    ensure!(book.is_free(name)?, Failure::NameTaken(name.clone()));
                }
                Ok(name)
            })
            .await?;
        let name = friend.name.clone();
        book.add(friend.clone())?;
        if let Some(ip) = origin {
            // The program may end right after this.
            _ = timeout(Duration::from_secs(2), engine::remember(book.clone(), friend, ip)).await;
        }
        Ok(name)
    };
    let result = result.await;
    endpoint.close().await;
    result
}

/// An identity that is used only once, for the side that types the code.
pub async fn visitor(net: &Net) -> Result<Endpoint> {
    net::visitor(net, SecretKey::generate()).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::event::silent;
    use crate::friends::today;
    use std::net::Ipv4Addr;

    const CODE: &str = "abacus-abdomen-zoom-yam-zen";

    async fn meet() -> (Partner, Partner, [Endpoint; 2]) {
        let net = Net::Loopback((Ipv4Addr::LOCALHOST, 0).into());
        let secrets = Arc::new(Secrets::derive(CODE));
        let (first, second) = (open(&net, &secrets).await.unwrap(), visitor(&net).await.unwrap());
        let host = EndpointAddr::new(first.id()).with_ip_addr(first.bound_sockets()[0]);
        let waiting = tokio::spawn({
            let (net, first, secrets) = (net.clone(), first.clone(), secrets.clone());
            async move { wait(&net, &first, secrets).await.unwrap() }
        });
        // Neither a stranger who says nothing nor one with the wrong code changes anything.
        let stranger = second.connect(host.clone(), ALPN).await.unwrap();
        let wrong = second.connect(host.clone(), ALPN).await.unwrap();
        assert!(join(&net, wrong, &Secrets::derive("abacus-abdomen-zoom-yam-yam"), &silent()).await.is_err());
        drop(stranger);
        let two = join(&net, second.connect(host, ALPN).await.unwrap(), &secrets, &silent()).await.unwrap();
        (waiting.await.unwrap(), two, [first, second])
    }

    async fn name(name: Option<&str>) -> Result<Option<String>> {
        Ok(name.map(Into::into))
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn both_get_the_same_secret_once_both_agree() {
        let (one, two, _endpoints) = meet().await;
        assert_eq!(one.number, two.number);
        let (one, two) = tokio::join!(one.agree(name(Some("ben"))), two.agree(name(Some("anna"))));
        let (one, two) = (one.unwrap(), two.unwrap());
        assert_eq!((one.name.as_str(), two.name.as_str()), ("ben", "anna"));
        assert_eq!(one.secret, two.secret);
        assert_eq!(one.secrets(true, today()).host.public(), two.secrets(false, today()).host.public());
        assert_ne!(one.secrets(true, today()).host.public(), two.secrets(true, today()).host.public());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_no_on_either_side_pairs_nobody() {
        for (a, b) in [(Some("ben"), None), (None, Some("anna"))] {
            let (one, two, _endpoints) = meet().await;
            let (one, two) = tokio::join!(one.agree(name(a)), two.agree(name(b)));
            assert!(one.is_err() && two.is_err());
        }
    }
}
