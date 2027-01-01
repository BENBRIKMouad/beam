# What is new

## 0.4.3

- **Clearer names.** Many buttons, settings and messages say more directly what they do, and one thing has the same name everywhere: **Resume** instead of Go on, **Relay** instead of Detour, **Unpair** instead of
  Forget for a friend, **Shortcut** instead of Keys, and **Use defaults** instead of Use my usual. The search in the settings still finds the old names of the settings.
- **Readable video stats.** Pressing **S** or clicking **Stats** in the video controls now shows a clear panel with the resolution (and **Down from** when scaled down), frame rate, whether the connection is **Direct**, **Relay** or **Switching…**, the estimated delay, and the incoming bitrate.
- **Hybrid post-quantum key exchange.** Connections between PCs now require both X25519 and ML-KEM-768 to help protect recorded shares from future quantum computers. Both PCs need this version.
- **Two shared things stay in place.** While sharing two windows or monitors, both previews stay side by side and scale evenly when you swap them.
- **A clearer full-screen button.** While watching in full screen, the button in the video controls shows how to leave full screen.
- **Pairing copies only the code** (with the address in Private mode), and pausing or resuming plays two soft notes.
- Soundboard tooltips no longer stay behind after the controls hide.

## 0.4.2

- **A new look for the whole app.** Your friends and the field for a code are now in one place, at the left side of the home page and while you share. The buttons for the share are in a bar at the
  bottom. The app is grey, and a color always means something: red is live, amber is paused, and green is a friend who shares. While you share, the frame around the picture shows the same.
- **You have a profile.** Your name and picture are at the top right, and a click changes them. They stay on your PC. The gear beside them opens the settings.
- **People in your Tailscale have their pictures** in the list of who can watch in Private mode. beam downloads each one once, from where Tailscale says it lies, mostly Google, GitHub or Microsoft.
- **A small window has all the choices for the resolution.** They go by the largest of your monitors now, and not by how large the window is at that moment.
- **Pages about something that ended go away by themselves** after 10 seconds, and beam is back on the home page. A click or a key keeps them.
- **Your paired friends never need a code.** Who can watch has two choices now: **Only my paired friends**, and **Anyone I let in**, where friends click your name and everyone else needs the code. The question before each viewer and the maximum number of people are there for both, and friends count too.
- **Custom is a stream quality of its own.** beam chooses it as soon as you change the resolution, the frame rate or the bitrate.
- **The settings are lists instead of cards.** The names are as before.
- **Settings are easier to find.** **Privacy & security** has who gets in without a question, whether viewers can see beam itself, the private mode and the router. **Advanced** has your own relay and the video engine.
- **Reset to defaults**, under Advanced, sets all settings back at once, and **Undo** brings them back. Your friends, sounds and remembered programs stay.
- **The slideshow on the home page is gone.** The home page always shows all windows and monitors.
- **"Sharing for you" goes away when the share is over**, also if the beam of your friend crashed and started again, or if the share was stopped while it opened. Your friend needs this version for it.
- **Forgetting a friend counts at once during a share.** It could take up to a second. If beam was just asking you about them, the question goes away, and nobody slips in at the same moment.
- **A share for paired friends can run for days.** Friends who joined more than a day after its start could not find it.
- **A question to share is not lost any more** when the connection to your friend breaks just then. beam asks once more when they are back, for up to 15 minutes.
- If the list of your friends cannot be read for a moment, beam still knows who shares.
- Whoever asked you to share and was then removed as a viewer no longer reads that you still share.
- A click on a friend whom you already watch brings their video to the front, instead of joining again and perhaps asking them once more.
- A question to share that arrives while you already share with that friend does not come up after the share.
- Renaming a friend keeps their waiting question, and a new friend with an old name no longer looks as if they share.
- You are not told once more that a friend shares when only the connection broke for a moment.

## 0.4.1

- **A choice of video engine**, in the settings under General: FFmpeg as before, or GStreamer. Friends can use a different one, and this version and 0.4.0 can share with each other. When a PC
  with an NVIDIA card shares, GStreamer starts more smoothly, because beam can use more of the connection without sending a large extra picture for it. On the command line it is `--engine`.
- **beam starts lighter.** It no longer lists all your installed programs each time, which kept the processor busy for about a second, also when beam starts with Windows.
- **A friend gets in sooner right after you start.** In networks where some of the public relay servers do not answer, a new share could only be found after about three seconds, although the code was
  there. Now it takes about half a second.
- **beam does much less while your paired friends are offline.** With 20 of them, it takes about a quarter of the processor time it took before, and finds a friend who is online sooner.
- **A minimized video costs next to nothing.** Whoever minimizes the window of a share gets only the sound, until they open it again. If nobody else watches, the PC that shares encodes nothing either. Both of you
  need this version.
- **The picture goes on sooner after the network was gone for a moment.** After a break of five seconds it took between one and four more seconds, and now about a tenth of a second.
  The PC that shares needs this version.

## 0.4.0

- **A new look.** The first page is a room with a screen in it. It shows live what you would share, and the picture throws its light on the wall and the floor. During a share the light reaches
  everyone who watches, and a pause turns it amber.
- **Sharing takes one click less.** What you share, who can watch, and the picture quality with the sound are all on the first page, around one **Start sharing** button.
- **Picture quality and sound have a window of their own**, with a line about each quality. Everywhere, beam now says "fps".
- **Everything during a share is in one bar**: Pause, Swap, Change, Soundboard, Invite, Minimize to bar and Stop. A click on somebody who watches shows their connection and **Remove viewer**.
- **Clearer words everywhere.** Settings and warnings say exactly what they do. A button with only an icon says its name when the mouse is on it, and a small **i** explains more.
- **A much clearer picture on weak Wi-Fi and slow connections.** beam took a ping that goes up and down for a full connection, and could fall to a few coarse blocks although there was plenty of room.
  Now it stays. 
- **No more long freezes when Tailscale changes its route.** For about five seconds, nothing got back to the PC that shares, and it stopped sending. Now the answers go through the relay for that long, and the picture
  pauses for about half a second. The one who watches needs this version. If both have it, it works best.
- **Automatic now puts a clear picture first.** On a slow connection it keeps the full size and sends fewer pictures, down to 10 fps, before it makes them smaller. When the connection recovers, the full size comes back
  first. It may also use half as much more upload where a picture needs it. "Best motion" and "Save upload" work as before.
- **Sharpest text is sharper than ever.** Small coloured letters keep their exact colours, and each picture gets all the bits it needs. While a whole page moves there may be only about 10 fps, and the picture can be up to
  a second behind. For the exact colours, both of you need this version.
- **Pictures that do not fit the window look sharper**, and thin letters no longer break up when they get smaller.
- `beam --prefer auto`, `motion` or `text` chooses what counts, `--coarse` how strictly, and `--log` shows each change. The app keeps the changes of the last share in `picture.log`.
- **Fewer settings.** What belongs together is one card with clear choices, such as "In-app pop-ups", "Paired-friend sharing alerts", "Pause" and "Default audio and picture quality". Everything you chose stays as it was.
- **Never ask me**: paired friends can now all get in without a question, if you choose that in the settings under Friends.
- **Buttons name what they act on**: Remove viewer, Remove sound, Forget a friend, and Stop showing the second thing.
- The code can be typed as soon as its field is open, and when Windows keeps friends out, beam opens the way to solve it by itself.
- **beam finds the next version after an update, too.** It stayed at "beam is now version ..." and offered nothing newer until it was closed and opened again.
- **The four sounds of the soundboard are real recordings now**: an airhorn, applause, a snare drum with a cymbal, and a trombone.
- **Sharing and joining start sooner.** The code is there right after the click, and a direct way through a strict router is found about three seconds faster.
- **The router opens a port for your friends on more PCs.** beam asked for that before, but the question could leave through the wrong network adapter. The port closes when the share ends.
  Between two homes, a friend was in after 3.5 seconds instead of 6. If you do not want an open port, switch it off in the settings under Connection.
- **Removing somebody keeps them out.** In a share where the code alone was enough, beam asks you about everyone new from then on.
- **A private share for friends you chose lets in only their PCs**, also in the first seconds and when Tailscale does not answer.
- **A share survives a monitor that goes to sleep**, also with the pause for a locked PC switched off. beam never shows another monitor in its place.
- A picture that stands still no longer makes beam think that your PC is too slow.
- Sharing a window of File Explorer leaves out the sounds that beam itself plays.
- A damaged file costs neither your settings nor your sounds.
- A sound file that you drag into beam arrives again.
- beam no longer crashes when you mute at the wrong moment. "Click to watch", "Share with" and "Try again" do what they say, a speed test that broke off does not stay on the screen, and the
  page of a friend scrolls in a small window.
- beam sets limits to what the other side can send, so that a broken or hostile beam cannot keep yours busy.

## 0.3.0

- **Your friends see a GIF while your PC is locked**, instead of your lock screen, and hear nothing. The share goes on by itself when you are back within an
  hour. After that, it takes a click. The same goes for a PC that sleeps, and for when somebody else uses Windows. It is on at first.
- **A pause shows a GIF too**, with "Paused by your friend" instead of a black picture. Choose your own in the settings under Sharing.
- Whoever watches a PC that goes to sleep stays connected for up to an hour, instead of a minute.
- **beam remembers sound and quality for each program**, and has a "My usual" for everything else. The settings list what it remembers, and forget it.
- Who can watch, and how many, start fresh with each share.
- **Ask a paired friend to share.** Click "Ask to share" on their card. They pick what to show, and you get in without another question. Nobody can ask you
  before you switch that on, in the settings under Friends.
- **Questions come in a small window in the corner**, which never takes your mouse or keyboard. It can ring, and it can stay away during full-screen games.
- **See how well you reach a friend.** Their card shows the ping, and whether the way is direct. A test of ten seconds on their page says which picture gets through.
- For both, the app stays connected to paired friends whose app is open.
- **Share two things at once.** Pick two windows or monitors, and swap with one click or Ctrl+Alt+S. Everyone sees the same, and the sound follows the picture.
- **Friends can choose**, if you switch it on: then each friend decides which of the two to see. Your PC makes two pictures only while friends look at different things.
- **A soundboard.** Play an airhorn, applause, a drum roll, a sad trombone or up to ten seconds of your own, and everyone who watches hears it, whatever you share.
  Paired friends can play them too, until you switch that off, for all or for one. People who came with a code cannot until you let them.
- **Friends can bring a sound of their own.** It waits quietly until you have listened to it and allowed it.
- A monitor is shared without the sounds that beam itself plays, so watching a friend at the same time should make no echo.
- **Settings have tabs and a search.** Just type, or press Ctrl+F. It knows other words for the same thing, such as "hotkey" or "dark mode", forgives a typo, and what it finds can be changed right there.
- The theme is chosen by a picture of it, and a click on the name of a switch switches it too.
- **Private shares get through the firewall by themselves.** Over Tailscale, beam sends a small packet to your friend's PC first, so that the firewall of
  Windows takes your friend for an answer. Both of you need this version.
- **Let friends connect.** When the firewall would still keep friends out, beam says so beside the address, before you send it. One click, one question from
  Windows, and it is fixed.
- **Who can join?** In private mode you share with all your Tailscale friends, or choose some of them. The button says with whom. Nobody else from your
  Tailscale gets in or can tell that you share. Sound and quality are one click away, under Change.
- **One invite.** Copy it, send it, and see who is watching, who wants to, and who is not here yet, by name.
- beam says it plainly when nobody is on, when Tailscale is off or empty, and when Windows may block your friends, and has a button for each.
- **beam asks before paired friends join**, every time, also those you had let in without a question before. Switch that off in the settings under Friends, and the
  page of each friend decides.
- **Paired friends are recognised when they come with a code**, so the question names them, and those you do not want to be asked about get in at once.
- **Somebody who only claims to be your friend is easier to notice.** Whoever watches with a code is told at the start how to see it, and so are you when beam asks.
- **`beam` in a terminal decodes in a locked-down process**, as the app always did.
- **A spare key for updates.** If the key that signs new versions is ever lost or stolen, the spare takes its place, and beam refuses the old one.
- In private mode beam says how old it is, and asks GitHub for a newer version once if you want it to.
- Strangers who find the way to your PC cannot keep your friends out by taking all the places.
- When a private share does not answer, beam finds out whether it is Tailscale that does not reach the other PC, and says so.
- **The picture is sharp from the start.** Some shares began small and rough, and took about ten seconds to get sharp.
- Arrow keys go through the tabs and through every choice, and Ctrl+Tab to the next tab.

## 0.2.1

Nothing new to see. It is there to show that the update button works between two versions that are out.

## 0.2.0

The first public version.

- **An update button.** beam downloads a newer version, checks the signature of its maker, and starts again. This is the last zip to unpack by hand.
- **Beside the clock.** Closing the window leaves beam there. While you share, a small bar stays on top, with pause and stop.
- **A mini player.** Press P over a video, and drag it where you like.
- **Friends hear when you share**, if both of you switch that on. Each friend keeps a volume of their own.
- **Shortcuts** that open beam and mute the friend you watch, from any program.
- **German, Spanish and French**, translated by a machine.
- **Start with Windows, a relay of your own**, and a share that lets everyone with the code in, for one time.
- A question whether to let someone in does not throw a game out of exclusive full screen any more.
- A calm picture over a good connection is not called weak any more.
