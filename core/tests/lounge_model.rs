//! A The Lounge account in the model, against a made-up Lounge on localhost.

use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use balloon_core::lounge::{LoungeConfig, LoungeEvent, LoungeListener};
use balloon_core::lounge_model::LoungeAccount;
use balloon_core::model::{BufferKind, LineKind, ModelEvent, ModelListener, NetStatus, Session};
use serde_json::{Value, json};
use tokio_tungstenite::tungstenite::{self, Message, WebSocket};

#[derive(Default)]
struct Events {
    model: Mutex<Vec<ModelEvent>>,
    account: Mutex<Vec<LoungeEvent>>,
    cv: Condvar,
}

impl ModelListener for Events {
    fn on_model(&self, e: ModelEvent) {
        self.model.lock().unwrap().push(e);
        self.cv.notify_all();
    }
}

struct Acc(Arc<Events>);
impl LoungeListener for Acc {
    fn on_event(&self, e: LoungeEvent) {
        self.0.account.lock().unwrap().push(e);
        self.0.cv.notify_all();
    }
}

impl Events {
    fn wait(&self, what: &str, pred: impl Fn(&ModelEvent) -> bool) -> ModelEvent {
        let end = Instant::now() + Duration::from_secs(5);
        let mut got = self.model.lock().unwrap();
        loop {
            if let Some(e) = got.iter().find(|e| pred(e)) {
                return e.clone();
            }
            let left = end.saturating_duration_since(Instant::now());
            assert!(!left.is_zero(), "no {what}; got {:#?}", *got);
            got = self.cv.wait_timeout(got, left).unwrap().0;
        }
    }
}

struct Peer(WebSocket<TcpStream>);

impl Peer {
    fn event(&mut self, name: &str, data: Value) {
        self.0
            .send(Message::text(format!("42{}", json!([name, data]))))
            .unwrap();
    }
    fn recv(&mut self) -> (String, Value) {
        loop {
            if let Message::Text(t) = self.0.read().unwrap()
                && let Some(b) = t.as_str().strip_prefix("42")
            {
                let v: Vec<Value> = serde_json::from_str(b).unwrap();
                return (
                    v[0].as_str().unwrap().into(),
                    v.get(1).cloned().unwrap_or(Value::Null),
                );
            }
        }
    }
    fn until(&mut self, name: &str) -> Value {
        loop {
            let (n, d) = self.recv();
            if n == name {
                return d;
            }
        }
    }
}

fn msg(id: i64, typ: &str, from: &str, text: &str) -> Value {
    json!({"id": id, "type": typ, "from": {"nick": from}, "text": text, "time": "2026-12-19T10:00:00.000Z"})
}

#[test]
fn an_account_in_the_model() {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    let ev = Arc::new(Events::default());
    let session = Session::new(ev.clone());
    let cfg = LoungeConfig {
        url: format!("http://127.0.0.1:{port}"),
        user: "u".into(),
        password: Some("p".into()),
        token: None,
        verify_tls: true,
        quiet_after_secs: 90,
    };
    let acc = LoungeAccount::new(session.clone(), cfg, Arc::new(Acc(ev.clone())));
    acc.connect();
    let (s, _) = l.accept().unwrap();
    s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    let mut p = Peer(tungstenite::accept(s).unwrap());
    p.0.send(Message::text(r#"0{"sid":"a"}"#)).unwrap();
    assert!(matches!(p.0.read().unwrap(), Message::Text(t) if t.as_str() == "40"));
    p.event("auth:start", json!("h"));
    p.until("auth:perform");
    p.event("init", json!({"token": "T", "networks": [{
        "uuid": "n1", "name": "Libera", "nick": "me", "status": {"connected": true},
        "serverOptions": {"PREFIX": {"prefix": [{"symbol": "@", "mode": "o"}, {"symbol": "+", "mode": "v"}]}, "CHANTYPES": ["#"]},
        "channels": [
            {"id": 1, "name": "Libera", "type": "lobby", "messages": []},
            {"id": 2, "name": "#test", "type": "channel", "state": 1, "topic": "hi", "unread": 3, "highlight": 1, "muted": true, "messages": []},
            {"id": 3, "name": "bob", "type": "query", "messages": []}
        ]}]}));
    // history is asked for, and names for the channel
    let mut asked = Vec::new();
    for _ in 0..4 {
        asked.push(p.recv());
    }
    assert!(
        asked.contains(&("names".into(), json!({"target": 2}))),
        "{asked:?}"
    );
    assert!(asked.contains(&(
        "more".into(),
        json!({"target": 2, "lastId": -1, "condensed": false})
    )));
    // a live line while the history loads waits for it
    p.event(
        "msg",
        json!({"chan": 2, "msg": msg(12, "message", "bob", "live, me!")}),
    );
    p.event("more", json!({"chan": 2, "messages": [msg(10, "message", "bob", "old"), msg(11, "join", "carol", "")]}));
    p.event("names", json!({"id": 2, "users": [{"nick": "bob", "modes": ["@"]}, {"nick": "me", "modes": []}, {"nick": "carol", "modes": ["+"], "away": true}]}));
    ev.wait("HistoryEnd", |e| matches!(e, ModelEvent::HistoryEnd { .. }));
    ev.wait(
        "members",
        |e| matches!(e, ModelEvent::MembersReset { members, .. } if members.len() == 3),
    );

    let net = acc.networks()[0];
    assert!(acc.is_online(net));
    let info = &session.networks()[0];
    assert_eq!(
        (info.name.as_str(), info.nick.as_str(), &info.status),
        ("Libera", "me", &NetStatus::Connected)
    );
    let bufs = session.buffers(net);
    let t = bufs.iter().find(|b| b.name == "#test").unwrap();
    assert_eq!(
        (
            t.kind,
            t.joined,
            t.topic.as_str(),
            t.muted,
            t.unread,
            t.highlights
        ),
        (BufferKind::Channel, true, "hi", Some(true), 3, 1)
    );
    assert_eq!(
        bufs.iter().find(|b| b.name == "bob").unwrap().kind,
        BufferKind::Query
    );
    let lines = session.lines(t.id, 10);
    let got: Vec<(LineKind, bool, String)> = lines
        .iter()
        .map(|l| (l.kind, l.history, l.text.clone()))
        .collect();
    assert_eq!(
        got,
        vec![
            (LineKind::Privmsg, true, "old".into()),
            (LineKind::Join, true, "".into()),
            (LineKind::Privmsg, false, "live, me!".into()),
        ]
    );
    assert_eq!(lines[0].time, 1797674400.0);
    assert_eq!(session.isupport(net).unwrap().prefix_chars(), "@+");

    // older messages: asked for before the oldest shown, put in their place by time; fewer
    // than 100 is the start, after which nothing more is asked
    acc.more(t.id);
    assert_eq!(
        p.until("more"),
        json!({"target": 2, "lastId": 10, "condensed": false})
    );
    let older = |id: i64, text: &str| {
        let mut m = msg(id, "message", "dave", text);
        m["time"] = json!("2026-12-19T09:00:00.000Z");
        m
    };
    p.event(
        "more",
        json!({"chan": 2, "messages": [older(8, "older"), older(9, "less old")], "totalMessages": 5}),
    );
    ev.wait("Rewritten", |e| matches!(e, ModelEvent::Rewritten { .. }));
    let texts: Vec<String> = session
        .lines(t.id, 10)
        .iter()
        .map(|l| l.text.clone())
        .collect();
    assert_eq!(&texts[..3], ["older", "less old", "old"]);
    acc.more(t.id);
    acc.open(t.id);
    assert_eq!(
        p.recv(),
        ("open".into(), json!(2)),
        "nothing asked at the start"
    );
    assert_eq!(p.recv().0, "names");

    // live events change members; an old id again is dropped
    p.event(
        "msg",
        json!({"chan": 2, "msg": msg(12, "message", "bob", "live, me!")}),
    );
    p.event("msg", json!({"chan": 2, "msg": {"id": 13, "type": "nick", "from": {"nick": "carol"}, "new_nick": "caroline"}}));
    p.event("msg", json!({"chan": 2, "msg": {"id": 14, "type": "kick", "from": {"nick": "bob"}, "target": {"nick": "caroline"}, "text": "out"}}));
    p.event("msg", json!({"chan": 2, "msg": {"id": 15, "type": "topic", "from": {"nick": "bob"}, "text": "new"}}));
    p.event("topic", json!({"chan": 2, "topic": "new"}));
    ev.wait(
        "topic",
        |e| matches!(e, ModelEvent::BufferChanged { buffer } if buffer.topic == "new"),
    );
    let kinds: Vec<(LineKind, Vec<String>)> = session
        .lines(t.id, 10)
        .into_iter()
        .skip(5) // the two older lines, and the three of the history
        .map(|l| (l.kind, l.args))
        .collect();
    assert_eq!(
        kinds,
        vec![
            (LineKind::Nick, vec!["caroline".to_string()]),
            (
                LineKind::Kick,
                vec!["caroline".to_string(), "out".to_string()]
            ),
            (LineKind::Topic, vec!["new".to_string()]),
        ]
    );
    let mut members: Vec<String> = session
        .members(t.id)
        .into_iter()
        .map(|m| format!("{}{}", m.prefix, m.nick))
        .collect();
    members.sort();
    assert_eq!(members, vec!["@bob", "me"]);

    // in a conversation with one person The Lounge calls every line a highlight: only one
    // that names us is
    let q = bufs.iter().find(|b| b.name == "bob").unwrap().id;
    p.event("more", json!({"chan": 3, "messages": []}));
    let mut hi = |id: i64, text: &str| {
        let mut m = msg(id, "message", "bob", text);
        m["highlight"] = json!(true);
        p.event("msg", json!({"chan": 3, "msg": m}));
    };
    hi(30, "just talking");
    hi(31, "me, look");
    let end = Instant::now() + Duration::from_secs(5);
    while session.lines(q, 10).len() < 2 && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(20));
    }
    let hl: Vec<(String, bool)> = session
        .lines(q, 10)
        .into_iter()
        .map(|l| (l.text, l.highlight))
        .collect();
    assert_eq!(
        hl,
        vec![("just talking".into(), false), ("me, look".into(), true)]
    );

    // we type, look, mute
    acc.input(t.id, "hello".into());
    assert_eq!(p.until("input"), json!({"target": 2, "text": "hello"}));
    acc.open(t.id);
    assert_eq!(p.until("open"), json!(2));
    acc.set_muted(t.id, false);
    assert_eq!(p.until("mute"), json!({"target": 2, "setMutedTo": false}));

    // our few commands; the rest is The Lounge's
    use balloon_core::commands::Input;
    assert_eq!(acc.input(t.id, "/voice *".into()), Input::Done);
    assert_eq!(p.until("input"), json!({"target": 2, "text": "/voice bob"}));
    acc.input(t.id, "//not a command".into());
    assert_eq!(
        p.until("input"),
        json!({"target": 2, "text": "//not a command"})
    );
    acc.say(t.id, "/etc".into(), false);
    assert_eq!(p.until("input"), json!({"target": 2, "text": "//etc"}));
    acc.say(t.id, "waves".into(), true);
    assert_eq!(p.until("input"), json!({"target": 2, "text": "/me waves"}));
    assert_eq!(
        acc.input(t.id, "/banlist".into()),
        Input::Bans { buffer: t.id }
    );
    assert_eq!(
        acc.input(t.id, "/appear bob".into()),
        Input::Appear {
            buffer: t.id,
            character: "bob".into()
        }
    );
    acc.input(t.id, "/close".into());
    assert_eq!(p.until("input"), json!({"target": 2, "text": "/close"}));

    // whois: The Lounge opens a query to show it in; it is closed again, the answer goes to the app
    let server = session.networks()[0].server;
    acc.input(server, "/whois dave".into());
    p.until("input");
    p.event("join", json!({"network": "n1", "shouldOpen": true, "chan": {"id": 40, "name": "dave", "type": "query", "messages": []}}));
    p.event("msg", json!({"chan": 40, "msg": {"id": 20, "type": "whois", "whois": {"nick": "dave", "ident": "d", "hostname": "h.example", "idle": 30}}}));
    assert_eq!(p.until("input"), json!({"target": 40, "text": "/close"}));
    let w = ev.wait("Whois", |e| matches!(e, ModelEvent::Whois { .. }));
    let ModelEvent::Whois { info, .. } = w else {
        panic!()
    };
    assert_eq!(
        (info.nick.as_str(), info.ident.as_deref(), info.idle),
        ("dave", Some("d"), Some(30))
    );
    assert!(
        !ev.model
            .lock()
            .unwrap()
            .iter()
            .any(|e| matches!(e, ModelEvent::WantOpen { .. }))
    );
    p.event("part", json!({"chan": 40}));

    // the ban list comes as a window of its own, closed again
    acc.request_bans(t.id);
    assert_eq!(p.until("input"), json!({"target": 2, "text": "/banlist"}));
    p.event("join", json!({"network": "n1", "chan": {"id": 50, "type": "special", "special": "list_bans", "name": "Banlist for #test",
        "data": [{"hostmask": "*!*@bad", "banned_by": "bob", "banned_at": 1797000000000_i64}]}}));
    assert_eq!(p.until("input"), json!({"target": 50, "text": "/close"}));
    let bans = ev.wait("Bans", |e| matches!(e, ModelEvent::Bans { .. }));
    let ModelEvent::Bans { bans, buffer } = bans else {
        panic!()
    };
    assert_eq!(buffer, t.id);
    assert_eq!(
        (bans[0].mask.as_str(), bans[0].time),
        ("*!*@bad", Some(1797000000))
    );

    // the token reaches the app; the model's events do not
    assert!(
        ev.account
            .lock()
            .unwrap()
            .iter()
            .any(|e| *e == LoungeEvent::Token { token: "T".into() })
    );
    assert!(
        !ev.account.lock().unwrap().iter().any(
            |e| matches!(e, LoungeEvent::Event { name, .. } if name == "init" || name == "msg")
        )
    );

    // the network leaves; the connection goes
    p.event(
        "network:status",
        json!({"network": "n1", "connected": false}),
    );
    ev.wait("Offline", |e| matches!(e, ModelEvent::NetworkChanged { network } if network.status == NetStatus::Offline));
    acc.disconnect(false);
    ev.wait("Disconnected", |e| matches!(e, ModelEvent::NetworkChanged { network } if network.status == NetStatus::Disconnected));
}
