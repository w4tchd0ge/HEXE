#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::fs;

use super::*;

fn mem() -> (tempfile::TempDir, MemoryDir, PathBuf) {
    let tmp = tempfile::tempdir().unwrap();
    let app = tmp.path().join("project").join("apprentice");
    fs::create_dir_all(&app).unwrap();
    let m = MemoryDir::new(&app);
    (tmp, m, app.join(MEMORY_DIR))
}

/// Every file anywhere under `root`, relative.
fn tree(root: &Path) -> Vec<String> {
    let mut out = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(d) = stack.pop() {
        for e in fs::read_dir(&d).unwrap() {
            let e = e.unwrap();
            let p = e.path();
            if fs::symlink_metadata(&p).unwrap().is_dir() {
                stack.push(p);
            } else {
                out.push(p.strip_prefix(root).unwrap().display().to_string());
            }
        }
    }
    out.sort();
    out
}

#[test]
fn names_are_slugged_or_refused() {
    let ok = |n: &str| slug(n).unwrap().file_name();
    assert_eq!(ok("memory"), "MEMORY.md");
    assert_eq!(ok("MEMORY.md"), "MEMORY.md");
    assert_eq!(ok("Memory"), "MEMORY.md");
    assert_eq!(ok("Auth Model"), "auth-model.md");
    assert_eq!(ok("../x"), "x.md");
    assert_eq!(ok("/etc/passwd"), "etc-passwd.md");
    assert_eq!(ok("a/b"), "a-b.md");
    assert_eq!(ok("MEMORY.md/../.."), "memory-md.md");
    assert_eq!(ok(".hidden"), "hidden.md");
    assert_eq!(ok("MEMORY.md.bak"), "memory-md-bak.md");
    // Unicode look-alikes never become the index or a separator.
    assert_eq!(ok("ｍemory"), "emory.md");
    assert_eq!(ok("a\u{2215}b"), "a-b.md");
    for bad in [
        "",
        "   ",
        "..",
        "/",
        "con",
        "NUL",
        "lpt9.md",
        "log",
        "versions",
        "a\0b",
        "a\nb",
        "\u{202e}x",
    ] {
        assert!(slug(bad).is_err(), "{bad:?}");
    }
    assert!(slug(&"a".repeat(49)).is_err());
    assert!(slug(&"a".repeat(48)).is_ok());
    assert!(slug(&"a/".repeat(200)).is_err(), "raw cap");
}

#[test]
fn hostile_names_write_nothing_outside_the_folder() {
    let (tmp, m, dir) = mem();
    for name in [
        "../x",
        "/etc/passwd",
        "a/b",
        "MEMORY.md/../..",
        "..\\..\\win",
        "ｍemory",
        "x.md.md",
    ] {
        let _ = m.write(name, "hi", None, Writer::Main);
    }
    for name in ["a\0b", "con", &"z".repeat(300)] {
        assert!(m.write(name, "hi", None, Writer::Main).is_err());
    }
    // Only files directly inside memory/ (plus the log), every one `.md`.
    let files = tree(&dir);
    for f in &files {
        assert!(!f.contains('/'), "{f}");
        assert!(f.ends_with(".md") || f == LOG_FILE, "{f}");
    }
    // Nothing next to the project.
    let top: Vec<_> = fs::read_dir(tmp.path()).unwrap().collect();
    assert_eq!(top.len(), 1);
    assert!(!tmp.path().join("x.md").exists());
}

#[test]
fn write_read_versions_and_revert() {
    let (_tmp, m, _) = mem();
    let w1 = m
        .write("memory", "# Target\nshop\n", None, Writer::Main)
        .unwrap();
    assert_eq!(w1.file, "MEMORY.md");
    assert_eq!(w1.bytes_before, None);
    assert_eq!(w1.added, 2);
    let r = m.read("memory", 1024).unwrap();
    assert_eq!(r.text, "# Target\nshop\n");
    assert_eq!(r.version, w1.version);
    // A write of an existing file needs the version read.
    assert!(matches!(
        m.write("memory", "x", None, Writer::Main),
        Err(MemoryError::NeedsBase(_))
    ));
    let w2 = m
        .write(
            "memory",
            "# Target\nshop v2\n",
            Some(&r.version),
            Writer::Main,
        )
        .unwrap();
    assert_eq!((w2.added, w2.removed), (1, 1));
    assert_eq!(w2.kept_version, Some(1));
    // Byte-exact revert to the kept version.
    let v = m.versions("memory").unwrap();
    assert_eq!(v.len(), 1);
    m.revert("memory", v[0].seq).unwrap();
    assert_eq!(m.read("memory", 1024).unwrap().text, "# Target\nshop\n");
    // The log names who wrote and holds no content.
    let log = m.log_lines(10);
    assert_eq!(log.len(), 3);
    assert_eq!(log[2].writer, Writer::Operator);
    let raw = fs::read_to_string(m.apprentice.join(MEMORY_DIR).join(LOG_FILE)).unwrap();
    assert!(!raw.contains("shop"));
}

#[test]
fn an_edit_between_read_and_write_is_not_lost() {
    let (_tmp, m, dir) = mem();
    m.write("auth", "v1", None, Writer::Main).unwrap();
    let seen = m.read("auth", 1024).unwrap().version;
    // The operator edits the file (or another write lands).
    fs::write(dir.join("auth.md"), "operator edit").unwrap();
    let err = m.write("auth", "model text", Some(&seen), Writer::Main);
    assert!(matches!(err, Err(MemoryError::Changed(_))), "{err:?}");
    assert_eq!(
        fs::read_to_string(dir.join("auth.md")).unwrap(),
        "operator edit"
    );
    // A new file cannot be "updated" from a version that never existed.
    assert!(m.write("new", "x", Some("abc"), Writer::Main).is_err());
}

#[test]
fn ten_versions_are_kept_and_older_pruned() {
    let (_tmp, m, _) = mem();
    let mut v = m.write("stack", "0", None, Writer::Main).unwrap().version;
    for i in 1..=15 {
        v = m
            .write("stack", &i.to_string(), Some(&v), Writer::Main)
            .unwrap()
            .version;
    }
    let kept = m.versions("stack").unwrap();
    assert_eq!(kept.len(), MAX_VERSIONS);
    assert_eq!(kept[0].seq, 15, "newest first");
    assert_eq!(m.read_version("stack", 15, 64).unwrap().text, "14");
    assert!(m.read_version("stack", 1, 64).is_err(), "oldest pruned");
}

#[test]
fn caps_are_enforced_before_writing() {
    let (_tmp, m, dir) = mem();
    let big = "x".repeat(MAX_INDEX_BYTES + 1);
    assert!(matches!(
        m.write("memory", &big, None, Writer::Main),
        Err(MemoryError::TooLarge { .. })
    ));
    assert!(!dir.exists(), "a refused first write creates nothing");
    m.write("memory", "keep", None, Writer::Main).unwrap();
    let v = m.read("memory", 64).unwrap().version;
    assert!(m.write("memory", &big, Some(&v), Writer::Main).is_err());
    assert_eq!(
        fs::read(dir.join(INDEX_FILE)).unwrap(),
        b"keep",
        "byte-identical"
    );
    assert!(m
        .write("topic", &"y".repeat(MAX_FILE_BYTES + 1), None, Writer::Main)
        .is_err());
    // The file count.
    for i in 1..MAX_FILES {
        m.write(&format!("t{i}"), "x", None, Writer::Main).unwrap();
    }
    assert!(matches!(
        m.write("one-more", "x", None, Writer::Main),
        Err(MemoryError::TooMany)
    ));
}

#[test]
fn the_total_cap_holds() {
    let (_tmp, m, _) = mem();
    let chunk = "z".repeat(MAX_FILE_BYTES);
    let mut refused = false;
    for i in 0..20 {
        if let Err(e) = m.write(&format!("f{i}"), &chunk, None, Writer::Main) {
            assert!(matches!(e, MemoryError::Full));
            refused = true;
            break;
        }
    }
    assert!(refused);
    let total: u64 = m.list().unwrap().iter().map(|f| f.bytes).sum();
    assert!(total <= MAX_TOTAL_BYTES);
}

#[test]
fn delete_keeps_the_last_version_and_wipe_removes_all() {
    let (_tmp, m, dir) = mem();
    m.write("notes", "a\nb\n", None, Writer::Main).unwrap();
    let out = m.delete("notes", None, Writer::Main).unwrap();
    assert!(out.deleted);
    assert!(!dir.join("notes.md").exists());
    assert_eq!(m.versions("notes").unwrap().len(), 1);
    m.revert("notes", 1).unwrap();
    assert_eq!(fs::read_to_string(dir.join("notes.md")).unwrap(), "a\nb\n");
    assert_eq!(m.wipe().unwrap(), 1);
    assert!(m.list().unwrap().is_empty());
    assert!(m.versions("notes").unwrap().is_empty());
}

#[test]
fn reads_are_cut_to_the_cap() {
    let (_tmp, m, _) = mem();
    m.write("memory", &"é".repeat(1000), None, Writer::Main)
        .unwrap();
    let r = m.read("memory", 101).unwrap();
    assert_eq!(r.cut_at, Some(100));
    assert_eq!(r.text.len(), 100);
}

#[cfg(unix)]
#[test]
fn symlinks_and_fifos_are_refused_never_followed() {
    use std::os::unix::fs::{symlink, PermissionsExt};
    let tmp = tempfile::tempdir().unwrap();
    let outside = tmp.path().join("outside");
    fs::create_dir_all(&outside).unwrap();
    fs::write(outside.join("secret.md"), "secret").unwrap();

    // memory/ is a symlink to outside.
    let app = tmp.path().join("p1").join("apprentice");
    fs::create_dir_all(&app).unwrap();
    symlink(&outside, app.join(MEMORY_DIR)).unwrap();
    let m = MemoryDir::new(&app);
    assert!(matches!(
        m.write("x", "y", None, Writer::Main),
        Err(MemoryError::Unsafe(_))
    ));
    assert!(m.read("secret", 64).is_err());
    assert!(m.list().is_err());

    // apprentice/ is a symlink.
    let p2 = tmp.path().join("p2");
    fs::create_dir_all(&p2).unwrap();
    symlink(&outside, p2.join("apprentice")).unwrap();
    let m2 = MemoryDir::new(&p2.join("apprentice"));
    assert!(m2.write("x", "y", None, Writer::Main).is_err());

    // A file in memory/ is a symlink to outside: neither read nor written.
    let app3 = tmp.path().join("p3").join("apprentice");
    fs::create_dir_all(app3.join(MEMORY_DIR)).unwrap();
    symlink(
        outside.join("secret.md"),
        app3.join(MEMORY_DIR).join("auth.md"),
    )
    .unwrap();
    let m3 = MemoryDir::new(&app3);
    assert!(m3.read("auth", 64).is_err());
    assert!(m3.write("auth", "pwned", None, Writer::Main).is_err());
    assert!(m3.write("auth", "pwned", Some("x"), Writer::Main).is_err());
    assert!(m3.list().unwrap().is_empty(), "a symlink is not listed");
    assert_eq!(
        fs::read_to_string(outside.join("secret.md")).unwrap(),
        "secret"
    );

    // A FIFO where MEMORY.md should be: refused at once, no hang.
    #[cfg(target_os = "linux")]
    {
        let fifo = app3.join(MEMORY_DIR).join(INDEX_FILE);
        rustix::fs::mknodat(
            rustix::fs::CWD,
            &fifo,
            rustix::fs::FileType::Fifo,
            rustix::fs::Mode::from_raw_mode(0o600),
            0,
        )
        .unwrap();
        assert!(m3.read("memory", 64).is_err());
        assert!(m3.write("memory", "x", None, Writer::Main).is_err());
    }

    // Modes: 0700 folders, 0600 files.
    let (_t, m4, dir4) = mem();
    m4.write("memory", "x", None, Writer::Main).unwrap();
    let v = m4.read("memory", 8).unwrap().version;
    m4.write("memory", "y", Some(&v), Writer::Main).unwrap();
    let mode = |p: &Path| fs::metadata(p).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(&dir4), 0o700);
    assert_eq!(mode(&dir4.join(INDEX_FILE)), 0o600);
    assert_eq!(mode(&dir4.join(LOG_FILE)), 0o600);
    assert_eq!(mode(&dir4.join(VERSIONS_DIR).join("memory")), 0o700);
    assert_eq!(
        mode(&dir4.join(VERSIONS_DIR).join("memory").join("00000001.md")),
        0o600
    );
}

#[test]
fn check_write_refuses_like_write_and_writes_nothing() {
    let (_tmp, m, dir) = mem();
    let out = m.check_write("memory", "draft", None).unwrap();
    assert_eq!(out.bytes_before, None);
    assert!(!dir.join(INDEX_FILE).exists());
    m.write("memory", "real", None, Writer::Main).unwrap();
    assert!(matches!(
        m.check_write("memory", "draft", None),
        Err(MemoryError::NeedsBase(_))
    ));
}

/// QA-1951: empty files under ever new names (create, delete, repeat) leave
/// zero-byte versions the byte cap never counts; the version count is
/// bounded too and emptied version folders go.
#[test]
fn version_files_are_bounded_by_count_too() {
    let (_tmp, m, dir) = mem();
    let extra = 40;
    for i in 0..(MAX_VERSION_FILES + extra) {
        let name = format!("n{i}");
        m.write(&name, "", None, Writer::Main).unwrap();
        m.delete(&name, None, Writer::Main).unwrap();
    }
    let vroot = dir.join(VERSIONS_DIR);
    let files: usize = fs::read_dir(&vroot)
        .unwrap()
        .map(|d| fs::read_dir(d.unwrap().path()).unwrap().count())
        .sum();
    assert!(files <= MAX_VERSION_FILES, "{files} version files kept");
    let stems = fs::read_dir(&vroot).unwrap().count();
    assert!(stems <= MAX_VERSION_FILES, "{stems} version folders kept");
    // The newest delete can still be reverted; the oldest went.
    let last = format!("n{}", MAX_VERSION_FILES + extra - 1);
    assert_eq!(m.versions(&last).unwrap().len(), 1);
    assert!(m.versions("n0").unwrap().is_empty());
}

/// QA-1953: two writers racing on the same base version (the main thread
/// and an operator revert or an accepted proposal): exactly one wins, the
/// other is told the file changed; no update is lost silently.
#[test]
fn racing_writers_on_one_base_never_both_win() {
    let (_tmp, m, _) = mem();
    for round in 0..40 {
        let name = format!("race{round}");
        m.write(&name, "base", None, Writer::Main).unwrap();
        let v = m.read(&name, 64).unwrap().version;
        let barrier = std::sync::Arc::new(std::sync::Barrier::new(4));
        let handles: Vec<_> = (0..4)
            .map(|i| {
                let (m, v, name, b) = (m.clone(), v.clone(), name.clone(), barrier.clone());
                std::thread::spawn(move || {
                    b.wait();
                    m.write(&name, &format!("writer {i}"), Some(&v), Writer::Main)
                })
            })
            .collect();
        let results: Vec<_> = handles.into_iter().map(|h| h.join().unwrap()).collect();
        let won = results.iter().filter(|r| r.is_ok()).count();
        assert_eq!(won, 1, "round {round}: {results:?}");
        assert!(results
            .iter()
            .filter_map(|r| r.as_ref().err())
            .all(|e| matches!(e, MemoryError::Changed(_))));
    }
}

/// QA-1952: a planted `log.jsonl` that is a hard link to another file is
/// never appended through; the write itself still happens.
#[cfg(unix)]
#[test]
fn a_hard_linked_log_is_not_written_through() {
    let (tmp, m, dir) = mem();
    fs::create_dir_all(&dir).unwrap();
    let victim = tmp.path().join("victim");
    fs::write(&victim, b"precious\n").unwrap();
    fs::hard_link(&victim, dir.join(LOG_FILE)).unwrap();
    m.write("notes", "x", None, Writer::Main).unwrap();
    assert_eq!(fs::read(&victim).unwrap(), b"precious\n");
    assert_eq!(fs::read_to_string(dir.join("notes.md")).unwrap(), "x");
}

#[test]
fn diff_preview_matches_the_summary_and_is_bounded() {
    let old = "a\nb\nb\nc\n";
    let new = "b\nc\nd\nd\ne\n";
    let p = diff_preview(old, new, 50);
    let (added, removed) = diff_summary(old, new);
    assert_eq!(p.lines.len() + p.more, (added + removed) as usize);
    let shown: Vec<(bool, &str)> = p.lines.iter().map(|l| (l.added, l.text.as_str())).collect();
    assert_eq!(
        shown,
        vec![
            (false, "a"),
            (false, "b"),
            (true, "d"),
            (true, "d"),
            (true, "e")
        ]
    );
    // Bounded: two kept, the rest counted.
    let p = diff_preview(old, new, 2);
    assert_eq!((p.lines.len(), p.more), (2, 3));
    // A long line is cut at a character boundary.
    let long = "é".repeat(MAX_PREVIEW_LINE_BYTES);
    let p = diff_preview("", &long, 5);
    assert!(p.lines[0].cut);
    assert!(p.lines[0].text.len() <= MAX_PREVIEW_LINE_BYTES);
}

#[test]
fn current_text_reads_the_file_or_none() {
    let (_t, m, _) = mem();
    assert_eq!(m.current_text("auth").unwrap(), None);
    m.write("auth", "token: x\n", None, Writer::Main).unwrap();
    assert_eq!(
        m.current_text("auth").unwrap().as_deref(),
        Some("token: x\n")
    );
}
