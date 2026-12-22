# Scanner

> Core bet #2: **a scanner you can extend** — not through a bigger detection core, but by
> making the whole thing *pluggable and composable*. Insertion mode turns any
> request byte-range into a scannable point; a flat set of six matchers decides whether a probe
> worked; checks are TOML, not code. **Payloads stay dumb; detection lives in the matchers.**

Spec: `docs/hexe-spec.md` §5 (matchers) and §6 (checks). Engine: `crates/hexe-core/src/{insertion,matcher,scanner}/`. UI: `crates/hexe-tui/src/tools/{insertion,scanner}/`.

---

## Purpose

HEXE's scanner is built as a **framework**, not a fixed detection engine. The three
differentiators over a monolithic scanner:

1. **Insertion mode** — reveal the real injection points of a request (path segments, query/body
   values, JSON leaves, cookies, opt-in headers) as byte-exact overlays, then quick-scan the one
   under the cursor. The same model drives Ritual, so there is one insertion-point truth
   (CLAUDE.md rule 7).
2. **Six orthogonal matchers** — `reflect`, `signature`, `diff`, `time`, `callback`, `anomaly` —
   each a pure `evaluate(ctx) -> Verdict`, combined by a weighted *expression* so a check says
   "`time OR callback OR signature`" without hardcoding control flow.
3. **Checks as data** — a check is a TOML file (`kind = single | sequence`) layering three
   independent pieces on the shared send engine: dumb payload strings, an optional transmutation
   recipe that shapes them, and a detect expression that judges them. Built-ins and third-party
   checks load identically through the plugin boundary.

## How it works

### Insertion model (the substrate)

`insertion::InsertionPoint` (`crates/hexe-core/src/insertion/mod.rs`) is a byte `span` in a
request template plus the `Encoding` a *raw* payload needs before it is spliced in, tagged with a
hierarchical `Context`. `InsertionPoints` validates the set: every span in bounds, on a UTF-8/CRLF
boundary, sorted, pairwise non-overlapping. `discover_with` (`insertion/discover.rs`) walks a
parsed request and emits points — path segments, query/form/multipart values, JSON leaf values
(each carrying a json-path), cookie values, and *opt-in* header values classified
`:standard`/`:custom`; `Host` is reachable only by an explicit `Ctrl+I` selection
(`Context::HeaderHost`). `build_request` (`insertion/mod.rs`) splices encoded payloads in one pass.

**The context taxonomy** `insertion::Context` (`mod.rs:134`) is the load-bearing idea: dotted,
hierarchical labels — `path.segment`, `param.value`, `body.json.value`, `header.value:custom`,
`header:Host`, `cookie.value`, plus reserved `jwt.claim`/`graphql.field`/`protobuf.field` and
`Plugin(label)` — that double as both a *detector output* and a *rewrite addressing scheme*. A
`ContextQuery` (`mod.rs:426`) matches checks to points: a shorter query is broader (`header`
matches every header context), so `contexts_match` (`mod.rs:509`) is a single containment test.
Discovery is itself **pluggable**: `plugin::InsertionDetector` emits `DetectedPoint`s and registers
through the rule-8 `Registration` boundary; `BuiltinInsertionDetector` wraps `discover_with`, so a
community GraphQL/JWT detector loads exactly as the built-in does.

### The six matchers (the detection primitive)

A matcher (`matcher::Matcher`, `crates/hexe-core/src/matcher/mod.rs:114`) is a **pure decision**
over a `MatchCtx` bundle — `baseline`, benign `controls[]`, the `test` response-set, the
`payload{raw,transformed}`, the `insertion` point, `timing` samples and correlated `oast[]`
interactions. It returns a `Verdict { matched: bool, confidence: 0.0..=1.0, evidence, matcher }`
(`matcher/verdict.rs`), where `evidence` is the store-backed `HitRecord` (`matcher/hit.rs`) shared
with findings, Canary and Apprentice. The matcher **never holds a `net::Client` or `oast` handle** —
the runner owns all sending and OAST correlation; the matcher only judges. The six (`MatcherKind`,
`mod.rs:44`; built-ins in `matcher/builtins/`):

| matcher | fires when |
|---|---|
| `reflect`   | the payload/canary is echoed in the response |
| `signature` | a regex/string set matches |
| `diff`      | the test diverges from the baseline beyond control noise |
| `time`      | the test RTT exceeds the baseline by the injected delay |
| `callback`  | an out-of-band interaction (Oracle/OAST) carries the injected token |
| `anomaly`   | status/length/type falls outside the control distribution |

**Calibration is mandatory for the statistical matchers.** `matcher::Calibration`
(`matcher/calibrate.rs`) derives a control distribution — status set, `LengthStats` with a
`noise_margin` (range + 3σ), observed media types, a trigram-Jaccard `similarity_floor` — from the
baseline plus 1–2 benign canary controls, so `diff`/`anomaly` ignore CSRF tokens, timestamps and
dynamic junk rather than flagging them.

**The matcher expression** `matcher::MatcherExpr` (`matcher/expr.rs:55`) is what a check actually
references — `mode = any | all` over a weighted set of matchers. `evaluate` (`expr.rs:69`) returns
a blended confidence (weighted mean over matched members under `any`, so a lone miss does not drag
it down), decides `matched` per mode, merges the members' `HitRecord` evidence, and ranks members
by `weight × confidence` so a `signature` hit outranks a lone `diff`. `callback` is the only
matcher with an external dependency: it reads correlated `OastSignal`s from `ctx.oast` and treats a
miss as **inconclusive, never "safe"**.

### Checks (single & sequence)

`scanner::Check::from_toml` (`crates/hexe-core/src/scanner/check.rs:157`) loads a check with
`deny_unknown_fields` and positioned TOML errors. `kind = "single"` is a **degenerate one-step
sequence**: the loader synthesises one `insertion` step and the runner always drives a sequence —
**one execution path** (`scanner/mod.rs`). A check declares `contexts` (the taxonomy labels it
targets, the join key for the reveal dropdown), dumb `payloads` (inline or `@file`), an optional
`recipe` that shapes them *before* the point's `Encoding` escapes them, a `[check.detect]`
expression, and `[check.run]` (`calibrate`, `control_samples`, `max_requests`). A `sequence`
threads ordered `CheckStep`s (`check.rs:99`) with exactly one `insertion` step; `detect.on` names
which step's response the matcher judges (so a prototype-pollution poison planted in step 1 can
surface in step 2 — native, not a hack); `capture → rewrite` binds a captured token to a later
step by its **taxonomy label** (one taxonomy, two jobs); a `required = true` capture that produces
nothing yields `inconclusive`.

### The scan runner (scope-attached)

`scanner::ScanRunner` (`scanner/runner.rs:121`) **consumes, never reimplements** the crate's
engines: F2 `send::SendEngine` runs the steps (capture/rewrite, shared cookie jar, the four send
modes and the single-packet race), M4 `matcher` judges, F3 `insertion` places payloads, F1
`history` persists every probe as a `ToolSource::Scanner` row with an `origin_ref`
(`scan/check/step`). **Scope is always attached** — `with_scope` + a `has_scope` `debug_assert`
(`runner.rs:160`/`175`), and every probe target is re-checked against the strict scope variant
before it is sent. A matched run produces an `Issue` (`scanner/outcome.rs`) which promotes **one-way**
to a `FindingDraft` (`OriginKind::ScanIssue`); the scanner never writes `findings` directly.

### Scanner UI & results

Reveal is **`F9`** (`insertion.toggle`) or the pointer — not a bare Ctrl, which terminals do not
deliver. `tools::insertion::InsertionView` (`crates/hexe-tui/src/tools/insertion/mod.rs:37`)
attaches to whatever request editor is focused (Recast, Proxy detail); it paints
`OverlayKind::Candidate` overlays, records one hit region per visible cell-run
(`Editor::point_cells`) and a legend naming the hot point's taxonomy label. `Tab`/`Shift+Tab` move
between points, `Enter`/`Space` open the dropdown, `s` repeats the last scan.

**The dropdown is a join.** `tools::insertion::dropdown` (`mod.rs:257`) renders
`scanner::CheckRegistry::checks_for(&point.context)` (`scanner/registry.rs:68`) — the checks whose
`contexts` intersect the hovered point's context (`contexts_match`), severity-ordered, each a
"Quick scan for …" row firing `Action::InsertionScan`. A context with no match shows a
`no checks for <label>` header, never an empty popup. The scan runs off-thread via
`EngineHandle::scan_quick` (`crates/hexe-tui/src/engine/scanner.rs:106`), which builds the
scope-attached `ScanRunner` and streams `EngineNotice::Scan` (`Started`/`Issue`/`Ended`). The
`tools::scanner` results tab (`crates/hexe-tui/src/tools/scanner/`) is a **pure consumer** of those
notices: Scan tasks with live state, matched Issues with severity/confidence/context, and an
Issue-detail viewer showing the triggering message with the evidence span overlaid (loaded via
`load_history`). It never sends traffic — it only cancels and navigates.

## Design choices & rationale

- **Payloads-dumb / detection-in-matchers.** Three orthogonal pieces — dumb strings, a recipe that
  transforms them, a matcher that judges them — mean a new payload needs no new code and a new
  detection idea is a new matcher, not a fork of a check. The repo ships check *logic* and
  templated payload *shapes*, never working exploit strings.
- **The flat-6-matcher model superseded the 3-channel Detector design (2026-11-14).** An earlier
  reviewed design (`docs/design/scanner.md`) folded detection into three driven state objects
  (`Content`/`Timing`/`Oob`) with a three-state verdict. It was dropped (CLAUDE.md "Scanner design
  decisions 2026-11-14"): the spec's flat six matchers with a weighted *expression* are simpler to
  reason about, map one-to-one onto the spec table, and let a check compose detection declaratively
  rather than through escalation control flow. The reserved `DetectorKind`/`ContentDetector`
  markers were removed; `plugin::scanner` now re-exports `matcher::{Matcher, MatcherKind}`.
- **The context taxonomy is one thing doing two jobs.** The same `body.form.csrf` label that tells
  the dropdown which checks apply also addresses a captured token for `rewrite.point`. One scheme,
  so insertion and sequence-rewriting can never disagree about what a point is.
- **`single` = degenerate `sequence`.** One execution path removes a whole class of "works for
  single, broken for sequence" bugs; `single` is just terse sugar.
- **The runner owns sending; the matcher stays pure.** Isolation keeps matchers snapshot-testable
  and panic-contained (rule 8), and lets interactsh/native Oracle backends swap under `callback`
  with no scanner change.
- **Everything registers through the one plugin boundary.** Insertion detectors, matchers and
  checks are all rule-8 `Registration` surfaces, so built-in and third-party extensions load the
  same way (I1 decision; `docs/design/scanner.md`).

## Use cases

- **Hover → insertion-mode scan.** Capture a request, `F9`, `Tab` to the `id` param, `Enter`,
  "Quick scan for reflected XSS" — one point, one check, scope-confirmed.
- **Blind SQLi without a fixed payload.** A check with `detect = time OR callback OR signature`
  lets any of three independent signals confirm the issue; calibration keeps a slow-but-normal
  endpoint from reading as a hit.
- **Second-order / stored.** A `sequence` poisons in step 1 and reads in step 2 with
  `detect.on = step2`.
- **Extend the point model.** Register a JWT or GraphQL `InsertionDetector`; its points appear in
  the same reveal overlay and dropdown with no change to the core.

## See also

- [Home](../Home.md) · [Architecture](../01-Architecture.md) · [Tutorials & workflows](../10-Tutorials.md)
- [Entity graph](graph.md) — a scan Issue/finding is a graph node; pivots offer "Reveal insertion points" and "Quick scan".
- [Canary](canary.md) — shares the store-backed `HitRecord` evidence spine; `reflect`/`callback` overlap the canary idea.
- [Oracle / OAST](oracle.md) — the out-of-band channel the `callback` matcher reads.
- [Recast & send plans](recast.md) — the shared send engine the scan runner consumes.
- [Ritual](ritual.md) — the sibling consumer of the same insertion-point model; the runner shape the scanner clones.
- [Transmutations & Cauldron](transmuter.md) — the recipe engine that shapes dumb payloads before encoding.
- Reference: `docs/audit/reference/{scanner,matchers,checks}.md` · `docs/design/scanner.md` · `docs/hexe-spec.md` §5–§6.
- Ideas (not a plan): `docs/design/scanner-check-ideas.md` — candidate checks grouped by the engine work each needs.

---

## Writing your own check / scan profile — starter template

The **`hexe-scanner-profile-template`** repo is a ready-to-clone starter: a README documenting the
full `[check]` TOML schema field-by-field, the valid context labels, and every matcher's args, plus
three working example checks — `reflected-input.toml` (single, `reflect`+`diff`), `time-blind.toml`
(single, `time`+`signature`), and `csrf-sequence.toml` (a capture→rewrite sequence) — a `payloads/`
list, and a `profiles/` directory showing how checks bundle. Share a check as a `hexe:check:v1:`
string, or a whole profile as a `hexe:profile:v1:` string.

A check's `recipe` is either a **named reference** (`recipe = "double-url-upper"`, resolved from a
`recipes/<name>.toml` library file — the spec §7 form) or **inline** `[[check.recipe.steps]]` using the
TOML `[[steps]]` recipe vocabulary.

### Where checks load from, and the keys beyond the basics

Checks load in three layers, a later one replacing an earlier check of the same `id`: the built-ins,
`checks/*.toml` next to `config.toml`, then `checks/*.toml` in the project directory (see
`docs/CONFIG.md` › Scanner checks). `payloads = "@list.txt"` reads a list from the same folder.

| Key | Where | What it does |
|---|---|---|
| `contexts = ["header.Origin", "cookie.session", "param.next"]` | `[check]` | Offer the check on **one** header, cookie or parameter by name, besides the taxonomy labels. |
| `description`, `remediation`, `verify`, `references` | `[check]` | Text carried onto the issue (and its finding draft). `verify` is the one line a person should check before promoting a tentative issue. |
| `class = "intrusive"` | `[check]` | The check changes state or can lock an account: not offered unless `[scanner] intrusive_checks = true`; never run by the Apprentice. |
| `[check.when]` `method`, `value`, `path`, `path_not`, `status`, `media_type`, `header` | `[check]` | Preconditions. `method`, `value` (a regex on the point's current value) and `path` / `path_not` (regexes the request path, without the query, must / must not match) are tested before anything is sent; the others on the baseline response. If one fails the run ends **not applicable** (neither clean nor an issue). |
| `dedup = "host"` | `[check]` | An active check whose flaw belongs to the host (a metadata directory at the root): one issue per host, whichever request it was probed from. |
| `[check.hints]` `name`, `value` | `[check]` | Scan hints: regexes on the point's name and on its current value (the first 4096 bytes). Where every declared hint holds the check is listed first in the dropdown, marked `suggested`. Hints only order the list: they never hide a check and nothing is sent to rank it. A bad regex or an unknown key is a load error with its line. |
| `negate = true` | `[[check.detect.of]]` | The member holds when the matcher did **not** fire ("the response did not diverge"). Confidence is capped at 0.5: a lead, not a confirmation. |
| `min_matched = n` | `[[check.detect.of]]` | At least `n` responses of a response set (`repeat` / `parallel`) must match — a race quorum. Not for `time` / `callback`. |
| `new_only = true` | `signature` member | Ignore a pattern the baseline response already matches. |
| `patterns = [{ pattern = "…", weight = 0.4 }]` | `signature` member | A per-pattern weight. |
| `control = "canary" \| "repeat" \| "typed" \| "sibling"` | `[check.run]` | How calibration controls are made: a benign token at the point (default), the original request re-sent (when replacing the value *is* the test), a value shaped like the original (a number stays a number), or a random name shaped like the check's payloads (`/.git/HEAD` → `/.git/IFBE`, `.bak` → `.cbl`). With `sibling` the controls are the reference: `diff`, `anomaly` and `new_only` judge each probe against them, not against the original request, so a catch-all or a soft 404 never reads as a file. Needs calibration. |
| `stop_on_first = false` | `[check.run]` | Report every matching payload as its own issue instead of stopping at the first. |
| `max_confidence = 0.5` | `[[check.detect.of]]` | The most confidence the member contributes: a signal that is only ever a lead stays below firm (bands: certain ≥ 0.9, firm 0.6–0.9, tentative < 0.6). |
| `[[check.raise]]` `severity` / `confidence` + `[check.raise.if]` | `[check]` | A grade raise: when its one matcher (the `[[check.detect.of]]` keys, not `time`) holds on a payload that already matched, the issue's severity and confidence are raised to at least these values (an HTML context raises a reflection to medium, an absolute URL raises a Host echo to certain). Optional `payloads = [...]` limits a raise to those payloads (as written in `payloads`), so a raise grades one payload's own class. |
| `corroborate = true` | `[check.run]` | After the first match keep looking (within the budget) for a second payload that matches too with a signature marker the first did not show (two files read, not one file read twice); when one does, the issue is raised to certain with both probes as evidence. |
| `recheck = true` | `[check.run]` | Re-check an in-band match before it counts: one more control, then the same payload again (with its repeats); the match stands only if the payload matches again. A failure that does not depend on the value (a flaky 500 on the probe and its repeat) is gone by then. No budget left for the re-check makes the run inconclusive. |

A check with a `time` member always sends at least `samples` copies of each payload, so one slow
response never confirms a delay. The delay is measured beyond the baseline's noise: the fastest
probe must be slower than the *fastest* baseline/control sample by `threshold_ms` plus a noise term
(the baseline spread beyond a tenth of the threshold), so a delay of exactly the threshold over a
quiet baseline fires and a match that needed the noise term is tentative. A baseline whose spread
reaches the threshold (one stalled sample, or jitter that wide) cannot be judged: the run ends
inconclusive (`baseline too noisy`), never "not matched". A response the client cut at its
size limit is never judged (that run is inconclusive), and a run that reaches `max_requests` with
payloads (or a re-check) left is inconclusive (`budget exhausted`) rather than "not matched", and an out-of-band interaction timestamped
before its probe was sent never confirms it.

Matchers judge the body as the application meant it: chunk framing removed and `Content-Encoding`
(gzip, deflate, br, zstd) undone through the same bounded decoder as the Render view
(`scanner/view.rs`, 8 MiB cap; a body that decodes past it is not judged, a body that does not
decode is judged raw). The stored row keeps the raw wire bytes, so evidence is mapped back: a
de-chunked span points at its chunk data (covering the framing between pieces when it straddles a
boundary), and a span inside a compressed body names the **whole raw body**, since compressed bytes
have no byte-for-byte position for the decoded text.

Built-in checks: `reflected-input`, `reflection-context`, `header-reflection`, `open-redirect`,
`cache-key-candidate`, `host-injection`, `error-dialect-{sql,template,xml,stacktrace}`, `time-blind`,
`time-delay` (time-based, in no built-in profile; bring your own delay shapes),
`path-traversal` (template; bring your own payload list), `json-type-confusion`, `boundary-input`, and
the "tamper and nothing changed" leads `session-not-enforced`, `auth-header-not-enforced`,
`csrf-token-not-validated`, `origin-not-validated`, `identifier-enumeration`, and the safe host/URL
surface checks `backup-file-probe`, `vcs-metadata-exposed`, `crossdomain-policy-probe`,
`http-methods-probe` (GET and OPTIONS only). Built-in profiles:
`quick-web`, `reflection`, `injection-signals`, `api-json`, `access-control`, `surface`. A profile
member whose contexts do not take the point it was started on runs at the first structural point of
the same request that it does take (the path suffix, the whole path, the method), so `surface`
started from any point of a GET row probes that row's URL and host. No built-in profile
runs a time-based check by default (`time-blind`, `time-delay`; `identifier-enumeration` is listed
in `access-control` but disabled): add them on purpose.

### Scan-profile manifest (`profile.toml`)

A **profile is a first-class bundle of checks**, not just a directory convention
(`hexe_core::scanner::profile`). A `profile.toml` names its member checks and the run options that
apply to one "Run scan profile" pass:

```toml
[profile]
id = "quick-web"
name = "Quick web scan"
description = "Fast first pass: reflected input and Host-header injection."

severity_threshold = "info"   # only run members at or above this severity
max_requests = 40             # cap each member's own request budget down to at most this
request_budget = 200          # stop launching further members once the run has sent this many
disabled = []                 # member ids to skip

[[profile.check]]             # exactly one of id / ref / inline per entry
ref = "reflected-probe.toml"  #   ref  — a check TOML in the same dir/repo
[[profile.check]]
ref = "host-injection-probe.toml"
# id = "time-blind"           #   id   — a check already in the registry (e.g. a built-in)
# inline = """ … """          #   inline — the check TOML embedded here
```

- **Parsing** is `deny_unknown_fields` at every level — an unknown or mistyped key is a positioned
  TOML error; load is bounded (≤256 KiB, ≤512 members) and never panics on a hostile manifest.
- **Load → register.** `Profile::load` compiles each `ref`/`inline` member through the ordinary
  check loader (a member that fails to load is **reported**, not silently dropped);
  `register_into(&mut CheckRegistry)` pushes the members into the registry.
- **Run.** "Run scan profile" (`Profile::run`) loops the selected members through the **same
  scope-attached `ScanRunner`** a single quick scan uses — a profile can't bypass scope or the
  budget caps, and each member still calibrates/cages normally.
- **Share.** Encode the manifest as `hexe:profile:v1:…` (gzip → base64 → typed prefix), the same
  scheme as `hexe:check:v1:` / `hexe:transmutation:v1:`.

The built-in `quick-web` profile (`crates/hexe-core/src/scanner/checks/quick-web.profile.toml`) is a
worked example that bundles the two shipped probe checks by `ref`.
