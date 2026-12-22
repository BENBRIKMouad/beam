//! Tests that need a real GPU: pictures go through the same passes and codec as the live stream.
use crate::codec::{Decoder, Encoder, Format, Frame, Packet};
use crate::gpu::{Gpu, Pass, ToNv12, texture_desc};
use crate::host::Synthetic;
use crate::telemetry::{Stage, Telemetry};
use std::sync::atomic::Ordering::Relaxed;
use std::time::Instant;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::core::s;

const SMALL: Format = Format {
    width: 1280,
    height: 720,
    fps: 120,
    bitrate: 40_000_000,
};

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

    fn encode(&mut self, picture: &ID3D11ShaderResourceView, number: u32, key: bool) -> Packet {
        let frame = self.encoder.frame().unwrap();
        self.convert
            .run(
                &self.gpu,
                picture,
                &frame.texture(),
                (self.format.width, self.format.height),
            )
            .unwrap();
        self.encoder.encode(frame, number, key).unwrap()
    }

    fn encode_synthetic(&mut self, number: u32, key: bool) -> Packet {
        let picture = self.source.picture(&self.gpu, number).clone();
        self.encode(&picture, number, key)
    }
}

/// Draws a decoded frame as the window would, and reads it back as BGRA.
fn show(gpu: &Gpu, frame: &Frame) -> Vec<[u8; 4]> {
    let (w, h) = frame.size();
    let texture = frame.texture();
    let mut desc = D3D11_TEXTURE2D_DESC::default();
    unsafe { texture.GetDesc(&mut desc) };
    let views = [DXGI_FORMAT_R8_UNORM, DXGI_FORMAT_R8G8_UNORM]
        .map(|f| Some(gpu.slice_view(&texture, frame.slice(), f).unwrap()));
    let target = gpu
        .texture(&texture_desc(
            w,
            h,
            DXGI_FORMAT_B8G8R8A8_UNORM,
            D3D11_BIND_RENDER_TARGET,
        ))
        .unwrap();
    let (tw, th) = (desc.Width as f32, desc.Height as f32);
    let constants = [w as f32 / tw, h as f32 / th, 1.0 / tw, 1.0 / th].map(f32::to_bits);
    let view = gpu.target(&target, DXGI_FORMAT_B8G8R8A8_UNORM).unwrap();
    Pass::new(gpu, s!("ps_show")).unwrap().draw(
        gpu,
        &views,
        constants,
        &view,
        [0.0, 0.0, w as f32, h as f32],
    );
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
        gpu.ctx
            .Map(&copy, 0, D3D11_MAP_READ, 0, Some(&mut map))
            .unwrap();
        (0..h as usize)
            .flat_map(|y| {
                std::slice::from_raw_parts(
                    (map.pData as *const u8).add(y * map.RowPitch as usize) as *const [u8; 4],
                    w as usize,
                )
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
    let pixels: Vec<[u8; 4]> = (0..w * h).map(|i| patches[(i % w) * 8 / w]).collect();
    let mut rig = Rig::new(SMALL, "p1", true);
    let desc = texture_desc(
        SMALL.width,
        SMALL.height,
        DXGI_FORMAT_B8G8R8A8_UNORM,
        D3D11_BIND_SHADER_RESOURCE,
    );
    let data = D3D11_SUBRESOURCE_DATA {
        pSysMem: pixels.as_ptr() as _,
        SysMemPitch: SMALL.width * 4,
        SysMemSlicePitch: 0,
    };
    let (mut texture, mut view) = (None, None);
    unsafe {
        rig.gpu
            .device
            .CreateTexture2D(&desc, Some(&data), Some(&mut texture))
            .unwrap();
        rig.gpu
            .device
            .CreateShaderResourceView(texture.as_ref().unwrap(), None, Some(&mut view))
            .unwrap();
    }
    let packet = rig.encode(&view.unwrap(), 0, true);
    let gpu = Gpu::new().unwrap();
    let frame = Decoder::new(&gpu)
        .unwrap()
        .decode(&packet)
        .unwrap()
        .unwrap();
    let out = show(&gpu, &frame);
    for (i, want) in patches.iter().enumerate() {
        for y in [8, h / 2, h - 8] {
            let got = out[y * w + w * (2 * i + 1) / 16];
            let off = (0..3).map(|c| got[c].abs_diff(want[c])).max().unwrap();
            assert!(off <= 4, "patch {i} row {y}: wanted {want:?}, got {got:?}");
        }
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
        telemetry.mark_when_done(
            &gpu,
            claimed,
            Stage::Decoded,
            Some((&frame.texture(), frame.slice(), frame.size().1)),
        );
        telemetry.finish();
        assert_eq!(
            (
                telemetry.checked.load(Relaxed),
                telemetry.wrong.load(Relaxed)
            ),
            (1, wrong)
        );
    }
}

#[test]
fn a_late_viewer_can_start_at_a_forced_keyframe() {
    let mut rig = Rig::new(SMALL, "p1", true);
    let packets: Vec<_> = (0..8)
        .map(|n| rig.encode_synthetic(n, n == 0 || n == 5))
        .collect();
    let keys: Vec<_> = packets.iter().filter(|p| p.key).map(|p| p.number).collect();
    assert_eq!(keys, [0, 5]);

    let gpu = Gpu::new().unwrap();
    let telemetry = Telemetry::new(&gpu, 8).unwrap();
    let mut decoder = Decoder::new(&gpu).unwrap();
    for packet in &packets[5..] {
        let frame = decoder.decode(packet).unwrap().expect("no added delay");
        telemetry.mark_when_done(
            &gpu,
            packet.number,
            Stage::Decoded,
            Some((&frame.texture(), frame.slice(), frame.size().1)),
        );
    }
    telemetry.finish();
    assert_eq!(
        (
            telemetry.checked.load(Relaxed),
            telemetry.wrong.load(Relaxed)
        ),
        (3, 0)
    );
}

/// Speed and quality of encoder settings. Run with `cargo test --release presets -- --ignored --nocapture`.
#[test]
#[ignore = "a measurement, not a check"]
fn presets() {
    for (width, height) in [(5120, 2160), (3440, 1440)] {
        let format = Format {
            width,
            height,
            fps: 120,
            bitrate: Format::default_bitrate(width, height, 120),
        };
        for (preset, split) in [
            ("p1", false),
            ("p1", true),
            ("p2", true),
            ("p3", true),
            ("p4", true),
        ] {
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
            let want = read_back(&rig.gpu, &rig.source.texture(), width, height);
            let got = show(&gpu, &last.unwrap());
            let error: f64 = want
                .iter()
                .zip(&got)
                .map(|(a, b)| {
                    (0..3)
                        .map(|c| (a[c] as f64 - b[c] as f64).powi(2))
                        .sum::<f64>()
                })
                .sum();
            let psnr = 10.0 * (255.0f64.powi(2) / (error / (want.len() * 3) as f64)).log10();
            println!(
                "{width}x{height} {preset} split={split:<5}  p50 {:5.2} ms  p95 {:5.2} ms  PSNR {psnr:.2} dB",
                times[45], times[85]
            );
        }
    }
}
