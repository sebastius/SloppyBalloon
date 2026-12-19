//! Liang hyphenation with the TeX patterns (hyph-utf8) for Dutch and US English.

use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;

static NL_PAT: &str = include_str!("../../../balloon/data/hyph/hyph-nl.pat.txt");
static NL_HYP: &str = include_str!("../../../balloon/data/hyph/hyph-nl.hyp.txt");
static EN_PAT: &str = include_str!("../../../balloon/data/hyph/hyph-en-us.pat.txt");
static EN_HYP: &str = include_str!("../../../balloon/data/hyph/hyph-en-us.hyp.txt");

const NL_WORDS: &str = "de het een en van ik je jij niet dat die op te wat met voor maar ook nog er zijn ben heb wel naar \
    als dan kan moet om bij uit hoe waar zo al nu even gewoon geen wie mijn we wij hebben deze dit toch";
const EN_WORDS: &str = "the a an and of i you not that this on to what with for but also it are have was be can just if \
    how where now there my your they does don't it's i'm is anyone should would";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Lang {
    Nl,
    En,
}

pub struct Hyphenator {
    patterns: HashMap<String, Vec<u8>>,
    exceptions: HashMap<String, HashSet<usize>>,
    maxlen: usize,
}

impl Hyphenator {
    fn new(pat: &str, hyp: &str) -> Hyphenator {
        let mut patterns = HashMap::new();
        for p in pat.split_whitespace() {
            let mut letters = String::new();
            let mut points = vec![0u8];
            for c in p.chars() {
                if let Some(d) = c.to_digit(10) {
                    *points.last_mut().unwrap() = d as u8;
                } else {
                    letters.push(c);
                    points.push(0);
                }
            }
            patterns.insert(letters, points);
        }
        let mut exceptions = HashMap::new();
        for w in hyp.split_whitespace() {
            let mut pos = HashSet::new();
            let mut k = 0;
            for c in w.chars() {
                if c == '-' {
                    pos.insert(k);
                } else {
                    k += 1;
                }
            }
            exceptions.insert(w.replace('-', ""), pos);
        }
        let maxlen = patterns
            .keys()
            .map(|k| k.chars().count())
            .max()
            .unwrap_or(1);
        Hyphenator {
            patterns,
            exceptions,
            maxlen,
        }
    }

    /// The positions k where word may be split as word[..k] + "-" + word[k..] (in chars).
    pub fn points(&self, word: &str) -> HashSet<usize> {
        let w = word.to_lowercase();
        if let Some(e) = self.exceptions.get(&w) {
            return e.clone();
        }
        let s: Vec<char> = std::iter::once('.')
            .chain(w.chars())
            .chain(std::iter::once('.'))
            .collect();
        let mut pts = vec![0u8; s.len() + 1];
        let mut key = String::new();
        for i in 0..s.len() {
            key.clear();
            for j in i + 1..=(i + self.maxlen).min(s.len()) {
                key.push(s[j - 1]);
                if let Some(p) = self.patterns.get(&key) {
                    for (k, v) in p.iter().enumerate() {
                        if *v > pts[i + k] {
                            pts[i + k] = *v;
                        }
                    }
                }
            }
        }
        let n = w.chars().count();
        (2..n.saturating_sub(1))
            .filter(|k| pts[k + 1] % 2 == 1)
            .collect()
    }
}

pub fn get(lang: Lang) -> &'static Hyphenator {
    static NL: OnceLock<Hyphenator> = OnceLock::new();
    static EN: OnceLock<Hyphenator> = OnceLock::new();
    match lang {
        Lang::Nl => NL.get_or_init(|| Hyphenator::new(NL_PAT, NL_HYP)),
        Lang::En => EN.get_or_init(|| Hyphenator::new(EN_PAT, EN_HYP)),
    }
}

/// Dutch or English, by the small words in it.
pub fn guess_lang(text: &str) -> Lang {
    static WORDS: OnceLock<(HashSet<&str>, HashSet<&str>)> = OnceLock::new();
    let (nl, en) = WORDS.get_or_init(|| {
        (
            NL_WORDS.split_whitespace().collect(),
            EN_WORDS.split_whitespace().collect(),
        )
    });
    let mut score = 0i64;
    // as re.findall(r"[A-Za-z']{1,8}"): runs of these, in pieces of at most 8
    let mut run: Vec<char> = Vec::new();
    let mut count = |run: &mut Vec<char>| {
        for piece in run.chunks(8) {
            let w: String = piece.iter().collect::<String>().to_lowercase();
            score += nl.contains(w.as_str()) as i64 - en.contains(w.as_str()) as i64;
        }
        run.clear();
    };
    for c in text.chars() {
        if c.is_ascii_alphabetic() || c == '\'' {
            run.push(c);
        } else {
            count(&mut run);
        }
    }
    count(&mut run);
    if score < 0 { Lang::En } else { Lang::Nl }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hyphenates() {
        let h = get(Lang::Nl);
        let mut p: Vec<usize> = h.points("fietsenstalling").into_iter().collect();
        p.sort();
        assert_eq!(p, vec![4, 7, 11]); // fiet-sen-stal-ling
        assert_eq!(guess_lang("ik ben er niet"), Lang::Nl);
        assert_eq!(guess_lang("I am not there, you know"), Lang::En);
    }
}
