//! The IRC connection against a made-up server on localhost.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use balloon_core::conn::{ConnConfig, ConnEvent, ConnListener, Connection, LostReason};

#[derive(Default)]
struct Events {
    got: Mutex<Vec<ConnEvent>>,
    cv: Condvar,
}

impl ConnListener for Events {
    fn on_event(&self, event: ConnEvent) {
        self.got.lock().unwrap().push(event);
        self.cv.notify_all();
    }
}

impl Events {
    /// Wait until an event matches; panics after `secs`.
    fn wait(&self, secs: u64, what: &str, pred: impl Fn(&ConnEvent) -> bool) -> ConnEvent {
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
    fn messages(&self) -> Vec<String> {
        let got = self.got.lock().unwrap();
        got.iter()
            .filter_map(|e| match e {
                ConnEvent::Message { message } => {
                    Some(format!("{} {}", message.command, message.params.join(" ")))
                }
                _ => None,
            })
            .collect()
    }
}

fn config(port: u16) -> ConnConfig {
    ConnConfig {
        host: "127.0.0.1".into(),
        port,
        tls: false,
        verify_tls: true,
        password: None,
        nick: "tester".into(),
        alt_nick: None,
        username: None,
        realname: None,
        sasl_user: None,
        sasl_password: None,
        fallback_encoding: None,
        ping_after_secs: 60,
        lost_after_secs: 240,
    }
}

/// One side of a made-up server: read the client's lines, write lines back.
struct Peer<S: Read + Write> {
    r: BufReader<S>,
}

impl<S: Read + Write> Peer<S> {
    fn line(&mut self) -> String {
        let mut s = String::new();
        self.r.read_line(&mut s).expect("a line from the client");
        assert!(!s.is_empty(), "the client closed");
        s.trim_end_matches(['\r', '\n']).to_string()
    }
    /// Read lines until one starts with `start`; all of them come back.
    fn until(&mut self, start: &str) -> Vec<String> {
        let mut out = Vec::new();
        loop {
            let l = self.line();
            let done = l.starts_with(start);
            out.push(l);
            if done {
                return out;
            }
        }
    }
    fn send(&mut self, s: &str) {
        let w = self.r.get_mut();
        w.write_all(s.as_bytes()).unwrap();
        w.write_all(b"\r\n").unwrap();
        w.flush().unwrap();
    }
}

fn server() -> (TcpListener, u16) {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    (l, port)
}

fn accept(l: &TcpListener) -> Peer<TcpStream> {
    let (s, _) = l.accept().unwrap();
    s.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
    Peer {
        r: BufReader::new(s),
    }
}

/// Log in up to 001 as `nick`, offering `caps`.
fn welcome<S: Read + Write>(p: &mut Peer<S>, caps: &str, nick: &str) -> Vec<String> {
    let hello = p.until("USER");
    p.send(&format!(":srv CAP * LS :{caps}"));
    let req = p.until("CAP");
    let mut all = hello;
    all.extend(req.clone());
    if let Some(r) = req.last().and_then(|r| r.strip_prefix("CAP REQ :")) {
        p.send(&format!(":srv CAP * ACK :{r}"));
        all.extend(p.until("CAP END"));
    }
    p.send(&format!(":srv 001 {nick} :Welcome"));
    all
}

#[test]
fn logs_in_and_passes_messages_on() {
    let (l, port) = server();
    let ev = Arc::new(Events::default());
    let c = Connection::new(config(port), ev.clone());
    c.connect();
    let mut p = accept(&l);
    let sent = welcome(
        &mut p,
        "multi-prefix server-time sasl=PLAIN unknown-cap",
        "tester",
    );
    assert_eq!(
        &sent[..3],
        [
            "CAP LS 302",
            "NICK tester",
            "USER tester 0 * :Sloppy Balloon user"
        ]
    );
    assert!(
        sent.contains(&"CAP REQ :multi-prefix server-time".to_string()),
        "{sent:?}"
    ); // no sasl without a login
    ev.wait(5, "Registered", |e| {
        *e == ConnEvent::Registered {
            nick: "tester".into(),
        }
    });
    assert!(c.is_registered() && c.is_connected());
    assert_eq!(
        c.caps(),
        vec!["multi-prefix".to_string(), "server-time".to_string()]
    );

    p.send("PING :abc");
    assert_eq!(p.line(), "PONG abc");
    p.send(":bob!b@h PRIVMSG #c :hello there");
    ev.wait(
        5,
        "the PRIVMSG",
        |e| matches!(e, ConnEvent::Message { message } if message.command == "PRIVMSG"),
    );
    let msgs = ev.messages();
    assert!(
        msgs.iter()
            .all(|m| !m.starts_with("PING") && !m.starts_with("CAP")),
        "{msgs:?}"
    );
    assert_eq!(msgs, vec!["001 tester Welcome", "PRIVMSG #c hello there"]);

    c.disconnect(Some("bye now".into()), false);
    assert_eq!(p.line(), "QUIT :bye now");
    ev.wait(5, "Closed", |e| *e == ConnEvent::Closed);
    assert!(!c.is_connected());
}

#[test]
fn sasl_plain() {
    let (l, port) = server();
    let ev = Arc::new(Events::default());
    let mut cfg = config(port);
    cfg.sasl_user = Some("acct".into());
    cfg.sasl_password = Some("s3cret".into());
    let c = Connection::new(cfg, ev.clone());
    c.connect();
    let mut p = accept(&l);
    p.until("USER");
    p.send(":srv CAP * LS :sasl=EXTERNAL,PLAIN server-time");
    assert_eq!(p.line(), "CAP REQ :sasl server-time");
    p.send(":srv CAP * ACK :sasl server-time");
    assert_eq!(p.line(), "AUTHENTICATE PLAIN");
    p.send("AUTHENTICATE +");
    // base64 of "acct\0acct\0s3cret"
    assert_eq!(p.line(), "AUTHENTICATE YWNjdABhY2N0AHMzY3JldA==");
    p.send(":srv 903 tester :SASL authentication successful");
    assert_eq!(p.line(), "CAP END");
    ev.wait(5, "SaslLoggedIn", |e| *e == ConnEvent::SaslLoggedIn);

    // no PLAIN on offer: say so and go on without
    let (l2, port2) = server();
    let ev2 = Arc::new(Events::default());
    let mut cfg2 = config(port2);
    cfg2.sasl_user = Some("acct".into());
    let c2 = Connection::new(cfg2, ev2.clone());
    c2.connect();
    let mut p2 = accept(&l2);
    p2.until("USER");
    p2.send(":srv CAP * LS :sasl=EXTERNAL");
    assert_eq!(p2.line(), "CAP REQ :sasl");
    p2.send(":srv CAP * ACK :sasl");
    assert_eq!(p2.line(), "CAP END");
    ev2.wait(5, "SaslNoPlain", |e| *e == ConnEvent::SaslNoPlain);
    c.disconnect(None, false);
    c2.disconnect(None, false);
}

#[test]
fn other_nick_when_taken() {
    let (l, port) = server();
    let ev = Arc::new(Events::default());
    let mut cfg = config(port);
    cfg.alt_nick = Some("tester2".into());
    let c = Connection::new(cfg, ev.clone());
    c.connect();
    let mut p = accept(&l);
    p.until("USER");
    p.send(":srv CAP * LS :");
    assert_eq!(p.line(), "CAP END");
    p.send(":srv 433 * tester :Nickname is already in use");
    assert_eq!(p.line(), "NICK tester2");
    p.send(":srv 433 * tester2 :Nickname is already in use");
    assert_eq!(p.line(), "NICK tester__");
    p.send(":srv 001 tester__ :Welcome");
    ev.wait(5, "Registered", |e| {
        *e == ConnEvent::Registered {
            nick: "tester__".into(),
        }
    });
    let taken: Vec<_> = ev
        .got
        .lock()
        .unwrap()
        .iter()
        .filter(|e| matches!(e, ConnEvent::NickTaken { .. }))
        .cloned()
        .collect();
    assert_eq!(
        taken,
        vec![
            ConnEvent::NickTaken {
                taken: "tester".into(),
                trying: "tester2".into()
            },
            ConnEvent::NickTaken {
                taken: "tester2".into(),
                trying: "tester__".into()
            },
        ]
    );
    // once logged in, a taken nick is the app's business
    p.send(":srv 433 tester__ other :Nickname is already in use");
    ev.wait(
        5,
        "the 433",
        |e| matches!(e, ConnEvent::Message { message } if message.command == "433"),
    );
    c.disconnect(None, false);
}

#[test]
fn flood_control() {
    let (l, port) = server();
    let ev = Arc::new(Events::default());
    let c = Connection::new(config(port), ev.clone());
    c.connect();
    let mut p = accept(&l);
    welcome(&mut p, "", "tester");
    ev.wait(5, "Registered", |e| {
        matches!(e, ConnEvent::Registered { .. })
    });
    let start = Instant::now();
    for i in 0..9 {
        c.send(format!("PRIVMSG #c :line {i}"));
    }
    c.send_now("PONG :now".into()); // past the queue
    let mut at = Vec::new();
    for _ in 0..10 {
        let line = p.line();
        at.push((line, start.elapsed().as_secs_f64()));
    }
    let burst: Vec<_> = at
        .iter()
        .filter(|(_, t)| *t < 0.3)
        .map(|(l, _)| l.clone())
        .collect();
    assert_eq!(burst.len(), 7, "six lines and the PONG at once: {at:?}");
    assert!(burst.contains(&"PONG :now".to_string()));
    let last = at.last().unwrap();
    assert_eq!(last.0, "PRIVMSG #c :line 8");
    assert!(
        (1.5..2.6).contains(&last.1),
        "three more, 0.6 s apart: {at:?}"
    );
    c.disconnect(None, false);
}

#[test]
fn reconnects_after_losing_the_connection() {
    let (l, port) = server();
    let ev = Arc::new(Events::default());
    let c = Connection::new(config(port), ev.clone());
    c.connect();
    let mut p = accept(&l);
    welcome(&mut p, "", "tester");
    ev.wait(5, "Registered", |e| {
        matches!(e, ConnEvent::Registered { .. })
    });
    drop(p); // the server goes
    ev.wait(5, "Lost", |e| {
        matches!(
            e,
            ConnEvent::Lost {
                reason: LostReason::ClosedByServer,
                ..
            }
        )
    });
    ev.wait(5, "Reconnecting", |e| {
        *e == ConnEvent::Reconnecting { seconds: 5 }
    });
    assert!(!c.is_connected());
    c.connect(); // at once, not after 5 s
    let start = Instant::now();
    let mut p = accept(&l);
    assert!(start.elapsed() < Duration::from_secs(2));
    welcome(&mut p, "", "tester");
    let n = || {
        ev.got
            .lock()
            .unwrap()
            .iter()
            .filter(|e| matches!(e, ConnEvent::Registered { .. }))
            .count()
    };
    let end = Instant::now() + Duration::from_secs(5);
    while n() < 2 && Instant::now() < end {
        thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(n(), 2);
    // disconnect for good: no more reconnecting
    c.disconnect(Some(String::new()), false);
    assert_eq!(p.line(), "QUIT :Sloppy Balloon");
    ev.wait(5, "Closed", |e| *e == ConnEvent::Closed);
    thread::sleep(Duration::from_millis(300));
    let after = ev
        .got
        .lock()
        .unwrap()
        .iter()
        .rev()
        .take_while(|e| !matches!(e, ConnEvent::Closed))
        .count();
    assert_eq!(after, 0);
}

#[test]
fn cannot_connect_then_waits() {
    let (l, port) = server();
    drop(l); // nobody listens
    let ev = Arc::new(Events::default());
    let c = Connection::new(config(port), ev.clone());
    c.connect();
    ev.wait(5, "ConnectFailed", |e| {
        matches!(e, ConnEvent::ConnectFailed { .. })
    });
    ev.wait(5, "Reconnecting", |e| {
        *e == ConnEvent::Reconnecting { seconds: 5 }
    });
    c.disconnect(None, false);
    ev.wait(5, "Closed", |e| *e == ConnEvent::Closed);
}

#[test]
fn a_quiet_connection_is_pinged_then_given_up() {
    let (l, port) = server();
    let ev = Arc::new(Events::default());
    let mut cfg = config(port);
    cfg.ping_after_secs = 1;
    cfg.lost_after_secs = 3;
    let c = Connection::new(cfg, ev.clone());
    c.connect();
    let mut p = accept(&l);
    welcome(&mut p, "", "tester");
    assert_eq!(p.line(), "PING :balloon"); // and then the server stays silent
    ev.wait(6, "Lost", |e| {
        matches!(
            e,
            ConnEvent::Lost {
                reason: LostReason::NoAnswer,
                ..
            }
        )
    });
    c.disconnect(None, false);
}

#[test]
fn lines_in_another_encoding() {
    let (l, port) = server();
    let ev = Arc::new(Events::default());
    let mut cfg = config(port);
    cfg.fallback_encoding = Some("latin-1".into());
    let c = Connection::new(cfg, ev.clone());
    c.connect();
    let mut p = accept(&l);
    welcome(&mut p, "", "tester");
    p.r.get_mut()
        .write_all(b":bob!b@h PRIVMSG #c :caf\xe9 \xe0 la cr\xe8me\r\n")
        .unwrap();
    p.send(":bob!b@h PRIVMSG #c :and utf-8: café");
    ev.wait(5, "the second line", |e| matches!(e, ConnEvent::Message { message } if message.params.last().is_some_and(|t| t.starts_with("and"))));
    let msgs = ev.messages();
    assert!(
        msgs.contains(&"PRIVMSG #c café à la crème".to_string()),
        "{msgs:?}"
    );
    assert!(msgs.contains(&"PRIVMSG #c and utf-8: café".to_string()));
    c.disconnect(None, false);
}

fn tls_server() -> (TcpListener, u16, Arc<rustls::ServerConfig>) {
    let cert =
        rcgen::generate_simple_self_signed(vec!["localhost".into(), "127.0.0.1".into()]).unwrap();
    let key = rustls::pki_types::PrivateKeyDer::Pkcs8(cert.signing_key.serialize_der().into());
    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    let cfg = rustls::ServerConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(vec![cert.cert.der().clone()], key)
        .unwrap();
    let (l, port) = server();
    (l, port, Arc::new(cfg))
}

#[test]
fn tls_with_a_self_made_certificate() {
    // taken when verify_tls is off
    let (l, port, scfg) = tls_server();
    let ev = Arc::new(Events::default());
    let mut cfg = config(port);
    cfg.tls = true;
    cfg.verify_tls = false;
    let c = Connection::new(cfg, ev.clone());
    c.connect();
    let (s, _) = l.accept().unwrap();
    s.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
    let tls = rustls::StreamOwned::new(rustls::ServerConnection::new(scfg.clone()).unwrap(), s);
    let mut p = Peer {
        r: BufReader::new(tls),
    };
    welcome(&mut p, "", "tester");
    ev.wait(5, "Registered over TLS", |e| {
        matches!(e, ConnEvent::Registered { .. })
    });
    c.disconnect(None, false);

    // refused when it is on: nobody vouches for this certificate
    let ev2 = Arc::new(Events::default());
    let mut cfg2 = config(port);
    cfg2.tls = true;
    let c2 = Connection::new(cfg2, ev2.clone());
    c2.connect();
    let (s, _) = l.accept().unwrap();
    let srv = thread::spawn(move || {
        let mut tls = rustls::StreamOwned::new(rustls::ServerConnection::new(scfg).unwrap(), s);
        let mut b = [0u8; 16];
        let _ = tls.read(&mut b);
    });
    ev2.wait(10, "ConnectFailed", |e| {
        matches!(e, ConnEvent::ConnectFailed { .. })
    });
    c2.disconnect(None, false);
    let _ = srv.join();
}

#[test]
fn disconnect_then_connect_at_once() {
    // as /connect does: QUIT, and a new connection right after
    let (l, port) = server();
    let ev = Arc::new(Events::default());
    let c = Connection::new(config(port), ev.clone());
    c.connect();
    let mut p = accept(&l);
    welcome(&mut p, "", "tester");
    ev.wait(5, "Registered", |e| {
        matches!(e, ConnEvent::Registered { .. })
    });
    c.disconnect(Some("Reconnecting".into()), false);
    c.connect();
    assert_eq!(p.line(), "QUIT Reconnecting");
    let start = Instant::now();
    let mut p2 = accept(&l);
    assert!(
        start.elapsed() < Duration::from_secs(3),
        "no waiting for the backoff"
    );
    assert_eq!(p2.line(), "CAP LS 302");
    c.disconnect(None, false);
}
