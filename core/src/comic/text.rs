//! What a chat line says to the comic: its mood (Comic Chat 2.5's rule table, textpose.cpp
//! and chat.rc ID_RULE_*, plus the same rules in Dutch), its balloon kind, its links.

use std::sync::OnceLock;

use regex::Regex;
use unicode_general_category::{GeneralCategory as C, get_general_category};

// ------------------------------------------------------------------ Python's character classes

pub fn is_alpha(c: char) -> bool {
    matches!(
        get_general_category(c),
        C::UppercaseLetter
            | C::LowercaseLetter
            | C::TitlecaseLetter
            | C::ModifierLetter
            | C::OtherLetter
    )
}

pub fn is_alnum(c: char) -> bool {
    is_alpha(c)
        || matches!(
            get_general_category(c),
            C::DecimalNumber | C::LetterNumber | C::OtherNumber
        )
}

pub fn is_decimal(c: char) -> bool {
    get_general_category(c) == C::DecimalNumber
}

fn is_control_like(c: char) -> bool {
    matches!(
        get_general_category(c),
        C::Control | C::Format | C::Surrogate | C::PrivateUse | C::Unassigned
    )
}

// ------------------------------------------------------------------ text

fn mirc() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| {
        Regex::new(concat!(
            r"\x03(\d{1,2}(,\d{1,2})?)?|\x04[0-9a-fA-F]{0,6}(,[0-9a-fA-F]{6})?|[\x02\x0f\x11\x16\x1d\x1e\x1f]",
            // a terminal's ANSI codes: ESC [ ... final byte, or ESC and one character
            r"|\x1b\[[0-?]*[ -/]*[@-~]?|\x1b[ -/]*.?"
        ))
            .unwrap()
    })
}

pub fn strip_formatting(s: &str) -> String {
    mirc().replace_all(s, "").into_owned()
}

/// Without formatting and control characters (a tab is a space), trimmed.
pub fn clean(s: &str) -> String {
    let s = strip_formatting(s);
    let t: String = s
        .chars()
        .filter_map(|c| {
            if c == '\t' {
                Some(' ')
            } else if !is_control_like(c) || c == '\u{200d}' || c == '\u{fe0f}' {
                Some(c)
            } else {
                None
            }
        })
        .collect();
    t.trim().to_string()
}

fn emoji_mood(c: char) -> Option<&'static str> {
    Some(match c {
        '❤' | '♥' => "<3",
        '👍' => "(y)",
        '☹' | '🙁' | '😢' | '😭' | '😞' => ":(",
        '😂' | '🤣' | '😆' | '😁' | '😄' => ":D",
        '😉' | '😜' | '😛' => ";)",
        '😮' | '😲' | '😱' => ":o",
        '😠' | '😡' | '🤬' => ">:(",
        '😐' | '😑' | '🙄' => ":|",
        _ => return None,
    })
}

/// The text as the rules see it: emoji become the matching emoticon.
pub fn mood_text(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        if let Some(m) = emoji_mood(c) {
            out.push(' ');
            out.push_str(m);
            out.push(' ');
        } else if ('\u{1F600}'..='\u{1F64F}').contains(&c) {
            out.push_str(" :) ");
        } else {
            out.push(c);
        }
    }
    out
}

/// Comic Chat's "# Appears as <name>." announcement: the name.
pub fn appears_as(text: &str) -> Option<String> {
    static R: OnceLock<Regex> = OnceLock::new();
    let r =
        R.get_or_init(|| Regex::new(r"(?i)^#\s*appears\s+as\s+([A-Za-z0-9_\-]+)\.?\s*$").unwrap());
    r.captures(text.trim()).map(|c| c[1].to_lowercase())
}

// ------------------------------------------------------------------ mood rules

#[derive(Clone, Copy, PartialEq)]
enum Rule {
    Find,
    FindI,
    WordI,
    StartI,
}
use Rule::*;

static RULES: &[(Rule, &str, u8, &str)] = &[
    // Comic Chat's own (English) rules, in its order
    (WordI, "rotfl", 11, "laugh"),
    (WordI, "lol", 11, "laugh"),
    (FindI, "hehe", 11, "laugh"),
    (Find, ":)", 10, "happy"),
    (Find, ":-)", 10, "happy"),
    (Find, ":(", 10, "sad"),
    (Find, ":-(", 10, "sad"),
    (StartI, "you", 4, "pointother"),
    (WordI, "are you", 8, "pointother"),
    (WordI, "will you", 8, "pointother"),
    (WordI, "did you", 8, "pointother"),
    (WordI, "aren't you", 8, "pointother"),
    (WordI, "don't you", 8, "pointother"),
    (StartI, "i", 3, "pointself"),
    (WordI, "i'm", 7, "pointself"),
    (WordI, "i will", 7, "pointself"),
    (WordI, "i'll", 7, "pointself"),
    (WordI, "i am", 7, "pointself"),
    (StartI, "hi", 2, "wave"),
    (StartI, "bye", 3, "wave"),
    (StartI, "hello", 5, "wave"),
    (StartI, "welcome", 5, "wave"),
    (StartI, "howdy", 5, "wave"),
    (Find, ";-)", 10, "coy"),
    (Find, ";)", 10, "coy"),
    // the same rules in Dutch
    (FindI, "haha", 11, "laugh"),
    (FindI, "hihi", 11, "laugh"),
    (StartI, "jij", 4, "pointother"),
    (StartI, "jullie", 4, "pointother"),
    (WordI, "ben jij", 8, "pointother"),
    (WordI, "ben je", 8, "pointother"),
    (WordI, "heb jij", 8, "pointother"),
    (WordI, "heb je", 8, "pointother"),
    (WordI, "wil jij", 8, "pointother"),
    (WordI, "wil je", 8, "pointother"),
    (WordI, "kun jij", 8, "pointother"),
    (WordI, "kun je", 8, "pointother"),
    (WordI, "ga jij", 8, "pointother"),
    (WordI, "ga je", 8, "pointother"),
    (WordI, "weet jij", 8, "pointother"),
    (WordI, "weet je", 8, "pointother"),
    (StartI, "ik", 3, "pointself"),
    (WordI, "ik ben", 7, "pointself"),
    (WordI, "ik zal", 7, "pointself"),
    (WordI, "ik ga", 7, "pointself"),
    (WordI, "ik heb", 7, "pointself"),
    (StartI, "hoi", 3, "wave"),
    (StartI, "hallo", 5, "wave"),
    (StartI, "hey", 3, "wave"),
    (StartI, "doei", 4, "wave"),
    (StartI, "dag", 3, "wave"),
    (StartI, "welkom", 5, "wave"),
    (StartI, "goedemorgen", 5, "wave"),
    (StartI, "goedemiddag", 5, "wave"),
    (StartI, "goedenavond", 5, "wave"),
    (StartI, "moi", 3, "wave"),
];

/// Not in Comic Chat (its ANGRY/SCARED/BORED rules are empty); weaker than all of the above.
static EXTRA_RULES: &[(Rule, &str, u8, &str)] = &[
    (FindI, ":d", 2, "laugh"),
    (FindI, "xd", 2, "laugh"),
    (Find, ":-p", 2, "coy"),
    (Find, ":p", 2, "coy"),
    (Find, ";p", 2, "coy"),
    (Find, ":'(", 2, "sad"),
    (WordI, "jammer", 1, "sad"),
    (WordI, "helaas", 1, "sad"),
    (Find, ">:(", 2, "angry"),
    (WordI, "grr", 2, "angry"),
    (WordI, "wtf", 2, "angry"),
    (WordI, "argh", 2, "angry"),
    (FindI, ":o", 2, "scared"),
    (WordI, "wow", 2, "scared"),
    (WordI, "omg", 2, "scared"),
    (Find, ":|", 2, "bored"),
    (WordI, "meh", 2, "bored"),
    (WordI, "zzz", 2, "bored"),
    (WordI, "zucht", 2, "bored"),
    (Find, "\\o/", 2, "doublepoint"),
    (WordI, "yay", 1, "doublepoint"),
    (WordI, "hoera", 1, "doublepoint"),
    (WordI, "idk", 1, "shrug"),
    (WordI, "geen idee", 1, "shrug"),
    (WordI, "misschien", 1, "shrug"),
];

fn face_of(e: &str) -> Option<&'static str> {
    Some(match e {
        "shout" => "surprised",
        "laugh" => "laugh",
        "happy" => "happy",
        "sad" => "sad",
        "coy" => "wink",
        "angry" => "angry",
        "scared" => "surprised",
        "bored" => "bored",
        _ => return None,
    })
}

fn gesture_of(g: &str) -> &'static str {
    match g {
        "pointother" => "point",
        "pointself" => "self",
        "wave" => "wave",
        "shrug" => "shrug",
        "doublepoint" => "armsup",
        _ => "none",
    }
}

/// Where sub occurs in buff, in chars (as str.find, then again from i + 1).
fn finds(buff: &[char], sub: &[char]) -> impl Iterator<Item = usize> {
    let n = sub.len();
    (0..=buff.len().saturating_sub(n)).filter(move |&i| buff.len() >= n && buff[i..i + n] == *sub)
}

/// textpose.cpp CheckWord: sub starting a word and ending at a space or punctuation.
fn check_word(buff: &[char], sub: &[char]) -> bool {
    finds(buff, sub).any(|i| {
        (i == 0 || buff[i - 1].is_whitespace())
            && match buff.get(i + sub.len()) {
                None => true,
                Some(a) => a.is_whitespace() || (!is_alnum(*a) && *a != '_'),
            }
    })
}

fn all_caps(b: &[char]) -> bool {
    let mut n = 0;
    for c in b {
        if c.is_lowercase() {
            return false;
        }
        if c.is_uppercase() {
            n += 1;
        }
    }
    n > 1
}

#[derive(Debug, Clone, PartialEq)]
pub struct Mood {
    pub emo: &'static str,
    pub gest: &'static str,
    pub kind: &'static str,
    pub target: String,
    pub gest_first: bool,
    pub hl: bool,
}

pub fn analyze(text: &str, speaker: &str, is_member: &dyn Fn(&str) -> bool, extra: bool) -> Mood {
    let mut m = Mood {
        emo: "neutral",
        gest: "none",
        kind: "say",
        target: String::new(),
        gest_first: false,
        hl: false,
    };
    let buff: Vec<char> = mood_text(text).trim_start().chars().collect();
    let lower: Vec<char> = buff
        .iter()
        .collect::<String>()
        .to_lowercase()
        .chars()
        .collect();
    let (mut best_face, mut best_gest) = (0u8, 0u8);
    let (mut face, mut gest) = ("happy", "wave");
    let mut add = |e: &'static str, strength: u8| {
        if face_of(e).is_some() {
            if strength > best_face {
                best_face = strength;
                face = e;
            }
        } else if strength > best_gest {
            best_gest = strength;
            gest = e;
        }
    };
    let buff_s: String = buff.iter().collect();
    if all_caps(&buff) || buff_s.contains("!!!") {
        add("shout", 9);
    }
    let rules = RULES
        .iter()
        .chain(if extra { EXTRA_RULES.iter() } else { [].iter() });
    for (find, arg, strength, em) in rules {
        let a: Vec<char> = arg.chars().collect();
        let hit = match find {
            Find => finds(&buff, &a).next().is_some(),
            FindI => finds(&lower, &a).next().is_some(),
            WordI => check_word(&lower, &a),
            StartI => lower.starts_with(&a) && !lower.get(a.len()).is_some_and(|c| is_alnum(*c)),
        };
        if hit {
            add(em, *strength);
        }
    }
    if best_face > 0 {
        m.emo = face_of(face).unwrap();
    }
    m.gest_first = best_gest > best_face;
    if best_gest > 0 {
        m.gest = gesture_of(gest);
    }
    // addressed to someone ("nick: ...")
    static R: OnceLock<Regex> = OnceLock::new();
    let r = R.get_or_init(|| Regex::new(r"^([^\s:,]{1,32})[:,]").unwrap());
    if let Some(c) = r.captures(text) {
        let t = &c[1];
        if t.to_lowercase() != speaker.to_lowercase() && is_member(t) {
            m.target = t.to_string();
            if extra && best_gest == 0 {
                m.gest = "point";
            }
        }
    }
    let chars: Vec<char> = text.chars().collect();
    let letters: Vec<char> = chars.iter().copied().filter(|c| is_alpha(*c)).collect();
    let upper = letters.iter().filter(|c| c.is_uppercase()).count();
    let n = chars.len();
    if n > 2
        && chars[0] == '('
        && chars[n - 1] == ')'
        && chars.iter().position(|c| *c == ')') == Some(n - 1)
    {
        m.kind = "think";
    } else if (letters.len() >= 6 && upper * 100 >= letters.len() * 85) || text.contains("!!!") {
        m.kind = "shout";
    }
    m
}

/// Comic Chat clients prefix lines with "(#G..E..M.) ": (text, mode).
pub fn strip_cc_prefix(s: &str) -> (&str, Option<u32>) {
    if !s.starts_with("(#") {
        return (s, None);
    }
    let Some(end) = s.find(") ") else {
        return (s, None);
    };
    let mut mode = None;
    if let Some(mi) = s[..end].find('M')
        && mi > 0
        && let Some(d) = s[mi + 1..].chars().next().and_then(|c| c.to_digit(10))
        && mi + 1 < end
    {
        mode = Some(d);
    }
    (&s[end + 2..], mode)
}

// ------------------------------------------------------------------ links

fn url_re() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| Regex::new(r#"(?i)\b(?:https?://|www\.)[^\s<>"'\x00-\x1f]+"#).unwrap())
}

const IMAGE_EXT: &[&str] = &[".png", ".jpg", ".jpeg", ".gif", ".webp", ".avif", ".bmp"];

/// The web links in text: (start, end, url) in bytes, without trailing punctuation.
pub fn find_urls(text: &str) -> Vec<(usize, usize, String)> {
    url_re()
        .find_iter(text)
        .map(|m| {
            let whole = m.as_str();
            let mut u = whole
                .trim_end_matches(['.', ',', ';', ':', '!', '?', ')', ']', '}', '\'', '"'])
                .to_string();
            if u.contains('(') && whole.ends_with(')') {
                u.push(')');
            }
            let end = m.start() + u.len();
            let url = if u.contains("://") {
                u
            } else {
                format!("https://{u}")
            };
            (m.start(), end, url)
        })
        .collect()
}

/// (host, path, query) of a URL, as urllib.parse sees them (the host in lower case).
fn url_parts(url: &str) -> (Option<String>, &str, &str) {
    let rest = url.split_once("://").map(|(_, r)| r).unwrap_or(url);
    let rest = rest.split('#').next().unwrap_or("");
    let (netloc, path_q) = match rest.find(['/', '?']) {
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest, ""),
    };
    let (path, query) = path_q.split_once('?').unwrap_or((path_q, ""));
    let host = netloc.rsplit('@').next().unwrap_or("");
    let host = if let Some(h) = host.strip_prefix('[') {
        h.split(']').next().unwrap_or("").to_string()
    } else {
        host.split(':').next().unwrap_or("").to_string()
    };
    ((!host.is_empty()).then(|| host.to_lowercase()), path, query)
}

pub fn is_image_url(url: &str) -> bool {
    let p = url_parts(url).1.to_lowercase();
    IMAGE_EXT.iter().any(|e| p.ends_with(e))
}

/// How a link is lettered in a balloon: short, unbreakable, lower case.
pub fn link_label(url: &str) -> String {
    let (host, path, query) = url_parts(url);
    let host = host.unwrap_or_else(|| url.to_string());
    let host = host.strip_prefix("www.").unwrap_or(&host).to_string();
    let p = path.trim_matches('/');
    let rest = if p.is_empty() { query } else { p };
    let label = if rest.is_empty() {
        host
    } else {
        format!("{host}/…")
    };
    if label.chars().count() <= 26 {
        label
    } else {
        label.chars().take(25).collect::<String>() + "…"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn terminal_codes_go() {
        assert_eq!(
            clean("\x1b[0;1;32;92m|_\x1b[0;1;33;93m_ \x1b(B\x1b[m [ok]\x1b"),
            "|__  [ok]"
        );
    }

    #[test]
    fn moods() {
        let no = |_: &str| false;
        let m = analyze("hello there :)", "bob", &no, true);
        assert_eq!((m.emo, m.gest, m.kind), ("happy", "wave", "say"));
        let m = analyze("LOL THAT IS GREAT", "bob", &no, true);
        assert_eq!((m.emo, m.kind), ("laugh", "shout"));
        let m = analyze("(thinking)", "bob", &no, true);
        assert_eq!(m.kind, "think");
        let yes = |n: &str| n == "alice";
        let m = analyze("alice: hi", "bob", &yes, true);
        assert_eq!((m.target.as_str(), m.gest), ("alice", "point"));
    }

    #[test]
    fn links_and_text() {
        assert_eq!(
            clean("\x02bold\x02\tand \x034,5colour\x03 "),
            "bold and colour"
        );
        assert_eq!(
            find_urls("see https://example.org/a.png, and www.x.nl."),
            vec![
                (4, 29, "https://example.org/a.png".into()),
                (35, 43, "https://www.x.nl".into())
            ]
        );
        assert!(is_image_url("https://example.org/a.PNG?x=1"));
        assert_eq!(link_label("https://www.Example.org/"), "example.org");
        assert_eq!(link_label("https://example.org/some/path"), "example.org/…");
        assert_eq!(strip_cc_prefix("(#G1E2M3) hi"), ("hi", Some(3)));
        assert_eq!(appears_as("# Appears as ANNA."), Some("anna".into()));
    }
}
