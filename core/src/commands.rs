//! What the user types: "/command arguments" or a message. IRC networks carry the commands
//! out themselves ([`crate::irc::IrcNetwork::input`]); The Lounge has its own, and gets the
//! few that are ours first ([`crate::lounge_model::LoungeAccount::input`]). What only the app
//! can do (open or close a window, show a dialog) comes back as an [`Input`].

use crate::model::Member;
use crate::proto::ISupport;

/// What the app is to do after a line was typed.
#[derive(Debug, Clone, PartialEq, uniffi::Enum)]
pub enum Input {
    /// Nothing more.
    Done,
    /// Show this buffer (/join, /query).
    Open { buffer: u64 },
    /// Close this buffer (/close): as when the user closes its window.
    Close { buffer: u64 },
    /// Empty this buffer's window (/clear; its lines in the model are gone already).
    Clear { buffer: u64 },
    /// /appear: the character the user wants to be in the comic.
    Appear { buffer: u64, character: String },
    /// /banlist: show the channel's ban list.
    Bans { buffer: u64 },
    /// /whois was asked: show the answer when it comes.
    Whois { nick: String },
    /// /nick before the server let us in: the nick to keep in the settings.
    Nick { nick: String },
    /// /ignore or /unignore: the network's ignore list now, to keep in the settings.
    Ignore { network: u64, masks: Vec<String> },
}

/// A typed line as a command: (the command in lower case, the rest). None: a message ("//" too:
/// a message that starts with "/").
pub(crate) fn split(text: &str) -> Option<(String, &str)> {
    let t = text.strip_prefix('/')?;
    if t.starts_with('/') {
        return None;
    }
    let (cmd, rest) = t.split_once(' ').unwrap_or((t, ""));
    Some((cmd.to_lowercase(), rest))
}

/// The message a typed line says ("//x" says "/x").
pub(crate) fn message(text: &str) -> &str {
    text.strip_prefix('/')
        .filter(|t| t.starts_with('/'))
        .unwrap_or(text)
}

/// rest minus its first word, and the spaces after it.
pub(crate) fn after_first(rest: &str) -> &str {
    let rest = rest.trim_start();
    rest.split_once(' ')
        .map(|(_, r)| r.trim_start())
        .unwrap_or("")
}

/// Shell-style * and ? (on what is already in lower case).
pub(crate) fn glob(pattern: &str, s: &str) -> bool {
    let (p, s): (Vec<char>, Vec<char>) = (pattern.chars().collect(), s.chars().collect());
    let (mut i, mut j, mut star, mut mark) = (0, 0, None, 0);
    while j < s.len() {
        if i < p.len() && (p[i] == '?' || p[i] == s[j]) {
            i += 1;
            j += 1;
        } else if i < p.len() && p[i] == '*' {
            star = Some(i);
            mark = j;
            i += 1;
        } else if let Some(st) = star {
            i = st + 1;
            mark += 1;
            j = mark;
        } else {
            return false;
        }
    }
    p[i..].iter().all(|c| *c == '*')
}

/// The nicks for /op, /voice and friends: a word with * or ? stands for the people in the
/// channel (yourself left out) who do not have mode yet (add) or do (not add).
pub(crate) fn expand_nicks(
    members: &[Member],
    isupport: &ISupport,
    own: &str,
    args: &[&str],
    mode: char,
    add: bool,
) -> Vec<String> {
    let symbol = isupport.mode_to_prefix(mode.to_string());
    let low = |s: &str| isupport.lower(s.to_string());
    let mut sorted: Vec<&Member> = members.iter().collect();
    sorted.sort_by_key(|m| low(&m.nick));
    let mut out: Vec<String> = Vec::new();
    for a in args {
        if !a.contains(['*', '?']) {
            out.push(a.to_string());
            continue;
        }
        let pat = low(a);
        for m in &sorted {
            let has = !symbol.is_empty() && m.prefix.contains(symbol.as_str());
            if low(&m.nick) != low(own) && glob(&pat, &low(&m.nick)) && has != add {
                out.push(m.nick.clone());
            }
        }
    }
    let mut seen = std::collections::HashSet::new();
    out.retain(|n| seen.insert(low(n)));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commands_and_messages() {
        assert_eq!(split("/JOIN #a key"), Some(("join".into(), "#a key")));
        assert_eq!(split("/close"), Some(("close".into(), "")));
        assert_eq!(split("//not a command"), None);
        assert_eq!(split("hello"), None);
        assert_eq!(message("//etc/passwd"), "/etc/passwd");
        assert_eq!(message("hi"), "hi");
        assert_eq!(after_first("bob  you were rude"), "you were rude");
        assert_eq!(after_first("bob"), "");
    }

    #[test]
    fn globs() {
        assert!(glob("*", "anything"));
        assert!(glob("b?b", "bob"));
        assert!(glob("*bot*", "a-bot-b"));
        assert!(!glob("a*", "ba"));
        assert!(glob("a*b*c", "aXXbYYc"));
        assert!(!glob("a*b*c", "aXXbYY"));
    }

    #[test]
    fn wildcards_name_the_people() {
        let isup = ISupport::new();
        let m = |n: &str, p: &str| {
            let mut x = Member::new(n);
            x.prefix = p.into();
            x
        };
        let members = vec![
            m("me", "@"),
            m("bob", ""),
            m("bot1", "@"),
            m("Bot2", ""),
            m("carol", "+"),
        ];
        assert_eq!(
            expand_nicks(&members, &isup, "me", &["*"], 'o', true),
            vec!["bob", "Bot2", "carol"]
        );
        assert_eq!(
            expand_nicks(&members, &isup, "me", &["bot*"], 'o', false),
            vec!["bot1"]
        );
        assert_eq!(
            expand_nicks(&members, &isup, "me", &["dave", "b*", "bob"], 'v', true),
            vec!["dave", "bob", "bot1", "Bot2"]
        );
    }
}
