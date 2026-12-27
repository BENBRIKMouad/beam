# To think about later

The user has put these off (2026-12-24). **Do not build, try or plan them until the user brings them up.**
The other ideas are in IDEAS.md, and the rule there about switches holds here too. What is known to be missing or wrong in beam as it is now
stands at the end, under [Known and not fixed yet](#known-and-not-fixed-yet).

| Idea | What it is for | Size |
|---|---|---|
| Send a file | From PC to PC, as croc does | Medium |
| Voice chat | Talking without Discord | Large |
| Webcam bubble | A face in a corner of the picture | Medium |
| Save the last 30 seconds | A clip of what just happened | Medium |
| Pass the controller | Local co-op games with a friend | Large |
| Share a game automatically | One click less before a game | Small to medium |
| Cloudflare as a faster relay | A better picture when no direct connection is possible | Medium |
| Watch in a browser or on a phone | Friends without Windows, or who install nothing | Very large |
| AI upscaling | A small picture looks sharper on the viewer's PC | Medium |
| A second stream for a slow friend | One bad connection does not make it worse for the others | Medium to large |

Cloudflare and the browser share one thing: the browser version could use Cloudflare too, for friends that cannot be reached directly.

The first brief ([PROMPT.md](PROMPT.md)) ruled out voice chat, the webcam, recording, remote control and a viewer in the browser. So ask before
starting on the webcam, the clips, the controller or the browser. The user asked for voice chat on 2026-12-24 and then put it off the same day.

## Send a file

Drop a file on a friend's name, and they click Accept.

**The user's decision (2026-12-24):** a friend of theirs has a solution for this already. beam will take that over, but not now. So do not design one
of our own. When the user brings it up, ask for the code first, and check:
- that the friend agrees, and under which licence it is, because beam is public under MIT
- that it asks each time, never opens a file by itself, and never lets the sender choose the folder
- that Windows marks the file as coming from the internet, so that its own warnings work
- that a large file does not take the connection away from the picture

GUIDE.md says that watchers can only watch and listen, and cannot reach your files. README.md does not promise that. The first part is no longer
quite true, because friends can already play sounds and send their own. Change those words along with it.

## Voice chat

Talk while you watch, with no Discord needed. It is the biggest thing missing from a real Discord replacement.

What it should do:
- The microphone is off until you switch it on, and it is always plain to see whether it is on.
- Mute, push to talk with a shortcut that works inside games, and a volume for each person.
- Choose the microphone and the speakers.
- Show who is talking.
- Everybody in a share hears everybody, not only the host.
- It keeps working when the picture is paused. Say clearly that pausing does not mute the microphone, or mute both.

What to solve first:
- **Echo without headphones.** Do this test first, with speakers, because bad echo is worse than no voice chat. Windows may take the
  echo out by itself (Voice Clarity). If that is not good enough, try the crate `sonora`, which is a Rust version of WebRTC's echo
  cancellation. Neither is tried yet.
- **Delay.** Voice needs less than game sound does. The target is 100 ms from mouth to ear between two PCs, and at most 150 ms. Nothing is
  measured yet.
- **Who sends to whom.** Everything goes through the host, who passes each voice on separately. Then everybody can set a volume for each
  person. That costs the host about 1 to 1.5 Mbps of upload in all. This is calculated, not measured.
- **What is solved already.** Since 0.3.0, beam leaves out both the voice app and what it plays itself (`Without` in `src/sound.rs`). So
  friends should not hear themselves in the shared sound when beam plays their voices, also while Discord runs. Test it with voices.
- **Slow links.** Voice should be the last thing to suffer when a connection gets bad.
- **Privacy.** Friends can already send short sounds to the host, and each new one waits for a yes. A voice is live, so nobody can listen to it
  first. Apply the same limits against strangers and broken data as everywhere else.

Traps:
- Many Bluetooth headsets drop to the quality of a phone call as soon as their microphone opens. Say so, and offer another microphone.
- Windows can turn other sound down during a call. The game must not get quieter because of beam.
- Locking the PC has to mute the microphone.

Plan it separately and show the user the plan before building. Bad echo or delay is worse than no voice chat.

## Webcam bubble

A face in a corner of the picture.

- **Before building it,** try it with the Windows Camera app, in a small window beside the shared one or on the shared monitor. That may be enough.
- **The first version** draws the face into the picture before it is encoded. Then viewers need no update, but they cannot move or hide it.
- The camera closes when the share pauses and when the PC is locked, so that its light goes off too.

## Gaming

- **Save the last 30 seconds.** A shortcut saves a clip of what just happened. It was only asked for once, and the programs of NVIDIA and AMD and
  the Game Bar of Windows can do it already. So ask first whether beam needs it. If it does, start with the host's own screen:
  - 30 seconds at 35 Mbps are 131 MB of memory.
  - A clip has to begin with a keyframe. beam makes one only when somebody needs it, so it would have to make one every few seconds.
  - beam encodes nothing while nobody watches. For this it would have to go on all the time.
  - A clip on the viewer's side has to be encoded again. The friend whose screen it is has to allow it.
- **Pass the controller.** A friend plays a local co-op game with their own gamepad, as in Parsec. Gamepad only, with
  permission each time. It needs a driver for a virtual gamepad, and there is no good one to build on: ViGEmBus was retired in 2023, and
  the others that were found cost money or are not safe.
- **Share a game automatically.** beam offers to share when a chosen game gets the focus. It only offers, and never shares by itself. Windows
  tells which window comes to the front (`SetWinEventHook` with `EVENT_SYSTEM_FOREGROUND`), so this is small to medium.

## Switches for these

Proposals, as in IDEAS.md. Pausing the share also stops the controller.

**The person sharing controls**

| Feature | At first | Where to set it | During a share |
|---|---|---|---|
| Friends can send you files | **Off**, asks each time | Settings, and for each paired friend | Yes |
| Friends can talk | On for paired friends, **off** for people with a code until you allow it. Every microphone starts off | Settings, before sharing | Yes, for everybody or one person |
| Your own microphone | Off at the start of every share | Before sharing | Yes, also with a shortcut. Locking the PC mutes it |
| Friends can save clips of you | **Off** | Settings, before sharing | Yes. Nothing from before it was switched on can be saved, and clips that were saved stay with them |
| Pass the controller | **Off**, asked each time, never remembered | Only during a share | Yes, for one person. A shortcut takes it back at once |
| Your webcam | **Off** at the start of every share | Before sharing | Yes. A pause or a locked PC closes it |

**The person watching controls**

| Feature | At first | Where to set it | While watching |
|---|---|---|---|
| Your own microphone | Off whenever you join | Settings for the device | Yes, also with a shortcut |
| Hear other people | On | In the video controls | Yes, with a volume for each person |

**Only concerns your own PC**

| Feature | At first | Where to set it | During a share |
|---|---|---|---|
| Keep the last 30 seconds of your own screen | **Off**, because it uses the graphics card and memory all the time | Settings | Yes |
| Share a game automatically | **Off**, and it only ever offers | Settings | Not needed |

"Friends can watch in a browser" is under [Watch in a browser or on a phone](#watch-in-a-browser-or-on-a-phone).

## Cloudflare as a faster relay

Today, when there is no direct way, beam uses n0's free relays. They are shared and slow, so the picture is small and choppy.
Tailscale is the way around that for now. It works already, and nothing has to be built. An iroh relay of one's own on a rented
server works too, with `--relay` or in Settings.

**Decided by the user on 2026-12-25** (planned, not approved to be built yet):
- iroh stays the default. Whoever shares can switch to Cloudflare, with their own Cloudflare account.
- If the viewer's network blocks UDP, beam goes back to iroh's relay by itself.
- beam asks Cloudflare how much was used, instead of guessing.
  - *Open question:* should beam also count for itself, or only count for itself? See "The monthly limit".
- Whoever has set up both Cloudflare and an iroh relay of their own decides in Settings which one is used.
  - *Open question:* is it enough to choose between "Cloudflare" and "My own relay"? An automatic choice is not possible for now, see below.

**What it would bring** (looked up and measured on 2026-12-25, but no video was sent through Cloudflare yet):

| | n0's free relay | Cloudflare TURN |
|---|---|---|
| Speed | about 0.4 Mbps, measured on 2026-12-23 | drops packets somewhere above 50 to 100 Mbps or 5,000 to 10,000 packets a second, per allocation (their docs) |
| Round trip from the desktop to the server | about 64 ms (nearest one tried, `euc1-1`) | about 19 ms |
| How it carries data | TCP, so one lost packet holds up the rest | UDP, and also TCP or TLS |

- 25 to 35 Mbps should fit, if beam sends more evenly than today (see "What needs care"). So the picture could probably come close to the normal
  one. That is a guess until it is tested.
- It does not save upload: the host still sends one copy per viewer. A direct way is still faster.
- Neither can see the screen, because beam encrypts everything between the PCs.

**What it costs:** the first 1,000 GB in a billing period are free, then $0.05 per GB, as of 2026-12-25. Only what comes back out of Cloudflare to
the TURN client counts, and here that is the PC of the host. What Cloudflare sends to the other side is "not part of billing":
https://developers.cloudflare.com/realtime/turn/faq/
- If only the host is the client, the video should not count, only the small replies from the viewer. Confirm this on Cloudflare's
  usage page.
- If the viewer is a client, the video counts. Then the free part is about 60 hours for one viewer at 35 Mbps.
- The billing period is not the calendar month. It begins on the day of sign-up and takes 30 days, though one example in their docs uses the same
  day of each month:
  https://developers.cloudflare.com/billing/understand/billing-policy/
- No hard limit for TURN was found in their docs. Check the prices again before starting: https://developers.cloudflare.com/realtime/pricing/

**Why it does not work now:** beam connects with iroh, which has its own kind of relay. Cloudflare offers TURN, a standard that
iroh has no client for.

**How it could work** (from reading the code of beam and of iroh 1.7, nothing is tried yet):
- The host asks Cloudflare for a public address, and Cloudflare passes on what arrives there.
- A socket on the host's own PC, on loopback, stands in for the viewer and passes everything on to Cloudflare. For iroh that is an ordinary
  address. `Endpoint::add_external_addr` tells the viewer about Cloudflare's address. That is enough by the code, so iroh's experimental
  custom transports are not needed.
- For the viewer it is an ordinary address as well, so only the host needs an account. Viewers from 0.2.0 on probably need no update. They would
  read "Direct", because they cannot tell the difference.
- Limits count per allocation, so each viewer gets their own. Three viewers at 35 Mbps would be too much for one.
- The host has to tell Cloudflare the viewer's public IP address before anything from them is let through. A viewer can have several, so allow
  every public IPv4 address that they name.
- Cloudflare only gives out IPv4 addresses, so the viewer needs IPv4.
- A pass lasts 48 hours at most. A longer share needs a new one.
- The crate `turn-client-proto` 0.8.0 speaks TURN, so beam does not need a client of its own.

**What needs care:**
- **The key** is a long-lived secret. It must never be in the app or the repo. Start with a key of the user's own, entered in
  Settings and stored encrypted for their Windows account.
- **Bursts.** beam sends each picture at 4 times the rate (`rate * 4` in `src/pace.rs`). At 35 Mbps that is 140 Mbps for a moment, and
  Cloudflare may drop packets from 50 to 100 Mbps on. So this way needs a top rate of its own, 25 to 35 Mbps, and a pace of about 1.5 times the
  rate. These two numbers are guesses until the test. Everyone who sees the same gets the same stream, so that top rate then counts for all of them.
- **A dead way.** iroh drops one only after 15 seconds without an answer. For this connection it should be about 3 seconds. iroh then also has to
  ask more often whether the way still works, because it does so only every 5 seconds.
- **Maintenance.** Cloudflare says that an allocation can break, for example during maintenance. Then beam falls back to iroh's relay and asks for a
  new one.
- **The terms.** Cloudflare describes the service for WebRTC. Whether its terms allow this use is a grey area. Read them again before starting.
- Say "Detour" to the host when Cloudflare carries the stream, also if iroh takes it for a direct way.
- The host's own network may block UDP too. Then beam stays on iroh's relay, unless the TURN client goes to Cloudflare over TCP or TLS.
- If the viewer's network blocks UDP, this way fails, and beam stays on iroh's relay. A TURN connection for the viewer, over TCP or
  TLS, would work there, but is not planned: they would need a pass too, and that video is billed.
  - That is mostly a strict network: an office, school, hotel or airport, or some VPNs. They often let only normal web traffic through.
  - It is probably rare at home and on mobile data, because games and video calls need UDP too.
  - Today beam falls back to n0's slow relay there, which still works because it looks like web traffic.
  - The more common problem is another one: UDP works, but the two routers do not let the PCs find each other. The way with only the
    host as client is meant for that.

**Which way beam takes**, for each viewer on their own:
1. A direct way, as today. beam adds Cloudflare's address only 2 to 3 seconds after the host has called back and no direct way was found. Until
   then the viewer waits as today. So Cloudflare does not get in the way of a direct connection, and costs nothing for everybody else.
2. Cloudflare, if the host has switched it on.
3. iroh's relay, if Cloudflare is off, does not answer, refuses the key, has reached the limit, or if no packet of the viewer gets
   through within a few seconds. That last one is what blocked UDP looks like. Nobody has to know or choose anything.

The connection through iroh's relay is there first and stays open, so it can carry the picture until Cloudflare is ready, and again if
Cloudflare fails during a share. In private mode Cloudflare is never used.

**With an iroh relay of one's own as well,** a choice shows up in Settings, only for those who have set up both: **Cloudflare** or **My own relay**.
If the chosen one does not work, the other one is used. The connection always starts on the own relay, so that the picture is there right away.

A third choice, "the better one", cannot be built with the stable part of iroh. There, a plain IP address always beats a relay, however slow it is,
and Cloudflare looks like a plain IP address. Only an experimental part of iroh (`path_selector`) could change that.

Against iroh's free relay there is nothing to choose: Cloudflare is used whenever it works.

**The monthly limit:** 950 GB for each billing period at first, and it can be changed. The first 1,000 GB are free, and every 100 GB after that
cost about $5. beam has to know on which day the billing period begins.
- During a share, beam asks Cloudflare about every minute how much was sent in this period (`egressBytes` in
  `callsTurnUsageAdaptiveGroups`): https://developers.cloudflare.com/realtime/turn/analytics/
- That is what they bill, for the whole account, so other PCs count too. It is about 30 seconds behind, and large amounts can be
  estimates. That is why the limit stays a bit below 1,000 GB.
- It needs the account ID and a second token that may only read the usage ("Account Analytics"). Without them, or if Cloudflare does
  not answer, beam counts for itself, as if all video were billed, with a limit of 900 GB.
- Cloudflare's SFU shares the free 1,000 GB, but this number is only about TURN.
- Cloudflare does not stop by itself at a limit, so beam has to.
- *Open question for the user:* should beam count for itself in addition, or instead? What is billed comes in at the host's PC, so beam can count
  it exactly and at once, and would need neither the account ID nor the second token. But it would not see other PCs or programs on the same account.

**Plan** (from reading the code on 2026-12-25, nothing is tried yet):
1. **Test first,** as below. Stop here if it is not clearly better.
2. **The TURN side** in a file of its own, for the host only, with `turn-client-proto`: get a pass, get an address, let a viewer's IP address in, pass
   packets on, and renew all of it in time. One address for each viewer.
3. **Connect it to iroh** with the stand-in on loopback and `add_external_addr`, as above.
4. **Find each other.** `call_back` in `src/share.rs` and `called_back` in `src/watch.rs` already exchange addresses when there is no
   direct way, so Cloudflare fits in there. The viewer waits up to 9 seconds for a direct way then, and has done so since 0.2.0. The viewer has to
   send to Cloudflare's address first, because of their router. Test B shows whether an older beam does that.
5. **Treat it as what it is.** `Route` only knows relayed or direct, and a relayed viewer starts at 0.4 Mbps with a low limit.
   Cloudflare needs a third kind: a top rate and a pace of its own, and shown as "Detour". When beam asks about someone, and when it
   counts strangers, it has to use the viewer's real address and not the one of the stand-in.
6. **Settings:** the switch, the fields for the key and for the usage token, a button that tests them, the use in this period, the limit,
   and the choice between Cloudflare and one's own relay.
7. **Tests:** off means that Cloudflare is never contacted. A viewer without UDP ends up on iroh's relay with a picture. A wrong key
   and a reached limit do the same. Each choice between Cloudflare and one's own relay does what it says. Cutting Cloudflare off during a share does not end it. Then the stripes test, and the guide.

**Switches:** off at first, in Settings, and can be changed during a share. Show how much was sent in this billing period, and stop at a
limit that the user sets. After that, iroh's relay is used, or one's own.

**What the user has to do:** only who shares, and only if they want it: create a Cloudflare account and a TURN key, and paste the key's
ID and its secret into beam. For the exact usage, also the account ID and the second token. Viewers set up nothing, and probably need no
update from 0.2.0 on. If a viewer shares something themselves, their own settings count, not those of their friend.

**Try first,** before building anything:
- **Test A, with a real account:** between the desktop and the laptop on mobile data. Send at 25 to 35 Mbps, evenly and in bursts, and measure speed,
  delay and lost packets against n0's relay. Send a known amount and compare it with what Cloudflare counted, to see whether the video is billed.
- **Test B, without an account:** a small forwarder on one's own PC takes the place of Cloudflare. It shows whether iroh takes that way, when it does,
  and whether a viewer with an older beam does too.

If it is not clearly better, drop it.

## Watch in a browser or on a phone

A friend opens a link, the host clicks "Let in", and they see the screen. They install nothing, and it could work on a phone, a Mac or
Linux. It is the hardest idea of all, and a second way of sending video that has to be kept working.

**How it could work:**
- **Link:** a static page under a domain of one's own, with the code after a `#`. The part after `#` is not sent to the web server. beam needs no
  server for it beyond that page, and Tailscale is not needed.
- **Finding each other:** the page reaches the PC through the iroh relay. iroh can run in a browser, but there it works only through a relay, so it
  is too slow for the picture. Check first whether that works with the version in use.
- **Picture:** WebRTC straight between the PC and the browser, set up over that first connection. The two sides exchange their WebRTC
  fingerprints inside iroh, so that nobody can sit in between. WebRTC needs a STUN server to find a direct way. Cloudflare has a free one.
- **Coding:** beam sends HEVC or AV1 today. Of what graphics cards can encode, only H.264 works in every browser, so beam would have to learn it.
  HEVC works in Safari from version 18 on, and in Chrome from version 136 on if the PC can decode it.
- **Without a direct way,** only a relay is left. The free ones are slow. Cloudflare TURN is made for this, see above.

**What needs care:**
- A page is less protected than the app. Updates of the app are signed, but whoever serves the page can change what it does at any time. Publish it
  only through the pipeline, and say so to the people who use it.
- A link is easy to pass on. The host still compares the number and lets in each person.
- The picture may be worse or later than in the app.

**Switches:** "Friends can watch in a browser", off at first, set before sharing. beam always asks about each person who comes that way, also where
others get in without a question. It never works in private mode. Switching it off during a share disconnects everybody who watches that way.

**Try first:** one browser on a phone, over mobile data, before building anything around it.

**To decide:**
- Which domain. It has to be one of the user's own, because the user does not want their GitHub name in a link that friends get (2026-12-24).
- Are there enough friends without Windows to make it worth the work?
- Is a lower quality in the browser acceptable?

## AI upscaling

The user put it off on 2026-12-26. When beam sends a smaller picture, the graphics driver of the viewer makes it large and sharp again.

- **How:** through Direct3D's video processor with NVIDIA's "RTX Video Super Resolution", as Chrome and VLC do. Intel has something like it. For AMD
  nothing was found yet.
- **The catch:** it may have to be switched on in NVIDIA's own settings. It needs the graphics card of the viewer, who may play a game meanwhile.
- **Before that:** better normal scaling helps everybody, so do that first and compare with it.
- **Try first:** one still and one moving picture at two thirds of the size, for quality and for time.

## A second stream for a slow friend

The user put it off on 2026-12-26. Everybody who watches the same thing gets the same stream, so the slowest link sets the quality for all
(`settle` in `src/share.rs`). The host would encode a small second one for whoever is slow.

- **The graphics card** encodes twice then, or three times with two things to share. Measure it on the AMD laptop first.
- **The upload** stays about the same, because each viewer has a copy of their own already.
- **To decide:** from what difference on somebody gets the small one, and when they come back.
- "Friends pass the picture on" in IDEAS.md changes who sends to whom, so plan the two together.

## Known and not fixed yet

These are not new features. They are faults and gaps in beam as it is now, found by reading the code unless it says something else. The user decides
when they are next.

**Faults and gaps**
- **The graphics driver restarts.** beam does not recover by itself: capturing or encoding fails, and the share ends. It should open the graphics
  card anew and go on. Not tried yet.
- **Coming back after a lost connection.** With a code, beam could check better that it is the same host as before, because the number is only
  compared the first time. Idea: the first yes gives the viewer a ticket, and both sides use it when the viewer comes back. That changes what both
  sides say, so older versions have to keep working.
- **Private mode after Tailscale was off.** When Tailscale is switched off and on, the line between paired friends probably does not come back by
  itself in every case. While Tailscale is missing, beam looks for it every minute. But a line that is open already keeps its old address and port, and
  relies on iroh to open them again. During a share, the small packets (`src/nudge.rs`) depend on the same thing. Try it first. Switching private
  mode off and on, or starting beam again, opens the line anew.
- **Selecting text in the console window** holds up the command-line version until you press Esc. Only the lines about pausing are written in a
  way that does not wait.
- **Sharing File Explorer with its sound.** beam leaves out its own sound, but a voice app that was started from File Explorer can still be heard,
  because Windows counts it as part of File Explorer.
- **Renaming a friend you are watching.** The title over the video and the soundboard there keep the old name until you open the window again.

**Building and releasing**
- **A newer FFmpeg.** Two fixes for AV1 when the picture changes its size (`d48459f0f7` and `2b24363707`) came into FFmpeg on 2026-12-23. beam's build
  is from 2026-12-22, and on 2026-12-25 they were not in the 9.1 branch yet. beam starts its decoder anew for each size, so nothing is known to go wrong
  today. Take them once there is a 9.1 build with them, or with the next larger version.
- **A newer GStreamer.** beam uses 1.28.9 with two plugins that are built from its source with small changes ([vendor/gstreamer.md](vendor/gstreamer.md)).
  For a newer version, change the numbers in `vendor/gstreamer/make.ps1`, try whether the two patches still fit, and do the stripes test.
- **Where a release is tried out.** `publish.ps1` starts the finished app on the PC that also holds the signing key. It would be better to do that in
  Windows Sandbox. Better still is a build that anybody can repeat byte for byte, so that everyone can check it.

**Tests on real hardware that are missing**
- the screen goes to sleep during a share
- the monitor is unplugged for less than 15 seconds, and for more: after 15 seconds beam gives it up, and the share ends unless a second thing is there
- another monitor is plugged in at its place: beam must not show that one
- the graphics driver restarts
