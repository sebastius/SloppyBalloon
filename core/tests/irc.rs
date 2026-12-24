//! An IRC network in the model, against a made-up server on localhost.

use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use balloon_core::conn::ConnConfig;
use balloon_core::irc::{IrcConfig, IrcNetwork};
use balloon_core::model::{BufferKind, LineKind, ModelEvent, ModelListener, NetStatus, Session};

#[derive(Default)]
struct Events {
    got: Mutex<Vec<ModelEvent>>,
    cv: Condvar,
}

impl ModelListener for Events {
    fn on_model(&self, event: ModelEvent) {
        self.got.lock().unwrap().push(event);
        self.cv.notify_all();
    }
}

impl Events {
    fn wait(&self, what: &str, pred: impl Fn(&ModelEvent) -> bool) -> ModelEvent {
        let end = Instant::now() + Duration::from_secs(5);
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
}

struct Peer(BufReader<TcpStream>);

impl Peer {
    fn line(&mut self) -> String {
        let mut s = String::new();
        self.0.read_line(&mut s).unwrap();
        s.trim_end().to_string()
    }
    fn until(&mut self, start: &str) -> String {
        loop {
            let l = self.line();
            if l.starts_with(start) {
                return l;
            }
        }
    }
    fn send(&mut self, s: &str) {
        let w = self.0.get_mut();
        w.write_all(s.as_bytes()).unwrap();
        w.write_all(b"\r\n").unwrap();
    }
}

fn setup() -> (Arc<Session>, Arc<Events>, Arc<IrcNetwork>, Peer) {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    let ev = Arc::new(Events::default());
    let session = Session::new(ev.clone());
    let cfg = IrcConfig {
        conn: ConnConfig {
            host: "127.0.0.1".into(),
            port,
            tls: false,
            verify_tls: true,
            password: None,
            nick: "me".into(),
            alt_nick: None,
            username: None,
            realname: None,
            sasl_user: None,
            sasl_password: None,
            fallback_encoding: None,
            ping_after_secs: 60,
            lost_after_secs: 240,
        },
        name: None,
        autojoin: vec!["#test".into(), "#secret key1".into()],
        show_motd: true,
        highlight_words: vec!["balloon".into()],
        version: "Test".into(),
        ignore: vec![],
    };
    let net = IrcNetwork::new(session.clone(), cfg);
    net.connect();
    let (s, _) = l.accept().unwrap();
    s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    let mut p = Peer(BufReader::new(s));
    p.until("USER");
    p.send(":srv CAP * LS :");
    p.until("CAP END");
    p.send(":srv 001 me :Welcome to the test");
    p.send(":srv 005 me PREFIX=(qov)~@+ CHANTYPES=# NETWORK=TestNet CHANMODES=b,k,l,imnt :are supported");
    (session, ev, net, p)
}

fn buffer(s: &Session, net: u64, name: &str) -> u64 {
    s.buffers(net)
        .into_iter()
        .find(|b| b.name == name)
        .unwrap_or_else(|| panic!("no {name}"))
        .id
}

fn kinds(s: &Session, b: u64) -> Vec<(LineKind, String, String, Vec<String>)> {
    s.lines(b, 100)
        .into_iter()
        .map(|l| (l.kind, l.nick, l.text, l.args))
        .collect()
}

#[test]
fn a_session_in_a_channel() {
    let (s, ev, net, mut p) = setup();
    let id = net.id();
    assert_eq!(p.line(), "JOIN #test");
    assert_eq!(p.line(), "JOIN #secret key1");
    ev.wait(
        "the name from ISUPPORT",
        |e| matches!(e, ModelEvent::NetworkChanged { network } if network.name == "TestNet"),
    );
    ev.wait("Welcome", |e| matches!(e, ModelEvent::Welcome { .. }));
    assert_eq!(s.networks()[0].status, NetStatus::Connected);

    p.send(":me!u@h JOIN #test");
    p.send(":srv 332 me #test :The \x02topic\x02");
    p.send(":srv 333 me #test alice!a@h 1700000000");
    p.send(":srv 353 me = #test :~alice @bob +carol me");
    p.send(":srv 366 me #test :End");
    p.send(":dave!d@example.org JOIN #test");
    p.send(":alice!a@h MODE #test +o-v carol carol");
    p.send(":bob!b@h PRIVMSG #test :hi me, and \x01");
    p.send(":bob!b@h PRIVMSG #test :\x01ACTION waves at the balloon\x01");
    p.send(":carol!c@h NICK carol2");
    p.send(":dave!d@example.org PART #test :bye");
    p.send(":alice!a@h KICK #test bob :behave");
    p.send(":carol2!c@h QUIT :gone");
    p.send("@time=2026-12-19T10:00:00.000Z :alice!a@h TOPIC #test :new topic");
    p.send(":srv PING :end");
    assert_eq!(p.until("PONG"), "PONG end");
    ev.wait(
        "the last topic",
        |e| matches!(e, ModelEvent::BufferChanged { buffer } if buffer.topic == "new topic"),
    );

    let b = buffer(&s, id, "#test");
    let info = s.buffer(b).unwrap();
    assert!(info.joined);
    assert_eq!(info.topic_by, "alice");
    let mut members: Vec<(String, String)> = s
        .members(b)
        .into_iter()
        .map(|m| (m.prefix, m.nick))
        .collect();
    members.sort();
    assert_eq!(
        members,
        vec![("".into(), "me".into()), ("~".into(), "alice".into())]
    );
    let lines = kinds(&s, b);
    let summary: Vec<String> = lines
        .iter()
        .map(|(k, n, t, a)| {
            let parts = [format!("{k:?}"), n.clone(), t.clone(), a.join("|")];
            parts
                .into_iter()
                .filter(|x| !x.is_empty())
                .collect::<Vec<_>>()
                .join(" ")
        })
        .collect();
    let expected = [
        "Join me #test",
        "Topic The \x02topic\x02",
        "Join dave d@example.org",
        "Mode alice +o-v carol carol",
        "Privmsg bob hi me, and \x01",
        "Action bob waves at the balloon",
        "Nick carol carol2",
        "Part dave bye",
        "Kick alice bob|behave",
        "Quit carol2 gone",
        "Topic alice new topic",
    ];
    assert_eq!(summary, expected);
    let all = s.lines(b, 100);
    assert!(
        all[4].highlight && all[5].highlight,
        "nick and word highlight"
    );
    assert!(all[0].own);
    assert_eq!(all[1].code, "is");
    assert_eq!(all[10].time, 1797674400.0);
    // carol became op before she left: her MemberChanged said so
    ev.wait("carol op", |e| matches!(e, ModelEvent::MemberChanged { member, .. } if member.nick == "carol" && member.prefix == "@"));
    ev.wait("renamed", |e| matches!(e, ModelEvent::NickChanged { old, new, own: false, .. } if old == "carol" && new == "carol2"));
    drop(p);
    net.disconnect(None, false);
}

#[test]
fn queries_notices_ctcp_whois_and_bans() {
    let (s, ev, net, mut p) = setup();
    let id = net.id();
    p.until("JOIN #secret");
    p.send(":me!u@h JOIN #test");
    p.send(":bob!b@h PRIVMSG me :psst");
    p.send(":bob!b@h PRIVMSG me :\x01VERSION\x01");
    assert_eq!(
        p.until("NOTICE"),
        format!(
            "NOTICE bob :\x01VERSION Test on {}\x01",
            std::env::consts::OS
        )
    );
    p.send(":bob!b@h NICK robert");
    p.send(":NickServ!s@services NOTICE me :please identify");
    p.send(":irc.server NOTICE me :*** server notice");
    ev.wait(
        "the server notice",
        |e| matches!(e, ModelEvent::LineAdded { line, .. } if line.text.contains("server notice")),
    );

    let q = buffer(&s, id, "robert");
    assert_eq!(s.buffer(q).unwrap().kind, BufferKind::Query);
    let ql: Vec<(LineKind, String)> = s
        .lines(q, 10)
        .into_iter()
        .map(|l| (l.kind, l.text))
        .collect();
    assert_eq!(
        ql,
        vec![
            (LineKind::Privmsg, "psst".into()),
            (LineKind::Nick, "".into())
        ]
    );
    let server = s.networks()[0].server;
    let sl: Vec<(LineKind, String, String)> = s
        .lines(server, 100)
        .into_iter()
        .map(|l| (l.kind, l.code, l.text))
        .collect();
    assert!(sl.contains(&(LineKind::Ctcp, "request".into(), "".into())));
    assert!(
        sl.contains(&(LineKind::Notice, "".into(), "please identify".into())),
        "no query: the server window"
    );
    assert!(sl.contains(&(LineKind::Notice, "".into(), "*** server notice".into())));

    // we talk
    net.say(q, "hello there".into(), false);
    assert_eq!(p.line(), "PRIVMSG robert :hello there");
    net.say(server, "nope".into(), false);
    ev.wait(
        "no talking in the server window",
        |e| matches!(e, ModelEvent::LineAdded { line, .. } if line.code == "no-talk-here"),
    );
    net.message("carol".into(), "new query".into(), false);
    assert_eq!(p.line(), "PRIVMSG carol :new query");
    let c = buffer(&s, id, "carol");
    assert!(s.lines(c, 5)[0].own);

    // whois
    net.whois("dave".into(), Some(q), false);
    assert_eq!(p.line(), "WHOIS dave");
    p.send(":srv 311 me dave d example.org * :Dave D");
    p.send(":srv 319 me dave :@#a #b");
    p.send(":srv 330 me dave dave_acct :is logged in as");
    p.send(":srv 318 me dave :End of WHOIS");
    let w = ev.wait("Whois", |e| matches!(e, ModelEvent::Whois { .. }));
    let ModelEvent::Whois { info, .. } = w else {
        panic!()
    };
    assert_eq!(
        (info.ident.as_deref(), info.hostname.as_deref()),
        (Some("d"), Some("example.org"))
    );
    assert_eq!(info.channels.as_deref(), Some("@#a #b"));
    assert_eq!(info.account.as_deref(), Some("dave_acct"));
    assert!(
        s.lines(q, 20)
            .iter()
            .any(|l| l.kind == LineKind::Whois && l.code == "311")
    );
    net.whois("ghost".into(), None, false);
    p.until("WHOIS ghost");
    p.send(":srv 401 me ghost :No such nick");
    ev.wait(
        "Whois error",
        |e| matches!(e, ModelEvent::Whois { info, .. } if info.error && info.nick == "ghost"),
    );

    // a host, quietly
    net.lookup_host("erin".into());
    p.until("USERHOST erin");
    p.send(":srv 302 me :erin=+e@erin.example");
    ev.wait("UserHost", |e| matches!(e, ModelEvent::UserHost { nick, host, .. } if nick == "erin" && host == "e@erin.example"));

    // bans
    let t = buffer(&s, id, "#test");
    net.request_bans(t);
    assert_eq!(p.until("MODE"), "MODE #test +b");
    p.send(":srv 367 me #test *!*@bad alice 1700000000");
    p.send(":srv 367 me #test x!*@*");
    p.send(":srv 368 me #test :End");
    let bans = ev.wait("Bans", |e| matches!(e, ModelEvent::Bans { .. }));
    let ModelEvent::Bans { bans, .. } = bans else {
        panic!()
    };
    assert_eq!(bans.len(), 2);
    assert_eq!(
        (bans[0].set_by.as_str(), bans[0].time),
        ("alice", Some(1700000000))
    );

    // closing
    net.close(t, Some("later".into()));
    assert_eq!(p.line(), "PART #test later");
    ev.wait("removed", |e| *e == ModelEvent::BufferRemoved { buffer: t });
    net.disconnect(Some("bye".into()), false);
    assert_eq!(p.until("QUIT"), "QUIT bye");
    ev.wait("Disconnected", |e| matches!(e, ModelEvent::NetworkChanged { network } if network.status == NetStatus::Disconnected));
}

#[test]
fn typed_commands() {
    use balloon_core::commands::Input;
    let (session, ev, net, mut p) = setup();
    p.until("JOIN");
    p.send(":me!u@h JOIN #test");
    p.send(":srv 353 me = #test :me @op bot1 bot2 +carol");
    p.send(":srv 366 me #test :End");
    ev.wait(
        "members",
        |e| matches!(e, ModelEvent::MembersReset { members, .. } if members.len() == 5),
    );
    let id = net.id();
    let t = buffer(&session, id, "#test");
    let server = session.networks()[0].server;
    let typed = |text: &str| net.input(t, text.into());

    assert_eq!(typed("hello"), Input::Done);
    assert_eq!(p.until("PRIVMSG"), "PRIVMSG #test hello");
    typed("//etc is a path");
    assert_eq!(p.line(), "PRIVMSG #test :/etc is a path");
    typed("/me waves");
    assert_eq!(p.line(), "PRIVMSG #test :\x01ACTION waves\x01");
    typed("/op bot*");
    assert_eq!(p.line(), "MODE #test +oo bot1 bot2");
    typed("/devoice *");
    assert_eq!(p.line(), "MODE #test -v carol");
    typed("/kick bot1 go away");
    assert_eq!(p.line(), "KICK #test bot1 :go away");
    typed("/ban bot2");
    assert_eq!(p.line(), "MODE #test +b bot2!*@*");
    typed("/topic a new topic");
    assert_eq!(p.line(), "TOPIC #test :a new topic");
    typed("/part #test bye now");
    assert_eq!(p.line(), "PART #test :bye now");
    typed("/msg NickServ identify secret");
    assert_eq!(p.line(), "PRIVMSG NickServ :identify secret");
    typed("/notice bob psst");
    assert_eq!(p.line(), "NOTICE bob psst");
    typed("/ctcp bob version");
    assert_eq!(p.line(), "PRIVMSG bob \x01VERSION\x01");
    typed("/mode +i");
    assert_eq!(p.line(), "MODE #test +i");
    typed("/mode me +x");
    assert_eq!(p.line(), "MODE me +x");
    typed("/away lunch");
    assert_eq!(p.line(), "AWAY lunch");
    // ignoring: the list goes to the app; what they say does not come in
    assert_eq!(
        typed("/ignore Bot1"),
        Input::Ignore {
            network: id,
            masks: vec!["Bot1!*@*".into()]
        }
    );
    p.send(":bot1!b@h PRIVMSG #test :spam");
    p.send(":bot1!b@h INVITE me #elsewhere");
    p.send(":bot2!b@h PRIVMSG #test :hi");
    ev.wait(
        "bot2",
        |e| matches!(e, ModelEvent::LineAdded { line, .. } if line.nick == "bot2"),
    );
    let said: Vec<String> = session
        .lines(t, 100)
        .iter()
        .map(|l| l.nick.clone())
        .collect();
    assert!(!said.contains(&"bot1".to_string()));
    assert!(
        session
            .lines(server, 100)
            .iter()
            .all(|l| l.kind != LineKind::Invite)
    );
    assert!(matches!(typed("/unignore bot1"), Input::Ignore { masks, .. } if masks.is_empty()));
    p.send(":bot1!b@h PRIVMSG #test :back");
    ev.wait(
        "bot1",
        |e| matches!(e, ModelEvent::LineAdded { line, .. } if line.nick == "bot1"),
    );
    // the channel list: collected, most people first, not shown as lines
    net.request_channels();
    assert_eq!(p.until("LIST"), "LIST");
    p.send(":srv 321 me Channel :Users Name");
    p.send(":srv 322 me #small 2 :a \x02small\x02 one");
    p.send(":srv 322 me #big 40 :the big one");
    p.send(":srv 323 me :End of /LIST");
    ev.wait("channels", |e| {
        matches!(e, ModelEvent::Channels { channels, .. }
            if channels.len() == 2 && channels[0].name == "#big" && channels[1].topic == "a small one")
    });
    typed("/frobnicate x y");
    assert_eq!(p.line(), "frobnicate x y");

    // the app's part
    let Input::Open { buffer: j } = typed("/join other") else {
        panic!()
    };
    assert_eq!(p.line(), "JOIN #other");
    assert_eq!(session.buffer(j).unwrap().name, "#other");
    let Input::Open { buffer: q } = typed("/query bob hi bob") else {
        panic!()
    };
    assert_eq!(p.line(), "PRIVMSG bob :hi bob");
    assert_eq!(session.buffer(q).unwrap().kind, BufferKind::Query);
    assert_eq!(typed("/whois bob"), Input::Whois { nick: "bob".into() });
    assert_eq!(p.line(), "WHOIS bob");
    assert_eq!(typed("/banlist"), Input::Bans { buffer: t });
    assert_eq!(net.input(server, "/banlist".into()), Input::Done); // not a channel: The server's /banlist
    assert_eq!(p.line(), "banlist");
    assert_eq!(typed("/close"), Input::Close { buffer: t });
    assert_eq!(
        typed("/appear bob"),
        Input::Appear {
            buffer: t,
            character: "bob".into()
        }
    );
    assert_eq!(typed("/clear"), Input::Clear { buffer: t });
    assert!(session.lines(t, 100).is_empty());
    typed("/op nobody*");
    let l = session.lines(t, 100);
    assert_eq!(
        (l[0].kind, l[0].code.as_str()),
        (LineKind::Info, "no-one-for-mode")
    );
    let sent = session
        .lines(server, 100)
        .into_iter()
        .find(|l| l.code == "sent")
        .unwrap();
    assert_eq!(sent.args, vec!["NickServ", "identify secret"]);
    typed("/quit see you");
    assert_eq!(p.line(), "QUIT :see you");
}
