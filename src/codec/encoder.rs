//! Encodes pictures on the graphics card, one at a time.
use super::gst::{self, Chain};
use super::makers::Make;
use super::texture::Device;
use super::{Coding, Format, Packet, Style};
use crate::care::Care;
use crate::event::Failure;
use crate::gpu::{Gpu, texture_desc};
use anyhow::{Context, Result, bail, ensure};
use bytes::Bytes;
use gstreamer::prelude::*;
use gstreamer::{Buffer, BufferFlags, Caps, ClockTime, Element, Fraction, Memory, Structure};
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
use std::time::Duration;
use windows::Win32::Graphics::Direct3D11::{D3D11_BIND_RENDER_TARGET, ID3D11Texture2D};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_NV12;

/// Much longer than any picture takes, unless something is wrong.
const PATIENCE: Duration = Duration::from_millis(500);
/// The encoder is done with a texture when its picture comes out. The others give the GPU time to catch up.
const TEXTURES: usize = 4;

/// A texture to draw the next picture into.
pub struct Frame {
    texture: ID3D11Texture2D,
    memory: Memory,
}

impl Frame {
    pub fn texture(&self) -> ID3D11Texture2D {
        self.texture.clone()
    }
}

pub struct Encoder {
    chain: Chain,
    encoder: Element,
    pub coding: Coding,
    make: &'static Make,
    textures: Vec<(ID3D11Texture2D, Memory)>,
    next: usize,
    /// With the size that is seen.
    format: Format,
    pub style: Style,
    /// How many bits one picture may take, as the encoder knows it.
    room: f64,
    /// The frame before, which the next one builds on.
    last: u32,
    /// How coarse the last picture came out, from 0 to 51, if the encoder tells.
    pub coarse: Option<f64>,
    /// What NVIDIA's says about it.
    heard: Arc<AtomicU32>,
}

const NOTHING: u32 = u32::MAX;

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
        let Some(make) = Make::of(maker) else { bail!(Failure::CannotEncode { gpu: name }) };
        Self::open(gpu, format, coding, make, style, changes).with_context(|| {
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
        gst::load(make.plugin)?;
        gst::load("gstvideoparsersbad")?;
        let device = Device::new(gpu)?;
        let encoder = make.encoder(coding).and_then(|start| gst::made_for(&device, start, "enc"));
        let encoder = encoder.context("there is no such encoder")?;
        for (key, value) in make.options_for(style).iter().chain(changes) {
            ensure!(encoder.has_property(key), "the encoder has no {key}");
            encoder.set_property_from_str(key, value);
        }
        if let Some(finest) = style.care.policy().finest.filter(|_| make.has_limits) {
            // AV1 counts to 255.
            let (finest, coarsest) = if coding == Coding::Av1 { (finest as i32 * 5, 255) } else { (finest as i32, 51) };
            for kind in ["i", "p", "b"] {
                encoder.set_property(&format!("qp-min-{kind}"), finest);
                encoder.set_property(&format!("qp-max-{kind}"), coarsest);
            }
        }
        let heard = Arc::new(AtomicU32::new(NOTHING));
        if encoder.has_property("emit-frame-stats") {
            let heard = heard.clone();
            encoder.connect("frame-stats", false, move |said| {
                let said = said[1].get::<Structure>().ok()?;
                heard.store(said.get("frame-avg-qp").unwrap_or(NOTHING), Relaxed);
                None
            });
        }

        // What is encoded. The limits for the bits go by what is seen.
        let (width, height) = (format.width, if style.full { format.height * 2 } else { format.height });
        let fps = style.each.map_or(format.fps, |each| each.min(format.fps));
        let takes = Caps::builder("video/x-raw")
            .features(["memory:D3D11Memory"])
            .field("format", "NV12")
            .field("width", width as i32)
            .field("height", height as i32)
            .field("framerate", Fraction::new(fps as i32, 1))
            .field("colorimetry", "bt709")
            .field("pixel-aspect-ratio", Fraction::new(1, 1))
            .field("interlace-mode", "progressive")
            .build();
        // Keyframes have to start with the headers, for viewers who join later.
        let (parser, gives) = match coding {
            Coding::Hevc => {
                let parser = gst::element("h265parse")?;
                parser.set_property("config-interval", -1);
                let gives = Caps::builder("video/x-h265").field("stream-format", "byte-stream").field("alignment", "au");
                (parser, gives.build())
            }
            Coding::Av1 => {
                let gives = Caps::builder("video/x-av1").field("stream-format", "obu-stream").field("alignment", "tu");
                (gst::element("av1parse")?, gives.build())
            }
        };
        let mut textures = Vec::new();
        for _ in 0..TEXTURES {
            let texture = gpu.texture(&texture_desc(width, height, DXGI_FORMAT_NV12, D3D11_BIND_RENDER_TARGET))?;
            let memory = device.wrap(&texture)?;
            textures.push((texture, memory));
        }
        set_rate(&encoder, make, format.bitrate, Some(format.room(style.care)));
        let chain = Chain::new(&device, &takes, &[encoder.clone(), parser], &gives)?;
        let room = format.room(style.care);
        Ok(Self { chain, encoder, coding, make, textures, next: 0, format, style, room, last: 0, coarse: None, heard })
    }

    /// Takes effect with the next frame. NVIDIA's goes on without a keyframe, as long as the room for one picture stays the
    /// same. So that only follows large steps.
    pub fn set_bitrate(&mut self, bitrate: u64) {
        self.format.bitrate = bitrate;
        let room = self.format.room(self.style.care);
        let far = !(0.5..=2.0).contains(&(room / self.room));
        if far {
            self.room = room;
        }
        set_rate(&self.encoder, self.make, bitrate, far.then_some(room));
    }

    pub fn bitrate(&self) -> u64 {
        self.format.bitrate
    }

    /// An NV12 texture to draw the next picture into.
    pub fn frame(&mut self) -> Result<Frame> {
        self.next = (self.next + 1) % self.textures.len();
        let (texture, memory) = self.textures[self.next].clone();
        Ok(Frame { texture, memory })
    }

    /// Encodes and waits for the result.
    pub fn encode(&mut self, frame: Frame, number: u32, key: bool, made: i64) -> Result<Packet> {
        if key {
            let wish = Structure::builder("GstForceKeyUnit").field("all-headers", true).field("count", 0u32).build();
            let out = self.encoder.static_pad("src").context("no way out")?;
            ensure!(out.send_event(gstreamer::event::CustomUpstream::new(wish)), "the encoder makes no keyframes");
        }
        let mut buffer = Buffer::new();
        let new = buffer.get_mut().unwrap();
        new.append_memory(frame.memory);
        new.set_pts(ClockTime::from_nseconds(number as u64 * 1_000_000_000 / self.format.fps as u64));
        self.heard.store(NOTHING, Relaxed);
        self.chain.push(buffer)?;
        let result = self.chain.take(PATIENCE).with_context(|| self.chain.why()).context("no picture came out")?;
        ensure!(self.chain.take(Duration::ZERO).is_none(), "the encoder made two pictures out of one");
        let data = result.map_readable()?;
        let size = (self.format.width, if self.style.full { self.format.height * 2 } else { self.format.height });
        let came = !result.flags().contains(BufferFlags::DELTA_UNIT);
        let packet = Packet {
            number,
            // One that nobody asked for means that the encoder started over, for another bitrate. The viewer then does the
            // same with its timing. Otherwise it would take this late, large picture for a bad connection.
            after: if came && !key { 0 } else { self.last },
            key: came,
            coding: self.coding,
            paused: false,
            away: false,
            full: self.style.full,
            size,
            made,
            arrived: 0,
            data: Bytes::copy_from_slice(&data),
        };
        self.coarse = self.how_coarse();
        self.last = number;
        Ok(packet)
    }

    fn how_coarse(&self) -> Option<f64> {
        if self.encoder.has_property("last-qp") {
            return Some(self.encoder.property::<i32>("last-qp")).filter(|qp| *qp >= 0).map(|qp| qp as f64);
        }
        let heard = Some(self.heard.load(Relaxed)).filter(|qp| *qp != NOTHING)? as f64;
        // NVIDIA's counts from 1, and AV1 to 255.
        Some(if self.coding == Coding::Av1 { (heard - 1.0) / 5.0 } else { heard - 1.0 }.max(0.0))
    }
}

/// Constant bitrate, with little room for more at once.
fn set_rate(encoder: &Element, make: &Make, bitrate: u64, room: Option<f64>) {
    if let Some(room) = room.filter(|_| make.has_room) {
        encoder.set_property("vbv-buffer-size", (room / make.kilobit as f64) as u32);
    }
    let rate = (bitrate / make.kilobit) as u32;
    encoder.set_property("max-bitrate", rate);
    encoder.set_property("bitrate", rate);
}
