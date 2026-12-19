//! Colour themes for the text view and paper styles for the comic.

/// A text view theme: bg, fg, dim (timestamps, events), accent (links, own nick), highlight
/// background, the nick palette (and one for a dark system style). None: the system's.
pub struct TextTheme {
    pub key: &'static str,
    /// in English (translated where shown; the preferences will)
    #[allow(dead_code)]
    pub name: &'static str,
    pub bg: Option<&'static str>,
    pub fg: Option<&'static str>,
    pub dim: Option<&'static str>,
    pub accent: Option<&'static str>,
    pub hl: Option<&'static str>,
    pub nicks: &'static [&'static str],
    pub nicks_dark: &'static [&'static str],
}

pub const TEXT_THEMES: &[TextTheme] = &[
    TextTheme {
        key: "adwaita",
        name: "Follow the system",
        bg: None,
        fg: None,
        dim: None,
        accent: None,
        hl: None,
        nicks: &[
            "#c01c28", "#1c71d8", "#26a269", "#e66100", "#813d9c", "#0b8a9a", "#a51d2d", "#986a44",
            "#3584e4", "#2ec27e", "#c64600", "#9141ac", "#1a5fb4", "#63452c",
        ],
        nicks_dark: &[
            "#ff7b63", "#78aeed", "#8ff0a4", "#ffbe6f", "#dc8add", "#5cd8e6", "#f66151", "#cdab8f",
            "#99c1f1", "#57e389", "#ffa348", "#c061cb", "#62a0ea", "#deddda",
        ],
    },
    TextTheme {
        key: "solarized-light",
        name: "Solarized Light",
        bg: Some("#fdf6e3"),
        fg: Some("#586e75"),
        dim: Some("#93a1a1"),
        accent: Some("#268bd2"),
        hl: Some("#eee8d5"),
        nicks: &[
            "#b58900", "#cb4b16", "#dc322f", "#d33682", "#6c71c4", "#268bd2", "#2aa198", "#859900",
        ],
        nicks_dark: &[],
    },
    TextTheme {
        key: "solarized-dark",
        name: "Solarized Dark",
        bg: Some("#002b36"),
        fg: Some("#93a1a1"),
        dim: Some("#586e75"),
        accent: Some("#268bd2"),
        hl: Some("#073642"),
        nicks: &[
            "#b58900", "#cb4b16", "#dc322f", "#d33682", "#6c71c4", "#268bd2", "#2aa198", "#859900",
        ],
        nicks_dark: &[],
    },
    TextTheme {
        key: "gruvbox-dark",
        name: "Gruvbox Dark",
        bg: Some("#282828"),
        fg: Some("#ebdbb2"),
        dim: Some("#928374"),
        accent: Some("#83a598"),
        hl: Some("#3c3836"),
        nicks: &[
            "#fb4934", "#b8bb26", "#fabd2f", "#83a598", "#d3869b", "#8ec07c", "#fe8019", "#d65d0e",
            "#689d6a",
        ],
        nicks_dark: &[],
    },
    TextTheme {
        key: "gruvbox-light",
        name: "Gruvbox Light",
        bg: Some("#fbf1c7"),
        fg: Some("#3c3836"),
        dim: Some("#928374"),
        accent: Some("#076678"),
        hl: Some("#ebdbb2"),
        nicks: &[
            "#9d0006", "#79740e", "#b57614", "#076678", "#8f3f71", "#427b58", "#af3a03",
        ],
        nicks_dark: &[],
    },
    TextTheme {
        key: "nord",
        name: "Nord",
        bg: Some("#2e3440"),
        fg: Some("#d8dee9"),
        dim: Some("#7b88a1"),
        accent: Some("#88c0d0"),
        hl: Some("#3b4252"),
        nicks: &[
            "#bf616a", "#d08770", "#ebcb8b", "#a3be8c", "#b48ead", "#8fbcbb", "#88c0d0", "#81a1c1",
        ],
        nicks_dark: &[],
    },
    TextTheme {
        key: "dracula",
        name: "Dracula",
        bg: Some("#282a36"),
        fg: Some("#f8f8f2"),
        dim: Some("#6272a4"),
        accent: Some("#8be9fd"),
        hl: Some("#44475a"),
        nicks: &[
            "#ff5555", "#ffb86c", "#f1fa8c", "#50fa7b", "#8be9fd", "#bd93f9", "#ff79c6",
        ],
        nicks_dark: &[],
    },
    TextTheme {
        key: "mirc",
        name: "mIRC Classic",
        bg: Some("#ffffff"),
        fg: Some("#000000"),
        dim: Some("#7f7f7f"),
        accent: Some("#00007f"),
        hl: Some("#ffff9c"),
        nicks: &[
            "#00007f", "#009300", "#ff0000", "#7f0000", "#9c009c", "#fc7f00", "#009393", "#0000fc",
            "#ff00ff",
        ],
        nicks_dark: &[],
    },
    TextTheme {
        key: "terminal",
        name: "Green terminal",
        bg: Some("#0a0f0a"),
        fg: Some("#33ff66"),
        dim: Some("#1f8f3f"),
        accent: Some("#a8ff60"),
        hl: Some("#14331c"),
        nicks: &["#33ff66", "#a8ff60", "#66ffcc", "#ccff33", "#00cc66"],
        nicks_dark: &[],
    },
    TextTheme {
        key: "comic-paper",
        name: "Comic paper",
        bg: Some("#fbf4e2"),
        fg: Some("#1d1a16"),
        dim: Some("#8a7f6a"),
        accent: Some("#a3361f"),
        hl: Some("#f3e2b3"),
        nicks: &[
            "#a3361f", "#1f5aa3", "#2f7d32", "#8a4fa3", "#b8761f", "#1f8a8a", "#a31f63",
        ],
        nicks_dark: &[],
    },
];

pub fn text_theme(key: &str) -> &'static TextTheme {
    TEXT_THEMES
        .iter()
        .find(|t| t.key == key)
        .unwrap_or(&TEXT_THEMES[0])
}

impl TextTheme {
    /// A dark background of its own (None: it follows the system).
    pub fn dark_bg(&self) -> Option<bool> {
        let h = self.bg?.trim_start_matches('#');
        let c = |i: usize| u8::from_str_radix(&h[i..i + 2], 16).unwrap_or(0) as f64;
        Some(c(0) * 0.3 + c(2) * 0.59 + c(4) * 0.11 < 128.0)
    }

    /// A nick's colour: always the same one for the same nick.
    pub fn nick_color(&self, nick: &str, dark: bool) -> &'static str {
        let pal = if dark && !self.nicks_dark.is_empty() {
            self.nicks_dark
        } else {
            self.nicks
        };
        let mut h: u32 = 5381;
        for c in nick.to_lowercase().bytes() {
            h = h.wrapping_mul(33) ^ c as u32;
        }
        pal[h as usize % pal.len()]
    }
}

// for the comic view, which comes next
#[allow(dead_code)]
/// A comic paper style: paper, ink and name tags, the page around the panels, and the same
/// for a dark strip.
pub struct ComicTheme {
    pub key: &'static str,
    pub name: &'static str,
    pub paper: [f64; 3],
    pub ink: [f64; 3],
    pub tag: [f64; 3],
    pub page_light: [f64; 3],
    pub page_dark: [f64; 3],
    pub dark_paper: [f64; 3],
    pub dark_ink: [f64; 3],
    pub dark_tag: [f64; 3],
}

#[allow(dead_code)]
pub const COMIC_THEMES: &[ComicTheme] = &[
    ComicTheme {
        key: "classic",
        name: "Classic (white paper)",
        paper: [1.0, 1.0, 1.0],
        ink: [0.0, 0.0, 0.0],
        tag: [0.35, 0.35, 0.35],
        page_light: [0.92, 0.92, 0.92],
        page_dark: [0.14, 0.14, 0.15],
        dark_paper: [0.13, 0.13, 0.14],
        dark_ink: [0.87, 0.87, 0.85],
        dark_tag: [0.62, 0.62, 0.62],
    },
    ComicTheme {
        key: "newsprint",
        name: "Newsprint",
        paper: [0.96, 0.95, 0.91],
        ink: [0.13, 0.12, 0.11],
        tag: [0.4, 0.38, 0.35],
        page_light: [0.85, 0.84, 0.8],
        page_dark: [0.16, 0.15, 0.14],
        dark_paper: [0.15, 0.14, 0.13],
        dark_ink: [0.88, 0.86, 0.8],
        dark_tag: [0.62, 0.6, 0.56],
    },
    ComicTheme {
        key: "sepia",
        name: "Sepia",
        paper: [0.99, 0.95, 0.85],
        ink: [0.2, 0.13, 0.07],
        tag: [0.45, 0.33, 0.2],
        page_light: [0.89, 0.83, 0.71],
        page_dark: [0.18, 0.15, 0.11],
        dark_paper: [0.17, 0.13, 0.09],
        dark_ink: [0.93, 0.84, 0.68],
        dark_tag: [0.68, 0.56, 0.42],
    },
    ComicTheme {
        key: "blueprint",
        name: "Cool blue",
        paper: [0.95, 0.97, 1.0],
        ink: [0.05, 0.1, 0.25],
        tag: [0.2, 0.3, 0.5],
        page_light: [0.82, 0.87, 0.95],
        page_dark: [0.1, 0.13, 0.2],
        dark_paper: [0.08, 0.11, 0.18],
        dark_ink: [0.84, 0.89, 0.98],
        dark_tag: [0.55, 0.64, 0.8],
    },
];

#[allow(dead_code)]
pub fn comic_theme(key: &str) -> &'static ComicTheme {
    COMIC_THEMES
        .iter()
        .find(|t| t.key == key)
        .unwrap_or(&COMIC_THEMES[0])
}
