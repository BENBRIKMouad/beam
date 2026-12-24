# What is new

## 0.3.0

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
