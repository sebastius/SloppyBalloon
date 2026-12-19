//! IRC messages: parsing and building (RFC 1459/2812 with IRCv3 message tags), case mapping,
//! and what the server tells about itself (ISUPPORT, numeric 005).

use std::collections::HashMap;
use std::fmt;
use std::sync::{Arc, Mutex};

/// One IRC message: `@tags :prefix COMMAND params... :trailing`.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct Message {
    pub tags: HashMap<String, String>,
    pub prefix: Option<String>,
    /// Always upper case.
    pub command: String,
    pub params: Vec<String>,
}

fn unescape_tag(v: &str) -> String {
    let mut out = String::with_capacity(v.len());
    let mut it = v.chars();
    while let Some(c) = it.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match it.next() {
            Some(':') => out.push(';'),
            Some('s') => out.push(' '),
            Some('r') => out.push('\r'),
            Some('n') => out.push('\n'),
            Some(other) => out.push(other), // also "\\" -> "\"
            None => {}                      // a lone backslash at the end goes
        }
    }
    out
}

/// Parse one line from the server; None for an empty line.
#[uniffi::export]
pub fn parse(line: String) -> Option<Message> {
    let mut line = line.trim_end_matches(['\r', '\n']);
    let mut tags = HashMap::new();
    if let Some(rest) = line.strip_prefix('@') {
        let (raw, after) = rest.split_once(' ').unwrap_or((rest, ""));
        for t in raw.split(';') {
            let (k, v) = t.split_once('=').unwrap_or((t, ""));
            tags.insert(k.to_string(), unescape_tag(v));
        }
        line = after.trim_start_matches(' ');
    }
    let mut prefix = None;
    if let Some(rest) = line.strip_prefix(':') {
        let (p, after) = rest.split_once(' ').unwrap_or((rest, ""));
        prefix = Some(p.to_string());
        line = after.trim_start_matches(' ');
    }
    let mut trailing = None;
    if let Some((head, tail)) = line.split_once(" :") {
        line = head;
        trailing = Some(tail);
    } else if let Some(tail) = line.strip_prefix(':') {
        trailing = Some(tail);
        line = "";
    }
    // parameters are separated by spaces only: tabs and formatting codes belong to them
    let mut parts = line.split(' ').filter(|s| !s.is_empty());
    let command = parts.next()?.to_uppercase();
    let mut params: Vec<String> = parts.map(str::to_string).collect();
    if let Some(t) = trailing {
        params.push(t.to_string());
    }
    Some(Message {
        tags,
        prefix,
        command,
        params,
    })
}

#[derive(Debug, PartialEq, uniffi::Error)]
#[uniffi(flat_error)]
pub enum ProtoError {
    /// A parameter other than the last is empty, holds a space or starts with ':'.
    BadParameter { param: String },
}

impl fmt::Display for ProtoError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ProtoError::BadParameter { param } => write!(f, "bad middle parameter {param:?}"),
        }
    }
}

impl std::error::Error for ProtoError {}

/// Build a line to send. The last parameter gets a ':' when it needs one; line breaks
/// become spaces, so a message can never smuggle in a second command.
#[uniffi::export]
pub fn build(command: String, params: Vec<String>) -> Result<String, ProtoError> {
    let n = params.len();
    let mut line = command;
    for (i, p) in params.into_iter().enumerate() {
        let p = p.replace(['\r', '\n'], " ");
        let needs_colon = p.is_empty() || p.contains(' ') || p.starts_with(':');
        line.push(' ');
        if i + 1 < n {
            if needs_colon {
                return Err(ProtoError::BadParameter { param: p });
            }
        } else if needs_colon {
            line.push(':');
        }
        line.push_str(&p);
    }
    Ok(line.replace(['\r', '\n'], " ")) // the command too
}

/// Lower case for comparing nicks and channels, as the server's CASEMAPPING says.
#[uniffi::export]
pub fn lower(s: String, casemapping: String) -> String {
    let s = s.to_lowercase();
    let map: &[(char, char)] = match casemapping.as_str() {
        "rfc1459" => &[('[', '{'), (']', '}'), ('\\', '|'), ('~', '^')],
        "strict-rfc1459" => &[('[', '{'), (']', '}'), ('\\', '|')],
        _ => return s,
    };
    s.chars()
        .map(|c| map.iter().find(|(a, _)| *a == c).map_or(c, |(_, b)| *b))
        .collect()
}

/// The server-time tag ("2024-05-01T12:34:56.789Z") as unix time; None when it cannot be read.
#[uniffi::export]
pub fn server_time(value: String) -> Option<f64> {
    let t = value.trim_end_matches('Z');
    let b = t.as_bytes();
    let num = |from: usize, len: usize| -> Option<i64> {
        let s = t.get(from..from + len)?;
        if s.bytes().all(|c| c.is_ascii_digit()) {
            s.parse().ok()
        } else {
            None
        }
    };
    if b.len() < 19
        || b[4] != b'-'
        || b[7] != b'-'
        || b[10] != b'T'
        || b[13] != b':'
        || b[16] != b':'
    {
        return None;
    }
    let (y, mo, d) = (num(0, 4)?, num(5, 2)?, num(8, 2)?);
    let (h, mi, s) = (num(11, 2)?, num(14, 2)?, num(17, 2)?);
    if !(1..=12).contains(&mo) || !(1..=31).contains(&d) || h > 23 || mi > 59 || s > 61 {
        return None;
    }
    // a fraction of up to six digits ("%f"); more digits are cut off, anything else ignored
    let mut frac = 0.0;
    if b.len() > 20 && b[19] == b'.' {
        let digits: String = t[20..].chars().take(6).collect();
        if !digits.is_empty() && digits.bytes().all(|c| c.is_ascii_digit()) {
            frac = format!("0.{digits}").parse().unwrap_or(0.0);
        }
    }
    // days since 1970-01-01 (Howard Hinnant's days_from_civil)
    let yy = if mo <= 2 { y - 1 } else { y };
    let era = yy.div_euclid(400);
    let yoe = yy - era * 400;
    let mp = (mo + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146097 + doe - 719468;
    Some((days * 86400 + h * 3600 + mi * 60 + s) as f64 + frac)
}

// ---------------------------------------------------------------- ISUPPORT

#[derive(Debug, Clone)]
struct Support {
    prefix_modes: String,
    prefix_chars: String,
    chantypes: String,
    casemapping: String,
    network: Option<String>,
    chanmodes: Vec<String>,
    raw: HashMap<String, String>,
}

impl Default for Support {
    fn default() -> Self {
        Support {
            prefix_modes: "ov".into(),
            prefix_chars: "@+".into(),
            chantypes: "#&".into(),
            casemapping: "rfc1459".into(),
            network: None,
            chanmodes: vec!["beI".into(), "k".into(), "l".into(), "imnpst".into()],
            raw: HashMap::new(),
        }
    }
}

/// "(ov)@+" -> ("ov", "@+"), when both halves are as long.
fn parse_prefix(v: &str) -> Option<(String, String)> {
    let rest = v.strip_prefix('(')?;
    let (modes, chars) = rest.split_once(')')?;
    let word = |c: char| c.is_alphanumeric() || c == '_';
    (modes.chars().all(word) && modes.chars().count() == chars.chars().count())
        .then(|| (modes.to_string(), chars.to_string()))
}

/// What a server says it supports (numeric 005), with the defaults of RFC 1459.
/// Shared by everything that talks about one network, so it is changed in place.
#[derive(Debug, Default, uniffi::Object)]
pub struct ISupport {
    s: Mutex<Support>,
}

/// "@+nick" split into its prefixes and the nick.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct PrefixedNick {
    pub prefix: String,
    pub nick: String,
}

impl ISupport {
    fn get(&self) -> std::sync::MutexGuard<'_, Support> {
        self.s.lock().unwrap_or_else(|e| e.into_inner())
    }
}

#[uniffi::export]
impl ISupport {
    #[uniffi::constructor]
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    /// Take in the parameters of a 005 line ("PREFIX=(ov)@+", "-EXCEPTS", ...).
    pub fn update(&self, params: Vec<String>) {
        let mut s = self.get();
        for p in params {
            if let Some(k) = p.strip_prefix('-') {
                s.raw.remove(k);
                continue;
            }
            let (k, v) = p.split_once('=').unwrap_or((&p, ""));
            s.raw.insert(k.to_string(), v.to_string());
            match k {
                "PREFIX" => {
                    if let Some((m, c)) = parse_prefix(v) {
                        (s.prefix_modes, s.prefix_chars) = (m, c);
                    }
                }
                "CHANTYPES" => s.chantypes = if v.is_empty() { "#".into() } else { v.into() },
                "CASEMAPPING" => s.casemapping = v.to_lowercase(),
                "NETWORK" => s.network = Some(v.into()),
                "CHANMODES" => {
                    let parts: Vec<String> = v.split(',').map(str::to_string).collect();
                    if parts.len() >= 4 {
                        s.chanmodes = parts[..4].to_vec();
                    }
                }
                _ => {}
            }
        }
    }

    pub fn is_channel(&self, name: String) -> bool {
        name.chars()
            .next()
            .is_some_and(|c| self.get().chantypes.contains(c))
    }

    pub fn split_prefix(&self, nick: String) -> PrefixedNick {
        let s = self.get();
        let n = nick
            .chars()
            .take_while(|c| s.prefix_chars.contains(*c))
            .map(char::len_utf8)
            .sum();
        PrefixedNick {
            prefix: nick[..n].to_string(),
            nick: nick[n..].to_string(),
        }
    }

    /// The prefix character of a channel mode: 'o' -> "@"; "" when it has none.
    pub fn mode_to_prefix(&self, mode: String) -> String {
        let s = self.get();
        let Some(m) = mode.chars().next().filter(|_| mode.chars().count() == 1) else {
            return String::new();
        };
        s.prefix_modes
            .chars()
            .position(|c| c == m)
            .and_then(|i| s.prefix_chars.chars().nth(i))
            .map(String::from)
            .unwrap_or_default()
    }

    /// How important the highest of these prefixes is: lower is more; 99 for none.
    pub fn rank(&self, prefixes: String) -> u32 {
        let s = self.get();
        prefixes
            .chars()
            .filter_map(|c| s.prefix_chars.chars().position(|p| p == c))
            .min()
            .map_or(99, |i| i as u32)
    }

    pub fn lower(&self, s: String) -> String {
        lower(s, self.get().casemapping.clone())
    }

    pub fn prefix_modes(&self) -> String {
        self.get().prefix_modes.clone()
    }
    pub fn prefix_chars(&self) -> String {
        self.get().prefix_chars.clone()
    }
    /// Set both at once (The Lounge tells them itself), when they are as long.
    pub fn set_prefix(&self, modes: String, chars: String) {
        if modes.chars().count() == chars.chars().count() {
            let mut s = self.get();
            (s.prefix_modes, s.prefix_chars) = (modes, chars);
        }
    }
    pub fn chantypes(&self) -> String {
        self.get().chantypes.clone()
    }
    pub fn set_chantypes(&self, chantypes: String) {
        self.get().chantypes = chantypes;
    }
    pub fn casemapping(&self) -> String {
        self.get().casemapping.clone()
    }
    pub fn network(&self) -> Option<String> {
        self.get().network.clone()
    }
    /// The four CHANMODES groups: list modes, modes with a parameter always, when set, never.
    pub fn chanmodes(&self) -> Vec<String> {
        self.get().chanmodes.clone()
    }
    /// A token as the server sent it ("MODES" -> "4"); None when it did not.
    pub fn raw(&self, key: String) -> Option<String> {
        self.get().raw.get(&key).cloned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(line: &str) -> Message {
        parse(line.to_string()).expect("a message")
    }
    fn strs(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn parses_the_parts() {
        let m = p(
            "@time=2024-01-02T03:04:05.678Z;msgid=a\\sb :nick!user@host PRIVMSG #chan :hello there\r\n",
        );
        assert_eq!(m.command, "PRIVMSG");
        assert_eq!(m.prefix.as_deref(), Some("nick!user@host"));
        assert_eq!(m.params, strs(&["#chan", "hello there"]));
        assert_eq!(m.tags["msgid"], "a b");
        assert_eq!(m.tags["time"], "2024-01-02T03:04:05.678Z");
    }

    #[test]
    fn parses_odd_lines() {
        assert_eq!(parse("".into()), None);
        assert_eq!(parse("   ".into()), None);
        assert_eq!(parse(":only.a.prefix".into()), None);
        let m = p("ping :abc");
        assert_eq!(
            (m.command.as_str(), m.params.clone()),
            ("PING", strs(&["abc"]))
        );
        let m = p(":srv 005 me A=1 B :are supported");
        assert_eq!(m.params, strs(&["me", "A=1", "B", "are supported"]));
        let m = p(":srv CMD :");
        assert_eq!(m.params, strs(&[""]));
        let m = p(":srv CMD a  b   c");
        assert_eq!(m.params, strs(&["a", "b", "c"]));
        let m = p(":srv CMD a\tb \x1dc\x1d");
        assert_eq!(m.params, strs(&["a\tb", "\x1dc\x1d"]));
        let m = p(":srv CMD x :a :b");
        assert_eq!(m.params, strs(&["x", "a :b"]));
        let m = p("@a;b=;c=x\\ :s CMD");
        assert_eq!(
            (
                m.tags["a"].as_str(),
                m.tags["b"].as_str(),
                m.tags["c"].as_str()
            ),
            ("", "", "x")
        );
        let m = p("@k=\\:\\s\\\\\\r\\n\\q :s CMD");
        assert_eq!(m.tags["k"], "; \\\r\nq");
    }

    #[test]
    fn builds_lines() {
        let b = |c: &str, ps: &[&str]| build(c.into(), strs(ps));
        assert_eq!(
            b("PRIVMSG", &["#c", "hi there"]).unwrap(),
            "PRIVMSG #c :hi there"
        );
        assert_eq!(b("PRIVMSG", &["#c", "hi"]).unwrap(), "PRIVMSG #c hi");
        assert_eq!(b("TOPIC", &["#c", ""]).unwrap(), "TOPIC #c :");
        assert_eq!(b("PRIVMSG", &["#c", ":)"]).unwrap(), "PRIVMSG #c ::)");
        assert_eq!(b("QUIT", &[]).unwrap(), "QUIT");
        assert_eq!(
            b("PRIVMSG", &["#c", "a\r\nQUIT"]).unwrap(),
            "PRIVMSG #c :a  QUIT"
        );
        assert!(b("MODE", &["#c d", "x"]).is_err());
        assert!(b("MODE", &["#c\nQUIT", "x"]).is_err());
        assert!(b("MODE", &["", "x"]).is_err());
    }

    #[test]
    fn lowers_by_casemapping() {
        assert_eq!(lower("Nick[]\\~".into(), "rfc1459".into()), "nick{}|^");
        assert_eq!(
            lower("Nick[]\\~".into(), "strict-rfc1459".into()),
            "nick{}|~"
        );
        assert_eq!(lower("Nick[]\\~".into(), "ascii".into()), "nick[]\\~");
    }

    #[test]
    fn reads_server_time() {
        assert_eq!(server_time("1970-01-01T00:00:00Z".into()), Some(0.0));
        assert_eq!(
            server_time("2024-01-02T03:04:05Z".into()),
            Some(1704164645.0)
        );
        assert_eq!(
            server_time("2024-01-02T03:04:05.5Z".into()),
            Some(1704164645.5)
        );
        assert_eq!(
            server_time("2024-01-02T03:04:05.123456789Z".into()),
            Some(1704164645.123456)
        );
        assert_eq!(
            server_time("2000-02-29T12:00:00.000Z".into()),
            Some(951825600.0)
        );
        assert_eq!(server_time("yesterday".into()), None);
        assert_eq!(server_time("2024-13-02T03:04:05Z".into()), None);
    }

    #[test]
    fn isupport() {
        let s = ISupport::new();
        assert!(
            s.is_channel("#a".into()) && s.is_channel("&a".into()) && !s.is_channel("a".into())
        );
        s.update(strs(&[
            "PREFIX=(qaohv)~&@%+",
            "CHANTYPES=#",
            "CASEMAPPING=ASCII",
            "NETWORK=Libera.Chat",
            "CHANMODES=eIbq,k,flj,CFLMPQScgimnprstuz",
            "MODES=4",
            "EXCEPTS",
        ]));
        assert_eq!(
            (s.prefix_modes(), s.prefix_chars()),
            ("qaohv".into(), "~&@%+".into())
        );
        assert!(!s.is_channel("&a".into()));
        assert_eq!(s.casemapping(), "ascii");
        assert_eq!(s.network().as_deref(), Some("Libera.Chat"));
        assert_eq!(s.chanmodes()[0], "eIbq");
        assert_eq!(s.raw("MODES".into()).as_deref(), Some("4"));
        assert_eq!(s.raw("EXCEPTS".into()).as_deref(), Some(""));
        s.update(strs(&["-EXCEPTS"]));
        assert_eq!(s.raw("EXCEPTS".into()), None);
        assert_eq!(
            s.split_prefix("@+bob".into()),
            PrefixedNick {
                prefix: "@+".into(),
                nick: "bob".into()
            }
        );
        assert_eq!(s.mode_to_prefix("h".into()), "%");
        assert_eq!(s.mode_to_prefix("x".into()), "");
        assert_eq!(s.rank("+@".into()), 2);
        assert_eq!(s.rank("".into()), 99);
        assert_eq!(s.lower("A[".into()), "a[");
        s.update(strs(&["PREFIX=(ov)@"])); // halves of different length: ignored
        assert_eq!(s.prefix_chars(), "~&@%+");
        s.update(strs(&["CHANTYPES="]));
        assert_eq!(s.chantypes(), "#");
    }
}
