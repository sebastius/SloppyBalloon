"""The application: settings, networks, comics, notifications."""
import os
import sys
import time

import gi

gi.require_version("Gtk", "4.0")
gi.require_version("Adw", "1")
gi.require_version("Gdk", "4.0")
from gi.repository import Adw, Gdk, Gio, GLib, Gtk, Pango  # noqa: E402

from . import config, core_session, i18n, model  # noqa: E402
from .comic import art, engine, lettering  # noqa: E402
from .comic.render import Renderer, Theme  # noqa: E402
from .i18n import _  # noqa: E402
from .irc.protocol import _core  # noqa: E402
from .model import Buffer  # noqa: E402

APP_ID = "io.github.sebastius.SloppyBalloon"
VERSION = "1.3.0"
DATA = os.path.join(os.path.dirname(__file__), "data")
MAX_MENTIONS = 200


def notification_id(b):
    from urllib.parse import quote
    return f"msg-{quote(b.network.name, safe='')}-{quote(b.network.lower(b.name), safe='')}"
COMIC_EVENTS = {model.JOIN, model.PART, model.QUIT, model.NICK}


class App(Adw.Application):
    def __init__(self):
        super().__init__(application_id=APP_ID, flags=Gio.ApplicationFlags.DEFAULT_FLAGS)
        self.settings = None
        self.win = None
        self.backends = {}
        self.pending_open = []
        GLib.set_application_name("Sloppy Balloon")

    # ------------------------------------------------------------ startup
    def do_startup(self):
        Adw.Application.do_startup(self)
        self.settings = config.Settings()
        self.mentions, self.mentions_unseen = [], 0
        self.whois_pending = {}   # (network name, lowercase nick) -> when you asked
        i18n.set_language(self.settings.get("language"))
        lettering.register_fonts()
        Gtk.IconTheme.get_for_display(Gdk.Display.get_default()).add_search_path(os.path.join(DATA, "icons"))
        Gtk.Window.set_default_icon_name(APP_ID)
        self.css = Gtk.CssProvider()
        Gtk.StyleContext.add_provider_for_display(Gdk.Display.get_default(), self.css,
                                                  Gtk.STYLE_PROVIDER_PRIORITY_APPLICATION)
        self.library = art.library()
        me = self.settings.get("my_character")
        self.cast = engine.Cast(self.library.names, me if me in self.library.names else None)
        self.cast.listeners.append(self._on_look_changed)
        self.renderer = Renderer(library=self.library)
        from .preview import Previews
        self.previews = Previews()
        self.apply_color_scheme()   # first: a dark comic follows the app's style
        self._apply_comic_settings()
        self.session = model.Session()
        self.session.connect("network-added", lambda s, n: self._watch_network(n))
        Adw.StyleManager.get_default().connect("notify::dark", lambda *a: self.restyle())
        for name, fn, accel in (("preferences", self.show_preferences, None),
                                ("add-network", lambda *a: self.add_network_dialog(), None),
                                ("about", self.show_about, None), ("quit", lambda *a: self.quit(), None)):
            a = Gio.SimpleAction.new(name, None)
            a.connect("activate", fn)
            self.add_action(a)
        a = Gio.SimpleAction.new("show-buffer", GLib.VariantType.new("s"))
        a.connect("activate", self._on_show_buffer_action)
        self.add_action(a)

    def do_activate(self):
        if self.win:
            self.win.present()
            return
        from .ui.window import Window
        self.win = Window(self)
        self.update_css()
        self.win.present()
        for cfg in self.settings.networks:
            self.start_backend(cfg)
        lb = self.settings.get("last_buffer")
        if lb:
            self.pending_open.append(tuple(lb))
        if not self.settings.networks:
            GLib.idle_add(lambda: (self.add_network_dialog(first=True), False)[1])

    def do_shutdown(self):
        for be in self.backends.values():
            try:
                be.disconnect("Sloppy Balloon")
            except Exception:
                pass
        if self.settings:
            self.settings.save()
        Adw.Application.do_shutdown(self)

    # ------------------------------------------------------------ style
    def apply_color_scheme(self):
        cs = {"light": Adw.ColorScheme.FORCE_LIGHT, "dark": Adw.ColorScheme.FORCE_DARK}.get(
            self.settings.get("color_scheme"), Adw.ColorScheme.DEFAULT)
        Adw.StyleManager.get_default().set_color_scheme(cs)

    def comic_theme(self):
        from .ui.themes import COMIC_THEMES
        return COMIC_THEMES.get(self.settings.get("comic_theme"), COMIC_THEMES["classic"])

    def comic_dark(self):
        """Draw the strip dark: 'system' follows the desktop's dark style."""
        mode = self.settings.get("comic_dark")
        if mode in ("dark", "light"):
            return mode == "dark"
        return Adw.StyleManager.get_default().get_dark()

    def _apply_comic_settings(self):
        th = self.comic_theme()
        if self.comic_dark():
            d = th["dark"]
            self.renderer.theme = Theme(ink=d["ink"], paper=d["paper"], tag=d["tag"], invert=True)
        else:
            self.renderer.theme = Theme(ink=th["ink"], paper=th["paper"], tag=th["tag"])
        self.renderer.name_tags = self.settings.get("name_tags")
        f = self.renderer.fonts
        fam, size = self.settings.get("comic_font") or "Comic Relief", float(self.settings.get("comic_font_size"))
        if f.family != fam or f.base != size:
            self.renderer.fonts = lettering.Fonts(fam, size)

    def renderer_for(self, b):
        r = Renderer(fonts=self.renderer.fonts, library=self.library, background=self.background_of(b),
                     theme=self.renderer.theme, name_tags=self.renderer.name_tags)
        r.picture = lambda url, panel: self._picture(b, url, panel)
        return r

    def update_css(self):
        from .ui.themes import TEXT_THEMES
        s = self.settings
        th = TEXT_THEMES.get(s.get("text_theme"), TEXT_THEMES["adwaita"])
        fd = Pango.FontDescription.from_string(s.get("text_font") or "Monospace 11")
        size = fd.get_size() / Pango.SCALE if fd.get_size() else 11
        css = [f""".balloon-chat {{ font-family: "{fd.get_family() or 'Monospace'}"; font-size: {size}pt; }}"""]
        if th["bg"]:
            css.append(f".balloon-chat, .balloon-chat text {{ background-color: {th['bg']}; color: {th['fg']}; }}")
        css.append("""
.balloon-badge { background-color: alpha(currentColor, 0.15); border-radius: 99px; padding: 0 7px;
                 font-size: smaller; font-weight: bold; min-width: 12px; }
.balloon-badge.highlight { background-color: @accent_bg_color; color: @accent_fg_color; }
.balloon-badge.balloon-corner { font-size: 8pt; padding: 0 4px; min-width: 8px; margin: -4px -8px 0 0; }
.balloon-prefix { font-weight: bold; }
.balloon-preview.flat { padding: 0; }
.balloon-preview-picture { border-radius: 8px; }
.balloon-preview.card { padding: 0; }
.balloon-chat .balloon-preview { font-family: initial; font-size: initial; }
.balloon-row-button { min-width: 24px; min-height: 24px; padding: 0; margin: -4px 0; }
.balloon-close { opacity: 0; }
row:hover .balloon-close, row:selected .balloon-close, .balloon-close:focus-visible { opacity: 0.7; }
row .balloon-close:hover { opacity: 1; }
.balloon-unread { font-weight: bold; }
.balloon-topic { font-size: smaller; opacity: 0.8; }
.balloon-topic-edit { font-size: smaller; border-radius: 6px; }
.balloon-network-row { margin-top: 6px; }
""")
        self.css.load_from_string("\n".join(css)) if hasattr(self.css, "load_from_string") else \
            self.css.load_from_data("\n".join(css).encode(), -1)

    def restyle(self):
        self._apply_comic_settings()
        self.update_css()
        if self.win:
            self.win.restyle()

    def rebuild_comics(self):
        """Lettering or rules changed: lay all comics out again from their lines."""
        self._apply_comic_settings()
        for net in self.session.networks:
            for b in net.buffers.values():
                if b.comic:
                    b.comic.extra = self.settings.get("extra_rules")
                    self.replay(b)
        self.restyle()

    # ------------------------------------------------------------ backends
    def start_backend(self, cfg):
        if cfg.get("type") == "lounge":
            from .lounge import LoungeAccount
            be = LoungeAccount(self.session, cfg, self)
        else:
            from .irc.client import IrcConnection
            be = IrcConnection(self.session, cfg, self)
        self.backends[cfg["id"]] = be
        if cfg.get("autoconnect", True):
            be.connect()
        return be

    def stop_backend(self, cid):
        be = self.backends.pop(cid, None)
        if not be:
            return
        try:
            be.disconnect("Sloppy Balloon")
            if hasattr(be, "remove"):
                be.remove()
        except Exception:
            pass
        for net in list(self.session.networks):
            if net.config_id == cid:
                for b in list(net.buffers.values()):
                    if self.win:
                        self.win.drop_page(b)
                self.session.remove(net)
        if self.win and self.win.buffer and self.win.buffer.network not in self.session.networks:
            self.win.set_buffer(None)

    def backend_of(self, net):
        return self.backends.get(net.config_id)

    def connect_network(self, net):
        be = self.backend_of(net)
        if be is None:
            return
        if getattr(be, "is_lounge", False) and be.state != "on":
            be.connect()
        else:
            net.backend.connect()

    def disconnect_network(self, net):
        net.backend.disconnect("Sloppy Balloon")

    def send_input(self, buf, text):
        """A line the user typed: the core carries it out; what is left is the app's."""
        self.on_input(buf, buf.network.backend.input(buf, text))

    def on_input(self, buf, r):
        """What the app is to do after a typed line (the core's commands.Input)."""
        I = _core.Input
        net = buf.network
        if isinstance(r, I.OPEN):
            b = core_session.mirror().buffer(r.buffer)
            if b is not None:
                self.want_open(net, b.name)
        elif isinstance(r, I.CLOSE):
            self.close_buffer(buf)
        elif isinstance(r, I.CLEAR):
            self.clear_buffer(buf)
        elif isinstance(r, I.APPEAR):
            self.appear(buf, r.character)
        elif isinstance(r, I.BANS):
            if self.win:
                self.win.show_bans(buf)
            else:
                net.backend.request_bans(buf)
        elif isinstance(r, I.WHOIS):
            self.whois_pending[(net.name, net.lower(r.nick))] = time.monotonic()
        elif isinstance(r, I.NICK):
            cfg = self.settings.network(net.config_id)
            if cfg is not None:
                cfg["nick"] = r.nick

    # ------------------------------------------------------------ networks (settings)
    def add_network_dialog(self, parent=None, done=None, first=False):
        self.network_dialog(None, parent, done)

    def network_dialog(self, cfg, parent=None, done=None):
        from .ui.prefs import NetworkDialog
        NetworkDialog(self, cfg, done).present(parent or self.win)

    def save_network(self, cfg, new):
        if new:
            self.settings.add_network(cfg)
        else:
            old = self.settings.network(cfg["id"])
            if old is not None:
                old.clear()
                old.update(cfg)
                cfg = old
            self.settings.save_soon()
            self.stop_backend(cfg["id"])
        be = self.start_backend(cfg)
        if new and not cfg.get("autoconnect", True):
            be.connect()
        GLib.idle_add(lambda: (self._show_first_of(cfg["id"]), False)[1])

    def _show_first_of(self, cid):
        if self.win and self.win.buffer is None:
            for net in self.session.networks:
                if net.config_id == cid:
                    self.win.show_buffer(net.server)
                    return

    def edit_network(self, net):
        cfg = self.settings.network(net.config_id)
        if cfg:
            self.network_dialog(cfg)

    def remove_network(self, net):
        cfg = self.settings.network(net.config_id)
        if not cfg:
            return
        d = Adw.AlertDialog(heading=_("Remove {name}?").format(name=cfg.get("name") or cfg.get("host")),
                            body=_("The connection is closed and the network is removed from Sloppy Balloon."))
        d.add_response("cancel", _("Cancel"))
        d.add_response("remove", _("Remove"))
        d.set_response_appearance("remove", Adw.ResponseAppearance.DESTRUCTIVE)

        def done(dlg, resp):
            if resp == "remove":
                self.stop_backend(cfg["id"])
                self.settings.remove_network(cfg["id"])
        d.connect("response", done)
        d.present(self.win)

    def save_lounge_token(self, cfg, token):
        c = self.settings.network(cfg.get("id"))
        if c is not None:
            c["token"] = token
            if token:
                c["password"] = ""
            self.settings.save_soon()

    # ------------------------------------------------------------ model hooks
    def _watch_network(self, net):
        net.connect("buffer-added", lambda n, b: self._watch_buffer(b))
        net.connect("buffer-removed", lambda n, b: self.win and self.win.drop_page(b))
        net.connect("nick", lambda n: self._on_nick(n))
        for b in list(net.buffers.values()):
            self._watch_buffer(b)
        self._on_nick(net)

    def _on_nick(self, net):
        if net.nick:
            self.cast.self_nicks.add(net.nick.lower())

    def _watch_buffer(self, b):
        if b.kind != Buffer.SERVER and b.comic is None:
            b.comic = engine.Comic(self.cast, self.renderer, is_member=b.is_member,
                                   extra_rules=self.settings.get("extra_rules"))
        b.connect("line", self._on_line)
        b.connect("members", self._on_members)
        for net_name, name in list(self.pending_open):
            if net_name == b.network.name and b.network.lower(name) == b.network.lower(b.name):
                self.pending_open.remove((net_name, name))
                if self.win:
                    GLib.idle_add(lambda bb=b: (self.win.show_buffer(bb), False)[1])
        if self.win and self.win.buffer is None and b.kind == Buffer.SERVER:
            GLib.idle_add(lambda bb=b: (self.win.buffer is None and self.win.show_buffer(bb), False)[1])

    def _on_line(self, b, line):
        if b.comic is not None and not getattr(b, "_replaying", False):
            self.comic_line(b, line)
        if self.settings.get("logging") and not line.history:
            self._log(b, line)
        if line.highlight and not line.self and line.kind in (model.PRIVMSG, model.ACTION, model.NOTICE):
            self._mention(b, line, bool(self.win and self.win.buffer is b and self.win.is_active()))
        if line.history:
            return
        if line.kind not in (model.PRIVMSG, model.ACTION, model.NOTICE) or line.self:
            return
        visible = self.win and self.win.buffer is b and self.win.is_active()
        muted = self.is_muted(b)
        hl = line.highlight or (b.kind == Buffer.QUERY and line.kind != model.NOTICE and not muted)
        if not (self.win and self.win.buffer is b) and (hl or not muted):
            b.unread += 1
            if hl:
                b.highlights += 1
            b.emit("state")
        if not visible and hl:
            if (line.highlight and self.settings.get("notifications")) or \
                    (b.kind == Buffer.QUERY and self.settings.get("notify_queries")):
                self.notify(b, line)

    def _on_members(self, b):
        if getattr(b, "_want_title", False) and b.comic is not None:
            b._want_title = False
            self.title_panel(b)

    def on_joined(self, b):
        b._want_title = True

    def title_panel(self, b):
        net = b.network
        nicks = [net.nick] + [m.nick for m in b.sorted_members() if not net.is_self(m.nick)]
        b.comic.title(b.name, nicks)

    def history_begin(self, b):
        b._replaying = False
        if b.comic is not None and b.kind == Buffer.CHANNEL:
            self.title_panel(b)

    def history_end(self, b):
        pass

    def comic_line(self, b, line):
        c = b.comic
        k = line.kind
        if k == model.PRIVMSG:
            name = engine.appears_as(line.text)
            if name:
                got = self.cast.set_look(line.nick, name)
                if got and not line.self:
                    c.event(_("{nick} appears as {name}").format(nick=line.nick, name=got.capitalize()), line.time)
                return
            c.say(line.nick, line.text, when=line.time, hl=line.highlight)
            self._panel_of(c, line)
            self._comic_pictures(c, line)
        elif k == model.ACTION:
            c.say(line.nick, line.text, action=True, when=line.time, hl=line.highlight)
            self._panel_of(c, line)
            self._comic_pictures(c, line)
        elif k == model.NOTICE and line.nick and b.kind != Buffer.SERVER:
            c.say(line.nick, f"({line.text})" if not line.text.startswith("(") else line.text, when=line.time)
        elif k in COMIC_EVENTS:
            if self.settings.get("joins") != "hide" and not (line.self and k == model.JOIN):
                c.event(line.text, line.time)
        elif k in (model.KICK, model.TOPIC):
            c.event(line.text, line.time)

    @staticmethod
    def _panel_of(c, line):
        """Remember the panel of a mention, to go to it from the mentions list."""
        if line.highlight and c.panels:
            if line.extra is None:
                line.extra = {}
            line.extra["panel"] = c.panels[-1].seq

    # ------------------------------------------------------------ mentions
    def _mention(self, b, line, visible):
        key = (b.network.name, b.name, line.time, line.nick, line.text)
        if any(k == key for k, _b, _l in self.mentions):
            return
        self.mentions.append((key, b, line))
        del self.mentions[:-MAX_MENTIONS]
        if not visible and not line.history:
            self.mentions_unseen += 1
        if self.win:
            self.win.mentions_changed()

    def live_mentions(self):
        """Newest first; those of closed buffers left out."""
        return [(b, line) for _k, b, line in reversed(self.mentions)
                if b in b.network.buffers.values()]

    def clear_mentions(self):
        self.mentions.clear()
        self.mentions_unseen = 0
        if self.win:
            self.win.mentions_changed()

    def _comic_pictures(self, c, line):
        """Linked pictures get a panel of their own (when pictures are shown)."""
        if not self.settings.get("image_previews"):
            return
        from .irc import protocol
        for _a, _b, url in engine.find_urls(protocol.strip(line.text))[:3]:
            if engine.is_image_url(url):
                c.image(line.nick, url, line.time)

    def _picture(self, b, url, panel):
        """For the comic renderer: the picture, None while it loads, False if there is none."""
        hit, res = self.previews.cached(url, "image")
        if hit:
            return res["pixbuf"] if res and res.get("pixbuf") else False

        def ready(res):
            if b.comic is not None and panel in b.comic.panels:
                b.comic._changed(panel, False)
        self.previews.get(url, "image", ready)
        return None

    def previews_changed(self):
        """Picture or link previews turned on or off: comics and text views again."""
        self.rebuild_comics()
        if self.win:
            for p in self.win.pages.values():
                p.text.reload()

    def replay(self, b):
        c = b.comic
        c.clear()
        b._replaying = True
        try:
            if b.kind == Buffer.CHANNEL:
                self.title_panel(b)
            for line in b.lines[-3000:]:
                self.comic_line(b, line)
        finally:
            b._replaying = False

    def _on_look_changed(self, nick, look):
        for net in self.session.networks:
            for b in net.buffers.values():
                if b.comic:
                    b.comic.relook(nick, look)
        if self.win:
            self.win.members.refresh_soon()

    # ------------------------------------------------------------ called by backends / UI
    def current_buffer_of(self, net):
        if self.win and self.win.buffer and self.win.buffer.network is net:
            return self.win.buffer
        return None

    def want_open(self, net, name):
        b = net.buffer(name)
        if b and self.win:
            self.win.show_buffer(b)
        else:
            self.pending_open.append((net.name, name))

    def open_query(self, net, nick):
        if net.is_self(nick):
            return
        if net.buffer(nick):
            self.win.show_buffer(net.buffer(nick))
        else:
            self.send_input(net.server, f"/query {nick}")

    def close_buffer(self, b):
        net = b.network
        if b.kind == Buffer.SERVER:
            self.remove_network(net)
            return
        if b.lounge_id is not None:
            self.send_input(b, "/close")
            return
        own = hasattr(net.backend, "close_buffer")   # the backend leaves and forgets it itself
        if not own and b.kind == Buffer.CHANNEL and b.joined and net.connected:
            net.backend.send(f"PART {b.name}")
        bs = self.win.ordered_buffers() if self.win else []
        if self.win and self.win.buffer is b and b in bs:
            i = bs.index(b)
            nxt = bs[i - 1] if i > 0 else (bs[i + 1] if i + 1 < len(bs) else None)
            self.win.set_buffer(nxt)
        if own:
            net.backend.close_buffer(b)
        else:
            net.remove_buffer(b)
        cfg = self.settings.network(net.config_id)
        if cfg and b.kind == Buffer.CHANNEL:
            cfg["autojoin"] = [c for c in cfg.get("autojoin", []) if net.lower(c.split()[0]) != net.lower(b.name)]
            self.settings.save_soon()

    def clear_buffer(self, b):
        if hasattr(b.network.backend, "clear_buffer"):
            b.network.backend.clear_buffer(b)
        b.clear()
        if b.comic:
            b.comic.clear()
        if self.win:
            p = self.win.pages.get(id(b))
            if p and p.comic:
                p.comic.restyle()

    def on_buffer_shown(self, b):
        be = self.backend_of(b.network)
        if be is not None and hasattr(be, "open"):
            be.open(b)
        self.settings.set("last_buffer", [b.network.name, b.name])
        if b.kind == Buffer.CHANNEL:
            cfg = self.settings.network(b.network.config_id)
            if cfg is not None and cfg.get("type") != "lounge" and b.joined:
                aj = cfg.setdefault("autojoin", [])
                if not any(b.network.lower(c.split()[0]) == b.network.lower(b.name) for c in aj if c.split()):
                    aj.append(b.name)
                    self.settings.save_soon()

    def whois_asked(self, net, nick):
        """Did you ask for nick's WHOIS a moment ago?"""
        t = self.whois_pending.get((net.name, net.lower(nick)))
        return t is not None and time.monotonic() - t < 30

    def on_whois(self, net, info):
        """A WHOIS answer: in a dialog if you asked for it (the text lines stay where they went)."""
        if not self.whois_asked(net, info.get("nick", "")) or not self.win:
            return
        self.whois_pending.pop((net.name, net.lower(info.get("nick", ""))), None)
        if info.get("error"):
            self.win.toast(_("There is nobody called {nick} on {net}").format(nick=info["nick"], net=net.name))
            return
        from .ui.whois import WhoisDialog
        WhoisDialog(self, net, info).present(self.win)

    def is_muted(self, b):
        if b.muted is not None:
            return b.muted
        return self.key_of(b) in self.settings.get("muted")

    def set_muted(self, b, on):
        """Muted: new messages give no count and no bold name; mentions still do."""
        keys = [k for k in self.settings.get("muted") if k != self.key_of(b)]
        if on:
            keys.append(self.key_of(b))
        self.settings.set("muted", keys)
        b.muted = None if b.muted is None else on
        setter = getattr(b.network.backend, "set_muted", None)
        if setter:
            setter(b, on)
        if on:
            b.unread = 0
        b.emit("state")

    def key_of(self, b):
        return f"{b.network.name}/{b.name}".lower()

    def view_of(self, b):
        if b.kind == Buffer.SERVER:
            return "text"
        return self.settings.get("views").get(self.key_of(b)) or self.settings.get("default_view")

    def set_view(self, b, view):
        v = dict(self.settings.get("views"))
        v[self.key_of(b)] = view
        self.settings.set("views", v)

    def background_of(self, b):
        name = self.settings.get("backgrounds").get(self.key_of(b)) or self.settings.get("default_background") \
            or self.library.default_background
        return name if name in self.library.backgrounds else self.library.default_background

    def set_background(self, b, name):
        bgs = dict(self.settings.get("backgrounds"))
        bgs[self.key_of(b)] = name
        self.settings.set("backgrounds", bgs)
        if self.win:
            p = self.win.pages.get(id(b))
            if p and p.comic:
                p.comic.restyle()

    def set_my_character(self, name, announce=None):
        if name not in self.library.names:
            return False
        self.cast.self_look = name
        self.settings.set("my_character", name)
        for net in self.session.networks:
            if net.nick:
                self.cast.set_look(net.nick, name)
        if announce is None:
            announce = self.settings.get("announce_character")
        b = self.win.buffer if self.win else None
        if announce and b is not None and b.kind != Buffer.SERVER and b.network.connected:
            b.network.backend.say(b, f"# Appears as {name.upper()}.")
        if self.win:
            self.win.me_portrait.set_look(name)
        return True

    def appear(self, b, rest):
        name = rest.strip().lower().rstrip(".")
        if not name:
            b.add(model.Line(model.INFO, "", _("Characters: {list}").format(
                list=", ".join(self.library.names))))
            return
        if not self.set_my_character(name, announce=False):
            b.add(model.Line(model.ERROR, "", _("No character called {n}. Characters: {list}").format(
                n=name, list=", ".join(self.library.names))))
            return
        if b.kind != Buffer.SERVER:
            b.network.backend.say(b, f"# Appears as {name.upper()}.")

    # ------------------------------------------------------------ notifications, logs
    def notify(self, b, line):
        n = Gio.Notification.new(f"{line.nick} — {b.name}" if b.kind != Buffer.QUERY else line.nick)
        from .irc.protocol import strip
        n.set_body(strip(line.text)[:300])
        # names, not object ids: a click must still work after a restart, and seeing the
        # channel takes its notification away
        n.set_default_action_and_target("app.show-buffer", GLib.Variant("s", f"{b.network.name}\n{b.name}"))
        n.set_priority(Gio.NotificationPriority.HIGH)
        self.send_notification(notification_id(b), n)

    def seen(self, b):
        """The user looks at b: its notification can go."""
        if b is not None:
            self.withdraw_notification(notification_id(b))

    def _on_show_buffer_action(self, action, param):
        net_name, _sep, name = param.get_string().partition("\n")
        for net in self.session.networks:
            if net.name == net_name:
                b = net.buffer(name)
                if b and self.win:
                    self.win.show_buffer(b)
                    self.win.present()

    def _log(self, b, line):
        try:
            d = os.path.join(config.data_dir(), "logs", _safe(b.network.name))
            os.makedirs(d, exist_ok=True)
            with open(os.path.join(d, _safe(b.name) + ".log"), "a", encoding="utf-8") as f:
                ts = time.strftime("%Y-%m-%d %H:%M:%S", time.localtime(line.time))
                from .irc.protocol import strip
                t = strip(line.text)
                if line.kind == model.PRIVMSG:
                    f.write(f"{ts} <{line.nick}> {t}\n")
                elif line.kind == model.ACTION:
                    f.write(f"{ts} * {line.nick} {t}\n")
                elif line.kind == model.NOTICE:
                    f.write(f"{ts} -{line.nick}- {t}\n")
                else:
                    f.write(f"{ts} -- {t}\n")
        except OSError:
            pass

    # ------------------------------------------------------------ dialogs
    def show_preferences(self, *a):
        from .ui.prefs import Preferences
        Preferences(self).present(self.win)

    def show_about(self, *a):
        d = Adw.AboutDialog(application_name="Sloppy Balloon", application_icon=APP_ID, version=VERSION,
                            developer_name="Sloppy Balloon contributors",
                            comments=_("A modern IRC client for GNOME that can show every channel as a comic "
                                       "strip, in the manner of Microsoft Comic Chat (1996). Also connects to "
                                       "The Lounge."),
                            license_type=Gtk.License.MIT_X11,
                            website="https://github.com/sebastius/SloppyBalloon")
        d.add_legal_section("Microsoft Comic Chat", "Copyright © Microsoft Corporation. Characters © 1996–1998 "
                            "Microsoft Corporation; the original set by Jim Woodring.", Gtk.License.MIT_X11,
                            "The characters, backgrounds, emotion rules and panel layout come from Microsoft's "
                            "Comic Chat release (github.com/microsoft/comic-chat). “Microsoft” and “Comic Chat” "
                            "are trademarks of Microsoft Corporation; this is an independent project.")
        d.add_legal_section("Comic Relief", "Copyright 2013 The Comic Relief Project Authors",
                            Gtk.License.CUSTOM, "SIL Open Font License 1.1")
        d.add_legal_section(_("Hyphenation patterns"), "Dutch: © 1996 Piet Tutelaers; US English: © 1990, 2004, "
                            "2005 Gerard D.C. Kuiken (hyph-utf8)", Gtk.License.MIT_X11, None)
        d.present(self.win)


def _safe(s):
    return "".join(c if c.isalnum() or c in "#-_.+" else "_" for c in s)[:80] or "_"


def main():
    app = App()
    return app.run(sys.argv)
