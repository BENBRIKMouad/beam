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

## Phase 4: sound (2026-12-23)

A separate program plays a very quiet click every second, and Windows' own recording of what each side plays tells when
it was heard. "Behind" is how much longer the sound took than the picture made at that moment. 3440×1440@120.

| `beam bench --link` | Gate | clean, 10 minutes | lossy, 24 s | squeeze, 24 s |
|---|---|---|---|---|
| Sound behind the picture, median | ≤ 50 ms | **40.5 ms** | 26.3 ms | 44.2 ms |
| range | ≤ 50 ms | 32.6 to 50.0 ms | 15.5 to 49.1 ms | 39.0 to 149.4 ms |
| first tenth / last tenth of the run | no drift | 41.5 / 35.7 ms | | |

- Of the 600 clicks in ten minutes, one was over the limit, by less than 0.1 ms, 1.4 s after the start. In shorter runs the first
  seconds reached 51 ms on a clean link and 65 ms on a lossy one, while the player still learns the link.
- When the capacity suddenly drops to a third, sound trails by up to 150 ms for about two seconds.
- Sound takes about 58 ms from host to viewer, and nearly all of that is Windows, which records and plays in blocks of
  10 ms. The picture is much quicker, so it waits up to 20 ms when sound would otherwise be more than 40 ms behind.
  That costs about 5 ms on a clean link, and nothing when muted or with `--no-audio`.
- Both sides ran on one PC, so they shared a clock. Clocks that disagree are covered by a simulation in
  `src/sound.rs`: ten minutes at ±200 ppm. Sound stays within 6 ms of the moment the player aims for,
  not counting the 3 seconds after it changes that aim, which it does for a quarter of the time in that simulation.
- The test `an_excluded_program_stays_out_of_the_stream` plays two real tones and records like a share does: the
  excluded one is 100,000 times weaker, the other comes through. It uses a stand-in, not Discord itself.

### Fixed after a review of phase 3

- A route that becomes longer, a hiccup of 0.3 s or a viewer who vanishes no longer lowers the quality for everyone.
- Someone without the code can no longer make the host set aside much memory. Sixteen silent connections at a time
  can still keep others out until they time out, 5 s later. Only someone who knows the code's public half can do that.
- "Bitrate" above is what the encoder produced. "Longest freeze" counts from the first frame to the last.

## Phase 5: everyday use (2026-12-23)

The network gates again, now that two PCs with a GPU that can do AV1 use it. 5120×2160@120.

| `beam bench --link` | clean, 60 s | lossy, 60 s | squeeze, 24 s |
|---|---|---|---|
| Frames shown | **99.83%** | 98.14% | 97.88% |
| Frames wrong | **0** of 7191 | 0 of 7189 | 0 of 2824 |
| Made to on screen, p50 / p95 | 17.0 / **20.5 ms** | 65.3 / 83.6 ms | 43.4 / 54.1 ms |
| Longest freeze | 22 ms | **44 ms** | 290 ms, while adapting |
| Bitrate | 79.1 Mbps | **79.1 Mbps** | 43.4 Mbps |
| Back in time after the capacity drops | | | **0.50 s** |
| CPU, both processes | **0.19 cores** | 0.27 cores | 0.30 cores |

AV1 takes about 6 ms longer to decode than HEVC at this size. Waiting for sound adds little here, because that already
leaves more time for it. Capture under full GPU load, 20 s at `--load 8`:
119.7 different pictures per second.

| Item | How it was exercised | Result |
|---|---|---|
| Reconnecting | `--link outage`, 3440×1440 | after 2 s without network: picture back in 0.2 s; after 8 s: in 1.2 s |
| | real program, host frozen for 10 s | "Connection lost. Reconnecting...", then watching again by itself |
| Window resized | real program, 801×601 to 1500×900 | sharp at the new size |
| Window resized, then still | test with a real window | the whole new picture arrives; before, it stayed cut off |
| Monitor mode changed | real program, 3440×1440 to 1920×1080 and back | followed both times |
| HDR desktop | real program, HDR switched on and off, plain white at 480 nits | six test colours identical in the viewer, before, during and after |
| Sound in the real program | a humming window shared by title | as loud for the viewer as at the source, silent after M |
| GPU without HEVC | Windows' software GPU, and a size beyond the real one | one plain line each, see `a_gpu_without_video_gets_a_plain_answer` |
| AV1 | tests, and all of the above | used only while everyone watching can decode it |

### Not tested

- **AMD and Intel encoders.** The code has never run, for want of the hardware. A review compared it with
  FFmpeg's source and found mistakes that would have stopped both at the first frame. Those are fixed, so expect more.
  Watching uses the same Direct3D decoder on every GPU, but has only been tried on NVIDIA.
- **Two PCs, two homes.** Everything ran on one PC. That includes relayed connections, `--relay`, and sound on two
  clocks. Real connections did start on a public relay for a moment before they became direct.
- **Several viewers with different links** over a real network. Tests cover two viewers and who sets the rate.
- **A real old GPU** without HEVC, a second monitor, unplugging a monitor, HDR content brighter than plain white in a
  real game, and laptops with two GPUs.
- **Discord itself** with someone talking. The exclusion was tested with a stand-in program.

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
than a real desktop or game. AV1 at P1 takes as long as HEVC (2.59 and 1.53 ms), and scores 1 dB lower on that pattern.

Ordinary content says otherwise. PSNR of a page of code and of a photo, scrolling at 840 pixels per second,
3440×1440@120, with the bitrate actually used:

| Limit | HEVC, code | AV1, code | HEVC, photo | AV1, photo |
|---|---|---|---|---|
| 35 Mbps | 29.4 dB (28) | 29.5 dB (34) | 38.9 dB (33) | 39.7 dB (44) |
| 12 Mbps | 28.4 dB (12) | 28.9 dB (15) | 36.4 dB (13) | 37.6 dB (15) |
| 6 Mbps | 26.6 dB (6) | **27.1 dB** (6) | 32.7 dB (6) | **34.0 dB** (6) |

So AV1 helps most when the link is slow. This comparison was a one-off and is not in the repository.
