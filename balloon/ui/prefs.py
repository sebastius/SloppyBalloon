"""Preferences and the network editor."""
from gi.repository import Adw, Gtk, Pango

from ..i18n import _
from .themes import COMIC_THEMES, TEXT_THEMES


def combo(title, options, current, on_change, subtitle=None):
    """options: [(value, label)]"""
    row = Adw.ComboRow(title=title, model=Gtk.StringList.new([lab for _v, lab in options]))
    if subtitle:
        row.set_subtitle(subtitle)
    vals = [v for v, _l in options]
    row.set_selected(vals.index(current) if current in vals else 0)
    row.connect("notify::selected", lambda r, *a: on_change(vals[r.get_selected()]))
    return row


def switch(title, s, key, subtitle=None, after=None):
    row = Adw.SwitchRow(title=title, active=bool(s.get(key)))
    if subtitle:
        row.set_subtitle(subtitle)

    def changed(r, *a):
        s.set(key, r.get_active())
        if after:
            after()
    row.connect("notify::active", changed)
    return row


def spin(title, s, key, lo, hi, step, digits=0, subtitle=None, after=None):
    row = Adw.SpinRow.new_with_range(lo, hi, step)
    row.set_title(title)
    row.set_digits(digits)
    row.set_value(float(s.get(key)))
    if subtitle:
        row.set_subtitle(subtitle)

    def changed(r, *a):
        v = r.get_value()
        s.set(key, v if digits else int(v))
        if after:
            after()
    row.connect("notify::value", changed)
    return row


class Preferences(Adw.PreferencesDialog):
    def __init__(self, app):
        super().__init__(title=_("Preferences"), search_enabled=True)
        self.app = app
        s = app.settings
        restyle = app.restyle

        # ---------------------------------------------------------------- appearance
        page = Adw.PreferencesPage(title=_("Appearance"), icon_name="applications-graphics-symbolic")
        g = Adw.PreferencesGroup(title=_("Style"))
        g.add(combo(_("Colour scheme"), [("system", _("Follow the system")), ("light", _("Light")),
                                         ("dark", _("Dark"))], s.get("color_scheme"),
                    lambda v: (s.set("color_scheme", v), app.apply_color_scheme())))
        g.add(combo(_("Language"), [("auto", _("Automatic")), ("en", "English"), ("nl", "Nederlands")],
                    s.get("language"), lambda v: s.set("language", v), _("Takes effect after a restart")))
        page.add(g)
        g = Adw.PreferencesGroup(title=_("Text view"))
        g.add(combo(_("Theme"), [(k, v["name"]) for k, v in TEXT_THEMES.items()], s.get("text_theme"),
                    lambda v: (s.set("text_theme", v), restyle())))
        fr = Adw.ActionRow(title=_("Font"))
        fb = Gtk.FontDialogButton(dialog=Gtk.FontDialog(title=_("Text view font")), valign=Gtk.Align.CENTER)
        fb.set_font_desc(Pango.FontDescription.from_string(s.get("text_font")))
        fb.connect("notify::font-desc", lambda b, *a: (s.set("text_font", b.get_font_desc().to_string()),
                                                       restyle()))
        fr.add_suffix(fb)
        g.add(fr)
        g.add(switch(_("Show timestamps"), s, "show_timestamps", after=restyle))
        ts = Adw.EntryRow(title=_("Timestamp format (strftime)"), text=s.get("timestamp_format"),
                          show_apply_button=True)
        ts.connect("apply", lambda r: (s.set("timestamp_format", r.get_text() or "%H:%M"), restyle()))
        g.add(ts)
        g.add(switch(_("Coloured nicknames"), s, "nick_colors", after=restyle))
        g.add(switch(_("mIRC colours"), s, "mirc_colors", _("Show the colours people use in their messages"),
                     after=restyle))
        g.add(combo(_("Joins, parts and nick changes"),
                    [("compact", _("Folded into one line")), ("show", _("Show")), ("hide", _("Hide"))],
                    s.get("joins"), lambda v: (s.set("joins", v), restyle())))
        g.add(switch(_("Show the message of the day"), s, "show_motd"))
        page.add(g)
        self.add(page)

        # ---------------------------------------------------------------- comic
        page = Adw.PreferencesPage(title=_("Comic"), icon_name="balloon-symbolic")
        g = Adw.PreferencesGroup(title=_("Comic"), description=_(
            "Every channel can be shown as a comic strip, in the manner of Microsoft Comic Chat (1996): faces and "
            "gestures follow from what people write."))
        g.add(combo(_("New channels open as"), [("comic", _("Comic")), ("text", _("Text"))],
                    s.get("default_view"), lambda v: s.set("default_view", v)))
        g.add(spin(_("Panels per row"), s, "comic_panels_per_row", 1, 6, 1,
                   subtitle=_("as in Comic Chat: square panels, sized so whole rows fit the window"),
                   after=restyle))
        fr = Adw.ActionRow(title=_("Balloon lettering"))
        fd = Gtk.FontDialog(title=_("Balloon lettering"))
        fb = Gtk.FontDialogButton(dialog=fd, level=Gtk.FontLevel.FAMILY, valign=Gtk.Align.CENTER)
        fb.set_font_desc(Pango.FontDescription.from_string(s.get("comic_font")))
        fb.connect("notify::font-desc", lambda b, *a: (s.set("comic_font", b.get_font_desc().get_family()),
                                                       app.rebuild_comics()))
        fr.add_suffix(fb)
        g.add(fr)
        g.add(spin(_("Lettering size"), s, "comic_font_size", 8, 16, 0.5, digits=1,
                   subtitle=_("Smaller letters fit more in a panel"), after=app.rebuild_comics))
        g.add(combo(_("Paper"), [(k, v["name"]) for k, v in COMIC_THEMES.items()], s.get("comic_theme"),
                    lambda v: (s.set("comic_theme", v), restyle())))
        g.add(combo(_("Dark comic"), [("system", _("Follow the system")), ("dark", _("Always")),
                                      ("light", _("Never"))], s.get("comic_dark"),
                    lambda v: (s.set("comic_dark", v), restyle())))
        bgs = list(app.library.backgrounds)
        g.add(combo(_("Default background"), [(b, b.capitalize()) for b in bgs],
                    s.get("default_background") or app.library.default_background,
                    lambda v: (s.set("default_background", v), restyle()),
                    _("Each channel can have its own, in the channel menu")))
        g.add(switch(_("Name tags"), s, "name_tags", _("Nicknames under the characters"), after=restyle))
        g.add(switch(_("Extra emotion rules"), s, "extra_rules",
                     _("Also :D, :p, wow, meh, \\o/, idk… (Comic Chat itself only knew a few)"),
                     after=app.rebuild_comics))
        page.add(g)
        g = Adw.PreferencesGroup(title=_("You"))
        names = app.library.names
        g.add(combo(_("Your character"), [(n, n.capitalize()) for n in names], app.cast.self_look,
                    lambda v: app.set_my_character(v, announce=False)))
        g.add(switch(_("Announce your character"), s, "announce_character",
                     _("Say “# Appears as …” when you pick one, so other Comic Chat clients draw you the same")))
        page.add(g)
        self.add(page)

        # ---------------------------------------------------------------- files and previews
        from ..upload import LITTERBOX_TIMES, host_description
        page = Adw.PreferencesPage(title=_("Files"), icon_name="mail-attachment-symbolic")
        g = Adw.PreferencesGroup(title=_("Sending files"), description=_(
            "Paste a picture, drop a file on the window or use the paperclip: the file is uploaded and its "
            "link is put in your message line. Networks of The Lounge use its own uploader when the server "
            "allows it; other networks use the file host below. Anyone with the link can open the file."))
        host = combo(_("File host"), [("catbox", "catbox.moe"), ("litterbox", _("Litterbox (temporary)"))],
                     s.get("upload_host"), lambda v: (s.set("upload_host", v), explain()),
                     subtitle=host_description(s.get("upload_host"), s.get("litterbox_time")))

        def explain():
            host.set_subtitle(host_description(s.get("upload_host"), s.get("litterbox_time")))
        g.add(host)
        g.add(combo(_("Litterbox keeps files for"), [(t, t.replace("h", " ") + _("hours")) for t in LITTERBOX_TIMES],
                    s.get("litterbox_time"), lambda v: (s.set("litterbox_time", v), explain())))
        page.add(g)
        g = Adw.PreferencesGroup(title=_("Previews"), description=_(
            "To show a preview, Sloppy Balloon fetches the link. That tells the site that you saw it, "
            "so previews are off unless you turn them on."))
        g.add(switch(_("Show pictures"), s, "image_previews",
                     _("Linked pictures under the message, and as a panel of their own in the comic"),
                     after=app.previews_changed))
        g.add(switch(_("Show link previews"), s, "link_previews",
                     _("Title, summary and picture of a linked page"), after=app.previews_changed))
        page.add(g)
        self.add(page)

        # ---------------------------------------------------------------- notifications
        page = Adw.PreferencesPage(title=_("Notifications"), icon_name="preferences-system-notifications-symbolic")
        g = Adw.PreferencesGroup(title=_("Notifications"))
        g.add(switch(_("Notify when someone mentions you"), s, "notifications"))
        g.add(switch(_("Notify on private messages"), s, "notify_queries"))
        hw = Adw.EntryRow(title=_("Extra highlight words (comma separated)"),
                          text=", ".join(s.get("highlight_words")), show_apply_button=True)
        hw.connect("apply", lambda r: s.set("highlight_words", [w.strip() for w in r.get_text().split(",")
                                                                if w.strip()]))
        g.add(hw)
        page.add(g)
        g = Adw.PreferencesGroup(title=_("Logs"))
        g.add(switch(_("Keep logs"), s, "logging", _("Plain text files in ~/.local/share/sloppy-balloon/logs")))
        page.add(g)
        self.add(page)

        # ---------------------------------------------------------------- networks
        page = Adw.PreferencesPage(title=_("Networks"), icon_name="network-server-symbolic")
        self.net_group = Adw.PreferencesGroup(title=_("Networks"))
        add = Gtk.Button(icon_name="list-add-symbolic", valign=Gtk.Align.CENTER, tooltip_text=_("Add network"))
        add.add_css_class("flat")
        add.connect("clicked", lambda b: app.add_network_dialog(parent=self, done=self.fill_networks))
        self.net_group.set_header_suffix(add)
        page.add(self.net_group)
        self.net_rows = []
        self.fill_networks()
        self.add(page)

    def fill_networks(self):
        for r in self.net_rows:
            self.net_group.remove(r)
        self.net_rows = []
        for cfg in self.app.settings.networks:
            if cfg.get("type") == "lounge":
                sub = "The Lounge · " + cfg.get("url", "")
            else:
                sub = f"{cfg.get('host', '')}:{cfg.get('port', '')}" + (" · TLS" if cfg.get("tls", True) else "")
            row = Adw.ActionRow(title=cfg.get("name") or cfg.get("host") or "?", subtitle=sub, activatable=True)
            row.add_suffix(Gtk.Image.new_from_icon_name("go-next-symbolic"))
            row.connect("activated", lambda r, c=cfg: self.app.network_dialog(c, parent=self,
                                                                               done=self.fill_networks))
            self.net_group.add(row)
            self.net_rows.append(row)


class NetworkDialog(Adw.Dialog):
    """Add or edit an IRC network or a The Lounge account."""

    def __init__(self, app, cfg=None, done=None):
        super().__init__(title=_("Edit network") if cfg else _("Add network"), content_width=520,
                         content_height=680)
        self.app, self.done = app, done
        self.new = cfg is None
        self.cfg = dict(cfg or {"type": "irc", "tls": True, "verify_tls": True, "port": 6697, "autoconnect": True})
        tv = Adw.ToolbarView()
        hb = Adw.HeaderBar(show_end_title_buttons=False, show_start_title_buttons=False)
        cancel = Gtk.Button(label=_("Cancel"))
        cancel.connect("clicked", lambda b: self.close())
        hb.pack_start(cancel)
        self.save_btn = Gtk.Button(label=_("Add") if self.new else _("Save"))
        self.save_btn.add_css_class("suggested-action")
        self.save_btn.connect("clicked", self._save)
        hb.pack_end(self.save_btn)
        tv.add_top_bar(hb)
        page = Adw.PreferencesPage()
        tv.set_content(page)
        self.set_child(tv)
        c = self.cfg

        g = Adw.PreferencesGroup()
        self.kind = Adw.ComboRow(title=_("Kind"), model=Gtk.StringList.new([_("IRC server"),
                                                                             _("The Lounge account")]))
        self.kind.set_selected(1 if c.get("type") == "lounge" else 0)
        self.kind.connect("notify::selected", lambda *a: self._kind_changed())
        g.add(self.kind)
        self.name = Adw.EntryRow(title=_("Name"), text=c.get("name", ""))
        g.add(self.name)
        page.add(g)

        # IRC
        self.irc = Adw.PreferencesGroup(title=_("Server"))
        self.host = Adw.EntryRow(title=_("Address"), text=c.get("host", ""))
        self.host.connect("changed", lambda *a: self._validate())
        self.irc.add(self.host)
        self.port = Adw.SpinRow.new_with_range(1, 65535, 1)
        self.port.set_title(_("Port"))
        self.port.set_value(int(c.get("port") or 6697))
        self.irc.add(self.port)
        self.tls = Adw.SwitchRow(title=_("Use TLS"), active=c.get("tls", True))
        self.tls.connect("notify::active", self._tls_changed)
        self.irc.add(self.tls)
        self.verify = Adw.SwitchRow(title=_("Check the certificate"), active=c.get("verify_tls", True),
                                    subtitle=_("Turn off only for self-signed certificates"))
        self.irc.add(self.verify)
        self.server_pw = Adw.PasswordEntryRow(title=_("Server password (optional)"), text=c.get("password", ""))
        self.irc.add(self.server_pw)
        page.add(self.irc)

        self.who = Adw.PreferencesGroup(title=_("You"))
        self.nick = Adw.EntryRow(title=_("Nickname"), text=c.get("nick", ""))
        self.nick.connect("changed", lambda *a: self._validate())
        self.who.add(self.nick)
        self.alt = Adw.EntryRow(title=_("Alternative nickname"), text=c.get("alt_nick", ""))
        self.who.add(self.alt)
        self.user = Adw.EntryRow(title=_("User name"), text=c.get("username", ""))
        self.who.add(self.user)
        self.real = Adw.EntryRow(title=_("Real name"), text=c.get("realname", ""))
        self.who.add(self.real)
        page.add(self.who)

        self.auth = Adw.PreferencesGroup(title=_("Log in with SASL"),
                                         description=_("For a registered nickname (NickServ account)"))
        self.sasl_user = Adw.EntryRow(title=_("Account"), text=c.get("sasl_user", ""))
        self.auth.add(self.sasl_user)
        self.sasl_pw = Adw.PasswordEntryRow(title=_("Password"), text=c.get("sasl_password", ""))
        self.auth.add(self.sasl_pw)
        page.add(self.auth)

        self.chans = Adw.PreferencesGroup(title=_("On connect"))
        self.autojoin = Adw.EntryRow(title=_("Join channels (space separated, “#chan key” with a key)"),
                                     text=" ".join(c.get("autojoin", [])))
        self.chans.add(self.autojoin)
        self.perform = Adw.EntryRow(title=_("Commands (separated by ;)"), text="; ".join(c.get("perform", [])))
        self.chans.add(self.perform)
        page.add(self.chans)

        # The Lounge
        self.lounge = Adw.PreferencesGroup(title="The Lounge", description=_(
            "Log in to your The Lounge (v4) account: all its networks, channels and history, and you stay "
            "connected when this computer is off. After the first login only a session token is kept."))
        self.url = Adw.EntryRow(title=_("Address (e.g. https://lounge.example.org)"), text=c.get("url", ""))
        self.url.connect("changed", lambda *a: self._validate())
        self.lounge.add(self.url)
        self.luser = Adw.EntryRow(title=_("User name"), text=c.get("user", ""))
        self.lounge.add(self.luser)
        self.lpw = Adw.PasswordEntryRow(title=_("Password") if not c.get("token") else
                                        _("Password (only to log in again)"), text=c.get("password", "")
                                        if c.get("type") == "lounge" else "")
        self.lounge.add(self.lpw)
        self.lverify = Adw.SwitchRow(title=_("Check the certificate"), active=c.get("verify_tls", True))
        self.lounge.add(self.lverify)
        page.add(self.lounge)

        g = Adw.PreferencesGroup()
        self.auto = Adw.SwitchRow(title=_("Connect at start"), active=c.get("autoconnect", True))
        g.add(self.auto)
        page.add(g)
        self._kind_changed()

    def _is_lounge(self):
        return self.kind.get_selected() == 1

    def _kind_changed(self):
        lounge = self._is_lounge()
        for w in (self.irc, self.who, self.auth, self.chans):
            w.set_visible(not lounge)
        self.lounge.set_visible(lounge)
        self._validate()

    def _tls_changed(self, *a):
        p = int(self.port.get_value())
        if self.tls.get_active() and p == 6667:
            self.port.set_value(6697)
        elif not self.tls.get_active() and p == 6697:
            self.port.set_value(6667)

    def _validate(self):
        if self._is_lounge():
            ok = bool(self.url.get_text().strip())
        else:
            ok = bool(self.host.get_text().strip()) and bool(self.nick.get_text().strip())
        self.save_btn.set_sensitive(ok)

    def _save(self, *a):
        c = self.cfg
        c["name"] = self.name.get_text().strip()
        c["autoconnect"] = self.auto.get_active()
        if self._is_lounge():
            c["type"] = "lounge"
            c["url"] = self.url.get_text().strip()
            new_user = self.luser.get_text().strip()
            if new_user != c.get("user"):
                c["token"] = ""
            c["user"] = new_user
            if self.lpw.get_text():
                c["password"] = self.lpw.get_text()
                c["token"] = ""
            c["verify_tls"] = self.lverify.get_active()
            c["name"] = c["name"] or "The Lounge"
        else:
            c["type"] = "irc"
            c["host"] = self.host.get_text().strip()
            c["port"] = int(self.port.get_value())
            c["tls"] = self.tls.get_active()
            c["verify_tls"] = self.verify.get_active()
            c["password"] = self.server_pw.get_text()
            c["nick"] = self.nick.get_text().strip().split()[0]
            c["alt_nick"] = self.alt.get_text().strip()
            c["username"] = self.user.get_text().strip()
            c["realname"] = self.real.get_text().strip()
            c["sasl_user"] = self.sasl_user.get_text().strip()
            c["sasl_password"] = self.sasl_pw.get_text()
            aj, cur = [], None
            for w in self.autojoin.get_text().split():
                if w[:1] in "#&+!":
                    cur = w
                    aj.append(w)
                elif aj:
                    aj[-1] = cur + " " + w
            c["autojoin"] = aj
            c["perform"] = [x.strip() for x in self.perform.get_text().split(";") if x.strip()]
        self.app.save_network(c, self.new)
        self.close()
        if self.done:
            self.done()
