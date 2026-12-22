//! Tests of the machine-local project trust store (PT-L3.1).

use super::*;
use crate::project::{OpenMode, Project};

fn project(dir: &Path) -> ProjectDir {
    drop(Project::open(dir, OpenMode::Create).unwrap());
    ProjectDir::new(dir)
}

fn key(dir: &ProjectDir) -> ProjectKey {
    ProjectKey::for_dir(dir).unwrap()
}

fn hash(n: u8) -> String {
    sha256_tag(&[n])
}

#[test]
fn a_new_project_is_untrusted_until_trusted_and_a_change_is_named() {
    let tmp = tempfile::tempdir().unwrap();
    let store = ProjectTrustStore::in_data_dir(&tmp.path().join("data"));
    let dir = project(&tmp.path().join("acme"));
    let report = store.check(&dir);
    assert_eq!(report.state, TrustState::Untrusted(Untrusted::NotSeen));
    let snap = report.snapshot.unwrap();
    store.trust(&key(&dir), &snap, true).unwrap();
    assert_eq!(
        store.check(&dir).state,
        TrustState::Trusted { commands: true }
    );

    // A recipe arrives (a `git pull`): changed, and named.
    fs::create_dir(dir.path().join("recipes")).unwrap();
    fs::write(
        dir.path().join("recipes/a.toml"),
        b"id = \"a\"\nsteps = []\n",
    )
    .unwrap();
    let report = store.check(&dir);
    assert_eq!(
        report.state,
        TrustState::Changed {
            changed: vec!["recipes/a.toml".into()],
            commands: true
        }
    );
    assert!(
        report.approved.is_empty(),
        "approvals do not count while changed"
    );
    // Trusting the reviewed snapshot trusts it again.
    store
        .trust(&key(&dir), &report.snapshot.unwrap(), true)
        .unwrap();
    assert!(store.check(&dir).state.commands_trusted());
    // A file removed by hand is a change too.
    fs::remove_file(dir.path().join("recipes/a.toml")).unwrap();
    assert!(matches!(
        store.check(&dir).state,
        TrustState::Changed { ref changed, .. } if changed == &["recipes/a.toml".to_owned()]
    ));
}

#[test]
fn a_copied_project_is_untrusted() {
    let tmp = tempfile::tempdir().unwrap();
    let store = ProjectTrustStore::in_data_dir(&tmp.path().join("data"));
    let dir = project(&tmp.path().join("acme"));
    store.trust_created(&dir).unwrap();
    assert!(store.check(&dir).state.is_trusted());
    let copy = tmp.path().join("acme-copy");
    fs::create_dir(&copy).unwrap();
    for f in fs::read_dir(dir.path()).unwrap() {
        let f = f.unwrap();
        if f.file_type().unwrap().is_file() {
            fs::copy(f.path(), copy.join(f.file_name())).unwrap();
        }
    }
    let copy = ProjectDir::new(&copy);
    assert_eq!(key(&copy).id(), key(&dir).id());
    assert_eq!(
        store.check(&copy).state,
        TrustState::Untrusted(Untrusted::NotSeen)
    );
}

#[test]
fn trust_without_commands_keeps_approvals_away() {
    let tmp = tempfile::tempdir().unwrap();
    let store = ProjectTrustStore::in_data_dir(&tmp.path().join("data"));
    let dir = project(&tmp.path().join("p"));
    let snap = snapshot(dir.path()).unwrap();
    store.trust(&key(&dir), &snap, false).unwrap();
    assert_eq!(
        store.check(&dir).state,
        TrustState::Trusted { commands: false }
    );
    assert_eq!(
        store.approve(ApprovalScope::Project(&key(&dir)), &hash(1)),
        Err(ProjectTrustError::NotTrusted)
    );
    store.trust(&key(&dir), &snap, true).unwrap();
    store
        .approve(ApprovalScope::Project(&key(&dir)), &hash(1))
        .unwrap();
    store.approve(ApprovalScope::Global, &hash(2)).unwrap();
    let report = store.check(&dir);
    assert!(report.approved.contains(&hash(1)));
    assert!(report.global_approved.contains(&hash(2)));
    assert!(!report.approved.contains(&hash(2)));
    // Downgraded to "without commands": the project's approvals stop
    // counting (they are kept for a later "Trust all").
    store.trust(&key(&dir), &snap, false).unwrap();
    assert!(store.check(&dir).approved.is_empty());
    store.trust(&key(&dir), &snap, true).unwrap();
    assert!(store.check(&dir).approved.contains(&hash(1)));
    // Untrust forgets the project and its approvals; global ones stay.
    store.untrust(&key(&dir)).unwrap();
    let report = store.check(&dir);
    assert_eq!(report.state, TrustState::Untrusted(Untrusted::NotSeen));
    assert!(report.global_approved.contains(&hash(2)));
    store.trust(&key(&dir), &snap, true).unwrap();
    assert!(store.check(&dir).approved.is_empty());
    assert_eq!(
        store.approve(ApprovalScope::Global, "sha256:nothex"),
        Err(ProjectTrustError::BadHash)
    );
}

#[test]
fn recent_projects_at_upgrade_are_trusted_once_and_later_ones_are_not() {
    let tmp = tempfile::tempdir().unwrap();
    let data = tmp.path().join("data");
    fs::create_dir_all(&data).unwrap();
    let old = project(&tmp.path().join("old"));
    let later = project(&tmp.path().join("later"));
    let mut recent = RecentProjects::default();
    recent.touch(old.path(), "old");
    recent.save(&data).unwrap();
    let store = ProjectTrustStore::in_data_dir(&data);
    // The first check creates the store with the recent list.
    assert_eq!(
        store.check(&old).state,
        TrustState::Trusted { commands: true }
    );
    assert!(store.check(&old).state.is_trusted());
    // A project that enters the recent list after the upgrade is not.
    recent.touch(later.path(), "later");
    recent.save(&data).unwrap();
    assert_eq!(
        store.check(&later).state,
        TrustState::Untrusted(Untrusted::NotSeen)
    );
    // Untrusting a legacy project sticks (the path left the list).
    store.untrust(&key(&old)).unwrap();
    assert!(!store.check(&old).state.is_trusted());
}

#[cfg(unix)]
#[test]
fn the_file_is_owner_only_and_a_corrupt_one_trusts_nothing() {
    use std::os::unix::fs::PermissionsExt;
    let tmp = tempfile::tempdir().unwrap();
    let store = ProjectTrustStore::in_data_dir(&tmp.path().join("data"));
    let dir = project(&tmp.path().join("p"));
    store.trust_created(&dir).unwrap();
    store.approve(ApprovalScope::Global, &hash(3)).unwrap();
    let mode = fs::metadata(store.path()).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o600);
    let good = fs::read_to_string(store.path()).unwrap();
    for bad in [
        "garbage [[".to_owned(),
        "format = \"other\"\n".to_owned(),
        format!("{good}\nextra = 1\n"),
        good.replace("commands = true", "commands = \"yes\""),
        good.replace(&hash(3), "sha256:short"),
    ] {
        fs::write(store.path(), &bad).unwrap();
        let r = store.check(&dir);
        assert!(
            matches!(
                r.state,
                TrustState::Untrusted(Untrusted::StoreUnreadable(_))
            ),
            "{bad}"
        );
        assert!(r.global_approved.is_empty());
        assert!(store.global_approved().is_empty());
    }
    // The next change replaces it.
    store.trust_created(&dir).unwrap();
    assert!(store.check(&dir).state.is_trusted());
    store.forget(Path::new(key(&dir).path())).unwrap();
    assert!(!store.check(&dir).state.is_trusted());
}

#[cfg(unix)]
#[test]
fn snapshots_never_follow_symlinks_and_are_bounded() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("p");
    fs::create_dir_all(dir.join("scripts")).unwrap();
    let outside = tmp.path().join("outside.py");
    fs::write(&outside, b"print(1)").unwrap();
    std::os::unix::fs::symlink(&outside, dir.join("scripts/link.py")).unwrap();
    let before = snapshot(&dir).unwrap();
    assert!(before.files.contains_key("scripts/link.py"));
    // The target's bytes are not part of the hash: only the link is.
    fs::write(&outside, b"print(2)").unwrap();
    assert_eq!(snapshot(&dir).unwrap(), before);
    // A folder outside the command-bearing set is not hashed.
    fs::write(dir.join("notes.txt"), b"x").unwrap();
    assert_eq!(snapshot(&dir).unwrap(), before);
    fs::write(dir.join("hooks.toml"), b"x").unwrap();
    assert_ne!(snapshot(&dir).unwrap(), before);

    fs::write(
        dir.join("scripts/big.py"),
        vec![b'#'; MAX_SNAPSHOT_FILE_BYTES as usize + 1],
    )
    .unwrap();
    assert_eq!(
        snapshot(&dir),
        Err(SnapshotError::TooLarge("scripts/big.py".into()))
    );
    fs::remove_file(dir.join("scripts/big.py")).unwrap();
    fs::create_dir(dir.join("checks")).unwrap();
    for i in 0..=MAX_SNAPSHOT_FILES {
        fs::write(dir.join(format!("checks/{i}.toml")), b"").unwrap();
    }
    assert_eq!(snapshot(&dir), Err(SnapshotError::TooMany));
}

#[test]
fn an_unhashable_project_is_untrusted_even_with_an_entry() {
    let tmp = tempfile::tempdir().unwrap();
    let store = ProjectTrustStore::in_data_dir(&tmp.path().join("data"));
    let dir = project(&tmp.path().join("p"));
    store.trust_created(&dir).unwrap();
    fs::create_dir(dir.path().join("checks")).unwrap();
    for i in 0..=MAX_SNAPSHOT_FILES {
        fs::write(dir.path().join(format!("checks/{i}.toml")), b"").unwrap();
    }
    assert_eq!(
        store.check(&dir).state,
        TrustState::Untrusted(Untrusted::Unhashable(SnapshotError::TooMany))
    );
}

#[test]
fn own_changes_are_recorded_only_for_a_trusted_project() {
    let tmp = tempfile::tempdir().unwrap();
    let store = ProjectTrustStore::in_data_dir(&tmp.path().join("data"));
    let dir = project(&tmp.path().join("p"));
    fs::write(dir.path().join("hooks.toml"), b"# one").unwrap();
    assert!(!store.record_own_change(&dir).unwrap());
    store.trust_created(&dir).unwrap();
    fs::write(dir.path().join("hooks.toml"), b"# two").unwrap();
    assert!(matches!(
        store.check(&dir).state,
        TrustState::Changed { .. }
    ));
    assert!(store.record_own_change(&dir).unwrap());
    assert!(store.check(&dir).state.is_trusted());
}

proptest::proptest! {
    /// Any bytes: a document or a reason, never a panic.
    #[test]
    fn parsing_never_panics(bytes in proptest::collection::vec(proptest::prelude::any::<u8>(), 0..512)) {
        let _ = parse(&bytes);
    }
}

#[test]
fn a_deleted_store_never_takes_the_recent_list_again() {
    let tmp = tempfile::tempdir().unwrap();
    let data = tmp.path().join("data");
    fs::create_dir_all(&data).unwrap();
    let store = ProjectTrustStore::in_data_dir(&data);
    // Upgrade with nothing recent.
    store.ensure_created();
    // A project received later is opened and joins the recent list.
    let received = project(&tmp.path().join("received"));
    let mut recent = RecentProjects::default();
    recent.touch(received.path(), "received");
    recent.save(&data).unwrap();
    // The user deletes the store ("delete the file to trust nothing").
    fs::remove_file(store.path()).unwrap();
    assert_eq!(
        store.check(&received).state,
        TrustState::Untrusted(Untrusted::NotSeen)
    );
    store.approve(ApprovalScope::Global, &hash(9)).unwrap();
    assert_eq!(
        store.check(&received).state,
        TrustState::Untrusted(Untrusted::NotSeen)
    );
}

#[test]
fn a_legacy_folder_replaced_before_its_first_check_is_not_trusted() {
    let tmp = tempfile::tempdir().unwrap();
    let data = tmp.path().join("data");
    fs::create_dir_all(&data).unwrap();
    let old = project(&tmp.path().join("old"));
    let mut recent = RecentProjects::default();
    recent.touch(old.path(), "old");
    recent.save(&data).unwrap();
    let store = ProjectTrustStore::in_data_dir(&data);
    store.ensure_created();
    // Replaced by a received copy at the same path before its first check.
    let manifest = fs::read(old.path().join(crate::project::MANIFEST_FILE)).unwrap();
    fs::remove_dir_all(old.path()).unwrap();
    fs::create_dir(old.path()).unwrap();
    fs::write(old.path().join(crate::project::MANIFEST_FILE), manifest).unwrap();
    assert_eq!(
        store.check(&old).state,
        TrustState::Untrusted(Untrusted::NotSeen)
    );
}
