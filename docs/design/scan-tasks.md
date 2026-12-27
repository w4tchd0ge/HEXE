# Scan tasks: design note (Q5)

**Status: approved 2026-11-18 and built (Q5); see "Built" at the end for what the code does where this note differs.** Written 2026-11-18 against `feat/lens-shell`. Brief: `docs/design/lens-shell-additions.md` (design §5, mock 4, Phase Q item Q5, acceptance 8). Spec: `docs/hexe-spec.md` §5, §6. Section 9 lists what needs the user; the note assumes each recommendation.

## 1. Summary

A scan task keeps a **run spec**: everything needed to start the same scan again. Rerun sends the spec as it was. Rerun with changes edits a copy of it. Per-run options are applied to a clone of the compiled `Check`, so the check file and the registry's copy are never touched. Every (re)run goes through today's one path (`scan_quick` → `run_scan` → a scope-attached `ScanRunner`).

What exists today:

| Piece | Where | State |
|---|---|---|
| `ScanRequest { target, template, point, check }` | `engine/scanner.rs:34` | carries the request **bytes** and the compiled `Check`, not a history id |
| `scan_quick` → `run_scan` | `engine/scanner.rs:145`, `:239` | scope always attached (`:255`), intrusive gate (`:267`) |
| `scan_id = "quick-{id}"` | `engine/scanner.rs:295` | `RequestId` is a per-session counter, so ids repeat across sessions |
| Row tag | `scanner/runner.rs:497`, `:602` | `origin_ref = scan:<scan_id>/check:<id>/step:<step>`, **no** `session_id` |
| `RunConfig { calibrate, control_samples, max_requests, shared_cookies, control, stop_on_first }` | `scanner/check.rs:258`, built at `:496` | private on `Check`, read by `ScanRunner::run` via `run_config()` (`runner.rs:191`) |
| `shared_cookies` | `scanner/check.rs:833` | **baked into each step's `use_cookie_jar` at compile time**; the per-step `no_cookie_jar` opt-out is not kept |
| `Check::with_max_requests` | `scanner/check.rs:597` | clamps down only (profiles use it, `profile.rs:403`) |
| Task row | `tools/scanner/mod.rs:125` `ScanTask { id, name, severity, context, state }` | keeps no spec |
| Firing | `app.rs:2278` `fire_scan` | template = the focused editor's bytes (a Recast draft has no history row) |
| Traffic filter terms | `tools/proxy/filter.rs:169` | `host`, `port`, `method`, `status`, `source`; nothing selects a scan |

## 2. What a task keeps

```rust
// hexe-tui/src/engine/scanner.rs (extended)
pub struct ScanSpec {
    pub target: Target,
    pub base: HttpMessage,              // the request under test, as run
    pub base_row: Option<HistoryId>,    // where it came from, if a history row
    pub point: InsertionPoint,          // span + context + name + base_value + encoding
    pub check: Check,                   // the compiled check AS RUN (Clone, Arc inside)
    pub check_digest: [u8; 32],         // SHA-256 of the check's source bytes
    pub recipe: RecipeChoice,           // CheckDefault | None | Named(String) | Inline(BuiltRecipe)
    pub overrides: RunOverrides,        // empty = the check's own [check.run]
    pub parent: Option<ScanId>,         // the task this rerun came from
}
pub struct ScanRequest { pub spec: ScanSpec }  // replaces the four fields
```

Decisions:

- **The base request is a copy of the bytes, plus the row id when there is one.** Reason: the brief says "by history id", but a scan fired from a Recast draft (`app.rs:2278`) has no row, and a row can be deleted and its body GC'd (`blobs` refcount, F1). An `HttpMessage` clone shares its buffer, so the copy is cheap. `base_row` is used for display (`#14`) and the pivot, never as the source of the bytes.
- **The point is kept whole** (`InsertionPoint`, `insertion/mod.rs:367`). Its span belongs to `base`, and `base` cannot change, so "Rerun as it was" never re-resolves anything. For "with changes" the point dropdown re-runs `discover_with(&base, DiscoverOptions { host: true, .. })` (`insertion/discover.rs:80`) off the UI thread and pre-selects the point with the same `Context::taxonomy()` and the same span.
- **The check is kept as run.** `Check` is `Clone`. Its text, payloads and steps survive the check file changing or being deleted. `check_digest` is new: `Check::from_toml` hashes its input bytes and keeps the hash (`Check::source_digest()`). Built-ins hash their `include_str!` text. When the registry's check with the same id has another digest, the form's Check row reads `reflected-input · changed since this run ▾`, offering `as run` (default) or `current`.
- **The recipe is kept as a choice, not only as bytes.** `CheckDefault` means whatever the check declares. `Named` is resolved again through `DirRecipeResolver` only when the user picks it in the form. A rerun as it was reuses the `BuiltRecipe` already inside the kept `Check`.
- **Tasks are session-only in Q5.** Reason: the brief asks for rerun, not for tasks surviving a restart, and persisting them means pinning blobs in the history store's refcount GC. The schema sketch for later is in section 7.
- **Scan ids become unique across sessions:** `scan_id = "q-<12 base62 random>"` (the canary id style, `cnry_<base62>`). Reason: `quick-7` repeats every session, so "Open its requests in Traffic" would also find last week's `quick-7`. The UI keeps showing its own short task numbers.

## 3. Per-run options

```rust
// hexe-core/src/scanner/check.rs (new)
#[derive(Debug, Clone, Default, PartialEq)]
pub struct RunOverrides {
    pub calibrate: Option<bool>,
    pub control_samples: Option<usize>,
    pub max_requests: Option<usize>,
    pub shared_cookies: Option<bool>,
}
impl Check {
    pub fn with_overrides(&self, o: &RunOverrides) -> Result<Check, OverrideError>;
}
```

- **The override enters before the runner, on a clone.** `ScanRunner::run` is unchanged because it already reads `check.run_config()`. `run_scan` calls `spec.check.with_overrides(&spec.overrides)?` and passes the result. The registry's `Check` and the file on disk are never touched (acceptance 8).
- **`shared_cookies` needs the per-step opt-out kept.** `CheckStep` gains `jar_opt_out: bool` (from `no_cookie_jar`, `check.rs:833`), so an override recomputes `use_cookie_jar = shared && !jar_opt_out` instead of flipping an opted-out step back on.
- **Validation** (refused with a message in the form, never clamped silently): `control_samples` in `0..=MAX_CONTROL_SAMPLES` (8, `check.rs:42`); `max_requests` in `1..=MAX_OVERRIDE_REQUESTS`. Proposal: **1000**, five times `DEFAULT_MAX_REQUESTS` (200, `check.rs:44`). Setting `calibrate = false` on a check with a `diff`/`anomaly` member is allowed but warned (`diff and anomaly need calibration · they will not fire`), because `needs_baseline()` (`check.rs:552`) still sends the baseline that `when` and `new_only` need.
- **Raising `max_requests` above the check's own value is allowed, up to the ceiling** (9.1). Reason: mock 4 shows `60` for a check that declares `40` (`reflected-probe.toml`), and the check's value is a default, not a safety rail. The field reads `60 · check says 40` and is marked changed.
- **Profiles still cap down.** `Profile::capped` (`profile.rs:403`) applies after the override, so a profile's `max_requests` and `request_budget` always win. Profiles are not wired into the TUI today (only tests use `Profile::run`), so Q5 adds no profile UI, only this ordering and a test.
- **The intrusive gate is unchanged** and is evaluated again on every rerun with today's `[scanner] intrusive_checks` (`engine/scanner.rs:267`). A task created while intrusive checks were on is refused on rerun after they were turned off.
- **The Apprentice gains nothing.** `RunCheckArgs { request_id, check_id, point }` (`apprentice/tools.rs:213`) stays as it is, and `run_check` (`engine/apprentice.rs:1178`) never builds a `RunOverrides`. A test asserts the `run_check` input schema has exactly those three properties.

## 4. Rerun and Rerun with changes

- **Rerun** builds a `ScanRequest` from the task's spec unchanged, with `parent = Some(task.scan_id)` and a fresh `scan_id`. It shows no form. Since [JB] (2026-12-22) it asks first (the check, the target, at most how many requests), then goes to the scope pre-check (section 5).
- **Rerun with changes…** opens mock 4's form, filled from the spec. Every field edits a copy of the spec:

| Field | Changes | New request built how |
|---|---|---|
| Check | another check from `scanner_checks(&point)` (the dropdown join, `engine/scanner.rs:122`), or `as run`/`current` | the chosen `Check` clone, its digest |
| Point | another point from re-discovery on `base` | the new `InsertionPoint`; the checks list is re-joined and an incompatible check is flagged |
| Recipe | `check default`, `none`, or a named recipe | `Check::with_recipe(Option<BuiltRecipe>)` (new, like `with_max_requests`) |
| Max requests, Calibrate + control samples, Shared cookies | the four overrides | `RunOverrides` |
| Target | **read-only** in Q5, shown with its live scope state | none (9.3) |

- `[ Run as it was ]` ignores the edits and is the same as Rerun. `[ Run ]` uses the edited copy. Changed fields carry a marker (the selected-row style plus `·` and the old value).
- **The first task stays in the list.** The rerun is a new `ScanTask` whose row adds `↻ from #3`. The task row gains `spec: Arc<ScanSpec>`, `scan_id`, `parent`, `requests_sent` and `txns: Vec<i64>` (from `RunReport::transactions`, bounded by `max_requests`).

## 5. Scope on every run

- The **UI pre-checks** with the scope as it is now (`EngineHandle::scope`, `url_status`) to fill the form's `Target … in scope | out of scope`. `[ Run ]` is disabled while the target is out of scope, and the reason is shown.
- The **runner gates every probe** as today (`with_scope`, `runner.rs:160`), reading the live `SharedScope`. A scope change between the press and the send is caught there and ends as `Rejected` with the runner's reason.
- **Changed by [JB], 2026-12-22:** a rerun asks first (`docs/ux/jobs.md` §12.4). For a first scan the line below still holds.
- No confirm is added. A quick scan does not confirm today, and the brief asks for "the usual scope check".

## 6. Open its requests in Traffic

- The runner also sets `session_id = scan:<scan_id>` on every row of a run (`runner.rs:602`, `:623`). Reason: `origin_ref` is per step and `HistoryQuery` matches it exactly (`history/query.rs:436`), while `session_id` is one indexed value per run and matches F1's "flow" meaning. A rerun gets its own `scan_id`, so its rows stay apart from the first run's.
- A new filter term `scan:<scan_id>` in `tools/proxy/filter.rs` maps to `HistoryQuery::session_id`. The task action is `AppRequest::ShowLoggerFilter("scan:q-…")` (the M9b pivot path, `app.rs:2485`), opened in Traffic. Rows from before Q5 have no `session_id`. For a task of the current session the term falls back to the task's `txns` id list.

## 7. Engine API, persistence later, bounds and tests

API: `ScanRequest` becomes `{ spec: ScanSpec }`. `scan_quick(request) -> RequestId` is unchanged. `ScanUpdate::Started` gains `scan_id` and `parent`. `ScanUpdate::Ended` gains `transactions` (capped at 256 ids, proposal). New `ScannerCmd::{Rerun, RerunWithChanges, OpenInTraffic}` (`tools/scanner/actions.rs`) with ids `scanner.rerun`, `scanner.rerun_edit`, `scanner.open_traffic`. Keys are proposed in `docs/ux/keybindings.md` by Q0's UX pass. Engine ⟂ TUI holds: `RunOverrides`, `with_overrides`, `with_recipe` and `source_digest` are core. `ScanSpec` is TUI-engine glue.

Persistence (not in Q5; sketch for a later item): a `scan_tasks` table in the converged store (F5): `id TEXT PK (scan_id), parent TEXT, created INTEGER, target TEXT, base_hash BLOB → blobs(hash) with refcount +1, base_row INTEGER NULL, point_json TEXT, check_id TEXT, check_toml BLOB → blobs, check_digest BLOB, recipe_toml TEXT NULL, overrides_json TEXT, verdict TEXT, requests INTEGER`. Keeping the check's source rather than the compiled check keeps it re-compilable. Bound: the newest 500 tasks per project (proposal); older ones are deleted and unpin their blobs.

Bounds in Q5 (proposals): at most **200 tasks** kept in the session list; Clear finished drops them and their specs. At most **256** txn ids per task.

Tests:

- Core: `with_overrides` changes only the four fields; `shared_cookies = true` does not re-enable an opted-out step; validation errors; a profile cap beats an override; `source_digest` is stable for built-ins and changes when the TOML changes.
- Engine: a rerun keeps `base`, `point` and `check` byte-equal; `session_id` is on every row of a run; scope removed between runs → `Rejected`, zero accepted connections on the local server; intrusive off → refused on rerun.
- **Acceptance 8 (integration, local loopback server):** run `reflected-input` on `param.value q`, then rerun as it was, then rerun with `max_requests = 5`. Assert three tasks in the list, the third sent ≤ 5 requests, and the check file's bytes and mtime are unchanged (a project `checks/` copy).
- Apprentice: the `run_check` schema has no override field.
- TUI: snapshots of the task row with `↻ from #n`, and of the form at 80×24 with changed markers; keyboard and mouse on `[ Run ]`, `[ Run as it was ]` and `[ Cancel ]`.

## 8. What the brief says that the code makes harder

- "Base request by history id": often there is no row (Recast draft), so section 2 copies the bytes.
- "Recipe": a task has no separate recipe today; it is inside the compiled check (private `recipe` field). Changing it needs `Check::with_recipe`.
- "Shared cookies" is compiled into the steps, so the override needs the kept opt-out.
- Mock 4's check name `reflected-probe` is the file name; the check id is `reflected-input`. The form shows the check's `name`.

## 9. Open questions for the user

1. **May an override raise `max_requests`?** *Recommendation:* yes, up to a ceiling of 1000 (proposal), marked as changed; profiles still cap down. The alternative is lower-only, like profiles, which contradicts mock 4.
2. **Do tasks survive a restart?** *Recommendation:* not in Q5 (session-only, with the bytes copied); the `scan_tasks` table in section 7 is a later item.
3. **Is the Target field editable?** Mock 4 shows it with a scope state. *Recommendation:* read-only in Q5. Changing the target is a new scan from Recast, which keeps "the base request as run" honest.
4. **`[ Run as it was ]` when the check changed on disk.** *Recommendation:* use the check as run (the kept clone), and show `changed since` with a choice in the form.

## 10. Build plan

1. Core: `RunOverrides`, `Check::with_overrides`, `with_recipe`, `source_digest`, `CheckStep::jar_opt_out`, runner `session_id`; unit tests.
2. Engine glue: `ScanSpec`, unique `scan_id`, the extended `ScanUpdate`s, rerun plumbing; engine tests and acceptance 8.
3. TUI: the task row model, Rerun, the `scan:` filter term and Open in Traffic; snapshots.
4. TUI: the Rerun-with-changes form (mock 4), point re-discovery off the UI thread, changed markers; snapshots and mouse.
5. Docs: the scanner section of `docs/ux/` and the `CLAUDE.md` decision line.

## Decided by the user (2026-11-18)

Approved with these answers; they override any recommendation above that differs.

- **A per-run override may raise `max_requests`** above the check's own value (the proposed ceiling of 1000 stays a proposal; the intrusive gate and the Apprentice's `run_check` are unchanged — no overrides for the agent).
- **Tasks persist inside the current project** (not session-only): a stored task list with what each task ran, bounded, reloaded on open; a task that was running when HEXE closed reloads as interrupted, never as running.
- **Target is editable** in the rerun form. The scope check runs on the edited target, with the scope as it is now, before anything is sent.

## Built (Q5, 2026-11-18)

What the code does, where it differs from the sections above.

- **Model in core.** `hexe_core::scanner::task`: `ScanId` (`q-` + 12 base62 from the CSPRNG), `ScanSpec` (target, base bytes, `base_row`, point, the check **as run** with `check_digest`, `RecipeChoice`, `RunOverrides`), `ScanTask` (number, `ParentRef`, timestamps, `TaskState`, sent/budget, issues + worst severity, ≤ 256 txns) and the bounded `TaskBook`. `ScanSpec::effective_check()` = kept check → recipe choice (`Check::with_recipe`) → `Check::with_overrides` on a clone. `ScanRequest` (engine) is `{ spec, parent }` with `ScanRequest::new(target, template, point, check)` for a first run.
- **Overrides.** `RunOverrides { calibrate, control_samples, max_requests, shared_cookies }` (serde, `deny_unknown_fields`); `max_requests` in `1..=MAX_OVERRIDE_REQUESTS` (**1000, a proposal constant**), `control_samples` in `0..=8`, refused never clamped. `CheckStep::jar_opt_out` keeps `no_cookie_jar`. A profile's `with_max_requests` applied after still wins. The Apprentice's `run_check` builds no overrides (schema test: exactly `request_id`, `check_id`, `point`; `additionalProperties: false`), and its runner does not tag `session_id` (`ScanRunner::with_session_tag` is opt-in, set only by the quick scan).
- **Check as run.** `Check` keeps its TOML source (`source_text`), its SHA-256 (`source_digest`), its recipe as written (`recipe()`), whether its payloads came from `@file`, and whether a `diff`/`anomaly` member needs calibration. `Check::from_stored(source, payloads, recipe)` recompiles a stored check through the ordinary compiler with the kept payload list / recipe (never today's folders).
- **Persistence (section 7 replaced; user decision).** Not a `scan_tasks` table but JSON lines, by analogy with `handoffs.jsonl`: `<project>/scanner/tasks.jsonl`, one `TaskRecord` per line (`v = 1`), 0600 in an owner-only folder on the blocking pool, flushed at shutdown after running tasks are marked `interrupted`. *Q5 review (QA-1745):* the file is an **append log** — the book journals which tasks changed (`TaskBook::take_changes`), changes within 250 ms are coalesced into one write that appends one line per changed task (a later line of an id replaces the earlier one, `{"v":1,"gone":"q-…"}` removes it), and the whole file is rewritten atomically (`fsutil::write_atomic`) only to compact it: when the appended bytes outgrow the last rewrite (or 4 MiB), when it would pass 48 MiB, after Clear finished, after a load that skipped lines, or when the file is not the length the writer left. Bounds: 200 tasks (oldest finished evicted, running never), base copy ≤ 1 MiB **in memory and on disk** (a larger request is not kept: this run uses the caller's copy; a rerun reads the task's history row if it still exists and the point still fits it, else it is refused with the reason), `@file` payloads ≤ 256 KiB, line ≤ 3 MiB, file ≤ 48 MiB (oldest lines left out when writing; a larger file is set aside as `.bad`). Load: caps before allocation, bad/foreign-version lines skipped and counted (a repeated id is the log replacing it), every field re-capped, the point validated against the base copy (else the copy is dropped), the check recompiled (else `check = None`, the registry's current check of that id is used), `running` → `interrupted`. **The stored request bytes may contain secrets** — the same exposure as the history store in the same folder. Because the base request is copied into the record, no blob refcount pinning is needed. Issue rows are not persisted (counts are); the Issues pane of a reloaded task says `1 issue · its rows are in Traffic` with the `scanner.open_traffic` key (menu-layout §5.1).
- **Rows.** Every probe of a quick scan / rerun carries `session_id = scan:<scan_id>` and `origin_ref = scan:<scan_id>/check:…/step:…`. The filter term `scan:q-…` (Logger structured filter) maps to `HistoryQuery::session_id`; no txn-list fallback (every Q5 task has a session id).
- **Scope.** Every (re)run goes through `scan_quick` → the scope-attached runner, which checks every probe against the live scope (the edited target included) before it is sent; the form pre-checks with `Scope::request_in_scope` on the edited target.
- **Form.** Target is an editable text field (user decision). The dropdowns are drawn by the form (not the app's context-menu overlay). Points and saved recipes come off the UI thread (`EngineHandle::scan_form_options` → `EngineNotice::ScanForm`); checks are the dropdown join of the chosen point (`scanner_checks`), the kept check flagged `not for <label>` when it no longer fits, and `as run` / `current` offered when the registry's check digest differs.
- **Decision line for `CLAUDE.md`** (not written by the implementer; for the orchestrator to append): *Scan tasks (Q5, 2026-11-18): a task keeps a `ScanSpec` (copied base bytes + row id, point, check as run + SHA-256 of its TOML, recipe choice, `RunOverrides`, target) in `hexe_core::scanner::task`; overrides apply to a clone (`Check::with_overrides`, `max_requests` ≤ 1000 proposal, may raise); tasks persist as `<project>/scanner/tasks.jsonl` (0600, atomic, bounded, hostile-safe, running → interrupted); rows carry `session_id = scan:<q-id>`, filter `scan:`; the Apprentice's `run_check` is unchanged.*
