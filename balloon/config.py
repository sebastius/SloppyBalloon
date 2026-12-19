"""Settings and networks (~/.config/sloppy-balloon/settings.json), kept by the core. Passwords
and tokens go to the GNOME keyring (libsecret) when it is there, else into the file (mode 600)."""
import json
import os
import shutil
import sys

from gi.repository import GLib

from .irc.protocol import _core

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



class _Keyring(_core.SecretStore):
    """The GNOME keyring, for the core's settings."""

    def store(self, network, field, value):
        try:
            return bool(Secret.password_store_sync(SCHEMA, {"network": network, "field": field},
                                                   Secret.COLLECTION_DEFAULT, f"Sloppy Balloon {field}", value, None))
        except GLib.Error:
            return False

    def lookup(self, network, field):
        attrs = {"network": network, "field": field}
        try:
            v = Secret.password_lookup_sync(SCHEMA, attrs, None)
            if not v:
                # kept before the app was renamed: move it
                v = Secret.password_lookup_sync(OLD_SCHEMA, attrs, None)
                if v and self.store(network, field, v):
                    Secret.password_clear_sync(OLD_SCHEMA, attrs, None)
            return v or None
        except GLib.Error:
            return None

    def clear(self, network, field):
        for schema in (SCHEMA, OLD_SCHEMA):
            try:
                Secret.password_clear_sync(schema, {"network": network, "field": field}, None)
            except GLib.Error:
                pass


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
    """The core's settings (core/src/settings.rs: the defaults, reading, writing, secrets), as a
    dict to read and change, saved shortly after a change."""

    def __init__(self, path=None):
        self.path = path or os.path.join(config_dir(), "settings.json")
        self.core = _core.Settings.open(self.path, _Keyring() if Secret is not None else None)
        self.defaults = json.loads(self.core.defaults())
        self.data = json.loads(self.core.all())
        self.listeners = []
        self._save_id = 0

    @property
    def keyring(self):
        return self.core.keyring()

    def get(self, k, default=None):
        return self.data.get(k, self.defaults.get(k, default))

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
        try:
            self.core.replace(json.dumps(self.data))
            self.core.save()
        except _core.SettingsError as e:
            print("settings not saved:", e, file=sys.stderr)

    def forget_secrets(self, nid):
        self.core.forget_secrets(nid)

    # ------------------------------------------------------------ networks
    @property
    def networks(self):
        return self.data["networks"]

    def network(self, nid):
        return next((n for n in self.networks if n.get("id") == nid), None)

    def add_network(self, cfg):
        cfg.setdefault("id", self.core.new_network_id())
        self.networks.append(cfg)
        self.save_soon()
        return cfg

    def remove_network(self, nid):
        self.data["networks"] = [n for n in self.networks if n.get("id") != nid]
        self.forget_secrets(nid)
        self.save_soon()
