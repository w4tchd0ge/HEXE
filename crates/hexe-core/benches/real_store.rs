//! Real-store measurements of the piece store (PS3, design doc §10.2):
//! the real `HistoryStore` on files built from the synthetic session of
//! the `piece_store` tool (`piece_store/corpus.rs`).
//!
//! ```text
//! cargo bench -p hexe-core --bench real_store -- write FILE [SESSION]
//! cargo bench -p hexe-core --bench real_store -- search FILE [SESSION] [--runs N] [--warm]
//! cargo bench -p hexe-core --bench real_store -- migrate V8FILE WORKDIR [SESSION] [--runs N]
//! cargo bench -p hexe-core --bench real_store -- burst FILE [SESSION]
//!     SESSION: [--sharing high|low] [--seed N] [--exchanges N]
//! ```
//!
//! - `write`: the session written through the store into a new file, as
//!   the tool's corpus writer does (WAL folded in).
//! - `search`: `HistoryQuery` text searches for the tool's needles, body
//!   and head-only, all matches and one page; median of `--runs` (3), each
//!   run on a freshly opened store. Prints hit counts and an id checksum so
//!   two builds' answers can be compared. `--warm`: each fresh store first
//!   answers one head-only query for a needle no case uses, so what a store
//!   builds once (the head map) is not in the timed query.
//! - `migrate`: a copy of a v8 file opened with `open_with_progress`,
//!   `--runs` times: time per phase, sizes before and after, the backup's
//!   size. The last migrated copy stays in WORKDIR for `search`.
//! - `burst`: the session inserted in batches of 256 with the packer held
//!   back; the file's size after the burst, after `pack_pending` and after
//!   `VACUUM`.
//!
//! `write` and `search` use only API the store had before PS3, so this
//! file (with `real_store/v9.rs` stubbed out) builds on the commit before
//! PS3 and times the old layout with the old code. Load average is printed
//! next to every timing; the machine may be shared.

#[path = "real_store/common.rs"]
mod common;
#[allow(dead_code)]
#[path = "piece_store/corpus.rs"]
mod corpus;
#[path = "real_store/v9.rs"]
mod v9;

use std::path::PathBuf;
use std::process::ExitCode;

use common::Session;
use corpus::Sharing;

/// A tool error, as text for the terminal.
type Res<T> = Result<T, String>;

const USAGE: &str = "usage: cargo bench -p hexe-core --bench real_store -- \
(write FILE | search FILE | migrate V8FILE WORKDIR | burst FILE) \
[--sharing high|low] [--seed N] [--exchanges N] [--runs N] [--warm]";

/// How a sharing level is printed.
fn sharing_name(s: Sharing) -> &'static str {
    match s {
        Sharing::High => "sharing high",
        Sharing::Low => "sharing low",
    }
}

fn number<T: std::str::FromStr>(flag: &str, value: Option<String>) -> Res<T> {
    value
        .and_then(|v| v.parse().ok())
        .ok_or_else(|| format!("{flag} needs a number\n{USAGE}"))
}

fn run() -> Res<()> {
    let mut args = std::env::args().skip(1).filter(|a| a != "--bench");
    let command = args.next().ok_or(USAGE)?;
    let mut paths: Vec<PathBuf> = Vec::new();
    let mut session = Session {
        seed: corpus::DEFAULT_SEED,
        exchanges: corpus::DEFAULT_EXCHANGES,
        sharing: Sharing::High,
    };
    let mut runs = 3usize;
    let mut warm = false;
    while let Some(a) = args.next() {
        match a.as_str() {
            "--sharing" => {
                session.sharing = match args.next().as_deref() {
                    Some("high") => Sharing::High,
                    Some("low") => Sharing::Low,
                    _ => return Err(format!("--sharing is high or low\n{USAGE}")),
                }
            }
            "--seed" => session.seed = number("--seed", args.next())?,
            "--exchanges" => session.exchanges = number("--exchanges", args.next())?,
            "--runs" => runs = number("--runs", args.next())?,
            "--warm" => warm = true,
            flag if flag.starts_with("--") => return Err(format!("unknown flag {flag}\n{USAGE}")),
            path => paths.push(PathBuf::from(path)),
        }
    }
    match (command.as_str(), paths.as_slice()) {
        ("write", [file]) => {
            let rows = corpus::write_db(file, session.generate())?;
            println!(
                "wrote {rows} rows · {} · schema v{} · {} bytes",
                sharing_name(session.sharing),
                common::schema_version(file)?,
                common::file_bytes(file)
            );
            Ok(())
        }
        ("search", [file]) => common::search_report(file, &session, runs, warm),
        ("migrate", [v8, work]) => v9::migrate(v8, work, runs).map(drop),
        ("burst", [file]) => v9::burst(file, &session),
        _ => Err(USAGE.to_owned()),
    }
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}
