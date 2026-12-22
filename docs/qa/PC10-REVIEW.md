# PC10 independent QA fourth review — REJECTED

- Review date: 2026-12-18
- Reviewer session: `pc10-qa`
- Worktree / branch: `/home/user/.vibe/worktrees/pc10-plugin-tools` / `feat/pc10-plugin-tools`
- Base: `91d6daea87ec6b690c9d6e2a980d3e4e1c279ead`
- Exact implementation HEAD reviewed: **`52a90249c3caaab34c066aee45f64ef054a2b97a`**
- Previous rejected implementation HEAD: `71d42301a64e4e7612dfca26cb71771aaa8aeb0f`
- Preserved third QA rejection: `8cf346730c8f7330491b560fa66a6851d7c9ca02`
- Earlier QA rejections: `83333ebdb887f18943ceabeedbee9c565d4b1ff8`, `c2d75d4280855d4cede2dd5bd47fbef57c982d47`

Initial HEAD, branch, clean status, coordinator ACTIVE status, zero active leases, and empty NOTICE were verified directly. The candidate changes exactly six paths: `plugin/host.rs`, `plugin/registry.rs`, `plugin/tool.rs`, `docs/arch/plugin-contributions.md`, `docs/EXTENSIONS.md`, and `docs/design/decisions.md`. Its commit has both required trailers. QA read the candidate diff, the full base..HEAD diff, the current and prior reviews/issues, the handoff, and the surrounding host/registry/tool lifecycle. No production code, test, plugin, jobs, TUI, access, history, or frozen-corpus file was edited by QA.

## Verdict

**REJECTED [PC10] `52a90249c3caaab34c066aee45f64ef054a2b97a`.** PC10 remains unticked.

The two original asynchronous QA-3031 orderings are fixed, the five new tests are meaningful, their pre-fix red/control evidence is valid, and every independent gate is green. Approval is nevertheless blocked by two public ticket-lifetime defects in the new cohort machinery:

1. **QA-3039:** a stale result from a repeated `PendingRegister::run` cancels an already accepted cohort, removing live tools/refusals and access.
2. **QA-3040:** `PluginHost::finish` never checks that the `Registered` result belongs to the `PendingRegister` ticket. A ticketless old finish can therefore cancel a newer generation's cohort and access.

These are branch-by-branch public-API reproductions below, not claims that the existing green tests cover them. QA was forbidden to add tests or production files, so no new test file was created. The implementer must turn both sequences into regressions and supply pre-fix red/control evidence.

## What is fixed and verified

### Original QA-3031 asynchronous orderings

| Boundary | Fourth-review disposition |
|---|---|
| `begin_load → unload → late pending.run → finish` | **PASS.** `unload` marks the ticket cohort cancelled before removing it. A late `Registrar::new` skips access setup and tool storage; ticketless `finish` cancels before handles drop. `async_unload_before_run_destroys_cohort_and_access` passes independently and in the full workspace. |
| `pending.run → unload → set_access/re-preset → finish` | **PASS.** Unload cancellation destroys the old slots/refusals/overflow and takes only that cohort's access ownership. A later external preset cannot revive rows. `async_unload_after_run_preset_destroys_multi_slot_overflow` passes independently and in the full workspace. |
| Successful finish then loaded disable | **PASS.** Only `PluginHost::finish` changes Pending to Accepted. Multi-slot accepted cohorts suspend and reveal their intended rows on user disable; enable starts fresh. `finished_loaded_disable_suspends_control` and the earlier cohort tests pass. |
| Abandoned result and partial failure | **PASS for the tested single-run paths.** `async_abandoned_registered_cancels_cohort_and_access` and `async_partial_failure_cleans_cohort_and_access` pass. QA-3039/3040 cover different, untested ownership boundaries. |
| Direct/simultaneous generations, preset/forget, overflow | **PASS for existing tests.** Direct drop/re-registration, simultaneous handles, access reconciliation, deterministic generation ordering, and generation-local 70-row overflow remain green in the 24-test native suite. |

`ToolState::cancel_cohort` removes only the matching cohort id, and access deletion is guarded by `take_access_owner`. The lifecycle mutex uses a consistent lifecycle→registry lock order; no plugin callback was found under that mutex and no new lock-order deadlock was identified. These correct properties do not cure the result/ticket ownership defects below.

### Five new tests and pre-fix evidence

The five tests exercise both original orderings, abandoned `Registered`, partial failure, and a legitimate loaded-disabled multi-slot/overflow control. Temporary commit `ea6d4be6767119e0138303d1fbc7cc129798b9d1` changes only the test module/import/helper in `plugin/tool.rs` on top of the third QA rejection; it does not contain the production fix.

- Pre-fix red lease `lease-1a2886b4788-8887c5`, rc=101: all four async tests fail at their intended row/access assertions. Log: `/home/user/.vibe/coordination/PC10-prefix-ea6d4be-async-red.log`.
- Pre-fix control lease `lease-1a2886dcf61-9a156b`, rc=0: `finished_loaded_disable_suspends_control` passes 1/1. Log: `/home/user/.vibe/coordination/PC10-prefix-ea6d4be-control.log`.
- Both result JSONs record the temporary commit, `pc10-implementer`, PC10, assigned worktree/target, required cargo environment, and FINISHED status.

This is valid evidence that the new tests distinguish the old async behavior. It is not evidence for QA-3039/3040, which have no regressions yet.

## Blocking finding 1 — QA-3039: stale duplicate result cancels Accepted

**Files:** `crates/hexe-core/src/plugin/host.rs:167-171,234-258`; `crates/hexe-core/src/plugin/tool.rs:388-406,958-973`.

`PendingRegister::run` takes `&self`, so public callers can run it more than once. Every result receives a new unhandled `CohortLife` for the **same** cohort. Successful `finish` marks only the consumed pending/result lives handled. Dropping another result then calls `cancel_tool_cohort`; `ToolCohort::cancel` unconditionally stores Cancelled even after Accepted, and cancellation removes every slot/suspended row for that cohort and forgets access when this cohort owns it.

A regression can be written inside the existing tool test module with its current helpers:

```rust
let registry = PluginRegistry::new();
let mut host = PluginHost::new(registry.clone());
let pending = host
    .begin_load(Arc::new(ToolPlugin::new("async.duplicate", ids(1, "t"))))
    .unwrap();
let accepted = pending.run();
let stale = pending.run(); // same ticket and ToolCohort
host.finish(pending, accepted).unwrap();
assert_eq!(registry.tools().len(), 1);

drop(stale);
assert_eq!(registry.tools().len(), 1); // branch trace at HEAD: actual 0
assert!(registry.access("async.duplicate").is_some()); // actual None
assert_eq!(host.state("async.duplicate"), Some(crate::plugin::PluginState::Enabled));
```

The second registration's duplicate declaration is a per-entry refusal, not a failed run, so both results are valid `Registered` values. After the first is accepted, dropping the second removes the accepted generation while the host still says Enabled and retains its now-stale handles. At `71d42301a`, without the new `CohortLife`, dropping the second result did not cancel the first result's cohort; this is a regression introduced by the candidate.

**Expected:** one ticket has one result owner, or repeated runs are explicitly rejected; stale/abandoned results must never cancel an Accepted generation. Cancellation should not overwrite Accepted accidentally. Add this regression and a loaded-disable/access control, with red evidence on the candidate and a control on the prior behavior.

## Blocking finding 2 — QA-3040: result ticket is not checked

**Files:** `crates/hexe-core/src/plugin/host.rs:429-463`; `crates/hexe-core/src/plugin/tool.rs:373-376`.

`finish` searches only for `pending.ticket`. It never compares `life.cohort.ticket()` or plugin id with that pending ticket; the cohort ticket getter is used only by `Debug`. Thus the result's cohort can be accepted or cancelled under a different pending operation.

This sequence uses one run per pending value and directly crosses an unload/new-generation boundary:

```text
ra = pendingA.run()
host.unload(id)                         // cancels/removes A
pendingB = host.begin_load(new plugin with the same id)
rb = pendingB.run()                     // new live B slots/refusals/access
host.finish(pendingA, rb)               // mismatched public arguments
```

At HEAD, `pendingA.ticket` is absent, so the early ticketless branch calls `life.cancel()` on **rb/B**, then on pendingA/A, and returns `Ok`. B's slots/refusals are destroyed and B's access is forgotten because B still owns that record. B's own registering entry remains, now with a cancelled cohort. The old A finish has erased the newer B generation, contrary to the generation-isolation contract.

**Expected:** before removing an entry or changing any cohort, verify that result ticket and plugin id match the pending ticket. A mismatched pair must be rejected without damaging B; a ticketless A finish may clean only A-owned state. Add distinct-generation row/access assertions for both mismatch directions and for old-finish/new-run ordering.

## Previous findings regression status

| Finding | Status at `52a90249c3caaab34c066aee45f64ef054a2b97a` | Independent evidence |
|---|---|---|
| QA-3029 pure isolated Rhai / no hidden callbacks | **RESOLVED / RE-VERIFIED** | `RhaiTools` retains only AST/budget/declarations and both functions use `call_pure`; that builds a fresh sandboxed engine and empty `Scope`, with no settings/secrets/stores/state/views or writable `Script::call` path. The example uses explicit `args.words`. Rhai lease passed 12/12, including hidden-read/write and manifest non-default-args tests. |
| QA-3030 mandatory fail-closed scope | **RESOLVED / RE-VERIFIED** | Public and detailed dispatch require `TargetPolicy`; the sole provider call follows input shaping/validation/mediation. Jobs still defaults to `AlwaysConfirm`; `AlwaysAllow` is explicit test/trusted automation. Native 24/24 and jobs 7/7 passed. |
| QA-3032 complete declarations / counted bounds | **RESOLVED / RE-VERIFIED** | The entire Rhai-bounded array is processed without `.take(56)`; accepted caps remain 8/plugin and 64 total. Existing generation-local refusal overflow tests pass. QA-3039/3040 concern lifetime, not declaration parsing. |
| QA-3033 wrong-type declarations | **RESOLVED / RE-VERIFIED** | Present wrong-typed title/hint/input/id values refuse only their entries; absent optional keys default and valid siblings stand. Rhai 12/12 passed. |
| QA-3034 outer faults versus element skips | **RESOLVED / RE-VERIFIED** | §6.12/EXTENSIONS and tests still distinguish outer wrong-shape faults from malformed array-element skipping. Rhai 12/12 passed. |
| QA-3035 unique titles ≤32 | **RESOLVED / RE-VERIFIED** | Suffix space is reserved before truncation and checked fallbacks refuse ununique results. The maximum-length native regression passed. |
| QA-3036 args/engine-only docs and manifest example | **RESOLVED / RE-VERIFIED** | Guides distinguish validated tool args from forbidden process args; the example disclaims Jobs-tab UI and uses explicit non-default `args.words`. The real manifest-package test is included in Rhai 12/12. |
| QA-3037 filter_lang report | **OPEN, separate** | Fixed-seed focused lease passed 1/1 and both properties passed in the fresh full workspace. Original exact debug string, RNG seed, proptest version, commit, and failing log remain missing. |
| QA-3038 render-view gate flake | **GREEN AT THIS HEAD; original cause unproven** | Fresh full workspace passed 11,633/0/68, including `superseded_requests_are_cancelled`; no FAILED/EMFILE signature. Original red evidence remains preserved. |

API 1.8 remains additive, all six binding decisions remain present, and the engine-only/no Map/no fetch/no capability/no Jobs-tab TUI scope is intact. The new lifecycle documentation is inaccurate to the extent it claims all abandoned results and older cancellations are safe; QA-3039/3040 are counterexamples.

## Original requirement matrix

| Requirement | Result | Assessment |
|---|---|---|
| 1. §6.12 | PARTIAL | Six decisions, contracts, shapes, caps, purity, scope, and lifecycle text exist. The blanket abandoned-result/older-cancellation wording is contradicted by QA-3039/3040. |
| 2. Six appended decisions | PASS | All six remain accurately recorded. |
| 3. `tool.rs` surface | PARTIAL | Types, provider, errors, validation, clamping, caps, collision/title handling, containment, mediation, and generation-local logs exist. Cohort cancellation is not ownership-safe. |
| 4. Registry / host ownership | **FAIL** | `Surface::Tool`, handle removal, access reconciliation, and pending/accepted/cancelled state exist. Result/ticket ownership fails QA-3039/3040. |
| 5. `rhai_tools.rs` | PASS | Arity, shared parsing, per-entry refusal, load failures, input maps, pure calls, and containment remain correct. |
| 6. Bridge / exports / API | PASS | Detection/docs/exports and additive API 1.8 remain intact; independent pins passed 2/2. |
| 7. Jobs bridge | PASS | Worker containment, mandatory scope, redaction/scrollback, and drafts only remain; jobs passed 7/7. |
| 8. Tests | PARTIAL | Existing tests are meaningful and green, but omit repeated-run stale results and mismatched ticket/generation pairs. |
| 9. Docs / example | PARTIAL | EXTENSIONS, §6.12, decisions, site guides, and directory example remain accurate except for the lifecycle safety overclaim. |
| 10. Frozen corpus | PASS | Tree identical to base; all five frozen integration tests passed independently and in the full gate. |
| 11. Pin / path scope | PASS | `b9df47d28` remains the approved API pin. The candidate's six paths match the approved expansion; no other candidate path changed. |
| 12. Hygiene | PASS | No secrets, private/CA keys, captured traffic, project files, unrelated edits, or implementer-ticked PC10 box found. PC10 remains unticked. |

## Ownership, corpus, and frozen-file checks

- Candidate `host.rs` changes under the **explicitly approved sole ownership expansion**: base blob `6634232c310b8b52183c4006b6bf4fb71c5a59e9`, candidate blob `158ab1c9f27d72d4bc68104b3a2ecde9b597b023`.
- `access.rs` base and candidate blob are both `6b3ad7277829a8a74a1040d52a98dd4d8eb0364b`.
- Frozen corpus base and candidate tree are both `052a049c0e099576be41e3f44c47fd4a48f1af46`.
- `crates/hexe-tui/src/render_view` and `render_view.rs` have no base..HEAD diff. `history/filter_lang` is also untouched.
- Public `RefusedTool { plugin_id, id, reason }` is unchanged. API remains 1.8; the approved pin accepts 1.7/1.6/1.5 and rejects 1.9.
- Added-line hygiene scans found no private key, access-key, authorization/cookie, captured-traffic, CA-key, or project-file artifact. No `proptest-regressions/history` artifact was created.

## Implementer evidence inspected

Every cited final result JSON was machine-checked for exact commit `52a90249c3caaab34c066aee45f64ef054a2b97a`, session `pc10-implementer`, item PC10, required worktree/target, argv, `CARGO_INCREMENTAL=0`, `CARGO_BUILD_JOBS=2`, FINISHED status, and cited exit code. Independent log summation matched the handoff:

- fmt `lease-1a28876b14c-7a27b7` rc=0; clippy `lease-1a28876fa4c-0268e0` rc=0.
- Native `lease-1a28878a6e0-88be3c` 24/24; Rhai `lease-1a2887b1785-cb8e49` 12/12; jobs `lease-1a2887b4d91-ead84c` 7/7.
- Corpus `lease-1a2887b8583-26cf8a` 8/8; folder `lease-1a2887be7b6-a8b41b` 1/1; native demo `lease-1a2887c1008-6159dc` 1/1; API `lease-1a2887c385a-b2332f` 2/2.
- Workspace `lease-1a2887c820e-88f597` rc=0, **11,633/0/68 over 85 blocks**, with all five new tests and the render-view test explicitly green.

These results were not substituted for independent QA leases and do not cover the two blocking sequences.

## Independent QA leases

Every result JSON below was machine-checked for the exact reviewed commit, `pc10-qa`, item PC10, required worktree/target, exact argv, structured `CARGO_INCREMENTAL=0` / `CARGO_BUILD_JOBS=2`, FINISHED status, and rc=0. Commands used soft fd 8192 and `PROPTEST_DISABLE_FAILURE_PERSISTENCE=1`; the focused proptest shell also exported `PROPTEST_RNG_SEED=0`. Coordinator, cargo, and the active TUI test process were inspected at soft fd 8192 during the full gate.

| Lease | Exact cargo command | Actual result |
|---|---|---|
| `lease-1a288a92bb3-1260ee` | `cargo test -p hexe-core plugin::tool -- --nocapture` | 24 passed / 0 failed |
| `lease-1a288a75c2e-32b8c1` | `cargo test -p hexe-core plugin::rhai_tools -- --nocapture` | 12 passed / 0 failed |
| `lease-1a288a78483-b28f25` | `cargo test -p hexe-core jobs::plugin_tool -- --nocapture` | 7 passed / 0 failed |
| `lease-1a288a7ace8-442fe1` | `cargo test -p hexe-core corpus -- --nocapture` | 8 passed: 3 plugin-corpus + 5 piece-store |
| `lease-1a288a7fcaa-48bae4` | `cargo test -p hexe-core the_api_is_one_eight_and_an_older_plugin_still_loads -- --nocapture` | 2 passed / 0 failed |
| `lease-1a288a8250a-ee80c0` | `cargo test -p hexe-core the_pins_folder_holds_exactly_the_listed_pins -- --nocapture` | 1 passed / 0 failed |
| `lease-1a288a84d65-233bc4` | `cargo test -p hexe-core the_native_demo_is_as_pinned -- --nocapture` | 1 passed / 0 failed |
| `lease-1a288a88f13-57ea96` | `cargo fmt --all -- --check` | fmt pass |
| `lease-1a288a8cb1a-510aec` | `cargo clippy --workspace --all-targets -- -D warnings` | clippy pass |
| `lease-1a288a8f372-46a8e9` | `cargo test -p hexe-core history::filter_lang::tests::round_trips -- --nocapture` | 1 passed / 0 failed, shell seed 0 |
| `lease-1a288958ea6-9544b4` | `cargo test --workspace` | **11,633 passed / 0 failed / 68 ignored**, 85 blocks; wall 1,156.0 s |

An earlier independent native run, `lease-1a2889556bf-ce0bf2`, also passed 24/24; the logged repeat above is the cited final native evidence. Full log: `/home/user/.vibe/coordination/PC10-qa-52a90249-workspace.log`. It contains no `FAILED`, `Too many open files`, or os-error-24 signature and explicitly prints both filter-lang properties and `render_view::tests::superseded_requests_are_cancelled ... ok`.

The corpus filter's eight passes comprise three frozen integration tests plus five same-filter piece-store tests. Separate folder and native-demo leases prove the other two frozen integration tests; all five are green.

## QA-3037 / QA-3038 preservation

QA-3037 remains separate and unresolved. `/home/user/.vibe/coordination/PC10-PROPTEST-EVIDENCE.txt` remains SHA256 `3816ebb4c17c29a2bdde1ac77fc4a8c1a2360931fa3b1e22711901229c739223`. No property, evidence, history source, or unrelated test was changed. Green fixed-seed and full-workspace runs do not supply the missing original debug string/seed/version/commit/log and do not prove the report false.

QA-3038 is green at this exact HEAD, but its original cause remains unproven. Original red log SHA256 `eaa30d7650596699dbb7befbf0f0671066ac82fdb9ec8e18b6855fcd8940c1db` and focused log SHA256 `f5d3af6157289466bfe2c76cecbd9c7c9207e9f596d071e05bce2e25efccd1fb` are preserved. The original red run is not reclassified as green.

## Required follow-up

Return QA-3039 and QA-3040 to `pc10-implementer`. Make result ownership one-shot and ticket-checked, prevent stale drops from cancelling Accepted/newer generations, and add the two reproductions with pre-fix red/control evidence. Re-run independent review after the fix. Jobs-tab TUI integration and the PC8 JSON-RPC mirror remain separate follow-ups. QA-3037 still needs its original evidence; QA-3038's original red evidence must remain preserved.

QA-owned files for this fourth review: `docs/qa/ISSUES.md`, `docs/qa/PC10-REVIEW.md`, and `PROJECT_CHECKLIST.md`. No other path is to be committed by QA.
