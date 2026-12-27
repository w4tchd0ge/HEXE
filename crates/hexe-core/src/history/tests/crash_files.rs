//! Received history files (crash hunt CRASHFILES): links in the file's
//! place and in the place of the files SQLite keeps beside it.

use super::*;

/// CRASHFILES-4: a project from someone else may hold a link where the
/// history belongs. Following it would write captured traffic outside the
/// project (the assets store on the same file refuses one).
#[cfg(unix)]
#[tokio::test]
async fn a_link_in_place_of_the_file_is_not_followed() {
    let dir = tempfile::tempdir().unwrap();
    let outside = dir.path().join("outside.sqlite");
    let project = dir.path().join("project");
    std::fs::create_dir(&project).unwrap();
    let path = project.join("history.sqlite");
    std::os::unix::fs::symlink(&outside, &path).unwrap();
    let opened = HistoryStore::open(&path, StoreOptions::default()).await;
    assert!(!outside.exists(), "a file was made outside the project");
    assert!(
        matches!(&opened, Err(HistoryError::NotAFile(p)) if *p == path),
        "{:?}",
        opened.err()
    );
}

/// CRASHFILES-4: SQLite would write through a link in the place of its own
/// files too.
#[cfg(unix)]
#[tokio::test]
async fn a_link_in_place_of_the_wal_or_shm_is_not_followed() {
    for suffix in ["-wal", "-shm"] {
        let dir = tempfile::tempdir().unwrap();
        let outside = dir.path().join("outside");
        let path = dir.path().join("history.sqlite");
        let side = dir.path().join(format!("history.sqlite{suffix}"));
        std::os::unix::fs::symlink(&outside, &side).unwrap();
        let opened = HistoryStore::open(&path, StoreOptions::default()).await;
        assert!(
            matches!(&opened, Err(HistoryError::NotAFile(p)) if *p == side),
            "{suffix}: {:?}",
            opened.err()
        );
        assert!(
            !outside.exists() && !path.exists(),
            "{suffix}: a file was made"
        );
    }
}

/// CRASHFILES-4: a project folder that is itself reached through a link
/// keeps opening, a second time (with its `-wal` there) too.
#[cfg(unix)]
#[tokio::test]
async fn a_project_folder_behind_a_link_still_opens() {
    let dir = tempfile::tempdir().unwrap();
    let real = dir.path().join("real");
    std::fs::create_dir(&real).unwrap();
    let link = dir.path().join("link");
    std::os::unix::fs::symlink(&real, &link).unwrap();
    let path = link.join("history.sqlite");
    for _ in 0..2 {
        HistoryStore::open(&path, StoreOptions::default())
            .await
            .unwrap();
    }
    assert!(real.join("history.sqlite").is_file());
}
