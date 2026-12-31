//! Downloads, for updates and for the pictures of people.
use crate::Broke;
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use windows_sys::Win32::Networking::WinHttp::*;
use windows_sys::core::w;

/// Downloads something with what Windows has for that, which follows its settings for proxies and certificates. It goes
/// where the server sends it, but never from https to http.
/// `patience` has the milliseconds for finding the server, and those for each of its answers.
pub fn fetch(
    from: &str,
    most: u64,
    patience: [i32; 2],
    stop: &AtomicBool,
    take: &mut dyn FnMut(&[u8]) -> Result<(), Broke>,
) -> Result<(), Broke> {
    let [find, answer] = patience;
    struct Handle(*mut core::ffi::c_void);
    impl Drop for Handle {
        fn drop(&mut self) {
            unsafe { WinHttpCloseHandle(self.0) };
        }
    }
    let there = |handle: *mut core::ffi::c_void| (!handle.is_null()).then_some(Handle(handle)).ok_or(Broke::Offline);
    let fine = |answer: i32| (answer != 0).then_some(()).ok_or(Broke::Offline);
    let wide = |text: &str| text.encode_utf16().chain([0]).collect::<Vec<u16>>();
    let (secure, rest) = from.strip_prefix("https://").map_or((false, from.trim_start_matches("http://")), |rest| (true, rest));
    let (host, path) = rest.split_once('/').ok_or(Broke::Other)?;
    let (host, port) = host.split_once(':').map_or((host, if secure { 443 } else { 80 }), |(h, p)| (h, p.parse().unwrap_or(0)));
    let mut total = 0;
    unsafe {
        // The name says nothing about who asks, or from which version.
        let session = there(WinHttpOpen(w!("beam"), WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, null(), null(), 0))?;
        WinHttpSetTimeouts(session.0, find, find, answer, answer);
        let server = there(WinHttpConnect(session.0, wide(host).as_ptr(), port, 0))?;
        let flags = if secure { WINHTTP_FLAG_SECURE } else { 0 };
        let path = wide(&format!("/{path}"));
        let request = there(WinHttpOpenRequest(server.0, w!("GET"), path.as_ptr(), null(), null(), null(), flags))?;
        fine(WinHttpSendRequest(request.0, null(), 0, null(), 0, 0, 0))?;
        fine(WinHttpReceiveResponse(request.0, null_mut()))?;
        let (mut status, mut size) = (0u32, 4);
        let what = WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER;
        fine(WinHttpQueryHeaders(request.0, what, null(), (&raw mut status).cast(), &mut size, null_mut()))?;
        if status != 200 {
            return Err(Broke::Offline);
        }
        let mut piece = vec![0u8; 1 << 16];
        loop {
            let mut length = 0;
            fine(WinHttpReadData(request.0, piece.as_mut_ptr().cast(), piece.len() as u32, &mut length))?;
            if stop.load(Relaxed) {
                return Err(Broke::Stopped);
            }
            if length == 0 {
                return Ok(());
            }
            total += length as u64;
            if total > most {
                return Err(Broke::Wrong);
            }
            take(&piece[..length as usize])?;
        }
    }
}
