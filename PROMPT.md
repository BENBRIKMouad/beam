# Build `beam`: croc, but for screen sharing

Build a Windows command-line tool that replaces Discord's screen share for me and a few friends. One person runs a command and gets a short code. The others type the code and a window opens with the stream. There are no accounts, no server for me to run, no config files and no settings screens.

Quality target: up to **5120×2160 at 120 fps**, hardware encoded, low enough latency to talk over a game together. Voice chat stays in Discord; this replaces only the screen share.

```
> beam                          share the primary monitor with system audio
  Code: maple-orbit-tundra-fig  (copied to clipboard)
  + viewer joined, direct, 18 ms, 3440x1440@120, 38 Mbps

> beam maple-orbit-tundra-fig   watch (F11 fullscreen, M mute, S stats, Esc quit)
```

Options, all with working defaults: `--monitor N`, `--window "title"`, `--list`, `--fps` (120), `--size WxH`, `--bitrate` (ceiling), `--no-audio`, `--max-viewers` (4), `--relay URL`. Plus `beam bench`, described below. Treat every further flag as something to argue for.

## Design

These choices are made. If a measurement contradicts one, show me the numbers and propose the alternative.

**Rust**, one binary for both roles, shipped as a portable zip that runs without admin rights.

**Pipeline.** Frames stay on the GPU from capture to encoder and from decoder to screen:

capture → D3D11 convert/scale to NV12 → HEVC encode → iroh → HEVC decode (D3D11VA) → flip-model swapchain

**The drop rule.** Before the encoder, drop freely: queues hold one or two frames and the newest wins. After the encoder, every frame is a reference for the next, so a drop is only allowed together with a forced IDR. Use an infinite GOP, with IDRs only on viewer join or recovery, and a VBV of one to two frames so an IDR doesn't burst the link.

**Capture.** Windows.Graphics.Capture first (`windows-capture` crate, or `windows` directly), DXGI Desktop Duplication as the alternative.
- Set `MinUpdateInterval` explicitly to 1 ms or more. On 24H2 and later, one report found the default of 0 capped capture near 50 fps ([Win32CaptureSample #82](https://github.com/robmikh/Win32CaptureSample/issues/82)).
- The same report saw WGC fall from 144 to about 100 fps while a game loaded the GPU. Measure both APIs under load, and try raising GPU thread priority, before choosing.

**Encode and decode.** FFmpeg's libraries (LGPL build) with D3D11 hardware frames: `hevc_nvenc` first, then `hevc_amf` and `hevc_qsv` behind the same interface.
- HEVC, because NVENC H.264 stops at 4096 pixels wide.
- 5120×2160@120 is 1.33 Gpixel/s. By NVIDIA's SDK 13 table (measured on an RTX 4090), one 40-series encoder manages about 198 fps at that size with P1 low-latency CBR, and about 93 fps with P3. So start at P1. P3 needs `split_encode_mode` across two encoders.
- FFmpeg's NVENC wrapper reconfigures bitrate on a live encoder. Use that for adaptation instead of reopening it.

**Network.** [iroh](https://docs.rs/iroh): QUIC, hole punching, encrypted relay fallback. It reached 1.0 in June 2026, so work from docs.rs for the version you pin, not from memory.
- Send each video frame on its own unidirectional stream, and audio as datagrams. Move video to datagrams with Reed–Solomon FEC only if the impaired-link test in phase 3 fails with streams.
- Encode once and send the same bitstream to every viewer. Adapt bitrate to the slowest viewer, down to a floor. Tell a viewer below the floor that their connection is too slow, and stop sending to them, so the others keep their quality.
- iroh's public relays are rate limited. When a connection is relayed, say so on both sides, reduce quality to what fits, and mention `--relay`.

**The code is the only credential.** It is four random words from the EFF large list (about 52 bits), new for each session.
- Stretch it with Argon2id, then use HKDF to derive two independent secrets: the host's iroh secret key and a join key. The viewer derives the same host key and dials its public ID, which is why no rendezvous server is needed.
- The host's public ID is visible to discovery and relay servers, so dialing it proves nothing. Before the host sends anything, the viewer must prove it holds the join key with a MAC bound to this connection through the TLS exporter (`export_keying_material`).

**Audio.** WASAPI loopback, Opus, 48 kHz stereo.
- Monitor share: use process loopback in exclude mode on Discord's process tree, so friends don't hear their own voices echoed back.
- Window share: capture only that app's process tree.

## This machine

RTX 4080 SUPER (two NVENC engines), 3440×1440 at 144 Hz, Windows 11 build 26300. Visual Studio Build Tools 2019 is installed. Rust and FFmpeg are not. List everything you need to install and ask me once, up front.

My monitor can't show 5120×2160, so prove that size with a synthetic source. `beam bench` runs GPU-generated, high-motion frames through the real pipeline and exits in about a minute. Each frame carries a machine-readable frame number, so the decoded output can be checked. It reports:
- fps delivered, frames lost, and frames wrong
- p50/p95/p99 latency for each stage and end to end
- bitrate, CPU use and GPU engine use

## Phases

Work in order. A phase is done when its gate passes on this machine. Commit then, and add the measured numbers to `BENCHMARKS.md`. If a gate still fails after a real attempt, keep the gate as written and bring me the numbers, the bottleneck and your options.

1. **Tracer bullet.** Synthetic source → encode → in-process channel → decode → window, plus `beam bench`.
   *Gate:* 5120×2160@120 for 60 s, at least 99% of frames delivered and none wrong, end-to-end p95 at or below 40 ms, under one CPU core in total.
2. **Real capture.** Monitor and window capture, cursor included, frames paced evenly to the target fps.
   *Gate:* 3440×1440 at 118 fps or more over 60 s of moving content, both with the GPU idle and with a heavy 3D load running. Record WGC and Desktop Duplication side by side.
3. **Network.** Codes, join proof, multiple viewers, adaptation, recovery.
   *Gate:* separate host and viewer processes hold the phase 1 numbers over loopback. With 30 ms RTT and 1% loss, the stream has no freeze over 250 ms. It also holds at least 30 Mbps there; default QUIC congestion control would fall to about 4, so supply a loss-tolerant controller. When capacity drops to a third, it recovers within 2 s without latency building up. A wrong code and a missing join proof are both rejected, with tests. Simulate the link without installing a kernel driver.
   *Then stop:* give me a zip and exact steps to test with a friend over the internet.
4. **Audio.**
   *Gate:* audio and video within 50 ms of each other, no drift over 10 minutes, and a test that audio from an excluded process stays out of the stream.
5. **Everyday use.** Reconnect after a network drop; window resize and monitor mode changes mid-stream; HDR desktops tone-mapped to correct SDR; a plain one-line error when a GPU lacks HEVC encode or decode; AV1 when the host can encode it and every viewer can decode it in hardware; README and release zip.
   *Gate:* each item exercised for real, or listed plainly as untested with the reason. AMD and Intel paths will be untested here.

## Out of scope

Voice, chat, webcam, remote control, recording, browser viewer, macOS, Linux, GUI launcher, custom codes. Keep the code small enough that I can read all of it.

Start by checking the pinned versions of iroh, FFmpeg and its Rust bindings against this design. Then send me the install list and any design problem you found, and begin phase 1 once I approve the installs.
