"""Settings and networks (~/.config/sloppy-balloon/settings.json). Passwords and tokens go
to the GNOME keyring (libsecret) when it is there, else into the file (mode 600)."""
import json
import os
import shutil
import uuid

from gi.repository import GLib

try:
    import gi
    gi.require_version("Secret", "1")
    from gi.repository import Secret
    _ATTRS = {"network": Secret.SchemaAttributeType.STRING, "field": Secret.SchemaAttributeType.STRING}
    SCHEMA = Secret.Schema.new("io.github.sebastius.SloppyBalloon", Secret.SchemaFlags.NONE, _ATTRS)
    # secrets stored before the app was renamed; moved to SCHEMA when found
    OLD_SCHEMA = Secret.Schema.new("io.github.sebastius.Balloon", Secret.SchemaFlags.NONE, _ATTRS)
except (ImportError, ValueError):
    Secret = None

SECRET_FIELDS = ("password", "sasl_password", "token")

DEFAULTS = {
    "language": "auto",
    "color_scheme": "system",
    "default_view": "comic",
    "text_theme": "adwaita",
    "text_font": "Monospace 11",
    "ui_font_scale": 1.0,
    "show_timestamps": True,
    "timestamp_format": "%H:%M",
    "nick_colors": True,
    "mirc_colors": True,
    "joins": "compact",  # show, compact (folded into one line) or hide
    "show_channels": True,
    "show_motd": True,
    "comic_panels_per_row": 2,
    "channels_width": None,   # dragged by the user; None: libadwaita's default
    "members_width": None,
    "comic_font": "Comic Relief",
    "comic_font_size": 11.0,
    "comic_theme": "classic",
    "comic_dark": "system",
    "name_tags": True,
    "extra_rules": True,
    "my_character": "tux",
    "announce_character": False,
    "default_background": "",
    "backgrounds": {},
    "views": {},
    "notifications": True,
    "notify_queries": True,
    "highlight_words": [],
    "logging": False,
    "show_members": True,
    "collapsed_networks": [],
    "muted": [],              # "network/channel" (lowercase): no count, not bold
    "upload_host": "catbox",
    "litterbox_time": "24h",
    "image_previews": False,
    "link_previews": False,
    "networks": [],
    "window": {"width": 1200, "height": 800, "maximized": False},
    "last_buffer": None,
}


DIR, OLD_DIR = "sloppy-balloon", "balloon"   # the app was called Balloon before


def config_dir():
    d = os.path.join(GLib.get_user_config_dir(), DIR)
    old = os.path.join(GLib.get_user_config_dir(), OLD_DIR)
    if not os.path.exists(d) and os.path.isfile(os.path.join(old, "settings.json")):
        try:
            os.rename(old, d)
        except OSError:
            pass
    os.makedirs(d, exist_ok=True)
    return d


def data_dir():
    d = os.path.join(GLib.get_user_data_dir(), DIR)
    os.makedirs(d, exist_ok=True)
    # only the logs: the old folder may also hold the code of an install.sh install
    old_logs, logs = os.path.join(GLib.get_user_data_dir(), OLD_DIR, "logs"), os.path.join(d, "logs")
    if os.path.isdir(old_logs) and not os.path.exists(logs):
        try:
            shutil.move(old_logs, logs)
        except OSError:
            pass
    return d


class Settings:
    def __init__(self, path=None):
        self.path = path or os.path.join(config_dir(), "settings.json")
        self.data = json.loads(json.dumps(DEFAULTS))
        self.listeners = []
        self._save_id = 0
        try:
            with open(self.path) as f:
                self.data.update(json.load(f))
        except (OSError, ValueError):
            pass
        if "show_joins" in self.data:  # older setting: a switch
            show = self.data.pop("show_joins")
            if not show:
                self.data["joins"] = "hide"
        self.keyring = Secret is not None
        for n in self.data["networks"]:
            n.setdefault("id", uuid.uuid4().hex[:12])
            self._load_secrets(n)

    def get(self, k, default=None):
        return self.data.get(k, DEFAULTS.get(k, default))

    def set(self, k, v):
        if self.data.get(k) == v and not isinstance(v, (dict, list)):
            return
        self.data[k] = v
        self.save_soon()
        for f in list(self.listeners):
            f(k, v)

    def save_soon(self):
        if not self._save_id:
            self._save_id = GLib.timeout_add(500, self._save_now)

    def _save_now(self):
        self._save_id = 0
        self.save()
        return False

    def save(self):
        data = json.loads(json.dumps(self.data))
        for n in data["networks"]:
            for f in SECRET_FIELDS:
                v = n.get(f)
                if v and self._store_secret(n["id"], f, v):
                    n.pop(f, None)
                    n[f + "_in_keyring"] = True
        tmp = self.path + ".tmp"
        fd = os.open(tmp, os.O_WRONLY | os.O_CREAT | os.O_TRUNC, 0o600)
        with os.fdopen(fd, "w") as f:
            json.dump(data, f, indent=1)
        os.replace(tmp, self.path)

    # ------------------------------------------------------------ secrets
    def _store_secret(self, nid, field, value):
        if not self.keyring:
            return False
        try:
            return Secret.password_store_sync(SCHEMA, {"network": nid, "field": field}, Secret.COLLECTION_DEFAULT,
                                              f"Sloppy Balloon {field}", value, None)
        except GLib.Error:
            self.keyring = False
            return False

    def _load_secrets(self, n):
        for f in SECRET_FIELDS:
            if n.pop(f + "_in_keyring", False) and not n.get(f) and self.keyring:
                attrs = {"network": n["id"], "field": f}
                try:
                    v = Secret.password_lookup_sync(SCHEMA, attrs, None)
                    if not v:
                        v = Secret.password_lookup_sync(OLD_SCHEMA, attrs, None)
                        if v and self._store_secret(n["id"], f, v):
                            Secret.password_clear_sync(OLD_SCHEMA, attrs, None)
                except GLib.Error:
                    v = None
                    self.keyring = False
                if v:
                    n[f] = v

    def forget_secrets(self, nid):
        if self.keyring:
            for f in SECRET_FIELDS:
                for schema in (SCHEMA, OLD_SCHEMA):
                    try:
                        Secret.password_clear_sync(schema, {"network": nid, "field": f}, None)
                    except GLib.Error:
                        pass

    # ------------------------------------------------------------ networks
    @property
    def networks(self):
        return self.data["networks"]

    def network(self, nid):
        return next((n for n in self.networks if n.get("id") == nid), None)

    def add_network(self, cfg):
        cfg.setdefault("id", uuid.uuid4().hex[:12])
        self.networks.append(cfg)
        self.save_soon()
        return cfg

    def remove_network(self, nid):
        self.data["networks"] = [n for n in self.networks if n.get("id") != nid]
        self.forget_secrets(nid)
        self.save_soon()
