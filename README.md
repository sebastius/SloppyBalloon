# Sloppy Balloon

> **Written by AI.** This project, including its code, tools and documentation, was written
> by an AI coding assistant, directed and tested by a human.
>
> **Pull requests are welcome**, also AI-assisted ones. If an AI helps you, keep it on a
> short leash: small, focused changes, short commit messages and PR descriptions, no
> walls of generated text, comments or summaries. Say what changed and why, and that's it.

A chat app that can show every conversation as a **comic strip**, the way **Microsoft Comic
Chat** (1996) did, or as an ordinary text window. You can switch between the two at any moment
with one button (Ctrl+E). It speaks three kinds of chat:

- **IRC**, straight to any network;
- **The Lounge**, so your networks, channels and history stay online when your device is off;
- **Matrix**, encrypted rooms included.

It is the bigger sibling of the Comic Chat app for the WHY2025 badge and the cyd-comicchat
project, and it uses the same comic engine and Microsoft's own Comic Chat art (released under
the MIT licence). The art here is traced to vector outlines, so it stays sharp at any size.

| Comic view | Text view |
|---|---|
| ![Comic view](docs/screenshot-comic-light.png) | ![Text view](docs/screenshot-text-light.png) |
| ![Comic view, dark](docs/screenshot-comic-dark.png) | ![Text view, dark](docs/screenshot-text-dark.png) |

## Platforms

One core in Rust does the chatting, the comics and the drawing; each platform gets an app of its
own on top of it.

| Platform | App | Status |
|---|---|---|
| Linux | GTK 4 and libadwaita | **Released**: a signed Flatpak, see [Installing](#installing) |
| iPhone and iPad | SwiftUI | In development, see [apple/README.md](apple/README.md); TestFlight comes first |
| Mac | SwiftUI: a macOS app of its own, on the same sources as the iPhone app | In development, together with the iPhone app |
| Windows | WinUI 3 | **First version**: an installer for x64 and ARM64 with each [release](https://github.com/sebastius/SloppyBalloon/releases), see [windows/README.md](windows/README.md) |
| Android | Jetpack Compose | Planned |

On the iPhone and the Mac (in `apple/`, on the same core):

| iPhone: comic | iPhone: dark | iPhone: text | iPhone: channels |
|---|---|---|---|
| ![iPhone, comic view](docs/screenshot-iphone-comic.png) | ![iPhone, comic view, dark](docs/screenshot-iphone-comic-dark.png) | ![iPhone, text view](docs/screenshot-iphone-text.png) | ![iPhone, the channels over the comic](docs/screenshot-iphone-channels.png) |

| Mac: comic | Mac: text |
|---|---|
| ![Mac, comic view](docs/screenshot-mac-comic.png) | ![Mac, text view](docs/screenshot-mac-text.png) |

## Features

**IRC**
- Multiple networks, TLS (with an option for self-signed certificates), SASL PLAIN,
  server passwords, an alternative nickname, autojoin with channel keys and commands to run on connect.
- IRCv3: `server-time`, `multi-prefix`, `away-notify`, `account-notify`, `extended-join`,
  `chghost`, `message-tags`; ISUPPORT (prefixes, channel types, case mapping).
- Flood control, ping timeouts and automatic reconnects with back-off.
- Commands: `/join /part /cycle /msg /query /me /notice /nick /topic /whois /mode /op /deop
  /voice /devoice /kick /ban /invite /away /back /names /ctcp /ping /list /quote /close /clear
  /appear /connect /quit /help`; anything else is sent to the server as is.
- mIRC colours and formatting, clickable links, nickname colours, highlights and extra
  highlight words, desktop notifications, plain-text logs, Tab completion and input history.
- Drag the edge of the channel list and the member list to set their widths; bigger and smaller
  letters (text) or panels (comic) from the channel menu or with Ctrl+plus, Ctrl+minus, Ctrl+0.
- Mute a channel (right-click it, or the channel menu): no count and no bold name for new
  messages; mentions still count. On The Lounge the mute is The Lounge's own, shared with its
  web page.
- **Join a channel…** shows the network's channel list, to search by name or topic and join
  with one click.
- Right-click someone in the member list: private message, whois, and as an operator op,
  voice, kick and ban. The ban list (channel menu, or `/banlist`) shows who is banned, by whom
  and since when; lift a ban with one click or add one. `/op *` (or `/voice guest*`, `/deop *`, ...) works on everyone matching.
- The topic wraps over as many lines as it needs; double-click it to change it, or
  `/topic` Tab to get it in the message line.
- Mentions of you, from all channels, in one list (the @ button, Ctrl+Shift+M); a click goes
  to the line or the comic panel.
- Joins, parts and nick changes folded into one line that opens with a click (or shown, or
  hidden); wrapped lines line up with the start of the message.
- Passwords and The Lounge's session token are kept in the GNOME keyring (libsecret).
- Send files and pictures: paste, drop on the window or use the paperclip. You are asked first,
  and where a photo was taken is removed if you want. On IRC the file is uploaded (to catbox.moe
  or the temporary Litterbox; on The Lounge to its own uploader) and the link goes into your
  message line; on Matrix it goes to the room through your own server.
- Picture and link previews, both off by default (fetching a link tells its site you saw it).

**The Lounge (v4)**
- Log in with your The Lounge user name and password once; after that only a session token is kept.
- All networks and channels of your account, with history, unread counts and member lists.
- Uploads go to The Lounge's own file uploader when the server has it turned on.

**Matrix**
- Log in with a password, or in the browser on servers that use Matrix Authentication Service (OIDC).
- End-to-end encryption: set up or enter a recovery key, verify the app from another session by
  comparing emoji; messages that cannot be decrypted (yet) say so.
- Spaces in the channel list, each with its rooms; direct messages under Conversations.
- Invitations show under Invitations, with a notification: join, or close one to decline.
- Find a room in your server's room directory (or another server's), join one by its address,
  or make a new one, public or by invitation, encrypted or not.
- Edits redraw the balloon with a small `*`, deleted messages are scribbled out, replies get a
  short quote above the balloon, reactions become stickers with their counts.
- Right-click (or long-press) a message or balloon to answer it, in a thread too, react to it,
  or change or delete your own.
- Pictures others send show under the message and in the comic; any file can be opened or
  saved from the message menu. Files you send go through your own server, encrypted in
  encrypted rooms.
- Older messages load when you scroll to the top.
- Threads open as a comic of their own; the root balloon shows how many replies there are.
- Who is typing shows under the comic (sending your own typing can be turned off).
- The character you appear as is kept in your Matrix profile, so others see you as you chose.

**Ignoring and reporting**
- Ignore someone from the menu of a person or a message, or with `/ignore` and `/unignore`.
  What they said before is hidden too, and **Ignored people…** in the window menu lists them.
- On IRC an ignore is a mask (`nick!user@host`, with `*` and `?`) kept with the network, and it
  drops their messages, notices and invitations. On Matrix it is your account's own ignore list,
  so it holds on all your devices.
- Report a Matrix message to the administrators of your server, with a reason; you can ignore
  the person at the same time.

**Comic view**
- All 31 Comic Chat characters; pick your own from the input bar, or with `/appear <name>`.
  Other people get a character based on their nickname, and the `# Appears as …` protocol
  of the original Comic Chat is understood and sent.
- Expressions and gestures come from the text with Comic Chat's own rules (plus Dutch rules and
  optional extra ones like `:D`, `\o/`, `idk`): `lol` laughs, `:)` smiles, CAPS shout,
  "hi" waves, "(…)" becomes a thought balloon, `/me` a caption.
- Links in balloons are short, clickable labels; shared pictures get a panel of their own.
- Balloons that mention you are tinted yellow, like a highlighter.
- Comic Chat's panel layout: a camera that zooms in on whoever is speaking, balloons in reading
  order, hyphenation (Dutch and English), a title panel with the cast, name tags.
- Backgrounds per channel, paper themes (classic, newsprint, sepia, blue), lettering size.
- Save the comic as a picture (window menu): the panels in view, at twice the size.

**Linux app**
- GTK 4 and libadwaita: follows the system's light or dark style, adaptive layout for narrow
  windows, keyboard shortcuts (press Ctrl+? to see them all).
- **Ctrl+F** searches the window shown, with the number of matches and arrows to step through them.
- Text themes: Adwaita, Solarized, Gruvbox, Nord, Dracula, mIRC, green terminal, comic paper;
  any font.
- English and Dutch (follows your system language, or choose it in Preferences). The
  translations are gettext catalogues in `core/i18n/`: a new language is a new `.po` file there,
  named in `core/src/i18n.rs`.

## Installing

On Linux, the easy way is the Flatpak from **<https://sebastius.github.io/SloppyBalloon/>**: click *Install*
(GNOME Software opens it), or in a terminal:

```sh
flatpak install --user https://sebastius.github.io/SloppyBalloon/io.github.sebastius.SloppyBalloon.flatpakref
```

That adds the site as a signed Flatpak repository, so updates come with `flatpak update` or
GNOME Software; the GNOME runtime comes from Flathub. There are builds for x86_64 and aarch64
(ARM). Each
[release](https://github.com/sebastius/SloppyBalloon/releases) also has a single `.flatpak` file.

### From source (Linux)

Sloppy Balloon is written in Rust: a shared core (`core/`) and the GTK app on it (`app/`), see
[ARCHITECTURE.md](ARCHITECTURE.md). It needs **GNOME 46 or newer** (GTK 4.14, libadwaita 1.5)
and **Rust 1.88 or newer**, most easily from [rustup.rs](https://rustup.rs).

#### 1. Install the development files

Ubuntu 24.04+ / Debian 13+:

```sh
sudo apt install build-essential pkg-config libgtk-4-dev libadwaita-1-dev libsecret-1-dev
```

Fedora 40+:

```sh
sudo dnf install gcc pkgconf-pkg-config gtk4-devel libadwaita-devel libsecret-devel
```

Arch:

```sh
sudo pacman -S base-devel gtk4 libadwaita libsecret
```

#### 2. Build and run it

Install it for your user (into `~/.local`, no root needed), so it shows up in Activities:

```sh
./install.sh            # and ./install.sh --uninstall to remove it again
```

Or, when working on it, straight from this folder:

```sh
cd app && cargo run
```

#### Building the Flatpak yourself

A Flatpak manifest is included. It uses the GNOME 51 runtime and Rust from the freedesktop SDK
extension; the crates are listed in `flatpak/cargo-sources.json` (made from `core/Cargo.lock`
and `app/Cargo.lock` by `tools/flatpak-cargo-sources.py`, so the build works offline):

```sh
flatpak install flathub org.gnome.Platform//51 org.gnome.Sdk//51 \
    org.freedesktop.Sdk.Extension.rust-stable//26.08
flatpak-builder --user --install --force-clean build io.github.sebastius.SloppyBalloon.yml
flatpak run io.github.sebastius.SloppyBalloon
```

A version tag (`v1.2.3`, matching the version in `app/Cargo.toml` and a release in the metainfo)
makes GitHub Actions build the Flatpak with `flatpak/build-release.sh`, publish the signed
repository and install page on GitHub Pages and attach the bundle to a release.

## Using it

- **Add a network** with the **+** button: an IRC server, your The Lounge account
  (e.g. `https://lounge.example.org`) or a Matrix account (its homeserver, e.g. `matrix.org`).
- For Matrix, **Encryption…** in the window menu sets up or enters your recovery key and
  verifies this session.
- **Ctrl+E** switches the current channel between the comic and text views. The choice is
  remembered per channel; the default for new channels is in Preferences → Comic.
- Click your character in the input bar to choose who you are in the comic.
- The channel menu (⋮) has the background, clear, leave and network options.
- Settings are in `~/.config/sloppy-balloon/settings.json`; logs (if turned on) in
  `~/.local/share/sloppy-balloon/logs`.
  Saved passwords of the app's earlier name (Balloon) are moved over on the first start.

## Project layout

```
core/               the shared core in Rust: IRC protocol and connections, The Lounge, Matrix,
                    the model of networks and channels, ignoring, the comic engine and its
                    drawing, previews, uploads, settings and translations (see ARCHITECTURE.md);
                    UniFFI makes it usable from Swift and other languages
app/                the Linux app (GTK 4, libadwaita), on the core:
  src/app.rs        networks, buffers, notifications, mentions, ignoring, logs
  src/window.rs     the main window: channel list, members, input line, search, menus, shortcuts
  src/textview.rs   the text view;  src/comic.rs  the comic view and the character picker
  src/dialogs.rs    preferences, network editor, whois, bans, kick/ban, uploads
  src/message.rs    the message menu: answer, react, change, delete, ignore, report, open, save
  src/preview.rs    picture and link previews, Matrix pictures and files
  src/keys.rs       Matrix encryption: recovery key and verification
  src/rooms.rs      Matrix: find a room in a directory, make a new one
  src/channels.rs   IRC: the channel list to search and join
  src/ignored.rs    the list of people you ignore
apple/              the core as a Swift package (BalloonCore), and the iPhone and Mac app
windows/            the Windows app (WinUI 3, C#), on the core through its C# bindings, and its
                    installer
data/               art, fonts, hyphenation patterns, icons, desktop and metainfo files
flatpak/            building and signing the Flatpak release, the install page
testenv/            a test setup: two IRC networks with services, The Lounge, two Matrix
                    servers and bots
tools/              the Apple and Windows builds, the Flatpak's crate list, the art's vectorising
```

## Testing

`cargo test` in `core/` runs the core's tests; `cargo clippy -- -D warnings` must be clean in
`core/` and `app/`. GitHub Actions does both for every change, and builds the Apple core on a Mac.

To try the apps against real servers without bothering anyone, `testenv/up.sh` starts two IRC
networks (Ergo, and InspIRCd with Anope), a The Lounge, two Matrix servers (Synapse with Matrix
Authentication Service, and Continuwuity) and a crowd of bots in containers. One machine runs
it; another can use it through an SSH tunnel. See [testenv/README.md](testenv/README.md). The
Matrix integration tests run against it with `cargo test --test matrix -- --ignored`.

The art in `data/art` was made with `tools/vectorize_art.py` from the PNG files of
cyd-comicchat (which come from Microsoft's original `.avb`/`.bgb` files); it needs `potrace`
and Pillow.

## Security

Found a security problem? Please report it privately through the repository's Security tab,
not in an issue: see [SECURITY.md](SECURITY.md).

Passwords, tokens and Matrix keys are kept in the system's keyring, never in files or logs. Every
change to the crates, and a weekly run, checks them with `cargo audit` and `cargo deny` for
known vulnerabilities, licences that do not fit and crates from unknown places (see
`deny.toml`), and Dependabot keeps the GitHub Actions up to date. Every week the code that reads
what servers and files send is fuzzed with millions of odd inputs (`core/fuzz`).

## Privacy

No account with us, no server of ours, no tracking: see [the privacy statement](privacy.md).

## Licence

Sloppy Balloon is MIT licensed (see `LICENSE`). The Comic Chat art and behaviour come from
[Microsoft Comic Chat](https://github.com/microsoft/comic-chat) (MIT), the lettering font is
Comic Relief (SIL OFL 1.1), and the hyphenation patterns come from hyph-utf8.
See `THIRD_PARTY_NOTICES.md` for details. "Microsoft" and "Comic Chat" are trademarks of
Microsoft Corporation; this is an independent fan project, not affiliated with or endorsed by Microsoft.
