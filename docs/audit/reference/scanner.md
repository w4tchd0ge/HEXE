# Scanner — insertion mode, scan runner, verdict surfaces

Domain reference for the HEXE scanner (spec §5–§6). Status tags:

- **EXISTING** — present in code on `main`, cited by file:line.
- **NEW-PER-SPEC** — specified in `docs/hexe-spec.md` and/or `docs/design/scanner.md`
  but **not built**. Phase H / K. Marked **UNVERIFIED** where neither spec nor design pins it.

Sources: `docs/hexe-spec.md` §5–§6, `docs/design/scanner.md` (the reviewed *Detector* design,
"planned, not implemented"), `docs/audit/feature-inventory.md` §5/§6, `docs/audit/repo-map.md`.

> **One-line truth:** the only scanner code that exists is the shared **insertion-point model**
> (serving Ritual, not a scanner), a set of **reserved plugin metadata traits**, and an **empty
> TUI tab**. There is no scan engine, no matcher/detector engine, no calibration, no reveal UI.
> See `matchers.md` (detection primitive) and `checks.md` (single/sequence model) alongside this.

---

## 1. Insertion-point model — **EXISTING**

Ref: `crates/hexe-core/src/insertion/mod.rs`, `insertion/discover.rs`, `insertion/encoding.rs`,
`insertion/tests.rs`. CLAUDE.md **rule 7** (one insertion-point model, byte range + encoding,
ranges validated non-overlapping). Shared by Ritual today; the scanner is to reuse it verbatim
(design §2: "Reuse verbatim, do not fork").

### Contract

- **`InsertionPoint`** (`insertion/mod.rs`): `{ span: Span, context: Context, name: String,
  base_value: Vec<u8>, encoding: Encoding }`. A byte range in a request template plus the
  `Encoding` a *raw* payload needs before splicing. `base_value` is the template's bytes under
  `span`, checked on every build so a point is never applied to a mismatched template
  (`StaleTemplate`).
- **`Context`** (`insertion/mod.rs`, F3) — the **hierarchical taxonomy label** that replaced the
  flat `InsertionKind`: `PathSegment | PathFull | ParamName/Value | BodyFormName/Value |
  BodyJsonKey | BodyJsonValue(json-path) | BodyXmlText/Attr | BodyMultipartName/Value |
  HeaderName(class)/HeaderValue(class) | HeaderHost | CookieName/Value | Custom | JwtClaim |
  GraphqlField | ProtobufField | Plugin(label)`, with `HeaderClass::{Standard,Custom}`. Methods:
  `taxonomy()` (canonical dotted label, e.g. `header.value:custom`, `header:Host`,
  `body.json.value`), `default_encoding()`, `display_label()`, `json_path()`, `is_custom()`. See
  §6 below.
- **`InsertionPoints`** (`mod.rs:247`): a validated set — every span in bounds, on a boundary
  (never splitting a CRLF pair or a UTF-8 sequence, `is_boundary` `mod.rs:375`), sorted,
  pairwise non-overlapping (`validate` `mod.rs:338`).
- **`InsertionPoint::from_selection`** (`mod.rs:179`) + `classify_selection` (`mod.rs:205`):
  turns an editor selection into a point, recognising the exact token it covers (`Ctrl+I`,
  CLAUDE.md rule 9 exception); falls back to `Custom`. Wired to Ritual via `Action::SendToRitual`.
- **`build_request`** (`mod.rs:422`): splices encoded payloads into a template in one
  `replace_spans` pass; `BuildOptions::update_content_length` is opt-in (C5).

### Discovery — **EXISTING** (`discover.rs`)

`discover(msg)` / `discover_with(msg, DiscoverOptions{headers})` (`discover.rs`) emit a
`Discovery { points, multipart_truncated, body_skipped: Option<BodySkip> }`, each point tagged
with its hierarchical `Context` (F3). Covers: path segments (`path.segment`), query-param values
(`param.value`), cookie values (`cookie.value`), form-body values (`body.form.value`, declared +
sniffed), multipart part **bodies** (`body.multipart.value`), JSON **leaf values**
(`body.json.value`, string/number/literal, named by key and carrying a **full json-path** such as
`user.roles[0]`). Header values are **opt-in**, tagged `header.value:standard` / `:custom` via
`HeaderClass::classify` (`STANDARD_HEADERS` list), and never framing/routing/hop-by-hop/`Cookie`
(`SKIPPED_HEADERS`). Names (`param.name`, `body.json.key`, `header.name`, `cookie.name`) are still
not points by default. `Host` is never auto-discovered — reachable only via a manual `Ctrl+I`
selection, where it is tagged `header:Host` (`Context::HeaderHost`).

### Encoding — **EXISTING** (`encoding.rs`)

`Encoding` (`encoding.rs`): `None | UrlForm | UrlPath | JsonString | Cookie | UrlChars(String)`,
each a pure `bytes -> bytes` `apply()` that never fails. This is where a payload is contextualised;
a check/attack hands raw bytes and the point encodes them. (Cross-ref: distinct from §7
**Transmutations** — see `transmutations` edge below. Encoding is per-context escaping on insert;
a recipe is a payload-shaping chain applied *before* encoding.)

---

## 2. Reserved plugin scanner surfaces — **EXISTING (metadata only)**

Ref: `crates/hexe-core/src/plugin/scanner.rs` (module header: "**Reserved** … The scanner engine
is not built (Phase H) … there is no engine to drive them yet"). Boundary version
`plugin::API_VERSION = {1,0}` (`plugin/mod.rs:68`); registry is the rule-8 `Registration`-handle
registry (`plugin/registry.rs`). I1 decision: native Rust trait + Rhai bridge; **scanner checks
and detectors are registration surfaces** on that boundary.

What exists (metadata + marker traits, **no bodies, no engine**):

- `ScanClass` (`scanner.rs:16`): `Passive | Active | Intrusive`.
- `CheckMeta` (`scanner.rs:33`): `{ id, name, class, default_enabled, api_version }` +
  `effective_default_enabled()` forcing `Intrusive` off (`scanner.rs:51`).
- `DetectorKind` (`scanner.rs:60`): `Content | Timing | Oob` (**3 channels** — see `matchers.md`).
- `DetectorMeta` (`scanner.rs:71`): `{ id, name, kind, api_version }`.
- Marker traits `ContentDetector` / `TimingDetector` / `OobDetector` (`scanner.rs:80/85/91`) —
  each only `fn meta(&self) -> &DetectorMeta`.
- `Confidence` (`scanner.rs:96`): `Certain | Firm | Tentative`; `IssueMeta` (`scanner.rs:109`):
  `{ title, severity: findings::Severity, confidence }`.

- **`InsertionDetector`** (`scanner.rs`, F3) — **live** (not reserved): `fn meta(&self) ->
  &InsertionDetectorMeta` + `fn detect(&self, &HttpMessage, DiscoverOptions) -> Vec<DetectedPoint>`.
  `DetectedPoint { span, context, name, encoding }` resolves to a validated `InsertionPoint`.
  Registered via `Registrar::insertion_detector` / `PluginRegistry::register_insertion_detector`
  (rule-8 `Registration` handle); driven by `PluginRegistry::discover_insertion_points`, which
  runs every enabled detector contained and returns one validated, non-overlapping set (rule 7).
  `BuiltinInsertionDetector` wraps `discover_with`, so built-ins register the same way.

**Still reserved / NEW-PER-SPEC:** no `Check`/verdict-`Detector` object-safe traits with real
methods (metadata + marker traits only). Those are **DESIGN-ONLY** in `scanner.md` §4.

---

## 3. Placeholder TUI tab — **EXISTING (stub)**

Ref: `crates/hexe-tui/src/tools/scanner.rs` ("placeholder panes until H1"). Two empty `List`
panes — "Scan tasks" (40%) and "Issues" (60%) — with empty-state hints and `HINT_FILTER`; no
logic, no commands, no `EngineEvent` wiring. `ToolId::Scanner` is registered in the fixed tool set
(`tools/mod.rs`). Note: `actions/scan.rs` in core is the **nmap launcher (L9)**, *not* this
scanner.

---

## 3b. Scanner results tab — **EXISTING** (M6)

`crates/hexe-tui/src/tools/scanner/` replaces the stub: Scan tasks (each quick scan, its check,
live state `running`/`issue N`/`clean N`/`inconcl N`/`rejected`, request count), Issues (matched
checks with severity, confidence, context), and an Issue-detail viewer (the triggering message with
the evidence span overlaid, loaded via `load_history`, navigable to the transaction). A pure
consumer of `EngineNotice::Scan` — it never sends traffic, only cancels (`scan_cancel`) and
navigates. Snapshot-tested (`scanner_results_90x24`, `scanner_empty_90x24`).

## 4. Scan runner — **wiring EXISTING** (M6); engine built M5 (`checks.md`)

The M5 `ScanRunner` is driven from the UI by `EngineHandle::scan_quick(ScanRequest)` (M6): a spawned
task builds `ScanRunner::new(SendEngine::new(client)).with_scope(project_scope).with_history(store)`
— **scope always attached** (`has_scope`, `debug_assert`) — runs the check at the hovered point, and
streams `EngineNotice::Scan` (`Started`/`Issue`/`Ended`/`Rejected`). `scan_cancel` carries a
`CancellationToken`; shutdown cancels all. Design (for sequences/OAST, not all built): `hexe_core::scanner` module
(`mod/check/verdict/probe/oob/engine/registry`, `scanner.md:101`), reusing Ritual's
producer / workers / coordinator shape (`ritual/runner.rs`) — *the shape, not the code*
(`scanner.md:584`).

### Contract (design)

- Lifecycle `scan_prepare → ScanPrepared{decision} → scan_confirm → ScanStarted → ScanProgress*
  → ScanIssue* → ScanEnded` over new `EngineHandle::scan_*` calls and `#[non_exhaustive]`
  `EngineEvent::Scan*` variants (`scanner.md:446-460`). **No auto-send** (rule 9): prepare →
  confirm is the Ritual `PreparedAttack::confirm` handshake (`scanner.md:§9`).
- Producer emits `(insertion-point × enabled check × ProbeStep)` jobs; workers mint OAST tokens
  if needed, `build_request`, send via `net::Client` (off the UI thread), drive the detector,
  `judge → Issue`; coordinator reports progress, drives OOB windows, pause/resume/cancel
  (`CancellationToken` + `DropGuard`).
- `ScanBudget { max_requests, max_duration, max_oob_wait }`; `BaselineCache` keyed by
  (target, point identity); **H2** insertion-point dedup + Issue consolidation (`scanner.md:476`).
- Every probe target re-checked with the strict scope variant (`Scope::is_in_scope`); probe bytes
  go to history as a new `ToolSource::Scanner` row (**EXISTING** enum value — see storage edge).
- The unit of output is an **`Issue`** (`scanner.md:118`), promoted one-way by a tester to a
  `findings::Finding` with `Origin.kind = OriginKind::ScanIssue` (**EXISTING** enum value,
  `findings/model.rs:220`). The scanner never writes `findings` directly.

---

## 5. Hover + insertion-mode UI — **EXISTING** (M6; spec §5)

Built in M6. Reveal is **`F9`** (`insertion.toggle`; fallback `Alt+G`) or the pointer (hover a
point, click the pane) — **not** bare Ctrl (modifier-only keys are not delivered; keybindings §4).
`Context::Insertion` is a **modal** keymap context that swaps the host editor out while a request
pane shows its points (`AppState::chain`): the host editor paints `OverlayKind::Candidate { hot,
marked }`, the app records one `HitTarget::Point { tool, pane, index }` per visible cell-run
(`Editor::point_cells` — the byte-level hit region hit.rs lacked) and a legend row naming the hot
point's taxonomy label. The reveal state is the app-level `tools::insertion::InsertionView`,
attached to a tool/pane through `ToolView::insertion_host` (`&mut Editor`, request pane only;
Recast + Proxy history detail) and `insertion_target` (the scan's `Target`). `Tab`/`Shift+Tab`
(and arrows) move between points, `Enter`/`Space` open the dropdown, `s` repeats the last scan,
`m`/`x` mark/clear, `Esc` leaves.

### The dropdown is a join — **EXISTING** (M6)

The dropdown = `scanner::CheckRegistry::checks_for(&point.context)` (`contexts_match`,
severity-ordered), rendered by `tools::insertion::dropdown` as a `Menu` of "Quick scan for …" rows
(each an `Action::InsertionScan { check }`); a context with no match shows a `no checks for <label>`
header, never an empty popup. A header:custom point offers the reflected/time-blind checks, a
`header:Host` point offers only the host-injection check (built-in, M6). Recipe suffix deferred.

### Scan profiles — a bundle, not a directory — **EXISTING** (scanner profile; spec §12)

A `profile.toml` (`scanner::profile::Profile`) is a first-class bundle of member checks with
run options — `severity_threshold`, a per-member `max_requests` cap, a whole-run `request_budget`,
a `disabled` list — each member named by `id` / `ref` / `inline`. `register_into` pushes the member
checks into the `CheckRegistry`; "Run scan profile" = `Profile::run` looping the selected members
through the **same scope-attached `ScanRunner`** as `scan_quick` (no new runner, no un-scoped path).
Shareable as `hexe:profile:v1:` (`profile::share`). Load/compile/run are bounded and never panic on
a hostile manifest; a failing member is reported (`member_errors`), not dropped. Full field-by-field
model: `checks.md` §7. Built-in: `scanner/checks/quick-web.profile.toml`.

---

## 6. Hierarchical context taxonomy — **EXISTING** (F3; spec §5, `[locked, extensible]`)

Implemented as `insertion::Context` (see §1). Dotted, hierarchical labels doubling as a `rewrite`
**addressing scheme** (§6): `path.segment`/`path.full`, `param.name`/`param.value`, `body.form.*`,
`body.json.key`/`.value` (+ json-path), `body.xml.*`, `body.multipart.*`, `header.name`/
`header.value` (+ `:custom`/`:standard`/`header:Host`), `cookie.name`/`cookie.value`; reserved
`jwt.claim`, `graphql.field`, `protobuf.field` variants plus `Plugin(label)` for any other
plugin-emitted label.

**The match/addressing scheme** is `ContextQuery` + `contexts_match` (`insertion/mod.rs`):
`ContextQuery::parse("header.value:custom")` matches a custom-header point but not a standard one;
`parse("header:Host")` matches Host only; a shorter query is broader (`header` matches all header
contexts, `body.json` matches both keys and values). `matches` is the dropdown join
(`checks whose contexts ∩ the point's context`); `matches_point` adds by-name addressing
(`body.form.csrf` → the form value named `csrf`), the `rewrite.point` scheme (checks.md
capture→rewrite). `Context::taxonomy()` renders the canonical label; `Context::json_path()`
exposes the JSON value's path.

---

## 7. Pluggable insertion detectors — **EXISTING** (F3; spec §5)

Implemented as the live `InsertionDetector` surface (see §2). A detector parses a request and emits
`DetectedPoint`s tagged with a `Context`; it registers through the I1 `Registration`-handle
boundary (rule 8), the same way as checks, and the built-in discovery (`BuiltinInsertionDetector`,
wrapping `discover_with`) registers through it too. `PluginRegistry::discover_insertion_points`
drives all enabled detectors, contained, and validates the merged set (rule 7). The community adds
GraphQL/JWT/protobuf detectors against this surface without touching `discover_with`.

---

## Cross-references (for dependencies.md)

**Within this trio:**
- `scanner → matchers` — a check's `detect` references a matcher/detector expression; see
  `matchers.md`. The reveal dropdown joins checks' contexts against the hovered point.
- `scanner → checks` — the scan runner schedules `Check`s (passive/active single/sequence); see
  `checks.md`.

**Outward edges:**
- **scanner → insertion model** — EXISTING `insertion::{InsertionPoint, InsertionPoints,
  Context, ContextQuery, contexts_match, Encoding, discover_with, build_request}` +
  `plugin::{InsertionDetector, DetectedPoint}` is the shared substrate (rule 7). Reused verbatim;
  not forked.
- **scanner → storage (origin_ref)** — probe bytes → history row `ToolSource::Scanner` (EXISTING
  enum value); `Issue → Finding` via `OriginKind::ScanIssue` (EXISTING, `findings/model.rs:220`,
  one-way). NOTE (repo-map): the history row **lacks** an `origin_ref`/`parent_id` column today;
  provenance for a promoted issue rides `findings::Origin{kind, ref}`, not a history FK.
- **scanner → transmutations (recipes)** — the point-click dropdown may combine a **recipe** (§7,
  EXISTING `recipe`/`ops`/`transmuter`) with a quick scan; recipes shape payloads *before* the
  point's `Encoding` escapes them on insert. NEW-PER-SPEC: no scan path consumes a recipe yet.
- **scanner → recast / send plan** — the scan runner's send steps are specified to share the §6
  **send-plan** primitive with Recast (§8); NEW-PER-SPEC, **unbuilt** (only `net::Client::send` is
  shared today). See `checks.md` §send plans.
- **scanner → oracle (OAST)** — the `callback`/OOB channel consumes the EXISTING `oast` layer +
  `ritual::oracle::PayloadMinter` (K6); see `matchers.md` and `checks.md`. NEW-PER-SPEC wiring.
- **Nearest built analog:** Ritual (`ritual/`) consumes the same `InsertionPoints` and the
  Ritual runner is the pattern the scan runner clones — but Ritual has **no** verdict/detect
  layer (raw results + grep only). See `checks.md`.
