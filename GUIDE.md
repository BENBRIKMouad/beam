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
- Whoever watches with a code reads at the start: if your friend has not let you in yet, this is not their screen, so close it. Somebody else then only claims to be them.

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
- The app stays connected to paired friends whose app is open, too. Their card then shows the ping, and whether the way is direct.
- Friends who join more than a day after you started may not find the share. Then start it again.

### Asking a friend to share

- Switch on **Friends can ask to see my screen**, in the settings under Friends. It is off at first. The page of each friend has a switch of its own. They are not told when you
  switch it off, and their questions then seem to stay without an answer.
- Click **Ask to share** on the card of a friend who has beam open. They see who asks and pick what to show, and nothing is ever shared by itself.
- You get into that share without another question. This counts for you and for that share only.
- You can ask three times in a row, 15 seconds apart, and at most 3 times in 15 minutes, 6 in an hour and 9 in 8 hours. A yes starts the count anew. After a
  "Not now" you wait until the 15 minutes are over.
- The question stands in the corner of the screen for 15 seconds, and waits in beam for the rest of the 15 minutes. That corner is also for friends who want to join or to test
  the connection, and those have a minute.
- That window is a notification. In the settings under Friends, **Show notifications for requests** switches it off, **Play a sound for request notifications** lets it ring, and
  **Show notifications during full-screen games** can keep it away from games. A few games hide it in any case.

### Testing the connection to a friend

- The page of a paired friend has **Test the speed**. They are asked each time. It takes ten seconds and up to 80 MB, and both of you can stop it.
- It says what gets through to them: 4K, 1440p or 1080p, and how many pictures a second. That is for one viewer. The result stays until beam closes.
- The test looks for the speed bit by bit and never goes above 80 Mbps. Over a public relay it stays below 8 Mbps.
- There is no test while one of you shares or watches. If a share begins, the test stops.
- In private mode it works with friends in your Tailscale, once beam knows who they are there.

### Sound and quality that come back

- beam keeps the sound and quality you last shared each program with, by the name of the program. It never keeps what a window was called, or who may join.
- **My usual sound and quality**, in the settings under Sharing, is for everything else. Only you change it.
- The same page lists what is remembered. Forget one, or all of them, or switch it off. While it is off, nothing is used and nothing is added.
- **Share something else** goes on with the sound and quality of the share that runs.

### Coloured text

- A video normally has only a quarter of the pixels for colour. So thin coloured letters look washed out, such as code in an editor, and a higher rate hardly helps.
- With **Sharpest text**, under Quality, every pixel keeps its own colour. That is three times the work for both graphics cards, so it goes with 60 pictures a second.
- **Full colour** under **Fine-tune** does the same with numbers of your own. In a terminal it is `beam --full-colour`, which stays at 120 pictures a second unless you add `--fps 60`.
- It works for pictures up to 1440 pixels high. Higher ones, such as 4K, have the usual colours, unless you choose a smaller size under Fine-tune.
- Everyone who watches needs version 0.3.1 or newer and a graphics card that can decode 8K video (HEVC). Yours has to encode a picture three times as high. A laptop with AMD
  graphics in the processor could do that up to 1360 pixels high, but not at 1440. If one of you cannot, everyone who sees that picture gets the usual colours.
- When the connection is too slow for it, or too much moves, beam goes back to the usual colours by itself, and tries again once there is room. If your PC is too slow, they
  stay for the rest of the share. If a friend's PC is too slow, they stay for as long as that friend watches.

### Two things at once

- Pick one thing, then **Add a second thing**. Friends see the first one. The other waits, and nobody can tell what it is or that it is there.
- <kbd>Ctrl</kbd>+<kbd>Alt</kbd>+<kbd>S</kbd> swaps them, also from inside a game. So do the page of the share and the small bar. You can choose other keys in the settings.
- Friends hear only what they see. The sound follows the picture.
- If the thing on show closes, friends see the other one at once, and beam tells you. So take only things that friends may see.
- **Friends can choose** is off at first. Switch it on in the settings under Sharing, or on the page of one share. Each friend then sees the names of both programs, but never what their
  windows are called, and picks one there or with <kbd>C</kbd>. Swapping does not move a friend who picked. They can go back to following you.
- Your PC makes two pictures only while friends look at different things. If that is too much for it, the picture that fewer friends watch gets simpler, and beam says so.
- The command `beam` shares one thing. It can watch a share of two.

### Sound

- Sharing a monitor sends everything you hear except Discord, so that friends do not hear themselves. The app can leave out another voice app instead.
- Sharing a window sends the sound of its program and of the programs it started.
- Apps from the Microsoft Store may stay silent when shared as a window.
- beam leaves out what it plays itself, so sharing both ways at once should make no echo. If you still hear one, one of you should mute the other.

### The soundboard

- The sounds are on the page of a share, in the small bar, and for friends in the controls over the video. Four come with beam. **+** adds your own: drag a file in, and pick up to ten
  seconds of it. All of them are brought to about the same volume.
- Everyone who watches hears a sound, whatever you share, even a window without sound. Friends who are only in a voice call with you do not.
- One sound plays at a time. After it, whoever played it waits four seconds. During a pause nothing plays. One more click, or the same keys again, ends your own sound, and you can end those of
  others.
- Sounds have no keys at first. Set some in the settings under Sharing. They work in every program, but only while you share.
- **Friends and volume** (the button with the sliders) says who hears the sounds, who can play them, and what was played. Paired friends can play from the start. Switch that off in the
  settings, or for one share when you choose what to share. Whoever came with a code can only play once you let them, for that share.
- Friends can bring sounds of their own. Nothing pops up: a new one waits until you listen to it, which only you hear, and click **Allow**. It becomes a button for that friend only.
  Your yes stays until you take it back in the settings. If the file changes, beam asks again.
- When a friend plays something, everyone who watches reads the name that you gave this friend.
- Whoever watches has a volume of their own for the sounds, apart from the game, and can mute them.
- Switched off in the settings, the soundboard is gone for everybody at once. The command `beam` has none, but it hears that of others.

### Pausing, and games in full screen

- <kbd>Ctrl</kbd>+<kbd>Alt</kbd>+<kbd>P</kbd> (the left Alt key) pauses, also from inside a game. Viewers hear nothing and see a GIF that says who paused.
- beam pauses by itself while the PC is locked or asleep, or while somebody else uses Windows. Viewers read that you are away for a moment. If you are back within
  an hour, it goes on by itself. After a longer time you click once. A pause you made yourself always stays until you end it.
- Switch that off in the settings under Sharing, on the page of one share for that share only, or with `--no-away`. Then viewers keep hearing the PC.
- The GIF can be your own, up to 8 MB and 2000 pixels wide or high. Everyone who watches gets the file when they join, because a PC that sleeps cannot send it any more.
  A friend with a version before this one still sees black.
- Over a borderless game, beam's bar and questions show, and the game keeps the keyboard.
- Over a game in *exclusive* full screen, Windows shows nothing else. The shortcuts still work. If somebody wants to watch, beam rings, and shows the
  question once you leave the game. Let your friends in before you play, or pair with them.

### Slow or relayed connections

- Every viewer gets their own copy, so three viewers at 35 Mbps need 105 Mbps of upload. Everyone gets what the slowest link can take.
- When there is not enough for a sharp picture, beam first gives up full colour, then sends fewer or smaller pictures, and goes back once the connection recovers. A lone viewer still gets
  a small picture and sound at 1 Mbps. With several, one who cannot keep up with a twelfth of the full rate is asked to leave.
- beam says whether a connection is direct. Finding a direct way can take about six seconds, or half of that if your router opens a port. Some offices and mobile carriers do not allow a direct way. Then a public relay
  is used. It cannot read anything, but it is slow: about 10 small pictures per second.
- To make a direct way more likely, beam asks your router to open ports, while you share or watch and while the app is connected to paired friends. It closes them afterwards.
  If beam or the PC crashes, the router closes them after two hours at most. Many routers do that (it is called UPnP), some have it switched off, and then nothing changes.
- If you do not want that, switch off **Let beam open a port on your router**, in the settings under Connection. Then beam never asks the router. Everything else works as before, but
  connecting can take a few seconds longer, and with some routers a friend comes through a relay. A share that runs already keeps its port until it ends.
- Two ways out: [Tailscale](https://tailscale.com) on both PCs, which beam finds by itself once one of you shares their PC with the other, or your own iroh relay.
- Watchers whose connection drops return by themselves within a minute. If the other PC was locked or went to sleep before, they wait for up to an hour.

### Private mode

- beam uses only Tailscale and the local network you are on. It asks no lookup or relay server, does not ask your router to open a port, and never falls back to the internet.
- Your friend needs the whole command that you see, such as `beam copper-otter-lantern-walnut-quill --private=100.101.102.103:51234`.
- Local means any network you are on, also in a café. People there could try to connect, but still need the code and your yes.
- You do not need it for Tailscale. Without private mode, beam takes the fastest way it finds, through Tailscale or not.
- The Windows firewall can keep friends out. Over Tailscale, beam gets around that: while you share, it sends a small packet every ten seconds to the PCs of
  your friends that are switched on, from the port that friends come to. The firewall then takes a friend for an answer. Those PCs can tell that beam runs
  here, and nothing else. Phones and servers get none. It stops while everyone you expect is watching. Your friend needs version 0.3 or newer.
- In the app, **Who can join?** decides it: all friends in your Tailscale, or only those you choose. Nobody else gets that packet, and nobody else from your
  Tailscale gets in, not even with an invite that was passed on. Friends whose PC is off cannot be chosen. With **All friends**, they can come once it is on.
  The page of the share then lists by name who is watching, who wants to, and who is not here yet.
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

### Finding a setting

- The settings have six tabs: General, Sharing, Friends, Shortcuts, Connection and About beam.
- Just type to search all of them, or press <kbd>Ctrl</kbd>+<kbd>F</kbd>. Other words for the same thing work too, such as "hotkey" or "dark mode", and so does a small typo.
- What the search finds can be changed right there. <kbd>Enter</kbd> goes to the first one, and <kbd>Esc</kbd> ends the search.
- <kbd>Ctrl</kbd>+<kbd>Tab</kbd> goes to the next tab. The arrow keys go through the tabs, and through the choices of a setting.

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
| keep coloured text sharp | `beam --full-colour --fps 60` |
| share without sound | `beam --no-audio` |
| say how many friends you expect (4 if you do not) | `beam --max-viewers 2` |
| let everyone with the code in, without being asked | `beam --no-ask` |
| go on while the PC is locked | `beam --no-away` |
| show your own GIF during a pause | `beam --gif cat.gif` |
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
- **The ports that your router opens** lead only to beam. Whoever finds one still needs the code and your yes, or a pairing. If you share without asking, the code alone is enough.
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

- beam keeps a few small files in `%LOCALAPPDATA%\beam`. Among them are the names of programs with a sound or quality of their own, unless you switch that off,
  and a copy of your GIF. In `sounds` are your sounds, and those from friends that wait or that you allowed.
- **Sounds from friends** arrive as plain sound, never as the file they came from. The locked-down decoder opens them, and beam then makes them anew before anyone else gets them.
- **Pairing** gives the two PCs a secret that is never sent. The keys made from it change every day, so the public servers do not recognise you by them.
  Windows encrypts the secret for your user, which does not stop programs you run yourself. If a friend's PC is lost or infected, remove that friend.
- **Paired friends with the app open stay connected to each other**, also while nobody shares. That is how the ping, the questions and the news of a share get through. The
  public servers see the address of your PC for as long as beam is open, and friends can tell that it is. In private mode this goes over Tailscale only.
- **Telling friends that you share** is off until you switch it on, and so is hearing of it. Only paired friends can reach you for it. The public servers see the address of that PC,
  but not whose it is.
- **Your router** is asked for its public address and to open ports, except in private mode or if you switched that off. Its list of open ports shows them as "beam" or "iroh-portmap".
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
