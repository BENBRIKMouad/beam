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
  four runs. Cause unknown; watch for it in phase 2.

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
than a real desktop or game, so compare again with real capture in phase 2.
