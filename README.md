<img src="assets/night.svg" width="64" height="64" alt="">

# beam

`beam` is croc, but for screen sharing: one person gets a code, the others type it, and the picture and sound go
straight between their PCs. It is made for high frame rates and wide screens, up to 5120x2160 at 120 fps. There is no account,
and no server that could look. It comes as an app and as a command for the terminal, with the same engine in both.

![The first page: share my screen, watch with a code, and three paired friends](assets/app-home.png)

## The app

Get the zip from [the newest release](https://github.com/BENBRIKMouad/beam/releases/latest), unpack all of it, and open `beam-app.exe`. [START HERE.txt](app/START%20HERE.txt) says the rest in a minute.

| | |
|---|---|
| ![Choosing what to share, and who can watch](assets/app-picker.png) | ![The page of a running share, with the code and the viewers](assets/app-sharing.png) |
| Pick a window or a monitor, and who may watch | You see what viewers get, and who they are |
| ![A question with a number of six digits](assets/app-question.png) | ![A friend's screen with controls over it](assets/app-watching.png) |
| Nobody gets in before you compared the number | Volume, statistics, a mini player and full screen |

- **Friends.** Pair once with a friend, and neither of you needs a code again. If both of you want it, beam tells them when you share,
  and a green dot shows it. Each friend keeps a volume of their own.
- **Beside a game.** Close the window while you share, and a small bar stays on top, with pause and stop. Otherwise beam waits beside the clock.
  Press P over a video for a mini player that you can drag and resize. Shortcuts that work in every program pause the share, open beam, or mute
  the friend you watch.
- **Your upload.** Set a limit for everyone together, or choose between motion and sharp text. The picture adapts by itself.
- **Privacy.** While you share a monitor, viewers do not see beam's own windows, so no codes, numbers or names. Private mode works
  without any public server. You can also use a relay of your own.
- **Updates.** Friends need the same version. When there is a newer one, one click gets it, checks who made it, and starts beam again.
  Friends and settings stay, and the old version comes back if the new one does not start.
- **Languages.** English, German, Spanish and French. A machine translated the last three, and no speaker has checked them yet. Corrections are
  welcome: they are in `app/lang`.

Over a borderless game, the bar and the question show, and the game keeps the keyboard. Over a game in *exclusive* full screen, Windows shows
nothing else. The shortcuts work there. When somebody wants to watch, beam rings, and rings again every ten seconds, but shows the question
only once you leave the game, so that it does not throw you out of it. So let your friends in before you play, or pair with them.

The pictures show made-up data.

## The command

```
> beam                          share the primary monitor
  Code: copper-otter-lantern-walnut-quill  (copied to clipboard)
  ? Someone with the code wants to watch, from 203.0.113.7. Their number is 482 913.
    Let them in? Type y or n, then Enter.
y
  + viewer 1 joined, direct, 18 ms, 3440x1440@120, up to 35 Mbps

> beam copper-otter-lantern-walnut-quill   watch (F11 fullscreen, M mute, S stats, Esc quit)
```

### Using it

Everyone needs Windows 11 and a GPU that decodes HEVC video, which nearly all from the last eight years do. Sharing also needs
one that encodes it. **That works on NVIDIA, and on the one AMD laptop that was tried, up to
2560x1440 at 60 fps. Intel is supported in theory, but has never been tried.** Unpack the zip anywhere and run `beam`
in a terminal. Nothing is installed. The only files it keeps are small ones in `%LOCALAPPDATA%\beam`, and an
empty folder if you use `--sandbox`.

| To | Run |
|---|---|
| share another monitor or one window | `beam --list`, then `beam --monitor 2` or `beam --window "title"` |
| send less, for a slow upload | `beam --bitrate 15`, `--fps 60` or `--size 1920x1080` |
| share without sound | `beam --no-audio` |
| say how many friends you expect (4 if you do not) | `beam --max-viewers 2` |
| let everyone with the code in, without being asked | `beam --no-ask` |
| use no public server at all | `beam --private` |
| share and watch without codes from now on | `beam --pair` once, then `beam --paired` and `beam --watch anna` |
| watch someone you do not fully trust | `beam copper-otter-lantern-walnut-quill --sandbox` |

- **Sound.** Sharing a monitor sends everything you hear except Discord, so friends do not hear themselves. Sharing a
  window sends only that program's sound. Apps from the Microsoft Store may stay silent when shared as a window.
- **Sharing both ways** at once makes an echo, because each side also records what it hears from the other. One of you
  should press M in the viewer, or share with `--no-audio`.
- **Upload.** Every viewer gets their own copy, so three viewers at 35 Mbps need 105 Mbps. Everyone gets what the
  slowest link can take.
- **Bad connections.** The stream adapts by itself, several times a second. When there is not enough for a sharp picture, it
  sends fewer or smaller ones, and goes back once the connection recovers. Press S to see what you get. A lone viewer still
  gets a small picture and sound at 1 Mbps. With several, one who cannot keep up with a twelfth of the full rate is asked to
  leave, so that the others keep a good picture.
- **Direct or relayed.** `beam` says which. It tries hard to connect your PCs directly, which can take six seconds or so.
  Some networks do not allow it, such as those of some offices and mobile carriers. Then only a public relay is left
  (still encrypted, and unreadable to it). It is so slow that the picture is small and choppy, about 10 per second, and
  `beam` gives up when even that does not fit. Two ways out:
  - [Tailscale](https://tailscale.com) on both PCs. One of you shares their PC with the other in Tailscale, and `beam` finds
    that way by itself.
  - Your own [iroh relay](https://docs.iroh.computer/), with `--relay URL` on both sides.
- **Friends you share with often.** Run `beam --pair`, and send your friend the command it shows. Compare the number on both
  screens, and give each other a name. From then on, `beam --paired` shares with everyone you are paired with, without a code or
  a question, and they run `beam --watch` with your name. Nobody else can join such a share. It works in both directions.
  `beam --friends` lists them. `beam --forget anna` removes one, who is thrown out at once if you are sharing.
  The app shows the same friends. If you choose there to be asked about one each time, `beam --paired` asks too.
  Friends who join more than a day after you started may not find the share. Then start it again.
- **Private mode.** With `beam --private`, `beam` only uses Tailscale and the local network you are on. It contacts no lookup or relay
  server, and accepts no connections from elsewhere. It never falls back to the internet: if there is no way, it says so. Your
  friend needs the whole command that you see, such as `beam copper-otter-lantern-walnut-quill --private=100.101.102.103:51234`. It
  takes one address, over Tailscale or in the local network. Local means any network you are on, also in a café. People there
  could try to connect, but still need the code and your yes. The Windows firewall has to let `beam` in on that network. Tailscale itself still uses servers of its own to connect your PCs, and sometimes its
  relays. Those learn that your PCs are connected, but cannot read anything.
- **The code** is what a friend needs to ask. Send it privately. Each share gets a new one.
- **You decide who gets in.** `beam` beeps and asks, and until you type `y` they get no picture, sound or details. Let your
  friend read out the number on their screen: when it matches yours, it is them, and nobody sits in between. After a minute
  without an answer they are turned away, and can try again. Whoever was let in can come back without a question, until you stop sharing.
  A no is final, and after five of them nobody new gets in.
- **The code expires** once as many people as you expect were let in. Then only they can come back, also after closing `beam`.
  For one friend, use `beam --max-viewers 1`. A friend who changes to another PC counts as someone new.
- **Pause** with `Ctrl+Alt+P` (the left Alt key), also from inside a game, or with `p` and Enter in the terminal. Viewers see a black picture at
  once and hear nothing, and a sign at the top of your screen shows it until you go on. Games in exclusive full screen
  may cover the sign, so listen for the two tones: down for a pause, up for going on.
- **Everyone needs the same version** of `beam`. Others cannot connect.
- **Resizing, HDR and dropped connections** are handled while sharing. Watchers whose connection drops return by
  themselves within a minute.

The first run may bring up the Windows firewall. Allowing it makes a direct connection more likely.

## Safety

- **What is protected.** Picture and sound are encrypted between the PCs. Nobody gets in without the code and your yes, and
  guessing a code is hopeless. Someone who got hold of the code could pretend to be your friend, or sit between the two of
  you, but then the numbers do not match. With `--no-ask`, the code alone is enough. `beam` prints a line whenever someone joins, so look
  there if you are unsure who is watching.
- **What you share.** Sharing a monitor shows everything on it, including messages and passwords that pop up. Share one
  window instead when that matters, or pause.
- **What others learn.** People you connect with can see your IP address, as in most calls between two PCs. The public
  lookup and relay servers of [iroh](https://www.iroh.computer/) see it too, and when you are connected, but not what
  you share. With `--private`, neither is asked, so they learn nothing.
- **Pairing** gives the two PCs a secret of their own, which is never sent. Another friend's PC cannot use it, and the keys made
  from it change every day, so the public servers do not recognise you by them. They still see your IP address. The secret is in
  `%LOCALAPPDATA%\beam`, encrypted by Windows for your user. That does not stop programs you run yourself. If a friend's PC is
  lost or infected, run `beam --forget`.
- **Only watch people you trust.** Their video is decoded on your PC, and video decoders have had security holes.
- **The locked-down decoder.** With `--sandbox`, video and sound are decoded in processes of their own that cannot open your files,
  use the network, start programs or save files. Someone who takes over FFmpeg with a crafted video is stuck in there. It costs
  up to about 2 ms. `beam` stops with an error if Windows does not lock them down, and never goes on without.

  **It does not protect against everything.** The locked-down process still has to use your graphics driver, and a hole in the driver or in
  Windows itself can lead out of it. The parts of `beam` that talk to the network and show the picture run outside. Whoever takes it over
  can still show you anything in the `beam` window, freeze it or slow down your GPU, and read what Windows opens to every such process: Windows
  itself, installed programs, and much of your registry, such as environment variables and the names of files you opened lately. It has
  no network access to send any of that away. If you watch two people at once, one could get at the other's picture. So keep your graphics
  driver and Windows up to date, and still do not watch strangers.

  For this, `beam` gives the decoder the right to read `beam.exe` and the FFmpeg files next to it, and Windows makes a folder without files,
  `%LOCALAPPDATA%\Packages\beam.decoder`.
- **Telling friends that you share** is off until you switch it on in the app, and so is hearing of it. Whoever wants to hear of
  shares can be reached by their paired friends, and by nobody else, as long as the app runs. All that goes over that connection is who calls, and
  that they share now. The public servers see the address of that PC, but not who it belongs to or who its friends are. In private mode nobody is told
  anything.
- **Looking for new versions** happens only if you agree on the first page. The app then asks GitHub once a day for the newest number, and GitHub sees
  your IP address. Nothing is downloaded before you click, and nothing in private mode.
- **Updates are signed** with a key that is not on GitHub. The app takes only what is signed with it and newer than itself. So whoever takes over the
  GitHub account can hold an update back, but cannot put a program of theirs on your PC with it. The zip that you download by hand is not
  protected like that: you trust GitHub for it.
- **What watchers can do** is watch and listen. They cannot control your PC or reach your files.

## How well it does

`beam bench` measures the pipeline on this PC with generated 5120x2160 video at 120 fps. `--link` does so over a simulated
bad network, such as `wifi`, `slow` or `far`, and `--capture` measures real capture. Results are in [BENCHMARKS.md](BENCHMARKS.md), and what it
was built to do is in [PROMPT.md](PROMPT.md).

## Building

You need [Rust](https://rustup.rs) with the Visual Studio C++ build tools, LLVM (`scoop install llvm`), Git and
PowerShell 7. Then:

```
.\get-ffmpeg.ps1                  downloads FFmpeg to third_party/ffmpeg and checks it
cargo run --release -- bench
.\release.ps1                     builds the zip with both programs, and its SHA-256
```

`release.ps1` stops when FFmpeg is not that exact build, or when a Rust library has a known security hole. It fetches the
[RustSec](https://rustsec.org) list and compares it on your PC. Without a connection, `-AllowOffline` goes on without
a new list. After changing FFmpeg, touch `build.rs`, because Cargo does not notice by itself.

Every push is checked on GitHub: format, warnings, tests, and known security holes. Its PCs have no graphics card, so the tests that need one are left
out there, by name, and `publish.ps1` runs them before a release. To release a version, raise it in `app/Cargo.toml`, say what is new in
[CHANGES.md](CHANGES.md), push, and run `.\publish.ps1`. GitHub builds it, and the PC with the key signs it and makes it public.

## Licence

beam is under the [MIT licence](LICENSE). What it is built on keeps its own: FFmpeg the LGPLv3, Slint its royalty-free licence, the word list
CC BY 4.0, and each Rust library its own. They are listed in [NOTICE.txt](licences/NOTICE.txt), and their texts are in the zip.

## Made with

[<img src="https://raw.githubusercontent.com/slint-ui/slint/master/logo/MadeWithSlint-logo-whitebg.png" alt="Made with Slint" height="60">](https://slint.dev)

The app's interface is made with [Slint](https://slint.dev), the connections with [iroh](https://www.iroh.computer), sound and picture with
[FFmpeg](https://ffmpeg.org). Created in [T3 Code](https://t3.codes).
