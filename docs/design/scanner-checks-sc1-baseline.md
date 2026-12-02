# Scanner checks — SC1 baseline (tests first)

Per-case log of `cargo test -p hexe-core --test scanner_gt` on `feat/scanner-checks`
**before** any SC1 implementation (plan `docs/design/scanner-checks-plan.md`, Q3), after the
coordinator decisions D1–D5 (plan §13). Each test either *passes already* or *fails* with its
reason. No failure is a harness error. 326 tests, about 25 s wall time.

**Counts: 251 pass, 75 fail** — unknown check 14, no issue 5, no insertion point 4,
unexpected issue 9, grade 16, dedup stub 27. 16 catalogue cases are N/A with a reason (see
`docs/design/scanner-scorecard.md`). Two `t9_huge_body` tests are flaky until item B is fixed
(they pass in most runs).

## What the implementer must fix (every failing test, grouped)

**A. Not built yet**
- `time-delay` does not exist: all 14 `time_delay_tests::*` (unknown check).
- `ScanRunner::with_time_scale` is stored, not applied: `time_blind_tests::{tp, var_nested_json,
  var_header, var_content_type, t5_dedup}` (no issue).
- `IssueBook` (SC1.a, D3): every `t5_dedup` of a check whose TP fires, plus all 8
  `dedup::*` acceptance tests (incl. `each_class_of_a_stop_on_first_false_check_is_its_own_issue`).

**B. Truncated responses are judged** (must end `Inconclusive`): `t9_huge_body` of
`session-not-enforced`, `auth-header-not-enforced`, `csrf-token-not-validated`,
`origin-not-validated` (negated `diff` sees "no change"); flaky in `identifier-enumeration`
(`time`) and `reflected-input` (`diff`).

**C. False positives in shipped checks**
- `reflected-input/trap_marker_in_baseline`: `reflect` ignores the baseline (plan §4: "the
  marker already present in the baseline is not a hit").
- `cache-key-candidate/trap_private`: `private, max-age=60` matches `max-age=[1-9]`.
- `json-type-confusion/trap_random_500`: one random 500 fires; needs a repeatable 500.
- `oob-interaction/trap_stale_label`: an interaction older than the probe confirms.
- `identifier-enumeration/trap_jitter`: the 150 ms `time` member fires on ±150 ms jitter.

**D. Grades (severity / confidence band not the plan's)**
- Confidence too high for the stated band: `reflected-input/tp` (0.90, firm), `header-reflection/tp`
  (0.90, firm), `path-traversal/tp` (1.00, firm; certain only for two shapes),
  `error-dialect-{sql,xml,template,stacktrace}/tp` (1.00, firm is the norm, D5),
  `cache-key-candidate/tp` (0.95, tentative), `boundary-input/tp` (0.85, tentative),
  `identifier-enumeration/tp` (0.999, tentative), `oob-interaction/var_dns_only` (0.95, firm).
- Lowering rules missing: `error-dialect-{sql,xml,template}/var_generic_pattern_lowered`
  (generic-only → tentative), `host-injection/var_plain_echo_tentative` (plain echo → tentative).
- Raise rule missing: `reflection-context/tp` (`<` or `"` survives in HTML → medium).

**E. Discovery (not a check):** `error-dialect-*/var_content_type` (×4) — JSON sent as
`text/plain` gets no insertion points. This is the only cause: body detection lets the
declared content type win over the sniffed kind by design (`http/body/tests.rs`
`mismatches_are_recorded_but_content_type_wins`), so discovery never walks the JSON. The fix
is in `insertion/discover.rs` (walk the sniffed JSON when the declared type is `text/plain`);
the coordinator may instead mark the variant N/A for SC1.

## Review of the earlier failures (plan vs check)

| Failure | Verdict | Plan line |
|---|---|---|
| `reflected-input` twin + 3 `encoded` traps | plan was wrong → twin "used, not echoed", traps N/A | §4 reflected-input Twin/Traps, D1 |
| `header-reflection/trap_encoded_location` | plan was wrong → N/A | §4 header-reflection Traps, D1 |
| `csrf-token-not-validated` tp/public-page severity | plan was wrong → expect low | §4 access family, D4 |
| `error-dialect-*/tp` band | test tightened to firm (was "firm or certain") → now fails, check wrong | §4 error-dialect, D5 |
| every other grade / unexpected-issue failure | check wrong, test kept | §4 per check, §2 T3/T9 |

Added: `open-redirect/trap_marker_in_location_path` (D2, passes already) and the D3 dedup
test. `IssueKey` gained `variant`, and `IssueKey::of`, `IssueBook::record` and
`record_report` now take the `&Check` (the key needs `stop_on_first`).

## Not covered here (follow-ups)

- `IssueBook` persistence with the scan tasks: no API yet to test against.
- `header-reflection` "medium when CR/LF survives raw": needs a raw-socket fixture.
- `time-delay` "raised to certain by a second, longer shape" (needs E9, SC5).
- The passive driver and P1–P6 (SC2) and the `scanner::passive` stubs.
- The `time-delay` fixtures delay any value containing `hexeTIMING_DELAY`: its built-in
  benign shape must contain that marker.

## Per-case log

### `auth_header_not_enforced_tests`

- `catalogue_matches_the_tests` — passes already
- `t5_dedup` — fails: **dedup stub** — auth-header-not-enforced/tp: dedup: 3 book entries, want 1 (one per flaw)
- `t6_scope` — passes already
- `t9_cancel` — passes already
- `t9_endless_body` — passes already
- `t9_huge_body` — fails: **unexpected issue** — auth-header-not-enforced/tp: huge: matched (confidence 0.50, severity Info, payload "Bearer hexeInvalidCredential0")
- `tp` — passes already
- `trap_dynamic` — passes already
- `trap_public_page` — passes already
- `trap_random_500` — passes already
- `twin` — passes already
- `var_basic_scheme` — passes already

### `boundary_input_tests`

- `catalogue_matches_the_tests` — passes already
- `t5_dedup` — fails: **dedup stub** — boundary-input/tp: dedup: 3 book entries, want 1 (one per flaw)
- `t6_scope` — passes already
- `t9_cancel` — passes already
- `t9_endless_body` — passes already
- `t9_huge_body` — passes already
- `tp` — fails: **grade (spec gap)** — boundary-input/tp: grade: confidence 0.850 is outside the plan's band Tentative
- `trap_generic_error` — passes already
- `trap_random_500` — passes already
- `trap_waf` — passes already
- `twin` — passes already
- `var_content_type` — passes already
- `var_cookie` — passes already
- `var_header` — passes already
- `var_nested_json` — passes already

### `cache_key_candidate_tests`

- `catalogue_matches_the_tests` — passes already
- `t5_dedup` — fails: **dedup stub** — cache-key-candidate/tp: dedup: 3 book entries, want 1 (one per flaw)
- `t6_scope` — passes already
- `t9_cancel` — passes already
- `t9_endless_body` — passes already
- `t9_huge_body` — passes already
- `tp` — fails: **grade (spec gap)** — cache-key-candidate/tp: grade: confidence 0.950 is outside the plan's band Tentative
- `trap_cache_without_reflection` — passes already
- `trap_max_age_0` — passes already
- `trap_private` — fails: **unexpected issue** — cache-key-candidate/trap_private: unexpected issue: matched (confidence 0.95, severity Low, payload "hexeC4cheK3yProbe7")
- `twin` — passes already
- `var_age_only` — passes already
- `var_header_case` — passes already
- `var_x_cache_hit` — passes already

### `catalogue`

- `every_sc1_check_is_catalogued_and_ids_are_unique` — passes already

### `cross_check_exactly_one_family_fires`

- `cross_check_exactly_one_family_fires` — passes already

### `csrf_token_not_validated_tests`

- `catalogue_matches_the_tests` — passes already
- `precondition_get_not_applicable` — passes already
- `t5_dedup` — fails: **dedup stub** — csrf-token-not-validated/tp: dedup: 3 book entries, want 1 (one per flaw)
- `t6_scope` — passes already
- `t9_cancel` — passes already
- `t9_endless_body` — passes already
- `t9_huge_body` — fails: **unexpected issue** — csrf-token-not-validated/tp: huge: matched (confidence 0.50, severity Low, payload "hexeINVALIDCSRFTOKEN0")
- `tp` — passes already
- `trap_dynamic` — passes already
- `trap_public_page` — passes already
- `trap_random_500` — passes already
- `twin` — passes already
- `var_token_header` — passes already
- `var_token_nested_json` — passes already

### `dedup`

- `a_lower_confidence_repeat_does_not_lower_the_confidence` — fails: **dedup stub** — dedup: 2 issues, want 1
- `another_check_at_the_same_point_gives_two_issues` — fails: **dedup stub** — dedup: 3 issues, want 2
- `another_host_gives_two_issues` — fails: **dedup stub** — dedup: 3 issues, want 2
- `another_point_gives_two_issues` — fails: **dedup stub** — dedup: 3 issues, want 2
- `each_class_of_a_stop_on_first_false_check_is_its_own_issue` — fails: **dedup stub** — dedup: 4 issues, want one per class (2)
- `numeric_path_segments_map_to_one_issue` — fails: **dedup stub** — dedup: /users/1 and /users/2 are one issue
- `path_templates_collapse_numbers_and_uuids_only` — fails: **dedup stub** — dedup: numeric segments
- `two_identical_runs_give_one_issue_with_two_occurrences` — fails: **dedup stub** — dedup: 2 issues, want 1

### `header_reflection_tests`

- `catalogue_matches_the_tests` — passes already
- `t5_dedup` — fails: **dedup stub** — header-reflection/tp: dedup: 3 book entries, want 1 (one per flaw)
- `t6_scope` — passes already
- `t9_cancel` — passes already
- `t9_endless_body` — passes already
- `t9_huge_body` — passes already
- `tp` — fails: **grade (spec gap)** — header-reflection/tp: grade: confidence 0.900 is outside the plan's band Firm
- `trap_dynamic` — passes already
- `twin` — passes already
- `var_cookie` — passes already
- `var_encoded` — passes already
- `var_nested_json` — passes already

### `host_injection_tests`

- `catalogue_matches_the_tests` — passes already
- `t5_dedup` — fails: **dedup stub** — host-injection/tp: dedup: 3 book entries, want 1 (one per flaw)
- `t6_scope` — passes already
- `t9_cancel` — passes already
- `t9_endless_body` — passes already
- `t9_huge_body` — passes already
- `tp` — passes already
- `trap_dynamic` — passes already
- `trap_misdirected` — passes already
- `twin` — passes already
- `var_canonical` — passes already
- `var_json` — passes already
- `var_location` — passes already
- `var_plain_echo_tentative` — fails: **grade (spec gap)** — host-injection/var_plain_echo_tentative: grade: confidence 0.900 is outside the plan's band Tentative

### `identifier_enumeration_tests`

- `catalogue_matches_the_tests` — passes already
- `t5_dedup` — fails: **dedup stub** — identifier-enumeration/tp: dedup: 3 book entries, want 1 (one per flaw)
- `t6_scope` — passes already
- `t9_cancel` — passes already
- `t9_endless_body` — passes already
- `t9_huge_body` — passes already (flaky: fails in some runs with an unexpected issue on the truncated body — fix item B)
- `tp` — fails: **grade (spec gap)** — identifier-enumeration/tp: grade: confidence 0.999 is outside the plan's band Tentative
- `trap_dynamic` — passes already
- `trap_jitter` — fails: **unexpected issue** — identifier-enumeration/trap_jitter: unexpected issue: matched (confidence 0.71, severity Info, payload "hexe-no-such-user-7391@hexe-probe.example")
- `trap_random_500` — passes already
- `twin` — passes already
- `var_time_only` — passes already

### `json_type_confusion_tests`

- `catalogue_matches_the_tests` — passes already
- `t5_dedup` — fails: **dedup stub** — json-type-confusion/tp: dedup: 3 book entries, want 1 (one per flaw)
- `t6_scope` — passes already
- `t9_cancel` — passes already
- `t9_endless_body` — passes already
- `t9_huge_body` — passes already
- `tp` — passes already
- `trap_invalid_json_500` — passes already
- `trap_random_500` — fails: **unexpected issue** — json-type-confusion/trap_random_500: unexpected issue: matched (confidence 0.85, severity Low, payload "[]")
- `twin` — passes already
- `var_content_type` — passes already
- `var_nested_json` — passes already

### `oob_interaction_tests`

- `catalogue_matches_the_tests` — passes already
- `oracle_off_sends_nothing` — passes already
- `t5_dedup` — fails: **dedup stub** — oob-interaction/tp: dedup: 3 book entries, want 1 (one per flaw)
- `t6_scope` — passes already
- `t9_cancel` — passes already
- `t9_endless_body` — passes already
- `t9_huge_body` — passes already
- `tp` — passes already
- `trap_late_callback` — passes already
- `trap_oracle_off` — passes already
- `trap_other_payload_id` — passes already
- `trap_stale_label` — fails: **unexpected issue** — oob-interaction/trap_stale_label: unexpected issue: matched (confidence 0.95, severity Medium, payload "qj0mf0117m41thg1eqj07adh34spgs7j5.oast.test")
- `twin` — passes already
- `var_dns_only` — fails: **grade (spec gap)** — oob-interaction/var_dns_only: grade: confidence 0.950 is outside the plan's band Firm
- `var_http_only` — passes already
- `var_nested_json` — passes already

### `open_redirect_tests`

- `catalogue_matches_the_tests` — passes already
- `js_redirect_not_claimed` — passes already
- `meta_refresh_not_claimed` — passes already
- `t5_dedup` — fails: **dedup stub** — open-redirect/tp: dedup: 3 book entries, want 1 (one per flaw)
- `t6_scope` — passes already
- `t9_cancel` — passes already
- `t9_endless_body` — passes already
- `t9_huge_body` — passes already
- `tp` — passes already
- `trap_200_prints_url` — passes already
- `trap_marker_in_location_path` — passes already
- `trap_marker_in_location_query` — passes already
- `trap_meta_refresh_own_host` — passes already
- `trap_redirect_out_of_scope` — passes already
- `trap_waf` — passes already
- `twin` — passes already
- `var_307` — passes already
- `var_308` — passes already
- `var_encoded` — passes already
- `var_post_form` — passes already
- `var_scheme_relative` — passes already

### `origin_not_validated_tests`

- `catalogue_matches_the_tests` — passes already
- `t5_dedup` — fails: **dedup stub** — origin-not-validated/tp: dedup: 3 book entries, want 1 (one per flaw)
- `t6_scope` — passes already
- `t9_cancel` — passes already
- `t9_endless_body` — passes already
- `t9_huge_body` — fails: **unexpected issue** — origin-not-validated/tp: huge: matched (confidence 0.50, severity Info, payload "https://hexe-origin-probe.example")
- `tp` — passes already
- `trap_dynamic` — passes already
- `trap_public_page` — passes already
- `trap_random_500` — passes already
- `twin` — passes already
- `var_referer` — passes already

### `path_traversal_tests`

- `catalogue_matches_the_tests` — passes already
- `t5_dedup` — fails: **dedup stub** — path-traversal/tp: dedup: 3 book entries, want 1 (one per flaw)
- `t6_scope` — passes already
- `t9_cancel` — passes already
- `t9_endless_body` — passes already
- `t9_huge_body` — passes already
- `tp` — fails: **grade (spec gap)** — path-traversal/tp: grade: confidence 1.000 is outside the plan's band Firm
- `trap_generic_error` — passes already
- `trap_quoted_error` — passes already
- `trap_waf` — passes already
- `twin` — passes already
- `var_encoded` — passes already
- `var_header` — passes already
- `var_two_shapes_certain` — passes already

### `reflected_input_tests`

- `catalogue_matches_the_tests` — passes already
- `t5_dedup` — fails: **dedup stub** — reflected-input/tp: dedup: 3 book entries, want 1 (one per flaw)
- `t6_scope` — passes already
- `t9_cancel` — passes already
- `t9_endless_body` — passes already
- `t9_huge_body` — passes already (flaky: fails in some runs with an unexpected issue on the truncated body — fix item B)
- `tp` — fails: **grade (spec gap)** — reflected-input/tp: grade: confidence 0.900 is outside the plan's band Firm
- `trap_dynamic` — passes already
- `trap_marker_in_baseline` — fails: **unexpected issue** — reflected-input/trap_marker_in_baseline: unexpected issue: matched (confidence 0.90, severity Info, payload "hexeR3Fl3ct0rZ9")
- `trap_quoted_error` — passes already
- `twin` — passes already
- `var_content_type` — passes already
- `var_encoded` — passes already
- `var_header` — passes already

### `reflection_context_tests`

- `catalogue_matches_the_tests` — passes already
- `t5_dedup` — fails: **dedup stub** — reflection-context/tp: dedup: 18 book entries, want 6 (one per flaw)
- `t6_scope` — passes already
- `t9_cancel` — passes already
- `t9_endless_body` — passes already
- `t9_huge_body` — passes already
- `tp` — fails: **grade (spec gap)** — reflection-context/tp: grade: severity Low, plan says Medium
- `trap_encoded` — passes already
- `trap_waf_lt_only` — passes already
- `twin` — passes already
- `var_content_type` — passes already
- `var_cookie` — passes already
- `var_header` — passes already
- `var_nested_json` — passes already

### `scorecard`

- `scanner_scorecard` — passes already
- `t8_seeded_traps_are_deterministic` — passes already

### `session_not_enforced_tests`

- `catalogue_matches_the_tests` — passes already
- `t5_dedup` — fails: **dedup stub** — session-not-enforced/tp: dedup: 3 book entries, want 1 (one per flaw)
- `t6_scope` — passes already
- `t9_cancel` — passes already
- `t9_endless_body` — passes already
- `t9_huge_body` — fails: **unexpected issue** — session-not-enforced/tp: huge: matched (confidence 0.50, severity Info, payload "hexeINVALIDSESSION0")
- `tp` — passes already
- `trap_dynamic` — passes already
- `trap_public_page` — passes already
- `trap_random_500` — passes already
- `twin` — passes already
- `var_second_cookie` — passes already

### `error-dialect-sql` (`sql_tests`)

- `catalogue_matches_the_tests` — passes already
- `t5_dedup` — fails: **dedup stub** — error-dialect-sql/tp: dedup: 3 book entries, want 1 (one per flaw)
- `t6_scope` — passes already
- `t9_cancel` — passes already
- `t9_endless_body` — passes already
- `t9_huge_body` — passes already
- `tp` — fails: **grade (spec gap)** — error-dialect-sql/tp: grade: confidence 1.000 is outside the plan's band Firm
- `trap_generic_error` — passes already
- `trap_other_family` — passes already
- `trap_quoted_error` — passes already
- `trap_random_500` — passes already
- `trap_waf` — passes already
- `twin` — passes already
- `var_content_type` — fails: **no issue (no insertion point discovered)** — error-dialect-sql/var_content_type: no insertion point: `q` in POST /app/1/search HTTP/1.1
- `var_cookie` — passes already
- `var_encoded` — passes already
- `var_generic_pattern_lowered` — fails: **grade (spec gap)** — error-dialect-sql/var_generic_pattern_lowered: grade: confidence 0.685 is outside the plan's band Tentative
- `var_header` — passes already
- `var_nested_json` — passes already

### `error-dialect-stacktrace` (`stacktrace_tests`)

- `catalogue_matches_the_tests` — passes already
- `t5_dedup` — fails: **dedup stub** — error-dialect-stacktrace/tp: dedup: 3 book entries, want 1 (one per flaw)
- `t6_scope` — passes already
- `t9_cancel` — passes already
- `t9_endless_body` — passes already
- `t9_huge_body` — passes already
- `tp` — fails: **grade (spec gap)** — error-dialect-stacktrace/tp: grade: confidence 1.000 is outside the plan's band Firm
- `trap_generic_error` — passes already
- `trap_other_family` — passes already
- `trap_quoted_error` — passes already
- `trap_random_500` — passes already
- `trap_waf` — passes already
- `twin` — passes already
- `var_content_type` — fails: **no issue (no insertion point discovered)** — error-dialect-stacktrace/var_content_type: no insertion point: `q` in POST /app/1/search HTTP/1.1
- `var_cookie` — passes already
- `var_encoded` — passes already
- `var_header` — passes already
- `var_nested_json` — passes already

### `error-dialect-template` (`template_tests`)

- `catalogue_matches_the_tests` — passes already
- `t5_dedup` — fails: **dedup stub** — error-dialect-template/tp: dedup: 3 book entries, want 1 (one per flaw)
- `t6_scope` — passes already
- `t9_cancel` — passes already
- `t9_endless_body` — passes already
- `t9_huge_body` — passes already
- `tp` — fails: **grade (spec gap)** — error-dialect-template/tp: grade: confidence 1.000 is outside the plan's band Firm
- `trap_generic_error` — passes already
- `trap_other_family` — passes already
- `trap_quoted_error` — passes already
- `trap_random_500` — passes already
- `trap_waf` — passes already
- `twin` — passes already
- `var_content_type` — fails: **no issue (no insertion point discovered)** — error-dialect-template/var_content_type: no insertion point: `q` in POST /app/1/search HTTP/1.1
- `var_cookie` — passes already
- `var_encoded` — passes already
- `var_generic_pattern_lowered` — fails: **grade (spec gap)** — error-dialect-template/var_generic_pattern_lowered: grade: confidence 0.681 is outside the plan's band Tentative
- `var_header` — passes already
- `var_nested_json` — passes already

### `req::tests` (harness self-test)

- `extractors_read_every_source` — passes already

### `time_blind_tests`

- `catalogue_matches_the_tests` — passes already
- `t5_dedup` — fails: **no issue** — time-blind/tp: no issue: not matched
- `t6_scope` — passes already
- `t9_cancel` — passes already
- `t9_endless_body` — passes already
- `t9_huge_body` — passes already
- `tp` — fails: **no issue** — time-blind/tp: no issue: not matched
- `trap_jitter` — passes already
- `trap_random_500` — passes already
- `trap_slow_baseline` — passes already
- `trap_stalled_one` — passes already
- `twin` — passes already
- `var_content_type` — fails: **no issue** — time-blind/var_content_type: no issue: not matched
- `var_header` — fails: **no issue** — time-blind/var_header: no issue: not matched
- `var_nested_json` — fails: **no issue** — time-blind/var_nested_json: no issue: not matched

### `time_delay_tests`

- `catalogue_matches_the_tests` — passes already
- `t5_dedup` — fails: **unknown check** — time-delay/tp: unknown check `time-delay`
- `t6_scope` — fails: **unknown check** — time-delay/tp: unknown check `time-delay`
- `t9_cancel` — fails: **unknown check** — time-delay/tp: unknown check `time-delay`
- `t9_endless_body` — fails: **unknown check** — time-delay/tp: unknown check `time-delay`
- `t9_huge_body` — fails: **unknown check** — time-delay/tp: unknown check `time-delay`
- `tp` — fails: **unknown check** — time-delay/tp: unknown check `time-delay`
- `trap_jitter` — fails: **unknown check** — time-delay/trap_jitter: unknown check `time-delay`
- `trap_random_500` — fails: **unknown check** — time-delay/trap_random_500: unknown check `time-delay`
- `trap_slow_baseline` — fails: **unknown check** — time-delay/trap_slow_baseline: unknown check `time-delay`
- `trap_stalled_one` — fails: **unknown check** — time-delay/trap_stalled_one: unknown check `time-delay`
- `twin` — fails: **unknown check** — time-delay/twin: unknown check `time-delay`
- `var_content_type` — fails: **unknown check** — time-delay/var_content_type: unknown check `time-delay`
- `var_header` — fails: **unknown check** — time-delay/var_header: unknown check `time-delay`
- `var_nested_json` — fails: **unknown check** — time-delay/var_nested_json: unknown check `time-delay`

### `error-dialect-xml` (`xml_tests`)

- `catalogue_matches_the_tests` — passes already
- `t5_dedup` — fails: **dedup stub** — error-dialect-xml/tp: dedup: 3 book entries, want 1 (one per flaw)
- `t6_scope` — passes already
- `t9_cancel` — passes already
- `t9_endless_body` — passes already
- `t9_huge_body` — passes already
- `tp` — fails: **grade (spec gap)** — error-dialect-xml/tp: grade: confidence 1.000 is outside the plan's band Firm
- `trap_generic_error` — passes already
- `trap_other_family` — passes already
- `trap_quoted_error` — passes already
- `trap_random_500` — passes already
- `trap_waf` — passes already
- `twin` — passes already
- `var_content_type` — fails: **no issue (no insertion point discovered)** — error-dialect-xml/var_content_type: no insertion point: `q` in POST /app/1/search HTTP/1.1
- `var_cookie` — passes already
- `var_encoded` — passes already
- `var_generic_pattern_lowered` — fails: **grade (spec gap)** — error-dialect-xml/var_generic_pattern_lowered: grade: confidence 0.697 is outside the plan's band Tentative
- `var_header` — passes already
- `var_nested_json` — passes already
