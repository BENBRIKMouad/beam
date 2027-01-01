# The beam guide

The details behind the [README](README.md). For a first share, [START HERE.txt](app/START%20HERE.txt) is enough.

[Using it](#using-it) · [Command line](#command-line) · [Security and privacy](#security-and-privacy) · [Building](#building)

## Using it

### Codes, and letting people in

- The home page shows everything that you can share. The side on the left has your friends and **Pair a friend** (the **+**), and below them the field **Have a code?**. If there is a newer version, **Update to** is there, too.
- At the top right, on the home page and while you share, are your picture and name, and beside them the gear, which opens the settings.
- Click your name to change your profile: a **Display name** of up to 40 letters, and a color or a picture of your own. The name is that of your Windows user at first, and an empty field brings it back. **Choose picture** takes a PNG or JPEG of up to 20 MB and 8000 pixels wide or high, and
  **Remove picture** brings back the first letter of your name. All of this stays on this PC. Your friends see the name that they gave you.
- Beside that are two lists: **Applications** are the open windows, and **Entire screen** are whole monitors, with their size and refresh rate. The number beside each says how many there are. Minimized windows
  are not among them. One click selects, and two clicks share it at once. Typing searches the windows by their title and their program, and the search field is above them on the right.
- The bar at the bottom shows what is selected, who can watch, the sound and the stream quality, and has a **+** for a second thing and **Start sharing**. In a narrow window it takes two lines.
- With the keyboard, the arrow keys go from one to the next. <kbd>Enter</kbd> selects, and <kbd>Enter</kbd> on the selected one shares it. <kbd>Esc</kbd> first closes what is open, then clears the search.
- To watch with a code, type or paste it into the field below **Have a code?**, on the left, and click **Watch**. <kbd>Ctrl</kbd>+<kbd>V</kbd> puts it there from anywhere on the page. The same field is there while you share.
- When you click **Change source** during a share, a page with all windows and monitors opens. **Cancel** leads back, and so does <kbd>Esc</kbd> once the search is empty.
- However you start, beam asks once more if anyone with the code could join without a question.
- If nothing moves in beam, **Animation effects** are off in Windows, under Settings > Accessibility > Visual effects. beam does as Windows does.
- Each share gets a new code. Send it privately. While nobody watches, it is below the picture on the page of the share, and a click copies it. After that it is under **Invite**.
- During a share the bar has **Pause**, **Change**, **Soundboard**, **Invite** and **Stop sharing**, and also **Swap** with two things. On its left it says what you share, and since when. The large picture shows what your friends see. Its frame is red with **Live** while you share, and amber while the share is paused.
  In the first second of a share, **Stop sharing** does nothing, so that a second click on **Start sharing** cannot end it.
- If you close the window during a share, the share goes on, and beam stays beside the clock. With **Floating live bar**, in the settings under Sharing, a small bar stays on top of your other windows whenever you close or minimize
  the window. It shows that you are live, how many people watch, and buttons to pause, stop and open beam. There is also a button **Minimize to bar** for it. The switch is off at first. Viewers never see the bar.
- Everyone who watches is on the left, and below them your friends who share right now. **Watch a friend too** lists all paired friends, so that you can watch one of them while you share. It has a green dot while one of them shares.
- A page that only tells you how something ended, such as **The window was closed**, goes back to the home page after 10 seconds. A thin line at the bottom shows how much time is left. Click anywhere in beam or press a key, and the page stays. While beam is minimized or closed to the clock, the time does not run.
- A button that shows only an icon says its name when the mouse is on it. What you choose under **Change** counts for this share only, and your settings stay as they are.
- Beside everyone who watches it says **Good connection**, **Limited connection** or **Slow connection**. That is about their connection only.
- Click somebody who watches to see their connection, or to **Remove viewer**. They leave at once, and their PC cannot come back into this share. A paired friend stays your friend. From then on beam asks you about everyone new,
  except paired friends whom you let in without a question.
- Until you say yes, nobody gets picture, sound or details. Let your friend read out the number on their screen. If it matches yours, nobody
  sits in between.
- After a minute without an answer they are turned away, and can try again. A no is final, and after five of them nobody new gets in with the code. Paired friends still can by clicking your name, and those you refuse do not count.
- Whoever was let in can come back without a question until you stop sharing.
- That also counts if you let everybody in without a question. The one you removed still has the code, and another PC with it has to be let in by you.
- Nobody new gets in once **Total viewer limit** is reached. That counts everyone who was let in, also those who have left. Paired friends count too, once each, however they come. Anyone else who changes to another PC counts as someone new. It starts at 4, or at the number of your paired friends if you have more, and goes up to 16.
- Whoever watches with a code reads at the start: if your friend has not approved you yet, this may not be their PC, so close the video and contact them.

### Paired friends

- In the app, both click **Pair a friend**. One of you clicks **Make a code** and **Copy code**, and the other one pastes it there. In Private mode the address is copied with it. In the terminal, run `beam --pair` and send your friend the command it shows. Compare the
  number, and give each other a name.
- **Who can watch**, in the bar at the bottom, says **With a code** at first. Once you have a paired friend, it says **Friends or a code**, and has two choices:
  - **Only my paired friends** need no code, and nobody else can join.
  - **Anyone I let in** is for both, and is chosen at first: your paired friends click your name, and everyone else needs the code. If **Notify friends that I'm sharing** is on, they hear of these shares too.
- Below them are **Ask me before each viewer joins**, **Total viewer limit** and **Friends can play sounds**, for both choices. With **Only my paired friends**, switching off the first one lets all of them into this share without a question.
- Your friends are on the left of the home page. Whoever shares is green, with **Sharing now**, and one click watches them. If you watch them already, it brings their video to the front. A click on another friend opens a small window with **Watch**,
  **Ask to share** and **Friend settings**, which leads to their page.
- **Approval for paired friends**, in the settings under Privacy & security, has three choices. **Always ask me** is chosen at first: the app asks you about every friend, every time.
  **Decide for each friend** leaves it to the page of each friend, with **Ask me each time** or **Never ask for this friend**. **Never ask me** lets all paired friends in without a question. It counts at once, also in
  a share that runs. People who come with a code are asked about as before. The command only knows the pages of the friends.
- Paired friends who come with a code are recognised, so the app names them, and those you let in without a question get in like that there, too. Their PC
  proves it with the secret of your pairing. Whoever else has the code cannot, and learns nothing about whom you are paired with. A friend with
  a version before 0.3 is asked about like everyone else. In a share where the code alone is enough, they are recognised too, so unpairing throws them out there as well.
- **Unpair**, on the page of a friend, ends the pairing. If you are sharing, it throws them out at once.
- The app stays connected to paired friends whose app is open, too. The small window of a friend then shows the ping, and whether the way is direct.
- A share for paired friends can run for days, and friends still find it. In Private mode its address changes at midnight UTC, so give friends who join later the new one from the page of the share.

### Asking a friend to share

- Switch on **Allow sharing requests**, in the settings under Friends. It is off at first. The page of each friend has a switch of its own. When you
  switch it off, their **Ask to share** button goes away at once.
- Click a friend who has beam open, and then **Ask to share**. They see who asks and pick what to show, and nothing is ever shared by itself.
- You get into that share without another question. This counts for you and for that share only.
- You can ask three times in a row, 15 seconds apart, and at most 3 times in 15 minutes, 6 in an hour and 9 in 8 hours. A yes starts the count anew. After a
  "Not now" you wait until the 15 minutes are over.
- If the connection to them breaks just then, your question is not lost. beam asks once more when they are back, for up to 15 minutes.
- The question stands in the corner of the screen for 15 seconds, and waits in beam for the rest of the 15 minutes. That corner is also for friends who want to join or to test
  the connection, and those have a minute.
- **In-app pop-ups**, in the settings under Friends, says when this window pops up: **Always**, **Not during full-screen games** or **Never**. Then it waits until you leave the game, or waits in beam. **Play a
  sound** lets it ring, also when nothing pops up. A few games hide the window in any case.

### Testing the connection to a friend

- The page of a paired friend has **Test connection**. They are asked each time. It takes ten seconds and up to 80 MB, and both of you can stop it.
- It says what gets through to them: 4K, 1440p or 1080p, and how many fps. That is for one viewer. The result stays until beam closes.
- The test looks for the speed bit by bit and never goes above 80 Mbps. Over a public relay it stays below 8 Mbps.
- There is no test while one of you shares or watches. If a share begins, the test stops.
- In Private mode it works with friends in your Tailscale, once beam knows who they are there.

### Sound and quality that come back

- beam keeps the sound and quality you last shared each program with, by the name of the program. It never keeps what a window was called, or who may join.
- The qualities are **Automatic**, **Best motion**, **Sharpest text** and **Custom**. **Custom** is for a **Target resolution**, a **Target frame rate** and a **Maximum bitrate per viewer** of your own. It starts with the numbers of the quality before it, and beam chooses it by itself as soon as you change one of them.
- **Target resolution** has **Source**, **1440p**, **1080p** and **720p**, which are 2560, 1920 and 1280 pixels on the longest side. **Target frame rate** has 30, 60, 90 and 120 fps. Only
  sizes that are smaller than your picture are there. For a window, the largest of your monitors counts, because you can make the window larger during the share. Below that it says how large your picture is now, and what friends get at most. beam never enlarges the picture.
- With **Custom**, **On slow connections** says what gives way: **Balanced** does it like **Automatic**, **Lowest delay** like **Best motion**, and **Sharpest text** like the quality of that name. Your own numbers stay when you change it.
- **Maximum bitrate per viewer** is automatic at first and goes along with the resolution and the frame rate. As soon as you change it, it says **Set by you** and stays, and the button **Stream quality** shows it too. **Reset to automatic** gives back only the bitrate. If your **Total upload limit** is lower, it says so below. With two things, the numbers are about the one that friends see first.
- **Automatic** puts a clear picture first, and fps after it. It sends the full size with up to 120 fps. **Best motion** puts motion first, for games, with up to 2560 pixels on the longest side and 120 fps.
- **Save upload** from older versions is gone. Programs that you shared with it now have **Custom** with **Lowest delay**, 1080p, 60 fps and 4 Mbps. If it was your default, that is **Automatic** now.
- **Sharpest text** puts sharp letters above everything else. A picture goes out only once the one before it is nearly through, so there are up to 60 fps while you type, and often only about 10 while a whole page
  or a video moves. It can be up to about a second behind. Small coloured letters keep their exact colours if everyone who watches has this version, on pictures up to 2160 pixels high.
- **Default audio and stream quality**, in the settings under Sharing, holds your defaults, for everything else. Only you change them.
- **When sharing again**, in the same place, says whether beam uses your last settings or your defaults. Below it is what is remembered. Forget one, or all of them. With **Use defaults**, nothing remembered
  is used and nothing is added.
- **Change source**, under **Change**, goes on with the sound and quality of the share that runs.

### Two things at once

- Pick one thing, then **Add a second window or monitor**, the **+** in the bar at the bottom, and click the second one. **Cancel** leaves it at one. With two, the bar has a button that shows the second one first, and one that removes it.
  During a share, adding a second thing is under **Change**, and **Stop showing** takes one of the two away. Friends see the first one. The other waits, and nobody can tell what it is or that it is there.
- <kbd>Ctrl</kbd>+<kbd>Alt</kbd>+<kbd>S</kbd> swaps them, also from inside a game. So do **Swap** and a click on the other picture on the page of the share, and the floating live bar. You can choose another shortcut in the settings.
- Friends hear only what they see. The sound follows the picture.
- If the window on show closes, friends see the other one at once, and beam tells you. If it is a monitor and it is unplugged, that takes 15 seconds, in case it comes back. So take only
  things that friends may see.
- **Who chooses the source?** is **I choose** at first. Pick **Each viewer chooses** in the settings under Sharing, or under **Change** for one share. Each friend then sees the names of both programs, but never what their
  windows are called, and picks one there or with <kbd>C</kbd>. Swapping does not move a friend who picked. With **Follow** and your name, they go back to following you.
- Your PC makes two pictures only while friends look at different things. If that is too much for it, the picture that fewer friends watch gets simpler, and beam says so.
- The command `beam` shares one thing. It can watch a share of two.

### Sound

- Sharing a monitor sends everything you hear except Discord, so that friends do not hear themselves. The app can leave out another voice app instead.
- Sharing a window sends the sound of its program and of the programs it started.
- Apps from the Microsoft Store may stay silent when shared as a window.
- beam leaves out what it plays itself, so sharing both ways at once should make no echo. That also counts when you share a window of File Explorer. A voice app that you started
  from File Explorer can still be heard there. If you still hear an echo, one of you should mute the other.

### The soundboard

- The sounds are under **Soundboard** during a share, in the floating live bar, and for friends in the controls over the video. Four come with beam. **+** adds your own: drag a file in, and pick up to ten
  seconds of it. All of them are brought to about the same volume.
- Everyone who watches hears a sound, whatever you share, even a window without sound. Friends who are only in a voice call with you do not.
- One sound plays at a time. After it, whoever played it waits four seconds. During a pause nothing plays. One more click, or the same shortcut again, ends your own sound, and you can end those of
  others.
- Sounds have no shortcuts at first. **Set shortcut** is in the settings under Sharing, where **Remove shortcut** takes one away again and the bin deletes the sound. They work in every program, but only while you share.
- **Soundboard controls** (the button with the sliders) says who hears the sounds, who can play them, and what was played. Paired friends can play from the start.
  **Soundboard access**, in the settings under Sharing, has **Off**, **Only me** and **Me and paired friends**. For one share, there is a switch where you choose who can watch. Whoever came with a code can only play once you let them, for that share.
- Friends can send sounds of their own, with **Send a sound**. Nothing pops up: a new one waits until you listen to it, which only you hear, and click **Allow**. It becomes a button for that friend only.
  Your yes stays until you click **Remove sound** in the settings. If the file changes, beam asks again.
- When a friend plays something, everyone who watches reads the name that you gave this friend.
- Whoever watches has a volume of their own for the sounds, apart from the game, and can mute them.
- With **Off** in the settings, the soundboard is gone for everybody at once. The command `beam` has none, but it hears that of others.

### Pausing, and games in full screen

- <kbd>Ctrl</kbd>+<kbd>Alt</kbd>+<kbd>P</kbd> (the left Alt key) pauses, also from inside a game. Viewers hear nothing and see a GIF that says who paused. On your own PC, two soft notes go down for a pause and up when it ends.
- beam pauses by itself while the PC is locked or asleep, or while somebody else uses Windows. Viewers read that you are away for a moment. If you are back within
  an hour, it goes on by itself. After a longer time you click once. A pause you made yourself always stays until you end it.
- Switch off **Pause sharing when this PC is locked** in the settings under Sharing, under **Change** for one share only, or with `--no-away`. Then viewers keep hearing the PC.
- A share goes on after your monitor was off or asleep. If the monitor is unplugged while you use the PC, beam waits 15 seconds for it. After that the share ends, unless you share a
  second thing. beam never shows another monitor that is in its place.
- The GIF can be your own: choose **Custom GIF** under **Pause**, in the settings under Sharing. It can have up to 8 MB and 2000 pixels wide or high. Everyone who watches gets the file when they join, because a PC that sleeps cannot send it any more.
  A friend with a version before this one still sees black.
- Over a borderless game, beam's questions show, and the floating live bar if you switched it on, and the game keeps the keyboard.
- Over a game in *exclusive* full screen, Windows shows nothing else. The shortcuts still work. If somebody wants to watch, beam rings, and shows the
  question once you leave the game. Let your friends in before you play, or pair with them.

### Slow or relayed connections

- Every viewer gets their own copy, so three viewers at 35 Mbps need 105 Mbps of upload. A 3440x1440 picture takes up to 53 Mbps with **Automatic**, 35 with **Best motion** and 71 with **Sharpest text**, and far less while little moves. Everyone gets what the slowest link can take.
- Somebody whose video window is minimized for more than two seconds gets only the sound, and a slow connection of theirs does not hold the others back meanwhile. If nobody else watches, your PC encodes nothing either.
  The picture comes back when they open the window again. Both of you need this version, or the pictures keep coming.
- **Stats**, in the controls over the video or with <kbd>S</kbd>, shows your connection and the video, updated every second:
  - **Connection** is direct or through a relay.
  - While the connection changes, **Connection** and **Delay** may briefly show a dash. The video stats still update.
  - **Delay** is low up to 100 ms, medium up to 250, and high above that. It is an estimate of the time in the network and in the buffer, which keeps motion even and sound in step. The time that both PCs need for the picture itself comes on top.
  - **Resolution** also says how large the picture was before, if it is clearly smaller now. Either a connection is slow, yours or that of somebody else who watches, or your friend made the window smaller.
  - **Frame rate** is how many pictures you saw in the last second. Few are normal while little moves on your friend's screen.
  - **Data rate** is how much video arrives. It goes up when much moves.
- On a slow connection, **Automatic** keeps the full size and sends fewer pictures: 60, 30, 20, 15 and at last 10 fps. Only if the picture is still too coarse at 10 fps for three seconds does it get smaller. What your
  friend sees can then be about half a second behind. Once the connection recovers, the full size comes back first, and the fps last.
- **Best motion** goes down to 30 fps at most, and then makes the picture smaller. **Sharpest text** goes down to about 5 fps, and makes the picture smaller only as the very last way out.
- A lone viewer still gets a picture and sound at 1 Mbps, with few fps or a small size. With several, one who cannot keep up with a twelfth of the full rate is asked to leave.
- beam says whether a connection is direct. Finding a direct way can take about three seconds, and some offices and mobile carriers do not allow one. Then a public relay
  is used. It cannot read anything, but it is slow: about 10 fps with a small picture.
- To make a direct way more likely, beam asks your router to open ports, while you share or watch and while the app is connected to paired friends. It closes them afterwards.
  If beam or the PC crashes, the router closes them after two hours at most. Many routers do that (it is called UPnP), some have it switched off, and then nothing changes.
- If you do not want that, switch off **Let beam open a port on your router**, in the settings under Privacy & security. Then beam never asks the router. Everything else works as before, but
  connecting can take a few seconds longer, and with some routers a friend comes through a relay. A share that runs already keeps its port until it ends.
- Two ways out: [Tailscale](https://tailscale.com) on both PCs, which beam finds by itself once one of you shares their PC with the other, or your own iroh relay, which you enter as **Custom relay URL** in the settings under Advanced. **Save relay URL** confirms that it is saved.
- A direct connection sometimes works in one direction only for a few seconds, most often when Tailscale changes its route. As long as pictures still reach the watcher, their beam then answers through the
  relay, and the picture pauses for about half a second instead of five or more. Private mode uses no relay, so the pause stays longer there.
- When the network is gone for less than about five seconds, the picture usually goes on within half a second after it is back.
- Watchers whose connection drops return by themselves within a minute. If the other PC was locked or went to sleep before, they wait for up to an hour.

### Private mode

- With **Private network mode**, in the settings under Privacy & security, beam uses only Tailscale and the local network you are on. It asks no lookup or relay server, does not ask your router to open a port, and never falls back to the internet.
  Only the pictures of the people in your Tailscale come from the internet, see [What is stored, and who is contacted](#what-is-stored-and-who-is-contacted).
- Your friend needs the whole command that you see, such as `beam copper-otter-lantern-walnut-quill --private=100.101.102.103:51234`.
- Local means any network you are on, also in a café. People there could try to connect, but still need the code and your yes.
- You do not need it for Tailscale. Without Private mode, beam takes the fastest way it finds, through Tailscale or not.
- The Windows firewall can keep friends out. Over Tailscale, beam gets around that: while you share, it sends a small packet every ten seconds to the PCs of
  your friends that are switched on, from the port that friends come to. The firewall then takes a friend for an answer. Those PCs can tell that beam runs
  here, and nothing else. Phones and servers get none. It stops while as many are watching as may join. Your friend needs version 0.3 or newer.
- In the app, the button that says who can watch, in the bar at the bottom, decides it: all friends in your Tailscale, or only those you choose. Nobody else gets that packet, and nobody else from your
  Tailscale gets in, not even with an invite that was passed on. Friends whose PC is off cannot be chosen. With **All friends**, they can come once it is on.
  The names and pictures there come from Tailscale, and **Your other PCs** are those of your own account. Whoever has no picture, or one that does not load, has a letter in a circle.
  Phones, servers and PCs that beam does not know do not get in either. The page of the share then shows by name who is watching, who wants to, and who is not here yet.
- Right after you start, beam first has to hear from Tailscale who your friends are. Whoever is quicker waits a few seconds longer.
- Everyone needs the invite and your yes, except paired friends you let in without a question. The app names the others by the PC they come from, as Tailscale
  says. That is only a label, so compare the number.
- Paired friends join with the same invite as everyone else. They can also come without a code: pick
  **Only my paired friends** there, or **Anyone I let in** if others may come with the invite. Then each paired friend needs an address of their own, and with **Only my paired friends** only they get the packet. The first time, beam may not know yet
  who they are in Tailscale, and takes your choice instead.
- The command always takes all friends.
- If the firewall is still in the way, the app opens **Invite**, says so beside the address and offers **Let friends connect**. Windows asks you once. Its own tool `netsh` then
  adds one rule, or changes the ones that Windows made for beam: incoming UDP, for this beam only, from Tailscale and your own network, and only in networks
  that Windows takes for private ones. beam itself never gets administrator rights. If you move its folder, you have to do it again.
- Tailscale itself uses servers of its own, and sometimes its relays. Those learn that your PCs are connected, but cannot read anything.

### Finding a setting

- The settings have seven tabs: General, Sharing, Friends, Privacy & security, Shortcuts, Advanced and About beam. Privacy & security has who gets in without a question, whether viewers can see
  beam itself, the private mode and the router. Advanced has what few people need: a relay of your own and the video engine.
- **Reset to defaults**, at the end of Advanced, sets everything back at once, and also turns **Private network mode** off. Your friends, sounds and remembered programs stay, and so do your answer about updates and your choice of
  who hears of a private share. **Undo** brings your settings back, until you change something else or leave the settings.
- **Video engine**, under Advanced, is what encodes the video you share and decodes the video you watch: **FFmpeg**, which is the usual one, or **GStreamer**. It counts from the next share. Your friends can use a different one, and the picture is equally
  clear with both. When a PC with an NVIDIA card shares, the first second is smoother with GStreamer. If the video makes trouble with one of them, try the other.
- Settings that belong together stand together, such as **In-app pop-ups** or **Sharing alerts**.
- A small **i** beside a name has more to say. Put the mouse on it, or go to it with <kbd>Tab</kbd>. A stream quality tells more in the same way.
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
  + viewer 1 joined, direct, 18 ms, 3440x1440@120, up to 53 Mbps

> beam copper-otter-lantern-walnut-quill   watch (F11 fullscreen, M mute, S stats, Esc quit)
```

| To | Run |
|---|---|
| share another monitor or one window | `beam --list`, then `beam --monitor 2` or `beam --window "title"` |
| send less, for a slow upload | `beam --bitrate 15`, `--fps 60` or `--size 1920x1080` |
| choose what counts when there is no room for everything | `beam --prefer auto`, `motion` or `text` |
| let the picture get less coarse before there are fewer fps | `beam --coarse 26` (1 to 50, lower is sharper) |
| encode and decode with GStreamer instead of FFmpeg | `--engine gstreamer`, on either side or both |
| see each change of size, fps, bitrate and coding | `beam --log` |
| share without sound | `beam --no-audio` |
| let at most this many people join (4 if you do not say) | `beam --max-viewers 2` |
| let everyone with the code in, without being asked | `beam --no-ask` |
| go on while the PC is locked | `beam --no-away` |
| show your own GIF during a pause | `beam --gif cat.gif` |
| use no public server at all | `beam --private` |
| use your own [iroh relay](https://docs.iroh.computer/) | `--relay URL`, on both sides |
| pair with a friend, once | `beam --pair` |
| share with paired friends, and watch one | `beam --paired` and `beam --watch anna` |
| list or forget friends | `beam --friends` and `beam --forget anna` |

`beam --help` lists everything.

## Security and privacy

- **Encrypted between the PCs.** Relays pass on what they cannot read. The two PCs must agree on a key using both X25519 and ML-KEM-768.
  This helps protect a share recorded in transit today from being decrypted by a future quantum computer. The signatures that identify PCs and
  verify updates still use Ed25519, which is not quantum-resistant.
- **You decide who watches.** By default it takes the code and your yes. Comparing the number shows whether somebody sits in between. If your friend already
  sees a picture while you are still asked, refuse: somebody else shows them that picture. With `--no-ask`, or
  **Ask me before each viewer joins** switched off in the app, the code alone is enough until you remove somebody. Then beam asks about everyone new.
- **Watchers cannot control your PC or reach your files.** Besides watching and listening, paired friends can play sounds until you choose otherwise, and others once you let them.
- **Mind what is on the monitor.** Sharing one shows everything on it, including messages and passwords that pop up. Share a window instead when that matters. The app
  hides its own windows from viewers while you share a monitor, unless you switch on **Show beam while sharing a monitor**, in the settings under Privacy & security. The floating live bar is hidden in any case.
- **People you connect with see your IP address**, as in most calls between two PCs. The public servers of [iroh](https://www.iroh.computer/) see it too, and when
  you are connected. In Private mode those servers are not asked.
- **The ports that your router opens** lead only to beam. Whoever finds one still needs the code and your yes, or a pairing. If you share without asking, the code alone is enough.
- **Only watch people you trust.** Video decoders have had security holes. beam decodes in a locked-down process. That helps, but is not a guarantee.

### The locked-down decoder, and what it does not stop

Video and sound are decoded in processes of their own that cannot open your files, use the network, start programs or save files. It costs up to
about 2 ms. beam stops with an error if Windows does not lock them down, and never goes on without.

The locked-down process still has to use your graphics driver, and a hole in the driver or in Windows can lead out of it. The parts of beam that talk to
the network and show the picture run outside. Whoever takes the decoder over can still show you anything in the beam window, freeze it or slow down
your GPU, and read what Windows opens to every such process, such as installed programs and much of your registry. If you watch two people at once, one could
get at the other's picture. So keep Windows and your graphics driver up to date.

For this, beam gives the decoder the right to read `beam.exe` and the FFmpeg and GStreamer files next to it, and Windows makes a folder without files,
`%LOCALAPPDATA%\Packages\beam.decoder`.

### What is stored, and who is contacted

- beam keeps a few small files in `%LOCALAPPDATA%\beam`. Your settings are in `settings.txt`. Versions up to 0.4.1 had them in `app.txt`. beam takes them over once, and deletes that file as soon as the
  new version has started. An older version that you start after that begins with its defaults. Among the files are also the names of programs with a sound or quality of their own, unless you choose **Use defaults**,
  and copies of your GIF and of the picture in your profile, which is kept small. The name in your profile is in `settings.txt`. In `sounds` are your sounds, and those from friends that wait or that you allowed. If the list of them is damaged, beam deletes no sound and keeps the old list
  as `list.old`. `picture.log` says which size, fps, bitrate and coding the last share had, and when that changed. It holds no names, and starts anew with each share.
- **Sounds from friends** arrive as plain sound, never as the file they came from. The locked-down decoder opens them, and beam then makes them anew before anyone else gets them.
- **Pairing** gives the two PCs a secret that is never sent. The keys made from it change every day, so the public servers do not recognise you by them.
  Windows encrypts the secret for your user, which does not stop programs you run yourself. If a friend's PC is lost or infected, unpair from that friend.
- **Paired friends with the app open stay connected to each other**, also while nobody shares. That is how the ping, the questions and the news of a share get through. The
  public servers see the address of your PC for as long as beam is open, and friends can tell that it is. In Private mode this goes over Tailscale only.
- **Sharing alerts**, in the settings under Friends, are off until you tick them: **Notify friends that I'm sharing**, **Notify me when a friend shares**, or both. Only paired friends can reach you for it. The public servers see the address of that PC,
  but not whose it is.
- **Your router** is asked for its public address and to open ports, except in private mode or if you switched that off. Its list of open ports shows them as "beam" or "iroh-portmap".
- **Pictures of the people in your Tailscale** are for the list of who can watch in Private mode. Tailscale says where each one lies, mostly at Google, GitHub or Microsoft, and the app downloads it from there.
  That server sees your IP address, but not that of your friends. beam takes only PNG, JPEG and WebP up to 2 MB, keeps a small copy in the folder `faces`, and does not ask for it again while its address stays the same.
  If one does not load, beam tries again after its next start. Without Private mode, and on the command line, beam downloads none.
- **Looking for new versions** happens only if you agree. The app then asks GitHub when it starts and once a day, and GitHub sees your IP address. Nothing is
  downloaded before you click. In Private mode it never asks by itself, but says how old this version is, and asks once if you click for it.
- **Updates** are accepted only if they are newer and signed with one of the maker's two keys, which are not kept on GitHub. The first zip, which you download by hand, is not checked like that: you
  trust GitHub for it.

## Building

You need [Rust](https://rustup.rs) with the Visual Studio C++ build tools, LLVM (`scoop install llvm`), Git and PowerShell 7.

```powershell
.\get-ffmpeg.ps1                      # downloads FFmpeg to third_party/ffmpeg and checks it
.\get-gstreamer.ps1                   # downloads GStreamer to third_party/gstreamer and checks it
cargo run --release -p beam-app       # the app
cargo run --release -- bench          # the command, here measuring this PC
cargo test --workspace                # some tests need a graphics card and sound
.\release.ps1                         # the zip with both programs, and its SHA-256
```

You need no FFmpeg or GStreamer of your own, and beam takes no notice of one. How the files of GStreamer are made says [vendor/gstreamer.md](vendor/gstreamer.md).

### Checks and releases

- Every push is checked on GitHub for format, warnings, tests and known security holes. Its PCs have no graphics card, so tests that need one are
  left out by name, and `publish.ps1` runs them before a release.
- `release.ps1` stops when FFmpeg or GStreamer is not the expected build, or when a Rust library that is built into beam has a known hole in the [RustSec](https://rustsec.org) list.
  Holes in libraries for other systems, such as Linux, are only shown.
  Without a connection, `-AllowOffline` goes on without a new list.
- To release, raise the version in `app/Cargo.toml`, say what is new in [CHANGES.md](CHANGES.md), push, and run `.\publish.ps1`. GitHub builds it, and
  the PC with the key signs it and makes it public. It stops while a backup of the key lies next to the key, while there is no spare key, and while the repository has self-hosted runners.
  At the end it downloads the public zip and compares it with the one that was signed.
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
