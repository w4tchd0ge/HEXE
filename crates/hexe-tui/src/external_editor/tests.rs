//! Round-trip tests with fake editors (small `sh` scripts) and a recording
//! [`Tty`]; see `crates/hexe-tui/tests/pty_external_editor.rs` for the
//! real terminal.

#![allow(clippy::unwrap_used, clippy::expect_used)] // test code

use super::*;
use crate::action::Action;
use crate::editor::{Editor, EditorOptions, EditorOutcome, Rejection};
use hexe_core::http::HttpMessage;
use proptest::prelude::*;

const GET: &[u8] = b"GET /a HTTP/1.1\r\nHost: example.test\r\n\r\n";
const POST: &[u8] = b"POST /p HTTP/1.1\r\nHost: example.test\r\nContent-Length: 3\r\n\r\na=1";

/// Records what the round trip did to the terminal.
#[derive(Debug, Default)]
struct FakeTty {
    calls: Vec<&'static str>,
    fail_suspend: bool,
}

impl Tty for FakeTty {
    fn suspend(&mut self) -> io::Result<()> {
        self.calls.push("suspend");
        if self.fail_suspend {
            return Err(io::Error::other("no tty"));
        }
        Ok(())
    }

    fn resume(&mut self) -> io::Result<()> {
        self.calls.push("resume");
        Ok(())
    }
}

fn launch(original: &[u8], templates: &[String]) -> Launch {
    Launch {
        tool: TabId(2),
        original: original.to_vec(),
        commands: templates
            .iter()
            .map(|t| EditorCommand {
                template: t.clone(),
            })
            .collect(),
        stem: "recast-request",
        text: false,
    }
}

#[cfg(unix)]
mod unix {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    /// A scratch dir holding fake editors, and a base for temp files.
    struct Fixture {
        root: tempfile::TempDir,
    }

    impl Fixture {
        fn new() -> Self {
            Self {
                root: tempfile::tempdir().unwrap(),
            }
        }

        /// Writes an executable `sh` script; returns `"<path> {file}"`.
        fn editor(&self, name: &str, body: &str) -> String {
            let p = self.root.path().join(name);
            fs::write(&p, format!("#!/bin/sh\n{body}\n")).unwrap();
            fs::set_permissions(&p, fs::Permissions::from_mode(0o755)).unwrap();
            format!("{} {{file}}", p.display())
        }

        fn base(&self) -> PathBuf {
            let b = self.root.path().join("tmp");
            fs::create_dir_all(&b).unwrap();
            b
        }

        fn run(&self, original: &[u8], templates: &[String]) -> (Outcome, FakeTty) {
            let mut tty = FakeTty::default();
            let out = run_in(&self.base(), &launch(original, templates), &mut tty).unwrap();
            (out, tty)
        }

        /// Temp dirs left under the base (must be none after a run).
        fn leftovers(&self) -> Vec<PathBuf> {
            fs::read_dir(self.base())
                .unwrap()
                .map(|e| e.unwrap().path())
                .collect()
        }
    }

    /// Inserts `X-Ext: yes` after the request line, keeping CRLF.
    const APPEND_HEADER: &str = r#"f="$1"
{ head -n 1 "$f"; printf 'X-Ext: yes\r\n'; tail -n +2 "$f"; } > "$f.new" && mv "$f.new" "$f""#;

    #[test]
    fn temp_file_is_private_exact_and_removed_on_drop() {
        let fx = Fixture::new();
        let t = TempMessage::create_in(&fx.base(), "recast-request", POST).unwrap();
        assert_eq!(fs::read(t.path()).unwrap(), POST, "raw bytes, CRLF kept");
        assert_eq!(
            t.path().file_name().unwrap().to_str().unwrap(),
            "recast-request.http"
        );
        let dir_mode = fs::metadata(t.dir()).unwrap().permissions().mode() & 0o777;
        let file_mode = fs::metadata(t.path()).unwrap().permissions().mode() & 0o777;
        assert_eq!(dir_mode, 0o700);
        assert_eq!(file_mode, 0o600);
        let dir = t.dir().to_path_buf();
        // Editors leave swap and backup files next to it; all go.
        fs::write(dir.join(".recast-request.http.swp"), b"x").unwrap();
        drop(t);
        assert!(!dir.exists());
    }

    #[test]
    fn changed_file_is_read_back_exactly() {
        let fx = Fixture::new();
        let (out, tty) = fx.run(GET, &[fx.editor("ed", APPEND_HEADER)]);
        let want = b"GET /a HTTP/1.1\r\nX-Ext: yes\r\nHost: example.test\r\n\r\n".to_vec();
        assert_eq!(
            out,
            Outcome::Changed {
                bytes: want,
                editor: "ed".into(),
                notes: vec![],
                skipped: vec![],
            }
        );
        assert_eq!(tty.calls, ["suspend", "resume"]);
        assert!(fx.leftovers().is_empty(), "{:?}", fx.leftovers());
        assert_eq!(
            out.toast(),
            ("Applied edit from ed".into(), ToastLevel::Success)
        );
    }

    #[test]
    fn unchanged_and_editor_final_newline_are_no_changes() {
        let fx = Fixture::new();
        let (out, _) = fx.run(GET, &[fx.editor("noop", "exit 0")]);
        assert_eq!(
            out,
            Outcome::Unchanged {
                editor: "noop".into(),
                skipped: vec![]
            }
        );
        assert_eq!(out.toast().0, "No changes");
        // vim/nano add a final newline on save; the body had none.
        for eol in ["\\r\\n", "\\n"] {
            let ed = fx.editor("vimish", &format!("printf '{eol}' >> \"$1\""));
            let (out, _) = fx.run(POST, &[ed]);
            assert!(matches!(out, Outcome::Unchanged { .. }), "{eol}: {out:?}");
        }
        // A real edit plus the editor's newline: the edit, without it.
        let ed = fx.editor("vimish2", r#"printf '&b=2\r\n' >> "$1""#);
        let (out, _) = fx.run(POST, &[ed]);
        let Outcome::Changed { bytes, notes, .. } = out else {
            panic!("{out:?}");
        };
        assert!(bytes.ends_with(b"\r\n\r\na=1&b=2"), "{bytes:?}");
        assert_eq!(notes, [Note::FinalNewlineDropped]);
        // A message that ended in a newline keeps the editor's bytes.
        let ed = fx.editor("nl", r#"printf 'x\n' >> "$1""#);
        let (out, _) = fx.run(GET, &[ed]);
        let Outcome::Changed { bytes, .. } = out else {
            panic!("{out:?}");
        };
        assert!(bytes.ends_with(b"\r\n\r\nx\n"));
        // A request written from scratch keeps the blank line ending its
        // head, and its LF head is flagged.
        let ed = fx.editor("scratch", r#"printf 'GET / HTTP/1.1\nHost: x\n\n' > "$1""#);
        let (out, _) = fx.run(b"", &[ed]);
        let Outcome::Changed { bytes, notes, .. } = out else {
            panic!("{out:?}");
        };
        assert_eq!(bytes, b"GET / HTTP/1.1\nHost: x\n\n");
        assert_eq!(notes, [Note::LfHead]);
        // A head-only original is not a body without a newline either.
        let ed = fx.editor("head", r#"printf '\r\n' >> "$1""#);
        let (out, _) = fx.run(b"GET / HTTP/1.1\r\nHost: x\r\n", &[ed]);
        let Outcome::Changed { bytes, notes, .. } = out else {
            panic!("{out:?}");
        };
        assert_eq!(bytes, b"GET / HTTP/1.1\r\nHost: x\r\n\r\n");
        assert!(notes.is_empty(), "{notes:?}");
    }

    #[test]
    fn lf_head_is_applied_as_saved_with_a_caveat() {
        let fx = Fixture::new();
        let ed = fx.editor("lf", r#"printf 'GET /b HTTP/1.1\nHost: x\n\n' > "$1""#);
        let (out, _) = fx.run(GET, &[ed]);
        let Outcome::Changed { bytes, notes, .. } = &out else {
            panic!("{out:?}");
        };
        assert_eq!(bytes, b"GET /b HTTP/1.1\nHost: x\n\n");
        assert_eq!(notes, &[Note::LfHead]);
        let (text, level) = out.toast();
        assert_eq!(text, "Applied edit from lf · head now has LF line endings");
        assert_eq!(level, ToastLevel::Warn);
    }

    #[test]
    fn non_zero_exit_and_signals_discard() {
        let fx = Fixture::new();
        let ed = fx.editor("fail", r#"printf 'X: 1\r\n' >> "$1"; exit 3"#);
        let (out, tty) = fx.run(GET, &[ed]);
        assert_eq!(
            out,
            Outcome::Discarded {
                message: "fail exited with 3 · changes discarded".into()
            }
        );
        assert_eq!(tty.calls, ["suspend", "resume"]);
        assert_eq!(out.toast().1, ToastLevel::Warn);
        let (out, _) = fx.run(GET, &[fx.editor("selfkill", "kill -9 $$")]);
        assert_eq!(
            out,
            Outcome::Discarded {
                message: "selfkill killed by signal 9 · changes discarded".into()
            }
        );
        assert!(fx.leftovers().is_empty());
    }

    #[test]
    fn deleted_file_discards() {
        let fx = Fixture::new();
        let (out, _) = fx.run(GET, &[fx.editor("rm", r#"rm "$1""#)]);
        assert_eq!(
            out,
            Outcome::Discarded {
                message: "Temp file was deleted · changes discarded".into()
            }
        );
        assert!(fx.leftovers().is_empty());
    }

    #[test]
    fn not_found_falls_back_to_the_next_command() {
        let fx = Fixture::new();
        let missing = "/nonexistent/bin/nvim -n {file}".to_owned();
        let bad = "nvim 'unbalanced".to_owned();
        let (out, tty) = fx.run(GET, &[missing, bad, fx.editor("ok", APPEND_HEADER)]);
        let Outcome::Changed { skipped, .. } = &out else {
            panic!("{out:?}");
        };
        assert_eq!(skipped, &["nvim: not found", "nvim: bad command"]);
        assert_eq!(out.toast().0, "Applied edit from ok · nvim: not found");
        // One hand-over for the whole chain.
        assert_eq!(tty.calls, ["suspend", "resume"]);
    }

    #[test]
    fn nothing_starts_keeps_the_builtin_editor() {
        let fx = Fixture::new();
        let (out, tty) = fx.run(
            GET,
            &[
                "/nonexistent/a {file}".into(),
                "/nonexistent/b {file}".into(),
            ],
        );
        assert_eq!(
            out,
            Outcome::NotStarted {
                skipped: vec!["a: not found".into(), "b: not found".into()]
            }
        );
        assert_eq!(
            out.toast(),
            (
                "a: not found · b: not found · kept the built-in editor".into(),
                ToastLevel::Error
            )
        );
        assert_eq!(tty.calls, ["suspend", "resume"], "terminal taken back");
        assert!(fx.leftovers().is_empty());
    }

    #[test]
    fn failed_suspend_resumes_and_reports() {
        let fx = Fixture::new();
        let mut tty = FakeTty {
            fail_suspend: true,
            ..FakeTty::default()
        };
        let marker = fx.root.path().join("ran");
        let ed = fx.editor("ed", &format!("touch '{}'", marker.display()));
        let out = run_in(&fx.base(), &launch(GET, &[ed]), &mut tty).unwrap();
        assert!(matches!(out, Outcome::Failed { .. }), "{out:?}");
        assert_eq!(tty.calls, ["suspend", "resume"]);
        assert!(!marker.exists(), "no editor on a half-suspended terminal");
        assert!(fx.leftovers().is_empty());
    }

    #[test]
    fn waits_for_a_slow_editor() {
        let fx = Fixture::new();
        let ed = fx.editor("slow", &format!("sleep 0.3\n{APPEND_HEADER}"));
        let (out, _) = fx.run(GET, &[ed]);
        assert!(matches!(out, Outcome::Changed { .. }), "{out:?}");
    }

    #[test]
    fn hostile_temp_paths_stay_one_argument() {
        let fx = Fixture::new();
        let log = fx.root.path().join("argv.log");
        let ed = fx.editor(
            "argv",
            &format!(
                "printf '%s\\n' \"$#\" \"$1\" > '{}'\nprintf 'X: y\\r\\n' >> \"$1\"",
                log.display()
            ),
        );
        let base = fx.base().join("a b'c\"d $(touch pwned) `id` ;e");
        fs::create_dir_all(&base).unwrap();
        let mut tty = FakeTty::default();
        let out = run_in(&base, &launch(GET, &[ed]), &mut tty).unwrap();
        assert!(matches!(out, Outcome::Changed { .. }), "{out:?}");
        let logged = fs::read_to_string(&log).unwrap();
        let mut lines = logged.lines();
        assert_eq!(lines.next(), Some("1"), "exactly one argument: {logged}");
        let path = lines.next().unwrap();
        assert!(path.starts_with(base.to_str().unwrap()), "{path}");
        assert!(path.ends_with("/recast-request.http"), "{path}");
        // Nothing was interpreted by a shell.
        assert!(!Path::new("pwned").exists());
        assert!(!base.join("pwned").exists());
        assert!(!Path::new(path).exists(), "temp file removed");
    }

    #[test]
    fn oversized_file_is_discarded() {
        let fx = Fixture::new();
        let ed = fx.editor(
            "huge",
            &format!(
                "head -c {} /dev/zero >> \"$1\"",
                MAX_REINGEST + 1 - u64::try_from(GET.len()).unwrap() + 1
            ),
        );
        let (out, _) = fx.run(GET, &[ed]);
        assert_eq!(
            out,
            Outcome::Discarded {
                message: "Edited file over 32 MiB · discarded".into()
            }
        );
    }

    /// Regression (QA-521): under heavy parallelism a sibling test's fork can
    /// hold a writable copy of our editor script's descriptor, so exec'ing it
    /// fails with `ETXTBSY`. We hold such a descriptor open deliberately here
    /// and release it mid-spawn; the retry in [`super::super::spawn`] must see
    /// past it rather than report the editor as never started.
    #[test]
    fn a_transient_text_file_busy_is_retried_not_surfaced() {
        let fx = Fixture::new();
        let tmpl = fx.editor("busy-ed", "exit 0");
        // The script's path is the part of the template before " {file}".
        let path = tmpl
            .strip_suffix(" {file}")
            .expect("template ends with the placeholder")
            .to_owned();
        // An open write descriptor makes any exec of the file ETXTBSY
        // (no truncate: the script's bytes are left intact).
        let writer = fs::OpenOptions::new()
            .write(true)
            .open(&path)
            .expect("hold a writable descriptor");
        let releaser = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(30));
            drop(writer);
        });
        let (out, _tty) = fx.run(GET, &[tmpl]);
        releaser.join().expect("releaser thread");
        // "exit 0" changes nothing; the point is the editor STARTED.
        assert!(
            matches!(out, Outcome::Unchanged { .. }),
            "spawn should retry past ETXTBSY, got {out:?}"
        );
    }
}

#[test]
fn commands_follow_the_fallback_chain_and_stop_at_builtin() {
    let cfg: EditorsConfig = toml::from_str(
        r#"
        recast = "nvim"
        nvim = "nvim -n {file}"
        "#,
    )
    .unwrap();
    let t = |c: &[EditorCommand]| c.iter().map(|c| c.template.clone()).collect::<Vec<_>>();
    assert_eq!(
        t(&commands(&cfg, EditorContext::Recast, Some("vi"))),
        ["nvim -n {file}", "vi {file}"]
    );
    // Default config: built-in, even with $EDITOR set.
    assert!(commands(&cfg, EditorContext::Other, Some("vi")).is_empty());
    let env: EditorsConfig = toml::from_str(r#"default = "$EDITOR""#).unwrap();
    assert_eq!(
        t(&commands(&env, EditorContext::Other, Some("hx"))),
        ["hx {file}"]
    );
    assert!(commands(&env, EditorContext::Other, None).is_empty());
}

#[test]
fn command_names_are_short_and_clean() {
    let c = |t: &str| EditorCommand { template: t.into() }.name();
    assert_eq!(c("/usr/bin/nvim -n {file}"), "nvim");
    assert_eq!(c("'code insiders' --wait {file}"), "code insiders");
    assert_eq!(c("ed\u{1b}[2J {file}"), "ed·[2J");
    assert_eq!(c("nvim 'oops"), "nvim");
}

#[test]
fn only_an_lf_head_makes_the_toast_a_warning() {
    let toast = |notes: Vec<Note>| {
        Outcome::Changed {
            bytes: vec![],
            editor: "vi".into(),
            notes,
            skipped: vec![],
        }
        .toast()
    };
    assert_eq!(
        toast(vec![Note::FinalNewlineDropped]),
        (
            "Applied edit from vi · final newline dropped".into(),
            ToastLevel::Success
        )
    );
    assert_eq!(
        toast(vec![Note::FinalNewlineDropped, Note::LfHead]).1,
        ToastLevel::Warn
    );
}

#[test]
fn head_endings_classify_the_head_only() {
    assert_eq!(head_endings(GET), Endings::Crlf);
    assert_eq!(head_endings(b"GET / HTTP/1.1\nHost: x\n\n"), Endings::Lf);
    assert_eq!(
        head_endings(b"GET / HTTP/1.1\r\nHost: x\n\r\n"),
        Endings::Lf
    );
    // LF in the body does not count.
    assert_eq!(
        head_endings(b"POST / HTTP/1.1\r\n\r\na\nb\n"),
        Endings::Crlf
    );
    assert_eq!(head_endings(b"GET /"), Endings::None);
}

#[test]
fn edited_bytes_debug_prints_only_the_length() {
    let b = EditedBytes(b"secret".to_vec());
    assert_eq!(format!("{b:?}"), "EditedBytes(6 bytes)");
    assert_eq!(
        Action::ExternalEdited(b).to_string(),
        "external edit (6 bytes)"
    );
}

#[test]
fn changed_lines_examples() {
    // Header inserted after line 1: only that region is replaced.
    let old = b"GET / HTTP/1.1\r\nHost: x\r\n\r\n";
    let new = b"GET / HTTP/1.1\r\nX: 1\r\nHost: x\r\n\r\n";
    assert_eq!(changed_lines(old, new), (16, 16, 22));
    // A change inside a multi-byte character stays on line boundaries.
    let old = "a\r\nb\u{e9}c\r\nz".as_bytes();
    let new = "a\r\nb\u{e8}c\r\nz".as_bytes();
    assert_eq!(changed_lines(old, new), (3, 9, 9));
    assert_eq!(changed_lines(b"", b"x"), (0, 0, 1));
    assert_eq!(changed_lines(b"x", b""), (0, 1, 0));
    assert_eq!(changed_lines(b"same", b"same"), (0, 0, 0));
}

proptest! {
    #[test]
    fn changed_lines_rebuilds_new(
        old in proptest::collection::vec(prop_oneof![Just(b'\n'), Just(b'a'), Just(b'b'), Just(0xc3u8)], 0..40),
        new in proptest::collection::vec(prop_oneof![Just(b'\n'), Just(b'a'), Just(b'b'), Just(0xc3u8)], 0..40),
    ) {
        let (start, old_end, new_end) = changed_lines(&old, &new);
        prop_assert!(start <= old_end && old_end <= old.len());
        prop_assert!(start <= new_end && new_end <= new.len());
        prop_assert!(start == 0 || old[start - 1] == b'\n');
        let mut rebuilt = old[..start].to_vec();
        rebuilt.extend_from_slice(&new[start..new_end]);
        rebuilt.extend_from_slice(&old[old_end..]);
        prop_assert_eq!(rebuilt, new);
    }
}

// ---- the editor side -------------------------------------------------------

fn editor(bytes: &[u8]) -> Editor {
    Editor::new(HttpMessage::request(bytes.to_vec()))
}

#[test]
fn external_edit_is_one_undo_step_restoring_the_exact_bytes() {
    let mut ed = editor(GET);
    // Something typed before the round trip stays its own undo step.
    assert_eq!(ed.handle(&Action::Paste("x".into())), EditorOutcome::Edited);
    let before = ed.message().as_bytes().to_vec();
    let mut after = before.clone();
    after.splice(0..3, b"POST".iter().copied());
    after.extend_from_slice(b"body\n");
    let out = ed.handle(&Action::ExternalEdited(EditedBytes(after.clone())));
    assert_eq!(out, EditorOutcome::Edited);
    assert_eq!(ed.message().as_bytes(), &after[..]);
    assert_eq!(ed.handle(&Action::Undo), EditorOutcome::Edited);
    assert_eq!(ed.message().as_bytes(), &before[..], "one step back");
    assert_eq!(ed.handle(&Action::Redo), EditorOutcome::Edited);
    assert_eq!(ed.message().as_bytes(), &after[..]);
    // The same bytes again change nothing.
    assert_eq!(
        ed.handle(&Action::ExternalEdited(EditedBytes(after.clone()))),
        EditorOutcome::Handled
    );
}

#[test]
fn read_only_and_hex_editors_refuse() {
    let mut ro = editor(GET).with_options(EditorOptions {
        read_only: true,
        ..EditorOptions::default()
    });
    assert_eq!(ro.external_refusal(), Some(Rejection::ReadOnly));
    assert_eq!(
        ro.handle(&Action::OpenExternalEditor),
        EditorOutcome::Rejected(Rejection::ReadOnly)
    );
    assert_eq!(
        ro.handle(&Action::ExternalEdited(EditedBytes(b"x".to_vec()))),
        EditorOutcome::Rejected(Rejection::ReadOnly)
    );
    assert_eq!(ro.message().as_bytes(), GET);

    let png = b"HTTP/1.1 200 OK\r\nContent-Type: image/png\r\n\r\n\x89PNG\r\n\x1a\n\0\0\0\rIHDR";
    let mut hex = Editor::new(HttpMessage::response(png.to_vec()));
    assert_eq!(hex.external_refusal(), Some(Rejection::BinaryBody));
    assert_eq!(
        hex.handle(&Action::OpenExternalEditor),
        EditorOutcome::Rejected(Rejection::BinaryBody)
    );

    // An editable text message lets the app go ahead.
    assert_eq!(
        editor(GET).handle(&Action::OpenExternalEditor),
        EditorOutcome::Ignored
    );
}

/// QA-133: plain text (a Findings Markdown field) is not an HTTP message:
/// an all-LF result says nothing about a head, and the editor's final
/// newline is dropped silently.
#[test]
fn plain_text_round_trips_use_plain_wording() {
    let original = b"First line".to_vec();
    let saved = b"First line\nadded by the editor\n".to_vec();
    let out = compare_text(&original, saved, "v2_ed.sh".into(), vec![]);
    let Outcome::Changed { bytes, notes, .. } = &out else {
        panic!("not applied: {out:?}");
    };
    assert_eq!(bytes, b"First line\nadded by the editor");
    assert!(notes.is_empty(), "{notes:?}");
    assert_eq!(
        out.toast(),
        ("Applied edit from v2_ed.sh".to_owned(), ToastLevel::Success)
    );
    // Only the editor's newline: nothing changed.
    assert_eq!(
        compare_text(&original, b"First line\n".to_vec(), "vi".into(), vec![]),
        Outcome::Unchanged {
            editor: "vi".into(),
            skipped: vec![]
        }
    );
    // Text that ended in a newline keeps what the editor saved.
    let out = compare_text(b"a\n", b"a\nb\n".to_vec(), "vi".into(), vec![]);
    assert!(matches!(out, Outcome::Changed { ref bytes, .. } if bytes == b"a\nb\n"));
    // The HTTP comparison would have warned about the head.
    let http = compare(&original, b"First line\nx\n".to_vec(), "vi".into(), vec![]);
    assert!(matches!(http, Outcome::Changed { ref notes, .. } if notes.contains(&Note::LfHead)));
}

/// QA C4: a body that already ended in `\r` (no `\n`) gets only the
/// editor's `\n` dropped, never the user's `\r`.
#[test]
fn final_newline_drop_keeps_a_trailing_cr() {
    let original = b"POST / HTTP/1.1\r\nHost: x\r\n\r\nabc\r".to_vec();
    let mut saved = original.clone();
    saved.push(b'\n');
    assert_eq!(
        compare(&original, saved, "vim".into(), vec![]),
        Outcome::Unchanged {
            editor: "vim".into(),
            skipped: vec![]
        }
    );
    // An edit elsewhere plus the editor's newline: the `\r` survives.
    let saved = b"POST / HTTP/1.1\r\nHost: y\r\n\r\nabc\r\n".to_vec();
    let Outcome::Changed { bytes, notes, .. } = compare(&original, saved, "vim".into(), vec![])
    else {
        panic!("not applied");
    };
    assert_eq!(bytes, b"POST / HTTP/1.1\r\nHost: y\r\n\r\nabc\r");
    assert_eq!(notes, [Note::FinalNewlineDropped]);
}

proptest! {
    /// QA C4: whatever an external editor saves (CRs, NULs, invalid UTF-8),
    /// applying it to a text editor is byte-exact or refused, and one undo
    /// restores the exact previous bytes.
    #[test]
    fn external_edit_is_byte_exact_and_one_undo_step(
        old_body in proptest::collection::vec(prop_oneof![Just(b'\n'), Just(b'\r'), Just(b'a'), Just(b'='), Just(0xc3u8), Just(0xa9u8)], 0..40),
        new in proptest::collection::vec(prop_oneof![Just(b'\n'), Just(b'\r'), Just(b'a'), Just(b':'), Just(b' '), Just(0xc3u8), Just(0xa9u8), Just(0u8)], 0..60),
    ) {
        let mut old = b"POST / HTTP/1.1\r\nHost: x\r\n\r\n".to_vec();
        old.extend_from_slice(&old_body);
        let mut ed = editor(&old);
        prop_assume!(ed.external_refusal().is_none());
        let out = ed.handle(&Action::ExternalEdited(EditedBytes(new.clone())));
        if out == EditorOutcome::Edited {
            prop_assert_eq!(ed.message().as_bytes(), &new[..]);
            prop_assert_eq!(ed.handle(&Action::Undo), EditorOutcome::Edited);
            prop_assert_eq!(ed.message().as_bytes(), &old[..]);
        } else {
            prop_assert_eq!(ed.message().as_bytes(), &old[..], "{:?}", out);
        }
    }
}

/// QA-1746: the editor's environment never carries HEXE's API key.
#[test]
fn the_editor_command_scrubs_hexe_secrets() {
    let cmd = super::editor_command(&std::ffi::OsString::from("vi"), &[]);
    assert!(hexe_core::childenv::removes_secrets(&cmd));
}
