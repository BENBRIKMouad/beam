//! Encoding and decoding through FFmpeg, video on D3D11 textures. All FFmpeg calls live here.
use crate::audio::{RATE, Sample};
use crate::care::Care;
use crate::event::Failure;
use crate::gpu::Gpu;
use crate::sound::PIECE;
use anyhow::{Context, Result, anyhow, bail, ensure};
use bytes::Bytes;
use ffmpeg_sys_next::*;
use std::ffi::{CStr, CString, c_int};
use std::ptr::null_mut;
use std::time::{Duration, Instant};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BIND_RENDER_TARGET, D3D11_BIND_SHADER_RESOURCE, D3D11_DECODER_PROFILE_AV1_VLD_PROFILE0,
    D3D11_DECODER_PROFILE_HEVC_VLD_MAIN, D3D11_VIDEO_DECODER_DESC, ID3D11Texture2D, ID3D11VideoDevice,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_NV12;
use windows::core::Interface;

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
}

fn check(code: c_int, what: &str) -> Result<c_int> {
    if code >= 0 {
        return Ok(code);
    }
    let mut text = [0i8; 128];
    unsafe { av_strerror(code, text.as_mut_ptr(), text.len()) };
    Err(anyhow!("{what}: {}", unsafe { CStr::from_ptr(text.as_ptr()) }.to_string_lossy()))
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

impl Decoded for Frame {
    fn texture(&self) -> ID3D11Texture2D {
        self.texture()
    }
    fn slice(&self) -> u32 {
        self.slice()
    }
    fn number(&self) -> u32 {
        self.number()
    }
    fn size(&self) -> (u32, u32) {
        self.size()
    }
    fn pool(&self) -> usize {
        self.texture().as_raw() as usize
    }
}

/// An FFmpeg frame holding a D3D11 texture that returns to its pool on drop.
pub struct Frame(*mut AVFrame);
unsafe impl Send for Frame {}

impl Frame {
    fn empty() -> Result<Self> {
        let frame = unsafe { av_frame_alloc() };
        ensure!(!frame.is_null(), "out of memory");
        Ok(Self(frame))
    }
    pub fn texture(&self) -> ID3D11Texture2D {
        unsafe { ID3D11Texture2D::from_raw_borrowed(&((*self.0).data[0] as *mut _)).unwrap().clone() }
    }
    pub fn slice(&self) -> u32 {
        unsafe { (*self.0).data[1] as usize as u32 }
    }
    pub fn number(&self) -> u32 {
        unsafe { (*self.0).pts as u32 }
    }
    pub fn size(&self) -> (u32, u32) {
        unsafe { ((*self.0).width as u32, (*self.0).height as u32) }
    }
}

impl Drop for Frame {
    fn drop(&mut self) {
        unsafe { av_frame_free(&mut self.0) }
    }
}

/// A codec context with its packet, freed together.
struct Codec {
    ctx: *mut AVCodecContext,
    packet: *mut AVPacket,
}
unsafe impl Send for Codec {}

impl Codec {
    fn new(codec: *const AVCodec) -> Result<Self> {
        let made = unsafe { Self { ctx: avcodec_alloc_context3(codec), packet: av_packet_alloc() } };
        ensure!(!made.ctx.is_null() && !made.packet.is_null(), "out of memory");
        Ok(made)
    }
}

impl Drop for Codec {
    fn drop(&mut self) {
        unsafe {
            av_packet_free(&mut self.packet);
            avcodec_free_context(&mut self.ctx);
        }
    }
}

/// Our device, as FFmpeg knows it.
fn hw_device(gpu: &Gpu) -> Result<Shared> {
    unsafe {
        let device = Shared(av_hwdevice_ctx_alloc(AVHWDeviceType::AV_HWDEVICE_TYPE_D3D11VA));
        ensure!(!device.0.is_null(), "out of memory");
        let hw = (*((*device.0).data as *mut AVHWDeviceContext)).hwctx as *mut AVD3D11VADeviceContext;
        (*hw).device = gpu.device.clone().into_raw() as *mut _;
        check(av_hwdevice_ctx_init(device.0), "share GPU with FFmpeg")?;
        Ok(device)
    }
}

/// A counted reference to one of FFmpeg's objects.
struct Shared(*mut AVBufferRef);
unsafe impl Send for Shared {}

impl Shared {
    fn another(&self) -> *mut AVBufferRef {
        unsafe { av_buffer_ref(self.0) }
    }
}

impl Drop for Shared {
    fn drop(&mut self) {
        unsafe { av_buffer_unref(&mut self.0) }
    }
}

/// What differs between the encoders of the three GPU makers.
struct Make {
    hevc: &'static CStr,
    av1: &'static CStr,
    /// Longest distance between keyframes that this encoder takes. They come only when asked for.
    gop: c_int,
    options: &'static [(&'static str, &'static str)],
    /// More options for when quality counts more than speed.
    fine: &'static [(&'static str, &'static str)],
    /// And for when nothing else counts.
    sharp: &'static [(&'static str, &'static str)],
    /// More options for when bits are scarce.
    frugal: &'static [(&'static str, &'static str)],
    /// The bitrate can change without starting over.
    live_rate: bool,
    /// Textures have to be passed through Intel's own kind of frame.
    intel: bool,
}

impl Make {
    /// The options that depend on what counts.
    fn options_for(&self, style: Style) -> Vec<(&'static str, &'static str)> {
        let mut options = if style.frugal { self.frugal.to_vec() } else { Vec::new() };
        if style.care != Care::Motion {
            options.extend(self.fine);
        }
        if style.care == Care::Sharp {
            options.extend(self.sharp);
        }
        options
    }
}

const NVIDIA: Make = Make {
    hevc: c"hevc_nvenc",
    av1: c"av1_nvenc",
    gop: -1,
    // P1 is the fastest preset. Two encoder engines, where present, halve the time per frame.
    options: &[
        ("preset", "p1"),
        ("tune", "ull"),
        ("rc", "cbr"),
        ("delay", "0"),
        ("zerolatency", "1"),
        ("forced-idr", "1"),
        ("split_encode_mode", "2"),
    ],
    // With up to 120 pictures a second, slower presets made nothing better that could be measured.
    fine: &[],
    // For text they do, up to P4. P6 is too slow for full colours. With `cbr` it would take no notice of `finest`.
    sharp: &[("preset", "p4"), ("tune", "hq"), ("rc", "vbr"), ("multipass", "fullres")],
    // Otherwise a keyframe takes several times the room that it should, and everything after it is late.
    // With a large picture this takes too long, and its bitrate has room for that keyframe.
    frugal: &[("multipass", "fullres")],
    live_rate: true,
    intel: false,
};

/// Measured on one laptop only, with graphics built into the processor. See BENCHMARKS.md.
const AMD: Make = Make {
    hevc: c"hevc_amf",
    av1: c"av1_amf",
    gop: 0, // none by itself
    options: &[
        ("usage", "ultralowlatency"),
        ("quality", "speed"),
        ("rc", "cbr"),
        ("async_depth", "1"),
        ("forced_idr", "1"),
        ("filler_data", "0"),
    ],
    // The better preset takes half a millisecond more. Without `vbaq`, text and faces come out clearer. The last one makes
    // it say how coarse each picture came out.
    fine: &[("quality", "quality"), ("vbaq", "0"), ("enforce_hrd", "1"), ("qp_stats", "1")],
    sharp: &[],
    frugal: &[],
    live_rate: false,
    intel: false,
};

/// Never run yet, for want of an Intel GPU.
const INTEL: Make = Make {
    hevc: c"hevc_qsv",
    av1: c"av1_qsv",
    gop: u16::MAX as c_int,
    options: &[("preset", "veryfast"), ("async_depth", "1"), ("low_delay_brc", "1"), ("forced_idr", "1")],
    fine: &[],
    sharp: &[],
    frugal: &[],
    // It can, but FFmpeg's buffer for the result would stay too small for a higher rate.
    live_rate: false,
    intel: true,
};

pub struct Encoder {
    codec: Codec,
    pub coding: Coding,
    /// Where the textures to draw into come from.
    pool: Shared,
    make: &'static Make,
    fps: u64,
    pub style: Style,
    /// The frame before, which the next one builds on.
    last: u32,
    /// How coarse the last picture came out, from 0 to 51, if the encoder tells.
    pub coarse: Option<f64>,
}

impl Encoder {
    pub fn new(gpu: &Gpu, format: Format, coding: Coding) -> Result<Self> {
        Self::with(gpu, format, coding, Style { care: Care::Motion, ..Default::default() }, &[])
    }

    /// With AV1 if `av1` and this GPU can, and HEVC otherwise.
    pub fn best(gpu: &Gpu, format: Format, av1: bool, style: Style) -> Result<Self> {
        let first = if av1 { Self::with(gpu, format, Coding::Av1, style, &[]).ok() } else { None };
        first.map_or_else(|| Self::with(gpu, format, Coding::Hevc, style, &[]), Ok)
    }

    /// `changes` override the usual options.
    pub fn with(gpu: &Gpu, format: Format, coding: Coding, style: Style, changes: &[(&str, &str)]) -> Result<Self> {
        let (maker, name) = gpu.maker()?;
        let make = match maker {
            0x10de => &NVIDIA,
            0x1002 => &AMD,
            0x8086 => &INTEL,
            _ => bail!(Failure::CannotEncode { gpu: name }),
        };
        let mut options = make.options_for(style);
        options.extend(changes);
        Self::open(gpu, format, coding, make, style, &options).with_context(|| {
            format!("{name} cannot encode {coding} video at {}x{}, or needs a newer driver", format.width, format.height)
        })
    }

    fn open(
        gpu: &Gpu,
        format: Format,
        coding: Coding,
        make: &'static Make,
        style: Style,
        changes: &[(&str, &str)],
    ) -> Result<Self> {
        ensure!(format.width.is_multiple_of(2) && format.height.is_multiple_of(2), "video size must be even");
        // What is encoded. The limits for the bits go by what is seen.
        let policy = style.care.policy();
        let fps = style.each.map_or(format.fps, |each| each.min(format.fps));
        let coded = Format { height: if style.full { format.height * 2 } else { format.height }, fps, ..format };
        unsafe {
            let name = if coding == Coding::Hevc { make.hevc } else { make.av1 };
            let found = avcodec_find_encoder_by_name(name.as_ptr());
            ensure!(!found.is_null(), "this FFmpeg build has no {}", name.to_string_lossy());
            let codec = Codec::new(found)?;
            let c = &mut *codec.ctx;
            c.width = format.width as c_int;
            c.height = coded.height as c_int;
            c.time_base = AVRational { num: 1, den: fps as c_int };
            c.framerate = AVRational { num: fps as c_int, den: 1 };
            c.pix_fmt = if make.intel { AVPixelFormat::AV_PIX_FMT_QSV } else { AVPixelFormat::AV_PIX_FMT_D3D11 };
            c.color_range = AVColorRange::AVCOL_RANGE_MPEG;
            c.colorspace = AVColorSpace::AVCOL_SPC_BT709;
            c.color_primaries = AVColorPrimaries::AVCOL_PRI_BT709;
            c.color_trc = AVColorTransferCharacteristic::AVCOL_TRC_BT709;
            c.gop_size = make.gop;
            c.max_b_frames = 0;
            set_rate(c, format, style.care);
            if let Some(finest) = policy.finest.filter(|_| std::ptr::eq(make, &NVIDIA)) {
                // AV1 counts to 255. FFmpeg takes no notice of one limit without the other.
                (c.qmin, c.qmax) = if coding == Coding::Av1 { (finest as c_int * 5, 255) } else { (finest as c_int, 51) };
            }
            let pool = frame_pool(gpu, coded, make.intel)?;
            c.hw_frames_ctx = if make.intel { for_intel(&pool)? } else { pool.another() };
            // Keyframes have to start with the headers, for viewers who join later. And AMD's first
            // AV1 encoders only do sizes that are multiples of 64x16 without a border.
            let amd = std::ptr::eq(make, &AMD);
            if amd {
                // Otherwise FFmpeg only looks for a result once it has the next picture.
                c.flags |= AV_CODEC_FLAG_LOW_DELAY as c_int;
            }
            let more: &[_] = match (amd, coding) {
                (true, Coding::Hevc) => &[("header_insertion_mode", "idr"), ("latency", "1")],
                (true, Coding::Av1) => &[("header_insertion_mode", "gop"), ("align", "64x16")],
                _ => &[],
            };
            for &(key, value) in make.options.iter().chain(more).chain(changes) {
                let (k, v) = (CString::new(key)?, CString::new(value)?);
                check(av_opt_set(c.priv_data, k.as_ptr(), v.as_ptr(), 0), key)?;
            }
            check(avcodec_open2(codec.ctx, found, null_mut()), "could not start")?;
            Ok(Self { codec, coding, pool, make, fps: format.fps as u64, style, last: 0, coarse: None })
        }
    }

    /// Takes effect with the next frame, which NVENC then always makes a keyframe. False if this
    /// encoder has to be opened anew instead.
    pub fn set_bitrate(&mut self, bitrate: u64) -> bool {
        if self.make.live_rate {
            let c = unsafe { &mut *self.codec.ctx };
            let height = c.height as u32 / if self.style.full { 2 } else { 1 };
            set_rate(c, Format { width: c.width as u32, height, fps: self.fps as u32, bitrate }, self.style.care);
        }
        self.make.live_rate
    }

    pub fn bitrate(&self) -> u64 {
        unsafe { (*self.codec.ctx).bit_rate as u64 }
    }

    /// An empty NV12 texture to draw the next picture into.
    pub fn frame(&mut self) -> Result<Frame> {
        let frame = Frame::empty()?;
        check(unsafe { av_hwframe_get_buffer(self.pool.0, frame.0, 0) }, "encoder texture")?;
        Ok(frame)
    }

    /// Encodes and waits for the result.
    pub fn encode(&mut self, mut frame: Frame, number: u32, key: bool, made: i64) -> Result<Packet> {
        let (ctx, packet) = (self.codec.ctx, self.codec.packet);
        unsafe {
            if self.make.intel {
                let same = Frame::empty()?;
                (*same.0).format = AVPixelFormat::AV_PIX_FMT_QSV as c_int;
                (*same.0).hw_frames_ctx = av_buffer_ref((*ctx).hw_frames_ctx);
                check(av_hwframe_map(same.0, frame.0, AV_HWFRAME_MAP_READ as c_int), "hand the picture to Intel's encoder")?;
                ((*same.0).width, (*same.0).height) = ((*ctx).width, (*ctx).height);
                frame = same;
            }
            (*frame.0).pts = number as i64;
            (*frame.0).pict_type = if key { AVPictureType::AV_PICTURE_TYPE_I } else { AVPictureType::AV_PICTURE_TYPE_NONE };
            check(avcodec_send_frame(ctx, frame.0), "encode")?;
            let begun = Instant::now();
            // NVIDIA's waits by itself. The others may answer that it is not ready yet.
            loop {
                match avcodec_receive_packet(ctx, packet) {
                    e if e == AVERROR(EAGAIN) && begun.elapsed() < Duration::from_millis(500) => {
                        std::thread::sleep(Duration::from_micros(200));
                    }
                    e => {
                        check(e, "encode")?;
                        break;
                    }
                }
            }
            let p = &*packet;
            let out = Packet {
                number: p.pts as u32,
                after: self.last,
                key: p.flags & AV_PKT_FLAG_KEY as c_int != 0,
                coding: self.coding,
                paused: false,
                away: false,
                full: self.style.full,
                size: ((*ctx).width as u32, (*ctx).height as u32),
                made,
                arrived: 0,
                data: Bytes::copy_from_slice(std::slice::from_raw_parts(p.data, p.size as usize)),
            };
            let side = av_packet_get_side_data(packet, AVPacketSideDataType::AV_PKT_DATA_QUALITY_STATS, null_mut());
            self.coarse = (!side.is_null()).then(|| {
                let quality = i32::from_le_bytes(*(side as *const [u8; 4])) as f64 / FF_QP2LAMBDA as f64;
                // AV1 counts to 255.
                if self.coding == Coding::Av1 { quality / 5.0 } else { quality }
            });
            av_packet_unref(packet);
            ensure!(out.number == number, "the encoder is holding frames back");
            self.last = number;
            Ok(out)
        }
    }
}

/// Constant bitrate, with little room for more at once.
fn set_rate(ctx: &mut AVCodecContext, format: Format, care: Care) {
    ctx.bit_rate = format.bitrate as i64;
    ctx.rc_max_rate = format.bitrate as i64;
    ctx.rc_buffer_size = (format.bitrate as f64 * format.most_at_once(care)) as c_int;
}

fn frame_pool(gpu: &Gpu, format: Format, intel: bool) -> Result<Shared> {
    unsafe {
        let pool = Shared(av_hwframe_ctx_alloc(hw_device(gpu)?.0));
        ensure!(!pool.0.is_null(), "out of memory");
        let frames = &mut *((*pool.0).data as *mut AVHWFramesContext);
        frames.format = AVPixelFormat::AV_PIX_FMT_D3D11;
        frames.sw_format = AVPixelFormat::AV_PIX_FMT_NV12;
        // FFmpeg tells Intel's encoder that textures are this much larger than the picture.
        let round = |length: u32| if intel { length.next_multiple_of(16) } else { length } as c_int;
        (frames.width, frames.height) = (round(format.width), round(format.height));
        // Without a fixed size, a render-target pool has separate textures rather than one array.
        (*(frames.hwctx as *mut AVD3D11VAFramesContext)).BindFlags = D3D11_BIND_RENDER_TARGET.0 as u32;
        check(av_hwframe_ctx_init(pool.0), "encoder textures")?;
        Ok(pool)
    }
}

/// The same textures, as Intel's encoder wants them. The caller owns the result.
fn for_intel(pool: &Shared) -> Result<*mut AVBufferRef> {
    unsafe {
        let device = (*((*pool.0).data as *mut AVHWFramesContext)).device_ref;
        let mut intel = Shared(null_mut());
        let kind = AVHWDeviceType::AV_HWDEVICE_TYPE_QSV;
        check(av_hwdevice_ctx_create_derived(&mut intel.0, kind, device, 0), "Intel's encoder")?;
        let mut frames = null_mut();
        let (format, how) = (AVPixelFormat::AV_PIX_FMT_QSV, AV_HWFRAME_MAP_READ as c_int);
        check(av_hwframe_ctx_create_derived(&mut frames, format, intel.0, pool.0, how), "textures for Intel's encoder")?;
        Ok(frames)
    }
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

/// Starts over whenever the video changes its size or coding, because FFmpeg's AV1 decoder cannot
/// change size by itself.
pub struct Decoder {
    gpu: Gpu,
    open: Option<(Codec, Coding, (u32, u32))>,
}

impl Decoder {
    pub fn new(gpu: &Gpu) -> Self {
        Self { gpu: gpu.clone(), open: None }
    }

    fn start(gpu: &Gpu, coding: Coding) -> Result<Codec> {
        unsafe {
            // By name, because FFmpeg would rather decode AV1 on the CPU.
            let found = avcodec_find_decoder_by_name(if coding == Coding::Hevc { c"hevc" } else { c"av1" }.as_ptr());
            ensure!(!found.is_null(), "this FFmpeg build has no {coding} decoder");
            let codec = Codec::new(found)?;
            let c = &mut *codec.ctx;
            c.hw_device_ctx = hw_device(gpu)?.another();
            c.get_format = Some(pick_d3d11);
            c.thread_count = 1; // frame threads would add a frame of delay each
            c.flags |= AV_CODEC_FLAG_LOW_DELAY as c_int;
            check(avcodec_open2(codec.ctx, found, null_mut()), "decoder")?;
            Ok(codec)
        }
    }

    /// Submits a packet. The returned texture fills in on the GPU's own time.
    pub fn decode(&mut self, packet: &Packet) -> Result<Option<Frame>> {
        let fits = |open: &(_, Coding, (u32, u32))| (open.1, open.2) == (packet.coding, packet.size);
        if !self.open.as_ref().is_some_and(fits) {
            ensure!(packet.key, "a new size has to start with a keyframe");
            self.open = Some((Self::start(&self.gpu, packet.coding)?, packet.coding, packet.size));
        }
        let Some((Codec { ctx, packet: p }, ..)) = self.open else { bail!("no decoder") };
        unsafe {
            fill(p, &packet.data)?;
            (*p).pts = packet.number as i64;
            let sent = avcodec_send_packet(ctx, p);
            av_packet_unref(p);
            check(sent, "decode")?;
            let frame = Frame::empty()?;
            match avcodec_receive_frame(ctx, frame.0) {
                e if e == AVERROR(EAGAIN) => Ok(None),
                e => {
                    check(e, "decode")?;
                    if (*frame.0).format != AVPixelFormat::AV_PIX_FMT_D3D11 as c_int {
                        bail!("this GPU cannot decode this {} stream", packet.coding);
                    }
                    Ok(Some(frame))
                }
            }
        }
    }
}

/// Chooses GPU decoding, into textures that shaders can also read.
unsafe extern "C" fn pick_d3d11(ctx: *mut AVCodecContext, mut offered: *const AVPixelFormat) -> AVPixelFormat {
    unsafe {
        while *offered != AVPixelFormat::AV_PIX_FMT_NONE && *offered != AVPixelFormat::AV_PIX_FMT_D3D11 {
            offered = offered.add(1);
        }
        let mut pool = null_mut();
        if *offered != AVPixelFormat::AV_PIX_FMT_D3D11
            || avcodec_get_hw_frames_parameters(ctx, (*ctx).hw_device_ctx, AVPixelFormat::AV_PIX_FMT_D3D11, &mut pool) < 0
        {
            return AVPixelFormat::AV_PIX_FMT_NONE;
        }
        let frames = &mut *((*pool).data as *mut AVHWFramesContext);
        frames.initial_pool_size += 4; // frames waiting for or on the screen
        (*(frames.hwctx as *mut AVD3D11VAFramesContext)).BindFlags |= D3D11_BIND_SHADER_RESOURCE.0 as u32;
        if av_hwframe_ctx_init(pool) < 0 {
            av_buffer_unref(&mut pool);
            return AVPixelFormat::AV_PIX_FMT_NONE;
        }
        av_buffer_unref(&mut (*ctx).hw_frames_ctx);
        (*ctx).hw_frames_ctx = pool;
        AVPixelFormat::AV_PIX_FMT_D3D11
    }
}

/// Opus, in pieces of 10 ms.
pub struct SoundEncoder {
    codec: Codec,
}

impl SoundEncoder {
    pub fn new(bitrate: u32) -> Result<Self> {
        unsafe {
            let found = avcodec_find_encoder_by_name(c"libopus".as_ptr());
            ensure!(!found.is_null(), "this FFmpeg build has no Opus encoder");
            let codec = Codec::new(found)?;
            let c = &mut *codec.ctx;
            c.sample_rate = RATE as c_int;
            c.sample_fmt = AVSampleFormat::AV_SAMPLE_FMT_FLT;
            c.bit_rate = bitrate as i64;
            av_channel_layout_default(&mut c.ch_layout, 2);
            check(av_opt_set(c.priv_data, c"frame_duration".as_ptr(), c"10".as_ptr(), 0), "Opus")?;
            check(av_opt_set(c.priv_data, c"application".as_ptr(), c"lowdelay".as_ptr(), 0), "Opus")?;
            check(avcodec_open2(codec.ctx, found, null_mut()), "Opus encoder")?;
            ensure!(c.frame_size as usize == PIECE, "Opus wants another piece size");
            Ok(Self { codec })
        }
    }

    pub fn encode(&mut self, samples: &[Sample]) -> Result<Bytes> {
        ensure!(samples.len() == PIECE, "a piece of sound has the wrong length");
        let frame = Frame::empty()?;
        let (ctx, packet) = (self.codec.ctx, self.codec.packet);
        unsafe {
            let f = &mut *frame.0;
            f.format = AVSampleFormat::AV_SAMPLE_FMT_FLT as c_int;
            f.sample_rate = RATE as c_int;
            f.nb_samples = PIECE as c_int;
            av_channel_layout_default(&mut f.ch_layout, 2);
            check(av_frame_get_buffer(frame.0, 0), "sound")?;
            std::ptr::copy_nonoverlapping(samples.as_ptr(), f.data[0] as *mut Sample, PIECE);
            check(avcodec_send_frame(ctx, frame.0), "encode sound")?;
            check(avcodec_receive_packet(ctx, packet), "encode sound")?;
            let out = Bytes::copy_from_slice(std::slice::from_raw_parts((*packet).data, (*packet).size as usize));
            av_packet_unref(packet);
            Ok(out)
        }
    }
}

pub struct SoundDecoder {
    codec: Codec,
}

impl SoundDecoder {
    pub fn new() -> Result<Self> {
        unsafe {
            let found = avcodec_find_decoder_by_name(c"libopus".as_ptr());
            ensure!(!found.is_null(), "this FFmpeg build has no Opus decoder");
            let codec = Codec::new(found)?;
            let c = &mut *codec.ctx;
            c.sample_rate = RATE as c_int;
            c.request_sample_fmt = AVSampleFormat::AV_SAMPLE_FMT_FLT;
            av_channel_layout_default(&mut c.ch_layout, 2);
            check(avcodec_open2(codec.ctx, found, null_mut()), "Opus decoder")?;
            Ok(Self { codec })
        }
    }

    pub fn decode(&mut self, data: &[u8]) -> Result<Vec<Sample>> {
        let frame = Frame::empty()?;
        unsafe {
            fill(self.codec.packet, data)?;
            let sent = avcodec_send_packet(self.codec.ctx, self.codec.packet);
            av_packet_unref(self.codec.packet);
            check(sent, "decode sound")?;
            check(avcodec_receive_frame(self.codec.ctx, frame.0), "decode sound")?;
            let f = &*frame.0;
            let expected = f.format == AVSampleFormat::AV_SAMPLE_FMT_FLT as c_int && f.ch_layout.nb_channels == 2;
            ensure!(expected && f.nb_samples as usize == PIECE, "unexpected sound format");
            Ok(std::slice::from_raw_parts(f.data[0] as *const Sample, PIECE).to_vec())
        }
    }
}

/// Copies `data` into a packet, with the padding that decoders read beyond the end.
unsafe fn fill(packet: *mut AVPacket, data: &[u8]) -> Result<()> {
    unsafe {
        check(av_new_packet(packet, data.len() as c_int), "decode")?;
        std::ptr::copy_nonoverlapping(data.as_ptr(), (*packet).data, data.len());
    }
    Ok(())
}

/// Keeps FFmpeg off the terminal. Whatever goes wrong, we report in one line of our own.
pub fn quiet() {
    unsafe { av_log_set_level(AV_LOG_FATAL as c_int) };
}
