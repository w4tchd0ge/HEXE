//! Playtest F3: the `{path}` placeholder, the folder a run starts in
//! (`Run again from here…` on a found URL): validation, the URL's
//! folder, the prepared and previewed command, the session slot.

use super::*;

fn from(path: &str) -> RunOptions {
    RunOptions {
        path: Some(path.to_owned()),
        ..RunOptions::default()
    }
}

#[test]
fn run_paths_are_folders_on_the_same_origin() {
    for ok in [
        "/",
        "/admin/",
        "/a/b-c_d~e/",
        "/%41pi/",
        "/v1.2/x/",
        "/a:b@c/",
    ] {
        assert_eq!(valid_run_path(ok), Ok(()), "{ok}");
    }
    for bad in [
        "", "admin/", "/admin", "//", "/a//b/", "/../", "/a/./", "/a b/", "/a?b/", "/a#b/",
        "/{host}/", "/%4/", "/%zz/", "/\u{7f}/", "/é/",
    ] {
        assert!(valid_run_path(bad).is_err(), "{bad:?}");
    }
    assert!(valid_run_path(&format!("/{}/", "a".repeat(MAX_RUN_PATH))).is_err());
}

#[test]
fn the_folder_of_a_found_url() {
    for (url, want) in [
        ("https://a.test", Some("/")),
        ("https://a.test/", Some("/")),
        ("https://a.test/admin", Some("/admin/")),
        ("https://a.test/admin/", Some("/admin/")),
        ("https://a.test/admin/login.php", Some("/admin/")),
        ("https://a.test/robots.txt", Some("/")),
        ("https://a.test:8443/api/v1?x=1#f", Some("/api/v1/")),
        ("https://a.test?x=/b/", Some("/")),
        ("https://a.test/a b", None),
        ("https://a.test/../x", None),
        ("a.test/admin", None),
        ("https:///admin", None),
    ] {
        assert_eq!(run_path_of_url(url).as_deref(), want, "{url}");
    }
}

#[test]
fn the_template_takes_origin_then_path_and_nothing_else_adjacent() {
    assert!(Element::parse("{origin}{path}FUZZ").is_ok());
    for bad in [
        "{host}{port}",
        "{path}{origin}",
        "{origin}{host}",
        "{path}{path}",
    ] {
        assert!(Element::parse(bad).is_err(), "{bad}");
    }
}

#[test]
fn builtin_ffuf_starts_in_the_root_unless_told_a_folder() {
    let reg = ActionRegistry::builtin().unwrap();
    let fx = Fixture::new(&reg);
    let h = host(&["192.0.2.1"], &[("www.example", HostnameSource::User)]);
    let s = service("http", 443, true);
    let def = reg.get("http.ffuf.common").unwrap();
    assert_eq!(def.args_text()[1], "{origin}{path}FUZZ");
    let plain = reg
        .prepare_with(
            "http.ffuf.common",
            &h,
            &s,
            &fx.env(&AlwaysAllow),
            &RunOptions::default(),
        )
        .unwrap();
    assert_eq!(plain.spec().args[1], "https://www.example/FUZZ");
    assert_eq!(plain.run_path(), "/");
    assert!(plain.uses_path());
    let p = reg
        .prepare_with(
            "http.ffuf.common",
            &h,
            &s,
            &fx.env(&AlwaysAllow),
            &from("/admin/"),
        )
        .unwrap();
    assert_eq!(p.spec().args[1], "https://www.example/admin/FUZZ");
    assert_eq!(p.run_path(), "/admin/");
    // A run from a folder always shows its command first.
    assert!(p.needs_command_confirmation());
    assert!(!p.may_offer_dont_ask());
    // The scope targets are the root run's: the path never names a host.
    assert_eq!(p.scope().targets, plain.scope().targets);
    // The preview from another folder is that command; a bad folder is
    // refused, never rendered.
    let out = "/jobs/x/out.json";
    let pv = p
        .preview_from(def, &def.args_text(), None, Some("/api/v2/"), out)
        .unwrap();
    assert!(
        pv.words
            .iter()
            .any(|w| w == "https://www.example/api/v2/FUZZ"),
        "{:?}",
        pv.words
    );
    let same = p.preview(def, &def.args_text(), None, out).unwrap();
    assert!(same
        .words
        .iter()
        .any(|w| w == "https://www.example/admin/FUZZ"));
    for bad in ["/a b/", "admin", "/../", "/x?y/"] {
        let e = p
            .preview_from(def, &def.args_text(), None, Some(bad), out)
            .unwrap_err();
        assert!(e.message.starts_with("path: "), "{bad}: {}", e.message);
    }
}

#[test]
fn a_bad_folder_or_a_command_without_path_is_refused() {
    let reg = ActionRegistry::builtin().unwrap();
    let fx = Fixture::new(&reg);
    let h = host(&["192.0.2.1"], &[("www.example", HostnameSource::User)]);
    let s = service("http", 443, true);
    let b = reg
        .prepare_with(
            "http.ffuf.common",
            &h,
            &s,
            &fx.env(&AlwaysAllow),
            &from("/../etc/"),
        )
        .unwrap_err();
    assert!(
        matches!(&b.reason, BlockReason::InvalidCommand(m) if m.starts_with("path: ")),
        "{:?}",
        b.reason
    );
    let tls = service("https", 443, true);
    let b = reg
        .prepare_with("tls.sslscan", &h, &tls, &fx.env(&AlwaysAllow), &from("/a/"))
        .unwrap_err();
    assert!(
        matches!(&b.reason, BlockReason::InvalidCommand(m) if m.contains("no {path}")),
        "{:?}",
        b.reason
    );
}

#[test]
fn the_session_slot_reads_the_folder() {
    let args: Vec<String> = ["-u", "{origin}{path}FUZZ", "-w", "{wordlist}"]
        .iter()
        .map(ToString::to_string)
        .collect();
    assert_eq!(session::slot(&args), Some((0, "/FUZZ".to_owned())));
    assert_eq!(
        session::slot_at(&args, "/admin/"),
        Some((0, "/admin/FUZZ".to_owned()))
    );
}

proptest::proptest! {
    /// Whatever a found URL holds, its folder is a valid `{path}` or
    /// none, never a panic.
    #[test]
    fn any_url_gives_a_valid_folder_or_none(url in "\\PC{0,80}") {
        if let Some(p) = run_path_of_url(&url) {
            proptest::prop_assert_eq!(valid_run_path(&p), Ok(()));
        }
    }

    /// A valid `{path}` keeps `{origin}{path}` on the origin: no `?`,
    /// `#`, braces or spaces, no empty or dot segments.
    #[test]
    fn valid_paths_never_leave_the_origin(p in "\\PC{0,40}") {
        if valid_run_path(&p).is_ok() {
            proptest::prop_assert!(p.starts_with('/') && p.ends_with('/'));
            let forbidden = ['?', '#', ' ', '{', '}', '\\'];
            proptest::prop_assert!(!p.contains(forbidden), "{:?}", p);
            proptest::prop_assert!(!p.contains("//"));
            proptest::prop_assert!(!p.split('/').any(|s| s == ".." || s == "."));
        }
    }
}
