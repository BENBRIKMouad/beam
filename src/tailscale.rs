//! What the Tailscale on this PC knows. It answers through its own command, and nobody outside of it is asked.
use anyhow::{Context, Result};
use std::io::Read;
use std::net::{IpAddr, Ipv4Addr};
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use windows::Data::Json::JsonObject;
use windows::Win32::System::Threading::CREATE_NO_WINDOW;
use windows::core::HSTRING;

/// Even a company with thousands of PCs has less to say.
const MOST: u64 = 16 << 20;

fn folder() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("ProgramFiles")?).join("Tailscale"))
}

/// The program with its window, if Tailscale is on this PC at all.
pub fn program() -> Option<PathBuf> {
    folder().map(|f| f.join("tailscale-ipn.exe")).filter(|p| p.exists())
}

/// None if there is no Tailscale.
fn ask(words: &[&str]) -> Option<String> {
    let mut command = Command::new(folder()?.join("tailscale.exe"));
    command.args(words).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null());
    let mut running = command.creation_flags(CREATE_NO_WINDOW.0).spawn().ok()?;
    let mut said = Vec::new();
    let read = running.stdout.take()?.take(MOST).read_to_end(&mut said);
    // If it still has something to say, that was too much.
    _ = running.kill();
    _ = running.wait();
    read.ok().and_then(|_| String::from_utf8(said).ok())
}

/// Whether it can reach the PC with this address right now. This goes past the firewall of that PC, so it tells apart
/// whose fault it is. Takes up to four seconds. None if it cannot be asked.
pub fn reaches(ip: IpAddr) -> Option<bool> {
    ask(&["ping", "--c=1", "--timeout=4s", "--until-direct=false", &ip.to_string()]).map(|said| said.contains("pong from"))
}

/// Someone in this Tailscale, or to whom a PC of it is shared.
#[derive(Clone, Debug, PartialEq)]
pub struct Person {
    /// What Tailscale calls them. It stays when they rename themselves or get another PC.
    pub id: String,
    /// As they wrote it, so anything can be in it.
    pub name: String,
    /// The owner of this PC, with others.
    pub mine: bool,
    /// Their PCs, and whether each is on.
    pub pcs: Vec<(Ipv4Addr, bool)>,
    /// Where their picture lies, always with https. Nobody here goes there.
    pub picture: Option<String>,
}

/// Everybody who could have beam. Without servers, which have tags instead of an owner, and without phones.
pub fn people() -> Result<Vec<Person>> {
    Ok(read(&ask(&["status", "--json"]).context("Tailscale does not answer")?)?)
}

/// Who has the PC with this address.
pub fn owner(ip: Ipv4Addr) -> Option<String> {
    people().ok()?.into_iter().find(|p| p.pcs.iter().any(|(pc, _)| *pc == ip)).map(|p| p.id)
}

fn read(status: &str) -> windows::core::Result<Vec<Person>> {
    let status = JsonObject::Parse(&HSTRING::from(status))?;
    let inside = |of: &JsonObject, name: &str| of.GetNamedObject(&HSTRING::from(name));
    let number = |of: &JsonObject| of.GetNamedNumber(&HSTRING::from("UserID"));
    let words = |of: &JsonObject, name: &str| {
        of.GetNamedStringOrDefault(&HSTRING::from(name), &HSTRING::new()).map(|s| s.to_string_lossy())
    };
    // Without anybody else these are null.
    let (Ok(peers), Ok(users), own) = (inside(&status, "Peer"), inside(&status, "User"), inside(&status, "Self")) else {
        return Ok(Vec::new());
    };
    let own = own.and_then(|own| number(&own)).ok();
    let (mut found, mut logins) = (Vec::<Person>::new(), Vec::new());
    for peer in peers {
        let peer = peer.Value()?.GetObject()?;
        // The PC of someone from outside has no system here.
        let tagged = peer.GetNamedArray(&HSTRING::from("Tags")).is_ok_and(|t| t.Size() != Ok(0));
        if tagged || !["", "windows"].contains(&&words(&peer, "OS")?[..]) {
            continue;
        }
        let (Ok(ips), Ok(user)) = (peer.GetNamedArray(&HSTRING::from("TailscaleIPs")), number(&peer)) else { continue };
        let on = peer.GetNamedBooleanOrDefault(&HSTRING::from("Online"), false)?;
        let Some(ip) = ips.into_iter().find_map(|ip| ip.GetString().ok()?.to_string_lossy().parse().ok()) else { continue };
        let id = format!("{user}");
        if let Some(person) = found.iter_mut().find(|p| p.id == id) {
            person.pcs.push((ip, on));
            continue;
        }
        // Someone may be without either.
        let of = |what: &str| inside(&users, &id).and_then(|user| words(&user, what)).unwrap_or_default();
        let login = of("LoginName");
        let name = Some(of("DisplayName")).filter(|n| !n.trim().is_empty());
        let name = name.unwrap_or_else(|| login.split('@').next().unwrap_or_default().into());
        let picture = Some(of("ProfilePicURL").trim().to_string()).filter(|url| url.starts_with("https://"));
        logins.push(login);
        found.push(Person { id, name, mine: Some(user) == own, pcs: vec![(ip, on)], picture });
    }
    // Two of the same name have to be told apart.
    let names: Vec<_> = found.iter().map(|p| p.name.to_lowercase()).collect();
    for (person, login) in found.iter_mut().zip(&logins) {
        if names.iter().filter(|n| **n == person.name.to_lowercase()).count() > 1 {
            person.name = format!("{} ({login})", person.name);
        }
    }
    found.sort_by_key(|p| (p.mine, p.name.to_lowercase()));
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn people_and_not_phones_or_servers() {
        let status = r#"{ "Self": { "TailscaleIPs": ["100.64.0.1"], "UserID": 1, "OS": "windows" },
          "User": { "1": { "DisplayName": "Me" }, "2": { "DisplayName": "Ben", "LoginName": "ben@example.com" },
            "4132091516275892": { "DisplayName": " ", "LoginName": "anna@example.com" }, "9": { "DisplayName": "servers" },
            "5": { "DisplayName": "ben", "LoginName": "ben@example.org" } },
          "Peer": {
            "a": { "UserID": 2, "OS": "windows", "Online": true, "TailscaleIPs": ["fd7a:115c:a1e0::2", "100.64.0.2"] },
            "b": { "UserID": 4132091516275892, "OS": "", "ShareeNode": true, "Online": true, "TailscaleIPs": ["100.64.0.3"] },
            "c": { "UserID": 2, "OS": "windows", "Online": false, "TailscaleIPs": ["100.64.0.4"] },
            "d": { "UserID": 2, "OS": "android", "Online": true, "TailscaleIPs": ["100.64.0.5"] },
            "e": { "UserID": 2, "OS": "windows", "Online": true, "TailscaleIPs": null },
            "f": { "UserID": 9, "OS": "windows", "Online": true, "Tags": ["tag:server"], "TailscaleIPs": ["100.64.0.6"] },
            "h": { "UserID": 5, "OS": "windows", "Online": true, "TailscaleIPs": ["100.64.0.8"] },
            "g": { "UserID": 1, "OS": "windows", "Online": true, "TailscaleIPs": ["100.64.0.7"] } } }"#;
        let ip = |n| Ipv4Addr::new(100, 64, 0, n);
        let person = |id: &str, name: &str, mine, pcs: &[(u8, bool)]| Person {
            id: id.into(),
            name: name.into(),
            mine,
            pcs: pcs.iter().map(|(n, on)| (ip(*n), *on)).collect(),
            picture: None,
        };
        let mut found = read(status).unwrap();
        let anna = person("4132091516275892", "anna", false, &[(3, true)]);
        let ben = person("2", "Ben (ben@example.com)", false, &[(2, true), (4, false)]);
        let other = person("5", "ben (ben@example.org)", false, &[(8, true)]);
        found.iter_mut().for_each(|p| p.pcs.sort());
        assert_eq!(found, [anna, ben, other, person("1", "Me", true, &[(7, true)])]);
        for none in [r#"{ "Peer": null, "User": null }"#, "{}"] {
            assert!(read(none).unwrap().is_empty());
        }
        assert!(read("Tailscale is stopped.").is_err());
    }

    #[test]
    fn a_picture_counts_only_with_https() {
        let picture = |field: &str| {
            let status = format!(
                r#"{{ "User": {{ "2": {{ "DisplayName": "Ben" {field} }} }},
                  "Peer": {{ "a": {{ "UserID": 2, "OS": "windows", "TailscaleIPs": ["100.64.0.2"] }} }} }}"#
            );
            read(&status).unwrap().remove(0).picture
        };
        let there = Some("https://example.com/ben.webp?s=96".to_string());
        assert_eq!(picture(r#", "ProfilePicURL": "https://example.com/ben.webp?s=96""#), there);
        assert_eq!(picture(r#", "ProfilePicURL": " https://example.com/ben.webp?s=96 ""#), there);
        assert_eq!(picture(""), None);
        for none in ["", "  ", "http://example.com/ben.png", "file:///C:/ben.png", "javascript:alert(1)", "ben.png"] {
            assert_eq!(picture(&format!(r#", "ProfilePicURL": "{none}""#)), None, "{none:?}");
        }
        assert_eq!(picture(r#", "ProfilePicURL": null"#), None);
    }
}
