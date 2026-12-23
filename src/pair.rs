//! Pairing: two PCs agree on a secret once, with a code and a look at a number. Afterwards no code is needed.
use crate::code::{self, Secrets};
use crate::friends::{Book, Friend, check_name};
use crate::net::{self, Net};
use crate::pace::Flow;
use crate::{private, watch};
use anyhow::{Context, Result, bail, ensure};
use iroh::endpoint::{Connection, RecvStream, SendStream};
use iroh::{Endpoint, EndpointAddr, SecretKey};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::oneshot;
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
    let mut arriving = JoinSet::new();
    let (connection, mut talk) = loop {
        tokio::select! {
            incoming = endpoint.accept(), if arriving.len() < 16 => {
                let incoming = incoming.context("the network is gone")?;
                if !private::allows(net, &incoming.remote_addr().into()) {
                    incoming.ignore();
                    continue;
                }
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
pub async fn join(net: &Net, connection: Connection, secrets: &Secrets) -> Result<Partner> {
    let result = async {
        tokio::spawn(private::guard(net.clone(), connection.clone()));
        let (mut say, mut hear) = connection.open_bi().await?;
        say.write_all(&secrets.proof(&connection)?).await?;
        let number = watch::introduce(&connection, connection.open_bi().await?, || ()).await?;
        hear.read_exact(&mut [0]).await?;
        Ok(Partner { connection: connection.clone(), talk: (say, hear), number, first: false })
    };
    let result = timeout(3 * PATIENCE, result).await.context("the other PC stopped answering")?;
    result.map_err(|e: anyhow::Error| net::Bye::from(&connection).map_or(e, Into::into))
}

impl Partner {
    /// Both users have to agree. Only then either side gets the secret.
    pub async fn agree(mut self, name: impl Future<Output = Result<Option<String>>>) -> Result<Friend> {
        let left = "The other side stopped, so you are not paired.";
        let name = tokio::select! {
            name = timeout(THINKING, name) => name.context("That took too long, so you are not paired.")??,
            _ = self.connection.closed() => bail!(left),
        };
        let Some(name) = name else {
            self.connection.close(0u32.into(), b"");
            bail!("You are not paired. If the numbers differ, someone else may have the code, so try again with a new one.");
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
        timeout(THINKING, both).await.context(left)?.context(left)?;
        Ok(Friend { name, secret, first: self.first })
    }
}

/// Reads a line that the user types. The thread stays behind if nobody waits any more.
async fn line() -> Result<String> {
    let (tell, typed) = oneshot::channel();
    std::thread::spawn(move || {
        let mut line = String::new();
        let read = std::io::stdin().read_line(&mut line);
        _ = tell.send(read.map(|n| (n > 0).then(|| line.trim().to_string())));
    });
    typed.await??.context("nothing was typed")
}

/// Forgets what was typed before, because it cannot be an answer to what comes now.
fn fresh() {
    use windows::Win32::System::Console::{FlushConsoleInputBuffer, GetStdHandle, STD_INPUT_HANDLE};
    unsafe { _ = GetStdHandle(STD_INPUT_HANDLE).and_then(|h| FlushConsoleInputBuffer(h)) };
}

/// Shows the number, and asks what to call the friend. None if the numbers differ.
async fn question(number: &str, book: &Book) -> Result<Option<String>> {
    println!("Your number is {number}. Ask your friend for the one on their screen.");
    loop {
        println!("Is it the same? Type y or n, then Enter.");
        fresh();
        match line().await?.to_lowercase().as_str() {
            "y" | "yes" => break,
            "n" | "no" => return Ok(None),
            _ => {}
        }
    }
    loop {
        println!("What do you want to call this friend? One word, like anna.");
        let name = line().await?;
        if let Err(e) = check_name(&name) {
            println!("Please try again: {e}.");
        } else if !book.is_free(&name)? {
            println!("You already have a friend with that name.");
        } else {
            return Ok(Some(name));
        }
    }
}

/// The whole conversation, for the first side without `host` and for the other with it.
pub async fn run(net: &Net, secrets: Secrets, endpoint: Endpoint, host: Option<EndpointAddr>, book: &Book) -> Result<()> {
    let result = async {
        let partner = match host {
            None => {
                let waiting = timeout(Duration::from_secs(600), wait(net, &endpoint, secrets.into()));
                waiting.await.context("Nobody came within ten minutes.")??
            }
            Some(host) => {
                tokio::spawn(net::refuse(endpoint.clone()));
                let begun = std::time::Instant::now();
                let mut tries = 0;
                loop {
                    let result = match endpoint.connect(host.clone(), ALPN).await {
                        Ok(connection) => {
                            tries += 1;
                            join(net, connection, &secrets).await
                        }
                        Err(e) => Err(e.into()),
                    };
                    match result {
                        Ok(partner) => break partner,
                        Err(e) if e.is::<net::Bye>() => return Err(e),
                        // Someone in between could use each try to look for a number that fits.
                        Err(_) if tries >= watch::TRIES => bail!(watch::SUSPICIOUS),
                        Err(_) if begun.elapsed() > Duration::from_secs(20) => {
                            bail!("Could not reach the other PC. Check the code, and that beam --pair still waits there.")
                        }
                        Err(_) => tokio::time::sleep(Duration::from_secs(1)).await,
                    }
                }
            }
        };
        let number = partner.number.clone();
        let friend = partner
            .agree(async {
                let name = question(&number, book).await?;
                if name.is_some() {
                    println!("Waiting until your friend has answered too.");
                }
                Ok(name)
            })
            .await?;
        let name = friend.name.clone();
        book.add(friend)?;
        println!("You are paired with {name}. No codes are needed any more:");
        println!("  beam --paired          shares with all friends you are paired with");
        println!("  {:<21}  watches when {name} does that", format!("beam --watch {name}"));
        Ok(())
    };
    let result = result.await;
    endpoint.close().await;
    result
}

/// An identity that is used only once, for the side that types the code.
pub async fn visitor(net: &Net) -> Result<Endpoint> {
    net::endpoint(net, SecretKey::generate()).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::friends::today;
    use std::net::Ipv4Addr;

    const CODE: &str = "abacus-abdomen-zoom-yam-zen";

    async fn meet() -> (Partner, Partner, [Endpoint; 2]) {
        let net = Net::Loopback((Ipv4Addr::LOCALHOST, 0).into());
        let secrets = Arc::new(Secrets::derive(CODE));
        let (first, second) = (open(&net, &secrets).await.unwrap(), visitor(&net).await.unwrap());
        let host = EndpointAddr::new(first.id()).with_ip_addr(first.bound_sockets()[0]);
        // A stranger who does not have the code changes nothing.
        let stranger = second.connect(host.clone(), ALPN).await;
        let waiting = tokio::spawn({
            let (net, first, secrets) = (net.clone(), first.clone(), secrets.clone());
            async move { wait(&net, &first, secrets).await.unwrap() }
        });
        let wrong = second.connect(host.clone(), ALPN).await.unwrap();
        assert!(join(&net, wrong, &Secrets::derive("abacus-abdomen-zoom-yam-yam")).await.is_err());
        drop(stranger);
        let two = join(&net, second.connect(host, ALPN).await.unwrap(), &secrets).await.unwrap();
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
