"""Smaller widgets: character portraits and the character picker, the input line."""
from gi.repository import GObject, Gtk, Gdk

from ..i18n import _

COMMANDS = ["/join", "/part", "/msg", "/query", "/me", "/nick", "/topic", "/whois", "/mode", "/op", "/deop",
            "/voice", "/devoice", "/kick", "/ban", "/invite", "/away", "/back", "/notice", "/ctcp", "/ping",
            "/names", "/list", "/quote", "/close", "/clear", "/appear", "/connect", "/quit", "/help", "/cycle", "/banlist"]

# what Tab fills in right after a command: channels, or nicks (MANY_NICKS: also after other nicks)
CHANNEL_ARGS = {"/join", "/part", "/cycle", "/names"}
NICK_ARGS = {"/msg", "/query", "/whois", "/kick", "/ban", "/invite", "/notice", "/ctcp", "/ping"}
MANY_NICKS = {"/op", "/deop", "/voice", "/devoice"}


class Portrait(Gtk.DrawingArea):
    """A character's face, as in the title panel."""

    def __init__(self, app, look, size=24):
        super().__init__(content_width=size, content_height=size)
        self.app, self.look, self.size = app, look, size
        self.set_draw_func(self._draw)

    def set_look(self, look):
        if look != self.look:
            self.look = look
            self.queue_draw()

    def _draw(self, area, cr, w, h):
        r = self.app.renderer
        old = r.theme.paper, r.theme.ink
        try:
            r.draw_icon(cr, self.look, 0.5, 0.5, min(w, h) - 1)
        except Exception:
            pass
        r.theme.paper, r.theme.ink = old


class CharacterPicker(Gtk.Popover):
    """A grid of all characters; emits 'picked' with the name."""
    __gsignals__ = {"picked": (GObject.SignalFlags.RUN_FIRST, None, (str,))}

    def __init__(self, app):
        super().__init__()
        self.app = app
        box = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=8, margin_top=8, margin_bottom=8,
                      margin_start=8, margin_end=8)
        title = Gtk.Label(label=_("Your character"), xalign=0)
        title.add_css_class("heading")
        box.append(title)
        flow = Gtk.FlowBox(max_children_per_line=6, min_children_per_line=4, selection_mode=Gtk.SelectionMode.NONE,
                           row_spacing=4, column_spacing=4, homogeneous=True)
        for name in app.library.names:
            b = Gtk.Button(tooltip_text=name.capitalize())
            b.add_css_class("flat")
            v = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=2)
            v.append(Portrait(app, name, 52))
            lab = Gtk.Label(label=name.capitalize())
            lab.add_css_class("caption")
            v.append(lab)
            b.set_child(v)
            b.connect("clicked", self._on, name)
            flow.append(b)
        sw = Gtk.ScrolledWindow(hscrollbar_policy=Gtk.PolicyType.NEVER, min_content_height=360,
                                min_content_width=420, propagate_natural_height=True)
        sw.set_child(flow)
        box.append(sw)
        self.set_child(box)

    def _on(self, btn, name):
        self.popdown()
        self.emit("picked", name)


class InputLine(Gtk.Entry):
    """The line you type in: history (Up/Down), Tab completion of nicks,
    channels and commands."""

    def __init__(self, window):
        super().__init__(hexpand=True, placeholder_text=_("Message"))
        self.win = window
        self.history = {}
        self.hpos = {}
        self.drafts = {}
        self.completing = None
        key = Gtk.EventControllerKey()
        key.set_propagation_phase(Gtk.PropagationPhase.CAPTURE)
        key.connect("key-pressed", self._on_key)
        self.add_controller(key)
        self.connect("activate", self._on_activate)
        self.connect("changed", self._on_changed)

    @property
    def buf(self):
        return self.win.buffer

    def switch(self, old, new):
        if old is not None:
            self.drafts[id(old)] = self.get_text()
        self.set_text(self.drafts.pop(id(new), "") if new is not None else "")
        self.set_position(-1)
        if new is not None:
            self.set_placeholder_text(_("Message {name}").format(name=new.name) if new.kind != "server"
                                      else _("Command for {name} (e.g. /join #channel)").format(name=new.label))

    def _on_changed(self, *a):
        if not getattr(self, "_completing_now", False):
            self.completing = None

    def _on_activate(self, *a):
        text = self.get_text()
        if not text.strip() or not self.buf:
            return
        h = self.history.setdefault(id(self.buf), [])
        h.append(text)
        del h[:-200]
        self.hpos[id(self.buf)] = len(h)
        self.set_text("")
        for line in text.replace("\r", "").split("\n"):
            if line.strip():
                self.win.app.send_input(self.buf, line)

    def _on_key(self, ctrl, keyval, keycode, state):
        b = self.buf
        if b is None:
            return False
        mods = state & (Gdk.ModifierType.CONTROL_MASK | Gdk.ModifierType.ALT_MASK | Gdk.ModifierType.SHIFT_MASK)
        if keyval in (Gdk.KEY_Up, Gdk.KEY_Down) and not mods:
            h = self.history.get(id(b), [])
            if not h:
                return True
            pos = self.hpos.get(id(b), len(h))
            pos = max(0, pos - 1) if keyval == Gdk.KEY_Up else min(len(h), pos + 1)
            self.hpos[id(b)] = pos
            self.set_text(h[pos] if pos < len(h) else "")
            self.set_position(-1)
            return True
        if keyval in (Gdk.KEY_Page_Up, Gdk.KEY_Page_Down) and not mods:
            self.win.page(-1 if keyval == Gdk.KEY_Page_Up else 1)
            return True
        if keyval == Gdk.KEY_Tab and not mods:
            self.complete()
            return True
        if keyval in (Gdk.KEY_v, Gdk.KEY_V) and mods == Gdk.ModifierType.CONTROL_MASK:
            return self._paste_file()
        return False

    def _paste_file(self):
        """Ctrl+V with files or a picture on the clipboard: offer to send them. Text pastes as usual."""
        cb = self.get_clipboard()
        fm = cb.get_formats()
        if fm.contain_gtype(Gdk.FileList.__gtype__) and fm.contain_mime_type("text/uri-list"):
            def got_files(c, res):
                try:
                    value = c.read_value_finish(res)
                except Exception:
                    return
                files = [f for f in value.get_files() if f.get_path()]
                if files:
                    self.win.send_files(files)
            cb.read_value_async(Gdk.FileList.__gtype__, 0, None, got_files)
            return True
        if fm.contain_gtype(Gdk.Texture.__gtype__) and not fm.contain_mime_type("text/plain"):
            def got_picture(c, res):
                try:
                    tex = c.read_texture_finish(res)
                except Exception:
                    return
                if tex:
                    self.win.send_picture(tex)
            cb.read_texture_async(None, got_picture)
            return True
        return False

    def _channels(self, lw):
        b = self.buf
        return sorted({x.name for x in b.network.buffers.values() if x.kind == "channel"
                       and x.name.lower().startswith(lw)}, key=str.lower)

    def _nicks(self, lw):
        """People here whose nick starts with lw: who spoke last first, then the rest A-Z."""
        b = self.buf
        recent = []
        for line in reversed(b.lines[-300:]):
            if line.nick and line.nick not in recent and b.is_member(line.nick):
                recent.append(line.nick)
        others = sorted((m.nick for m in b.members.values() if m.nick not in recent), key=str.lower)
        if b.kind == "query":
            others.append(b.name)
        return [n for n in recent + others if n.lower().startswith(lw) and not b.network.is_self(n)]

    def _complete_topic(self, text, pos):
        """/topic <Tab> (or /topic #channel <Tab>) fills in the current topic, to edit it."""
        b = self.buf
        parts = text[:pos].split()
        if not text[:pos].endswith(" ") or not parts or parts[0].lower() != "/topic" or len(parts) > 2 \
                or text[pos:].strip():
            return False
        if len(parts) == 2:
            if not b.network.is_channel(parts[1]):
                return False
            b = b.network.buffers.get(b.network.lower(parts[1]))
        if b is None or b.kind != "channel" or not b.topic:
            return False
        self._completing_now = True
        self.set_text(text[:pos] + b.topic)
        self._completing_now = False
        self.set_position(-1)
        return True

    def complete(self):
        b = self.buf
        text = self.get_text()
        pos = self.get_position()
        # a Tab that had only one thing to fill in ("/op" -> "/op ") goes on with what comes next
        if self.completing is not None and len(self.completing[3]) == 1:
            self.completing = None
        if self.completing is None and self._complete_topic(text, pos):
            return
        if self.completing is None:
            start = pos
            while start > 0 and not text[start - 1].isspace():
                start -= 1
            word = text[start:pos]
            lw = word.lower()
            if not word:
                words = text[:pos].split()
                cmd = words[0].lower() if words and words[0].startswith("/") else None
                if not cmd or text[pos:].strip():
                    return
                if cmd in CHANNEL_ARGS and len(words) == 1:
                    cands = self._channels(lw)
                elif cmd in MANY_NICKS or (cmd in NICK_ARGS and len(words) == 1):
                    taken = {w.lower() for w in words[1:]}
                    cands = [n for n in self._nicks(lw) if n.lower() not in taken]
                else:
                    return
            elif word.startswith("/") and start == 0:
                cands = [c for c in COMMANDS if c.startswith(lw)]
            elif b.network.is_channel(word):
                cands = self._channels(lw)
            else:
                cands = self._nicks(lw)
            if not cands:
                return
            self.completing = (start, text[:start], text[pos:], cands, -1)
        start, before, after, cands, i = self.completing
        i = (i + 1) % len(cands)
        word = cands[i]
        if not word.startswith(("/", "#", "&")) and start == 0:
            word += ": "
        elif not after.startswith(" "):
            word += " "
        self._completing_now = True
        self.set_text(before + word + after)
        self.set_position(len(before + word))
        self._completing_now = False
        self.completing = (start, before, after, cands, i)
