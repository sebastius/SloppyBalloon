//! The translations: gettext catalogues (core/i18n/*.po) with the English text as the key,
//! built into the core so that every app words things the same. Which language the system
//! uses is the app's to find out.

use std::collections::HashMap;
use std::sync::OnceLock;

/// The languages there are, besides English (which needs no catalogue), and their text.
const CATALOGUES: &[(&str, &str)] = &[("nl", include_str!("../i18n/nl.po"))];

/// A quoted .po string's content, unescaped.
fn unquote(s: &str) -> Option<String> {
    let s = s.trim().strip_prefix('"')?.strip_suffix('"')?;
    let mut out = String::with_capacity(s.len());
    let mut it = s.chars();
    while let Some(c) = it.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match it.next()? {
            'n' => out.push('\n'),
            't' => out.push('\t'),
            'r' => out.push('\r'),
            c => out.push(c), // \" and \\ (and anything else: itself)
        }
    }
    Some(out)
}

/// msgid -> msgstr of a .po file; untranslated and fuzzy entries are left out.
pub fn parse_po(text: &str) -> HashMap<String, String> {
    let mut out = HashMap::new();
    let (mut id, mut s) = (None::<String>, None::<String>);
    let mut fuzzy = false;
    let mut field: u8 = 0; // 1: in msgid, 2: in msgstr
    let mut flush = |id: &mut Option<String>, s: &mut Option<String>, fuzzy: &mut bool| {
        if let (Some(i), Some(t)) = (id.take(), s.take())
            && !i.is_empty()
            && !t.is_empty()
            && !*fuzzy
        {
            out.insert(i, t);
        }
        *fuzzy = false;
    };
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() {
            flush(&mut id, &mut s, &mut fuzzy);
            field = 0;
        } else if let Some(c) = line.strip_prefix("#,") {
            fuzzy |= c.split(',').any(|f| f.trim() == "fuzzy");
        } else if line.starts_with('#') {
        } else if let Some(r) = line.strip_prefix("msgid ") {
            if id.is_some() {
                flush(&mut id, &mut s, &mut fuzzy);
            }
            id = unquote(r);
            field = 1;
        } else if let Some(r) = line.strip_prefix("msgstr ") {
            s = unquote(r);
            field = 2;
        } else if line.starts_with('"') {
            let more = unquote(line).unwrap_or_default();
            match field {
                1 => id.get_or_insert_with(String::new).push_str(&more),
                2 => s.get_or_insert_with(String::new).push_str(&more),
                _ => {}
            }
        }
    }
    flush(&mut id, &mut s, &mut fuzzy);
    out
}

fn tables() -> &'static HashMap<&'static str, HashMap<String, String>> {
    static T: OnceLock<HashMap<&'static str, HashMap<String, String>>> = OnceLock::new();
    T.get_or_init(|| {
        CATALOGUES
            .iter()
            .map(|(l, po)| (*l, parse_po(po)))
            .collect()
    })
}

/// The language a code like "nl_NL.UTF-8" or "nl-BE" stands for, if there is a catalogue
/// for it; "en" otherwise.
#[uniffi::export]
pub fn language_of(code: String) -> String {
    let l: String = code
        .chars()
        .take_while(char::is_ascii_alphabetic)
        .collect::<String>()
        .to_lowercase();
    if tables().contains_key(l.as_str()) {
        l
    } else {
        "en".into()
    }
}

/// The languages there are: "en" and those with a catalogue.
#[uniffi::export]
pub fn languages() -> Vec<String> {
    let mut v: Vec<String> = std::iter::once("en".to_string())
        .chain(CATALOGUES.iter().map(|(l, _)| l.to_string()))
        .collect();
    v.dedup();
    v
}

/// A whole language's translations (English text -> translated); empty for English.
#[uniffi::export]
pub fn translations(language: String) -> HashMap<String, String> {
    tables().get(language.as_str()).cloned().unwrap_or_default()
}

/// One text in a language (the English text itself if there is no translation).
#[uniffi::export]
pub fn translate(language: String, text: String) -> String {
    tables()
        .get(language.as_str())
        .and_then(|t| t.get(&text))
        .cloned()
        .unwrap_or(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn po() {
        let t = parse_po(
            "msgid \"\"\nmsgstr \"\"\n\"Language: nl\\n\"\n\n#. a comment\nmsgid \"Cancel\"\nmsgstr \"Annuleren\"\n\n\
             msgid \"\"\n\"two \"\n\"lines \\\"quoted\\\"\\n\"\nmsgstr \"\"\n\"twee \"\n\"regels\"\n\n\
             #, fuzzy\nmsgid \"Maybe\"\nmsgstr \"Misschien\"\n\nmsgid \"Not yet\"\nmsgstr \"\"\n",
        );
        assert_eq!(t.len(), 2, "{t:?}");
        assert_eq!(t["Cancel"], "Annuleren");
        assert_eq!(t["two lines \"quoted\"\n"], "twee regels");
    }

    #[test]
    fn dutch() {
        assert_eq!(translate("nl".into(), "Cancel".into()), "Annuleren");
        assert_eq!(
            translate("nl".into(), "no such text".into()),
            "no such text"
        );
        assert_eq!(translate("en".into(), "Cancel".into()), "Cancel");
        assert_eq!(language_of("nl_NL.UTF-8".into()), "nl");
        assert_eq!(language_of("nl-BE".into()), "nl");
        assert_eq!(language_of("de_DE".into()), "en");
        assert_eq!(language_of("".into()), "en");
        assert!(translations("nl".into()).len() > 300);
        assert_eq!(languages(), vec!["en", "nl"]);
    }
}
