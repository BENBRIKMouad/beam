<img src="assets/icon.svg" width="64" height="64" alt="">

# screen-share

Created in [T3 Code](https://t3.codes).

`beam` is croc, but for screen sharing: one person gets a code, the others type it, and the picture and sound go
straight between their PCs. It is made for high frame rates and wide screens, up to 5120x2160 at 120 fps.

```
> beam                          share the primary monitor
  Code: maple-orbit-tundra-fig  (copied to clipboard)
  + viewer 1 joined, direct, 18 ms, 3440x1440@120, up to 35 Mbps

> beam maple-orbit-tundra-fig   watch (F11 fullscreen, M mute, S stats, Esc quit)
```

## Using it

Everyone needs Windows 11 and a GPU that decodes HEVC video, which nearly all from the last eight years do. Sharing also needs
one that encodes it. **That works on NVIDIA. AMD and Intel are supported in theory, but have never been tried.** Unpack the zip anywhere and run `beam`
in a terminal. Nothing is installed.

| To | Run |
|---|---|
| share another monitor or one window | `beam --list`, then `beam --monitor 2` or `beam --window "title"` |
| send less, for a slow upload | `beam --bitrate 15`, `--fps 60` or `--size 1920x1080` |
| share without sound | `beam --no-audio` |
| let more than 4 people watch | `beam --max-viewers 6` |

- **Sound.** Sharing a monitor sends everything you hear except Discord, so friends do not hear themselves. Sharing a
  window sends only that program's sound. Apps from the Microsoft Store may stay silent when shared as a window.
- **Sharing both ways** at once makes an echo, because each side also records what it hears from the other. One of you
  should press M in the viewer, or share with `--no-audio`.
- **Upload.** Every viewer gets their own copy, so three viewers at 35 Mbps need 105 Mbps. The stream adapts by itself,
  and everyone gets what the slowest link can take.
- **Direct or relayed.** `beam` says which. When no direct connection is possible, a public relay carries the stream
  (still encrypted, and unreadable to the relay), limited to 8 Mbps. With your own
  [iroh relay](https://docs.iroh.computer/), give `--relay URL` on both sides.
- **The code** is the only key. Anyone who has it can watch until you stop, so send it privately. Each share gets a new one.
- **Resizing, HDR and dropped connections** are handled while sharing. Watchers whose connection drops return by
  themselves within a minute.

The first run may bring up the Windows firewall. Allowing it makes a direct connection more likely.

## How well it does

`beam bench` measures the pipeline on this PC with generated 5120x2160 video at 120 fps. `--link lossy` does so over a
simulated bad network, and `--capture` measures real capture. Results are in [BENCHMARKS.md](BENCHMARKS.md), and what it
was built to do is in [PROMPT.md](PROMPT.md).

## Building

You need [Rust](https://rustup.rs) with the Visual Studio C++ build tools, and LLVM (`scoop install llvm`). Unpack the
`ffmpeg-n9.1-latest-win64-lgpl-shared-9.1` build from [BtbN](https://github.com/BtbN/FFmpeg-Builds/releases) to
`third_party/ffmpeg`, then:

```
cargo run --release -- bench
.\release.ps1                     builds the zip
```
