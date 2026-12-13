# SC5 baseline — variables, steps and pairs, tests first (2026-12-07)

Phase 2 of milestone SC5 (plan `docs/design/scanner-checks-plan.md` §3 SC5, §7 "SC5").
Every case below was run once against the SC5 compile stubs at the SC4 tip `7b221343`,
before any production logic. Engine tests only; the params form in the insertion
dropdown is specified by UX later.

`cargo test -p hexe-core --test scanner_gt`: **856 pass, 126 fail**. Every failure is
one of `unimplemented: …`, `unknown check`, `no issue`, `unexpected issue` or a grade
miss naming the missing feature. No `HARNESS ERROR`; nothing outside the SC5 set fails.

## Stubs (compile only, no behaviour)

- `scanner::CheckParams` (name → bytes) and `scanner::ParamSpec { name, label, required,
  default }` (`src/scanner/params.rs`).
- `Check::params()` (always empty) and `Check::missing_params(&CheckParams)` (always empty).
- `ScanRunner::run_with_params(check, target, &params, scan_id, cancel)` — calls `run`,
  ignores the values.
- `ScanError::MissingParams { check, missing }` (never produced yet; the enum is
  `#[non_exhaustive]`, so no consumer breaks).
- Harness: `Fixture::params` / `.param(name, value)` (`{out}` = the out-of-scope listener),
  `RunOpts::check_params`, `fixture::run` calls `run_with_params`; SC5 budgets; scorecard
  section "Variable, step and pair checks (SC5)"; the "Pending" section prints only when
  `PENDING` is non-empty.

No TOML grammar is stubbed: `[check.params]`, `[[check.pair]]` and `source = "original"`
fail to load (`unknown field` / `unknown source`), `@base` is handed to the payload
resolver, and `{{nonce}}` / `{{payload.*}}` at a point are sent literally.

## 1. SC5.a — `@base`, `{{nonce}}`, `[check.params]` (`tests/scanner_gt/sc5_engine.rs`)

19 tests, **19 fail**.

| Test | Fails with |
|---|---|
| `base_payload_is_the_points_value_shaped_by_the_recipe`, `base_is_decoded_then_encoded_for_the_point`, `base_equal_to_the_value_is_never_sent`, `base_of_an_empty_value_is_not_applicable`, `base_inside_a_list_is_a_plain_string` | unimplemented: `@base` does not load (resolved as a payload file) |
| `base_never_reads_a_payload_file` | unimplemented: resolver asked for `base` |
| `nonce_is_unique_per_probe`, `nonce_never_repeats_across_runs`, `issue_carries_the_sent_nonce` | unimplemented: the literal `{{nonce}}` was sent |
| `no_request_carries_a_literal_nonce` | unimplemented: an encoded literal nonce was sent |
| `nonce_is_shared_by_the_steps_of_one_probe` | unimplemented: a literal placeholder in the read step |
| `params_are_declared_for_the_form`, `missing_required_param_refuses_before_any_send`, `empty_required_param_refuses_before_any_send`, `param_values_reach_payloads_and_steps`, `undeclared_param_reference_is_refused_at_load`, `param_with_a_line_break_never_splits_the_head`, `param_url_out_of_scope_is_never_contacted` | unimplemented: `[check.params]` does not load |
| `apprentice_run_check_takes_params` | unimplemented: `run_check`'s schema has no `params` object |

## 2. SC5.b — `source = "original"`, `{{payload.*}}` in template steps

8 tests, **8 fail**.

| Test | Fails with |
|---|---|
| `original_step_resends_the_request_under_test`, `original_step_takes_rewrites_with_the_probes_nonce`, `original_step_with_a_request_is_refused`, `original_without_an_insertion_step_is_refused`, `original_steps_count_toward_the_budget` | unimplemented: `source = "original"` does not load |
| `payload_vars_fill_template_steps_at_a_point` | unimplemented: payload vars not filled at a point |
| `payload_vars_in_calibration_are_never_literal`, `payload_with_a_line_break_never_splits_a_template_head` | unimplemented: a literal placeholder was sent |

## 3. SC5.c — `[[check.pair]]`

6 tests, **6 fail**, all `unimplemented: [[check.pair]] does not load`:
`pair_fires_when_b_diverges_and_a_matches_the_baseline` (issue names `b` and both
probes), `pair_fires_through_dynamic_noise`, `pair_without_a_differential_is_quiet` (both
equal, both diverge, inverted, junk only), `pair_sends_two_probes_per_pair`,
`pair_cut_by_the_budget_is_inconclusive`, `pair_load_rules` (pairs + payloads, equal
shapes, an empty shape, a missing `b`).

## 4. SC5.d — ground truth (`tests/scanner_gt/checks/sc5.rs`)

84 tests fail, every fixture and T5/T6/T9 with `unknown check`; the 6
`catalogue_matches_the_tests`, `delay_factor_reads_both_spellings` and
`catalogue::every_sc5_check_is_catalogued_with_tp_and_twin` pass.

| Check | Point | Fixtures | + standard |
|---|---|---|---|
| `object-reference-neighbour` | `path[3]`, `id` | `tp` (verify text), `twin` (403), `trap_not_found_200`, `trap_dynamic` (id ignored + junk), `trap_random_500`, `trap_delete_method` (NotApplicable), `var_query_param`, `var_uuid` (NotApplicable); `var_nested_json` is N/A (coordinator decision 2) | T5 T6 T9×3 |
| `stored-reflection` | `text` | `tp` (original re-sent), `twin`, `trap_echo_step1`, `trap_dynamic`, `var_second_order` (`read_url`), `var_nested_json`, `var_dynamic` | T5 T6 T9×3 |
| `cache-poisoning-confirm` | `@header.append` | `tp`, `twin` (not cached), `trap_vary_cookie`, `trap_keyed_header`, `var_no_query` | T5 T6 T9×3 |
| `persistent-mass-assignment` | `@body.json.append#`, `#user` | `tp`, `twin` (stripped), `trap_echo_only`, `var_nested` | T5 T6 T9×3 |
| `normalisation-collision` | `username`, `email` | `tp` (case), `twin`, `trap_search_field`, `trap_field_ignored`, `trap_dynamic`, `var_trailing_space`, `var_nfkc` (fullwidth), `var_nested_json_email`, `var_dynamic` | T5 T6 T9×3 |
| `boolean-differential` | `cat` | `tp`, `twin`, `trap_dynamic`, `trap_waf_block` (both diverge), `trap_echo`, `trap_random_500`, `var_dynamic`, `var_nested_json`, `var_form` | T5 T6 T9×3 |

Extras (all `unknown check`): `sc5_check_classes_and_caps` (intrusive = stored-reflection,
cache-poisoning-confirm, persistent-mass-assignment; caps ≤ budget; none disabled),
`stored_checks_declare_read_url`, `orn_evidence_names_baseline_and_neighbour`,
`orn_never_sends_a_state_changing_neighbour`, `orn_post_lookup_is_held_back`, `orn_finds_the_demo_shop_idor`,
`sr_never_reports_an_earlier_runs_marker` (§14 follow-up), `pma_without_read_url_is_refused_before_any_send`,
`read_url_out_of_scope_is_never_contacted`, `cpc_buster_protects_the_real_cache_entry`,
`cpc_without_nonce_is_refused_at_load`, `bd_builtin_pair_follows_the_marker_convention`.

Grades: object-reference-neighbour medium/tentative + verify; stored-reflection
medium/firm; cache-poisoning-confirm high/certain; persistent-mass-assignment high/firm;
normalisation-collision low/tentative; boolean-differential high/firm. Budgets 4/4/4/4/8/12.

**`time-delay` upgrade (E9):** `sc5_var_delay_scales` (d and 2d → certain) fails with
`grade: confidence 0.850 is outside the plan's band Certain`;
`sc5_var_constant_slow_not_certain` (firm) passes already and guards the cap.

## 5. Re-enabled SC4 fixtures (`checks::structural`, `SC5_REENABLED`)

`PENDING` is empty; both checks' fixture and standard tests run again (no `#[ignore]`).

- `forbidden-bypass-path`: `tp`, `var_trailing_slash`, `var_case_change`,
  `var_dot_segment`, `t5_dedup` fail `no issue: not matched`; twin, traps, T6, T9 pass
  already. `baseline_200_sends_no_probe` covers it again (passes).
- `prototype-pollution-server`: the five SC4 fixtures pass already with the fixed-endpoint
  TOML, so two new fixtures pin what SC5 adds: `var_other_route` (the same service on
  another route; fails `no issue`) and `trap_property_already_present` (the property is in
  every response before the probe; fails `unexpected issue`).
- `sc5_reenabled_checks_are_enabled` fails: `forbidden-bypass-path` is still disabled.
- `a_profile_never_selects_a_disabled_check` now pushes its own disabled check (it used
  `forbidden-bypass-path`, which SC5 re-enables); passes.

## Decisions taken in the tests (for the coordinator)

1. **A sequence issue names its planting probe.** When detect reads an `original` step
   (identical to the request under test), `hit.txns` also names the variant's insertion
   step, so the evidence shows what was sent (stored-reflection, prototype-pollution-server).
2. **`@base`** is the point's *decoded* value, shaped by the check's recipe and encoded for
   the point. A derived payload equal to the value is never sent; nothing left (or an empty
   value) → `NotApplicable` with 0 sends. `"@base"` inside a list is a plain string.
3. **`{{nonce}}`**: ≥ 8 ASCII alphanumerics, fresh per probe (per variant), shared by
   that probe's steps and rewrites, never reused within or across runs, filled in
   calibration passes too; the issue's `payload.transformed` is the filled value.
4. **`[check.params.<name>]`** `{ label, required, default }`, read as
   `{{params.<name>}}`; an empty value is no value; a required one missing →
   `ScanError::MissingParams` before any send; an undeclared reference is a load error;
   values never split a request head; an out-of-scope URL is never contacted. Run API:
   `ScanRunner::run_with_params`. The Apprentice's `run_check` gains `params` (object of
   strings).
5. **`source = "original"`** re-sends the (filled) request under test; it takes rewrites,
   no `request`; a check still needs exactly one `insertion` step; it counts toward the
   budget.
6. **`{{payload.raw}}` / `{{payload.transformed}}`** fill template steps at a point too
   (empty in the baseline pass, the control value in a control pass); a line break never
   splits a template head.
7. **`[[check.pair]] { a, b }`** replaces `payloads`: `a` must look like the baseline and
   `b` diverge (under the check's `diff`, calibrated); the issue names `b` and both probe
   txns; a pair cut by the budget is `Inconclusive("budget exhausted")`.
8. **Fixture conventions:** `boolean-differential`'s built-in pair carries `hexeTRUE` /
   `hexeFALSE`; `time-delay` asks for `k`× the delay with `hexeTIMING_DELAY_x<k>` (or the
   marker repeated); stored checks read `{{params.read_url}}` (required for
   persistent-mass-assignment, optional for stored-reflection, whose step 2 is then the
   original). `cache-poisoning-confirm` runs at `@header.append`.

## Coordinator decisions (2026-12-07)

The eight test decisions above are accepted as written. On the open questions:

1. **`normalisation-collision` syntax:** the implementer picks the TOML for several
   derivations from one `@base`; the tests assert behaviour only (unchanged: no test names
   a syntax).
2. **`object-reference-neighbour` is GET/HEAD only** (a POST "lookup" may change state).
   Test change, reason: the plan's POST-lookup variant contradicted its own safety line.
   `var_nested_json` is now N/A in the catalogue, and `orn_post_lookup_is_held_back`
   requires the POST lookup to be not offered or held back with 0 sends and no issue
   (fails: `unknown check`). DELETE stays held back (`trap_delete_method`).
3. **Apprentice refusal test in `hexe-tui`:** `engine/apprentice_sc5_tests.rs`
   `run_check_without_a_required_param_is_refused_before_any_probe` — a check with a
   required `[check.params]` value, pushed into the engine's check registry, is refused by
   `run_check` without it (the error names the parameter, 0 probes) and runs with it (the
   value reaches the payload). Fails: `unimplemented: [check.params] does not load`.
   Stubs: `RunCheckArgs::params` (a name → value map, `#[serde(default)]`, not read yet;
   the existing literals pass an empty map) and `CheckSlot::set` made `pub(super)` for
   the test.
4. **A rerun keeps its params:** `tests/sc5_task_params.rs` —
   `a_rerun_keeps_the_params_it_ran_with` (passes: a rerun clones the spec) and
   `params_survive_the_task_book_round_trip` (fails: `unimplemented: the task book does
   not keep the params`). Stub: `ScanSpec::params` (empty on load).

After these: `scanner_gt` 856 pass / 126 fail (−1 `var_nested_json`, +1
`orn_post_lookup_is_held_back`), `sc5_task_params` 1 / 1, `hexe-tui` `sc5_tests` 0 / 1 —
**128 failing**, all for the reasons above.
