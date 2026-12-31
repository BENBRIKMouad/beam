<div align="center">

<img src="assets/night.svg" width="88" height="88" alt="">

# beam

**Share your screen with friends, straight from PC to PC.**

Up to 5120x2160 at 120 fps, encrypted. No account, no subscription, no ads.

[![Download](https://img.shields.io/github/v/release/BENBRIKMouad/beam?label=download&color=e11d48)](https://github.com/BENBRIKMouad/beam/releases/latest)
[![Checks](https://github.com/BENBRIKMouad/beam/actions/workflows/check.yml/badge.svg)](https://github.com/BENBRIKMouad/beam/actions/workflows/check.yml)
[![MIT licence](https://img.shields.io/badge/licence-MIT-blue)](LICENSE)
![Windows 11](https://img.shields.io/badge/Windows-11-0078D4)

**[Download](https://github.com/BENBRIKMouad/beam/releases/latest)** · [Guide](GUIDE.md) · [Security](GUIDE.md#security-and-privacy) · [What is new](CHANGES.md) · [Report a problem](https://github.com/BENBRIKMouad/beam/issues)

<img src="assets/app-home.png" width="800" alt="The home page of beam: the windows to share, three paired friends, and the field for a code">

</div>

## How it works

![Your PC sends picture and sound, encrypted, straight to your friend's PC. Send five words, compare the number, watch.](assets/how-it-works.svg)

[Download the zip](https://github.com/BENBRIKMouad/beam/releases/latest), unpack all of it, and open `beam-app.exe`. Nothing is installed.

<sub>If your networks allow no direct way, a relay passes the stream on. It cannot read it, but it is [much slower](GUIDE.md#slow-or-relayed-connections).</sub>

## A look inside

| | |
|:---:|:---:|
| <img src="assets/app-picker.png" alt="Choosing what to share, and who can watch"> | <img src="assets/app-sharing.png" alt="The page of a running share, with the code and the viewers"> |
| **Pick** a window or a monitor | **See** who is watching |
| <img src="assets/app-question.png" width="300" alt="A question with a number of six digits"> | <img src="assets/app-watching.png" alt="A friend's screen with controls over it"> |
| **Decide** who gets in | **Watch** in full screen or a mini player |

## Why beam

| | |
|---|---|
| 🎮 **Made for games** | High frame rates, a small bar on top, shortcuts from inside any program |
| 🔒 **Private** | You let each person in. [Private mode](GUIDE.md#private-mode) uses no public server to connect |
| 🤝 **Friends** | Pair once, and never type a code again |
| 🎺 **Soundboard** | Everyone who watches hears it. Friends can play it too, until you say no |
| 📶 **Adapts by itself** | The picture follows your connection, within the total upload limit you set |
| 🔄 **Signed updates** | One click, and the old version returns if the new one does not start |

## Smooth, even on a bad connection

![Frames per second out of 120. Good connection: 118; 8% of packets lost: 117; 250 ms round trip, 1% lost: 115; Stalling Wi-Fi, 2% lost: 109; 10 Mbps, congested router: 58; 3 to 40 Mbps, always changing: 42; 4 Mbps: 28; 1 Mbps: 25. On a good connection, 95% of frames are shown within 19 ms.](assets/speed.svg)

[All measurements, and what was not tested](BENCHMARKS.md)

## What you need

| | NVIDIA | AMD | Intel |
|---|:---:|:---:|:---:|
| **Watch** | ✅ | ✅ | Should work, not tried |
| **Share** | ✅ | ✅ up to 2560x1440 at 60 fps, on one laptop | Should work, not tried |

Windows 11, a graphics card from the last eight years or so, and the same version of beam for everyone.

> [!IMPORTANT]
> Only watch people you trust, and mind what is on a monitor before you share it. [What beam protects, and what it does not](GUIDE.md#security-and-privacy)

## More

| I want to | Go to |
|---|---|
| use beam in a terminal | [Command line](GUIDE.md#command-line) |
| fix a slow or relayed connection | [Slow or relayed connections](GUIDE.md#slow-or-relayed-connections) |
| build it myself | [Building](GUIDE.md#building) |
| fix a translation | [`app/lang`](app/lang) |

---

[MIT licence](LICENSE), with parts under [their own](licences/NOTICE.txt). Built with [Slint](https://slint.dev), [iroh](https://www.iroh.computer), [FFmpeg](https://ffmpeg.org) and [GStreamer](https://gstreamer.freedesktop.org), in [T3 Code](https://t3.codes).

<!-- Slint's royalty-free licence asks for this badge on a public page. Keep it visible. -->
[<img src="https://raw.githubusercontent.com/slint-ui/slint/master/logo/MadeWithSlint-logo-whitebg.png" alt="Made with Slint" height="48">](https://slint.dev)
