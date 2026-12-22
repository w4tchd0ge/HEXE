//! Installing from ZIP (PC11): a valid archive installs as the folder a
//! scan reads, each hostile archive is refused with its reason and leaves
//! no trace, and an existing plugin is replaced only with `overwrite`.
//! Archives are built by hand here so the hostile ones can lie in every
//! header field.

use std::path::Path;

use proptest::prelude::*;

use super::testkit::{zip_of, E};
use super::*;
use crate::plugin::package::read_package;

const ID: &str = "acme.zip";

thread_local! {
    /// Makes the move into place fail (and the atomic exchange
    /// unavailable), to test the rollback.
    pub(super) static FAIL_MOVE_IN: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}
const MAIN: &str = "fn inspect(msg) { [] }\n";

fn manifest(id: &str) -> String {
    format!(
        "[plugin]\nid = \"{id}\"\nname = \"Acme zip\"\nversion = \"0.1.0\"\napi = \"1.6\"\n\
         runtime = \"rhai\"\nentry = \"main.rhai\"\n"
    )
}

/// The two files of a good plugin, plus `more`.
fn good(more: &[E]) -> Vec<E> {
    let mut v = vec![
        E::file("plugin.toml", manifest(ID).as_bytes()),
        E::file("main.rhai", MAIN.as_bytes()),
    ];
    v.extend_from_slice(more);
    v
}

/// A config folder with an empty `plugins/` in it.
struct Rig {
    root: tempfile::TempDir,
}

impl Rig {
    fn new() -> Self {
        let root = tempfile::tempdir().unwrap();
        std::fs::create_dir(root.path().join("plugins")).unwrap();
        Self { root }
    }

    fn plugins(&self) -> std::path::PathBuf {
        self.root.path().join("plugins")
    }

    fn install(&self, entries: &[E], overwrite: bool) -> Result<Installed, InstallError> {
        install_bytes(&zip_of(entries), &self.plugins(), overwrite)
    }

    /// Every path under the config folder, sorted (files and folders).
    fn tree(&self) -> Vec<String> {
        fn walk(dir: &Path, rel: &str, out: &mut Vec<String>) {
            for e in std::fs::read_dir(dir).unwrap().flatten() {
                let name = format!("{rel}{}", e.file_name().to_string_lossy());
                out.push(name.clone());
                if e.file_type().unwrap().is_dir() {
                    walk(&e.path(), &format!("{name}/"), out);
                }
            }
        }
        let mut out = Vec::new();
        walk(self.root.path(), "", &mut out);
        out.sort();
        out
    }

    /// `entries` is refused with a reason containing `want`, and the
    /// config folder is as it was.
    fn refused(&self, entries: &[E], want: &str) {
        let before = self.tree();
        let e = self.install(entries, true).unwrap_err().to_string();
        assert!(e.contains(want), "{e:?} lacks {want:?}");
        assert_eq!(self.tree(), before, "a failed install left a trace ({e})");
    }
}

#[test]
fn a_valid_archive_installs_as_the_folder_a_scan_reads() {
    let rig = Rig::new();
    let got = rig
        .install(
            &good(&[E::dir("lib/"), E::file("lib/util.rhai", b"// u\n")]),
            false,
        )
        .unwrap();
    assert_eq!(got.id, ID);
    assert_eq!(got.folder, ID);
    assert_eq!(got.files, 3);
    assert!(!got.replaced);
    let live = rig.plugins().join(ID);
    let pkg = read_package(&live, ID).unwrap();
    assert_eq!(pkg.hash, got.hash);
    assert_eq!(pkg.entry_source().unwrap(), MAIN);
    assert_eq!(
        std::fs::read(live.join("lib/util.rhai")).unwrap(),
        b"// u\n"
    );
    // Listed by the very scan Extensions uses, and no staging is left.
    assert!(scan_dir(&rig.plugins()).package(ID).is_some());
    assert!(!rig.root.path().join(STAGING_DIR).exists());
    assert_eq!(
        rig.tree(),
        [
            "plugins",
            "plugins/acme.zip",
            "plugins/acme.zip/lib",
            "plugins/acme.zip/lib/util.rhai",
            "plugins/acme.zip/main.rhai",
            "plugins/acme.zip/plugin.toml",
        ]
    );
}

#[test]
fn one_wrapping_folder_is_taken_off_and_macos_extras_left_out() {
    let rig = Rig::new();
    let got = rig
        .install(
            &[
                E::dir("acme-zip/"),
                E::file("acme-zip/plugin.toml", manifest(ID).as_bytes()),
                E::stored("acme-zip/main.rhai", MAIN.as_bytes()),
                E::dir("__MACOSX/"),
                E::file("__MACOSX/acme-zip/._main.rhai", b"junk"),
            ],
            false,
        )
        .unwrap();
    assert_eq!(got.files, 2);
    let pkg = read_package(&rig.plugins().join(ID), ID).unwrap();
    assert_eq!(pkg.hash, got.hash);
    assert!(rig.plugins().join(ID).join("plugin.toml").is_file());
}

#[test]
fn the_installed_hash_is_the_hash_of_the_same_files_copied_by_hand() {
    // Consent and autoload are pinned to this hash: an install must not
    // be distinguishable from a copy.
    let rig = Rig::new();
    let got = rig.install(&good(&[]), false).unwrap();
    let by_hand = rig.root.path().join("by-hand");
    std::fs::create_dir(&by_hand).unwrap();
    std::fs::write(by_hand.join("plugin.toml"), manifest(ID)).unwrap();
    std::fs::write(by_hand.join("main.rhai"), MAIN).unwrap();
    assert_eq!(read_package(&by_hand, "x").unwrap().hash, got.hash);
}

#[test]
fn path_tricks_are_refused() {
    let rig = Rig::new();
    for (name, want) in [
        ("../evil.rhai", "\"..\" in the path"),
        ("lib/../../evil.rhai", "\"..\" in the path"),
        ("/etc/evil.rhai", "absolute path"),
        ("C:/evil.rhai", "character not allowed"),
        ("lib\\..\\evil.rhai", "backslash"),
        ("./main2.rhai", "\".\" or empty part"),
        ("lib//x.rhai", "\".\" or empty part"),
        ("lib/x.rhai.", "ends with"),
        ("con.rhai", "reserved device name"),
        ("evil\u{0}.rhai", "character not allowed"),
        ("é.rhai", "character not allowed"),
        ("a/b/c/d/e/f/g/h/i/x.rhai", "too deep"),
    ] {
        rig.refused(&good(&[E::file(name, b"x")]), want);
    }
    let mut bad_utf8 = E::file("x", b"x");
    bad_utf8.name = b"\xff\xfe.rhai".to_vec();
    rig.refused(&good(&[bad_utf8]), "character not allowed");
}

#[test]
fn duplicates_are_refused_also_by_case_and_file_against_folder() {
    let rig = Rig::new();
    rig.refused(&good(&[E::file("main.rhai", b"other")]), "twice");
    rig.refused(&good(&[E::dir("lib/"), E::dir("lib/")]), "twice");
    rig.refused(&good(&[E::file("MAIN.rhai", b"other")]), "twice");
    rig.refused(
        &good(&[E::file("lib", b"x"), E::file("lib/a.rhai", b"y")]),
        "twice",
    );
    rig.refused(
        &good(&[E::file("Lib/a.rhai", b"y"), E::file("lib", b"x")]),
        "twice",
    );
    rig.refused(&good(&[E::dir("x/"), E::file("X", b"y")]), "twice");
    // A folder both implied and named is fine.
    assert!(rig
        .install(&good(&[E::file("lib/a", b"1"), E::dir("lib/")]), false)
        .is_ok());
}

#[test]
fn symlinks_and_special_files_are_refused_and_never_created() {
    let rig = Rig::new();
    let mut link = E::stored("link.rhai", b"/etc/passwd");
    link.mode = Some(0o120_777);
    rig.refused(&good(&[link]), "is a symlink");
    for mode in [0o010_644, 0o020_644, 0o060_644, 0o140_644] {
        let mut odd = E::stored("odd", b"");
        odd.mode = Some(mode);
        rig.refused(&good(&[odd]), "not a file or folder");
    }
    // A folder entry without the folder bit (as some archivers write it)
    // is a folder: the name decides.
    let mut plain = E::dir("lib/");
    plain.mode = Some(0o100_644);
    let got = rig
        .install(&good(&[plain, E::file("lib/a", b"1")]), false)
        .unwrap();
    assert!(rig.plugins().join(&got.folder).join("lib/a").is_file());
}

#[test]
fn encrypted_and_unsupported_compression_are_refused() {
    let rig = Rig::new();
    let mut enc = E::stored("secret.rhai", b"zzzz");
    enc.flags = 1;
    rig.refused(&good(&[enc]), "encrypted");
    for method in [12u16, 14, 93, 95, 99, 1] {
        let mut odd = E::stored("odd.rhai", b"zzzz");
        odd.method = method;
        let before = rig.tree();
        let e = rig.install(&good(&[odd]), false).unwrap_err();
        assert!(
            matches!(e, InstallError::Compression(_) | InstallError::Encrypted(_)),
            "method {method}: {e:?}"
        );
        assert_eq!(rig.tree(), before);
    }
}

#[test]
fn bombs_are_refused_by_size_ratio_and_count() {
    let rig = Rig::new();
    let five_mib = vec![0u8; 5 * 1024 * 1024];
    rig.refused(&good(&[E::file("bomb", &five_mib)]), "over 4 MiB");
    // An entry that says it is small and inflates past the cap.
    // The reader stops at the declared size and the CRC fails.
    let mut liar = E::file("bomb", &five_mib);
    liar.size = Some(10);
    rig.refused(&good(&[liar]), "damaged");
    // A megabyte of zeros inflates ~1000 times.
    rig.refused(
        &good(&[E::file("zeros", &vec![0u8; 1024 * 1024])]),
        "inflates too much",
    );
    // Two stored entries, each under the cap, over it together.
    let big = vec![b'a'; 2 * 1024 * 1024 + 1];
    rig.refused(
        &good(&[E::stored("a", &big), E::stored("b", &big)]),
        "the plugin is over 4 MiB",
    );
    let many: Vec<E> = (0..MAX_ARCHIVE_ENTRIES + 1)
        .map(|i| E::dir(&format!("d{i}/")))
        .collect();
    rig.refused(&good(&many), "too many entries");
    let files: Vec<E> = (0..MAX_PACKAGE_FILES)
        .map(|i| E::stored(&format!("f{i}"), b"x"))
        .collect();
    rig.refused(&good(&files), "too many files");
    let dirs: Vec<E> = (0..=MAX_PACKAGE_DIRS)
        .map(|i| E::dir(&format!("d{i}/")))
        .collect();
    rig.refused(&good(&dirs), "too many folders");
}

#[test]
fn damaged_entries_are_refused() {
    let rig = Rig::new();
    let mut crc = E::file("lib.rhai", b"hello hello");
    crc.crc = Some(0xdead_beef);
    rig.refused(&good(&[crc]), "damaged");
    let mut stored_crc = E::stored("lib.rhai", b"hello hello");
    stored_crc.crc = Some(1);
    rig.refused(&good(&[stored_crc]), "damaged");
    let mut longer = E::file("lib.rhai", b"hello hello");
    longer.size = Some(3);
    rig.refused(&good(&[longer]), "damaged");
    let mut shorter = E::file("lib.rhai", b"hello hello");
    shorter.size = Some(300);
    rig.refused(&good(&[shorter]), "damaged");
    rig.refused(&[], "no plugin.toml");
    let before = rig.tree();
    for junk in [
        b"".to_vec(),
        b"PK\x03\x04 not really".to_vec(),
        vec![0u8; 100],
        zip_of(&good(&[]))[..60].to_vec(),
    ] {
        let e = install_bytes(&junk, &rig.plugins(), true).unwrap_err();
        assert_eq!(e, InstallError::NotZip, "{junk:?}");
    }
    assert_eq!(rig.tree(), before);
}

#[test]
fn a_local_header_that_disagrees_with_the_central_directory_is_refused() {
    let rig = Rig::new();
    let mut two_faced = E::stored("lib.rhai", b"x");
    two_faced.local_name = Some(b"../x.rhai".to_vec());
    rig.refused(&good(&[two_faced]), "headers do not agree");
}

#[test]
fn the_plugin_rules_of_a_folder_decide_before_anything_is_written() {
    let rig = Rig::new();
    rig.refused(&[E::file("main.rhai", MAIN.as_bytes())], "no plugin.toml");
    rig.refused(
        &[E::file("plugin.toml", b"[plugin]\nid = \"x\"\n")],
        "missing",
    );
    rig.refused(
        &[E::file("plugin.toml", manifest(ID).as_bytes())],
        "not found",
    );
    rig.refused(
        &[
            E::file("plugin.toml", manifest("script.x").as_bytes()),
            E::file("main.rhai", MAIN.as_bytes()),
        ],
        "reserved",
    );
    rig.refused(
        &[
            E::file("plugin.toml", manifest("..").as_bytes()),
            E::file("main.rhai", MAIN.as_bytes()),
        ],
        "cannot name a folder",
    );
    // Two folders at the top: no wrapper to take off.
    rig.refused(
        &[
            E::file("a/plugin.toml", manifest(ID).as_bytes()),
            E::file("b/main.rhai", MAIN.as_bytes()),
        ],
        "no plugin.toml",
    );
}

#[test]
fn an_existing_plugin_is_replaced_only_with_overwrite() {
    let rig = Rig::new();
    let first = rig.install(&good(&[]), false).unwrap();
    let again = rig
        .install(&good(&[E::file("extra.rhai", b"// new\n")]), false)
        .unwrap_err();
    assert!(matches!(again, InstallError::Exists { .. }), "{again:?}");
    assert_eq!(
        read_package(&rig.plugins().join(ID), ID).unwrap().hash,
        first.hash
    );

    let second = rig
        .install(&good(&[E::file("extra.rhai", b"// new\n")]), true)
        .unwrap();
    assert!(second.replaced);
    assert_ne!(second.hash, first.hash);
    let live = rig.plugins().join(ID);
    assert_eq!(read_package(&live, ID).unwrap().hash, second.hash);
    assert!(live.join("extra.rhai").is_file());
    assert!(!rig.root.path().join(STAGING_DIR).exists());
}

#[test]
fn a_failed_move_into_place_puts_the_old_plugin_back_and_leaves_no_trace() {
    let rig = Rig::new();
    let first = rig.install(&good(&[]), false).unwrap();
    let before = rig.tree();
    FAIL_MOVE_IN.with(|f| f.set(true));
    let e = rig.install(&good(&[E::file("extra.rhai", b"// new\n")]), true);
    FAIL_MOVE_IN.with(|f| f.set(false));
    assert_eq!(e, Err(InstallError::Io("move the plugin into place")));
    assert_eq!(rig.tree(), before);
    assert_eq!(
        read_package(&rig.plugins().join(ID), ID).unwrap().hash,
        first.hash
    );
}

#[cfg(unix)]
#[test]
fn a_symlinked_plugins_folder_is_staged_beside_its_target() {
    let rig = Rig::new();
    let real = rig.root.path().join("elsewhere").join("plugins");
    std::fs::create_dir_all(&real).unwrap();
    let link = rig.root.path().join("linked");
    std::os::unix::fs::symlink(&real, &link).unwrap();
    let got = install_bytes(&zip_of(&good(&[])), &link, false).unwrap();
    assert!(real.join(&got.folder).join("main.rhai").is_file());
    assert!(!rig.root.path().join("elsewhere").join(STAGING_DIR).exists());
    assert!(!rig.root.path().join(STAGING_DIR).exists());
}

#[test]
fn stale_staging_leftovers_are_swept_and_young_ones_kept() {
    let rig = Rig::new();
    let root = rig.root.path().join(STAGING_DIR);
    let stale = root.join("acme.zip-1-0");
    let young = root.join("acme.zip-2-0");
    std::fs::create_dir_all(&stale).unwrap();
    std::fs::create_dir_all(&young).unwrap();
    let old = std::time::SystemTime::now() - std::time::Duration::from_secs(7200);
    std::fs::File::open(&stale)
        .unwrap()
        .set_modified(old)
        .unwrap();
    rig.install(&good(&[]), false).unwrap();
    assert!(!stale.exists());
    assert!(young.exists(), "may be another process's install");
}

#[test]
fn a_huge_declared_entry_count_is_refused_before_parsing() {
    let mut bytes = zip_of(&good(&[]));
    let n = bytes.len();
    // The end record's two counts (offsets 8 and 10 of its 22 bytes).
    bytes[n - 14..n - 12].copy_from_slice(&60_000u16.to_le_bytes());
    bytes[n - 12..n - 10].copy_from_slice(&60_000u16.to_le_bytes());
    assert_eq!(extract(&bytes), Err(InstallError::TooManyEntries));
}

#[test]
fn a_folder_of_another_name_holding_the_id_is_the_one_replaced() {
    let rig = Rig::new();
    let old = rig.plugins().join("acme-old");
    std::fs::create_dir(&old).unwrap();
    std::fs::write(old.join("plugin.toml"), manifest(ID)).unwrap();
    std::fs::write(old.join("main.rhai"), "// old\n").unwrap();
    let e = rig.install(&good(&[]), false).unwrap_err();
    assert_eq!(
        e,
        InstallError::Exists {
            id: ID.to_owned(),
            folder: "acme-old".to_owned()
        }
    );
    let got = rig.install(&good(&[]), true).unwrap();
    assert_eq!(got.folder, "acme-old");
    assert_eq!(
        std::fs::read_to_string(old.join("main.rhai")).unwrap(),
        MAIN
    );
    assert!(
        !rig.plugins().join(ID).exists(),
        "no second folder for one id"
    );
}

#[test]
fn a_file_or_symlink_in_the_way_needs_overwrite_and_is_never_followed() {
    let rig = Rig::new();
    std::fs::write(rig.plugins().join(ID), "not a folder").unwrap();
    assert!(matches!(
        rig.install(&good(&[]), false),
        Err(InstallError::Exists { .. })
    ));
    #[cfg(unix)]
    {
        std::fs::remove_file(rig.plugins().join(ID)).unwrap();
        let outside = rig.root.path().join("outside");
        std::fs::create_dir(&outside).unwrap();
        std::os::unix::fs::symlink(&outside, rig.plugins().join(ID)).unwrap();
        assert!(matches!(
            rig.install(&good(&[]), false),
            Err(InstallError::Exists { .. })
        ));
        rig.install(&good(&[]), true).unwrap();
        // The link was replaced, not written through.
        assert!(std::fs::read_dir(&outside).unwrap().next().is_none());
        assert!(std::fs::symlink_metadata(rig.plugins().join(ID))
            .unwrap()
            .is_dir());
    }
}

#[test]
fn a_missing_plugins_folder_is_made_and_an_archive_file_is_read() {
    let root = tempfile::tempdir().unwrap();
    let plugins = root.path().join("cfg").join("plugins");
    let archive = root.path().join("acme.zip");
    std::fs::write(&archive, zip_of(&good(&[]))).unwrap();
    let got = install_zip(&archive, &plugins, false).unwrap();
    assert!(plugins.join(&got.folder).join("main.rhai").is_file());
    assert_eq!(
        install_zip(&root.path().join("missing.zip"), &plugins, false),
        Err(InstallError::Unreadable)
    );
    assert_eq!(
        install_zip(root.path(), &plugins, false),
        Err(InstallError::Unreadable)
    );
    let huge = root.path().join("huge.zip");
    let f = std::fs::File::create(&huge).unwrap();
    f.set_len(MAX_ARCHIVE_BYTES + 1).unwrap();
    assert_eq!(
        install_zip(&huge, &plugins, false),
        Err(InstallError::ArchiveTooBig)
    );
}

#[test]
fn reasons_escape_archive_text() {
    let rig = Rig::new();
    let mut e = E::file("x", b"x");
    e.name = b"../\x1b[31mred".to_vec();
    let reason = rig.install(&good(&[e]), false).unwrap_err().to_string();
    assert!(!reason.chars().any(char::is_control), "{reason:?}");
}

#[test]
fn normalize_accepts_plain_paths() {
    assert_eq!(
        normalize_entry(b"lib/util.rhai"),
        Ok(EntryPath {
            path: "lib/util.rhai".into(),
            dir: false
        })
    );
    assert_eq!(
        normalize_entry(b"lib/"),
        Ok(EntryPath {
            path: "lib".into(),
            dir: true
        })
    );
    assert!(normalize_entry(b".hidden").is_ok());
    assert!(normalize_entry(b"a b/c-d_e+f.rhai").is_ok());
    assert!(normalize_entry(b"console.rhai").is_ok());
    assert!(normalize_entry(b"com10").is_ok());
    assert_eq!(normalize_entry(b"COM1.txt"), Err(PathRefusal::Device));
    assert_eq!(normalize_entry(b"/"), Err(PathRefusal::Absolute));
    assert_eq!(normalize_entry(b""), Err(PathRefusal::Empty));
    assert_eq!(
        normalize_entry(b"a/b/c/d/e/f/g/h/x"),
        Ok(EntryPath {
            path: "a/b/c/d/e/f/g/h/x".into(),
            dir: false
        })
    );
    assert_eq!(
        normalize_entry(b"a/b/c/d/e/f/g/h/i/"),
        Err(PathRefusal::TooDeep)
    );
    assert_eq!(normalize_entry(&[b'a'; 513]), Err(PathRefusal::TooLong));
    assert_eq!(normalize_entry(&[b'a'; 256]), Err(PathRefusal::TooLong));
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(2048))]

    /// Whatever the bytes, an accepted name is a relative path of plain
    /// parts that stays inside any folder it is joined to.
    #[test]
    fn a_normalized_path_never_leaves_its_folder(
        raw in prop_oneof![
            proptest::collection::vec(any::<u8>(), 0..64),
            "[a./\\\\:A ]{0,24}".prop_map(String::into_bytes),
            proptest::collection::vec(
                prop_oneof![
                    Just("..".to_owned()), Just(".".to_owned()), Just(String::new()),
                    Just("a".to_owned()), Just("B.rhai".to_owned()), Just("c:".to_owned()),
                    Just(" x".to_owned()), Just("nul".to_owned()), Just("\\".to_owned()),
                ],
                0..12,
            ).prop_map(|parts| parts.join("/").into_bytes()),
        ],
    ) {
        if let Ok(p) = normalize_entry(&raw) {
            let path = Path::new(&p.path);
            prop_assert!(path.is_relative());
            prop_assert!(path
                .components()
                .all(|c| matches!(c, std::path::Component::Normal(_))));
            prop_assert_eq!(path.components().count(), p.path.split('/').count());
            prop_assert!(p.path.bytes().all(|b| (0x20..0x7f).contains(&b) && b != b'\\'));
            prop_assert!(p.path.split('/').count() <= MAX_DEPTH + 1);
            let root = Path::new("/plugins/acme");
            prop_assert!(root.join(path).starts_with(root));
            // Idempotent: the result is accepted as itself.
            let again = normalize_entry(p.path.as_bytes());
            prop_assert_eq!(again.map(|q| q.path), Ok(p.path.clone()));
        }
    }

    /// Any bytes as an archive: an error or a plugin, never a panic, and
    /// never a trace on disk when refused.
    #[test]
    fn any_archive_bytes_never_panic(bytes in proptest::collection::vec(any::<u8>(), 0..2048)) {
        let _ = extract(&bytes);
    }

    /// A valid archive with any one byte changed: refused cleanly or
    /// installed whole, never a panic.
    #[test]
    fn a_flipped_byte_never_panics(at in any::<prop::sample::Index>(), to in any::<u8>()) {
        let mut bytes = zip_of(&good(&[E::file("lib/x.rhai", b"// x\n")]));
        let i = at.index(bytes.len());
        bytes[i] = to;
        let _ = extract(&bytes);
    }
}
