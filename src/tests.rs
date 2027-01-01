//! Tests that need a real GPU: pictures go through the same passes and codec as the live stream.
use crate::capture::{self, Capture};
use crate::care::Care;
use crate::codec::{Coding, Decoded, Decoder, Encoder, Engine, Format, Packet, Style, can_decode};
use crate::gpu::{Gpu, ToNv12, texture_desc};
use crate::host::{self, Orders, Picture, Source, Synthetic};
use crate::telemetry::{Stage, Telemetry};
use crate::viewer::{Decoding, Show};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Gdi::{CreateSolidBrush, GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{Interface, w};

const SMALL: Format = Format { width: 1280, height: 720, fps: 120, bitrate: 40_000_000 };

/// What beam sends from this PC at that size. Where AV1 cannot be had it sends HEVC, which is no fault, see `Encoder::best`.
/// Only NVIDIA's cards have to have it, or nobody would notice when it breaks.
fn codings(engine: Engine, format: Format) -> Vec<Coding> {
    let gpu = Gpu::new().unwrap();
    let (maker, name) = gpu.maker().unwrap();
    let av1 = Encoder::new(engine, &gpu, format, Coding::Av1);
    if maker != 0x10de && av1.is_err() {
        println!("{name} makes no AV1 of {}x{} with {engine:?}, so only HEVC is tested", format.width, format.height);
        return vec![Coding::Hevc];
    }
    vec![Coding::Hevc, Coding::Av1]
}

fn engines_and_codings(format: Format) -> impl Iterator<Item = (Engine, Coding)> {
    Engine::ALL.into_iter().flat_map(move |engine| codings(engine, format).into_iter().map(move |coding| (engine, coding)))
}

struct Rig {
    gpu: Gpu,
    source: Synthetic,
    convert: ToNv12,
    encoder: Encoder,
    format: Format,
}

impl Rig {
    fn new(engine: Engine, format: Format, coding: Coding, changes: &[(&str, &str)]) -> Self {
        Self::with(engine, format, coding, Style { care: Care::Motion, ..Default::default() }, changes)
    }

    fn with(engine: Engine, format: Format, coding: Coding, style: Style, changes: &[(&str, &str)]) -> Self {
        let gpu = Gpu::new().unwrap();
        Self {
            source: Synthetic::new(&gpu, format.width, format.height).unwrap(),
            convert: ToNv12::new(&gpu).unwrap(),
            encoder: Encoder::with(engine, &gpu, format, coding, style, changes).unwrap(),
            gpu,
            format,
        }
    }

    fn encode(&mut self, picture: &Picture, number: u32, key: bool) -> Packet {
        let frame = self.encoder.frame().unwrap();
        self.convert
            .run(&self.gpu, picture, &frame.texture(), (self.format.width, self.format.height), self.encoder.style.full)
            .unwrap();
        self.encoder.encode(frame, number, key, 0).unwrap()
    }

    fn encode_synthetic(&mut self, number: u32, key: bool) -> Packet {
        let picture = self.source.next(&self.gpu, number).unwrap().unwrap();
        self.encode(&picture, number, key)
    }

    /// Encodes one picture, and returns what a viewer would see with each engine.
    fn round_trip(&mut self, picture: &Picture) -> [Vec<[u8; 4]>; 2] {
        let packet = self.encode(picture, 0, true);
        let gpu = Gpu::new().unwrap();
        Engine::ALL.map(|engine| {
            let frame = Decoding::new(engine, &gpu, false).unwrap().decode(&packet).unwrap().unwrap();
            show(&gpu, &*frame, (self.format.width, self.format.height))
        })
    }
}

fn picture_of(gpu: &Gpu, pixels: &[[u8; 4]], size: (u32, u32)) -> Picture {
    picture_with(gpu, pixels, size, DXGI_FORMAT_B8G8R8A8_UNORM, 0.0)
}

fn picture_with<T>(gpu: &Gpu, pixels: &[T], (w, h): (u32, u32), format: DXGI_FORMAT, white: f32) -> Picture {
    assert_eq!(pixels.len(), (w * h) as usize);
    let desc = texture_desc(w, h, format, D3D11_BIND_SHADER_RESOURCE);
    let pitch = w * size_of::<T>() as u32;
    let data = D3D11_SUBRESOURCE_DATA { pSysMem: pixels.as_ptr() as _, SysMemPitch: pitch, SysMemSlicePitch: 0 };
    let (mut texture, mut view) = (None, None);
    unsafe {
        gpu.device.CreateTexture2D(&desc, Some(&data), Some(&mut texture)).unwrap();
        gpu.device.CreateShaderResourceView(texture.as_ref().unwrap(), None, Some(&mut view)).unwrap();
    }
    Picture { view: view.unwrap(), size: (w, h), used: [1.0; 2], at: 0, fresh: true, white }
}

fn texture_of(picture: &Picture) -> ID3D11Texture2D {
    unsafe { picture.view.GetResource().unwrap().cast().unwrap() }
}

#[track_caller]
fn assert_close(got: [u8; 4], want: [u8; 4]) {
    let off = (0..3).map(|c| got[c].abs_diff(want[c])).max().unwrap();
    assert!(off <= 4, "wanted {want:?}, got {got:?}");
}

/// How many pictures were checked, and how many showed the wrong frame number.
fn tally(telemetry: &Telemetry) -> (usize, usize) {
    let seen = telemetry.seen.lock().unwrap();
    (seen.len(), seen.iter().filter(|(n, read)| *read != [Some(*n); 2]).count())
}

/// Draws a decoded frame as a window of this size would, and reads it back as BGRA.
fn show(gpu: &Gpu, frame: &dyn Decoded, (w, h): (u32, u32)) -> Vec<[u8; 4]> {
    let texture = frame.texture();
    let views = [DXGI_FORMAT_R8_UNORM, DXGI_FORMAT_R8G8_UNORM].map(|f| Some(gpu.slice_view(&texture, frame.slice(), f).unwrap()));
    let target = gpu.texture(&texture_desc(w, h, DXGI_FORMAT_B8G8R8A8_UNORM, D3D11_BIND_RENDER_TARGET)).unwrap();
    let view = gpu.target(&target, DXGI_FORMAT_B8G8R8A8_UNORM).unwrap();
    Show::new(gpu).unwrap().draw(gpu, frame, &views, &view, (w, h)).unwrap();
    read_back(gpu, &target, w, h)
}

fn read_back(gpu: &Gpu, texture: &ID3D11Texture2D, w: u32, h: u32) -> Vec<[u8; 4]> {
    let desc = D3D11_TEXTURE2D_DESC {
        Usage: D3D11_USAGE_STAGING,
        CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
        ..texture_desc(w, h, DXGI_FORMAT_B8G8R8A8_UNORM, D3D11_BIND_FLAG(0))
    };
    let copy = gpu.texture(&desc).unwrap();
    let mut map = D3D11_MAPPED_SUBRESOURCE::default();
    unsafe {
        gpu.ctx.CopyResource(&copy, texture);
        gpu.ctx.Map(&copy, 0, D3D11_MAP_READ, 0, Some(&mut map)).unwrap();
        (0..h as usize)
            .flat_map(|y| {
                std::slice::from_raw_parts((map.pData as *const u8).add(y * map.RowPitch as usize) as *const [u8; 4], w as usize)
                    .to_vec()
            })
            .collect()
    }
}

const PATCHES: [[u8; 4]; 8] = [
    [0, 0, 0, 255],
    [255, 255, 255, 255],
    [0, 0, 255, 255],
    [0, 255, 0, 255],
    [255, 0, 0, 255],
    [128, 128, 128, 255],
    [40, 120, 200, 255],
    [200, 60, 90, 255],
];

#[track_caller]
fn assert_patches(out: &[[u8; 4]]) {
    let (w, h) = (SMALL.width as usize, SMALL.height as usize);
    for (i, want) in PATCHES.iter().enumerate() {
        for y in [8, h / 2, h - 8] {
            assert_close(out[y * w + w * (2 * i + 1) / 16], *want);
        }
    }
}

#[test]
fn colours_survive_the_trip() {
    let (w, h) = (SMALL.width as usize, SMALL.height as usize);
    // At its own size, and scaled up from half.
    for (engine, coding) in engines_and_codings(SMALL) {
        for shrink in if coding == Coding::Hevc { 1..=2 } else { 1..=1 } {
            let mut rig = Rig::new(engine, SMALL, coding, &[]);
            let (sw, sh) = (w / shrink, h / shrink);
            let pixels: Vec<[u8; 4]> = (0..sw * sh).map(|i| PATCHES[(i % sw) * 8 / sw]).collect();
            let outs = rig.round_trip(&picture_of(&rig.gpu, &pixels, (sw as u32, sh as u32)));
            outs.iter().for_each(|out| assert_patches(out));
        }
    }
}

#[test]
fn hdr_desktops_look_the_way_they_do_without_hdr() {
    // Plain white at 240 nits, in units of 80.
    const WHITE: f32 = 3.0;
    let half = |v: f32| -> u16 {
        // Enough of a conversion for values from 2^-14 to 2^15.
        if v < 6.2e-5 { 0 } else { ((v.to_bits() >> 13) - (112 << 10)) as u16 }
    };
    let light = |v: u8| {
        let v = v as f32 / 255.0;
        half(WHITE * if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) })
    };
    let (w, h) = (SMALL.width as usize, SMALL.height as usize);
    let mut rig = Rig::new(Engine::Ffmpeg, SMALL, Coding::Hevc, &[]);
    let linear: Vec<[u16; 4]> =
        (0..w * h).map(|i| PATCHES[(i % w) * 8 / w]).map(|[b, g, r, _]| [light(r), light(g), light(b), half(1.0)]).collect();
    let size = (SMALL.width, SMALL.height);
    let desktop = picture_with(&rig.gpu, &linear, size, DXGI_FORMAT_R16G16B16A16_FLOAT, WHITE);
    rig.round_trip(&desktop).iter().for_each(|out| assert_patches(out));

    // Four times as bright as plain white: grey stays white, and red stays red but paler.
    for (bright, want) in [([12.0, 12.0, 12.0], [255, 255, 255, 255]), ([12.0, 0.0, 0.0], [225, 225, 255, 255])] {
        let [r, g, b] = bright.map(half);
        let pixels = vec![[r, g, b, half(1.0)]; w * h];
        let picture = picture_with(&rig.gpu, &pixels, size, DXGI_FORMAT_R16G16B16A16_FLOAT, WHITE);
        rig.round_trip(&picture).iter().for_each(|out| assert_close(out[h / 2 * w + w / 2], want));
    }
}

/// A source whose size changes, first often, then once and much later once more.
struct Resizing([Synthetic; 3], Instant);

impl Source for Resizing {
    fn next(&mut self, gpu: &Gpu, number: u32) -> anyhow::Result<Option<Picture>> {
        let dragging = self.1.elapsed() < Duration::from_millis(400);
        let which = if number > 180 { 2 } else { !(dragging && (number / 4).is_multiple_of(2)) as usize };
        self.0[which].next(gpu, number)
    }
}

/// Whatever the two of them have chosen.
#[test]
fn a_viewer_follows_a_new_size_and_a_new_codec() {
    Engine::ALL.into_iter().for_each(a_viewer_follows);
}

fn a_viewer_follows(engine: Engine) {
    let gpu = Gpu::new().unwrap();
    let sources = [(1280, 720), (1600, 902), (1920, 1080)].map(|(w, h)| Synthetic::new(&gpu, w, h).unwrap());
    let orders = Orders { engine, ..Orders::new(SMALL, true, Default::default()) };
    let mut packets = Vec::new();
    let suit = |(width, height)| Format { width, height, ..SMALL };
    host::run(
        &gpu,
        &mut Resizing(sources, Instant::now()),
        suit,
        270,
        &orders,
        |_, _, _| (),
        |packet| {
            // From here on, everyone watching can decode AV1.
            orders.av1.store(packet.number >= 130, std::sync::atomic::Ordering::Relaxed);
            packets.push(packet);
            true
        },
    )
    .unwrap();

    // In this process, and in a locked-down one.
    for (theirs, caged) in Engine::ALL.into_iter().flat_map(|theirs| [(theirs, false), (theirs, true)]) {
        let gpu = Gpu::new().unwrap();
        let telemetry = Telemetry::new(&gpu, 270).unwrap();
        let mut decoder = Decoding::new(theirs, &gpu, caged).unwrap();
        let mut seen = Vec::new();
        for packet in &packets {
            let frame = decoder.decode(packet).unwrap().expect("no added delay");
            if seen.last() != Some(&(frame.size(), packet.coding)) {
                assert!(packet.key);
                seen.push((frame.size(), packet.coding));
            }
            // Scaled pictures cannot be read back.
            let (size, number) = (frame.size(), packet.number);
            if (size == (1600, 902) && number < 180) || size == (1920, 1080) {
                telemetry.mark_when_done(&gpu, number, Stage::Decoded, Some((&frame.texture(), frame.slice(), size)));
            }
            // Checking takes a moment, and only so many can wait for it.
            std::thread::sleep(Duration::from_millis(5));
        }
        telemetry.finish();
        let mut sizes = vec![
            ((1280, 720), Coding::Hevc),
            ((1600, 902), Coding::Hevc),
            ((1600, 902), Coding::Av1),
            ((1920, 1080), Coding::Av1),
        ];
        if !codings(engine, suit((1600, 902))).contains(&Coding::Av1) {
            sizes = [(1280, 720), (1600, 902), (1920, 1080)].map(|size| (size, Coding::Hevc)).to_vec();
        }
        assert_eq!(seen, sizes, "one change each, and none while dragging ({engine:?} to {theirs:?}, caged: {caged})");
        let (checked, wrong) = tally(&telemetry);
        assert!(checked > 60 && wrong == 0, "{wrong} wrong of {checked} ({engine:?} to {theirs:?}, caged: {caged})");
    }
}

/// Not a single picture may still show something, and nobody may be left with the last one.
#[test]
fn nothing_shows_during_a_pause() {
    Engine::ALL.into_iter().for_each(nothing_shows);
}

fn nothing_shows(engine: Engine) {
    let gpu = Gpu::new().unwrap();
    let mut source = Synthetic::new(&gpu, SMALL.width, SMALL.height).unwrap();
    let orders = Orders { engine, ..Orders::new(SMALL, true, Default::default()) };
    let mut packets = Vec::new();
    let suit = |(width, height)| Format { width, height, ..SMALL };
    host::run(
        &gpu,
        &mut source,
        suit,
        90,
        &orders,
        |_, _, _| (),
        |packet| {
            // The next picture after 30 or more is the first of the pause.
            if (packets.len() == 30) != (packets.len() == 60) {
                orders.pausing.pause();
            }
            packets.push(packet);
            true
        },
    )
    .unwrap();
    let gpu = Gpu::new().unwrap();
    let mut decoder = Decoder::new(engine, &gpu);
    let brightest = |packet, decoder: &mut Decoder| {
        let picture = show(&gpu, &*decoder.decode(packet).unwrap().unwrap(), (SMALL.width, SMALL.height));
        picture.iter().map(|p| p[..3].iter().copied().max().unwrap()).max().unwrap()
    };
    assert!(packets.len() > 70, "only {} pictures", packets.len());
    for (n, packet) in packets.iter().enumerate() {
        let paused = (31..=60).contains(&n);
        assert_eq!(packet.paused, paused, "picture {n}");
        let light = brightest(packet, &mut decoder);
        assert!(if paused { light <= 4 } else { light > 100 }, "picture {n} has {light}");
    }
}

#[test]
fn a_gpu_without_video_gets_a_plain_answer() {
    for engine in Engine::ALL {
        // Windows' software GPU has no video hardware at all.
        let gpu = Gpu::of(windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_WARP).unwrap();
        assert!(!can_decode(&gpu, Coding::Hevc, (1920, 1080)));
        let error = format!("{:#}", Encoder::new(engine, &gpu, SMALL, Coding::Hevc).err().unwrap());
        assert_eq!(error, "Microsoft Basic Render Driver cannot encode video, so this PC cannot share. It can still watch.");
        // And a real one, asked for more than it can do.
        let gpu = Gpu::new().unwrap();
        assert!(can_decode(&gpu, Coding::Hevc, (1920, 1080)) && !can_decode(&gpu, Coding::Hevc, (16384, 16384)));
        let huge = Format { width: 16384, height: 16384, ..SMALL };
        let error = format!("{:#}", Encoder::new(engine, &gpu, huge, Coding::Hevc).err().unwrap());
        println!("{error}");
        assert!(error.contains("cannot encode HEVC video at 16384x16384") && !error.contains('\n'));
    }
}

#[test]
fn a_different_shape_gets_black_bars() {
    let mut rig = Rig::new(Engine::Ffmpeg, SMALL, Coding::Hevc, &[]);
    let red = [0, 0, 255, 255];
    let [out, _] = rig.round_trip(&picture_of(&rig.gpu, &[red; 400 * 400], (400, 400)));
    let (w, h) = (SMALL.width as usize, SMALL.height as usize);
    // A square fills the middle 720 of 1280 pixels: columns 280 to 1000.
    for (x, want) in [(10, [0; 4]), (260, [0; 4]), (300, red), (980, red), (1020, [0; 4]), (1270, [0; 4])] {
        assert_close(out[h / 2 * w + x], want);
    }
}

/// A plain green window under the mouse pointer.
struct Green(HWND);

impl Green {
    fn open() -> Self {
        unsafe extern "system" fn proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
            unsafe { DefWindowProcW(hwnd, msg, w, l) }
        }
        unsafe {
            let class = WNDCLASSW {
                lpfnWndProc: Some(proc),
                hCursor: LoadCursorW(None, IDC_ARROW).unwrap(),
                hbrBackground: CreateSolidBrush(COLORREF(0x00FF00)),
                lpszClassName: w!("beam-test"),
                ..Default::default()
            };
            RegisterClassW(&class);
            let mut at = POINT::default();
            GetCursorPos(&mut at).unwrap();
            // All of it stays on the screen, also once it grows, because Windows does not paint what lies beyond the edge.
            let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
            GetMonitorInfoW(MonitorFromPoint(at, MONITOR_DEFAULTTONEAREST), &mut info).unwrap();
            let screen = info.rcMonitor;
            at.x = at.x.clamp(screen.left + 200, screen.right - 300);
            at.y = at.y.clamp(screen.top + 150, screen.bottom - 150);
            let (style, title) = (WS_EX_TOPMOST | WS_EX_NOACTIVATE, w!("beam capture test"));
            let hwnd = CreateWindowExW(
                style,
                w!("beam-test"),
                title,
                WS_POPUP,
                at.x - 200,
                at.y - 150,
                400,
                300,
                None,
                None,
                None,
                None,
            );
            let hwnd = hwnd.unwrap();
            _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            Self(hwnd)
        }
    }

    fn pump(&self) {
        let mut msg = MSG::default();
        unsafe {
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                DispatchMessageW(&msg);
            }
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn a_window_is_captured_with_the_cursor_until_it_closes() {
    let window = Green::open();
    window.pump();
    let target = capture::find_window("BEAM capture").expect("found by part of its title");
    assert_eq!(target.size().unwrap(), (400, 300));
    let gpu = Gpu::new().unwrap();
    let mut capture = Capture::new(&gpu, &target, 120).unwrap();

    // Whoever is using the PC may hide or move the pointer, so only look while it is there.
    let (mut pointer_expected, mut pointer_seen, mut pictures) = (false, false, 0);
    for _ in 0..100 {
        window.pump();
        let Some(picture) = capture.next(&gpu, 0).unwrap() else { continue };
        pictures += 1;
        let pixels = read_back(&gpu, &texture_of(&picture), 400, 300);
        assert_eq!(pixels[5 * 400 + 5], [0, 255, 0, 255], "window contents");
        let (mut cursor, mut frame) =
            (CURSORINFO { cbSize: size_of::<CURSORINFO>() as u32, ..Default::default() }, RECT::default());
        unsafe {
            GetCursorInfo(&mut cursor).unwrap();
            GetWindowRect(window.0, &mut frame).unwrap();
        }
        let (x, y) = (cursor.ptScreenPos.x - frame.left, cursor.ptScreenPos.y - frame.top);
        // Nor is it in the picture while another window, such as the small one of beam, lies between the two.
        let on_top = unsafe { WindowFromPoint(cursor.ptScreenPos) } == window.0;
        pointer_expected |= on_top && cursor.flags == CURSOR_SHOWING && (50..350).contains(&x) && (50..250).contains(&y);
        let mut marks = (0..400 * 300).filter(|i| pixels[*i as usize] != [0, 255, 0, 255]).peekable();
        pointer_seen |= marks.peek().is_some() && marks.all(|i| (i % 400 - x).abs() < 50 && (i / 400 - y).abs() < 50);
        if pointer_seen {
            break;
        }
    }
    assert!(pictures > 0, "nothing was captured");
    assert!(pointer_seen || !pointer_expected, "the mouse pointer is missing");

    // A new size arrives even if nothing moves afterwards.
    unsafe { SetWindowPos(window.0, None, 0, 0, 500, 200, SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE).unwrap() };
    for _ in 0..50 {
        window.pump();
        capture.next(&gpu, 0).unwrap();
    }
    let picture = capture.next(&gpu, 0).unwrap().unwrap();
    assert_eq!((picture.size, picture.used), ((500, 200), [1.0; 2]));
    assert_eq!(read_back(&gpu, &texture_of(&picture), 500, 200)[5 * 500 + 495], [0, 255, 0, 255]);

    unsafe { DestroyWindow(window.0).unwrap() };
    let deadline = Instant::now() + Duration::from_secs(2);
    while capture.next(&gpu, 0).is_ok() {
        assert!(Instant::now() < deadline, "closing the window went unnoticed");
        window.pump();
    }
}

#[test]
fn frame_check_accepts_right_and_rejects_wrong_numbers() {
    let engine = Engine::Ffmpeg;
    let mut rig = Rig::new(engine, SMALL, Coding::Hevc, &[]);
    let gpu = Gpu::new().unwrap();
    let mut decoder = Decoder::new(engine, &gpu);
    for (claimed, wrong) in [(7, 0), (8, 1)] {
        let telemetry = Telemetry::new(&gpu, 10).unwrap();
        let packet = rig.encode_synthetic(7, true);
        let frame = decoder.decode(&packet).unwrap().unwrap();
        telemetry.mark_when_done(&gpu, claimed, Stage::Decoded, Some((&frame.texture(), frame.slice(), frame.size())));
        telemetry.finish();
        assert_eq!(tally(&telemetry), (1, wrong));
    }
}

fn late_start(engine: Engine, coding: Coding) {
    let mut rig = Rig::new(engine, SMALL, coding, &[]);
    let packets: Vec<_> = (0..8).map(|n| rig.encode_synthetic(n, n == 0 || n == 5)).collect();
    let keys: Vec<_> = packets.iter().filter(|p| p.key).map(|p| p.number).collect();
    assert_eq!(keys, [0, 5]);

    let gpu = Gpu::new().unwrap();
    let telemetry = Telemetry::new(&gpu, 8).unwrap();
    let mut decoder = Decoder::new(engine, &gpu);
    for packet in &packets[5..] {
        let frame = decoder.decode(packet).unwrap().expect("no added delay");
        telemetry.mark_when_done(&gpu, packet.number, Stage::Decoded, Some((&frame.texture(), frame.slice(), frame.size())));
    }
    telemetry.finish();
    assert_eq!(tally(&telemetry), (3, 0));
}

/// Letters of one pixel in colour, as editors draw them: the worst that can happen to small colours.
fn coloured_text(w: usize, h: usize) -> Vec<[u8; 4]> {
    const INK: [[u8; 4]; 4] = [[60, 60, 240, 255], [240, 120, 40, 255], [40, 200, 40, 255], [220, 220, 220, 255]];
    let ink = |x: usize, y: usize| (x * 7 + y * 13 + x * y / 5).is_multiple_of(3) && !(y / 2).is_multiple_of(6);
    (0..w * h)
        .map(|i| (i % w, i / w))
        .map(|(x, y)| if ink(x, y) { INK[(x / 40 + y / 20) % 4] } else { [30, 30, 30, 255] })
        .collect()
}

/// How far two pictures are from each other. More is better, and from about 45 on nobody sees it.
fn psnr(a: &[[u8; 4]], b: &[[u8; 4]]) -> f64 {
    let error: f64 = a.iter().zip(b).map(|(a, b)| (0..3).map(|c| (a[c] as f64 - b[c] as f64).powi(2)).sum::<f64>()).sum();
    10.0 * (255.0f64.powi(2) * (a.len() * 3) as f64 / error.max(1e-9)).log10()
}

/// What the encoder would get, as if it changed nothing.
struct Untouched(ID3D11Texture2D, (u32, u32), bool);
unsafe impl Send for Untouched {}

impl Untouched {
    fn new(gpu: &Gpu, picture: &Picture, (w, h): (u32, u32), full: bool) -> Self {
        let bind = D3D11_BIND_RENDER_TARGET | D3D11_BIND_SHADER_RESOURCE;
        let texture = gpu.texture(&texture_desc(w, if full { 2 * h } else { h }, DXGI_FORMAT_NV12, bind)).unwrap();
        ToNv12::new(gpu).unwrap().run(gpu, picture, &texture, (w, h), full).unwrap();
        Self(texture, (w, h), full)
    }
}

impl Decoded for Untouched {
    fn texture(&self) -> ID3D11Texture2D {
        self.0.clone()
    }
    fn slice(&self) -> u32 {
        0
    }
    fn number(&self) -> u32 {
        0
    }
    fn size(&self) -> (u32, u32) {
        self.1
    }
    fn full(&self) -> bool {
        self.2
    }
    fn pool(&self) -> usize {
        0
    }
}

#[test]
fn full_colours_get_through_unharmed() {
    let gpu = Gpu::new().unwrap();
    let size = (640, 480);
    let text = coloured_text(640, 480);
    let picture = picture_of(&gpu, &text, size);
    let [usual, full] = [false, true].map(|full| psnr(&text, &show(&gpu, &Untouched::new(&gpu, &picture, size, full), size)));
    println!("{usual:.1} dB as usual, {full:.1} dB with full colours");
    assert!(usual < 25.0 && full > 48.0, "{usual:.1} dB as usual, {full:.1} dB with full colours");
    // A picture of another shape gets black bars, which have no colour either.
    let out = show(&gpu, &Untouched::new(&gpu, &picture, (640, 640), true), (640, 640));
    assert!(out[..640 * 78].iter().chain(&out[640 * 562..]).all(|p| p[..3].iter().all(|c| *c < 3)));
    assert!(psnr(&text, &out[640 * 80..640 * 560]) > 48.0);
}

#[test]
fn small_coloured_letters_keep_their_colours() {
    let format = Format { bitrate: 200_000_000, fps: 30, ..SMALL };
    let size = (format.width, format.height);
    let text = coloured_text(size.0 as usize, size.1 as usize);
    for (engine, coding) in engines_and_codings(format) {
        let [usual, full] = [false, true].map(|full| {
            let mut rig =
                Rig::with(engine, format, coding, Style { care: Care::Sharp, each: Some(10), full, ..Default::default() }, &[]);
            let picture = picture_of(&rig.gpu, &text, size);
            let gpu = Gpu::new().unwrap();
            let (mut decoder, mut last) = (Decoding::new(engine, &gpu, false).unwrap(), None);
            for number in 0..8 {
                let packet = rig.encode(&picture, number, number == 0);
                assert_eq!((packet.shown(), packet.size.1), (size, if full { 2 * size.1 } else { size.1 }));
                last = decoder.decode(&packet).unwrap();
            }
            psnr(&text, &show(&gpu, &*last.unwrap(), size))
        });
        println!("{engine:?}, {coding}: {usual:.1} dB as usual, {full:.1} dB with full colours");
        assert!(usual < 25.0 && full > 38.0, "{engine:?}, {coding}: {usual:.1} dB as usual, {full:.1} dB with full colours");
    }
}

#[test]
fn a_picture_of_its_own_size_is_not_touched() {
    // Without the encoder, what the shaders do is all there is.
    let size = (SMALL.width, SMALL.height);
    let grey: Vec<[u8; 4]> = coloured_text(size.0 as usize, size.1 as usize).iter().map(|[b, ..]| [*b, *b, *b, 255]).collect();
    for engine in Engine::ALL {
        let mut rig = Rig::new(engine, Format { bitrate: 400_000_000, fps: 30, ..SMALL }, Coding::Hevc, &[]);
        for out in rig.round_trip(&picture_of(&rig.gpu, &grey, size)) {
            let quality = psnr(&grey, &out);
            assert!(quality > 45.0, "{engine:?}: {quality:.1} dB");
        }
    }
}

/// On a slow link, everything after a large keyframe comes late.
#[test]
fn keyframes_stay_small_when_bits_are_scarce() {
    let format = Format { width: 2294, height: 960, fps: 60, bitrate: 12_000_000 };
    for (engine, coding) in engines_and_codings(format) {
        let mut rig = Rig::with(engine, format, coding, Style { care: Care::Motion, frugal: true, ..Default::default() }, &[]);
        let usual = format.bitrate as usize / 8 / format.fps as usize;
        for number in 0..60 {
            if number == 30 {
                rig.encoder.set_bitrate(format.bitrate * 5 / 4);
            }
            let packet = rig.encode_synthetic(number, false);
            if packet.key {
                let size = packet.data.len();
                assert!(size < usual * 5 / 2, "{engine:?}, {coding}, picture {number}: {size} bytes, and {usual} is usual");
            }
        }
    }
}

/// The viewer starts its timing anew there, so that a keyframe for another bitrate does not look like a bad connection.
#[test]
fn a_keyframe_that_nobody_asked_for_builds_on_nothing() {
    // Here it makes some by itself.
    let mut rig = Rig::new(Engine::Gstreamer, SMALL, Coding::Hevc, &[("gop-size", "8")]);
    let mut unasked = 0;
    for number in 1..20 {
        let asked = number == 1 || number == 5;
        let packet = rig.encode_synthetic(number, asked);
        unasked += (packet.key && !asked) as u32;
        let after = if packet.key && !asked { 0 } else { number - 1 };
        assert_eq!((packet.key || !asked, packet.after), (true, after), "picture {number}");
    }
    assert!(unasked > 0);
}

#[test]
fn a_late_viewer_can_start_at_a_forced_keyframe() {
    engines_and_codings(SMALL).for_each(|(engine, coding)| late_start(engine, coding));
}

/// Speed and quality of encoder settings. Run with `cargo test --release presets -- --ignored --nocapture`.
#[test]
#[ignore = "a measurement, not a check"]
fn presets() {
    for (width, height) in [(5120, 2160), (3440, 1440)] {
        let format = Format { width, height, fps: 120, bitrate: Format::default_bitrate(width, height, 120) };
        use Coding::{Av1, Hevc};
        let cases = [
            (Hevc, "p1", "15"),
            (Hevc, "p1", "2"),
            (Hevc, "p2", "2"),
            (Hevc, "p3", "2"),
            (Hevc, "p4", "2"),
            (Av1, "p1", "15"),
            (Av1, "p1", "2"),
            (Av1, "p2", "2"),
            (Av1, "p3", "2"),
        ];
        for (coding, preset, split) in cases {
            let mut rig = Rig::new(Engine::Gstreamer, format, coding, &[("preset", preset), ("split-encode-mode", split)]);
            let gpu = Gpu::new().unwrap();
            let mut decoder = Decoder::new(Engine::Gstreamer, &gpu);
            let (mut times, mut last) = (Vec::new(), None);
            for n in 0..90 {
                let began = Instant::now();
                let packet = rig.encode_synthetic(n, n == 0);
                times.push(began.elapsed().as_secs_f64() * 1000.0);
                last = decoder.decode(&packet).unwrap();
            }
            times.sort_by(f64::total_cmp);
            let source = rig.source.next(&rig.gpu, 89).unwrap().unwrap();
            let want = read_back(&rig.gpu, &texture_of(&source), width, height);
            let got = show(&gpu, &*last.unwrap(), (width, height));
            let error: f64 =
                want.iter().zip(&got).map(|(a, b)| (0..3).map(|c| (a[c] as f64 - b[c] as f64).powi(2)).sum::<f64>()).sum();
            let psnr = 10.0 * (255.0f64.powi(2) / (error / (want.len() * 3) as f64)).log10();
            println!(
                "{width}x{height} {coding:?} {preset} split={split:<8}  p50 {:5.2} ms  p95 {:5.2} ms  PSNR {psnr:.2} dB",
                times[45], times[85]
            );
        }
    }
}

/// Whoever changes the setting does not have to start beam again. NVIDIA's driver would refuse, see gst/nvidia.rs.
#[test]
fn the_engines_take_turns_in_one_process() {
    let mut rigs: Vec<_> = [Engine::Gstreamer, Engine::Ffmpeg, Engine::Gstreamer, Engine::Ffmpeg]
        .into_iter()
        .map(|engine| Rig::new(engine, SMALL, Coding::Hevc, &[]))
        .collect();
    // Also while all of them run, and with a bitrate for which some start over.
    for number in 0..12 {
        for rig in &mut rigs {
            if number == 6 {
                rig.encoder.set_bitrate(SMALL.bitrate / 4);
            }
            assert_eq!(rig.encode_synthetic(number, number == 0).number, number);
        }
    }
}
