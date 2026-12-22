<img src="assets/icon.svg" width="64" height="64" alt="">

# screen-share

Created in [T3 Code](https://t3.codes).

`beam` is croc, but for screen sharing. It is being built in phases, described in [PROMPT.md](PROMPT.md). So far only
`beam bench` works: it runs generated video through the whole pipeline and measures it. Results are in
[BENCHMARKS.md](BENCHMARKS.md).

## Building

You need Windows 11, an NVIDIA GPU, [Rust](https://rustup.rs) with the Visual Studio C++ build tools, and LLVM
(`scoop install llvm`). Unpack the `ffmpeg-n9.1-latest-win64-lgpl-shared-9.1` build from
[BtbN](https://github.com/BtbN/FFmpeg-Builds/releases) to `third_party/ffmpeg`, then:

```
cargo run --release -- bench
```
