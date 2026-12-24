//! Lines in words: the model's lines say what happened (a join, a kick with its victim and
//! reason); here they become a sentence in the user's language, the same in every app.

use crate::i18n::translate;
use crate::model::{Line, LineKind, NetStatus};

/// text translated into lang, with {name} filled in.
fn tr(lang: &str, text: &str, args: &[(&str, &str)]) -> String {
    let mut s = translate(lang.to_string(), text.to_string());
    for (k, v) in args {
        s = s.replace(&format!("{{{k}}}"), v);
    }
    s
}

fn arg(a: &[String], i: usize) -> &str {
    a.get(i).map_or("", String::as_str)
}

fn why(text: String, reason: &str) -> String {
    if reason.is_empty() {
        text
    } else {
        format!("{text} ({reason})")
    }
}

/// A WHOIS (or WHOWAS) reply's line, from its numeric and arguments.
fn whois(num: u32, a: &[String], lang: &str) -> String {
    let f = |template: &str| {
        let mut s = template.to_string();
        for (i, v) in a.iter().enumerate() {
            s = s.replace(&format!("{{{i}}}"), v);
        }
        s
    };
    match num {
        317 if a.len() > 1 && a[1].bytes().all(|b| b.is_ascii_digit()) && !a[1].is_empty() => {
            let s: u64 = a[1].parse().unwrap_or(0);
            let t = format!("{}h{:02}m{:02}s", s / 3600, s % 3600 / 60, s % 60);
            tr(
                lang,
                "{nick} is idle for {t}",
                &[("nick", &a[0]), ("t", &t)],
            )
        }
        311 if a.len() > 4 => f("{0} ({1}@{2}): {4}"),
        312 if a.len() > 2 => f("{0} on {1} ({2})"),
        318 if !a.is_empty() => f("{0}: end of WHOIS"),
        319 if a.len() > 1 => f("{0} in {1}"),
        330 if a.len() > 1 => f("{0} is logged in as {1}"),
        301 if a.len() > 1 => f("{0} is away: {1}"),
        314 if a.len() > 4 => f("{0} was {1}@{2}: {4}"),
        369 if !a.is_empty() => f("{0}: end of WHOWAS"),
        _ => a.join(" "),
    }
}

/// The text of a line in buffer (named buffer_name), in language; None: not shown.
#[uniffi::export]
pub fn line_words(line: Line, buffer_name: String, language: String) -> Option<String> {
    let (lang, a, n, code) = (
        language.as_str(),
        &line.args,
        line.nick.as_str(),
        line.code.as_str(),
    );
    use LineKind as K;
    Some(match line.kind {
        K::Privmsg if line.deleted => tr(lang, "Message deleted", &[]),
        K::Privmsg if code == "undecryptable" => {
            tr(lang, "This message could not be decrypted", &[])
        }
        K::Privmsg | K::Action | K::Notice | K::Motd => return Some(line.text),
        K::Info | K::Error if code.is_empty() => return Some(line.text),
        K::Join if line.own => tr(lang, "You joined {c}", &[("c", arg(a, 0))]),
        K::Join => tr(lang, "{n} joined", &[("n", n)]),
        K::Part if line.own => tr(lang, "You left {c}", &[("c", &buffer_name)]),
        K::Part => why(tr(lang, "{n} left", &[("n", n)]), arg(a, 0)),
        K::Quit => why(tr(lang, "{n} quit", &[("n", n)]), arg(a, 0)),
        K::Kick if line.own => tr(
            lang,
            "{k} kicked you ({why})",
            &[("k", n), ("why", arg(a, 1))],
        ),
        K::Kick => tr(
            lang,
            "{k} kicked {n} ({why})",
            &[("k", n), ("n", arg(a, 0)), ("why", arg(a, 1))],
        ),
        K::Nick if line.own => tr(lang, "You are now known as {n}", &[("n", arg(a, 0))]),
        K::Nick => tr(
            lang,
            "{o} is now known as {n}",
            &[("o", n), ("n", arg(a, 0))],
        ),
        K::Topic if code == "is" => tr(lang, "Topic: {t}", &[("t", arg(a, 0))]),
        K::Topic => tr(
            lang,
            "{n} changed the topic to: {t}",
            &[("n", n), ("t", arg(a, 0))],
        ),
        K::Mode if code == "channel" => tr(lang, "Channel modes: {m}", &[("m", arg(a, 0))]),
        K::Mode if code == "user" => tr(lang, "Mode {m}", &[("m", arg(a, 0))]),
        K::Mode => tr(lang, "{n} sets mode {m}", &[("n", n), ("m", arg(a, 0))]),
        K::Invite => tr(
            lang,
            "{n} invites you to {c}",
            &[("n", n), ("c", arg(a, 0))],
        ),
        K::Ctcp if code == "reply" => tr(
            lang,
            "CTCP reply from {n}: {t}",
            &[("n", n), ("t", arg(a, 0))],
        ),
        K::Ctcp => tr(lang, "CTCP {c} from {n}", &[("c", arg(a, 0)), ("n", n)]),
        K::Whois => whois(code.parse().unwrap_or(0), a, lang),
        // the connection's own lines
        _ => match code {
            "connecting" => tr(
                lang,
                "Connecting to {host}:{port}{tls}…",
                &[
                    ("host", arg(a, 0)),
                    ("port", arg(a, 1)),
                    ("tls", if arg(a, 2).is_empty() { "" } else { " (TLS)" }),
                ],
            ),
            "connect-failed" => tr(lang, "Cannot connect: {err}", &[("err", arg(a, 0))]),
            "lost" => {
                let w = match arg(a, 0) {
                    "closed" => tr(lang, "closed by the server", &[]),
                    "no-answer" => tr(lang, "no answer from the server", &[]),
                    _ => arg(a, 1).to_string(),
                };
                tr(lang, "Connection lost: {why}", &[("why", &w)])
            }
            "reconnecting" => tr(lang, "Reconnecting in {n} seconds…", &[("n", arg(a, 0))]),
            "closed" => return None,
            "nick-taken" => tr(
                lang,
                "Nickname {n} is taken, trying {m}",
                &[("n", arg(a, 0)), ("m", arg(a, 1))],
            ),
            "sasl-ok" => tr(lang, "Logged in with SASL", &[]),
            "sasl-failed" if arg(a, 0) == "904" => tr(lang, "SASL login failed", &[]),
            "sasl-failed" => return None,
            "sasl-no-plain" => tr(lang, "The server offers no SASL PLAIN", &[]),
            "no-talk-here" => tr(
                lang,
                "You can't talk in the server window; use /msg or /quote",
                &[],
            ),
            "not-connected" => tr(lang, "Not connected", &[]),
            "unknown-command" => tr(lang, "Unknown command: /{c}", &[("c", arg(a, 0))]),
            "recovered" => tr(lang, "Your encrypted messages are unlocked", &[]),
            "recover-failed" => tr(
                lang,
                "That recovery key did not work: {why}",
                &[("why", arg(a, 0))],
            ),
            "no-one-for-mode" => tr(lang, "Nobody to give or take that mode", &[]),
            "ignoring" => tr(lang, "Ignoring {m}", &[("m", arg(a, 0))]),
            "not-ignoring" => tr(lang, "No longer ignoring {m}", &[("m", arg(a, 0))]),
            "was-not-ignored" => tr(lang, "{m} was not ignored", &[("m", arg(a, 0))]),
            "ignore-list" => tr(lang, "Ignored: {m}", &[("m", arg(a, 0))]),
            "ignore-none" => tr(lang, "Nobody is ignored", &[]),
            "reported" => tr(lang, "Reported to the administrators of your server", &[]),
            "sent" => format!("→ {}: {}", arg(a, 0), arg(a, 1)),
            "help" => tr(
                lang,
                "Commands: /join /part /msg /query /me /nick /topic /whois /mode /op /voice /kick /ban \
                 /invite /away /back /notice /ctcp /ping /names /list /quote /close /clear \
                 /ignore /unignore /appear <character> /connect /quit",
                &[],
            ),
            _ if !line.text.is_empty() => line.text,
            _ => a.join(" "),
        },
    })
}

/// A network's status in words, and whether it is connected.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct StatusWords {
    pub connected: bool,
    pub text: String,
}

#[uniffi::export]
pub fn status_words(status: NetStatus, language: String) -> StatusWords {
    let lang = language.as_str();
    let (connected, text) = match status {
        NetStatus::Connecting { host } => {
            (false, tr(lang, "Connecting to {host}…", &[("host", &host)]))
        }
        NetStatus::LoggingIn => (false, tr(lang, "Logging in…", &[])),
        NetStatus::Connected => (true, tr(lang, "Connected", &[])),
        NetStatus::WaitingToReconnect => (false, tr(lang, "Waiting to reconnect", &[])),
        NetStatus::Offline => (false, tr(lang, "Network offline", &[])),
        NetStatus::Disconnected => (false, tr(lang, "Disconnected", &[])),
    };
    StatusWords { connected, text }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn l(kind: LineKind, nick: &str, code: &str, args: &[&str]) -> Line {
        let mut line = Line::coded(kind, code, args.iter().map(|s| s.to_string()).collect());
        line.nick = nick.into();
        line
    }

    #[test]
    fn sentences() {
        let w = |line: Line| line_words(line, "#test".into(), "en".into());
        assert_eq!(
            w(l(LineKind::Part, "bob", "", &["bye"])).as_deref(),
            Some("bob left (bye)")
        );
        assert_eq!(
            w(l(LineKind::Part, "bob", "", &[])).as_deref(),
            Some("bob left")
        );
        assert_eq!(
            w(l(LineKind::Part, "me", "", &[]).own(true)).as_deref(),
            Some("You left #test")
        );
        assert_eq!(
            w(l(LineKind::Kick, "op", "", &["bob", "spam"])).as_deref(),
            Some("op kicked bob (spam)")
        );
        assert_eq!(
            w(l(LineKind::Whois, "", "317", &["bob", "3725", "1"])).as_deref(),
            Some("bob is idle for 1h02m05s")
        );
        assert_eq!(
            w(l(
                LineKind::Whois,
                "",
                "311",
                &["bob", "b", "host", "*", "Bob B"]
            ))
            .as_deref(),
            Some("bob (b@host): Bob B")
        );
        assert_eq!(w(l(LineKind::Info, "", "closed", &[])), None);
        assert_eq!(w(l(LineKind::Error, "", "sasl-failed", &["902"])), None);
        assert_eq!(
            w(l(
                LineKind::Info,
                "",
                "connecting",
                &["irc.x", "6697", "tls"]
            ))
            .as_deref(),
            Some("Connecting to irc.x:6697 (TLS)…")
        );
        let nl = line_words(
            l(LineKind::Join, "bob", "", &["b@h"]),
            "#t".into(),
            "nl".into(),
        );
        assert_eq!(nl.as_deref(), Some("bob komt binnen"));
        assert_eq!(
            status_words(NetStatus::Connected, "nl".into()).text,
            "Verbonden"
        );
    }
}
