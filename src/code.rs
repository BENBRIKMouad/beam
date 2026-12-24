//! The share code, and the two secrets both sides derive from it.
use crate::event::Failure;
use anyhow::{Result, ensure};
use argon2::{Algorithm, Argon2, Params, Version};
use hkdf::Hkdf;
use hmac::{Hmac, KeyInit, Mac};
use iroh::SecretKey;
use iroh::endpoint::Connection;
use sha2::{Digest, Sha256};

/// The EFF large word list, without its four hyphenated words. 7772^5 is about 64 bits.
const WORDS: &str = include_str!("words.txt");
pub const LENGTH: usize = 5;

pub struct Secrets {
    /// The host's network identity. Whoever has the code can work out its public half and dial it.
    pub host: SecretKey,
    /// Proves knowledge of the code. The host's public identity is visible to lookup and relay
    /// servers, so reaching the host proves nothing.
    join: [u8; 32],
    /// For the identity of a viewer.
    viewer: [u8; 32],
}

pub fn generate() -> String {
    let words: Vec<&str> = WORDS.lines().collect();
    // `rand`'s default generator is cryptographically secure.
    (0..LENGTH).map(|_| words[rand::random_range(0..words.len())]).collect::<Vec<_>>().join("-")
}

/// Accepts a code as people type it: any case, with spaces or hyphens.
pub fn parse(text: &str) -> Result<String> {
    let words: Vec<String> = text.split([' ', '-']).filter(|w| !w.is_empty()).map(str::to_lowercase).collect();
    ensure!(words.len() == LENGTH, Failure::NotACode);
    for word in &words {
        ensure!(WORDS.lines().any(|w| w == word), Failure::NotAWord(word.clone()));
    }
    Ok(words.join("-"))
}

impl Secrets {
    /// Slow on purpose: each guess at a code costs 64 MiB and a noticeable fraction of a second.
    pub fn derive(code: &str) -> Self {
        let mut stretched = [0; 32];
        let params = Params::new(64 * 1024, 3, 1, Some(32)).expect("valid parameters");
        Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
            .hash_password_into(code.as_bytes(), b"beam/1 share code", &mut stretched)
            .expect("valid lengths");
        let keys = Hkdf::<Sha256>::new(None, &stretched);
        let expand = |label: &[u8]| {
            let mut key = [0; 32];
            keys.expand(label, &mut key).expect("valid length");
            key
        };
        Self {
            host: SecretKey::from_bytes(&expand(b"beam/1 host identity")),
            join: expand(b"beam/1 join proof"),
            viewer: expand(b"beam/2 viewer"),
        }
    }

    /// For two PCs that are paired. They share nothing with those of a code, or of another day.
    pub fn pair(secret: &[u8; 32], first_shares: bool, day: u64) -> Self {
        Self::of_a_pair(b"beam pair 1", secret, first_shares, day)
    }

    /// The same for telling a friend that we share. They share nothing with those above.
    pub fn bell(secret: &[u8; 32], first_rings: bool, day: u64) -> Self {
        Self::of_a_pair(b"beam bell 1", secret, first_rings, day)
    }

    fn of_a_pair(what: &[u8], secret: &[u8; 32], first_shares: bool, day: u64) -> Self {
        let keys = Hkdf::<Sha256>::new(Some(what), secret);
        let expand = |label: &[u8]| {
            let mut key = [0; 32];
            keys.expand(&[label, &[first_shares as u8], &day.to_be_bytes()].concat(), &mut key).expect("valid length");
            key
        };
        Self { host: SecretKey::from_bytes(&expand(b"host")), join: expand(b"join"), viewer: expand(b"viewer") }
    }

    /// The identity of this PC towards one host. It is the same whenever someone uses the code here, so
    /// that the host recognises them, and says nothing to anybody without the code.
    pub fn viewer(&self, pc: &[u8]) -> SecretKey {
        let mut mac = Hmac::<Sha256>::new_from_slice(&self.viewer).expect("any length works");
        mac.update(pc);
        SecretKey::from_bytes(&mac.finalize().into_bytes().into())
    }

    /// Bound to this one connection, so a proof seen elsewhere is useless here.
    fn mac(&self, connection: &Connection) -> Result<Hmac<Sha256>> {
        let mut binding = [0; 32];
        connection
            .export_keying_material(&mut binding, b"beam/1 join", b"")
            .map_err(|_| anyhow::anyhow!("no keying material"))?;
        let mut mac = Hmac::<Sha256>::new_from_slice(&self.join).expect("any length works");
        mac.update(&binding);
        Ok(mac)
    }

    pub fn proof(&self, connection: &Connection) -> Result<[u8; 32]> {
        Ok(self.mac(connection)?.finalize().into_bytes().into())
    }

    /// Compares in constant time.
    pub fn accepts(&self, connection: &Connection, proof: &[u8]) -> bool {
        self.mac(connection).is_ok_and(|mac| mac.verify_slice(proof).is_ok())
    }
}

/// What the host sends first, so that it cannot change its part of the number any more. The viewer's part
/// comes next, and the host's part last.
///
/// Whoever has the code can pose as the host and sit in between. Without this order they could try
/// connections until two of them happen to give the same six digits. This way they have one try, and the
/// host sees a question each time.
pub fn commitment(host: &[u8; 32]) -> [u8; 32] {
    Sha256::new_with_prefix(b"beam/3 number").chain_update(host).finalize().into()
}

/// Six digits that only the two ends of a connection share. When both read the same, nobody else is in between.
pub fn number(connection: &Connection, host: &[u8; 32], viewer: &[u8; 32]) -> Result<String> {
    let mut binding = [0; 32];
    connection.export_keying_material(&mut binding, b"beam/3 number", b"").map_err(|_| anyhow::anyhow!("no keying material"))?;
    let mut mac = Hmac::<Sha256>::new_from_slice(&binding).expect("any length works");
    mac.update(host);
    mac.update(viewer);
    let bytes = mac.finalize().into_bytes();
    let number = u64::from_be_bytes(bytes[..8].try_into().unwrap()) % 1_000_000;
    Ok(format!("{:03} {:03}", number / 1000, number % 1000))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_example_is_a_code() {
        let example = Failure::NotACode.to_string();
        assert!(parse(example.split(' ').next_back().unwrap()).is_ok(), "{example}");
    }

    #[test]
    fn codes_survive_sloppy_typing() {
        let code = generate();
        assert_eq!(code.split('-').count(), LENGTH);
        assert_eq!(parse(&format!(" {} ", code.to_uppercase().replace('-', "  "))).unwrap(), code);
        assert!(parse("abacus-abdomen-zoom-yam").is_err());
        assert!(parse("abacus-abdomen-zoom-yam-notaword").is_err());
    }

    #[test]
    fn each_code_gives_its_own_unrelated_secrets() {
        let (a, again, b) = (
            Secrets::derive("abacus-abdomen-zoom-yam"),
            Secrets::derive("abacus-abdomen-zoom-yam"),
            Secrets::derive("abacus-abdomen-zoom-zen"),
        );
        assert_eq!((a.host.to_bytes(), a.join), (again.host.to_bytes(), again.join));
        assert_ne!(a.host.to_bytes(), b.host.to_bytes());
        assert_ne!(a.join, b.join);
        assert_ne!(a.host.to_bytes(), a.join);
    }
}
