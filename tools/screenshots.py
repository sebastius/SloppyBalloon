#!/usr/bin/env python3
"""Make the screenshots in docs/ from a made-up channel (no network, no real chats).

    python3 tools/screenshots.py            # writes docs/screenshot-*.png

It runs the app with its own, temporary settings folder, so your own settings,
networks and keyring are not touched."""
import json
import os
import sys
import tempfile

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
OUT = os.path.join(ROOT, "docs")
tmp = tempfile.mkdtemp(prefix="sloppy-balloon-shots-")
os.environ["XDG_CONFIG_HOME"] = os.path.join(tmp, "config")
os.environ["XDG_DATA_HOME"] = os.path.join(tmp, "data")
sys.path.insert(0, ROOT)

import gi  # noqa: E402
gi.require_version("Gtk", "4.0")
gi.require_version("Adw", "1")
from gi.repository import Adw, Gio, GLib, Graphene, Gtk  # noqa: E402

CHAT = [
    ("alice", "hi everyone!"),
    ("bob", "hey alice, did you try the new comic view?"),
    ("alice", "lol, yes. it turns the whole channel into a comic strip :)"),
    ("carol", "(I wonder how it picks the faces)"),
    ("dave", "it reads what you write: CAPS SHOUT, lol laughs, a smile smiles"),
    ("bob", "THAT IS BRILLIANT"),
    ("carol", "/me reads the whole backlog as a comic"),
    ("alice", "and Ctrl+E switches back to plain text"),
    ("dave", "wow"),
    ("bob", "ok, I'm sold. bye for now!"),
]
MEMBERS = [("alice", "@"), ("bob", "+"), ("carol", ""), ("dave", ""), ("you", "")]
SIZE = (1200, 760)


def settings(scheme):
    d = os.path.join(os.environ["XDG_CONFIG_HOME"], "sloppy-balloon")
    os.makedirs(d, exist_ok=True)
    with open(os.path.join(d, "settings.json"), "w") as f:
        json.dump({"language": "en", "color_scheme": scheme, "comic_panels_per_row": 3,
                   "window": {"width": SIZE[0], "height": SIZE[1], "maximized": False},
                   "my_character": "tux", "networks": []}, f)


def fill(app):
    from balloon import model
    from balloon.irc.protocol import ISupport
    net = model.Network("Example.net")
    net.isupport = ISupport()
    net.nick = "you"
    app.session.add(net)
    net.set_status(True, "Connected")
    ch = net.add_buffer("#sloppy-balloon", model.Buffer.CHANNEL)
    net.add_buffer("#comics", model.Buffer.CHANNEL).unread = 4
    net.add_buffer("alice", model.Buffer.QUERY)
    ch.joined = True
    ch.topic = "Sloppy Balloon: IRC as a comic strip, the way Microsoft Comic Chat did it"
    for nick, pre in MEMBERS:
        ch.add_member(nick, pre)
    ch.emit("members")
    app.history_begin(ch)
    t = 1797000000
    for i, (nick, text) in enumerate(CHAT):
        if text.startswith("/me "):
            ch.add(model.Line(model.ACTION, nick, text[4:], when=t + i * 40))
        else:
            ch.add(model.Line(model.PRIVMSG, nick, text, when=t + i * 40))
    ch.emit("state")
    return ch


def snapshot(win, name):
    w, h = win.get_width(), win.get_height()
    snap = Gtk.Snapshot()
    Gtk.WidgetPaintable.new(win).snapshot(snap, w, h)
    tex = win.get_native().get_renderer().render_texture(snap.to_node(), Graphene.Rect().init(0, 0, w, h))
    path = os.path.join(OUT, f"screenshot-{name}.png")
    tex.save_to_png(path)
    print(path, flush=True)


def run(scheme):
    settings(scheme)
    from balloon import app as A
    a = A.App()
    a.set_flags(a.get_flags() | Gio.ApplicationFlags.NON_UNIQUE)
    a.add_network_dialog = lambda *args, **kw: None   # no first-run dialog

    def go():
        # still pictures; and libadwaita warns once while the member list slides in
        Gtk.Settings.get_default().set_property("gtk-enable-animations", False)
        ch = fill(a)
        a.set_view(ch, "comic")
        a.win.show_buffer(ch)
        GLib.timeout_add(1500, shoot, ch)
        return False

    def shoot(ch):
        snapshot(a.win, f"comic-{scheme}")
        a.set_view(ch, "text")
        a.win.set_buffer(ch)
        GLib.timeout_add(800, lambda: (snapshot(a.win, f"text-{scheme}"), a.quit(), False)[2])
        return False

    GLib.timeout_add(800, go)
    a.run([])


if __name__ == "__main__":
    run(sys.argv[1] if len(sys.argv) > 1 else "light")
    if len(sys.argv) == 1:   # the dark ones in a fresh process (the style is set at start)
        os.execv(sys.executable, [sys.executable, __file__, "dark"])
