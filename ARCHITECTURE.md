# Architecture

Sloppy Balloon is moving to **one shared core with a native user interface on each platform**.

```
                    ┌──────────────────────────────────────────┐
                    │  core/  (Rust)                           │
                    │  IRC protocol and connections (TLS)      │
                    │  The Lounge protocol                     │
                    │  networks, buffers, lines, members,      │
                    │  mentions, ban lists, whois              │
                    │  comic engine: moods, panels, balloons,  │
                    │  and drawing the panels                  │
                    │  uploads, link previews                  │
                    └───────────────┬──────────────────────────┘
                                    │  UniFFI bindings
         ┌──────────────┬───────────┼──────────────┬────────────────┐
         ▼              ▼           ▼              ▼                ▼
   Linux: GTK4 +   Windows:     macOS: SwiftUI   iPhone/iPad:    Android:
   libadwaita      GTK first,   (shared with     SwiftUI         Jetpack
                   WinUI later  iPhone/iPad)     (later)         Compose (later)
```

## What goes where

**The core** holds everything that is the same on every platform, written and tested once:
talking to IRC servers and to The Lounge, keeping track of what happened, and turning a
conversation into comic panels, fetching previews of links and uploading files. It draws the
panels itself, so a comic looks the same everywhere.

**Each app** holds what belongs to its platform: windows, lists, menus and dialogs in the
platform's own toolkit; notifications; the password store (GNOME keyring, Windows Credential
Manager, Keychain, Android Keystore); choosing files; settings storage.

The core talks to the apps through [UniFFI](https://mozilla.github.io/uniffi-rs/), which makes
bindings for Swift and Kotlin from one Rust interface. The GTK app, in Rust itself, uses the
core as an ordinary Rust library.

## Getting there

The app kept working the whole way: the Python/GTK app used the core through UniFFI's Python
bindings, one piece at a time, until the GTK app itself moved to Rust (1.4.0).

1. **Core** (`core/`), piece by piece, each piece used by the current app as soon as it is done:
   1. IRC protocol: parsing and building messages, ISUPPORT, case mapping, formatting codes. (done)
   2. IRC connection: TLS, registration, SASL, IRCv3 capabilities, reconnecting. (done)
   3. The Lounge connection: web socket, Socket.IO, logging in with a token, reconnecting. (done;
      turning its events into channels and lines comes with the model)
   4. The model: networks, buffers, lines, members, and what IRC messages and The Lounge's
      events do to it, and the /commands (done). Lines carry what happened, not sentences:
      each app words them in its own language. What only an app can do (open or close a
      window, show a dialog) comes back to it from a typed line as an Input.
   5. The comic engine and its drawing. The engine is done: the mood rules, hyphenation and
      wrapping, the cast, and which panel a line goes in, measured with HarfBuzz's shaping
      (rustybuzz) the way Pango measures, and checked against the Python engine line by line.
      The drawing is done too (tiny-skia, the characters' SVG parts with resvg), checked
      against the old Python renderer with image tests: the same panels to the antialiasing.
      (done)
   6. What else every app needs: link and picture previews and uploading files; the settings
      (their defaults, reading and writing them, secrets to the platform's password store);
      the translations, as gettext catalogues (core/i18n/*.po). (done)
2. **Linux, Windows and Mac apps**: the GTK app moves from Python to Rust (gtk-rs), one program
   without Python; it also serves Windows at first. The Mac app in SwiftUI.
   The Linux app is done (app/, since 1.4.0): it uses the core as a Rust library and does
   everything the Python app did, from the same settings; the Python app is gone. Windows
   and the Mac come next.
3. **iPhone, iPad and Android**, later. Phones close connections of apps in the background, so
   these lean on The Lounge or another bouncer.

## Why this way

- GTK does not run on iOS, and only experimentally on Android: the user interface had to be
  native per platform, not the language swapped.
- Rust runs natively everywhere without a runtime, and UniFFI binds it to every UI language
  used here. Matrix clients (Element X, Fractal) share their chat core this way.
