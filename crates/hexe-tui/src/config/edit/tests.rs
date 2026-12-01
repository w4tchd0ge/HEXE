//! `config::edit` tests (§6.3): bytes outside the edited key unchanged,
//! decor kept on replace (the `write_values` regression), inline tables and
//! dotted keys edited in place, new keys and tables placed, removal keeps
//! the comments above, and the write pipeline (conflicts, dry run, new
//! file, links, permissions).

use super::*;

thread_local! {
    /// Makes `replace` fail like a full disk once its temp file exists.
    pub(super) static FAIL_WRITE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

fn set(path: &[&str], key: &str, v: EditValue) -> KeyEdit {
    KeyEdit::set(path, key, v)
}

/// Lines of `a` and `b` that differ, as `(old, new)`.
fn changed_lines<'a>(a: &'a str, b: &'a str) -> Vec<(&'a str, &'a str)> {
    a.lines().zip(b.lines()).filter(|(x, y)| x != y).collect()
}

const FILE: &str = "# mine\n\
[ui]\n\
theme = \"dark\"   # keep this\n\
\n\
# about the mouse\n\
[mouse]\n\
# notch\n\
scroll_lines = 5 # five\n\
hover = false\n\
\n\
[proxy]\n\
listen = \"127.0.0.1:8080\"\n";

/// QA-265: binding the first key in a new table (keymap `[global]`) and
/// then undoing it (a Remove) leaves the file byte-identical — the emptied
/// header and the blank line it was created with go too.
#[test]
fn undo_of_a_first_bind_drops_the_empty_header() {
    let before = "[recast]\n\"recast.cast\" = \"f8\"\n";
    let bound = apply_keymap(
        before,
        &set(&["global"], "app.help", EditValue::Str("f12".into())),
    )
    .unwrap();
    assert!(bound.contains("[global]"), "{bound}");
    let undone = apply_keymap(&bound, &KeyEdit::remove(&["global"], "app.help")).unwrap();
    assert_eq!(undone, before, "not byte-identical:\n{undone:?}");
    // A header that still holds another key keeps its line.
    let two = apply_keymap(
        &bound,
        &set(&["global"], "app.quit", EditValue::Str("ctrl+x".into())),
    )
    .unwrap();
    let one = apply_keymap(&two, &KeyEdit::remove(&["global"], "app.help")).unwrap();
    assert!(one.contains("[global]"), "header dropped too early:\n{one}");
    // A header with its own comment is never dropped (not freshly created).
    let commented =
        "[recast]\n\"recast.cast\" = \"f8\"\n\n# mine\n[global]\n\"app.help\" = \"f12\"\n";
    let kept = apply_keymap(commented, &KeyEdit::remove(&["global"], "app.help")).unwrap();
    assert!(
        kept.contains("[global]"),
        "commented header dropped:\n{kept}"
    );
    // config.toml keeps an emptied section (plain `apply`).
    let cfg = apply(
        "[mouse]\nhover = false\n",
        &KeyEdit::remove(&["mouse"], "hover"),
    )
    .unwrap();
    assert_eq!(cfg, "[mouse]\n", "config header must stay: {cfg:?}");
}

#[test]
fn replacing_a_value_touches_only_its_bytes_and_keeps_the_comment() {
    let out = apply(FILE, &set(&["mouse"], "scroll_lines", EditValue::Int(7))).unwrap();
    assert_eq!(
        changed_lines(FILE, &out),
        [("scroll_lines = 5 # five", "scroll_lines = 7 # five")]
    );
    assert_eq!(out.len(), FILE.len());
    let out = apply(FILE, &set(&["ui"], "theme", EditValue::Str("light".into()))).unwrap();
    assert_eq!(
        changed_lines(FILE, &out),
        [(
            "theme = \"dark\"   # keep this",
            "theme = \"light\"   # keep this"
        )]
    );
}

/// The R2/R3 writer used to replace the whole item (`at[key] = value`),
/// dropping the trailing comment; it now goes through `apply` (§6.3).
#[test]
fn render_save_as_default_keeps_trailing_comments_regression() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    std::fs::write(
        &path,
        "[render.renderer]\n# above\nhtml = \"auto\" # my pick\n",
    )
    .unwrap();
    write_values(&path, &[(&["render", "renderer"], "html", "body")]).unwrap();
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        "[render.renderer]\n# above\nhtml = \"body\" # my pick\n"
    );
}

#[test]
fn inline_tables_and_dotted_keys_are_edited_where_they_are() {
    let text = "mouse = { scroll_lines = 3, hover = true } # inline\n";
    let out = apply(text, &set(&["mouse"], "scroll_lines", EditValue::Int(9))).unwrap();
    assert_eq!(out, "mouse = { scroll_lines = 9, hover = true } # inline\n");
    let out = apply(
        text,
        &set(&["mouse"], "double_click_ms", EditValue::Int(500)),
    )
    .unwrap();
    assert!(out.contains("double_click_ms = 500"), "{out}");
    assert!(out.starts_with("mouse = {"), "{out}");
    let s: crate::config::Settings = toml::from_str(&out).unwrap();
    assert_eq!(s.mouse.double_click_ms, 500);
    let out = apply(text, &KeyEdit::remove(&["mouse"], "hover")).unwrap();
    let s: crate::config::Settings = toml::from_str(&out).unwrap();
    assert!(s.mouse.hover, "removed, so the default");
    assert!(out.contains("scroll_lines = 3"), "{out}");

    let dotted = "# top\nmouse.scroll_lines = 3 # d\nmouse.hover = false\n";
    let out = apply(dotted, &set(&["mouse"], "scroll_lines", EditValue::Int(4))).unwrap();
    assert_eq!(
        out,
        "# top\nmouse.scroll_lines = 4 # d\nmouse.hover = false\n"
    );
    let out = apply(dotted, &KeyEdit::remove(&["mouse"], "scroll_lines")).unwrap();
    assert_eq!(out, "# top\nmouse.hover = false\n");
    let out = apply(
        dotted,
        &set(&["mouse"], "double_click_ms", EditValue::Int(60)),
    )
    .unwrap();
    let s: crate::config::Settings = toml::from_str(&out).unwrap();
    assert_eq!(s.mouse.double_click_ms, 60);
    assert!(!s.mouse.hover);
}

#[test]
fn new_keys_go_at_the_end_of_their_table_or_under_a_new_header() {
    let out = apply(
        FILE,
        &set(&["mouse"], "double_click_ms", EditValue::Int(300)),
    )
    .unwrap();
    assert!(
        out.contains("hover = false\ndouble_click_ms = 300\n\n[proxy]"),
        "{out}"
    );
    let out = apply(FILE, &set(&["render", "pdf"], "dpi", EditValue::Int(90))).unwrap();
    assert!(out.starts_with(FILE), "appended: {out}");
    assert!(out.ends_with("\n\n[render.pdf]\ndpi = 90\n"), "{out}");
    // A table only implied by a sub-table gets its own header.
    let implied = "[render.renderer]\nhtml = \"off\"\n";
    let out = apply(implied, &set(&["render"], "cache_mb", EditValue::Int(64))).unwrap();
    assert_eq!(
        out,
        "[render.renderer]\nhtml = \"off\"\n\n[render]\ncache_mb = 64\n"
    );
    let s: crate::config::Settings = toml::from_str(&out).unwrap();
    assert_eq!(s.render.cache_mb, 64);
    // An empty file and a file without a final newline.
    assert_eq!(
        apply("", &set(&["ui"], "theme", EditValue::Str("ansi".into()))).unwrap(),
        "[ui]\ntheme = \"ansi\"\n"
    );
    assert_eq!(
        apply(
            "[ui]\ncolor = \"16\"",
            &set(&["ui"], "theme", EditValue::Str("ansi".into()))
        )
        .unwrap(),
        "[ui]\ncolor = \"16\"\ntheme = \"ansi\"\n"
    );
    // A header without keys.
    assert_eq!(
        apply(
            "[ui]\n\n[mouse]\n",
            &set(&["ui"], "set_title", EditValue::Bool(false))
        )
        .unwrap(),
        "[ui]\nset_title = false\n\n[mouse]\n"
    );
}

#[test]
fn removing_takes_the_line_and_keeps_comments_and_headers() {
    let out = apply(FILE, &KeyEdit::remove(&["mouse"], "scroll_lines")).unwrap();
    assert_eq!(
        out,
        FILE.replace("scroll_lines = 5 # five\n", ""),
        "the comment above stays"
    );
    let out = apply(&out, &KeyEdit::remove(&["mouse"], "hover")).unwrap();
    assert!(
        out.contains("# about the mouse\n[mouse]\n# notch\n\n[proxy]"),
        "{out}"
    );
    // Absent: unchanged.
    assert_eq!(
        apply(FILE, &KeyEdit::remove(&["jobs"], "timeout_secs")).unwrap(),
        FILE
    );
}

#[test]
fn values_never_reformat_other_strings() {
    let text = "[ui]\ntheme = 'dark'\n[proxy]\nlisten = \"0.0.0.0:1\"\n";
    let out = apply(
        text,
        &set(&["proxy"], "listen", EditValue::Str("127.0.0.1:9".into())),
    )
    .unwrap();
    assert_eq!(
        out,
        "[ui]\ntheme = 'dark'\n[proxy]\nlisten = \"127.0.0.1:9\"\n"
    );
    // Odd characters are escaped, never raw.
    let out = apply(
        "",
        &set(
            &["jobs"],
            "temp_dir",
            EditValue::Str("a\"b\n\u{202e}".into()),
        ),
    )
    .unwrap();
    let s: crate::config::Settings = toml::from_str(&out).unwrap();
    assert_eq!(s.jobs.temp_dir.as_deref(), Some("a\"b\n\u{202e}"));
    assert_eq!(out.lines().count(), 2, "{out}");
}

#[test]
fn raw_values_and_locations() {
    assert_eq!(
        raw_value(FILE, &["mouse"], "scroll_lines").as_deref(),
        Some("5")
    );
    assert_eq!(
        raw_value(FILE, &["ui"], "theme").as_deref(),
        Some("\"dark\"")
    );
    assert_eq!(raw_value(FILE, &["mouse"], "double_click_ms"), None);
    assert_eq!(raw_value("[ui\n", &["ui"], "theme"), None);
    assert_eq!(locate(FILE, &["mouse"], "hover").unwrap().unwrap().line, 9);
    assert!(matches!(
        apply("render = 3\n", &set(&["render", "pdf"], "dpi", EditValue::Int(1))),
        Err(ApplyError::NotATable(p)) if p == "render"
    ));
    assert!(matches!(
        apply("[ui\n", &set(&["ui"], "theme", EditValue::Int(1))),
        Err(ApplyError::Unparseable(_))
    ));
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

fn set_int(path: &[&str], key: &str, v: i64, expect: Option<&str>) -> SettingsEdit {
    edit(path, key, EditOp::Set(EditValue::Int(v)), expect)
}

#[test]
fn write_creates_a_private_file_with_a_header() {
    let dir = tempfile::tempdir().unwrap();
    let sub = dir.path().join("cfg");
    let saved = write(&sub, &set_int(&["mouse"], "scroll_lines", 7, None)).unwrap();
    assert!(saved.created);
    let text = std::fs::read_to_string(sub.join("config.toml")).unwrap();
    assert_eq!(
        text,
        format!("{NEW_FILE_HEADER}[mouse]\nscroll_lines = 7\n")
    );
    assert_eq!(saved.line, Some(4));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let mode = std::fs::metadata(sub.join("config.toml"))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600);
    }
    let c = crate::config::load(&sub).unwrap();
    assert_eq!(c.settings.mouse.scroll_lines, 7);
}

fn keymap_edit(table: &str, id: &str, raw: &str, expect: Option<&str>) -> SettingsEdit {
    let mut e = edit(
        &[table],
        id,
        EditOp::Set(EditValue::Raw(raw.to_owned())),
        expect,
    );
    e.file = ConfigFile::Keymap;
    e
}

/// TV4: a `[plugin-<plugin>-<view>]` table of a plugin that is not loaded
/// survives the write pipeline untouched: the dry run through the real
/// loader finds no error and no new warning in it, and a write to another
/// key changes none of its bytes (nor its comments).
#[test]
fn a_plugin_views_keymap_table_survives_a_write_untouched() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("keymap.toml");
    let table = "# keys for the notes plugin (not installed here)\n\
        [plugin-acme-notes-hosts]\n\
        \"refresh\" = \"f7\"   # mine\n\
        \"export\" = []\n\
        \"plugin_view.actions\" = [\"a\", \"f10\"]\n";
    let before = format!("[global]\n\"app.help\" = \"f11\"\n\n{table}");
    std::fs::write(&path, &before).unwrap();
    let c = crate::config::load(dir.path()).unwrap();
    assert!(c.warnings.is_empty(), "{:?}", c.warnings);
    // The keymap editor rebinds another key.
    write(
        dir.path(),
        &keymap_edit("global", "app.help", "\"f12\"", Some("\"f11\"")),
    )
    .unwrap();
    let after = std::fs::read_to_string(&path).unwrap();
    assert_eq!(
        after,
        format!("[global]\n\"app.help\" = \"f12\"\n\n{table}"),
        "only the edited key changed"
    );
    // And a key in a table of its own.
    write(
        dir.path(),
        &keymap_edit("list", "nav.search", "[\"/\", \"f4\"]", None),
    )
    .unwrap();
    let after = std::fs::read_to_string(&path).unwrap();
    assert!(after.contains(table), "{after}");
    let c = crate::config::load(dir.path()).unwrap();
    assert!(c.warnings.is_empty(), "{:?}", c.warnings);
    let f7: crate::keymap::KeyChord = "f7".parse().unwrap();
    assert_eq!(
        c.keymap
            .plugin_table("plugin-acme-notes-hosts")
            .and_then(|t| t.get("refresh")),
        Some(&vec![f7])
    );
}

/// J2: the keymap editor writes `keymap.toml` through the same pipeline:
/// created private with its own header, comments kept, a same-context
/// conflict refused by the dry run (a new loader warning) unless the
/// other side is unbound in the same write, and `config.toml` untouched.
#[test]
fn keymap_writes_go_through_the_same_pipeline() {
    let dir = tempfile::tempdir().unwrap();
    let saved = write(
        dir.path(),
        &keymap_edit("global", "app.help", "\"f12\"", None),
    )
    .unwrap();
    assert!(saved.created);
    let path = dir.path().join("keymap.toml");
    let text = std::fs::read_to_string(&path).unwrap();
    assert_eq!(
        text,
        format!("{NEW_KEYMAP_HEADER}[global]\n\"app.help\" = \"f12\"\n")
    );
    assert!(!dir.path().join("config.toml").exists());
    // A conflict in one context is a new warning: refused, file unchanged.
    let e = write(
        dir.path(),
        &keymap_edit("global", "app.palette", "\"ctrl+q\"", None),
    )
    .unwrap_err();
    assert!(
        matches!(&e, SaveError::Invalid(_)) && e.reason().contains("app.palette"),
        "{e:?}"
    );
    assert_eq!(std::fs::read_to_string(&path).unwrap(), text);
    // With the other side unbound in the same write it goes through.
    let mut both = keymap_edit("global", "app.palette", "\"ctrl+q\"", None);
    both.also = vec![KeyEdit::set(
        &["global"],
        "app.quit",
        EditValue::Raw("[]".into()),
    )];
    write(dir.path(), &both).unwrap();
    let c = crate::config::load(dir.path()).unwrap();
    assert!(c.warnings.is_empty(), "{:?}", c.warnings);
    let ctrl_q: crate::keymap::KeyChord = "ctrl+q".parse().unwrap();
    assert_eq!(
        c.keymap.lookup(&[], &ctrl_q),
        Some(&crate::action::Action::CommandPalette)
    );
    // The per-key conflict check reads keymap.toml.
    let e = write(
        dir.path(),
        &keymap_edit("global", "app.help", "\"f11\"", Some("\"f10\"")),
    )
    .unwrap_err();
    assert!(matches!(e, SaveError::Conflict { .. }), "{e:?}");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o444)).unwrap();
        let e = write(
            dir.path(),
            &keymap_edit("global", "app.help", "\"f11\"", Some("\"f12\"")),
        )
        .unwrap_err();
        assert_eq!(e.reason(), READ_ONLY_KEYMAP);
        assert!(e.is_read_only());
    }
}

/// §7: a conflict is per key; other keys changed outside are kept.
#[test]
fn conflicts_are_per_key() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    // Someone else changed scroll_lines to 6 after the UI saw 5.
    std::fs::write(&path, "[mouse]\nscroll_lines = 6\nhover = false\n").unwrap();
    let e = write(
        dir.path(),
        &set_int(&["mouse"], "scroll_lines", 7, Some("5")),
    )
    .unwrap_err();
    assert_eq!(
        e,
        SaveError::Conflict {
            now: Some("6".into())
        }
    );
    assert_eq!(e.reason(), "config.toml changed meanwhile");
    // A different key: no conflict, and the outside change stays.
    write(
        dir.path(),
        &edit(
            &["mouse"],
            "hover",
            EditOp::Set(EditValue::Bool(true)),
            Some("false"),
        ),
    )
    .unwrap();
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        "[mouse]\nscroll_lines = 6\nhover = true\n"
    );
    // An absent key expected present (removed outside) is a conflict too.
    let e = write(
        dir.path(),
        &edit(&["mouse"], "double_click_ms", EditOp::Remove, Some("400")),
    )
    .unwrap_err();
    assert_eq!(e, SaveError::Conflict { now: None });
}

/// §5.1: the candidate is dry-run through the real loader: an error or a
/// new warning refuses it (file untouched); removing a warning is allowed.
#[test]
fn the_dry_run_refuses_errors_and_new_warnings() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    let text = "[ui]\ntheme = \"sepia\"\n[mouse]\ncolour = 1\n";
    std::fs::write(&path, text).unwrap();
    let e = write(dir.path(), &set_int(&["mouse"], "scroll_lines", 0, None)).unwrap_err();
    assert_eq!(e.reason(), "0 is out of range 1..=100");
    let e = write(
        dir.path(),
        &set_int(&["render", "pdf"], "max_pages", 500, None),
    )
    .unwrap_err();
    assert!(
        e.reason().contains("over the hard maximum 20"),
        "{}",
        e.reason()
    );
    let e = write(
        dir.path(),
        &edit(
            &["mouse"],
            "hover",
            EditOp::Set(EditValue::Str("yes".into())),
            None,
        ),
    )
    .unwrap_err();
    assert!(
        e.reason().starts_with("invalid type: string \"yes\""),
        "{}",
        e.reason()
    );
    assert_eq!(std::fs::read_to_string(&path).unwrap(), text, "untouched");
    // Existing warnings do not block other edits; fixing one is allowed.
    write(dir.path(), &set_int(&["mouse"], "scroll_lines", 2, None)).unwrap();
    write(
        dir.path(),
        &edit(
            &["ui"],
            "theme",
            EditOp::Set(EditValue::Str("dark".into())),
            Some("\"sepia\""),
        ),
    )
    .unwrap();
    write(
        dir.path(),
        &edit(&["mouse"], "colour", EditOp::Remove, Some("1")),
    )
    .unwrap();
    let c = crate::config::load(dir.path()).unwrap();
    assert!(c.warnings.is_empty(), "{:?}", c.warnings);
}

/// §8.2: a broken value can be fixed or removed; other edits are refused
/// while it stays.
#[test]
fn a_broken_value_can_be_fixed_while_others_are_refused() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    std::fs::write(&path, "[mouse]\nscroll_lines = \"three\"\n").unwrap();
    let e = write(
        dir.path(),
        &edit(
            &["mouse"],
            "hover",
            EditOp::Set(EditValue::Bool(false)),
            None,
        ),
    )
    .unwrap_err();
    assert!(matches!(e, SaveError::Invalid(_)), "{e:?}");
    write(
        dir.path(),
        &set_int(&["mouse"], "scroll_lines", 3, Some("\"three\"")),
    )
    .unwrap();
    assert!(crate::config::load(dir.path()).is_ok());
    std::fs::write(&path, "[mouse]\nscroll_lines = \"three\"\n").unwrap();
    write(
        dir.path(),
        &edit(
            &["mouse"],
            "scroll_lines",
            EditOp::Remove,
            Some("\"three\""),
        ),
    )
    .unwrap();
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "[mouse]\n");
}

#[test]
fn unparseable_and_odd_files_are_never_rewritten() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    std::fs::write(&path, "token = \"hunter2\"\n[mouse\n").unwrap();
    let hover = edit(
        &["mouse"],
        "hover",
        EditOp::Set(EditValue::Bool(false)),
        None,
    );
    let e = write(dir.path(), &hover).unwrap_err();
    assert!(matches!(e, SaveError::Unparseable(_)), "{e:?}");
    assert!(!e.reason().contains("hunter2"));
    std::fs::write(&path, b"x = \"\xff\"\n").unwrap();
    let e = write(dir.path(), &hover).unwrap_err();
    assert_eq!(e, SaveError::Unparseable("not UTF-8".into()));
    std::fs::remove_file(&path).unwrap();
    std::fs::create_dir(&path).unwrap();
    let e = write(dir.path(), &hover).unwrap_err();
    assert!(e.reason().contains("not a regular file"), "{e:?}");
}

/// §8.4: a symlinked config.toml stays a link; the target is written.
#[cfg(unix)]
#[test]
fn a_symlinked_file_stays_a_link() {
    let dir = tempfile::tempdir().unwrap();
    let real = dir.path().join("dotfiles.toml");
    std::fs::write(&real, "[mouse]\nhover = true\n").unwrap();
    let cfg = dir.path().join("cfg");
    std::fs::create_dir(&cfg).unwrap();
    std::os::unix::fs::symlink(&real, cfg.join("config.toml")).unwrap();
    write(
        &cfg,
        &edit(
            &["mouse"],
            "hover",
            EditOp::Set(EditValue::Bool(false)),
            Some("true"),
        ),
    )
    .unwrap();
    assert!(std::fs::symlink_metadata(cfg.join("config.toml"))
        .unwrap()
        .file_type()
        .is_symlink());
    assert_eq!(
        std::fs::read_to_string(&real).unwrap(),
        "[mouse]\nhover = false\n"
    );
}

#[cfg(unix)]
#[test]
fn a_read_only_directory_is_reported() {
    use std::os::unix::fs::PermissionsExt as _;
    let dir = tempfile::tempdir().unwrap();
    let cfg = dir.path().join("ro");
    std::fs::create_dir(&cfg).unwrap();
    std::fs::write(cfg.join("config.toml"), "[mouse]\n").unwrap();
    std::fs::set_permissions(&cfg, std::fs::Permissions::from_mode(0o500)).unwrap();
    let r = write(
        &cfg,
        &edit(
            &["mouse"],
            "hover",
            EditOp::Set(EditValue::Bool(false)),
            None,
        ),
    );
    std::fs::set_permissions(&cfg, std::fs::Permissions::from_mode(0o700)).unwrap();
    // Root ignores directory modes; the check only means something
    // without it.
    if let Err(e) = r {
        assert_eq!(e.reason(), "permission denied");
        assert!(e.is_read_only());
    }
}

/// QA-172: a 0444 config.toml, or a symlink to one, is never rewritten
/// (the atomic rename would replace it without a word).
#[cfg(unix)]
#[test]
fn a_read_only_file_or_a_link_to_one_is_not_rewritten() {
    use std::os::unix::fs::PermissionsExt as _;
    let dir = tempfile::tempdir().unwrap();
    let body = "[mouse]\nhover = true # mine\n";
    // Directly, and through a symlink to a locked file elsewhere.
    let direct = dir.path().join("direct");
    std::fs::create_dir(&direct).unwrap();
    std::fs::write(direct.join("config.toml"), body).unwrap();
    let linked = dir.path().join("linked");
    std::fs::create_dir(&linked).unwrap();
    let elsewhere = dir.path().join("locked.toml");
    std::fs::write(&elsewhere, body).unwrap();
    std::os::unix::fs::symlink(&elsewhere, linked.join("config.toml")).unwrap();
    for (cfg, file) in [
        (&direct, direct.join("config.toml")),
        (&linked, elsewhere.clone()),
    ] {
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o444)).unwrap();
        let r = write(
            cfg,
            &edit(
                &["mouse"],
                "hover",
                EditOp::Set(EditValue::Bool(false)),
                Some("true"),
            ),
        );
        let e = r.err().unwrap();
        assert_eq!(e.reason(), READ_ONLY_FILE);
        assert!(e.is_read_only());
        assert_eq!(std::fs::read_to_string(&file).unwrap(), body);
        // Render's "Save as default" takes the same path.
        let r = write_values(&cfg.join("config.toml"), &[(&["render"], "x", "y")]);
        assert_eq!(r.err().as_deref(), Some(READ_ONLY_FILE));
        assert_eq!(std::fs::read_to_string(&file).unwrap(), body);
    }
    assert!(std::fs::symlink_metadata(linked.join("config.toml"))
        .unwrap()
        .file_type()
        .is_symlink());
}

/// Collaborator → Oracle: an `[oracle]` key is read from an old-only
/// `[collaborator]` table, and the first Settings edit renames that table's
/// header in place (keys, comments and order kept) instead of adding an
/// `[oracle]` that would shadow it.
#[test]
fn an_old_collaborator_table_is_renamed_by_the_first_oracle_edit() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    let old = "[ui]\ntheme = \"dark\"\n\n# my server\n[collaborator] # OAST\n\
               backend = \"interactsh\"\nserver_url = \"https://oast.example\"\n\
               token = \"t0k\" # secret\n";
    std::fs::write(&path, old).unwrap();
    assert_eq!(
        raw_value(old, &["oracle"], "token").as_deref(),
        Some("\"t0k\"")
    );
    assert_eq!(locate(old, &["oracle"], "token").unwrap().unwrap().line, 8);
    // A remove of an absent key changes nothing, so it renames nothing.
    assert_eq!(
        apply(old, &KeyEdit::remove(&["oracle"], "poll_interval_secs")).unwrap(),
        old
    );
    let saved = write(
        dir.path(),
        &set_int(&["oracle"], "poll_interval_secs", 9, None),
    )
    .unwrap();
    let text = std::fs::read_to_string(&path).unwrap();
    assert_eq!(
        changed_lines(old, &text),
        [("[collaborator] # OAST", "[oracle] # OAST")]
    );
    assert!(
        text.ends_with("token = \"t0k\" # secret\npoll_interval_secs = 9\n"),
        "{text}"
    );
    assert_eq!(saved.line, Some(9));
    let c = crate::config::load(dir.path()).unwrap();
    assert!(c.warnings.is_empty(), "{:?}", c.warnings);
    assert_eq!(c.settings.oracle.token.as_deref(), Some("t0k"));
    assert_eq!(c.settings.oracle.poll_interval_secs, 9);

    // The conflict check sees the old table's value too.
    std::fs::write(&path, old).unwrap();
    let e = write(
        dir.path(),
        &edit(
            &["oracle"],
            "token",
            EditOp::Set(EditValue::Str("new".into())),
            None,
        ),
    )
    .unwrap_err();
    assert_eq!(
        e,
        SaveError::Conflict {
            now: Some("\"t0k\"".into())
        }
    );
}

/// With both tables in the file, edits go to `[oracle]` (the one the
/// loader reads) and the ignored `[collaborator]` is left alone.
#[test]
fn with_both_tables_oracle_is_edited_and_collaborator_left_alone() {
    let both = "[collaborator]\ntoken = \"old\"\n\n[oracle]\nserver_url = \"https://n.example\"\n";
    assert_eq!(raw_value(both, &["oracle"], "token"), None);
    let out = apply(
        both,
        &set(&["oracle"], "token", EditValue::Str("new".into())),
    )
    .unwrap();
    assert_eq!(
        out,
        "[collaborator]\ntoken = \"old\"\n\n[oracle]\nserver_url = \"https://n.example\"\n\
         token = \"new\"\n"
    );
}

/// Dotted `collaborator.x = …` keys on several lines cannot be renamed in
/// one place: the edit is refused with what to do, never half-renamed.
#[test]
fn a_dotted_old_table_is_refused_not_half_renamed() {
    let dotted = "collaborator.backend = \"interactsh\"\ncollaborator.token = \"t\"\n";
    let e = apply(
        dotted,
        &set(&["oracle"], "poll_interval_secs", EditValue::Int(9)),
    )
    .unwrap_err();
    assert!(
        matches!(&e, ApplyError::Unverified(m) if m.contains("rename the table")),
        "{e:?}"
    );
    // An inline table is one key: renamed in place.
    let inline = "collaborator = { backend = \"interactsh\" }\n";
    let out = apply(
        inline,
        &set(&["oracle"], "poll_interval_secs", EditValue::Int(9)),
    )
    .unwrap();
    let t: toml::Table = out.parse().unwrap();
    assert!(t.get("collaborator").is_none(), "{out}");
    assert_eq!(
        t.get("oracle")
            .and_then(|o| o.get("poll_interval_secs"))
            .and_then(toml::Value::as_integer),
        Some(9),
        "{out}"
    );
}

#[test]
fn secrets_never_reach_debug() {
    let e = edit(
        &["oracle"],
        "token",
        EditOp::Set(EditValue::Str("s3cr3t-value".into())),
        Some("\"old-s3cr3t\""),
    );
    let shown = format!("{e:?}");
    assert!(!shown.contains("s3cr3t"), "{shown}");
    let c = SaveError::Conflict {
        now: Some("\"s3cr3t\"".into()),
    };
    assert!(!format!("{c:?}").contains("s3cr3t"));
}

/// Resizable split panes (`[layout.<tool>]`): a ratio + orientation round-trip
/// (write → load → read back), keeping comments and other keys, and a second
/// write updating only the edited values.
#[test]
fn layout_persists_and_round_trips() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    std::fs::write(&path, "# mine\n[ui]\ntheme = \"dark\" # keep\n").unwrap();
    super::write_layout(&path, "recast", Some("cols"), Some(&[70, 30])).unwrap();
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(
        text.starts_with("# mine\n[ui]\ntheme = \"dark\" # keep\n"),
        "{text}"
    );
    assert!(text.contains("orientation = \"cols\""), "{text}");
    assert!(text.contains("ratio = [70, 30]"), "{text}");
    let c = crate::config::load(dir.path()).unwrap();
    assert!(c.warnings.is_empty(), "{:?}", c.warnings);
    let entry = c.settings.layout.get("recast").expect("saved layout");
    assert_eq!(entry.orientation.as_deref(), Some("cols"));
    assert_eq!(entry.ratio.as_deref(), Some(&[70u16, 30][..]));
    // A second write replaces only the edited values.
    super::write_layout(&path, "recast", None, Some(&[40, 60])).unwrap();
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(text.contains("ratio = [40, 60]"), "{text}");
    assert!(
        text.contains("orientation = \"cols\""),
        "orientation kept: {text}"
    );
}

/// A bespoke-layout tool persists its multi-boundary ratio under its own id
/// (e.g. Proxy's `[history, request]` percentages) and loads back verbatim.
#[test]
fn layout_persists_a_bespoke_tool_id() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    super::write_layout(&path, "proxy", None, Some(&[40, 65])).unwrap();
    super::write_layout(&path, "scanner", None, Some(&[70])).unwrap();
    let c = crate::config::load(dir.path()).unwrap();
    assert!(c.warnings.is_empty(), "{:?}", c.warnings);
    assert_eq!(
        c.settings.layout.get("proxy").and_then(|e| e.ratio.clone()),
        Some(vec![40, 65])
    );
    assert_eq!(
        c.settings
            .layout
            .get("scanner")
            .and_then(|e| e.ratio.clone()),
        Some(vec![70])
    );
}
