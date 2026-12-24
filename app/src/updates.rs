//! Whether there is a newer beam. Only asked if somebody switched that on, and nothing is downloaded or run.
use crate::Version;
use std::ptr::{null, null_mut};
use windows_sys::Win32::Networking::WinHttp::*;
use windows_sys::core::w;

pub const HERE: &str = env!("CARGO_PKG_VERSION");
/// More than any honest answer has.
const MOST: usize = 256 << 10;

/// What there is, and its number if it is newer than this one.
pub fn look() -> (Version, String) {
    match ask(w!("/repos/BENBRIKMouad/beam/releases/latest")).and_then(|answer| version_in(&String::from_utf8_lossy(&answer))) {
        Some(there) if is_newer(&there, HERE) => (Version::Newer, there),
        Some(_) => (Version::Newest, String::new()),
        None => (Version::Unknown, String::new()),
    }
}

/// Out of what GitHub says about the newest release.
fn version_in(text: &str) -> Option<String> {
    let after = text.split_once("\"tag_name\"")?.1.trim_start().strip_prefix(':')?.trim_start().strip_prefix('"')?;
    let name = after.split_once('"')?.0.trim_start_matches('v');
    numbers(name).map(|_| name.to_string())
}

fn numbers(version: &str) -> Option<[u32; 3]> {
    let parts: Vec<u32> = version.split('.').map(|p| p.parse().ok()).collect::<Option<_>>()?;
    parts.try_into().ok()
}

fn is_newer(there: &str, here: &str) -> bool {
    numbers(there).zip(numbers(here)).is_some_and(|(there, here)| there > here)
}

/// With what Windows has for that, which follows its settings for proxies and certificates.
fn ask(path: windows_sys::core::PCWSTR) -> Option<Vec<u8>> {
    struct Handle(*mut core::ffi::c_void);
    impl Drop for Handle {
        fn drop(&mut self) {
            unsafe { WinHttpCloseHandle(self.0) };
        }
    }
    let there = |handle: *mut core::ffi::c_void| (!handle.is_null()).then_some(Handle(handle));
    unsafe {
        // The name says nothing about who asks, or from which version.
        let session = there(WinHttpOpen(w!("beam"), WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, null(), null(), 0))?;
        WinHttpSetTimeouts(session.0, 10_000, 10_000, 10_000, 10_000);
        let server = there(WinHttpConnect(session.0, w!("api.github.com"), INTERNET_DEFAULT_HTTPS_PORT, 0))?;
        let request = there(WinHttpOpenRequest(server.0, w!("GET"), path, null(), null(), null(), WINHTTP_FLAG_SECURE))?;
        if WinHttpSendRequest(request.0, null(), 0, null(), 0, 0, 0) == 0 || WinHttpReceiveResponse(request.0, null_mut()) == 0 {
            return None;
        }
        let mut answer = Vec::new();
        let mut piece = [0u8; 8192];
        loop {
            let mut length = 0;
            if WinHttpReadData(request.0, piece.as_mut_ptr().cast(), piece.len() as u32, &mut length) == 0 {
                return None;
            }
            if length == 0 {
                return Some(answer);
            }
            answer.extend(&piece[..length as usize]);
            if answer.len() > MOST {
                return None;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_higher_number_is_newer() {
        for (there, here, newer) in [
            ("0.2.0", "0.1.9", true),
            ("0.10.0", "0.9.9", true),
            ("1.0.0", "1.0.0", false),
            ("0.1.9", "0.2.0", false),
            ("1.0", "0.1.0", false),
            ("1.0.0-beta", "0.1.0", false),
        ] {
            assert_eq!(is_newer(there, here), newer, "{there} after {here}");
        }
    }

    #[test]
    #[ignore = "asks GitHub"]
    fn github_answers() {
        let answer = ask(w!("/repos/slint-ui/slint/releases/latest")).unwrap();
        assert!(version_in(&String::from_utf8_lossy(&answer)).is_some());
    }

    #[test]
    fn the_version_is_all_that_is_read() {
        assert_eq!(version_in(r#"{"url":"x","tag_name": "v0.3.1","name":"<b>"}"#).as_deref(), Some("0.3.1"));
        for text in ["", "{}", r#"{"message":"Not Found"}"#, r#"{"tag_name":"click here"}"#, r#"{"tag_name":"#] {
            assert_eq!(version_in(text), None, "{text}");
        }
    }
}
