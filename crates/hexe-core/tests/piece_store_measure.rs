//! Tests of the piece-store measurement tool (`benches/piece_store.rs`,
//! PS1/PS2): the bench has its own `main` (`harness = false`), so its
//! logic is included here to be reached by `cargo test`.
//!
//! Covered: the synthetic corpus is deterministic and has the promised
//! mix; a database is measured without a byte, a timestamp or a sibling
//! file changing; foreign and unsupported files are refused; the layout
//! accounting on a known corpus; the search-equality assertion fires; and
//! nothing of a confidential input reaches the text or JSON output.

#![allow(clippy::unwrap_used, clippy::expect_used)]

// The command line uses a few helpers the tests do not.
#[allow(dead_code)]
#[path = "../benches/piece_store/mod.rs"]
mod tool;

use std::collections::BTreeMap;
use std::path::Path;
use std::time::SystemTime;

use hexe_core::pieces::{CutParams, PackParams};

use tool::corpus::{self, Exchange, Sharing, Source, Synthetic, RARE_MARKER};
use tool::load::{load_db, Corpus, Row};
use tool::measure::{self, HASH_KEY, MSG_CELL_COST, MSG_INDEX_COST, ROW_COST};
use tool::template::TemplateParams;
use tool::{confidential_needles, measure_corpus, report, Needle, Settings};

const BUDGET: u64 = 1 << 30;

/// A quick sweep: a small and a large setting, one timing run.
fn quick() -> Settings {
    Settings {
        avgs: vec![(64, 256), (1024, 4096)],
        pack: PackParams::default(),
        runs: 1,
        workers: 3,
        template_avg: Some((1024, 4096)),
        template_mins: vec![64],
        template_requests: vec![false],
    }
}

fn contains(hay: &[u8], needle: &[u8]) -> bool {
    hay.windows(needle.len()).any(|w| w == needle)
}

/// Every file of `dir`: its bytes and modification time.
fn snapshot(dir: &Path) -> BTreeMap<String, (Vec<u8>, SystemTime)> {
    std::fs::read_dir(dir)
        .unwrap()
        .map(|e| {
            let e = e.unwrap();
            let meta = e.metadata().unwrap();
            (
                e.file_name().to_string_lossy().into_owned(),
                (std::fs::read(e.path()).unwrap(), meta.modified().unwrap()),
            )
        })
        .collect()
}

#[test]
fn the_synthetic_corpus_is_deterministic() {
    let a: Vec<Exchange> = Synthetic::new(7, 600).collect();
    let b: Vec<Exchange> = Synthetic::new(7, 600).collect();
    assert_eq!(a.len(), 600);
    assert_eq!(a, b, "same seed, byte-identical corpus");
    let c: Vec<Exchange> = Synthetic::new(8, 600).collect();
    assert_ne!(a, c, "another seed, another corpus");
    // A prefix of a longer session is not required to match, but the
    // needles are stable for a seed.
    let mut one = Synthetic::new(7, 600);
    let mut two = Synthetic::new(7, 600);
    for _ in one.by_ref() {}
    for _ in two.by_ref() {}
    assert_eq!(one.needles(), two.needles());
    assert!(one.needles().len() >= 8);
}

#[test]
fn the_synthetic_corpus_has_the_promised_mix() {
    let all: Vec<Exchange> = Synthetic::new(corpus::DEFAULT_SEED, 2000).collect();
    let resp =
        |x: &Exchange, needle: &[u8]| x.response.as_deref().is_some_and(|r| contains(r, needle));
    let count = |f: &dyn Fn(&Exchange) -> bool| all.iter().filter(|x| f(x)).count();
    let hosts: std::collections::BTreeSet<&str> = all.iter().map(|x| x.host.as_str()).collect();
    assert_eq!(hosts.len(), 4);
    assert!(
        count(&|x| x.source == Source::Ritual) >= 200,
        "Ritual bursts"
    );
    assert!(
        count(&|x| x.source == Source::Scanner) >= 100,
        "scanner bursts"
    );
    assert!(count(&|x| x.response.is_none()) >= 10, "failed rows");
    assert!(count(&|x| resp(x, b"Content-Encoding: gzip\r\n")) >= 50);
    assert!(count(&|x| resp(x, b"\r\n\r\n\x89PNG")) >= 30);
    assert!(count(&|x| resp(x, b"\r\n\r\nwOF2")) >= 20);
    assert!(count(&|x| resp(x, b"HTTP/1.1 304 Not Modified\r\n")) >= 30);
    assert!(count(&|x| resp(x, b"<!doctype html>")) >= 400);
    assert!(count(&|x| resp(x, b"\"generated_at\":\"2026-01-01T")) >= 300);
    assert!(count(&|x| contains(&x.request, b"POST /login HTTP/1.1")) >= 100);
    // The rare token sits in exactly two messages.
    let marked =
        count(&|x| contains(&x.request, RARE_MARKER.as_bytes()) || resp(x, RARE_MARKER.as_bytes()));
    assert_eq!(marked, 2);
    // A static asset is fetched many times with the same body under
    // changing heads: at least 20 KiB, at least ten whole-message variants.
    let assets: Vec<&[u8]> = all
        .iter()
        .filter(|x| contains(&x.request, b"GET /static/app."))
        .filter_map(|x| x.response.as_deref())
        .filter(|r| r.len() > 20 * 1024)
        .collect();
    assert!(assets.len() >= 100);
    let bodies: std::collections::BTreeSet<&[u8]> = assets
        .iter()
        .map(|r| r.get(hexe_core::pieces::head_end(r)..).unwrap())
        .collect();
    let wholes: std::collections::BTreeSet<&[u8]> = assets.iter().copied().collect();
    assert!(bodies.len() <= 8, "{} distinct asset bodies", bodies.len());
    assert!(wholes.len() >= assets.len() - 1, "heads change per fetch");
    // Every message parses with a head (start line and blank line).
    for x in &all {
        assert!(x.request.starts_with(b"GET ") || x.request.starts_with(b"POST "));
        assert!(hexe_core::pieces::head_end(&x.request) <= x.request.len());
        assert!(contains(&x.request, b"\r\n\r\n"));
    }
    // Sizes: the default session is tens of MiB, not hundreds.
    let bytes: usize = all
        .iter()
        .map(|x| x.request.len() + x.response.as_ref().map_or(0, Vec::len))
        .sum();
    assert!(
        bytes > 8 << 20 && bytes < 60 << 20,
        "{bytes} bytes for 2000"
    );
}

#[test]
fn http_dates_are_right() {
    assert_eq!(
        corpus::dates(1_767_225_600),
        (
            "Thu, 01 Jan 2026 00:00:00 GMT".to_owned(),
            "2026-01-01T00:00:00Z".to_owned()
        )
    );
    assert_eq!(corpus::dates(0).0, "Thu, 01 Jan 1970 00:00:00 GMT");
    // A leap day.
    assert_eq!(
        corpus::dates(1_709_210_096).0,
        "Thu, 29 Feb 2024 12:34:56 GMT"
    );
}

#[test]
fn a_database_is_measured_without_being_touched() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("history.sqlite");
    let mut session = Synthetic::new(3, 300);
    assert_eq!(corpus::write_db(&path, session.by_ref()).unwrap(), 300);
    let before = snapshot(dir.path());
    assert_eq!(
        before.keys().collect::<Vec<_>>(),
        ["history.sqlite"],
        "the generated database is one file, no WAL left"
    );

    let corpus = load_db(&path, "test", false, BUDGET).unwrap();
    assert_eq!(corpus.rows.len(), 300);
    assert_eq!(corpus.schema, 9, "the store writes the piece layout (PS3)");
    assert!(corpus.warnings.is_empty(), "{:?}", corpus.warnings);
    let needles: Vec<Needle> = session
        .needles()
        .into_iter()
        .map(|(what, bytes)| Needle::open(&what, bytes))
        .collect();
    // Prototype databases go to a scratch directory, never beside the input.
    let scratch = tempfile::tempdir().unwrap();
    let r = measure_corpus(&corpus, &needles, &quick(), Some(scratch.path())).unwrap();
    assert_eq!(r.base.rows, 300);
    let files = r.files.as_ref().unwrap();
    let on_disk = std::fs::metadata(&path).unwrap().len();
    assert_eq!(files.input, Some(on_disk), "page_count * page_size");
    let blob_layout = files.blob_layout.unwrap();
    // The input is in the piece layout now (PS3): the rebuilt whole-message
    // layout is no longer a lower bound of it.
    assert!(blob_layout > 0);
    assert_eq!(files.prototypes.len(), 2);
    for &(raw, zstd) in &files.prototypes {
        assert!(
            zstd <= raw && raw < blob_layout,
            "{zstd} {raw} {blob_layout}"
        );
    }
    for n in &r.needles {
        // The store's query and both prototype files agreed with the
        // in-memory scan (or `measure_corpus` had failed).
        assert!(n.sql_full_time.is_some());
        assert_eq!(n.files.len(), 2);
    }
    assert_eq!(
        std::fs::read_dir(scratch.path()).unwrap().count(),
        0,
        "prototype files are removed again"
    );
    let text = report::text(&r);
    assert!(text.contains("search end to end (SQLite)"));
    assert!(text.contains("page cache is warm for both"));
    let json = report::to_json(&r);
    assert!(json["files"]["prototypes"][1]["pieces_zstd_file_bytes"].is_u64());
    assert!(json["needles"][0]["sqlite_full_scan_ms"].is_number());
    for l in &r.layouts {
        assert!(l.dirty.stored_bytes <= l.dirty.bytes);
        assert!(l.dirty.run_stored_bytes <= l.dirty.run_bytes);
        assert!(l.dirty.run_stored_bytes >= l.dirty.stored_bytes);
    }
    assert_eq!(r.layouts.len(), 2);
    assert_eq!(r.needles.len(), needles.len());
    // The searches agreed (or `measure_corpus` had failed); the absent
    // needle matched nothing, the common one nearly everything.
    let hits = |what: &str| {
        r.needles
            .iter()
            .find(|n| n.label.starts_with(what))
            .map(|n| n.hits)
            .unwrap()
    };
    assert_eq!(hits("absent"), 0);
    assert!(hits("common header token") >= 280);
    assert!(hits("rare token") == 2);
    assert!(hits("per-response token") == 1);
    assert!(hits("long, from a shared body") >= 1);
    for n in &r.needles {
        assert!(n.pieces.iter().all(|p| p.hits == n.hits));
    }
    // Pieces deduplicate what whole-message blobs cannot.
    let small = &r.layouts[0];
    assert!(small.raw.total() < r.base.current.total());
    assert!(small.zstd.total() < small.raw.total());
    assert!(small.shared_pieces > 0 && small.dedup_ratio > 1.5);
    assert!(small.dirty.runs >= small.dirty.pieces);
    assert!(!report::text(&r).is_empty());
    // The template-refined layout (PS4): one variant, cut with the second
    // setting, its file built and searched (and removed again, above).
    assert_eq!(r.templates.len(), 1);
    let t = &r.templates[0];
    assert_eq!(t.base, 1);
    assert!(t.file.is_some());
    assert_eq!(t.scans.len(), needles.len());
    assert_eq!(t.files.len(), needles.len());
    for (scan, n) in t.scans.iter().zip(&r.needles) {
        assert_eq!(scan.hits, n.hits);
    }
    let x = t.stats.template.as_ref().unwrap();
    assert!(x.messages_refined > 0 && x.reused.0 > 0, "{x:?}");
    assert!(text.contains("template refinement (PS4)"));
    assert!(json["templates"][0]["file_bytes"].is_u64());

    assert_eq!(snapshot(dir.path()), before, "bytes, mtimes and file list");
}

#[test]
fn a_database_with_a_live_wal_is_read_without_being_touched() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("history.sqlite");
    corpus::write_db(&path, Synthetic::new(4, 40)).unwrap();
    // Another process has the file open and has written since the last
    // checkpoint: a -wal and a -shm sit beside it.
    let writer = rusqlite::Connection::open(&path).unwrap();
    writer.execute_batch("CREATE TABLE zz_probe (x)").unwrap();
    let before = snapshot(dir.path());
    assert!(before.contains_key("history.sqlite-wal"));

    let corpus = load_db(&path, "test", true, BUDGET).unwrap();
    assert_eq!(corpus.rows.len(), 40);
    assert_eq!(corpus.warnings.len(), 1);
    assert!(corpus.warnings[0].contains("-wal"));
    measure_corpus(&corpus, &[], &quick(), None).unwrap();

    assert_eq!(snapshot(dir.path()), before);
    drop(writer);
}

#[test]
fn foreign_and_unsupported_files_are_refused_untouched() {
    let dir = tempfile::tempdir().unwrap();
    let make = |name: &str, app_id: i64, version: i64| {
        let path = dir.path().join(name);
        let conn = rusqlite::Connection::open(&path).unwrap();
        conn.execute_batch("CREATE TABLE t (x)").unwrap();
        conn.pragma_update(None, "application_id", app_id).unwrap();
        conn.pragma_update(None, "user_version", version).unwrap();
        path
    };
    let foreign = make("foreign.sqlite", 0x1234, 8);
    let old = make("old.sqlite", 0x6878_6869, 6);
    let new = make("new.sqlite", 0x6878_6869, 10);
    let text = dir.path().join("not-a-db.sqlite");
    std::fs::write(&text, b"this is not a database").unwrap();
    let before = snapshot(dir.path());

    let err = |p: &Path| load_db(p, "x", true, BUDGET).unwrap_err();
    assert!(err(&foreign).contains("not a hexe history database"));
    assert!(err(&old).contains("schema version 6 is not supported"));
    assert!(err(&new).contains("schema version 10 is not supported"));
    assert!(err(&text).contains("cannot"));
    assert!(err(&dir.path().join("missing.sqlite")).contains("does not exist"));
    // A path with URI metacharacters is a path, not a query string.
    let odd = dir.path().join("odd?mode=rwc&x=#1.sqlite");
    assert!(err(&odd).contains("does not exist"));

    assert_eq!(snapshot(dir.path()), before, "nothing created or changed");
}

/// A corpus made by hand: three rows over three distinct messages.
fn known_corpus() -> (Corpus, [Vec<u8>; 3]) {
    let a = b"GET /a HTTP/1.1\r\nHost: h.test\r\n\r\n".to_vec();
    let b = b"GET /b HTTP/1.1\r\nHost: h.test\r\n\r\n".to_vec();
    let mut r = b"HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\n\r\n".to_vec();
    for i in 0..60 {
        r.extend_from_slice(format!("line {i} of a plain text body\n").as_bytes());
    }
    let corpus = Corpus {
        label: "known".into(),
        blobs: vec![a.clone(), r.clone(), b.clone()],
        rows: vec![
            Row {
                id: 1,
                req: 0,
                resp: Some(1),
            },
            Row {
                id: 2,
                req: 0,
                resp: Some(1),
            },
            Row {
                id: 5,
                req: 2,
                resp: None,
            },
        ],
        schema: 8,
        ..Corpus::default()
    };
    (corpus, [a, r, b])
}

#[test]
fn layout_accounting_on_a_known_corpus() {
    let (corpus, [a, r, b]) = known_corpus();
    let (la, lr, lb) = (a.len() as u64, r.len() as u64, b.len() as u64);
    let head_r = 45u64;
    assert_eq!(hexe_core::pieces::head_end(&r) as u64, head_r);
    let base = measure::baseline(&corpus, &PackParams::default(), 1).unwrap();
    assert_eq!((base.rows, base.messages, base.blobs), (3, 5, 3));
    assert_eq!(base.logical_bytes, 2 * la + 2 * lr + lb);
    assert_eq!(base.current.heads, la + lb + head_r);
    assert_eq!(base.current.bodies, lr - head_r);
    assert_eq!(base.current.recipes, 5 * HASH_KEY);
    assert_eq!(
        base.current.overhead,
        3 * (HASH_KEY + ROW_COST) + 5 * (MSG_INDEX_COST + MSG_CELL_COST)
    );
    assert_eq!(base.head_index, 2 * la + 2 * head_r + lb);
    assert_eq!(base.text_bodies, (1, lr - head_r));
    assert_eq!(base.empty_bodies, 2);
    assert_eq!(base.binary_bodies, (0, 0));
    // The text response compresses; the two short requests stay raw.
    assert_eq!(base.blobs_zstd, 1);
    assert!(base.current_zstd.total() < base.current.total());
    assert_eq!(base.current_zstd.recipes, base.current.recipes);

    let params = CutParams::with_avgs(64, 256).unwrap();
    let pieced = measure::pieces(&corpus, &base, &params, &PackParams::default(), 1).unwrap();
    let s = &pieced.stats;
    // Head lines: a's three, b's start line (Host and the blank line are
    // shared), the response's two (its blank line is shared too).
    assert_eq!(s.head_pieces, 6);
    assert_eq!(s.unique_head_bytes, la + 17 + (head_r - 2));
    assert_eq!(s.raw.heads, s.unique_head_bytes);
    assert_eq!(s.raw.bodies, lr - head_r, "the body is stored once");
    assert_eq!(s.pieces, s.head_pieces + s.body_pieces);
    assert!(s.body_pieces >= 4);
    assert_eq!(s.unique_bytes, s.raw.heads + s.raw.bodies);
    // Only b's start line is referenced once.
    assert_eq!(s.shared_pieces, s.pieces - 1);
    assert_eq!(s.shared_bytes, s.unique_bytes - 17);
    assert_eq!(
        s.raw.overhead,
        s.pieces * (HASH_KEY + ROW_COST) + 5 * MSG_CELL_COST
    );
    // Recipes: runs of consecutive ids fold, so five messages cost far
    // less than five hashes.
    assert!(
        s.raw.recipes > 0 && s.raw.recipes < 5 * 8,
        "{}",
        s.raw.recipes
    );
    assert!((s.dedup_ratio - base.logical_bytes as f64 / s.unique_bytes as f64).abs() < 1e-9);
    assert_eq!(s.dirty, measure::Dirty::default());
    assert_eq!(s.zstd.recipes, s.raw.recipes);
    assert!(s.zstd.bodies <= s.raw.bodies);
}

#[test]
fn the_search_assertion_fires_on_a_difference() {
    let (corpus, _) = known_corpus();
    let base = measure::baseline(&corpus, &PackParams::default(), 1).unwrap();
    let params = CutParams::with_avgs(64, 256).unwrap();
    let pieced = measure::pieces(&corpus, &base, &params, &PackParams::default(), 1).unwrap();
    let needle = b"LINE 17 OF A PLAIN";
    let full = measure::full_scan(&corpus, needle, 1).unwrap();
    assert_eq!(full.ids, [1, 2]);
    let ok = measure::piece_scan(&pieced, needle, &full, 1, 2).unwrap();
    assert_eq!(ok.hits, 2);
    // A seam-crossing needle (head into body) agrees too.
    let seam = b"plain\r\n\r\nline 0";
    let full_seam = measure::full_scan(&corpus, seam, 1).unwrap();
    assert_eq!(full_seam.ids, [1, 2]);
    assert_eq!(
        measure::piece_scan(&pieced, seam, &full_seam, 1, 1)
            .unwrap()
            .hits,
        2
    );

    // Pretend the full scan had found another row, then one fewer.
    let mut more = full.clone();
    more.ids.push(5);
    let e = measure::piece_scan(&pieced, needle, &more, 1, 2).unwrap_err();
    assert!(e.contains("SEARCH MISMATCH"), "{e}");
    assert!(e.contains("full scan 3 rows, piece scan 2 rows"), "{e}");
    assert!(e.contains("only in the full scan: 1 (5)"), "{e}");
    assert!(
        !e.to_ascii_lowercase().contains("line 17"),
        "no needle text"
    );
    let mut fewer = full.clone();
    fewer.ids.pop();
    let e = measure::piece_scan(&pieced, needle, &fewer, 1, 2).unwrap_err();
    assert!(e.contains("only in the piece scan: 1 (2)"), "{e}");
    // Through the whole pipeline the error names the needle's label only.
    assert!(measure_corpus(
        &corpus,
        &[Needle::open("n", needle.to_vec())],
        &quick(),
        None
    )
    .is_ok());
}

#[test]
fn nothing_confidential_reaches_the_output() {
    let secret_host = "s3cr3t-client.example";
    let exchanges: Vec<Exchange> = (0..12)
        .map(|i| Exchange {
            source: Source::Proxy,
            https: true,
            host: secret_host.to_owned(),
            port: 443,
            started: 1_767_225_600 + i,
            request: format!(
                "GET /internal/payroll-{i}?token=hunter2hunter2 HTTP/1.1\r\nHost: {secret_host}\r\nCookie: sid=verysecretcookie{i}\r\n\r\n"
            )
            .into_bytes(),
            response: Some(
                format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\n\r\n<html><body>Salary of employee {i}: {}</body></html>",
                    "confidential-figure ".repeat(40)
                )
                .into_bytes(),
            ),
        })
        .collect();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("s3cr3t-engagement.sqlite");
    corpus::write_db(&path, exchanges.into_iter()).unwrap();

    let corpus = load_db(&path, "database 1", true, BUDGET).unwrap();
    assert!(corpus.confidential);
    let given = vec![b"hunter2".to_vec(), b"payroll".to_vec()];
    let needles = confidential_needles(&corpus, &given, 4096);
    assert!(needles.len() >= 6, "{} needles", needles.len());
    for (i, n) in needles.iter().enumerate() {
        assert!(
            n.label.starts_with(&format!("needle {} (", i + 1)),
            "{}",
            n.label
        );
    }
    // With a scratch directory (`--db-scratch`) the prototypes are built,
    // searched and removed: the output is as clean, the directory empty.
    let scratch = tempfile::tempdir().unwrap();
    let with = measure_corpus(&corpus, &needles, &quick(), Some(scratch.path())).unwrap();
    assert_eq!(with.files.as_ref().unwrap().prototypes.len(), 2);
    assert!(with.needles.iter().all(|n| n.files.len() == 2));
    assert_eq!(std::fs::read_dir(scratch.path()).unwrap().count(), 0);
    let r = measure_corpus(&corpus, &needles, &quick(), None).unwrap();
    assert_eq!(r.needles[0].hits, 12, "the given needle is searched");
    // Without a scratch directory nothing of the corpus is copied to disk:
    // the store's query is timed on the file itself, no prototype is built.
    let files = r.files.as_ref().unwrap();
    assert!(files.blob_layout.is_none() && files.prototypes.is_empty());
    assert!(r
        .needles
        .iter()
        // A file in the piece layout has no whole-message tables to scan.
        .all(|n| n.sql_full_time.is_none() && n.files.is_empty()));
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
    let text = [report::text(&r), report::text(&with)].concat();
    let json = [
        serde_json::to_string(&report::to_json(&r)).unwrap(),
        serde_json::to_string(&report::to_json(&with)).unwrap(),
    ]
    .concat();
    assert!(text.contains("search end to end (SQLite)") && text.contains("worker"));
    for out in [&text, &json] {
        let lower = out.to_ascii_lowercase();
        for forbidden in [
            "s3cr3t",
            "client.example",
            "hunter2",
            "payroll",
            "verysecret",
            "salary",
            "confidential-figure",
            "employee",
            "sid=",
            "/internal",
        ] {
            assert!(!lower.contains(forbidden), "output leaks {forbidden:?}");
        }
        // No sampled needle of any length worth the name appears either.
        for n in needles.iter().filter(|n| n.bytes.len() >= 16) {
            let sample = String::from_utf8_lossy(&n.bytes).to_ascii_lowercase();
            assert!(!lower.contains(&sample), "output leaks a sampled needle");
        }
    }
    assert!(text.contains("== database 1 =="));
    assert!(json.contains("\"needle 1 (given)\""));
}

#[test]
fn the_example_session_is_recorded_and_measured() {
    let exchanges = corpus::example_exchanges().unwrap();
    assert_eq!(exchanges.len(), 20);
    let needles: Vec<Needle> = corpus::example_needles(&exchanges)
        .into_iter()
        .map(|(what, bytes)| Needle::open(&what, bytes))
        .collect();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("example.sqlite");
    assert_eq!(corpus::write_db(&path, exchanges.into_iter()).unwrap(), 20);
    let corpus = load_db(&path, "example", false, BUDGET).unwrap();
    assert_eq!(corpus.rows.len(), 20);
    let r = measure_corpus(&corpus, &needles, &quick(), None).unwrap();
    assert_eq!(r.base.rows, 20);
    let rare = r
        .needles
        .iter()
        .find(|n| n.label.starts_with("rare"))
        .unwrap();
    assert_eq!(rare.hits, 1, "the stack trace of request #12");
}

#[test]
fn the_byte_budget_samples_the_first_rows() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("history.sqlite");
    corpus::write_db(&path, Synthetic::new(5, 200)).unwrap();
    let all = load_db(&path, "t", false, BUDGET).unwrap();
    let some = load_db(&path, "t", false, all.blob_bytes() / 4).unwrap();
    assert!(!some.rows.is_empty() && some.rows.len() < all.rows.len());
    assert!(some.blob_bytes() <= all.blob_bytes() / 4);
    assert_eq!(some.rows.len() as u64 + some.rows_skipped, 200);
    assert_eq!(some.rows[..], all.rows[..some.rows.len()]);
    assert!(some.warnings.iter().any(|w| w.contains("byte budget")));
    measure_corpus(&some, &[], &quick(), None).unwrap();
}

/// SHA-256 over every byte of a generated session, as hex.
fn corpus_digest(session: Synthetic) -> String {
    use sha2::{Digest, Sha256};
    let mut h = Sha256::new();
    for x in session {
        h.update(x.host.as_bytes());
        h.update(x.started.to_le_bytes());
        h.update(&x.request);
        h.update([u8::from(x.response.is_some())]);
        h.update(x.response.as_deref().unwrap_or_default());
    }
    h.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

#[test]
fn the_default_corpus_is_pinned() {
    // The high-sharing corpus must stay byte-identical for a seed, so
    // numbers measured on it stay comparable.
    assert_eq!(
        corpus_digest(Synthetic::new(corpus::DEFAULT_SEED, 600)),
        "6e1e527d913fc5df23c1d0ad8b0cd380bf2b6fd5c2734df92a933507bb5a389f"
    );
}

#[test]
fn the_prototype_file_scan_agrees_and_its_assertion_fires() {
    let (corpus, _) = known_corpus();
    let base = measure::baseline(&corpus, &PackParams::default(), 1).unwrap();
    let params = CutParams::with_avgs(64, 256).unwrap();
    let pieced = measure::pieces(&corpus, &base, &params, &PackParams::default(), 1).unwrap();
    let dir = tempfile::tempdir().unwrap();
    // A short needle, a seam-crossing one, and one long enough that seam
    // windows fetch pieces again (through the decoded-piece cache).
    let long = b"line 20 of a plain text body\nline 21 of a plain text body\nline 22 of a plain text body\nline 23";
    assert!(long.len() > hexe_core::pieces::search::PROBE_MAX);
    let needles: [&[u8]; 4] = [
        b"LINE 17 OF",
        b"plain\r\n\r\nline 0",
        long,
        b"absent-needle",
    ];
    for zstd in [false, true] {
        let proto = tool::sqlite::Prototype::build(&pieced, dir.path(), zstd).unwrap();
        assert!(proto.size > 0);
        for needle in needles {
            let full = measure::full_scan(&corpus, needle, 1).unwrap();
            for workers in [1, 4] {
                proto.scan(needle, &full, 2, workers).unwrap();
            }
            let mut wrong = full.clone();
            wrong.ids.push(5);
            let e = proto.scan(needle, &wrong, 1, 2).unwrap_err();
            assert!(
                e.contains("SEARCH MISMATCH (prototype file, avg 64/256"),
                "{e}"
            );
            assert!(e.contains("only in the full scan: 1 (5)"), "{e}");
        }
        drop(proto);
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
    }
    // The size of today's layout, rebuilt from the same rows.
    let blobs = tool::sqlite::blob_layout_size(&corpus, dir.path()).unwrap();
    assert!(blobs >= corpus.blob_bytes());
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
    // A hand-made corpus has no file: prototypes are measured, the store's
    // query is not.
    let n = Needle::open("n", b"plain".to_vec());
    let r = measure_corpus(&corpus, &[n], &quick(), Some(dir.path())).unwrap();
    let files = r.files.as_ref().unwrap();
    assert_eq!((files.input, files.prototypes.len()), (None, 2));
    assert!(r.needles[0].sql_full_time.is_none());
    assert!(report::text(&r).contains("not a database file"));
}

#[test]
fn the_low_sharing_corpus_is_deterministic_and_repeats_less() {
    let low = |seed| Synthetic::with_sharing(seed, 1500, Sharing::Low);
    let a: Vec<Exchange> = low(7).collect();
    assert_eq!(a.len(), 1500);
    assert_eq!(corpus_digest(low(7)), corpus_digest(low(7)));
    assert_ne!(corpus_digest(low(7)), corpus_digest(low(8)));
    assert_ne!(
        corpus_digest(low(7)),
        corpus_digest(Synthetic::new(7, 1500)),
        "low sharing is another corpus"
    );
    // Explicit high sharing is the default corpus.
    assert_eq!(
        corpus_digest(Synthetic::with_sharing(7, 300, Sharing::High)),
        corpus_digest(Synthetic::new(7, 300))
    );
    let high: Vec<Exchange> = Synthetic::new(7, 1500).collect();
    // Bodies of whole static-asset responses, by how often each is served.
    let uses = |all: &[Exchange]| -> Vec<usize> {
        let mut by_body: BTreeMap<Vec<u8>, usize> = BTreeMap::new();
        for r in all
            .iter()
            .filter(|x| contains(&x.request, b"GET /static/"))
            .filter_map(|x| x.response.as_deref())
            .filter(|r| r.len() > 16 * 1024)
        {
            let body = r.get(hexe_core::pieces::head_end(r)..).unwrap().to_vec();
            *by_body.entry(body).or_default() += 1;
        }
        by_body.into_values().collect()
    };
    let (low_uses, high_uses) = (uses(&a), uses(&high));
    assert!(high_uses.len() <= 8 && high_uses.iter().all(|&n| n >= 10));
    assert!(low_uses.len() >= 80, "{} distinct assets", low_uses.len());
    let few = low_uses.iter().filter(|&&n| n <= 3).count();
    assert!(
        few * 10 >= low_uses.len() * 8,
        "most assets are met 1-3 times"
    );
    // Page layouts: the first kilobyte of an HTML body is layout.
    let layouts = |all: &[Exchange]| -> usize {
        all.iter()
            .filter_map(|x| x.response.as_deref())
            .filter_map(|r| {
                let body = r.get(hexe_core::pieces::head_end(r)..)?;
                body.starts_with(b"<!doctype html>")
                    .then(|| body.get(..1024))?
            })
            .collect::<std::collections::BTreeSet<_>>()
            .len()
    };
    assert_eq!(layouts(&high), 2);
    assert!(layouts(&a) >= 60, "{} layouts", layouts(&a));
    // Shorter bursts, the same kinds of traffic.
    let ritual = |all: &[Exchange]| all.iter().filter(|x| x.source == Source::Ritual).count();
    assert!(ritual(&a) >= 8 && ritual(&a) * 3 < ritual(&high));
    assert!(a.iter().any(|x| x.source == Source::Scanner));
    assert!(a.iter().any(|x| x.response.is_none()));
    // The needles still exist, the long one from a body that was served.
    let mut session = low(7);
    for _ in session.by_ref() {}
    let needles = session.needles();
    let long = needles.iter().find(|n| n.0.starts_with("long")).unwrap();
    assert_eq!(long.1.len(), 6000);
    assert!(a
        .iter()
        .any(|x| x.response.as_deref().is_some_and(|r| contains(r, &long.1))));
}

/// A corpus of `bodies` as responses of one endpoint, each to its own
/// request (`GET /page?n=<i>`).
fn endpoint_corpus(bodies: &[Vec<u8>]) -> Corpus {
    let mut blobs = Vec::new();
    let mut rows = Vec::new();
    for (i, body) in bodies.iter().enumerate() {
        let req = format!("GET /page?n={i} HTTP/1.1\r\nHost: h.test\r\n\r\n").into_bytes();
        let mut resp = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\n\r\n",
            body.len()
        )
        .into_bytes();
        resp.extend_from_slice(body);
        blobs.push(req);
        blobs.push(resp);
        rows.push(Row {
            id: i as i64 + 1,
            req: 2 * i as u32,
            resp: Some(2 * i as u32 + 1),
        });
    }
    Corpus {
        label: "endpoint".into(),
        blobs,
        rows,
        schema: 9,
        ..Corpus::default()
    }
}

/// A page: `len` bytes of seeded text with `token` in the middle.
fn page(seed: u64, len: usize, token: &str) -> Vec<u8> {
    let mut rng = corpus::Rng::new(seed);
    let words = [
        "alpha ", "beta ", "gamma ", "delta ", "<p>", "</p>\n", "copper ",
    ];
    let mut word = |out: &mut Vec<u8>| {
        out.extend_from_slice(words[rng.below(words.len() as u64) as usize].as_bytes());
    };
    let mut out = Vec::new();
    while out.len() < len {
        word(&mut out);
    }
    let mid = len / 2;
    out.splice(mid..mid, token.bytes());
    out
}

#[test]
fn the_endpoint_ignores_query_fragment_and_case_of_the_host() {
    use tool::template::endpoint_key;
    let a = endpoint_key(b"GET /p/1?x=1 HTTP/1.1\r\nHost: A.test\r\n\r\n");
    let b = endpoint_key(b"GET /p/1?y=2 HTTP/1.1\r\nhost: a.test\r\n\r\n");
    let c = endpoint_key(b"GET http://a.test/p/1#f HTTP/1.1\r\n\r\n");
    let post = endpoint_key(b"POST /p/1 HTTP/1.1\r\nHost: a.test\r\n\r\n");
    let other = endpoint_key(b"GET /p/2 HTTP/1.1\r\nHost: a.test\r\n\r\n");
    assert!(a.is_some());
    assert_eq!(a, b);
    assert_eq!(a, c);
    assert_ne!(a, post);
    assert_ne!(a, other);
    assert_eq!(endpoint_key(b""), None);
    assert_eq!(endpoint_key(b"\r\n\r\n"), None);
}

#[test]
fn template_refinement_without_a_template_is_layout_four() {
    let corpus = {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("history.sqlite");
        corpus::write_db(&path, Synthetic::new(11, 200)).unwrap();
        load_db(&path, "test", false, BUDGET).unwrap()
    };
    let pack = PackParams::default();
    let base = measure::baseline(&corpus, &pack, 1).unwrap();
    let params = CutParams::with_avgs(1024, 4096).unwrap();
    let plain = measure::pieces(&corpus, &base, &params, &pack, 1).unwrap();
    let rows = tool::template::pieces(&corpus, &base, &params, &pack, 1, None).unwrap();
    let (a, b) = (&plain.stats, &rows.stats);
    assert_eq!(
        (a.pieces, a.body_pieces, a.raw, a.zstd, a.dirty),
        (b.pieces, b.body_pieces, b.raw, b.zstd, b.dirty),
        "cutting in row order changes nothing by itself"
    );
    assert!(b.template.is_none());
}

#[test]
fn template_refinement_shares_the_unchanged_prefix_and_suffix() {
    // Ten responses of one endpoint: the same 12 KiB page around a token
    // that changes every time.
    let bodies: Vec<Vec<u8>> = (0..10)
        .map(|i| page(5, 12 * 1024, &format!("<i>token-{i:04}-{}</i>", i * 7919)))
        .collect();
    let corpus = endpoint_corpus(&bodies);
    let pack = PackParams::default();
    let base = measure::baseline(&corpus, &pack, 1).unwrap();
    let params = CutParams::with_avgs(4096, 16384).unwrap();
    let plain = measure::pieces(&corpus, &base, &params, &pack, 1).unwrap();
    let t = TemplateParams {
        min_split: 64,
        requests: false,
    };
    // `finish` reassembles every message byte for byte (or fails).
    let refined = tool::template::pieces(&corpus, &base, &params, &pack, 1, Some(t)).unwrap();
    let x = refined.stats.template.clone().unwrap();
    assert_eq!(x.messages_refined, 9, "{x:?}");
    assert!(x.reused.0 >= 8, "{x:?}");
    assert!(
        refined.stats.raw.bodies * 2 < plain.stats.raw.bodies,
        "{} against {}",
        refined.stats.raw.bodies,
        plain.stats.raw.bodies
    );
    assert!(x.middle_bytes < 9 * 64, "{x:?}");
    // Search is unchanged: a needle spanning the token and its neighbours,
    // one inside a reused piece, one in a middle (another case), one absent.
    let token = b"<i>token-0003-23757</i>";
    let at = bodies[3]
        .windows(token.len())
        .position(|w| w == token)
        .unwrap();
    let seam = bodies[3][at - 40..at + token.len() + 40].to_vec();
    let needles = [
        seam,
        bodies[3][100..180].to_vec(),
        b"TOKEN-0007".to_vec(),
        b"absent!".to_vec(),
    ];
    for needle in needles {
        let full = measure::full_scan(&corpus, &needle, 1).unwrap();
        let hits = measure::piece_scan(&refined, &needle, &full, 1, 2)
            .unwrap()
            .hits;
        assert_eq!(hits, full.ids.len() as u64);
    }
    let full = measure::full_scan(&corpus, b"token-0003", 1).unwrap();
    assert_eq!(full.ids, [4]);
}

proptest::proptest! {
    #![proptest_config(proptest::prelude::ProptestConfig::with_cases(24))]

    /// Refinement reassembles every message byte for byte (`finish`
    /// checks) and finds the same rows as the full scan, for arbitrary
    /// edits of a shared body.
    #[test]
    fn template_refinement_is_byte_exact(
        seed in 0u64..1000,
        edits in proptest::collection::vec(
            (
                0usize..9000,
                proptest::collection::vec(proptest::prelude::any::<u8>(), 0..40),
                0usize..40,
            ),
            1..8,
        ),
        min_split in proptest::sample::select(vec![1usize, 32, 256]),
    ) {
        let mut bodies = vec![page(seed, 9000, "")];
        for (at, insert, remove) in &edits {
            let mut b = bodies.last().unwrap().clone();
            let at = (*at).min(b.len());
            let end = (at + remove).min(b.len());
            b.splice(at..end, insert.iter().copied());
            bodies.push(b);
        }
        let corpus = endpoint_corpus(&bodies);
        let pack = PackParams::default();
        let base = measure::baseline(&corpus, &pack, 1).unwrap();
        let params = CutParams::with_avgs(512, 2048).unwrap();
        let t = TemplateParams { min_split, requests: true };
        let refined =
            tool::template::pieces(&corpus, &base, &params, &pack, 1, Some(t)).unwrap();
        let needle = bodies.last().unwrap()[100..140].to_vec();
        let full = measure::full_scan(&corpus, &needle, 1).unwrap();
        let hits = measure::piece_scan(&refined, &needle, &full, 1, 1).unwrap().hits;
        proptest::prop_assert_eq!(hits, full.ids.len() as u64);
    }
}
