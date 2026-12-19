//! The Lounge connection against a made-up Lounge on localhost.

use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use balloon_core::lounge::{LoungeConfig, LoungeConnection, LoungeEvent, LoungeListener};
use serde_json::{Value, json};
use tokio_tungstenite::tungstenite::{self, Message, WebSocket};

#[derive(Default)]
struct Events {
    got: Mutex<Vec<LoungeEvent>>,
    cv: Condvar,
}

impl LoungeListener for Events {
    fn on_event(&self, event: LoungeEvent) {
        if !matches!(event, LoungeEvent::Trace { .. }) {
            self.got.lock().unwrap().push(event);
            self.cv.notify_all();
        }
    }
}

impl Events {
    fn wait(&self, secs: u64, what: &str, pred: impl Fn(&LoungeEvent) -> bool) -> LoungeEvent {
        let end = Instant::now() + Duration::from_secs(secs);
        let mut got = self.got.lock().unwrap();
        loop {
            if let Some(e) = got.iter().find(|e| pred(e)) {
                return e.clone();
            }
            let left = end.saturating_duration_since(Instant::now());
            assert!(!left.is_zero(), "no {what}; got {:#?}", *got);
            got = self.cv.wait_timeout(got, left).unwrap().0;
        }
    }
    fn count(&self, pred: impl Fn(&LoungeEvent) -> bool) -> usize {
        self.got.lock().unwrap().iter().filter(|e| pred(e)).count()
    }
}

fn config(port: u16) -> LoungeConfig {
    LoungeConfig {
        url: format!("http://127.0.0.1:{port}/lounge"),
        user: "bas".into(),
        password: Some("pw".into()),
        token: None,
        verify_tls: true,
        quiet_after_secs: 90,
    }
}

struct Peer {
    ws: WebSocket<TcpStream>,
    origin: String,
    path: String,
}

impl Peer {
    fn text(&mut self) -> String {
        loop {
            match self.ws.read().expect("a message from the client") {
                Message::Text(t) => return t.to_string(),
                Message::Ping(_) | Message::Pong(_) => {}
                m => panic!("unexpected {m:?}"),
            }
        }
    }
    fn send(&mut self, s: &str) {
        self.ws.send(Message::text(s)).unwrap();
    }
    fn event(&mut self, name: &str, data: Value) {
        self.send(&format!("42{}", json!([name, data])));
    }
    /// The next Socket.IO event from the client.
    fn recv_event(&mut self) -> (String, Value) {
        let t = self.text();
        let body = t
            .strip_prefix("42")
            .unwrap_or_else(|| panic!("not an event: {t}"));
        let v: Vec<Value> = serde_json::from_str(body).unwrap();
        (
            v[0].as_str().unwrap().to_string(),
            v.get(1).cloned().unwrap_or(Value::Null),
        )
    }
    /// Engine.IO open and the Socket.IO connect, then auth:start; the auth:perform comes back.
    fn hello(&mut self) -> Value {
        self.send(r#"0{"sid":"abc","upgrades":[],"pingInterval":25000,"pingTimeout":20000}"#);
        assert_eq!(self.text(), "40");
        self.send(r#"40{"sid":"def"}"#);
        self.event("auth:start", json!("hash"));
        let (name, d) = self.recv_event();
        assert_eq!(name, "auth:perform");
        d
    }
}

fn accept(l: &TcpListener) -> Peer {
    let (s, _) = l.accept().unwrap();
    s.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
    let seen = Arc::new(Mutex::new((String::new(), String::new())));
    let seen2 = seen.clone();
    let cb = move |req: &tungstenite::handshake::server::Request, resp| {
        let origin = req
            .headers()
            .get("Origin")
            .map(|v| v.to_str().unwrap().to_string())
            .unwrap_or_default();
        *seen2.lock().unwrap() = (origin, req.uri().to_string());
        Ok(resp)
    };
    let ws = tungstenite::accept_hdr(s, cb).unwrap();
    let (origin, path) = seen.lock().unwrap().clone();
    Peer { ws, origin, path }
}

fn server() -> (TcpListener, u16) {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    (l, port)
}

#[test]
fn logs_in_with_the_password_then_passes_events_on() {
    let (l, port) = server();
    let ev = Arc::new(Events::default());
    let c = LoungeConnection::new(config(port), ev.clone());
    c.connect();
    let mut p = accept(&l);
    assert_eq!(p.path, "/lounge/socket.io/?EIO=4&transport=websocket");
    assert_eq!(p.origin, format!("http://127.0.0.1:{port}"));
    assert_eq!(p.hello(), json!({"user": "bas", "password": "pw"}));
    ev.wait(5, "LoggingIn", |e| *e == LoungeEvent::LoggingIn);
    p.event(
        "init",
        json!({"token": "T1", "networks": [{"uuid": "n1", "name": "Libera"}]}),
    );
    ev.wait(5, "Token", |e| {
        *e == LoungeEvent::Token { token: "T1".into() }
    });
    let init = ev.wait(
        5,
        "init",
        |e| matches!(e, LoungeEvent::Event { name, .. } if name == "init"),
    );
    let LoungeEvent::Event { data: Some(d), .. } = init else {
        panic!()
    };
    assert_eq!(
        serde_json::from_str::<Value>(&d).unwrap()["networks"][0]["name"],
        "Libera"
    );
    assert!(c.is_logged_in());

    p.send("2");
    assert_eq!(p.text(), "3");
    assert!(c.emit(
        "input".into(),
        Some(r#"{"target":5,"text":"hi \"there\""}"#.into())
    ));
    assert_eq!(
        p.recv_event(),
        ("input".into(), json!({"target": 5, "text": "hi \"there\""}))
    );
    assert!(c.emit("upload:auth".into(), None));
    assert_eq!(p.text(), r#"42["upload:auth"]"#);
    assert!(!c.emit("input".into(), Some("{bad json".into())));
    p.send(r#"42["msg",{"chan":5,"msg":{"id":7,"text":"hello"}}]"#);
    p.send(r#"4212["names",{"id":5,"users":[]}]"#); // with an ack id
    ev.wait(
        5,
        "names",
        |e| matches!(e, LoungeEvent::Event { name, .. } if name == "names"),
    );
    assert_eq!(
        ev.count(|e| matches!(e, LoungeEvent::Event { name, .. } if name == "auth:start" || name == "auth:perform")),
        0
    );

    c.disconnect(false);
    ev.wait(5, "Closed", |e| *e == LoungeEvent::Closed);
    assert!(!c.is_connected());
}

#[test]
fn a_stale_token_falls_back_to_the_password_and_reconnects_ask_for_what_is_new() {
    let (l, port) = server();
    let ev = Arc::new(Events::default());
    let mut cfg = config(port);
    cfg.token = Some("OLD".into());
    let c = LoungeConnection::new(cfg, ev.clone());
    c.connect();
    let mut p = accept(&l);
    let auth = p.hello();
    assert_eq!(auth["token"], "OLD");
    assert_eq!(auth["lastMessage"], -1);
    assert_eq!(auth["hasConfig"], false);
    p.event("auth:failed", Value::Null);
    ev.wait(5, "the token forgotten", |e| {
        *e == LoungeEvent::Token {
            token: String::new(),
        }
    });
    let (name, d) = p.recv_event();
    assert_eq!(
        (name.as_str(), d),
        ("auth:perform", json!({"user": "bas", "password": "pw"}))
    );
    p.event("init", json!({"token": "NEW", "networks": []}));
    ev.wait(5, "Token", |e| {
        *e == LoungeEvent::Token {
            token: "NEW".into(),
        }
    });
    c.set_last_message(41);
    c.set_last_message(12);

    drop(p); // the connection goes
    ev.wait(5, "Lost", |e| matches!(e, LoungeEvent::Lost { .. }));
    ev.wait(5, "Reconnecting", |e| {
        *e == LoungeEvent::Reconnecting { seconds: 3 }
    });
    c.connect(); // at once
    let mut p = accept(&l);
    let auth = p.hello();
    assert_eq!(auth["token"], "NEW");
    assert_eq!(auth["lastMessage"], 41);
    assert!(auth.get("password").is_none());
    c.disconnect(false);
    ev.wait(5, "Closed", |e| *e == LoungeEvent::Closed);
}

#[test]
fn a_failed_login_stops() {
    let (l, port) = server();
    let ev = Arc::new(Events::default());
    let c = LoungeConnection::new(config(port), ev.clone());
    c.connect();
    let mut p = accept(&l);
    p.hello();
    p.event("auth:failed", Value::Null);
    ev.wait(5, "LoginFailed", |e| *e == LoungeEvent::LoginFailed);
    std::thread::sleep(Duration::from_millis(400));
    assert_eq!(
        ev.count(|e| matches!(e, LoungeEvent::Reconnecting { .. })),
        0
    );
    assert!(!c.is_connected());
    // connect() tries again
    c.connect();
    let mut p = accept(&l);
    p.hello();
    c.disconnect(false);
}

#[test]
fn a_quiet_connection_is_given_up() {
    let (l, port) = server();
    let ev = Arc::new(Events::default());
    let mut cfg = config(port);
    cfg.quiet_after_secs = 2;
    let c = LoungeConnection::new(cfg, ev.clone());
    c.connect();
    let mut p = accept(&l);
    p.hello();
    // the client pings on its own while it waits
    let start = Instant::now();
    loop {
        match p.ws.read() {
            Ok(Message::Ping(_)) => break,
            Ok(_) => {}
            Err(e) => panic!("{e}"),
        }
    }
    assert!(start.elapsed() < Duration::from_secs(2));
    ev.wait(6, "Lost", |e| {
        matches!(e, LoungeEvent::Lost { message: Some(_) })
    });
    c.disconnect(false);
}

#[test]
fn a_bad_address() {
    let ev = Arc::new(Events::default());
    let mut cfg = config(1);
    cfg.url = "ftp://nope".into();
    let c = LoungeConnection::new(cfg, ev.clone());
    c.connect();
    ev.wait(5, "BadAddress", |e| {
        matches!(e, LoungeEvent::BadAddress { .. })
    });
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(
        ev.count(|e| matches!(e, LoungeEvent::Reconnecting { .. })),
        0
    );
}
