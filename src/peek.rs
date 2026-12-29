//! Small copies of pictures, for whoever chooses or checks what is shared.
use crate::capture::{Capture, Target};
use crate::gpu::{Gpu, Pass, fit, texture_desc};
use crate::host::{Picture, Source};
use anyhow::{Context, Result};
use std::time::{Duration, Instant};
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_R8G8B8A8_UNORM;
use windows::Win32::Graphics::Dxgi::DXGI_ERROR_WAS_STILL_DRAWING;
use windows::core::s;

/// A small one fits into this.
pub const SMALL: (u32, u32) = (480, 270);
/// No copy is larger than this, however large it is shown. Each has to come back from the graphics card.
const MOST: (u32, u32) = (1920, 1080);

pub struct Small {
    pub size: (u32, u32),
    /// Four bytes for each pixel.
    pub rgba: Vec<u8>,
}

/// Makes them on the GPU, and fetches them when they are done.
pub struct Peeker {
    pass: Pass,
    place: Option<Place>,
    under_way: bool,
}

struct Place {
    size: (u32, u32),
    texture: ID3D11Texture2D,
    target: ID3D11RenderTargetView,
    /// The CPU can read this one.
    near: ID3D11Texture2D,
}

impl Peeker {
    pub fn new(gpu: &Gpu) -> Result<Self> {
        Ok(Self { pass: Pass::new(gpu, s!("ps_small"))?, place: None, under_way: false })
    }

    /// Starts a copy that fits into `room`, unless one is under way. It is never larger than the picture.
    pub fn take(&mut self, gpu: &Gpu, picture: &Picture, room: (u32, u32)) -> Result<()> {
        if self.under_way {
            return Ok(());
        }
        let room = (room.0.min(MOST.0).min(picture.size.0.max(1)), room.1.min(MOST.1).min(picture.size.1.max(1)));
        let [_, _, w, h] = fit(picture.size, room);
        let size = (w.max(1.0) as u32, h.max(1.0) as u32);
        if self.place.as_ref().is_none_or(|p| p.size != size) {
            let desc = texture_desc(size.0, size.1, DXGI_FORMAT_R8G8B8A8_UNORM, D3D11_BIND_RENDER_TARGET);
            let texture = gpu.texture(&desc)?;
            let near = D3D11_TEXTURE2D_DESC {
                Usage: D3D11_USAGE_STAGING,
                BindFlags: 0,
                CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
                ..desc
            };
            let target = gpu.target(&texture, DXGI_FORMAT_R8G8B8A8_UNORM)?;
            self.place = Some(Place { size, target, texture, near: gpu.texture(&near)? });
        }
        let place = self.place.as_ref().context("just made")?;
        let constants = [picture.used[0], picture.used[1], 0.0, 0.0, 0.0, 0.0, picture.white].map(f32::to_bits);
        self.pass.draw(gpu, &[Some(picture.view.clone())], constants, &place.target, [0.0, 0.0, w, h]);
        unsafe { gpu.ctx.CopyResource(&place.near, &place.texture) };
        self.under_way = true;
        Ok(())
    }

    /// The copy, if there is one and the GPU is done with it. Only with `wait` does this keep anyone waiting.
    pub fn fetch(&mut self, gpu: &Gpu, wait: bool) -> Result<Option<Small>> {
        let Some(place) = self.place.as_ref().filter(|_| self.under_way) else { return Ok(None) };
        let mut map = D3D11_MAPPED_SUBRESOURCE::default();
        let flags = if wait { 0 } else { D3D11_MAP_FLAG_DO_NOT_WAIT.0 as u32 };
        match unsafe { gpu.ctx.Map(&place.near, 0, D3D11_MAP_READ, flags, Some(&mut map)) } {
            Err(e) if e.code() == DXGI_ERROR_WAS_STILL_DRAWING => return Ok(None),
            result => {
                self.under_way = false;
                result?;
            }
        }
        let (w, h) = place.size;
        let mut rgba = Vec::with_capacity((w * h * 4) as usize);
        for row in 0..h {
            let start = unsafe { (map.pData as *const u8).add((row * map.RowPitch) as usize) };
            rgba.extend_from_slice(unsafe { std::slice::from_raw_parts(start, w as usize * 4) });
        }
        unsafe { gpu.ctx.Unmap(&place.near, 0) };
        Ok(Some(Small { size: place.size, rgba }))
    }
}

/// What previews are made with. It takes a while, and any thread can do it for another one.
pub struct Tools {
    gpu: Gpu,
    peeker: Peeker,
}

impl Tools {
    pub fn new() -> Result<Self> {
        let gpu = Gpu::small()?;
        Ok(Self { peeker: Peeker::new(&gpu)?, gpu })
    }
}

/// Looks at one window or monitor after the other, and all the time at one of them.
pub struct Previews {
    gpu: Gpu,
    peeker: Peeker,
    close: Option<Close>,
}

/// What somebody looks at closely.
struct Close {
    target: Target,
    capture: Capture,
    peeker: Peeker,
    last: Vec<u8>,
}

impl Previews {
    pub fn new(Tools { gpu, peeker }: Tools) -> Self {
        Self { gpu, peeker, close: None }
    }

    /// Takes a few hundredths of a second. Afterwards, nothing goes on capturing.
    pub fn of(&mut self, target: &Target) -> Result<Small> {
        let small = self.look(target);
        if self.close.is_some() {
            return small;
        }
        // Otherwise the graphics card keeps what each capture used for as long as we go on looking.
        unsafe {
            self.gpu.ctx.ClearState();
            self.gpu.ctx.Flush();
        }
        small
    }

    /// A copy that fits into `room`, if `target` looks different from the last time. Its capture goes on until
    /// something else is looked at, or nothing.
    pub fn close_up(&mut self, target: Option<&Target>, room: (u32, u32)) -> Result<Option<Small>> {
        let Some(target) = target else {
            self.close = None;
            return Ok(None);
        };
        if self.close.as_ref().is_none_or(|c| c.target.id() != target.id()) {
            self.close = None;
            let (capture, peeker) = (Capture::once(&self.gpu, target)?, Peeker::new(&self.gpu)?);
            self.close = Some(Close { target: target.clone(), capture, peeker, last: Vec::new() });
        }
        let close = self.close.as_mut().context("just made")?;
        let looked = (|| {
            let Some(picture) = close.capture.next(&self.gpu, 0)? else { return Ok(None) };
            close.peeker.take(&self.gpu, &picture, room)?;
            close.peeker.fetch(&self.gpu, true)
        })();
        match looked {
            Ok(Some(small)) if small.rgba != close.last => {
                close.last.clone_from(&small.rgba);
                Ok(Some(small))
            }
            Ok(_) => Ok(None),
            Err(e) => {
                self.close = None;
                Err(e)
            }
        }
    }

    fn look(&mut self, target: &Target) -> Result<Small> {
        let mut capture = Capture::once(&self.gpu, target)?;
        let begun = Instant::now();
        loop {
            if let Some(picture) = capture.next(&self.gpu, 0)? {
                self.peeker.take(&self.gpu, &picture, SMALL)?;
                return self.peeker.fetch(&self.gpu, true)?.context("nothing was copied");
            }
            anyhow::ensure!(begun.elapsed() < Duration::from_millis(500), "it shows nothing");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::host::Synthetic;

    #[test]
    fn a_small_copy_shows_the_same() {
        let gpu = Gpu::new().unwrap();
        let mut peeker = Peeker::new(&gpu).unwrap();
        for (size, small) in [((3440, 1440), (480, 201)), ((800, 1200), (180, 270))] {
            let picture = Synthetic::new(&gpu, size.0, size.1).unwrap().next(&gpu, 7).unwrap().unwrap();
            peeker.take(&gpu, &picture, SMALL).unwrap();
            let seen = peeker.fetch(&gpu, true).unwrap().unwrap();
            assert_eq!((seen.size, seen.rgba.len()), (small, (small.0 * small.1 * 4) as usize));
            // Dark with coloured letters, and all of it opaque.
            let pixels = seen.rgba.as_chunks::<4>().0;
            let light = pixels.iter().map(|p| p[1] as u32).sum::<u32>() / pixels.len() as u32;
            assert!((20..150).contains(&light) && pixels.iter().all(|p| p[3] == 255), "{light}");
            assert!(peeker.fetch(&gpu, true).unwrap().is_none());
        }
    }
}
