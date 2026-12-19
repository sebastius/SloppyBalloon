"""Translation: English source strings; the other languages' text comes from the core's
catalogues (core/i18n/*.po).

The language follows $LANGUAGE / $LC_ALL / $LC_MESSAGES / $LANG, or the
"language" setting (auto, en, nl)."""
import os

_table = {}
_lang = "en"


def _detect():
    for var in ("LANGUAGE", "LC_ALL", "LC_MESSAGES", "LANG"):
        v = os.environ.get(var)
        if v:
            return v.split(":")[0]
    return "en"


def set_language(lang="auto"):
    global _table, _lang
    from .irc.protocol import _core
    _lang = _core.language_of(_detect() if lang in (None, "", "auto") else lang)
    _table = _core.translations(_lang)


def language():
    """The language in use ("en", "nl")."""
    return _lang


def _(s):
    return _table.get(s, s)


set_language()


_DAYS = ["Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday", "Sunday"]
_MONTHS = ["January", "February", "March", "April", "May", "June", "July", "August",
           "September", "October", "November", "December"]


def day_label(t):
    """'Wednesday 16 December 2026' in the chosen language (not the C locale)."""
    import time
    lt = time.localtime(t)
    return _("{weekday} {day} {month} {year}").format(
        weekday=_(_DAYS[lt.tm_wday]), day=lt.tm_mday, month=_(_MONTHS[lt.tm_mon - 1]), year=lt.tm_year)
