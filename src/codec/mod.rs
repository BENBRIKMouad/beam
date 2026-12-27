//! Encoding and decoding, video on D3D11 textures. The work is done by GStreamer and Opus, and only the files in this
//! folder know that.
use crate::care::Care;
use crate::gpu::Gpu;
use bytes::Bytes;
use windows::Win32::Graphics::Direct3D11::{
    D3D11_DECODER_PROFILE_AV1_VLD_PROFILE0, D3D11_DECODER_PROFILE_HEVC_VLD_MAIN, D3D11_VIDEO_DECODER_DESC, ID3D11Texture2D,
    ID3D11VideoDevice,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_NV12;
use windows::core::Interface;

mod decoder;
mod encoder;
mod gst;
mod makers;
mod sound;
mod texture;

pub use decoder::Decoder;
pub use encoder::Encoder;
pub use gst::{LIBRARIES, folder};
pub use sound::{SoundDecoder, SoundEncoder};

/// How the video is compressed.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Coding {
    Hevc,
    Av1,
}

impl std::fmt::Display for Coding {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str(if *self == Coding::Hevc { "HEVC" } else { "AV1" })
    }
}

/// One encoded frame.
#[derive(Clone, Debug, PartialEq)]
pub struct Packet {
    pub number: u32,
    /// The frame this one builds on, which must be decoded first unless this is a `key` frame.
    pub after: u32,
    pub key: bool,
    pub coding: Coding,
    /// The host made a pause, so the picture is black.
    pub paused: bool,
    /// Nobody is at the PC that shares, which may fall asleep at any moment.
    pub away: bool,
    /// The colours have the full size too. What does not fit into a usual picture is in a second one below it, so
    /// `size` is twice as high.
    pub full: bool,
    pub size: (u32, u32),
    /// When the picture was picked up for encoding, by the host's clock in microseconds.
    pub made: i64,
    /// When all of it had arrived, by the viewer's clock in microseconds.
    pub arrived: i64,
    pub data: Bytes,
}

impl Packet {
    /// The size of the picture that people see.
    pub fn shown(&self) -> (u32, u32) {
        (self.size.0, if self.full { self.size.1 / 2 } else { self.size.1 })
    }
}

/// How to encode.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Style {
    pub care: Care,
    /// The link has no room for all pictures.
    pub frugal: bool,
    /// Share the bits out for so many pictures a second. All of them if None.
    pub each: Option<u32>,
    /// See `Packet::full`.
    pub full: bool,
}

/// The highest picture that every graphics card can decode, whatever its maker.
pub const HIGHEST: u32 = 4320;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Format {
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub bitrate: u64,
}

impl Format {
    /// About 0.06 bits per pixel, which suits fast HEVC presets on screen content. Small windows
    /// need more, because theirs is mostly text.
    pub fn default_bitrate(width: u32, height: u32, fps: u32) -> u64 {
        (width as u64 * height as u64 * fps as u64 * 6 / 100).max(8_000_000)
    }

    /// How many seconds of its bitrate one picture may take. Usually those of a frame and a half, so that a keyframe does
    /// not flood the link. The scarcer the bits, the more: a picture that comes a bit later is better than one of a few
    /// coarse blocks. `care` says how much later.
    pub fn most_at_once(&self, care: Care) -> f64 {
        let policy = care.policy();
        let usual = Self::default_bitrate(self.width, self.height, self.fps);
        let scarce = 1.0 - (self.bitrate as f64 / usual as f64).min(1.0);
        (1.5 / self.fps as f64).max(scarce * policy.scarce).max(policy.always)
    }

    /// The same in bits.
    fn room(&self, care: Care) -> f64 {
        self.bitrate as f64 * self.most_at_once(care)
    }
}

/// A decoded picture, wherever it was decoded.
pub trait Decoded: Send {
    fn texture(&self) -> ID3D11Texture2D;
    fn slice(&self) -> u32;
    fn number(&self) -> u32;
    fn size(&self) -> (u32, u32);
    /// Whether the colours have the full size too. See `Packet::full`.
    fn full(&self) -> bool {
        false
    }
    /// The same for all pictures that share textures.
    fn pool(&self) -> usize;
}

/// Whether the GPU itself can decode this.
pub fn can_decode(gpu: &Gpu, coding: Coding, (width, height): (u32, u32)) -> bool {
    let kind = match coding {
        Coding::Hevc => D3D11_DECODER_PROFILE_HEVC_VLD_MAIN,
        Coding::Av1 => D3D11_DECODER_PROFILE_AV1_VLD_PROFILE0,
    };
    let what = D3D11_VIDEO_DECODER_DESC { Guid: kind, SampleWidth: width, SampleHeight: height, OutputFormat: DXGI_FORMAT_NV12 };
    let Ok(video) = gpu.device.cast::<ID3D11VideoDevice>() else { return false };
    unsafe { video.GetVideoDecoderConfigCount(&what).is_ok_and(|n| n > 0) }
}
