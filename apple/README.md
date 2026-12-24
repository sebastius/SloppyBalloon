# Sloppy Balloon for the iPhone, the iPad and the Mac

Two SwiftUI apps on the shared Rust core: one for the iPhone and the iPad, one for the Mac.
They share their sources (`SloppyBalloon/Sources`); what differs between UIKit and AppKit
is in `Platform.swift`.

They do what the Linux app does: IRC directly and through The Lounge, Matrix (with
encryption, spaces, threads, reactions and edits), the comic and the text view, pictures
and link previews, sending files, mentions and notifications, ignoring and reporting.

- **iPhone:** the conversation fills the screen; the channels and the people in a channel
  slide in over it on glass. iOS closes connections in the background, so IRC is best used
  through The Lounge, which stays connected; Matrix works directly.
- **iPad:** the channels in a sidebar.
- **Mac:** a sidebar, a menu bar with shortcuts (⌥⌘↑ and ⌥⌘↓ for the previous and next
  channel, ⌘1 to ⌘9, ⇧⌘T for comic or text, ⇧⌘M for mentions) and a settings window (⌘,).

## Building

On a Mac with Xcode, Rust (https://rustup.rs) and [XcodeGen](https://github.com/yonaskolb/XcodeGen):

```sh
git clone https://github.com/sebastius/SloppyBalloon.git
cd SloppyBalloon
tools/build-apple.sh --phone          # the core for the iPhone, its simulator and the Mac
cd apple/SloppyBalloon && xcodegen    # makes SloppyBalloon.xcodeproj
open SloppyBalloon.xcodeproj
```

Pick the scheme `SloppyBalloon` (iPhone and iPad) or `SloppyBalloonMac`, choose your team
under Signing & Capabilities, and run. `tools/build-apple.sh` without an option builds an
optimised core, as for a release; `--debug` builds a quicker one, with debug information.
Run it again after the core changes.

Settings → About → Licences shows `LICENSE`, `THIRD_PARTY_NOTICES.md` and
`data/licences/dependencies.txt`, the licences of the core's libraries. When the core's
dependencies change, make that file again with `tools/licences.sh` (it needs
[cargo-about](https://github.com/EmbarkStudios/cargo-about)).

`apple/BalloonCore` is the core as a Swift package (`import BalloonCore`), with its tests:

```sh
cd apple/BalloonCore && swift test
```

## Testing

The apps can use the test setup in `testenv/` (see its README): through the tunnel, the
simulator and the Mac reach the same servers and bots as the Linux app.
