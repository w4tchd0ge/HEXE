//! Install and undo in a temporary directory.

use super::*;

type Test = Result<(), Box<dyn std::error::Error>>;

fn go(cmd: KonsoleCommand, dir: &Path, ask: Ask<'_>) -> (Result<Done, String>, String) {
    let mut out = Vec::new();
    let r = apply(cmd, dir, &items("/usr/bin/hexe"), ask, &mut out);
    (r, String::from_utf8_lossy(&out).into_owned())
}

fn files(dir: &Path) -> usize {
    let n = |d: &Path| {
        fs::read_dir(d).map_or(0, |r| r.flatten().filter(|e| e.path().is_file()).count())
    };
    n(dir) + n(&dir.join("shortcuts"))
}

#[test]
fn install_says_what_it_writes_and_remove_undoes_it() -> Test {
    let tmp = tempfile::tempdir()?;
    let dir = tmp.path().join("konsole");
    let (r, said) = go(KonsoleCommand::Install, &dir, Ask::Refuse);
    assert_eq!(
        r,
        Ok(Done {
            changed: 4,
            kept: 0
        })
    );
    for item in items("/usr/bin/hexe") {
        let path = dir.join(&item.path);
        assert!(path.is_file());
        assert!(said.contains(&*path.to_string_lossy()), "{said}");
    }
    let (r, said) = go(KonsoleCommand::Install, &dir, Ask::Refuse);
    assert_eq!(
        r,
        Ok(Done::default()),
        "a second time writes nothing: {said}"
    );
    let (r, _) = go(KonsoleCommand::Remove, &dir, Ask::Refuse);
    assert_eq!(
        r,
        Ok(Done {
            changed: 4,
            kept: 0
        })
    );
    assert!(!dir.exists(), "nothing is left");
    let (r, _) = go(KonsoleCommand::Remove, &dir, Ask::Refuse);
    assert_eq!(r, Ok(Done::default()));
    Ok(())
}

#[test]
fn an_older_untouched_file_is_updated_without_a_question() -> Test {
    let tmp = tempfile::tempdir()?;
    let dir = tmp.path();
    fs::write(
        dir.join("HEXE.profile"),
        marked("[General]\nName=old\n", false),
    )?;
    let (r, _) = go(KonsoleCommand::Install, dir, Ask::Refuse);
    assert_eq!(
        r,
        Ok(Done {
            changed: 4,
            kept: 0
        })
    );
    assert!(fs::read_to_string(dir.join("HEXE.profile"))?.contains("Name=HEXE"));
    Ok(())
}

#[test]
fn a_changed_file_needs_a_yes() -> Test {
    let tmp = tempfile::tempdir()?;
    let dir = tmp.path();
    let mine = dir.join("HEXE.profile");
    let other = dir.join("Shell.profile");
    fs::write(&mine, "[General]\nName=mine\n")?;
    fs::write(&other, "[General]\n")?;
    for cmd in [KonsoleCommand::Install, KonsoleCommand::Remove] {
        let (r, _) = go(cmd, dir, Ask::Refuse);
        assert!(r.is_err_and(|e| e.contains("nothing was changed")));
        assert_eq!(files(dir), 2, "nothing written");
    }
    let mut asked = Vec::new();
    let mut no = |q: &str| {
        asked.push(q.to_owned());
        Ok(false)
    };
    let (r, _) = go(KonsoleCommand::Install, dir, Ask::Prompt(&mut no));
    assert_eq!(
        r,
        Ok(Done {
            changed: 3,
            kept: 1
        })
    );
    assert_eq!(asked.len(), 1);
    assert_eq!(fs::read_to_string(&mine)?, "[General]\nName=mine\n");
    let (r, _) = go(KonsoleCommand::Remove, dir, Ask::Prompt(&mut |_| Ok(false)));
    assert_eq!(
        r,
        Ok(Done {
            changed: 3,
            kept: 1
        })
    );
    assert_eq!(files(dir), 2);
    let (r, _) = go(KonsoleCommand::Install, dir, Ask::Prompt(&mut |_| Ok(true)));
    assert_eq!(
        r,
        Ok(Done {
            changed: 4,
            kept: 0
        })
    );
    // Konsole rewrote the profile: changed again, `--force` removes it.
    fs::write(&mine, "[General]\nName=HEXE\n")?;
    let (r, _) = go(KonsoleCommand::Remove, dir, Ask::Force);
    assert_eq!(
        r,
        Ok(Done {
            changed: 4,
            kept: 0
        })
    );
    assert!(other.is_file(), "the user's own profile stays");
    Ok(())
}

#[cfg(unix)]
#[test]
fn symlinks_are_refused_before_anything_is_written() -> Test {
    use std::os::unix::fs::symlink;
    let tmp = tempfile::tempdir()?;
    let target = tmp.path().join("target");
    fs::write(&target, "precious")?;
    // A symlinked file, last in the set.
    let dir = tmp.path().join("a");
    fs::create_dir(&dir)?;
    symlink(&target, dir.join("HEXE.profile"))?;
    // A symlinked directory, and a symlinked `shortcuts`.
    let real = tmp.path().join("real");
    fs::create_dir(&real)?;
    let linked = tmp.path().join("b");
    symlink(&real, &linked)?;
    let inner = tmp.path().join("c");
    fs::create_dir(&inner)?;
    symlink(&real, inner.join("shortcuts"))?;
    for d in [&dir, &linked, &inner] {
        for cmd in [KonsoleCommand::Install, KonsoleCommand::Remove] {
            let (r, _) = go(cmd, d, Ask::Force);
            assert!(r.is_err_and(|e| e.contains("symlink")), "{d:?}");
        }
    }
    assert_eq!(fs::read_to_string(&target)?, "precious");
    assert_eq!(fs::read_dir(&dir)?.count(), 1);
    assert_eq!(fs::read_dir(&real)?.count(), 0);
    Ok(())
}

#[test]
fn a_command_konsole_would_misread_is_refused() {
    let line = |p: &str| command_line(Path::new(p)).ok();
    assert_eq!(line("/usr/bin/hexe").as_deref(), Some("/usr/bin/hexe"));
    assert_eq!(line("/a b/hexe").as_deref(), Some("\"/a b/hexe\""));
    for p in ["/a\"b/hexe", "/$HOME/hexe", "/a\nb/hexe", "/a%20/hexe"] {
        assert_eq!(line(p), None, "{p}");
    }
}
