use std::time::Duration;

use proptest::prelude::*;

use super::*;
use crate::history::{HistoryQuery, MimeKind, ToolSource};

fn q(input: &str) -> FilterQuery {
    let parsed = parse(input).unwrap_or_else(|e| panic!("{input:?}: {e}"));
    lower(&parsed).unwrap_or_else(|e| panic!("{input:?}: {e}"))
}

fn error(input: &str) -> FilterError {
    match parse(input).and_then(|p| lower(&p)) {
        Ok(f) => panic!("{input:?} should fail, got {f:?}"),
        Err(e) => e,
    }
}

/// The text the span of `input`'s error marks.
fn marked(input: &str) -> String {
    let e = error(input);
    input
        .get(e.span.start..e.span.end)
        .unwrap_or("?")
        .to_owned()
}

#[test]
fn plain_text_stays_a_substring_search() {
    assert_eq!(q("login").text.as_deref(), Some("login"));
    assert_eq!(q("  admin   panel ").text.as_deref(), Some("admin panel"));
    // Not fields: searched as typed.
    for t in [
        "http://x.test/a",
        "a:b",
        "-1",
        "--help",
        "x|y",
        "a(b)",
        "NOT",
        "foo)",
    ] {
        assert_eq!(q(t).text.as_deref(), Some(t), "{t}");
    }
    assert_eq!(q("\"two  spaces\"").text.as_deref(), Some("two  spaces"));
    assert_eq!(
        q("say \"a \\\"b\\\"\"").text.as_deref(),
        Some("say a \"b\"")
    );
    assert_eq!(q("   "), FilterQuery::default());
}

#[test]
fn the_phase_one_fields_map_to_the_query() {
    let f = q("host:Shop.test,*.cdn.test method:post,PUT status:4xx,>=500 port:8000..8999 \
               path:/api mime:json,text source:recast,ext scope:yes params:no since:5m last:500 admin");
    assert_eq!(f.hosts, ["Shop.test"]);
    assert_eq!(f.host_globs, ["*.cdn.test"]);
    assert_eq!(f.methods, ["POST", "PUT"]);
    assert_eq!(f.status, vec![400..=499, 500..=999]);
    assert_eq!(f.ports, vec![8000..=8999]);
    assert_eq!(f.path.as_deref(), Some("/api"));
    assert_eq!(
        f.mime,
        vec![
            MimeKind::Json,
            MimeKind::Text,
            MimeKind::Form,
            MimeKind::Multipart
        ]
    );
    assert_eq!(f.sources, vec![ToolSource::Recast, ToolSource::Extension]);
    assert_eq!((f.scope, f.params), (Some(true), Some(false)));
    assert_eq!(f.since, Some(Duration::from_secs(300)));
    assert_eq!(f.last, Some(500));
    assert_eq!(f.text.as_deref(), Some("admin"));

    let mut hq = HistoryQuery::default();
    f.apply(&mut hq);
    assert_eq!(hq.host.as_deref(), Some("Shop.test"));
    assert_eq!(hq.host_patterns, ["%.cdn.test"]);
    assert_eq!(hq.method.as_deref(), Some("POST"));
    assert_eq!(hq.also_methods, ["PUT"]);
    assert_eq!(hq.port, None);
    assert_eq!(hq.port_ranges, vec![8000..=8999]);
    assert!(hq.in_scope_only && !hq.has_params);
    assert_eq!(hq.exclude.len(), 1, "params:no leaves out rows with params");
    assert!(hq.exclude[0].has_params);
    assert_eq!((hq.since, hq.last), (f.since, Some(500)));

    // One exact port is the site map's column.
    let mut hq = HistoryQuery::default();
    q("port:443").apply(&mut hq);
    assert_eq!((hq.port, hq.port_ranges.len()), (Some(443), 0));
}

#[test]
fn the_old_terms_keep_their_meaning() {
    // The Logger's terms before E9, and the pivots' spelling.
    let f = q("host:a.test,b.test port:443 path:/api/v1 method:=get status:200-204 tool:Repeater");
    assert_eq!(f.hosts, ["a.test", "b.test"]);
    assert_eq!(f.methods, ["get"], "method:= keeps the case");
    assert_eq!(f.status, vec![200..=204]);
    assert_eq!(f.sources, vec![ToolSource::Recast]);
    let id = crate::scanner::ScanId::generate();
    assert_eq!(q(&format!("scan:{id}")).session, Some(id.session()));
}

#[test]
fn negation_leaves_rows_out() {
    let f = q("-status:404 NOT host:cdn.test -(method:GET path:/static) login");
    assert_eq!(f.not.len(), 3);
    assert_eq!(f.not[0].status, vec![404..=404]);
    assert_eq!(f.not[1].hosts, ["cdn.test"]);
    assert_eq!(f.not[2].methods, ["GET"]);
    assert_eq!(f.not[2].path.as_deref(), Some("/static"));
    assert_eq!(f.text.as_deref(), Some("login"));
    // The yes/no fields flip.
    assert_eq!(q("-scope:yes").scope, Some(false));
    assert_eq!(q("NOT params:no").params, Some(true));
    assert_eq!(q("-assets:yes").assets, Some(false));
    // Twice is not at all.
    assert_eq!(q("NOT -host:a.test").hosts, ["a.test"]);
}

/// Two terms of one field are an AND, like any two terms; `a,b` is the
/// any-of.
#[test]
fn a_second_term_of_a_field_narrows_further() {
    let f = q("status:4xx status:404 host:a.test,b.test");
    assert_eq!(f.status, vec![400..=499]);
    assert_eq!(f.also.len(), 1);
    assert_eq!(f.also[0].status, vec![404..=404]);
    let mut hq = HistoryQuery::default();
    f.apply(&mut hq);
    assert_eq!(hq.require.len(), 1);
    assert_eq!(
        add_value("login status:4xx", Field::Status, "5xx").as_deref(),
        Some("login status:4xx,5xx")
    );
    assert_eq!(
        add_value("-status:404", Field::Status, "5xx").as_deref(),
        Some("-status:404 status:5xx")
    );
}

#[test]
fn groups_of_and_flatten() {
    assert_eq!(q("(host:a.test status:200)"), q("host:a.test status:200"));
    assert_eq!(q("((login))").text.as_deref(), Some("login"));
}

/// Searched-for text that starts with `)` prints quoted: bare, it closed
/// the group it stands in and the search came back as another one.
#[test]
fn text_with_a_closing_parenthesis_in_front_stays_in_its_group() {
    for (typed, printed) in [
        ("(host \")host\")", "(host \")host\")"),
        ("(\")\" a)", "(\")\" a)"),
        ("(status:404 \")x\") b", "(status:404 \")x\") b"),
        // Alone it reads the same either way.
        (")x", "\")x\""),
    ] {
        let parsed = parse(typed).unwrap_or_else(|e| panic!("{typed:?}: {e}"));
        let once = parsed.expr.as_ref().map(Expr::to_string);
        assert_eq!(once.as_deref(), Some(printed), "{typed:?}");
        let again = parse(printed).unwrap_or_else(|e| panic!("{printed:?}: {e}"));
        assert_eq!(again.expr.map(|e| e.to_string()), once, "{typed:?}");
        assert_eq!(q(printed), q(typed), "{typed:?}");
    }
}

#[test]
fn errors_mark_where_and_say_what() {
    assert_eq!(marked("status:4x9"), "4x9");
    assert!(error("status:4x9").message.contains("4xx"));
    assert_eq!(marked("login port:http"), "http");
    assert_eq!(marked("path:api"), "api");
    assert_eq!(marked("mime:jsn"), "jsn");
    assert_eq!(marked("since:5"), "5");
    assert_eq!(marked("since:5m last:0"), "0");
    assert_eq!(marked("last:many"), "many");
    assert_eq!(marked("scope:maybe"), "maybe");
    assert_eq!(marked("host:"), "host:");
    assert_eq!(marked("a OR b"), "OR");
    assert_eq!(marked("a | b"), "|");
    assert_eq!(marked("size:>10k"), "size:");
    assert_eq!(marked("x \"open"), "\"open");
    assert_eq!(marked("(host:a"), "(");
    assert_eq!(marked("()"), "()");
    assert_eq!(marked("-since:5m"), "-since:5m");
    assert_eq!(marked("host:>a"), "host:>a");
    assert!(error("OR a").message.contains("before"));
    assert!(error("a OR").message.contains("after"));
}

#[test]
fn a_near_miss_field_is_a_hint_not_an_error() {
    let p = parse("stat:4xx").expect("parses");
    assert_eq!(p.hints.len(), 1);
    assert!(p.hints[0].message.contains("status:"), "{:?}", p.hints);
    assert_eq!(lower(&p).expect("text").text.as_deref(), Some("stat:4xx"));
    assert!(parse("http://a.test").expect("parses").hints.is_empty());
    assert!(parse("https:x").expect("parses").hints.is_empty());
}

#[test]
fn completion_lists_fields_by_prefix() {
    let names = |p: &str| -> Vec<&str> { complete_field(p).iter().map(|i| i.name).collect() };
    assert_eq!(names("h"), ["host"]);
    assert_eq!(
        names("s"),
        ["status", "since", "scope", "source", "static", "scan"]
    );
    assert_eq!(names("STA"), ["status", "static"]);
    assert!(names("host").is_empty(), "complete already");
    assert!(names("").is_empty() && names("x1").is_empty());
}

#[test]
fn durations_read_and_print() {
    for (t, secs) in [
        ("30s", 30),
        ("5m", 300),
        ("2h", 7200),
        ("1d", 86_400),
        ("1h30m", 5400),
    ] {
        assert_eq!(parse_duration(t), Some(Duration::from_secs(secs)), "{t}");
        assert_eq!(duration_text(Duration::from_secs(secs)), t);
    }
    for bad in ["", "5", "m", "0m", "5x", "99999999999999999999d", "4000d"] {
        assert_eq!(parse_duration(bad), None, "{bad}");
    }
}

#[test]
fn toggles_edit_the_text() {
    assert_eq!(append_term("", "status:4xx"), "status:4xx");
    assert_eq!(append_term("login  ", "status:4xx"), "login status:4xx");
    let t = "login status:4xx,5xx  \"a b\" -status:404";
    assert_eq!(
        remove_values(t, Field::Status, |v| v == "4xx").as_deref(),
        Some("login status:5xx \"a b\" -status:404")
    );
    assert_eq!(
        remove_values("status:4xx x", Field::Status, |v| v == "4xx").as_deref(),
        Some("x")
    );
    assert_eq!(
        remove_field("since:5m host:a.test -scope:yes", Field::Scope).as_deref(),
        Some("since:5m host:a.test")
    );
    assert_eq!(
        term_values("mime:json x -mime:css", Field::Mime),
        Some(vec!["json".to_owned()])
    );
    assert_eq!(remove_field("\"open", Field::Host), None);
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(2000))]

    /// Hostile input never panics: parsing, lowering, editing.
    #[test]
    fn never_panics(s in "\\PC{0,80}") {
        if let Ok(p) = parse(&s) {
            let _ = lower(&p);
        }
        let _ = remove_field(&s, Field::Status);
        let _ = remove_values(&s, Field::Status, |v| v == "4xx");
        let _ = complete_field(&s);
    }

    /// Filter-shaped input never panics and an error's span is inside the
    /// text on char boundaries.
    #[test]
    fn spans_stay_in_the_text(
        s in "([-(]{0,2}(host|status|port|path|mime|since|last|scope|NOT|OR|x)[:]?[><=]{0,2}[\"a-z0-9.*,/()\\\\ ]{0,6}[) ]{0,2}){0,6}"
    ) {
        match parse(&s).and_then(|p| lower(&p)) {
            Ok(_) => {}
            Err(e) => {
                prop_assert!(e.span.start <= e.span.end && e.span.end <= s.len());
                prop_assert!(s.is_char_boundary(e.span.start) && s.is_char_boundary(e.span.end));
            }
        }
    }

    /// What parses prints in a form that parses to the same thing.
    #[test]
    fn round_trips(
        s in "([-(]{0,2}(host|status|port|path|mime|since|last|scope|NOT|OR|x|\"q r\")[:]?[><=]{0,2}[\"a-z0-9.*,/()\\\\ ]{0,6}[) ]{0,2}){0,6}"
    ) {
        if let Ok(p) = parse(&s) {
            if let Some(e) = &p.expr {
                let once = e.to_string();
                let again = parse(&once);
                prop_assert!(again.is_ok(), "{s:?} printed {once:?}: {again:?}");
                let twice = again.ok().and_then(|p| p.expr).map(|e| e.to_string());
                prop_assert_eq!(Some(once.clone()), twice, "{:?}", s);
                // Same meaning too.
                let a = lower(&p).map_err(|e| e.message);
                let b = parse(&once).and_then(|p| lower(&p)).map_err(|e| e.message);
                prop_assert_eq!(a.is_ok(), b.is_ok());
                if let (Ok(a), Ok(b)) = (a, b) {
                    prop_assert_eq!(a, b);
                }
            }
        }
    }

    #[test]
    fn arbitrary_text_round_trips(s in "\\PC{0,40}") {
        if let Ok(p) = parse(&s) {
            if let Some(e) = &p.expr {
                let once = e.to_string();
                let twice = parse(&once).ok().and_then(|p| p.expr).map(|e| e.to_string());
                prop_assert_eq!(Some(once), twice, "{:?}", s);
            }
        }
    }
}

#[test]
fn deep_nesting_is_refused_not_overflowed() {
    let deep = format!("{}x{}", "(".repeat(10_000), ")".repeat(10_000));
    assert!(parse(&deep).is_err());
    let nots = "NOT ".repeat(1_000) + "host:a";
    assert!(parse(&nots).is_err());
    assert!(parse(&"NOT ".repeat(1_000)).is_ok(), "words");
    assert!(parse(&"x".repeat(MAX_FILTER_BYTES + 1)).is_err());
}
