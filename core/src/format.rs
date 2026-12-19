//! mIRC formatting codes (bold, colours, ...), a terminal's ANSI codes (ASCII art from
//! toilet or lolcat), and splitting long messages.

/// The 99 mIRC colours (0-15 the classic ones, 16-98 the extended palette).
pub const MIRC_COLOURS: [&str; 99] = [
    "#ffffff", "#000000", "#00007f", "#009300", "#ff0000", "#7f0000", "#9c009c", "#fc7f00",
    "#ffff00", "#00fc00", "#009393", "#00ffff", "#0000fc", "#ff00ff", "#7f7f7f", "#d2d2d2",
    "#470000", "#472100", "#474700", "#324700", "#004700", "#00472c", "#004747", "#002747",
    "#000047", "#2e0047", "#470047", "#47002a", "#740000", "#743a00", "#747400", "#517400",
    "#007400", "#007449", "#007474", "#004074", "#000074", "#4b0074", "#740074", "#740045",
    "#b50000", "#b56300", "#b5b500", "#7db500", "#00b500", "#00b571", "#00b5b5", "#0063b5",
    "#0000b5", "#7500b5", "#b500b5", "#b5006b", "#ff0000", "#ff8c00", "#ffff00", "#b2ff00",
    "#00ff00", "#00ffa0", "#00ffff", "#008cff", "#0000ff", "#a500ff", "#ff00ff", "#ff0098",
    "#ff5959", "#ffb459", "#ffff71", "#cfff60", "#6fff6f", "#65ffc9", "#6dffff", "#59b4ff",
    "#5959ff", "#c459ff", "#ff66ff", "#ff59bc", "#ff9c9c", "#ffd39c", "#ffff9c", "#e2ff9c",
    "#9cff9c", "#9cffdb", "#9cffff", "#9cd3ff", "#9c9cff", "#dc9cff", "#ff9cff", "#ff94d3",
    "#000000", "#131313", "#282828", "#363636", "#4d4d4d", "#656565", "#818181", "#9f9f9f",
    "#bcbcbc", "#e2e2e2", "#ffffff",
];

/// How a piece of text looks. Colours are "#rrggbb", or None for the default.
#[derive(Debug, Clone, Default, PartialEq, uniffi::Record)]
pub struct Style {
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub strike: bool,
    pub mono: bool,
    pub reverse: bool,
    pub fg: Option<String>,
    pub bg: Option<String>,
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct Span {
    pub text: String,
    pub style: Style,
}

/// A terminal's 16 colours (xterm's).
const ANSI_COLOURS: [&str; 16] = [
    "#000000", "#cd0000", "#00cd00", "#cdcd00", "#0000ee", "#cd00cd", "#00cdcd", "#e5e5e5",
    "#7f7f7f", "#ff0000", "#00ff00", "#ffff00", "#5c5cff", "#ff00ff", "#00ffff", "#ffffff",
];

/// Colour n of a terminal's 256.
fn ansi256(n: u32) -> Option<String> {
    Some(match n {
        0..=15 => ANSI_COLOURS[n as usize].to_string(),
        16..=231 => {
            let lv = |v: u32| if v == 0 { 0 } else { 55 + 40 * v };
            let n = n - 16;
            format!("#{:02x}{:02x}{:02x}", lv(n / 36), lv(n / 6 % 6), lv(n % 6))
        }
        232..=255 => {
            let g = 8 + 10 * (n - 232);
            format!("#{g:02x}{g:02x}{g:02x}")
        }
        _ => return None,
    })
}

enum Code {
    /// A terminal code that is not about how text looks: it goes.
    Skip,
    /// ANSI "select graphic rendition": ESC [ n;n;... m
    Sgr(Vec<u32>),
    Toggle(u8),
    /// Back to the default colours.
    NoColour,
    /// A foreground colour (None when the number is past the palette), and maybe a background.
    Colour(Option<String>, Option<Option<String>>),
}

fn digits(b: &[u8], at: usize, max: usize) -> usize {
    b[at..]
        .iter()
        .take(max)
        .take_while(|c| c.is_ascii_digit())
        .count()
}

fn hex6(b: &[u8], at: usize) -> bool {
    b.len() >= at + 6 && b[at..at + 6].iter().all(u8::is_ascii_hexdigit)
}

fn palette(n: &str) -> Option<String> {
    MIRC_COLOURS
        .get(n.parse::<usize>().ok()?)
        .map(|c| c.to_string())
}

/// The formatting code starting at byte `i`, if any: (code, its length in bytes).
fn code_at(s: &str, i: usize) -> Option<(Code, usize)> {
    let b = s.as_bytes();
    match b[i] {
        0x02 | 0x0f | 0x11 | 0x16 | 0x1d | 0x1e | 0x1f => Some((Code::Toggle(b[i]), 1)),
        0x03 => {
            // \x03[fg[,bg]] with one or two digits each; "\x03,5" resets too
            let mut j = i + 1;
            let nf = digits(b, j, 2);
            let fg = (nf > 0).then(|| palette(&s[j..j + nf]));
            j += nf;
            let mut bg = None;
            if b.get(j) == Some(&b',') {
                let nb = digits(b, j + 1, 2);
                if nb > 0 {
                    bg = Some(palette(&s[j + 1..j + 1 + nb]));
                    j += 1 + nb;
                }
            }
            Some((fg.map_or(Code::NoColour, |f| Code::Colour(f, bg)), j - i))
        }
        0x04 => {
            // \x04[rrggbb[,rrggbb]]: colours as hex
            let mut j = i + 1;
            let fg = hex6(b, j).then(|| format!("#{}", &s[j..j + 6]));
            if fg.is_some() {
                j += 6;
            }
            let mut bg = None;
            if b.get(j) == Some(&b',') && hex6(b, j + 1) {
                bg = Some(Some(format!("#{}", &s[j + 1..j + 7])));
                j += 7;
            }
            Some((
                fg.map_or(Code::NoColour, |f| Code::Colour(Some(f), bg)),
                j - i,
            ))
        }
        0x1b => {
            // ESC [ parameters final-byte (CSI); ESC and one more character otherwise
            if b.get(i + 1) == Some(&b'[') {
                let mut j = i + 2;
                while j < b.len() && (0x30..=0x3f).contains(&b[j]) {
                    j += 1;
                }
                while j < b.len() && (0x20..=0x2f).contains(&b[j]) {
                    j += 1;
                }
                if j < b.len() && (0x40..=0x7e).contains(&b[j]) {
                    let code = if b[j] == b'm' {
                        let params = &s[i + 2..j];
                        Code::Sgr(
                            params
                                .split([';', ':'])
                                .map(|p| p.parse().unwrap_or(0))
                                .collect(),
                        )
                    } else {
                        Code::Skip
                    };
                    return Some((code, j + 1 - i));
                }
                return Some((Code::Skip, j - i));
            }
            // ESC, intermediates (as "(" in ESC ( B), and a final character
            let mut j = i + 1;
            while j < b.len() && (0x20..=0x2f).contains(&b[j]) {
                j += 1;
            }
            j += s[j..].chars().next().map_or(0, char::len_utf8);
            Some((Code::Skip, j - i))
        }
        _ => None,
    }
}

/// An ANSI colour after 38 or 48: 5;n or 2;r;g;b. Moves past what it used.
fn extended(p: &mut std::slice::Iter<u32>) -> Option<String> {
    match p.next()? {
        5 => ansi256(*p.next()?),
        2 => {
            let (r, g, b) = (*p.next()?, *p.next()?, *p.next()?);
            Some(format!(
                "#{:02x}{:02x}{:02x}",
                r.min(255),
                g.min(255),
                b.min(255)
            ))
        }
        _ => None,
    }
}

fn sgr(st: &mut Style, params: &[u32]) {
    let mut p = params.iter();
    while let Some(&n) = p.next() {
        match n {
            0 => *st = Style::default(),
            1 => st.bold = true,
            3 => st.italic = true,
            4 => st.underline = true,
            7 => st.reverse = true,
            9 => st.strike = true,
            22 => st.bold = false,
            23 => st.italic = false,
            24 => st.underline = false,
            27 => st.reverse = false,
            29 => st.strike = false,
            30..=37 => st.fg = Some(ANSI_COLOURS[(n - 30) as usize].into()),
            90..=97 => st.fg = Some(ANSI_COLOURS[(n - 90 + 8) as usize].into()),
            40..=47 => st.bg = Some(ANSI_COLOURS[(n - 40) as usize].into()),
            100..=107 => st.bg = Some(ANSI_COLOURS[(n - 100 + 8) as usize].into()),
            38 => st.fg = extended(&mut p),
            48 => st.bg = extended(&mut p),
            39 => st.fg = None,
            49 => st.bg = None,
            _ => {}
        }
    }
}

/// Split mIRC-formatted text into pieces of one style.
#[uniffi::export]
pub fn format_spans(text: String) -> Vec<Span> {
    let mut out = Vec::new();
    let mut st = Style::default();
    let mut pos = 0;
    let mut i = 0;
    while i < text.len() {
        let Some((code, len)) = code_at(&text, i) else {
            i += text[i..].chars().next().map_or(1, char::len_utf8);
            continue;
        };
        if i > pos {
            out.push(Span {
                text: text[pos..i].to_string(),
                style: st.clone(),
            });
        }
        i += len;
        pos = i;
        match code {
            Code::Skip => {}
            Code::Sgr(params) => sgr(&mut st, &params),
            Code::Toggle(0x02) => st.bold = !st.bold,
            Code::Toggle(0x1d) => st.italic = !st.italic,
            Code::Toggle(0x1f) => st.underline = !st.underline,
            Code::Toggle(0x1e) => st.strike = !st.strike,
            Code::Toggle(0x11) => st.mono = !st.mono,
            Code::Toggle(0x16) => st.reverse = !st.reverse,
            Code::Toggle(_) => st = Style::default(), // 0x0f: plain again
            Code::NoColour => (st.fg, st.bg) = (None, None),
            Code::Colour(fg, bg) => {
                st.fg = fg;
                if let Some(bg) = bg {
                    st.bg = bg;
                }
            }
        }
    }
    if pos < text.len() {
        out.push(Span {
            text: text[pos..].to_string(),
            style: st,
        });
    }
    out
}

/// The text without any formatting codes.
#[uniffi::export]
pub fn strip(text: String) -> String {
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    while i < text.len() {
        if let Some((_, len)) = code_at(&text, i) {
            i += len;
        } else {
            let c = text[i..].chars().next().unwrap();
            out.push(c);
            i += c.len_utf8();
        }
    }
    out
}

/// Split text into pieces of at most `limit` UTF-8 bytes, at a space when there is one in
/// the second half of the piece. Spaces at the start of the next piece go.
#[uniffi::export]
pub fn split_utf8(text: String, limit: u32) -> Vec<String> {
    let limit = limit as usize;
    let mut out = Vec::new();
    let mut text = text.as_str();
    while text.len() > limit {
        // the longest run of whole characters within the limit (at least one character)
        let mut cut = limit;
        while !text.is_char_boundary(cut) {
            cut -= 1;
        }
        if cut == 0 {
            cut = text.chars().next().map_or(text.len(), char::len_utf8);
        }
        let mut piece = &text[..cut];
        let chars = piece.chars().count();
        if let Some(sp) = piece.rfind(' ')
            && piece[..sp].chars().count() > chars / 2
        {
            piece = &piece[..sp];
        }
        out.push(piece.to_string());
        text = text[piece.len()..].trim_start_matches(' ');
    }
    if !text.is_empty() || out.is_empty() {
        out.push(text.to_string());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spans(t: &str) -> Vec<(String, Style)> {
        format_spans(t.into())
            .into_iter()
            .map(|s| (s.text, s.style))
            .collect()
    }

    #[test]
    fn styles() {
        let s = spans("a\x02b\x02c");
        assert_eq!(s.len(), 3);
        assert!(!s[0].1.bold && s[1].1.bold && !s[2].1.bold);
        let s = spans("\x034,12red on blue\x03 plain");
        assert_eq!(s[0].1.fg.as_deref(), Some("#ff0000"));
        assert_eq!(s[0].1.bg.as_deref(), Some("#0000fc"));
        assert_eq!((s[1].0.as_str(), s[1].1.fg.clone()), (" plain", None));
        let s = spans("\x0304x\x03,5y");
        assert_eq!(s[0].1.fg.as_deref(), Some("#ff0000"));
        assert_eq!((s[1].0.as_str(), s[1].1.fg.clone()), ("y", None)); // "\x03,5" resets too
        let s = spans("\x04ff8800,000000hex\x0fplain");
        assert_eq!(
            (s[0].1.fg.as_deref(), s[0].1.bg.as_deref()),
            (Some("#ff8800"), Some("#000000"))
        );
        assert_eq!(s[1].1, Style::default());
        let s = spans("\x03123");
        assert_eq!(
            (s[0].0.as_str(), s[0].1.fg.as_deref()),
            ("3", Some("#0000fc"))
        ); // colour 12
        let s = spans("\x0399x");
        assert_eq!(s[0].1.fg, None); // 99 is past the palette
        let s = spans("\x1d\x1f\x1e\x11\x16x");
        let st = &s[0].1;
        assert!(st.italic && st.underline && st.strike && st.mono && st.reverse);
        assert_eq!(spans(""), vec![]);
        assert_eq!(spans("héllo\x02 wörld").len(), 2);
    }

    #[test]
    fn ansi() {
        // toilet --gay: bold, then bright colours, then reset
        let s = spans("\x1b[0;1;32;92m|_\x1b[0;1;33;93m_ \x1b[0m plain");
        assert_eq!(s.len(), 3);
        assert_eq!(
            (s[0].0.as_str(), s[0].1.fg.as_deref(), s[0].1.bold),
            ("|_", Some("#00ff00"), true)
        );
        assert_eq!(
            (s[1].0.as_str(), s[1].1.fg.as_deref()),
            ("_ ", Some("#ffff00"))
        );
        assert_eq!((s[2].0.as_str(), &s[2].1), (" plain", &Style::default()));
        // 256 colours, true colour, backgrounds, and back to the default
        let s = spans("\x1b[38;5;196;48;2;0;0;255ma\x1b[39mb\x1b[49mc");
        assert_eq!(
            (s[0].1.fg.as_deref(), s[0].1.bg.as_deref()),
            (Some("#ff0000"), Some("#0000ff"))
        );
        assert_eq!(
            (s[1].1.fg.as_deref(), s[1].1.bg.as_deref()),
            (None, Some("#0000ff"))
        );
        assert_eq!(s[2].1, Style::default());
        assert_eq!(spans("\x1b[38;5;244mg")[0].1.fg.as_deref(), Some("#808080"));
        assert_eq!(spans("\x1b[mx")[0].1, Style::default()); // ESC [ m resets
        // other terminal codes go
        assert_eq!(strip("\x1b[2J\x1b[1;1Hhi\x1b(B!\x1b".into()), "hi!");
        assert_eq!(
            strip("\x1b[0;1;32;92mgreen\x1b[0m and [brackets] stay".into()),
            "green and [brackets] stay"
        );
    }

    #[test]
    fn strips() {
        assert_eq!(
            strip("\x02b\x02 \x034,5c\x03 \x04aabbccd\x1fe".into()),
            "b c de"
        );
        assert_eq!(strip("plain ünïcode".into()), "plain ünïcode");
    }

    #[test]
    fn splits() {
        assert_eq!(split_utf8("".into(), 10), vec![""]);
        assert_eq!(split_utf8("short".into(), 10), vec!["short"]);
        assert_eq!(
            split_utf8("aaaa bbbb cccc".into(), 10),
            vec!["aaaa bbbb", "cccc"]
        );
        assert_eq!(
            split_utf8("aaaaaaaaaaaaaaa".into(), 10),
            vec!["aaaaaaaaaa", "aaaaa"]
        );
        assert_eq!(
            split_utf8("ab cdefghijklmn".into(), 10),
            vec!["ab cdefghi", "jklmn"]
        );
        assert_eq!(split_utf8("ééééé".into(), 5), vec!["éé", "éé", "é"]);
        assert_eq!(split_utf8("€".into(), 1), vec!["€"]);
    }
}
