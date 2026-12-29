//! Newer versions of beam: whether there is one, and the way from this one to it. GitHub is asked only if somebody
//! switched that on or clicked for it, and nothing is downloaded without a click.
//!
//! An update never leaves beam broken. Everything is downloaded, checked and unpacked next to the program first. Then a
//! copy of this beam puts one file after the other into place, each at once and the app itself last, starts the new one,
//! and puts everything back if that does not come up. A file is never missing, so a power cut in between leaves
//! something that starts, and offers the update again.
use crate::Broke;
use beam::release::{self, Release, Sum};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::os::windows::{ffi::OsStrExt, fs::OpenOptionsExt, process::CommandExt};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::ptr::{null, null_mut};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::{CloseHandle, ERROR_DISK_FULL, ERROR_HANDLE_DISK_FULL, ERROR_SHARING_VIOLATION};
use windows_sys::Win32::Networking::WinHttp::*;
use windows_sys::Win32::Storage::FileSystem::{MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH, MoveFileExW};
use windows_sys::Win32::System::SystemInformation::GetSystemDirectoryW;
use windows_sys::Win32::System::Threading::{CREATE_NO_WINDOW, OpenProcess, PROCESS_SYNCHRONIZE, WaitForSingleObject};
use windows_sys::core::w;

pub const HERE: &str = env!("CARGO_PKG_VERSION");

/// How many days ago this version was made. Less than 0 if nobody knows.
pub fn age() -> i32 {
    let made = env!("BEAM_MADE").parse().ok().map(Duration::from_secs);
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).ok();
    // A clock that is behind says nothing either.
    made.zip(now).and_then(|(made, now)| now.checked_sub(made)).map_or(-1, |old| (old.as_secs() / 86_400) as i32)
}

const RELEASES: &str = "https://github.com/BENBRIKMouad/beam/releases";
/// Where all of it happens, next to the program. Files can be moved from there at once, because it is the same disk.
const WORK: &str = ".beam-update";
const APP: &str = "beam-app.exe";
const COMMAND: &str = "beam.exe";
/// How long a program may take for its first start before the update goes on without that. It is about 3 seconds.
const FIRST_START: Duration = Duration::from_secs(15);
/// A folder is used by one of these at a time.
static TURN: Mutex<()> = Mutex::new(());

fn broken(error: io::Error) -> Broke {
    match error.raw_os_error().map(|code| code as u32) {
        Some(ERROR_DISK_FULL | ERROR_HANDLE_DISK_FULL) => Broke::Full,
        Some(ERROR_SHARING_VIOLATION) => Broke::InUse,
        _ => Broke::Folder,
    }
}

/// The newest version, if it is newer than this one. Its number comes with a signature too, so nobody can offer one that
/// does not exist, or an old one with a hole in it.
pub fn look() -> Result<Option<Release>, Broke> {
    let mut text = Vec::new();
    fetch(&format!("{RELEASES}/latest/download/beam-update.txt"), 4 << 10, &AtomicBool::new(false), &mut |piece| {
        text.extend(piece);
        Ok(())
    })?;
    let there = Release::read(&String::from_utf8_lossy(&text)).map_err(|_| Broke::Wrong)?;
    Ok(is_newer(&there).then_some(there))
}

fn is_newer(there: &Release) -> bool {
    release::version(HERE).is_some_and(|here| there.version > here)
}

/// Downloads a version, checks it, and unpacks it, all next to the program. `tell` hears how many percent are there.
pub fn get(release: &Release, stop: &AtomicBool, tell: impl FnMut(u32)) -> Result<(), Broke> {
    if !is_newer(release) {
        return Err(Broke::Wrong);
    }
    let number = release::write(release.version);
    let program = std::env::current_exe().map_err(broken)?;
    let folder = program.parent().filter(|_| program.file_name().is_some_and(|n| n == APP)).ok_or(Broke::Folder)?;
    let result = get_into(folder, release, &format!("{RELEASES}/download/v{number}/beam-app-{number}.zip"), stop, tell);
    if result.is_err() {
        _ = clear(folder);
    }
    result
}

fn get_into(folder: &Path, release: &Release, from: &str, stop: &AtomicBool, tell: impl FnMut(u32)) -> Result<(), Broke> {
    let _turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
    clear(folder).map_err(broken)?;
    // Somebody may use it in a terminal. It could not be replaced then.
    match OpenOptions::new().write(true).open(folder.join(COMMAND)) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(broken(error)),
        _ => {}
    }
    let work = folder.join(WORK);
    fs::create_dir(&work).map_err(broken)?;

    // What is there now, for the way back. The copy that does the rest runs from there, too. It is ready before the
    // download is, and has had its first start by then.
    let here = files_in(folder, "").map_err(broken)?;
    let keep = |wanted: &dyn Fn(&String) -> bool| {
        here.iter().filter(|n| wanted(n)).try_for_each(|n| copy(&folder.join(n), &work.join("old").join(n))).map_err(broken)
    };
    let runs = |name: &String| name == APP || is_library(name);
    let over = AtomicBool::new(false);
    let names = std::thread::scope(|beside| {
        let old = beside.spawn(|| {
            keep(&runs)?;
            start_once(&work.join("old").join(APP), &[stop, &over], FIRST_START)
        });
        let names = download(&work, release, from, stop, tell).and_then(|()| unpack(&work));
        over.store(names.is_err(), Relaxed);
        let old = old.join().unwrap_or(Err(Broke::Other));
        names.and_then(|names| old.map(|()| names))
    })?;
    if ![APP, COMMAND].iter().all(|need| names.iter().any(|n| n == need)) {
        return Err(Broke::Wrong);
    }
    for name in &names {
        // Only what is really on the disk may take the place of something that works.
        OpenOptions::new().write(true).open(work.join("new").join(name)).and_then(|f| f.sync_all()).map_err(broken)?;
    }
    _ = fs::remove_file(work.join("new.zip"));

    keep(&|name| names.contains(name) && !runs(name))?;
    start_once(&work.join("new").join(APP), &[stop], FIRST_START)
}

fn download(work: &Path, release: &Release, from: &str, stop: &AtomicBool, mut tell: impl FnMut(u32)) -> Result<(), Broke> {
    let mut file = File::create(work.join("new.zip")).map_err(broken)?;
    let (mut sum, mut before) = (Sum::default(), 0);
    fetch(from, release.size, stop, &mut |piece| {
        file.write_all(piece).map_err(broken)?;
        sum.add(piece);
        let now = (sum.size * 100 / release.size.max(1)) as u32;
        if now != before {
            tell(now);
            before = now;
        }
        Ok(())
    })?;
    if sum.size < release.size {
        return Err(Broke::Offline);
    }
    if sum.is(release) { Ok(()) } else { Err(Broke::Wrong) }
}

/// Starts a program out of sight, only to say its version. Windows takes seconds for the first start of a file that it
/// has not seen, but not for later ones, also after the file was moved. So nobody waits for that without a window. It is
/// only for speed: a program that fails or takes too long changes nothing here.
fn start_once(program: &Path, stops: &[&AtomicBool], patience: Duration) -> Result<(), Broke> {
    // Every version knows this one. It opens nothing and reads no settings.
    let mut start = Command::new(program);
    start.arg("--version").stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).creation_flags(CREATE_NO_WINDOW);
    if let Ok(mut child) = start.spawn() {
        see_off(&mut child, stops, patience);
    }
    if stops.iter().any(|stop| stop.load(Relaxed)) { Err(Broke::Stopped) } else { Ok(()) }
}

/// Waits for the end of a program, or ends it. One that still runs could not be replaced or deleted.
fn see_off(child: &mut Child, stops: &[&AtomicBool], patience: Duration) {
    let begun = Instant::now();
    while matches!(child.try_wait(), Ok(None)) {
        if begun.elapsed() >= patience || stops.iter().any(|stop| stop.load(Relaxed)) {
            _ = child.kill();
            _ = child.wait();
            return;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn is_library(name: &str) -> bool {
    beam::codec::LIBRARIES.split(';').any(|library| library.eq_ignore_ascii_case(name))
}

/// Whether a file may be in a version of beam. No path can lead out of the folder, and only two programs are known.
fn belongs(name: &str) -> bool {
    let picture = name.strip_prefix("assets/");
    let file = picture.unwrap_or(name);
    let plain = |c: char| c.is_ascii_alphanumeric() || " ._-".contains(c);
    let kind = file.rsplit_once('.').map_or("", |(_, kind)| kind);
    let fits = match picture {
        None => [APP, COMMAND, "LICENSE"].contains(&file) || ["dll", "txt", "md"].contains(&kind),
        Some(_) => ["png", "svg"].contains(&kind),
    };
    fits && file.len() < 100 && file.chars().all(plain) && !file.starts_with(['.', ' '])
}

/// Unpacks new.zip to "new", with the program for that which comes with Windows. The names are checked before.
fn unpack(work: &Path) -> Result<Vec<String>, Broke> {
    let mut system = [0; 260];
    let length = unsafe { GetSystemDirectoryW(system.as_mut_ptr(), system.len() as u32) } as usize;
    let tar = Path::new(&String::from_utf16_lossy(&system[..length.min(system.len())])).join("tar.exe");
    let run = |args: &[&str]| {
        let done = Command::new(&tar).args(args).current_dir(work).creation_flags(CREATE_NO_WINDOW).output().map_err(broken)?;
        if done.status.success() { Ok(done.stdout) } else { Err(Broke::Other) }
    };
    let list = String::from_utf8(run(&["-tf", "new.zip"])?).map_err(|_| Broke::Wrong)?;
    let names: Vec<String> = list.lines().filter(|n| *n != "assets/").map(String::from).collect();
    if names.is_empty() || !names.iter().all(|n| belongs(n)) {
        return Err(Broke::Wrong);
    }
    let new = work.join("new");
    fs::create_dir(&new).map_err(broken)?;
    // It fails when the disk is full, among others.
    run(&["-xf", "new.zip", "-C", "new"]).map_err(|_| Broke::Full)?;
    let mut there = files_in(&new, "").map_err(broken)?;
    there.extend(files_in(&new, "assets").unwrap_or_default());
    let mut wanted = names;
    there.sort();
    wanted.sort();
    if there == wanted { Ok(wanted) } else { Err(Broke::Wrong) }
}

/// The names of the files in a folder in there, with that folder in front.
fn files_in(place: &Path, folder: &str) -> io::Result<Vec<String>> {
    let mut names = Vec::new();
    for entry in fs::read_dir(place.join(folder))? {
        let entry = entry?;
        if entry.file_type()?.is_file() {
            let name = entry.file_name().to_string_lossy().into_owned();
            names.push(if folder.is_empty() { name } else { format!("{folder}/{name}") });
        }
    }
    Ok(names)
}

fn copy(from: &Path, to: &Path) -> io::Result<()> {
    fs::create_dir_all(to.parent().unwrap_or(to))?;
    fs::copy(from, to)?;
    OpenOptions::new().write(true).open(to)?.sync_all()
}

/// Puts a file in the place of another, at once. A virus scanner may hold on to one of them for a moment.
fn replace(from: &Path, to: &Path, patience: Duration) -> io::Result<()> {
    let wide = |path: &Path| path.as_os_str().encode_wide().chain([0]).collect::<Vec<u16>>();
    let begun = Instant::now();
    fs::create_dir_all(to.parent().unwrap_or(to))?;
    loop {
        let how = MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH;
        if unsafe { MoveFileExW(wide(from).as_ptr(), wide(to).as_ptr(), how) } != 0 {
            return Ok(());
        }
        let error = io::Error::last_os_error();
        if begun.elapsed() >= patience {
            return Err(error);
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// Takes away what an update has left, unless one is at work.
fn clear(folder: &Path) -> io::Result<()> {
    let work = folder.join(WORK);
    for file in [work.join("lock"), work] {
        let gone = if file.is_dir() { fs::remove_dir_all(&file) } else { fs::remove_file(&file) };
        gone.or_else(|e| if e.kind() == io::ErrorKind::NotFound { Ok(()) } else { Err(e) })?;
    }
    Ok(())
}

/// The same a little later, when the copy of beam that worked there has ended.
pub fn tidy() {
    std::thread::spawn(|| {
        let Some(folder) = std::env::current_exe().ok().and_then(|p| Some(p.parent()?.to_path_buf())) else { return };
        for _ in 0..60 {
            // A new update clears the place by itself.
            let Ok(_turn) = TURN.try_lock() else { return };
            if clear(&folder).is_ok() {
                return;
            }
            drop(_turn);
            std::thread::sleep(Duration::from_millis(500));
        }
    });
}

/// Starts the copy that puts the new version into place as soon as this program has ended.
pub fn hand_over() -> Result<(), Broke> {
    let program = std::env::current_exe().map_err(broken)?;
    let old = program.parent().ok_or(Broke::Folder)?.join(WORK).join("old");
    Command::new(old.join(APP)).args(["--swap", &std::process::id().to_string()]).current_dir(&old).spawn().map_err(broken)?;
    Ok(())
}

/// The new version is up, so there is no need for the old one any more.
pub fn fine() {
    if let Some(folder) = std::env::current_exe().ok().and_then(|p| Some(p.parent()?.to_path_buf())) {
        _ = fs::write(folder.join(WORK).join("fine"), "");
    }
}

/// What the copy does. `before` is the beam that started it.
pub fn swap(before: u32) {
    let Ok(program) = std::env::current_exe() else { return };
    let Some(work) = program.parent().and_then(Path::parent).filter(|w| w.file_name().is_some_and(|n| n == WORK)) else { return };
    let Some(folder) = work.parent() else { return };
    // For as long as this is open, nobody clears the place.
    let Ok(_lock) = OpenOptions::new().write(true).create(true).truncate(true).share_mode(0).open(work.join("lock")) else {
        return;
    };
    unsafe {
        let there = OpenProcess(PROCESS_SYNCHRONIZE, 0, before);
        if !there.is_null() {
            WaitForSingleObject(there, 30_000);
            CloseHandle(there);
        }
    }
    let start = |how: &str| Command::new(folder.join(APP)).arg(how).current_dir(folder).spawn();
    let up = put(work, folder, Duration::from_secs(15)).is_ok()
        && start("--updated").is_ok_and(|child| comes_up(child, &work.join("fine"), Duration::from_secs(60)));
    if up {
        // Libraries with another number in their name.
        let (old, new) = (files_in(&work.join("old"), "").unwrap_or_default(), list(work));
        old.iter().filter(|n| is_library(n) && !new.contains(n)).for_each(|n| _ = fs::remove_file(folder.join(n)));
    } else {
        back(work, folder, Duration::from_secs(15));
        _ = start("--not-updated");
    }
}

fn comes_up(mut child: Child, sign: &Path, patience: Duration) -> bool {
    let begun = Instant::now();
    while begun.elapsed() < patience {
        if sign.exists() {
            return true;
        }
        if !matches!(child.try_wait(), Ok(None)) {
            return false;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    _ = child.kill();
    _ = child.wait();
    false
}

/// What the new version has, as it was written down before the first file was moved.
fn list(work: &Path) -> Vec<String> {
    fs::read_to_string(work.join("list")).unwrap_or_default().lines().map(String::from).collect()
}

/// Libraries first and the app last. Every state in between is a beam that works: the old programs run with newer
/// libraries of the same name, and libraries with another name lie next to theirs.
fn put(work: &Path, folder: &Path, patience: Duration) -> io::Result<()> {
    let new = work.join("new");
    let mut names = files_in(&new, "")?;
    names.extend(files_in(&new, "assets").unwrap_or_default());
    names.sort_by_key(|n| (n == APP, n == COMMAND, !is_library(n)));
    let mut written = File::create(work.join("list"))?;
    written.write_all(names.join("\n").as_bytes())?;
    written.sync_all()?;
    names.iter().try_for_each(|name| replace(&new.join(name), &folder.join(name), patience))
}

/// Everything as it was. What had not been replaced yet stays.
fn back(work: &Path, folder: &Path, patience: Duration) {
    let (old, new) = (work.join("old"), work.join("new"));
    for name in list(work).iter().filter(|n| !new.join(n).exists()) {
        let (from, on_its_way) = (old.join(name), work.join("back"));
        if !from.exists() {
            _ = fs::remove_file(folder.join(name));
        } else if copy(&from, &on_its_way).is_ok() {
            _ = replace(&on_its_way, &folder.join(name), patience);
        }
    }
}

/// Downloads something with what Windows has for that, which follows its settings for proxies and certificates. It goes
/// where GitHub sends it, but never from https to http.
fn fetch(from: &str, most: u64, stop: &AtomicBool, take: &mut dyn FnMut(&[u8]) -> Result<(), Broke>) -> Result<(), Broke> {
    struct Handle(*mut core::ffi::c_void);
    impl Drop for Handle {
        fn drop(&mut self) {
            unsafe { WinHttpCloseHandle(self.0) };
        }
    }
    let there = |handle: *mut core::ffi::c_void| (!handle.is_null()).then_some(Handle(handle)).ok_or(Broke::Offline);
    let fine = |answer: i32| (answer != 0).then_some(()).ok_or(Broke::Offline);
    let wide = |text: &str| text.encode_utf16().chain([0]).collect::<Vec<u16>>();
    let (secure, rest) = from.strip_prefix("https://").map_or((false, from.trim_start_matches("http://")), |rest| (true, rest));
    let (host, path) = rest.split_once('/').ok_or(Broke::Other)?;
    let (host, port) = host.split_once(':').map_or((host, if secure { 443 } else { 80 }), |(h, p)| (h, p.parse().unwrap_or(0)));
    let mut total = 0;
    unsafe {
        // The name says nothing about who asks, or from which version.
        let session = there(WinHttpOpen(w!("beam"), WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, null(), null(), 0))?;
        WinHttpSetTimeouts(session.0, 10_000, 10_000, 20_000, 20_000);
        let server = there(WinHttpConnect(session.0, wide(host).as_ptr(), port, 0))?;
        let flags = if secure { WINHTTP_FLAG_SECURE } else { 0 };
        let path = wide(&format!("/{path}"));
        let request = there(WinHttpOpenRequest(server.0, w!("GET"), path.as_ptr(), null(), null(), null(), flags))?;
        fine(WinHttpSendRequest(request.0, null(), 0, null(), 0, 0, 0))?;
        fine(WinHttpReceiveResponse(request.0, null_mut()))?;
        let (mut status, mut size) = (0u32, 4);
        let what = WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER;
        fine(WinHttpQueryHeaders(request.0, what, null(), (&raw mut status).cast(), &mut size, null_mut()))?;
        if status != 200 {
            return Err(Broke::Offline);
        }
        let mut piece = vec![0u8; 1 << 16];
        loop {
            let mut length = 0;
            fine(WinHttpReadData(request.0, piece.as_mut_ptr().cast(), piece.len() as u32, &mut length))?;
            if stop.load(Relaxed) {
                return Err(Broke::Stopped);
            }
            if length == 0 {
                return Ok(());
            }
            total += length as u64;
            if total > most {
                return Err(Broke::Wrong);
            }
            take(&piece[..length as usize])?;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;
    use std::net::TcpListener;
    use std::path::PathBuf;

    const SOON: Duration = Duration::from_millis(300);

    /// A folder with a beam in it, that is gone afterwards.
    struct Place(PathBuf);

    impl Place {
        fn new(name: &str) -> Self {
            let place = Self(std::env::temp_dir().join(format!("beam-update-{name}-{}", std::process::id())));
            _ = fs::remove_dir_all(&place.0);
            fs::create_dir_all(&place.0).unwrap();
            for name in [APP, COMMAND, "avutil-61.dll", "z-1.dll", "README.md", "mine.txt"] {
                fs::write(place.0.join(name), format!("old {name}")).unwrap();
            }
            place
        }

        fn read(&self, name: &str) -> String {
            fs::read_to_string(self.0.join(name)).unwrap_or_default()
        }

        fn is_as_before(&self) -> bool {
            let mut names = files_in(&self.0, "").unwrap();
            names.sort();
            names.len() == 6 && names.iter().all(|name| self.read(name) == format!("old {name}"))
        }
    }

    impl Drop for Place {
        fn drop(&mut self) {
            _ = fs::remove_dir_all(&self.0);
        }
    }

    const NEW: [&str; 6] = [APP, COMMAND, "gstqsv.dll", "z-1.dll", "README.md", "assets/app-home.png"];

    fn zip(names: &[&str]) -> Vec<u8> {
        static COUNT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let count = COUNT.fetch_add(1, Relaxed);
        let place = std::env::temp_dir().join(format!("beam-zip-{count}-{}", std::process::id())).join("in");
        fs::create_dir_all(&place).unwrap();
        for name in names {
            let file = place.join(name);
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(file, format!("new {name}")).unwrap();
        }
        let tar = Path::new(&std::env::var("SystemRoot").unwrap()).join("System32\\tar.exe");
        assert!(
            Command::new(tar).args(["-P", "-a", "-cf", "new.zip"]).args(names).current_dir(&place).status().unwrap().success()
        );
        let bytes = fs::read(place.join("new.zip")).unwrap();
        fs::remove_dir_all(place.parent().unwrap()).unwrap();
        bytes
    }

    /// Answers one request with `status`, and breaks off after so many bytes.
    fn serve(status: &str, bytes: Vec<u8>, until: usize) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let head = format!("HTTP/1.1 {status}\r\nContent-Length: {}\r\n\r\n", bytes.len());
        std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            _ = stream.read(&mut [0; 4096]);
            _ = stream.write_all(head.as_bytes());
            _ = stream.write_all(&bytes[..until.min(bytes.len())]);
        });
        format!("http://{address}/beam.zip")
    }

    fn try_it(place: &Place, signed: &[u8], sent: Vec<u8>, until: usize) -> Result<(), Broke> {
        let release = Release::of([9, 0, 0], signed).unwrap();
        get_into(&place.0, &release, &serve("200 OK", sent, until), &AtomicBool::new(false), |_| {})
    }

    #[test]
    fn a_new_version_takes_the_place_of_the_old_one() {
        let place = Place::new("good");
        let new = zip(&NEW);
        try_it(&place, &new, new.clone(), usize::MAX).unwrap();
        assert!(place.is_as_before(), "nothing changes before everything is there");
        let work = place.0.join(WORK);
        let mut kept = files_in(&work.join("old"), "").unwrap();
        kept.sort();
        assert_eq!(kept, ["README.md", "avutil-61.dll", APP, COMMAND, "z-1.dll"], "all that this beam needs, and no more");
        put(&work, &place.0, SOON).unwrap();
        for name in NEW {
            assert_eq!(place.read(name), format!("new {name}"));
        }
        assert_eq!(place.read("mine.txt"), "old mine.txt");
        // It did not come up, so all of that is undone.
        back(&work, &place.0, SOON);
        assert!(place.is_as_before());
        clear(&place.0).unwrap();
        assert!(!work.exists());
    }

    #[test]
    fn what_is_not_as_signed_changes_nothing() {
        let good = zip(&NEW);
        let mut changed = good.clone();
        changed[good.len() / 2] ^= 1;
        let longer = [&good[..], b"more"].concat();
        let place = Place::new("bad");
        for (sent, until, why) in [
            (changed, usize::MAX, Broke::Wrong),
            (longer, usize::MAX, Broke::Wrong),
            (good.clone(), good.len() / 2, Broke::Offline),
            (good[..good.len() / 2].to_vec(), usize::MAX, Broke::Offline),
            (Vec::new(), 0, Broke::Offline),
        ] {
            assert_eq!(try_it(&place, &good, sent, until), Err(why));
            assert!(place.is_as_before() && !place.0.join(WORK).join("new").exists());
        }
        let release = Release::of([9, 0, 0], &good[..]).unwrap();
        let gone = serve("404 Not Found", good, usize::MAX);
        assert_eq!(get_into(&place.0, &release, &gone, &AtomicBool::new(false), |_| {}), Err(Broke::Offline));
    }

    #[test]
    fn a_download_can_be_stopped() {
        let place = Place::new("stop");
        let new = zip(&NEW);
        let release = Release::of([9, 0, 0], &new[..]).unwrap();
        let from = serve("200 OK", new, usize::MAX);
        assert_eq!(get_into(&place.0, &release, &from, &AtomicBool::new(true), |_| {}), Err(Broke::Stopped));
        assert!(place.is_as_before());
    }

    #[test]
    fn even_a_signed_file_cannot_reach_out_of_the_folder() {
        for name in [
            "../beam-evil.txt",
            "..\\beam-evil.txt",
            "/evil.txt",
            "C:/evil.txt",
            "C:evil.txt",
            "a/b.txt",
            "assets/../../evil.txt",
            "assets/evil.exe",
            "evil.exe",
            "evil.bat",
            "beam-app.exe:evil.txt",
            ".evil.txt",
            "",
            "évil.txt",
        ] {
            assert!(!belongs(name), "{name}");
        }
        assert!(
            NEW.iter()
                .chain(&["START HERE.txt", "LICENSE", "LGPL-3.0.txt", "LICENSES-GStreamer.txt", "gstreamer-1.0-0.dll"])
                .all(|name| belongs(name))
        );
        let place = Place::new("evil");
        for more in ["../beam-evil.txt", "evil.exe"] {
            let bad = zip(&[&NEW[..], &[more]].concat());
            assert_eq!(try_it(&place, &bad, bad.clone(), usize::MAX), Err(Broke::Wrong), "{more}");
            assert!(place.is_as_before());
        }
        // Half a beam is none.
        let half = zip(&NEW[1..]);
        assert_eq!(try_it(&place, &half, half.clone(), usize::MAX), Err(Broke::Wrong));
    }

    #[test]
    fn files_in_use_stop_it_or_are_put_back() {
        let hold = |place: &Place, name: &str| OpenOptions::new().read(true).share_mode(1).open(place.0.join(name)).unwrap();
        let place = Place::new("busy");
        let new = zip(&NEW);
        let held = hold(&place, COMMAND);
        assert_eq!(try_it(&place, &new, new.clone(), usize::MAX), Err(Broke::InUse));
        assert!(place.is_as_before());
        drop(held);
        try_it(&place, &new, new.clone(), usize::MAX).unwrap();
        // The last one of all. Everything before it has been replaced by then.
        let held = hold(&place, APP);
        let work = place.0.join(WORK);
        assert!(put(&work, &place.0, SOON).is_err());
        assert_eq!((place.read(COMMAND), place.read(APP)), (format!("new {COMMAND}"), format!("old {APP}")));
        back(&work, &place.0, SOON);
        assert!(place.is_as_before());
        drop(held);
        // Nobody clears the place while the copy works there.
        let lock = OpenOptions::new().write(true).create(true).truncate(true).share_mode(0).open(work.join("lock")).unwrap();
        assert!(clear(&place.0).is_err() && work.join("old").join(APP).exists());
        drop(lock);
        clear(&place.0).unwrap();
    }

    #[test]
    fn a_version_that_does_not_come_up_is_noticed() {
        let sign = std::env::temp_dir().join(format!("beam-fine-{}", std::process::id()));
        let run = |what: &str| Command::new("cmd").args(["/c", what]).creation_flags(CREATE_NO_WINDOW).spawn().unwrap();
        assert!(!comes_up(run("exit 1"), &sign, Duration::from_secs(9)));
        assert!(!comes_up(run("ping -n 9 127.0.0.1 >nul"), &sign, SOON));
        fs::write(&sign, "").unwrap();
        assert!(comes_up(run("ping -n 2 127.0.0.1 >nul"), &sign, Duration::from_secs(9)));
        fs::remove_file(sign).unwrap();
    }

    #[test]
    fn a_first_start_never_holds_up_an_update() {
        let run = |what: &str| Command::new("cmd").args(["/c", what]).creation_flags(CREATE_NO_WINDOW).spawn().unwrap();
        let (go_on, stop) = (AtomicBool::new(false), AtomicBool::new(true));
        let long = Duration::from_secs(60);
        let mut good = run("exit 0");
        see_off(&mut good, &[&go_on], long);
        assert!(good.try_wait().unwrap().unwrap().success(), "nobody ends one that works");
        for (stop, patience) in [(&go_on, SOON), (&stop, long)] {
            let (mut hangs, begun) = (run("ping -n 9 127.0.0.1 >nul"), Instant::now());
            see_off(&mut hangs, &[&go_on, stop], patience);
            assert!(hangs.try_wait().unwrap().is_some_and(|end| !end.success()) && begun.elapsed() < Duration::from_secs(6));
        }
        let none = Path::new("no such program");
        assert_eq!(start_once(none, &[&go_on], long), Ok(()));
        assert_eq!(start_once(none, &[&go_on, &stop], long), Err(Broke::Stopped), "whoever clicks on Cancel is heard to the end");
    }

    #[test]
    fn only_a_higher_number_is_newer() {
        let here = release::version(HERE).unwrap();
        let is = |version| is_newer(&Release { version, size: 1, sha256: [0; 32] });
        assert!(is([here[0], here[1], here[2] + 1]) && is([here[0] + 1, 0, 0]));
        assert!(!is(here) && !is([0, 0, 9]) && !is([0, 1, 5]));
    }
}
