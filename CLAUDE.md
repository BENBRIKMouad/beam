# Keep the guide true

Every time you add, change or remove a feature, compare [GUIDE.md](GUIDE.md) with it in the same change:

1. Search the guide for the feature, its buttons, settings, keys, commands, limits and times. A change can also break a
   sentence in the chapter of another feature.
2. Update every sentence that is not true any more, and describe what is new for the people who use beam. Take names and
   numbers from the code.
3. Say in your answer what you changed in the guide, or that it is still right.

# Version numbers

A new release adds 1 to the last number of the version in `app/Cargo.toml`, unless the user names another version. The last
number goes up to 26 at most: after 0.4.26 comes 0.5.0.

# Heavy work

- Heavy jobs may run side by side on a PC: builds, all the tests, FFmpeg and VMAF jobs. Only a test whose numbers count, such
  as the stripes test or an exact timing, runs alone. If the PC goes down under such load again, as it did twice on 26
  December 2026, go back to one heavy job at a time, counting all threads and agents, and tell the user.
- Start a command that takes more than about a minute in the background, and go on with something that is not heavy.
- Never wait for it with `sleep`. You are told when it ends, also when it fails after seconds. If you can do nothing else until
  then, wait with the tool for that, or with a loop that stops at the end of the command and at an error.
- To try a change in the real app, build with `cargo quick -p beam-app`. From the second build on it takes about 6 seconds
  after an edit in the app or the engine, and 20 after one in a window. `cargo build --release` takes 11, 25 and 70.
- Never measure, compare or release with a quick build, because it can be slower. It lies in the same place as a normal one,
  so run `cargo build --release` first. For everything else, use `cargo check` and debug builds.
- Do not set `RUSTFLAGS` or a new `CARGO_TARGET_DIR` for a build in between. Cargo then builds all libraries once more and
  keeps both copies.
- Do not run `du` or a recursive search over `target`. It holds many small files, and one look can take more than a minute.
  For the free space, use `df -h .` in Git Bash.
- When a worktree is finished, delete its `target` folder. One takes around 10 GB.

# Pictures of the app

Take all pictures of the app's screens with one start, instead of one start with `--demo` and `--picture` for each:

    target/release/beam-app.exe --language en,de --pictures <folder> home sharing     # these two, in two languages
    target/release/beam-app.exe --light --pictures <folder> all                       # every screen
    app/pictures.sh <folder>                                                          # every screen, dark, light, 1x and 2x

`SLINT_SCALE_FACTOR=2` in front makes them twice as large. `--demo list` prints the names of the screens.

# Which tests to run

For each change, do these four steps:

1. Find every row below that the change touches, and run its tests. If you changed a file that several features use, such as
   `share.rs`, `engine.rs`, `live.rs` or `settings.rs`, take the rows of all features that use the changed part.
2. Try what the row says in the real app.
3. Run the stripes test only if the row names parts of it. No part means no stripes test.
4. Say in your answer which rows you took, what you ran, and what is still untested.

The words in the table are filters for these two commands. Several fit into one command:

    cargo test -p beam --lib -- share:: guest::                  # "Engine"
    cargo test -p beam-app -- live::asking turns::               # "App"
    cargo test -p beam --lib -- --skip ::tests::                 # "GPU": src/tests.rs, pictures on the real graphics card

Run everything (`cargo test --workspace` and all parts of the stripes test) only before a release, after a new version of a
library, or when the user asks for a thorough test.

| Feature | Engine | App | Try in the real app | Stripes |
| --- | --- | --- | --- | --- |
| Codes and letting people in | `code:: guest:: strangers:: share::` | `code:: state:: demo::` | Join with a code, say yes once and no once | |
| Pairing, renaming, forgetting | `pair:: friends:: engine:: share::` | `live::friends demo::` | Two apps: pair, rename, forget during a share | |
| Who is there, "Sharing now" | `bell:: line::` | `live::around live::asking` | Two apps: start, stop, end one app and start it again | |
| Asking to share | `line::` | `live::asking turns:: demo::` | Two apps: ask, accept, "Not now", ask while they share | |
| Starting, stopping, removing viewers | `engine:: share:: watch::` | `state:: live:: demo::` | Two apps: join, stop during a join, remove a viewer | |
| Choosing what to share, two things | `engine:: capture:: peek::` | `picks:: state:: demo::` | Share a window, change it, add a second one, swap | |
| Quality that comes back | `ladder::` | `manner:: demo::` | Share a program twice, the second time without choosing | |
| Sound of a share | `audio:: sound:: share::` | `manner::` | Share with sound and without, and listen on the other side | |
| Soundboard | `clip:: jukebox:: share::` | `shelf:: jam:: live::sounds demo::` | Play a sound on both sides, add one, remove one | |
| Pausing, own GIF | `pause:: gifs:: viewer:: share::` and GPU | `live::rest demo::` | Pause and go on, with the key and with the button | |
| Testing the connection | `speed:: line::` | `live::testing demo::` | Two apps: run a test, stop one, refuse one | |
| Private mode, firewall, Tailscale | `private:: firewall:: tailscale:: nudge:: share::` | `live::hello live::faces demo::` | A private share between the two PCs, with the pictures of the people in the list | |
| Ways to connect, router, relay | `net:: router:: detour:: private::` | `state::` | Join between the two PCs | 3 |
| Settings and their search | | `settings:: find:: demo::` | Change it, start the app again, look whether it stayed | |
| Profile and the corner with the settings | | `live::profile settings:: demo::` | Change the name, color and picture, start the app again, look whether they stayed | |
| Updates | `release::` | `updates:: live:: demo::` | The `update` screens with `--pictures` | |
| Icon beside the clock, small bar, shortcuts | | `tray:: native:: live::around demo::` | Click it with a real mouse, press the keys, run `app/hidden.ps1` | |
| Look, animations, texts, languages | | `demo:: light::` | Pictures of the changed screens: dark, light, in all languages | |
| Capture, HDR | `capture:: host::` and GPU | | Share a monitor and a window | 1, 2 and `--capture` |
| Encoding, decoding, colours | `gpu:: cage::` and GPU | | Watch a share, on the laptop too | 1, 2 |
| Speed and size of the stream | `pace:: ladder:: share::` | | Watch a share between the two PCs | 1, 3 |
| Order and timing at the viewer | `watch:: viewer:: sound::` | | Watch a share, and listen whether sound and picture fit | 1, 3 |
| Stats while watching | `draw::` | `state:: demo::` | Watch a share and press S, also in the mini player | |
| The locked-down decoder | `cage::` | | Watch the share of somebody who is not paired | 1 |
| How a share starts: first pictures | `engine:: share:: watch::` | | Join and look at the first second | 1, 3 with the repeated starts |
| The command line | `code::`, and `cargo test -p beam --bins` | | The changed command | |

## A feature without a test

- A new feature gets its tests in the same change. So does an old feature without tests, as soon as you change it.
- For a fault, first write a test that fails because of it, and then fix it.
- Test what the user sees or relies on: what works, what is refused, and what happens when it breaks off in the middle. Do
  not write a test that only repeats the code.
- If something cannot be tested by a program, say so in your answer, and say how you tried it instead.
- A new feature also gets a row in the table.

These files have no tests of their own yet: `live/gate.rs` (the button for the firewall), `live/memory.rs` (what is
remembered about programs), `live/two.rs` (two things in the window), `live/updating.rs`, `overlay.rs`, `diary.rs` and
`motion.rs` in `app/src`, and `hdr.rs` in `src`. Tests of other files cover some of it. Take a file out of this list when it
gets its tests.

# The stripes test

"The stripes test" is `beam bench`: moving bands of text-like detail, where each picture has its own number burned in. It
counts lost, late and wrong pictures. "Which tests to run" says when it is needed. It adds to a try in the real app and does
not replace it: it skips the app's windows and buttons, and only `--capture` captures the screen.

Compare the new version with the one before the change. Build the new one with `cargo build --release`, in the build folder
you use anyway. `.\old-version.ps1 (git merge-base main HEAD)` builds the old one, from where your branch left `main`, and
says where its `beam.exe` is. `main` itself may have other changes by now. If your change is on `main` already, name the
commit before it instead. The script takes a commit, a branch or a tag, and builds each commit only once. Do not make a
`CARGO_TARGET_DIR` for a comparison: it builds all libraries again. Then do the parts
that the table above names.

## 1. On the desktop

Run each version over `clean`, `lossy`, `wifi`, `squeeze` and `outage`:

    beam bench --link wifi --size 3440x1440 --fps 120 --seconds 20

After a change to capture, also run `beam bench --capture`, alone and with `--load 8`, which acts like a heavy game.

## 2. On the laptop alone

The laptop has AMD graphics and shows faults that the desktop's NVIDIA card hides. Run each version for 15 seconds at
1920x1080 and 2560x1440 with 60 fps, and at 1920x1080 with 120 fps:

    beam bench --size 1920x1080 --fps 120 --seconds 15

Its screen shows 60 pictures a second, so about 60 is the best result there, even at 120 fps.

## 3. Between the two PCs

Reach the laptop through its linked T3 Code environment, and send it files with Tailscale (`tailscale file cp`). An agent
there runs its half. Leave the user's own beam running on both PCs.

`beam bench` stays on one PC, so this part uses two hidden commands from `src/far.rs`. Give both sides the same code,
size, fps and seconds. The viewer can start first and waits up to 5 minutes, the host up to 10:

    beam far-host CODE 2560x1440 60 20 1      # shares; the last number says how many viewers it waits for
    beam far-watch CODE 2560x1440 60 20       # on the other PC

For two pictures at once, the host takes `2 --two`, and a second viewer runs `far-watch` with `--other`. Both PCs go
through the same list of runs, with a new throwaway code for each run. A version from before `src/far.rs` needs that
file and its two commands copied into it.

- Share from the laptop, then from the desktop: one picture, then two at once.
- Repeat the start: at least 10 short runs of 10 seconds for each version, at 2560x1440 with 60 fps. A slow start shows
  up only in some of them.

## Reading the result

- `0 wrong` in the line that starts with `checked` is a must. One wrong picture is a fault.
  Only over `crawl` some numbers cannot be read (`None`), because the picture is so small.
- Compare `fps delivered`, `made to on screen`, `freeze`, and the table with a row for each second. The average hides a
  slow start and short freezes. `far-host` also prints when the size of the picture changes.
- Results over `wifi` differ a lot between runs of the same version (66 to 116 fps seen). Before you call a difference
  real, run old and new in turns, at least 8 times each, and compare the averages.
- Run one test at a time on a PC. Two at once slow each other down.

A start can go wrong without any picture being lost: beam slows down before the first one. So also look at the size and
the rate in the first second, and at how many keyframes there are. A good start has 3.

## UI Copy & Settings Guidelines

When writing labels and descriptions for settings, toggles, or controls:

- **Describe what the feature actually is, not a vague guess.** Inspect the rendered component or its props before writing copy so you don't miss visible elements (e.g., status indicators, viewer counts, audio toggles, action buttons).
- **Use standard UI terms.** Prefer established terms like *overlay*, *floating toolbar*, *mini bar*, or *status indicator* instead of literal, clunky phrasing like "Small bar while sharing."
- **Never explain how a toggle switch works.** Do not add redundant sentences like "When this is off, the X never appears" or "Turn this off to disable Y."
- **Match label length and tone.**
  - **Label:** 2–4 words, noun-phrase or clear action (e.g., `Floating stream bar`, `Mini live overlay`).
  - **Description:** 1 short sentence covering *what* it shows, *when* it appears, and any key privacy detail (e.g., `Hidden from viewers.`).

## UI & UX Design Principles (HIG-Style)

Prioritize clarity, restraint, and predictability over novelty or decoration.

### 1. Visual Hierarchy & Layout
- **One primary action per view.** Make the main action visually obvious; demote secondary actions (subtle styling, menus, or smaller weight).
- **Use whitespace instead of borders.** Group related items with spacing and alignment first. Only add dividers or cards when spacing alone isn't enough.
- **Keep density calm.** Avoid stacking badges, icons, and helper text on every row. Let labels breathe.
- **Align everything to a consistent grid.** Use a fixed spacing scale (e.g., 4px/8px increments) and consistent padding across panels, modals, and toolbars.

### 2. Controls & Interaction
- **Use native/standard patterns.** Prefer familiar controls (toggles, segmented controls, sheets, popovers) over custom inventions.
- **Direct, immediate feedback.** Every click, toggle, or hover should respond visibly right away. No silent actions, no unnecessary spinners for fast local changes.
- **Forgiving by default.** Prefer easy undo over nagging confirmation dialogs. Only use destructive confirmation alerts for actions that are irreversible and high-impact.
- **Respect context and focus.** Don't interrupt the user with modals, toasts, or popups for non-critical information. Floating UI (like overlays or bars) must stay unobtrusive, draggable/dismissible when appropriate, and never block primary work.

### 3. Typography & Color
- **Rely on weight and contrast, not extra colors.** Use a small typographic scale (title, headline, body, caption) with strong contrast between primary and secondary text.
- **Reserve accent color for interactivity and meaning.** Keep chrome neutral (grays, subtle translucency). Use status colors strictly for meaning (e.g., red for live/recording or destructive actions, never as decoration).

### 4. Copy & Progressive Disclosure
- **Show only what’s needed now.** Put advanced or rarely used options behind disclosures, sub-pages, or menus instead of crowding the main screen.
- **Say less, accurately.** Cut filler words. Every label should be immediately scannable; every description should earn its line by adding context the label and control don't already give.
- **Match the rendered UI.** Never write copy or tooltips without inspecting the actual component—never undersell or invent what a control displays or does.

# A new worktree

Make one with `new-worktree.ps1 <branch> [<start>]`, not with `git worktree add` alone. It also brings FFmpeg, GStreamer and
the finished libraries from the main folder, so the first build only builds beam. Add `-Release` if you need release builds.
