# Benchmarks

Measured on an RTX 4080 SUPER (driver 621.01), Ryzen 7 7800X3D, 3440×1440 144 Hz monitor, Windows 11 build 26300,
with FFmpeg n9.1-55-g7b14643730 up to version 0.4.0, and with GStreamer 1.28.9 in the last chapter. Reproduce with `beam bench`.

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
  1.3 s after typing it. For two PCs on two connections, see the end.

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

- **AMD and Intel encoders.** AMD has been measured since, see version 0.2 at the end. The code for Intel has never run, for want of the hardware. A review compared it with
  FFmpeg's source and found mistakes that would have stopped both at the first frame. Those are fixed, so expect more.
  Watching uses the same Direct3D decoder on every GPU, but has only been tried on NVIDIA.
- **`--relay`** with a relay of one's own, and how well sound keeps up between two PCs with their own clocks.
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

## Two PCs on two internet connections (2026-12-23)

A desktop (RTX 4080 SUPER, Ethernet) shared 3440x1440@120 with a moving picture. A laptop (AMD graphics, Wi-Fi) on another
connection watched. The limit was 35 Mbps, and each run lasted about 18 s.

| Way | Before | After |
|---|---|---|
| Plain internet | relayed, 230 to 250 ms, no usable picture | **direct, 16 to 19 ms**, up to the full 35 Mbps, 0.1% lost. 3 of 3 runs |
| Tailscale on both | direct, 13 to 18 ms, but down to 5 to 8 Mbps with "10% lost" | full 35 Mbps, 0.0 to 0.3% lost. 3 of 3 runs |
| Public relay | up to 8 Mbps assumed, 3 frames in 60 s | carries about 0.4 Mbps: see the next section |

- **Why there was no direct connection.** The desktop's router blocks a friend for good on any port that the friend tried
  before the desktop sent them something from it. iroh lets the viewer go first. A test with plain packets showed it: 0 of
  about 80 arrived on a port the laptop had tried first, and 80 on one where the desktop went first. So when a viewer
  sees no direct connection after a second, the host now connects back to them, from a new port. Joining takes 6 s then.
- When both routers are like that, there is still no direct connection.
- **Lost packets that were not lost.** Packets overtake each other on real links, and QUIC took the late ones for lost. It
  now waits 1.5 round trips instead of 1.125, and for 100 later packets instead of 3. On `--link lossy`, where packets do get
  lost, that costs time: 83 ms from made to on screen in the middle, 108 ms at p95, at 3440x1440.
- **A queue of several seconds**, as on the public relay, was taken for a longer route, and the rate went up instead of
  down. A viewer whose relay cannot carry even 0.3 Mbps is now told so after a few seconds.

## Bad connections (2026-12-23)

`beam bench --link`, 3440x1440@120, up to 35 Mbps, 24 s each. "Before" is the state after phase 5. The picture is generated
and very hard to encode, so real games and desktops look better than this at the same bitrate.

| `--link` | What it is like | Pictures per second, before / after | Made to on screen, p50 / p95, before | after | Longest freeze after |
|---|---|---|---|---|---|
| `slow` | 4 Mbps | 5.5 / **28.4** | 255 / 475 ms | **72 / 80 ms** | 0.19 s |
| `crawl` | 1 Mbps | thrown out / **25.4** | none | **85 / 113 ms** | 1.7 s, at the start |
| `queue` | 10 Mbps, and a router that queues 2 s | 49.3 / **58.0** | 68 / 212 ms | **62 / 75 ms** | 0.26 s |
| `swing` | 3 to 40 Mbps, changing every 4 s | 21.3 / **41.8** | 76 / 340 ms | **71 / 86 ms** | 0.56 s (before: 1.2 s) |
| `wifi` | stalls of 20 to 200 ms, 2% lost each way | 110.2 / 109.2 | 146 / 256 ms | 159 / 274 ms | 0.21 s |
| `far` | 250 ms round trip, 1% lost each way | 77.9 / **114.8** | 420 / 513 ms | 642 / 688 ms | 0.34 s |
| `storm` | 8% lost each way | 117.5 / 116.8 | 170 / 217 ms | 167 / 184 ms | 0.11 s |
| `relay` | a real public relay, 0.4 Mbps, 20 s | gave up / **10.5 to 12.2** | none | 240 to 656 / 240 to 1020 ms | 0.3 to 0.6 s |

The older gates with the same build: `clean` 118.4 pictures per second and 14 / 19 ms, `lossy` 116.5 and 80 / 94 ms, `squeeze` back
in time after 0.70, 0.99 and 0.71 s, `outage` picture back 0.1 s after a gap of 2 s and 1.2 s after one of 8 s.
Just before the last fixes, 5120x2160@120 on a clean link gave 118.9 pictures per second and 31 / 34 ms, and capturing at `--load 8` gave
119.7 different pictures per second.

What changed:

- **Fewer or smaller pictures instead of ugly ones.** The encoder tells how coarse each picture came out. When that gets bad, the
  stream goes from 120 to 60 per second, then to two thirds, half and a third of the size, and back up when there is room. A still
  desktop stays sharp, because it needs few bits.
- **Keyframes that fit.** NVENC made keyframes about eight times larger than allowed after each change of the bitrate: 310 KB
  where 40 were asked for, so everything behind them came late. For reduced pictures it now encodes in two passes. At full size
  that would take too long, and with AV1 the quarter-size variant went up to 23% over the bitrate.
- **Frames that wait on the host are dropped** when a link shrinks, not only those on their way.
- **Careful attempts** at a higher rate, taken back within a quarter of a second if the link does not have it.
- **A lone viewer** can go down to 0.3 Mbps. With several, the limit stays at a twelfth of the full rate, because all get
  the same stream. Sound uses less on slow links, down to 40 kbps.

Known limits:

- On `far`, more pictures arrive, but later: they wait long enough for a lost packet to be sent again. Sound is still far behind or
  ahead there at times.
- On `crawl`, the first two seconds show almost nothing, because the link is unknown until it is full. About 10 pictures of 610
  there failed the check of their burnt-in number, probably because they are that small and coarse.
- Real bad links were not tested, apart from the relay.

## Locked-down decoder (2026-12-23)

`beam bench` with and without `--sandbox`, generated picture, 120 fps, two runs each of 8 and 10 s.

| Size | Decoder | Pictures per second | Made to on screen, p50 | p95 |
|---|---|---|---|---|
| 3440x1440 | normal | 119.6 / 119.7 | 15.0 / 15.4 ms | 19.3 / 19.6 ms |
| 3440x1440 | `--sandbox` | 118.0 / 118.5 | 16.6 / 16.2 ms | 19.7 / 21.8 ms |
| 5120x2160 | normal | 119.6 / 119.6 | 16.0 / 17.0 ms | 20.0 / 19.8 ms |
| 5120x2160 | `--sandbox` | 117.5 / 118.0 | 17.5 / 16.9 ms | 24.2 / 20.0 ms |

So it costs up to about 2 ms in the usual case. The pictures that are missing are those of the first 0.1 to 0.2 s, while the second
process starts. Pictures stay on the GPU: both processes use the same textures.

Between the desktop (NVIDIA) and a laptop (AMD, its screen at 60 Hz) on another internet connection, the viewer showed 55 to 60
pictures per second with it and 58 to 60 without, with the same buffer of 28 to 30 ms.

The gates from `PROMPT.md` with this version, 5120x2160@120 for 60 s:

| Run | Pictures delivered | Made to on screen, p50 / p95 | CPU | Wrong pictures |
|---|---|---|---|---|
| one process | 99.96% | 16.4 / 20.0 ms | 0.10 cores | 0 of 7198 |
| one process, `--sandbox` | 99.72% | 16.6 / 20.1 ms | 0.09 cores | 0 of 7198 |
| `--link clean` | 99.54% | 25.0 / 28.2 ms | 0.19 cores | 0 of 7167 |

In one earlier run with `--sandbox`, 1 of 1198 pictures counted as wrong. That did not happen again in the next 47,000 or so. The likely
cause was the check itself, which could copy a picture into a texture that was still being read. It no longer does.

## The engine as a library (2026-12-23)

`beam` before and after, in turns: `bench --link clean --seconds 12`, 5120x2160@120.

| | Pictures delivered | Made to on screen, p50 / p95 | CPU |
|---|---|---|---|
| before | 97.64% / 97.71% | 24.0 / 34.7 and 23.7 / 33.6 ms | 0.19 / 0.20 cores |
| after | 97.71% / 97.64% | 24.4 / 31.4 and 23.8 / 32.2 ms | 0.20 / 0.20 cores |

The missing pictures are those of the first third of a second. Over 60 s with `--sandbox`, 99.51% were delivered.

## The app's window (2026-12-23)

So far with made-up data. A 3440x1440 monitor at 144 Hz, the window beyond its edge, going through every screen and movement.

| | Budget | Measured |
|---|---|---|
| From one picture to the next | 6.94 ms | 6.90 ms, p99 7.11 |
| Late by a picture or more | < 1% | 0.18% |
| Work for each picture, median | | 0.22 ms |
| CPU while nothing moves | 0% | 0% on every screen |
| Private memory | 100 MB | 63 to 104 MB |

Whether it costs the video something: `bench --capture --load 6 --seconds 12`, which draws like a heavy game, in turns with the
window moving all the time or not there.

| | Pictures delivered | Made to decoded, p50 / p95 | The game draws |
|---|---|---|---|
| without the app | 1437 / 1437 of 1440 | 8.5 / 12.6 and 8.4 / 12.7 ms | 169 fps |
| the app moving | 1437 / 1437 of 1440 | 7.3 / 10.6 and 7.3 / 10.6 ms | 180 fps |

It takes no picture from the video. Why the game is even faster then is unknown; perhaps the GPU clocks higher. The window itself
suffers more: next to that load, 0.8% and 2.6% of its pictures were late, and one took a quarter of a second.

Not measured: a second monitor with another refresh rate, the window in plain sight, and other graphics cards.

## The app at work (2026-12-24)

The app does what the command line does, with the same engine. Both ran in turns, three rounds of about 11 s each, with a generated
3440x1440@120 picture. Host and viewer were on the same PC, over the internet code path.

| | Command line | App |
|---|---|---|
| Watching: pictures per second | 119.4 to 120.1 | 120.0 |
| Watching: made to shown, p50 of each round | 9.2 to 16.7 ms | 8.9 to 12.0 ms |
| Sharing: pictures per second | 117.0 to 118.4 | 118.2 to 118.4 |
| Sharing: made to shown, p50 of each round | 11.3 to 19.7 ms | 7.7 to 15.5 ms |
| Sharing with `--load 6`: pictures per second | 55 to 72 | 51 to 85 |

With load, the GPU is full, and the viewer has to share it with the game and the host. That is why both are so low and vary so much. Between
two PCs, only the host's part of it counts (see phase 2).

| | Budget | Measured |
|---|---|---|
| Start to a window that can be used | 1 s | 0.38 s |
| Click on "Share" to its page | 0.1 s | 0.04 s |
| Click on "Share" to the code | | 3.5 to 4.6 s, of which nearly all is connecting (command line: 3.7 to 3.9 s) |
| Click on "Watch" to the video's window | 1.5 s, without connecting | 1.2 s with it, and the first picture about 0.3 s later |
| Answer to a click | 0.1 s | at most 3 ms in the window's own thread |
| Private memory at home | 100 MB | 100 MB |
| in the picker, with previews | | 171 to 173 MB |
| sharing, watching | | 210 to 218 MB, about 200 MB, both steady |
| CPU at home, sharing with nobody watching | | 0%, 0.4% of one core |

### Found on the way

- **A laptop with AMD graphics showed 6.7 pictures per second** as soon as more than 60 per second arrived, in the app and in the command line with
  `--sandbox`. The locked-down decoder handed over pictures that its GPU had only been asked for, without a limit, so they piled up, and the
  screen had to wait for all of them. Now at most two are in progress. On battery, its screen at 60 Hz, one minute each, in turns, from
  the sixth second on:

  | | Pictures per second | Seconds below 55 | Behind the best, on average |
  |---|---|---|---|
  | before, 15 s | 6.7 | all | up to 480 ms, growing and jumping back |
  | app | 58.2 / 59.5 | 6 / 2 of 56 | 6 / 4 ms |
  | command line, without `--sandbox` | 60.0 / 58.8 | 0 of 56 / 3 of 55 | 2 / 9 ms |

  The short dips are in both. In most, few pictures arrive for a second and too many in the next.
- **A minimized terminal halved the frame rate.** Windows slows the clocks of programs without a window in sight, and a share sent 60 pictures
  per second instead of 120, 40 to 110 ms late instead of 15. beam now asks Windows not to do that. The app itself was not affected.
- **The video's window could stay black for 1.7 s**, because Windows took that long to start the locked-down decoder. This depended on the build, and
  the virus scanner is the likely reason. It starts before connecting now.

Not measured: Intel graphics, sharing from AMD graphics for longer than a short test, exclusive full screen, sleep and wake-up, and a change
of network during a share. The laptop ran everything here except the change for minimized terminals.

## Version 0.2 beside the clock (2026-12-24)

The app stays when its window is closed. Two copies ran on one PC, for 20 s each, with "Tell me when a friend shares" switched on in one of them.

| | Budget | Measured |
|---|---|---|
| CPU beside the clock | 0.1% of one core | 0% to 0.08%; 0.11% once, shortly after the start |
| Private memory, never opened | 100 MB | 81 MB |
| after sharing or watching | | 141 and 135 MB, so above it |
| First start to the first page | 1 s | 0.4 s |
| A friend shares, until it says so | | 4.1 s |
| Click on the friend to the video | | 1.4 s |

With a monitor shared, 0% of the app's windows could be seen in a capture, now with the small bar among them (`app\hidden.ps1`).

### Over a game

A Direct3D program that fills the monitor stood in for the game (RTX 4080 SUPER, Windows 11). Real games were not tried.

| | Borderless | Exclusive full screen |
|---|---|---|
| The small bar | shows | cannot be seen |
| Pause shortcut | works | works |
| Somebody wants to watch | the question shows, the game keeps the keyboard | beam rings, and shows the question once the game is left |

Before this test, the question threw the game out of exclusive full screen.

### AMD graphics

`beam bench` on a laptop with AMD Radeon graphics built into the processor, on battery, 60 s each. It encodes, decodes and shows on the same PC.

| | Pictures per second | Convert and encode, p50 / p95 | Made to decoded, p50 / p95 | Wrong pictures |
|---|---|---|---|---|
| 1920x1080@60 | 59.5 | 8.9 / 13.0 ms | 14.3 / 22.6 ms | 0 of 3599 |
| 2560x1440@60 | 59.0 | 13.3 / 17.3 ms | 23.5 / 29.1 ms | 0 of 3589 |
| 3440x1440@120 | 54.2 | 17.9 / 21.1 ms | 28.9 / 33.6 ms | 0 of 3277 |

So this graphics card cannot send 120 fps at that size. The laptop and the desktop also shared with each other in the app, in both directions.

The desktop called a direct connection of 16 ms "Weak" then, because the picture was too calm to need the full rate. Now only a link that fell short
counts against it.

### The update button

From the public 0.2.0 to the public 0.2.1, with one click on the desktop (24 December 2026).

| | |
|---|---|
| Click to the download being checked and unpacked, 66 MB | 5.7 s |
| Click to the new version on the screen | 8.6 s |
| Files that differ from those in the zip of 0.2.1 | none |
| Settings, and a file of somebody's own in the folder | as before |

A new version that does not start was tried with a broken program: the old one was back by itself. A full disk and a power cut were not tried.

## Full colour and the router port (2026-12-25)

The full colour measured here, a picture three times as high, was never released. Since 2026-12-26 beam sends one twice as high, so these numbers do not hold for it.

The desktop, and the laptop with AMD Radeon graphics built into the processor (`0x1636`). The moving test picture is much harder than text.

### How much sharper

Code in an editor, 1920x1080@60, HEVC, before encoding against after decoding. More is better.

| | 15 Mbps | 30 Mbps |
|---|---|---|
| Usual colours | 35.4 dB | |
| **Full colour, as beam sends it** | **52.1 dB** | 55.4 dB |
| 4:4:4 of NVIDIA's encoder | 46.6 dB | 52.5 dB |

So the way that only NVIDIA cards have was not built. AV1 gave 59.9 dB at 15 Mbps, but at 3440x4320 with a low rate, NVIDIA's encoder makes keyframes of
420 to 1700 KB with it, and of 107 KB with HEVC. So full colour is always HEVC.

In the app, a window of 1002x936 with small coloured letters that stands still, 8 Mbps: 44.4 dB with "Full colour" switched on, and 21.2 dB without, from the
viewer's window. The first try gave 21.3 dB with it, because beam took a still picture for a PC that is too slow. The test picture always moves, so `beam bench`
had not shown that.

### How fast

| | Full colour | Pictures per second, of 60 | Encode, p50 |
|---|---|---|---|
| Desktop alone, 3440x1440, 200 Mbps | all the time | 59.7 | |
| Desktop alone, 2560x1440, 200 Mbps | all the time | 59.9 | |
| Laptop alone, 1920x1080, 8 Mbps | all the time | 57.9 | 14.5 ms |
| Laptop to desktop, 1920x1080, 8 Mbps, 4 runs | all the time | 58.5 to 58.7 | 13.8 to 14.8 ms |
| Desktop to laptop, 1920x1080, 8 Mbps, 3 runs | the first 4 s | 55.8 to 56.2 | |
| Desktop to laptop, 2560x1440, 13 Mbps, 4 runs | the first 4 s | 52.1 to 57.2 | |

- **When full colour goes off, the laptop's picture stands still for about 0.2 s**, because its decoder starts again. It also needs about a second to get going.
- **The laptop cannot share 1440 pixels in full colour.** It did 1360 high, which is 4080 for the encoder, and not 1440, which is 4320. The usual colours came by themselves.
- One picture of 1129 could not be read over the changing connection, six seconds after full colour had gone off. It did not happen again in 48 more runs,
  24 of them with full colour. Cause unknown. All other runs had none.

### Old and new

Without full colour, 0.3.0 and the new version differed no more than two runs of the same version do: on the desktop alone and on the laptop alone (one run each per case),
and between the two PCs in both directions, with 10 or more starts each, one picture and two.

### The router port

The desktop shares, the laptop watches, over the plain internet, two routers.

| | 0.3.0 | with the port |
|---|---|---|
| Until the friend is in | 6.2 to 6.8 s, 7 runs | **3.5 s, 8 runs** |
| First packet gets in if the friend sends first | 0 of 6 | 6 of 6 |

The port was open in the router's own list during the test, and gone from it afterwards, both times.

Not measured: Intel graphics, full colour on a real program for longer than a short test, and other routers.

## GStreamer instead of FFmpeg (2026-12-27)

Version 0.4.0 with FFmpeg against the same version with GStreamer 1.28.9. No picture was wrong in any run. In four runs in which 0.4.0 shared
from the laptop, one number was too coarse to read in one of its two places.

### How clear, and how fast the encoder is

A page of code at 3440x1440 on the desktop, one run each. dB while it scrolls / while it stands still, more is better.

| | FFmpeg | GStreamer as it comes | GStreamer with our change |
|---|---|---|---|
| Full colour, 12 Mbps | 50.93 / 53.26 | | 51.20 / 53.28 |
| Full colour, 5 Mbps | 46.03 / 51.70 | | 46.16 / 51.59 |
| Full colour, encode, p50 | 7.4 ms | 16.1 to 17.3 ms | 7.5 to 8.2 ms |
| Usual colours, encode, p50 | 1.5 ms | | 1.6 to 1.7 ms |

The change lets two encoders in the graphics card share one picture. See [vendor/gstreamer.md](vendor/gstreamer.md).

### On the desktop alone, 3440x1440 at 120 fps

| | Pictures per second, FFmpeg / GStreamer | Longest freeze | Keyframes |
|---|---|---|---|
| `clean` | 118.6 / 117.8 | 47 / 29 ms | 3 / 2 |
| `lossy` | 117.3 / 117.5 | 57 / 56 ms | |
| `wifi` | 115.8 / 114.0 | 138 / 173 ms | |
| `squeeze` | 59.2 / 60.3 | 541 / 568 ms | 12 / 7 |
| `outage`, 3 runs each | 76.8 / 77.5 | back 0.1 s after 2 s, and 0.3 to 1.3 s after 8 s, with both | 7 / 5 |
| `--capture` | 119.8 / 119.8 | | |
| `--capture --load 8` | 114.8 / 115.8 different ones | | |

One run each unless it says otherwise, so small differences mean nothing. **`outage` needs `--seconds 32`.** With 20, the pictures end while the line is still cut, and the test
waits for an end that never comes, with either version.

### On the AMD laptop alone, two runs each

| | Pictures per second, FFmpeg / GStreamer | Encode, p50 |
|---|---|---|
| 1920x1080 at 60 fps | 59.3 / 59.6 | 6.8 / 6.7 ms |
| 2560x1440 at 60 fps | 59.3 / 59.4 | 9.7 / 10.7 ms |
| 1920x1080 at 120 fps, on a screen with 60 | 58.7 / 59.3 | 6.2 / 8.0 ms |

### Between the two PCs, 10 starts each

2560x1440 at 60 fps, "Automatic", over the internet. The averages:

| | Desktop shares, FFmpeg / GStreamer | Laptop shares, FFmpeg / GStreamer |
|---|---|---|
| Shown in the first second | 30.6 / **50.6** | 49.4 / 50.2 |
| Longest freeze | 211 / **110 ms** | 150 / 147 ms |
| Keyframes | 6 / 5 | 5 / 5 |

- With two pictures at once from the desktop (1920x1080, 8 runs each), about 20 against **45** in the first second, and 300 against **125 ms** for the longest freeze.
- Before those, one of the first two such runs with GStreamer gave one of the pictures a low rate and 10 fps for about six seconds. It did not happen again. Cause unknown.
- 0.4.0 and the new version showed each other's pictures in both directions, also with full colour.
- The first try waited about 10 ms longer for each picture from the laptop. After a change of the bitrate, AMD's encoder starts over with a large keyframe, and it has to say that it builds on
  nothing. Otherwise the viewer takes it for a bad connection. There is a test for that now.

Not measured: Intel graphics, and AV1 from an AMD card.
