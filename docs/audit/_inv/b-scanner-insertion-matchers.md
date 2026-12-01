# Audit B — Scanner: Insertion Mode, Checks & Matchers (spec §5)

Code audited read-only at branch `main`. Spec: `docs/hexe-spec.md` §5 (lines 83–145).
Reviewed design: `docs/design/scanner.md` (Phase H + K hook) — a **reviewed design doc, not code**.
Anything present only in that design doc is marked **DESIGN-ONLY** and counts as Missing in code.

Key finding up front: the **insertion-point model exists and is solid** in `hexe-core`, but it serves
**Ritual** (the attack tool), not a scanner. There is **no scanner engine, no matcher/detector engine,
no calibration, and no insertion-mode reveal UI** in code. The scanner's verdict model lives only in
`docs/design/scanner.md`; the only code artifacts are **reserved metadata traits** in
`crates/hexe-core/src/plugin/scanner.rs` (explicitly "not built, Phase H") and a **placeholder TUI tab**
in `crates/hexe-tui/src/tools/scanner.rs`.

Note: spec §5 and the design doc **diverge on the verdict model itself** (see the DIVERGENT row at the
end): spec says six `matcher`s each `evaluate(ctx) -> Verdict{matched,confidence,evidence,matcher}`; the
reviewed design collapses these into **three `Detector` channels** (Content/Timing/Oob) returning a
three-state `Verdict{Confirmed|Suspected|NotObserved}` via `observe`/`conclude`. The design supersedes the
spec per user decision 2026-11-10 (`scanner.md` §11 q1), but neither is built.

## Insertion mode

| Feature | Spec § | Status | Code references | Notes/divergences |
|---|---|---|---|---|
| Insertion-point model (byte range + encoding) | §5 | Implemented | `crates/hexe-core/src/insertion/mod.rs:91` (`InsertionPoint`), `:247` (`InsertionPoints` validated set), `encoding.rs` | Clean-room, well-tested (`insertion/tests.rs`). This is CLAUDE.md rule 7, shared with Ritual/Scanner. |
| Automatic point discovery | §5 | Implemented | `insertion/discover.rs:69` (`discover`), `:75` (`discover_with`) | Discovers points today — see next rows for coverage. |
| Discover: query param values | §5 | Implemented | `discover.rs:94-103` (`QueryParamValue`) | Value only; valueless `?flag` skipped. |
| Discover: body form param values | §5 | Implemented | `discover.rs:167` (declared UrlEncoded), `:191` (sniffed form) | |
| Discover: cookie values | §5 | Implemented | `discover.rs:121-130` (`Cookie`) | |
| Discover: path segments | §5 | Implemented | `discover.rs:85-93` (`PathSegment`) | |
| Discover: JSON body nodes | §5 | Implemented | `discover.rs:257` (`json_points`): string/number/literal leaf values, named by key | Spec wants `body.json.key` AND value; code points at **values only** (keys not injectable), no json-path. |
| Discover: multipart part bodies | §5 | Partial | `discover.rs:237` (`multipart_points`, `MultipartValue`) | Part *body* only; part name/filename/headers not points. No `body.multipart.*` sub-taxonomy. |
| Discover: header values (incl. custom) | §5 | Partial | `discover.rs:105-120` opt-in via `DiscoverOptions{headers}`; `SKIPPED_HEADERS` `:15` | Header values only when `headers:true`; framing/routing/hop-by-hop + Cookie skipped. No custom-vs-standard distinction (spec `header.value:custom` for 403-bypass). |
| Discover: Host header ("Host injection") | §5 | Divergent | `discover.rs:15` lists `host` in `SKIPPED_HEADERS` (never auto-discovered); selectable via `classify_selection` (`mod.rs:225-240`) only | Spec names `header:Host` as a first-class context (Host injection). Code never auto-offers Host; it is reachable only as a manual Ctrl+I selection, typed `InsertionKind::Header`. |
| Selection → point (Ctrl+I token recognition) | §5 / §9 rule | Implemented | `mod.rs:179` (`from_selection`), `:205` (`classify_selection`) | Recognises token exactly; falls back to `Custom`. Wired to Ritual (`Action::SendToRitual`, `action.rs:250`). |
| **Ctrl-reveal: hover a request, press Ctrl → highlight context-aware points** | §5 | **Missing** | No code. No `insertion::`/`discover`/`InsertionPoint` use in `crates/hexe-tui/src` except Ritual form (`tools/ritual/form.rs`, `mod.rs`). | The spec's hover+Ctrl reveal UI does not exist. The editor has no insertion-point overlay/hover mode. |
| **Dropdown = join (checks ∩ hovered context)** | §5 | **Missing** | none (UNVERIFIED — no checks registry to join against) | Needs both a check registry and the reveal UI; neither exists. |
| **Insertion-point detectors pluggable (same interface as checks)** | §5 | **Missing / DIVERGENT** | `discover_with` is a fixed function, not a trait/registry; `plugin/scanner.rs` defines Check/Detector metadata but **no** insertion-detector surface | Spec requires detectors be pluggable like checks "so the community can add GraphQL/JWT/protobuf". Code hardcodes discovery; the plugin boundary (`plugin/scanner.rs`) reserves checks + verdict detectors but **not** insertion-point detectors. |
| Click point → "quick scan for → path traversal" (+ optional recipe) | §5 | **Missing** | none | No scan-launch-from-point path; Transmuter recipes exist separately. |

## Context taxonomy (spec §5 hierarchical labels, reused for `rewrite` addressing)

| Spec label | Status | Code references | Notes |
|---|---|---|---|
| Taxonomy shape (hierarchical dotted labels) | **Divergent** | `insertion/mod.rs:40` `InsertionKind` is a **flat enum** (`QueryParamValue`, `BodyParamValue`, `Cookie`, `Header`, `PathSegment`, `JsonValue`, `MultipartValue`, `Custom`) | Code has 8 flat kinds, not the hierarchical `a.b.c` scheme. No sub-qualifiers. |
| `path.segment` / `path.full` | Partial | `InsertionKind::PathSegment` (`mod.rs:49`) | segment only; no `path.full`. |
| `param.name` / `param.value` | Partial | `QueryParamValue`, `BodyParamValue` (values) | **names are never points**; spec wants `param.name`. |
| `body.form.name` / `body.form.value` | Partial | form value points (`discover.rs:217`) | value only. |
| `body.json.key` / `body.json.value` (+ json-path) | Partial | `JsonValue` values (`discover.rs:257`) | no key injection, **no json-path addressing**. |
| `body.xml.*` | **Missing** | none | XML body not tokenized for points. |
| `body.multipart.*` | Partial | `MultipartValue` (part body) | only part body; no `.name`/`.filename`/`.headers`. |
| `header.name` / `header.value` (+ `:custom`/`:standard`/`header:Host`) | Partial | `Header` (`mod.rs:48`), discover `:105` | value only, **no name points, no `:custom`/`:standard`/`:Host` qualifiers**. |
| `cookie.name` / `cookie.value` | Partial | `Cookie` (value) | value only; no `cookie.name`. |
| `jwt.claim` | **Missing (DESIGN/later)** | none | spec: "later, via plugins". |
| `graphql.field` | **Missing (DESIGN/later)** | none | spec: "later, via plugins". |
| `protobuf.field` | **Missing (DESIGN/later)** | none | spec: "later, via plugins". |
| Taxonomy reused as `rewrite` addressing scheme (§6) | **Missing** | none | No rewrite/addressing consumer of `InsertionKind`; `InsertionPoint.name` is display text (`path[n]`, key name), not a stable address. |

## Matchers / detection contract (`evaluate(ctx) -> Verdict`)

| Feature | Spec § | Status | Code references | Notes/divergences |
|---|---|---|---|---|
| Matcher engine (`evaluate(ctx) -> Verdict`) | §5 | **Missing** | **UNVERIFIED** — no matcher type, no `evaluate`, no `ctx` struct anywhere in `crates/*/src` | Spec's `ctx={baseline,controls[],test,payload,insertion,timing,oast[]}` and `Verdict{matched,confidence,evidence,matcher}` are absent from code. |
| `reflect` matcher | §5 | **Missing** | none in code; closest is DESIGN `ContentDetector` (`scanner.md:305`) | A passive reflection *check* is only listed as a future built-in in the design (`scanner.md:643`). Plugin demo (`plugin/demo.rs`) is a header-scan demo, not a matcher. |
| `signature` matcher | §5 | **Missing** | none | DESIGN-ONLY (Content/error-signature, `scanner.md:305,313`). |
| `diff` matcher | §5 | **Missing** | none | DESIGN-ONLY (content length/marker delta). |
| `time` matcher | §5 | **Missing** | none | DESIGN-ONLY `TimingDetector` (`scanner.md`; `plugin/scanner.rs:85`). Timings plumbed (`net::Client` `Timings`) but unused for detection. |
| `callback` matcher (reads Oracle/OAST) | §5 / §9 | **Missing (engine)** | OAST tool exists (`hexe-core/src/oast/`); no matcher consumes it | DESIGN-ONLY `OobDetector` (`plugin/scanner.rs:91`, `scanner.md:318`). OAST correlation infra is built; the detection link is not. |
| `anomaly` matcher | §5 | **Missing** | none | DESIGN-ONLY. |
| `Verdict` type (`{matched,confidence,evidence,matcher}`) | §5 | **Missing / DIVERGENT** | DESIGN `scanner.md:209` `Verdict{Confirmed\|Suspected{score}\|NotObserved}` + `VerdictEvidence` `:234` | Neither in code. Design's Verdict shape differs from spec's (see DIVERGENT row below). Code only has unrelated `plugin::scanner::{Confidence,IssueMeta}` reserved metadata (`plugin/scanner.rs:96,109`). |

## Calibration & matcher expression

| Feature | Spec § | Status | Code references | Notes/divergences |
|---|---|---|---|---|
| Mandatory calibration (baseline + 1–2 benign controls before payloads) | §5 | **Missing** | none in code | DESIGN has `Baseline` in `VerdictEvidence` (`scanner.md:237`) and a baseline cache (`scanner.md:473`), but no control-request calibration is implemented. #1 spec correctness requirement — absent. |
| Matcher **expression** (`[check.detect] mode=any\|all`, `[[detect.of]]`, weights) | §5 | **Missing** | none | No TOML schema, no check definition parsing, no weighted blend. DESIGN sketches escalation order (`scanner.md:313`) but not the any/all weighted expression. |
| Weighted confidence blend / finding ranking by weight | §5 | **Missing** | none | DESIGN `Confidence`/`Certainty` three-states exist on paper only. |

## Scanner engine itself

| Feature | Spec § | Status | Code references | Notes/divergences |
|---|---|---|---|---|
| `hexe_core::scanner` engine module | §5/§6 | **Missing** | No such module. Only `crates/hexe-core/src/plugin/scanner.rs` (`plugin/mod.rs:47`), which states "The scanner engine is not built (Phase H)" (`plugin/scanner.rs:5`). | Reserved metadata only: `ScanClass`, `CheckMeta`, `DetectorMeta`, `DetectorKind`, marker traits `ContentDetector`/`TimingDetector`/`OobDetector`. No runnable engine. |
| TUI Scanner tab | §5 | **Missing (placeholder)** | `crates/hexe-tui/src/tools/scanner.rs:1` ("placeholder panes until H1") | Two empty panes ("Scan tasks", "Issues"); no logic. |
| `check` single/sequence model (§6) | §6 | **Missing** | none (DESIGN `scanner.md:143` `PassiveCheck`/`ActiveCheck`) | Out of §5 scope but confirms no check framework exists. |
| Scan runner (producer/workers/coordinator) | §5 (design) | **Missing / DESIGN** | DESIGN reuses Ritual `runner.rs` shape (`scanner.md:58`) | **`crates/hexe-core/src/ritual/runner.rs` is the Intruder-style attack runner, NOT the scanner check/matcher framework.** Ritual consumes the same `InsertionPoints` but has no detection/verdict layer — it reports raw results, grep rules only (`ritual/grep.rs`). |
| `actions/scan.rs` | — | n/a | `crates/hexe-core/src/actions/scan.rs:1` | **Not the §5 scanner.** This is "Scan with nmap…" (L9) launching external nmap profiles. Named "scan" but unrelated to checks/matchers. |

## Cross-cutting DIVERGENT flags (both sides disagree)

| Topic | Spec says | Design/code says | Code ref |
|---|---|---|---|
| Verdict model | 6 `matcher`s, each `evaluate(ctx)->Verdict{matched:bool,confidence,evidence,matcher}` | 3 `Detector` channels (Content/Timing/Oob), `observe`/`conclude`, `Verdict` = three-state `Confirmed\|Suspected{score}\|NotObserved` | `scanner.md:209,264`; `plugin/scanner.rs:56` (`DetectorKind` = 3 channels) |
| Term "oracle" | spec renames matcher's old "oracle" → `matcher` | design/code rename verdict component → `Detector`; "Oracle" reserved for OAST | `plugin/scanner.rs:8`, `scanner.md:65` |
| Insertion kinds | hierarchical extensible dotted taxonomy | flat 8-variant enum, names are display strings | `insertion/mod.rs:40` |

Both the spec and the reviewed design agree the engine is unbuilt (Phase H); the divergence above is in the
*target* model, so whoever builds it must reconcile spec §5 with `scanner.md` first.
