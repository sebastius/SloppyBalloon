# Sloppy Balloon

> **Written by AI.** This project, including its code, tools and documentation, was written
> by an AI coding assistant, directed and tested by a human.
>
> **Pull requests are welcome**, also AI-assisted ones. If an AI helps you, keep it on a
> short leash: small, focused changes, short commit messages and PR descriptions, no
> walls of generated text, comments or summaries. Say what changed and why, and that's it.

A modern IRC client for the GNOME desktop that can show every channel as a **comic strip**,
the way **Microsoft Comic Chat** (1996) did, or as an ordinary IRC text window. You can switch
between the two at any moment with one button (Ctrl+E). Sloppy Balloon also connects to a
**The Lounge** server, so you keep your networks, channels and history when your computer is off.

It's the desktop sibling of the Comic Chat app for the WHY2025 badge and the
cyd-comicchat project, and it uses the same comic engine and Microsoft's own
Comic Chat art (released under the MIT licence). The art here is traced to vector
outlines, so it stays sharp at any size and on HiDPI screens.

| Comic view | Text view |
|---|---|
| ![Comic view](docs/screenshot-comic-light.png) | ![Text view](docs/screenshot-text-light.png) |
| ![Comic view, dark](docs/screenshot-comic-dark.png) | ![Text view, dark](docs/screenshot-text-dark.png) |

The screenshots are made by `tools/screenshots.py` from a made-up channel.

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
- Send files and pictures: paste, drop on the window or use the paperclip. The file is uploaded
  (to catbox.moe or the temporary Litterbox; on The Lounge to its own uploader) and the link
  goes into your message line. You are asked first.
- Picture and link previews, both off by default (fetching a link tells its site you saw it).

**The Lounge (v4)**
- Log in with your The Lounge user name and password once; after that only a session token is kept.
- All networks and channels of your account, with history, unread counts and member lists.
- Uploads go to The Lounge's own file uploader when the server has it turned on.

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

**Desktop**
- GTK 4 and libadwaita: follows the system's light or dark style, adaptive layout for narrow
  windows, keyboard shortcuts (press Ctrl+? to see them all).
- Text themes: Adwaita, Solarized, Gruvbox, Nord, Dracula, mIRC, green terminal, comic paper;
  any font.
- English and Dutch (follows your system language, or choose it in Preferences). The
  translations are gettext catalogues in `core/i18n/`: a new language is a new `.po` file there,
  named in `core/src/i18n.rs`.

## Installing

The easy way is the Flatpak from **<https://sebastius.github.io/SloppyBalloon/>**: click *Install*
(GNOME Software opens it), or in a terminal:

```sh
flatpak install --user https://sebastius.github.io/SloppyBalloon/io.github.sebastius.SloppyBalloon.flatpakref
```

That adds the site as a signed Flatpak repository, so updates come with `flatpak update` or
GNOME Software; the GNOME runtime comes from Flathub. There are builds for x86_64 and aarch64
(ARM). Each
[release](https://github.com/sebastius/SloppyBalloon/releases) also has a single `.flatpak` file.

### From source

The GNOME app is written in Python with PyGObject, on a shared core in Rust (see
[ARCHITECTURE.md](ARCHITECTURE.md)). It needs **GNOME 46 or newer** (libadwaita 1.5) and
**Rust** ([rustup.rs](https://rustup.rs)) to build the core.

#### 1. Install the dependencies

Ubuntu 24.04+ / Debian 13+:

```sh
sudo apt install python3-gi python3-gi-cairo gir1.2-gtk-4.0 gir1.2-adw-1 \
    gir1.2-secret-1
```

Fedora 40+:

```sh
sudo dnf install python3-gobject python3-cairo gtk4 libadwaita libsecret
```

Arch:

```sh
sudo pacman -S python-gobject python-cairo gtk4 libadwaita libsecret
```

#### 2. Build the core

```sh
tools/build-core.sh      # or --debug, quicker, when working on the core
```

#### 3. Run it

Straight from this folder:

```sh
./bin/sloppy-balloon
```

Or install it for your user (into `~/.local`, no root needed; this builds the core too), so it
shows up in Activities:

```sh
./install.sh            # and ./install.sh --uninstall to remove it again
```

#### Building the Flatpak yourself

A Flatpak manifest is included. It uses the GNOME 51 runtime and Rust from the freedesktop SDK
extension; the core's crates are listed in `flatpak/cargo-sources.json` (made from
`core/Cargo.lock` by `tools/flatpak-cargo-sources.py`, so the build works offline):

```sh
flatpak install flathub org.gnome.Platform//51 org.gnome.Sdk//51 \
    org.freedesktop.Sdk.Extension.rust-stable//26.08
flatpak-builder --user --install --force-clean build io.github.sebastius.SloppyBalloon.yml
flatpak run io.github.sebastius.SloppyBalloon
```

A version tag (`v1.2.3`, matching `VERSION` in `balloon/app.py` and a release in the metainfo)
makes GitHub Actions build the Flatpak with `flatpak/build-release.sh`, publish the signed
repository and install page on GitHub Pages and attach the bundle to a release.

## Using it

- **Add a network** with the **+** button: an IRC server, or your The Lounge account
  (e.g. `https://lounge.example.org`).
- **Ctrl+E** switches the current channel between the comic and text views. The choice is
  remembered per channel; the default for new channels is in Preferences → Comic.
- Click your character in the input bar to choose who you are in the comic.
- The channel menu (⋮) has the background, clear, leave and network options.
- Settings are in `~/.config/sloppy-balloon/settings.json`; logs (if turned on) in
  `~/.local/share/sloppy-balloon/logs`.
  Settings, logs and saved passwords of the app's earlier name (Balloon) are moved over on
  the first start.

## Project layout

```
core/               the shared core in Rust: IRC protocol and connections, The Lounge,
                    the model of networks and channels, the comic engine, previews,
                    uploads, settings and translations (see ARCHITECTURE.md)
testenv/            a test setup: two IRC networks with services, The Lounge and bots
balloon/
  app.py            application: settings, networks, notifications, logs
  model.py          networks, buffers, lines, members (a mirror of the core's model)
  core_session.py   keeps that mirror, and words the core's lines
  irc/              IRC connection; protocol.py wraps the core
  lounge.py         The Lounge account: status, token, uploads, commands
  comic/            the comic: thin layers over the core's engine and drawing; the art
  ui/               GTK windows: main window, text and comic views, preferences
  data/             art, fonts, hyphenation patterns, icons, desktop files
tools/
  vectorize_art.py  converts the Comic Chat bitmaps to vector art (potrace)
  screenshots.py    makes the screenshots in docs/ from a made-up channel
```

To try the app against real servers without bothering anyone, `testenv/up.sh` starts two IRC
networks (Ergo, and InspIRCd with Anope), a The Lounge and a crowd of bots in containers; see
[testenv/README.md](testenv/README.md).

The art in `balloon/data/art` was made with `tools/vectorize_art.py` from the PNG files of
cyd-comicchat (which come from Microsoft's original `.avb`/`.bgb` files); it needs `potrace`
and Pillow.

## Licence

Sloppy Balloon is MIT licensed (see `LICENSE`). The Comic Chat art and behaviour come from
[Microsoft Comic Chat](https://github.com/microsoft/comic-chat) (MIT), the lettering font is
Comic Relief (SIL OFL 1.1), and the hyphenation patterns come from hyph-utf8.
See `THIRD_PARTY_NOTICES.md` for details. "Microsoft" and "Comic Chat" are trademarks of
Microsoft Corporation; this is an independent fan project, not affiliated with or endorsed by Microsoft.
