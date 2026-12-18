"""Image and link previews: fetched in the background, with size limits, cached.

Both are off by default: fetching a link tells its site that you saw it."""
import html
import re
from collections import OrderedDict
from html.parser import HTMLParser
from urllib.parse import urljoin, urlparse

import gi

gi.require_version("Soup", "3.0")
gi.require_version("GdkPixbuf", "2.0")
from gi.repository import GdkPixbuf, Gio, GLib, Soup  # noqa: E402

IMAGE_MAX = 15 * 1024 * 1024
PAGE_MAX = 512 * 1024
THUMB = 1024            # longest side of a kept picture
CACHE = 300


class _Meta(HTMLParser):
    """og:/twitter: meta tags and <title> of the start of a page."""

    def __init__(self):
        super().__init__(convert_charrefs=True)
        self.meta, self.title, self._in_title = {}, "", False

    def handle_starttag(self, tag, attrs):
        a = dict(attrs)
        if tag == "meta":
            key = (a.get("property") or a.get("name") or "").lower()
            if key and a.get("content") and key not in self.meta:
                self.meta[key] = a["content"]
        elif tag == "title":
            self._in_title = True

    def handle_endtag(self, tag):
        if tag == "title":
            self._in_title = False

    def handle_data(self, data):
        if self._in_title and len(self.title) < 300:
            self.title += data


def _clean(s, n):
    s = " ".join(html.unescape(s or "").split())
    return s if len(s) <= n else s[:n - 1].rstrip() + "…"


class Previews:
    """get(url, want, callback): want is "image" (only pictures) or "link" (pages too).
    callback(result) gets None (nothing to show) or a dict:
      {"kind": "image", "pixbuf": ...}
      {"kind": "link", "title", "description", "site", "pixbuf" (or None)}"""

    def __init__(self):
        self.soup = Soup.Session(timeout=20, user_agent="Sloppy Balloon (preview)")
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
        if urlparse(url).scheme not in ("http", "https"):
            self._done(key, None)
            return
        self._fetch(url, IMAGE_MAX if want == "image" else max(IMAGE_MAX, PAGE_MAX),
                    lambda ctype, data: self._got(key, url, want, ctype, data))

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

    # ------------------------------------------------------------ fetching
    def _fetch(self, url, limit, done):
        """done(content_type, bytes or None); stops reading at limit (pages) or gives up (images)."""
        try:
            msg = Soup.Message.new("GET", url)
        except (TypeError, GLib.Error):
            msg = None
        if msg is None:
            done("", None)
            return
        msg.get_request_headers().append("Accept", "image/*, text/html;q=0.9, */*;q=0.1")
        state = {"chunks": [], "size": 0, "ctype": ""}

        def opened(session, res):
            try:
                stream = session.send_finish(res)
            except GLib.Error:
                done("", None)
                return
            if msg.get_status() != 200:
                stream.close_async(GLib.PRIORITY_DEFAULT, None, None)
                done("", None)
                return
            ctype = (msg.get_response_headers().get_content_type()[0] or "").lower()
            state["ctype"] = ctype
            length = msg.get_response_headers().get_content_length()
            if ctype.startswith("image/") and length > IMAGE_MAX:
                stream.close_async(GLib.PRIORITY_DEFAULT, None, None)
                done(ctype, None)
                return
            if not (ctype.startswith("image/") or ctype in ("text/html", "application/xhtml+xml")):
                stream.close_async(GLib.PRIORITY_DEFAULT, None, None)
                done(ctype, None)
                return
            cap = min(limit, IMAGE_MAX if ctype.startswith("image/") else PAGE_MAX)
            read(stream, cap)

        def read(stream, cap):
            def got(st, res):
                try:
                    b = st.read_bytes_finish(res)
                except GLib.Error:
                    done(state["ctype"], None)
                    return
                n = b.get_size()
                if n:
                    state["chunks"].append(b.get_data())
                    state["size"] += n
                if not n or state["size"] >= cap:
                    st.close_async(GLib.PRIORITY_DEFAULT, None, None)
                    if n and state["ctype"].startswith("image/"):
                        done(state["ctype"], None)      # a picture that is too big: no half pictures
                    else:
                        done(state["ctype"], b"".join(state["chunks"]))
                    return
                st.read_bytes_async(65536, GLib.PRIORITY_DEFAULT, None, got)
            stream.read_bytes_async(65536, GLib.PRIORITY_DEFAULT, None, got)

        self.soup.send_async(msg, GLib.PRIORITY_DEFAULT, None, opened)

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

    def _got(self, key, url, want, ctype, data):
        if ctype.startswith("image/"):
            pb = self.pixbuf(data)
            self._done(key, {"kind": "image", "pixbuf": pb} if pb else None)
            return
        if want != "link" or not data:
            self._done(key, None)
            return
        text = data.decode("utf-8", "replace")
        m = re.search(r"(?is)<body", text)
        p = _Meta()
        try:
            p.feed(text[:m.start()] if m else text)
        except Exception:
            pass
        meta = p.meta
        title = _clean(meta.get("og:title") or meta.get("twitter:title") or p.title, 120)
        desc = _clean(meta.get("og:description") or meta.get("twitter:description") or meta.get("description"), 240)
        site = _clean(meta.get("og:site_name"), 60) or (urlparse(url).hostname or "").removeprefix("www.")
        if not title and not desc:
            self._done(key, None)
            return
        res = {"kind": "link", "title": title, "description": desc, "site": site, "pixbuf": None}
        img = meta.get("og:image") or meta.get("twitter:image")
        if img:
            img = urljoin(url, html.unescape(img))
            if urlparse(img).scheme in ("http", "https"):
                def with_image(ctype, d):
                    res["pixbuf"] = self.pixbuf(d) if ctype.startswith("image/") else None
                    self._done(key, res)
                self._fetch(img, IMAGE_MAX, with_image)
                return
        self._done(key, res)
