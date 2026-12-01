# Matchers — the detection primitive

Domain reference for HEXE's detection layer (spec §5). Status tags: **EXISTING** (code on
`main`, cited), **NEW-PER-SPEC** (specified, not built), **DIVERGENT** (spec and the reviewed
design disagree). Sources: `docs/hexe-spec.md` §5 (lines 107–145), `docs/design/scanner.md` §3–§5,
`docs/audit/feature-inventory.md` §5.

> **Status up front (M4, built 2026-11-14):** the matcher engine is **EXISTING** in
> `hexe_core::matcher` (`crates/hexe-core/src/matcher/`). The flat 6-matcher model is implemented:
> [`Matcher::evaluate(&MatchCtx) -> Verdict`](../../../crates/hexe-core/src/matcher/mod.rs), the six
> built-ins (`matcher/builtins/{reflect,signature,diff,time,callback,anomaly}.rs`), calibration
> (`matcher/calibrate.rs`), the matcher expression (`matcher/expr.rs`) and the store-backed
> `HitRecord` (`matcher/hit.rs`). Matchers register through the same `Registration`-handle boundary
> as insertion detectors (`PluginRegistry::register_matcher`, `plugin/registry.rs`); the reserved
> `DetectorKind`/`DetectorMeta`/`ContentDetector`/`TimingDetector`/`OobDetector` markers are **gone**
> — `plugin/scanner.rs` now re-exports `matcher::{Matcher, MatcherKind, MatcherMeta}`. `Confidence`
> and `IssueMeta` stay reserved for M5/M6. The brief's "Model B / Detector" design (below) is
> **superseded** per CLAUDE.md "Scanner design decisions 2026-11-14". What remains NEW-PER-SPEC: the
> `[[detect.of]]` TOML loader and the scan runner that *sends* controls/probes (M5/M6).

---

## 1. Two competing models — RESOLVED 2026-11-14 (Model A built)

> **Resolved:** **Model A (the flat 6-matcher spec model) won and is built** (M4), per CLAUDE.md
> "Scanner design decisions 2026-11-14". Model B (the 3-channel `Detector`, three-state verdict) is
> **superseded** and its reserved markers removed from code. The reconciliation table below is kept
> for history only.

Spec §5 and the reviewed design `scanner.md` described **different detection models**.

### Model A — spec §5 "matchers" (NEW-PER-SPEC, the brief's model)

- Six **matchers**, each implementing `evaluate(ctx) -> Verdict`.
- `ctx = { baseline, controls[], test, payload{raw,transformed}, insertion, timing, oast[] }`.
- `Verdict = { matched: bool, confidence: 0..1, evidence: [...], matcher: id }`.
- The word "oracle" was renamed → **`matcher`** (the schema term); "Oracle" is now the OAST server.
- A check references a **matcher *expression*** (see `checks.md` §detect), not one matcher.

| matcher | fires when | key args |
|---|---|---|
| `reflect`   | payload/canary echoed in response | `where` (body/headers), `decoded` (pre-encoding form) |
| `signature` | regex/string set matches | `patterns`, per-pattern weight |
| `diff`      | test diverges from baseline beyond control noise | `dimensions`: status, length, body-similarity |
| `time`      | test RTT exceeds baseline by the injected delay | `threshold`, `samples` |
| `callback`  | out-of-band hit carries the injected token (**reads Oracle/OAST, §9**) | `channels`: dns/http |
| `anomaly`   | status/length/type outside control distribution | (broad fuzzing) |

### Model B — design `scanner.md` "Detectors" (NEW-PER-SPEC, DIVERGENT, the supraseding model)

- Three **channels / Detectors**, not six matchers: `ContentDetector` / `TimingDetector` /
  `OobDetector` (`DetectorKind::{Content, Timing, Oob}`, **EXISTING** as an enum in
  `plugin/scanner.rs:60`).
- A `Detector` is a **driven state object**, not `fn judge(&Response) -> bool`, because the three
  channels have different control flow (sync deterministic / sync statistical / async decoupled)
  (`scanner.md:254`). Trait (`scanner.md:264`):
  `meta()`, `requests(step, baseline) -> DetectorPlan`, `observe(&mut, sent) -> DetectorProgress`,
  `observe_interaction(&mut, hit) -> DetectorProgress` (OOB only), `conclude(reason) -> Verdict`.
- **`Verdict` is three-state, never a boolean** (`scanner.md:209`):
  `Confirmed | Suspected{ score: f32, reason } | NotObserved{ inconclusive: bool }`, carrying
  `channel: Channel` and `VerdictEvidence { probe, baseline[], timing?, interactions[],
  highlights[] }` (`scanner.md:234`). "One slow response" / "one missing interaction" can never
  masquerade as Confirmed or Safe.

### How the six map onto the three (the reconciliation)

| spec matcher | design channel | note |
|---|---|---|
| `reflect`, `signature`, `diff`, `anomaly` | **Content** (`ContentDetector`) | status/body markers/error signatures/length vs baseline; `Confirmed` on signature, `Suspected{score}` on a delta |
| `time` | **Timing** (`TimingDetector`) | N trials + interleaved baseline + confidence threshold; synchronous but multi-send |
| `callback` | **Oob** (`OobDetector`) | the async, decoupled channel; **reads Oracle/OAST** |

The design folds four content-ish matchers into one `ContentDetector` and makes the `matched:bool
/ confidence:0..1` pair a richer three-state decision. **Open reconciliation points:** (a) the
spec's per-matcher granularity (`reflect` vs `signature` vs `diff` vs `anomaly`) vs the design's
single Content channel — a check still needs to say *which* content test to run; (b) spec's flat
`confidence: 0..1` vs design's `Decision` + `Suspected{score}` + `Confidence{Certain|Firm|
Tentative}` (two confidence notions: per-detector `Decision` vs per-Issue `Confidence`,
`scanner.md:135`); (c) spec's matcher *expression* (`mode=any|all`, weights) vs design's
escalation list (ordered `ProbeStep`s, stop at first `Confirmed`). See `checks.md` §detect.

---

## 2. The `evaluate(ctx) -> Verdict` contract — **EXISTING** (`matcher/{ctx,verdict,hit}.rs`, M4)

(Model A, spec §5.) A matcher is a pure decision over a context bundle
(`MatchCtx`, `matcher/ctx.rs`). Timing is carried **per `Observation`** (not one top-level field):
`time` needs a baseline distribution and one-or-more test samples, and `test` is a response-**set**
(`Vec<Observation>`) under parallel steps. Fields:

- `baseline` — the unmodified request's response (status/length/body/timing).
- `controls[]` — 1–2 benign canary responses (from calibration, §3).
- `test` — the probe response. **Open (spec §6 wrinkle):** under parallel steps `ctx.test`
  becomes `test[]` (a response-set), which ripples into the evidence format — **unresolved**.
- `payload { raw, transformed }` — the payload before/after its recipe (cross-ref §7
  transmutations; `transformed` exists today only as Ritual's `Processor` output,
  `ritual/process.rs`, not as a matcher input).
- `insertion` — the point hit (EXISTING `insertion::InsertionPoint`).
- `timing` — RTT samples (EXISTING: `net::Client` returns `Timings{ttfb,total}`, **plumbed but
  unused for detection**).
- `oast[]` — correlated out-of-band interactions (EXISTING `oast::InteractionSummary`; the
  detection link is NEW).

`Verdict` carries `evidence` as the store-backed `HitRecord` (`matcher/hit.rs`): `matcher_id`,
`confidence`, `txns: Vec<TransactionId>`, `spans: Vec<EvidenceSpan{txn, which: Side, byte_range}>`,
`set_summary?`. `which` reuses `findings::Side` so a promoted finding shares the request/response
model; `TransactionId` is a bare i64 newtype with `From<HistoryId>` (F1). A single pair is a
length-1 `txns`; a parallel response-set is N with a `SetSummary{total, matched, note?}`.

---

## 3. Calibration — **EXISTING** data model/noise logic (`matcher/calibrate.rs`, M4); sending is M5

Before firing payloads, a check sends the original value **plus 1–2 benign canary controls**, so
`diff`/`anomaly` ignore CSRF tokens, timestamps and dynamic junk. M4 implements the **data model +
control-noise logic** (`Calibration::from_ctx` over the baseline+control observations already in the
`MatchCtx`): observed status set, `LengthStats{min,max,mean,stdev}` with a `noise_margin` (range +
3σ), observed media types, and a `similarity_floor` = the lowest pairwise body trigram-Jaccard among
controls. `diff`/`anomaly` treat a test within that margin/floor as noise. M4 does **not send** the
controls — the M5 check runner does (cost model `steps × control_samples × payloads`, `checks.md`
§calibration).

---

## 4. Matcher expression (mode / weights) — **EXISTING** (`matcher/expr.rs`, M4); TOML loader is M5

A check references an **expression**, not one matcher (blind SQLi = `time OR callback OR
signature`):

```toml
[check.detect]
mode = "any"          # any | all
  [[check.detect.of]]
  type = "signature"
  patterns = ["<id>"]  # (ref described at schema level only; no exploit strings)
  weight = 1.0
  [[check.detect.of]]
  type = "time"
  threshold_ms = 5000
  samples = 2
  weight = 0.8
```

- Combined confidence = **weighted blend**; `mode` decides whether one hit suffices.
- Weights also **rank findings** (a `signature` hit outranks a lone `diff`).

`MatcherExpr{mode: Any|All, of: Vec<WeightedMatcher>}::evaluate(ctx) -> ExprOutcome{matched,
confidence, evidence, ranked}` is implemented (`matcher/expr.rs`): weighted mean of confidences
(under `any`, blended over the matched members only so a lone miss does not drag it down), `matched`
per mode, merged `HitRecord` evidence, and members ranked by `weight × confidence`. **Still NEW:**
the TOML `[check.detect]`/`[[detect.of]]` deserializer that builds configured matcher instances
(M5). The superseded design's escalation order (`scanner.md:313`) is dropped.

---

## 5. `callback` depends on Oracle (§9) — **EXISTING consumer** (`matcher/builtins/callback.rs`, M4)

The `callback` matcher is the only matcher with an external dependency: it reads the **Oracle**
(OAST) subsystem. M4 implements the consumer side: `OastSignal{channel: OobChannel(Dns|Http), token,
interaction_id, observed, txn}` with `OastSignal::from_interaction(&oast::Interaction, token)` (the
`ctx.oast` list), and `CallbackMatcher` fires on a signal of an accepted channel carrying the
`callback_token` (equal token or token-in-observable), confidence 0.95; a miss is **inconclusive,
never "safe"**. The matcher **never holds an OAST handle** (isolation). **Still NEW (M5/M8):** the
runner that mints a payload per probe, arms the `CollectionWindow`, correlates
`EngineEvent::OastInteraction` back to the probe and builds the `OastSignal`s.

- EXISTING substrate: `hexe_core::oast` (interactsh + native backends, poller, payload registry,
  own SQLite store `hxoa`) and `ritual::oracle::PayloadMinter` (`ritual/oracle.rs`) which already
  mints one OAST payload per request and correlates it to a result row (K6). Correlation-id tag
  `hexe-oast-correlation-v1` (never changed).
- NEW-PER-SPEC flow (`scanner.md` §5): the OOB detector mints a `Payload` per probe, plants its
  label at the insertion point (encoded by the point), the engine arms a `CollectionWindow`,
  `EngineEvent::OastInteraction` (EXISTING K4 poller event) routes correlated `Interaction`s to
  `observe_interaction`, and `conclude` yields `Confirmed` (with the interaction record) or
  `NotObserved{ inconclusive: true }` — **inconclusive, never "safe"**. If OAST is
  disabled/unreachable the OOB step is **skipped with a recorded reason**, and the check falls
  back to lower channels (H4 hook).
- The OOB detector **never** talks to a collaborator server directly — it drives `oast`, so
  interactsh (K2) and native `hexe-oracle` (K3) swap underneath with no scanner change.

---

## Cross-references (for dependencies.md)

**Within this trio:**
- `checks → matchers` — a check's `[check.detect]` (single) / `detect.on` (sequence) names the
  matcher **expression**; `detect.on` picks which step's response the matcher judges. See
  `checks.md`.
- `matchers → scanner` — the engine owns sending and *drives* the detector state object; a matcher
  never holds a `net::Client`/`oast` handle (isolation, `scanner.md` §8). See `scanner.md` §4.

**Outward edges:**
- **matcher.callback → oracle (OAST)** — EXISTING `oast` + `ritual::oracle::PayloadMinter`; NEW
  detection wiring (§5 above). The headline reason-to-switch feature.
- **matcher.time → request engine** — EXISTING `net::Client` `Timings{ttfb,total}`; plumbed,
  unused for detection today.
- **matchers → insertion** — `ctx.insertion` is the EXISTING `insertion::InsertionPoint`; the
  probe is `build_request`-spliced and context-encoded.
- **matchers → transmutations** — `ctx.payload.transformed` is the recipe output (§7 EXISTING
  `recipe`/`transmuter`; `transformed` currently materialised only by Ritual's `Processor`).
- **matchers → storage (origin_ref)** — `Verdict.evidence` reuses EXISTING
  `findings::{Evidence, Highlight}`; a Confirmed verdict's probe/interaction pins become an
  `Issue`'s evidence, promoted via `OriginKind::ScanIssue` (one-way). See `scanner.md` storage edge.
- **Nearest built analog:** Ritual `grep.rs` (`GrepMatch`/`GrepExtract`, regex over responses) is
  the closest existing response-inspection code, but it is **display/result-row only** — it makes
  no verdict and feeds nothing back. Not a matcher.
