//! QC1 tests: the cast grammar, each payload kind, each insert mode
//! byte-exact, the encoding, hostile files, the registry and the loader.

use super::*;
use crate::insertion::{build_request, BuildOptions, Context};
use crate::net::Scheme;
use crate::ritual::{AttackPlan, Processed, Processor};

const GET: &[u8] = b"GET /search?q=abc&page=2 HTTP/1.1\r\nHost: example.test\r\n\r\n";

fn target() -> Target {
    Target::new(Scheme::Http, "example.test", 80)
}

fn get() -> HttpMessage {
    HttpMessage::request(GET.to_vec())
}

/// The span of the first `needle` in `msg`.
fn span_of(msg: &HttpMessage, needle: &[u8]) -> Span {
    let bytes = msg.as_bytes();
    let start = bytes
        .windows(needle.len())
        .position(|w| w == needle)
        .unwrap();
    Span::new(start, start + needle.len())
}

fn cast(src: &str) -> Cast {
    Cast::from_toml(src.as_bytes()).unwrap()
}

fn err(src: &str) -> String {
    Cast::from_toml(src.as_bytes()).unwrap_err().to_string()
}

/// Every request the compiled attack sends, built exactly as the runner
/// does: plan → processing rules → point encoding → `build_request`.
fn requests(config: &AttackConfig) -> Vec<Vec<u8>> {
    let sets: Vec<PayloadSet> = config.payload_sets.iter().map(|s| s.set.clone()).collect();
    let plan = AttackPlan::new(config.attack_type, config.points.len(), sets).unwrap();
    let processor = Processor::new(&config.payload_sets[0].processing).unwrap();
    plan.requests_from(0)
        .unwrap()
        .map(|r| {
            let r = r.unwrap();
            let processed: Vec<(usize, Vec<u8>)> = r
                .assignments
                .iter()
                .map(|a| {
                    let point = config.points.get(a.point).unwrap();
                    match processor.process(&a.payload, &point.base_value).unwrap() {
                        Processed::Use(p) => (a.point, p),
                        Processed::Skip => panic!("skipped"),
                    }
                })
                .collect();
            let pairs: Vec<(&InsertionPoint, &[u8])> = processed
                .iter()
                .map(|(i, p)| (config.points.get(*i).unwrap(), p.as_slice()))
                .collect();
            build_request(
                &config.template,
                &pairs,
                BuildOptions {
                    update_content_length: config.options.update_content_length,
                },
            )
            .unwrap()
            .as_bytes()
            .to_vec()
        })
        .collect()
}

const MINIMAL: &str = r#"
    [cast]
    id = "x"
    name = "X"
    INSERT
    [cast.payloads]
    kind = "list"
    items = ["P"]
"#;

fn with_insert(mode: &str) -> Cast {
    cast(&MINIMAL.replace("INSERT", &format!("insert = \"{mode}\"")))
}

#[test]
fn the_builtin_byte_cast_percent_encodes_every_byte() {
    let reg = CastRegistry::builtin().unwrap();
    let c = reg.get("bytes-00-ff").unwrap();
    assert_eq!(c.request_count(), PayloadCount::Exact(256));
    let msg = get();
    let config = c.compile(target(), &msg, span_of(&msg, b"abc")).unwrap();
    assert_eq!(config.attack_type, AttackType::Single);
    assert_eq!(config.points.len(), 1);
    assert!(config.options.update_content_length);
    let sent = requests(&config);
    assert_eq!(sent.len(), 256);
    // Transmuter's `url-encode-all` emits upper-case hex.
    for (i, want) in [(0x00, "%00"), (0x41, "%41"), (0xff, "%FF")] {
        let line = format!("GET /search?q={want}&page=2 HTTP/1.1\r\n");
        assert!(
            sent[i].starts_with(line.as_bytes()),
            "{i:#x}: {}",
            String::from_utf8_lossy(&sent[i])
        );
    }
}

#[test]
fn the_raw_byte_cast_sends_the_byte_itself() {
    let reg = CastRegistry::builtin().unwrap();
    let c = reg.get("bytes-00-ff-raw").unwrap();
    let msg = get();
    let config = c.compile(target(), &msg, span_of(&msg, b"abc")).unwrap();
    let sent = requests(&config);
    assert_eq!(sent.len(), 256);
    assert!(sent[0].starts_with(b"GET /search?q=\x00&page=2"));
    assert!(sent[0xff].starts_with(b"GET /search?q=\xff&page=2"));
}

#[test]
fn builtins_all_load_byte_range_first_and_ship_no_attack_strings() {
    let reg = CastRegistry::builtin().unwrap();
    let ids: Vec<&str> = reg.list().iter().map(Cast::id).collect();
    assert_eq!(
        ids,
        [
            "bytes-00-ff",
            "bytes-00-ff-raw",
            "ascii-printable",
            "special-chars",
            "digits-0-999"
        ]
    );
    assert_eq!(
        reg.get("ascii-printable").unwrap().request_count(),
        PayloadCount::Exact(95)
    );
    assert_eq!(
        reg.get("digits-0-999").unwrap().request_count(),
        PayloadCount::Exact(1000)
    );
    // Single characters only: every special-chars payload is one char.
    let special = reg.get("special-chars").unwrap();
    let payloads: Vec<Vec<u8>> = special
        .payload_set()
        .iter_from(0)
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert!(payloads.len() >= 14);
    assert!(payloads.iter().all(|p| p.len() == 1), "{payloads:?}");
    for c in reg.list() {
        // Every built-in round-trips through `to_toml`.
        let again = Cast::from_toml(c.to_toml().unwrap().as_bytes()).unwrap();
        assert_eq!(again.spec(), c.spec(), "{}", c.id());
    }
}

#[test]
fn each_payload_kind_compiles_to_its_ritual_set() {
    let bytes = cast(
        r#"[cast]
        id = "b"
        name = "B"
        [cast.payloads]
        kind = "bytes"
        from = 0x10
        to = 0x1f
        step = 4"#,
    );
    let got: Vec<Vec<u8>> = bytes
        .payload_set()
        .iter_from(0)
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert_eq!(got, [vec![0x10], vec![0x14], vec![0x18], vec![0x1c]]);
    // Defaults: 0..=255 in steps of 1.
    let all = cast("[cast]\nid = \"a\"\nname = \"A\"\n[cast.payloads]\nkind = \"bytes\"\n");
    assert_eq!(all.payload_count(), PayloadCount::Exact(256));

    let numbers = cast(
        r#"[cast]
        id = "n"
        name = "N"
        [cast.payloads]
        kind = "numbers"
        from = 250
        to = 256
        step = 3
        base = "HEX"
        min_digits = 3"#,
    );
    let got: Vec<String> = numbers
        .payload_set()
        .iter_from(0)
        .unwrap()
        .map(|p| String::from_utf8(p.unwrap()).unwrap())
        .collect();
    assert_eq!(got, ["0FA", "0FD", "100"]);

    let chars = cast(
        r#"[cast]
        id = "c"
        name = "C"
        [cast.payloads]
        kind = "chars"
        set = "aé'""#,
    );
    let got: Vec<Vec<u8>> = chars
        .payload_set()
        .iter_from(0)
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert_eq!(got, [b"a".to_vec(), "é".as_bytes().to_vec(), b"'".to_vec()]);

    let list = cast(
        r#"[cast]
        id = "l"
        name = "L"
        [cast.payloads]
        kind = "list"
        items = ["one", "two"]"#,
    );
    assert_eq!(list.payload_count(), PayloadCount::Exact(2));
}

#[test]
fn file_payloads_are_confined_to_the_casts_folder() {
    let src = |path: &str| {
        format!("[cast]\nid = \"f\"\nname = \"F\"\n[cast.payloads]\nkind = \"file\"\npath = \"{path}\"\n")
    };
    // No folder (a built-in or a pasted string): refused.
    assert!(err(&src("words.txt")).contains("casts folder"));
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("words.txt"), "a\nb\nc\n").unwrap();
    let c = Cast::from_toml_in(src("words.txt").as_bytes(), dir.path()).unwrap();
    assert!(matches!(c.payload_set(), PayloadSet::Wordlist(p)
            if p == &std::fs::canonicalize(dir.path().join("words.txt")).unwrap()));
    assert_eq!(c.payload_count(), PayloadCount::Unknown);
    for bad in ["../words.txt", "a/../../x", "", "./x"] {
        let e = Cast::from_toml_in(src(bad).as_bytes(), dir.path())
            .unwrap_err()
            .to_string();
        assert!(e.contains("relative path inside"), "{bad}: {e}");
    }
    // QC2: an absolute path is refused in a (shareable) project folder.
    let e = Cast::from_toml_in(src("/etc/passwd").as_bytes(), dir.path())
        .unwrap_err()
        .to_string();
    assert!(e.contains("only a saved Cast in <config>/casts"), "{e}");
}

#[test]
fn replace_swaps_the_selection_and_uses_the_context_encoding() {
    let msg = get();
    let c = with_insert("replace");
    let config = c.compile(target(), &msg, span_of(&msg, b"abc")).unwrap();
    let p = config.points.get(0).unwrap();
    assert_eq!(p.context, Context::ParamValue);
    assert_eq!(p.encoding, Encoding::UrlForm, "context is the default");
    let mut spaced = c.clone();
    spaced.set = PayloadSet::list(["a b"]);
    let sent = requests(
        &spaced
            .compile(target(), &msg, span_of(&msg, b"abc"))
            .unwrap(),
    );
    assert!(sent[0].starts_with(b"GET /search?q=a%20b&page=2 HTTP/1.1\r\n"));
    // `encoding = "none"` inserts verbatim.
    let raw = cast(&MINIMAL.replace("INSERT", "encoding = \"none\""));
    let mut raw = raw;
    raw.set = PayloadSet::list(["a b"]);
    let sent = requests(&raw.compile(target(), &msg, span_of(&msg, b"abc")).unwrap());
    assert!(sent[0].starts_with(b"GET /search?q=a b&page=2"));
}

#[test]
fn append_and_prepend_keep_the_selected_bytes_byte_exact() {
    // A selection whose bytes the context encoding *would* change (`%41`
    // would become `%2541`): they must survive untouched.
    let raw = b"GET /p?q=%41x HTTP/1.1\r\nHost: h\r\n\r\n".to_vec();
    let msg = HttpMessage::request(raw);
    let span = span_of(&msg, b"%41x");
    let mut append = with_insert("append");
    append.set = PayloadSet::list(["<>"]);
    let config = append.compile(target(), &msg, span).unwrap();
    let p = config.points.get(0).unwrap();
    assert!(p.span.is_empty() && p.span.start == span.end);
    let sent = requests(&config);
    assert!(
        sent[0].starts_with(b"GET /p?q=%41x%3C%3E HTTP/1.1\r\n"),
        "{}",
        String::from_utf8_lossy(&sent[0])
    );
    let mut prepend = with_insert("prepend");
    prepend.set = PayloadSet::list(["<>"]);
    let sent = requests(&prepend.compile(target(), &msg, span).unwrap());
    assert!(sent[0].starts_with(b"GET /p?q=%3C%3E%41x HTTP/1.1\r\n"));
}

#[test]
fn wrap_puts_the_same_payload_on_both_sides() {
    let msg = get();
    let mut wrap = with_insert("wrap");
    wrap.set = PayloadSet::list(["'", "\""]);
    let config = wrap.compile(target(), &msg, span_of(&msg, b"abc")).unwrap();
    assert_eq!(config.attack_type, AttackType::Mirror);
    assert_eq!(config.points.len(), 2);
    let sent = requests(&config);
    assert_eq!(sent.len(), 2);
    assert!(sent[0].starts_with(b"GET /search?q=%27abc%27&page=2"));
    assert!(sent[1].starts_with(b"GET /search?q=%22abc%22&page=2"));
    // A caret has no two sides.
    let caret = Span::empty(span_of(&msg, b"abc").start);
    assert_eq!(
        wrap.compile(target(), &msg, caret).unwrap_err(),
        CastError::WrapNeedsSelection
    );
}

#[test]
fn a_caret_inserts_for_replace_append_and_prepend() {
    let msg = get();
    let at = span_of(&msg, b"abc").start;
    for mode in ["replace", "append", "prepend"] {
        let mut c = with_insert(mode);
        c.set = PayloadSet::list(["Z"]);
        assert!(c.allows_caret());
        let sent = requests(&c.compile(target(), &msg, Span::empty(at)).unwrap());
        assert!(
            sent[0].starts_with(b"GET /search?q=Zabc&page=2"),
            "{mode}: {}",
            String::from_utf8_lossy(&sent[0])
        );
    }
}

/// QA-2419: a selection holding a whole CRLF of the head (every edge on a
/// boundary) or reaching into the body is refused before anything runs;
/// a multi-line selection inside the body is fine.
#[test]
fn qa_selections_across_head_line_breaks_are_refused() {
    let msg = HttpMessage::request(
        b"POST /a HTTP/1.1\r\nHost: h\r\nContent-Length: 7\r\n\r\nx\r\ny\r\nz".to_vec(),
    );
    for mode in ["replace", "append", "prepend", "wrap"] {
        let c = with_insert(mode);
        let crlf_ho = span_of(&msg, b"\r\nHo");
        let e = c.compile(target(), &msg, crlf_ho).unwrap_err();
        assert!(matches!(e, CastError::CrossesLineBreak), "{mode}: {e}");
        assert!(e.to_string().contains("select within one line"), "{e}");
        // From the last header into the body.
        let across = span_of(&msg, b"7\r\n\r\nx");
        assert!(matches!(
            c.compile(target(), &msg, across),
            Err(CastError::CrossesLineBreak)
        ));
        // Inside the body several lines are allowed.
        let body = span_of(&msg, b"x\r\ny");
        assert!(c.compile(target(), &msg, body).is_ok(), "{mode}");
        // A header value with its CR is refused; within the line is fine.
        assert!(c.compile(target(), &msg, span_of(&msg, b"h\r")).is_err());
        assert!(c
            .compile(target(), &msg, Span::new(crlf_ho.start + 2, crlf_ho.end))
            .is_ok());
    }
}

#[test]
fn bad_selections_surface_the_insertion_error() {
    let msg = HttpMessage::request("GET /é HTTP/1.1\r\nHost: h\r\n\r\n".as_bytes().to_vec());
    let c = with_insert("replace");
    let inside = span_of(&msg, "é".as_bytes());
    let split = Span::new(inside.start, inside.start + 1);
    let e = c.compile(target(), &msg, split).unwrap_err();
    assert!(matches!(e, CastError::Selection(_)));
    assert!(e.to_string().contains("splits a character"), "{e}");
    let crlf = span_of(&msg, b"\r\n");
    let e = c
        .compile(target(), &msg, Span::new(crlf.start, crlf.start + 1))
        .unwrap_err();
    assert!(
        e.to_string().contains("splits a character or line break"),
        "{e}"
    );
    let out = Span::new(0, msg.len() + 5);
    assert!(c.compile(target(), &msg, out).is_err());
    // A response is not a request.
    let resp = HttpMessage::response(b"HTTP/1.1 200 OK\r\n\r\n".to_vec());
    assert_eq!(
        c.compile(target(), &resp, Span::new(0, 4)).unwrap_err(),
        CastError::NotARequest
    );
}

#[test]
fn content_length_follows_the_payload() {
    let raw = b"POST /f HTTP/1.1\r\nHost: h\r\nContent-Length: 5\r\n\r\na=abc".to_vec();
    let msg = HttpMessage::request(raw);
    let mut c = with_insert("replace");
    c.set = PayloadSet::list(["longer"]);
    let sent = requests(&c.compile(target(), &msg, span_of(&msg, b"abc")).unwrap());
    let text = String::from_utf8_lossy(&sent[0]);
    assert!(text.contains("Content-Length: 8\r\n"), "{text}");
    assert!(text.ends_with("a=longer"));
}

#[test]
fn options_map_onto_attack_options() {
    let c = cast(
        r#"[cast]
        id = "o"
        name = "O"
        [cast.payloads]
        kind = "list"
        items = ["x"]
        [cast.options]
        concurrency = 2
        delay_ms = 150
        jitter_ms = 40"#,
    );
    let o = c.options();
    assert_eq!(o.concurrency, 2);
    assert_eq!(o.throttle, Throttle::new(150, 40));
    assert!(o.update_content_length);
    assert!(
        o.baseline,
        "a Quick Cast sends the baseline row first (QC3)"
    );
    let again = Cast::from_toml(c.to_toml().unwrap().as_bytes()).unwrap();
    assert_eq!(again.spec(), c.spec());
}

#[test]
fn hostile_and_malformed_files_are_refused_with_positions() {
    // Unknown keys at every level, positioned.
    let e = err("[cast]\nid = \"x\"\nname = \"X\"\nbogus = 1\n[cast.payloads]\nkind = \"bytes\"\n");
    assert!(e.contains("bogus") && e.contains("line"), "{e}");
    let e = err("[cast]\nid = \"x\"\nname = \"X\"\n[cast.payloads]\nkind = \"bytes\"\nevil = 2\n");
    assert!(e.contains("evil"), "{e}");
    let e = err("[cast]\nid = \"x\"\nname = \"X\"\n[cast.payloads]\nkind = \"bytes\"\n[cast.options]\nturbo = true\n");
    assert!(e.contains("turbo"), "{e}");
    let e = err("[cast]\nid = \"x\"\nname = \"X\"\n[cast.payloads]\nkind = \"bytes\"\n[other]\n");
    assert!(e.contains("other"), "{e}");
    // Unknown kind, insert mode, encoding and transform.
    assert!(
        err("[cast]\nid = \"x\"\nname = \"X\"\n[cast.payloads]\nkind = \"nope\"\n")
            .contains("nope")
    );
    assert!(err("[cast]\nid = \"x\"\nname = \"X\"\ninsert = \"sideways\"\n[cast.payloads]\nkind = \"bytes\"\n").contains("sideways"));
    assert!(err("[cast]\nid = \"x\"\nname = \"X\"\nencoding = \"rot13\"\n[cast.payloads]\nkind = \"bytes\"\n").contains("rot13"));
    assert_eq!(
        Cast::from_toml(b"[cast]\nid = \"x\"\nname = \"X\"\nencode = [\"rot13\"]\n[cast.payloads]\nkind = \"bytes\"\n").unwrap_err(),
        CastError::UnknownTransform("rot13".into())
    );
    // Out-of-range values.
    assert!(
        err("[cast]\nid = \"x\"\nname = \"X\"\n[cast.payloads]\nkind = \"bytes\"\nto = 256\n")
            .contains("line")
    );
    assert!(
        err("[cast]\nid = \"x\"\nname = \"X\"\n[cast.payloads]\nkind = \"bytes\"\nstep = 0\n")
            .contains("step")
    );
    assert!(err("[cast]\nid = \"x\"\nname = \"X\"\n[cast.payloads]\nkind = \"numbers\"\nfrom = 0\nto = 1\nstep = 0\n").contains("step"));
    assert!(err("[cast]\nid = \"x\"\nname = \"X\"\n[cast.payloads]\nkind = \"numbers\"\nfrom = 0\nto = 9999999999\n").contains("at most"));
    assert!(err(
        "[cast]\nid = \"x\"\nname = \"X\"\n[cast.payloads]\nkind = \"list\"\nitems = []\n"
    )
    .contains("empty"));
    assert!(err(
        "[cast]\nid = \"x\"\nname = \"X\"\n[cast.payloads]\nkind = \"chars\"\nset = \"\"\n"
    )
    .contains("empty"));
    assert!(err("[cast]\nid = \"x\"\nname = \"X\"\n[cast.payloads]\nkind = \"bytes\"\n[cast.options]\nconcurrency = 0\n").contains("concurrency"));
    assert!(err("[cast]\nid = \"x\"\nname = \"X\"\n[cast.payloads]\nkind = \"bytes\"\n[cast.options]\ndelay_ms = 99999999\n").contains("delay_ms"));
    // Bad ids and names.
    for id in ["", "Upper", "-lead", "sp ace", "a/b", &"x".repeat(65)] {
        let src =
            format!("[cast]\nid = \"{id}\"\nname = \"X\"\n[cast.payloads]\nkind = \"bytes\"\n");
        assert!(err(&src).contains("cast.id"), "{id}");
    }
    assert!(
        err("[cast]\nid = \"x\"\nname = \"a\\u001bb\"\n[cast.payloads]\nkind = \"bytes\"\n")
            .contains("control")
    );
    assert!(
        err("[cast]\nid = \"x\"\nname = \"  \"\n[cast.payloads]\nkind = \"bytes\"\n")
            .contains("empty")
    );
    // Missing pieces.
    assert!(err("[cast]\nid = \"x\"\nname = \"X\"\n").contains("payloads"));
    assert!(err("").contains("cast"));
    // Not UTF-8, not TOML, too large: errors, never panics.
    assert!(Cast::from_toml(b"\xff\xfe[cast]").is_err());
    assert!(Cast::from_toml(b"[[[[").is_err());
    let huge = vec![b'#'; usize::try_from(MAX_CAST_FILE_BYTES).unwrap() + 1];
    assert!(Cast::from_toml(&huge)
        .unwrap_err()
        .to_string()
        .contains("too large"));
}

#[test]
fn the_loader_layers_shadows_and_collects_errors() {
    let user = tempfile::tempdir().unwrap();
    let project = tempfile::tempdir().unwrap();
    let mine = |id: &str, item: &str| {
        format!("[cast]\nid = \"{id}\"\nname = \"{item}\"\n[cast.payloads]\nkind = \"list\"\nitems = [\"{item}\"]\n")
    };
    std::fs::write(user.path().join("b.toml"), mine("mine", "user")).unwrap();
    std::fs::write(user.path().join("a.toml"), mine("special-chars", "mine")).unwrap();
    std::fs::write(user.path().join("broken.toml"), "[cast]\nid = 3\n").unwrap();
    std::fs::write(user.path().join(".hidden.toml"), "nope").unwrap();
    std::fs::write(user.path().join("notes.txt"), "nope").unwrap();
    std::fs::write(project.path().join("p.toml"), mine("mine", "project")).unwrap();

    let mut reg = CastRegistry::builtin().unwrap();
    let before = reg.len();
    let report = load_cast_dir(user.path(), &mut reg);
    assert_eq!(report.loaded, ["special-chars", "mine"]);
    assert_eq!(report.shadowed, ["special-chars"]);
    assert_eq!(report.errors.len(), 1);
    assert!(report.errors[0].path.ends_with("broken.toml"));
    let report = load_cast_dir(project.path(), &mut reg);
    assert_eq!(report.shadowed, ["mine"]);
    assert_eq!(reg.len(), before + 1);
    // Built-ins keep their place (a shadowed one too), the byte cast first.
    assert_eq!(reg.list()[0].id(), "bytes-00-ff");
    assert_eq!(reg.list()[3].id(), "special-chars");
    assert_eq!(reg.get("special-chars").unwrap().name(), "mine");
    assert_eq!(reg.get("mine").unwrap().name(), "project");
    // A missing directory is an empty report.
    assert!(load_cast_dir(&user.path().join("none"), &mut reg).is_empty());
}

// ---- QA review (QC1) ---------------------------------------------------

#[test]
fn qa_byte_cast_sends_exactly_percent_00_to_ff_once_encoded() {
    let reg = CastRegistry::builtin().unwrap();
    let c = reg.get("bytes-00-ff").unwrap();
    let msg = get();
    let config = c.compile(target(), &msg, span_of(&msg, b"abc")).unwrap();
    // `encoding = "none"`: the point adds nothing after `url-encode-all`.
    assert_eq!(config.points.get(0).unwrap().encoding, Encoding::None);
    let sent = requests(&config);
    assert_eq!(sent.len(), 256);
    for (b, req) in sent.iter().enumerate() {
        let want = format!("GET /search?q=%{b:02X}&page=2 HTTP/1.1\r\nHost: example.test\r\n\r\n");
        // Byte-exact: `%` (0x25) is `%25`, never `%2525`; nothing else moves.
        assert_eq!(req.as_slice(), want.as_bytes(), "{b:#04x}");
    }
}

#[test]
fn qa_context_encoding_on_a_custom_span_is_framing_safe() {
    // QA-1532: a selection the classifier cannot name (inside the path) is
    // Custom. `encoding = "context"` there must not put a space, CR, LF or
    // another control byte raw into the request line.
    let msg = get();
    let c = cast(
        "[cast]\nid = \"c\"\nname = \"C\"\nencoding = \"context\"\n[cast.payloads]\nkind = \"list\"\nitems = [\"a;b\", \"z\", \"a b\", \"\\r\\n\\u0000\", \"é\"]\n",
    );
    let config = c.compile(target(), &msg, span_of(&msg, b"arch")).unwrap();
    let p = config.points.get(0).unwrap();
    assert_eq!(p.context, Context::Custom);
    assert_eq!(
        p.encoding,
        Encoding::UrlCharsLine(crate::insertion::DEFAULT_URL_ENCODE_CHARS.to_owned())
    );
    let sent = requests(&config);
    let starts = |i: usize, want: &[u8]| {
        assert!(
            sent[i].starts_with(want),
            "{}",
            String::from_utf8_lossy(&sent[i])
        );
    };
    starts(0, b"GET /sea%3Bb?q=abc");
    starts(1, b"GET /sez?q=abc");
    starts(2, b"GET /sea%20b?q=abc");
    starts(3, b"GET /se%0D%0A%00?q=abc");
    starts(4, b"GET /se%C3%A9?q=abc");
    // In the header section CR and LF are encoded (no header injection).
    let hdr =
        HttpMessage::request(b"GET / HTTP/1.1\r\nHost: a.test\r\nX-Note: hello\r\n\r\n".to_vec());
    let custom = |m: &HttpMessage, span: Span| {
        InsertionPoint::new(
            m,
            span,
            Context::Custom,
            "custom",
            Context::Custom.default_encoding(),
        )
        .unwrap()
    };
    let p = custom(&hdr, span_of(&hdr, b"ell"));
    match framing_safe(&hdr, &p) {
        Encoding::UrlChars(set) => assert!(set.ends_with("\r\n"), "{set:?}"),
        other => panic!("{other:?}"),
    }
    assert!(matches!(
        framing_safe(&hdr, &custom(&hdr, span_of(&hdr, b"GET"))),
        Encoding::UrlCharsLine(_)
    ));
    // The body keeps Custom's default; a classified point its own.
    let post = HttpMessage::request(b"POST / HTTP/1.1\r\nHost: a\r\n\r\nraw body".to_vec());
    assert_eq!(
        framing_safe(&post, &custom(&post, span_of(&post, b"body"))),
        Context::Custom.default_encoding()
    );
    let q = InsertionPoint::from_selection(&msg, span_of(&msg, b"abc")).unwrap();
    assert_eq!(framing_safe(&msg, &q), q.encoding);
    // `encoding = "none"` still sends exactly the payload bytes.
    let raw = cast(
        "[cast]\nid = \"r\"\nname = \"R\"\nencoding = \"none\"\n[cast.payloads]\nkind = \"list\"\nitems = [\"a b\"]\n",
    );
    let config = raw.compile(target(), &msg, span_of(&msg, b"arch")).unwrap();
    assert!(requests(&config)[0].starts_with(b"GET /sea b?q=abc"));
}

#[test]
fn qa_byte_range_edges() {
    let one = |from: u8, to: u8, step: u8| {
        let s = format!(
            "[cast]\nid = \"b\"\nname = \"B\"\n[cast.payloads]\nkind = \"bytes\"\nfrom = {from}\nto = {to}\nstep = {step}\n"
        );
        let c = cast(&s);
        let got: Vec<Vec<u8>> = c
            .payload_set()
            .iter_from(0)
            .unwrap()
            .map(Result::unwrap)
            .collect();
        (c.payload_count(), got)
    };
    assert_eq!(one(255, 255, 1), (PayloadCount::Exact(1), vec![vec![0xff]]));
    // Off-grid end: stops before 255, never wraps past it.
    assert_eq!(one(250, 255, 10), (PayloadCount::Exact(1), vec![vec![250]]));
    assert_eq!(
        one(0, 255, 255),
        (PayloadCount::Exact(2), vec![vec![0], vec![255]])
    );
    // Counting down to 0 stops there (no underflow).
    assert_eq!(
        one(5, 0, 3),
        (PayloadCount::Exact(2), vec![vec![5], vec![2]])
    );
    // Resuming at any index yields exactly the tail.
    let all = cast("[cast]\nid = \"a\"\nname = \"A\"\n[cast.payloads]\nkind = \"bytes\"\n");
    for start in [0u64, 1, 128, 255, 256, 1000, u64::MAX] {
        let n = all.payload_set().iter_from(start).unwrap().count() as u64;
        assert_eq!(n, 256u64.saturating_sub(start), "{start}");
    }
    // Out-of-range values are TOML errors, never wraps.
    let base = "[cast]\nid = \"x\"\nname = \"X\"\n[cast.payloads]\nkind = \"bytes\"\n";
    assert!(Cast::from_toml(format!("{base}to = 256\n").as_bytes()).is_err());
    assert!(Cast::from_toml(format!("{base}from = -1\n").as_bytes()).is_err());
    assert!(err(&format!("{base}step = 0\n")).contains("step"));
}

#[test]
fn qa_extreme_number_ranges_never_panic() {
    for (from, to, step) in [
        (i64::MIN, i64::MAX, 1u64),
        (i64::MAX, i64::MIN, 1),
        (0, i64::MAX, 1),
        (i64::MIN, i64::MAX, u64::MAX),
        (i64::MIN, i64::MAX, i64::MAX as u64),
        (i64::MAX, i64::MAX, i64::MAX as u64),
    ] {
        let s = format!(
            "[cast]\nid = \"n\"\nname = \"N\"\n[cast.payloads]\nkind = \"numbers\"\nfrom = {from}\nto = {to}\nstep = {step}\n"
        );
        // Refused (too many, or a step TOML cannot hold) or loaded; never a
        // panic, and a loaded one iterates.
        if let Ok(c) = Cast::from_toml(s.as_bytes()) {
            let n = c.payload_set().iter_from(0).unwrap().take(4).count();
            assert!(n <= 4);
        }
    }
}

#[cfg(unix)]
#[test]
fn qa_file_payloads_refuse_links_out_of_the_casts_folder() {
    let outside = tempfile::tempdir().unwrap();
    std::fs::write(outside.path().join("secret"), "s3cret\n").unwrap();
    let dir = tempfile::tempdir().unwrap();
    std::os::unix::fs::symlink(outside.path().join("secret"), dir.path().join("words.txt"))
        .unwrap();
    std::os::unix::fs::symlink(outside.path(), dir.path().join("lists")).unwrap();
    std::fs::create_dir(dir.path().join("inner")).unwrap();
    std::fs::write(dir.path().join("inner/ok.txt"), "a\n").unwrap();
    std::os::unix::fs::symlink(
        dir.path().join("inner/ok.txt"),
        dir.path().join("alias.txt"),
    )
    .unwrap();
    let src = |path: &str| {
        format!("[cast]\nid = \"f\"\nname = \"F\"\n[cast.payloads]\nkind = \"file\"\npath = \"{path}\"\n")
    };
    for bad in ["words.txt", "lists/secret"] {
        let e = Cast::from_toml_in(src(bad).as_bytes(), dir.path())
            .unwrap_err()
            .to_string();
        assert!(e.contains("leaves the casts folder"), "{bad}: {e}");
    }
    // A missing file is refused at load, with the reason.
    assert!(Cast::from_toml_in(src("nope.txt").as_bytes(), dir.path()).is_err());
    // A link that stays inside is fine; the resolved path is what runs.
    let c = Cast::from_toml_in(src("alias.txt").as_bytes(), dir.path()).unwrap();
    let want = std::fs::canonicalize(dir.path().join("inner/ok.txt")).unwrap();
    assert!(matches!(c.payload_set(), PayloadSet::Wordlist(p) if p == &want));
}

/// QA-2417: a cast file that is itself a link out of the casts folder is
/// refused unread, and no parse error quotes a line of any file.
#[cfg(unix)]
#[test]
fn qa_cast_files_linking_out_of_the_folder_are_not_read() {
    let outside = tempfile::tempdir().unwrap();
    std::fs::write(
        outside.path().join("passwd"),
        "root:x:0:0:root:/root:/bin/bash\n",
    )
    .unwrap();
    let dir = tempfile::tempdir().unwrap();
    std::os::unix::fs::symlink(outside.path().join("passwd"), dir.path().join("evil.toml"))
        .unwrap();
    // A bad file of its own: refused with a position, no excerpt.
    std::fs::write(dir.path().join("bad.toml"), "secret-line-here\n").unwrap();
    // A link to a cast inside the folder still loads.
    std::fs::create_dir(dir.path().join("inner")).unwrap();
    std::fs::write(
        dir.path().join("inner/ok.toml"),
        "[cast]\nid = \"ok\"\nname = \"Ok\"\n[cast.payloads]\nkind = \"list\"\nitems = [\"a\"]\n",
    )
    .unwrap();
    std::os::unix::fs::symlink(
        dir.path().join("inner/ok.toml"),
        dir.path().join("alias.toml"),
    )
    .unwrap();
    let mut reg = CastRegistry::new();
    let report = load_cast_dir(dir.path(), &mut reg);
    assert_eq!(report.loaded, vec!["ok".to_owned()]);
    assert_eq!(report.errors.len(), 2, "{:?}", report.errors);
    let evil = report
        .errors
        .iter()
        .find(|e| e.path.ends_with("evil.toml"))
        .unwrap();
    assert!(
        evil.message.contains("outside the casts folder"),
        "{}",
        evil.message
    );
    let bad = report
        .errors
        .iter()
        .find(|e| e.path.ends_with("bad.toml"))
        .unwrap();
    assert!(
        bad.message.starts_with("line 1, column "),
        "{}",
        bad.message
    );
    for e in &report.errors {
        assert!(!e.message.contains("root:x"), "{}", e.message);
        assert!(!e.message.contains("secret-line"), "{}", e.message);
        assert!(!e.path.to_string_lossy().contains("passwd"));
    }
}

#[test]
fn qa_loader_refuses_oversized_files_and_skips_non_casts() {
    let dir = tempfile::tempdir().unwrap();
    let big = format!(
        "[cast]\nid = \"big\"\nname = \"Big\"\n[cast.payloads]\nkind = \"list\"\nitems = [{}]\n",
        vec!["\"a\""; 40_000].join(",")
    );
    std::fs::write(dir.path().join("big.toml"), big).unwrap();
    std::fs::write(dir.path().join(".hidden.toml"), "garbage").unwrap();
    std::fs::write(dir.path().join("notes.txt"), "garbage").unwrap();
    std::fs::create_dir(dir.path().join("dir.toml")).unwrap();
    let mut reg = CastRegistry::builtin().unwrap();
    let before = reg.len();
    let report = load_cast_dir(dir.path(), &mut reg);
    assert!(report.loaded.is_empty(), "{report:?}");
    assert_eq!(report.errors.len(), 1, "{report:?}");
    assert!(report.errors[0].message.contains("too large"));
    assert_eq!(reg.len(), before);
}

// ---- QC2: file trust, saving, the insertion dropdown, the preview ----------

fn file_src(path: &str) -> String {
    format!("[cast]\nid = \"f\"\nname = \"F\"\n[cast.payloads]\nkind = \"file\"\npath = '{path}'\n")
}

#[test]
fn absolute_file_paths_follow_the_trust_rules() {
    let dir = tempfile::tempdir().unwrap();
    let list = dir.path().join("list.txt");
    std::fs::write(&list, "a\n").unwrap();
    let abs = list.to_string_lossy().into_owned();
    let casts = dir.path().join("casts");
    std::fs::create_dir(&casts).unwrap();
    // <config>/casts: an absolute path loads (resolved).
    let c =
        Cast::from_toml_trusted(file_src(&abs).as_bytes(), &casts, FileTrust::UserConfig).unwrap();
    assert!(matches!(c.payload_set(), PayloadSet::Wordlist(p)
        if p == &std::fs::canonicalize(&list).unwrap()));
    // ...but a missing one does not.
    let gone = dir.path().join("gone.txt").to_string_lossy().into_owned();
    assert!(
        Cast::from_toml_trusted(file_src(&gone).as_bytes(), &casts, FileTrust::UserConfig).is_err()
    );
    // <project>/casts: refused with the reason.
    let e = Cast::from_toml_trusted(file_src(&abs).as_bytes(), &casts, FileTrust::Confined)
        .unwrap_err()
        .to_string();
    assert!(e.contains("a project's casts folder is shareable"), "{e}");
    // The loader applies the same rule per folder.
    std::fs::write(casts.join("f.toml"), file_src(&abs)).unwrap();
    let mut reg = CastRegistry::new();
    assert_eq!(
        load_cast_dir_trusted(&casts, &mut reg, FileTrust::UserConfig).loaded,
        ["f"]
    );
    let mut reg = CastRegistry::new();
    let report = load_cast_dir(&casts, &mut reg);
    assert!(report.loaded.is_empty());
    assert!(report.errors[0].message.contains("shareable"), "{report:?}");
    // Operator-typed: absolute as typed (no I/O, so even a missing file
    // builds; Ritual reports it when it runs); relative is refused.
    let spec = |path: &str| CastSpec {
        id: "o".into(),
        name: "O".into(),
        description: None,
        insert: InsertMode::Replace,
        encoding: EncodingChoice::Context,
        encode: Vec::new(),
        recipe: None,
        payloads: PayloadSpec::File { path: path.into() },
        options: OptionsSpec::default(),
    };
    assert!(Cast::from_spec_trusted(spec(&gone), None, FileTrust::Operator).is_ok());
    let e = Cast::from_spec_trusted(spec("words.txt"), None, FileTrust::Operator)
        .unwrap_err()
        .to_string();
    assert!(e.contains("absolute path"), "{e}");
}

/// One cast of every payload kind, through TOML and back.
#[test]
fn every_kind_round_trips_through_toml() {
    let dir = tempfile::tempdir().unwrap();
    let list = dir.path().join("w.txt");
    std::fs::write(&list, "a\n").unwrap();
    let abs = std::fs::canonicalize(&list).unwrap();
    let kinds = [
        PayloadSpec::Bytes {
            from: 1,
            to: 9,
            step: 2,
        },
        PayloadSpec::Numbers {
            from: -5,
            to: 5,
            step: 5,
            base: BaseSpec::HexUpper,
            min_digits: 3,
        },
        PayloadSpec::Chars {
            set: "a'\"é".into(),
        },
        PayloadSpec::List {
            items: vec!["x".into(), "a,b".into(), "\\".into(), String::new()],
        },
        PayloadSpec::File {
            path: abs.to_string_lossy().into_owned(),
        },
    ];
    for payloads in kinds {
        let spec = CastSpec {
            id: "rt".into(),
            name: "Round trip".into(),
            description: Some("d".into()),
            insert: InsertMode::Wrap,
            encoding: EncodingChoice::None,
            encode: vec!["url-encode-all".into(), "base64-encode".into()],
            recipe: None,
            payloads,
            options: OptionsSpec {
                concurrency: Some(3),
                delay_ms: Some(10),
                jitter_ms: Some(4),
            },
        };
        let c = Cast::from_spec_trusted(spec.clone(), None, FileTrust::Operator).unwrap();
        let text = c.to_toml().unwrap();
        let back = Cast::from_toml_trusted(text.as_bytes(), dir.path(), FileTrust::UserConfig)
            .unwrap_or_else(|e| panic!("{e}: {text}"));
        assert_eq!(back.spec(), &spec, "{text}");
    }
}

#[test]
fn saving_writes_the_id_file_refuses_overwrite_and_reloads() {
    let dir = tempfile::tempdir().unwrap();
    let casts = dir.path().join("casts");
    let c = cast(MINIMAL_LIST);
    let path = save_cast(&casts, SaveDest::User, &c, false).unwrap();
    assert_eq!(path, casts.join("l.toml"));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&path).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
        let mode = std::fs::metadata(&casts).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o700);
    }
    // Never silently over an existing one.
    assert_eq!(
        save_cast(&casts, SaveDest::User, &c, false),
        Err(CastSaveError::Exists(path.clone()))
    );
    assert!(save_cast(&casts, SaveDest::User, &c, true).is_ok());
    let mut reg = CastRegistry::builtin().unwrap();
    let report = load_cast_dir_trusted(&casts, &mut reg, FileTrust::UserConfig);
    assert_eq!(report.loaded, ["l"]);
    assert_eq!(reg.get("l").map(Cast::name), Some("L"));
    // An absolute file path never goes to a project folder.
    let list = dir.path().join("w.txt");
    std::fs::write(&list, "a\n").unwrap();
    let spec = CastSpec {
        id: "w".into(),
        name: "W".into(),
        description: None,
        insert: InsertMode::Replace,
        encoding: EncodingChoice::Context,
        encode: Vec::new(),
        recipe: None,
        payloads: PayloadSpec::File {
            path: list.to_string_lossy().into_owned(),
        },
        options: OptionsSpec::default(),
    };
    let file = Cast::from_spec_trusted(spec, None, FileTrust::Operator).unwrap();
    assert_eq!(
        save_cast(&dir.path().join("p"), SaveDest::Project, &file, false),
        Err(CastSaveError::AbsoluteInProject)
    );
    assert!(save_cast(&casts, SaveDest::User, &file, false).is_ok());
    // A built-in id is known as one (a saved copy shadows it).
    assert!(CastRegistry::is_builtin_id("bytes-00-ff"));
    assert!(!CastRegistry::is_builtin_id("l"));
    assert_eq!(slug("My Cast: 2!"), "my-cast-2");
    assert_eq!(slug("!!!"), "cast");
}

/// QA (QC2): the id clash is found under any file name, not only
/// `<id>.toml`; an overwrite replaces that file (one file per id).
#[test]
fn saving_finds_the_same_id_under_another_file_name() {
    let dir = tempfile::tempdir().unwrap();
    let casts = dir.path().join("casts");
    std::fs::create_dir(&casts).unwrap();
    let other = casts.join("my-quotes.toml");
    std::fs::write(
        &other,
        MINIMAL_LIST.replace("name = \"L\"", "name = \"Old\""),
    )
    .unwrap();
    // Unreadable and hidden files never count as the id.
    std::fs::write(casts.join("broken.toml"), "id = \"l\"\n[cast").unwrap();
    std::fs::write(casts.join(".l.toml"), MINIMAL_LIST).unwrap();
    let c = cast(MINIMAL_LIST);
    assert_eq!(
        save_cast(&casts, SaveDest::User, &c, false),
        Err(CastSaveError::Exists(other.clone()))
    );
    assert!(!casts.join("l.toml").exists(), "nothing written beside it");
    assert_eq!(
        save_cast(&casts, SaveDest::User, &c, true),
        Ok(other.clone())
    );
    assert!(!casts.join("l.toml").exists());
    let mut reg = CastRegistry::new();
    let report = load_cast_dir_trusted(&casts, &mut reg, FileTrust::UserConfig);
    assert_eq!(report.loaded, ["l"]);
    assert!(report.shadowed.is_empty());
    assert_eq!(reg.get("l").map(Cast::name), Some("L"));
    // A different id still gets its own `<id>.toml`.
    let m = cast(&MINIMAL_LIST.replace("id = \"l\"", "id = \"m\""));
    assert_eq!(
        save_cast(&casts, SaveDest::User, &m, false),
        Ok(casts.join("m.toml"))
    );
}

#[cfg(unix)]
#[test]
fn saving_never_writes_through_a_symlink() {
    let dir = tempfile::tempdir().unwrap();
    let casts = dir.path().join("casts");
    std::fs::create_dir(&casts).unwrap();
    let elsewhere = dir.path().join("elsewhere.toml");
    std::fs::write(&elsewhere, "keep").unwrap();
    std::os::unix::fs::symlink(&elsewhere, casts.join("l.toml")).unwrap();
    let c = cast(MINIMAL_LIST);
    assert!(matches!(
        save_cast(&casts, SaveDest::User, &c, true),
        Err(CastSaveError::NotAFile(_))
    ));
    assert_eq!(std::fs::read_to_string(&elsewhere).unwrap(), "keep");
}

const MINIMAL_LIST: &str =
    "[cast]\nid = \"l\"\nname = \"L\"\n[cast.payloads]\nkind = \"list\"\nitems = [\"a b\", \"z\"]\n";

#[test]
fn compile_at_a_discovered_point_uses_its_encoding() {
    let msg = get();
    let found = crate::insertion::discover(&msg);
    let q = found
        .points
        .iter()
        .find(|p| p.base_value == b"abc")
        .unwrap()
        .clone();
    let c = cast(MINIMAL_LIST);
    let config = c.compile_at(target(), &msg, &q).unwrap();
    let p = config.points.get(0).unwrap();
    assert_eq!(p.encoding, q.encoding);
    assert_eq!(p.span, q.span);
    let sent = requests(&config);
    assert!(sent[0].starts_with(b"GET /search?q=a%20b&page=2"));
    // `none` still means verbatim.
    let raw =
        cast(&MINIMAL_LIST.replace("[cast.payloads]", "encoding = \"none\"\n[cast.payloads]"));
    let sent = requests(&raw.compile_at(target(), &msg, &q).unwrap());
    assert!(sent[0].starts_with(b"GET /search?q=a b&page=2"));
}

#[test]
fn the_preview_applies_the_chain_and_the_encoding() {
    let c = cast(
        "[cast]\nid = \"b\"\nname = \"B\"\nencode = [\"url-encode-all\"]\n[cast.payloads]\nkind = \"bytes\"\n",
    );
    let p = c.preview(&Encoding::None);
    assert_eq!(p.count, PayloadCount::Exact(256));
    assert_eq!(p.first.as_deref(), Some(&b"%00"[..]));
    assert_eq!(p.last.as_deref(), Some(&b"%FF"[..]));
    let l = cast(MINIMAL_LIST).preview(&Encoding::UrlForm);
    assert_eq!(l.first.as_deref(), Some(&b"a%20b"[..]));
    assert_eq!(l.last.as_deref(), Some(&b"z"[..]));
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("w.txt"), "a\n").unwrap();
    let f = Cast::from_toml_in(
        "[cast]\nid = \"f\"\nname = \"F\"\n[cast.payloads]\nkind = \"file\"\npath = \"w.txt\"\n"
            .as_bytes(),
        dir.path(),
    )
    .unwrap();
    let p = f.preview(&Encoding::None);
    assert_eq!((p.first, p.last), (None, None), "a wordlist is never read");
}

/// TX-T9: `recipe = "<name>"` adds a saved-recipe rule after the `encode`
/// chain; it is resolved when the Cast fires (the Ritual rule), so the
/// compiled attack names it and the preview says nothing it cannot know.
#[test]
fn a_cast_recipe_is_the_last_processing_rule_and_resolved_at_fire() {
    use crate::ritual::{resolve_recipes, RecipeRule};
    struct One;
    impl crate::scanner::RecipeResolver for One {
        fn resolve(&self, _: &str) -> Result<crate::recipe::Recipe, String> {
            Ok(crate::recipe::single("upper-case", serde_json::json!({})))
        }
    }
    let src = MINIMAL_LIST.replace(
        "name = \"L\"\n",
        "name = \"L\"\nencode = [\"url-encode-all\"]\nrecipe = \"hexdec\"\n",
    );
    let c = cast(&src);
    assert_eq!(c.spec().recipe.as_deref(), Some("hexdec"));
    let msg = get();
    let mut config = c.compile(target(), &msg, span_of(&msg, b"abc")).unwrap();
    let rules = &mut config.payload_sets[0].processing;
    assert!(matches!(rules[0], ProcessingRule::Transform(_)));
    assert!(
        matches!(&rules[1], ProcessingRule::Recipe(RecipeRule { name, recipe: None }) if name == "hexdec")
    );
    // Unresolved, it never compiles: no silent no-op.
    assert!(Processor::new(rules).is_err());
    resolve_recipes(rules, &One).unwrap();
    let p = Processor::new(rules).unwrap();
    assert_eq!(
        p.process(b"a b", b"").unwrap(),
        Processed::Use(b"%61%20%62".to_vec())
    );
    assert_eq!(c.preview(&crate::insertion::Encoding::None).first, None);
    // It round-trips through the file.
    let back = Cast::from_toml(c.to_toml().unwrap().as_bytes()).unwrap();
    assert_eq!(back.spec().recipe.as_deref(), Some("hexdec"));
}

/// CRASHFILES-7: a saved Cast loads again. A list over the file limit was
/// written, and with `overwrite` replaced the good file.
#[test]
fn a_saved_cast_is_never_too_large_to_load() {
    let dir = tempfile::tempdir().unwrap();
    let casts = dir.path().join("casts");
    save_cast(&casts, SaveDest::User, &cast(MINIMAL_LIST), false).unwrap();
    let mut spec = cast(MINIMAL_LIST).spec().clone();
    spec.payloads = PayloadSpec::List {
        items: (0..10_000).map(|i| format!("payload-{i:05}")).collect(),
    };
    let big = Cast::from_spec(spec, None).unwrap();
    let saved = save_cast(&casts, SaveDest::User, &big, true);
    let mut reg = CastRegistry::new();
    let report = load_cast_dir_trusted(&casts, &mut reg, FileTrust::UserConfig);
    assert_eq!(report.loaded, ["l"], "saved: {saved:?}");
}

proptest::proptest! {
    /// Any bytes, and a real Cast with a piece replaced: a Cast or an
    /// error, never a panic.
    #[test]
    fn any_cast_file_is_read_without_a_panic(
        junk in proptest::collection::vec(proptest::prelude::any::<u8>(), 0..256),
        at in 0usize..200,
        len in 0usize..40,
        with in proptest::collection::vec(proptest::prelude::any::<u8>(), 0..16),
    ) {
        let _ = Cast::from_toml(&junk);
        let mut src = MINIMAL_LIST.as_bytes().to_vec();
        let at = at.min(src.len());
        let end = (at + len).min(src.len());
        src.splice(at..end, with);
        let _ = Cast::from_toml(&src);
    }
}
