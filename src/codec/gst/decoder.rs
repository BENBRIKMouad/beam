//! Decodes pictures on the graphics card.
use super::texture::{Device, unwrap};
use crate::codec::gst::{self, Chain};
use crate::codec::{Coding, Decoded, Packet};
use crate::gpu::{Gpu, texture_desc};
use anyhow::{Context, Result, ensure};
use gstreamer::{Buffer, Caps, ClockTime};
use std::sync::Arc;
use std::time::Duration;
use windows::Win32::Graphics::Direct3D11::{D3D11_BIND_SHADER_RESOURCE, D3D11_TEXTURE2D_DESC, ID3D11Texture2D};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_NV12;
use windows::core::Interface;

/// Starts over whenever the video changes its size or coding.
pub struct Decoder {
    gpu: Gpu,
    open: Option<(Chain, Coding, (u32, u32))>,
    /// Shaders cannot read the textures that the GPU decodes into, so the picture is copied into one of these. None if whoever
    /// wants the picture copies it anyway.
    copies: Option<Vec<Arc<ID3D11Texture2D>>>,
}

/// A decoded picture. As long as it lives, nothing else is written there.
pub struct Frame {
    texture: Arc<ID3D11Texture2D>,
    slice: u32,
    number: u32,
    size: (u32, u32),
    _buffer: Option<Buffer>,
}

impl Decoded for Frame {
    fn texture(&self) -> ID3D11Texture2D {
        (*self.texture).clone()
    }
    fn slice(&self) -> u32 {
        self.slice
    }
    fn number(&self) -> u32 {
        self.number
    }
    fn size(&self) -> (u32, u32) {
        self.size
    }
    fn pool(&self) -> usize {
        self.texture.as_raw() as usize
    }
}

impl Decoder {
    pub fn new(gpu: &Gpu) -> Self {
        Self { gpu: gpu.clone(), open: None, copies: Some(Vec::new()) }
    }

    /// Its pictures can only be copied, not drawn.
    pub fn to_copy_from(gpu: &Gpu) -> Self {
        Self { gpu: gpu.clone(), open: None, copies: None }
    }

    /// Does early what takes a moment, so that the first picture does not have to wait for it.
    pub fn prepare() -> Result<()> {
        gst::load("gstd3d11")?;
        gst::load("gstvideoparsersbad")
    }

    fn start(gpu: &Gpu, coding: Coding) -> Result<Chain> {
        Self::prepare()?;
        let device = Device::new(gpu)?;
        let (parser, decoder, kind, whole) = match coding {
            Coding::Hevc => ("h265parse", "d3d11h265", "video/x-h265", ("byte-stream", "au")),
            Coding::Av1 => ("av1parse", "d3d11av1", "video/x-av1", ("obu-stream", "tu")),
        };
        let takes = Caps::builder(kind).field("stream-format", whole.0).field("alignment", whole.1).build();
        let gives = Caps::builder("video/x-raw").features(["memory:D3D11Memory"]).field("format", "NV12").build();
        let decoder = gst::made_for(&device, decoder, "dec").with_context(|| format!("this GPU cannot decode {coding} video"))?;
        Chain::new(&device, &takes, &[gst::element(parser)?, decoder], &gives)
    }

    /// Submits a packet. The returned texture fills in on the GPU's own time.
    pub fn decode(&mut self, packet: &Packet) -> Result<Option<Frame>> {
        if !self.open.as_ref().is_some_and(|open| (open.1, open.2) == (packet.coding, packet.size)) {
            ensure!(packet.key, "a new size has to start with a keyframe");
            self.open = None;
            self.open = Some((Self::start(&self.gpu, packet.coding).context("decoder")?, packet.coding, packet.size));
        }
        let (chain, ..) = self.open.as_ref().context("no decoder")?;
        let mut buffer = Buffer::from_slice(packet.data.clone());
        buffer.get_mut().unwrap().set_pts(ClockTime::from_mseconds(packet.number as u64));
        chain.push(buffer).context("decode")?;
        // It is there by now, or not at all.
        let Some(buffer) = chain.take(Duration::ZERO) else { return Ok(None) };
        let number = buffer.pts().context("a picture without a number")?.mseconds() as u32;
        let size = chain.size().context("a picture without a size")?;
        let (texture, slice) = unwrap(&buffer)?;
        let Some(copies) = &mut self.copies else {
            return Ok(Some(Frame { texture: Arc::new(texture), slice, number, size, _buffer: Some(buffer) }));
        };
        let mut desc = D3D11_TEXTURE2D_DESC::default();
        unsafe { texture.GetDesc(&mut desc) };
        copies.retain(|copy| {
            let mut old = D3D11_TEXTURE2D_DESC::default();
            unsafe { copy.GetDesc(&mut old) };
            (old.Width, old.Height) == (desc.Width, desc.Height)
        });
        let free = copies.iter().position(|copy| Arc::strong_count(copy) == 1);
        let copy = match free {
            Some(free) => copies[free].clone(),
            None => {
                let new = texture_desc(desc.Width, desc.Height, DXGI_FORMAT_NV12, D3D11_BIND_SHADER_RESOURCE);
                copies.push(Arc::new(self.gpu.texture(&new)?));
                copies[copies.len() - 1].clone()
            }
        };
        unsafe { self.gpu.ctx.CopySubresourceRegion(&*copy, 0, 0, 0, 0, &texture, slice, None) };
        Ok(Some(Frame { texture: copy, slice: 0, number, size, _buffer: None }))
    }
}
