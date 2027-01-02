//! L7 template builder tests: precedence, carry/drop rules, scope, pinning,
//! the ffuf command line, the store glue, and hostile history bytes.

use std::net::IpAddr;
use std::time::{Duration, SystemTime};

use proptest::prelude::*;

use super::*;
use crate::assets::{HostId, Hostname, HostnameSource};
use crate::history::{
    EntryTimings, HistoryOutcome, HistoryStore, NewEntry, StoreOptions, ToolSource,
};
use crate::tools::AlwaysAllow;

/// `Allowed` for these hosts, `Denied` for `excluded.example`, else out of
/// scope.
#[derive(Debug)]
struct Only(&'static [&'static str]);

impl TargetPolicy for Only {
    fn check(&self, host: &str) -> Decision {
        if self.0.contains(&host) {
            Decision::Allowed
        } else if host == "excluded.example" {
            Decision::Denied
        } else {
            Decision::NeedsConfirmation
        }
    }
}

const APP: Only = Only(&["app.example", "192.0.2.10"]);

fn host(ip: Option<&str>) -> Host {
    Host {
        id: HostId(1),
        addresses: ip
            .and_then(|a| a.parse::<IpAddr>().ok())
            .into_iter()
            .collect(),
        mac: None,
        hostnames: vec![Hostname {
            name: "app.example".into(),
            source: HostnameSource::User,
            validated: true,
        }],
        os: None,
        os_accuracy: None,
        os_cpe: Vec::new(),
        state: "up".into(),
        scripts: Vec::new(),
        first_seen: SystemTime::UNIX_EPOCH,
        last_seen: SystemTime::UNIX_EPOCH,
        last_import: None,
        notes: String::new(),
    }
}

fn spot(url: &str) -> UrlSpot {
    match UrlSpot::for_url(url, Some(&host(Some("192.0.2.10")))) {
        Ok(s) => s,
        Err(e) => panic!("{e}"),
    }
}

fn summary(
    id: i64,
    source: ToolSource,
    origin: (&str, &str, u16),
    status: Option<u16>,
) -> HistorySummary {
    let scheme = if origin.0 == "https" {
        Scheme::Https
    } else {
        Scheme::Http
    };
    HistorySummary {
        id: HistoryId(id),
        source,
        exchange_id: None,
        started: SystemTime::UNIX_EPOCH + Duration::from_secs(u64::try_from(id).unwrap_or(0)),
        completed: None,
        timings: EntryTimings::default(),
        client_addr: None,
        scheme,
        host: origin.1.to_owned(),
        port: origin.2,
        method: "GET".into(),
        url: format!("/page{id}"),
        http_version: Some("HTTP/1.1".into()),
        status,
        request_len: 0,
        response_len: None,
        mime: None,
        media_type: None,
        title: None,
        has_params: false,
        tls: scheme == Scheme::Https,
        outcome: HistoryOutcome::Completed,
        error: None,
        request_truncated: false,
        response_truncated: false,
        oversize: false,
        comment: None,
        highlight: None,
        uuid: None,
        parent_id: None,
        origin_ref: None,
        session_id: None,
        listener_port: None,
        rewritten_by: None,
        wire: Default::default(),
        tags: Vec::new(),
    }
}

const ORIGIN: (&str, &str, u16) = ("https", "app.example", 443);

fn row(id: i64, status: Option<u16>, raw: &str) -> (HistorySummary, Bytes) {
    (
        summary(id, ToolSource::Proxy, ORIGIN, status),
        Bytes::from(raw.as_bytes().to_vec()),
    )
}

const SESSION: &str = "POST /login?next=/ HTTP/1.1\r\nHost: app.example\r\nUser-Agent: Mozilla/5.0\r\nAccept: text/html\r\nAccept-Language: en\r\nCookie: sid=abc\r\nAuthorization: Bearer t0k\r\nX-Api-Key: k1\r\nContent-Type: application/x-www-form-urlencoded\r\nContent-Length: 7\r\nIf-None-Match: \"e1\"\r\nIf-Modified-Since: Mon, 01 Jan 2024 00:00:00 GMT\r\nRange: bytes=0-10\r\nConnection: keep-alive\r\nTransfer-Encoding: chunked\r\nUpgrade: h2c\r\nProxy-Authorization: Basic eA==\r\nSec-WebSocket-Key: x\r\n\r\na=1&b=2";
const ANON: &str =
    "GET /static/app.js HTTP/1.1\r\nHost: app.example\r\nUser-Agent: Mozilla/5.0\r\n\r\n";

fn text(t: &Templated) -> String {
    String::from_utf8_lossy(t.request.as_bytes()).into_owned()
}

fn built(
    pick: TemplatePick,
    rows: &[(HistorySummary, Bytes)],
    ffuf: Option<&FfufRequest>,
) -> Templated {
    match build(
        &spot("https://app.example/admin?x=1"),
        pick,
        rows,
        ffuf,
        &APP,
    ) {
        Ok(t) => t,
        Err(e) => panic!("{e}"),
    }
}

fn ffuf() -> FfufRequest {
    FfufRequest {
        job: JobId(7),
        method: None,
        headers: vec![("X-Token".into(), b"fromffuf".to_vec())],
    }
}

#[test]
fn carries_the_session_and_drops_body_conditions_and_hop_headers() {
    let rows = [row(5, Some(200), SESSION)];
    let t = built(TemplatePick::Auto(TemplateMode::Session), &rows, None);
    assert_eq!(
        text(&t),
        "GET /admin?x=1 HTTP/1.1\r\nHost: app.example\r\nUser-Agent: Mozilla/5.0\r\nAccept: text/html\r\nAccept-Language: en\r\nCookie: sid=abc\r\nAuthorization: Bearer t0k\r\nX-Api-Key: k1\r\n\r\n"
    );
    let TemplateSource::History {
        id,
        carried,
        picked,
        ..
    } = &t.source
    else {
        panic!("{:?}", t.source);
    };
    assert_eq!(*id, HistoryId(5));
    assert!(!picked);
    assert_eq!(carried, &["Cookie", "Authorization", "X-Api-Key"]);
    // Pinned to the scanned address, the name in Host and SNI.
    assert_eq!(t.target.host, "192.0.2.10");
    assert_eq!(t.target.sni_override.as_deref(), Some("app.example"));
    // The history bytes are untouched.
    assert_eq!(rows[0].1, Bytes::from(SESSION.as_bytes().to_vec()));
}

#[test]
fn precedence_pick_then_history_then_ffuf_then_plain() {
    let rows = [row(3, Some(200), ANON), row(9, Some(200), SESSION)];
    let f = ffuf();
    // 1. The explicit pick wins over a better row.
    let t = built(TemplatePick::History(HistoryId(3)), &rows, Some(&f));
    assert!(matches!(
        t.source,
        TemplateSource::History {
            id: HistoryId(3),
            picked: true,
            ..
        }
    ));
    // 2. History beats the ffuf request.
    let t = built(TemplatePick::Auto(TemplateMode::Session), &rows, Some(&f));
    assert!(matches!(
        t.source,
        TemplateSource::History {
            id: HistoryId(9),
            ..
        }
    ));
    // 3. Without history, the ffuf run's request.
    let t = built(TemplatePick::Auto(TemplateMode::Session), &[], Some(&f));
    assert_eq!(
        t.source,
        TemplateSource::Ffuf {
            job: JobId(7),
            carried: vec!["X-Token".into()]
        }
    );
    assert!(
        text(&t).contains("\r\nX-Token: fromffuf\r\n"),
        "{}",
        text(&t)
    );
    // 4. Else a bare GET.
    let t = built(TemplatePick::Auto(TemplateMode::Session), &[], None);
    assert_eq!(t.source, TemplateSource::Plain(PlainWhy::NoHistory));
    assert_eq!(
        text(&t),
        "GET /admin?x=1 HTTP/1.1\r\nHost: app.example\r\nAccept: */*\r\nConnection: close\r\n\r\n"
    );
    // The setting and the user's Plain pick skip history.
    let t = built(TemplatePick::Auto(TemplateMode::Plain), &rows, Some(&f));
    assert_eq!(t.source, TemplateSource::Plain(PlainWhy::Setting));
    assert_eq!(t.candidates.len(), 2, "the picker still offers history");
    let t = built(TemplatePick::Plain, &rows, Some(&f));
    assert_eq!(t.source, TemplateSource::Plain(PlainWhy::Chosen));
}

#[test]
fn ranking_prefers_a_session_with_2xx_then_newest() {
    let anon_new = row(20, Some(200), ANON);
    let session_302 = row(10, Some(302), SESSION);
    let session_200 = row(8, Some(200), SESSION);
    let session_200_old = row(2, Some(200), SESSION);
    let s = spot("https://app.example/");
    let pick =
        |rows: &[(HistorySummary, Bytes)]| best_candidate(&s, rows, &APP).map(|(s, _)| s.id.0);
    assert_eq!(
        pick(&[
            anon_new.clone(),
            session_302.clone(),
            session_200.clone(),
            session_200_old
        ]),
        Some(8)
    );
    assert_eq!(pick(&[anon_new.clone(), session_302.clone()]), Some(10));
    assert_eq!(pick(&[anon_new.clone(), row(1, Some(500), ANON)]), Some(20));
    // An empty Cookie is no session.
    let empty = row(30, Some(200), "GET / HTTP/1.1\r\nCookie: \r\n\r\n");
    assert_eq!(pick(&[empty, row(4, Some(200), SESSION)]), Some(4));
    // Candidates list newest first, with the session flag.
    let c = candidates(&s, &[session_200, anon_new], &APP);
    assert_eq!(
        c.iter().map(|c| (c.id.0, c.session)).collect::<Vec<_>>(),
        vec![(20, false), (8, true)]
    );
}

#[test]
fn other_origins_tools_and_out_of_scope_hosts_are_never_templates() {
    let other_port = (
        summary(
            50,
            ToolSource::Proxy,
            ("https", "app.example", 8443),
            Some(200),
        ),
        Bytes::from_static(SESSION.as_bytes()),
    );
    let other_scheme = (
        summary(
            51,
            ToolSource::Proxy,
            ("http", "app.example", 443),
            Some(200),
        ),
        Bytes::from_static(SESSION.as_bytes()),
    );
    let ritual = (
        summary(52, ToolSource::Ritual, ORIGIN, Some(200)),
        Bytes::from_static(SESSION.as_bytes()),
    );
    let rows = [other_port, other_scheme, ritual];
    let t = built(TemplatePick::Auto(TemplateMode::Session), &rows, None);
    assert_eq!(t.source, TemplateSource::Plain(PlainWhy::NoHistory));
    assert!(t.candidates.is_empty());
    assert_eq!(
        build(
            &spot("https://app.example/"),
            TemplatePick::History(HistoryId(50)),
            &rows,
            None,
            &APP
        ),
        Err(TemplateError::OtherOrigin(HistoryId(50)))
    );
    assert_eq!(
        build(
            &spot("https://app.example/"),
            TemplatePick::History(HistoryId(99)),
            &rows,
            None,
            &APP
        ),
        Err(TemplateError::Gone(HistoryId(99)))
    );

    // Same origin, host out of scope: never picked, not even explicitly.
    let rows = [row(5, Some(200), SESSION)];
    for policy in [&Only(&[]) as &dyn TargetPolicy, &Only(&["192.0.2.10"])] {
        let s = spot("https://app.example/");
        let t = match build(
            &s,
            TemplatePick::Auto(TemplateMode::Session),
            &rows,
            None,
            policy,
        ) {
            Ok(t) => t,
            Err(e) => panic!("{e}"),
        };
        assert_eq!(t.source, TemplateSource::Plain(PlainWhy::OutOfScope));
        assert!(t.candidates.is_empty());
        assert_eq!(
            build(&s, TemplatePick::History(HistoryId(5)), &rows, None, policy),
            Err(TemplateError::OutOfScope(HistoryId(5)))
        );
    }
    // Recast rows count too, case-insensitively by host.
    let recast = (
        summary(
            6,
            ToolSource::Recast,
            ("https", "App.Example", 443),
            Some(200),
        ),
        Bytes::from_static(SESSION.as_bytes()),
    );
    let t = built(TemplatePick::Auto(TemplateMode::Session), &[recast], None);
    assert!(matches!(
        t.source,
        TemplateSource::History {
            id: HistoryId(6),
            ..
        }
    ));
}

#[test]
fn a_head_without_its_blank_line_is_not_used() {
    let cut = row(
        5,
        Some(200),
        "GET / HTTP/1.1\r\nCookie: sid=abc\r\nX-Half: va",
    );
    let t = built(
        TemplatePick::Auto(TemplateMode::Session),
        std::slice::from_ref(&cut),
        None,
    );
    assert_eq!(t.source, TemplateSource::Plain(PlainWhy::NoHistory));
    assert_eq!(
        build(
            &spot("https://app.example/"),
            TemplatePick::History(HistoryId(5)),
            &[cut],
            None,
            &APP
        ),
        Err(TemplateError::Unusable(HistoryId(5)))
    );
    // Bare-LF heads and HTTP/2 text (lowercase names) work.
    let lf = row(
        6,
        Some(200),
        "GET / HTTP/2\nhost: app.example\ncookie: a=1\nx-csrf: z\n\n",
    );
    let t = built(TemplatePick::Auto(TemplateMode::Session), &[lf], None);
    assert_eq!(
        text(&t),
        "GET /admin?x=1 HTTP/1.1\r\nHost: app.example\r\ncookie: a=1\r\nx-csrf: z\r\n\r\n"
    );
    assert_eq!(t.source.carried(), ["Cookie", "X-Csrf"]);
}

#[test]
fn hostile_header_lines_are_skipped() {
    let raw = "GET / HTTP/1.1\r\n:authority: evil\r\nBad Name: 1\r\nNoColon\r\nX-Folded: a\r\n b\r\nX-Nul: a\0b\r\nX-Ok: fine\r\n\r\n";
    let t = built(
        TemplatePick::Auto(TemplateMode::Session),
        &[row(1, Some(200), raw)],
        None,
    );
    let s = text(&t);
    assert!(s.contains("\r\nX-Ok: fine\r\n"), "{s}");
    for bad in [":authority", "Bad Name", "NoColon", "X-Folded", "X-Nul"] {
        assert!(!s.contains(bad), "{bad} in {s}");
    }
    assert_eq!(s.matches("\r\n\r\n").count(), 1);
}

#[test]
fn pinning_never_needs_a_lookup() {
    // A name connects to the scanned address; SNI only over TLS.
    let s = spot("http://app.example:8080/a");
    assert_eq!(s.target, Target::new(Scheme::Http, "192.0.2.10", 8080));
    assert_eq!(s.authority(), "app.example:8080");
    assert_eq!(s.url(), "http://app.example:8080/a");
    // An IP literal connects there.
    let s = spot("https://[2001:db8::1]/x");
    assert_eq!(s.target.host, "2001:db8::1");
    assert_eq!(s.target.sni_override, None);
    assert_eq!(s.authority(), "[2001:db8::1]");
    // No scanned address (or no host): the validated name, as the example
    // request does.
    let s = UrlSpot::for_url("https://app.example/", Some(&host(None)));
    assert_eq!(s.map(|s| s.target.host), Ok("app.example".to_owned()));
    let s = UrlSpot::for_url("https://app.example/", None);
    assert_eq!(s.map(|s| s.target.host), Ok("app.example".to_owned()));
    // Hostile URLs are refused.
    for bad in [
        "ftp://app.example/",
        "http://app.example/a b",
        "http://a\r\nb/",
        "",
    ] {
        assert!(UrlSpot::for_url(bad, None).is_err(), "{bad:?}");
    }
}

#[test]
fn the_ffuf_command_line_is_read_strictly() {
    let argv = |a: &[&str]| a.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
    let f = ffuf_request(
        JobId(3),
        &argv(&[
            "ffuf",
            "-u",
            "https://app.example/FUZZ",
            "-w",
            "/w/list.txt:WORD",
            "-H",
            "Authorization: Bearer abc",
            "-H=X-Trace: 1",
            "--H",
            "X-Fuzzed: FUZZ",
            "-H",
            "X-Word: WORD",
            "-H",
            "Host: other.example",
            "-H",
            "Content-Type: application/json",
            "-H",
            "Bad Name: x",
            "-b",
            "sid=1; theme=dark",
            "-X",
            "HEAD",
            "-ac",
        ]),
    );
    let Some(f) = f else { panic!("a request") };
    assert_eq!(f.method.as_deref(), Some("HEAD"));
    assert_eq!(
        f.headers,
        vec![
            ("Authorization".to_owned(), b"Bearer abc".to_vec()),
            ("X-Trace".to_owned(), b"1".to_vec()),
            ("Cookie".to_owned(), b"sid=1; theme=dark".to_vec()),
        ]
    );
    let (req, carried) = ffuf_template(&spot("https://app.example/admin"), &f);
    assert!(String::from_utf8_lossy(req.as_bytes())
        .starts_with("HEAD /admin HTTP/1.1\r\nHost: app.example\r\nAuthorization: Bearer abc\r\n"),);
    assert_eq!(carried, ["Authorization", "X-Trace", "Cookie"]);
    // The built-in command carries nothing: not a template.
    assert_eq!(
        ffuf_request(
            JobId(3),
            &argv(&[
                "ffuf",
                "-u",
                "https://a/FUZZ",
                "-w",
                "/w:FUZZ",
                "-X",
                "GET",
                "-ac"
            ])
        ),
        None
    );
    assert_eq!(ffuf_request(JobId(3), &argv(&["ffuf", "-H"])), None);
    assert_eq!(ffuf_request(JobId(3), &[]), None);
    // Another tool's flags mean something else.
    assert_eq!(
        ffuf_request(JobId(3), &argv(&["/usr/bin/curl", "-H", "X-A: 1"])),
        None
    );
    assert!(ffuf_request(JobId(3), &argv(&["/opt/ffuf/ffuf", "-H", "X-A: 1"])).is_some());
}

#[tokio::test]
async fn load_rows_reads_the_origin_newest_first() {
    let store = match HistoryStore::open_in_memory(StoreOptions::default()).await {
        Ok(s) => s,
        Err(e) => panic!("{e}"),
    };
    let t = Target::new(Scheme::Https, "app.example", 443);
    let resp = |code: u16| {
        Some(HttpMessage::response(
            format!("HTTP/1.1 {code} X\r\nContent-Length: 0\r\n\r\n").into_bytes(),
        ))
    };
    let mut big = SESSION.replace("a=1&b=2", "").into_bytes();
    big.extend(std::iter::repeat_n(b'z', MAX_HEAD * 2));
    let entries = vec![
        NewEntry::new(
            ToolSource::Proxy,
            t.clone(),
            HttpMessage::request(big),
            resp(200),
        ),
        NewEntry::new(
            ToolSource::Proxy,
            t.clone(),
            HttpMessage::request(ANON.as_bytes().to_vec()),
            resp(200),
        ),
        NewEntry::new(
            ToolSource::Tool("ffuf".into()),
            t.clone(),
            HttpMessage::request(SESSION.as_bytes().to_vec()),
            resp(200),
        ),
        NewEntry::new(
            ToolSource::Proxy,
            Target::new(Scheme::Https, "other.example", 443),
            HttpMessage::request(SESSION.as_bytes().to_vec()),
            resp(200),
        ),
    ];
    let ids: Vec<HistoryId> = match store.insert(entries).await {
        Ok(rows) => rows.iter().map(|r| r.id).collect(),
        Err(e) => panic!("{e}"),
    };
    let s = spot("https://app.example/admin");
    let rows = match load_rows(&store, &s, TemplatePick::Auto(TemplateMode::Session)).await {
        Ok(r) => r,
        Err(e) => panic!("{e}"),
    };
    assert_eq!(
        rows.iter().map(|(s, _)| s.id).collect::<Vec<_>>(),
        vec![ids[1], ids[0]]
    );
    assert!(rows.iter().all(|(_, raw)| raw.len() <= MAX_HEAD));
    let t = match build(
        &s,
        TemplatePick::Auto(TemplateMode::Session),
        &rows,
        None,
        &AlwaysAllow,
    ) {
        Ok(t) => t,
        Err(e) => panic!("{e}"),
    };
    // The session row's head fits in the cap; its body never matters.
    assert!(matches!(t.source, TemplateSource::History { id, .. } if id == ids[0]));
    // A pick outside the origin is loaded, then refused.
    let rows = match load_rows(&store, &s, TemplatePick::History(ids[3])).await {
        Ok(r) => r,
        Err(e) => panic!("{e}"),
    };
    assert_eq!(
        build(&s, TemplatePick::History(ids[3]), &rows, None, &AlwaysAllow),
        Err(TemplateError::OtherOrigin(ids[3]))
    );
    // Nothing was changed in the store.
    match store.get(ids[0]).await {
        Ok(Some(r)) => assert!(r.request.as_bytes().starts_with(b"POST /login")),
        other => panic!("{other:?}"),
    }
}

/// The source of a [`build`] for `url` over `rows` (Auto, session).
fn source_for(url: &str, rows: &[(HistorySummary, Bytes)]) -> TemplateSource {
    match build(
        &spot(url),
        TemplatePick::Auto(TemplateMode::Session),
        rows,
        None,
        &AlwaysAllow,
    ) {
        Ok(t) => t.source,
        Err(e) => panic!("{e}"),
    }
}

fn from_history(src: &TemplateSource) -> bool {
    matches!(src, TemplateSource::History { .. })
}

#[test]
fn origin_spellings_never_move_a_session_across_origins() {
    let at = |origin: (&'static str, &'static str, u16), host: &str| {
        let raw = format!("GET / HTTP/1.1\r\nHost: {host}\r\nCookie: sid=abc\r\n\r\n");
        (
            summary(9, ToolSource::Proxy, origin, Some(200)),
            Bytes::from(raw.into_bytes()),
        )
    };
    // Same origin, spelled differently in the URL: default port written
    // out, upper case, a trailing root dot (the URL validator folds them).
    let row = at(ORIGIN, "app.example");
    for url in [
        "https://app.example/",
        "https://app.example:443/",
        "HTTPS://APP.EXAMPLE/",
        "https://app.example./",
    ] {
        assert!(
            from_history(&source_for(url, std::slice::from_ref(&row))),
            "{url}"
        );
    }
    // Other origins never: scheme, explicit non-default port, a name that
    // only shares a suffix or a prefix.
    for url in [
        "http://app.example/",
        "https://app.example:8443/",
        "https://evil-app.example/",
        "https://app.example.evil/",
        "https://192.0.2.10/",
    ] {
        assert!(
            !from_history(&source_for(url, std::slice::from_ref(&row))),
            "{url}"
        );
    }
    // A row recorded with a trailing dot or as punycode of another name is
    // not this origin (conservative: no match rather than a guess).
    for host in ["app.example.", "xn--pp-8ia.example"] {
        let mut r = at(ORIGIN, host);
        r.0.host = host.to_owned();
        assert!(
            !from_history(&source_for("https://app.example/", &[r])),
            "{host}"
        );
    }
    // IPv6: the URL's canonical form matches the row's; other spellings
    // of the address (a v4-mapped one) are not guessed at.
    let v6 = |row_host: &str, header: &str| {
        let raw = format!("GET / HTTP/1.1\r\nHost: {header}\r\nCookie: sid=abc\r\n\r\n");
        let mut s = summary(9, ToolSource::Proxy, ORIGIN, Some(200));
        s.host = row_host.to_owned();
        (s, Bytes::from(raw.into_bytes()))
    };
    for url in ["https://[2001:db8::1]/", "https://[2001:DB8:0::1]:443/"] {
        let src = source_for(url, &[v6("2001:db8::1", "[2001:db8::1]")]);
        assert!(from_history(&src), "{url}");
    }
    let src = source_for(
        "https://[2001:db8::1]/",
        &[v6("2001:db8::1", "[2001:db8::2]")],
    );
    assert!(!from_history(&src));
    let src = source_for(
        "https://192.0.2.10/",
        &[v6("::ffff:192.0.2.10", "192.0.2.10")],
    );
    assert!(!from_history(&src));
}

#[test]
fn a_host_header_naming_another_site_is_never_a_template() {
    let with_host = |id: i64, hosts: &[&str]| {
        let mut raw = String::from("GET / HTTP/1.1\r\n");
        for h in hosts {
            raw.push_str(&format!("Host: {h}\r\n"));
        }
        raw.push_str("Cookie: sid=other\r\n\r\n");
        row(id, Some(200), &raw)
    };
    // The connection went to app.example, the request named another site
    // (spoofed Host, a vhost test, a CONNECT tunnel to one name carrying
    // another's request): its cookies are that site's.
    for hosts in [
        &["evil.example"][..],
        &["app.example:8443"],
        &["app.example", "evil.example"],
        &["app.example", "app.example"],
        &["evil.example:443"],
        &["[2001:db8::1]"],
        &["app.example:x"],
        &["app.example@evil.example"],
        &[""],
    ] {
        let rows = [with_host(4, hosts)];
        let t = built(TemplatePick::Auto(TemplateMode::Session), &rows, None);
        assert_eq!(
            t.source,
            TemplateSource::Plain(PlainWhy::NoHistory),
            "{hosts:?}"
        );
        assert!(t.candidates.is_empty(), "{hosts:?}");
        assert_eq!(
            build(
                &spot("https://app.example/"),
                TemplatePick::History(HistoryId(4)),
                &rows,
                None,
                &APP
            ),
            Err(TemplateError::OtherOrigin(HistoryId(4))),
            "{hosts:?}"
        );
    }
    // The same site, however written; or no Host at all (HTTP/1.0).
    for hosts in [
        &["app.example"][..],
        &["APP.Example"],
        &["app.example:443"],
        &["app.example."],
        &[],
    ] {
        let rows = [with_host(4, hosts)];
        let t = built(TemplatePick::Auto(TemplateMode::Session), &rows, None);
        assert!(from_history(&t.source), "{hosts:?}");
    }
    // A CONNECT the proxy recorded: its Proxy-Authorization never moves.
    let connect = row(
        5,
        Some(200),
        "CONNECT app.example:443 HTTP/1.1\r\nHost: app.example:443\r\nProxy-Authorization: Basic eDp5\r\nProxy-Connection: keep-alive\r\nCookie: sid=1\r\n\r\n",
    );
    let t = built(TemplatePick::Auto(TemplateMode::Session), &[connect], None);
    assert_eq!(
        text(&t),
        "GET /admin?x=1 HTTP/1.1\r\nHost: app.example\r\nCookie: sid=1\r\n\r\n"
    );
}

#[test]
fn smuggling_and_hop_by_hop_headers_never_reach_the_template() {
    let raw = "GET / HTTP/1.1\r\nHost: app.example\r\nCookie: sid=1\r\nConnection: keep-alive, X-Hop, x-other-hop\r\nX-Hop: secret-for-the-proxy\r\nX-Other-Hop: 2\r\nTransfer-Encoding: chunked\r\nTransfer-Encoding : chunked\r\ntransfer-encoding: identity\r\nTE: trailers\r\nTrailer: X-T\r\nKeep-Alive: 5\r\nProxy-Connection: keep-alive\r\nProxy-Authorization: Basic eDp5\r\nContent-Length: 0\r\nContent-Length: 5\r\nExpect: 100-continue\r\nUpgrade: websocket\r\nX-Inject: a\rHost: evil\r\nX-Keep: yes\r\n\r\n";
    let t = built(
        TemplatePick::Auto(TemplateMode::Session),
        &[row(1, Some(200), raw)],
        None,
    );
    let s = text(&t);
    assert_eq!(
        s,
        "GET /admin?x=1 HTTP/1.1\r\nHost: app.example\r\nCookie: sid=1\r\nX-Keep: yes\r\n\r\n"
    );
}

#[test]
fn masked_secrets_in_the_stored_ffuf_command_are_never_carried() {
    use crate::jobs::{JobMeta, JobRequest, JobScope};
    use crate::tools::CommandSpec;
    let mut req = JobRequest::new(
        CommandSpec::new("ffuf").args([
            "-u",
            "https://app.example/FUZZ",
            "-H",
            "Authorization: Bearer CANARY-9f3a",
            "-H",
            "Cookie: sid=CANARY-cookie",
            "-H",
            "X-Trace: 1",
            "-b",
            "token=CANARY-tok",
        ]),
        JobMeta::new(
            "ffuf.dirs",
            "ffuf",
            "app.example",
            vec!["app.example".into()],
            JobScope::allowed(),
        ),
    );
    req.redact_inline_secrets();
    let argv = req.argv_redacted();
    assert!(argv.iter().any(|a| a.contains("«redacted»")), "{argv:?}");
    let Some(f) = ffuf_request(JobId(1), &argv) else {
        panic!("X-Trace is left")
    };
    assert_eq!(f.headers, vec![("X-Trace".to_owned(), b"1".to_vec())]);
    let only_masked = [
        "ffuf",
        "-H",
        "Authorization: «redacted»",
        "-b",
        "«cred:admin»",
    ]
    .map(str::to_owned);
    assert_eq!(ffuf_request(JobId(1), &only_masked), None);
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(256))]

    /// Hostile history bytes never panic the builder, and what it writes
    /// is always one well-formed head: a GET line, Host, then lines
    /// without bare CR/LF or NUL, ending with one blank line.
    #[test]
    fn hostile_history_never_panics(
        raws in prop::collection::vec(prop::collection::vec(any::<u8>(), 0..400), 0..6),
        heads in prop::collection::vec("[ -~\r\n:]{0,200}", 0..4),
        pick in 0usize..12,
    ) {
        let mut rows: Vec<(HistorySummary, Bytes)> = Vec::new();
        for (i, r) in raws.into_iter().enumerate() {
            let id = i64::try_from(i).unwrap_or(0) + 1;
            rows.push((summary(id, ToolSource::Proxy, ORIGIN, Some(200)), Bytes::from(r)));
        }
        for (i, h) in heads.into_iter().enumerate() {
            let id = i64::try_from(i).unwrap_or(0) + 100;
            rows.push((summary(id, ToolSource::Proxy, ORIGIN, Some(200)), Bytes::from(format!("{h}\r\n\r\n").into_bytes())));
        }
        let s = spot("https://app.example/p?q=1");
        let picks = [
            TemplatePick::Auto(TemplateMode::Session),
            TemplatePick::History(HistoryId(i64::try_from(pick).unwrap_or(0))),
            TemplatePick::History(HistoryId(100)),
        ];
        for p in picks {
            if let Ok(t) = build(&s, p, &rows, None, &APP) {
                let b = t.request.as_bytes();
                prop_assert!(b.starts_with(b"GET /p?q=1 HTTP/1.1\r\nHost: app.example\r\n"));
                prop_assert!(b.ends_with(b"\r\n\r\n"));
                let head = &b[..b.len() - 2];
                prop_assert!(!head.contains(&0));
                for line in head.split(|c| *c == b'\n') {
                    prop_assert!(!line.contains(&b'\r') || line.ends_with(b"\r"));
                }
                prop_assert_eq!(&t.target.host, "192.0.2.10");
            }
        }
    }

    /// Hostile stored ffuf command lines never panic, and what they yield
    /// is always a token method and writable, non-dropped headers.
    #[test]
    fn hostile_ffuf_command_lines_never_panic(
        args in prop::collection::vec(
            prop_oneof![
                Just("-H".to_owned()),
                Just("-b".to_owned()),
                Just("-X".to_owned()),
                Just("-w".to_owned()),
                Just("--H=".to_owned()),
                "-[HXbw]=.{0,40}",
                ".{0,60}",
                "[ -~\r\n\t:]{0,60}",
            ],
            0..16,
        ),
        program in prop_oneof![Just("ffuf".to_owned()), Just("/x/ffuf".to_owned()), ".{0,10}"],
    ) {
        let mut argv = vec![program];
        argv.extend(args);
        if let Some(f) = ffuf_request(JobId(1), &argv) {
            if let Some(m) = &f.method {
                prop_assert!(!m.is_empty() && m.bytes().all(is_tchar));
            }
            prop_assert!(f.headers.len() <= MAX_HEADERS);
            for (n, v) in &f.headers {
                prop_assert!(writable(n.as_bytes(), v));
                prop_assert!(!dropped(n.as_bytes()));
            }
            let (req, _) = ffuf_template(&spot("https://app.example/p"), &f);
            let b = req.as_bytes();
            prop_assert!(b.ends_with(b"\r\n\r\n"));
            prop_assert_eq!(b.windows(4).filter(|w| *w == b"\r\n\r\n").count(), 1);
        }
    }
}

/// L7 review (b): a Recast send of a pinned request is recorded under the
/// scanned address; it is still found for the name's URL when its own
/// `Host` names it (and only then), and the name must be in scope too.
#[test]
fn rows_under_the_pinned_address_count_when_host_names_the_url() {
    let pin = ("https", "192.0.2.10", 443);
    let named = (
        summary(7, ToolSource::Recast, pin, Some(200)),
        Bytes::from_static(b"GET /a HTTP/1.1\r\nHost: app.example\r\nCookie: sid=pinned\r\n\r\n"),
    );
    let bare_ip = (
        summary(8, ToolSource::Proxy, pin, Some(200)),
        Bytes::from_static(b"GET /b HTTP/1.1\r\nHost: 192.0.2.10\r\nCookie: sid=ip\r\n\r\n"),
    );
    let no_host = (
        summary(9, ToolSource::Proxy, pin, Some(200)),
        Bytes::from_static(b"GET /c HTTP/1.0\r\nCookie: sid=none\r\n\r\n"),
    );
    let s = spot("https://app.example/admin");
    assert_eq!(s.pinned_host(), Some("192.0.2.10"));
    let rows = [named, bare_ip, no_host];
    let t = built(TemplatePick::Auto(TemplateMode::Session), &rows, None);
    assert!(
        matches!(
            t.source,
            TemplateSource::History {
                id: HistoryId(7),
                ..
            }
        ),
        "{:?}",
        t.source
    );
    assert!(text(&t).contains("\r\nCookie: sid=pinned\r\n"));
    assert_eq!(
        t.candidates.iter().map(|c| c.id.0).collect::<Vec<_>>(),
        vec![7]
    );
    for id in [8, 9] {
        assert_eq!(
            build(&s, TemplatePick::History(HistoryId(id)), &rows, None, &APP),
            Err(TemplateError::OtherOrigin(HistoryId(id)))
        );
    }
    // Only the address in scope: the name's session is not carried.
    let t = match build(
        &s,
        TemplatePick::Auto(TemplateMode::Session),
        &rows,
        None,
        &Only(&["192.0.2.10"]),
    ) {
        Ok(t) => t,
        Err(e) => panic!("{e}"),
    };
    assert_eq!(t.source, TemplateSource::Plain(PlainWhy::OutOfScope));
    // Both queries are asked: the name and the address.
    let hosts: Vec<Option<String>> = candidate_queries(&s).into_iter().map(|q| q.host).collect();
    assert_eq!(
        hosts,
        vec![
            Some("app.example".to_owned()),
            Some("192.0.2.10".to_owned())
        ]
    );
    // A URL on the address itself has nothing pinned.
    assert_eq!(spot("https://192.0.2.10/").pinned_host(), None);
    assert_eq!(candidate_queries(&spot("https://192.0.2.10/")).len(), 1);
}
