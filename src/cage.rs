//! Decoding in a process that can reach neither the user's files nor the network, for video from people one
//! does not fully trust. It gets packets through a pipe, and puts pictures into textures that this process made.
//!
//! What it does not stop: the locked-up process still talks to the graphics driver, which is part of Windows.
//! Like every such process, it can read what Windows opens to all of them: Windows itself, installed programs
//! and much of the user's registry.
use crate::audio::Sample;
use crate::codec::{self, Coding, Decoded, Decoder, Engine, Packet, SoundDecoder};
use crate::gpu::{Gpu, texture_desc};
use crate::sound::PIECE;
use anyhow::{Context, Result, anyhow, bail, ensure};
use std::ffi::c_void;
use std::io::{PipeReader, PipeWriter, Read, Write};
use std::mem::size_of;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_NV12;
use windows::Win32::Graphics::Dxgi::*;
use windows::Win32::Security::Authorization::*;
use windows::Win32::Security::Isolation::*;
use windows::Win32::Security::*;
use windows::Win32::Storage::FileSystem::{FILE_GENERIC_EXECUTE, FILE_GENERIC_READ};
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::System::JobObjects::*;
use windows::Win32::System::Threading::*;
use windows::core::{HSTRING, Interface, PCWSTR, PWSTR, Param, w};

/// Tells a new process that it is the one in the cage: what to decode, and its two pipes.
const TASK: &str = "BEAM_CAGE";

/// A process without any rights of its own, and the pipes to it. It ends when this is dropped.
pub struct Cage {
    say: PipeWriter,
    hear: PipeReader,
    process: OwnedHandle,
    job: Arc<Job>,
    /// For the next answer.
    patience: Duration,
    /// It ended, or we ended it.
    gone: bool,
}

/// Windows ends the process with the last handle to this, so also when we crash.
struct Job {
    handle: OwnedHandle,
    /// How long the process still has to answer, in rounds of the watch.
    left: Mutex<Option<u32>>,
}

const ROUND: Duration = Duration::from_millis(200);

/// Starting takes a while on a slow or busy PC.
const TO_START: Duration = Duration::from_secs(20);
/// Someone who took over the process could make us wait forever, while the video piles up.
const TO_ANSWER: Duration = Duration::from_secs(5);

/// Ends the process when it does not answer in time, which also ends our waiting for it. It counts by itself,
/// because a clock goes on while the PC sleeps.
fn watch_over(job: &Arc<Job>) {
    let job = Arc::downgrade(job);
    std::thread::spawn(move || {
        while let Some(job) = job.upgrade() {
            if let Some(left) = &mut *job.left.lock().unwrap() {
                if *left == 0 {
                    unsafe { _ = TerminateJobObject(HANDLE(job.handle.as_raw_handle()), 1) };
                    return;
                }
                *left -= 1;
            }
            drop(job);
            std::thread::sleep(ROUND);
        }
    });
}

/// Only one of all beams of this user has it at a time.
struct Turn(OwnedHandle);

impl Turn {
    fn take() -> Result<Self> {
        unsafe {
            let mutex = OwnedHandle::from_raw_handle(CreateMutexW(None, false, w!(r"Local\beam cage"))?.0);
            // Whoever had it may have crashed, which does no harm here.
            let got = WaitForSingleObject(HANDLE(mutex.as_raw_handle()), 20_000);
            ensure!(got == WAIT_OBJECT_0 || got == WAIT_ABANDONED, "another beam has been starting one for too long");
            Ok(Self(mutex))
        }
    }
}

impl Drop for Turn {
    fn drop(&mut self) {
        unsafe { _ = ReleaseMutex(HANDLE(self.0.as_raw_handle())) };
    }
}

struct Sid(PSID);

impl Drop for Sid {
    fn drop(&mut self) {
        unsafe { _ = FreeSid(self.0) };
    }
}

static READY: Mutex<Vec<(String, Cage)>> = Mutex::new(Vec::new());

/// The task of decoding video with one of the engines.
fn video(engine: Engine) -> String {
    format!("video {}", engine.name())
}

/// One for each task, started ahead of time. Those that nobody took end with this.
pub struct Ready;

impl Ready {
    /// Windows can look at a new program for two seconds before it lets it start another. That should not happen
    /// while someone looks at a black window.
    pub fn start() -> Result<Self> {
        let ready = Self;
        for task in ["sound".into(), video(Engine::chosen())] {
            let cage = Cage::start(&task)?;
            READY.lock().unwrap().push((task, cage));
        }
        Ok(ready)
    }
}

impl Drop for Ready {
    fn drop(&mut self) {
        READY.lock().unwrap().clear();
    }
}

impl Cage {
    pub fn start(task: &str) -> Result<Self> {
        let mut ready = READY.lock().unwrap();
        if let Some(at) = ready.iter().position(|(what, _)| *what == task) {
            return Ok(ready.swap_remove(at).1);
        }
        drop(ready);
        Self::try_start(task).context("could not start the locked-down decoder")
    }

    fn try_start(task: &str) -> Result<Self> {
        // Two at once would change the same rights, and Windows gets confused by that.
        let turn = Turn::take()?;
        let sid = profile()?;
        no_writing(&sid).context("cannot keep it from writing files")?;
        for file in program()? {
            allow_reading(&file, sid.0).with_context(|| format!("cannot change who may read {}", file.display()))?;
        }
        let (their_ear, say) = std::io::pipe()?;
        let (hear, their_mouth) = std::io::pipe()?;
        let pipes = [HANDLE(their_ear.as_raw_handle()), HANDLE(their_mouth.as_raw_handle())];
        for pipe in pipes {
            unsafe { SetHandleInformation(pipe, HANDLE_FLAG_INHERIT.0, HANDLE_FLAG_INHERIT)? };
        }
        let job = job()?;
        let task = format!("{task} {} {}", pipes[0].0 as usize, pipes[1].0 as usize);
        let process = unsafe { spawn(sid.0, &pipes, HANDLE(job.as_raw_handle()), &task)? };
        drop(turn);
        let job = Arc::new(Job { handle: job, left: Mutex::default() });
        watch_over(&job);
        let cage = Self { say, hear, process, job, patience: TO_START, gone: false };
        // Better no picture than one from a process that is not locked up.
        cage.is_locked()?;
        Ok(cage)
    }

    fn is_locked(&self) -> Result<()> {
        unsafe {
            let mut token = HANDLE::default();
            OpenProcessToken(HANDLE(self.process.as_raw_handle()), TOKEN_QUERY, &mut token)?;
            let token = OwnedHandle::from_raw_handle(token.0);
            let (token, mut yes, mut size) = (HANDLE(token.as_raw_handle()), 0u32, 0);
            GetTokenInformation(token, TokenIsAppContainer, Some(&mut yes as *mut _ as _), 4, &mut size)?;
            // Room for the count and a few entries. More would not fit, and that is an error too.
            let mut capabilities = [0u64; 16];
            let room = size_of_val(&capabilities) as u32;
            GetTokenInformation(token, TokenCapabilities, Some(capabilities.as_mut_ptr() as _), room, &mut size)?;
            let count = (*(capabilities.as_ptr() as *const TOKEN_GROUPS)).GroupCount;
            ensure!(yes != 0 && count == 0, "Windows did not lock it down");
            Ok(())
        }
    }

    /// Makes one of our handles valid in there.
    fn lend(&self, handle: HANDLE) -> Result<u64> {
        let mut theirs = HANDLE::default();
        unsafe {
            let (us, them) = (GetCurrentProcess(), HANDLE(self.process.as_raw_handle()));
            DuplicateHandle(us, handle, them, &mut theirs, 0, false, DUPLICATE_SAME_ACCESS).context("cannot lend a texture")?;
        }
        Ok(theirs.0 as u64)
    }

    /// `more` is filled when the answer is that it is done.
    fn ask(&mut self, question: &[&[u8]], more: &mut [u8]) -> Result<u8> {
        *self.job.left.lock().unwrap() = Some(self.patience.div_duration_f32(ROUND) as u32);
        let answer = self.talk(question, more);
        *self.job.left.lock().unwrap() = None;
        self.patience = TO_ANSWER;
        self.gone = answer.is_err();
        let (answer, why) = answer.context("the locked-down decoder is gone")?;
        if answer == ERROR {
            // It ends up on a terminal, which obeys some characters. And it should not pass for our own words.
            let why: String = String::from_utf8_lossy(&why).chars().filter(|c| !c.is_control()).collect();
            bail!("the locked-down decoder says: {why}");
        }
        Ok(answer)
    }

    fn talk(&mut self, question: &[&[u8]], more: &mut [u8]) -> std::io::Result<(u8, Vec<u8>)> {
        for part in question {
            self.say.write_all(part)?;
        }
        let ([mut answer], mut why) = ([0], Vec::new());
        self.hear.read_exact(std::slice::from_mut(&mut answer))?;
        if answer == DONE {
            self.hear.read_exact(more)?;
        } else if answer == ERROR {
            let mut length = [0];
            self.hear.read_exact(&mut length)?;
            why.resize(length[0] as usize, 0);
            self.hear.read_exact(&mut why)?;
        }
        Ok((answer, why))
    }
}

const NAME: PCWSTR = w!("beam.decoder");

/// Windows only starts such processes for a profile that it knows. It has no rights, and an empty folder in
/// `%LOCALAPPDATA%\Packages`. It is made once for each user.
fn profile() -> Result<Sid> {
    let about = w!("Decodes video for beam, without access to files or the network");
    let make = || unsafe { CreateAppContainerProfile(NAME, w!("beam decoder"), about, None) };
    match make() {
        Err(e) if e.code() == ERROR_ALREADY_EXISTS.to_hresult() => {
            let sid = Sid(unsafe { DeriveAppContainerSidFromAppContainerName(NAME)? });
            let whole = own_folder(&sid)?.exists() && own_keys(&sid)?.iter().all(|k| rights(k, SE_REGISTRY_KEY, sid.0).is_ok());
            if whole {
                return Ok(sid);
            }
            // Someone cleaned up. Windows would make what is missing on its own, but open for writing.
            unsafe { DeleteAppContainerProfile(NAME)? };
            Ok(Sid(make()?))
        }
        made => Ok(Sid(made?)),
    }
}

fn text_of(sid: &Sid) -> Result<String> {
    unsafe {
        let mut text = PWSTR::null();
        ConvertSidToStringSidW(sid.0, &mut text)?;
        let copy = text.to_string();
        _ = LocalFree(Some(HLOCAL(text.0 as _)));
        Ok(copy?)
    }
}

/// The registry keys where Windows lets such a process write, unless we say otherwise. Each has rights of its
/// own, so one does not follow from the other.
fn own_keys(sid: &Sid) -> Result<[HSTRING; 3]> {
    let all = r"CURRENT_USER\Software\Classes\Local Settings\Software\Microsoft\Windows\CurrentVersion\AppContainer";
    let mapping = format!(r"{all}\Mappings\{}\Children", text_of(sid)?);
    Ok([format!(r"{all}\Storage\beam.decoder"), format!(r"{all}\Storage\beam.decoder\Children"), mapping].map(HSTRING::from))
}

/// The folder where Windows lets it write.
fn own_folder(sid: &Sid) -> Result<PathBuf> {
    unsafe {
        let path = GetAppContainerFolderPath(&HSTRING::from(text_of(sid)?))?;
        let folder = path.to_string();
        CoTaskMemFree(Some(path.0 as _));
        Ok(folder?.into())
    }
}

/// The profile's own folder and registry keys would let it fill the disk, or leave something behind for the
/// decoder of the next share. It needs neither.
fn no_writing(sid: &Sid) -> Result<()> {
    let folder = wide(&own_folder(sid)?);
    let read = (FILE_GENERIC_READ | FILE_GENERIC_EXECUTE).0;
    set_rights(PCWSTR(folder.as_ptr()), SE_FILE_OBJECT, sid.0, read, SUB_CONTAINERS_AND_OBJECTS_INHERIT)?;
    for key in own_keys(sid)? {
        set_rights(&key, SE_REGISTRY_KEY, sid.0, KEY_READ, SUB_CONTAINERS_AND_OBJECTS_INHERIT)?;
    }
    Ok(())
}

const KEY_READ: u32 = 0x20019;

const TEXTURES: u8 = b'T';
const PACKET: u8 = b'P';
/// A piece of sound, for one of two decoders. Each needs all pieces of what it decodes, one after the other.
const SOUND: u8 = b'S';
/// The answers.
const DONE: u8 = b'D';
const NOTHING: u8 = b'N';
const ERROR: u8 = b'E';

/// Whatever the caged process has to read to start: this program, FFmpeg and GStreamer.
fn program() -> Result<Vec<PathBuf>> {
    let folder = codec::folder()?;
    let libraries = codec::LIBRARIES.split(';').map(|name| folder.join(name));
    Ok(std::iter::once(std::env::current_exe()?).chain(libraries).collect())
}

fn wide(path: &Path) -> Vec<u16> {
    path.as_os_str().encode_wide().chain([0]).collect()
}

/// Programs without rights may not even read the folder where someone unpacked beam. This adds a right to
/// read these files, for the decoder only.
fn allow_reading(file: &Path, sid: PSID) -> Result<()> {
    let name = wide(file);
    let name = PCWSTR(name.as_ptr());
    let needed = (FILE_GENERIC_READ | FILE_GENERIC_EXECUTE).0;
    // Everyone of its kind may read installed programs, and there we could not change anything.
    let mut everyone = [0u64; 9];
    let everyone_sid = PSID(everyone.as_mut_ptr() as _);
    unsafe { CreateWellKnownSid(WinBuiltinAnyPackageSid, None, Some(everyone_sid), &mut (size_of_val(&everyone) as u32))? };
    for sid in [sid, everyone_sid] {
        if rights(name, SE_FILE_OBJECT, sid)? & needed == needed {
            return Ok(());
        }
    }
    set_rights(name, SE_FILE_OBJECT, sid, needed, NO_INHERITANCE)
}

fn trustee(sid: PSID) -> TRUSTEE_W {
    TRUSTEE_W { TrusteeForm: TRUSTEE_IS_SID, TrusteeType: TRUSTEE_IS_USER, ptstrName: PWSTR(sid.0 as _), ..Default::default() }
}

/// Calls back with the list of who may do what.
fn with_list<T>(name: PCWSTR, kind: SE_OBJECT_TYPE, then: impl FnOnce(*mut ACL) -> Result<T>) -> Result<T> {
    unsafe {
        let (mut list, mut all) = (std::ptr::null_mut(), PSECURITY_DESCRIPTOR::default());
        GetNamedSecurityInfoW(name, kind, DACL_SECURITY_INFORMATION, None, None, Some(&mut list), None, &mut all).ok()?;
        let result = then(list);
        _ = LocalFree(Some(HLOCAL(all.0)));
        result
    }
}

/// What it may do by itself, without the groups it is in.
fn rights(name: impl Param<PCWSTR>, kind: SE_OBJECT_TYPE, sid: PSID) -> Result<u32> {
    with_list(unsafe { name.param().abi() }, kind, |list| {
        let mut has = 0;
        let known = unsafe { GetEffectiveRightsFromAclW(list, &trustee(sid), &mut has) };
        Ok(if known.is_ok() { has } else { 0 })
    })
}

/// From then on, it has these rights by itself, and no others.
fn set_rights(name: impl Param<PCWSTR>, kind: SE_OBJECT_TYPE, sid: PSID, rights: u32, inherit: ACE_FLAGS) -> Result<()> {
    let name = unsafe { name.param().abi() };
    with_list(name, kind, |old| unsafe {
        let entry = EXPLICIT_ACCESS_W {
            grfAccessPermissions: rights,
            grfAccessMode: SET_ACCESS,
            grfInheritance: inherit,
            Trustee: trustee(sid),
        };
        let mut new = std::ptr::null_mut();
        SetEntriesInAclW(Some(&[entry]), Some(old), &mut new).ok()?;
        let set = SetNamedSecurityInfoW(name, kind, DACL_SECURITY_INFORMATION, None, None, Some(new), None);
        _ = LocalFree(Some(HLOCAL(new as _)));
        Ok(set.ok()?)
    })
}

/// Ends the process with us, and keeps it from starting others, taking all memory, or using the clipboard and
/// the windows of other programs.
fn job() -> Result<OwnedHandle> {
    unsafe {
        let job = OwnedHandle::from_raw_handle(CreateJobObjectW(None, None)?.0);
        let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        limits.BasicLimitInformation.LimitFlags =
            JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE | JOB_OBJECT_LIMIT_ACTIVE_PROCESS | JOB_OBJECT_LIMIT_PROCESS_MEMORY;
        limits.BasicLimitInformation.ActiveProcessLimit = 1;
        limits.ProcessMemoryLimit = 4 << 30;
        let size = size_of_val(&limits) as u32;
        let handle = HANDLE(job.as_raw_handle());
        SetInformationJobObject(handle, JobObjectExtendedLimitInformation, &limits as *const _ as _, size)?;
        let limits = JOBOBJECT_BASIC_UI_RESTRICTIONS {
            UIRestrictionsClass: JOB_OBJECT_UILIMIT_HANDLES
                | JOB_OBJECT_UILIMIT_READCLIPBOARD
                | JOB_OBJECT_UILIMIT_WRITECLIPBOARD
                | JOB_OBJECT_UILIMIT_GLOBALATOMS
                | JOB_OBJECT_UILIMIT_SYSTEMPARAMETERS
                | JOB_OBJECT_UILIMIT_DISPLAYSETTINGS
                | JOB_OBJECT_UILIMIT_DESKTOP
                | JOB_OBJECT_UILIMIT_EXITWINDOWS,
        };
        let size = size_of_val(&limits) as u32;
        SetInformationJobObject(handle, JobObjectBasicUIRestrictions, &limits as *const _ as _, size)?;
        Ok(job)
    }
}

unsafe fn spawn(sid: PSID, pipes: &[HANDLE; 2], job: HANDLE, task: &str) -> Result<OwnedHandle> {
    let exe = wide(&std::env::current_exe()?);
    // The tests are a program of their own, which finds its way to `child` like this.
    let arguments = if cfg!(test) { " --exact --ignored cage::tests::in_the_cage" } else { "" };
    let mut command: Vec<u16> = format!("beam{arguments}\0").encode_utf16().collect();
    let system = std::env::var("SystemRoot").context("no Windows folder")?;
    // Nothing about the user. In alphabetical order, as Windows wants it.
    // It replaces LOCALAPPDATA with the empty folder of the profile, but insists that there is one.
    let mut around = format!("{TASK}={task}\0LOCALAPPDATA={system}\0");
    if cfg!(test) {
        around += &format!("PATH={}\0", env!("OUT_DIR"));
    }
    around += &format!("SystemRoot={system}\0\0");
    let around: Vec<u16> = around.encode_utf16().collect();
    let capabilities = SECURITY_CAPABILITIES { AppContainerSid: sid, ..Default::default() };
    let no_children = 1u32; // PROCESS_CREATION_CHILD_PROCESS_RESTRICTED
    let jobs = [job];
    unsafe {
        let mut size = 0;
        _ = InitializeProcThreadAttributeList(None, 4, None, &mut size);
        let mut room = vec![0usize; size.div_ceil(size_of::<usize>())];
        let list = LPPROC_THREAD_ATTRIBUTE_LIST(room.as_mut_ptr() as _);
        InitializeProcThreadAttributeList(Some(list), 4, None, &mut size)?;
        let set = |what: u32, value: *const c_void, size| {
            UpdateProcThreadAttribute(list, 0, what as usize, Some(value), size, None, None)
        };
        let made = (|| {
            set(PROC_THREAD_ATTRIBUTE_SECURITY_CAPABILITIES, &capabilities as *const _ as _, size_of_val(&capabilities))?;
            set(PROC_THREAD_ATTRIBUTE_HANDLE_LIST, pipes.as_ptr() as _, size_of_val(pipes))?;
            set(PROC_THREAD_ATTRIBUTE_CHILD_PROCESS_POLICY, &no_children as *const _ as _, 4)?;
            set(PROC_THREAD_ATTRIBUTE_JOB_LIST, jobs.as_ptr() as _, size_of_val(&jobs))?;
            let mut start = STARTUPINFOEXW { lpAttributeList: list, ..Default::default() };
            start.StartupInfo.cb = size_of::<STARTUPINFOEXW>() as u32;
            let mut made = PROCESS_INFORMATION::default();
            CreateProcessW(
                PCWSTR(exe.as_ptr()),
                Some(PWSTR(command.as_mut_ptr())),
                None,
                None,
                true,
                EXTENDED_STARTUPINFO_PRESENT | CREATE_UNICODE_ENVIRONMENT | DETACHED_PROCESS,
                Some(around.as_ptr() as _),
                &HSTRING::from(&system),
                &start.StartupInfo,
                &mut made,
            )?;
            _ = CloseHandle(made.hThread);
            Ok(OwnedHandle::from_raw_handle(made.hProcess.0))
        })();
        DeleteProcThreadAttributeList(list);
        made
    }
}

/// Decodes video in a cage.
pub struct CagedDecoder {
    cage: Cage,
    gpu: Gpu,
    pool: Option<Arc<Pool>>,
}

/// Textures that both processes can use. Each belongs to one side at a time, by its lock. Someone who took over
/// the other side could ignore that and change a picture at any time, so it may only be shown, never relied on.
struct Pool {
    size: (u32, u32),
    slots: Vec<(ID3D11Texture2D, IDXGIKeyedMutex)>,
    free: Mutex<Vec<usize>>,
}
unsafe impl Send for Pool {}
unsafe impl Sync for Pool {}

/// Who may use a texture.
const THEIRS: u64 = 0;
const OURS: u64 = 1;
/// One on the screen, one waiting, one being decoded, and some to spare.
const SLOTS: usize = 5;
/// For the other side to be done with a texture. It never takes long, unless something is wrong.
const PATIENCE_MS: u32 = 1000;

fn even((width, height): (u32, u32)) -> (u32, u32) {
    (width.next_multiple_of(2), height.next_multiple_of(2))
}

impl CagedDecoder {
    pub fn new(engine: Engine, gpu: &Gpu) -> Result<Self> {
        Ok(Self { cage: Cage::start(&video(engine))?, gpu: gpu.clone(), pool: None })
    }

    /// Makes the textures for a size, and lends them.
    fn pool(&mut self, size: (u32, u32)) -> Result<Arc<Pool>> {
        if let Some(pool) = self.pool.as_ref().filter(|p| p.size == size) {
            return Ok(pool.clone());
        }
        let (width, height) = even(size);
        ensure!((2..=8192).contains(&width) && (2..=8192).contains(&height), "a picture of {width}x{height}");
        let desc = D3D11_TEXTURE2D_DESC {
            MiscFlags: (D3D11_RESOURCE_MISC_SHARED_KEYEDMUTEX | D3D11_RESOURCE_MISC_SHARED_NTHANDLE).0 as u32,
            ..texture_desc(width, height, DXGI_FORMAT_NV12, D3D11_BIND_SHADER_RESOURCE)
        };
        let mut question = vec![TEXTURES];
        question.extend([width, height].iter().flat_map(|n| n.to_le_bytes()));
        let mut slots = Vec::new();
        for _ in 0..SLOTS {
            let texture = self.gpu.texture(&desc)?;
            let access = (DXGI_SHARED_RESOURCE_READ | DXGI_SHARED_RESOURCE_WRITE).0;
            unsafe {
                let handle =
                    texture.cast::<IDXGIResource1>()?.CreateSharedHandle(None, access, None).context("cannot share a texture")?;
                let handle = OwnedHandle::from_raw_handle(handle.0);
                question.extend(self.cage.lend(HANDLE(handle.as_raw_handle()))?.to_le_bytes());
            }
            slots.push((texture.clone(), texture.cast()?));
        }
        ensure!(self.cage.ask(&[&question], &mut [])? == DONE, "the locked-down decoder did not take the textures");
        let pool = Arc::new(Pool { size, slots, free: Mutex::new((0..SLOTS).collect()) });
        self.pool = Some(pool.clone());
        Ok(pool)
    }

    pub fn decode(&mut self, packet: &Packet) -> Result<Option<Box<dyn Decoded>>> {
        let pool = self.pool(packet.size)?;
        let slot = pool.free.lock().unwrap().pop().context("no free texture")?;
        let mut head = vec![PACKET, slot as u8, packet.key as u8, (packet.coding == Coding::Av1) as u8];
        for number in [packet.number, packet.size.0, packet.size.1, packet.data.len() as u32] {
            head.extend(number.to_le_bytes());
        }
        let answer = self.cage.ask(&[&head, &packet.data], &mut []);
        if !matches!(answer, Ok(DONE)) {
            pool.free.lock().unwrap().push(slot);
        }
        match answer? {
            DONE => {
                unsafe { acquire(&pool.slots[slot].1, OURS)? };
                Ok(Some(Box::new(Lent { pool, slot, number: packet.number })))
            }
            NOTHING => Ok(None),
            _ => bail!("the locked-down decoder makes no sense"),
        }
    }
}

/// Windows reports a timeout as a success of another kind.
unsafe fn acquire(lock: &IDXGIKeyedMutex, key: u64) -> Result<()> {
    let result = unsafe { (Interface::vtable(lock).AcquireSync)(lock.as_raw(), key, PATIENCE_MS) };
    ensure!(result == S_OK, "the locked-down decoder keeps a texture to itself");
    Ok(())
}

/// A picture in one of our textures. It goes back to the decoder afterwards.
struct Lent {
    pool: Arc<Pool>,
    slot: usize,
    number: u32,
}

impl Decoded for Lent {
    fn texture(&self) -> ID3D11Texture2D {
        self.pool.slots[self.slot].0.clone()
    }
    fn slice(&self) -> u32 {
        0
    }
    fn number(&self) -> u32 {
        self.number
    }
    fn size(&self) -> (u32, u32) {
        self.pool.size
    }
    fn pool(&self) -> usize {
        Arc::as_ptr(&self.pool) as usize
    }
}

impl Drop for Lent {
    fn drop(&mut self) {
        if unsafe { self.pool.slots[self.slot].1.ReleaseSync(THEIRS) }.is_ok() {
            self.pool.free.lock().unwrap().push(self.slot);
        }
    }
}

/// Decodes sound in a cage.
pub struct CagedSound {
    cage: Cage,
    /// How often it may still start anew.
    again: u32,
}

impl CagedSound {
    pub fn new() -> Result<Self> {
        Ok(Self { cage: Cage::start("sound")?, again: 10 })
    }

    pub fn decode(&mut self, data: &[u8]) -> Result<Vec<Sample>> {
        self.decode_with(0, data)
    }

    /// Two sounds that play at the same time need a decoder each.
    pub fn decode_with(&mut self, which: usize, data: &[u8]) -> Result<Vec<Sample>> {
        let mut bytes = vec![0; PIECE * size_of::<Sample>()];
        if self.cage.gone && self.again > 0 {
            self.again -= 1;
            self.cage = Cage::start("sound")?;
        }
        let answer = self.cage.ask(&[&[SOUND, which as u8], &(data.len() as u32).to_le_bytes(), data], &mut bytes)?;
        ensure!(answer == DONE, "the locked-down decoder makes no sense");
        let floats: Vec<f32> = bytes.as_chunks().0.iter().map(|b| f32::from_le_bytes(*b)).collect();
        // Anything else could hurt ears.
        Ok(floats.as_chunks().0.iter().map(|s| s.map(|v| if v.is_finite() { v.clamp(-1.0, 1.0) } else { 0.0 })).collect())
    }
}

/// Runs in the cage if this process was started for that, and does not come back then.
pub fn enter() {
    let Ok(task) = std::env::var(TASK) else { return };
    let end = child(&task);
    std::process::exit(end.is_err() as i32);
}

fn child(task: &str) -> Result<()> {
    let words: Vec<&str> = task.split(' ').collect();
    let [task @ .., ear, mouth] = &words[..] else { bail!("no pipes") };
    let pipe = |text: &str| -> Result<_> { Ok(text.parse::<usize>()? as *mut c_void) };
    let mut ear = unsafe { PipeReader::from_raw_handle(pipe(ear)?) };
    let mut mouth = unsafe { PipeWriter::from_raw_handle(pipe(mouth)?) };
    let mut answer = |result: Result<Vec<u8>>| match result {
        Ok(answer) => mouth.write_all(&answer),
        Err(e) => {
            let mut why = format!("{e:#}");
            why.truncate(why.floor_char_boundary(255));
            mouth.write_all(&[&[ERROR, why.len() as u8], why.as_bytes()].concat())
        }
    };
    match task[..] {
        ["video", engine] => {
            let engine = Engine::named(engine).context("no such engine")?;
            let mut video = None;
            // Whatever is wrong shows again with the first picture, and is told then.
            _ = Decoder::prepare(engine);
            loop {
                // The end of the pipe is the end of our work.
                let [what] = take(&mut ear)?;
                answer(match what {
                    TEXTURES => open_textures(engine, &mut video, &mut ear),
                    PACKET => decode(&mut video, &mut ear),
                    _ => bail!("not a question"),
                })?;
            }
        }
        ["sound"] => {
            let mut decoders = [SoundDecoder::new(), SoundDecoder::new()];
            loop {
                let [_, which] = take(&mut ear)?;
                let data = take_data(&mut ear)?;
                let samples = decoders[which as usize % 2].as_mut().map_err(|e| anyhow!("{e:#}")).and_then(|d| d.decode(&data));
                answer(samples.map(|s| [DONE].into_iter().chain(s.iter().flatten().flat_map(|v| v.to_le_bytes())).collect()))?;
            }
        }
        #[cfg(test)]
        ["mute"] => loop {
            std::thread::park()
        },
        #[cfg(test)]
        ["probe", ..] => Ok(answer(Ok(tests::probe(&task[1..])))?),
        _ => bail!("no task"),
    }
}

fn take<const N: usize>(from: &mut impl Read) -> Result<[u8; N]> {
    let mut bytes = [0; N];
    from.read_exact(&mut bytes)?;
    Ok(bytes)
}

fn take_data(from: &mut impl Read) -> Result<Vec<u8>> {
    let mut data = vec![0; u32::from_le_bytes(take(from)?) as usize];
    from.read_exact(&mut data)?;
    Ok(data)
}

struct Video {
    gpu: Gpu,
    decoder: Decoder,
    slots: Vec<(ID3D11Texture2D, IDXGIKeyedMutex)>,
    size: (u32, u32),
    /// How many pictures were handed over, and how many of them the GPU has finished.
    handed: u64,
    finished: ID3D11Fence,
}

/// How many pictures the GPU may work on at a time. Without a limit, an AMD laptop let 120 a second pile up, and its
/// screen got a new one only every 150 ms. With only one, it was too slow for them.
const AT_A_TIME: u64 = 2;

fn open_textures(engine: Engine, video: &mut Option<Video>, ear: &mut impl Read) -> Result<Vec<u8>> {
    let size = (u32::from_le_bytes(take(ear)?), u32::from_le_bytes(take(ear)?));
    let mut handles = Vec::new();
    for _ in 0..SLOTS {
        handles.push(unsafe { OwnedHandle::from_raw_handle(u64::from_le_bytes(take(ear)?) as usize as _) });
    }
    if video.is_none() {
        let gpu = Gpu::new().context("no GPU in the locked-down decoder")?;
        let mut finished = None;
        unsafe { gpu.device.cast::<ID3D11Device5>()?.CreateFence(0, D3D11_FENCE_FLAG_NONE, &mut finished)? };
        let finished = finished.context("no fence")?;
        *video = Some(Video { decoder: Decoder::to_copy_from(engine, &gpu), gpu, slots: Vec::new(), size, handed: 0, finished });
    }
    let video = video.as_mut().unwrap();
    let device: ID3D11Device1 = video.gpu.device.cast()?;
    (video.slots, video.size) = (Vec::new(), size);
    for handle in handles {
        let texture: ID3D11Texture2D =
            unsafe { device.OpenSharedResource1(HANDLE(handle.as_raw_handle())) }.context("cannot open a shared texture")?;
        video.slots.push((texture.clone(), texture.cast()?));
    }
    Ok(vec![DONE])
}

fn decode(video: &mut Option<Video>, ear: &mut impl Read) -> Result<Vec<u8>> {
    let [slot, key, av1] = take(ear)?;
    let mut number = || Ok::<_, anyhow::Error>(u32::from_le_bytes(take(ear)?));
    let (number, size) = (number()?, (number()?, number()?));
    let data = take_data(ear)?;
    let video = video.as_mut().context("no textures yet")?;
    let coding = if av1 != 0 { Coding::Av1 } else { Coding::Hevc };
    let packet = Packet {
        number,
        size,
        key: key != 0,
        coding,
        data: data.into(),
        after: 0,
        paused: false,
        away: false,
        full: false,
        made: 0,
        arrived: 0,
    };
    let Some(frame) = video.decoder.decode(&packet)? else { return Ok(vec![NOTHING]) };
    // Some encoders add a few lines, which nobody should see.
    let whole = frame.size().0 >= size.0 && frame.size().1 >= size.1;
    ensure!(whole && even(size) == video.size, "the picture has another size than announced");
    let (texture, lock) = video.slots.get(slot as usize).context("no such texture")?;
    unsafe {
        acquire(lock, THEIRS)?;
        let area = D3D11_BOX { right: video.size.0, bottom: video.size.1, back: 1, ..Default::default() };
        video.gpu.ctx.CopySubresourceRegion(texture, 0, 0, 0, 0, &frame.texture(), frame.slice(), Some(&area));
        lock.ReleaseSync(OURS)?;
        video.handed += 1;
        video.gpu.ctx.cast::<ID3D11DeviceContext4>()?.Signal(&video.finished, video.handed)?;
        video.gpu.ctx.Flush();
        // Without an event to set, this comes back once it is so.
        video.finished.SetEventOnCompletion((video.handed + 1).saturating_sub(AT_A_TIME), HANDLE::default())?;
    }
    Ok(vec![DONE])
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::{TcpListener, TcpStream, UdpSocket};
    use std::process::Command;
    use std::time::Instant;

    /// What the caged process runs when the tests start one. Does nothing otherwise.
    #[test]
    #[ignore = "a part of other tests"]
    fn in_the_cage() {
        enter();
    }

    /// Tries what a hijacked decoder would. Each answer is whether it worked.
    pub fn probe(what: &[&str]) -> Vec<u8> {
        let [read, write, own, address, parent] = what else { return Vec::new() };
        let unhex = |text: &str| {
            let bytes = (0..text.len() / 2).map(|i| u8::from_str_radix(&text[2 * i..][..2], 16).unwrap()).collect();
            String::from_utf8(bytes).unwrap()
        };
        let udp = || {
            let socket = UdpSocket::bind("0.0.0.0:0")?;
            socket.send_to(b"secret", address)
        };
        let opened = unsafe { OpenProcess(PROCESS_VM_READ, false, parent.parse().unwrap()) };
        [
            std::fs::read(unhex(read)).is_ok(),
            std::fs::write(unhex(write), "x").is_ok(),
            std::fs::write(unhex(own), "x").is_ok(),
            std::env::var("USERPROFILE").is_ok(),
            TcpStream::connect_timeout(&address.parse().unwrap(), std::time::Duration::from_secs(2)).is_ok(),
            udp().is_ok(),
            opened.is_ok(),
            Command::new("cmd").args(["/c", "exit"]).status().is_ok(),
        ]
        .map(u8::from)
        .into()
    }

    #[test]
    fn the_cage_holds() {
        let folder = std::env::temp_dir().join(format!("beam cage {}", rand::random::<u32>()));
        std::fs::create_dir(&folder).unwrap();
        let (secret, new) = (folder.join("secret"), folder.join("new"));
        std::fs::write(&secret, "secret").unwrap();
        // Both at an address of this PC in its network, because a cage always blocks 127.0.0.1.
        let near = crate::private::networks().first().map_or([127, 0, 0, 1].into(), |n| n.address.addr());
        // Windows keeps whole blocks of ports for itself, and not the same ones for both. Then the next port may do.
        let both = (0..5000).find_map(|_| {
            let tcp = TcpListener::bind((near, 0)).unwrap();
            UdpSocket::bind(tcp.local_addr().unwrap()).ok().map(|udp| (tcp, udp))
        });
        let (tcp, udp) = both.expect("no port is free for both");
        udp.set_nonblocking(true).unwrap();
        let hex = |p: &Path| crate::friends::to_hex(p.to_str().unwrap().as_bytes());
        // In the folder that Windows made for it.
        let turn = Turn::take().unwrap();
        let sid = profile().unwrap();
        drop(turn);
        let own = own_folder(&sid).unwrap().join(format!("Temp/{}", rand::random::<u32>()));
        let task = [hex(&secret), hex(&new), hex(&own), tcp.local_addr().unwrap().to_string(), std::process::id().to_string()];

        // Free, all of it works, so the questions make sense.
        let free = probe(&task.iter().map(String::as_str).collect::<Vec<_>>());
        assert_eq!(free, [1; 8]);
        let mut heard = [0; 16];
        assert_eq!(udp.recv(&mut heard).unwrap(), 6);
        std::fs::remove_file(&new).unwrap();
        std::fs::remove_file(&own).unwrap();

        let mut cage = Cage::start(&format!("probe {}", task.join(" "))).unwrap();
        let caged: [u8; 8] = take(&mut cage.hear).unwrap();
        assert_eq!(caged[..5], [0; 5], "read, write, write in its own folder, user, TCP");
        assert_eq!(caged[6..], [0; 2], "other processes, new ones");
        for key in own_keys(&sid).unwrap() {
            assert_eq!(rights(&key, SE_REGISTRY_KEY, sid.0).unwrap(), KEY_READ, "it may write in {key:?}");
        }
        // Windows may only drop what a socket sends, without an error.
        std::thread::sleep(std::time::Duration::from_millis(200));
        assert!(udp.recv(&mut heard).is_err(), "UDP came through");
        assert!(!new.exists() && !own.exists());
        std::fs::remove_dir_all(folder).unwrap();
    }

    /// Someone who took it over could try to hold us up.
    #[test]
    fn a_process_that_does_not_answer_is_ended() {
        let mut cage = Cage::start("mute").unwrap();
        cage.patience = Duration::from_millis(500);
        let begun = Instant::now();
        // More than fits into the pipe.
        assert!(cage.ask(&[&vec![0; 10 << 20]], &mut []).is_err());
        assert!(begun.elapsed() < Duration::from_secs(3));
    }

    #[test]
    fn sound_comes_back_after_its_decoder_ended() {
        let mut sound = CagedSound::new().unwrap();
        let answers = |sound: &mut CagedSound| sound.decode(&[1, 2, 3]).err().is_none_or(|e| e.to_string().contains("says"));
        assert!(answers(&mut sound));
        unsafe { TerminateJobObject(HANDLE(sound.cage.job.handle.as_raw_handle()), 1).unwrap() };
        assert!(!answers(&mut sound));
        assert!(answers(&mut sound));
    }

    #[test]
    fn the_caged_process_ends_with_its_cage() {
        let cage = Cage::start("sound").unwrap();
        let process = cage.process.try_clone().unwrap();
        let ended = |ms| unsafe { WaitForSingleObject(HANDLE(process.as_raw_handle()), ms) == WAIT_OBJECT_0 };
        let mut code = 0;
        let up = !ended(300);
        unsafe { _ = GetExitCodeProcess(HANDLE(process.as_raw_handle()), &mut code) };
        assert!(up, "it ended with {code:#x}");
        drop(cage);
        assert!(ended(3000));
    }
}
