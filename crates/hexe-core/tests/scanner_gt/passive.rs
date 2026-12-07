//! The passive driver (plan §2 P1–P6, §3 SC2, §5): a passive fixture is a
//! synthetic raw request/response pair (plus any exchanges the check needs
//! to have seen first). The driver stores the exchanges in a temporary
//! in-memory `HistoryStore` whose insert observer is the built-in
//! `PassiveRunner`'s (the production path: history → observer → worker →
//! `IssueBook`), drains the worker and reads the book. The runner takes no
//! client, so nothing can be sent; P6 also counts connections on a local
//! listener the exchanges name as their target.
//!
//! Failure messages start with their reason class (`unknown check`,
//! `no issue`, `unexpected issue`, `grade`, `evidence`, `dedup`, `masked`,
//! `egress`), like the active helpers in [`crate::assert`].

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use hexe_core::findings::Side;
use hexe_core::history::{HistoryId, HistoryStore, NewEntry, StoreOptions, ToolSource};
use hexe_core::http::HttpMessage;
use hexe_core::net::{Scheme, Target};
use hexe_core::scanner::{BookEntry, IssueBook, PassiveRunner};
use hexe_core::scope::{Scope, ScopeRule, SharedScope};

use crate::fixture::{Case, Expect, RunError, HOST};

// --- exchanges --------------------------------------------------------------

/// One synthetic exchange.
#[derive(Debug, Clone)]
pub struct Ex {
    /// The scheme it went over.
    pub scheme: Scheme,
    /// The host it went to (the connection target).
    pub host: String,
    /// The raw request.
    pub request: String,
    /// The raw response, if any.
    pub response: Option<String>,
}

impl Ex {
    /// An exchange with `shop.test` over `scheme`.
    pub fn new(scheme: Scheme, request: impl Into<String>, response: impl Into<String>) -> Self {
        Self {
            scheme,
            host: HOST.to_owned(),
            request: request.into(),
            response: Some(response.into()),
        }
    }

    /// Over HTTPS.
    pub fn https(request: impl Into<String>, response: impl Into<String>) -> Self {
        Self::new(Scheme::Https, request, response)
    }

    /// Over plain HTTP.
    pub fn http(request: impl Into<String>, response: impl Into<String>) -> Self {
        Self::new(Scheme::Http, request, response)
    }

    /// The same exchange sent to another host (connection target).
    pub fn at_host(mut self, host: &str) -> Self {
        self.host = host.to_owned();
        self
    }

    /// The target it went to.
    pub fn target(&self) -> Target {
        let port = match self.scheme {
            Scheme::Https => 443,
            _ => 80,
        };
        Target::new(self.scheme, self.host.clone(), port)
    }

    /// The exchange with `/{n}` put in front of its request path (a numeric
    /// segment: the same path template, a different URL).
    pub fn numbered(&self, n: usize) -> Self {
        let mut out = self.clone();
        if let Some(sp) = out.request.find(' ') {
            let rest = &out.request[sp + 1..];
            if rest.starts_with('/') {
                out.request = format!("{} /{n}{}", &out.request[..sp], rest);
            }
        }
        out
    }
}

/// A response: status line, `headers` (`"Name: value"`), a matching
/// `Content-Length`, and `body`.
pub fn resp(status: u16, headers: &[&str], body: &str) -> String {
    let reason = match status {
        200 => "OK",
        204 => "No Content",
        301 => "Moved Permanently",
        302 => "Found",
        304 => "Not Modified",
        307 => "Temporary Redirect",
        308 => "Permanent Redirect",
        403 => "Forbidden",
        404 => "Not Found",
        500 => "Internal Server Error",
        _ => "Status",
    };
    let mut s = format!("HTTP/1.1 {status} {reason}\r\n");
    for h in headers {
        s.push_str(h);
        s.push_str("\r\n");
    }
    s.push_str(&format!("Content-Length: {}\r\n\r\n", body.len()));
    s.push_str(body);
    s
}

/// A 200 HTML page with `headers` plus a `text/html` content type.
pub fn html(headers: &[&str], body: &str) -> String {
    let mut h = vec!["Content-Type: text/html; charset=utf-8"];
    h.extend_from_slice(headers);
    resp(200, &h, body)
}

/// A 200 JSON response with `headers`.
pub fn json(headers: &[&str], body: &str) -> String {
    let mut h = vec!["Content-Type: application/json"];
    h.extend_from_slice(headers);
    resp(200, &h, body)
}

/// A plain HTML page body.
pub const PAGE: &str = "<!doctype html><html><head><title>Shop</title></head>\
     <body><h1>Welcome</h1><p>Today's offers.</p></body></html>";

/// Every security header a quiet HTML page carries (so a fixture aimed at
/// one check does not leave the others' preconditions unmet by accident).
pub const HARDENED: &[&str] = &[
    "Strict-Transport-Security: max-age=31536000; includeSubDomains",
    "Content-Security-Policy: default-src 'self'; frame-ancestors 'none'",
    "X-Frame-Options: DENY",
    "Referrer-Policy: strict-origin-when-cross-origin",
    "X-Content-Type-Options: nosniff",
];

/// [`HARDENED`] without the headers whose name starts with any of `drop`
/// (case-insensitive), plus `add`.
pub fn hardened_but(drop: &[&str], add: &[&'static str]) -> Vec<&'static str> {
    let mut v: Vec<&'static str> = HARDENED
        .iter()
        .copied()
        .filter(|h| {
            !drop
                .iter()
                .any(|d| h.to_ascii_lowercase().starts_with(&d.to_ascii_lowercase()))
        })
        .collect();
    v.extend_from_slice(add);
    v
}

// --- fixtures ---------------------------------------------------------------

/// What a fired passive issue's evidence must cover.
#[derive(Debug, Clone)]
pub enum PEvidence {
    /// A response span of the fixture's exchange covering these bytes.
    Response(String),
    /// A request span of the fixture's exchange covering these bytes.
    Request(String),
}

/// A response span covering `s`.
pub fn in_resp(s: impl Into<String>) -> PEvidence {
    PEvidence::Response(s.into())
}

/// A request span covering `s`.
pub fn in_req(s: impl Into<String>) -> PEvidence {
    PEvidence::Request(s.into())
}

/// One catalogued passive case.
#[derive(Debug, Clone)]
pub struct PassiveFixture {
    /// `<check>/<slug>`.
    pub id: String,
    /// The check under test.
    pub check: &'static str,
    /// The test name.
    pub slug: &'static str,
    /// The case kind (P1 TP, P2 twin, P3 trap, P4 variant).
    pub case: Case,
    /// The expectation (`Fire`, `Quiet` or `Na`).
    pub expect: Expect,
    /// Exchanges stored before the fixture's own (a host seen over HTTPS…).
    pub prior: Vec<Ex>,
    /// The exchange under test.
    pub main: Ex,
    /// What a fired issue's evidence must cover (every entry).
    pub evidence: Vec<PEvidence>,
    /// A value that must not appear in the issue's text, payload or the
    /// persisted book (secrets are masked).
    pub masked: Option<String>,
    /// Origins the project trusts (`cors-reflected-origin`).
    pub trusted: Vec<String>,
}

impl PassiveFixture {
    /// A runnable fixture.
    pub fn new(
        check: &'static str,
        slug: &'static str,
        case: Case,
        expect: Expect,
        main: Ex,
    ) -> Self {
        Self {
            id: format!("{check}/{slug}"),
            check,
            slug,
            case,
            expect,
            prior: Vec::new(),
            main,
            evidence: Vec::new(),
            masked: None,
            trusted: Vec::new(),
        }
    }

    /// A catalogue entry that is not run, with the reason.
    pub fn na(check: &'static str, slug: &'static str, case: Case, reason: &'static str) -> Self {
        Self::new(
            check,
            slug,
            case,
            Expect::Na(reason),
            Ex::http(crate::fixture::get("/", &[]), resp(204, &[], "")),
        )
    }

    /// Exchanges stored first.
    pub fn prior(mut self, ex: Ex) -> Self {
        self.prior.push(ex);
        self
    }

    /// Requires this evidence on a fired issue.
    pub fn evidence(mut self, e: PEvidence) -> Self {
        self.evidence.push(e);
        self
    }

    /// Requires `secret` to be masked everywhere the issue is shown or
    /// stored.
    pub fn masked(mut self, secret: impl Into<String>) -> Self {
        self.masked = Some(secret.into());
        self
    }

    /// The project trusts `origin`.
    pub fn trusted(mut self, origin: &str) -> Self {
        self.trusted.push(origin.to_owned());
        self
    }
}

// --- the driver -------------------------------------------------------------

/// Knobs for one passive run.
#[derive(Debug, Clone, Default)]
pub struct POpts {
    /// Store the main exchange this many times (numbered paths); default 1.
    pub copies: Option<usize>,
    /// Aim every exchange at this target instead (P6: a counting listener).
    pub target: Option<Target>,
}

/// A finished passive run.
pub struct PRun {
    /// The temporary history store.
    pub store: HistoryStore,
    /// The rows of the main exchange (one per copy).
    pub main_ids: Vec<HistoryId>,
    /// The book after the worker drained.
    pub book: IssueBook,
}

impl PRun {
    /// The book entries of `check`.
    pub fn entries(&self, check: &str) -> Vec<&BookEntry> {
        self.book
            .entries()
            .iter()
            .filter(|e| e.key.check_id == check || e.issue.check_id == check)
            .collect()
    }
}

/// The scope every passive run uses: `shop.test` and loopback.
pub fn scope() -> SharedScope {
    let mut s = Scope::new();
    for host in [HOST, APP_HOST, LAB_HOST, "127.0.0.1"] {
        s = s.include(ScopeRule::host(host).expect("scope rule"));
    }
    SharedScope::new(s)
}

/// A subdomain of [`HOST`] (cookie-domain and same-site cases).
pub const APP_HOST: &str = "app.shop.test";

/// A lab target addressed by its private IP (internal-address traps).
pub const LAB_HOST: &str = "10.0.0.5";

/// The built-in runner, or `unknown check` when it does not run `check`.
pub fn builtin_runner(check: &str) -> Result<PassiveRunner, RunError> {
    let runner =
        PassiveRunner::builtin().map_err(|e| RunError::Harness(format!("built-ins: {e}")))?;
    if !runner.check_ids().iter().any(|c| c == check) {
        return Err(RunError::UnknownCheck(check.to_owned()));
    }
    Ok(runner)
}

/// Stores `ex` (aimed at `target` when given) and returns its row id.
pub async fn store_ex(
    store: &HistoryStore,
    ex: &Ex,
    target: Option<&Target>,
) -> Result<HistoryId, RunError> {
    let t = target.cloned().unwrap_or_else(|| ex.target());
    let entry = NewEntry::new(
        ToolSource::Proxy,
        t,
        HttpMessage::request(ex.request.clone().into_bytes()),
        ex.response
            .clone()
            .map(|r| HttpMessage::response(r.into_bytes())),
    );
    let rows = store
        .insert(vec![entry])
        .await
        .map_err(|e| RunError::Harness(format!("insert: {e}")))?;
    rows.first()
        .map(|r| r.id)
        .ok_or_else(|| RunError::Harness("insert returned no row".into()))
}

/// Runs passive fixture `f` through the built-in runner on the history
/// insert observer.
pub async fn run_passive(f: &PassiveFixture, opts: POpts) -> Result<PRun, RunError> {
    let runner = builtin_runner(f.check)?
        .with_scope(scope())
        .with_trusted_origins(f.trusted.clone());
    let store = HistoryStore::open_in_memory(StoreOptions::default())
        .await
        .map_err(|e| RunError::Harness(format!("history: {e}")))?;
    store.set_insert_observer(runner.observer());
    for ex in &f.prior {
        store_ex(&store, ex, opts.target.as_ref()).await?;
    }
    let mut main_ids = Vec::new();
    match opts.copies {
        None | Some(1) => main_ids.push(store_ex(&store, &f.main, opts.target.as_ref()).await?),
        Some(n) => {
            for i in 0..n {
                main_ids
                    .push(store_ex(&store, &f.main.numbered(i + 1), opts.target.as_ref()).await?);
            }
        }
    }
    let drained = tokio::time::timeout(std::time::Duration::from_secs(30), runner.drain()).await;
    if drained.is_err() {
        return Err(RunError::Harness(
            "the passive worker did not drain in 30 s".into(),
        ));
    }
    let book = runner.issue_book();
    Ok(PRun {
        store,
        main_ids,
        book,
    })
}

/// A short list of what the book holds.
pub fn describe_book(book: &IssueBook) -> String {
    let ids: Vec<String> = book
        .entries()
        .iter()
        .map(|e| format!("{} ×{}", e.key.check_id, e.occurrences))
        .collect();
    format!("{} entries {ids:?}", book.len())
}

// --- assertions -------------------------------------------------------------

/// The passive fixture `<check>/<slug>` from a fresh catalogue.
pub fn pfixture(check: &str, slug: &str) -> PassiveFixture {
    crate::catalogue::passive()
        .into_iter()
        .find(|f| f.check == check && f.slug == slug)
        .unwrap_or_else(|| panic!("HARNESS ERROR: no passive fixture `{check}/{slug}`"))
}

/// P1–P4: runs `<check>/<slug>` and asserts its expectation.
pub async fn check_passive(check: &str, slug: &str) {
    let f = pfixture(check, slug);
    if let Expect::Na(reason) = f.expect {
        assert!(!reason.trim().is_empty(), "{}: N/A needs a reason", f.id);
        return;
    }
    let run = run_passive(&f, POpts::default())
        .await
        .unwrap_or_else(|e| panic!("{}: {e}", f.id));
    assert_passive(&f, &run).await;
}

/// The expectation of `f` against `run`.
pub async fn assert_passive(f: &PassiveFixture, run: &PRun) {
    let mine = run.entries(f.check);
    match &f.expect {
        Expect::Fire(grade) => {
            let Some(entry) = mine.first() else {
                panic!(
                    "{}: no issue: the passive run booked nothing for `{}` ({})",
                    f.id,
                    f.check,
                    describe_book(&run.book)
                );
            };
            let issue = &entry.issue;
            if let Some(g) = grade {
                assert_eq!(
                    issue.severity, g.severity,
                    "{}: grade: severity {:?}, plan says {:?}",
                    f.id, issue.severity, g.severity
                );
                assert!(
                    g.band.holds(issue.confidence),
                    "{}: grade: confidence {:.3} is outside the plan's band {:?}",
                    f.id,
                    issue.confidence,
                    g.band
                );
            }
            for e in &f.evidence {
                assert_pevidence(f, run, entry, e).await;
            }
            if let Some(secret) = &f.masked {
                assert_masked(f, run, entry, secret);
            }
        }
        Expect::Quiet | Expect::NotMatched | Expect::NoIssue | Expect::NotApplicable => {
            if let Some(e) = mine.first() {
                panic!(
                    "{}: unexpected issue: `{}` booked (confidence {:.2}, severity {:?})",
                    f.id, e.key.check_id, e.issue.confidence, e.issue.severity
                );
            }
        }
        Expect::Na(_) => {}
        other => panic!(
            "HARNESS ERROR: {}: {other:?} is not a passive expectation",
            f.id
        ),
    }
}

async fn assert_pevidence(f: &PassiveFixture, run: &PRun, entry: &BookEntry, e: &PEvidence) {
    let hit = &entry.issue.hit;
    let main: Vec<i64> = run.main_ids.iter().map(|i| i.0).collect();
    assert!(
        hit.txns.iter().any(|t| main.contains(&t.0)),
        "{}: evidence: the issue does not name the exchange's row ({:?} vs {main:?})",
        f.id,
        hit.txns
    );
    let (side, needle) = match e {
        PEvidence::Response(n) => (Side::Response, n.as_str()),
        PEvidence::Request(n) => (Side::Request, n.as_str()),
    };
    let mut seen = Vec::new();
    let mut covered = false;
    for s in hit.spans.iter().filter(|s| s.which == side) {
        let Ok(Some(rec)) = run.store.get(HistoryId(s.txn.0)).await else {
            continue;
        };
        let bytes = match side {
            Side::Request => rec.request.as_bytes().to_vec(),
            Side::Response => match rec.response {
                Some(r) => r.as_bytes().to_vec(),
                None => continue,
            },
        };
        let (a, b) = (s.byte_range.start as usize, s.byte_range.end as usize);
        let Some(slice) = bytes.get(a..b.min(bytes.len())) else {
            continue;
        };
        seen.push(
            String::from_utf8_lossy(slice)
                .chars()
                .take(80)
                .collect::<String>(),
        );
        if crate::req::find(slice, needle.as_bytes()).is_some() {
            covered = true;
        }
    }
    assert!(
        covered,
        "{}: evidence: no {side:?} span covers {needle:?}; spans: {seen:?}",
        f.id
    );
}

fn assert_masked(f: &PassiveFixture, run: &PRun, entry: &BookEntry, secret: &str) {
    let i = &entry.issue;
    let mut shown = vec![
        i.name.clone(),
        String::from_utf8_lossy(&i.payload.raw).into_owned(),
        String::from_utf8_lossy(&i.payload.transformed).into_owned(),
        i.info.description.clone().unwrap_or_default(),
        i.to_finding_draft().description,
    ];
    shown.push(run.book.to_jsonl());
    for (n, text) in shown.iter().enumerate() {
        assert!(
            !text.contains(secret),
            "{}: masked: the secret appears in the issue's text (field {n})",
            f.id
        );
    }
}

/// P5: the TP exchange 50 times from one host (numbered paths, one path
/// template) books one issue for the check, with 50 occurrences.
pub async fn p5_dedup(check: &str) {
    let f = pfixture(check, "tp");
    let run = run_passive(
        &f,
        POpts {
            copies: Some(50),
            ..POpts::default()
        },
    )
    .await
    .unwrap_or_else(|e| panic!("{}: {e}", f.id));
    let mine = run.entries(check);
    if mine.is_empty() {
        panic!(
            "{}: no issue: dedup: 50 exchanges booked nothing ({})",
            f.id,
            describe_book(&run.book)
        );
    }
    assert_eq!(
        mine.len(),
        1,
        "{}: dedup: 50 exchanges from one host gave {} issues: {:?}",
        f.id,
        mine.len(),
        mine.iter().map(|e| &e.key).collect::<Vec<_>>()
    );
    assert_eq!(
        mine[0].occurrences, 50,
        "{}: dedup: the repeats are not counted as occurrences",
        f.id
    );
}

/// A loopback listener that only counts connections.
pub async fn counting_listener() -> (Target, Arc<AtomicUsize>) {
    let l = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let port = l.local_addr().expect("addr").port();
    let n = Arc::new(AtomicUsize::new(0));
    let c = n.clone();
    tokio::spawn(async move {
        while let Ok((_s, _)) = l.accept().await {
            c.fetch_add(1, Ordering::SeqCst);
        }
    });
    (Target::new(Scheme::Http, "127.0.0.1", port), n)
}

/// P6: every runnable fixture of `check`, its exchanges aimed at a counting
/// loopback listener (in scope), makes no connection. The runner takes no
/// client (`PassiveRunner::builtin()` has no `SendEngine` argument), so this
/// holds by construction; the listener proves it.
pub async fn p6_zero_egress(check: &str) {
    let (target, count) = counting_listener().await;
    let fixtures: Vec<PassiveFixture> = crate::catalogue::passive()
        .into_iter()
        .filter(|f| f.check == check && f.expect.runs())
        .collect();
    assert!(
        !fixtures.is_empty(),
        "HARNESS ERROR: no fixtures for {check}"
    );
    for f in &fixtures {
        match run_passive(
            f,
            POpts {
                target: Some(target.clone()),
                ..POpts::default()
            },
        )
        .await
        {
            Ok(_) | Err(RunError::UnknownCheck(_)) => {}
            Err(e) => panic!("{}: {e}", f.id),
        }
    }
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    assert_eq!(
        count.load(Ordering::SeqCst),
        0,
        "{check}: egress: the passive run connected to the target"
    );
}

/// Every runnable passive fixture of `check` has a test and every test a
/// fixture; the catalogue has a TP and a twin.
pub fn passive_catalogue_matches(check: &str, tested: &[&str]) {
    let all: Vec<PassiveFixture> = crate::catalogue::passive()
        .into_iter()
        .filter(|f| f.check == check)
        .collect();
    for f in &all {
        match f.expect {
            Expect::Na(r) => assert!(!r.trim().is_empty(), "{}: N/A without a reason", f.id),
            _ => assert!(
                tested.contains(&f.slug),
                "HARNESS ERROR: fixture {} has no test",
                f.id
            ),
        }
    }
    for t in tested {
        assert!(
            all.iter().any(|f| f.slug == *t && f.expect.runs()),
            "HARNESS ERROR: test {check}/{t} has no runnable fixture"
        );
    }
    assert!(
        all.iter().any(|f| f.case == Case::Tp),
        "{check}: the catalogue has no TP"
    );
    assert!(
        all.iter().any(|f| f.case == Case::Twin),
        "{check}: the catalogue has no twin"
    );
}

/// One test per passive fixture slug, the catalogue cross-check, P5 and P6.
#[macro_export]
macro_rules! passive_tests {
    ($m:ident, $check:literal; $($slug:ident),* $(,)?) => {
        mod $m {
            $(
                #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
                async fn $slug() {
                    $crate::passive::check_passive($check, stringify!($slug)).await;
                }
            )*
            #[test]
            fn catalogue_matches_the_tests() {
                let tested: Vec<&str> = vec![$(stringify!($slug)),*];
                $crate::passive::passive_catalogue_matches($check, &tested);
            }
            #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
            async fn p5_dedup() {
                $crate::passive::p5_dedup($check).await;
            }
            #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
            async fn p6_zero_egress() {
                $crate::passive::p6_zero_egress($check).await;
            }
        }
    };
}

// --- benign test values -----------------------------------------------------

/// `GET <target>` to `host` with extra header lines.
pub fn get_on(host: &str, target: &str, headers: &[&str]) -> String {
    let mut s = format!("GET {target} HTTP/1.1\r\nHost: {host}\r\n");
    for h in headers {
        s.push_str(h);
        s.push_str("\r\n");
    }
    s.push_str("\r\n");
    s
}

/// `len` characters from `alphabet`, from a fixed seed (a deterministic,
/// obviously fake, high-entropy test value built at run time so no secret
/// scanner sees a key-shaped literal in the repository).
pub fn fake(seed: u64, len: usize, alphabet: &str) -> String {
    let chars: Vec<char> = alphabet.chars().collect();
    let mut x = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
    (0..len)
        .map(|_| {
            // xorshift64*
            x ^= x >> 12;
            x ^= x << 25;
            x ^= x >> 27;
            let v = x.wrapping_mul(0x2545_F491_4F6C_DD1D);
            chars[(v >> 33) as usize % chars.len()]
        })
        .collect()
}

/// Lower-case hex digits.
pub const HEX: &str = "0123456789abcdef";
/// Upper-case letters and digits.
pub const UPPER_DIGITS: &str = "ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";
/// Letters and digits.
pub const ALNUM: &str = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789";

/// A session-like cookie value (32 hex digits).
pub fn session_value(seed: u64) -> String {
    fake(seed, 32, HEX)
}

/// Unpadded base64url.
pub fn b64url(bytes: &[u8]) -> String {
    use base64::Engine as _;
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes)
}

/// Standard padded base64.
pub fn b64(bytes: &[u8]) -> String {
    use base64::Engine as _;
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

/// A JWS-compact token `header.payload.signature` (the signature is fake;
/// empty for `alg: none`).
pub fn jwt(header: &str, payload: &str) -> String {
    let sig = if header.contains("\"none\"") {
        String::new()
    } else {
        b64url(fake(7, 32, ALNUM).as_bytes())
    };
    format!(
        "{}.{}.{sig}",
        b64url(header.as_bytes()),
        b64url(payload.as_bytes())
    )
}

/// A fake key id with a cloud provider's access-key prefix (assembled at run
/// time).
pub fn fake_access_key_id(seed: u64) -> String {
    format!("{}{}{}", "AK", "IA", fake(seed, 16, UPPER_DIGITS))
}

/// A fake token with a code host's personal-token prefix.
pub fn fake_code_host_token(seed: u64) -> String {
    format!("{}{}_{}", "gh", "p", fake(seed, 36, ALNUM))
}

/// A fake PEM private-key block (random base64 body, assembled at run
/// time; not a key).
pub fn fake_pem(seed: u64) -> String {
    let label = ["RSA", "PRIVATE", "KEY"].join(" ");
    let body: Vec<String> = (0..6)
        .map(|i| fake(seed + i, 64, &format!("{ALNUM}+/")))
        .collect();
    format!(
        "-----BEGIN {label}-----\n{}\n-----END {label}-----\n",
        body.join("\n")
    )
}

/// The PEM block's first line (what its evidence span covers).
pub fn pem_marker() -> String {
    format!("{} {}-----", "PRIVATE", "KEY")
}
