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

/// Give a bot a character in its profile (on Continuwuity, where the bots log in with a
/// password).
fn bot_character(url: &str, bot: &str, character: &str) {
    let curl = |args: &[&str]| -> serde_json::Value {
        let out = std::process::Command::new("curl")
            .arg("-s")
            .args(args)
            .output()
            .expect("curl");
        serde_json::from_slice(&out.stdout).unwrap_or_default()
    };
    let login = curl(&[
        "-XPOST",
        &format!("{url}/_matrix/client/v3/login"),
        "-d",
        &serde_json::json!({
            "type": "m.login.password",
            "identifier": {"type": "m.id.user", "user": bot},
            "password": "botpassword",
        })
        .to_string(),
    ]);
    let token = login["access_token"].as_str().expect("a token").to_string();
    let user = login["user_id"].as_str().expect("a user").to_string();
    let auth = format!("Authorization: Bearer {token}");
    let field = "io.github.sebastius.balloon.character";
    curl(&[
        "-XPUT",
        "-H",
        &auth,
        &format!("{url}/_matrix/client/v3/profile/{user}/{field}"),
        "-d",
        &serde_json::json!({ field: character }).to_string(),
    ]);
    curl(&[
        "-XPOST",
        "-H",
        &auth,
        &format!("{url}/_matrix/client/v3/logout"),
    ]);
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
    // a thread of the bots': in a buffer of its own, where we answer too
    let mut root = None;
    wait("a message with a thread", 60, || {
        root = session
            .lines(test.id, 500)
            .into_iter()
            .find(|l| l.thread_replies > 0 && !l.msgid.is_empty());
        root.is_some()
    });
    let root = root.unwrap();
    let thread = account
        .open_thread(test.id, root.msgid.clone())
        .expect("a thread buffer");
    assert_eq!(
        account.open_thread(test.id, root.msgid.clone()),
        Some(thread)
    );
    wait("the thread's lines", 60, || {
        session
            .lines(thread, 100)
            .iter()
            .filter(|l| !l.nick.is_empty())
            .count()
            >= 2
    });
    let info = session
        .buffers(net)
        .into_iter()
        .find(|b| b.id == thread)
        .unwrap();
    println!("{url}: thread {:?} in {:?}", info.title, info.group);
    assert!(info.title.starts_with("🧵"));
    let answer = format!("in the thread {}", std::process::id());
    account.say(thread, answer.clone(), false);
    wait("our answer in the thread", 30, || {
        session
            .lines(thread, 200)
            .iter()
            .any(|l| l.own && l.text == answer && !l.msgid.is_empty())
    });
    assert!(
        !session.lines(test.id, 500).iter().any(|l| l.text == answer),
        "a thread's answers stay out of the room"
    );
    account.input(thread, "/close".into());
    wait("the thread closed", 30, || {
        !session.buffers(net).iter().any(|b| b.id == thread)
    });

    // our character in our profile
    account.set_character("tux".into());
    let mut saved = None;
    wait("the character saved (or not)", 30, || {
        saved = heard.account.lock().unwrap().iter().find_map(|e| match e {
            MatrixEvent::CharacterSaved { saved } => Some(*saved),
            _ => None,
        });
        saved.is_some()
    });
    println!("{url}: character in the profile: {}", saved.unwrap());
    let appears: Vec<(String, String)> = heard
        .account
        .lock()
        .unwrap()
        .iter()
        .filter_map(|e| match e {
            MatrixEvent::Appears {
                nick, character, ..
            } => Some((nick.clone(), character.clone())),
            _ => None,
        })
        .collect();
    println!("{url}: appearing as: {appears:?}");
    if url.ends_with(":18448") {
        assert!(
            appears
                .iter()
                .any(|(n, c)| n.starts_with("Alice") && c == "anna")
        );
    }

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
    bot_character("http://127.0.0.1:18448", "alice", "anna");
    server("http://127.0.0.1:18448");
}

#[test]
#[ignore = "needs testenv/up.sh"]
fn synapse() {
    server("http://127.0.0.1:18008");
}

/// A new user on Continuwuity (with the test setup's registration token).
fn register(url: &str, user: &str, password: &str) {
    let post = |body: &serde_json::Value| -> serde_json::Value {
        let out = std::process::Command::new("curl")
            .args(["-s", "-XPOST", &format!("{url}/_matrix/client/v3/register")])
            .args([
                "-H",
                "Content-Type: application/json",
                "-d",
                &body.to_string(),
            ])
            .output()
            .expect("curl");
        serde_json::from_slice(&out.stdout).expect("a JSON answer")
    };
    let first = post(&serde_json::json!({"username": user, "password": password}));
    let session = first["session"]
        .as_str()
        .expect("a UIAA session")
        .to_string();
    let done = post(&serde_json::json!({
        "username": user,
        "password": password,
        "auth": {"type": "m.login.registration_token", "token": "balloontest", "session": session},
    }));
    assert!(done["user_id"].is_string(), "{done}");
}

/// One device of an account: its session and what it heard.
struct Device {
    account: Arc<MatrixAccount>,
    heard: Arc<Heard>,
    store: std::path::PathBuf,
}

impl Device {
    fn new(url: &str, user: &str, name: &str) -> Device {
        let heard = Arc::new(Heard::default());
        let session = Session::new(heard.clone());
        let store =
            std::env::temp_dir().join(format!("balloon-matrix-keys-{}-{name}", std::process::id()));
        let account = MatrixAccount::new(
            session,
            MatrixConfig {
                homeserver: url.into(),
                name: name.into(),
                user: user.into(),
                password: "secret-test".into(),
                session: String::new(),
                store_dir: store.to_string_lossy().into(),
                store_passphrase: "test".into(),
                device_name: name.into(),
            },
            heard.clone(),
        );
        account.connect();
        Device {
            account,
            heard,
            store,
        }
    }

    /// The first event f picks, waiting for it.
    fn wait_for<T>(&self, what: &str, mut f: impl FnMut(&MatrixEvent) -> Option<T>) -> T {
        let mut got = None;
        wait(what, 60, || {
            got = self.heard.account.lock().unwrap().iter().find_map(&mut f);
            got.is_some()
        });
        got.unwrap()
    }

    fn security(&self) -> (String, bool) {
        self.heard
            .account
            .lock()
            .unwrap()
            .iter()
            .rev()
            .find_map(|e| match e {
                MatrixEvent::Security { recovery, verified } => Some((recovery.clone(), *verified)),
                _ => None,
            })
            .unwrap_or_default()
    }

    fn verification(&self, state: &str) -> (String, Vec<String>) {
        self.wait_for(&format!("verification {state}"), |e| match e {
            MatrixEvent::Verification {
                flow,
                state: s,
                emojis,
                ..
            } if s == state => Some((flow.clone(), emojis.clone())),
            MatrixEvent::Verification {
                state: s, reason, ..
            } if s == "cancelled" => panic!("verification cancelled: {reason}"),
            _ => None,
        })
    }
}

/// The keys: one device sets up recovery, a second verifies itself with the first by
/// emojis, a third unlocks with the recovery key.
#[test]
#[ignore = "needs testenv/up.sh"]
fn keys() {
    let url = "http://127.0.0.1:18448";
    let user = format!("keys{}", std::process::id());
    register(url, &user, "secret-test");
    let first = Device::new(url, &user, "first");
    wait("the first device's keys", 60, || {
        first.security().0 == "disabled"
    });
    first.account.enable_recovery();
    let key = first.wait_for("the recovery key", |e| match e {
        MatrixEvent::RecoveryKey { key } => Some(key.clone()),
        _ => None,
    });
    wait("recovery set up", 60, || {
        first.security() == ("enabled".into(), true)
    });
    println!("recovery key: {} words", key.split_whitespace().count());

    let second = Device::new(url, &user, "second");
    wait("the second device's keys", 60, || {
        second.security() == ("incomplete".into(), false)
    });
    // the first device must know the second before it hears its request (it ignores
    // requests from devices it does not know): it learns of it with a sync or two
    std::thread::sleep(Duration::from_secs(8));
    second.account.verify_self();
    let (flow, _) = first.verification("requested");
    first.account.verify_accept(flow);
    let (f1, e1) = first.verification("emojis");
    let (f2, e2) = second.verification("emojis");
    assert_eq!(e1.len(), 7);
    assert_eq!(e1, e2, "both devices show the same emojis");
    first.account.verify_confirm(f1);
    second.account.verify_confirm(f2);
    first.verification("done");
    second.verification("done");
    wait("the second device verified", 60, || second.security().1);

    let third = Device::new(url, &user, "third");
    wait("the third device's keys", 60, || {
        third.security().0 == "incomplete"
    });
    third.account.recover(key);
    wait("unlocked with the key", 60, || {
        third.security() == ("enabled".into(), true)
    });
    for d in [first, second, third] {
        d.account.disconnect();
        let _ = std::fs::remove_dir_all(&d.store);
    }
}

/// Logging in in the browser (OAuth 2.0 with MAS, before Synapse): a script plays the
/// browser; then the session it gave logs in again without one.
#[test]
#[ignore = "needs testenv/up.sh"]
fn browser_login() {
    let url = "http://127.0.0.1:18008";
    let heard = Arc::new(Heard::default());
    let session = Session::new(heard.clone());
    let store = std::env::temp_dir().join(format!("balloon-matrix-oauth-{}", std::process::id()));
    let config = MatrixConfig {
        homeserver: url.into(),
        name: "browser".into(),
        user: String::new(),
        password: String::new(),
        session: String::new(),
        store_dir: store.to_string_lossy().into(),
        store_passphrase: "test".into(),
        device_name: "balloon browser test".into(),
    };
    let account = MatrixAccount::new(session.clone(), config.clone(), heard.clone());
    account.connect();
    let mut open = None;
    wait("a page to open", 60, || {
        open = heard.account.lock().unwrap().iter().find_map(|e| match e {
            MatrixEvent::OpenUrl { url } => Some(url.clone()),
            _ => None,
        });
        open.is_some()
    });
    let browser = std::process::Command::new("python3")
        .arg(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/mas_browser.py"))
        .args([open.unwrap().as_str(), "tester", "tester"])
        .output()
        .expect("python3");
    println!("{}", String::from_utf8_lossy(&browser.stdout));
    assert!(
        browser.status.success(),
        "{}",
        String::from_utf8_lossy(&browser.stderr)
    );
    let mut kept = None;
    wait("the session", 60, || {
        kept = heard.account.lock().unwrap().iter().find_map(|e| match e {
            MatrixEvent::Session { session, user_id } => Some((session.clone(), user_id.clone())),
            _ => None,
        });
        kept.is_some()
    });
    let (kept, user_id) = kept.unwrap();
    assert_eq!(user_id, "@tester:balloon.test");
    assert!(kept.contains("\"oauth\""), "{kept}");
    let net = account.network();
    wait("connected", 60, || {
        session
            .networks()
            .iter()
            .any(|n| n.id == net && n.status == NetStatus::Connected)
    });
    account.disconnect();

    // again, with the session kept: no browser
    let heard = Arc::new(Heard::default());
    let session = Session::new(heard.clone());
    let again = MatrixAccount::new(
        session.clone(),
        MatrixConfig {
            session: kept,
            ..config
        },
        heard.clone(),
    );
    again.connect();
    let net = again.network();
    wait("connected again", 60, || {
        session
            .networks()
            .iter()
            .any(|n| n.id == net && n.status == NetStatus::Connected)
    });
    assert!(!heard.account.lock().unwrap().iter().any(|e| matches!(
        e,
        MatrixEvent::OpenUrl { .. } | MatrixEvent::LoginFailed { .. }
    )));
    again.disconnect();
    let _ = std::fs::remove_dir_all(store);
}
