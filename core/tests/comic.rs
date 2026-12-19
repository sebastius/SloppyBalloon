//! The comic engine: lines into panels.

use std::sync::{Arc, Mutex};

use balloon_core::comic::engine::{ArtLibrary, Cast, Comic, ComicListener, Panel};

#[derive(Default)]
struct Heard(Mutex<Vec<(u64, bool)>>);

impl ComicListener for Heard {
    fn on_panel(&self, panel: Panel, new: bool) {
        self.0.lock().unwrap().push((panel.seq, new));
    }
    fn is_member(&self, nick: String) -> bool {
        ["alice", "bob"].contains(&nick.as_str())
    }
}

fn comic() -> (Arc<Comic>, Arc<Heard>) {
    let art = ArtLibrary::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../balloon/data/art").into());
    assert!(art.names().len() > 10);
    let cast = Cast::new(art.names(), None);
    cast.add_self_nick("me".into());
    let heard = Arc::new(Heard::default());
    (
        Comic::new(cast, art, "Comic Relief".into(), 11.0, true, heard.clone()),
        heard,
    )
}

#[test]
fn a_conversation() {
    let (c, heard) = comic();
    c.title(
        "#test".into(),
        vec!["me".into(), "alice".into(), "bob".into()],
        0.0,
    );
    c.say(
        "alice".into(),
        "hello everyone :)".into(),
        false,
        1.0,
        false,
    );
    c.say(
        "bob".into(),
        "alice: hi! how are you?".into(),
        false,
        2.0,
        true,
    );
    c.say("alice".into(), "fine, thanks".into(), false, 3.0, false);
    c.event("carol joined".into(), 4.0);
    c.say(
        "me".into(),
        "waves at https://example.org/page".into(),
        true,
        5.0,
        false,
    );
    let p = c.panels();
    assert_eq!(p[0].kind, "title");
    assert_eq!(p[0].stars.len(), 3);
    // alice and bob share a panel; alice again after bob starts a new one (the flow)
    assert_eq!(
        p[1].actors
            .iter()
            .map(|a| a.nick.as_str())
            .collect::<Vec<_>>(),
        ["alice", "bob"]
    );
    assert!(p[1].establishing);
    let b = &p[1].balloons;
    assert_eq!(
        (b[0].lines[0].as_str(), b[0].kind.as_str()),
        ("HELLO EVERYONE :)", "say")
    );
    assert_eq!(p[1].actors[0].emo, "happy");
    assert!(b[1].hl);
    assert_eq!(p[2].actors[0].nick, "alice");
    // the join is a caption in that panel; the action a box with the link as a label
    assert!(p.iter().any(|q| {
        q.balloons
            .iter()
            .any(|x| x.kind == "caption" && x.lines == ["CAROL JOINED"])
    }));
    let act = p
        .iter()
        .flat_map(|q| q.balloons.iter())
        .find(|x| x.kind == "action")
        .unwrap();
    assert_eq!(act.lines.join(" "), "ME WAVES AT example.org/…");
    assert_eq!(act.links[0].url, "https://example.org/page");
    // every change was heard, the newest panel last
    let h = heard.0.lock().unwrap();
    assert_eq!(h.first(), Some(&(1, true)));
    assert_eq!(h.last().unwrap().0, p.last().unwrap().seq);
}

#[test]
fn long_lines_and_many_panels() {
    let (c, _) = comic();
    let long = "wetenschapsgeschiedenis ".repeat(40);
    c.say("bob".into(), long, false, 0.0, false);
    let p = c.panels();
    assert!(p.len() >= 2, "a long line goes over panels");
    assert!(
        p.iter()
            .all(|q| q.balloons.iter().all(|b| b.lines.len() <= 7))
    );
    for i in 0..1500 {
        c.say(
            if i % 2 == 0 { "alice" } else { "bob" }.into(),
            format!("line {i}"),
            false,
            i as f64,
            false,
        );
    }
    assert_eq!(c.panels().len(), 600);
    c.clear();
    assert!(c.panels().is_empty());
}

#[test]
fn drawing() {
    use balloon_core::comic::draw::{ComicRenderer, ComicTheme, ComicWords};
    let art = ArtLibrary::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../balloon/data/art").into());
    let (c, _) = comic();
    c.title("#test".into(), vec!["alice".into(), "bob".into()], 0.0);
    c.say(
        "alice".into(),
        "hello bob, look: https://example.org/page".into(),
        false,
        0.0,
        false,
    );
    c.say("bob".into(), "HI ALICE :)".into(), false, 0.0, false);
    let words = ComicWords {
        starring: "Starring".into(),
        shares: "{nick} shares:".into(),
        loading: "Loading…".into(),
        no_picture: "No picture".into(),
    };
    for invert in [false, true] {
        let theme = if invert {
            ComicTheme {
                ink: vec![0.9, 0.9, 0.9],
                paper: vec![0.1, 0.1, 0.1],
                tag: vec![0.6; 3],
                invert,
            }
        } else {
            ComicTheme {
                ink: vec![0.0; 3],
                paper: vec![1.0; 3],
                tag: vec![0.35; 3],
                invert,
            }
        };
        let r = ComicRenderer::new(
            art.clone(),
            "Comic Relief".into(),
            11.0,
            theme,
            None,
            true,
            words.clone(),
        );
        let panels = c.panels();
        assert_eq!(panels.len(), 2);
        for p in &panels {
            let d = r.panel(p.clone(), 300, 300, None, false).unwrap();
            assert_eq!((d.width, d.height, d.bgra.len()), (300, 300, 300 * 300 * 4));
            // the frame is ink, all round
            let px = |x: usize, y: usize| &d.bgra[(y * 300 + x) * 4..(y * 300 + x) * 4 + 4];
            let ink = if invert { 230 } else { 0 };
            for (x, y) in [(0, 0), (299, 150), (150, 299)]
                .into_iter()
                .filter(|_| p.kind != "title")
            {
                assert!(
                    px(x, y)[..3].iter().all(|&v| (v as i32 - ink).abs() < 3),
                    "{:?}",
                    px(x, y)
                );
            }
            // and there is something in it: more than a few colours
            let mut seen: Vec<&[u8]> = d.bgra.chunks(4).collect();
            seen.sort();
            seen.dedup();
            assert!(seen.len() > 50, "{} colours", seen.len());
        }
        // the link in alice's balloon can be clicked
        let d = r.panel(panels[1].clone(), 252, 252, None, false).unwrap();
        assert_eq!(d.links.len(), 1);
        assert_eq!(d.links[0].url, "https://example.org/page");
        let p = r.portrait("anna".into(), 48, 48, 2.0).unwrap();
        assert_eq!(p.bgra.len(), 48 * 48 * 4);
    }
}
