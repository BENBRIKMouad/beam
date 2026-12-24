//! What makes a download an update: a few lines that say which file it is, signed with a key that only the maker of
//! beam has. The public half is in here. Whoever takes over the place where the files lie can hold updates back, but
//! not bring in one of their own.
//!
//! There is a spare key, which lies in a drawer. When the first one is lost or stolen, the spare takes its place, and
//! the next version is built with that and a new spare. Every beam takes it, because it knew the spare already, and from
//! then on the old key means nothing to it.
use anyhow::{Context, Result, ensure};
use iroh::{PublicKey, SecretKey, Signature};
use sha2::{Digest, Sha256};
use std::io::Read;

/// The public halves of the key and of the spare. `publish.ps1` makes them. An empty file is no key.
const KEYS: [&str; 2] = [include_str!("release-key.txt"), include_str!("release-key-spare.txt")];
/// Says what is signed, so that nothing else that this key ever signs can pass for an update.
const FIRST: &str = "beam update 1";
/// About five times what a version has now.
const LARGEST: u64 = 300 << 20;

pub type Version = [u32; 3];

/// One version, as its maker signed it.
#[derive(Clone, Debug, PartialEq)]
pub struct Release {
    pub version: Version,
    /// Of the zip, in bytes.
    pub size: u64,
    pub sha256: [u8; 32],
}

/// "1.2.3" and nothing else.
pub fn version(text: &str) -> Option<Version> {
    let number = |part: &str| part.parse().ok().filter(|n: &u32| n.to_string() == part);
    text.split('.').map(number).collect::<Option<Vec<_>>>()?.try_into().ok()
}

pub fn write([a, b, c]: Version) -> String {
    format!("{a}.{b}.{c}")
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn unhex<const N: usize>(text: &str) -> Option<[u8; N]> {
    let digits =
        text.bytes().map(|b| (b as char).to_digit(16).filter(|_| !b.is_ascii_uppercase())).collect::<Option<Vec<_>>>()?;
    let bytes: Vec<u8> = digits.chunks(2).map(|d| d.iter().fold(0, |all, d| all * 16 + *d as u8)).collect();
    (digits.len() == 2 * N).then(|| bytes.try_into().ok())?
}

impl Release {
    /// Reads what lies next to a download. Everything in it is worth nothing before the signature is.
    pub fn read(text: &str) -> Result<Self> {
        Self::signed_by(&KEYS, text)
    }

    fn signed_by(keys: &[&str], text: &str) -> Result<Self> {
        let text = text.replace("\r\n", "\n");
        let (said, signature) = text.trim_end().rsplit_once("\nsignature ").context("not signed")?;
        let signature = Signature::from_bytes(&unhex(signature).context("no signature")?);
        let fits = |key: &&str| public(key).is_some_and(|key| key.verify(said.as_bytes(), &signature).is_ok());
        ensure!(keys.iter().any(fits), "signed by someone else");
        let mut lines = said.lines();
        let mut next = |name: &str| lines.next().and_then(|l| l.strip_prefix(name)).with_context(|| format!("no{name}"));
        ensure!(next(FIRST)?.is_empty(), "meant for another beam");
        let version = version(next("version ")?).context("no version")?;
        let size = next("size ")?.parse()?;
        ensure!(size <= LARGEST, "too large");
        let sha256 = unhex(next("sha256 ")?).context("no checksum")?;
        Ok(Self { version, size, sha256 })
    }

    /// For the maker. `secret` is what `new_key` gave.
    pub fn of(version: Version, mut file: impl Read) -> Result<Self> {
        let mut sum = Sum::default();
        let mut piece = vec![0; 1 << 16];
        loop {
            match file.read(&mut piece)? {
                0 => break,
                length => sum.add(&piece[..length]),
            }
        }
        let release = Self { version, size: sum.size, sha256: sum.sha256.finalize().into() };
        ensure!(release.size <= LARGEST, "too large");
        Ok(release)
    }

    pub fn sign(&self, secret: &str) -> Result<String> {
        let secret = secret_key(secret)?;
        let Self { version, size, sha256 } = self;
        let said = format!("{FIRST}\nversion {}\nsize {size}\nsha256 {}", write(*version), hex(sha256));
        let signature = secret.sign(said.as_bytes());
        Ok(format!("{said}\nsignature {}\n", hex(&signature.to_bytes())))
    }
}

fn public(key: &str) -> Option<PublicKey> {
    PublicKey::from_bytes(&unhex(key.trim())?).ok()
}

fn secret_key(text: &str) -> Result<SecretKey> {
    Ok(SecretKey::from_bytes(&unhex(text.trim()).context("that is not a key")?))
}

/// The secret half and the public one.
pub fn new_key() -> (String, String) {
    let secret = SecretKey::generate();
    (hex(&secret.to_bytes()), hex(secret.public().as_bytes()))
}

/// The public half of a secret one, to see which key it is.
pub fn public_of(secret: &str) -> Result<String> {
    Ok(hex(secret_key(secret)?.public().as_bytes()))
}

/// Adds up a download while it comes in.
#[derive(Default)]
pub struct Sum {
    pub size: u64,
    sha256: Sha256,
}

impl Sum {
    pub fn add(&mut self, piece: &[u8]) {
        self.size += piece.len() as u64;
        self.sha256.update(piece);
    }

    pub fn is(self, release: &Release) -> bool {
        self.size == release.size && <[u8; 32]>::from(self.sha256.finalize()) == release.sha256
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_what_its_maker_signed_is_an_update() {
        let (secret, public) = new_key();
        let release = Release::of([0, 3, 1], &b"the new beam"[..]).unwrap();
        let text = release.sign(&secret).unwrap();
        assert_eq!(Release::signed_by(&[&public], &text).unwrap(), release);
        assert_eq!(Release::signed_by(&[&public], &text.replace('\n', "\r\n")).unwrap(), release);

        assert!(Release::signed_by(&[&new_key().1], &text).is_err(), "someone else's");
        assert!(Release::read(&text).is_err(), "someone else's");
        for (from, to) in [
            ("version 0.3.1", "version 9.0.0"),
            ("size 12", "size 13"),
            ("sha256 ", "sha256 0"),
            (FIRST, "beam update 2"),
            ("signature ", "signature 00"),
            ("signature ", "signed "),
        ] {
            assert!(text.contains(from));
            assert!(Release::signed_by(&[&public], &text.replacen(from, to, 1)).is_err(), "{to}");
        }
        for text in ["", "signature ", "\nsignature ", "<html>Not Found</html>"] {
            assert!(Release::signed_by(&[&public], text).is_err(), "{text}");
        }
    }

    #[test]
    fn the_spare_takes_over_and_the_old_key_is_out() {
        let [first, spare, next, stranger] = [0; 4].map(|_| new_key());
        let by = |(secret, _): &(String, String), version| Release::of(version, &b"beam"[..]).unwrap().sign(secret).unwrap();
        let takes = |keys: [&str; 2], text: &str| Release::signed_by(&keys, text).is_ok();

        let today = [&*first.1, &*spare.1];
        assert!(takes(today, &by(&first, [1, 0, 0])) && takes(today, &by(&spare, [1, 0, 1])));
        assert!(!takes(today, &by(&stranger, [1, 0, 1])) && !takes(today, &by(&next, [1, 0, 1])));

        // The version that the spare has signed knows the spare as its key, and a new spare.
        let after = [&*spare.1, &*next.1];
        assert!(takes(after, &by(&spare, [1, 0, 2])) && takes(after, &by(&next, [1, 0, 2])));
        assert!(!takes(after, &by(&first, [9, 0, 0])), "the old key signs nothing any more, however high the number");
        // Whoever left versions out can still come along.
        assert!(takes(today, &by(&spare, [1, 5, 0])));

        // While there is no spare, its empty place is not a key that anybody has.
        assert!(takes([&first.1, ""], &by(&first, [1, 0, 0])) && !takes([&first.1, ""], &by(&spare, [1, 0, 0])));
        assert!(!takes(["", "\n"], &by(&first, [1, 0, 0])));
    }

    #[test]
    fn the_same_key_cannot_be_tricked_into_another_meaning() {
        let (secret, public) = new_key();
        let key = SecretKey::from_bytes(&unhex(&secret).unwrap());
        for said in ["", "hello", "beam update 1", "beam update 1\nversion 1.2.3\nsize 400000000\nsha256 00"] {
            let text = format!("{said}\nsignature {}\n", hex(&key.sign(said.as_bytes()).to_bytes()));
            assert!(Release::signed_by(&[&public], &text).is_err(), "{said}");
        }
    }

    #[test]
    fn a_changed_or_shortened_file_does_not_pass() {
        let release = Release::of([1, 0, 0], &b"the new beam"[..]).unwrap();
        for (file, passes) in [(&b"the new beam"[..], true), (b"the new bean", false), (b"the new bea", false), (b"", false)] {
            let mut sum = Sum::default();
            file.chunks(5).for_each(|piece| sum.add(piece));
            assert_eq!(sum.is(&release), passes);
        }
    }

    #[test]
    fn a_version_is_three_numbers() {
        assert_eq!(version("0.10.2"), Some([0, 10, 2]));
        assert!(version("0.10.0") > version("0.9.9"));
        for text in ["", "1", "1.2", "1.2.3.4", "1.2.x", "1.2.-3", "01.2.3", "+1.2.3", "1.2.3-beta", "v1.2.3"] {
            assert_eq!(version(text), None, "{text}");
        }
    }

    #[test]
    fn the_keys_in_here_are_two() {
        let [key, spare] = KEYS.map(str::trim);
        assert!(public(key).is_some());
        // publish.ps1 does not go on without a spare.
        assert!(spare.is_empty() || public(spare).is_some() && spare != key);
    }

    #[test]
    fn a_saved_key_is_recognised() {
        let (secret, public) = new_key();
        assert_eq!(public_of(&format!(" {secret}\r\n")).unwrap(), public);
        for text in ["", "hello", &secret[1..], &public_of(&secret).unwrap()[..10]] {
            assert!(public_of(text).is_err());
        }
    }
}
