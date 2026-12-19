"""Image and link previews: the core fetches them (with size limits); here they are cached and
their pictures made into pixbufs.

Both are off by default: fetching a link tells its site that you saw it."""
from collections import OrderedDict

import gi

gi.require_version("GdkPixbuf", "2.0")
from gi.repository import GdkPixbuf, GLib  # noqa: E402

from .irc.protocol import _core  # noqa: E402

THUMB = 1024            # longest side of a kept picture
CACHE = 300
_KIND = {"image": _core.PreviewKind.IMAGE, "link": _core.PreviewKind.LINK}


class _Listener(_core.PreviewListener):
    def __init__(self, previews, key):
        self.previews, self.key = previews, key

    def on_preview(self, url, want, preview):
        GLib.idle_add(lambda: (self.previews._got(self.key, preview), False)[1])


class Previews:
    """get(url, want, callback): want is "image" (only pictures) or "link" (pages too).
    callback(result) gets None (nothing to show) or a dict:
      {"kind": "image", "pixbuf": ...}
      {"kind": "link", "title", "description", "site", "pixbuf" (or None)}"""

    def __init__(self):
        self.cache = OrderedDict()
        self.waiting = {}

    def cached(self, url, want):
        key = (url, want)
        if key in self.cache:
            self.cache.move_to_end(key)
            return True, self.cache[key]
        return False, None

    def get(self, url, want, callback):
        hit, res = self.cached(url, want)
        if hit:
            GLib.idle_add(lambda: (callback(res), False)[1])
            return
        key = (url, want)
        if key in self.waiting:
            self.waiting[key].append(callback)
            return
        self.waiting[key] = [callback]
        _core.fetch_preview(url, _KIND[want], _Listener(self, key))

    def _done(self, key, res):
        self.cache[key] = res
        while len(self.cache) > CACHE:
            self.cache.popitem(last=False)
        for cb in self.waiting.pop(key, []):
            try:
                cb(res)
            except Exception:
                import traceback
                traceback.print_exc()

    @staticmethod
    def pixbuf(data):
        """A picture from bytes, at most THUMB pixels on its longest side; the first frame of an animation."""
        if not data:
            return None
        loader = GdkPixbuf.PixbufLoader()

        def size(ld, w, h):
            k = min(1.0, THUMB / max(w, h, 1))
            if k < 1:
                ld.set_size(max(1, int(w * k)), max(1, int(h * k)))
        loader.connect("size-prepared", size)
        try:
            loader.write(data)
            loader.close()
        except GLib.Error:
            try:
                loader.close()
            except GLib.Error:
                pass
            return None
        return loader.get_pixbuf()

    def _got(self, key, p):
        if p is None:
            self._done(key, None)
        elif p.kind == _core.PreviewKind.IMAGE:
            pb = self.pixbuf(p.image)
            self._done(key, {"kind": "image", "pixbuf": pb} if pb else None)
        else:
            self._done(key, {"kind": "link", "title": p.title, "description": p.description, "site": p.site,
                             "pixbuf": self.pixbuf(p.image) if p.image else None})
