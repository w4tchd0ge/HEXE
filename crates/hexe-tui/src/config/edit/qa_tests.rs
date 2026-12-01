//! QA J5 review of `config::edit`: hostile and odd TOML (CRLF, BOM, tabs,
//! comments with `=`/`]`/quotes, multi-line and literal strings, inline
//! tables, dotted keys, `[[actions]]`, duplicates, no final newline, an
//! oversized file), atomic-write failures (links, permissions, a full
//! disk, temp-file cleanup) and a proptest over random files and edits.

use super::tests::FAIL_WRITE;
use super::*;

fn set(path: &[&str], key: &str, v: EditValue) -> KeyEdit {
    KeyEdit::set(path, key, v)
}

fn edit(path: &[&str], key: &str, op: EditOp, expect: Option<&str>) -> SettingsEdit {
    SettingsEdit::new(
        KeyEdit {
            path: path.iter().map(|s| (*s).to_owned()).collect(),
            key: key.to_owned(),
            op,
        },
        expect.map(str::to_owned),
    )
}

/// The value at `path`/`key` of `text` as the loader reads it.
fn value_at(text: &str, path: &[&str], key: &str) -> Option<toml::Value> {
    let mut t: toml::Table = text.parse().ok()?;
    for p in path {
        t = match t.remove(*p)? {
            toml::Value::Table(sub) => sub,
            _ => return None,
        };
    }
    t.remove(key)
}

/// A typed number with a tail (`5, hover = false`) in an inline table used
/// to add a second key, which the loader accepted without a warning.
#[test]
fn a_raw_value_cannot_add_keys_regression() {
    let text = "mouse = { scroll_lines = 3 }\n";
    let e = apply(
        text,
        &set(
            &["mouse"],
            "scroll_lines",
            EditValue::Raw("5, hover = false".into()),
        ),
    )
    .unwrap_err();
    assert!(matches!(e, ApplyError::Unverified(_)), "{e:?}");
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("config.toml"), text).unwrap();
    let r = write(
        dir.path(),
        &edit(
            &["mouse"],
            "scroll_lines",
            EditOp::Set(EditValue::Raw("5, hover = false".into())),
            Some("3"),
        ),
    );
    assert!(matches!(r, Err(SaveError::Invalid(_))), "{r:?}");
    assert_eq!(
        std::fs::read_to_string(dir.path().join("config.toml")).unwrap(),
        text
    );
    // A trailing comment is still one value: allowed, and it reads as 5.
    let out = apply(
        "[mouse]\nscroll_lines = 3\n",
        &set(
            &["mouse"],
            "scroll_lines",
            EditValue::Raw("5 # five".into()),
        ),
    )
    .unwrap();
    assert_eq!(value_at(&out, &["mouse"], "scroll_lines"), Some(5.into()));
}

/// A new root key went to the end of the file, inside the last table; it
/// now goes before the first header.
#[test]
fn a_new_root_key_goes_before_the_first_header_regression() {
    let text = "# top\nname = 1\n\n[render.pdf]\ndpi = 1\n";
    let out = apply(text, &set(&[], "foo", EditValue::Int(3))).unwrap();
    assert_eq!(out, "# top\nname = 1\n\nfoo = 3\n[render.pdf]\ndpi = 1\n");
    assert_eq!(value_at(&out, &[], "foo"), Some(3.into()));
    let aot = "[[actions]]\nname = \"x\"\n";
    let out = apply(aot, &set(&[], "foo", EditValue::Int(3))).unwrap();
    assert_eq!(out, "foo = 3\n[[actions]]\nname = \"x\"\n");
}

/// Lines Settings adds use the file's line ending (CRLF files got mixed
/// endings).
#[test]
fn crlf_files_keep_crlf_regression() {
    let text = "# c = ] \"q\"\r\n[mouse]\r\nhover = true\r\n";
    let out = apply(text, &set(&["mouse"], "scroll_lines", EditValue::Int(3))).unwrap();
    assert_eq!(
        out,
        "# c = ] \"q\"\r\n[mouse]\r\nhover = true\r\nscroll_lines = 3\r\n"
    );
    let out = apply(text, &set(&["jobs"], "max_concurrent", EditValue::Int(2))).unwrap();
    assert!(
        out.ends_with("\r\n\r\n[jobs]\r\nmax_concurrent = 2\r\n"),
        "{out:?}"
    );
    assert!(!out.replace("\r\n", "").contains('\n'), "{out:?}");
    let out = apply(text, &KeyEdit::remove(&["mouse"], "hover")).unwrap();
    assert_eq!(out, "# c = ] \"q\"\r\n[mouse]\r\n");
    let out = apply(text, &set(&["mouse"], "hover", EditValue::Bool(false))).unwrap();
    assert_eq!(out, text.replace("true", "false"));
}

#[test]
fn bom_tabs_multiline_and_literal_strings_are_edited_in_place() {
    let bom = "\u{feff}[mouse]\nhover = true\n";
    let out = apply(bom, &set(&["mouse"], "hover", EditValue::Bool(false))).unwrap();
    assert_eq!(out, "\u{feff}[mouse]\nhover = false\n");
    // Regression (proptest): removing the first line dropped the BOM.
    let first = "\u{feff}a = 1\n[mouse]";
    let out = apply(first, &KeyEdit::remove(&[], "a")).unwrap();
    assert_eq!(out, "\u{feff}[mouse]");
    let out = apply(first, &set(&["mouse"], "hover", EditValue::Bool(true))).unwrap();
    assert_eq!(out, "\u{feff}a = 1\n[mouse]\nhover = true\n");
    let tabs = "[mouse]\n\thover\t=\ttrue\t# c = ] \"\n";
    let out = apply(tabs, &set(&["mouse"], "hover", EditValue::Bool(false))).unwrap();
    assert_eq!(out, "[mouse]\n\thover\t=\tfalse\t# c = ] \"\n");
    let ml = "[jobs]\ntemp_dir = \"\"\"\na\n[x]\nb\"\"\" # c\nmax_concurrent = 2\n";
    let out = apply(ml, &set(&["jobs"], "temp_dir", EditValue::Str("q".into()))).unwrap();
    assert_eq!(out, "[jobs]\ntemp_dir = \"q\" # c\nmax_concurrent = 2\n");
    let out = apply(ml, &KeyEdit::remove(&["jobs"], "temp_dir")).unwrap();
    assert_eq!(out, "[jobs]\nmax_concurrent = 2\n");
    let lit = "[jobs]\ntemp_dir = '''\nC:\\x\n'''\n";
    let out = apply(lit, &set(&["jobs"], "max_concurrent", EditValue::Int(3))).unwrap();
    assert_eq!(out, format!("{lit}max_concurrent = 3\n"));
    // Duplicate tables or keys do not parse: never rewritten.
    for dup in [
        "[mouse]\nhover = true\n[mouse]\nx = 1\n",
        "[mouse]\nhover = true\nhover = false\n",
    ] {
        assert!(matches!(
            apply(dup, &set(&["mouse"], "hover", EditValue::Bool(false))),
            Err(ApplyError::Unparseable(_))
        ));
    }
}

/// Invisible and bidi characters beyond the first list, and characters
/// above U+FFFF (`\uXXXX` holds four digits, so `\U` is needed).
#[test]
fn strings_escape_every_invisible_character() {
    let tricky = "a\u{e0041}\u{2028}\u{2029}\u{61c}\u{ad}\u{7f}\u{1b}\u{202e}\u{2066}b";
    let s = basic_string(tricky);
    assert!(s.is_ascii(), "{s}");
    assert!(s.contains("\\U000E0041"), "{s}");
    let out = apply(
        "",
        &set(&["jobs"], "temp_dir", EditValue::Str(tricky.into())),
    )
    .unwrap();
    assert!(out.is_ascii(), "{out}");
    assert_eq!(
        value_at(&out, &["jobs"], "temp_dir"),
        Some(toml::Value::String(tricky.into()))
    );
    // Through toml_edit's document (inline tables) too.
    let out = apply(
        "jobs = { max_concurrent = 2 }\n",
        &set(&["jobs"], "temp_dir", EditValue::Str(tricky.into())),
    )
    .unwrap();
    assert!(out.is_ascii(), "{out}");
    assert_eq!(
        value_at(&out, &["jobs"], "temp_dir"),
        Some(toml::Value::String(tricky.into()))
    );
}

/// A reset of an absent key with no config.toml created a file holding
/// only the header.
#[test]
fn a_no_op_never_creates_or_touches_the_file_regression() {
    let dir = tempfile::tempdir().unwrap();
    let saved = write(dir.path(), &edit(&["mouse"], "hover", EditOp::Remove, None)).unwrap();
    assert!(!saved.created);
    assert!(!dir.path().join("config.toml").exists());
}

#[cfg(unix)]
#[test]
fn links_permissions_and_failed_writes() {
    use std::os::unix::fs::PermissionsExt as _;
    let hover = |expect: Option<&str>| {
        edit(
            &["mouse"],
            "hover",
            EditOp::Set(EditValue::Bool(false)),
            expect,
        )
    };
    let dir = tempfile::tempdir().unwrap();
    // A dangling link is refused, and stays a link.
    let cfg = dir.path().join("dangling");
    std::fs::create_dir(&cfg).unwrap();
    std::os::unix::fs::symlink(dir.path().join("gone.toml"), cfg.join("config.toml")).unwrap();
    let e = write(&cfg, &hover(None)).unwrap_err();
    assert!(e.reason().contains("missing file"), "{e:?}");
    assert!(!dir.path().join("gone.toml").exists());
    assert!(std::fs::symlink_metadata(cfg.join("config.toml"))
        .unwrap()
        .file_type()
        .is_symlink());
    // A link to a directory is not a regular file.
    let cfg = dir.path().join("to-dir");
    std::fs::create_dir(&cfg).unwrap();
    std::os::unix::fs::symlink(dir.path(), cfg.join("config.toml")).unwrap();
    let e = write(&cfg, &hover(None)).unwrap_err();
    assert!(e.reason().contains("not a regular file"), "{e:?}");
    // Permissions are kept.
    let cfg = dir.path().join("mode");
    std::fs::create_dir(&cfg).unwrap();
    let path = cfg.join("config.toml");
    std::fs::write(&path, "[mouse]\nhover = true\n").unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o640)).unwrap();
    write(&cfg, &hover(Some("true"))).unwrap();
    assert_eq!(
        std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
        0o640
    );
    // A full disk: reported, the file unchanged, no temp file left.
    std::fs::write(&path, "[mouse]\nhover = true\n").unwrap();
    FAIL_WRITE.with(|f| f.set(true));
    let r = write(&cfg, &hover(Some("true")));
    FAIL_WRITE.with(|f| f.set(false));
    assert_eq!(r.unwrap_err().reason(), "disk full");
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        "[mouse]\nhover = true\n"
    );
    let left: Vec<_> = std::fs::read_dir(&cfg)
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    assert_eq!(left, [std::ffi::OsString::from("config.toml")]);
}

#[test]
fn a_file_over_the_cap_is_never_edited() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    let mut big = String::from("[mouse]\nhover = true\n");
    while u64::try_from(big.len()).unwrap() <= MAX_FILE_BYTES {
        big.push_str("# padding padding padding padding padding padding padding\n");
    }
    std::fs::write(&path, &big).unwrap();
    let e = write(
        dir.path(),
        &edit(
            &["mouse"],
            "hover",
            EditOp::Set(EditValue::Bool(false)),
            Some("true"),
        ),
    )
    .unwrap_err();
    assert_eq!(e, SaveError::Unparseable("too large to edit".into()));
    assert_eq!(std::fs::read_to_string(&path).unwrap(), big);
}

mod prop {
    //! Random config files and edits: no panic, the result holds exactly
    //! the intended change, and only the edited key's bytes move.
    use super::*;
    use proptest::prelude::*;

    const VALUES: &[&str] = &[
        "1",
        "true",
        "\"s # not = a ] comment\"",
        "'lit\\eral'",
        "\"\"\"\nml\n[x]\n\"\"\"",
        "'''\nraw\n'''",
        "[\n  1,\n  2, # c\n]",
        "{ q = 1, r = \"x\" }",
        "1979-05-27",
        "-0.5",
    ];
    const KEYS: &[&str] = &["a", "hover", "b-c", "x"];
    const TABLES: &[&[&str]] = &[&["mouse"], &["render", "pdf"], &["render"], &["ui"]];
    const PATHS: &[&[&str]] = &[&[], &["mouse"], &["render", "pdf"], &["render"], &["new"]];

    type Keys = Vec<(usize, usize, bool)>;

    #[derive(Debug, Clone)]
    struct Spec {
        crlf: bool,
        bom: bool,
        final_newline: bool,
        root: Keys,
        tables: Vec<(usize, Keys, bool)>,
        actions: bool,
    }

    fn keys() -> impl Strategy<Value = Keys> {
        proptest::collection::vec((0..KEYS.len(), 0..VALUES.len(), any::<bool>()), 0..4)
    }

    fn spec() -> impl Strategy<Value = Spec> {
        (
            any::<bool>(),
            any::<bool>(),
            any::<bool>(),
            keys(),
            proptest::collection::vec((0..TABLES.len(), keys(), any::<bool>()), 0..4),
            any::<bool>(),
        )
            .prop_map(|(crlf, bom, final_newline, root, tables, actions)| Spec {
                crlf,
                bom,
                final_newline,
                root,
                tables,
                actions,
            })
    }

    fn render(s: &Spec) -> String {
        let mut out = String::new();
        if s.bom {
            out.push('\u{feff}');
        }
        let line = |out: &mut String, k: usize, v: usize, comment: bool| {
            out.push_str(&format!("{} = {}", KEYS[k], VALUES[v]));
            if comment {
                out.push_str(" # trailing = ] \"q\"");
            }
            out.push('\n');
        };
        for &(k, v, c) in &s.root {
            line(&mut out, k, v, c);
        }
        for (t, keys, comment) in &s.tables {
            if *comment {
                out.push_str("# about [this] = \"table\"\n");
            }
            out.push_str(&format!("[{}]\n", TABLES[*t].join(".")));
            for &(k, v, c) in keys {
                line(&mut out, k, v, c);
            }
            out.push('\n');
        }
        if s.actions {
            out.push_str("[[actions]]\nname = \"a\"\n");
        }
        if !s.final_newline {
            while out.ends_with('\n') {
                out.pop();
            }
        }
        if s.crlf {
            out = out.replace('\n', "\r\n");
        }
        out
    }

    fn leaves(prefix: &str, t: &toml::Table, out: &mut Vec<(String, toml::Value)>) {
        for (k, v) in t {
            let key = format!("{prefix}{k}");
            match v {
                toml::Value::Table(sub) => leaves(&format!("{key}."), sub, out),
                other => out.push((key, other.clone())),
            }
        }
    }

    fn edit_value() -> impl Strategy<Value = EditValue> {
        prop_oneof![
            any::<i64>().prop_map(EditValue::Int),
            any::<bool>().prop_map(EditValue::Bool),
            "[ -~\u{202e}\u{e0041}\n\t\"\\\\]{0,12}".prop_map(EditValue::Str),
            proptest::sample::select(VALUES).prop_map(|v| EditValue::Raw(v.to_owned())),
            proptest::sample::select(&["5, a = 1", "x = 1", "1 # c", "abc"][..])
                .prop_map(|v| EditValue::Raw(v.to_owned())),
        ]
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(400))]

        #[test]
        fn edits_change_only_their_key(
            s in spec(),
            path in proptest::sample::select(PATHS),
            key in proptest::sample::select(KEYS),
            op in prop_oneof![edit_value().prop_map(EditOp::Set), Just(EditOp::Remove)],
        ) {
            let text = render(&s);
            let e = KeyEdit {
                path: path.iter().map(|p| (*p).to_owned()).collect(),
                key: key.to_owned(),
                op: op.clone(),
            };
            let Ok(before) = text.parse::<toml::Table>() else {
                // Duplicate tables or keys: refused, never rewritten.
                prop_assert!(apply(&text, &e).is_err());
                return Ok(());
            };
            let Ok(out) = apply(&text, &e) else { return Ok(()) };
            let Ok(after) = out.parse::<toml::Table>() else {
                // Only raw text may fail to parse; the dry run refuses it.
                prop_assert!(matches!(op, EditOp::Set(EditValue::Raw(_))), "{out:?}");
                return Ok(());
            };
            // The edited key holds the intended value…
            let dotted = if path.is_empty() {
                key.to_owned()
            } else {
                format!("{}.{key}", path.join("."))
            };
            let got = value_at(&out, path, key);
            match &op {
                EditOp::Remove => prop_assert_eq!(got, None),
                EditOp::Set(v) => {
                    let want: toml::Table = format!("v = {}", v.repr()).parse().unwrap();
                    prop_assert_eq!(got.as_ref(), want.get("v"));
                }
                // The generator only makes Set/Remove.
                EditOp::Restore(_) => unreachable!(),
            }
            // …and every other leaf is unchanged.
            let (mut a, mut b) = (Vec::new(), Vec::new());
            leaves("", &before, &mut a);
            leaves("", &after, &mut b);
            let mine = |k: &String| *k == dotted || k.starts_with(&format!("{dotted}."));
            a.retain(|(k, _)| !mine(k));
            b.retain(|(k, _)| !mine(k));
            prop_assert_eq!(a, b);
            // Bytes: the old text changed only inside the key's span (a
            // replaced value), its own lines (a removal), or nowhere (an
            // insertion), unless the key is in an inline or dotted table.
            let doc = toml_edit::ImDocument::parse(text.as_str()).unwrap();
            if inline_parent(&doc, path) || out == text {
                return Ok(());
            }
            // `out` is `text` with `kept` replaced by something else.
            let around = |kept: std::ops::Range<usize>| {
                let (head, tail) = (&text[..kept.start], &text[kept.end..]);
                out.len() >= head.len() + tail.len()
                    && out.starts_with(head)
                    && out.ends_with(tail)
            };
            match (locate_in(&doc, &text, path, key), &op) {
                (Some(span), EditOp::Set(_)) => {
                    prop_assert!(around(span.value.clone()), "{text:?} -> {out:?}");
                }
                (Some(span), EditOp::Remove) => {
                    // The BOM stays before the first line.
                    let bom = if s.bom { '\u{feff}'.len_utf8() } else { 0 };
                    let lines =
                        line_start(&text, span.key.start).max(bom)..line_end(&text, span.value.end);
                    prop_assert!(around(lines.clone()), "{text:?} -> {out:?}");
                    prop_assert_eq!(out.len(), text.len() - lines.len());
                }
                // The generator only makes Set/Remove.
                (Some(_), EditOp::Restore(_)) => unreachable!(),
                (None, _) => {
                    // One contiguous insertion: every old byte is kept.
                    let prefix = text.bytes().zip(out.bytes()).take_while(|(x, y)| x == y).count();
                    let suffix = text
                        .bytes()
                        .rev()
                        .zip(out.bytes().rev())
                        .take_while(|(x, y)| x == y)
                        .count();
                    prop_assert!(prefix + suffix >= text.len(), "{text:?} -> {out:?}");
                }
            }
            if text.contains("\r\n") {
                prop_assert!(!out.replace("\r\n", "").contains('\n'), "{out:?}");
            }
        }
    }
}

/// QA-261: an undo restores a value the file held over several lines (an
/// array of keys, one per line, with comments). `Raw` writes one line, so
/// it used to keep only `["f9",` and the file no longer parsed: the undo
/// was refused and lost.
#[test]
fn a_multi_line_raw_value_is_restored_on_one_line_regression() {
    let raw = "[\n  \"f9\", # nine\n  \"f8\",\n]";
    assert_eq!(EditValue::Raw(raw.into()).repr(), "[\"f9\", \"f8\"]");
    let nested = "{ a = [\n 1,\n 2 ] }";
    assert_eq!(EditValue::Raw(nested.into()).repr(), "{ a = [1, 2] }");
    // Still one value only: a tail that adds a key is cut as before.
    assert_eq!(
        EditValue::Raw("\"f9\"\nmore = 1".into()).repr(),
        "\"f9\"",
        "not one value: the first line, which the dry run judges"
    );
    // A multi-line string cannot be one line: the first line as before.
    assert_eq!(EditValue::Raw("\"\"\"a\nb\"\"\"".into()).repr(), "\"\"\"a");
    let text = "[recast]\n\"recast.cast\" = [\"f9\", \"f12\"] # mine\n";
    let out = apply(
        text,
        &set(&["recast"], "recast.cast", EditValue::Raw(raw.into())),
    )
    .unwrap();
    assert_eq!(out, "[recast]\n\"recast.cast\" = [\"f9\", \"f8\"] # mine\n");
}

/// QA-262: the other entries of a keymap write (the binding it unbinds, an
/// old spelling it removes) are checked against the file like the main
/// key: a change made outside hexe meanwhile is never overwritten.
#[test]
fn the_other_keys_of_a_write_are_conflict_checked_regression() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("keymap.toml");
    let theirs = "[global]\n\"proxy.intercept_toggle\" = [\"ctrl+t\", \"f7\"]\n";
    std::fs::write(&path, theirs).unwrap();
    let mut e = edit(
        &["global"],
        "app.help",
        EditOp::Set(EditValue::Raw("[\"ctrl+t\", \"f1\"]".into())),
        None,
    );
    e.file = ConfigFile::Keymap;
    e.also = vec![set(
        &["global"],
        "proxy.intercept_toggle",
        EditValue::Raw("[]".into()),
    )];
    // The UI saw no entry for it (the default `ctrl+t`).
    e.also_expect = vec![(
        vec!["global".to_owned()],
        "proxy.intercept_toggle".to_owned(),
        None,
    )];
    assert!(matches!(
        write(dir.path(), &e),
        Err(SaveError::Conflict { now: None })
    ));
    assert_eq!(std::fs::read_to_string(&path).unwrap(), theirs);
    // What the UI saw is still there: written.
    e.also_expect[0].2 = Some("[\"ctrl+t\", \"f7\"]".to_owned());
    write(dir.path(), &e).unwrap();
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(text.contains("\"proxy.intercept_toggle\" = []"), "{text}");
    assert!(
        text.contains("\"app.help\" = [\"ctrl+t\", \"f1\"]"),
        "{text}"
    );
}
