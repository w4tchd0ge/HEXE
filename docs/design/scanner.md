# Scanner and verdict layer — design (Phase H + K hook)

Status: **planned, not implemented. Design only.**

> **⚠ SUPERSEDED in part (user decision 2026-11-14, from the audit).** The 3-channel
> `Detector` architecture in this doc (Content/Timing/Oob) and its 3-state verdict
> (Confirmed/Suspected/NotObserved) are **replaced** by the **flat 6-matcher model** in
> `docs/hexe-spec.md` §5 + §12: six matchers (`reflect`, `signature`, `diff`, `time`,
> `callback`, `anomaly`), each `evaluate(ctx) -> Verdict { matched, confidence, evidence,
> matcher }`, with the unified store-backed `HitRecord` evidence format. The detection term
> is **`matcher`**, not `Detector`. Read this doc for the still-valid parts (3 detection
> channels as a conceptual grouping, insertion-point reuse, OAST OOB flow, scope/budget),
> but the verdict type and the `Detector` naming here are historical. See `docs/roadmap.md`
> F4/M4 and CLAUDE.md "Scanner design decisions (2026-11-14)".
>
> **Naming (historical):** this doc called the verdict layer `Detector` (2026-11-10);
> "Oracle" here refers only to the OAST tool.

Roadmap items: `PROJECT_CHECKLIST.md` → Phase H (`H1` passive + active checks → Issues,
`H2` insertion-point reuse + dedup, `H4` scanner ↔ Oracle/OAST hook), developed as one
track with the native OAST server (`K3`, `K8`) per the roadmap note. Plugin boundary:
`I1` (CLAUDE.md "Plugins (I1)" decision — native Rust trait + Rhai bridge; **scanner checks
and detectors are registration surfaces** on that boundary).

This document describes shapes and contracts. In-box checks ship **benign markers and
non-destructive probe shapes** — minimal syntax-breakers (an unbalanced parenthesis, a bare
separator) included, since they cannot widen, alter, damage or exfiltrate. **Working exploit
strings** — anything that executes, writes, exfiltrates, escalates or damages on a vulnerable
target — stay user-supplied `@file`s (CLAUDE.md safety: "never ships working exploit payloads
— only check logic and templated, backend-selected probe shapes").

**Exception — the injection family (decision 2026-12-26 in `decisions.md`; §6, §13).** Built-in
active checks in the injection family (`command-injection-signal` and its intrusive sibling) ship
*working*, non-destructive time/OAST probe shapes in-box: a `sleep` behind a shell separator
(judged by `time`, corroborated by the x2 scale step) and a `curl`/`wget`/`dig`/`nslookup`
lookup/fetch of the operator's **own** Oracle host (judged by `callback`). These are detection
shapes, not exploitation — they delay or look up, never resource-exhaust, destroy or hand over
control — which is why they are safe to ship while other backends' working exploit strings stay
user-supplied.

---

## 1. Summary and motivation

The scanner is hexe's passive/active vulnerability-check engine. It has two jobs:

- **Passive checks** read observed traffic (proxy history, Recast/Ritual exchanges) and
  flag issues without sending anything.
- **Active checks** enumerate insertion points in a request template, send probes, and
  decide from the responses (and out-of-band signals) whether a payload had its intended
  effect.

The central abstraction is the **Detector**: *"did this probe produce its intended effect?"*
A Detector turns a probe + its response(s) + any out-of-band interaction into a **Verdict**
with reproducible **Evidence**. The engine is designed so one check escalates through
several detectors (content → boolean → time → OOB) and so a new detector/channel is addable
without rewriting existing checks.

Everything reuses what already exists: the **insertion-point model** (`insertion`, rule 7),
the **finding/evidence model** (`findings`), the **OAST layer** (`oast`, user-facing
"Oracle" tool) for the out-of-band channel, the **request engine** (`net::Client`), the
**scope policy** (`scope` / `tools::TargetPolicy`), and the Ritual runner's producer /
workers / coordinator concurrency pattern.

**Scope of this phase:** the engine, the Check/Detector/Verdict traits, the three channels,
the active-scan control flow over `Command`/`EngineEvent`, and the registration boundary.
Scanner Issues convert into V-phase `findings` (never the reverse). The native OAST server
and the full OOB check wiring land with `K3`.

---

## 2. Where this fits in the current codebase

| Concern | Today | Consequence for the scanner |
|---|---|---|
| Insertion points | `insertion::{InsertionPoint, InsertionPoints, InsertionKind, Encoding}` — a validated, sorted, non-overlapping set of byte-range+encoding points over one `HttpMessage` template; `discover`/`discover_with(DiscoverOptions)` enumerate query/body/cookie/path/JSON/multipart values (header values opt-in); `build_request(template, &[(&InsertionPoint,&[u8])], BuildOptions)` splices encoded payloads in one pass. | **Reuse verbatim, do not fork (rule 7).** A check declares which `InsertionKind`s it targets; the engine runs `discover_with` and feeds the matching points. Probes are built with `build_request`, which already encodes per context and guards against stale templates. `InsertionKind::Custom` covers anything a plugin marks by hand. |
| Findings / evidence | `findings::{Finding, FindingDraft, Evidence, NewEvidence, NewEvidenceKind::Exchange, Highlight, Side, Asset, Reference, Severity, Status, Origin, OriginKind::ScanIssue, cvss::Cvss4}`. Evidence copies raw request/response bytes as content-addressed blobs with byte-range `Highlight`s; `Severity` is `None/Info/Low/Medium/High/Critical`. | Scanner **Issues** are automated output that reuse `Evidence` for their request/response pairs (checklist V-phase "Conflicts" note #4). "Create finding from issue" maps an Issue → `FindingDraft` with `origin.kind = OriginKind::ScanIssue`. The scanner does **not** write to `findings` directly; it emits Issues, the tester promotes them. |
| OAST / Oracle tool | `oast::{OastClient, OastBackend, Payload, PayloadId, CorrelationId, Interaction (Dns/Http/Smtp), InteractionFilter, PollerHandle, PayloadRecord, InteractionSummary}`; `ritual::oracle::PayloadMinter` (`ready`/`mint`/`record`) already mints one payload per request and correlates it to a result row (K6). Correlation token tag `hexe-oast-correlation-v1` (never changed). | The scanner's **OOB channel consumes this layer** — it does not reinvent an interaction server. The OOB detector mints a `Payload` per probe via `PayloadMinter`, plants its label in the probe, and later correlates arriving `Interaction`s by `PayloadId`. Backends (interactsh K2, native `hexe-oracle` K3) swap underneath `OastClient`/`OastBackend` with no scanner change. |
| Request engine | `net::Client::send(Connection, &HttpMessage, SendOptions{cancel, max_response_body}) -> Exchange{request, response, timings: Timings{ttfb,total,…}, …}`; cheap to clone, cancellation token per send. | Active probes go through `net::Client`, off the UI thread. `Timings.total`/`ttfb` feed the time-based detector. The same client the Ritual runner uses. |
| Scope / consent | `scope::Scope` (`is_in_scope` strict for the scanner; `host_status`), `tools::{TargetPolicy, Decision::{Allowed, NeedsConfirmation, Denied}}`; Ritual's `PreparedAttack::confirm` handshake — nothing sent before an explicit confirm. | A scan is **prepared → confirmed → run**, same handshake. Every probe target is re-checked (`Scope::is_in_scope`, the strict scanner variant); out-of-scope needs confirmation, excluded is `Denied`. Passive checks never need consent. |
| Concurrency | Ritual `runner.rs`: a **producer** (blocking thread, walks the plan, builds requests), **workers** (bounded count, pause gate, inter-request delay, per-request timeout/retries), a **coordinator** (progress, pause/resume, cancel via `CancellationToken` + `DropGuard`); bounded `mpsc` event channel; results summarised, full bytes to history. | The scan runner is the **same three-role shape**, generalised: the producer emits (insertion-point × check × payload) jobs; workers send probes and run detectors; the coordinator reports and cancels. Rate limiting, pause, budget and cancellation are the Ritual mechanisms reused. |
| Engine ⟂ TUI | TUI → engine via `EngineHandle` request-id calls; engine → TUI via `EngineEvent` (`event.rs`, bounded channel). Background work on tokio; SQLite on `spawn_blocking`. | A scan is driven by `EngineHandle::scan_*` returning a `RequestId`/handle; progress and issues stream back as new `EngineEvent` variants. Rendering stays a pure function of state. |
| Plugins | Not built. CLAUDE.md "Plugins (I1)": native Rust trait base + Rhai bridge; `Registration`-handle registry (rule 8); hook panics contained. | `Check` and `Detector` are the two **registration surfaces** the scanner exposes on the I1 boundary. Built-in and third-party checks/detectors register the same way and return a `Registration` handle that deregisters on unload. The traits must be small, object-safe and versioned. |
| Issue vs discovery naming | `tools::Discovery` (renamed from `tools::Finding` in V1) names tool *discoveries*; `findings::Finding` is the curated report item. | The scanner's automated unit is an **`Issue`** (new type in `scanner`), distinct from both. Issue → Finding is the only crossing. |

---

## 3. Naming: scanner verdict `Detector` vs OAST `Oracle`

**The background.** hexe already ships a user-facing tool named **"Oracle"** — the OAST
subsystem (`hexe_core::oast`, the Oracle tab K5, `docs/ux/oracle.md`,
`docs/ORACLE.md`, `findings::OriginKind::Oracle`, the `collaborator`→`oracle` serde
aliases). That name is load-bearing and cannot be reused or renamed. The scanner's verdict
component — *"did the payload work?"* — is conceptually also an "oracle," and the OOB
verdict channel **consumes** the OAST Oracle tool, so reusing that word for the verdict
layer would put two different "Oracle"s in one sentence — a real, user-facing confusion.

**Resolution (user decision 2026-11-10).** The scanner verdict layer is named
**`Detector`**, dropping "Oracle" from scanner code entirely; the word "Oracle" is reserved
exclusively for the OAST tool.

1. The **OOB interaction server stays `hexe_core::oast`**, and the **user-facing word
   "Oracle" stays exclusively the OAST tool.** No scanner UI string, menu, tab or doc ever
   prints "Oracle" to mean a verdict source.
2. The scanner's verdict trait is **`scanner::Detector`** (built-in impls
   `ContentDetector` / `TimingDetector` / `OobDetector`). In code and in this document the
   trait is written `scanner::Detector`, and it is addressed in UI/help/config as a
   **"detector"** or **"verdict source,"** never "Oracle."
3. The one place the two meet — the out-of-band verdict channel — is named explicitly for
   what it bridges: `OobDetector` *uses the OAST Oracle tool*, documented as "the OOB
   detector drives payloads through the Oracle (OAST) tool."

This clean-slate `Detector` rename was chosen over the alternative of a namespaced
`scanner::verdict::Oracle` trait (which would have kept the brief's `Oracle` vocabulary
while reserving the user-facing word for OAST): reviewers preferred dropping the word from
scanner code entirely, so there is no code-level reuse of "Oracle" to confuse. Recorded as
resolved in §11 Q1.

The rest of this document uses `scanner::Detector`.

---

## 4. Core traits and types (`hexe_core::scanner`)

Module sketch:

```
hexe_core::scanner
├── mod.rs        Issue, Severity (reuse findings::Severity), Confidence, ScanClass
├── check         Check trait, PassiveCheck/ActiveCheck, CheckMeta, registry
├── verdict       Detector trait, Verdict, VerdictEvidence, Channel; built-in detectors
├── probe         Probe, ProbeOutcome, Baseline, PayloadTemplate, BackendProfile
├── oob           OobCoordinator over `oast` (token mint, correlation, collection window)
├── engine        ScanPlan, ScanRunner (producer/workers/coordinator), budget, dedup
└── registry      ScanRegistry — Registration-handle registry (rule 8), I1 surface
```

### 4.1 The unit of output: `Issue`

```rust
/// A scanner result. Automated; a tester promotes it to a `findings::Finding`.
pub struct Issue {
    pub id: IssueId,                       // UUIDv7, stable (dedup/consolidation key base)
    pub check: CheckId,                    // which check raised it
    pub title: String,
    pub severity: findings::Severity,      // reuse None/Info/Low/Medium/High/Critical
    pub confidence: Confidence,            // Certain | Firm | Tentative  (H1 vocabulary)
    pub detail: String,                    // Markdown: what, where, why
    pub remediation: String,               // Markdown
    pub asset: findings::Asset,            // host/port/scheme/url/parameter (reused)
    pub verdict: Verdict,                  // the structured decision (§4.3)
    pub evidence: Vec<findings::NewEvidence>, // request/response pairs etc. (reused model)
    pub references: Vec<findings::Reference>, // CWE/OWASP, no exploit links
    pub origin: ProbeRef,                  // insertion point + payload identity, for replay
}

/// Scanner confidence (distinct from Verdict certainty, which is per-detector).
pub enum Confidence { Certain, Firm, Tentative }
```

`Issue → FindingDraft` is a straight map: `title`, `severity`, `detail → description`,
`remediation`, `asset → assets`, `references`, `evidence → add_evidence`, and
`origin = Origin { kind: OriginKind::ScanIssue, reference: issue.id }`. This is the V-phase
"H1 issues convert into findings" path; `findings` already reserves `OriginKind::ScanIssue`.

### 4.2 Checks: passive and active

Both kinds share `Issue`/`Evidence`; they differ only in how the engine *runs* them, so the
`Check` trait is a small enum-dispatched surface, not one god-method.

```rust
/// Static description of a check — what the engine needs to schedule it and
/// what the palette/Extensions tab lists. Cheap, cloneable, no I/O.
pub struct CheckMeta {
    pub id: CheckId,                       // stable, namespaced ("builtin.sqli", "myplugin.x")
    pub name: String,
    pub class: ScanClass,                  // Passive | Active | Intrusive  (§9)
    pub default_enabled: bool,             // Intrusive: always false (never on by default)
    pub targets: InsertionKindSet,         // which insertion kinds an active check wants
    pub references: Vec<findings::Reference>,
    pub api_version: ApiVersion,           // plugin boundary version (§8)
}

/// A check is one of two shapes. Object-safe; both a native plugin and a Rhai
/// script implement one of these.
pub trait Check: Send + Sync {
    fn meta(&self) -> &CheckMeta;
    fn kind(&self) -> CheckKind<'_>;       // borrow as Passive or Active
}

pub enum CheckKind<'a> {
    Passive(&'a dyn PassiveCheck),
    Active(&'a dyn ActiveCheck),
}

/// Read-only over one observed exchange. Never sends. Runs on history rows and
/// on live proxy exchanges. Pure given the exchange + context.
pub trait PassiveCheck: Send + Sync {
    /// Inspect one exchange; return zero or more issues. No `net`, no `oast`.
    fn inspect(&self, ex: &ObservedExchange, cx: &PassiveCtx<'_>) -> Vec<Issue>;
}

/// Generates probes against insertion points and reads verdicts from detectors.
/// The engine enumerates points and drives sends/baselines; the check decides
/// *what* to send and *how to read* the answer.
pub trait ActiveCheck: Send + Sync {
    /// The probe plan for one insertion point: an ordered, escalating list of
    /// steps. The engine runs steps in order and stops at the first Confirmed
    /// verdict (escalation, §4.4). `profile` lets the check vary payloads by
    /// detected backend without hardcoding exploit strings (§6).
    fn plan(&self, point: &InsertionPoint, profile: &BackendProfile, cx: &ActiveCtx<'_>)
        -> Vec<ProbeStep>;

    /// Turn a finished step (probe response(s) + any OOB record) and the
    /// baseline into an Issue, when the verdict warrants one. Called by the
    /// engine after each step's detector has reported.
    fn judge(&self, step: &CompletedStep, cx: &ActiveCtx<'_>) -> Option<Issue>;
}
```

`ActiveCtx`/`PassiveCtx` give a check read access to the template, the target, the baseline
cache and a handle to request OOB tokens — but **not** raw `net`/`oast` handles (the engine
owns sending, so rate limiting, scope and budget cannot be bypassed by a plugin, and a Rhai
script never touches tokio directly).

### 4.3 Verdict and evidence — **never a boolean**

```rust
/// The structured answer to "did the probe have its intended effect?"
/// Reproducible: carries the probe, the baseline samples it was judged against,
/// and the interaction record when out-of-band.
pub struct Verdict {
    pub decision: Decision,
    pub channel: Channel,                  // which detector produced it
    pub evidence: VerdictEvidence,
}

pub enum Decision {
    /// The effect was observed with high certainty (error signature matched,
    /// OOB interaction arrived with the right token, boolean pair separated
    /// cleanly). Maps to high Confidence.
    Confirmed,
    /// The signal is present but could be noise. Carries a 0.0..=1.0 score and
    /// the reason (e.g. time-based: trials crossed the threshold but with
    /// marginal separation). Maps to Firm/Tentative by score.
    Suspected { score: f32, reason: SuspicionReason },
    /// The probe ran and the effect was not seen. For a deterministic channel
    /// this is evidence of absence; for OOB it is **Inconclusive**, not safe
    /// (see `NotObserved::is_inconclusive`).
    NotObserved { inconclusive: bool },
}

pub enum Channel { Content, Timing, Oob }

/// What the verdict was computed from — enough to reproduce and to attach as
/// `findings::Evidence`.
pub struct VerdictEvidence {
    /// The probe as sent and its response (becomes a pinned Exchange).
    pub probe: ProbeRecord,                // -> NewEvidenceKind::Exchange
    /// Baseline sample(s) this probe was compared to (content length/time/body).
    pub baseline: Vec<BaselineSample>,
    /// For timing: the per-trial latencies and the computed statistic.
    pub timing: Option<TimingEvidence>,    // samples, baseline mean/stdev, threshold, trials
    /// For OOB: the correlated interaction(s) by PayloadId.
    pub interactions: Vec<InteractionSummary>, // from `oast`
    /// Byte ranges to highlight in the probe request/response.
    pub highlights: Vec<findings::Highlight>,
}
```

Key rule: a single slow response, or a single missing interaction, is **not** a verdict.
`Decision::Suspected` always carries a score and the samples that produced it;
`NotObserved { inconclusive: true }` (the OOB "nothing arrived" case) is explicitly not
`Confirmed`-negative and never downgrades severity to "safe."

### 4.4 Detectors — one abstraction, three control flows

The three channels have fundamentally different control flow (synchronous deterministic;
synchronous statistical; asynchronous decoupled). Forcing them into one `fn judge(resp) ->
bool` would break the async one. Instead, a `Detector` is a small state object the engine
**drives**, and each detector declares how many sends it needs and whether it waits on an
out-of-band channel.

```rust
/// A verdict source. The engine owns sending; the detector says what to send and
/// reads the answers. Object-safe so native + Rhai both implement it.
pub trait Detector: Send + Sync {
    fn meta(&self) -> &DetectorMeta;       // id, channel, api_version

    /// What this detector needs the engine to send for this probe step, as an
    /// ordered list of ProbeRequests. For OOB, one of these carries a token
    /// slot the engine fills from the OAST minter before sending (§5).
    fn requests(&self, step: &ProbeStep, baseline: &Baseline) -> DetectorPlan;

    /// Fold one completed send into the detector's running state. Called once
    /// per request the engine sent. Synchronous channels usually reach a
    /// verdict here; OOB returns `Pending` and waits.
    fn observe(&mut self, sent: &SentProbe) -> DetectorProgress;

    /// For OOB only: fold a correlated interaction in as it arrives (may be
    /// called 0..n times during the collection window).
    fn observe_interaction(&mut self, hit: &Interaction) -> DetectorProgress { /* default: Pending */ }

    /// The engine calls this when the detector said it is done, or when the
    /// collection window closed / the scan was cancelled. Must always yield a
    /// Verdict (NotObserved/Inconclusive if nothing decisive arrived).
    fn conclude(&mut self, reason: ConcludeReason) -> Verdict;
}

pub enum DetectorProgress {
    /// Reached a decision; the engine may stop sending this detector's requests.
    Ready,
    /// Needs its remaining requests, or (OOB) is waiting on the window.
    Pending,
}

pub struct DetectorPlan {
    pub requests: Vec<ProbeRequest>,       // may carry a TokenSlot for OOB
    pub needs_baseline: BaselineNeed,      // None | Content | Timing(trials) 
    pub window: Option<CollectionWindow>,  // Some(_) only for OOB
}
```

How each channel maps:

| Channel | `requests` | `observe` | waits? | `conclude` |
|---|---|---|---|---|
| **Content / direct** (`ContentDetector`) | one probe (+ optional boolean true/false pair) | compares status / body markers / error signatures / length vs `Baseline`; returns `Ready` | no | `Confirmed` on a matched signature, `Suspected{score}` on a length/marker delta, else `NotObserved` |
| **Time-based blind** (`TimingDetector`) | **N trials** of the delay probe + interleaved baseline probes (`BaselineNeed::Timing(trials)`) | records each latency; after the trials, runs the statistic (delay-minus-baseline vs measured jitter, confidence threshold) | no (synchronous, but multi-send) | `Confirmed` only if the separation clears the threshold across trials; otherwise `Suspected{score}` or `NotObserved`. One slow response never confirms. |
| **Out-of-band** (`OobDetector`) | one (or few) probes, each carrying a `TokenSlot` the engine fills with a freshly minted OAST `Payload` label; `window: Some(CollectionWindow)` | returns `Pending` after the send (the effect, if any, arrives later) | **yes** — decoupled | `observe_interaction` folds correlated `Interaction`s in during the window; `conclude` → `Confirmed` with the interaction record if any arrived, else `NotObserved{ inconclusive: true }` |

Because a detector is a driven state object, a **new channel** (say a DNS-rebinding or a
stored/second-order detector that reads a *different* response later) is a new `Detector` impl
with its own `requests`/`window`; existing checks reference it by `DetectorId` and are
unchanged. A check's `plan()` lists `ProbeStep`s each naming the detector(s) to try, in
escalation order (e.g. SQLi: `ContentDetector` error-signature → `ContentDetector` boolean →
`TimingDetector` → `OobDetector`); the engine stops at the first `Confirmed`.

---

## 5. The out-of-band flow, end to end

> **Built (M8, 2026-11-21), in the flat-matcher form:** a check plants `{{oast.host}}` /
> `{{oast.url}}` / `{{oast.payload}}` / `{{oast.id}}` in its payloads; `ScanRunner` mints one
> payload per payload line through `scanner::OastProbe` (the engine's `PollerHandle`, or
> `ClientProbe` over a bare client), defers judging until `[check.run] oast_wait_secs`, then feeds
> each payload's correlated interactions to the `callback` matcher as `OastSignal`s. A miss, Oracle
> off or not ready = `inconclusive`. The `OobDetector`/`CollectionWindow` names below are the
> superseded 2026-11-10 shape; the flow itself is what shipped.

The OOB detector never talks to an interaction server directly — it drives the existing OAST
layer, so backends (interactsh K2, native `hexe-oracle` K3) swap with no scanner change. The
engine mediates via an `OobCoordinator` wrapping the `oast::PollerHandle` /
`ritual::oracle::PayloadMinter`.

```
Check.plan() yields a ProbeStep naming OobDetector for an insertion point
      │
      ▼
OobDetector.requests() → DetectorPlan { requests: [ProbeRequest{ token: TokenSlot::Needed }],
                                    window: Some(CollectionWindow{ dur, max }) }
      │  engine sees TokenSlot::Needed
      ▼
(1) MINT   engine calls OobCoordinator.mint(note = "scan <issue-draft> · <point.name>")
           → oast PollerHandle::mint_payload(custom_data, PayloadOptions)  [synchronous,
             local CSPRNG, no round trip]  → Payload { id: PayloadId, server, label }
           PayloadRecord batched to the OAST store (survives restart; correlation note).
      │
(2) PLANT  engine fills the TokenSlot with the payload label bytes and builds the probe
           with insertion::build_request(template, &[(point, label_bytes)], BuildOptions)
           — the label is encoded for the point's context automatically.
      │
(3) SEND   worker sends via net::Client::send (scope re-checked, rate-limited, cancellable).
           OobDetector.observe(sent) → Pending.  Engine registers
           (PayloadId → CompletedStep) in the OobCoordinator's correlation table and arms
           the collection window.
      │
      ▼        ... asynchronous, decoupled, may never arrive ...
(4) POLL   the existing K4 poller fetches interactions on its interval; each arrives as
           EngineEvent::OastInteraction(InteractionSummary). The OobCoordinator looks up
           the PayloadId in its correlation table; a hit routes
           Interaction → OobDetector.observe_interaction(hit) for the right step.
      │
(5) CLOSE  when the window elapses (or max interactions seen, or scan cancelled) the engine
           calls OobDetector.conclude(reason):
             • interaction(s) seen  → Verdict::Confirmed, channel Oob,
               VerdictEvidence.interactions = [InteractionSummary...]  (+ the probe exchange)
             • nothing seen         → Verdict::NotObserved { inconclusive: true }
      │
      ▼
(6) JUDGE  ActiveCheck.judge(CompletedStep) → Option<Issue>; a Confirmed OOB verdict yields
           an Issue whose evidence pins both the probe exchange and the interaction record.
```

Correlation reuses the shipped mechanism: `PayloadId` is derived locally from the client key
(unguessable, collision-free per client), the server groups hits by the correlation prefix,
and the correlation-id tag `hexe-oast-correlation-v1` is never changed (CLAUDE.md). The
collection window is a scan concept layered over polling — the poller keeps running
regardless; the window only bounds how long *this scan step* waits before concluding
Inconclusive. Interactions that arrive after the window still land in the Oracle tab (K5);
they just don't retro-open a concluded step (a late hit can surface as a `Notice`).

If OAST is disabled/unreachable (`OastError::Disabled`/`Unreachable`), an `OobDetector` step
is **skipped with a recorded reason**, not failed, and the check falls back to its lower
channels — the scan still runs. `H4` is exactly this hook; it is "the scanner hook only,"
superseded in server scope by `K3`.

---

## 6. Payloads: schema and backend selection, not an exploit catalogue

Payloads vary by backend (different sleep syntax per DB engine; different command-exec shape
per OS). The design models **selection** generically; most checks ship no working strings.
The **injection family** is the exception: it ships working, non-destructive time/OAST probe
shapes in-box (decision 2026-12-26 in `decisions.md`). Other backends' real exploit lists
still come from user/plugin tables.

```rust
/// What the engine detected about the target, to pick payload shapes without
/// hardcoding. Populated by passive fingerprint checks + response observation.
pub struct BackendProfile {
    pub db: Option<DbFamily>,        // enum of families (opaque tags), not vendor exploits
    pub os: Option<OsFamily>,
    pub app_hints: Vec<Fingerprint>, // server header, framework cookies, error dialects
}

/// A probe shape is a template + where its detector-relevant marker goes. The
/// concrete bytes come from a data table keyed by (CheckId, channel, backend),
/// loaded from config/plugin — not compiled-in working exploits (the injection
/// family's own non-destructive time/OAST shapes are the exception; see §1, §13).
pub struct PayloadTemplate {
    pub id: PayloadTemplateId,
    pub applies: BackendMatch,       // which BackendProfile(s) this shape is for
    pub channel: Channel,            // the detector it feeds
    pub shape: TemplateShape,        // tokens: {MARKER}, {TOKEN}=OAST label, {DELAY}, {BASE}
    pub expect: ExpectHint,          // what the detector should look for (signature id, delay)
}
```

A check's `plan()` selects `PayloadTemplate`s whose `applies` matches the `BackendProfile`,
fills the template tokens (the OAST label for `{TOKEN}`, the baseline value for `{BASE}`),
and hands raw bytes to `insertion::build_request`, which encodes per point context. New
backends = new table rows; the check logic is unchanged. The repository ships **check logic
and templated shapes** — concrete intrusive strings for most backends live in a user-supplied
or plugin-supplied table. The **injection family** ships its canonical, non-destructive
time/OAST probe shapes in-box (decision 2026-12-26 in `decisions.md`); other working exploit
payloads are not shipped.

---

## 7. Active-scan control flow (`Command` / `EngineEvent`)

The scan runner mirrors the Ritual runner's **producer / workers / coordinator** (reuse, not
reinvent). It is driven from the TUI through `EngineHandle` and streams back `EngineEvent`s.

### 7.1 Lifecycle

```
TUI                          EngineHandle                     ScanRunner (tokio)
 │  user: "Run scan profile" │                                 │
 ├──scan_prepare(ScanConfig)─▶ validate + enumerate points +   │
 │                            │ Scope::is_in_scope(target) +    │
 │                            │ dedup → PreparedScan{decision}  │
 │◀──RequestId ──────────────┤  (EngineEvent::ScanPrepared{    │
 │                            │   decision, points, budget })   │
 │  Decision::NeedsConfirmation → confirm dialog (rule: no auto-send; Intrusive off) │
 ├──scan_confirm(id)─────────▶ PreparedScan::confirm() ────────▶ spawn producer/workers/coord
 │                            │                                 │ producer: for each in-scope
 │                            │                                 │   point × enabled check ×
 │                            │                                 │   ProbeStep → bounded job queue
 │◀─EngineEvent::ScanStarted ─┤                                 │ workers (N, pause gate, pacer):
 │◀─EngineEvent::ScanProgress ┤  (coalesced ≤ every 250 ms)     │   mint OAST token if needed →
 │◀─EngineEvent::ScanIssue ───┤  (one per raised Issue)         │   build_request → send →
 │◀─EngineEvent::OastInteraction (existing K4) → OOB correlation│   drive detector → judge → Issue
 │  user: pause/cancel        │                                 │ coordinator: progress, OOB
 ├──scan_pause(id)/cancel(id)─▶ watch::Sender / CancellationTok ▶   windows, pause/resume, end
 │◀─EngineEvent::ScanEnded ───┤  (Finished | Cancelled | Failed)│
```

New types:

```rust
// EngineHandle (hexe-tui engine) — request-id calls, like ritual_start/render:
fn scan_prepare(&self, config: ScanConfig) -> RequestId;
fn scan_confirm(&self, scan: ScanId) -> RequestId;   // after NeedsConfirmation
fn scan_pause(&self, scan: ScanId);                  // watch gate (reuse Ritual pattern)
fn scan_resume(&self, scan: ScanId);
fn scan_cancel(&self, scan: ScanId);                 // CancellationToken + DropGuard

// EngineEvent (hexe-core event.rs) — new #[non_exhaustive] variants:
ScanPrepared { scan: ScanId, decision: Decision, points: u32, budget: ScanBudget },
ScanStarted  { scan: ScanId, total_steps: u64 },
ScanProgress(ScanProgress),            // coalesced; sent/queued/issues/errors/skipped
ScanIssue(Box<Issue>),                 // full bytes already in history; summary carried
ScanEnded { scan: ScanId, end: ScanEnd },  // Finished | Cancelled | Failed(String)
```

### 7.2 Scheduling, mapped to existing patterns

- **Rate limiting:** the worker `Pacer` (Ritual `Delay::{None, Fixed, Random}`) and bounded
  concurrency cap total request rate; a scan-wide `ScanBudget { max_requests, max_duration,
  max_oob_wait }` hard-stops a runaway scan (→ `ScanEnded::Finished` with a "budget reached"
  note).
- **Cancellation:** one `CancellationToken` per scan; cancel aborts workers (drops in-flight
  sends and their connections at once) and closes OOB windows (→ `conclude(Cancelled)`,
  Inconclusive). Dropping the scan handle cancels (`DropGuard`), same as `AttackHandle`.
- **Per-target baseline caching:** `BaselineCache` keyed by (target, point identity) holds
  the unmodified response's status/length/body-hash/timing samples, measured once and shared
  by every detector on that point. Timing detectors re-sample baseline interleaved (jitter is
  time-varying) but reuse the cached mean as a prior. The cache is request-budget-bounded and
  dropped at scan end.
- **Insertion-point dedup (H2):** before enqueuing, points are reduced by a stable key
  (method + path template + `InsertionKind` + param name + check id), so the same parameter
  reachable from many history rows is scanned once; `Issue` **consolidation** merges issues
  with the same (check, asset, point) key, keeping the strongest verdict and appending
  evidence (one issue, many samples) rather than N duplicates.
- **Never blocks the UI:** all sends on tokio, all SQLite (history writes of probe exchanges,
  Issue persistence) on `spawn_blocking`; the runner only emits summaries on the bounded
  channel, full bytes go to history as a new `ToolSource::Scanner` row.

### 7.3 Passive checks slot in separately

Passive checks need no plan/confirm/budget. They run:

- **live**, as a hook on `EngineEvent::ProxyExchange` (in-scope rows only), fanning each
  observed exchange through every enabled `PassiveCheck::inspect`; and
- **on demand**, swept over a history query (`EngineHandle::scan_passive_history(query)`),
  for retroactive analysis.

Passive output is the same `Issue` stream (`EngineEvent::ScanIssue`) and the same dedup /
consolidation. Because passive checks are pure and never send, they carry no scope-consent
step (reading already-captured in-scope traffic), only the in-scope filter.

---

## 8. Registration boundary (I1): small, clean, versioned

`Check` and `Detector` are the two registration surfaces the scanner adds to the I1 plugin
boundary. Both are object-safe, operate on the core model (raw bytes, parsed fields,
`insertion`, `findings`), and only *declare* UI (engine ⟂ TUI holds). The registry follows
rule 8 — register returns a `Registration` handle whose drop deregisters, and unloading a
plugin drops all its handles.

```rust
/// Rule-8 registry. Built-in and plugin checks/detectors register identically.
pub struct ScanRegistry { /* checks by CheckId, detectors by DetectorId */ }

impl ScanRegistry {
    pub fn register_check(&self, check: Arc<dyn Check>) -> Result<Registration, ScanRegError>;
    pub fn register_detector(&self, detector: Arc<dyn DetectorFactory>) -> Result<Registration, ScanRegError>;
    pub fn checks(&self) -> impl Iterator<Item = &CheckMeta>;   // palette / Extensions tab
    pub fn detectors(&self) -> impl Iterator<Item = &DetectorMeta>;
}
```

- **Detectors register via a factory** (`DetectorFactory::make() -> Box<dyn Detector>`) because a
  `Detector` is stateful per probe step; the engine makes a fresh one per step.
- **Versioning:** `CheckMeta.api_version` / `DetectorMeta.api_version` carry an `ApiVersion`
  (semver of the scanner trait boundary). The registry refuses a check/detector built against
  an incompatible major version with a clear error, so a core change that alters the trait
  shape fails loudly at load rather than misbehaving at scan time. The boundary types
  (`Issue`, `Verdict`, `ProbeStep`, `InsertionPoint`, `findings::Evidence`) are the versioned
  contract; keep them minimal and additive.
- **Rhai bridge:** a Rhai script implements the same contract through a thin adapter —
  `rhai_check(meta, inspect_fn | plan_fn+judge_fn)` returns an `Arc<dyn Check>` that calls the
  script in the sandbox (op/time budget per the I1 decision); same for detectors. Native and
  scripted checks are indistinguishable to the engine. Hook panics are contained (I1 known
  issue "catch panics around extension hook futures") so a bad check never trips the
  terminal-restore panic hook.
- **Isolation:** the engine never hands a check a `net::Client` or `oast` handle; a check
  requests sends/tokens through the context, so a plugin cannot bypass scope, rate limits or
  budget, and a Rhai script never sees tokio.

---

## 9. Safety and authorized use

- **Scope.** Every active probe target is re-checked with the strict scanner variant
  (`Scope::is_in_scope` / `scope::check_tool_target`); out-of-scope → `NeedsConfirmation`,
  excluded → `Denied`. No probe is built for a denied target.
- **Confirm before active scanning.** `scan_prepare` → `scan_confirm` is the Ritual
  `PreparedAttack::confirm` handshake: nothing is sent before an explicit confirm (rule 9,
  "send-to never auto-sends"). The confirm dialog shows target, point count and budget.
- **Check classes.** `ScanClass::{Passive, Active, Intrusive}`. **Intrusive checks are never
  enabled by default** (`default_enabled = false` enforced for `Intrusive`); turning them on
  is a deliberate, separately-consented action. Passive is always safe (read-only).
- **Working exploits: benign markers for most checks, in-box probes for the injection
  family.** The repository ships check *logic* and *templated, backend-selected probe shapes*
  (§6). For most checks the concrete intrusive strings live in user/plugin tables; the
  **injection family** ships its canonical, non-destructive time/OAST probe shapes in-box
  (decision 2026-12-26 in `decisions.md`). No destructive shapes ship (`sleep`, lookup/fetch —
  never resource-exhaustion, file-destruction or reverse shells).
- **OOB privacy.** OOB probes reveal target IPs to the OAST server operator; this reuses the
  existing Oracle-tool privacy consent (K7) — the scanner does not add a second channel that
  escapes it.
- **Terminal safety.** A check panic is contained; a scan never leaves the terminal broken
  (the panic-hook guard restores regardless).

---

## 10. Trade-offs, alternatives rejected

- **Detector as a driven state object, not `fn judge(&Response) -> bool`.** A boolean judge
  cannot express the time-based statistic (needs N trials + baseline) or the async OOB flow
  (verdict arrives later, out of band). The driven-object shape (`requests`/`observe`/
  `observe_interaction`/`conclude`) lets all three channels share one trait honestly, and
  lets a fourth channel be added without touching checks. Cost: more moving parts than a
  pure function; justified by the control-flow differences the brief calls out.
- **Verdict is a three-state with evidence, not a bool or a bare enum.** `Suspected{score}`
  and `NotObserved{inconclusive}` are first-class so "one slow response" and "no interaction"
  cannot masquerade as Confirmed or as Safe. Rejected: a confidence float alone (loses the
  Inconclusive-vs-absent distinction the OOB channel requires).
- **Reuse `insertion` / `findings` / `oast` wholesale.** Rejected a scanner-local
  insertion-point type (violates rule 7), a scanner-local evidence type (V-phase says H1
  reuses `Evidence`), and a scanner-local interaction server (the whole point of Phase K). The
  scanner is an orchestration layer over existing engines.
- **Issues stay separate from Findings; conversion is one-way.** Rejected writing findings
  directly from the scanner: findings are curated, human-owned, Coven-synced; automated
  issues would pollute them. `OriginKind::ScanIssue` already reserves the crossing.
- **Engine owns sending; checks/detectors cannot.** Rejected handing plugins a `net::Client`.
  Centralising sends is what makes scope, rate limiting, budget and cancellation
  enforceable and keeps the Rhai sandbox off tokio. Cost: a slightly larger context API.
- **Scan runner clones the Ritual runner pattern** rather than sharing one generic runner.
  Rejected premature unification: the plans differ (attack = payload-set combinatorics;
  scan = point × check × escalating steps + OOB windows). They may converge later; for now
  duplication of the *shape* (not the code) is cheaper than a leaky abstraction.

---

## 11. Open questions (need repo conventions or user input)

1. **Verdict layer naming — RESOLVED (user decision 2026-11-10).** The scanner verdict layer
   is named **`Detector`** (`scanner::Detector`, with `ContentDetector` / `TimingDetector` /
   `OobDetector`); "Oracle" is dropped from scanner code and reserved exclusively for the
   OAST tool (§3). The user chose this clean-slate rename over the alternative of a
   namespaced `scanner::verdict::Oracle` trait. User-facing term: "detector"/"verdict
   source"; the OOB interaction server stays `hexe_core::oast`.
2. **H1 Issues vs V Findings reconciliation.** Confirmed direction: Issue → `FindingDraft`
   with `OriginKind::ScanIssue`, one-way, tester-initiated (matches V-phase "Conflicts" #4).
   Open: do we also show live Issues inside the Findings tab as an "unpromoted" bucket, or in
   a separate Scanner/Issues tab (checklist H1 adds "Services › Run scan profile")? Recommend
   a **separate Scanner issues surface**, promote into Findings — needs UX input (`docs/ux`).
3. **Scanner vs the deferred H+K joint track.** The roadmap develops `H1/H2/H4` together with
   `K3/K8` ("scanner OAST checks designed against the native server from the start"). Open:
   does the engine + direct/timing channels (no OOB) land first against interactsh (K2, which
   ships), with the OOB detector gated until `K3`? Recommend **yes** — build §12 phase 1–2 now,
   phase 3 with K3. Confirm the sequencing.
4. **Plugin boundary versioning.** `ApiVersion` on `CheckMeta`/`DetectorMeta` — open: semver of
   the scanner trait crate, or a dedicated `scanner-abi` version independent of the crate
   version? Recommend a **dedicated `ApiVersion` constant** bumped only on boundary changes,
   so unrelated core releases don't invalidate third-party checks. Needs the I1 author's call
   (shared with the HTTP-handler / context-menu surfaces).
5. **`ToolSource::Scanner` + history volume.** Probe exchanges go to history (evidence +
   replay) but an active scan can send thousands of requests. Open: a dedicated scanner
   history tag with its own retention/visibility (Logger G3 already tags by `ToolSource`), or
   a scan-local store? Recommend **tag `ToolSource::Scanner`, logged, with a Logger
   source-toggle** (G3 already reserves a "palette-visibility hook for Scanner source").
6. **Backend fingerprinting ownership.** `BackendProfile` (§6) needs DB/OS/framework
   fingerprints. Open: are these passive checks that populate a shared profile, or a separate
   fingerprint pass before active scanning? Recommend **passive fingerprint checks feeding a
   per-target `BackendProfile`** the active checks read. Needs agreement on where the profile
   lives (project state vs scan-local).

---

## 12. Phased implementation outline

1. **Engine + verdict model + direct channel (first).** `scanner::{Issue, Confidence,
   ScanClass}`, `Verdict`/`VerdictEvidence`, the `Check`/`PassiveCheck`/`ActiveCheck` traits,
   `scanner::Detector` with `ContentDetector`, the `ScanRunner` (producer/workers/
   coordinator over Ritual's pattern), `ScanBudget`, `BaselineCache`, dedup/consolidation,
   `EngineHandle::scan_*` + `EngineEvent::Scan*`, scope confirm handshake, `ToolSource::
   Scanner`. One or two built-in **active** content checks + the Issue→Finding map. *(H1 + H2
   core.)*
2. **Time-based channel.** `TimingDetector` (N trials, interleaved baseline, confidence
   threshold, `TimingEvidence`), `Decision::Suspected{score}` plumbing. Add timing escalation
   to an existing check's `plan()` — proves "new detector, no check rewrite."
3. **OOB channel (needs OAST; K-phase).** `OobDetector`, `OobCoordinator` over
   `oast::PollerHandle`/`PayloadMinter`, token mint → plant → send → collection window → async
   correlation via `EngineEvent::OastInteraction`, `NotObserved{inconclusive}`. Works against
   interactsh (K2) immediately; designed against native `hexe-oracle` (K3). *(H4 hook.)*
4. **Passive checks surface.** Live hook on `EngineEvent::ProxyExchange` + on-demand history
   sweep; a set of built-in passive checks (security headers, reflection, info-leak
   signatures) and fingerprint checks populating `BackendProfile`.
5. **Third-party extensibility (I1/I2).** Expose `ScanRegistry` on the plugin boundary;
   `Registration`-handle lifecycle; the Rhai adapter for `Check`/`Detector`; contained hook
   panics; one in-repo sample check and sample detector per the I2 "sample plugin per surface"
   requirement; `ApiVersion` gate.

Passive checks (step 4) can land earlier — they depend only on the Issue model (step 1) and
nothing else — but are listed after the active channels because the active engine is the
higher-risk surface to get right first. Third-party extensibility (step 5) is last: the
boundary should only be frozen and versioned once the built-in checks have exercised it.
