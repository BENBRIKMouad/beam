<img src="assets/icon.svg" width="64" height="64" alt="">

# screen-share

Created in [T3 Code](https://t3.codes).

`beam` is croc, but for screen sharing. It is being built in phases, described in [PROMPT.md](PROMPT.md). Sharing over
the internet works, without sound so far.

```
> beam                          share the primary monitor
  Code: maple-orbit-tundra-fig  (copied to clipboard)
  + viewer 1 joined, direct, 18 ms, 3440x1440@120, up to 35 Mbps

> beam maple-orbit-tundra-fig   watch (F11 fullscreen, S stats, Esc quit)
```

`beam --help` lists the options. `beam bench` measures the pipeline on this PC with generated 5120x2160 video at 120 fps,
`--link lossy` does so over a simulated bad network, and `--capture` measures real capture.

Results are in [BENCHMARKS.md](BENCHMARKS.md).

## Building

You need Windows 11, an NVIDIA GPU, [Rust](https://rustup.rs) with the Visual Studio C++ build tools, and LLVM
(`scoop install llvm`). Unpack the `ffmpeg-n9.1-latest-win64-lgpl-shared-9.1` build from
[BtbN](https://github.com/BtbN/FFmpeg-Builds/releases) to `third_party/ffmpeg`, then:

```
cargo run --release -- bench
```
