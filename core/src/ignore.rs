//! Ignoring people on IRC: masks like nick!user@host with * and ?, as /ignore takes them.

/// The mask for what /ignore was given: a mask stays as it is, a bare nick becomes
/// nick!*@*, and a missing part becomes *.
pub fn mask_for(arg: &str) -> String {
    let arg = arg.trim();
    if arg.contains('!') || arg.contains('@') {
        let (nick, rest) = arg.split_once('!').unwrap_or(("*", arg));
        let (user, host) = rest.split_once('@').unwrap_or((rest, "*"));
        let part = |p: &str| {
            if p.is_empty() {
                "*".to_string()
            } else {
                p.to_string()
            }
        };
        format!("{}!{}@{}", part(nick), part(user), part(host))
    } else {
        format!("{arg}!*@*")
    }
}

/// Whether text (already in the network's lower case) fits the glob (also lower case):
/// * any run of characters, ? any one.
pub fn glob(pattern: &str, text: &str) -> bool {
    let (p, t): (Vec<char>, Vec<char>) = (pattern.chars().collect(), text.chars().collect());
    let (mut pi, mut ti) = (0, 0);
    // where the last * was, and where in the text it started to match
    let mut star: Option<(usize, usize)> = None;
    while ti < t.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == t[ti]) {
            pi += 1;
            ti += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star = Some((pi, ti));
            pi += 1;
        } else if let Some((sp, st)) = star {
            pi = sp + 1;
            ti = st + 1;
            star = Some((sp, st + 1));
        } else {
            return false;
        }
    }
    p[pi..].iter().all(|c| *c == '*')
}

/// Whether someone (nick!user@host as the server sent it) is ignored by one of masks;
/// lower: the network's lower case.
pub fn ignored(masks: &[String], prefix: &str, lower: impl Fn(&str) -> String) -> bool {
    if masks.is_empty() || prefix.is_empty() {
        return false;
    }
    let who = lower(&mask_for(prefix));
    masks.iter().any(|m| glob(&lower(&mask_for(m)), &who))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn masks() {
        assert_eq!(mask_for("alice"), "alice!*@*");
        assert_eq!(mask_for("*@spam.example"), "*!*@spam.example");
        assert_eq!(mask_for("bob!~b@host"), "bob!~b@host");
        assert!(glob("a*e!*@*", "alice!x@y"));
        assert!(glob("*!*@*.example", "bob!b@spam.example"));
        assert!(!glob("bob!*@*", "bobby!b@h"));
        assert!(glob("b?b!*@*", "bob!b@h"));
        let low = |s: &str| s.to_lowercase();
        let m = vec!["Alice".to_string()];
        assert!(ignored(&m, "ALICE!a@h", low));
        assert!(!ignored(&m, "carol!a@h", low));
    }
}
