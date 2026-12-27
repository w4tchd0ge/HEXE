//! Project open, adoption, refusal and locking.

use std::fs;

use super::*;

type R = Result<(), Box<dyn std::error::Error>>;

#[cfg(unix)]
fn mode(p: &Path) -> io::Result<u32> {
    use std::os::unix::fs::PermissionsExt;
    Ok(fs::metadata(p)?.permissions().mode() & 0o777)
}

#[test]
fn names_are_validated() {
    for ok in ["default", "acme-2026", "a.b_c", "A1"] {
        assert!(valid_name(ok), "{ok}");
    }
    for bad in [
        "",
        ".",
        "..",
        ".hidden",
        "-x",
        "a/b",
        "a\\b",
        "a b",
        "é",
        &"x".repeat(65),
    ] {
        assert!(!valid_name(bad), "{bad}");
    }
    assert!(matches!(
        named(Path::new("/d"), "../etc"),
        Err(ProjectError::BadName(_))
    ));
}

#[test]
fn a_new_project_gets_a_private_dir_and_manifest() -> R {
    let data = tempfile::tempdir()?;
    let root = projects_root(data.path());
    fsutil::create_private_dir_all(&root)?;
    let p = Project::open(&root.join("acme"), OpenMode::OpenOrCreate)?;
    assert_eq!(p.name(), "acme");
    assert_eq!(p.notes(), [OpenNote::Created]);
    let text = fs::read_to_string(p.dir().manifest())?;
    assert!(text.contains(&p.id().to_string()));
    #[cfg(unix)]
    {
        assert_eq!(mode(p.dir().path())?, 0o700);
        assert_eq!(mode(&p.dir().manifest())?, 0o600);
        assert_eq!(mode(p.lock_path())?, 0o600);
    }
    // Reopening keeps the id and says nothing.
    let id = p.id();
    drop(p);
    let again = Project::open(&root.join("acme"), OpenMode::Open)?;
    assert_eq!(again.id(), id);
    assert!(again.notes().is_empty());
    Ok(())
}

#[test]
fn settings_are_updated_in_place_keeping_the_rest() -> R {
    let data = tempfile::tempdir()?;
    let root = projects_root(data.path());
    fsutil::create_private_dir_all(&root)?;
    let p = Project::open(&root.join("acme"), OpenMode::OpenOrCreate)?;
    assert!(read_settings(p.dir())?.is_empty());
    update_settings(p.dir(), |s| {
        s.insert("x".into(), toml::Value::Integer(3));
    })?;
    update_settings(p.dir(), |s| {
        s.insert("y".into(), toml::Value::Boolean(true));
    })?;
    let s = read_settings(p.dir())?;
    assert_eq!(s.get("x").and_then(toml::Value::as_integer), Some(3));
    assert_eq!(s.get("y").and_then(toml::Value::as_bool), Some(true));
    let id = p.id();
    drop(p);
    let again = Project::open(&root.join("acme"), OpenMode::Open)?;
    assert_eq!(again.id(), id);
    assert_eq!(again.manifest().settings.len(), 2);
    #[cfg(unix)]
    assert_eq!(mode(&again.dir().manifest())?, 0o600);
    // A project without a manifest is not one to write into.
    let empty = tempfile::tempdir()?;
    assert!(update_settings(&ProjectDir::new(empty.path()), |_| {}).is_err());
    Ok(())
}

/// PT-L3.0: the retired `[settings.actions.trusted]` (it let a shared
/// project skip a confirmation) is left alone by an open and dropped by
/// the next save of the manifest, with everything else kept.
#[test]
fn a_manifest_save_drops_the_old_trusted_actions_table() -> R {
    use std::io::Write as _;
    let data = tempfile::tempdir()?;
    for save_by_rename in [false, true] {
        let dir = data.path().join(format!("p-{save_by_rename}"));
        drop(Project::open(&dir, OpenMode::OpenOrCreate)?);
        let manifest = ProjectDir::new(&dir).manifest();
        let mut f = std::fs::OpenOptions::new().append(true).open(&manifest)?;
        f.write_all(
            b"\n[settings.actions.trusted]\n\"http.ffuf\" = \"k\"\n\
              \n[settings.actions.edited.\"u.x\"]\nbase = \"b\"\nargs = [\"-v\"]\n\
              \n[settings.render]\ncache_mb = 64\n",
        )?;
        drop(f);
        let mut p = Project::open(&dir, OpenMode::Open)?;
        // Opening does not rewrite it (the engine says it once first).
        let before = read_settings(p.dir())?;
        assert_eq!(crate::actions::trust::legacy_entries(&before), 1);
        if save_by_rename {
            p.rename("renamed")?;
        } else {
            update_settings(p.dir(), |_| {})?;
        }
        let after = read_settings(p.dir())?;
        assert_eq!(crate::actions::trust::legacy_entries(&after), 0);
        let text = std::fs::read_to_string(&manifest)?;
        assert!(!text.contains("trusted"), "{text}");
        assert!(text.contains("u.x") && text.contains("cache_mb"), "{text}");
    }
    Ok(())
}

/// PT-L3.0 QA: the render keys a project may not set are refused at every
/// start while they are in the file; the next manifest save drops them so
/// the warning does not come back for good. The other keys stay.
#[test]
fn a_manifest_save_drops_the_render_keys_a_project_may_not_set() -> R {
    use std::io::Write as _;
    let data = tempfile::tempdir()?;
    for save_by_rename in [false, true] {
        let dir = data.path().join(format!("p-{save_by_rename}"));
        drop(Project::open(&dir, OpenMode::OpenOrCreate)?);
        let manifest = ProjectDir::new(&dir).manifest();
        let mut f = std::fs::OpenOptions::new().append(true).open(&manifest)?;
        f.write_all(
            b"\n[settings.render]\ncache_mb = 64\nallow_tmux_passthrough = true\n\
              \n[settings.render.chromium]\nbinary = \"/x/run-me\"\nviewport = 800\n",
        )?;
        drop(f);
        let mut p = Project::open(&dir, OpenMode::Open)?;
        let text = std::fs::read_to_string(&manifest)?;
        assert!(text.contains("run-me"), "opening does not rewrite it");
        if save_by_rename {
            p.rename("renamed")?;
        } else {
            update_settings(p.dir(), |_| {})?;
        }
        let text = std::fs::read_to_string(&manifest)?;
        assert!(
            !text.contains("binary") && !text.contains("run-me"),
            "{text}"
        );
        assert!(!text.contains("allow_tmux_passthrough"), "{text}");
        assert!(
            text.contains("cache_mb") && text.contains("viewport"),
            "{text}"
        );
    }
    Ok(())
}

#[test]
fn a_second_open_is_refused_while_the_first_holds_the_lock() -> R {
    let data = tempfile::tempdir()?;
    let dir = data.path().join("p");
    let first = Project::open(&dir, OpenMode::OpenOrCreate)?;
    let err = Project::open(&dir, OpenMode::OpenOrCreate).err();
    match &err {
        Some(ProjectError::Locked { pid, .. }) => assert_eq!(*pid, Some(std::process::id())),
        other => panic!("expected Locked, got {other:?}"),
    }
    let text = err.map(|e| e.to_string()).unwrap_or_default();
    assert!(text.contains("open in another hexe"), "{text}");
    assert!(matches!(
        preflight(&dir, OpenMode::Open, false),
        Err(ProjectError::Locked { .. })
    ));
    drop(first);
    assert!(Project::open(&dir, OpenMode::Open).is_ok());
    Ok(())
}

#[test]
fn a_legacy_default_dir_is_adopted_once() -> R {
    let data = tempfile::tempdir()?;
    let dir = projects_root(data.path()).join(DEFAULT_PROJECT);
    fsutil::create_private_dir_all(&dir.join("oast"))?;
    fs::write(dir.join("history.sqlite"), b"db")?;
    fs::write(dir.join("history.sqlite-wal"), b"")?;
    fs::write(dir.join("scope.toml"), b"")?;
    let p = Project::open(&dir, OpenMode::OpenOrCreate)?;
    assert_eq!(p.notes(), [OpenNote::Adopted]);
    assert_eq!(p.name(), "default");
    let id = p.id();
    // Nothing of the old project was touched.
    assert_eq!(fs::read(dir.join("history.sqlite"))?, b"db");
    drop(p);
    let again = Project::open(&dir, OpenMode::OpenOrCreate)?;
    assert_eq!(again.id(), id, "the id is generated once");
    assert!(again.notes().is_empty());
    Ok(())
}

#[test]
fn an_unrelated_directory_is_refused_untouched() -> R {
    let data = tempfile::tempdir()?;
    let dir = data.path().join("src");
    fs::create_dir(&dir)?;
    fs::write(dir.join("main.rs"), b"fn main() {}")?;
    let err = Project::open(&dir, OpenMode::OpenOrCreate).err();
    assert!(matches!(err, Some(ProjectError::NotAProject { ref entry, .. }) if entry == "main.rs"));
    assert_eq!(
        fs::read_dir(&dir)?.count(),
        1,
        "no lock or manifest written"
    );
    assert!(matches!(
        preflight(&dir, OpenMode::Open, false),
        Err(ProjectError::NotAProject { .. })
    ));
    Ok(())
}

#[test]
fn a_garbage_manifest_is_set_aside_and_replaced() -> R {
    let data = tempfile::tempdir()?;
    let dir = data.path().join("p");
    fsutil::create_private_dir(&dir)?;
    fs::write(dir.join(MANIFEST_FILE), b"\x00\xffgarbage[[")?;
    let p = Project::open(&dir, OpenMode::OpenOrCreate)?;
    let bad = dir.join("project.toml.bad");
    assert_eq!(
        p.notes(),
        [OpenNote::ManifestSetAside {
            moved_to: bad.clone(),
            id_kept: false
        }]
    );
    assert_eq!(fs::read(&bad)?, b"\x00\xffgarbage[[");
    assert!(Manifest::parse(&fs::read_to_string(dir.join(MANIFEST_FILE))?).is_ok());
    Ok(())
}

#[test]
fn a_damaged_manifest_keeps_its_id() -> R {
    // V0 review: setting a manifest aside used to mint a new id even when
    // the old one was still readable (a Coven link would break).
    let data = tempfile::tempdir()?;
    let dir = data.path().join("p");
    let id = Project::open(&dir, OpenMode::OpenOrCreate)?.id();
    let text = fs::read_to_string(dir.join(MANIFEST_FILE))?;
    fs::write(
        dir.join(MANIFEST_FILE),
        text.replace("schema = 1", "schema = ["),
    )?;
    let p = Project::open(&dir, OpenMode::OpenOrCreate)?;
    assert_eq!(p.id(), id);
    assert!(matches!(
        p.notes(),
        [OpenNote::ManifestSetAside { id_kept: true, .. }]
    ));
    Ok(())
}

#[test]
fn another_tools_broken_manifest_is_refused_untouched() -> R {
    // V0 review: a directory with a non-TOML `project.toml` skipped the
    // "only hexe's files" rule, so hexe renamed another tool's file and
    // moved into its directory.
    let data = tempfile::tempdir()?;
    let dir = data.path().join("repo");
    fsutil::create_private_dir(&dir)?;
    fs::write(dir.join(MANIFEST_FILE), b"[tool\nbroken")?;
    fs::write(dir.join("README.md"), b"hi")?;
    assert!(matches!(
        preflight(&dir, OpenMode::Open, false),
        Err(ProjectError::NotAProject { ref entry, .. }) if entry == "README.md"
    ));
    assert!(matches!(
        Project::open(&dir, OpenMode::OpenOrCreate),
        Err(ProjectError::NotAProject { .. })
    ));
    assert_eq!(fs::read(dir.join(MANIFEST_FILE))?, b"[tool\nbroken");
    assert_eq!(fs::read_dir(&dir)?.count(), 2, "nothing written into it");
    // Hexe's own broken manifest next to user files is still set aside.
    fs::write(dir.join(MANIFEST_FILE), b"format = \"hexe.project\"\n[[")?;
    assert!(Project::open(&dir, OpenMode::OpenOrCreate).is_ok());
    Ok(())
}

#[test]
fn only_exact_hexe_names_count_as_hexes_files() {
    for own in [
        "history.sqlite",
        "history.sqlite-wal",
        "history.sqlite-journal",
        "project.toml.bad.3",
        "recast.json.tmp-42",
        // Pre-rename (Repeater) project files still count.
        "repeater.json",
        "repeater.json.bad",
        "oast",
        "project.lock",
        "assets.sqlite",
        "assets.sqlite-wal",
    ] {
        assert!(is_own(own), "{own}");
    }
    for foreign in ["oasthouse", "scope.tomlx", "history.sqlite_backup", "x"] {
        assert!(!is_own(foreign), "{foreign}");
    }
}

#[cfg(unix)]
#[test]
fn a_directory_of_another_user_is_refused() {
    // `/` belongs to root: refused for its owner, not merely for its files.
    if rustix::process::geteuid().is_root() {
        return;
    }
    assert!(matches!(
        Project::open(Path::new("/"), OpenMode::OpenOrCreate),
        Err(ProjectError::NotOwned(_))
    ));
    assert!(matches!(
        preflight(Path::new("/"), OpenMode::Open, false),
        Err(ProjectError::NotOwned(_))
    ));
}

#[cfg(unix)]
#[test]
fn an_existing_loose_directory_is_made_owner_only() -> R {
    use std::os::unix::fs::PermissionsExt;
    let data = tempfile::tempdir()?;
    let dir = data.path().join("p");
    fs::create_dir(&dir)?;
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o775))?;
    let p = Project::open(&dir, OpenMode::OpenOrCreate)?;
    assert_eq!(mode(&dir)?, 0o700);
    assert_eq!(p.notes(), [OpenNote::Tightened(0o775), OpenNote::Created]);
    drop(p);
    // Tight already: nothing to say.
    assert!(Project::open(&dir, OpenMode::Open)?.notes().is_empty());
    Ok(())
}

#[test]
fn processes_racing_to_create_one_project_get_locked_not_io_errors() -> R {
    // V0 review: the loser of the `mkdir` race failed with "cannot create:
    // File exists" instead of looking again (and meeting the lock).
    let data = tempfile::tempdir()?;
    let dir = data.path().join("race");
    for _ in 0..20 {
        let _ = fs::remove_dir_all(&dir);
        let barrier = std::sync::Arc::new(std::sync::Barrier::new(6));
        let handles: Vec<_> = (0..6)
            .map(|_| {
                let (dir, barrier) = (dir.clone(), barrier.clone());
                std::thread::spawn(move || {
                    barrier.wait();
                    Project::open(&dir, OpenMode::OpenOrCreate)
                })
            })
            .collect();
        let results: Vec<_> = handles.into_iter().filter_map(|h| h.join().ok()).collect();
        assert_eq!(results.len(), 6);
        let mut ids = Vec::new();
        for r in &results {
            match r {
                Ok(p) => ids.push(p.id()),
                Err(ProjectError::Locked { .. }) => {}
                Err(e) => panic!("unexpected {e}"),
            }
        }
        // A winner may finish before a later thread looks; every opened
        // project agrees on one id.
        assert!(!ids.is_empty());
        assert!(ids.windows(2).all(|w| w[0] == w[1]));
    }
    Ok(())
}

#[test]
fn a_foreign_or_newer_manifest_is_refused_and_kept() -> R {
    let data = tempfile::tempdir()?;
    let dir = data.path().join("p");
    fs::create_dir(&dir)?;
    let foreign = b"[package]\nname = \"not-hexe\"\n";
    fs::write(dir.join(MANIFEST_FILE), foreign)?;
    assert!(matches!(
        Project::open(&dir, OpenMode::OpenOrCreate),
        Err(ProjectError::Manifest {
            source: ManifestError::Foreign(_),
            ..
        })
    ));
    assert_eq!(fs::read(dir.join(MANIFEST_FILE))?, foreign);
    assert!(!dir.join(LOCK_FILE).exists(), "nothing written into it");
    fs::write(
        dir.join(MANIFEST_FILE),
        b"format = \"hexe.project\"\nschema = 9\n",
    )?;
    let err = Project::open(&dir, OpenMode::OpenOrCreate).err();
    assert!(matches!(
        err,
        Some(ProjectError::Manifest {
            source: ManifestError::TooNew(9),
            ..
        })
    ));
    Ok(())
}

#[test]
fn modes_check_existence() -> R {
    let data = tempfile::tempdir()?;
    let dir = data.path().join("p");
    assert!(matches!(
        Project::open(&dir, OpenMode::Open),
        Err(ProjectError::NotFound(_))
    ));
    assert!(matches!(
        Project::open(&data.path().join("no/such/p"), OpenMode::OpenOrCreate),
        Err(ProjectError::NoParent(_))
    ));
    assert!(matches!(
        preflight(&data.path().join("no/such/p"), OpenMode::Create, false),
        Err(ProjectError::NoParent(_))
    ));
    assert!(preflight(&data.path().join("no/p"), OpenMode::Create, true).is_ok());
    assert_eq!(preflight(&dir, OpenMode::Create, false)?, dir);
    assert!(!dir.exists(), "preflight creates nothing");
    drop(Project::open(&dir, OpenMode::Create)?);
    assert!(matches!(
        Project::open(&dir, OpenMode::Create),
        Err(ProjectError::Exists(_))
    ));
    let file = data.path().join("f");
    fs::write(&file, b"")?;
    assert!(matches!(
        Project::open(&file, OpenMode::OpenOrCreate),
        Err(ProjectError::NotADirectory(_))
    ));
    Ok(())
}

#[test]
fn list_reads_without_changing_anything() -> R {
    let data = tempfile::tempdir()?;
    let root = projects_root(data.path());
    assert!(list(&root)?.is_empty());
    fsutil::create_private_dir_all(&root.join("legacy"))?;
    let held = Project::open(&root.join("b"), OpenMode::OpenOrCreate)?;
    fs::create_dir(root.join("broken"))?;
    fs::write(root.join("broken").join(MANIFEST_FILE), b"[[")?;
    let all = list(&root)?;
    let names: Vec<&str> = all.iter().map(|s| s.dir_name.as_str()).collect();
    assert_eq!(names, ["b", "broken", "legacy"]);
    assert!(matches!(all[0].state, SummaryState::Ok { ref name, .. } if name == "b"));
    assert_eq!(all[0].locked, Some(Some(std::process::id())));
    assert!(matches!(all[1].state, SummaryState::Unreadable(_)));
    assert_eq!(all[2].state, SummaryState::Legacy);
    assert!(!root.join("legacy").join(MANIFEST_FILE).exists());
    drop(held);
    Ok(())
}

#[test]
fn what_a_moved_project_left_behind_is_neither_listed_nor_adopted() -> R {
    // CQ-1: `projects/CON` was renamed while open and re-created holding
    // only `scope.toml`, `recast.json` and `apprentice/`. It was listed as
    // "from an earlier hexe" and then refused as `it holds "apprentice"`.
    let data = tempfile::tempdir()?;
    let root = projects_root(data.path());
    let husk = root.join("CON");
    fsutil::create_private_dir_all(&husk.join("apprentice"))?;
    fs::write(husk.join("scope.toml"), b"")?;
    fs::write(husk.join("recast.json"), b"{}")?;
    // A folder of someone else's files is not a project either.
    fsutil::create_private_dir_all(&root.join("src"))?;
    fs::write(root.join("src").join("main.rs"), b"")?;
    // An earlier build's folder still is.
    fsutil::create_private_dir_all(&root.join("old"))?;
    fs::write(root.join("old").join("history.sqlite"), b"db")?;
    let all = list(&root)?;
    let names: Vec<&str> = all.iter().map(|s| s.dir_name.as_str()).collect();
    assert_eq!(names, ["old"]);
    assert_eq!(all[0].state, SummaryState::Legacy);

    let err = Project::open(&husk, OpenMode::OpenOrCreate).err();
    assert!(
        matches!(err, Some(ProjectError::Leftover { ref entry, .. }) if entry == "apprentice"),
        "{err:?}"
    );
    let text = err.map(|e| e.to_string()).unwrap_or_default();
    assert!(text.contains("has no project.toml"), "{text}");
    assert!(
        text.contains("moved or renamed while it was open"),
        "{text}"
    );
    assert_eq!(fs::read_dir(&husk)?.count(), 3, "nothing written into it");
    // A foreign file beside them: the ordinary refusal.
    fs::write(husk.join("notes.txt"), b"")?;
    assert!(matches!(
        Project::open(&husk, OpenMode::OpenOrCreate),
        Err(ProjectError::NotAProject { .. })
    ));
    Ok(())
}

/// CRASHFILES-7: a settings change that would make the manifest larger than
/// it may be when read is refused; written, it cost the project its id and
/// every setting at the next open.
#[test]
fn a_saved_manifest_is_never_too_large_to_open() -> R {
    let data = tempfile::tempdir()?;
    let dir = data.path().join("p");
    let p = Project::open(&dir, OpenMode::OpenOrCreate)?;
    let id = p.id();
    let big = "x".repeat(manifest::MAX_MANIFEST as usize);
    let saved = update_settings(p.dir(), |s| {
        s.insert("big".into(), toml::Value::String(big));
    });
    drop(p);
    let again = Project::open(&dir, OpenMode::Open)?;
    assert_eq!(again.id(), id, "saved: {saved:?}");
    assert_eq!(again.manifest().settings.contains_key("big"), saved.is_ok());
    Ok(())
}

/// CRASHFILES-7: a manifest an earlier build wrote over the limit opens
/// with its id and settings, can be made smaller, and not larger.
#[test]
fn a_manifest_already_over_the_limit_keeps_its_id_and_settings() -> R {
    let data = tempfile::tempdir()?;
    let dir = data.path().join("p");
    let p = Project::open(&dir, OpenMode::OpenOrCreate)?;
    let id = p.id();
    let mut m = p.manifest().clone();
    let big = "x".repeat(manifest::MAX_MANIFEST as usize);
    m.settings
        .insert("big".into(), toml::Value::String(big.clone()));
    m.settings.insert("keep".into(), toml::Value::Integer(1));
    std::fs::write(p.dir().manifest(), m.to_toml()?)?;
    drop(p);
    let p = Project::open(&dir, OpenMode::Open)?;
    assert_eq!(p.id(), id);
    assert!(p.notes().is_empty(), "{:?}", p.notes());
    let grown = update_settings(p.dir(), |s| {
        s.insert("more".into(), toml::Value::String(big));
    });
    assert!(grown.is_err());
    update_settings(p.dir(), |s| {
        s.remove("big");
    })?;
    let settings = read_settings(p.dir())?;
    assert!(settings.contains_key("keep") && !settings.contains_key("big"));
    Ok(())
}

/// CRASHFILES-7: a manifest too large to read refuses the project; it is
/// not set aside, so nothing in it is lost.
#[test]
fn a_manifest_too_large_to_read_is_refused_and_left_alone() -> R {
    let data = tempfile::tempdir()?;
    let dir = data.path().join("p");
    drop(Project::open(&dir, OpenMode::OpenOrCreate)?);
    let file = dir.join(MANIFEST_FILE);
    let mut text = std::fs::read_to_string(&file)?;
    text.push_str(&"#".repeat(manifest::MAX_MANIFEST_READ as usize));
    std::fs::write(&file, &text)?;
    let err = Project::open(&dir, OpenMode::Open).err();
    assert!(
        matches!(
            err,
            Some(ProjectError::Manifest {
                source: ManifestError::TooLarge(_),
                ..
            })
        ),
        "{err:?}"
    );
    assert!(std::fs::read_to_string(&file)? == text, "it was changed");
    Ok(())
}
