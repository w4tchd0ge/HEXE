//! Piece-store measurement tool (PS1/PS2): what would history cost, and how
//! fast would it read and search, if each message were a recipe of shared
//! pieces instead of one blob?
//!
//! For every input it measures four layouts (today's blobs; blobs + zstd;
//! pieces; pieces + zstd) over a sweep of piece sizes, the time to
//! reassemble every message, and for a set of needles the full scan
//! against the piece scan, **asserting that both return the same rows**
//! (exit status 1 and a loud message when they do not). The size model and
//! the definition of "dirty pieces" are in `piece_store/measure.rs` and are
//! printed with the numbers.
//!
//! PS4 adds a fifth layout, **pieces + zstd + template**
//! (`piece_store/template.rs`): at the chosen piece sizes, new body pieces
//! are split at the difference from the endpoint's previous message, swept
//! over the smallest split piece, with the same size breakdown, reassembly
//! time and asserted search equality, compared with layout 4.
//!
//! Inputs:
//!
//! - `--synthetic`: a seeded, deterministic imitation of a pentest session
//!   (`piece_store/corpus.rs`), written into a temporary history database
//!   through the real store;
//! - `--example`: the example project's demo-shop session, played against
//!   the demo shop on loopback and recorded the same way;
//! - `--db FILE` (and `HEXE_BENCH_DB`): an existing `history.sqlite`,
//!   opened **strictly read-only** (`mode=ro&immutable=1`, no migration).
//!   Such a file may hold real traffic: only counts, sizes, ratios and
//!   timings are printed; needles are sampled from its own bytes and shown
//!   by number and length only. Nothing of it is copied to disk unless
//!   `--db-scratch` allows the prototype piece databases of the end-to-end
//!   section to be built from it in the temporary directory.
//!
//! The "search end to end (SQLite)" section times the store's body-search
//! query on the input file and the piece scan from prototype piece
//! databases (`piece_store/sqlite.rs`). `--sharing low` makes the synthetic
//! session repeat far less (a check that a piece size does not depend on a
//! friendly corpus).
//!
//! ```text
//! cargo bench -p hexe-core --bench piece_store -- [--db FILE]... [--db-scratch]
//!     [--synthetic [--seed N] [--scale N] [--sharing high|low]] [--example]
//!     [--needle TEXT]...
//!     [--avg 256,512,1024,2048,4096] [--avg-binary N[,N...]] [--min-len N]
//!     [--min-gain PCT] [--runs N] [--max-bytes N] [--json FILE]
//!     [--template-avg TEXT,BINARY | --no-template] [--template-min 32,64,...]
//!     [--template-requests off|on|both]
//! ```
//!
//! With no input flag: `--synthetic --example`. Temporary databases live in
//! a temporary directory that is removed at exit.

// The tests (`tests/piece_store_measure.rs`) use a few helpers the command
// line does not.
#[allow(dead_code)]
#[path = "piece_store/mod.rs"]
mod tool;

use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Instant;

use tool::corpus::{self, Sharing, Synthetic};
use tool::load::{load_db, Corpus};
use tool::{report, InputReport, Needle, Res, Settings};

/// The parsed command line.
#[derive(Debug)]
struct Args {
    dbs: Vec<PathBuf>,
    synthetic: bool,
    example: bool,
    seed: u64,
    exchanges: usize,
    sharing: Sharing,
    db_scratch: bool,
    needles: Vec<Vec<u8>>,
    settings: Settings,
    max_bytes: u64,
    json: Option<PathBuf>,
}

const USAGE: &str = "usage: cargo bench -p hexe-core --bench piece_store -- [--db FILE]... \
[--db-scratch] [--synthetic [--seed N] [--scale N] [--sharing high|low]] [--example] \
[--needle TEXT]... [--avg 256,512,1024,2048,4096] [--avg-binary N[,N...]] [--min-len N] \
[--min-gain PCT] [--runs N] [--workers N] [--max-bytes N] [--json FILE] \
[--template-avg TEXT,BINARY | --no-template] [--template-min N[,N...]] [--template-requests off|on|both]";

fn number<T: std::str::FromStr>(flag: &str, value: Option<String>) -> Res<T> {
    let value = value.ok_or_else(|| format!("{flag} needs a value"))?;
    value
        .parse()
        .map_err(|_| format!("{flag}: not a number in range"))
}

fn list(flag: &str, value: Option<String>) -> Res<Vec<usize>> {
    let value = value.ok_or_else(|| format!("{flag} needs a value"))?;
    value
        .split(',')
        .map(|v| {
            v.trim()
                .parse()
                .map_err(|_| format!("{flag}: not a list of numbers"))
        })
        .collect()
}

fn parse_args() -> Res<Option<Args>> {
    let mut args = Args {
        dbs: Vec::new(),
        synthetic: false,
        example: false,
        seed: corpus::DEFAULT_SEED,
        exchanges: corpus::DEFAULT_EXCHANGES,
        sharing: Sharing::High,
        db_scratch: false,
        needles: Vec::new(),
        settings: Settings::default(),
        max_bytes: tool::DEFAULT_MAX_BYTES,
        json: None,
    };
    let mut avgs: Option<Vec<usize>> = None;
    let mut binary: Option<Vec<usize>> = None;
    let mut it = std::env::args().skip(1);
    while let Some(flag) = it.next() {
        match flag.as_str() {
            // `cargo bench` passes this to every bench binary.
            "--bench" => {}
            "--help" | "-h" => return Ok(None),
            "--db" => args
                .dbs
                .push(PathBuf::from(it.next().ok_or("--db needs a file")?)),
            "--synthetic" => args.synthetic = true,
            "--db-scratch" => args.db_scratch = true,
            "--sharing" => {
                args.sharing = match it.next().as_deref() {
                    Some("high") => Sharing::High,
                    Some("low") => Sharing::Low,
                    _ => return Err("--sharing takes high or low".to_owned()),
                }
            }
            "--example" => args.example = true,
            "--seed" => args.seed = number(&flag, it.next())?,
            "--scale" => {
                let scale: usize = number(&flag, it.next())?;
                args.exchanges = corpus::DEFAULT_EXCHANGES.saturating_mul(scale.max(1));
            }
            "--exchanges" => args.exchanges = number(&flag, it.next())?,
            "--needle" => args
                .needles
                .push(it.next().ok_or("--needle needs a text")?.into_bytes()),
            "--avg" => avgs = Some(list(&flag, it.next())?),
            "--avg-binary" => binary = Some(list(&flag, it.next())?),
            "--min-len" => args.settings.pack.min_len = number(&flag, it.next())?,
            "--min-gain" => args.settings.pack.min_gain_pct = number(&flag, it.next())?,
            "--runs" => args.settings.runs = number::<usize>(&flag, it.next())?.max(1),
            "--workers" => {
                args.settings.workers = number::<usize>(&flag, it.next())?.clamp(1, 64);
            }
            "--template-min" => args.settings.template_mins = list(&flag, it.next())?,
            "--template-requests" => {
                args.settings.template_requests = match it.next().as_deref() {
                    Some("off") => vec![false],
                    Some("on") => vec![true],
                    Some("both") => vec![false, true],
                    _ => return Err("--template-requests takes off, on or both".to_owned()),
                }
            }
            "--template-avg" => {
                args.settings.template_avg = match list(&flag, it.next())?.as_slice() {
                    [text, binary] => Some((*text, *binary)),
                    _ => return Err("--template-avg takes TEXT,BINARY".to_owned()),
                }
            }
            "--no-template" => args.settings.template_avg = None,
            "--max-bytes" => args.max_bytes = number(&flag, it.next())?,
            "--json" => args.json = Some(PathBuf::from(it.next().ok_or("--json needs a file")?)),
            other => return Err(format!("unknown option {other}")),
        }
    }
    let avgs = avgs.unwrap_or_else(|| tool::DEFAULT_AVGS.to_vec());
    args.settings.avgs = match binary {
        None => avgs
            .iter()
            .map(|&a| (a, tool::default_binary_avg(a)))
            .collect(),
        Some(b) if b.len() == 1 => avgs
            .iter()
            .map(|&a| (a, b.first().copied().unwrap_or(a)))
            .collect(),
        Some(b) if b.len() == avgs.len() => avgs.iter().copied().zip(b).collect(),
        Some(_) => return Err("--avg-binary takes one value or as many as --avg".to_owned()),
    };
    for &(text, bin) in &args.settings.avgs {
        hexe_core::pieces::CutParams::with_avgs(text, bin).map_err(|e| e.to_string())?;
    }
    if let Some(db) = std::env::var_os("HEXE_BENCH_DB").map(PathBuf::from) {
        if db.is_file() {
            args.dbs.push(db);
        } else if !db.as_os_str().is_empty() {
            // Never silently measure something else instead.
            return Err("HEXE_BENCH_DB is set but names no file".to_owned());
        }
    }
    if !args.synthetic && !args.example && args.dbs.is_empty() {
        args.synthetic = true;
        args.example = true;
    }
    Ok(Some(args))
}

/// The needles of a generated (not confidential) corpus: its fixed list,
/// then the user's.
fn open_needles(fixed: Vec<(String, Vec<u8>)>, given: &[Vec<u8>]) -> Vec<Needle> {
    fixed
        .into_iter()
        .map(|(what, bytes)| Needle::open(&what, bytes))
        .chain(given.iter().map(|g| Needle::open("given", g.clone())))
        .collect()
}

/// Generates the synthetic session into a temporary database and loads it
/// back through the read-only reader.
fn synthetic_input(args: &Args, dir: &Path) -> Res<(Corpus, Vec<Needle>)> {
    let path = dir.join("synthetic-history.sqlite");
    let mut session = Synthetic::with_sharing(args.seed, args.exchanges, args.sharing);
    let rows = corpus::write_db(&path, session.by_ref())?;
    let sharing = match args.sharing {
        Sharing::High => "high",
        Sharing::Low => "low",
    };
    let label = format!(
        "synthetic session (seed {:#x}, {rows} exchanges, {sharing} sharing)",
        args.seed
    );
    let corpus = load_db(&path, &label, false, args.max_bytes)?;
    Ok((corpus, open_needles(session.needles(), &args.needles)))
}

/// Plays the example session into a temporary database and loads it back.
fn example_input(args: &Args, dir: &Path) -> Res<(Corpus, Vec<Needle>)> {
    let path = dir.join("example-history.sqlite");
    let exchanges = corpus::example_exchanges()?;
    let needles = open_needles(corpus::example_needles(&exchanges), &args.needles);
    let rows = corpus::write_db(&path, exchanges.into_iter())?;
    let label = format!("example project (demo shop session, {rows} exchanges)");
    Ok((load_db(&path, &label, false, args.max_bytes)?, needles))
}

/// Loads a database the user named: confidential.
fn db_input(args: &Args, path: &Path, number: usize) -> Res<(Corpus, Vec<Needle>)> {
    let label = format!("database {number} (confidential: counts, sizes and timings only)");
    let corpus = load_db(path, &label, true, args.max_bytes)?;
    let longest = args.settings.avgs.iter().map(|a| a.0).max().unwrap_or(4096);
    let needles = tool::confidential_needles(&corpus, &args.needles, longest);
    Ok((corpus, needles))
}

/// Makes one input's corpus and needles when its turn comes.
type Loader<'a> = Box<dyn FnOnce() -> Res<(Corpus, Vec<Needle>)> + 'a>;

fn run(args: &Args) -> Res<bool> {
    let dir = tempfile::tempdir().map_err(|e| format!("temporary directory: {e}"))?;
    // Prototype databases are built (and removed again) here, never beside
    // an input.
    let scratch = dir.path().join("scratch");
    std::fs::create_dir(&scratch).map_err(|e| format!("scratch directory: {e}"))?;
    let mut inputs: Vec<(String, Loader<'_>)> = Vec::new();
    if args.synthetic {
        inputs.push((
            "synthetic session".into(),
            Box::new(|| synthetic_input(args, dir.path())),
        ));
    }
    if args.example {
        inputs.push((
            "example project".into(),
            Box::new(|| example_input(args, dir.path())),
        ));
    }
    for (i, db) in args.dbs.iter().enumerate() {
        inputs.push((
            format!("database {}", i + 1),
            Box::new(move || db_input(args, db, i + 1)),
        ));
    }

    println!("{}\n", report::model_text());
    let mut ok = true;
    let mut documents = Vec::new();
    for (name, load) in inputs {
        let started = Instant::now();
        let measured: Res<InputReport> = load().and_then(|(corpus, needles)| {
            // A database the user named may hold real traffic: its pieces
            // are copied into the scratch directory only when asked.
            let allowed = !corpus.confidential || args.db_scratch;
            let scratch = allowed.then_some(scratch.as_path());
            tool::measure_corpus(&corpus, &needles, &args.settings, scratch)
        });
        match measured {
            Ok(r) => {
                println!("{}", report::text(&r));
                println!(
                    "  ({name}: measured in {:.1} s)\n",
                    started.elapsed().as_secs_f64()
                );
                documents.push(report::to_json(&r));
            }
            Err(e) => {
                ok = false;
                eprintln!("\n!!! {name}: FAILED: {e}\n");
            }
        }
    }
    if let Some(path) = &args.json {
        let doc = serde_json::json!({ "inputs": documents, "ok": ok });
        let text = serde_json::to_string_pretty(&doc).map_err(|e| format!("JSON: {e}"))?;
        std::fs::write(path, text + "\n").map_err(|e| format!("cannot write --json file: {e}"))?;
    }
    Ok(ok)
}

fn main() -> ExitCode {
    let started = Instant::now();
    let args = match parse_args() {
        Ok(Some(args)) => args,
        Ok(None) => {
            println!("{USAGE}");
            return ExitCode::SUCCESS;
        }
        Err(e) => {
            eprintln!("piece_store: {e}\n{USAGE}");
            return ExitCode::from(2);
        }
    };
    match run(&args) {
        Ok(true) => {
            println!("total wall time {:.1} s", started.elapsed().as_secs_f64());
            ExitCode::SUCCESS
        }
        Ok(false) => {
            eprintln!("piece_store: at least one input FAILED (see above)");
            ExitCode::FAILURE
        }
        Err(e) => {
            eprintln!("piece_store: {e}");
            ExitCode::FAILURE
        }
    }
}
