//! Matrix against the test setup's servers (testenv/up.sh): log in as tester, see the rooms
//! and the bots' lines, say something, edit it, react to it, delete it.
//!
//!   cargo test --test matrix -- --ignored --nocapture

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use balloon_core::matrix::{MatrixAccount, MatrixConfig, MatrixEvent, MatrixListener};
use balloon_core::model::{BufferKind, ModelEvent, ModelListener, NetStatus, Session};

#[derive(Default)]
struct Heard {
    model: Mutex<Vec<ModelEvent>>,
    account: Mutex<Vec<MatrixEvent>>,
}

impl ModelListener for Heard {
    fn on_model(&self, event: ModelEvent) {
        self.model.lock().unwrap().push(event);
    }
}

impl MatrixListener for Heard {
    fn on_event(&self, event: MatrixEvent) {
        self.account.lock().unwrap().push(event);
    }
}

fn wait(what: &str, secs: u64, mut f: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(secs);
    while Instant::now() < end {
        if f() {
            return;
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    panic!("waited in vain for {what}");
}

fn server(url: &str) {
    let heard = Arc::new(Heard::default());
    let session = Session::new(heard.clone());
    let store = std::env::temp_dir().join(format!(
        "balloon-matrix-test-{}-{}",
        std::process::id(),
        url.rsplit(':').next().unwrap()
    ));
    let account = MatrixAccount::new(
        session.clone(),
        MatrixConfig {
            homeserver: url.into(),
            name: "test".into(),
            user: "tester".into(),
            password: "tester".into(),
            session: String::new(),
            store_dir: store.to_string_lossy().into(),
            store_passphrase: "test".into(),
            device_name: "balloon test".into(),
        },
        heard.clone(),
    );
    account.connect();
    let net = account.network();
    wait("logging in", 60, || {
        heard
            .account
            .lock()
            .unwrap()
            .iter()
            .any(|e| matches!(e, MatrixEvent::Session { .. }))
    });
    wait("connected", 60, || {
        session
            .networks()
            .iter()
            .any(|n| n.id == net && n.status == NetStatus::Connected)
    });
    // the rooms of the bots' space, and the conversation with alice
    let test = {
        let mut found = None;
        wait("#test", 60, || {
            found = session
                .buffers(net)
                .into_iter()
                .find(|b| b.title == "test" && b.kind == BufferKind::Channel);
            found.is_some()
        });
        found.unwrap()
    };
    println!("{url}: #test is {} in group {:?}", test.name, test.group);
    assert_eq!(test.group, "Balloon Test");
    assert!(
        session
            .buffers(net)
            .iter()
            .any(|b| b.kind == BufferKind::Query && b.group == "people")
    );
    wait("history in #test", 60, || {
        session
            .lines(test.id, 100)
            .iter()
            .any(|l| !l.nick.is_empty())
    });
    wait("members of #test", 60, || {
        session.members(test.id).len() >= 7
    });

    // say something, then edit, react and delete
    let text = format!("hello from the test {}", std::process::id());
    account.say(test.id, text.clone(), false);
    let mut mine = None;
    wait("our line, sent", 30, || {
        mine = session
            .lines(test.id, 500)
            .into_iter()
            .find(|l| l.own && l.text == text && !l.msgid.is_empty());
        mine.is_some()
    });
    let mine = mine.unwrap();
    account.edit(test.id, mine.msgid.clone(), format!("{text}, edited"));
    account.react(test.id, mine.msgid.clone(), "🎈".into());
    wait("the edit and the reaction", 30, || {
        session.lines(test.id, 500).iter().any(|l| {
            l.id == mine.id
                && l.edited
                && l.text.ends_with(", edited")
                && l.reactions.iter().any(|r| r.key == "🎈" && r.own)
        })
    });
    account.delete(test.id, mine.msgid.clone());
    wait("the deletion", 30, || {
        session
            .lines(test.id, 500)
            .iter()
            .any(|l| l.id == mine.id && l.deleted && l.text.is_empty())
    });
    let changed = heard
        .model
        .lock()
        .unwrap()
        .iter()
        .filter(|e| matches!(e, ModelEvent::LineChanged { .. }))
        .count();
    let replies = session
        .lines(test.id, 500)
        .iter()
        .filter(|l| l.reply.is_some())
        .count();
    println!("{url}: ok; {changed} line changes, {replies} replies in #test");
    account.disconnect();
    let _ = std::fs::remove_dir_all(store);
}

#[test]
#[ignore = "needs testenv/up.sh"]
fn continuwuity() {
    server("http://127.0.0.1:18448");
}

#[test]
#[ignore = "needs testenv/up.sh"]
fn synapse() {
    server("http://127.0.0.1:18008");
}
