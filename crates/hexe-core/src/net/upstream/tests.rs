//! Tests for reading, routing and the handshakes with a hostile proxy.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use proptest::prelude::*;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

use super::wire::{connect_reply, ConnectReply, MAX_CONNECT_HEAD};
use super::*;
use crate::http::HttpMessage;

fn addr(s: &str) -> ProxyAddr {
    s.parse().unwrap()
}

fn config(http: &str, https: &str, rules: &[&str]) -> UpstreamConfig {
    let rules: Vec<String> = rules.iter().map(|r| (*r).to_owned()).collect();
    UpstreamConfig::read(http, https, &rules, false)
}

/// The proxy a request to `url`-like parts takes, `direct` or `refused`.
fn way(up: &Upstream, scheme: Scheme, host: &str, port: u16) -> String {
    match up.route(&Target::new(scheme, host, port), None) {
        Ok(None) => "direct".into(),
        Ok(Some(hop)) => hop.addr.label(),
        Err(_) => "refused".into(),
    }
}

#[test]
fn addresses_are_read_and_written_back() {
    for (text, shown) in [
        ("http://127.0.0.1:3128", "http://127.0.0.1:3128"),
        ("HTTP://Proxy.Corp", "http://proxy.corp:8080"),
        ("socks5h://jump/", "socks5://jump:1080"),
        ("socks5://[::1]:9", "socks5://[::1]:9"),
        ("socks5://us%40er@jump:9", "socks5://us%40er@jump:9"),
    ] {
        let a = addr(text);
        assert_eq!(a.to_string(), shown);
        assert_eq!(addr(&a.to_string()), a);
    }
    assert_eq!(addr("socks5://me@jump:9").label(), "socks5://jump:9");
    for (text, why) in [
        ("http://me:hunter2@jump", UpstreamError::Password),
        ("https://jump", UpstreamError::TlsProxy),
        ("jump:3128", UpstreamError::Scheme),
        ("ftp://jump", UpstreamError::Scheme),
        ("http://", UpstreamError::Host),
        ("http://jump:0", UpstreamError::Host),
        ("http://jump:99999", UpstreamError::Host),
        ("http://jump/path", UpstreamError::Host),
        ("http://@jump", UpstreamError::User),
        ("http://a%0Ab@jump", UpstreamError::User),
        ("http://a%3Ab@jump", UpstreamError::User),
    ] {
        let e = text.parse::<ProxyAddr>().unwrap_err();
        assert_eq!(e, why, "{text}");
        assert!(!e.to_string().contains("hunter2"));
    }
}

#[test]
fn the_first_rule_wins_then_the_scheme_then_direct() {
    let up = Upstream::new(config(
        "http://web:1",
        "socks5://tls:2",
        &[
            "api.shop.test:8443 https http://first:3",
            "*.shop.test direct",
            "*.shop.test http://never:4",
            "10.0.0.0/8 socks5://jump:5",
            "[fd00::1]:81 http direct",
            r"re:db\d+\.test http://re:6",
        ],
    ));
    use Scheme::{Http, Https};
    for (scheme, host, port, want) in [
        (Https, "api.shop.test", 8443, "http://first:3"),
        (Http, "api.shop.test", 8443, "direct"),
        (Https, "api.shop.test", 443, "direct"),
        (Https, "SHOP.test.", 443, "socks5://tls:2"),
        (Http, "10.1.2.3", 80, "socks5://jump:5"),
        (Http, "fd00::1", 81, "direct"),
        (Http, "fd00::1", 82, "http://web:1"),
        (Http, "db7.test", 80, "http://re:6"),
        (Http, "other.test", 80, "http://web:1"),
        (Https, "other.test", 443, "socks5://tls:2"),
    ] {
        assert_eq!(way(&up, scheme, host, port), want, "{host}:{port}");
    }
    let off = Upstream::default();
    assert!(!off.is_active());
    assert_eq!(way(&off, Https, "other.test", 443), "direct");
}

/// The way of a name that a rule for an address may be meant for: never a
/// lookup, and never direct unless the user said so.
#[test]
fn a_name_does_not_slip_past_a_rule_for_an_address() {
    use Scheme::{Http, Https};
    let net = "10.0.0.0/8 socks5://jump:5";
    let up = Upstream::new(config("", "", &[net]));
    assert_eq!(way(&up, Http, "10.1.2.3", 80), "socks5://jump:5");
    assert_eq!(way(&up, Http, "192.0.2.1", 80), "direct");
    assert_eq!(way(&up, Http, "intranet.test", 80), "refused");
    assert_eq!(way(&up, Http, "localhost", 80), "direct");
    let e = up
        .route(&Target::new(Http, "intranet.test", 80), None)
        .unwrap_err()
        .to_string();
    assert!(e.contains("rule 1") && e.contains("* direct"), "{e}");
    // The user's word on names: before or behind the rule.
    let up = Upstream::new(config("", "", &["a.test direct", net, "*.b.test direct"]));
    assert_eq!(way(&up, Http, "a.test", 80), "direct");
    assert_eq!(way(&up, Http, "x.b.test", 80), "direct");
    assert_eq!(way(&up, Http, "c.test", 80), "refused");
    let up = Upstream::new(config("", "", &[net, "* direct"]));
    assert_eq!(way(&up, Http, "c.test", 80), "direct");
    // A proxy for everything resolves the name itself.
    let up = Upstream::new(config("http://web:1", "", &[net]));
    assert_eq!(way(&up, Http, "c.test", 80), "http://web:1");
    assert_eq!(way(&up, Https, "c.test", 443), "refused");
    // Only targets the rule could be for; a `direct` rule guards nothing.
    let up = Upstream::new(config("", "", &["10.0.0.1:81 http socks5://jump:5"]));
    assert_eq!(way(&up, Http, "c.test", 80), "direct");
    assert_eq!(way(&up, Https, "c.test", 81), "direct");
    assert_eq!(way(&up, Http, "c.test", 81), "refused");
    let up = Upstream::new(config("", "", &["10.0.0.0/8 direct"]));
    assert_eq!(way(&up, Http, "c.test", 80), "direct");
    // `localhost` is a loopback address without a lookup.
    let up = Upstream::new(config("", "", &["127.0.0.0/8 http://p:1"]));
    assert_eq!(way(&up, Http, "localhost", 80), "http://p:1");
}

#[test]
fn a_password_in_a_text_can_be_taken_out() {
    for (text, shown, clean) in [
        ("http://me:pw@p:1", "http://me:•••@p:1", "http://me@p:1"),
        (
            "*.x.test http http://me:p:w@d@p:1",
            "*.x.test http http://me:•••@p:1",
            "*.x.test http http://me@p:1",
        ),
        ("a.test me:pw@p:1", "a.test me:•••@p:1", "a.test me@p:1"),
        // Without a scheme a blank may be part of the password.
        ("a.test me:p w@p:1", "a.test me:•••@p:1", "a.test me@p:1"),
        ("me:p:w d@p:1", "me:•••@p:1", "me@p:1"),
        ("me:x://y@p:1", "me:•••@p:1", "me@p:1"),
        ("a.test:81 me:pw@p:1", "a.test:•••@p:1", "a.test@p:1"),
        ("http://me:p w@p:1", "http://me:•••@p:1", "http://me@p:1"),
        ("http://me@p:1", "http://me@p:1", "http://me@p:1"),
        ("a.test:81 direct", "a.test:81 direct", "a.test:81 direct"),
    ] {
        assert_eq!(without_password(text, "•••"), shown);
        assert_eq!(without_password(text, ""), clean);
    }
}

#[test]
fn the_global_setting_leaves_loopback_alone_but_a_rule_does_not() {
    let hosts = [
        "127.0.0.1",
        "127.9.9.9",
        "::1",
        "::ffff:127.0.0.1",
        "0.0.0.0",
        "localhost",
        "a.localhost",
    ];
    let up = Upstream::new(config("http://p:1", "http://p:1", &[]));
    for h in hosts {
        assert_eq!(way(&up, Scheme::Http, h, 80), "direct", "{h}");
    }
    assert_eq!(way(&up, Scheme::Http, "192.168.1.1", 80), "http://p:1");
    let up = Upstream::new(config("", "", &["* http://p:1"]));
    for h in hosts {
        assert_eq!(way(&up, Scheme::Http, h, 80), "http://p:1", "{h}");
    }
}

#[test]
fn a_pinned_target_is_matched_by_its_names_too() {
    let up = Upstream::new(config("", "", &["*.shop.test http://p:1"]));
    let mut t = Target::new(Scheme::Https, "203.0.113.9", 443);
    assert!(up.route(&t, None).unwrap().is_none());
    assert!(up.route(&t, Some("a.shop.test")).unwrap().is_some());
    t.sni_override = Some("a.shop.test".into());
    assert!(up.route(&t, None).unwrap().is_some());
}

#[test]
fn what_cannot_be_read_refuses_instead_of_going_direct() {
    let up = Upstream::new(config("htp://typo", "", &[]));
    assert!(up.is_active());
    assert_eq!(way(&up, Scheme::Http, "a.test", 80), "refused");
    assert_eq!(way(&up, Scheme::Https, "a.test", 443), "direct");
    // Nobody knows which targets a broken rule was for.
    let up = Upstream::new(config("", "", &["a.test direct", "b.test htp://x"]));
    assert_eq!(way(&up, Scheme::Http, "a.test", 80), "direct");
    assert_eq!(way(&up, Scheme::Http, "c.test", 80), "refused");
    // A target no rule can be compared with.
    let up = Upstream::new(config("", "", &["b.test http://x"]));
    assert_eq!(way(&up, Scheme::Http, &"a".repeat(300), 80), "refused");
    // The whole file is unreadable.
    let up = Upstream::new(UpstreamConfig {
        blocked: true,
        ..UpstreamConfig::default()
    });
    assert_eq!(way(&up, Scheme::Https, "a.test", 443), "refused");
    assert_eq!(way(&up, Scheme::Http, "127.0.0.1", 80), "direct");
    for bad in [
        "a.test",
        "a.test http direct now",
        "a.test ftp direct",
        "a.test: direct",
        "a.test:99999 direct",
        "*.10.0.0.1 direct",
        "re:( direct",
        "a.test http://u:hunter2@p",
    ] {
        let e = bad.parse::<UpstreamRule>().unwrap_err();
        assert!(!e.to_string().contains("hunter2"), "{e}");
    }
}

#[test]
fn passwords_are_asked_for_once_and_never_shown() {
    let up = Upstream::default();
    let c = config("http://me@p:1", "http://me@p:1", &["x.test socks5://q:2"]);
    let missing = up.set_config(c.clone());
    assert_eq!(missing.len(), 1);
    assert_eq!(up.passwords()[0].1, None);
    let hop = |up: &Upstream| {
        up.route(&Target::new(Scheme::Http, "a.test", 80), None)
            .unwrap()
            .unwrap()
    };
    assert_eq!(hop(&up).login(), Err(ProxyFailure::PasswordLoading));
    up.set_password(&missing[0], None);
    assert_eq!(hop(&up).login(), Err(ProxyFailure::NoPassword));
    let before = up.generation();
    up.set_password(&missing[0], Some(Secret::new("CANARY-1")));
    assert!(up.generation() > before, "kept connections are out of date");
    assert_eq!(hop(&up).login(), Ok(Some(("me", "CANARY-1"))));
    // The same configuration again changes nothing; another keeps the
    // password it already has.
    assert!(up.set_config(c).is_empty());
    assert!(up.set_config(config("http://me@p:1", "", &[])).is_empty());
    assert_eq!(up.passwords()[0].1, Some(true));
    let shown = format!("{up:?} {:?} {:?}", hop(&up), up.config());
    assert!(!shown.contains("CANARY"), "{shown}");
}

/// Only the user takes back that a login was refused: with another one, or
/// by asking for it.
#[test]
fn a_refused_login_is_forgotten_only_by_the_user() {
    let up = Upstream::new(config("http://me@p:1", "socks5://me@p:1", &[]));
    let refused = || {
        [Scheme::Http, Scheme::Https].map(|s| {
            let hop = up.route(&Target::new(s, "a.test", 80), None);
            hop.unwrap().unwrap().is_refused()
        })
    };
    let set = |password: &str| {
        for (p, _) in up.passwords() {
            up.set_password(&p, Some(Secret::new(password)));
        }
    };
    set("one");
    let refuse = || {
        let hop = up.route(&Target::new(Scheme::Http, "a.test", 80), None);
        hop.unwrap().unwrap().refuse();
    };
    refuse();
    assert_eq!(refused(), [true, false], "another proxy, another account");
    // A rule for somebody else, the keychain, the same password again.
    let more = ["b.test direct"];
    up.set_config(config("http://me@p:1", "socks5://me@p:1", &more));
    up.password_loaded(&addr("http://me@p:1"), Some(Secret::new("two")));
    set("one");
    assert_eq!(refused(), [true, false]);
    up.allow_login_again("socks5://p:1");
    assert!(refused()[0]);
    up.allow_login_again("http://p:1");
    assert!(!refused()[0]);
    refuse();
    set("two");
    assert!(!refused()[0]);
}

fn hop(text: &str, password: Option<&str>) -> Hop {
    Hop {
        addr: Arc::new(addr(text)),
        password: password.map(|p| Password::Known(Secret::new(p), Login::default())),
        own: OwnListeners::default(),
    }
}

#[test]
fn only_ordinary_requests_take_the_absolute_form() {
    let t = Target::new(Scheme::Http, "a.test", 8080);
    let auth = wire::auth_line(&hop("http://me@p", Some("CANARY"))).unwrap();
    assert!(!format!("{auth:?}").contains("Basic"));
    let form = |raw: &str| {
        wire::absolute_form(&HttpMessage::request(raw.to_owned()), &t, &auth)
            .map(|b| String::from_utf8(b.to_vec()).unwrap())
    };
    assert_eq!(
        form("POST /x?q=http://y HTTP/1.1\r\nhOst:  a.test:8080\r\nContent-Length: 2\r\n\r\nhi")
            .unwrap(),
        "POST http://a.test:8080/x?q=http://y HTTP/1.1\r\n\
         Proxy-Authorization: Basic bWU6Q0FOQVJZ\r\n\
         hOst:  a.test:8080\r\nContent-Length: 2\r\n\r\nhi"
    );
    // The rest of a request with the right `Host`.
    let named = |line: &str, rest: &str| form(&format!("{line}\r\nHost: a.test:8080\r\n{rest}"));
    // A body still on its way is fine.
    let post = "POST / HTTP/1.1";
    assert!(named(post, "Content-Length: 9\r\n\r\nhi").is_some());
    assert!(named(post, "Transfer-Encoding: chunked\r\n\r\n5\r\nhel").is_some());
    // A proxy would write another `Host` than HEXE shows.
    for hosts in [
        "",
        "Host: a.test\r\n",
        "Host: A.test:8080\r\n",
        "Host: b.test\r\n",
        "Host:\r\n",
        "Host: a.test:8080\r\nHost: a.test:8080\r\n",
        "Host: a.test:8080\r\nhost: b.test\r\n",
        "Host : a.test:8080\r\n",
        "Host:\r\n a.test:8080\r\n",
    ] {
        let raw = format!("GET / HTTP/1.1\r\n{hosts}\r\n");
        assert!(form(&raw).is_none(), "{raw:?}");
    }
    for raw in [
        "GET http://b.test/ HTTP/1.1\r\n\r\n",
        "OPTIONS * HTTP/1.1\r\n\r\n",
        "CONNECT b.test:443 HTTP/1.1\r\n\r\n",
        "GET /a b HTTP/1.1\r\n\r\n",
        "GET / HTTP/1.1\n\n",
        "GET / HTTP/2.5\r\n\r\n",
        " GET / HTTP/1.1\r\n\r\n",
        "GET /\r\n\r\n",
        "GET / HTTP/1.1\r\nUpgrade: websocket\r\n\r\n",
        "GET / HTTP/1.1\r\nProxy-Authorization: Basic eA==\r\n\r\n",
        "POST / HTTP/1.1\r\nContent-Length: 1\r\nTransfer-Encoding: chunked\r\n\r\n0\r\n\r\n",
        "POST / HTTP/1.1\r\nContent-Length: 1\r\n\r\nxGET http://b.test/ HTTP/1.1\r\n\r\n",
        "GET / HTTP/1.1\r\n\r\nGET http://b.test/ HTTP/1.1\r\n\r\n",
        "POST / HTTP/1.1\r\nTransfer-Encoding: chunked\r\n\r\n0\r\n\r\nGET",
    ] {
        // Refused for its own reason, not for the missing `Host`.
        let raw = raw.replacen("\r\n", "\r\nHost: a.test:8080\r\n", 1);
        assert!(form(&raw).is_none(), "{raw:?}");
    }
}

#[test]
fn connect_replies() {
    let ok = b"HTTP/1.1 200 fine\r\nX: y\r\n\r\nearly";
    assert_eq!(connect_reply(ok), ConnectReply::Status(200, 27));
    assert_eq!(connect_reply(&ok[..20]), ConnectReply::More);
    assert_eq!(
        connect_reply(b"HTTP/1.1 100 \r\n\r\nHTTP/1.0 407\n\n"),
        ConnectReply::Status(407, 31)
    );
    for bad in [
        &b"SSH-2.0-x\r\n"[..],
        b"HTTP/2 200\r\n\r\n",
        b"HTTP/1.1 20\r\n\r\n",
        b"HTTP/1.1 +20 x\r\n\r\n",
        b"HTTP/1.1 101 x\r\n\r\n",
    ] {
        assert_eq!(connect_reply(bad), ConnectReply::Bad);
    }
}

/// Runs a handshake against a proxy that says `answer` in pieces of `cut`
/// bytes and then closes (or, with `endless`, never stops).
async fn against(kind: ProxyKind, answer: Vec<u8>, cut: usize, endless: bool) -> (bool, Vec<u8>) {
    let (mine, theirs) = tokio::io::duplex(64);
    let (mut from, mut to) = tokio::io::split(theirs);
    let sink = tokio::spawn(async move {
        let mut buf = [0u8; 256];
        while matches!(from.read(&mut buf).await, Ok(n) if n > 0) {}
    });
    let talk = tokio::spawn(async move {
        loop {
            for piece in answer.chunks(cut.max(1)) {
                if to.write_all(piece).await.is_err() {
                    return;
                }
                tokio::task::yield_now().await;
            }
            if !endless || answer.is_empty() {
                let _ = to.shutdown().await;
                return;
            }
        }
    });
    let target = Target::new(Scheme::Https, "a.test", 443);
    let work = async {
        match kind {
            ProxyKind::Http => {
                wire::http_connect(mine, &hop("http://me@p", Some("pw")), &target).await
            }
            ProxyKind::Socks5 => {
                let mut io = mine;
                wire::socks5_connect(
                    &mut io,
                    &hop("socks5://me@p", Some("pw")),
                    &target,
                    &mut None,
                )
                .await
                .map(|()| Box::new(io) as crate::net::io::BoxIo)
            }
        }
    };
    let done = tokio::time::timeout(Duration::from_secs(5), work)
        .await
        .expect("a proxy's answer is bounded");
    let out = match done {
        Ok(mut io) if !endless => {
            let mut rest = Vec::new();
            let _ = io.read_to_end(&mut rest).await;
            (true, rest)
        }
        Ok(_) => (true, Vec::new()),
        Err(_) => (false, Vec::new()),
    };
    talk.abort();
    sink.abort();
    out
}

fn run<T>(f: impl std::future::Future<Output = T>) -> T {
    tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build()
        .unwrap()
        .block_on(f)
}

/// What the target says right behind the proxy's answer.
fn socks_ok(kind: u8, bound: &[u8], early: &[u8]) -> Vec<u8> {
    let mut v = vec![5, 2, 1, 0, 5, 0, 0, kind];
    v.extend_from_slice(bound);
    v.extend_from_slice(&[0, 80]);
    v.extend_from_slice(early);
    v
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(96))]

    /// Any bytes, in any pieces, without end or cut off: an answer or an
    /// error, in bounded time.
    #[test]
    fn hostile_answers_end(
        answer in prop_oneof![
            proptest::collection::vec(any::<u8>(), 0..600),
            "HTTP/1\\.1 [0-9]{1,4} ?[ -~\r\n]{0,200}".prop_map(String::into_bytes),
            proptest::collection::vec(any::<u8>(), 0..300).prop_map(|t| {
                [&[5u8, 2, 1, 0, 5, 0, 0][..], &t].concat()
            }),
        ],
        cut in 1usize..40,
        endless in any::<bool>(),
        socks in any::<bool>(),
    ) {
        let kind = if socks { ProxyKind::Socks5 } else { ProxyKind::Http };
        run(against(kind, answer, cut, endless));
    }

    /// However the good answer is split, the target's first bytes follow.
    #[test]
    fn early_bytes_of_the_target_survive(
        early in proptest::collection::vec(any::<u8>(), 0..200),
        name in proptest::collection::vec(any::<u8>(), 0..=255),
        cut in 1usize..64,
    ) {
        let http = [&b"HTTP/1.1 100 wait\r\n\r\nHTTP/1.1 200 ok\r\nA: b\r\n\r\n"[..], &early].concat();
        prop_assert_eq!(run(against(ProxyKind::Http, http, cut, false)), (true, early.clone()));
        let len = u8::try_from(name.len()).unwrap();
        for (kind, bound) in [
            (1, vec![0; 4]),
            (4, vec![0; 16]),
            (3, [&[len][..], &name].concat()),
        ] {
            let got = run(against(ProxyKind::Socks5, socks_ok(kind, &bound, &early), cut, false));
            prop_assert_eq!(got, (true, early.clone()));
        }
    }

    #[test]
    fn connect_reply_never_panics_and_ends_inside(buf in proptest::collection::vec(any::<u8>(), 0..400)) {
        if let ConnectReply::Status(code, end) = connect_reply(&buf) {
            prop_assert!(end <= buf.len() && (200..=999).contains(&code));
        }
    }

    #[test]
    fn reading_settings_never_panics(s in "\\PC{0,60}") {
        let _ = Way::read(&s);
        let _ = s.parse::<UpstreamRule>();
    }
}

#[test]
fn an_endless_head_is_cut_off() {
    let line = b"HTTP/1.1 200 ok\r\nA: b\r\n".to_vec();
    assert!(!run(against(ProxyKind::Http, line, 64, true)).0);
    let mut long = b"HTTP/1.1 200 ok\r\nA: ".to_vec();
    long.resize(MAX_CONNECT_HEAD + 100, b'a');
    long.extend_from_slice(b"\r\n\r\n");
    assert!(!run(against(ProxyKind::Http, long, 60, false)).0);
}
