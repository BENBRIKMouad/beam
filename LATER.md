# To think about later

The user has put these off (2026-12-24). **Do not build, try or plan them until the user brings them up.**
The other ideas are in IDEAS.md, and the rule there about switches holds here too.

| Idea | What it is for | Size |
|---|---|---|
| Send a file | From PC to PC, as croc does | Medium |
| Voice chat | Talking without Discord | Large |
| Webcam bubble | A face in a corner of the picture | Medium |
| Save the last 30 seconds | A clip of what just happened | Medium |
| Pass the controller | Local co-op games with a friend | Large |
| Share a game automatically | One click less before a game | Medium |
| Cloudflare as a faster relay | A better picture when no direct connection is possible | Medium to large |
| Watch in a browser or on a phone | Friends without Windows, or who install nothing | Very large |

The last two share one thing: the browser version could use Cloudflare too, for friends that cannot be reached directly.

The first brief ruled out webcam and recording, so ask before starting on the webcam or the clips. Voice chat was ruled out as well, but the
user asked for it on 2026-12-24 and then put it off the same day.

## Send a file

Drop a file on a friend's name, and they click Accept.

**The user's decision (2026-12-24):** a friend of theirs has a solution for this already. beam will take that over, but not now. So do not design one
of our own. When the user brings it up, ask for the code first, and check:
- that the friend agrees, and under which licence it is, because beam is public under MIT
- that it asks each time, never opens a file by itself, and never lets the sender choose the folder
- that Windows marks the file as coming from the internet, so that its own warnings work
- that a large file does not take the connection away from the picture

Viewers can only watch and listen so far, and README.md and GUIDE.md promise that. Change those words along with it.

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
- **Windows can leave out only one program from the shared sound** (`Audience::Monitor` in `src/sound.rs`). Today that is
  Discord, or the voice app picked in Settings. Once beam plays voices itself, beam has to be left out, or everybody hears
  themselves. Then Discord is no longer left out. Decide what happens when both run.
- **Echo without headphones.** Test it with speakers. Look at the echo cancellation that Windows offers before adding a
  library.
- **Delay.** Voice needs less than game sound does. Measure from mouth to ear between two PCs, and set a target first.
- **Who sends to whom.** With several viewers, everything may go through the host. Work out the upload, and who can hear what.
- **Slow links.** Voice should be the last thing to suffer when a connection gets bad.
- **Privacy.** Viewers could only watch and listen so far. Sending sound to the host is new ground, so apply the same
  limits against strangers and broken data as everywhere else.

Plan it separately and show the user the plan before building. Bad echo or delay is worse than no voice chat.

## Webcam bubble

A face in a corner of the picture.

## Gaming

- **Save the last 30 seconds.** A shortcut saves a clip of what just happened. Start with the host's own screen. If viewers can
  save clips of a friend's screen, that friend has to allow it.
- **Pass the controller.** A friend plays a local co-op game with their own gamepad, as in Parsec. Gamepad only, with
  permission each time. It probably needs a driver for a virtual gamepad.
- **Share a game automatically.** beam offers to share when a chosen game opens. It only offers, and never shares by itself.

## Switches for these

Proposals, as in IDEAS.md. Pausing the share also stops the controller.

**The person sharing controls**

| Feature | At first | Where to set it | During a share |
|---|---|---|---|
| Friends can send you files | **Off**, asks each time | Settings, and for each paired friend | Yes |
| Friends can talk | On, but every microphone starts off | Settings, before sharing | Yes, for everybody or one person |
| Your own microphone | Off at the start of every share | Before sharing | Yes, also with a shortcut |
| Friends can save clips of you | **Off** | Settings, before sharing | Yes. Nothing from before it was switched on can be saved, and clips that were saved stay with them |
| Pass the controller | **Off**, asked each time, never remembered | Only during a share | Yes, for one person. A shortcut takes it back at once |
| Your webcam | **Off** at the start of every share | Before sharing | Yes |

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

## Cloudflare as a faster relay

Today, when there is no direct way, beam uses n0's free relays. They are shared and slow, so the picture is small and choppy.
Tailscale is the way around that for now. It works already, and nothing has to be built. An iroh relay of one's own on a rented
server works too, with `--relay` or in Settings.

**Decided by the user on 2026-12-25** (planned, not approved to be built yet):
- iroh stays the default. Whoever shares can switch to Cloudflare, with their own Cloudflare account.
- If the viewer's network blocks UDP, beam goes back to iroh's relay by itself.
- beam asks Cloudflare how much was used, instead of guessing.
- Whoever has set up both Cloudflare and an iroh relay of their own decides in Settings which one is used.

**What it would bring** (looked up and measured on 2026-12-25, but no video was sent through Cloudflare yet):

| | n0's free relay | Cloudflare TURN |
|---|---|---|
| Speed | about 0.4 Mbps, measured on 2026-12-23 | drops packets somewhere above 50 to 100 Mbps or 5,000 to 10,000 packets a second, per allocation (their docs) |
| Round trip from the desktop to the server | about 64 ms (nearest one tried, `euc1-1`) | about 19 ms |
| How it carries data | TCP, so one lost packet holds up the rest | UDP, and also TCP or TLS |

- 35 Mbps should fit, so the picture could probably come close to the normal one. That is a guess until it is tested.
- It does not save upload: the host still sends one copy per viewer. A direct way is still faster.
- Neither can see the screen, because beam encrypts everything between the PCs.

**What it costs:** the first 1,000 GB a month are free, then $0.05 per GB, as of 2026-12-25. Only what Cloudflare sends to the TURN
client counts. What it sends to the other side is "not part of billing":
https://developers.cloudflare.com/realtime/turn/faq/
- If only the host is the client, the video should not count, only the small replies from the viewer. Confirm this on Cloudflare's
  usage page.
- If the viewer is a client, the video counts. Then the free part is about 60 hours for one viewer at 35 Mbps.
- Their docs mention no spending limit. Check the prices again before starting: https://developers.cloudflare.com/realtime/pricing/

**Why it does not work now:** beam connects with iroh, which has its own kind of relay. Cloudflare offers TURN, a standard that
iroh has no client for.

**How it could work:**
- The host asks Cloudflare for a public address, and Cloudflare passes on what arrives there.
- iroh 1.7 has `Endpoint::add_external_addr` and `add_custom_transport` (behind `unstable-custom-transports`), which may be enough.
- If the viewer can treat that address as an ordinary one, only the host needs an account.
- Limits count per allocation, so each viewer should get their own. Three viewers at 35 Mbps would be too much for one.
- The host has to tell Cloudflare each viewer's public IP address before anything from them is let through.
- Cloudflare only gives out IPv4 addresses, so the viewer needs IPv4.
- A pass lasts 48 hours at most. A longer share needs a new one.

**What needs care:**
- **The key** is a long-lived secret. It must never be in the app or the repo. Start with a key of the user's own, entered in
  Settings and stored encrypted for their Windows account.
- Say "Detour" when Cloudflare carries the stream, also if iroh takes it for a direct way.
- If the viewer's network blocks UDP, this way fails, and beam stays on iroh's relay. A TURN connection for the viewer, over TCP or
  TLS, would work there, but is not planned: they would need a pass too, and that video is billed.
  - That is mostly a strict network: an office, school, hotel or airport, or some VPNs. They often let only normal web traffic through.
  - It is probably rare at home and on mobile data, because games and video calls need UDP too.
  - Today beam falls back to n0's slow relay there, which still works because it looks like web traffic.
  - The more common problem is another one: UDP works, but the two routers do not let the PCs find each other. The way with only the
    host as client is meant for that.

**Which way beam takes**, for each viewer on their own:
1. A direct way, as today. Cloudflare is only tried when none is found, so it costs nothing for everybody else.
2. Cloudflare, if the host has switched it on.
3. iroh's relay, if Cloudflare is off, does not answer, refuses the key, has reached the limit, or if no packet of the viewer gets
   through within a few seconds. That last one is what blocked UDP looks like. Nobody has to know or choose anything.

The connection through iroh's relay is there first and stays open, so it can carry the picture until Cloudflare is ready, and again if
Cloudflare fails during a share. In private mode Cloudflare is never used.

**With an iroh relay of one's own as well,** a choice shows up in Settings, only for those who have set up both:
- **The better one** (at first): beam starts on the own relay, so that the picture is there right away. It connects through Cloudflare too,
  compares delay and lost packets for a few seconds, and keeps the better one. If that one gets bad, it switches to the other.
- **Cloudflare**, or **my own relay**: always that one. If it does not work, the other one is used.

Against iroh's free relay there is nothing to compare: Cloudflare is used whenever it works.

**The monthly limit:** 950 GB at first, and it can be changed. The first 1,000 GB are free, and every 100 GB after that cost about $5.
- During a share, beam asks Cloudflare about every minute how much was sent this month (`egressBytes` in
  `callsTurnUsageAdaptiveGroups`): https://developers.cloudflare.com/realtime/turn/analytics/
- That is what they bill, for the whole account, so other PCs count too. It is about 30 seconds behind, and large amounts can be
  estimates. That is why the limit stays a bit below 1,000 GB.
- It needs the account ID and a second token that may only read the usage ("Account Analytics"). Without them, or if Cloudflare does
  not answer, beam counts for itself, as if all video were billed, with a limit of 900 GB.
- Cloudflare's SFU shares the free 1,000 GB, but this number is only about TURN.
- No hard spending limit was found at Cloudflare, so beam has to stop by itself.

**Plan** (from reading the code on 2026-12-25, nothing is tried yet):
1. **Test first,** as below. Stop here if it is not clearly better.
2. **A small TURN client** in a file of its own, for the host only: get a pass, get an address, let a viewer's IP address in, pass
   packets on, and renew all of it in time. One address for each viewer.
3. **Connect it to iroh.** Idea: a socket on the host's own PC stands in for the viewer and passes everything on to Cloudflare. For iroh
   that is an ordinary address, so the experimental interface may not be needed.
4. **Find each other.** `call_back` in `src/share.rs` and `called_back` in `src/watch.rs` already exchange addresses when there is no
   direct way, so Cloudflare fits in there. The viewer has to send to Cloudflare's address first, because of their router. Check
   whether viewers with an older beam do that too, or need the update.
5. **Treat it as what it is.** `Route` only knows relayed or direct, and a relayed viewer starts at 0.4 Mbps with a low limit.
   Cloudflare needs a third kind: full speed, but shown as "Detour". When beam asks about someone, and when it counts strangers, it
   has to use the viewer's real address and not the one of the stand-in.
6. **Settings:** the switch, the fields for the key and for the usage token, a button that tests them, the use this month, the limit,
   and the choice between Cloudflare and one's own relay.
7. **Tests:** off means that Cloudflare is never contacted. A viewer without UDP ends up on iroh's relay with a picture. A wrong key
   and a reached limit do the same. Each choice between Cloudflare and one's own relay does what it says. Cutting Cloudflare off during a share does not end it. Then the stripes test, and the guide.

**Switches:** off at first, in Settings, and can be changed during a share. Show how much was sent this month, and stop at a limit
that the user sets. After that, iroh's relay is used, or one's own.

**What the user has to do:** only who shares, and only if they want it: create a Cloudflare account and a TURN key, and paste the key's
ID and its secret into beam. For the exact usage, also the account ID and the second token. Viewers set up nothing. At most they
have to update beam once. If a viewer shares something themselves, their own settings count, not those of their friend.

**Try first:** a small test between the desktop and the laptop on mobile data. Measure speed, delay and lost packets against n0's
relay. Send a known amount and compare it with what Cloudflare counted, to see whether the video is billed. If it is not clearly better, drop it.

## Watch in a browser or on a phone

A friend opens a link, the host clicks "Let in", and they see the screen. They install nothing, and it could work on a phone, a Mac or
Linux. It is the hardest idea of all, and a second way of sending video that has to be kept working.

**How it could work:**
- **Link:** a static page on GitHub Pages, such as `https://benbrikmouad.github.io/beam/#code`. The part after `#` is not sent to the
  web server. No server of our own, and Tailscale is not needed. A domain of one's own is optional.
- **Finding each other:** the page reaches the PC through the iroh relay, as iroh can run in a browser. Check first whether it can
  do that with the version in use.
- **Picture:** WebRTC straight between the PC and the browser, set up over that first connection. WebRTC needs a STUN server to
  find a direct way. Cloudflare has a free one.
- **Without a direct way,** only a relay is left. The free ones are slow. Cloudflare TURN is made for this, see above.

**What needs care:**
- Whoever controls the page can change what it does. Publish it only through the pipeline.
- A link is easy to pass on. The host still compares the number and lets in each person.
- The picture may be worse or later than in the app.

**Switches:** off at first, set before sharing. Switching it off during a share disconnects everybody who watches that way.

**Try first:** one browser on a phone, over mobile data, before building anything around it.

**To decide:**
- Where the page lies. The user does not want their GitHub address in a link that friends get (2026-12-24), so GitHub Pages under that
  name is out. A domain of its own would do.
- Are there enough friends without Windows to make it worth the work?
- Is a lower quality in the browser acceptable?
