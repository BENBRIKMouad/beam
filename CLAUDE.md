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

# The stripes test

"The stripes test" is `beam bench`: moving bands of text-like detail, where each picture has its own number burned in. It
counts lost, late and wrong pictures. Run it after every change to capture, encoding, the network, decoding or the
viewer, and whenever the user asks for a thorough test. It adds to a try in the real app and does not replace it: it
skips the app's windows and buttons, and only `--capture` captures the screen.

Compare the new version with the one before the change. Build the new one with `cargo build --release`, in the build folder
you use anyway. `.\old-version.ps1 (git merge-base main HEAD)` builds the old one, from where your branch left `main`, and
says where its `beam.exe` is. `main` itself may have other changes by now. If your change is on `main` already, name the
commit before it instead. The script takes a commit, a branch or a tag, and builds each commit only once. Do not make a
`CARGO_TARGET_DIR` for a comparison: it builds all libraries again. Then do all three parts.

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
