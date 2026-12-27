//! The Direct3D 11 device and the full-screen passes drawn with it.
use crate::host::Picture;
use anyhow::{Context, Result, anyhow};
use std::cell::RefCell;
use std::ffi::{CStr, c_void};
use windows::Win32::Foundation::{HANDLE, HMODULE, RECT};
use windows::Win32::Graphics::Direct3D::Fxc::*;
use windows::Win32::Graphics::Direct3D::*;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::IDXGIDevice;
use windows::Win32::System::Threading::GetCurrentProcess;
use windows::core::{Interface, PCSTR, s};

const SHADERS: &str = include_str!("shaders.hlsl");

#[derive(Clone)]
pub struct Gpu {
    pub device: ID3D11Device,
    pub ctx: ID3D11DeviceContext4,
}

impl Gpu {
    pub fn new() -> Result<Self> {
        Self::of(D3D_DRIVER_TYPE_HARDWARE)
    }

    pub fn of(kind: D3D_DRIVER_TYPE) -> Result<Self> {
        let video = if kind == D3D_DRIVER_TYPE_HARDWARE { D3D11_CREATE_DEVICE_VIDEO_SUPPORT } else { Default::default() };
        Self::with(kind, video)
    }

    /// For little work now and then. Drivers start dozens of threads for the other kind.
    pub fn small() -> Result<Self> {
        Self::with(D3D_DRIVER_TYPE_HARDWARE, D3D11_CREATE_DEVICE_PREVENT_INTERNAL_THREADING_OPTIMIZATIONS)
    }

    fn with(kind: D3D_DRIVER_TYPE, flags: D3D11_CREATE_DEVICE_FLAG) -> Result<Self> {
        let (mut device, mut ctx) = (None, None);
        unsafe {
            D3D11CreateDevice(
                None,
                kind,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT | flags,
                Some(&[D3D_FEATURE_LEVEL_11_1]),
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut ctx),
            )
            .context("no Direct3D 11 GPU with video support")?;
            let (device, ctx) = (device.unwrap(), ctx.unwrap());
            // FFmpeg or GStreamer, the presenter and the probe all use this context from different threads.
            let _ = ctx.cast::<ID3D11Multithread>()?.SetMultithreadProtected(true);
            Ok(Self { device, ctx: ctx.cast()? })
        }
    }

    /// Its maker's PCI number, and its name.
    pub fn maker(&self) -> Result<(u32, String)> {
        let desc = unsafe { self.device.cast::<IDXGIDevice>()?.GetAdapter()?.GetDesc()? };
        let name = String::from_utf16_lossy(&desc.Description);
        Ok((desc.VendorId, name.trim_end_matches('\0').into()))
    }

    pub fn texture(&self, desc: &D3D11_TEXTURE2D_DESC) -> Result<ID3D11Texture2D> {
        let mut texture = None;
        unsafe { self.device.CreateTexture2D(desc, None, Some(&mut texture))? };
        Ok(texture.unwrap())
    }

    pub fn target(&self, texture: &ID3D11Texture2D, format: DXGI_FORMAT) -> Result<ID3D11RenderTargetView> {
        let desc =
            D3D11_RENDER_TARGET_VIEW_DESC { Format: format, ViewDimension: D3D11_RTV_DIMENSION_TEXTURE2D, ..Default::default() };
        let mut view = None;
        unsafe { self.device.CreateRenderTargetView(texture, Some(&desc), Some(&mut view))? };
        Ok(view.unwrap())
    }

    pub fn slice_view(&self, texture: &ID3D11Texture2D, slice: u32, format: DXGI_FORMAT) -> Result<ID3D11ShaderResourceView> {
        let desc = D3D11_SHADER_RESOURCE_VIEW_DESC {
            Format: format,
            ViewDimension: D3D11_SRV_DIMENSION_TEXTURE2DARRAY,
            Anonymous: D3D11_SHADER_RESOURCE_VIEW_DESC_0 {
                Texture2DArray: D3D11_TEX2D_ARRAY_SRV {
                    MipLevels: 1,
                    FirstArraySlice: slice,
                    ArraySize: 1,
                    ..Default::default()
                },
            },
        };
        let mut view = None;
        unsafe { self.device.CreateShaderResourceView(texture, Some(&desc), Some(&mut view))? };
        Ok(view.unwrap())
    }
}

/// Puts this program's GPU work ahead of the game being shared. Our share is tiny, but without this
/// each frame waits for whatever the game has queued. Lower classes and per-thread priority made no
/// measurable difference. Sunshine, which does the same, documents one risk: NVIDIA's encoder can
/// freeze when video memory is nearly full.
pub fn go_first() {
    const REALTIME: i32 = 5;
    #[link(name = "gdi32")]
    unsafe extern "system" {
        fn D3DKMTSetProcessSchedulingPriorityClass(process: HANDLE, class: i32) -> i32;
    }
    // Failure only means a slower stream while the GPU is full.
    _ = unsafe { D3DKMTSetProcessSchedulingPriorityClass(GetCurrentProcess(), REALTIME) };
}

pub fn texture_desc(w: u32, h: u32, format: DXGI_FORMAT, bind: D3D11_BIND_FLAG) -> D3D11_TEXTURE2D_DESC {
    D3D11_TEXTURE2D_DESC {
        Width: w,
        Height: h,
        MipLevels: 1,
        ArraySize: 1,
        Format: format,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Usage: D3D11_USAGE_DEFAULT,
        BindFlags: bind.0 as u32,
        ..Default::default()
    }
}

/// Room for the constants of every pass, in bytes.
const CONSTANTS: usize = 48;

/// One pixel shader drawn over a whole render target, with a few constants.
pub struct Pass {
    vs: ID3D11VertexShader,
    ps: ID3D11PixelShader,
    constants: ID3D11Buffer,
    sampler: ID3D11SamplerState,
}

impl Pass {
    pub fn new(gpu: &Gpu, pixel_shader: PCSTR) -> Result<Self> {
        let (mut vs, mut ps, mut constants, mut sampler) = (None, None, None, None);
        unsafe {
            gpu.device.CreateVertexShader(&compile(s!("vs_full"), s!("vs_5_0"))?, None, Some(&mut vs))?;
            gpu.device.CreatePixelShader(&compile(pixel_shader, s!("ps_5_0"))?, None, Some(&mut ps))?;
            let desc = D3D11_BUFFER_DESC {
                ByteWidth: CONSTANTS as u32,
                BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
                ..Default::default()
            };
            gpu.device.CreateBuffer(&desc, None, Some(&mut constants))?;
            let desc = D3D11_SAMPLER_DESC {
                Filter: D3D11_FILTER_MIN_MAG_MIP_LINEAR,
                AddressU: D3D11_TEXTURE_ADDRESS_CLAMP,
                AddressV: D3D11_TEXTURE_ADDRESS_CLAMP,
                AddressW: D3D11_TEXTURE_ADDRESS_CLAMP,
                MaxLOD: f32::MAX,
                ..Default::default()
            };
            gpu.device.CreateSamplerState(&desc, Some(&mut sampler))?;
        }
        Ok(Self { vs: vs.unwrap(), ps: ps.unwrap(), constants: constants.unwrap(), sampler: sampler.unwrap() })
    }

    /// `area` is x, y, width, height in pixels of the target.
    pub fn draw<const N: usize>(
        &self,
        gpu: &Gpu,
        inputs: &[Option<ID3D11ShaderResourceView>],
        constants: [u32; N],
        target: &ID3D11RenderTargetView,
        area: [f32; 4],
    ) {
        const { assert!(N * 4 <= CONSTANTS) };
        let mut all = [0; CONSTANTS / 4];
        all[..N].copy_from_slice(&constants);
        let viewport = D3D11_VIEWPORT {
            TopLeftX: area[0],
            TopLeftY: area[1],
            Width: area[2],
            Height: area[3],
            MinDepth: 0.0,
            MaxDepth: 1.0,
        };
        unsafe {
            let c = &gpu.ctx;
            c.UpdateSubresource(&self.constants, 0, None, all.as_ptr() as *const c_void, 0, 0);
            c.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            c.VSSetShader(&self.vs, None);
            c.PSSetShader(&self.ps, None);
            c.PSSetConstantBuffers(0, Some(&[Some(self.constants.clone())]));
            c.PSSetSamplers(0, Some(&[Some(self.sampler.clone())]));
            c.OMSetRenderTargets(Some(&[Some(target.clone())]), None);
            c.PSSetShaderResources(0, Some(inputs));
            c.RSSetViewports(Some(&[viewport]));
            c.Draw(3, 0);
            // Unbind, so the textures can be written, encoded or recycled next.
            c.PSSetShaderResources(0, Some(&[None, None, None]));
            c.OMSetRenderTargets(None, None);
        }
    }
}

fn compile(entry: PCSTR, target: PCSTR) -> Result<Vec<u8>> {
    let (mut code, mut errors) = (None, None);
    unsafe {
        let result = D3DCompile(
            SHADERS.as_ptr() as *const c_void,
            SHADERS.len(),
            s!("shaders.hlsl"),
            None,
            None,
            entry,
            target,
            D3DCOMPILE_OPTIMIZATION_LEVEL3,
            0,
            &mut code,
            Some(&mut errors),
        );
        if let Err(e) = result {
            let text = errors.map(|b| CStr::from_ptr(b.GetBufferPointer() as *const i8).to_string_lossy().into_owned());
            return Err(anyhow!("shader: {}", text.unwrap_or(e.to_string())));
        }
        let code = code.unwrap();
        Ok(std::slice::from_raw_parts(code.GetBufferPointer() as *const u8, code.GetBufferSize()).to_vec())
    }
}

/// A texture to draw into and then to read from. It stays for the next picture of the same size.
#[derive(Default)]
pub struct Canvas(RefCell<Option<Drawn>>);

struct Drawn {
    what: ((u32, u32), DXGI_FORMAT),
    target: ID3D11RenderTargetView,
    view: ID3D11ShaderResourceView,
}

impl Canvas {
    pub fn of(
        &self,
        gpu: &Gpu,
        size: (u32, u32),
        format: DXGI_FORMAT,
    ) -> Result<(ID3D11RenderTargetView, ID3D11ShaderResourceView)> {
        let mut drawn = self.0.borrow_mut();
        if drawn.as_ref().is_none_or(|d| d.what != (size, format)) {
            let bind = D3D11_BIND_RENDER_TARGET | D3D11_BIND_SHADER_RESOURCE;
            let texture = gpu.texture(&texture_desc(size.0, size.1, format, bind))?;
            let mut view = None;
            unsafe { gpu.device.CreateShaderResourceView(&texture, None, Some(&mut view))? };
            *drawn = Some(Drawn { what: (size, format), target: gpu.target(&texture, format)?, view: view.unwrap() });
        }
        let drawn = drawn.as_ref().unwrap();
        Ok((drawn.target.clone(), drawn.view.clone()))
    }
}

/// Converts an RGB picture of any size to a whole NV12 texture, with black bars if the shapes differ.
pub struct ToNv12 {
    y: Pass,
    uv: Pass,
    tint: Pass,
    tint_one: Pass,
    /// For a picture that has to get another size first.
    rows: Pass,
    columns: Pass,
    between: [Canvas; 2],
}

impl ToNv12 {
    pub fn new(gpu: &Gpu) -> Result<Self> {
        let pass = |name| Pass::new(gpu, name);
        Ok(Self {
            y: pass(s!("ps_y"))?,
            uv: pass(s!("ps_uv"))?,
            tint: pass(s!("ps_tint"))?,
            tint_one: pass(s!("ps_tint_one"))?,
            rows: pass(s!("ps_rows"))?,
            columns: pass(s!("ps_columns"))?,
            between: Default::default(),
        })
    }

    /// With `full`, the texture is twice as high as `size`, and has room for all colours. See `Packet::full`.
    pub fn run(&self, gpu: &Gpu, picture: &Picture, nv12: &ID3D11Texture2D, size: (u32, u32), full: bool) -> Result<()> {
        let mut area = fit(picture.size, size);
        if full {
            // The colours of a pixel are where its place says, and that goes by pairs.
            (area[0], area[1]) = ((area[0] / 2.0).floor() * 2.0, (area[1] / 2.0).floor() * 2.0);
        }
        let [x, y, w, h] = area;
        let mut picture = picture.clone();
        let (new, old) = ((w as u32, h as u32), picture.size);
        if new != old {
            let per = [old.0 as f32 / w, old.1 as f32 / h];
            let [used_x, used_y] = picture.used;
            let constants = [used_x, used_y, 0.0, 0.0, 0.0, 0.0, picture.white, 0.0, per[0], per[1]].map(f32::to_bits);
            let (rows, half) = self.between[0].of(gpu, (new.0, old.1), DXGI_FORMAT_R16G16B16A16_UNORM)?;
            self.rows.draw(gpu, &[Some(picture.view)], constants, &rows, [0.0, 0.0, w, old.1 as f32]);
            let (whole, view) = self.between[1].of(gpu, new, DXGI_FORMAT_R16G16B16A16_UNORM)?;
            self.columns.draw(gpu, &[None, None, Some(half)], constants, &whole, [0.0, 0.0, w, h]);
            picture = Picture { view, size: new, used: [1.0; 2], white: 0.0, ..picture };
        }
        let [used_x, used_y] = picture.used;
        // Which of two colours, and how far to the side.
        let constants = |which: f32, shift: [f32; 2]| {
            [used_x, used_y, used_x / w, used_y / h, shift[0], shift[1], picture.white, which].map(f32::to_bits)
        };
        let input = [Some(picture.view.clone())];
        let grey = gpu.target(nv12, DXGI_FORMAT_R8_UNORM)?;
        let colours = gpu.target(nv12, DXGI_FORMAT_R8G8_UNORM)?;
        if (w as u32, h as u32) != size {
            unsafe {
                gpu.ctx.ClearRenderTargetView(&grey, &[16.0 / 255.0; 4]);
                gpu.ctx.ClearRenderTargetView(&colours, &[128.0 / 255.0; 4]);
            }
        }
        self.y.draw(gpu, &input, constants(0.0, [0.0; 2]), &grey, area);
        if !full {
            self.uv.draw(gpu, &input, constants(0.0, [0.0; 2]), &colours, area.map(|v| v / 2.0));
            return Ok(());
        }
        let (width, height) = (size.0 as f32, size.1 as f32);
        if (w, h) != (width, height) {
            // No colour is a middle grey there, and not black.
            let none = RECT { left: 0, top: size.1 as i32, right: size.0 as i32, bottom: 2 * size.1 as i32 };
            unsafe { gpu.ctx.ClearView(&grey, &[128.0 / 255.0; 4], Some(&[none])) };
        }
        for (row, down) in [(0.0, -0.5), (1.0, 0.5)] {
            let place = [x / 2.0, (y + row * height) / 2.0, w / 2.0, h / 2.0];
            self.tint.draw(gpu, &input, constants(0.0, [-0.5, down]), &colours, place);
        }
        for which in [0.0, 1.0] {
            let place = [(x + which * width) / 2.0, height + y, w / 2.0, h];
            self.tint_one.draw(gpu, &input, constants(which, [0.5, 0.0]), &grey, place);
        }
        Ok(())
    }
}

/// The largest centred area of `outer` with the shape of `inner`, as x, y, width, height.
pub fn fit(inner: (u32, u32), outer: (u32, u32)) -> [f32; 4] {
    let scale = (outer.0 as f32 / inner.0 as f32).min(outer.1 as f32 / inner.1 as f32);
    // Rounding hides a stray black line when the shapes are within a pixel of each other.
    let (w, h) = ((inner.0 as f32 * scale).round(), (inner.1 as f32 * scale).round());
    [((outer.0 as f32 - w) / 2.0).floor(), ((outer.1 as f32 - h) / 2.0).floor(), w, h]
}

#[cfg(test)]
mod tests {
    use super::fit;

    #[test]
    fn picture_keeps_its_shape() {
        assert_eq!(fit((5120, 2160), (3440, 1440)), [13.0, 0.0, 3413.0, 1440.0]);
        assert_eq!(fit((1920, 1080), (1920, 1200)), [0.0, 60.0, 1920.0, 1080.0]);
    }
}
