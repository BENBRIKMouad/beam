//! Tests that need a real GPU: pictures go through the same passes and codec as the live stream.
use crate::capture::{self, Capture};
use crate::codec::{Decoder, Encoder, Format, Frame, Packet};
use crate::gpu::{Gpu, Pass, ToNv12, texture_desc};
use crate::host::{Picture, Source, Synthetic};
use crate::telemetry::{Stage, Telemetry};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Gdi::CreateSolidBrush;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{Interface, s, w};

const SMALL: Format = Format { width: 1280, height: 720, fps: 120, bitrate: 40_000_000 };

struct Rig {
    gpu: Gpu,
    source: Synthetic,
    convert: ToNv12,
    encoder: Encoder,
    format: Format,
}

impl Rig {
    fn new(format: Format, preset: &str, split: bool) -> Self {
        let gpu = Gpu::new().unwrap();
        Self {
            source: Synthetic::new(&gpu, format.width, format.height).unwrap(),
            convert: ToNv12::new(&gpu).unwrap(),
            encoder: Encoder::with_preset(&gpu, format, preset, split).unwrap(),
            gpu,
            format,
        }
    }

    fn encode(&mut self, picture: &Picture, number: u32, key: bool) -> Packet {
        let frame = self.encoder.frame().unwrap();
        self.convert.run(&self.gpu, picture, &frame.texture(), (self.format.width, self.format.height)).unwrap();
        self.encoder.encode(frame, number, key, 0).unwrap()
    }

    fn encode_synthetic(&mut self, number: u32, key: bool) -> Packet {
        let picture = self.source.next(&self.gpu, number).unwrap().unwrap();
        self.encode(&picture, number, key)
    }

    /// Encodes and decodes one picture, and returns what a viewer would see.
    fn round_trip(&mut self, picture: &Picture) -> Vec<[u8; 4]> {
        let packet = self.encode(picture, 0, true);
        let gpu = Gpu::new().unwrap();
        let frame = Decoder::new(&gpu).unwrap().decode(&packet).unwrap().unwrap();
        show(&gpu, &frame)
    }
}

fn picture_of(gpu: &Gpu, pixels: &[[u8; 4]], (w, h): (u32, u32)) -> Picture {
    let desc = texture_desc(w, h, DXGI_FORMAT_B8G8R8A8_UNORM, D3D11_BIND_SHADER_RESOURCE);
    let data = D3D11_SUBRESOURCE_DATA { pSysMem: pixels.as_ptr() as _, SysMemPitch: w * 4, SysMemSlicePitch: 0 };
    let (mut texture, mut view) = (None, None);
    unsafe {
        gpu.device.CreateTexture2D(&desc, Some(&data), Some(&mut texture)).unwrap();
        gpu.device.CreateShaderResourceView(texture.as_ref().unwrap(), None, Some(&mut view)).unwrap();
    }
    Picture { view: view.unwrap(), size: (w, h), used: [1.0; 2], at: 0, fresh: true }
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

/// Draws a decoded frame as the window would, and reads it back as BGRA.
fn show(gpu: &Gpu, frame: &Frame) -> Vec<[u8; 4]> {
    let (w, h) = frame.size();
    let texture = frame.texture();
    let mut desc = D3D11_TEXTURE2D_DESC::default();
    unsafe { texture.GetDesc(&mut desc) };
    let views = [DXGI_FORMAT_R8_UNORM, DXGI_FORMAT_R8G8_UNORM].map(|f| Some(gpu.slice_view(&texture, frame.slice(), f).unwrap()));
    let target = gpu.texture(&texture_desc(w, h, DXGI_FORMAT_B8G8R8A8_UNORM, D3D11_BIND_RENDER_TARGET)).unwrap();
    let (tw, th) = (desc.Width as f32, desc.Height as f32);
    let constants = [w as f32 / tw, h as f32 / th, 1.0 / tw, 1.0 / th].map(f32::to_bits);
    let view = gpu.target(&target, DXGI_FORMAT_B8G8R8A8_UNORM).unwrap();
    Pass::new(gpu, s!("ps_show")).unwrap().draw(gpu, &views, constants, &view, [0.0, 0.0, w as f32, h as f32]);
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

#[test]
fn colours_survive_the_trip() {
    let patches: [[u8; 4]; 8] = [
        [0, 0, 0, 255],
        [255, 255, 255, 255],
        [0, 0, 255, 255],
        [0, 255, 0, 255],
        [255, 0, 0, 255],
        [128, 128, 128, 255],
        [40, 120, 200, 255],
        [200, 60, 90, 255],
    ];
    let (w, h) = (SMALL.width as usize, SMALL.height as usize);
    let mut rig = Rig::new(SMALL, "p1", true);
    // At its own size, and scaled up from half.
    for shrink in [1, 2] {
        let (sw, sh) = (w / shrink, h / shrink);
        let pixels: Vec<[u8; 4]> = (0..sw * sh).map(|i| patches[(i % sw) * 8 / sw]).collect();
        let out = rig.round_trip(&picture_of(&rig.gpu, &pixels, (sw as u32, sh as u32)));
        for (i, want) in patches.iter().enumerate() {
            for y in [8, h / 2, h - 8] {
                assert_close(out[y * w + w * (2 * i + 1) / 16], *want);
            }
        }
    }
}

#[test]
fn a_different_shape_gets_black_bars() {
    let mut rig = Rig::new(SMALL, "p1", true);
    let red = [0, 0, 255, 255];
    let out = rig.round_trip(&picture_of(&rig.gpu, &[red; 400 * 400], (400, 400)));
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
        pointer_expected |= cursor.flags == CURSOR_SHOWING && (50..350).contains(&x) && (50..250).contains(&y);
        let mut marks = (0..400 * 300).filter(|i| pixels[*i as usize] != [0, 255, 0, 255]).peekable();
        pointer_seen |= marks.peek().is_some() && marks.all(|i| (i % 400 - x).abs() < 50 && (i / 400 - y).abs() < 50);
        if pointer_seen {
            break;
        }
    }
    assert!(pictures > 0, "nothing was captured");
    assert!(pointer_seen || !pointer_expected, "the mouse pointer is missing");
    println!("mouse pointer: expected {pointer_expected}, seen {pointer_seen}");

    unsafe { DestroyWindow(window.0).unwrap() };
    let deadline = Instant::now() + Duration::from_secs(2);
    while capture.next(&gpu, 0).is_ok() {
        assert!(Instant::now() < deadline, "closing the window went unnoticed");
        window.pump();
    }
}

#[test]
fn frame_check_accepts_right_and_rejects_wrong_numbers() {
    let mut rig = Rig::new(SMALL, "p1", true);
    let gpu = Gpu::new().unwrap();
    let mut decoder = Decoder::new(&gpu).unwrap();
    for (claimed, wrong) in [(7, 0), (8, 1)] {
        let telemetry = Telemetry::new(&gpu, 10).unwrap();
        let packet = rig.encode_synthetic(7, true);
        let frame = decoder.decode(&packet).unwrap().unwrap();
        telemetry.mark_when_done(&gpu, claimed, Stage::Decoded, Some((&frame.texture(), frame.slice(), frame.size().1)));
        telemetry.finish();
        assert_eq!(tally(&telemetry), (1, wrong));
    }
}

#[test]
fn a_late_viewer_can_start_at_a_forced_keyframe() {
    let mut rig = Rig::new(SMALL, "p1", true);
    let packets: Vec<_> = (0..8).map(|n| rig.encode_synthetic(n, n == 0 || n == 5)).collect();
    let keys: Vec<_> = packets.iter().filter(|p| p.key).map(|p| p.number).collect();
    assert_eq!(keys, [0, 5]);

    let gpu = Gpu::new().unwrap();
    let telemetry = Telemetry::new(&gpu, 8).unwrap();
    let mut decoder = Decoder::new(&gpu).unwrap();
    for packet in &packets[5..] {
        let frame = decoder.decode(packet).unwrap().expect("no added delay");
        telemetry.mark_when_done(&gpu, packet.number, Stage::Decoded, Some((&frame.texture(), frame.slice(), frame.size().1)));
    }
    telemetry.finish();
    assert_eq!(tally(&telemetry), (3, 0));
}

/// Speed and quality of encoder settings. Run with `cargo test --release presets -- --ignored --nocapture`.
#[test]
#[ignore = "a measurement, not a check"]
fn presets() {
    for (width, height) in [(5120, 2160), (3440, 1440)] {
        let format = Format { width, height, fps: 120, bitrate: Format::default_bitrate(width, height, 120) };
        for (preset, split) in [("p1", false), ("p1", true), ("p2", true), ("p3", true), ("p4", true)] {
            let mut rig = Rig::new(format, preset, split);
            let gpu = Gpu::new().unwrap();
            let mut decoder = Decoder::new(&gpu).unwrap();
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
            let got = show(&gpu, &last.unwrap());
            let error: f64 =
                want.iter().zip(&got).map(|(a, b)| (0..3).map(|c| (a[c] as f64 - b[c] as f64).powi(2)).sum::<f64>()).sum();
            let psnr = 10.0 * (255.0f64.powi(2) / (error / (want.len() * 3) as f64)).log10();
            println!(
                "{width}x{height} {preset} split={split:<5}  p50 {:5.2} ms  p95 {:5.2} ms  PSNR {psnr:.2} dB",
                times[45], times[85]
            );
        }
    }
}
