//! Lets GStreamer and FFmpeg use NVIDIA's encoder in one process.
use std::ffi::c_void;
use windows::Win32::System::LibraryLoader::{GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW};
use windows::core::{s, w};

/// The version of NVIDIA's interface that GStreamer takes, 12.1, as the driver writes it in a list of functions.
const API: u32 = 12 | 1 << 24;
const LIST: u32 = API | 2 << 16 | 7 << 28;

/// The driver takes calls only from whoever asked it for a list of functions last. FFmpeg asks each time, with a newer
/// version, but GStreamer only once. So after FFmpeg it could start no encoder any more. This asks in its place.
pub fn my_turn() {
    unsafe {
        let Ok(driver) = LoadLibraryExW(w!("nvEncodeAPI64.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32) else { return };
        let newest = GetProcAddress(driver, s!("NvEncodeAPIGetMaxSupportedVersion"));
        let ask = GetProcAddress(driver, s!("NvEncodeAPICreateInstance"));
        let (Some(newest), Some(ask)) = (newest, ask) else { return };
        let newest: extern "system" fn(*mut u32) -> i32 = std::mem::transmute(newest);
        let ask: extern "system" fn(*mut c_void) -> i32 = std::mem::transmute(ask);
        // An older driver does not know that version. FFmpeg does not work with it either, so nothing is in the way.
        let mut version = 0;
        if newest(&mut version) != 0 || version < (12 << 4 | 1) {
            return;
        }
        // Larger than the list, of which only the version at its start matters here.
        let mut list = [0u64; 512];
        list[0] = LIST as u64;
        ask(list.as_mut_ptr().cast());
    }
}
