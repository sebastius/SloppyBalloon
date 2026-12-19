//! The user's language: the core's translations (core/i18n), picked by the "language"
//! setting or else by the environment.

use std::cell::RefCell;
use std::collections::HashMap;

use balloon_core::i18n as core;

thread_local! {
    static TABLE: RefCell<(String, HashMap<String, String>)> = RefCell::new(("en".into(), HashMap::new()));
}

fn detect() -> String {
    for var in ["LANGUAGE", "LC_ALL", "LC_MESSAGES", "LANG"] {
        if let Ok(v) = std::env::var(var)
            && !v.is_empty()
        {
            return v.split(':').next().unwrap_or("").to_string();
        }
    }
    "en".into()
}

/// setting: "auto" (the system's), "en", "nl", ...
pub fn set_language(setting: &str) {
    let code = if setting.is_empty() || setting == "auto" {
        detect()
    } else {
        setting.to_string()
    };
    let lang = core::language_of(code);
    let table = core::translations(lang.clone());
    TABLE.with(|t| *t.borrow_mut() = (lang, table));
}

/// The language in use ("en", "nl").
pub fn language() -> String {
    TABLE.with(|t| t.borrow().0.clone())
}

/// text in the user's language.
pub fn tr(text: &str) -> String {
    TABLE.with(|t| {
        t.borrow()
            .1
            .get(text)
            .cloned()
            .unwrap_or_else(|| text.to_string())
    })
}

/// text in the user's language, with {name} filled in.
pub fn trf(text: &str, args: &[(&str, &str)]) -> String {
    let mut s = tr(text);
    for (k, v) in args {
        s = s.replace(&format!("{{{k}}}"), v);
    }
    s
}

const DAYS: [&str; 7] = [
    "Monday",
    "Tuesday",
    "Wednesday",
    "Thursday",
    "Friday",
    "Saturday",
    "Sunday",
];
const MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];

/// "Wednesday 16 December 2026" in the user's language.
pub fn day_label(t: f64) -> String {
    let Ok(d) = gtk::glib::DateTime::from_unix_local(t as i64) else {
        return String::new();
    };
    trf(
        "{weekday} {day} {month} {year}",
        &[
            (
                "weekday",
                &tr(DAYS[(d.day_of_week() as usize).clamp(1, 7) - 1]),
            ),
            ("day", &d.day_of_month().to_string()),
            ("month", &tr(MONTHS[(d.month() as usize).clamp(1, 12) - 1])),
            ("year", &d.year().to_string()),
        ],
    )
}
