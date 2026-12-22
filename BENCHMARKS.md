# Benchmarks

Measured on an RTX 4080 SUPER (driver 621.01), Ryzen 7 7800X3D, 3440×1440 144 Hz monitor, Windows 11 build 26300,
FFmpeg n9.1-55-g7b14643730. Reproduce with `beam bench`.

## Phase 1: synthetic source to window, one process (2026-12-22)

| | Gate | 5120×2160@120, 60 s | 3440×1440@120, 20 s |
|---|---|---|---|
| Frames shown | ≥ 99% | **99.96%** (7197 of 7200) | 99.79% (2395 of 2400) |
| Frames wrong | 0 | **0** of 7200 | 0 of 2400 |
| Start to on screen, p50 / p95 / p99 | p95 ≤ 40 ms | 9.7 / **12.8** / 13.3 ms | 8.4 / 13.7 / 17.5 ms |
| Draw + convert + encode, p95 | | 3.2 ms | 4.6 ms |
| Decode, p95 | | 3.1 ms | 2.9 ms |
| CPU | < 1 core | **0.10 cores** | 0.10 cores |
| Bitrate | | 75.8 Mbps | 35.4 Mbps |

- "Start" is when the source begins drawing, so capture time is not included yet. "On screen" is the monitor refresh
  Windows reports for that frame; the panel's own response time is extra.
- Three frames are lost at the start of every run, while the decoder starts up.
- An earlier 15 s run at 3440×1440 skipped 15 frames before the encoder (99.00% shown). It did not recur in the next
  four runs, or in any phase 2 run. Cause unknown.

## Phase 2: real capture to decoder (2026-12-22)

A full-screen moving picture runs in its own process, like a game, and is captured, encoded and decoded. Each picture
has its own number burned in, so repeats and misses are counted from the decoded video. Gate: at least 118 different
pictures per second at 3440×1440, 60 s each, with the GPU idle and under heavy load.

| `beam bench --capture` | | `--load 5.5` | `--load 8` |
|---|---|---|---|
| Picture drawn at | 144 fps | 178 fps | 127 fps |
| GPU use (nvidia-smi) | about 40% | 96–98% | 99% |
| **Different pictures per second** | **120.0** | **120.0** | **119.5** |
| Frames lost | 0 of 7200 | 0 of 7200 | 0 of 7200 |
| Composed by Windows to decoded, p50 / p95 | 3.3 / 6.3 ms | 9.3 / 12.2 ms | 13.2 / 16.5 ms |
| Time between frames, p50 / p95 | 8.4 / 8.7 ms | 8.4 / 9.8 ms | 8.4 / 11.0 ms |
| CPU, without the picture's own process | 0.07 cores | 0.07 cores | 0.07 cores |

Sharing just the window gave 119.9 per second in both of the first two cases (12 s each).

### Capture method

Different pictures per second, 6–7 s runs. "First try" had no GPU priority and never waited for a picture. The second
pair had both changes below.

| Load | WGC, first try | Duplication, first try | WGC | Duplication |
|---|---|---|---|---|
| none | 119.9 | not valid | 119.8 | 119.8 |
| 5.5 | 119.9 | 119.7 | 119.8 | 119.8 |
| 8 | 109.3 | 70.9 | 118.2 | 117.3 |

Windows.Graphics.Capture was equal or better at every load. It also captures single windows and draws the pointer, so
the Desktop Duplication code is gone.

What fixed the full-GPU case:

- **Realtime GPU priority** for our process. Convert + encode p95 fell from about 13 to 8 ms. "High" priority and
  per-thread priority did nothing measurable. It needs no admin rights. Known risk, from Sunshine's documentation:
  NVIDIA's encoder may freeze with this setting when video memory is nearly full. Not tested here.
- **Waiting up to half a frame** for a new picture before repeating the old one. A game drawing at 127 fps often
  misses our 120 fps tick by a moment.

Rechecked after phase 3 changed how the wait works: 120.0 different pictures per second at `--load 8` over 60 s, waiting
up to 90% of a frame. Half a frame, timed precisely, gave only 116.

### Limits

- The picture is a stand-in. No real game was tested.
- 120 fps from a 144 Hz monitor shows every picture for one refresh, except that one in six is skipped. Motion is
  slightly uneven. Setting the monitor to 120 Hz avoids it.
- HDR, a second monitor and a window resized while shared were not tested.

## Phase 3: over the network, two processes (2026-12-22)

A separate host process sends generated 5120×2160@120 video to a viewer with a window. `beam bench --link clean|lossy|squeeze`.
The bad links are simulated by a small UDP relay inside the bench. The viewer only has an IPv6 address and the host only
an IPv4 one, so iroh cannot find a way around it.

| | Gate | Result |
|---|---|---|
| **Loopback**, 60 s: frames shown | ≥ 99% | **99.50%** (7164 of 7200) |
| frames wrong | 0 | **0** of 7177 |
| made to on screen, p50 / p95 / p99 | p95 ≤ 40 ms | 11.8 / **17.9** / 21.8 ms |
| CPU, both processes | < 1 core | **0.18 cores** |
| **30 ms round trip, 1% loss each way**, 60 s: longest freeze | ≤ 250 ms | **61 ms** |
| bitrate | ≥ 30 Mbps | **75.2 Mbps** |
| frames that arrived / were shown | | 100% / 98.1% |
| made to on screen, p50 / p95 | | 68.5 / 84.2 ms |
| **Capacity cut to a third**, 24 s: back in time after | ≤ 2 s | **0.49 s** |
| longest freeze while it adapts | | 176 ms (220–300 ms at 3440×1440) |
| made to window, 1 s after the cut | no build-up | 40 ms (31 ms before) |

- "Back in time" is the moment after which no frame is more than 50 ms later than usual and no gap exceeds 100 ms.
- The first second loses about 40 frames: the stream starts at half speed because the link is unknown, and every rate
  change makes NVENC produce a keyframe.
- With loss, frames are held about 50 ms so that resent packets still arrive in time. That is the cost of resending
  instead of sending spare data. The gate passes, so there is no error correction.
- A wrong code, a missing proof, a short one and one replayed from another connection are all refused, and get no video.
  See the tests in `src/share.rs`.
- Over the real iroh network, between two processes on this PC: the code appears after 3.7 s and the viewer's window
  1.3 s after typing it. Not yet tested between two homes, or through a relay.

## Encoder settings

Time for one frame to be drawn, converted and encoded, p50. Run with
`cargo test --release presets -- --ignored --nocapture`.

| Preset | Engines | 5120×2160 | 3440×1440 |
|---|---|---|---|
| P1 | 1 | 4.88 ms | 2.26 ms |
| **P1** (used) | 2 | **2.57 ms** | **1.37 ms** |
| P2 | 2 | 4.64 ms | 2.35 ms |
| P3 | 2 | 5.18 ms | 2.73 ms |
| P4 | 2 | 6.52 ms | 3.25 ms |

All five scored within 0.3 dB of each other, so the slower presets bought nothing here. The test pattern is much harder
than a real desktop or game, so this needs repeating on real content.
