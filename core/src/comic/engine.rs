//! The comic of a channel: per message an emotion, a gesture and a balloon kind (text.rs);
//! speakers are placed in panels, and a new panel starts when the flow of the conversation or
//! the room in the panel asks for it (Comic Chat's CUnitPanel). Ported from the WHY2025 badge
//! app (MIT), by way of the Python engine it replaces.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use regex::Regex;

use super::art::Library;
use super::hyph::{self, Lang};
use super::layout::{self as g, Layout};
use super::lettering::Fonts;
use super::text::{self, Mood};
use super::wrap::Wrapper;

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct Actor {
    pub nick: String,
    pub look: String,
    pub emo: String,
    pub gest: String,
    pub gest_first: bool,
    pub spoke: bool,
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct Link {
    /// how it is lettered
    pub label: String,
    pub url: String,
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct Balloon {
    /// say think shout whisper action caption
    pub kind: String,
    /// -1 for captions
    pub actor: i32,
    pub lines: Vec<String>,
    /// the widest line
    pub w: f64,
    pub links: Vec<Link>,
    /// it mentions you
    pub hl: bool,
    /// the message it says (Matrix: its event id), "" when not known
    pub msgid: String,
    /// the message it answers, shortened ("ALICE: WHO LEFT…"), lettered small above it
    pub quote: String,
    /// changed afterwards: a small mark
    pub edited: bool,
    /// deleted: its text is gone, the balloon scribbled out
    pub deleted: bool,
    /// the reactions to it, as stickers ("🎈2")
    pub reactions: Vec<String>,
    /// the replies in its thread, as a sticker that opens it ("💬 3")
    pub thread: Option<Link>,
}

impl Balloon {
    fn new(kind: &str, actor: i32, lines: Vec<String>, w: f64, links: Vec<Link>, hl: bool) -> Self {
        Balloon {
            kind: kind.into(),
            actor,
            lines,
            w,
            links,
            hl,
            msgid: String::new(),
            quote: String::new(),
            edited: false,
            deleted: false,
            reactions: Vec::new(),
            thread: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct Star {
    pub nick: String,
    pub look: String,
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct Panel {
    pub seq: u64,
    /// normal title image
    pub kind: String,
    pub establishing: bool,
    pub title: String,
    pub stars: Vec<Star>,
    pub actors: Vec<Actor>,
    pub balloons: Vec<Balloon>,
    pub last_speaker: i32,
    /// goes up with every change
    pub rev: u64,
    pub time: f64,
    /// an image panel's picture, and who shared it
    pub url: String,
    pub nick: String,
}

impl Panel {
    fn new(seq: u64, time: f64) -> Panel {
        Panel {
            seq,
            kind: "normal".into(),
            establishing: false,
            title: String::new(),
            stars: Vec::new(),
            actors: Vec::new(),
            balloons: Vec::new(),
            last_speaker: -1,
            rev: 0,
            time,
            url: String::new(),
            nick: String::new(),
        }
    }
}

// ------------------------------------------------------------------ the art

/// The characters and backgrounds (in data/art).
#[derive(uniffi::Object)]
pub struct ArtLibrary {
    pub(crate) lib: Library,
}

#[uniffi::export]
impl ArtLibrary {
    #[uniffi::constructor]
    pub fn new(root: String) -> Arc<Self> {
        Arc::new(ArtLibrary {
            lib: Library::new(&PathBuf::from(root)),
        })
    }

    /// The characters' names, sorted.
    pub fn names(&self) -> Vec<String> {
        self.lib.names.clone()
    }

    pub fn backgrounds(&self) -> Vec<String> {
        self.lib.backgrounds.iter().map(|b| b.0.clone()).collect()
    }

    pub fn default_background(&self) -> String {
        self.lib.default_background.clone()
    }
}

// ------------------------------------------------------------------ the cast

struct CastState {
    names: Vec<String>,
    looks: HashMap<String, String>,
    self_look: String,
    self_nicks: HashSet<String>,
}

/// Which character every nick appears as; shared by all channels.
#[derive(uniffi::Object)]
pub struct Cast {
    st: Mutex<CastState>,
}

#[uniffi::export]
impl Cast {
    #[uniffi::constructor]
    pub fn new(names: Vec<String>, self_look: Option<String>) -> Arc<Self> {
        let self_look = self_look
            .or_else(|| names.first().cloned())
            .unwrap_or_default();
        Arc::new(Cast {
            st: Mutex::new(CastState {
                names,
                looks: HashMap::new(),
                self_look,
                self_nicks: HashSet::new(),
            }),
        })
    }

    pub fn is_self(&self, nick: String) -> bool {
        self.st().self_nicks.contains(&nick.to_lowercase())
    }

    pub fn add_self_nick(&self, nick: String) {
        self.st().self_nicks.insert(nick.to_lowercase());
    }

    pub fn self_look(&self) -> String {
        self.st().self_look.clone()
    }

    pub fn set_self_look(&self, look: String) {
        self.st().self_look = look;
    }

    /// The character nick appears as (one is picked, and kept, the first time).
    pub fn look_for(&self, nick: String) -> String {
        let mut st = self.st();
        let k = nick.to_lowercase();
        if st.self_nicks.contains(&k) {
            return st.self_look.clone();
        }
        if let Some(l) = st.looks.get(&k) {
            return l.clone();
        }
        let mut h: u32 = 2166136261;
        for c in k.bytes() {
            h = (h ^ c as u32).wrapping_mul(16777619);
        }
        let n = st.names.len();
        let mut used: HashMap<&str, usize> = HashMap::new();
        for v in st.looks.values() {
            *used.entry(v.as_str()).or_default() += 1;
        }
        let mut best: Option<&str> = None;
        for i in 0..n {
            let c = st.names[(h as usize + i) % n].as_str();
            if c == st.self_look && n > 1 {
                continue;
            }
            let u = |x: &str| used.get(x).copied().unwrap_or(0);
            if best.is_none_or(|b| u(c) < u(b)) {
                best = Some(c);
            }
        }
        let best = best.unwrap_or("").to_string();
        st.looks.insert(k, best.clone());
        best
    }

    /// nick wants to look like name: the name, or None if there is no such character.
    pub fn set_look(&self, nick: String, name: String) -> Option<String> {
        let mut st = self.st();
        let name = name.to_lowercase();
        if !st.names.contains(&name) {
            return None;
        }
        let k = nick.to_lowercase();
        if st.self_nicks.contains(&k) {
            st.self_look = name.clone();
        } else {
            st.looks.insert(k, name.clone());
        }
        Some(name)
    }

    pub fn rename(&self, old: String, new: String) {
        let mut st = self.st();
        let (o, n) = (old.to_lowercase(), new.to_lowercase());
        if let Some(l) = st.looks.remove(&o) {
            st.looks.insert(n.clone(), l);
        }
        if st.self_nicks.remove(&o) {
            st.self_nicks.insert(n);
        }
    }
}

impl Cast {
    fn st(&self) -> std::sync::MutexGuard<'_, CastState> {
        self.st.lock().unwrap_or_else(|e| e.into_inner())
    }
}

// ------------------------------------------------------------------ the comic of one channel

/// What the app hears from a comic.
#[uniffi::export(with_foreign)]
pub trait ComicListener: Send + Sync {
    /// A panel was added (new) or changed.
    fn on_panel(&self, panel: Panel, new: bool);
    /// Whether nick is in the channel (for "nick: ..." pointing at someone).
    fn is_member(&self, nick: String) -> bool;
}

pub const MAX_PANELS: usize = 600;

struct State {
    panels: Vec<Panel>,
    seq: u64,
    fonts: Arc<Fonts>,
    extra: bool,
    lang: Lang,
    /// the message being placed: (msgid, quote) for its balloons
    tag: Option<(String, String)>,
    /// msgid -> the text its balloons say now
    said: HashMap<String, String>,
}

#[derive(uniffi::Object)]
pub struct Comic {
    cast: Arc<Cast>,
    art: Arc<ArtLibrary>,
    listener: Arc<dyn ComicListener>,
    st: Mutex<State>,
}

fn placeholder() -> &'static Regex {
    static R: std::sync::OnceLock<Regex> = std::sync::OnceLock::new();
    R.get_or_init(|| Regex::new("\x00\\d+\x00").unwrap())
}

#[uniffi::export]
impl Comic {
    #[uniffi::constructor]
    pub fn new(
        cast: Arc<Cast>,
        art: Arc<ArtLibrary>,
        font: String,
        size: f64,
        extra_rules: bool,
        listener: Arc<dyn ComicListener>,
    ) -> Arc<Self> {
        Arc::new(Comic {
            cast,
            art,
            listener,
            st: Mutex::new(State {
                panels: Vec::new(),
                seq: 0,
                fonts: Arc::new(Fonts::family(&font, size)),
                extra: extra_rules,
                lang: Lang::Nl,
                tag: None,
                said: HashMap::new(),
            }),
        })
    }

    pub fn panels(&self) -> Vec<Panel> {
        self.st().panels.clone()
    }

    pub fn set_extra_rules(&self, on: bool) {
        self.st().extra = on;
    }

    /// The lettering changed (measured anew from the next line on).
    pub fn set_font(&self, font: String, size: f64) {
        self.st().fonts = Arc::new(Fonts::family(&font, size));
    }

    pub fn clear(&self) {
        self.st().panels.clear();
    }

    /// Someone's look changed: the newest panel with it.
    pub fn relook(&self, nick: String, look: String) {
        let mut st = self.st();
        let Some(p) = st.panels.last_mut() else {
            return;
        };
        let mut hit = false;
        for a in p.actors.iter_mut() {
            if a.nick.to_lowercase() == nick.to_lowercase() {
                a.look = look.clone();
                hit = true;
            }
        }
        if hit {
            p.rev += 1;
            let p = p.clone();
            drop(st);
            self.listener.on_panel(p, false);
        }
    }

    pub fn rename(&self, old: String, new: String) {
        let mut st = self.st();
        if let Some(p) = st.panels.last_mut() {
            for a in p.actors.iter_mut() {
                if a.nick.to_lowercase() == old.to_lowercase() {
                    a.nick = new.clone();
                }
            }
        }
    }

    /// A shared picture: a panel of its own.
    pub fn image(&self, nick: String, url: String, when: f64) {
        let mut st = self.st();
        let p = st.new_panel(when);
        p.kind = "image".into();
        p.establishing = false;
        p.url = url;
        p.nick = nick;
        self.changed(st, true);
    }

    /// The channel's title panel: its name, and who is in it.
    pub fn title(&self, channel: String, nicks: Vec<String>, when: f64) {
        let mut st = self.st();
        let stars = nicks
            .iter()
            .take(g::MAX_STARS)
            .map(|n| Star {
                nick: n.clone(),
                look: self.cast.look_for(n.clone()),
            })
            .collect();
        let p = st.new_panel(when);
        p.kind = "title".into();
        p.establishing = false;
        p.title = channel;
        p.stars = stars;
        self.changed(st, true);
    }

    /// Someone says something (action: /me; hl: it mentions you).
    pub fn say(&self, nick: String, raw: String, action: bool, when: f64, hl: bool) {
        self.say_line(
            nick,
            raw,
            action,
            when,
            hl,
            String::new(),
            String::new(),
            String::new(),
        );
    }

    /// say, for a message with an id (msgid) that may change later (update), answering
    /// reply_to (a nick: the speaker turns to them) with quote (shown small above it).
    #[allow(clippy::too_many_arguments)]
    pub fn say_line(
        &self,
        nick: String,
        raw: String,
        action: bool,
        when: f64,
        hl: bool,
        msgid: String,
        reply_to: String,
        quote: String,
    ) {
        if !msgid.is_empty() {
            let mut st = self.st();
            st.said.insert(msgid.clone(), raw.clone());
            st.tag = Some((msgid, quote));
        }
        self.say_text(nick, raw, action, when, hl, &reply_to);
        self.st().tag = None;
    }

    /// A message changed: new text (edited), deleted, other reactions, the message it
    /// answers came in (quote), or replies in its thread; its balloons are drawn again
    /// (on_panel, not new).
    #[allow(clippy::too_many_arguments)]
    pub fn update(
        &self,
        msgid: String,
        raw: String,
        edited: bool,
        deleted: bool,
        reactions: Vec<String>,
        quote: String,
        thread: Option<Link>,
    ) {
        if msgid.is_empty() {
            return;
        }
        let mut st = self.st();
        let at: Vec<(usize, usize)> = st
            .panels
            .iter()
            .enumerate()
            .flat_map(|(pi, p)| {
                p.balloons
                    .iter()
                    .enumerate()
                    .filter(|(_, b)| b.msgid == msgid)
                    .map(move |(bi, _)| (pi, bi))
            })
            .collect();
        let Some(&(p0, b0)) = at.first() else {
            return;
        };
        let new_text = st.said.get(&msgid) != Some(&raw);
        let mut touched: Vec<usize> = Vec::new();
        if deleted {
            for &(pi, bi) in &at {
                let b = &mut st.panels[pi].balloons[bi];
                if !b.deleted {
                    b.deleted = true;
                    b.edited = false;
                    b.links.clear();
                    b.reactions.clear();
                    for l in b.lines.iter_mut() {
                        l.clear();
                    }
                    touched.push(pi);
                }
            }
        } else {
            if new_text && !raw.is_empty() {
                // the new text in the first balloon, the rest of the message's balloons go
                let kind = st.panels[p0].balloons[b0].kind.clone();
                let actor = st.panels[p0].balloons[b0].actor;
                let nick = usize::try_from(actor)
                    .ok()
                    .and_then(|a| st.panels[p0].actors.get(a))
                    .map(|a| a.nick.clone())
                    .unwrap_or_default();
                let (lines, w, links) = self.letter_text(&st, &nick, &raw, &kind);
                if !lines.is_empty() {
                    let b = &mut st.panels[p0].balloons[b0];
                    b.lines = lines;
                    b.w = w;
                    b.links = links;
                    for &(pi, bi) in at[1..].iter().rev() {
                        st.panels[pi].balloons.remove(bi);
                        touched.push(pi);
                    }
                }
                st.said.insert(msgid.clone(), raw);
            }
            for &(pi, bi) in &at {
                if let Some(b) = st.panels[pi].balloons.get_mut(bi)
                    && b.msgid == msgid
                    && b.edited != edited
                {
                    b.edited = edited;
                }
            }
            // the reactions on the message's last balloon
            let (pl, bl) = *at.last().unwrap_or(&(p0, b0));
            let (pl, bl) = if st.panels[pl]
                .balloons
                .get(bl)
                .is_some_and(|b| b.msgid == msgid)
            {
                (pl, bl)
            } else {
                (p0, b0)
            };
            st.panels[pl].balloons[bl].reactions = reactions;
            st.panels[pl].balloons[bl].thread = thread;
            if !quote.is_empty() {
                st.panels[p0].balloons[b0].quote = quote;
            }
            touched.push(p0);
            touched.push(pl);
        }
        touched.sort_unstable();
        touched.dedup();
        let mut out = Vec::new();
        for pi in touched {
            let p = &mut st.panels[pi];
            p.rev += 1;
            out.push(p.clone());
        }
        drop(st);
        for p in out {
            self.listener.on_panel(p, false);
        }
    }

    /// Something happens (a join, a topic): a caption.
    pub fn event(&self, text: String, when: f64) {
        let t = text::clean(&text).to_uppercase();
        if t.is_empty() {
            return;
        }
        let mut st = self.st();
        let fonts = st.fonts.clone();
        let style = &fonts.balloon;
        st.lang = hyph::guess_lang(&t);
        let mut wr = Wrapper::new(style, st.lang);
        let max_w = g::PW - 2.0 * g::BORDER - 12.0;
        let mut lines = wr.wrap_at(&t, max_w);
        if lines.len() > g::MAX_LINES {
            lines.truncate(g::MAX_LINES);
            let mut last: Vec<char> = lines[g::MAX_LINES - 1].chars().collect();
            while !last.is_empty() && style.width(&(last.iter().collect::<String>() + "…")) > max_w
            {
                last.pop();
            }
            lines[g::MAX_LINES - 1] = last.iter().collect::<String>() + "…";
        }
        let widest = wr.widest(&lines);
        let lay = Layout {
            fonts: &fonts,
            lib: &self.art.lib,
        };
        let usable = st
            .panels
            .last()
            .filter(|p| p.kind != "title" && p.kind != "image")
            .cloned();
        if let Some(p) = usable {
            if let Some(last) = p.balloons.last()
                && last.kind == "caption"
                && last.lines.len() + lines.len() <= g::MAX_LINES
            {
                let mut tmp = p.clone();
                let tl = tmp.balloons.last_mut().unwrap();
                tl.lines.extend(lines.iter().cloned());
                tl.w = tl.w.max(widest);
                if lay.fits(&tmp) {
                    *st.panels.last_mut().unwrap() = tmp;
                    self.changed(st, false);
                    return;
                }
            }
            if p.balloons.len() < g::MAX_BALLOONS {
                let mut tmp = p.clone();
                tmp.balloons.push(Balloon::new(
                    "caption",
                    -1,
                    lines.clone(),
                    widest,
                    Vec::new(),
                    false,
                ));
                if lay.fits(&tmp) {
                    *st.panels.last_mut().unwrap() = tmp;
                    self.changed(st, false);
                    return;
                }
            }
        }
        let p = st.new_panel(when);
        p.balloons.push(Balloon::new(
            "caption",
            -1,
            lines,
            widest,
            Vec::new(),
            false,
        ));
        self.changed(st, true);
    }
}

impl State {
    fn new_panel(&mut self, when: f64) -> &mut Panel {
        let establishing = self.panels.last().is_none_or(|p| p.kind == "title");
        self.seq += 1;
        let mut p = Panel::new(self.seq, when);
        p.establishing = establishing;
        self.panels.push(p);
        if self.panels.len() > MAX_PANELS {
            self.panels.remove(0);
        }
        self.panels.last_mut().unwrap()
    }
}

impl Comic {
    /// The lettering of a changed message: its lines, the widest, its links.
    fn letter_text(
        &self,
        st: &State,
        nick: &str,
        raw: &str,
        kind: &str,
    ) -> (Vec<String>, f64, Vec<Link>) {
        let cleaned = text::clean(raw);
        let (t, _) = text::strip_cc_prefix(&cleaned);
        let found = text::find_urls(t);
        let mut t = t.to_string();
        for (i, (a, b, _)) in found.iter().enumerate().rev() {
            t = format!("{}\x00{i}\x00{}", &t[..*a], &t[*b..]);
        }
        if kind == "action" {
            t = format!("{nick} {t}");
        }
        let mut t = t.to_uppercase();
        let mut links = Vec::new();
        for (i, (_, _, url)) in found.iter().enumerate() {
            let label = text::link_label(url);
            t = t.replacen(&format!("\x00{i}\x00"), &label, 1);
            links.push(Link {
                label,
                url: url.clone(),
            });
        }
        let t = t.split_whitespace().collect::<Vec<_>>().join(" ");
        if t.is_empty() {
            return (Vec::new(), 0.0, Vec::new());
        }
        let fonts = st.fonts.clone();
        let style = fonts.for_kind(kind);
        let max_w = if kind == "action" {
            g::PW - 2.0 * g::BORDER - 12.0
        } else {
            g::TEXT_MAX_W
        };
        let mut wr = Wrapper::new(style, hyph::guess_lang(&t));
        wr.keep = links.iter().map(|l| l.label.clone()).collect();
        let mut lines = wr.wrap(&t, max_w);
        if lines.len() > g::MAX_LINES {
            lines.truncate(g::MAX_LINES);
            if let Some(last) = lines.last_mut() {
                last.push('…');
            }
        }
        let w = wr.widest(&lines);
        (lines, w, links)
    }

    fn say_text(
        &self,
        nick: String,
        raw: String,
        action: bool,
        when: f64,
        hl: bool,
        reply_to: &str,
    ) {
        let cleaned = text::clean(&raw);
        let (t, mode) = text::strip_cc_prefix(&cleaned);
        if t.is_empty() {
            return;
        }
        // links are lettered as short labels: kept out of the capitals and the rules
        let found = text::find_urls(t);
        let mut t = t.to_string();
        for (i, (a, b, _)) in found.iter().enumerate().rev() {
            t = format!("{}\x00{i}\x00{}", &t[..*a], &t[*b..]);
        }
        let mut st = self.st();
        let extra = st.extra;
        let listener = self.listener.clone();
        let is_member = move |n: &str| listener.is_member(n.to_string());
        // an answer: as if said to the one answered ("bob: ..."), the speaker turns to them
        let plain = placeholder().replace_all(&t, " ").to_string();
        let addressed = if reply_to.is_empty() || reply_to == nick {
            plain
        } else {
            format!("{reply_to}: {plain}")
        };
        let mut m = text::analyze(&addressed, &nick, &is_member, extra);
        m.hl = hl;
        let mut action = action;
        match mode {
            Some(2) => m.kind = "whisper",
            Some(3) => m.kind = "think",
            Some(4) => m.kind = "shout",
            Some(5) => action = true,
            _ => {}
        }
        if action {
            m.kind = "action";
            t = format!("{nick} {t}");
        } else if m.kind == "think" && mode != Some(3) {
            let c: Vec<char> = t.chars().collect();
            t = c[1..c.len() - 1]
                .iter()
                .collect::<String>()
                .trim()
                .to_string();
        }
        let mut t = t.to_uppercase(); // Comic Chat letters every balloon in capitals
        st.lang = hyph::guess_lang(&placeholder().replace_all(&t, " "));
        let mut links = Vec::new();
        for (i, (_, _, url)) in found.iter().enumerate() {
            let label = text::link_label(url);
            t = t.replacen(&format!("\x00{i}\x00"), &label, 1);
            links.push(Link {
                label,
                url: url.clone(),
            });
        }
        let t = t.split_whitespace().collect::<Vec<_>>().join(" ");
        if t.is_empty() {
            return;
        }
        let fonts = st.fonts.clone();
        let style = fonts.for_kind(m.kind);
        let max_w = if m.kind == "action" {
            g::PW - 2.0 * g::BORDER - 12.0
        } else {
            g::TEXT_MAX_W
        };
        let mut wr = Wrapper::new(style, st.lang);
        wr.keep = links.iter().map(|l| l.label.clone()).collect();
        let lines = wr.wrap(&t, max_w);
        for chunk in lines.chunks(g::MAX_LINES) {
            let w = wr.widest(chunk);
            st = self.place(st, &nick, &m, chunk.to_vec(), w, when, &links);
        }
    }

    fn st(&self) -> std::sync::MutexGuard<'_, State> {
        self.st.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The newest panel changed: tell the app (after letting go of the state).
    fn changed(&self, mut st: std::sync::MutexGuard<'_, State>, new: bool) {
        let p = st.panels.last_mut().unwrap();
        p.rev += 1;
        let p = p.clone();
        drop(st);
        self.listener.on_panel(p, new);
    }

    fn actor(&self, nick: &str) -> Actor {
        Actor {
            nick: nick.to_string(),
            look: self.cast.look_for(nick.to_string()),
            emo: "neutral".into(),
            gest: "none".into(),
            gest_first: false,
            spoke: false,
        }
    }

    fn find(p: &Panel, nick: &str) -> Option<usize> {
        let n = nick.to_lowercase();
        p.actors.iter().position(|a| a.nick.to_lowercase() == n)
    }

    /// The place for nick in p: theirs, a free one, or a listener's.
    fn slot(&self, p: &mut Panel, nick: &str) -> Option<usize> {
        if let Some(a) = Self::find(p, nick) {
            return Some(a);
        }
        if p.actors.len() < g::MAX_ACTORS {
            p.actors.push(self.actor(nick));
            return Some(p.actors.len() - 1);
        }
        let listener = p.actors.iter().rposition(|a| !a.spoke)?;
        p.actors[listener] = self.actor(nick);
        Some(listener)
    }

    fn put(
        p: &mut Panel,
        a: usize,
        m: &Mood,
        lines: Vec<String>,
        w: f64,
        links: &[Link],
        tag: Option<&(String, String)>,
    ) {
        let ac = &mut p.actors[a];
        ac.emo = m.emo.into();
        ac.gest = m.gest.into();
        ac.gest_first = m.gest_first;
        ac.spoke = true;
        p.last_speaker = a as i32;
        let links = links
            .iter()
            .filter(|l| lines.iter().any(|t| t.contains(&l.label)))
            .cloned()
            .collect();
        let mut b = Balloon::new(m.kind, a as i32, lines, w, links, m.hl);
        if let Some((msgid, quote)) = tag {
            b.msgid = msgid.clone();
            b.quote = quote.clone();
        }
        p.balloons.push(b);
    }

    #[allow(clippy::too_many_arguments)]
    fn place<'a>(
        &'a self,
        mut st: std::sync::MutexGuard<'a, State>,
        nick: &str,
        m: &Mood,
        chunk: Vec<String>,
        w: f64,
        when: f64,
        links: &[Link],
    ) -> std::sync::MutexGuard<'a, State> {
        let tag = st.tag.clone();
        let fonts = st.fonts.clone();
        let lay = Layout {
            fonts: &fonts,
            lib: &self.art.lib,
        };
        let style = fonts.for_kind(m.kind);
        let current = st
            .panels
            .last()
            .filter(|p| p.kind != "title" && p.kind != "image")
            .cloned();
        if let Some(p) = current
            && p.balloons.len() < g::MAX_BALLOONS
        {
            let a = Self::find(&p, nick);
            let fresh = a.is_some_and(|a| p.actors[a].spoke && p.last_speaker != a as i32);
            if !fresh {
                let flat = chunk.join(" ");
                let mut wr = Wrapper::new(style, st.lang);
                wr.keep = links.iter().map(|l| l.label.clone()).collect();
                for wi in 0..9usize {
                    let (mut lines, mut tw) = (chunk.clone(), w);
                    if wi > 0 {
                        let width =
                            [0.0, 110.0, 90.0, 72.0, 56.0][1 + (wi - 1) % 4] * g::PW / 156.0;
                        if width >= w {
                            continue;
                        }
                        wr.fill = wi >= 5;
                        lines = wr.wrap_at(&flat, width);
                        wr.fill = false;
                        if wr.hard_broke || wr.hyphens > 1 || lines.len() > g::MAX_LINES {
                            continue;
                        }
                        tw = wr.widest(&lines);
                    }
                    let mut tmp = p.clone();
                    let Some(ta) = self.slot(&mut tmp, nick) else {
                        break;
                    };
                    Self::put(&mut tmp, ta, m, lines, tw, links, tag.as_ref());
                    if lay.fits(&tmp) {
                        *st.panels.last_mut().unwrap() = tmp;
                        self.changed(st, false);
                        return self.st();
                    }
                }
            }
        }
        let actor = self.actor(nick);
        let p = st.new_panel(when);
        p.actors = vec![actor];
        Self::put(p, 0, m, chunk, w, links, tag.as_ref());
        self.changed(st, true);
        self.st()
    }
}
