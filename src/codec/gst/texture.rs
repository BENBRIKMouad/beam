//! Our graphics device and textures, as GStreamer knows them.
use crate::gpu::Gpu;
use anyhow::{Result, ensure};
use gstreamer as gst;
use gstreamer::glib::translate::{FromGlibPtrFull, ToGlibPtr};
use gstreamer::prelude::*;
use std::ffi::c_void;
use std::ptr::null_mut;
use windows::Win32::Graphics::Direct3D11::{ID3D11Resource, ID3D11Texture2D};
use windows::Win32::Graphics::Dxgi::IDXGIDevice;
use windows::core::Interface;

// The Rust crates know nothing of these.
#[link(name = "gstd3d11-1.0")]
unsafe extern "C" {
    fn gst_d3d11_device_new_wrapped(device: *mut c_void) -> *mut gst::ffi::GstObject;
    fn gst_d3d11_context_new(device: *mut gst::ffi::GstObject) -> *mut gst::ffi::GstContext;
    fn gst_d3d11_allocator_alloc_wrapped(
        allocator: *mut c_void,
        device: *mut gst::ffi::GstObject,
        texture: *mut c_void,
        size: usize,
        data: *mut c_void,
        done: Option<extern "C" fn(*mut c_void)>,
    ) -> *mut gst::ffi::GstMemory;
    fn gst_is_d3d11_memory(memory: *mut gst::ffi::GstMemory) -> i32;
    fn gst_d3d11_memory_get_resource_handle(memory: *mut gst::ffi::GstMemory) -> *mut c_void;
    fn gst_d3d11_memory_get_subresource_index(memory: *mut gst::ffi::GstMemory) -> u32;
}

pub struct Device {
    device: gst::Object,
    /// Which graphics card this is, as Windows counts them.
    pub card: i64,
}

impl Device {
    /// GStreamer has to be started before.
    pub fn new(gpu: &Gpu) -> Result<Self> {
        let luid = unsafe { gpu.device.cast::<IDXGIDevice>()?.GetAdapter()?.GetDesc()? }.AdapterLuid;
        let device = unsafe {
            // It takes a reference of its own.
            let device = gst_d3d11_device_new_wrapped(gpu.device.as_raw());
            ensure!(!device.is_null(), "GStreamer does not take our graphics device");
            gst::Object::from_glib_full(device)
        };
        Ok(Self { device, card: (luid.HighPart as i64) << 32 | luid.LowPart as i64 })
    }

    pub fn give(&self, to: &impl IsA<gst::Element>) {
        to.set_context(&unsafe { gst::Context::from_glib_full(gst_d3d11_context_new(self.device.to_glib_none().0)) });
    }

    /// The same texture, for GStreamer. It keeps the texture alive.
    pub fn wrap(&self, texture: &ID3D11Texture2D) -> Result<gst::Memory> {
        unsafe {
            let device = self.device.to_glib_none().0;
            let memory = gst_d3d11_allocator_alloc_wrapped(null_mut(), device, texture.as_raw(), 0, null_mut(), None);
            ensure!(!memory.is_null(), "GStreamer does not take our texture");
            Ok(gst::Memory::from_glib_full(memory))
        }
    }
}

/// The texture in there, and which of its slices.
pub fn unwrap(buffer: &gst::BufferRef) -> Result<(ID3D11Texture2D, u32)> {
    ensure!(buffer.n_memory() > 0, "an empty picture");
    let memory = buffer.peek_memory(0).as_ptr() as *mut gst::ffi::GstMemory;
    unsafe {
        ensure!(gst_is_d3d11_memory(memory) != 0, "a picture that is not on the GPU");
        let texture = gst_d3d11_memory_get_resource_handle(memory);
        let texture = ID3D11Resource::from_raw_borrowed(&texture).unwrap().cast()?;
        Ok((texture, gst_d3d11_memory_get_subresource_index(memory)))
    }
}
