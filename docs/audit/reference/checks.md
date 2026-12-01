# Checks — single & sequence model

Domain reference for HEXE scanner checks (spec §6). Status tags: **EXISTING** (code on `main`,
cited), **NEW-PER-SPEC** (specified, not built). Sources: `docs/hexe-spec.md` §6 (+§8 send plans),
`docs/design/scanner.md` §4, `docs/audit/feature-inventory.md` §6/§8.

> **Status up front (M5 built the model + runner, 2026-11-14):** the check **loader and runner now
> exist** — `hexe_core::scanner` (`Check::from_toml` + `ScanRunner`). `kind = single|sequence` loads
> (single compiles to a degenerate one-step `insertion` sequence; **one execution path**), with
> `deny_unknown_fields` positioned TOML errors, `[[detect.of]]` → a `matcher::MatcherExpr`,
> capture→rewrite threading, the shared cookie jar, `{{payload.*}}`/`{{var}}` namespace, inline-or-
> `@file` payloads and an optional recipe chain. The runner **consumes** the existing engines (F2
> `send`, M4 `matcher`, F3 `insertion`, F1 `history`, `findings`) rather than reimplementing them;
> it persists every probe with `ToolSource::Scanner` + `origin_ref`, calibrates (baseline + benign
> controls), maps a matched `Issue → FindingDraft` (`OriginKind::ScanIssue`), and returns
> `inconclusive` on a missing required capture. Two built-in proof checks ship as TOML
> (`scanner/checks/*.toml`); `hexe:check:v1:` share string defined (`scanner::share`). A **scan
> profile** (`scanner::profile`, §7 below) bundles checks + run options as a `profile.toml`,
> registers its members and runs them through the same scope-gated runner, shareable as
> `hexe:profile:v1:`. **Still
> NEW-PER-SPEC (M6+):** the insertion-mode hover UI, the checks∩context dropdown, the scanner
> results tab and the `ToolSource::Scanner` producer wiring; per-step races in a multi-step sequence;
> OAST minting + `callback` correlation (M8). The I1 `plugin::scanner::CheckMeta` reserved metadata
> is unchanged. `rewrite.point` resolves only header-value labels until F3's addressing lands.
> Read `scanner.md` (engine, insertion) and `matchers.md` (detect) alongside this.

---

## 1. The `kind` discriminator — **EXISTING** (M5; spec §6, `[locked]`)

`kind = "single" | "sequence"`. A `single` check is a **degenerate one-step sequence**: the engine
always runs sequences internally, and `single` is terse sugar (payloads + `detect` at the root).
**One execution path.** Built in M5: `scanner::CheckKind` + `Check::from_toml`; a `single` check compiles to one synthetic `insertion` step and `ScanRunner` always drives a sequence. (The reserved `plugin::scanner::CheckMeta` still has no `kind` field — that is the plugin-discovery metadata, distinct from the loaded `Check`.)

Design shape (`scanner.md:144`, NEW-PER-SPEC): `Check` is a small object-safe trait
(`meta()` + `kind() -> CheckKind<'_>`) dispatching to `PassiveCheck` (`inspect(ex, cx) ->
Vec<Issue>`, never sends) or `ActiveCheck` (`plan(point, profile, cx) -> Vec<ProbeStep>` +
`judge(step, cx) -> Option<Issue>`). Both are **I1 registration surfaces** (see `scanner.md` §2).

---

## 2. Single check — **EXISTING** (M5)

A single check declares: `id`, `name`, `kind="single"`, `severity`, `tags`, `contexts`
(the context taxonomy it targets — the join key for the reveal dropdown, see `scanner.md` §5/§6),
`payloads` (`@file` reference), optional `recipe` (a §7 Transmutation chain), a root
`[check.detect]` matcher expression (see `matchers.md` §4), and `[check.run]`
(`calibrate`, `control_samples`, `max_requests`).

Payloads stay **dumb** (just strings); the recipe transforms them; the matcher decides if they
worked — three orthogonal pieces (spec §5). Design adds `BackendProfile` selection so payload
*shapes* vary by detected DB/OS without hardcoding exploit strings (`scanner.md` §6); **the repo
ships check logic + templated shapes only, never working exploit strings**.

---

## 3. Sequence model — **EXISTING** (M5; spec §6)

Ordered **steps**; each step is `source = "insertion"` (the request under test, payload placed at
the hovered point) or `source = "template"` (a request you define). **Exactly one insertion
step** — that is the link to insertion mode.

- **`detect.on` names which step's response the matcher judges** (`scanner.md`: the `OobDetector`'s
  effect can even surface in a *later* step). Prototype pollution poisons in step 1, surfaces in
  step 2 → native, not a hack.
- **Capture → rewrite (variables).** A step captures from its response (`via = regex | json |
  header`); later steps reference `{{name}}`. `rewrite.point` uses the **context taxonomy as an
  addressing scheme** — the same `body.form.csrf` label that drives insertion also patches a
  captured token in. **One taxonomy, two jobs.** `required = true` on a capture → a missing capture
  yields **`inconclusive`**, not failed (spec §6 wrinkle, `[locked]`).
- **Shared cookie jar across steps by default** (session continuity); opt-out for isolated-session
  checks.
- **Variable namespace:** `{{target.host}}`, `{{payload.raw}}`, `{{payload.transformed}}`,
  `{{<capture-name>}}`.

Canonical cases the model covers: **second-order** (store step 1, read step 2, `detect.on=step2`),
**prototype pollution** (poison + observe), **race** (a step fired many times / simultaneously —
see send plans §5).

**Built in M5:** `[[check.step]]` (`CheckStep`), `source`, `detect.on` (default = the last
step), capture→rewrite (reusing F2's `send::{Capture,Rewrite}`), the shared cookie jar and the
`{{…}}` substitution engine (`send::Vars`). `rewrite.point` resolves header-value labels today;
other taxonomy addresses await F3's resolver.

---

## 4. Calibration cost — **EXISTING** (M5; spec §6 wrinkle, `[locked]`)

Calibration cost in sequences is `steps × control_samples × payloads`. Mitigations: calibrate only
the `detect.on` step where possible; allow `calibrate = false` when a signature makes a baseline
pointless. (Calibration mechanics live in `matchers.md` §3.) Built in M5: `calibrate = false`
is honoured (baseline = the first test observation, no controls sent); when calibrating, a single
check's one step *is* the `detect.on` step, so it is calibrated directly; a `max_requests` budget
caps the total. Calibrating only the `detect.on` step of a longer sequence without re-running the
whole prefix is the remaining optimisation.

---

## 5. Send plans — the shared primitive — **EXISTING** (F2; spec §6/§8, `[locked]`)

Factored out so **Recast (§8) and the scanner share one send engine** — now
`hexe_core::send` (`send/`). Two **orthogonal** axes:

| field pair | axis | catches |
|---|---|---|
| `parallel` + `sync` | simultaneity | limit-overrun races (single-packet / last-byte) |
| `repeat` + `rate` | volume/throughput | rate-limit probing, timing, brute-ish loops |

**Send modes** (used by both Recast and scanner steps): `single` · `sequence.shared_conn` (bound
steps in order, one keep-alive connection) · `sequence.multi_conn` (fresh connection each) ·
`parallel.single_packet` (all fired together with single-packet/last-byte sync).

**Status (F2):**
- **EXISTING:** `send::SendPlan { mode, parallel, sync, repeat, rate }` + the four `SendMode`s +
  `SendEngine` over `net::Client` (`send/engine.rs`). The **single-packet / last-byte race is real**
  (`send/race.rs`): N HTTP/1 connections primed via `Connection::prime_race` (all but the last
  byte(s)), released together at a shared `tokio::sync::Barrier`; `Sync::{SinglePacket,LastByte,None}`.
  `repeat`+`rate` via a `Pacer`. `Step` carries `capture` (regex/json/header → named var),
  `rewrite` (point + `{{var}}`) and a shared `CookieJar` (opt-out). Tested end-to-end against a
  local 127.0.0.1 server (`crates/hexe-core/tests/send_plan.rs`): all four modes, race window,
  rate throttle, repeat loop, shared-vs-multi conn reuse, capture→rewrite, cookie shared-vs-isolated.
- **Recast consumes it:** `single` cast runs through `SendEngine::single_exchange`
  (`recast/engine.rs`). **NEW-PER-SPEC remaining:** the Recast bound-tab **UI** (binding, surfacing
  `{{csrf}}` passing) and the scanner consumer (`steps + send plan + payloads + detect`, Phase H).
- **Ritual** keeps its own runner this lane (`ritual/runner.rs` `concurrency`/`Delay`/
  `reuse_connections`) — adjacent volume knobs with no sync barrier; would migrate onto `SendPlan`
  later (`concurrency`+no-sync ≈ `parallel`+`Sync::None`, `Delay` ≈ `rate`).

---

## 6. Nearest built analog — Ritual position/payload machinery — **EXISTING**

Ref: `crates/hexe-core/src/ritual/` (`ritual/mod.rs`). Ritual is the Intruder-equivalent fuzzer. It
consumes the **same** `insertion::InsertionPoints` the scanner will, which is the strongest reason
to read it as the template for the check engine — *but it has no detection/verdict/step layer.*

- **`AttackType`** (`ritual/attack.rs:36`): `Sniper | BatteringRam | Pitchfork | ClusterBomb` — how
  payloads map across *multiple insertion points in one request*. This is **payload-across-points
  combinatorics**, *not* the spec's multi-step request **sequence** (a distinct axis). `AttackPlan`
  indexes request-number → payload assignments so a paused attack resumes exactly
  (`Assignment`/`PlannedRequest`).
- **`PayloadSet` / `PayloadSource`** (`ritual/payload.rs`): lazy, restartable payload generators
  (lists, streamed wordlists, numbers, char blocks, case-mod, null, `PayloadSet::Oracle`). This is
  the "dumb strings" source the spec's `payloads = @file` becomes.
- **`Processor` / `ProcessingRule`** (`ritual/process.rs`): ordered payload-processing rules
  (prefix/suffix, regex replace, a Transmuter `Transform`, skip-if-matches, extension hook) run
  **before** the insertion point's `Encoding`. This is the nearest thing to the spec's `recipe` +
  `{{payload.transformed}}` — but it is Ritual-internal, not a referenceable variable.
- **`Grep` / `GrepMatch` / `GrepExtract`** (`ritual/grep.rs`): regex match/extract over responses
  **for result-row display only** (`via` = `ExtractRule::Regex|Between`). The closest analog to
  `capture`, but extracted values are **not** fed into any later request (no capture→rewrite, no
  json/header capture, no variable binding). Not a matcher (see `matchers.md`).
- **`PayloadMinter` / `OraclePayloads`** (`ritual/oracle.rs`, K6): mints one OAST payload per
  request and correlates it to its result row. The exact mechanism the scanner's `callback`/OOB
  channel will reuse.
- **Runner** (`ritual/runner.rs`): producer / workers / coordinator with pause gate, `Delay` pacer,
  per-request timeout/retries, `CancellationToken`+`DropGuard`, `PreparedAttack::confirm`
  (no auto-send), results to history as `ToolSource::Ritual`. The **shape** the scan runner clones
  (`scanner.md` §7) — the code is not shared (plans differ).

Ritual has **no project file** (attacks are session-only); a check library, by contrast, is
TOML definitions (spec §6) shareable as `hexe:check:v1:…` (§7 sharing scheme), and a **bundle** of
them is a scan profile (§7 below).

---

## 7. Scan-profile manifest (`profile.toml`) — **EXISTING** (scanner profile; spec §12)

A **profile is a first-class bundle of checks**, not just a directory of check TOMLs (spec §12: "a
payload library is a shareable collection of checks"; "Services › Run scan profile"). Built in
`scanner::profile`: `Profile`, `ProfileOptions`, `ProfileLoadError`, `CheckSource`
(`NoCheckSource`/`SliceCheckSource`), `MemberError`, `ProfileRunOutcome`, `load_builtin_profiles`,
`profile::share` (`hexe:profile:v1:`).

**Shape** (`[profile]`, `deny_unknown_fields` at every level — an unknown key is a positioned `toml`
error):

- `id` (required, non-empty), `name` (defaults to id), `description`.
- **Run options** (all optional): `severity_threshold` (only run members at or above it),
  `max_requests` (cap **each** member check's own request budget down to at most this — never up),
  `request_budget` (whole-run ceiling: stop launching further members once the run has sent this
  many), `disabled` (member ids to skip).
- **Members** `[[profile.check]]` — each names **exactly one** of: `id` (a check already in the
  `CheckRegistry`, e.g. a built-in), `ref` (a check TOML in the same dir/repo, resolved through a
  `CheckSource`), or `inline` (the check TOML embedded). A `disabled = true` flag per member is
  allowed. `ref`/`inline` members compile through the ordinary `Check::from_toml`; a member that
  fails to load is **collected** in `Profile::member_errors()`, never silently dropped.

**Load → register → run.** `Profile::load(bytes, &dyn CheckSource, &dyn PayloadResolver)` parses and
compiles (bounded: ≤256 KiB manifest, ≤512 members). `register_into(&mut CheckRegistry)` pushes the
loaded member checks (replacing by id, like `CheckRegistry::push`). `selected_checks(&registry)`
resolves the members to run (enabled, de-duplicated, at/above the threshold); `missing_members`
surfaces an `id` that resolves to no loaded check. `Profile::run(&ScanRunner, &InsertionTarget,
&CheckRegistry, scan_id, &CancellationToken)` loops the selected checks through the **caller's
already-scope-attached `ScanRunner`** — the single quick-scan runner reused verbatim, so a profile
**cannot bypass scope or the budget caps**; each member still calibrates/cages normally. Returns one
`ProfileRunOutcome { check_id, result }` per check.

**Share.** `profile::share::{encode,decode}` frames the manifest bytes as `hexe:profile:v1:…` (gzip
→ base64 → typed prefix, inflated-size-capped; same scheme as `hexe:check:v1:`/
`hexe:transmutation:v1:`). The built-in `quick-web` profile (`scanner/checks/quick-web.profile.toml`)
bundles `reflected-probe.toml` + `host-injection-probe.toml` by `ref`.

---

## Cross-references (for dependencies.md)

**Within this trio:**
- `checks → matchers` — `[check.detect]` (single) / `detect.on` (sequence) references a matcher
  **expression**; see `matchers.md`. Required-capture → `inconclusive` is a verdict state.
- `checks → scanner` — the scan runner schedules checks over insertion points; passive checks hook
  `EngineEvent::ProxyExchange` + on-demand history sweep; the reveal dropdown joins a check's
  `contexts` against the hovered point. See `scanner.md`.

**Outward edges:**
- **checks → send-plan** — sequence steps and `parallel`/`sync`/`repeat`/`rate` ride the shared
  §6 send plan; **EXISTING** (`hexe_core::send`, F2). The scanner adds payloads + detect on top of
  `send::Step`/`SendPlan`; Recast's single cast already consumes it.
- **checks → recast** — Recast's bound-group = `steps + send plan` (checks minus payloads/detect);
  "binding implemented once, consumed twice." EXISTING Recast is single-cast only
  (`recast/engine.rs`).
- **checks → transmutations (recipes)** — `recipe` shapes payloads before the point `Encoding`;
  `{{payload.transformed}}`. EXISTING `recipe`/`ops`/`transmuter`; NEW-PER-SPEC consumer.
- **checks → insertion model** — `source="insertion"` steps place payloads at EXISTING
  `insertion::InsertionPoint`s; `rewrite.point` reuses the context taxonomy as an addressing scheme
  (NEW; `InsertionKind` is a flat enum today — see `scanner.md` §6).
- **checks → oracle (OAST)** — a `callback` detect step mints/plants OAST tokens; EXISTING `oast` +
  `ritual::oracle::PayloadMinter`; NEW detection wiring (see `matchers.md` §5).
- **checks → storage (origin_ref)** — probe exchanges → history `ToolSource::Scanner` (EXISTING
  enum value); an `Issue` promotes one-way to a `findings::Finding` via `OriginKind::ScanIssue`
  (EXISTING, `findings/model.rs:220`). History row has no `origin_ref`/`parent_id` column today
  (repo-map); provenance rides `findings::Origin`.
