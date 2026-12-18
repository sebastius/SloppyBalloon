"""Colour themes for the text view and paper styles for the comic."""
from ..i18n import _

# bg, fg, dim (timestamps, events), accent (links, own nick), highlight bg, nick palette
TEXT_THEMES = {
    "adwaita": dict(name=_("Follow the system"), bg=None, fg=None, dim=None, accent=None, hl=None,
                    nicks=["#c01c28", "#1c71d8", "#26a269", "#e66100", "#813d9c", "#0b8a9a", "#a51d2d",
                           "#986a44", "#3584e4", "#2ec27e", "#c64600", "#9141ac", "#1a5fb4", "#63452c"],
                    nicks_dark=["#ff7b63", "#78aeed", "#8ff0a4", "#ffbe6f", "#dc8add", "#5cd8e6", "#f66151",
                                "#cdab8f", "#99c1f1", "#57e389", "#ffa348", "#c061cb", "#62a0ea", "#deddda"]),
    "solarized-light": dict(name="Solarized Light", bg="#fdf6e3", fg="#586e75", dim="#93a1a1", accent="#268bd2",
                            hl="#eee8d5", nicks=["#b58900", "#cb4b16", "#dc322f", "#d33682", "#6c71c4", "#268bd2",
                                                 "#2aa198", "#859900"]),
    "solarized-dark": dict(name="Solarized Dark", bg="#002b36", fg="#93a1a1", dim="#586e75", accent="#268bd2",
                           hl="#073642", nicks=["#b58900", "#cb4b16", "#dc322f", "#d33682", "#6c71c4", "#268bd2",
                                                "#2aa198", "#859900"]),
    "gruvbox-dark": dict(name="Gruvbox Dark", bg="#282828", fg="#ebdbb2", dim="#928374", accent="#83a598",
                         hl="#3c3836", nicks=["#fb4934", "#b8bb26", "#fabd2f", "#83a598", "#d3869b", "#8ec07c",
                                              "#fe8019", "#d65d0e", "#689d6a"]),
    "gruvbox-light": dict(name="Gruvbox Light", bg="#fbf1c7", fg="#3c3836", dim="#928374", accent="#076678",
                          hl="#ebdbb2", nicks=["#9d0006", "#79740e", "#b57614", "#076678", "#8f3f71", "#427b58",
                                               "#af3a03"]),
    "nord": dict(name="Nord", bg="#2e3440", fg="#d8dee9", dim="#7b88a1", accent="#88c0d0", hl="#3b4252",
                 nicks=["#bf616a", "#d08770", "#ebcb8b", "#a3be8c", "#b48ead", "#8fbcbb", "#88c0d0", "#81a1c1"]),
    "dracula": dict(name="Dracula", bg="#282a36", fg="#f8f8f2", dim="#6272a4", accent="#8be9fd", hl="#44475a",
                    nicks=["#ff5555", "#ffb86c", "#f1fa8c", "#50fa7b", "#8be9fd", "#bd93f9", "#ff79c6"]),
    "mirc": dict(name="mIRC Classic", bg="#ffffff", fg="#000000", dim="#7f7f7f", accent="#00007f", hl="#ffff9c",
                 nicks=["#00007f", "#009300", "#ff0000", "#7f0000", "#9c009c", "#fc7f00", "#009393", "#0000fc",
                        "#ff00ff"]),
    "terminal": dict(name=_("Green terminal"), bg="#0a0f0a", fg="#33ff66", dim="#1f8f3f", accent="#a8ff60",
                     hl="#14331c", nicks=["#33ff66", "#a8ff60", "#66ffcc", "#ccff33", "#00cc66"]),
    "comic-paper": dict(name=_("Comic paper"), bg="#fbf4e2", fg="#1d1a16", dim="#8a7f6a", accent="#a3361f",
                        hl="#f3e2b3", nicks=["#a3361f", "#1f5aa3", "#2f7d32", "#8a4fa3", "#b8761f", "#1f8a8a",
                                             "#a31f63"]),
}

# dark: the same paper for a dark strip (light ink on dark paper)
COMIC_THEMES = {
    "classic": dict(name=_("Classic (white paper)"), paper=(1, 1, 1), ink=(0, 0, 0), tag=(0.35, 0.35, 0.35),
                    page_light=(0.92, 0.92, 0.92), page_dark=(0.14, 0.14, 0.15),
                    dark=dict(paper=(0.13, 0.13, 0.14), ink=(0.87, 0.87, 0.85), tag=(0.62, 0.62, 0.62))),
    "newsprint": dict(name=_("Newsprint"), paper=(0.96, 0.95, 0.91), ink=(0.13, 0.12, 0.11), tag=(0.4, 0.38, 0.35),
                      page_light=(0.85, 0.84, 0.80), page_dark=(0.16, 0.15, 0.14),
                      dark=dict(paper=(0.15, 0.14, 0.13), ink=(0.88, 0.86, 0.80), tag=(0.62, 0.60, 0.56))),
    "sepia": dict(name=_("Sepia"), paper=(0.99, 0.95, 0.85), ink=(0.20, 0.13, 0.07), tag=(0.45, 0.33, 0.2),
                  page_light=(0.89, 0.83, 0.71), page_dark=(0.18, 0.15, 0.11),
                  dark=dict(paper=(0.17, 0.13, 0.09), ink=(0.93, 0.84, 0.68), tag=(0.68, 0.56, 0.42))),
    "blueprint": dict(name=_("Cool blue"), paper=(0.95, 0.97, 1.0), ink=(0.05, 0.1, 0.25), tag=(0.2, 0.3, 0.5),
                      page_light=(0.82, 0.87, 0.95), page_dark=(0.10, 0.13, 0.20),
                      dark=dict(paper=(0.08, 0.11, 0.18), ink=(0.84, 0.89, 0.98), tag=(0.55, 0.64, 0.80))),
}


def hex_rgb(h):
    h = h.lstrip("#")
    return tuple(int(h[i:i + 2], 16) / 255 for i in (0, 2, 4))


def nick_color(nick, theme, dark):
    pal = theme.get("nicks_dark") if dark and theme.get("nicks_dark") else theme["nicks"]
    h = 5381
    for c in nick.lower().encode():
        h = ((h * 33) ^ c) & 0xFFFFFFFF
    return pal[h % len(pal)]
