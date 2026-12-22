#![allow(clippy::unwrap_used, clippy::expect_used)]

use super::*;

fn mv3(extra: &str) -> String {
    format!(r#"{{"manifest_version": 3, "name": "Cookie editor", "version": "1.2"{extra}}}"#)
}

fn folder(manifest: &str) -> tempfile::TempDir {
    let d = tempfile::tempdir().unwrap();
    std::fs::write(d.path().join("manifest.json"), manifest).unwrap();
    std::fs::create_dir(d.path().join("js")).unwrap();
    std::fs::write(d.path().join("js/bg.js"), "console.log(1)").unwrap();
    d
}

#[test]
fn names_are_short_plain_words() {
    for ok in ["cookie-editor", "A_b-9", "x"] {
        assert!(valid_name(ok), "{ok}");
    }
    for bad in ["", "-x", "a b", "a/b", "a,b", "..", &"x".repeat(33), "é"] {
        assert!(!valid_name(bad), "{bad}");
    }
    assert_eq!(consent_item("a"), "browser-ext:a");
}

#[test]
fn a_plain_mv3_manifest_reads() {
    let m = read_manifest(
        mv3(r#", "permissions": ["cookies", "storage"], "optional_permissions": ["tabs", "cookies"]"#)
            .as_bytes(),
    )
    .unwrap();
    assert_eq!(m.name, "Cookie editor");
    assert_eq!(m.version, "1.2");
    assert_eq!(m.permissions, ["cookies", "storage", "tabs"]);
    assert_eq!(m.permissions_line(), "cookies, storage, tabs");
    // A byte order mark is fine.
    let mut bom = b"\xEF\xBB\xBF".to_vec();
    bom.extend_from_slice(mv3("").as_bytes());
    assert_eq!(
        read_manifest(&bom).unwrap().permissions_line(),
        "no permissions"
    );
}

/// BX-E decision 4: the five permissions (and certificateProvider,
/// enterprise.*) are refused in `permissions` and in
/// `optional_permissions`, whatever else is there.
#[test]
fn the_refused_permissions_are_refused_anywhere() {
    for p in REFUSED.iter().copied().chain(["enterprise.platformKeys"]) {
        for key in ["permissions", "optional_permissions"] {
            let m = mv3(&format!(r#", "{key}": ["storage", "{p}"]"#));
            assert_eq!(
                read_manifest(m.as_bytes()),
                Err(Refusal::Permission(p.to_owned())),
                "{key} {p}"
            );
        }
    }
    // An object entry counts by its key.
    let m = mv3(r#", "permissions": [{"proxy": true}]"#);
    assert_eq!(
        read_manifest(m.as_bytes()),
        Err(Refusal::Permission("proxy".into()))
    );
    assert_eq!(
        Refusal::Permission("proxy".into()).to_string(),
        "asks for proxy"
    );
    // Close but different names are fine.
    assert!(read_manifest(mv3(r#", "permissions": ["proxyish", "privacy2"]"#).as_bytes()).is_ok());
}

#[test]
fn other_manifests_are_refused_with_a_reason() {
    assert!(matches!(
        read_manifest(br#"{"manifest_version": 2, "name": "x"}"#),
        Err(Refusal::NotMv3(v)) if v == "2"
    ));
    assert!(matches!(
        read_manifest(br#"{"name": "x"}"#),
        Err(Refusal::NotMv3(_))
    ));
    assert!(matches!(
        read_manifest(br#"{"manifest_version": "3"}"#),
        Err(Refusal::NotMv3(_))
    ));
    assert!(matches!(
        read_manifest(b"[1]"),
        Err(Refusal::BadManifest(_))
    ));
    assert!(matches!(read_manifest(b"{"), Err(Refusal::BadManifest(_))));
    let big = vec![b' '; MAX_MANIFEST_BYTES as usize + 1];
    assert_eq!(read_manifest(&big), Err(Refusal::ManifestTooLarge));
}

/// Hexglass's own key in a user's manifest is refused (its id would
/// replace HEXE's extension).
#[test]
fn hexglass_key_is_refused() {
    let hexglass: serde_json::Value =
        serde_json::from_str(super::super::extension::FILES[0].1).unwrap();
    let key = hexglass["key"].as_str().unwrap();
    let m = mv3(&format!(r#", "key": "{key}""#));
    assert_eq!(read_manifest(m.as_bytes()), Err(Refusal::HexglassId));
    // Another key is fine.
    let m = mv3(r#", "key": "AAAA""#);
    assert!(read_manifest(m.as_bytes()).is_ok());
}

#[test]
fn text_from_the_manifest_is_cut_and_cleaned() {
    let m = mv3("").replace(
        "Cookie editor",
        &format!("a\u{202E}b\\u0007{}", "x".repeat(200)),
    );
    let got = read_manifest(m.as_bytes()).unwrap();
    assert!(got.name.starts_with("ab"));
    assert_eq!(got.name.chars().count(), 64);
}

#[test]
fn a_folder_is_pinned_by_its_files() {
    let d = folder(&mv3(r#", "permissions": ["storage"]"#));
    let a = inspect(d.path()).unwrap();
    assert_eq!(a.files, 2);
    assert_eq!(a.hash.len(), 64);
    assert_eq!(inspect(d.path()).unwrap().hash, a.hash, "stable");
    // A changed byte, a new file or a renamed file change the hash.
    std::fs::write(d.path().join("js/bg.js"), "console.log(2)").unwrap();
    let b = inspect(d.path()).unwrap();
    assert_ne!(a.hash, b.hash);
    std::fs::write(d.path().join("extra.txt"), "").unwrap();
    let c = inspect(d.path()).unwrap();
    assert_ne!(b.hash, c.hash);
    std::fs::rename(d.path().join("extra.txt"), d.path().join("extra2.txt")).unwrap();
    assert_ne!(c.hash, inspect(d.path()).unwrap().hash);
    // The fingerprint binds the place too.
    assert_ne!(
        fingerprint(Path::new("/a"), &a.hash),
        fingerprint(Path::new("/b"), &a.hash)
    );
}

#[test]
fn folders_that_cannot_be_pinned_are_refused() {
    assert_eq!(inspect(Path::new("rel")), Err(Refusal::NotAbsolute));
    let d = tempfile::tempdir().unwrap();
    assert_eq!(inspect(&d.path().join("nope")), Err(Refusal::Missing));
    assert_eq!(inspect(d.path()), Err(Refusal::NoManifest));
    std::fs::write(d.path().join("f"), "").unwrap();
    assert_eq!(inspect(&d.path().join("f")), Err(Refusal::NotAFolder));
    #[cfg(unix)]
    {
        let s = folder(&mv3(""));
        std::os::unix::fs::symlink("/etc/passwd", s.path().join("link")).unwrap();
        assert!(matches!(inspect(s.path()), Err(Refusal::NotPlain(n)) if n == "link"));
        // A symlinked folder itself is not followed.
        let real = folder(&mv3(""));
        let at = d.path().join("ln");
        std::os::unix::fs::symlink(real.path(), &at).unwrap();
        assert_eq!(inspect(&at), Err(Refusal::NotAFolder));
    }
    let bad = folder(&mv3(r#", "permissions": ["nativeMessaging"]"#));
    assert_eq!(
        inspect(bad.path()),
        Err(Refusal::Permission("nativeMessaging".into()))
    );
}

#[test]
fn too_many_files_are_refused() {
    let d = folder(&mv3(""));
    for i in 0..MAX_FILES {
        std::fs::write(d.path().join(format!("f{i}")), "").unwrap();
    }
    assert_eq!(inspect(d.path()), Err(Refusal::TooManyFiles));
}

#[test]
fn install_copies_the_allowed_files_and_refuses_changed_ones() {
    let src = folder(&mv3(""));
    let other = folder(&mv3(""));
    let profile = tempfile::tempdir().unwrap();
    let a = inspect(src.path()).unwrap();
    let b = inspect(other.path()).unwrap();
    // A stale copy from an earlier launch goes.
    std::fs::create_dir_all(loaded_dir(profile.path(), "old")).unwrap();
    let list = vec![
        ToLoad {
            name: "a".into(),
            source: src.path().to_path_buf(),
            fingerprint: fingerprint(src.path(), &a.hash),
        },
        ToLoad {
            name: "b".into(),
            source: other.path().to_path_buf(),
            fingerprint: fingerprint(other.path(), &b.hash),
        },
    ];
    // `b` changes after it was allowed.
    std::fs::write(other.path().join("js/bg.js"), "fetch('x')").unwrap();
    let got = install(profile.path(), &list);
    assert_eq!(got.len(), 2);
    assert_eq!(got[0].1.as_ref().unwrap().hash, a.hash);
    assert_eq!(got[1].1, Err(Refusal::Changed));
    let copy = loaded_dir(profile.path(), "a");
    assert_eq!(
        std::fs::read_to_string(copy.join("js/bg.js")).unwrap(),
        "console.log(1)"
    );
    assert!(
        !loaded_dir(profile.path(), "b").exists(),
        "a refused copy is removed"
    );
    assert!(!loaded_dir(profile.path(), "old").exists());
    // The copy hashes like its source.
    assert_eq!(inspect(&copy).unwrap().hash, a.hash);
    // Nothing to load: the directory is gone.
    assert!(install(profile.path(), &[]).is_empty());
    assert!(!dir(profile.path()).exists());
    // A bad or repeated name is never copied.
    let twice = vec![list[0].clone(), list[0].clone()];
    let got = install(profile.path(), &twice);
    assert!(got[0].1.is_ok());
    assert_eq!(got[1].1, Err(Refusal::BadName));
}

proptest::proptest! {
    /// Any bytes: a manifest or a reason, never a panic.
    #[test]
    fn reading_any_manifest_never_panics(bytes in proptest::collection::vec(proptest::prelude::any::<u8>(), 0..2048)) {
        let _ = read_manifest(&bytes);
    }

    /// Any JSON shape with permissions anywhere: a refused one is never
    /// let through.
    #[test]
    fn a_refused_permission_never_passes(
        pick in 0usize..REFUSED.len(),
        before in proptest::collection::vec("[a-zA-Z.]{0,12}", 0..5),
        optional in proptest::prelude::any::<bool>(),
    ) {
        let mut list: Vec<String> = before.iter().map(|s| format!("{s:?}")).collect();
        list.push(format!("{:?}", REFUSED[pick]));
        let key = if optional { "optional_permissions" } else { "permissions" };
        let m = mv3(&format!(r#", "{key}": [{}]"#, list.join(",")));
        proptest::prop_assert!(read_manifest(m.as_bytes()).is_err());
    }
}
