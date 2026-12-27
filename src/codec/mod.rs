//! Encoding and decoding, video on D3D11 textures. FFmpeg or GStreamer does the work, and both make and read the same video.
//! Sound is always Opus. Only the files in this folder know any of that.
use crate::care::Care;
use crate::gpu::Gpu;
use anyhow::Result;
use bytes::Bytes;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU8, Ordering::Relaxed};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_DECODER_PROFILE_AV1_VLD_PROFILE0, D3D11_DECODER_PROFILE_HEVC_VLD_MAIN, D3D11_VIDEO_DECODER_DESC, ID3D11Texture2D,
    ID3D11VideoDevice,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_NV12;
use windows::core::Interface;

mod ffmpeg;
mod gst;
mod sound;

pub use ffmpeg::quiet;
pub use gst::folder;
pub use sound::{SoundDecoder, SoundEncoder};

/// The names of all files that have to lie next to the program, with a `;` between them.
pub const LIBRARIES: &str = env!("BEAM_LIBRARIES");

/// What encodes and decodes the video on this PC. Friends can have another one.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, clap::ValueEnum)]
pub enum Engine {
    #[default]
    Ffmpeg,
    Gstreamer,
}

static CHOSEN: AtomicU8 = AtomicU8::new(Engine::Ffmpeg as u8);

impl Engine {
    pub const ALL: [Self; 2] = [Self::Ffmpeg, Self::Gstreamer];

    pub fn name(self) -> &'static str {
        if self == Self::Ffmpeg { "ffmpeg" } else { "gstreamer" }
    }

    pub fn named(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|engine| engine.name() == name)
    }

    /// Whatever is shared or watched from now on uses this one.
    pub fn choose(self) {
        CHOSEN.store(self as u8, Relaxed);
    }

    pub fn chosen() -> Self {
        Self::ALL[CHOSEN.load(Relaxed) as usize]
    }
}

/// Encodes pictures on the graphics card, one at a time.
pub struct Encoder {
    with: EncodesWith,
    pub coding: Coding,
    pub style: Style,
    /// How coarse the last picture came out, from 0 to 51, if the encoder tells.
    pub coarse: Option<f64>,
}

enum EncodesWith {
    Ffmpeg(ffmpeg::Encoder),
    Gstreamer(gst::Encoder),
}

/// A texture to draw the next picture into. It goes back to the encoder that it came from.
pub enum Canvas {
    Ffmpeg(ffmpeg::Frame),
    Gstreamer(gst::Frame),
}

impl Canvas {
    pub fn texture(&self) -> ID3D11Texture2D {
        match self {
            Self::Ffmpeg(frame) => frame.texture(),
            Self::Gstreamer(frame) => frame.texture(),
        }
    }
}

impl Encoder {
    pub fn new(engine: Engine, gpu: &Gpu, format: Format, coding: Coding) -> Result<Self> {
        Self::with(engine, gpu, format, coding, Style { care: Care::Motion, ..Default::default() }, &[])
    }

    /// With AV1 if `av1` and this GPU can, and HEVC otherwise.
    pub fn best(engine: Engine, gpu: &Gpu, format: Format, av1: bool, style: Style) -> Result<Self> {
        let first = if av1 { Self::with(engine, gpu, format, Coding::Av1, style, &[]).ok() } else { None };
        first.map_or_else(|| Self::with(engine, gpu, format, Coding::Hevc, style, &[]), Ok)
    }

    /// `changes` override the usual options, which have other names in each engine.
    pub fn with(
        engine: Engine,
        gpu: &Gpu,
        format: Format,
        coding: Coding,
        style: Style,
        changes: &[(&str, &str)],
    ) -> Result<Self> {
        // Two that start at the same moment would get into each other's way, see gst/nvidia.rs.
        static ONE: Mutex<()> = Mutex::new(());
        let _turn = ONE.lock();
        let with = match engine {
            Engine::Ffmpeg => EncodesWith::Ffmpeg(ffmpeg::Encoder::with(gpu, format, coding, style, changes)?),
            Engine::Gstreamer => EncodesWith::Gstreamer(gst::Encoder::with(gpu, format, coding, style, changes)?),
        };
        Ok(Self { with, coding, style, coarse: None })
    }

    /// Takes effect with the next frame. False if this encoder has to be opened anew instead.
    pub fn set_bitrate(&mut self, bitrate: u64) -> bool {
        match &mut self.with {
            EncodesWith::Ffmpeg(encoder) => encoder.set_bitrate(bitrate),
            EncodesWith::Gstreamer(encoder) => {
                encoder.set_bitrate(bitrate);
                true
            }
        }
    }

    pub fn bitrate(&self) -> u64 {
        match &self.with {
            EncodesWith::Ffmpeg(encoder) => encoder.bitrate(),
            EncodesWith::Gstreamer(encoder) => encoder.bitrate(),
        }
    }

    /// An empty NV12 texture to draw the next picture into.
    pub fn frame(&mut self) -> Result<Canvas> {
        Ok(match &mut self.with {
            EncodesWith::Ffmpeg(encoder) => Canvas::Ffmpeg(encoder.frame()?),
            EncodesWith::Gstreamer(encoder) => Canvas::Gstreamer(encoder.frame()?),
        })
    }

    /// Encodes and waits for the result.
    pub fn encode(&mut self, frame: Canvas, number: u32, key: bool, made: i64) -> Result<Packet> {
        let (packet, coarse) = match (&mut self.with, frame) {
            (EncodesWith::Ffmpeg(encoder), Canvas::Ffmpeg(frame)) => (encoder.encode(frame, number, key, made)?, encoder.coarse),
            (EncodesWith::Gstreamer(encoder), Canvas::Gstreamer(frame)) => {
                (encoder.encode(frame, number, key, made)?, encoder.coarse)
            }
            _ => anyhow::bail!("this picture belongs to another encoder"),
        };
        self.coarse = coarse;
        Ok(packet)
    }
}

/// Decodes pictures on the graphics card. Starts over whenever the video changes its size or coding.
pub enum Decoder {
    Ffmpeg(ffmpeg::Decoder),
    Gstreamer(gst::Decoder),
}

impl Decoder {
    pub fn new(engine: Engine, gpu: &Gpu) -> Self {
        match engine {
            Engine::Ffmpeg => Self::Ffmpeg(ffmpeg::Decoder::new(gpu)),
            Engine::Gstreamer => Self::Gstreamer(gst::Decoder::new(gpu)),
        }
    }

    /// Its pictures can only be copied, not drawn.
    pub fn to_copy_from(engine: Engine, gpu: &Gpu) -> Self {
        match engine {
            Engine::Ffmpeg => Self::new(engine, gpu),
            Engine::Gstreamer => Self::Gstreamer(gst::Decoder::to_copy_from(gpu)),
        }
    }

    /// Does early what takes a moment, so that the first picture does not have to wait for it.
    pub fn prepare(engine: Engine) -> Result<()> {
        if engine == Engine::Gstreamer { gst::Decoder::prepare() } else { Ok(()) }
    }

    /// Submits a packet. The returned texture fills in on the GPU's own time.
    pub fn decode(&mut self, packet: &Packet) -> Result<Option<Box<dyn Decoded>>> {
        Ok(match self {
            Self::Ffmpeg(decoder) => decoder.decode(packet)?.map(|frame| Box::new(frame) as _),
            Self::Gstreamer(decoder) => decoder.decode(packet)?.map(|frame| Box::new(frame) as _),
        })
    }
}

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
