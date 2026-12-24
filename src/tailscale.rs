//! What the Tailscale on this PC knows. It answers through its own command, and nobody outside of it is asked.
use anyhow::{Context, Result};
use std::collections::HashSet;
use std::io::Read;
use std::net::{IpAddr, Ipv4Addr};
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use windows::Data::Json::{JsonObject, JsonValueType};
use windows::Win32::System::Threading::CREATE_NO_WINDOW;
use windows::core::HSTRING;

/// Even a company with thousands of PCs has less to say.
const MOST: u64 = 16 << 20;

/// None if there is no Tailscale.
fn ask(words: &[&str]) -> Option<String> {
    let program = PathBuf::from(std::env::var_os("ProgramFiles")?).join("Tailscale").join("tailscale.exe");
    let mut command = Command::new(program);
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

/// The PCs that are on.
pub fn others() -> Result<Vec<Ipv4Addr>> {
    Ok(read(&ask(&["status", "--json"]).context("Tailscale does not answer")?)?)
}

/// Without phones, servers and the like, on which there is no beam. The PC of a friend from outside has no system here.
fn read(status: &str) -> windows::core::Result<Vec<Ipv4Addr>> {
    let status = JsonObject::Parse(&HSTRING::from(status))?;
    let mut found = HashSet::new();
    let mut all = Vec::new();
    let peers = HSTRING::from("Peer");
    if !status.HasKey(&peers)? || status.GetNamedValue(&peers)?.ValueType()? != JsonValueType::Object {
        return Ok(all);
    }
    for peer in status.GetNamedObject(&peers)? {
        let peer = peer.Value()?.GetObject()?;
        let system = peer.GetNamedStringOrDefault(&HSTRING::from("OS"), &HSTRING::new())?.to_string_lossy();
        if !peer.GetNamedBooleanOrDefault(&HSTRING::from("Online"), false)? || !["", "windows"].contains(&&system[..]) {
            continue;
        }
        // Servers have tags instead of an owner, and some let others out to the internet.
        let tagged =
            peer.HasKey(&HSTRING::from("Tags"))? && peer.GetNamedArray(&HSTRING::from("Tags")).is_ok_and(|t| t.Size() != Ok(0));
        if tagged || peer.GetNamedBooleanOrDefault(&HSTRING::from("ExitNodeOption"), false)? {
            continue;
        }
        let Ok(ips) = peer.GetNamedArray(&HSTRING::from("TailscaleIPs")) else { continue };
        for ip in ips {
            if let Ok(ip) = ip.GetString()?.to_string_lossy().parse()
                && found.insert(ip)
            {
                all.push(ip);
            }
        }
    }
    Ok(all)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_pcs_that_are_on_and_could_have_beam() {
        let status = r#"{ "Version": "1", "Self": { "TailscaleIPs": ["100.64.0.1"], "Online": true, "OS": "windows" }, "Peer": {
            "a": { "OS": "windows", "Online": true, "TailscaleIPs": ["100.64.0.2", "fd7a:115c:a1e0::2"] },
            "b": { "OS": "", "Online": true, "ShareeNode": true, "TailscaleIPs": ["100.64.0.3"] },
            "c": { "OS": "windows", "Online": false, "TailscaleIPs": ["100.64.0.4"] },
            "d": { "OS": "android", "Online": true, "TailscaleIPs": ["100.64.0.5"] },
            "e": { "OS": "windows", "Online": true, "TailscaleIPs": null },
            "f": { "OS": "windows", "Online": true, "TailscaleIPs": ["nonsense", "100.64.0.2"] },
            "g": { "OS": "windows", "Online": true, "Tags": ["tag:server"], "TailscaleIPs": ["100.64.0.6"] },
            "h": { "OS": "windows", "Online": true, "ExitNodeOption": true, "TailscaleIPs": ["100.64.0.7"] } } }"#;
        let mut found = read(status).unwrap();
        found.sort();
        assert_eq!(found, [Ipv4Addr::new(100, 64, 0, 2), Ipv4Addr::new(100, 64, 0, 3)]);
        for none in [r#"{ "Peer": null }"#, "{}"] {
            assert!(read(none).unwrap().is_empty());
        }
        assert!(read("Tailscale is stopped.").is_err());
    }
}
