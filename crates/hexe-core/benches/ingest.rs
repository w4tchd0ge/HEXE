//! Ingest benchmark: the path a proxy exchange takes into the history store
//! (`docs/arch/entity-graph-ecs.md` §13).
//!
//! Three cases, each on a fresh temporary database file:
//!
//! - `single`: 2,000 `HistoryStore::insert` calls of one exchange each;
//! - `batch256`: 40 inserts of 256 exchanges (the recorder's batch size);
//! - `observer`: `InsertObserver::observe_insert` alone over 10,000 exchanges.
//!
//! The store carries the insert observers as in production, inside one
//! `InsertObservers`: a `CanaryEngine` with one active canary using the
//! preset forms, and the entity graph's `GraphObserver` (EG2), whose
//! channel is drained on another thread that does what the engine's world
//! task does with each row (parse it, apply it to a `World`). `--no-graph`
//! leaves the graph observer out, so the same binary measures both.
//! The input is a fixed synthetic mix (GET with a query string, form POST with
//! a 1 KiB body, JSON POST; a 4 KiB response each) generated from a fixed
//! seed, so every run inserts the same bytes.
//!
//! No benchmark harness dependency: `std::time::Instant` and a small CLI.
//!
//! ```text
//! cargo bench -p hexe-core --bench ingest -- [--runs N] [--no-graph]
//!     [--save FILE] [--compare FILE [--tolerance PCT]]
//! ```

use std::collections::BTreeMap;
use std::net::{Ipv4Addr, SocketAddr};
use std::process::ExitCode;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use hexe_core::canary::{Canary, CanaryEngine, CanaryId};
use hexe_core::graph::feed;
use hexe_core::graph::observe;
use hexe_core::graph::world::World;
use hexe_core::history::{
    HistoryId, HistoryStore, InsertObserver, InsertObservers, NewEntry, StoreOptions, ToolSource,
};
use hexe_core::http::HttpMessage;
use hexe_core::net::{Protocol, Scheme, Target, Timings};
use hexe_core::proxy::{ExchangeId, ExchangeOutcome, ProxyExchange};

/// Timed single-exchange inserts.
const SINGLE_N: usize = 2_000;
/// Timed batch inserts.
const BATCH_N: usize = 40;
/// Exchanges per batch (the recorder's batch size).
const BATCH_SIZE: usize = 256;
/// Timed observer calls.
const OBSERVER_N: usize = 10_000;
/// Untimed single inserts before the single case is measured.
const WARMUP_SINGLE: usize = 200;
/// Untimed batches before the batch case is measured.
const WARMUP_BATCHES: usize = 2;
/// Untimed observer calls before the observer case is measured.
const WARMUP_OBSERVER: usize = 500;
/// Seed of the synthetic mix.
const SEED: u64 = 0x9e37_79b9_7f4a_7c15;
/// The benchmark's canary token (fixed, so runs are identical).
const TOKEN: &str = "cnry_BenchIngest0Fixed1Token2";
/// One exchange in this many carries the canary token (the hit path).
const TOKEN_EVERY: u64 = 64;
/// Default allowed slowdown for `--compare`, in percent.
const DEFAULT_TOLERANCE: f64 = 5.0;

/// A benchmark error, as text for the terminal.
type BenchResult<T> = Result<T, String>;

/// A xorshift64 generator: deterministic input without a `rand` dependency.
struct XorShift(u64);

impl XorShift {
    /// The next 64 pseudo-random bits.
    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }

    /// Appends `len` bytes of lowercase words separated by `sep`.
    fn words(&mut self, out: &mut Vec<u8>, len: usize, sep: u8) {
        let end = out.len() + len;
        while out.len() < end {
            let mut bits = self.next();
            let word = 3 + (bits & 7) as usize;
            bits >>= 3;
            for _ in 0..word {
                // `bits % 26` is below 26, so the sum stays inside `a..=z`.
                out.push(b'a' + (bits % 26) as u8);
                bits /= 26;
            }
            out.push(sep);
        }
        out.truncate(end);
    }
}

/// The deterministic source of synthetic proxy exchanges.
struct Mix {
    rng: XorShift,
    next_id: u64,
}

impl Mix {
    /// A generator at the start of the fixed sequence.
    fn new() -> Self {
        Self {
            rng: XorShift(SEED),
            next_id: 1,
        }
    }

    /// The next exchange of the mix, as the proxy would report it.
    fn exchange(&mut self) -> ProxyExchange {
        let id = self.next_id;
        self.next_id += 1;
        let host = format!("app{}.bench.test", id % 7);
        let key = self.rng.next();
        // A few rows carry the token so the observer's hit path is measured too.
        let mark = if id.is_multiple_of(TOKEN_EVERY) {
            TOKEN
        } else {
            "none"
        };
        let common = format!(
            "Host: {host}\r\nUser-Agent: Mozilla/5.0 (X11; Linux x86_64) bench/1.0\r\n\
             Accept: */*\r\nAccept-Language: en-US,en;q=0.5\r\n\
             Cookie: session={key:016x}; theme=dark\r\nConnection: keep-alive\r\n"
        );
        let json = id % 3 == 2;
        let request = match id % 3 {
            0 => format!(
                "GET /catalog/{id}/items?page={}&q={key:x}&sort=price&ref={mark} HTTP/1.1\r\n\
                 {common}\r\n",
                id % 50
            )
            .into_bytes(),
            1 => {
                let mut body =
                    format!("csrf={key:016x}&item={id}&note={mark}&comment=").into_bytes();
                let pad = 1024usize.saturating_sub(body.len());
                self.rng.words(&mut body, pad, b'+');
                let mut raw = format!(
                    "POST /account/{id}/update HTTP/1.1\r\n{common}\
                     Content-Type: application/x-www-form-urlencoded\r\n\
                     Content-Length: {}\r\n\r\n",
                    body.len()
                )
                .into_bytes();
                raw.extend_from_slice(&body);
                raw
            }
            _ => {
                let mut body = format!(
                    "{{\"id\":{id},\"nonce\":\"{key:016x}\",\"tag\":\"{mark}\",\"text\":\""
                )
                .into_bytes();
                self.rng.words(&mut body, 256, b' ');
                body.extend_from_slice(b"\"}");
                let mut raw = format!(
                    "POST /api/v2/orders/{id} HTTP/1.1\r\n{common}\
                     Content-Type: application/json\r\nContent-Length: {}\r\n\r\n",
                    body.len()
                )
                .into_bytes();
                raw.extend_from_slice(&body);
                raw
            }
        };

        let (content_type, open, close): (&str, String, &[u8]) = if json {
            (
                "application/json",
                format!("{{\"ok\":true,\"id\":{id},\"data\":\""),
                b"\"}",
            )
        } else {
            (
                "text/html; charset=utf-8",
                format!("<!doctype html><html><head><title>Item {id}</title></head><body><p>"),
                b"</p></body></html>",
            )
        };
        let mut body = open.into_bytes();
        let pad = 4096usize.saturating_sub(body.len() + close.len());
        self.rng.words(&mut body, pad, b' ');
        body.extend_from_slice(close);
        let mut response = format!(
            "HTTP/1.1 200 OK\r\nServer: bench\r\nContent-Type: {content_type}\r\n\
             Cache-Control: no-store\r\nSet-Cookie: seen={id}; Path=/; HttpOnly\r\n\
             Content-Length: {}\r\n\r\n",
            body.len()
        )
        .into_bytes();
        response.extend_from_slice(&body);

        ProxyExchange {
            id: ExchangeId(id),
            started: SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000 + id),
            client_addr: SocketAddr::from((Ipv4Addr::LOCALHOST, 40_000)),
            target: Target::new(Scheme::Https, host, Scheme::Https.default_port()),
            client_protocol: Protocol::Http1,
            upstream_protocol: Some(Protocol::Http1),
            client_tls: true,
            request: HttpMessage::request(request),
            response: Some(HttpMessage::response(response)),
            outcome: ExchangeOutcome::Completed,
            timings: Timings {
                connect: Some(Duration::from_micros(1500)),
                tls: Some(Duration::from_micros(4200)),
                ttfb: Some(Duration::from_millis(7)),
                total: Duration::from_millis(12),
            },
            tls: None,
            request_truncated: false,
            response_truncated: false,
            listener_port: None,
            request_original: None,
            rewritten_by: Vec::new(),
            wire: Default::default(),
        }
    }

    /// The next `n` exchanges as the rows the recorder inserts.
    fn entries(&mut self, n: usize) -> Vec<NewEntry> {
        (0..n)
            .map(|_| NewEntry::from_exchange(self.exchange()))
            .collect()
    }
}

/// The production-shaped observer: a Canary engine with the one fixed canary
/// and its preset forms and, with `graph`, the entity graph's observer,
/// inside the store's composite observer.
///
/// The graph observer's channel is drained by a thread that does the world
/// task's work on each row (it ends when the observer is dropped), so the
/// insert path is measured with that work competing for the machine as it
/// does in the app.
fn observer(graph: bool) -> BenchResult<Arc<dyn InsertObserver>> {
    let id = CanaryId::parse(TOKEN).map_err(|e| format!("canary token: {e}"))?;
    let engine = Arc::new(CanaryEngine::with_canaries(vec![Canary::new(id, "bench")]));
    let mut observers = InsertObservers::new().with(engine);
    if graph {
        let (graph_observer, mut rx) = observe::channel(observe::DEFAULT_CAPACITY);
        std::thread::spawn(move || {
            let mut world = World::new();
            let mut fold = |msg: &observe::IngestMsg| {
                world.apply(feed::exchange(feed::Exchange {
                    host: msg.host().to_owned(),
                    port: msg.port,
                    source: msg.source.as_db(),
                    at_ms: msg.at_ms,
                    request: msg.request().to_vec(),
                }));
            };
            loop {
                let burst = rx.blocking_burst();
                if burst.is_empty() {
                    // The observer is gone.
                    break;
                }
                for msg in burst {
                    fold(&msg);
                    rx.recycle(msg);
                }
                // A full channel is not re-read here: the benchmark has no
                // interest in the rows, only in what the insert path paid.
                let _ = rx.take_pending();
                // As the world task does: linger, so a burst wakes once.
                std::thread::sleep(observe::LINGER);
            }
        });
        observers = observers.with(graph_observer);
    }
    Ok(Arc::new(observers))
}

/// A fresh history database in its own temporary directory, opened the way
/// the engine opens a project's, with the observer attached.
async fn fresh_store(graph: bool) -> BenchResult<(tempfile::TempDir, HistoryStore)> {
    let dir = tempfile::tempdir().map_err(|e| format!("temporary directory: {e}"))?;
    let store = HistoryStore::open(dir.path().join("history.sqlite"), StoreOptions::default())
        .await
        .map_err(|e| format!("open history store: {e}"))?;
    store.set_insert_observer(observer(graph)?);
    // The store packs body pieces after the insert, in the background. The
    // timed loops measure the insert alone; what was deferred is drained
    // and timed after each case ([`drain`]).
    store.set_background_packing(false);
    Ok((dir, store))
}

/// Packs what the inserts of case `name` left pending and prints what that
/// took: the cost the store moved out of the insert call.
async fn drain(store: &HistoryStore, name: &str, exchanges: usize) -> BenchResult<()> {
    let start = Instant::now();
    let packed = store
        .pack_pending()
        .await
        .map_err(|e| format!("pack pending: {e}"))?;
    let took = start.elapsed();
    eprintln!(
        "{name}: deferred packing drained in {} ms ({packed} pieces packed, {} ns per exchange)",
        took.as_millis(),
        took.as_nanos() / exchanges.max(1) as u128
    );
    Ok(())
}

/// Inserts `entries` and returns how long the call took.
async fn timed_insert(store: &HistoryStore, entries: Vec<NewEntry>) -> BenchResult<Duration> {
    let start = Instant::now();
    let rows = store.insert(entries).await;
    let took = start.elapsed();
    rows.map_err(|e| format!("insert: {e}"))?;
    Ok(took)
}

/// The value at `pct` percent of the samples (nearest rank); sorts them.
fn percentile(samples: &mut [f64], pct: f64) -> f64 {
    samples.sort_by(f64::total_cmp);
    let rank = ((pct / 100.0) * samples.len() as f64).ceil() as usize;
    let at = rank.clamp(1, samples.len().max(1)) - 1;
    samples.get(at).copied().unwrap_or(0.0)
}

/// One case's result in one run, in nanoseconds per exchange.
#[derive(Debug, Clone, Copy)]
struct Sample {
    median: f64,
    p95: f64,
}

impl Sample {
    /// Median and p95 of the per-exchange times `ns`.
    fn of(mut ns: Vec<f64>) -> Self {
        Self {
            median: percentile(&mut ns, 50.0),
            p95: percentile(&mut ns, 95.0),
        }
    }
}

/// `single`: one exchange per insert call.
async fn case_single(graph: bool) -> BenchResult<Sample> {
    let (_dir, store) = fresh_store(graph).await?;
    let mut mix = Mix::new();
    for entry in mix.entries(WARMUP_SINGLE) {
        timed_insert(&store, vec![entry]).await?;
    }
    let mut ns = Vec::with_capacity(SINGLE_N);
    for entry in mix.entries(SINGLE_N) {
        ns.push(timed_insert(&store, vec![entry]).await?.as_nanos() as f64);
    }
    drain(&store, "single", WARMUP_SINGLE + SINGLE_N).await?;
    Ok(Sample::of(ns))
}

/// `batch256`: the recorder's batch size per insert call.
async fn case_batch(graph: bool) -> BenchResult<Sample> {
    let (_dir, store) = fresh_store(graph).await?;
    let mut mix = Mix::new();
    for _ in 0..WARMUP_BATCHES {
        timed_insert(&store, mix.entries(BATCH_SIZE)).await?;
    }
    let mut ns = Vec::with_capacity(BATCH_N);
    for _ in 0..BATCH_N {
        let batch = mix.entries(BATCH_SIZE);
        let took = timed_insert(&store, batch).await?;
        ns.push(took.as_nanos() as f64 / BATCH_SIZE as f64);
    }
    drain(&store, "batch256", (WARMUP_BATCHES + BATCH_N) * BATCH_SIZE).await?;
    Ok(Sample::of(ns))
}

/// The start time the `observer` case hands over (any fixed time).
const STARTED_MS: i64 = 1_700_000_000_000;

/// `observer`: the insert observer alone, no store.
fn case_observer(graph: bool) -> BenchResult<Sample> {
    let observer = observer(graph)?;
    let mut mix = Mix::new();
    let source = ToolSource::Proxy;
    let mut ns = Vec::with_capacity(OBSERVER_N);
    for i in 0..WARMUP_OBSERVER + OBSERVER_N {
        let x = mix.exchange();
        let id = HistoryId(i64::try_from(i).unwrap_or(i64::MAX).saturating_add(1));
        let response = x.response.as_ref().map(|m| m.raw().as_ref());
        let request = x.request.raw();
        let start = Instant::now();
        // As the store calls it: with the row's start time (EG4).
        observer.observe_insert_at(
            id,
            &source,
            &x.target,
            STARTED_MS,
            request.as_ref(),
            response,
        );
        let took = start.elapsed();
        if i >= WARMUP_OBSERVER {
            ns.push(took.as_nanos() as f64);
        }
    }
    Ok(Sample::of(ns))
}

/// The cases in print order: name, samples per run, and whether p95 is shown.
const CASES: [(&str, usize, bool); 3] = [
    ("single", SINGLE_N, true),
    ("batch256", BATCH_N, false),
    ("observer", OBSERVER_N, false),
];

/// Runs every case once, in [`CASES`] order.
async fn run_set(graph: bool) -> BenchResult<[Sample; 3]> {
    Ok([
        case_single(graph).await?,
        case_batch(graph).await?,
        case_observer(graph)?,
    ])
}

/// Parsed command line.
#[derive(Debug)]
struct Args {
    runs: usize,
    /// Attach the entity graph's observer (off with `--no-graph`).
    graph: bool,
    save: Option<String>,
    compare: Option<String>,
    tolerance: f64,
}

/// Reads the arguments this benchmark knows; anything else (cargo passes
/// `--bench`) is ignored.
fn parse_args(mut argv: impl Iterator<Item = String>) -> BenchResult<Args> {
    let mut args = Args {
        runs: 1,
        graph: true,
        save: None,
        compare: None,
        tolerance: DEFAULT_TOLERANCE,
    };
    while let Some(arg) = argv.next() {
        let mut value = |name: &str| argv.next().ok_or_else(|| format!("{name} needs a value"));
        match arg.as_str() {
            "--runs" => {
                args.runs = value("--runs")?
                    .parse::<usize>()
                    .ok()
                    .filter(|n| *n > 0)
                    .ok_or("--runs needs a positive number")?;
            }
            "--no-graph" => args.graph = false,
            "--save" => args.save = Some(value("--save")?),
            "--compare" => args.compare = Some(value("--compare")?),
            "--tolerance" => {
                args.tolerance = value("--tolerance")?
                    .parse::<f64>()
                    .ok()
                    .filter(|t| t.is_finite() && *t >= 0.0)
                    .ok_or("--tolerance needs a percentage")?;
            }
            _ => {}
        }
    }
    Ok(args)
}

/// Reads a `--save` file back into `key → nanoseconds`.
fn read_baseline(path: &str) -> BenchResult<BTreeMap<String, f64>> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("read {path}: {e}"))?;
    let mut out = BTreeMap::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let (key, value) = line
            .split_once('=')
            .ok_or_else(|| format!("{path}: not a `case=value` line: {line}"))?;
        let value = value
            .trim()
            .parse::<f64>()
            .map_err(|_| format!("{path}: not a number: {line}"))?;
        out.insert(key.trim().to_owned(), value);
    }
    Ok(out)
}

/// Runs the benchmark; `Ok(false)` when `--compare` found a case too slow.
fn run() -> BenchResult<bool> {
    let args = parse_args(std::env::args().skip(1))?;
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .map_err(|e| format!("tokio runtime: {e}"))?;

    println!(
        "observers: canary{}",
        if args.graph {
            " + graph"
        } else {
            " (--no-graph)"
        }
    );
    let mut sets: Vec<[Sample; 3]> = Vec::with_capacity(args.runs);
    for run in 1..=args.runs {
        let set = runtime.block_on(run_set(args.graph))?;
        if args.runs > 1 {
            let line: Vec<String> = CASES
                .iter()
                .zip(set.iter())
                .map(|((name, ..), s)| format!("{name} {:.0}", s.median))
                .collect();
            println!("run {run}/{}: {} (median ns)", args.runs, line.join("  "));
        }
        sets.push(set);
    }

    let mut results: Vec<(String, f64)> = Vec::new();
    for (i, (name, n, show_p95)) in CASES.iter().enumerate() {
        let mut medians: Vec<f64> = sets
            .iter()
            .filter_map(|s| s.get(i).map(|x| x.median))
            .collect();
        let mut p95s: Vec<f64> = sets
            .iter()
            .filter_map(|s| s.get(i).map(|x| x.p95))
            .collect();
        let median = percentile(&mut medians, 50.0);
        let p95 = percentile(&mut p95s, 50.0);
        let mut line = format!("{name:<10}  median {median:>9.0} ns");
        if *show_p95 {
            line.push_str(&format!("  p95 {p95:>9.0} ns"));
        }
        line.push_str(&format!("  (n={n}"));
        if args.runs > 1 {
            let (lo, hi) = (
                percentile(&mut medians, 0.0),
                percentile(&mut medians, 100.0),
            );
            let spread = if median > 0.0 {
                (hi - lo) / median * 100.0
            } else {
                0.0
            };
            line.push_str(&format!(
                ", median of {} runs, range {lo:.0}..{hi:.0}, spread {spread:.1} %",
                args.runs
            ));
        }
        line.push(')');
        println!("{line}");
        results.push((format!("{name}.median"), median));
        if *show_p95 {
            results.push((format!("{name}.p95"), p95));
        }
    }

    if let Some(path) = &args.save {
        let mut text = format!(
            "# hexe ingest benchmark, ns per exchange, runs={}\n",
            args.runs
        );
        for (key, value) in &results {
            text.push_str(&format!("{key}={value:.0}\n"));
        }
        std::fs::write(path, text).map_err(|e| format!("write {path}: {e}"))?;
        println!("saved {path}");
    }

    let mut ok = true;
    if let Some(path) = &args.compare {
        let baseline = read_baseline(path)?;
        println!("compare to {path} (tolerance {:.1} %)", args.tolerance);
        for (key, value) in &results {
            let Some(base) = baseline.get(key).copied().filter(|b| *b > 0.0) else {
                println!("{key:<16}  no baseline");
                continue;
            };
            let delta = (value - base) / base * 100.0;
            // Only medians gate: a p95 on a shared box is reported, not judged.
            let gated = key.ends_with(".median");
            let slower = gated && delta > args.tolerance;
            let verdict = match (gated, slower) {
                (false, _) => "info",
                (true, false) => "ok",
                (true, true) => "SLOWER",
            };
            println!("{key:<16}  {base:>9.0} -> {value:>9.0} ns  {delta:>+7.1} %  {verdict}");
            ok &= !slower;
        }
    }
    Ok(ok)
}

/// Exit code 0: done (and no slower); 1: slower than the baseline; 2: error.
fn main() -> ExitCode {
    match run() {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => {
            eprintln!("ingest: slower than the baseline beyond the tolerance");
            ExitCode::FAILURE
        }
        Err(message) => {
            eprintln!("ingest: {message}");
            ExitCode::from(2)
        }
    }
}
