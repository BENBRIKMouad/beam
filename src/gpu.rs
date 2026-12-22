//! The Direct3D 11 device and the full-screen passes drawn with it.
use anyhow::{Context, Result, anyhow};
use std::ffi::{CStr, c_void};
use windows::Win32::Foundation::HMODULE;
use windows::Win32::Graphics::Direct3D::Fxc::*;
use windows::Win32::Graphics::Direct3D::*;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::core::{Interface, PCSTR, s};

const SHADERS: &str = include_str!("shaders.hlsl");

#[derive(Clone)]
pub struct Gpu {
    pub device: ID3D11Device,
    pub ctx: ID3D11DeviceContext4,
}

impl Gpu {
    pub fn new() -> Result<Self> {
        let (mut device, mut ctx) = (None, None);
        unsafe {
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_HARDWARE,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_VIDEO_SUPPORT,
                Some(&[D3D_FEATURE_LEVEL_11_1]),
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut ctx),
            )
            .context("no Direct3D 11 GPU with video support")?;
            let (device, ctx) = (device.unwrap(), ctx.unwrap());
            // FFmpeg, the presenter and the probe all use this context from different threads.
            let _ = ctx
                .cast::<ID3D11Multithread>()?
                .SetMultithreadProtected(true);
            Ok(Self {
                device,
                ctx: ctx.cast()?,
            })
        }
    }

    pub fn texture(&self, desc: &D3D11_TEXTURE2D_DESC) -> Result<ID3D11Texture2D> {
        let mut texture = None;
        unsafe {
            self.device
                .CreateTexture2D(desc, None, Some(&mut texture))?
        };
        Ok(texture.unwrap())
    }

    pub fn target(
        &self,
        texture: &ID3D11Texture2D,
        format: DXGI_FORMAT,
    ) -> Result<ID3D11RenderTargetView> {
        let desc = D3D11_RENDER_TARGET_VIEW_DESC {
            Format: format,
            ViewDimension: D3D11_RTV_DIMENSION_TEXTURE2D,
            ..Default::default()
        };
        let mut view = None;
        unsafe {
            self.device
                .CreateRenderTargetView(texture, Some(&desc), Some(&mut view))?
        };
        Ok(view.unwrap())
    }

    pub fn slice_view(
        &self,
        texture: &ID3D11Texture2D,
        slice: u32,
        format: DXGI_FORMAT,
    ) -> Result<ID3D11ShaderResourceView> {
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
        unsafe {
            self.device
                .CreateShaderResourceView(texture, Some(&desc), Some(&mut view))?
        };
        Ok(view.unwrap())
    }
}

pub fn texture_desc(
    w: u32,
    h: u32,
    format: DXGI_FORMAT,
    bind: D3D11_BIND_FLAG,
) -> D3D11_TEXTURE2D_DESC {
    D3D11_TEXTURE2D_DESC {
        Width: w,
        Height: h,
        MipLevels: 1,
        ArraySize: 1,
        Format: format,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Usage: D3D11_USAGE_DEFAULT,
        BindFlags: bind.0 as u32,
        ..Default::default()
    }
}

/// One pixel shader drawn over a whole render target, with 16 bytes of constants.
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
            gpu.device.CreateVertexShader(
                &compile(s!("vs_full"), s!("vs_5_0"))?,
                None,
                Some(&mut vs),
            )?;
            gpu.device.CreatePixelShader(
                &compile(pixel_shader, s!("ps_5_0"))?,
                None,
                Some(&mut ps),
            )?;
            let desc = D3D11_BUFFER_DESC {
                ByteWidth: 16,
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
        Ok(Self {
            vs: vs.unwrap(),
            ps: ps.unwrap(),
            constants: constants.unwrap(),
            sampler: sampler.unwrap(),
        })
    }

    /// `area` is x, y, width, height in pixels of the target.
    pub fn draw(
        &self,
        gpu: &Gpu,
        inputs: &[Option<ID3D11ShaderResourceView>],
        constants: [u32; 4],
        target: &ID3D11RenderTargetView,
        area: [f32; 4],
    ) {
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
            c.UpdateSubresource(
                &self.constants,
                0,
                None,
                constants.as_ptr() as *const c_void,
                0,
                0,
            );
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
            c.PSSetShaderResources(0, Some(&[None, None]));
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
            let text = errors.map(|b| {
                CStr::from_ptr(b.GetBufferPointer() as *const i8)
                    .to_string_lossy()
                    .into_owned()
            });
            return Err(anyhow!("shader: {}", text.unwrap_or(e.to_string())));
        }
        let code = code.unwrap();
        Ok(
            std::slice::from_raw_parts(code.GetBufferPointer() as *const u8, code.GetBufferSize())
                .to_vec(),
        )
    }
}

/// Converts an RGB texture of any size to a full NV12 texture.
pub struct ToNv12 {
    y: Pass,
    uv: Pass,
}

impl ToNv12 {
    pub fn new(gpu: &Gpu) -> Result<Self> {
        Ok(Self {
            y: Pass::new(gpu, s!("ps_y"))?,
            uv: Pass::new(gpu, s!("ps_uv"))?,
        })
    }

    pub fn run(
        &self,
        gpu: &Gpu,
        rgb: &ID3D11ShaderResourceView,
        nv12: &ID3D11Texture2D,
        (w, h): (u32, u32),
    ) -> Result<()> {
        let constants = [(1.0 / w as f32).to_bits(), (1.0 / h as f32).to_bits(), 0, 0];
        let input = [Some(rgb.clone())];
        let y = gpu.target(nv12, DXGI_FORMAT_R8_UNORM)?;
        self.y
            .draw(gpu, &input, constants, &y, [0.0, 0.0, w as f32, h as f32]);
        let uv = gpu.target(nv12, DXGI_FORMAT_R8G8_UNORM)?;
        self.uv.draw(
            gpu,
            &input,
            constants,
            &uv,
            [0.0, 0.0, (w / 2) as f32, (h / 2) as f32],
        );
        Ok(())
    }
}
