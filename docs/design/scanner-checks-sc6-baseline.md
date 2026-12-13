# SC6 baseline — race and rate, tests first, core pass (2026-12-07)

Phase 2, pass 1 of 2 (`hexe-core` only) of milestone SC6 (plan
`docs/design/scanner-checks-plan.md` §3 SC6, §7 "SC6"; ideas §4.5, §9). Run once
against the SC6 compile stubs at `441e2a0a` (main with SC5), before any check or
profile exists. The TUI / Apprentice gating tests are pass 2.

`cargo test -p hexe-core --test scanner_gt`: **1156 pass, 54 fail**. Every
failure is `unknown check`, `unimplemented: …` or one budget verdict (QA-2800).
No `HARNESS ERROR`; nothing outside the SC6 set fails.

## Stubs and harness changes

- `CheckStep::{parallel, sync, repeat, rate}` getters (they return the fields).
- `scanner::ProfileOffer { oast_backend, intrusive_checks }`,
  `offered_profiles(ProfileOffer)` (stub: ignores `intrusive_checks`) and
  `load_intrusive_builtin_profiles()` (stub: empty).
- Harness: the fixture server records each request's arrival time
  (`Server::arrivals`) and ends the connection after a `Connection: close`
  reply (`Reply::close`); `RunOpts::cancel_before`; `Evidence::Set { min_total,
  min_matched }` (a set summary over the whole response set, every txn named);
  SC6 budgets; catalogue and scorecard section "Race and rate checks (SC6)".

## Deterministic models (no wall-clock luck)

- **Coupon** (`limit-overrun`): the redemption is checked at arrival, committed
  800 ms later, and the reply waits the same 800 ms. A sequential send always
  sees the commit; only requests arriving inside one window double-spend. The
  locked twin commits at arrival.
- **Stock** (`parallel-divergence`): every reply waits 800 ms; the first request
  arriving while another is in flight gets a different answer.
- **Login** (`rate-limit-missing`): a per-run attempt counter; the twin answers
  429 + `Retry-After` from the 6th attempt (the baseline is the 1st).
- `sc6_engine::model_*` prove the models with today's race engine (a custom race
  re-sending the coupon code double-spends; 6 sequential sends never do; the
  locked twin never does; `Connection: close` still double-spends; the stock
  diverges only under a race). These pass.

## Tests

| Area | File | Tests | Fail now |
|---|---|---|---|
| `limit-overrun` fixtures | `checks/sc6.rs` | tp (high/firm, `Set{2,2}`), twin, trap_generic_marker (inconclusive), trap_random_500, trap_dynamic, var_no_keepalive, var_json_body, var_dynamic; 3 N/A | 8 · `unknown check` |
| `parallel-divergence` fixtures | | tp (info/tentative), twin, trap_dynamic, var_same_status, var_dynamic, var_json_body | 6 |
| `rate-limit-missing` fixtures | | tp (low/tentative, `Set{6,0}`), twin (429 after 5), trap_lockout_text, trap_retry_after (503), trap_help_text_and_429, trap_already_locked, var_help_text_in_baseline, var_json_login | 8 |
| T5 / T6 / T9 per check | | t5_dedup, t6_scope, t9_cancel (race-aware: ≤ one round), t9_cancelled_before_sends_nothing, t9_huge_body, t9_endless_body | 18 |
| Extras | | sc6_check_classes_and_caps, sc6_checks_declare_their_params, sc6_checks_are_offered_where_they_apply, lo_races_unmodified_copies_and_sends_nothing_first, lo_without_a_marker…, lo_short_marker…, lo_budget_cuts_the_race, pd_races_its_marker_copies, rlm_without_account_safe…, rlm_account_safe_must_be_true, rlm_respects_its_rate | 11 |
| Budget (custom checks) | `sc6_engine.rs` | race fan-out counts every copy; never exceeds `max_requests`; after calibration; `parallel × repeat`; rate probes capped; rate probes share with the baseline; cancel before / mid-run | 0 (pass already) |
| | | races_cut_by_the_budget_are_inconclusive | 1 (QA-2800) |
| `state-changing` profile | `sc6_engine.rs` | bundles the race and rate checks (all intrusive, member cap ≥ 20); never inside another profile (passes already); offered only with intrusive checks | 2 |
| Catalogue | `catalogue.rs` | every_sc6_check_is_catalogued_with_tp_and_twin; 3 × catalogue_matches_the_tests | 0 |

T9 cancel: the standard "≤ 2 requests" cannot fit a race. SC6 checks get
`t9_cancel_race` (cancelled at the first arrival: at most one race round of the
check's `parallel`, or 2 for a one-at-a-time check) plus "cancelled before: 0
sent, no issue".

## Defaults chosen (for review)

1. **Where `limit-overrun` is offered:** at the `method` structural point only
   (it re-sends the request unmodified; a value point would claim a placement it
   never makes). `parallel-divergence` and `rate-limit-missing` place a benign
   marker and are offered at value points (`param.value`, `body.form.value`,
   `body.json.value`), never at `method`.
2. **"Too generic" success marker:** `success_marker` is a required
   `[check.params]` value (no default). Shorter than 4 bytes after trimming →
   `ScanError::ParamRefused` naming it, before any send. A marker that matches
   **every** response of the race is too generic to tell success from refusal →
   `Inconclusive` (so a race where every copy really succeeded is a lead, not a
   claim).
3. **`rate-limit-missing` budget:** the baseline **counts**: at most 10 requests
   per run in total, `repeat + 1 ≤ 10`, and enough attempts to pass a limit of 5
   (`repeat + 1 > 5`); `rate` set and at most 10/s. `account_safe` is a required
   param; any value but `true` refuses the run before any send (`ParamRefused`
   or `NotApplicable`).
4. **Plan's "trap: throttling text in the baseline (`new_only`)"** is scored as a
   *variant* (`var_help_text_in_baseline`, fires): help text naming throttling on
   every page must not read as a limit. Two traps keep the other side honest:
   that help text plus a real 429 stays quiet, and an account **already locked**
   at the baseline stays quiet (a negated `new_only` signature alone would
   report it).
5. **Budget-cut race:** a race narrower than its `parallel`, or a payload left
   unraced, ends `Inconclusive("budget exhausted")` (QA-2800).
6. **`state-changing` profile API:** not in `load_builtin_profiles()` /
   `builtin_profile_sources()` (the ordinary set, which the Apprentice's `scan`
   resolves from), but in `load_intrusive_builtin_profiles()`, and offered by
   `offered_profiles(ProfileOffer { intrusive_checks: true, .. })` only. With
   `intrusive_checks = false` the offer equals today's
   `offered_builtin_profiles(oast)`. Because the profile never enters the
   ordinary set, `builtin_profiles_bundle_no_intrusive_member` needs **no**
   `state-changing` exemption and stays unchanged. Its members: at least the three
   SC6 checks, all intrusive; the SC5 intrusive checks (§4.4) may be added.
7. **Rate and time scale:** `rate` is not scaled by `with_time_scale` (the
   spacing test asserts a lower bound of `0.9/R` in real time).
8. **Race evidence:** `limit-overrun`'s issue carries a `set_summary` over the
   whole race and names every copy's txn; `rate-limit-missing`'s over ≥ 6
   responses.

## Pass 2 — intrusive gating in `hexe-tui` (2026-12-07)

The existing gates, pinned for the SC6 checks and profile. `cargo test -p hexe-tui
--bin hexe sc6`: **0 pass, 6 fail**, each with `unknown check `limit-overrun``
or the missing `state-changing` profile.

| Test | File | Pins |
|---|---|---|
| `the_dropdown_offers_the_sc6_checks_only_with_intrusive_checks` | `engine/sc6_gating_tests.rs` | `scanner_checks` / `scanner_checks_any` hide the three while `[scanner] intrusive_checks` is off and `scanner_intrusive_hidden` counts them; flag on: offered, 0 hidden |
| `state_changing_is_offered_only_with_intrusive_checks` | | new `EngineHandle::scanner_profiles()` (over core `offered_profiles`, Oracle + flag): `state-changing` only with the flag; no other offered profile bundles an intrusive / SC6 check |
| `quick_scan_and_rerun_refuse_the_sc6_checks_while_off` | | `scan_quick` and `ScanRequest::rerun` end `Rejected("Intrusive check · …")`, 0 requests |
| `run_check_refuses_the_sc6_checks_whatever_the_flag` | `engine/apprentice_sc6_tests.rs` | Tier 2, flag off and on: `run_check` and its pre-flight → `Unavailable("… intrusive; only the operator can run it")`, origin 0 hits |
| `tier1_never_runs_the_sc6_checks` | | Tier 1, flag off and on: `run_check` → `Unavailable` (no send path) |
| `scan_refuses_the_state_changing_profile_whatever_the_flag` | | the profile exists (core); the agent's `scan` and pre-flight → `NotFound` (not among its profiles) or `Unavailable` (intrusive), flag off and on |

One production addition: `EngineHandle::scanner_profiles()` (the seam a future
profile picker reads; no UI uses it yet).

## Phase 4 (QA, 2026-12-07)

- **Generic-marker rule (coordinator decision, replaces default 2's last
  sentence):** a marker that matches every response is inconclusive only when the
  answers differ (status, or the 32 bytes after the match); an all-identical
  success race fires. Pinned both ways in `sc6_adv::generic_rule_*`. The SC6
  review then refined it: a per-copy order id / balance right after the marker
  is the overrun itself and must fire (`limit-overrun/var_unique_order_id`,
  commit `0c91d1a3c`, fails until the fix).
- **Review regressions** (`0c91d1a3c`, fail until the fixes):
  `parallel-divergence/trap_echo`, `limit-overrun/var_unique_order_id`,
  `sc6_review::rlm_rerun_with_a_lower_budget_is_inconclusive`,
  `sc6_review::profile_run_refuses_intrusive_members`.
- **Stale lists:** `scanner::tests::builtin_checks_declare_class_and_verify_text`
  lists the three SC6 checks as intrusive; `value_checks_are_not_offered_at_structural_points`
  allows `limit-overrun` at `method` (default 1).
- **Adversarial cases** (`sc6_adv.rs`, 17 tests, all pass on the SC6 build): a
  marker / throttling text split across reads, a 429 mid-race and mid-run, a
  stalled copy, slow replies, `Connection: close`, regex metacharacters, an
  oversized marker, CR/LF in `success_marker` and `account_safe`, ` TRUE `.
