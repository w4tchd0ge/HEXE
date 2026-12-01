//! Key normalisation (every row of the design 5.5 table, with hostile
//! input) and the durable text form.

use std::net::IpAddr;

use super::*;
use crate::findings::FindingId;
use crate::insertion::Context;

fn host_text(raw: &str) -> Option<String> {
    HostKey::parse(raw).ok().map(|h| h.to_string())
}

#[test]
fn normalise_host_address() {
    for (raw, want) in [
        ("10.0.0.5", "ip:10.0.0.5"),
        ("10.0.0.5.", "ip:10.0.0.5"),
        ("[::1]", "ip:::1"),
        ("::1", "ip:::1"),
        ("2001:DB8:0:0:0:0:0:1", "ip:2001:db8::1"),
        ("[2001:db8::1]", "ip:2001:db8::1"),
        // IPv4-mapped IPv6 is the IPv4 host, bracketed or not.
        ("::ffff:10.0.0.5", "ip:10.0.0.5"),
        ("[::FFFF:a00:5]", "ip:10.0.0.5"),
        // Zone ids are dropped.
        ("fe80::1%eth0", "ip:fe80::1"),
        ("[fe80::1%25eth0]", "ip:fe80::1"),
    ] {
        assert_eq!(host_text(raw).as_deref(), Some(want), "{raw:?}");
        assert!(HostKey::address(raw).is_ok(), "{raw:?}");
        assert_eq!(HostKey::name(raw), Err(KeyError::NotAName), "{raw:?}");
    }
    let mapped: IpAddr = "::ffff:192.168.1.9".parse().unwrap();
    assert_eq!(HostKey::from_ip(mapped), hk("192.168.1.9"));
    assert_eq!(
        HostKey::from_ip(mapped).ip(),
        Some("192.168.1.9".parse().unwrap())
    );

    for hostile in [
        "",
        " ",
        "127.1",
        "0x7f.1",
        "0177.0.0.1",
        "10.0.0.1-9",
        "10.0.0.5:80",
        "[::1",
        "::1]",
        "[10.0.0.5]",
        "[::1]:443",
        "%eth0",
        "1.2.3.4.5",
        "999.1.1.1",
        "10.0.0.5/24",
        "10.0.0.5\u{0}",
        "①.0.0.1",
    ] {
        assert!(HostKey::parse(hostile).is_err(), "{hostile:?}");
        assert!(HostKey::address(hostile).is_err(), "{hostile:?}");
    }
    assert_eq!(HostKey::address("example.com"), Err(KeyError::NotAnAddress));
}

#[test]
fn normalise_host_name() {
    for (raw, want) in [
        ("example.com", "name:example.com"),
        ("Example.COM", "name:example.com"),
        ("Shop.Example.com.", "name:shop.example.com"),
        ("xn--bcher-kva.example", "name:xn--bcher-kva.example"),
        ("localhost", "name:localhost"),
        // Exactly what the scope accepts: `_` and inner dashes are common on
        // internal networks, and an in-scope host must get an entity.
        ("My_App.corp.local", "name:my_app.corp.local"),
        ("_dmarc.example.com", "name:_dmarc.example.com"),
        ("a-.com", "name:a-.com"),
    ] {
        assert_eq!(host_text(raw).as_deref(), Some(want), "{raw:?}");
        assert_eq!(
            HostKey::name(raw).unwrap().dns_name(),
            want.strip_prefix("name:")
        );
    }
    let label = "a".repeat(63);
    let long_ok = format!("{label}.{label}.{label}.{}", "b".repeat(61));
    assert_eq!(long_ok.len(), 253);
    assert!(HostKey::name(&long_ok).is_ok());

    let too_long = format!("{long_ok}c");
    let long_label = format!("{}.com", "a".repeat(64));
    let huge = "a.".repeat(40_000);
    for hostile in [
        "",
        ".",
        "..",
        "example.com..",
        ".example.com",
        "a..b",
        "-a.com",
        "exa mple.com",
        "bücher.example",
        "example.com/",
        "example.com:80",
        "user@example.com",
        "a,b.com",
        "ex\u{0}ample.com",
        "example.com\r\n",
        "example\u{202e}.com",
        "*.example.com",
        "example.123",
        "example.0x7f",
        too_long.as_str(),
        long_label.as_str(),
        huge.as_str(),
    ] {
        assert!(HostKey::parse(hostile).is_err(), "{hostile:?}");
        assert!(HostKey::name(hostile).is_err(), "{hostile:?}");
    }
}

#[test]
fn normalise_port_and_scheme() {
    let mut w = World::new();
    let host = up(&mut w, EntityKey::Host(hk("10.0.0.5")));
    assert_eq!(
        EntityKey::port(host, Proto::Tcp, 0),
        Err(KeyError::PortZero)
    );
    let tcp = up(&mut w, EntityKey::port(host, Proto::Tcp, 443).unwrap());
    let udp = up(&mut w, EntityKey::port(host, Proto::Udp, 443).unwrap());
    let max = up(&mut w, EntityKey::port(host, Proto::Tcp, u16::MAX).unwrap());
    assert!(tcp != udp && tcp != max);
    // No key part carries a scheme: http and https on 443 are this entity.
    assert_eq!(
        up(&mut w, EntityKey::port(host, Proto::Tcp, 443).unwrap()),
        tcp
    );
    assert_eq!(
        w.durable_key(udp).unwrap().to_string(),
        "port:ip:10.0.0.5/udp/443"
    );
}

#[test]
fn normalise_method() {
    for same in [
        "GET",
        "get",
        "Get",
        "M-SEARCH",
        "PROPFIND",
        "A",
        "*",
        "!#$%&'*+-.^_`|~",
    ] {
        assert_eq!(m(same).as_str(), same);
    }
    // Case is kept: methods are case-sensitive.
    assert_ne!(m("GET"), m("get"));
    assert_eq!(m(&"A".repeat(16)).as_str(), "A".repeat(16));
    for other in [
        "",
        " ",
        "GE T",
        "GET\r\n",
        "G\u{0}T",
        "GÉT",
        "GET/",
        "(GET)",
        "A:B",
        &"A".repeat(17),
        &"A".repeat(100_000),
    ] {
        assert_eq!(m(other).as_str(), Method::OTHER, "{other:?}");
    }
    assert_eq!(Method::new(b"\xff\xfe").as_str(), Method::OTHER);
    assert_eq!(Method::new(b"OTHER"), Method::new(b"\xff"));
    assert_eq!(Method::any().as_str(), "*");
}

#[test]
fn normalise_path() {
    for (raw, want) in [
        ("/", "/"),
        ("", "/"),
        ("/admin", "/admin"),
        ("/admin/", "/admin/"),
        ("/Admin", "/Admin"),
        ("/a?x=1", "/a"),
        ("/a#frag", "/a"),
        ("/a?x=1#f?g", "/a"),
        ("\\admin\\x", "/admin/x"),
        ("/%61dmin", "/admin"),
        ("/a%2fb", "/a%2Fb"),
        ("/a%2Fb", "/a%2Fb"),
        ("/a%zzb", "/a%zzb"),
        ("//a///b", "/a/b"),
        ("/a/./b", "/a/b"),
        ("/a/../b", "/b"),
        ("/../../etc/passwd", "/etc/passwd"),
        ("/a/b/..", "/a/"),
        ("/a/%2e%2e/b", "/b"),
        ("/a;jsessionid=1/b;x=y", "/a;jsessionid=1/b;x=y"),
        ("/ä/ö", "/ä/ö"),
        ("/a b", "/a b"),
        ("no-slash", "/no-slash"),
        ("/a\nb\t", "/a\\x0Ab\\x09"),
        ("/a\u{85}b", "/a\\xC2\\x85b"),
        ("/a\u{7f}", "/a\\x7F"),
    ] {
        let path = EndpointPath::new(raw.as_bytes()).unwrap();
        assert_eq!(path.as_str(), want, "{raw:?}");
        assert_eq!(EndpointPath::from_canonical(want).unwrap(), path, "{raw:?}");
        // Normalising a normal form changes nothing (escapes aside: they
        // are read back through `from_canonical`, never re-normalised).
        if !want.contains('\\') {
            assert_eq!(p(want).as_str(), want, "{raw:?}");
        }
    }
    // Not UTF-8: keyed by the escaped display form, not normalised.
    for (raw, want) in [
        (&b"/a\xff/../b"[..], "/a\\xFF/../b"),
        (b"/\xc3", "/\\xC3"),
        (b"\xff", "/\\xFF"),
        (b"/a\\b\xff", "/a\\x5Cb\\xFF"),
        (b"/a\xff\n?q=\xff", "/a\\xFF\\x0A"),
        (b"/caf\xc3\xa9/\x80", "/café/\\x80"),
    ] {
        let path = EndpointPath::new(raw).unwrap();
        assert_eq!(path.as_str(), want, "{raw:?}");
        assert_eq!(EndpointPath::from_canonical(want).unwrap(), path);
    }
    assert_eq!(EndpointPath::root().as_str(), "/");

    // Overlong, before and after escaping.
    let long = format!("/{}", "a".repeat(MAX_PATH_LEN));
    assert!(matches!(
        EndpointPath::new(long.as_bytes()),
        Err(KeyError::TooLong { .. })
    ));
    assert!(EndpointPath::new(&long.as_bytes()[..MAX_PATH_LEN]).is_ok());
    assert!(EndpointPath::new("\n".repeat(MAX_PATH_LEN / 2).as_bytes()).is_err());
    assert!(EndpointPath::new(&vec![b'/'; 10_000_000]).is_err());
    // A long query does not count: it is not part of the key.
    let long_query = format!("/a?{}", "x".repeat(100_000));
    assert_eq!(p(&long_query).as_str(), "/a");

    // The text form refuses what `new` can never write.
    for bad in [
        "", "a", "/a?b", "/a#b", "/a\nb", "/a\\b", "/a\\", "/a\\xZZ", "/a\\x0ab", "/a\\x4",
    ] {
        assert!(EndpointPath::from_canonical(bad).is_err(), "{bad:?}");
    }
    assert!(EndpointPath::from_canonical(&long).is_err());
}

#[test]
fn normalise_param_location() {
    for (context, want) in [
        (Context::ParamName, Some(ParamLocation::Query)),
        (Context::ParamValue, Some(ParamLocation::Query)),
        (Context::BodyFormName, Some(ParamLocation::Form)),
        (Context::BodyFormValue, Some(ParamLocation::Form)),
        (Context::BodyJsonKey, Some(ParamLocation::Json)),
        (
            Context::BodyJsonValue("a.b[0]".into()),
            Some(ParamLocation::Json),
        ),
        (Context::BodyMultipartName, Some(ParamLocation::Multipart)),
        (Context::BodyMultipartValue, Some(ParamLocation::Multipart)),
        (Context::BodyXmlText, Some(ParamLocation::Xml)),
        (Context::BodyXmlAttr, Some(ParamLocation::Xml)),
        (Context::CookieName, Some(ParamLocation::Cookie)),
        (Context::CookieValue, Some(ParamLocation::Cookie)),
        (Context::PathSegment, None),
        (Context::PathFull, None),
        (Context::HeaderHost, None),
        (Context::Custom, None),
        (Context::JwtClaim, None),
        (Context::Plugin("vendor.thing".into()), None),
        (Context::Plugin(String::new()), None),
        (Context::Plugin("body".into()), None),
        (Context::Plugin(":".into()), None),
    ] {
        assert_eq!(ParamLocation::from_context(&context), want, "{context:?}");
    }
    for location in ParamLocation::ALL {
        assert_eq!(ParamLocation::parse(location.as_str()), Some(location));
    }
    assert_eq!(ParamLocation::parse("Query"), None);
    assert_eq!(ParamLocation::parse(""), None);
}

#[test]
fn normalise_param_name() {
    use ParamLocation::{Cookie, Form, Json, Multipart, Query, Xml};
    let name = |location, raw: &[u8]| ParamName::new(location, raw).unwrap();
    // Percent-decoded once for query and form; exact bytes elsewhere.
    assert_eq!(name(Query, b"%69d").as_bytes(), b"id");
    assert_eq!(name(Form, b"%69d").as_bytes(), b"id");
    assert_eq!(name(Query, b"%2569d").as_bytes(), b"%69d");
    assert_eq!(name(Query, b"a%zz%4").as_bytes(), b"a%zz%4");
    assert_eq!(name(Query, b"%ff%00").as_bytes(), b"\xff\x00");
    assert_eq!(name(Query, b"a+b").as_bytes(), b"a+b");
    for exact in [Cookie, Multipart, Xml, Json] {
        assert_eq!(name(exact, b"%69d").as_bytes(), b"%69d");
    }
    // Case-sensitive, empty allowed, bytes kept.
    assert_ne!(name(Query, b"Id"), name(Query, b"id"));
    assert_eq!(name(Query, b"").as_bytes(), b"");
    assert_eq!(name(Cookie, b"\xff\xfe").as_bytes(), b"\xff\xfe");
    // JSON paths: one key for every element of an array.
    assert_eq!(name(Json, b"items[12].id").as_bytes(), b"items[].id");
    assert_eq!(name(Json, b"[0][1]").as_bytes(), b"[][]");
    assert_eq!(name(Json, b"a[]").as_bytes(), b"a[]");
    assert_eq!(name(Json, b"a[b]").as_bytes(), b"a[b]");
    assert_eq!(name(Json, b"a[12").as_bytes(), b"a[12");
    assert_eq!(name(Json, b"a[1x]").as_bytes(), b"a[1x]");
    assert_eq!(name(Json, b"[").as_bytes(), b"[");
    assert_eq!(name(Query, b"items[12]").as_bytes(), b"items[12]");

    // Overlong (measured after decoding).
    assert!(ParamName::new(Query, &[b'a'; MAX_PARAM_NAME_LEN]).is_ok());
    assert!(matches!(
        ParamName::new(Query, &[b'a'; MAX_PARAM_NAME_LEN + 1]),
        Err(KeyError::TooLong { .. })
    ));
    assert!(ParamName::new(Query, "%61".repeat(MAX_PARAM_NAME_LEN).as_bytes()).is_ok());
    assert!(ParamName::new(Cookie, &vec![0xff; 1_000_000]).is_err());

    // The escaped text form round-trips and is unique.
    let odd = name(Cookie, b"a b\\\xff\n=\x7f");
    assert_eq!(odd.escaped(), "a\\x20b\\x5C\\xFF\\x0A=\\x7F");
    assert_eq!(ParamName::from_escaped(&odd.escaped()).unwrap(), odd);
    for bad in ["a b", "a\\", "a\\x4", "a\\x41", "a\\xff", "é", "\\u0041"] {
        assert!(ParamName::from_escaped(bad).is_err(), "{bad:?}");
    }
}

#[test]
fn labels_refuse_hostile_text() {
    assert!(Label::new("deploy key #1").is_ok());
    for bad in [
        "",
        "a\nb",
        "a\u{0}",
        "\u{9b}x",
        &"a".repeat(MAX_LABEL_LEN + 1),
    ] {
        assert!(Label::new(bad).is_err(), "{bad:?}");
        assert!(EntityKey::credential(bad).is_err());
    }
}

/// One world holding one entity of every kind, and their durable keys.
fn golden_world() -> (World, Vec<String>) {
    let mut w = World::new();
    let (host, port, endpoint) = site(&mut w, "10.0.0.5", 443, "/admin/");
    let ids = vec![
        host,
        up(&mut w, EntityKey::Host(hk("Example.com."))),
        up(&mut w, EntityKey::Host(hk("[2001:DB8::1]"))),
        port,
        endpoint,
        up(
            &mut w,
            EntityKey::Param {
                endpoint,
                location: ParamLocation::Query,
                name: q("id"),
            },
        ),
        up(&mut w, EntityKey::credential("deploy key #1").unwrap()),
        up(
            &mut w,
            EntityKey::Finding(FindingId::from_bytes([
                0x01, 0x89, 0x0a, 0x5d, 0xac, 0x96, 0x77, 0x4b, 0xbc, 0xce, 0xb3, 0x02, 0x09, 0x9a,
                0x80, 0x57,
            ])),
        ),
        up(
            &mut w,
            EntityKey::plugin(CompName::new("plugin.demo").unwrap(), "asset 7: x").unwrap(),
        ),
    ];
    // A cookie hangs under the port's root endpoint (*, "/").
    let mut c = Commands::new();
    let root = c.endpoint(port, Method::any(), EndpointPath::root());
    let cookie = c.param(
        root,
        ParamLocation::Cookie,
        ParamName::new(ParamLocation::Cookie, b"sid").unwrap(),
    );
    let log = w.apply(c);
    let mut ids = ids;
    ids.push(log.entity(cookie).unwrap());
    let texts = ids
        .iter()
        .map(|id| w.durable_key(*id).unwrap().to_string())
        .collect();
    (w, texts)
}

#[test]
fn key_text_golden() {
    let (w, texts) = golden_world();
    assert_eq!(
        texts,
        vec![
            "host:ip:10.0.0.5",
            "host:name:example.com",
            "host:ip:2001:db8::1",
            "port:ip:10.0.0.5/tcp/443",
            "endpoint:ip:10.0.0.5/tcp/443/GET /admin/",
            "param:ip:10.0.0.5/tcp/443/GET /admin/?query:id",
            "cred:deploy key #1",
            "finding:01890a5d-ac96-774b-bcce-b302099a8057",
            "plugin:plugin.demo:asset 7: x",
            "param:ip:10.0.0.5/tcp/443/* /?cookie:sid",
        ]
    );

    // Round trip: text → key → text, and the key finds the same entity; a
    // fresh world upserted from the text alone gives the same keys back.
    let mut fresh = World::new();
    for text in &texts {
        let key: DurableKey = text.parse().unwrap();
        assert_eq!(&key.to_string(), text);
        assert_eq!(w.durable_key(w.lookup_durable(&key).unwrap()).unwrap(), key);
        let mut c = Commands::new();
        let h = c.upsert_durable(&key);
        let log = fresh.apply(c);
        assert!(log.rejected().is_empty());
        let id = log.entity(h).unwrap();
        assert_eq!(fresh.durable_key(id).unwrap(), key);
    }
    // Shared parents were upserted once: same entity count as the original.
    assert_eq!(fresh.len(), w.len());
    check_invariants(&fresh);
    assert_eq!(
        fresh.lookup_durable(&"host:ip:10.9.9.9".parse().unwrap()),
        None
    );
    assert_eq!(
        fresh.lookup_durable(&"port:ip:10.9.9.9/tcp/1".parse().unwrap()),
        None
    );
}

#[test]
fn key_text_parser_accepts_canonical_text_only() {
    for bad in [
        "",
        "host",
        "host:",
        "nope:x",
        "host:ip:",
        "host:ip:example.com",
        "host:ip:::ffff:10.0.0.5",
        "host:ip:[::1]",
        "host:ip:2001:DB8::1",
        "host:name:Example.com",
        "host:name:example.com.",
        "host:name:10.0.0.5",
        "host:addr:10.0.0.5",
        "port:ip:10.0.0.5",
        "port:ip:10.0.0.5/tcp",
        "port:ip:10.0.0.5/TCP/443",
        "port:ip:10.0.0.5/icmp/443",
        "port:ip:10.0.0.5/tcp/0",
        "port:ip:10.0.0.5/tcp/0443",
        "port:ip:10.0.0.5/tcp/+443",
        "port:ip:10.0.0.5/tcp/65536",
        "port:ip:10.0.0.5/tcp/443/",
        "port:ip:10.0.0.5/tcp/443/x",
        "endpoint:ip:10.0.0.5/tcp/443",
        "endpoint:ip:10.0.0.5/tcp/443/GET",
        "endpoint:ip:10.0.0.5/tcp/443/GET admin",
        "endpoint:ip:10.0.0.5/tcp/443/GET /a\\b",
        "endpoint:ip:10.0.0.5/tcp/443/G@T /",
        "endpoint:ip:10.0.0.5/tcp/443/ /",
        "endpoint:ip:10.0.0.5/tcp/443/GET /a?query:id",
        "param:ip:10.0.0.5/tcp/443/GET /a",
        "param:ip:10.0.0.5/tcp/443/GET /a?id",
        "param:ip:10.0.0.5/tcp/443/GET /a?header:id",
        "param:ip:10.0.0.5/tcp/443/GET /a?query:a b",
        "cred:",
        "cred:a\nb",
        "finding:nope",
        "finding:01890A5D-AC96-774B-BCCE-B302099A8057",
        "plugin:demo",
        "plugin:Bad Name:x",
        "plugin:demo:",
    ] {
        assert!(bad.parse::<DurableKey>().is_err(), "{bad:?}");
    }
    // A child under the wrong kind of parent cannot be built by hand either.
    let host = DurableKey::host(hk("10.0.0.5"));
    assert!(matches!(
        host.clone().endpoint(m("GET"), p("/")),
        Err(KeyError::WrongParent { .. })
    ));
    assert!(host.clone().param(ParamLocation::Query, q("a")).is_err());
    assert!(host.clone().port(Proto::Tcp, 0).is_err());
    let port = host.port(Proto::Tcp, 80).unwrap();
    assert!(port.clone().port(Proto::Tcp, 81).is_err());
    assert_eq!(port.parent().map(DurableKey::kind), Some(KeyKind::Host));
}
