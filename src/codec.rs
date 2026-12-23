//! HEVC encode and decode through FFmpeg, on D3D11 textures. All FFmpeg calls live here.
use crate::audio::{RATE, Sample};
use crate::gpu::Gpu;
use crate::sound::PIECE;
use anyhow::{Result, anyhow, bail, ensure};
use bytes::Bytes;
use ffmpeg_sys_next::*;
use std::ffi::{CStr, CString, c_int};
use std::ptr::null_mut;
use windows::Win32::Graphics::Direct3D11::{D3D11_BIND_RENDER_TARGET, D3D11_BIND_SHADER_RESOURCE, ID3D11Texture2D};
use windows::core::Interface;

/// One encoded frame.
#[derive(Clone, Debug, PartialEq)]
pub struct Packet {
    pub number: u32,
    /// The frame this one builds on, which must be decoded first unless this is a `key` frame.
    pub after: u32,
    pub key: bool,
    /// When the picture was picked up for encoding, by the host's clock in microseconds.
    pub made: i64,
    /// When all of it had arrived, by the viewer's clock in microseconds.
    pub arrived: i64,
    pub data: Bytes,
}

#[derive(Clone, Copy)]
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
}

fn check(code: c_int, what: &str) -> Result<c_int> {
    if code >= 0 {
        return Ok(code);
    }
    let mut text = [0i8; 128];
    unsafe { av_strerror(code, text.as_mut_ptr(), text.len()) };
    Err(anyhow!("{what}: {}", unsafe { CStr::from_ptr(text.as_ptr()) }.to_string_lossy()))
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

/// A new FFmpeg reference to our device. The caller owns it.
fn hw_device(gpu: &Gpu) -> Result<*mut AVBufferRef> {
    unsafe {
        let mut device = av_hwdevice_ctx_alloc(AVHWDeviceType::AV_HWDEVICE_TYPE_D3D11VA);
        ensure!(!device.is_null(), "out of memory");
        let hw = (*((*device).data as *mut AVHWDeviceContext)).hwctx as *mut AVD3D11VADeviceContext;
        (*hw).device = gpu.device.clone().into_raw() as *mut _;
        if let Err(e) = check(av_hwdevice_ctx_init(device), "share GPU with FFmpeg") {
            av_buffer_unref(&mut device);
            return Err(e);
        }
        Ok(device)
    }
}

pub struct Encoder {
    codec: Codec,
    fps: u64,
    /// The frame before, which the next one builds on.
    last: u32,
}

impl Encoder {
    pub fn new(gpu: &Gpu, format: Format) -> Result<Self> {
        // P1 is the fastest preset. Two encoder engines, where present, halve the time per frame.
        Self::with_preset(gpu, format, "p1", true)
    }

    pub fn with_preset(gpu: &Gpu, format: Format, preset: &str, split: bool) -> Result<Self> {
        ensure!(format.width.is_multiple_of(2) && format.height.is_multiple_of(2), "video size must be even");
        unsafe {
            let found = avcodec_find_encoder_by_name(c"hevc_nvenc".as_ptr());
            ensure!(!found.is_null(), "this FFmpeg build has no hevc_nvenc");
            let codec = Codec::new(found)?;
            let c = &mut *codec.ctx;
            c.width = format.width as c_int;
            c.height = format.height as c_int;
            c.time_base = AVRational { num: 1, den: format.fps as c_int };
            c.framerate = AVRational { num: format.fps as c_int, den: 1 };
            c.pix_fmt = AVPixelFormat::AV_PIX_FMT_D3D11;
            c.color_range = AVColorRange::AVCOL_RANGE_MPEG;
            c.colorspace = AVColorSpace::AVCOL_SPC_BT709;
            c.color_primaries = AVColorPrimaries::AVCOL_PRI_BT709;
            c.color_trc = AVColorTransferCharacteristic::AVCOL_TRC_BT709;
            c.gop_size = -1; // infinite: a keyframe only when asked for
            c.max_b_frames = 0;
            set_rate(c, format.bitrate, format.fps as u64);
            c.hw_frames_ctx = frame_pool(gpu, format)?;
            for (key, value) in [
                ("preset", preset),
                ("tune", "ull"),
                ("rc", "cbr"),
                ("delay", "0"),
                ("zerolatency", "1"),
                ("forced-idr", "1"),
                ("split_encode_mode", if split { "2" } else { "disabled" }),
            ] {
                let (k, v) = (CString::new(key)?, CString::new(value)?);
                check(av_opt_set(c.priv_data, k.as_ptr(), v.as_ptr(), 0), key)?;
            }
            check(avcodec_open2(codec.ctx, found, null_mut()), "this GPU could not start HEVC encoding")?;
            Ok(Self { codec, fps: format.fps as u64, last: 0 })
        }
    }

    /// Takes effect with the next frame, which NVENC then always makes a keyframe.
    pub fn set_bitrate(&mut self, bitrate: u64) {
        set_rate(unsafe { &mut *self.codec.ctx }, bitrate, self.fps);
    }

    pub fn bitrate(&self) -> u64 {
        unsafe { (*self.codec.ctx).bit_rate as u64 }
    }

    /// An empty NV12 texture to draw the next picture into.
    pub fn frame(&mut self) -> Result<Frame> {
        let frame = Frame::empty()?;
        check(unsafe { av_hwframe_get_buffer((*self.codec.ctx).hw_frames_ctx, frame.0, 0) }, "encoder texture")?;
        Ok(frame)
    }

    /// Encodes and waits for the result.
    pub fn encode(&mut self, frame: Frame, number: u32, key: bool, made: i64) -> Result<Packet> {
        let (ctx, packet) = (self.codec.ctx, self.codec.packet);
        unsafe {
            (*frame.0).pts = number as i64;
            (*frame.0).pict_type = if key { AVPictureType::AV_PICTURE_TYPE_I } else { AVPictureType::AV_PICTURE_TYPE_NONE };
            check(avcodec_send_frame(ctx, frame.0), "encode")?;
            check(avcodec_receive_packet(ctx, packet), "encode")?;
            let p = &*packet;
            let out = Packet {
                number: p.pts as u32,
                after: self.last,
                key: p.flags & AV_PKT_FLAG_KEY as c_int != 0,
                made,
                arrived: 0,
                data: Bytes::copy_from_slice(std::slice::from_raw_parts(p.data, p.size as usize)),
            };
            av_packet_unref(packet);
            ensure!(out.number == number, "the encoder is holding frames back");
            self.last = number;
            Ok(out)
        }
    }
}

/// Constant bitrate with room for a frame and a half, so a keyframe does not flood the link.
fn set_rate(ctx: &mut AVCodecContext, bitrate: u64, fps: u64) {
    ctx.bit_rate = bitrate as i64;
    ctx.rc_max_rate = bitrate as i64;
    ctx.rc_buffer_size = (bitrate * 3 / 2 / fps) as c_int;
}

fn frame_pool(gpu: &Gpu, format: Format) -> Result<*mut AVBufferRef> {
    unsafe {
        let mut device = hw_device(gpu)?;
        let mut pool = av_hwframe_ctx_alloc(device);
        av_buffer_unref(&mut device);
        ensure!(!pool.is_null(), "out of memory");
        let frames = &mut *((*pool).data as *mut AVHWFramesContext);
        frames.format = AVPixelFormat::AV_PIX_FMT_D3D11;
        frames.sw_format = AVPixelFormat::AV_PIX_FMT_NV12;
        frames.width = format.width as c_int;
        frames.height = format.height as c_int;
        // Render-target pools are separate textures rather than one array.
        (*(frames.hwctx as *mut AVD3D11VAFramesContext)).BindFlags = D3D11_BIND_RENDER_TARGET.0 as u32;
        if let Err(e) = check(av_hwframe_ctx_init(pool), "encoder textures") {
            av_buffer_unref(&mut pool);
            return Err(e);
        }
        Ok(pool)
    }
}

pub struct Decoder {
    codec: Codec,
}

impl Decoder {
    pub fn new(gpu: &Gpu) -> Result<Self> {
        unsafe {
            let found = avcodec_find_decoder(AVCodecID::AV_CODEC_ID_HEVC);
            ensure!(!found.is_null(), "this FFmpeg build has no HEVC decoder");
            let codec = Codec::new(found)?;
            let c = &mut *codec.ctx;
            c.hw_device_ctx = hw_device(gpu)?;
            c.get_format = Some(pick_d3d11);
            c.thread_count = 1; // frame threads would add a frame of delay each
            c.flags |= AV_CODEC_FLAG_LOW_DELAY as c_int;
            check(avcodec_open2(codec.ctx, found, null_mut()), "HEVC decoder")?;
            Ok(Self { codec })
        }
    }

    /// Submits a packet. The returned texture fills in on the GPU's own time.
    pub fn decode(&mut self, packet: &Packet) -> Result<Option<Frame>> {
        let ctx = self.codec.ctx;
        unsafe {
            let p = self.codec.packet;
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
                        bail!("this GPU cannot decode this HEVC stream");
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
    pub fn new() -> Result<Self> {
        unsafe {
            let found = avcodec_find_encoder_by_name(c"libopus".as_ptr());
            ensure!(!found.is_null(), "this FFmpeg build has no Opus encoder");
            let codec = Codec::new(found)?;
            let c = &mut *codec.ctx;
            c.sample_rate = RATE as c_int;
            c.sample_fmt = AVSampleFormat::AV_SAMPLE_FMT_FLT;
            c.bit_rate = 128_000;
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

/// Leaves only errors on the terminal.
pub fn quiet() {
    unsafe { av_log_set_level(AV_LOG_ERROR as c_int) };
}
