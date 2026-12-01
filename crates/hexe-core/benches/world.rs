//! World micro-benchmark (`docs/arch/entity-graph-ecs.md` §5, phase EG1):
//! the in-memory cost of the three things the entity graph does most.
//!
//! - `ingest`: 100,000 synthetic exchanges over 50 hosts / 2,000 endpoints,
//!   each one command buffer (upsert host, port, endpoint and 3 params, set
//!   `Seen` on the endpoint) applied on its own; `ingest/256` applies the
//!   same exchanges in buffers of 256 (the recorder's batch size).
//! - `normalise`: building one exchange's key parts from raw text (host,
//!   path, three parameter names), which `ingest` takes pre-built.
//! - `query`: `(Endpoint, InScope)` with a `FoundOn` relation probe over
//!   100,000 endpoint entities.
//! - `neighbors`: relation lookups, parent → children and child → parent.
//! - `scope mark`: the scope system marking 100,000 endpoints after a rule
//!   change (EG4): planning under a read of the world plus the chunked
//!   applies; `query marked` is the `(Endpoint, InScope)` + `FoundOn` query
//!   over the world the system marked.
//!
//! No benchmark harness dependency: `std::time::Instant`, a fixed seed, the
//! median of a few runs, nanoseconds per operation on stdout.
//!
//! ```text
//! cargo bench -p hexe-core --bench world -- [--runs N]
//! ```

use std::hint::black_box;
use std::num::NonZeroU16;
use std::process::ExitCode;
use std::time::Instant;

use hexe_core::assets::Proto;
use hexe_core::findings::FindingId;
use hexe_core::graph::world::components::scope::ScopeRulesChanged;
use hexe_core::graph::world::components::{Endpoint, InScope, Seen};
use hexe_core::graph::world::systems::Scheduler;
use hexe_core::graph::world::{
    Commands, Dir, EndpointPath, EntityId, EntityKey, HostKey, Method, ParamLocation, ParamName,
    RelKind, World, WorldCaps,
};
use hexe_core::scope::{Scope, ScopeRule, SharedScope};

/// Exchanges ingested.
const EXCHANGES: usize = 100_000;
/// Distinct hosts.
const HOSTS: usize = 50;
/// Distinct endpoints (spread evenly over the hosts).
const ENDPOINTS: usize = 2_000;
/// Parameters per exchange.
const PARAMS: usize = 3;
/// Exchanges per buffer in the batched ingest case.
const BATCH: usize = 256;
/// Endpoint entities in the query world.
const QUERY_ENTITIES: usize = 100_000;
/// Relation lookups timed.
const LOOKUPS: usize = 1_000_000;
/// Timed runs per case (the median is reported).
const DEFAULT_RUNS: usize = 5;
/// Seed of the synthetic mix.
const SEED: u64 = 0x9e37_79b9_7f4a_7c15;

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

    /// A number below `n`.
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }
}

/// One endpoint's pre-built key parts.
struct Shape {
    host: HostKey,
    port: NonZeroU16,
    method: Method,
    path: EndpointPath,
    params: Vec<ParamName>,
}

/// The raw text one endpoint's key parts are built from.
struct RawShape {
    host: String,
    path: String,
    params: Vec<String>,
}

fn raw_shapes() -> Vec<RawShape> {
    (0..ENDPOINTS)
        .map(|i| RawShape {
            host: format!("App{}.Example.test.", i % HOSTS),
            path: format!("/api/v1/./items/{}/detail?page={}&x=1", i / HOSTS, i),
            params: (0..PARAMS).map(|p| format!("fi%65ld{p}")).collect(),
        })
        .collect()
}

fn shape(raw: &RawShape) -> Result<Shape, String> {
    Ok(Shape {
        host: HostKey::parse(&raw.host).map_err(|e| e.to_string())?,
        port: NonZeroU16::new(443).ok_or("port")?,
        method: Method::new(b"GET"),
        path: EndpointPath::new(raw.path.as_bytes()).map_err(|e| e.to_string())?,
        params: raw
            .params
            .iter()
            .map(|p| ParamName::new(ParamLocation::Query, p.as_bytes()))
            .collect::<Result<_, _>>()
            .map_err(|e| e.to_string())?,
    })
}

/// Queues one exchange: upsert host, port, endpoint, the params; set `Seen`.
fn push_exchange(commands: &mut Commands, shape: &Shape, at: i64) {
    let host = commands.host(shape.host.clone());
    let port = commands.port(host, Proto::Tcp, shape.port);
    let endpoint = commands.endpoint(port, shape.method, shape.path.clone());
    for name in &shape.params {
        commands.param(endpoint, ParamLocation::Query, name.clone());
    }
    commands.set(endpoint, Seen::once(at));
}

/// The exchange order: a fixed pseudo-random walk over the endpoints.
fn order() -> Vec<usize> {
    let mut rng = XorShift(SEED);
    (0..EXCHANGES).map(|_| rng.below(ENDPOINTS)).collect()
}

/// Ingests every exchange in buffers of `batch`; nanoseconds per exchange.
fn ingest(shapes: &[Shape], order: &[usize], batch: usize) -> Result<f64, String> {
    let mut world = World::new();
    let start = Instant::now();
    for (chunk_no, chunk) in order.chunks(batch).enumerate() {
        let mut commands = Commands::new();
        for (i, pick) in chunk.iter().enumerate() {
            let shape = shapes.get(*pick).ok_or("shape index")?;
            push_exchange(&mut commands, shape, (chunk_no * batch + i) as i64);
        }
        let log = world.apply(commands);
        if !log.rejected().is_empty() {
            return Err(format!("ingest rejected a command: {:?}", log.rejected()));
        }
        black_box(log.version());
    }
    let elapsed = start.elapsed();
    let expected = HOSTS * 2 + ENDPOINTS * (1 + PARAMS);
    if world.len() != expected {
        return Err(format!("{} entities, expected {expected}", world.len()));
    }
    Ok(elapsed.as_nanos() as f64 / order.len() as f64)
}

/// Builds every endpoint's key parts from raw text; nanoseconds per exchange.
fn normalise(raw: &[RawShape], order: &[usize]) -> Result<f64, String> {
    let start = Instant::now();
    for pick in order {
        let built = shape(raw.get(*pick).ok_or("shape index")?)?;
        black_box(&built);
    }
    Ok(start.elapsed().as_nanos() as f64 / order.len() as f64)
}

/// A world of `QUERY_ENTITIES` endpoints: every other one in scope, every
/// tenth with a finding. Returns it with its ports and endpoints.
fn query_world() -> Result<(World, Vec<EntityId>, Vec<EntityId>), String> {
    build_query_world(true)
}

/// The scope system marking the query world's endpoints after a rule
/// change that puts every other host in scope: the world it leaves, and
/// nanoseconds per endpoint entity (plan and apply).
fn scope_mark() -> Result<(World, f64), String> {
    let (mut world, _, _) = build_query_world(false)?;
    let mut scope = Scope::new();
    for h in (0..HOSTS).step_by(2) {
        scope = scope.include(ScopeRule::host(&format!("q{h}.test")).map_err(|e| e.to_string())?);
    }
    let mut scheduler = Scheduler::builtin();
    scheduler.provide(SharedScope::new(scope));
    let start = Instant::now();
    let commands = scheduler.event(&world, &ScopeRulesChanged);
    let settled = scheduler.apply(&mut world, commands);
    let elapsed = start.elapsed();
    if !settled.report.failures.is_empty() || !settled.log.rejected().is_empty() {
        return Err("scope mark: a system failed or a command was rejected".to_owned());
    }
    let marked = world.query::<(Endpoint, InScope)>().count();
    if marked != QUERY_ENTITIES / 2 {
        return Err(format!("scope mark: {marked} endpoints in scope"));
    }
    Ok((world, elapsed.as_nanos() as f64 / QUERY_ENTITIES as f64))
}

/// "In-scope endpoints with a finding" over the world the scope system
/// marked; nanoseconds per endpoint entity.
fn query_marked(world: &World) -> Result<f64, String> {
    let start = Instant::now();
    let hits = world
        .query::<(Endpoint, InScope)>()
        .filter(|e| world.has_incoming(e.id, &RelKind::FoundOn))
        .count();
    let elapsed = start.elapsed();
    // Every tenth endpoint has a finding; half the hosts are in scope.
    if black_box(hits) != QUERY_ENTITIES / 20 {
        return Err(format!("marked query found {hits} entities"));
    }
    Ok(elapsed.as_nanos() as f64 / QUERY_ENTITIES as f64)
}

/// [`query_world`]; with `marked` false nothing is in scope yet.
fn build_query_world(marked: bool) -> Result<(World, Vec<EntityId>, Vec<EntityId>), String> {
    let per_port = QUERY_ENTITIES / HOSTS;
    let mut world = World::with_caps(WorldCaps {
        endpoints_per_port: per_port,
        ..WorldCaps::default()
    });
    let mut commands = Commands::new();
    let finding = commands.upsert(EntityKey::Finding(FindingId::from_bytes([9; 16])));
    let mut ports = Vec::new();
    let mut endpoints = Vec::new();
    for h in 0..HOSTS {
        let host = commands.host(HostKey::parse(&format!("q{h}.test")).map_err(|e| e.to_string())?);
        let port = commands.port(host, Proto::Tcp, NonZeroU16::new(443).ok_or("port")?);
        ports.push(port);
        for e in 0..per_port {
            let i = h * per_port + e;
            let path =
                EndpointPath::new(format!("/e/{e}").as_bytes()).map_err(|e| e.to_string())?;
            let method = Method::new(b"GET");
            let endpoint = commands.endpoint(port, method, path.clone());
            commands.set(endpoint, Endpoint { method, path });
            if marked && i.is_multiple_of(2) {
                commands.set(endpoint, InScope);
            }
            if i.is_multiple_of(10) {
                commands.relate(finding, RelKind::FoundOn, endpoint);
            }
            endpoints.push(endpoint);
        }
    }
    let log = world.apply(commands);
    if !log.rejected().is_empty() {
        return Err("query world: a command was rejected".to_owned());
    }
    let resolve = |handles: Vec<_>| -> Result<Vec<EntityId>, String> {
        handles
            .into_iter()
            .map(|h| log.entity(h).ok_or_else(|| "unresolved handle".to_owned()))
            .collect()
    };
    Ok((world, resolve(ports)?, resolve(endpoints)?))
}

/// "In-scope endpoints with a finding"; nanoseconds per endpoint entity.
fn query(world: &World) -> Result<f64, String> {
    let start = Instant::now();
    let hits = world
        .query::<(Endpoint, InScope)>()
        .filter(|e| world.has_incoming(e.id, &RelKind::FoundOn))
        .count();
    let elapsed = start.elapsed();
    if black_box(hits) != QUERY_ENTITIES / 10 {
        return Err(format!("query found {hits} entities"));
    }
    Ok(elapsed.as_nanos() as f64 / QUERY_ENTITIES as f64)
}

/// Relation lookups from `ids` in direction `dir`; nanoseconds per lookup.
fn neighbors(world: &World, ids: &[EntityId], dir: Dir) -> f64 {
    let mut rng = XorShift(SEED);
    let picks: Vec<EntityId> = (0..LOOKUPS)
        .filter_map(|_| ids.get(rng.below(ids.len())).copied())
        .collect();
    let start = Instant::now();
    let mut total = 0usize;
    for id in &picks {
        total += world.neighbors(*id, &RelKind::Contains, dir).len();
    }
    let elapsed = start.elapsed();
    black_box(total);
    elapsed.as_nanos() as f64 / picks.len().max(1) as f64
}

/// The median of `runs` measurements.
fn median(runs: usize, mut measure: impl FnMut() -> Result<f64, String>) -> Result<f64, String> {
    let mut samples = Vec::with_capacity(runs);
    for _ in 0..runs.max(1) {
        samples.push(measure()?);
    }
    samples.sort_by(f64::total_cmp);
    samples
        .get(samples.len() / 2)
        .copied()
        .ok_or_else(|| "no samples".to_owned())
}

fn report(case: &str, unit: &str, ns: f64) {
    println!("world {case:<16} {ns:>10.1} ns/{unit}");
}

fn run() -> Result<(), String> {
    let mut runs = DEFAULT_RUNS;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        // `cargo bench` passes `--bench`; anything else is ignored.
        if arg == "--runs" {
            runs = args
                .next()
                .and_then(|n| n.parse().ok())
                .ok_or("--runs needs a number")?;
        }
    }
    let raw = raw_shapes();
    let shapes: Vec<Shape> = raw.iter().map(shape).collect::<Result<_, _>>()?;
    let order = order();

    println!(
        "world benchmark: {EXCHANGES} exchanges, {HOSTS} hosts, {ENDPOINTS} endpoints, \
         {PARAMS} params each; median of {runs} runs"
    );
    report(
        "ingest",
        "exchange",
        median(runs, || ingest(&shapes, &order, 1))?,
    );
    report(
        "ingest/256",
        "exchange",
        median(runs, || ingest(&shapes, &order, BATCH))?,
    );
    report(
        "normalise",
        "exchange",
        median(runs, || normalise(&raw, &order))?,
    );

    let (world, ports, endpoints) = query_world()?;
    report("query", "entity", median(runs, || query(&world))?);
    report(
        "neighbors out",
        "lookup",
        median(runs, || Ok(neighbors(&world, &ports, Dir::Out)))?,
    );
    report(
        "neighbors in",
        "lookup",
        median(runs, || Ok(neighbors(&world, &endpoints, Dir::In)))?,
    );
    let mut marked = None;
    report(
        "scope mark",
        "entity",
        median(runs, || {
            let (world, ns) = scope_mark()?;
            marked = Some(world);
            Ok(ns)
        })?,
    );
    let marked = marked.ok_or("scope mark did not run")?;
    report(
        "query marked",
        "entity",
        median(runs, || query_marked(&marked))?,
    );
    Ok(())
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("world: {message}");
            ExitCode::from(2)
        }
    }
}
