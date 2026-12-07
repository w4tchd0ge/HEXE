//! The fixture catalogue type, the request builders, and the one function
//! that runs a fixture: it loads the check, starts the two-listener server,
//! builds a scope-attached runner (in-scope listener only) with a temporary
//! history store, the time scale and, for out-of-band checks, the Oracle
//! mock, and runs the check at the fixture's discovered point.

use std::sync::Arc;
use std::time::{Duration, Instant};

use tokio_util::sync::CancellationToken;

use hexe_core::findings::Severity;
use hexe_core::history::{HistoryStore, StoreOptions};
use hexe_core::http::HttpMessage;
use hexe_core::insertion::{discover_with, DiscoverOptions, InsertionPoint};
use hexe_core::net::{Client, ClientConfig, Scheme, Target};
use hexe_core::oast::{MemoryBackend, OastBackend as _, OastClient, PayloadOptions};
use hexe_core::scanner::{
    builtin_check_files, Check, CheckRegistry, ClientProbe, InsertionTarget, NoFileResolver,
    RunReport, ScanError, ScanRunner,
};
use hexe_core::scope::{Scope, ScopeRule, SharedScope};
use hexe_core::send::{SendEngine, SendParams};

use crate::server::{App, Ctx, OastMode, OastSide, Reply, Server};

/// What kind of case a fixture is (plan §2).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Case {
    /// T1: the vulnerable endpoint.
    Tp,
    /// T2: the same route and shape, not vulnerable.
    Twin,
    /// T3: a false-positive trap (`encoded`, `generic-error`, `random-500`,
    /// `waf-block`, `jitter`, `dynamic`, `quoted-error`, or check-specific).
    Trap(&'static str),
    /// T4: a false-negative variant (`nested-json`, `header`, `cookie`,
    /// `encoded`, `content-type`, `second-order`, or check-specific).
    Variant(&'static str),
}

impl Case {
    /// A short label for the scorecard.
    pub fn label(&self) -> String {
        match self {
            Self::Tp => "tp".into(),
            Self::Twin => "twin".into(),
            Self::Trap(k) => format!("trap:{k}"),
            Self::Variant(k) => format!("variant:{k}"),
        }
    }
}

/// The confidence bands of plan §1 (certain ≥ 0.9, firm 0.6–0.9, tentative
/// < 0.6).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Band {
    /// ≥ 0.9.
    Certain,
    /// 0.6 ≤ c < 0.9.
    Firm,
    /// < 0.6.
    Tentative,
    /// ≤ 0.6: a lead one exchange cannot confirm (plan §19: a CORS
    /// reflection seen on a single exchange claims no more than that).
    Lead,
}

impl Band {
    /// Whether `c` lies in the band.
    pub fn holds(self, c: f64) -> bool {
        match self {
            Self::Certain => c >= 0.9,
            Self::Firm => (0.6..0.9).contains(&c),
            Self::Tentative => c < 0.6,
            Self::Lead => c <= 0.6,
        }
    }
}

/// The severity and confidence a TP must report.
#[derive(Debug, Clone, Copy)]
pub struct Grade {
    /// The issue's severity.
    pub severity: Severity,
    /// The confidence band.
    pub band: Band,
    /// The issue must carry `verify` text (the access-control leads).
    pub verify: bool,
}

/// A grade without the verify requirement.
pub const fn grade(severity: Severity, band: Band) -> Grade {
    Grade {
        severity,
        band,
        verify: false,
    }
}

/// What the fixture must produce.
#[derive(Debug, Clone)]
pub enum Expect {
    /// An issue (graded on TPs; variants only need to fire).
    Fire(Option<Grade>),
    /// No issue: `NotMatched`, or `NotApplicable` where a precondition says
    /// so. `Inconclusive` is a failure here.
    Quiet,
    /// Exactly `NotMatched`: judged and quiet (not held back, not
    /// inconclusive).
    NotMatched,
    /// `NotApplicable` (a precondition holds the check back).
    NotApplicable,
    /// `Inconclusive` (an out-of-band miss is never "safe").
    Inconclusive,
    /// `Inconclusive` whose reason contains this text.
    InconclusiveBecause(&'static str),
    /// No issue, with any other verdict (`NotMatched`, `NotApplicable` or
    /// `Inconclusive`): a case the check may refuse to judge (a response
    /// cut at the size limit) but must never report.
    NoIssue,
    /// Not run: the case cannot apply to the check (catalogue N/A).
    Na(&'static str),
}

impl Expect {
    /// True when the fixture is run.
    pub fn runs(&self) -> bool {
        !matches!(self, Self::Na(_))
    }
}

/// The evidence a TP's issue must carry (T1).
#[derive(Debug, Clone)]
pub enum Evidence {
    /// A response span of a probe txn covering these bytes.
    Span(&'static str),
    /// A probe txn (the request differs from the template) among the txns.
    ProbeTxn,
    /// A set summary over the timing samples, ≥ 3 txns (baseline + samples).
    Timing,
    /// At least one out-of-band interaction on the issue.
    Oast,
}

/// Builds a fresh app for one run (so stateful apps start clean).
pub type AppFactory = Arc<dyn Fn() -> App + Send + Sync>;

/// Wraps a stateless app as a factory.
pub fn app(f: impl Fn(&crate::req::Req, &Ctx) -> Reply + Send + Sync + 'static) -> AppFactory {
    let a: App = Arc::new(f);
    Arc::new(move || a.clone())
}

/// One catalogued case.
#[derive(Clone)]
pub struct Fixture {
    /// `<check>/<slug>`.
    pub id: String,
    /// The check under test.
    pub check: &'static str,
    /// The test name (and slug).
    pub slug: &'static str,
    /// The case kind.
    pub case: Case,
    /// The expectation.
    pub expect: Expect,
    /// The request template.
    pub request: String,
    /// The insertion point's name (as discovery names it).
    pub point: &'static str,
    /// The in-scope app.
    pub app: AppFactory,
    /// What a fired issue must carry.
    pub evidence: Option<Evidence>,
    /// The run's time scale (`ScanRunner::with_time_scale` and fixture delays).
    pub scale: f64,
    /// The out-of-band mock, if any.
    pub oast: Option<OastMode>,
    /// `(from, to)` text replacements in the check's TOML (e.g. a shorter
    /// out-of-band wait).
    pub patches: Vec<(&'static str, &'static str)>,
    /// The number of issues the run must report (`more_issues` included).
    pub issues: Option<usize>,
    /// No reported issue's payload may contain this.
    pub payload_excludes: Option<&'static str>,
    /// The client's `max_response_body` for this fixture (default: the
    /// client default).
    pub client_cap: Option<usize>,
}

impl std::fmt::Debug for Fixture {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Fixture")
            .field("id", &self.id)
            .field("case", &self.case)
            .field("expect", &self.expect)
            .finish_non_exhaustive()
    }
}

impl Fixture {
    /// A runnable fixture.
    pub fn new(
        check: &'static str,
        slug: &'static str,
        case: Case,
        expect: Expect,
        request: impl Into<String>,
        point: &'static str,
        app: AppFactory,
    ) -> Self {
        Self {
            id: format!("{check}/{slug}"),
            check,
            slug,
            case,
            expect,
            request: request.into(),
            point,
            app,
            evidence: None,
            scale: 1.0,
            oast: None,
            patches: Vec::new(),
            issues: None,
            payload_excludes: None,
            client_cap: None,
        }
    }

    /// A catalogue entry that is not run, with the reason.
    pub fn na(check: &'static str, slug: &'static str, case: Case, reason: &'static str) -> Self {
        Self::new(
            check,
            slug,
            case,
            Expect::Na(reason),
            String::new(),
            "",
            app(|_, _| Reply::ok("")),
        )
    }

    /// Sets the evidence requirement.
    pub fn evidence(mut self, e: Evidence) -> Self {
        self.evidence = Some(e);
        self
    }

    /// Sets the time scale.
    pub fn scale(mut self, s: f64) -> Self {
        self.scale = s;
        self
    }

    /// Uses the out-of-band mock.
    pub fn oast(mut self, m: OastMode) -> Self {
        self.oast = Some(m);
        self
    }

    /// Patches the check's TOML.
    pub fn patch(mut self, from: &'static str, to: &'static str) -> Self {
        self.patches.push((from, to));
        self
    }

    /// Requires this many issues.
    pub fn issues(mut self, n: usize) -> Self {
        self.issues = Some(n);
        self
    }

    /// Caps the client's response body at `n` bytes.
    pub fn client_cap(mut self, n: usize) -> Self {
        self.client_cap = Some(n);
        self
    }

    /// Forbids an issue whose payload contains `s`.
    pub fn payload_excludes(mut self, s: &'static str) -> Self {
        self.payload_excludes = Some(s);
        self
    }
}

// --- request builders -----------------------------------------------------

/// The Host every template carries.
pub const HOST: &str = "shop.test";

/// `GET <target>` with extra header lines (`"Name: value"`).
pub fn get(target: &str, headers: &[&str]) -> String {
    let mut s = format!("GET {target} HTTP/1.1\r\nHost: {HOST}\r\n");
    for h in headers {
        s.push_str(h);
        s.push_str("\r\n");
    }
    s.push_str("\r\n");
    s
}

/// A request with `body` of content type `ctype`.
pub fn with_body(method: &str, target: &str, ctype: &str, body: &str, headers: &[&str]) -> String {
    let mut s = format!(
        "{method} {target} HTTP/1.1\r\nHost: {HOST}\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\n",
        body.len()
    );
    for h in headers {
        s.push_str(h);
        s.push_str("\r\n");
    }
    s.push_str("\r\n");
    s.push_str(body);
    s
}

/// `POST` with a form body.
pub fn post_form(target: &str, body: &str, headers: &[&str]) -> String {
    with_body(
        "POST",
        target,
        "application/x-www-form-urlencoded",
        body,
        headers,
    )
}

/// `POST` with a JSON body.
pub fn post_json(target: &str, body: &str, headers: &[&str]) -> String {
    with_body("POST", target, "application/json", body, headers)
}

// --- running ----------------------------------------------------------------

/// The stated request budget per check (plan §4).
pub fn budget(check: &str) -> usize {
    match check {
        "reflected-input" => 40,
        "reflection-context" => 12,
        "header-reflection" => 4,
        "open-redirect" => 6,
        "host-injection" => 20,
        "error-dialect-sql"
        | "error-dialect-xml"
        | "error-dialect-template"
        | "error-dialect-stacktrace" => 20,
        "path-traversal" => 30,
        "json-type-confusion" => 20,
        "cache-key-candidate" => 4,
        "boundary-input" => 12,
        "time-blind" | "time-delay" => 30,
        "oob-interaction" => 10,
        "session-not-enforced" | "auth-header-not-enforced" | "csrf-token-not-validated" => 8,
        "origin-not-validated" => 6,
        "identifier-enumeration" => 12,
        _ => usize::MAX,
    }
}

/// Why a fixture could not be run (each is a test failure with its reason).
#[derive(Debug)]
pub enum RunError {
    /// The check does not exist (yet).
    UnknownCheck(String),
    /// Discovery found no point with the fixture's name.
    NoPoint(String),
    /// The registry does not offer the check at the point.
    NotOffered(String),
    /// The harness itself failed (bind, store, patch).
    Harness(String),
}

impl std::fmt::Display for RunError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::UnknownCheck(id) => write!(f, "unknown check `{id}`"),
            Self::NoPoint(m) => write!(f, "no insertion point: {m}"),
            Self::NotOffered(m) => write!(f, "check not offered at the point: {m}"),
            Self::Harness(m) => write!(f, "HARNESS ERROR: {m}"),
        }
    }
}

/// Per-run knobs beyond the fixture.
#[derive(Default, Clone)]
pub struct RunOpts {
    /// Aim the run at the out-of-scope listener (T6).
    pub aim_out_of_scope: bool,
    /// Replace the request template.
    pub request: Option<String>,
    /// Replace the app.
    pub app: Option<App>,
    /// Cancel when this request (1-based) arrives (T9).
    pub cancel_at: Option<usize>,
    /// Client config override (T9 caps).
    pub client: Option<ClientConfig>,
    /// Send params override (T9 timeouts).
    pub params: Option<SendParams>,
    /// Skip the "offered at the point" check (custom checks).
    pub skip_offer_check: bool,
    /// Use this check instead of the built-in.
    pub check: Option<Check>,
}

/// A finished fixture run.
pub struct Run {
    /// The runner's result.
    pub report: Result<RunReport, ScanError>,
    /// The server (still up: counts and log).
    pub server: Server,
    /// The temporary history store with every probe.
    pub history: HistoryStore,
    /// The insertion target the run used.
    pub target: InsertionTarget,
    /// Wall time of the run.
    pub elapsed: Duration,
}

/// The built-in check `id`, with `patches` applied to its TOML.
pub fn load_check(id: &str, patches: &[(&str, &str)]) -> Result<Check, RunError> {
    if patches.is_empty() {
        let reg = CheckRegistry::builtin().map_err(|e| RunError::Harness(e.to_string()))?;
        return reg
            .get(id)
            .cloned()
            .ok_or_else(|| RunError::UnknownCheck(id.to_owned()));
    }
    for (_, src) in builtin_check_files() {
        let Ok(c) = Check::from_toml(src.as_bytes(), &NoFileResolver) else {
            continue;
        };
        if c.id() != id {
            continue;
        }
        let mut text = (*src).to_owned();
        for (from, to) in patches {
            if !text.contains(from) {
                return Err(RunError::Harness(format!("patch `{from}` not in `{id}`")));
            }
            text = text.replace(from, to);
        }
        return Check::from_toml(text.as_bytes(), &NoFileResolver)
            .map_err(|e| RunError::Harness(format!("patched `{id}`: {e}")));
    }
    Err(RunError::UnknownCheck(id.to_owned()))
}

/// The discovered point named `name` in `msg`.
pub fn find_point(msg: &HttpMessage, name: &str) -> Option<InsertionPoint> {
    discover_with(
        msg,
        DiscoverOptions {
            headers: true,
            host: true,
        },
    )
    .points
    .into_iter()
    .find(|p| p.name == name)
}

/// How long a single run may take before the harness calls it hung.
pub const RUN_LIMIT: Duration = Duration::from_secs(30);

/// Runs fixture `f` with `opts`.
pub async fn run(f: &Fixture, opts: RunOpts) -> Result<Run, RunError> {
    let check = match opts.check.clone() {
        Some(c) => c,
        None => load_check(f.check, &f.patches)?,
    };
    let raw = opts.request.clone().unwrap_or_else(|| f.request.clone());
    let msg = HttpMessage::request(raw.into_bytes());
    let point = find_point(&msg, f.point).ok_or_else(|| {
        RunError::NoPoint(format!(
            "`{}` in {}",
            f.point,
            String::from_utf8_lossy(msg.as_bytes())
                .lines()
                .next()
                .unwrap_or("")
        ))
    })?;
    if !opts.skip_offer_check {
        let reg = CheckRegistry::builtin().map_err(|e| RunError::Harness(e.to_string()))?;
        if !reg
            .checks_for_point(&point)
            .iter()
            .any(|c| c.id() == check.id())
        {
            return Err(RunError::NotOffered(format!(
                "`{}` at {} ({})",
                check.id(),
                point.context.taxonomy(),
                point.name
            )));
        }
    }

    let mut ctx = Ctx::new(&f.id, f.scale);
    let cancel = CancellationToken::new();
    if let Some(n) = opts.cancel_at {
        ctx.cancel_at = Some((n, cancel.clone()));
    }
    let mut probe = None;
    if let Some(mode) = f.oast {
        if mode != OastMode::Off {
            let backend = MemoryBackend::new(Some(OastSide::location()));
            let client: Arc<dyn OastClient> = Arc::from(
                backend
                    .create_client()
                    .await
                    .map_err(|e| RunError::Harness(e.to_string()))?,
            );
            let other_client = backend
                .create_client()
                .await
                .map_err(|e| RunError::Harness(e.to_string()))?;
            let other = other_client
                .generate_payload(None, PayloadOptions::default())
                .map_err(|e| RunError::Harness(e.to_string()))?;
            ctx.oast = Some(OastSide {
                backend,
                mode,
                other,
            });
            probe = Some(Arc::new(ClientProbe::new(client)));
        }
    }
    let app = opts.app.clone().unwrap_or_else(|| (f.app)());
    let server = Server::start(app, ctx)
        .await
        .map_err(|e| RunError::Harness(format!("bind: {e}")))?;
    let history = HistoryStore::open_in_memory(StoreOptions::default())
        .await
        .map_err(|e| RunError::Harness(format!("history: {e}")))?;

    let in_scope = SharedScope::new(
        Scope::new().include(
            ScopeRule::host("127.0.0.1")
                .and_then(|r| r.with_ports(&server.in_addr.port().to_string()))
                .map_err(|e| RunError::Harness(format!("scope: {e}")))?,
        ),
    );
    let cfg = opts.client.clone().unwrap_or_else(|| {
        let mut c = ClientConfig {
            read_timeout: Duration::from_secs(10),
            ..ClientConfig::default()
        };
        if let Some(n) = f.client_cap {
            c.max_response_body = n;
        }
        c
    });
    let client = Client::new(cfg).map_err(|e| RunError::Harness(e.to_string()))?;
    let mut runner = ScanRunner::new(SendEngine::new(client))
        .with_scope(in_scope)
        .with_history(history.clone())
        .with_time_scale(f.scale)
        .with_params(opts.params.clone().unwrap_or(SendParams {
            timeout: Some(Duration::from_secs(10)),
            max_response_body: None,
        }));
    if let Some(p) = probe {
        runner = runner.with_oast(p);
    }
    let addr = if opts.aim_out_of_scope {
        server.out_addr
    } else {
        server.in_addr
    };
    let target = InsertionTarget::at_point(
        Target::new(Scheme::Http, addr.ip().to_string(), addr.port()),
        msg,
        point,
    );
    let started = Instant::now();
    let report = tokio::time::timeout(RUN_LIMIT, runner.run(&check, &target, "gt", &cancel))
        .await
        .map_err(|_| RunError::Harness(format!("run did not end within {RUN_LIMIT:?}")))?;
    Ok(Run {
        report,
        server,
        history,
        target,
        elapsed: started.elapsed(),
    })
}
