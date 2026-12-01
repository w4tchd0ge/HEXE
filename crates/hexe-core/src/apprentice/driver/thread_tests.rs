#![allow(clippy::unwrap_used, clippy::expect_used)]

use super::*;

fn exchange(id: u64, ending: RecordEnding, prose: &str) -> ExchangeRecord {
    ExchangeRecord {
        id,
        at_unix_ms: 1,
        prompt: format!("prompt {id}"),
        about: vec!["request:1".into()],
        prose: prose.into(),
        ending,
        incomplete: false,
        tools: vec![ToolRecord {
            name: "query_history".into(),
            ok: true,
            capped: false,
            args: None,
        }],
        handoffs: vec![id],
        memory: Vec::new(),
    }
}

fn dirs() -> (tempfile::TempDir, ThreadDir) {
    let tmp = tempfile::tempdir().unwrap();
    let td = ThreadDir::new(&tmp.path().join("apprentice"));
    (tmp, td)
}

#[test]
fn ids_are_only_ones_hexe_makes() {
    assert_eq!(ThreadId::parse("main"), Some(ThreadId::main()));
    assert_eq!(ThreadId::parse("task-3").unwrap().task_number(), Some(3));
    for bad in [
        "",
        "task-",
        "task-0",
        "task-03",
        "task-+3",
        "task-1000000",
        "../main",
        "main/..",
        "MAIN",
        "task-3/../../x",
        "task-3\0",
        "tâsk-3",
        "evil",
    ] {
        assert!(ThreadId::parse(bad).is_none(), "{bad:?}");
    }
    assert_eq!(
        ThreadId::from_file_name("task-7.jsonl").unwrap().as_str(),
        "task-7"
    );
    assert!(ThreadId::from_file_name("main-20261119-140501.jsonl").is_none());
    assert!(ThreadId::from_file_name("../main.jsonl").is_none());
    assert!(serde_json::from_str::<ThreadId>("\"../etc\"").is_err());
}

#[test]
fn round_trip_and_last_record_wins() {
    let (_tmp, td) = dirs();
    let h = Header::new(ThreadId::main(), "main", vec![], StartedBy::Operator);
    td.append(
        &h,
        &[Record::Exchange(exchange(1, RecordEnding::Answering, ""))],
        false,
    )
    .unwrap();
    td.append(
        &h,
        &[
            Record::Exchange(exchange(1, RecordEnding::Done, "the answer")),
            Record::TaskResult(TaskResultRecord {
                id: 2,
                at_unix_ms: 2,
                task: ThreadId::task(1).unwrap(),
                title: "cart".into(),
                ending: "done".into(),
                summary: "found 3 endpoints".into(),
            }),
        ],
        false,
    )
    .unwrap();
    let (threads, report) = td.load();
    assert_eq!(report.loaded, 1);
    let t = &threads[0];
    assert_eq!(t.header.id, ThreadId::main());
    assert_eq!(t.items.len(), 2);
    match &t.items[0] {
        Item::Exchange(e) => {
            assert_eq!(e.ending, RecordEnding::Done);
            assert_eq!(e.prose, "the answer");
        }
        other => panic!("{other:?}"),
    }
    assert!(matches!(&t.items[1], Item::TaskResult(r) if r.summary == "found 3 endpoints"));
}

#[test]
fn an_answering_exchange_reloads_closed_and_incomplete() {
    let (_tmp, td) = dirs();
    let h = Header::new(ThreadId::task(2).unwrap(), "jwt", vec![], StartedBy::Agent);
    td.append(
        &h,
        &[Record::Exchange(exchange(
            5,
            RecordEnding::Answering,
            "half",
        ))],
        false,
    )
    .unwrap();
    let (threads, _) = td.load();
    let Item::Exchange(e) = &threads[0].items[0] else {
        panic!()
    };
    assert_eq!(e.ending, RecordEnding::Closed);
    assert!(e.incomplete);
    assert_eq!(threads[0].header.started_by, StartedBy::Agent);
}

#[test]
fn hostile_files_never_panic_and_are_skipped_or_refused() {
    let (_tmp, td) = dirs();
    let dir = td.path().to_path_buf();
    fsutil::create_private_dir_all(&dir).unwrap();
    // Garbage lines around a valid header and exchange.
    let h = Header::new(ThreadId::main(), "main", vec![], StartedBy::Operator);
    let mut body = b"\xff\xfe garbage\n{\"t\":\"exchange\"}\n[1,2,3]\n".to_vec();
    body.extend(encode(&Record::Header(h)).unwrap());
    body.extend(vec![b'x'; MAX_LINE + 10]);
    body.push(b'\n');
    body.extend(encode(&Record::Exchange(exchange(3, RecordEnding::Done, "ok"))).unwrap());
    fs::write(dir.join("main.jsonl"), &body).unwrap();
    // A header naming another thread: the file is refused.
    let other = Header::new(ThreadId::task(9).unwrap(), "x", vec![], StartedBy::Operator);
    fs::write(
        dir.join("task-4.jsonl"),
        encode(&Record::Header(other)).unwrap(),
    )
    .unwrap();
    // No header at all.
    fs::write(dir.join("task-5.jsonl"), b"{}\n").unwrap();
    // Names HEXE never makes are never read.
    fs::write(dir.join("evil.jsonl"), b"x").unwrap();
    fs::write(dir.join("task-007.jsonl"), b"x").unwrap();
    let (threads, report) = td.load();
    assert_eq!(threads.len(), 1);
    assert_eq!(threads[0].items.len(), 1);
    assert_eq!(threads[0].skipped, 4, "{report:?}");
    assert_eq!(report.refused_files, 2);
    // Refused files were set aside, the odd names left alone.
    assert!(dir.join("task-4.jsonl.bad").exists());
    assert!(dir.join("evil.jsonl").exists());
}

#[test]
fn an_oversized_file_is_set_aside_not_read() {
    let (_tmp, td) = dirs();
    let dir = td.path().to_path_buf();
    fsutil::create_private_dir_all(&dir).unwrap();
    let f = fs::File::create(dir.join("task-1.jsonl")).unwrap();
    f.set_len(TASK_MAX_BYTES + 1).unwrap();
    let (threads, report) = td.load();
    assert!(threads.is_empty());
    assert_eq!(report.refused_files, 1);
    assert!(dir.join("task-1.jsonl.bad").exists());
}

#[cfg(unix)]
#[test]
fn symlinks_are_refused_and_files_are_private() {
    use std::os::unix::fs::PermissionsExt;
    let tmp = tempfile::tempdir().unwrap();
    let outside = tmp.path().join("outside.jsonl");
    fs::write(&outside, b"secret").unwrap();
    let td = ThreadDir::new(&tmp.path().join("apprentice"));
    let h = Header::new(ThreadId::main(), "main", vec![], StartedBy::Operator);
    td.append(&h, &[], false).unwrap();
    let mode = |p: &Path| fs::metadata(p).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(td.path()), 0o700);
    assert_eq!(mode(&td.path().join("main.jsonl")), 0o600);
    // A task file that is a symlink to outside: never followed, read or written.
    std::os::unix::fs::symlink(&outside, td.path().join("task-1.jsonl")).unwrap();
    let t1 = Header::new(ThreadId::task(1).unwrap(), "t", vec![], StartedBy::Operator);
    assert!(td.append(&t1, &[], false).is_err());
    let (threads, report) = td.load();
    assert_eq!(threads.len(), 1);
    assert_eq!(report.refused_files, 1);
    assert_eq!(fs::read(&outside).unwrap(), b"secret");
    // A symlinked threads folder: nothing read, nothing written.
    let tmp2 = tempfile::tempdir().unwrap();
    let real = tmp2.path().join("real");
    fs::create_dir_all(&real).unwrap();
    fs::create_dir_all(tmp2.path().join("apprentice")).unwrap();
    std::os::unix::fs::symlink(&real, tmp2.path().join("apprentice").join(THREADS_DIR)).unwrap();
    let td2 = ThreadDir::new(&tmp2.path().join("apprentice"));
    assert!(td2.append(&h, &[], false).is_err());
    assert!(td2.load().1.refused_dir);
    assert_eq!(fs::read_dir(&real).unwrap().count(), 0);
}

/// QA-1958: a threads (or apprentice) folder swapped for a symlink after
/// HEXE used it is refused by every operation: the folder chain is opened
/// as descriptors with `O_NOFOLLOW`, files relative to them, never by path.
#[cfg(unix)]
#[test]
fn a_swapped_folder_is_never_followed() {
    let tmp = tempfile::tempdir().unwrap();
    let app = tmp.path().join("apprentice");
    let td = ThreadDir::new(&app);
    let h = Header::new(ThreadId::main(), "main", vec![], StartedBy::Operator);
    td.append(&h, &[], false).unwrap();
    let outside = tmp.path().join("outside");
    fs::create_dir_all(&outside).unwrap();
    fs::write(outside.join("main.jsonl"), b"precious\n").unwrap();
    // threads/ swapped for a symlink to elsewhere.
    fs::rename(td.path(), app.join("threads.old")).unwrap();
    std::os::unix::fs::symlink(&outside, td.path()).unwrap();
    let rec = Record::Exchange(exchange(1, RecordEnding::Done, "x"));
    assert!(td.append(&h, std::slice::from_ref(&rec), false).is_err());
    assert!(td.compact(&h).is_err());
    assert!(td.delete(&ThreadId::main()).is_err());
    assert!(td.archive_main("20261119-120000").is_err());
    assert!(td.load().1.refused_dir);
    assert_eq!(fs::read(outside.join("main.jsonl")).unwrap(), b"precious\n");
    assert_eq!(fs::read_dir(&outside).unwrap().count(), 1);
    // apprentice/ itself swapped.
    fs::remove_file(td.path()).unwrap();
    fs::rename(&app, tmp.path().join("apprentice.old")).unwrap();
    let elsewhere = tmp.path().join("elsewhere");
    fs::create_dir_all(elsewhere.join(THREADS_DIR)).unwrap();
    std::os::unix::fs::symlink(&elsewhere, &app).unwrap();
    assert!(td.append(&h, &[rec], false).is_err());
    assert!(td.load().1.refused_dir);
    assert_eq!(
        fs::read_dir(elsewhere.join(THREADS_DIR)).unwrap().count(),
        0
    );
}

/// QA-1952: a planted thread file that is a hard link to another file is
/// never appended through.
#[cfg(unix)]
#[test]
fn a_hard_linked_thread_file_is_not_written_through() {
    let tmp = tempfile::tempdir().unwrap();
    let victim = tmp.path().join("victim");
    fs::write(&victim, b"precious\n").unwrap();
    let td = ThreadDir::new(&tmp.path().join("apprentice"));
    fs::create_dir_all(td.path()).unwrap();
    fs::hard_link(&victim, td.path().join("main.jsonl")).unwrap();
    let h = Header::new(ThreadId::main(), "main", vec![], StartedBy::Operator);
    assert!(td.append(&h, &[], false).is_err());
    assert_eq!(fs::read(&victim).unwrap(), b"precious\n");
}

#[test]
fn compaction_keeps_the_newest_half_under_the_cap() {
    let (_tmp, td) = dirs();
    let h = Header::new(
        ThreadId::task(1).unwrap(),
        "big",
        vec![],
        StartedBy::Operator,
    );
    let prose = "p".repeat(100 * 1024);
    for id in 1..=30 {
        td.append(
            &h,
            &[Record::Exchange(exchange(id, RecordEnding::Done, &prose))],
            false,
        )
        .unwrap();
        let len = fs::metadata(td.path().join("task-1.jsonl")).unwrap().len();
        assert!(len <= TASK_MAX_BYTES, "{len}");
    }
    let (threads, _) = td.load();
    let ids: Vec<u64> = threads[0].items.iter().map(Item::id).collect();
    assert_eq!(*ids.last().unwrap(), 30, "the newest is kept");
    assert!(ids.len() < 30);
    // Ordered, oldest first.
    assert!(ids.windows(2).all(|w| w[0] < w[1]));
}

#[test]
fn delete_and_archive() {
    let (_tmp, td) = dirs();
    let h = Header::new(ThreadId::main(), "main", vec![], StartedBy::Operator);
    td.append(&h, &[], false).unwrap();
    let t = Header::new(ThreadId::task(2).unwrap(), "t", vec![], StartedBy::Operator);
    td.append(&t, &[], false).unwrap();
    td.delete(&t.id).unwrap();
    td.delete(&t.id).unwrap();
    let name = td.archive_main("20261119-140501").unwrap().unwrap();
    assert_eq!(name, "main-20261119-140501.jsonl");
    assert_eq!(td.load().0.len(), 0, "the archive is never loaded");
    assert!(td.archive_main("../../x").unwrap().is_none());
}

/// QA-1954: a forged exchange id near `u64::MAX` is skipped on load (a
/// session counts up from the largest id it finds and would saturate).
#[test]
fn forged_huge_exchange_ids_are_skipped() {
    let (_tmp, td) = dirs();
    let h = Header::new(ThreadId::main(), "main", vec![], StartedBy::Operator);
    fsutil::create_private_dir_all(td.path()).unwrap();
    let mut body = encode(&Record::Header(h)).unwrap();
    body.extend(
        encode(&Record::Exchange(exchange(
            u64::MAX,
            RecordEnding::Done,
            "x",
        )))
        .unwrap(),
    );
    body.extend(
        encode(&Record::Exchange(exchange(
            MAX_EXCHANGE_ID + 1,
            RecordEnding::Done,
            "y",
        )))
        .unwrap(),
    );
    body.extend(encode(&Record::Exchange(exchange(7, RecordEnding::Done, "ok"))).unwrap());
    fs::write(td.path().join("main.jsonl"), body).unwrap();
    let (threads, report) = td.load();
    assert_eq!(report.skipped_lines, 2);
    let ids: Vec<u64> = threads[0].items.iter().map(Item::id).collect();
    assert_eq!(ids, vec![7]);
}

#[test]
fn only_the_newest_task_files_load() {
    let (_tmp, td) = dirs();
    for n in 1..=(MAX_TASK_FILES as u32 + 3) {
        let h = Header::new(ThreadId::task(n).unwrap(), "t", vec![], StartedBy::Operator);
        td.append(&h, &[], false).unwrap();
    }
    let (threads, report) = td.load();
    assert_eq!(threads.len(), MAX_TASK_FILES);
    assert_eq!(report.extra_tasks, 3);
    assert_eq!(threads[0].header.id.task_number(), Some(4));
}

#[test]
fn fields_are_clamped_on_load() {
    let (_tmp, td) = dirs();
    let mut h = Header::new(ThreadId::main(), "main", vec![], StartedBy::Operator);
    h.title = "t".repeat(10_000);
    let mut e = exchange(1, RecordEnding::Done, "x");
    e.prompt = "q".repeat(100_000);
    e.tools = (0..100)
        .map(|_| ToolRecord {
            name: "n".into(),
            ok: true,
            capped: false,
            args: None,
        })
        .collect();
    fsutil::create_private_dir_all(td.path()).unwrap();
    let mut body = encode(&Record::Header(h)).unwrap();
    body.extend(encode(&Record::Exchange(e)).unwrap());
    fs::write(td.path().join("main.jsonl"), body).unwrap();
    let (threads, _) = td.load();
    assert!(threads[0].header.title.chars().count() <= MAX_NAME + 1);
    let Item::Exchange(e) = &threads[0].items[0] else {
        panic!()
    };
    assert!(e.prompt.len() <= MAX_PROMPT + 4);
    assert_eq!(e.tools.len(), MAX_TOOL_LINES);
}

mod props {
    use super::*;
    use proptest::prelude::*;

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(64))]
        #[test]
        fn decode_never_panics(bytes in proptest::collection::vec(any::<u8>(), 0..4096)) {
            let _ = decode(&bytes, &ThreadId::main());
            let _ = decode(&bytes, &ThreadId::task(1).unwrap());
        }
    }
}
