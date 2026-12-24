# The beam guide

The details behind the [README](README.md). For a first share, [START HERE.txt](app/START%20HERE.txt) is enough.

[Using it](#using-it) · [Command line](#command-line) · [Security and privacy](#security-and-privacy) · [Building](#building)

## Using it

### Codes, and letting people in

- Each share gets a new code. Send it privately.
- Until you say yes, nobody gets picture, sound or details. Let your friend read out the number on their screen. If it matches yours, nobody
  sits in between.
- After a minute without an answer they are turned away, and can try again. A no is final, and after five of them nobody new gets in.
- Whoever was let in can come back without a question until you stop sharing.
- The code expires once as many people as you expect were let in. A friend who changes to another PC counts as someone new.

### Paired friends

- In the app, both click **Pair a friend**. In the terminal, run `beam --pair` and send your friend the command it shows. Compare the
  number, and give each other a name.
- A share for paired friends needs no code, and nobody else can join it.
- **Ask before paired friends join**, in the settings under Friends, is on at first: the app asks you about everyone in every share. Without it, the page of each
  friend says whether beam asks. It counts at once, also in a share that runs. The command only knows the pages of the friends.
- Paired friends who come with a code are recognised, so the app names them, and those you let in without a question get in like that there, too. Their PC
  proves it with the secret of your pairing. Whoever else has the code cannot, and learns nothing about whom you are paired with. A friend with
  a version before 0.3 is asked about like everyone else.
- Removing a friend throws them out at once if you are sharing.
- Friends who join more than a day after you started may not find the share. Then start it again.

### Sound

- Sharing a monitor sends everything you hear except Discord, so that friends do not hear themselves. The app can leave out another voice app instead.
- Sharing a window sends the sound of its program and of the programs it started.
- Apps from the Microsoft Store may stay silent when shared as a window.
- Sharing both ways at once makes an echo. One of you should mute the other, or share without sound.

### Pausing, and games in full screen

- <kbd>Ctrl</kbd>+<kbd>Alt</kbd>+<kbd>P</kbd> (the left Alt key) pauses, also from inside a game. Viewers hear nothing and get a black picture.
- Over a borderless game, beam's bar and questions show, and the game keeps the keyboard.
- Over a game in *exclusive* full screen, Windows shows nothing else. The shortcuts still work. If somebody wants to watch, beam rings, and shows the
  question once you leave the game. Let your friends in before you play, or pair with them.

### Slow or relayed connections

- Every viewer gets their own copy, so three viewers at 35 Mbps need 105 Mbps of upload. Everyone gets what the slowest link can take.
- When there is not enough for a sharp picture, beam sends fewer or smaller ones, and goes back once the connection recovers. A lone viewer still gets
  a small picture and sound at 1 Mbps. With several, one who cannot keep up with a twelfth of the full rate is asked to leave.
- beam says whether a connection is direct. Finding a direct way can take about six seconds, and some offices and mobile carriers do not allow one. Then a public relay
  is used. It cannot read anything, but it is slow: about 10 small pictures per second.
- Two ways out: [Tailscale](https://tailscale.com) on both PCs, which beam finds by itself once one of you shares their PC with the other, or your own iroh relay.
- Watchers whose connection drops return by themselves within a minute.

### Private mode

- beam uses only Tailscale and the local network you are on. It asks no lookup or relay server, and never falls back to the internet.
- Your friend needs the whole command that you see, such as `beam copper-otter-lantern-walnut-quill --private=100.101.102.103:51234`.
- Local means any network you are on, also in a café. People there could try to connect, but still need the code and your yes.
- You do not need it for Tailscale. Without private mode, beam takes the fastest way it finds, through Tailscale or not.
- The Windows firewall can keep friends out. Over Tailscale, beam gets around that: while you share, it sends a small packet every ten seconds to the PCs of
  your friends that are switched on, from the port that friends come to. The firewall then takes a friend for an answer. Those PCs can tell that beam runs
  here, and nothing else. Phones and servers get none. It stops while everyone you expect is watching. Your friend needs version 0.3 or newer.
- In the app, **Who can join?** decides it: all friends in your Tailscale, or only those you choose. Nobody else gets that packet, and nobody else from your
  Tailscale gets in, not even with an invite that was passed on. Friends whose PC is off cannot be chosen. With **All friends**, they can come once it is on.
- Everyone needs the invite and your yes, except paired friends you let in without a question. The app names the others by the PC they come from, as Tailscale
  says. That is only a label, so compare the number.
- Paired friends join with the same invite as everyone else. They can also come without a code: under
  **Change**, pick **My paired friends**. Then each of them needs an address of their own, and only they get the packet. The first time, beam may not know yet
  who they are in Tailscale, and takes your choice instead.
- The command always takes all friends.
- If the firewall is still in the way, the app says so beside the address and offers **Let friends connect**. Windows asks you once. Its own tool `netsh` then
  adds one rule, or changes the ones that Windows made for beam: incoming UDP, for this beam only, from Tailscale and your own network, and only in networks
  that Windows takes for private ones. beam itself never gets administrator rights. If you move its folder, you have to do it again.
- Tailscale itself uses servers of its own, and sometimes its relays. Those learn that your PCs are connected, but cannot read anything.

## Command line

`beam.exe` lies in the same zip.

```
> beam                          share the primary monitor
  Code: copper-otter-lantern-walnut-quill  (copied to clipboard)
  ? Someone with the code wants to watch, from 203.0.113.7. Their number is 482 913.
    Let them in? Type y or n, then Enter.
y
  + viewer 1 joined, direct, 18 ms, 3440x1440@120, up to 35 Mbps

> beam copper-otter-lantern-walnut-quill   watch (F11 fullscreen, M mute, S stats, Esc quit)
```

| To | Run |
|---|---|
| share another monitor or one window | `beam --list`, then `beam --monitor 2` or `beam --window "title"` |
| send less, for a slow upload | `beam --bitrate 15`, `--fps 60` or `--size 1920x1080` |
| share without sound | `beam --no-audio` |
| say how many friends you expect (4 if you do not) | `beam --max-viewers 2` |
| let everyone with the code in, without being asked | `beam --no-ask` |
| use no public server at all | `beam --private` |
| use your own [iroh relay](https://docs.iroh.computer/) | `--relay URL`, on both sides |
| pair with a friend, once | `beam --pair` |
| share with paired friends, and watch one | `beam --paired` and `beam --watch anna` |
| list or remove friends | `beam --friends` and `beam --forget anna` |

`beam --help` lists everything.

## Security and privacy

- **Encrypted between the PCs.** Relays pass on what they cannot read.
- **You decide who watches.** By default it takes the code and your yes. Comparing the number shows whether somebody sits in between. If your friend already
  sees a picture while you are still asked, refuse: somebody else shows them that picture. With `--no-ask`, or
  "Share without asking" in the app, the code alone is enough.
- **Watchers can only watch and listen.** They cannot control your PC or reach your files.
- **Mind what is on the monitor.** Sharing one shows everything on it, including messages and passwords that pop up. Share a window instead when that matters. The app
  hides its own windows from viewers while you share a monitor.
- **People you connect with see your IP address**, as in most calls between two PCs. The public servers of [iroh](https://www.iroh.computer/) see it too, and when
  you are connected. In private mode those servers are not asked.
- **Only watch people you trust.** Video decoders have had security holes. beam decodes in a locked-down process. That helps, but is not a guarantee.

### The locked-down decoder, and what it does not stop

Video and sound are decoded in processes of their own that cannot open your files, use the network, start programs or save files. It costs up to
about 2 ms. beam stops with an error if Windows does not lock them down, and never goes on without.

The locked-down process still has to use your graphics driver, and a hole in the driver or in Windows can lead out of it. The parts of beam that talk to
the network and show the picture run outside. Whoever takes the decoder over can still show you anything in the beam window, freeze it or slow down
your GPU, and read what Windows opens to every such process, such as installed programs and much of your registry. If you watch two people at once, one could
get at the other's picture. So keep Windows and your graphics driver up to date.

For this, beam gives the decoder the right to read `beam.exe` and the FFmpeg files next to it, and Windows makes a folder without files,
`%LOCALAPPDATA%\Packages\beam.decoder`.

### What is stored, and who is contacted

- beam keeps a few small files in `%LOCALAPPDATA%\beam`.
- **Pairing** gives the two PCs a secret that is never sent. The keys made from it change every day, so the public servers do not recognise you by them.
  Windows encrypts the secret for your user, which does not stop programs you run yourself. If a friend's PC is lost or infected, remove that friend.
- **Telling friends that you share** is off until you switch it on, and so is hearing of it. Only paired friends can reach you for it. The public servers see the address of that PC,
  but not whose it is.
- **Looking for new versions** happens only if you agree. The app then asks GitHub when it starts and once a day, and GitHub sees your IP address. Nothing is
  downloaded before you click. In private mode it never asks by itself, but says how old this version is, and asks once if you click for it.
- **Updates** are accepted only if they are newer and signed with one of the maker's two keys, which are not kept on GitHub. The first zip, which you download by hand, is not checked like that: you
  trust GitHub for it.

## Building

You need [Rust](https://rustup.rs) with the Visual Studio C++ build tools, LLVM (`scoop install llvm`), Git and PowerShell 7.

```powershell
.\get-ffmpeg.ps1                      # downloads FFmpeg to third_party/ffmpeg and checks it
cargo run --release -p beam-app       # the app
cargo run --release -- bench          # the command, here measuring this PC
cargo test --workspace                # some tests need a graphics card and sound
.\release.ps1                         # the zip with both programs, and its SHA-256
```

After changing FFmpeg, touch `build.rs`, because Cargo does not notice by itself.

### Checks and releases

- Every push is checked on GitHub for format, warnings, tests and known security holes. Its PCs have no graphics card, so tests that need one are
  left out by name, and `publish.ps1` runs them before a release.
- `release.ps1` stops when FFmpeg is not the expected build, or when a Rust library has a known hole in the [RustSec](https://rustsec.org) list.
  Without a connection, `-AllowOffline` goes on without a new list.
- To release, raise the version in `app/Cargo.toml`, say what is new in [CHANGES.md](CHANGES.md), push, and run `.\publish.ps1`. GitHub builds it, and
  the PC with the key signs it and makes it public. It stops while a backup of the key lies next to the key, and while there is no spare key.
- What is out stays as it is: GitHub lets nobody change the files of a release from 0.3.0 on, or move or delete a version tag. A mistake is put right with a new version.

### The two keys

beam takes an update that is signed by the **first key** or by the **spare**. Their public halves are in `src/release-key.txt` and `src/release-key-spare.txt`.
The first key signs every release and lies encrypted on the maker's PC. The spare is only for the day when the first one is lost or stolen.
Keep the spare on a USB stick, and the backup of the first key somewhere else, so that both cannot be lost at once.

```powershell
.\publish.ps1 -NewSpare E:\                      # makes the spare, straight onto the stick
.\publish.ps1 -NewSpare -Here                    # without a stick: into a folder on this PC, to be moved away at once
.\publish.ps1 -CheckKey "E:\the file.txt"        # says which key a file holds, and that it can be read
.\publish.ps1 -CheckKey                          # the same for a key from a password manager, which you paste
```

**The first key is lost, but its backup is there:** follow the line in the backup. Nothing else changes.

**The first key and its backup are lost:**

1. Run `.\publish.ps1 -UseSpare "E:\the file.txt"`. The spare is the first key from now on.
2. Put in **another** stick and run `.\publish.ps1 -NewSpare E:\` for a new spare. The old stick is now the backup of the first key.
3. Raise the version, commit, push, and run `.\publish.ps1` as always.

**The first key is stolen, or might be:** do the same, but quickly, and on a PC that you trust.

1. Secure the GitHub account first: a new password, and sign out everywhere. A thief needs a way to bring an update to people, too.
2. Delete `.beam-release\key.txt` in your user folder, and the backup of the stolen key. Then do the three steps above.
3. Tell people to update, in the text of the release and wherever you reach them.

**What this can and cannot do.** Once a copy of beam has installed that version, it refuses everything that the old key signs, whatever its number, and it
never goes back to an older version. **A copy that has not updated yet still trusts the stolen key.** Nothing can change that from afar.
Versions before 0.3.0 do not know the spare at all. They have to be replaced by hand. So does a copy that has slept through two changes of the key.

**The spare is lost or stolen:** make a new one with `-NewSpare`, and publish a version with the first key. Copies that have not updated still trust the old spare.

What beam was first built to do is in [PROMPT.md](PROMPT.md).
