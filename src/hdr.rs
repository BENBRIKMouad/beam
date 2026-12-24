//! Whether a monitor shows HDR, and how bright plain white is on it.
use anyhow::{Context, Result};
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
use std::sync::{Arc, Weak};
use std::time::Duration;
use windows::Win32::Devices::Display::*;
use windows::Win32::Graphics::Gdi::*;

/// Keeps an eye on it from another thread, because asking takes longer than a frame may wait.
pub struct White(Arc<AtomicU32>);

impl White {
    /// `monitor` tells which monitor matters at the moment.
    pub fn watch(monitor: impl Fn() -> HMONITOR + Send + 'static) -> Self {
        let Self(white) = Self::once(monitor());
        let theirs: Weak<AtomicU32> = Arc::downgrade(&white);
        std::thread::spawn(move || {
            while let Some(white) = theirs.upgrade() {
                // While a monitor changes modes there is no answer. Keep the last one.
                if let Ok(now) = ask(monitor()) {
                    white.store(now.to_bits(), Relaxed);
                }
                drop(white);
                std::thread::sleep(Duration::from_millis(500));
            }
        });
        Self(white)
    }

    /// Only as it is now.
    pub fn once(monitor: HMONITOR) -> Self {
        Self(Arc::new(AtomicU32::new(ask(monitor).unwrap_or(0.0).to_bits())))
    }

    /// In the units of Windows' linear colours. Zero while HDR is off.
    pub fn level(&self) -> f32 {
        f32::from_bits(self.0.load(Relaxed))
    }
}

fn ask(monitor: HMONITOR) -> Result<f32> {
    unsafe {
        let mut info = MONITORINFOEXW::default();
        info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
        GetMonitorInfoW(monitor, &mut info.monitorInfo).ok()?;

        let (mut paths, mut modes) = (0, 0);
        GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &mut paths, &mut modes).ok()?;
        let mut path = vec![DISPLAYCONFIG_PATH_INFO::default(); paths as usize];
        let mut mode = vec![DISPLAYCONFIG_MODE_INFO::default(); modes as usize];
        QueryDisplayConfig(QDC_ONLY_ACTIVE_PATHS, &mut paths, path.as_mut_ptr(), &mut modes, mode.as_mut_ptr(), None).ok()?;
        let target = path[..paths as usize]
            .iter()
            .find(|path| {
                let mut name = DISPLAYCONFIG_SOURCE_DEVICE_NAME::default();
                name.header = DISPLAYCONFIG_DEVICE_INFO_HEADER {
                    r#type: DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME,
                    size: size_of_val(&name) as u32,
                    adapterId: path.sourceInfo.adapterId,
                    id: path.sourceInfo.id,
                };
                DisplayConfigGetDeviceInfo(&mut name.header) == 0 && name.viewGdiDeviceName == info.szDevice
            })
            .context("this monitor is not active")?
            .targetInfo;

        let header = |r#type, size| DISPLAYCONFIG_DEVICE_INFO_HEADER { r#type, size, adapterId: target.adapterId, id: target.id };
        let mut colour = DISPLAYCONFIG_GET_ADVANCED_COLOR_INFO::default();
        colour.header = header(DISPLAYCONFIG_DEVICE_INFO_GET_ADVANCED_COLOR_INFO, size_of_val(&colour) as u32);
        // Bit 1 says that it is on.
        if DisplayConfigGetDeviceInfo(&mut colour.header) != 0 || colour.Anonymous.value & 2 == 0 {
            return Ok(0.0);
        }
        let mut white = DISPLAYCONFIG_SDR_WHITE_LEVEL::default();
        white.header = header(DISPLAYCONFIG_DEVICE_INFO_GET_SDR_WHITE_LEVEL, size_of_val(&white) as u32);
        let known = DisplayConfigGetDeviceInfo(&mut white.header) == 0 && white.SDRWhiteLevel > 0;
        // In thousandths.
        Ok(if known { white.SDRWhiteLevel as f32 / 1000.0 } else { 1.0 })
    }
}
