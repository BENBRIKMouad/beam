//! Opus, in pieces of 10 ms.
use crate::audio::{RATE, Sample};
use crate::sound::PIECE;
use anyhow::{Result, ensure};
use bytes::Bytes;
use std::ffi::{CStr, c_char, c_int};

#[repr(C)]
struct Encoding {
    _private: [u8; 0],
}

#[repr(C)]
struct Decoding {
    _private: [u8; 0],
}

// The numbers are from opus_defines.h, and stay the same for good.
const LOW_DELAY: c_int = 2051;
const SET_BITRATE: c_int = 4002;
/// More than a piece can take at the highest bitrate.
const LARGEST: usize = 4000;

#[link(name = "opus")]
unsafe extern "C" {
    fn opus_encoder_create(rate: i32, channels: c_int, application: c_int, error: *mut c_int) -> *mut Encoding;
    fn opus_encoder_ctl(encoder: *mut Encoding, request: c_int, ...) -> c_int;
    fn opus_encode_float(encoder: *mut Encoding, samples: *const f32, count: c_int, data: *mut u8, room: i32) -> i32;
    fn opus_encoder_destroy(encoder: *mut Encoding);
    fn opus_decoder_create(rate: i32, channels: c_int, error: *mut c_int) -> *mut Decoding;
    fn opus_decode_float(
        decoder: *mut Decoding,
        data: *const u8,
        size: i32,
        samples: *mut f32,
        count: c_int,
        repair: c_int,
    ) -> c_int;
    fn opus_decoder_destroy(decoder: *mut Decoding);
    fn opus_strerror(error: c_int) -> *const c_char;
}

fn check(code: c_int, what: &str) -> Result<usize> {
    ensure!(code >= 0, "{what}: {}", unsafe { CStr::from_ptr(opus_strerror(code)) }.to_string_lossy());
    Ok(code as usize)
}

pub struct SoundEncoder(*mut Encoding);
unsafe impl Send for SoundEncoder {}

impl SoundEncoder {
    pub fn new(bitrate: u32) -> Result<Self> {
        let mut error = 0;
        let encoder = Self(unsafe { opus_encoder_create(RATE as i32, 2, LOW_DELAY, &mut error) });
        check(error, "Opus encoder")?;
        check(unsafe { opus_encoder_ctl(encoder.0, SET_BITRATE, bitrate as c_int) }, "Opus bitrate")?;
        Ok(encoder)
    }

    pub fn encode(&mut self, samples: &[Sample]) -> Result<Bytes> {
        ensure!(samples.len() == PIECE, "a piece of sound has the wrong length");
        let mut data = [0; LARGEST];
        let size =
            unsafe { opus_encode_float(self.0, samples.as_ptr().cast(), PIECE as c_int, data.as_mut_ptr(), data.len() as i32) };
        Ok(Bytes::copy_from_slice(&data[..check(size, "encode sound")?]))
    }
}

impl Drop for SoundEncoder {
    fn drop(&mut self) {
        unsafe { opus_encoder_destroy(self.0) };
    }
}

pub struct SoundDecoder(*mut Decoding);
unsafe impl Send for SoundDecoder {}

impl SoundDecoder {
    pub fn new() -> Result<Self> {
        let mut error = 0;
        let decoder = Self(unsafe { opus_decoder_create(RATE as i32, 2, &mut error) });
        check(error, "Opus decoder")?;
        Ok(decoder)
    }

    pub fn decode(&mut self, data: &[u8]) -> Result<Vec<Sample>> {
        // Without data, Opus would make something up.
        ensure!(!data.is_empty(), "an empty piece of sound");
        let mut samples = vec![Sample::default(); PIECE];
        let count = unsafe {
            opus_decode_float(self.0, data.as_ptr(), data.len() as i32, samples.as_mut_ptr().cast(), PIECE as c_int, 0)
        };
        ensure!(check(count, "decode sound")? == PIECE, "a piece of sound has the wrong length");
        Ok(samples)
    }
}

impl Drop for SoundDecoder {
    fn drop(&mut self) {
        unsafe { opus_decoder_destroy(self.0) };
    }
}
