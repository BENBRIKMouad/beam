//! Sound in and out of Windows: what chosen programs play, and the default speakers.
use crate::capture::com;
use anyhow::{Context, Result, ensure};
use std::mem::ManuallyDrop;
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
use std::sync::mpsc::{Sender, channel};
use std::time::Duration;
use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::Media::Audio::*;
use windows::Win32::System::Com::StructuredStorage::*;
use windows::Win32::System::Com::{BLOB, CLSCTX_ALL, CoCreateInstance, CoTaskMemFree};
use windows::Win32::System::Diagnostics::ToolHelp::*;
use windows::Win32::System::Threading::{CreateEventW, WaitForSingleObject};
use windows::Win32::System::Variant::VT_BLOB;
use windows::core::{Interface, Ref, implement};

/// Samples per second.
pub const RATE: u32 = 48_000;
/// Left and right.
pub type Sample = [f32; 2];

fn format() -> WAVEFORMATEX {
    const FLOAT: u16 = 3;
    let align = size_of::<Sample>() as u16;
    WAVEFORMATEX {
        wFormatTag: FLOAT,
        nChannels: 2,
        nSamplesPerSec: RATE,
        nAvgBytesPerSec: RATE * align as u32,
        nBlockAlign: align,
        wBitsPerSample: 32,
        cbSize: 0,
    }
}

pub struct Event(pub HANDLE);
unsafe impl Send for Event {}
unsafe impl Sync for Event {}

impl Event {
    pub fn new() -> Result<Self> {
        Ok(Self(unsafe { CreateEventW(None, false, false, None)? }))
    }

    fn wait(&self, time: Duration) {
        unsafe { WaitForSingleObject(self.0, time.as_millis() as u32) };
    }
}

impl Drop for Event {
    fn drop(&mut self) {
        unsafe { _ = CloseHandle(self.0) };
    }
}

/// Whose sound to share. Both include the programs that a process started.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Heard {
    Only(u32),
    AllExcept(u32),
}

/// Records what programs play, before the volume of the speakers applies.
pub struct Tap {
    client: IAudioClient,
    capture: IAudioCaptureClient,
    event: Event,
}

impl Tap {
    pub fn open(heard: Heard) -> Result<Self> {
        com();
        let (pid, mode) = match heard {
            Heard::Only(pid) => (pid, PROCESS_LOOPBACK_MODE_INCLUDE_TARGET_PROCESS_TREE),
            Heard::AllExcept(pid) => (pid, PROCESS_LOOPBACK_MODE_EXCLUDE_TARGET_PROCESS_TREE),
        };
        let mut wish = AUDIOCLIENT_ACTIVATION_PARAMS {
            ActivationType: AUDIOCLIENT_ACTIVATION_TYPE_PROCESS_LOOPBACK,
            Anonymous: AUDIOCLIENT_ACTIVATION_PARAMS_0 {
                ProcessLoopbackParams: AUDIOCLIENT_PROCESS_LOOPBACK_PARAMS { TargetProcessId: pid, ProcessLoopbackMode: mode },
            },
        };
        // Never dropped, because that would free `wish` as if Windows had allocated it.
        let mut wrapped = ManuallyDrop::new(PROPVARIANT::default());
        let (done, finished) = channel();
        unsafe {
            let inner = &mut *wrapped.Anonymous.Anonymous;
            inner.vt = VT_BLOB;
            inner.Anonymous.blob = BLOB { cbSize: size_of_val(&wish) as u32, pBlobData: &mut wish as *mut _ as *mut u8 };
            let handler: IActivateAudioInterfaceCompletionHandler = Activated(done).into();
            let activation = ActivateAudioInterfaceAsync(
                VIRTUAL_AUDIO_DEVICE_PROCESS_LOOPBACK,
                &IAudioClient::IID,
                Some(&*wrapped),
                &handler,
            )?;
            finished.recv_timeout(Duration::from_secs(5)).context("Windows did not open the sound of other programs")?;
            let (mut result, mut made) = (Default::default(), None);
            activation.GetActivateResult(&mut result, &mut made)?;
            result.ok()?;
            let client: IAudioClient = made.context("no audio client")?.cast()?;
            let flags = AUDCLNT_STREAMFLAGS_LOOPBACK | AUDCLNT_STREAMFLAGS_EVENTCALLBACK;
            client.Initialize(AUDCLNT_SHAREMODE_SHARED, flags, 200_000, 0, &format(), None)?;
            let event = Event::new()?;
            client.SetEventHandle(event.0)?;
            let capture = client.GetService()?;
            client.Start()?;
            Ok(Self { client, capture, event })
        }
    }

    /// Waits a moment for sound. `take` gets each piece with the time it began, in microseconds of
    /// the clock that telemetry uses.
    pub fn read(&self, take: impl FnMut(i64, &[Sample])) -> Result<()> {
        self.event.wait(Duration::from_millis(100));
        self.read_now(take)
    }

    /// The same, but takes only what is there already.
    pub fn read_now(&self, mut take: impl FnMut(i64, &[Sample])) -> Result<()> {
        unsafe {
            while self.capture.GetNextPacketSize()? > 0 {
                let (mut data, mut count, mut flags, mut time) = (std::ptr::null_mut(), 0, 0, 0);
                self.capture.GetBuffer(&mut data, &mut count, &mut flags, None, Some(&mut time))?;
                if flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0 || data.is_null() {
                    take(time as i64 / 10, &vec![[0.0; 2]; count as usize]);
                } else {
                    take(time as i64 / 10, std::slice::from_raw_parts(data as *const Sample, count as usize));
                }
                self.capture.ReleaseBuffer(count)?;
            }
        }
        Ok(())
    }
}

impl Drop for Tap {
    fn drop(&mut self) {
        unsafe { _ = self.client.Stop() };
    }
}

#[implement(IActivateAudioInterfaceCompletionHandler)]
struct Activated(Sender<()>);

impl IActivateAudioInterfaceCompletionHandler_Impl for Activated_Impl {
    fn ActivateCompleted(&self, _: Ref<IActivateAudioInterfaceAsyncOperation>) -> windows::core::Result<()> {
        _ = self.0.send(());
        Ok(())
    }
}

/// How many of the following there are.
static SPEAKERS: AtomicU32 = AtomicU32::new(0);

/// Whether this program may be playing something.
pub fn is_playing() -> bool {
    SPEAKERS.load(Relaxed) > 0
}

/// Plays on the default output device.
pub struct Speaker {
    client: IAudioClient,
    render: IAudioRenderClient,
    clock: IAudioClock,
    clock_rate: u64,
    event: Event,
    /// Most samples to have waiting.
    size: u32,
    written: u64,
    device: String,
}

impl Speaker {
    pub fn open() -> Result<Self> {
        com();
        unsafe {
            let (device, name) = default_device()?;
            let client: IAudioClient = device.Activate(CLSCTX_ALL, None)?;
            let flags =
                AUDCLNT_STREAMFLAGS_EVENTCALLBACK | AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY;
            client.Initialize(AUDCLNT_SHAREMODE_SHARED, flags, 0, 0, &format(), None)?;
            let event = Event::new()?;
            client.SetEventHandle(event.0)?;
            let (render, clock): (_, IAudioClock) = (client.GetService()?, client.GetService()?);
            // The 10 ms that Windows takes at a time, and 3 in case we wake up late. More would only
            // add delay.
            let size = client.GetBufferSize()?.min(RATE * 13 / 1000);
            let clock_rate = clock.GetFrequency()?;
            ensure!(clock_rate > 0, "the speakers have no clock");
            client.Start()?;
            SPEAKERS.fetch_add(1, Relaxed);
            Ok(Self { client, render, clock, clock_rate, event, size, written: 0, device: name })
        }
    }

    /// False once Windows has another default device.
    pub fn current(&self) -> bool {
        default_device().is_ok_and(|(_, name)| name == self.device)
    }

    /// Waits until there may be room.
    pub fn wait(&self) {
        self.event.wait(Duration::from_millis(100));
    }

    /// Has `fill` make samples for the room there is. It is told when the first of them
    /// will be heard, in microseconds of the clock that telemetry uses.
    pub fn play(&mut self, now: impl Fn() -> i64, fill: impl FnOnce(i64, &mut [Sample])) -> Result<()> {
        unsafe {
            let room = self.size.saturating_sub(self.client.GetCurrentPadding()?);
            if room == 0 {
                return Ok(());
            }
            let (mut position, mut at) = (0, 0);
            self.clock.GetPosition(&mut position, Some(&mut at))?;
            let written = self.written as f64 / RATE as f64;
            let played = position as f64 / self.clock_rate as f64;
            // Before the device starts there is no position to go by.
            let from = if position == 0 { now() } else { at as i64 / 10 };
            let heard = from + ((written - played).max(0.0) * 1e6) as i64;
            let data = self.render.GetBuffer(room)?;
            fill(heard, std::slice::from_raw_parts_mut(data as *mut Sample, room as usize));
            self.render.ReleaseBuffer(room, 0)?;
            self.written += room as u64;
        }
        Ok(())
    }
}

impl Drop for Speaker {
    fn drop(&mut self) {
        SPEAKERS.fetch_sub(1, Relaxed);
        unsafe { _ = self.client.Stop() };
    }
}

fn default_device() -> Result<(IMMDevice, String)> {
    com();
    unsafe {
        let devices: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        let device = devices.GetDefaultAudioEndpoint(eRender, eConsole)?;
        let id = device.GetId()?;
        let name = id.to_string();
        CoTaskMemFree(Some(id.0 as _));
        Ok((device, name?))
    }
}

/// A program by the names that its file can have, in small letters.
pub type App = &'static [&'static str];

pub const DISCORD: App = &["discord.exe", "discordptb.exe", "discordcanary.exe", "vesktop.exe"];

/// The process that started all others of a program, if it runs.
pub fn root_of(app: App) -> Option<u32> {
    let mut found = Vec::new();
    unsafe {
        let list = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0).ok()?;
        let mut entry = PROCESSENTRY32W { dwSize: size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        let mut more = Process32FirstW(list, &mut entry);
        while more.is_ok() {
            let end = entry.szExeFile.iter().position(|c| *c == 0).unwrap_or(0);
            let name = String::from_utf16_lossy(&entry.szExeFile[..end]).to_lowercase();
            if app.contains(&name.as_str()) {
                found.push((entry.th32ProcessID, entry.th32ParentProcessID));
            }
            more = Process32NextW(list, &mut entry);
        }
        _ = CloseHandle(list);
    }
    found.iter().find(|(_, parent)| !found.iter().any(|(pid, _)| pid == parent)).map(|(pid, _)| *pid)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_program_is_found_by_its_name() {
        // While a sound test plays a tone, there is one of these that somebody else has started.
        let _turn = crate::sound::tests::my_turn();
        let me = std::env::current_exe().unwrap().file_name().unwrap().to_string_lossy().to_lowercase();
        let app: App = vec!["no such program.exe", me.leak()].leak();
        // Another test starts more of these below this one.
        assert_eq!(root_of(app), Some(std::process::id()));
        assert_eq!(root_of(&["no such program.exe"]), None);
        assert_eq!(root_of(&[]), None);
    }
}
