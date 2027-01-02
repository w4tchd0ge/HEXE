//! Identities, the byte-level edit and the comparison.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use proptest::prelude::*;

use super::*;
use crate::creds::Secret;
use crate::http::HttpMessage;
use crate::net::{Scheme, Target};

fn shop() -> Target {
    Target::new(Scheme::Https, "shop.test", 443)
}

fn who(name: &str, headers: &[(&str, &str)], cookies: &[(&str, &str)]) -> Identity {
    let pairs = |l: &[(&str, &str)]| {
        l.iter()
            .map(|(n, v)| ((*n).to_owned(), Secret::new(*v)))
            .collect()
    };
    Identity {
        name: name.to_owned(),
        origins: vec!["https://shop.test".to_owned()],
        headers: pairs(headers),
        cookies: pairs(cookies),
        hosts: Vec::new(),
        remove_headers: Vec::new(),
        remove_cookies: Vec::new(),
        cookie_paths: Default::default(),
    }
}

fn req(text: &str) -> HttpMessage {
    HttpMessage::request(text.replace('\n', "\r\n").into_bytes())
}

fn sent(request: &HttpMessage, i: &Identity, known: &[Identity]) -> String {
    let out = apply(request, i, known).unwrap().request;
    String::from_utf8(out.as_bytes().to_vec())
        .unwrap()
        .replace("\r\n", "\n")
}

const ADMIN: &str = "POST /a?b=1 HTTP/1.1\nHost: shop.test\naUTHorization:   Bearer admin-token\nCookie: theme=dark; session=adm1;lang=en\nX-Odd:  two  spaces \n\nid=1&x= y";

#[test]
fn only_the_named_headers_and_cookies_change() {
    let user = who(
        "user",
        &[("Authorization", "Bearer u")],
        &[("session", "usr")],
    );
    assert_eq!(
        sent(&req(ADMIN), &user, &[]),
        "POST /a?b=1 HTTP/1.1\nHost: shop.test\naUTHorization:   Bearer u\nCookie: theme=dark; session=usr;lang=en\nX-Odd:  two  spaces \n\nid=1&x= y"
    );
}

#[test]
fn logged_out_takes_the_session_and_leaves_the_rest() {
    let out = apply(&req(ADMIN), &Identity::logged_out(), &[]).unwrap();
    assert_eq!(
        sent(&req(ADMIN), &Identity::logged_out(), &[]),
        "POST /a?b=1 HTTP/1.1\nHost: shop.test\nCookie: theme=dark; lang=en\nX-Odd:  two  spaces \n\nid=1&x= y"
    );
    let names: Vec<_> = out
        .changes
        .iter()
        .map(|c| (c.item.name.as_deref().unwrap(), c.kind))
        .collect();
    assert_eq!(
        names,
        [
            ("aUTHorization", ChangeKind::Removed),
            ("session", ChangeKind::Removed)
        ]
    );
}

/// The admin's bearer token must not stay in a request sent as a user who
/// only has a cookie: the answer would be the admin's.
#[test]
fn one_session_never_mixes_with_another() {
    let user = who("user", &[], &[("sid", "u")]);
    let out = sent(&req(ADMIN), &user, &[]);
    assert!(
        !out.contains("admin-token") && !out.contains("adm1"),
        "{out}"
    );
    assert!(
        out.contains("Cookie: theme=dark; lang=en; sid=u\n"),
        "{out}"
    );
    // A header only another identity names is session as well.
    let odd = who("odd", &[("X-Odd", "me")], &[]);
    let out = sent(&req(ADMIN), &user, &[odd, user.clone()]);
    assert!(!out.contains("X-Odd"), "{out}");
}

#[test]
fn cookies_go_with_their_separators_wherever_they_stand() {
    let base = |c: &str| req(&format!("GET / HTTP/1.1\nHost: h\n{c}\n"));
    let out = Identity::logged_out();
    for (before, after) in [
        ("Cookie: sid=1; a=b\n", "Cookie: a=b\n"),
        ("Cookie: a=b; sid=1\n", "Cookie: a=b\n"),
        ("Cookie: a=b; sid=1; jwt=2; c=d\n", "Cookie: a=b; c=d\n"),
        ("Cookie: a=b; sid=1; jwt=2\n", "Cookie: a=b\n"),
        ("Cookie: sid=1; jwt=2\n", ""),
        ("Cookie: sid=1\nCookie: a=b\n", "Cookie: a=b\n"),
    ] {
        let want = format!("GET / HTTP/1.1\nHost: h\n{after}\n");
        assert_eq!(sent(&base(before), &out, &[]), want, "{before}");
    }
    let user = who("user", &[], &[("sid", "u"), ("new", "n")]);
    for (before, after) in [
        ("Cookie: sid=; a=b\n", "Cookie: sid=u; a=b; new=n\n"),
        ("Cookie: a=b; sid=\n", "Cookie: a=b; sid=u; new=n\n"),
        ("Cookie: sid; sid=2\n", "Cookie: sid=u; new=n\n"),
        ("", "Cookie: sid=u; new=n\n"),
        ("Cookie: jwt=1\n", "Cookie: sid=u; new=n\n"),
    ] {
        let want = format!("GET / HTTP/1.1\nHost: h\n{after}\n");
        assert_eq!(sent(&base(before), &user, &[]), want, "{before}");
    }
}

#[test]
fn a_repeated_header_leaves_no_old_value() {
    let r = req("GET / HTTP/1.1\nHost: h\nAuthorization: a\nX: 1\nauthorization: b\n\n");
    let user = who("user", &[("Authorization", "u"), ("X-Api-Key", "k")], &[]);
    assert_eq!(
        sent(&r, &user, &[]),
        "GET / HTTP/1.1\nHost: h\nAuthorization: u\nX: 1\nX-Api-Key: k\n\n"
    );
}

#[test]
fn an_identity_belongs_to_its_origins() {
    let user = who("user", &[("Authorization", "x")], &[])
        .checked()
        .unwrap();
    assert!(user.allows(&shop()));
    for t in [
        Target::new(Scheme::Http, "shop.test", 80),
        Target::new(Scheme::Https, "shop.test", 8443),
        Target::new(Scheme::Https, "www.shop.test", 443),
        Target::new(Scheme::Https, "shop.test.evil.example", 443),
    ] {
        assert!(!user.allows(&t), "{t}");
        assert!(Identity::logged_out().allows(&t));
    }
}

#[test]
fn the_file_round_trips_and_refuses_what_would_break_a_request() {
    let mut f = IdentityFile::default();
    f.add(who(
        "admin",
        &[("Authorization", "Bearer a\"b")],
        &[("s", "1")],
    ))
    .unwrap();
    f.add(who("user", &[], &[("s", "2")])).unwrap();
    let back = IdentityFile::from_toml(&f.to_toml()).unwrap();
    assert_eq!(back.to_toml(), f.to_toml());
    assert_eq!(back.for_target(&shop()).len(), 3);
    assert_eq!(
        back.for_target(&Target::new(Scheme::Https, "x.test", 443))
            .len(),
        1
    );
    assert!(matches!(
        f.add(who("ADMIN", &[("X", "1")], &[])),
        Err(IdentityError::Taken(_))
    ));
    f.put(who("Admin", &[("X", "1")], &[])).unwrap();
    assert_eq!(f.list().len(), 2);
    assert_eq!(f.list()[0].name, "Admin");
    assert!(f.remove("Admin", "https://shop.test", &[]) && f.list().len() == 1);
    for bad in [
        who("", &[("X", "1")], &[]),
        who("Logged Out", &[("X", "1")], &[]),
        who("a", &[], &[]),
        who("a", &[("X", "1\r\nY: 2")], &[]),
        who("a", &[("Host", "evil")], &[]),
        who("a", &[("Cookie", "a=b")], &[]),
        who("a", &[("X y", "1")], &[]),
        who("a", &[("X", "1"), ("x", "2")], &[]),
        who("a", &[], &[("s", "1; admin=1")]),
    ] {
        assert!(bad.clone().checked().is_err(), "{bad:?}");
    }
}

/// A broken file is reported by line; its text may be a credential.
#[test]
fn no_error_and_no_debug_shows_a_value() {
    let text = "[[identity]]\nname = \"a\"\norigins = [\"https://h\"]\n[identity.headers]\nAuthorization = \"CANARY-1\" x\n";
    let e = IdentityFile::from_toml(text).unwrap_err();
    assert_eq!(e, IdentityError::Parse(5));
    assert!(!format!("{e} {e:?}").contains("CANARY"));
    let mut f = IdentityFile::default();
    f.add(who("a", &[("X", "CANARY-2")], &[("s", "CANARY-3")]))
        .unwrap();
    let shared = SharedIdentities::default();
    shared.set(f);
    assert!(!format!("{shared:?} {:?}", shared.get()).contains("CANARY"));
}

#[test]
fn answers_are_the_same_or_differ_and_say_where() {
    let r = |s: &str| HttpMessage::response(s.replace('\n', "\r\n").into_bytes());
    let a = r("HTTP/1.1 200 OK\nDate: one\n\nsecret invoice");
    assert_eq!(compare(None, &a, false), Compared::NoOriginal);
    let b = r("HTTP/1.1 200 OK\nDate: two\n\nsecret invoice");
    assert_eq!(compare(Some((&a, false)), &b, false), Compared::Same);
    assert_eq!(compare(Some((&a, false)), &b, true), Compared::CutShort);
    let c = r("HTTP/1.1 403 Forbidden\n\nno");
    let Compared::Differs(d) = compare(Some((&a, false)), &c, false) else {
        panic!("same");
    };
    assert!(d.status && !d.location && d.body.is_some_and(|p| p < 100));
    // Two empty redirects to different places are not the same answer.
    let home = r("HTTP/1.1 302 Found\nLocation: /home\n\n");
    let login = r("HTTP/1.1 302 Found\nLocation: /login\n\n");
    assert_eq!(
        compare(Some((&home, false)), &login, false),
        Compared::Differs(Difference {
            location: true,
            ..Difference::default()
        })
    );
}

/// On the screen the session is lengths, everything else is itself, and a
/// value an identity set counts as session whatever its name.
#[test]
fn the_screen_shows_lengths_for_credentials() {
    let r = req("GET / HTTP/1.1\nHost: a\nCookie: theme=dark; session=abcd\nX-Role: boss\nAuthorization: Bearer x\n\n");
    let boss = who("boss", &[("X-Role", "boss")], &[]);
    let shown = masked(&r, &[boss]);
    assert_eq!(
        String::from_utf8_lossy(shown.as_bytes()).replace("\r\n", "\n"),
        "GET / HTTP/1.1\nHost: a\nCookie: theme=••• (4 B); session=••• (4 B)\nX-Role: ••• (4 B)\nAuthorization: ••• (8 B)\n\n"
    );
}

/// What HEXE cannot tell stays and is named; the screen hides its value.
#[test]
fn what_is_kept_is_listed_for_the_user_to_decide() {
    let r = req("POST /a?page=2&access_token=q1 HTTP/1.1\nHost: h\nAccept: */*\nUser-Agent: x\nX-User: alice\nX-Trace: 9f8a7b6c5d4e3f2a1b0c\nCookie: role=admin; sid=1\nContent-Type: application/json\n\n{\"page\": 1, \"csrf_token\": \"b1\"}");
    assert_eq!(
        kept(&r),
        [
            "X-User",
            "X-Trace",
            "cookie role",
            "URL access_token",
            "body csrf_token"
        ]
    );
    let shown = shown(&r);
    for hidden in ["9f8a7b", "q1", "b1", "sid=1", "alice", "role=admin"] {
        assert!(!shown.contains(hidden), "{hidden}: {shown}");
    }
    assert!(
        shown.contains("page=2") && shown.contains("role=•••"),
        "{shown}"
    );
    // Named by one identity, it is session for all.
    let mut more = who("more", &[], &[]);
    more.remove_headers = vec!["X-User".to_owned()];
    more.remove_cookies = vec!["role".to_owned()];
    let out = apply(&r, &Identity::logged_out(), &[more]).unwrap();
    assert_eq!(out.kept.len(), 3, "{:?}", out.kept);
}

/// What stays when `r` is sent logged out, in words.
fn kept(r: &HttpMessage) -> Vec<String> {
    let out = apply(r, &Identity::logged_out(), &[]).unwrap();
    out.kept.iter().map(ToString::to_string).collect()
}

fn shown(r: &HttpMessage) -> String {
    String::from_utf8_lossy(masked(r, &[]).as_bytes()).into_owned()
}

/// A value without a name is not shown as one.
#[test]
fn only_a_name_is_shown_as_a_name() {
    for (cookie, want) in [
        ("opaqueletters", "a cookie without a name (13 B)"),
        ("QWxhZGRpbg==", "a cookie without a name (12 B)"),
        ("Qwertyuiop=", "a cookie without a name (11 B)"),
        ("9f8a7b6c5d4e3f2a1b0c=1", "a cookie without a name (22 B)"),
        ("theme=dark", "cookie theme"),
        ("theme=", "cookie theme"),
    ] {
        let r = req(&format!("GET / HTTP/1.1\nHost: h\nCookie: {cookie}\n\n"));
        assert_eq!(kept(&r), [want], "{cookie}");
        assert!(
            !shown(&r).contains(cookie) || cookie == "theme=",
            "{cookie}"
        );
    }
    let r = req("GET /?opaqueletters&a=1 HTTP/1.1\nHost: h\n\n");
    assert_eq!(kept(&r), ["a URL part without a name (13 B)"]);
    assert!(!shown(&r).contains("opaque"));
    // Taken out, a value is not named either.
    let r = req("GET / HTTP/1.1\nHost: h\nCookie: 9f8a7b6c5d4e3f2a1b0c\n\n");
    let out = apply(&r, &Identity::logged_out(), &[]).unwrap();
    assert_eq!(
        out.changes[0].item.to_string(),
        "a cookie without a name (20 B)"
    );
    assert!(parts_of(&r, &[]).is_empty());
    // A hash in the name of a real session: WordPress, Drupal.
    for name in [
        "wordpress_logged_in_5f4dcc3b5aa765d61d8327deb882cf99",
        "SSESS5f4dcc3b5aa765d61d8327deb882cf99",
    ] {
        let r = req(&format!(
            "GET / HTTP/1.1\nHost: h\nCookie: {name}=elf%7C17\n\n"
        ));
        assert_eq!(parts_of(&r, &[])[0].name, name);
    }
}

#[test]
fn sessions_in_the_url_and_the_body_are_listed_and_hidden() {
    let body = |b: &str| req(&format!("POST / HTTP/1.1\nHost: h\n\n{b}"));
    for (r, want) in [
        (
            req("GET /a;jsessionid=MARK/b HTTP/1.1\nHost: h\n\n"),
            "URL jsessionid",
        ),
        (
            req("GET /a/eyJMARKMARK HTTP/1.1\nHost: h\n\n"),
            "a URL part without a name (11 B)",
        ),
        (
            req("GET http://me:MARK@h/a HTTP/1.1\nHost: h\n\n"),
            "URL user:password@",
        ),
        (
            req("GET /#MARK HTTP/1.1\nHost: h\n\n"),
            "a URL part without a name (4 B)",
        ),
        (body("{\"token\" : 987654}"), "body token"),
        (body("{\"tokens\":[1,\"MARK\"]}"), "body tokens"),
        (body("{\"q\":\"{\\\"token\\\":\\\"MARK\\\"}\"}"), "body q"),
        (body("<a><ns:Token x='1'>MARK</ns:Token></a>"), "body Token"),
        (body("<a session = \"MARK\"/>"), "body session"),
        (body("<token><![CDATA[MARK]]></token>"), "body token"),
        (body("Bearer MARKMARK"), "a body part without a name (15 B)"),
    ] {
        assert!(
            kept(&r).contains(&want.to_owned()),
            "{want}: {:?}",
            kept(&r)
        );
        let shown = shown(&r);
        assert!(
            !shown.contains("MARK") && !shown.contains("987654"),
            "{shown}"
        );
        // Only on the screen: what is sent is the request.
        let out = apply(&r, &Identity::logged_out(), &[]).unwrap().request;
        assert_eq!(out.as_bytes(), r.as_bytes());
    }
    let long = format!("{{\"a\":\"{}\"}}", "x ".repeat(200_000));
    assert!(kept(&body(&long))
        .iter()
        .any(|k| k.contains("not searched")));
}

/// Reads like a credential, is none.
#[test]
fn harmless_headers_stay() {
    for name in [
        "X-Country-Code",
        "X-Author",
        "X-Idempotency-Key",
        "Idempotency-Key",
    ] {
        let r = req(&format!("GET / HTTP/1.1\nHost: h\n{name}: de\n\n"));
        assert_eq!(kept(&r), [name]);
        assert_eq!(
            sent(&r, &Identity::logged_out(), &[]).matches(name).count(),
            1
        );
    }
    for name in [
        "X-Auth-Code",
        "X-Verification-Code",
        "X-JWT",
        "DPoP",
        "X-Author-Token",
    ] {
        let r = req(&format!("GET / HTTP/1.1\nHost: h\n{name}: de\n\n"));
        assert!(kept(&r).is_empty(), "{name}");
    }
}

/// Servers read these heads in different ways, so none is sent as anybody.
#[test]
fn a_head_that_is_not_plain_http_is_refused_with_its_line() {
    for (head, why) in [
        (
            "GET / HTTP/1.1\r\nHost: h\r\n Authorization: Bearer x\r\n\r\n",
            "line 3 starts with a space",
        ),
        (
            "GET / HTTP/1.1\r\n Host: h\r\n\r\n",
            "line 2 starts with a space",
        ),
        (
            "GET / HTTP/1.1\r\nHost : h\r\n\r\n",
            "line 2 has a header name",
        ),
        (
            "GET / HTTP/1.1\r\nHost: h\r\nHost=x\r\n\r\n",
            "line 3 has no colon",
        ),
        (
            "GET / HTTP/1.1\r\nHost: h\r\n:authority: x\r\n\r\n",
            "line 3 starts with a colon",
        ),
        (
            "GET / HTTP/1.1\r\nHost: h\r\nX Y: x\r\n\r\n",
            "line 3 has a header name",
        ),
        (
            "GET / HTTP/1.1\r\nX: 1\rCookie: a\r\n\r\n",
            "line 2 holds a control",
        ),
        (
            "GET / HTTP/1.1\rX: Bearer x\r\nHost: h\r\n\r\n",
            "line 1 holds a control",
        ),
        (
            "GET / HTTP/1.1\r\nHost: h\r\n\nX: Bearer x\r\n\r\n",
            "line 3 ends unlike",
        ),
        ("GET / HTTP/1.1\r\nHost: h\r\n", "without an empty line"),
        ("GET  / HTTP/1.1\r\nHost: h\r\n\r\n", "line 1 is not"),
        ("GET /\r\nHost: h\r\n\r\n", "line 1 is not"),
    ] {
        let r = HttpMessage::request(head.as_bytes().to_vec());
        for who in [Identity::logged_out(), who("u", &[("X", "1")], &[])] {
            let e = apply(&r, &who, &[]).unwrap_err().to_string();
            assert!(e.contains(why), "{head:?}: {e}");
            assert!(!e.contains("Bearer"), "{e}");
        }
        assert!(!shown(&r).contains("Bearer"));
    }
    let r = req("GET / HTTP/1.1\nHost: h\nConnection: Bearer x\n\n");
    let e = apply(&r, &Identity::logged_out(), &[]).unwrap_err();
    assert!(e.to_string().contains("stands in its `Connection`"), "{e}");
}

/// What browsers send passes: HTTP/1.1, a proxied absolute URL, HTTP/2.
#[test]
fn requests_of_real_browsers_are_not_refused() {
    let lines = "User-Agent: Mozilla/5.0 (X11; Linux x86_64; rv:146.0) Gecko/20100101 Firefox/146.0\nAccept: text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8\nAccept-Language: de,en-US;q=0.7\nReferer: https://shop.test/a?b=c\nCookie: sid=1; theme=dark; flag\nSec-CH-UA: \"Chromium\";v=\"144\", \"Not?A_Brand\";v=\"8\"\nSec-Fetch-Site: same-origin\nIf-None-Match: W/\"9f8a7b6c5d4e3f2a1b0c\"\nX-Empty:\n\n";
    for url in [
        "/a?b=%20c&d",
        "https://shop.test/a",
        "https://shop.test:443/a",
    ] {
        let r = req(&format!("GET {url} HTTP/1.1\nHost: shop.test\n{lines}"));
        let user = who("user", &[], &[("sid", "u")]);
        assert_eq!(user.refusal(&shop(), &r), None);
        assert!(apply(&r, &user, &[]).is_ok(), "{url}");
    }
    let h2 = HttpMessage::h2_request(
        b"GET",
        b"shop.test",
        b"/a?b=c",
        &[(b"cookie", b"sid=1"), (b"cookie", b"theme=dark")],
        b"",
    );
    let user = who("user", &[], &[("sid", "u")]);
    assert_eq!(user.refusal(&shop(), &h2), None);
    let out = sent(&h2, &user, &[]);
    assert!(out.contains("cookie: sid=u\ncookie: theme=dark\n"), "{out}");
}

/// The scan was quadratic. Look-ups are counted, not time: they grow with
/// the cookies, not with their square.
#[test]
fn the_work_grows_with_the_cookies_not_with_their_square() {
    let work = |n: usize| {
        let cookies: String = (0..n).map(|i| format!("c{i}=v; ")).collect();
        let r = req(&format!(
            "GET / HTTP/1.1\nHost: h\nCookie: {cookies}sid=1\n\n"
        ));
        super::apply::steps::take();
        let out = apply(&r, &Identity::logged_out(), &[]).unwrap();
        assert_eq!((out.changes.len(), out.kept.len()), (1, n));
        let _ = (masked(&r, &[]), parts_of(&r, &[]));
        super::apply::steps::take()
    };
    let (small, large) = (work(500), work(5_000));
    assert!(small >= 500, "counted: {small}");
    assert!(large <= small * 11, "{small} -> {large}");
}

#[test]
fn an_identity_belongs_to_its_host_and_tls_name() {
    let get = |target: &str, host: &str| req(&format!("GET {target} HTTP/1.1\n{host}\n"));
    let user = who("user", &[("X", "1")], &[]).checked().unwrap();
    let ok = |i: &Identity, t: &Target, r: &HttpMessage| i.refusal(t, r).is_none();
    for (url, host) in [
        ("/", "Host: shop.test\n"),
        ("/", "host: SHOP.test:443\n"),
        ("/", "Host: shop.test.\n"),
        ("https://shop.test/", "Host: shop.test\n"),
    ] {
        assert!(ok(&user, &shop(), &get(url, host)), "{url} {host}");
    }
    for (url, host) in [
        ("/", ""),
        ("/", "Host:\n"),
        ("/", "Host: other.test\n"),
        ("/", "Host: shop.test:8443\n"),
        ("/", "Host: shop.test, other.test\n"),
        ("/", "Host: shop.test@other.test\n"),
        ("/", "Host: shop.test\nHost: other.test\n"),
        ("/", "Host: shop.test\nHost: shop.test\n"),
        ("https://other.test/", "Host: shop.test\n"),
        ("https://shop.test@other.test/", "Host: shop.test\n"),
    ] {
        assert!(!ok(&user, &shop(), &get(url, host)), "{url} {host}");
    }
    // The bytes go out as they are.
    let r = get("/", "Host: shop.test.\n");
    assert!(sent(&r, &user, &[]).contains("Host: shop.test.\n"));
    // Made with a Host of its own: that one, and no longer the origin's.
    let mut tenant = user.clone();
    tenant.hosts = vec!["Other.test".to_owned()];
    let tenant = tenant.checked().unwrap();
    assert!(ok(&tenant, &shop(), &get("/", "Host: other.test\n")));
    assert!(!ok(&tenant, &shop(), &get("/", "Host: shop.test\n")));
    let mut f = IdentityFile::default();
    f.add(tenant.clone()).unwrap();
    let back = IdentityFile::from_toml(&f.to_toml()).unwrap();
    assert_eq!(back.list()[0].hosts, ["other.test"]);
    // The TLS name picks a tenant as well.
    let r = get("/", "Host: shop.test\n");
    let mut t = shop();
    t.sni_override = Some("other.test".to_owned());
    assert!(!ok(&user, &t, &r));
    t.sni_override = Some("Shop.test".to_owned());
    assert!(ok(&user, &t, &r));
    let mut bad = user;
    bad.hosts = vec!["a b".to_owned()];
    assert!(matches!(bad.checked(), Err(IdentityError::BadHost(_))));
}

/// One address, two tenants, an admin each.
#[test]
fn an_identity_replaces_only_the_one_of_its_host() {
    let mut f = IdentityFile::default();
    let a = who("admin", &[("X", "a")], &[]);
    let mut b = who("admin", &[("X", "b")], &[]);
    b.hosts = vec!["b.test".to_owned()];
    f.add(a).unwrap();
    f.put(b.clone()).unwrap();
    assert_eq!(f.list().len(), 2);
    b.headers[0].1 = Secret::new("b2");
    assert!(matches!(f.add(b.clone()), Err(IdentityError::Taken(_))));
    f.put(b).unwrap();
    let values: Vec<_> = f.list().iter().map(|i| i.headers[0].1.expose()).collect();
    assert_eq!(values, ["a", "b2"]);
    // The origin's own host, spelt out, is the same place.
    let mut own = who("admin", &[("X", "a2")], &[]);
    own.hosts = vec!["shop.test.".to_owned()];
    f.put(own).unwrap();
    assert_eq!(f.list().len(), 2);
    assert!(f.remove("admin", "https://shop.test", &["b.test".to_owned()]));
    assert_eq!(f.list()[0].headers[0].1.expose(), "a2");
}

/// An identity's values go out as they are, so a variable's name in one
/// would be sent as text.
#[test]
fn a_placeholder_is_no_credential() {
    let e = who("a", &[("Authorization", "Bearer {{token}}")], &[]).checked();
    let e = e.unwrap_err();
    assert_eq!(
        e,
        IdentityError::Placeholder("Authorization".into(), "token".into())
    );
    assert!(e.to_string().contains("holds {{token}}"), "{e}");
}

#[test]
fn answers_without_a_body_are_compared_by_what_they_say_of_it() {
    let r = |s: &str| HttpMessage::response(s.replace('\n', "\r\n").into_bytes());
    let a = r("HTTP/1.1 200 OK\nContent-Length: 5120\nContent-Type: application/json\n\n");
    let same = r("HTTP/1.1 200 OK\ncontent-type: Application/JSON\nContent-Length: 05120\n\n");
    assert_eq!(compare(Some((&a, false)), &same, false), Compared::Same);
    for other in [
        "HTTP/1.1 200 OK\nContent-Length: 12\nContent-Type: application/json\n\n",
        "HTTP/1.1 200 OK\nContent-Length: 5120\nContent-Type: text/html\n\n",
    ] {
        let c = compare(Some((&a, false)), &r(other), false);
        assert!(matches!(c, Compared::Differs(d) if d.described), "{c:?}");
    }
    // No length and none are the same nothing.
    let (x, y) = (
        r("HTTP/1.1 302 F\nContent-Length: 0\n\n"),
        r("HTTP/1.1 302 F\n\n"),
    );
    assert_eq!(compare(Some((&x, false)), &y, false), Compared::Same);
}

#[test]
fn other_cookies_and_etags_are_told_but_are_no_difference() {
    let r = |s: &str| HttpMessage::response(s.replace('\n', "\r\n").into_bytes());
    let a = r("HTTP/1.1 200 OK\nSet-Cookie: sid=1\nSet-Cookie: old=1\n\nx");
    let b = r("HTTP/1.1 200 OK\nSet-Cookie: sid=2; Path=/\nSet-Cookie: new=1\n\nx");
    assert_eq!(compare(Some((&a, false)), &b, false), Compared::Same);
    assert_eq!(
        mentions(&a, &b),
        ["sets cookie new", "leaves cookie old alone"]
    );
    // Logged in by one, logged out by the other.
    for gone in [
        "sid=1; Max-Age=0",
        "sid=; Path=/",
        "sid=x; Expires=Thu, 01 Jan 1970 00:00:00 GMT",
        "sid=x; expires=Thu, 01-Jan-1970 00:00:01 GMT",
    ] {
        let c = r(&format!(
            "HTTP/1.1 200 OK\nSet-Cookie: {gone}\nSet-Cookie: old=1\n\nx"
        ));
        assert_eq!(mentions(&a, &c), ["deletes cookie sid"], "{gone}");
    }
    let (x, y) = (
        r("HTTP/1.1 200 OK\nETag: \"1\"\n\n"),
        r("HTTP/1.1 200 OK\nETag: \"2\"\n\n"),
    );
    assert_eq!(mentions(&x, &y), ["another ETag"]);
    assert!(mentions(&a, &a).is_empty());
}

/// A whole answer shorter than what was recorded of a longer one is another
/// answer.
#[test]
fn a_cut_answer_is_the_same_only_as_far_as_it_goes() {
    let r = |s: &str| HttpMessage::response(format!("HTTP/1.1 200 OK\r\n\r\n{s}").into_bytes());
    let (long, short) = (r("abcdef"), r("abc"));
    let differs = |c| matches!(c, Compared::Differs(_));
    assert!(differs(compare(Some((&long, true)), &short, false)));
    assert!(differs(compare(Some((&short, false)), &long, true)));
    assert_eq!(
        compare(Some((&short, true)), &long, false),
        Compared::CutShort
    );
    assert_eq!(
        compare(Some((&long, false)), &short, true),
        Compared::CutShort
    );
    assert_eq!(
        compare(Some((&long, true)), &short, true),
        Compared::CutShort
    );
}

/// Where a session is planted (`@`): URL, header line, body, and where it
/// is listed when it stays.
const PLANTED: &[(&str, &str, &str, Place)] = &[
    ("/", "Authorization: Bearer @", "", Place::Header),
    ("/", "Authorization : Bearer @", "", Place::Header),
    ("/", " Authorization: Bearer @", "", Place::Header),
    ("/", "Authorization Bearer @", "", Place::Header),
    ("/", "@", "", Place::Header),
    ("/", "@:", "", Place::Header),
    ("/", "@: 1", "", Place::Header),
    ("/", ":@", "", Place::Header),
    ("/", "X-Whatever: @", "", Place::Header),
    ("/", "X-Whatever: user=\"@\", v=1", "", Place::Header),
    ("/", "Sec-WebSocket-Protocol: jwt, @", "", Place::Header),
    ("/", "Referer: https://shop.test/?t=@", "", Place::Header),
    ("/", "X-A: 1\n Cookie: session=@", "", Place::Header),
    ("/", "X-A: 1\n\tX-Api-Key: @", "", Place::Header),
    ("/", "Cookie: session=@", "", Place::Cookie),
    ("/", "Cookie: @", "", Place::Cookie),
    ("/", "Cookie: @=", "", Place::Cookie),
    ("/", "Cookie: =@", "", Place::Cookie),
    ("/", "Cookie: a=1; @; b=2", "", Place::Cookie),
    ("/", "Cookie: a=1, session=@", "", Place::Cookie),
    ("/", "Cookie: a=1, @", "", Place::Cookie),
    ("/", "Cookie: a=1;\n session=@", "", Place::Cookie),
    ("/a/@", "", "", Place::Url),
    ("/a;jsessionid=@/b", "", "", Place::Url),
    ("/a;@", "", "", Place::Url),
    ("/?@", "", "", Place::Url),
    ("/?@=", "", "", Place::Url),
    ("/?t=@&page=1", "", "", Place::Url),
    ("/#@", "", "", Place::Url),
    ("/", "", "{\"a\":{\"token\":\"@\"}}", Place::Body),
    ("/", "", "{\"a\":[\"x\",\"@\"]}", Place::Body),
    ("/", "", "<a b=\"@\"/>", Place::Body),
    ("/", "", "<a><token>@</token></a>", Place::Body),
    ("/", "", "Bearer @", Place::Body),
    (
        "/",
        "Content-Type: application/x-www-form-urlencoded",
        "a=1&t=@",
        Place::Body,
    ),
    (
        "/",
        "Content-Type: application/x-www-form-urlencoded",
        "@",
        Place::Body,
    ),
];

/// Lines around it.
const NOISE: &[&str] = &[
    "Accept: */*",
    "Cookie: lang=en",
    "Cookie: session=",
    "X-Odd: two  words",
    "X-Folded: 1\n 2",
    "Authorization: Basic YTpi",
    "no colon",
];

proptest! {
    /// Captured requests are hostile bytes: no panic, and no session part
    /// is left behind.
    #[test]
    fn logging_out_never_panics_and_leaves_no_session(
        raw in prop_oneof![
            proptest::collection::vec(any::<u8>(), 0..200),
            "(GET / HTTP/1.1\r\n)((Cookie|Authorization|X|sid)[:= ;a-c\t]{0,12}(sid=1|jwt|;)?\r?\n){0,6}\r\nx"
                .prop_map(String::into_bytes),
        ]
    ) {
        let r = HttpMessage::request(raw);
        if let Ok(out) = apply(&r, &Identity::logged_out(), &[]) {
            prop_assert_eq!(out.request.body(), r.body());
        }
        let _ = (masked(&r, &[]), parts_of(&r, &[]));
    }

    /// The oracle knows nothing of the detector. For any head: it is
    /// refused; or the planted session is not in the bytes sent; or its
    /// place is listed as kept. No text and no screen ever holds it.
    #[test]
    fn a_planted_session_is_refused_gone_or_listed_and_never_shown(
        mark in "[a-f]{3}[0-9]{4}[a-f]{4}[0-9]{4}[a-f]{2}",
        jwt in any::<bool>(),
        form in 0..PLANTED.len(),
        noise in proptest::collection::vec(0..NOISE.len(), 0..4),
        at in 0..4usize,
        ending in prop_oneof![6 => Just("\r\n"), 1 => Just("\n"), 1 => Just("\r")],
    ) {
        let (url, line, body, place) = PLANTED[form];
        let marker = if jwt || url.contains("/@") { format!("eyJ{mark}") } else { mark.clone() };
        let mut lines: Vec<&str> = noise.iter().map(|n| NOISE[*n]).collect();
        if !line.is_empty() {
            lines.insert(at.min(lines.len()), line);
        }
        let head: String = lines.iter().map(|l| format!("{l}\n")).collect();
        let text = format!("POST {url} HTTP/1.1\nHost: shop.test\n{head}\n{body}");
        let r = HttpMessage::request(text.replace('@', &marker).replace('\n', ending).into_bytes());
        let user = who("user", &[("Authorization", "Bearer u")], &[("session", "usr")]);
        for who in [&user, &Identity::logged_out()] {
            let told = match apply(&r, who, &[]) {
                Err(e) => e.to_string(),
                Ok(out) => {
                    let sent = out.request.to_text_lossy().into_owned();
                    let listed = out.kept.iter().any(|k| k.place == place);
                    prop_assert!(!sent.contains(&mark) || listed, "{:?}", sent);
                    let all = out.kept.iter().chain(out.changes.iter().map(|c| &c.item));
                    all.map(|i| format!("{i} {i:?}")).collect()
                }
            };
            prop_assert!(!told.contains(&mark), "{:?}", told);
        }
        prop_assert!(!shown(&r).contains(&mark), "{:?}", shown(&r));
    }

    #[test]
    fn any_file_is_read_without_a_panic(text in "\\PC{0,200}") {
        let _ = IdentityFile::from_toml(&text);
    }
}

/// The example in docs/CONFIG.md is a file HEXE reads.
#[test]
fn the_documented_file_loads() {
    let doc = include_str!("../../../../docs/CONFIG.md");
    let at = doc.find("[[identity]]").unwrap();
    let text = &doc[at..at + doc[at..].find("```").unwrap()];
    let file = IdentityFile::from_toml(text).unwrap();
    let user = &file.list()[0];
    assert_eq!(user.origins, ["https://shop.example"]);
    assert_eq!((user.headers.len(), user.cookies.len()), (1, 2));
    assert_eq!(user.cookie_paths["cart"], "/shop");
}

/// Servers and proxies read these targets as another host's.
#[test]
fn a_target_that_is_no_path_and_no_url_of_the_connection_is_refused() {
    let user = who("user", &[("X", "1")], &[]).checked().unwrap();
    let get = |line: &str| req(&format!("{line} HTTP/1.1\nHost: shop.test\n\n"));
    for ok in [
        "GET /x",
        "GET /?u=http://other.test/",
        "GET //other.test/x",
        "OPTIONS *",
        "GET https://shop.test/x",
        "GET HTTPS://shop.test:443?a",
    ] {
        assert_eq!(user.refusal(&shop(), &get(ok)), None, "{ok}");
    }
    for (bad, why) in [
        ("GET @other.test/x", "neither"),
        ("GET http:other.test/x", "neither"),
        ("GET https:/other.test/x", "neither"),
        ("GET other.test/x", "neither"),
        ("GET shop.test:443", "neither"),
        ("CONNECT shop.test:443", "neither"),
        ("GET *", "neither"),
        ("GET \\\\other.test/x", "neither"),
        ("GET ftp://shop.test/x", "neither"),
        ("GET http://shop.test/x", "another scheme"),
        ("GET http://shop.test:443/x", "another scheme"),
        ("GET https://shop.test\\@other.test/x", "backslash"),
        ("GET https://other.test\\.shop.test/x", "backslash"),
        ("GET https://sekrit@shop.test/x", "a user"),
        ("GET https://shop.test:8443/x", "different hosts"),
        ("GET https://other.test/x", "different hosts"),
        ("GET https:///x", "different hosts"),
    ] {
        let e = user.refusal(&shop(), &get(bad)).unwrap_or_default();
        assert!(e.contains(why) && !e.contains("sekrit"), "{bad}: {e:?}");
    }
}

/// The URL in a header gets the check of the request's own.
#[test]
fn a_session_in_the_referer_or_origin_is_listed_and_hidden() {
    for name in ["Referer", "Origin"] {
        let with = |url: &str| req(&format!("GET / HTTP/1.1\nHost: h\n{name}: {url}\n\n"));
        for url in [
            "https://h/a;jsessionid=sekrit",
            "https://h/a?token=sekrit",
            "https://h/a?p=1&sid=sekrit#x",
            "https://me:sekrit@h",
            "/a;jsessionid=sekrit",
            "https://h/#sekrit",
        ] {
            let r = with(url);
            assert_eq!(kept(&r), [name], "{url}");
            assert!(!shown(&r).contains("sekrit"), "{}", shown(&r));
        }
        for url in ["https://h", "https://h/a/b?page=2&q=http://x/y", "null"] {
            assert!(kept(&with(url)).is_empty(), "{url}");
            assert!(shown(&with(url)).contains(url));
        }
    }
}

#[test]
fn the_cookies_an_answer_sets_are_masked() {
    let a = HttpMessage::response(
        b"HTTP/1.1 200 OK\r\nset-cookie: sid=sekrit; Path=/\r\nSet-Cookie: sekrit; Secure\r\nSet-Cookie: gone=; Max-Age=0\r\nSet-Cookie: a=1;\r\n b=sekrit\r\nContent-Length: 2\r\n\r\nok".to_vec(),
    );
    let text = masked_answer(&a).to_text_lossy().into_owned();
    assert!(!text.contains("sekrit"), "{text}");
    assert!(
        text.contains("set-cookie: sid=••• (6 B); Path=/\r\n"),
        "{text}"
    );
    assert!(text.contains("••• (6 B); Secure"), "{text}");
    assert!(text.contains("gone=; Max-Age=0"), "{text}");
    assert!(text.ends_with("\r\n\r\nok"), "{text}");
    let none = HttpMessage::response(b"HTTP/1.1 200 OK\r\n\r\n".to_vec());
    let told = mentions(&none, &a).join(" ");
    assert!(!told.contains("sekrit"), "{told}");
}

/// A cookie with a path goes only under it, and what the request had of that
/// name goes away everywhere else: it is another's session.
#[test]
fn a_cookie_with_a_path_goes_only_there() {
    let mut admin = who("admin", &[], &[("sid", "adm"), ("theme", "dark")]);
    admin.cookie_paths = [("sid".to_owned(), "/admin".to_owned())].into();
    let admin = admin.checked().unwrap();
    let cookie = |target: &str, had: &str| {
        let raw = format!("GET {target} HTTP/1.1\nHost: shop.test\n{had}\n");
        let out = sent(&req(&raw), &admin, &[]);
        let line = out.lines().find_map(|l| l.strip_prefix("Cookie: "));
        line.unwrap_or_default().to_owned()
    };
    for under in [
        "/admin",
        "/admin/",
        "/admin/x?a=/..",
        "/admin?b",
        "https://shop.test/admin/x",
    ] {
        assert_eq!(cookie(under, ""), "sid=adm; theme=dark", "{under}");
        assert_eq!(cookie(under, "Cookie: sid=usr\n"), "sid=adm; theme=dark");
    }
    for not in [
        "/",
        "/administrator",
        "/Admin",
        "/x?/admin",
        "/admin/../api",
        "/admin/%2e%2E/api",
        "/admin/..;/api",
        "/admin/..%2fapi",
        "https://shop.test",
        "https://shop.test?/admin",
    ] {
        assert_eq!(cookie(not, ""), "theme=dark", "{not}");
        assert_eq!(cookie(not, "Cookie: sid=usr\n"), "theme=dark", "{not}");
    }
}

#[test]
fn cookie_paths_are_checked_and_kept_in_the_file() {
    let with = |name: &str, path: &str| {
        let mut i = who("admin", &[], &[("sid", "adm")]);
        i.cookie_paths = [(name.to_owned(), path.to_owned())].into();
        i.checked()
    };
    for (name, path) in [("sid", "admin"), ("sid", ""), ("sid", "/a;b"), ("x", "/a")] {
        assert!(with(name, path).is_err(), "{name} {path}");
    }
    let mut file = IdentityFile::default();
    file.add(with("sid", "/admin").unwrap()).unwrap();
    let text = file.to_toml();
    let back = IdentityFile::from_toml(&text).unwrap();
    assert_eq!(back.list()[0].cookie_paths["sid"], "/admin");
    // A file from before has none.
    let old = text.replace("[identity.cookie_paths]\nsid = \"/admin\"\n", "");
    assert_ne!(old, text);
    let old = IdentityFile::from_toml(&old).unwrap();
    assert!(old.list()[0].cookie_paths.is_empty());
}
