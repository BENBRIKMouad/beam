//! What the firewall of Windows does with friends who come to a private share, and the one rule that lets them in.
//! Reading takes no special rights. Writing does, so Windows asks the user first.
use crate::private::{self, Near};
use anyhow::{Context, Result, ensure};
use std::ffi::OsString;
use std::net::{IpAddr, Ipv4Addr};
use std::os::windows::ffi::OsStringExt;
use std::path::PathBuf;
use windows::Win32::Foundation::{CloseHandle, ERROR_CANCELLED, VARIANT_TRUE, WAIT_OBJECT_0};
use windows::Win32::NetworkManagement::WindowsFirewall::*;
use windows::Win32::Networking::NetworkListManager::*;
use windows::Win32::System::Com::{CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, IDispatch};
use windows::Win32::System::Ole::IEnumVARIANT;
use windows::Win32::System::SystemInformation::GetSystemDirectoryW;
use windows::Win32::System::Threading::WaitForSingleObject;
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::Shell::{SEE_MASK_NOASYNC, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW, ShellExecuteExW};
use windows::Win32::UI::WindowsAndMessaging::SW_HIDE;
use windows::core::{BSTR, HSTRING, Interface, PCWSTR, w};

const UDP: i32 = 17;
const ANY: i32 = 256;
/// Only friends in Tailscale and in the same local network.
const FRIENDS: &str = "100.64.0.0/10,localsubnet";
const NAME: &str = "beam friends";

/// A rule for what comes in, as far as it matters for beam.
struct Rule {
    allows: bool,
    profiles: i32,
    /// For this program, and not for all.
    ours: bool,
    local: String,
    remote: String,
}

/// What happens to friends who come to one of this PC's addresses.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Door {
    /// As far as this can tell. Other firewalls do not say.
    Open,
    /// `let_friends_in` opens it.
    Shut,
    /// The same, but in a network that Windows takes for a public one, like in a cafe. Nothing is opened for those.
    Public,
}

/// How the firewall treats this program at these addresses.
pub fn doors(addresses: &[IpAddr]) -> Result<Vec<Door>> {
    begin();
    let policy = policy()?;
    let rules = rules(&policy)?;
    let networks = private::networks();
    let door = |ip: &IpAddr| {
        let Some(near) = networks.iter().find(|n| IpAddr::V4(n.address.addr()) == *ip) else { return Ok(Door::Open) };
        let profile = profile(near)?;
        unsafe {
            if policy.get_FirewallEnabled(profile)? != VARIANT_TRUE {
                return Ok(Door::Open);
            }
            let otherwise = policy.get_DefaultInboundAction(profile)? == NET_FW_ACTION_ALLOW;
            let count = rules.iter().filter(|r| r.profiles & profile.0 != 0).map(|r| (r.allows, &r.local[..], &r.remote[..]));
            let blocks_all = policy.get_BlockAllInboundTraffic(profile)? == VARIANT_TRUE;
            Ok(match lets_in(near, count, otherwise) && !blocks_all {
                true => Door::Open,
                false if profile == NET_FW_PROFILE2_PUBLIC => Door::Public,
                false => Door::Shut,
            })
        }
    };
    addresses.iter().map(door).collect()
}

/// A rule that blocks wins over all that allow.
fn lets_in<'a>(near: &Near, rules: impl Iterator<Item = (bool, &'a str, &'a str)>, otherwise: bool) -> bool {
    let own = near.address.addr();
    let mut allowed = otherwise;
    for (allows, local, remote) in rules {
        if covers(local, own, own, near) && covers(remote, near.address.network(), near.address.broadcast(), near) {
            if !allows {
                return false;
            }
            allowed = true;
        }
    }
    allowed
}

/// Whether a list of addresses, as Windows writes it, has everyone from the first to the last.
fn covers(list: &str, first: Ipv4Addr, last: Ipv4Addr, near: &Near) -> bool {
    let one = |part: &str| {
        let (from, to) = match (part.split_once('/'), part.split_once('-')) {
            (Some((ip, size)), _) => {
                let ip: Ipv4Addr = ip.parse().ok()?;
                let mask = size
                    .parse::<Ipv4Addr>()
                    .map(u32::from)
                    .or_else(|_| size.parse::<u32>().map(|bits| u32::MAX.checked_shl(32 - bits.min(32)).unwrap_or(0)));
                let mask = mask.ok()?;
                (u32::from(ip) & mask, u32::from(ip) | !mask)
            }
            (None, Some((from, to))) => (from.parse::<Ipv4Addr>().ok()?.into(), to.parse::<Ipv4Addr>().ok()?.into()),
            (None, None) => part.parse::<Ipv4Addr>().ok().map(|ip| (ip.into(), ip.into()))?,
        };
        Some(from <= u32::from(first) && u32::from(last) <= to)
    };
    list.is_empty()
        || list
            .split(',')
            .map(str::trim)
            .any(|part| part == "*" || (part.eq_ignore_ascii_case("LocalSubnet") && !near.tailscale) || one(part) == Some(true))
}

/// Asks Windows, and so the user, for a rule that lets friends in. Waits for the answer. False if they said no. Whether
/// it helped only shows in `doors`.
///
/// beam itself never gets the rights for it: anything could be put next to it, into a folder that needs no rights, and
/// would get them too. netsh is a part of Windows, and all that it is told is here.
pub fn let_friends_in() -> Result<bool> {
    begin();
    let there = rules(&policy()?)?.iter().any(|r| r.ours);
    let words = command(&this_program()?, there).context("the folder of beam has a name that Windows cannot take here")?;
    let mut folder = [0; 260];
    let length = unsafe { GetSystemDirectoryW(Some(&mut folder)) } as usize;
    ensure!((1..folder.len()).contains(&length), "Windows does not say where it is");
    let (netsh, words) =
        (HSTRING::from(PathBuf::from(OsString::from_wide(&folder[..length])).join("netsh.exe").as_path()), HSTRING::from(words));
    let mut run = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC,
        lpVerb: w!("runas"),
        lpFile: PCWSTR(netsh.as_ptr()),
        lpParameters: PCWSTR(words.as_ptr()),
        nShow: SW_HIDE.0,
        ..Default::default()
    };
    unsafe {
        if let Err(error) = ShellExecuteExW(&mut run) {
            return if error.code() == ERROR_CANCELLED.to_hresult() { Ok(false) } else { Err(error.into()) };
        }
        let done = WaitForSingleObject(run.hProcess, 30_000);
        _ = CloseHandle(run.hProcess);
        ensure!(done == WAIT_OBJECT_0, "Windows did not finish");
    }
    Ok(true)
}

/// Rules for this program that are there already are turned into this one, because one that blocks would win. Windows
/// makes those when somebody clicks Cancel, or allows only public networks. Tailscale counts as private.
fn command(program: &str, there: bool) -> Option<String> {
    // Windows forbids quotes in names, but netsh would fill in what is between two percent signs.
    let bad = program.starts_with(r"\\") || program.contains(['"', '%']) || program.chars().any(char::is_control);
    let rule = format!("dir=in program=\"{program}\"");
    let what = format!("action=allow protocol=udp remoteip={FRIENDS} profile=private edge=no enable=yes");
    (!bad).then(|| match there {
        true => format!("advfirewall firewall set rule name=all {rule} new name=\"{NAME}\" {what}"),
        false => format!("advfirewall firewall add rule name=\"{NAME}\" {rule} {what}"),
    })
}

fn text(text: BSTR) -> String {
    String::from_utf16_lossy(&text)
}

impl Rule {
    /// None if it has nothing to do with beam, or only for some ports, programs or adapters.
    fn read(rule: INetFwRule, program: &str) -> Result<Option<Self>> {
        unsafe {
            let any = |list: BSTR| ["", "*"].contains(&&text(list)[..]);
            if rule.Direction()? != NET_FW_RULE_DIR_IN
                || rule.Enabled()? != VARIANT_TRUE
                || ![UDP, ANY].contains(&rule.Protocol()?)
            {
                return Ok(None);
            }
            let whose = text(rule.ApplicationName()?).to_lowercase();
            let ours = whose == program.to_lowercase();
            let is_plain = (ours || whose.is_empty())
                && rule.ServiceName()?.is_empty()
                && any(rule.LocalPorts().unwrap_or_default())
                && any(rule.RemotePorts().unwrap_or_default())
                && rule.InterfaceTypes()? == "All"
                && rule.Interfaces()?.is_empty()
                && !for_an_app(&rule.cast()?)?;
            Ok(is_plain.then_some(Self {
                allows: rule.Action()? == NET_FW_ACTION_ALLOW,
                profiles: rule.Profiles()?,
                ours,
                local: text(rule.LocalAddresses()?),
                remote: text(rule.RemoteAddresses()?),
            }))
        }
    }
}

/// The apps from the store have rules that look as if they were for all programs. Only their owner or package tells.
fn for_an_app(rule: &INetFwRule3) -> Result<bool> {
    unsafe { Ok(!rule.LocalUserOwner()?.is_empty() || !rule.LocalAppPackageId()?.is_empty()) }
}

fn begin() {
    // It fails if the thread has begun in another way, which is fine too.
    unsafe { _ = CoInitializeEx(None, COINIT_MULTITHREADED) };
}

fn policy() -> Result<INetFwPolicy2> {
    unsafe { CoCreateInstance(&NetFwPolicy2, None, CLSCTX_ALL) }.context("the firewall does not answer")
}

fn this_program() -> Result<String> {
    Ok(std::env::current_exe()?.display().to_string())
}

fn rules(policy: &INetFwPolicy2) -> Result<Vec<Rule>> {
    let program = this_program()?;
    let mut found = Vec::new();
    unsafe {
        let all: IEnumVARIANT = policy.Rules()?._NewEnum()?.cast()?;
        loop {
            let (mut next, mut got) = ([VARIANT::default()], 0);
            if all.Next(&mut next, &mut got).is_err() || got == 0 {
                return Ok(found);
            }
            let rule: INetFwRule = IDispatch::try_from(&next[0])?.cast()?;
            found.extend(Rule::read(rule, &program)?);
        }
    }
}

/// What Windows takes a network for. One that it does not know counts as public.
fn profile(near: &Near) -> Result<NET_FW_PROFILE_TYPE2> {
    let own = near.address.addr();
    let adapter = netdev::get_interfaces().into_iter().find(|i| i.ipv4.iter().any(|a| a.addr() == own)).map(|i| i.name);
    unsafe {
        let manager: INetworkListManager = CoCreateInstance(&NetworkListManager, None, CLSCTX_ALL)?;
        let all = manager.GetNetworkConnections()?;
        loop {
            let (mut next, mut got) = ([None], 0);
            _ = all.Next(&mut next, Some(&mut got));
            let [Some(connection)] = next else { return Ok(NET_FW_PROFILE2_PUBLIC) };
            if adapter.as_ref().is_some_and(|a| {
                a.trim_matches(['{', '}']).eq_ignore_ascii_case(&format!("{:?}", connection.GetAdapterId().unwrap_or_default()))
            }) {
                return Ok(match connection.GetNetwork()?.GetCategory()? {
                    NLM_NETWORK_CATEGORY_DOMAIN_AUTHENTICATED => NET_FW_PROFILE2_DOMAIN,
                    NLM_NETWORK_CATEGORY_PRIVATE => NET_FW_PROFILE2_PRIVATE,
                    _ => NET_FW_PROFILE2_PUBLIC,
                });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FROM_TAILSCALE: &str = "100.64.0.0/255.192.0.0";

    fn near(address: &str, tailscale: bool) -> Near {
        Near { address: address.parse().unwrap(), name: "test".into(), tailscale }
    }

    #[test]
    fn a_rule_that_blocks_wins() {
        let tailscale = near("100.70.1.2/10", true);
        let judge = |rules: &[(bool, &str, &str)]| lets_in(&tailscale, rules.iter().copied(), false);
        assert!(!judge(&[]));
        // What Tailscale brings along, alone and with what Windows makes when somebody allows only the other kind.
        let theirs = (true, "100.70.1.2/255.255.255.255", "*");
        assert!(judge(&[theirs]));
        assert!(!judge(&[theirs, (false, "*", "*")]));
        assert!(!judge(&[(false, "*", "*"), theirs]));
        assert!(judge(&[(true, "*", "100.64.0.0/255.192.0.0,LocalSubnet")]));
        assert!(!judge(&[(true, "100.70.1.3", "*")]));
        assert!(lets_in(&tailscale, [].into_iter(), true));
    }

    #[test]
    fn lists_of_addresses_are_read_as_windows_means_them() {
        let (tailscale, home) = (near("100.70.1.2/10", true), near("192.168.1.5/24", false));
        let all = |list: &str, near: &Near| covers(list, near.address.network(), near.address.broadcast(), near);
        for (list, for_tailscale, at_home) in [
            ("*", true, true),
            ("", true, true),
            ("LocalSubnet", false, true),
            (FROM_TAILSCALE, true, false),
            ("100.64.0.0/10", true, false),
            ("100.64.0.0-100.127.255.255", true, false),
            ("100.64.0.0/11", false, false),
            ("0.0.0.0/0", true, true),
            ("192.168.1.0/24, 100.64.0.0/10", true, true),
            ("192.168.1.7", false, false),
            ("LocalSubnet6,DNS,fd7a::/48,100.70.1.2/99", false, false),
        ] {
            assert_eq!((all(list, &tailscale), all(list, &home)), (for_tailscale, at_home), "{list}");
        }
    }

    #[test]
    fn it_can_be_read_without_special_rights() {
        let own: Vec<_> = private::networks().iter().map(|n| IpAddr::V4(n.address.addr())).collect();
        assert_eq!(doors(&own).unwrap().len(), own.len());
        // Nothing is known about an address that this PC does not have.
        assert_eq!(doors(&["192.0.2.1".parse().unwrap()]).unwrap(), [Door::Open]);
    }

    #[test]
    fn windows_is_told_one_thing_only() {
        let new = command(r"C:\Users\Ann & Ben\beam\beam-app.exe", false).unwrap();
        assert!(new.starts_with(
            r#"advfirewall firewall add rule name="beam friends" dir=in program="C:\Users\Ann & Ben\beam\beam-app.exe" "#
        ));
        assert!(new.ends_with("action=allow protocol=udp remoteip=100.64.0.0/10,localsubnet profile=private edge=no enable=yes"));
        assert!(command("C:\\beam.exe", true).unwrap().contains(r#"set rule name=all dir=in program="C:\beam.exe" new name="#));
        for bad in [r"\\server\share\beam.exe", r"C:\%TEMP%\beam.exe", "C:\\a\" dir=out\\beam.exe", "C:\\a\nb.exe"] {
            assert_eq!(command(bad, false), None, "{bad}");
        }
    }
}
