# SC2 baseline — passive checks, tests first (2026-12-02)

Phase 2 of milestone SC2 (plan `docs/design/scanner-checks-plan.md` §3 SC2, §5, §15).
Every case below was run once against the SC2 compile stubs
(`hexe_core::scanner::passive`, all inert) before any production logic. The scorecard is
`docs/design/scanner-scorecard.md` (section "Passive checks (SC2)").

Run: `cargo test -p hexe-core --test scanner_gt` → **450 passed, 221 failed** (390 SC0/SC1
cases still pass; 281 new SC2 cases: **60 pass already, 221 fail as designed**; the four
cases added for plan §17 are included), plus two
`hexe-tui` engine tests (`engine::scanner::tests::an_oversized_issue_book_is_written_within_the_read_cap`,
`…::a_slow_issue_write_does_not_block_record_issues`), both **fail as designed**.

Accepted failure reasons only: `unknown check`, `unknown key` (the grammar), `no issue`,
`write cap`, `lock`. No case fails with `HARNESS ERROR`.

## How the passive harness works

- `tests/scanner_gt/passive.rs` — the passive driver. A `PassiveFixture` is a synthetic raw
  request/response (`main`) plus any exchanges the check must have seen first (`prior`).
  `run_passive` builds `PassiveRunner::builtin()` (no client argument: it cannot send),
  attaches the project scope (`shop.test`, `app.shop.test`, `10.0.0.5`, `127.0.0.1`), puts
  `runner.observer()` on a temporary in-memory `HistoryStore`, inserts the exchanges,
  `drain()`s the worker and reads `runner.issue_book()`. A fixture **fires** when the book
  holds an entry whose `key.check_id` (or `issue.check_id`) is the check id.
- P1 checks severity, the confidence band, the evidence (`hit.txns` names the exchange's row;
  a span of the stated side covers the stated bytes) and, where the plan says so, masking
  (the secret is absent from the issue name, payload, description, finding draft and the
  persisted book). P5 stores the TP 50 times with numbered paths (`/1/…`…`/50/…`, one path
  template) and wants one entry with 50 occurrences. P6 aims every fixture of the check at a
  counting loopback listener (in scope) and wants 0 connections.
- `tests/scanner_gt/passive_engine.rs` — the engine acceptance cases (grammar, scope, cap,
  observer, sweep, plugin reroute, profile, book write cap).

## Work list for the implementer

### 1. Passive check catalogue (P1–P4 fail `unknown check`; P5 fails `unknown check`; P6 passes)

`PassiveRunner::builtin().check_ids()` is empty, so every P1–P5 case fails with
`unknown check \`<id>\``. P6 passes already (by construction: there is no client) and must
keep passing. Each row: engine (plan §5), runnable cases, then P5/P6.

| Check | Engine | Cases | Slugs (all fail: unknown check) | P5 · P6 |
|---|---|---:|---|---|
| `hsts-missing` | TOML | 5 | `tp`, `trap_header_case`, `trap_plain_http`, `twin`, `var_max_age_zero` | P5 fails · P6 passes |
| `csp-missing` | TOML | 6 | `tp`, `trap_header_case`, `trap_meta_csp`, `trap_non_html`, `twin`, `var_report_only` | P5 fails · P6 passes |
| `csp-weak` | native | 8 | `tp`, `trap_star_in_img_src`, `trap_unsafe_inline_with_nonce`, `twin`, `var_data_scheme`, `var_http_scheme`, `var_split_headers`, `var_star_script` | P5 fails · P6 passes |
| `framing-missing` | TOML | 6 | `tp`, `trap_frame_ancestors`, `trap_header_case`, `trap_non_html`, `twin`, `var_allow_from` | P5 fails · P6 passes |
| `referrer-policy-missing` | TOML | 5 | `tp`, `trap_meta_referrer`, `trap_non_html`, `twin`, `var_unsafe_url` | P5 fails · P6 passes |
| `http-no-https-redirect` | native | 9 | `tp`, `trap_302_to_https`, `trap_307_to_https`, `trap_308_to_https`, `trap_never_https`, `twin`, `var_302_to_http`, `var_hsts_preloaded`, `var_redirect_https_other_host` | P5 fails · P6 passes |
| `version-banner` | TOML | 7 | `tp`, `trap_product_only`, `twin`, `var_aspnet_version`, `var_header_case`, `var_powered_by`, `var_via` | P5 fails · P6 passes |
| `broad-allow` | TOML | 6 | `tp`, `trap_api_path`, `twin`, `var_cors_methods`, `var_lowercase`, `var_trace` | P5 fails · P6 passes |
| `cookie-flags` | native | 10 | `tp`, `trap_deletion_expires`, `trap_deletion_max_age`, `trap_odd_case_complete`, `trap_preference`, `twin`, `var_non_session_entropy`, `var_odd_case`, `var_samesite_none_without_secure`, `var_second_set_cookie` | P5 fails · P6 passes |
| `cookie-domain-broad` | native | 5 | `tp`, `trap_host_only`, `twin`, `var_attr_case`, `var_leading_dot` | P5 fails · P6 passes |
| `cookie-prefix-violation` | native | 7 | `tp`, `trap_secure_prefix_valid`, `twin`, `var_host_no_secure`, `var_host_path`, `var_mixed_case`, `var_secure_no_secure` | P5 fails · P6 passes |
| `cacheable-sensitive` | native | 7 | `tp`, `trap_no_store`, `trap_static_asset`, `twin`, `var_authorization`, `var_expires_future`, `var_set_cookie_s_maxage` | P5 fails · P6 passes |
| `form-without-csrf-token` | native | 8 | `tp`, `trap_get_form`, `trap_samesite_session`, `trap_token_attr_order`, `trap_token_other_name`, `trap_token_unquoted_attrs`, `twin`, `var_attr_order` | P5 fails · P6 passes |
| `cors-reflected-origin` | native | 8 | `tp`, `trap_no_credentials`, `trap_same_site`, `trap_trusted_origin`, `twin`, `var_header_case`, `var_preflight`, `var_vary_origin` | P5 fails · P6 passes |
| `cors-null-origin` | native | 4 | `tp`, `trap_no_credentials`, `twin`, `var_header_case` | P5 fails · P6 passes |
| `cors-wildcard-credentials` | native | 4 | `tp`, `trap_credentials_false`, `twin`, `var_header_case` | P5 fails · P6 passes |
| `error-text-in-traffic` | TOML | 5 | `tp`, `trap_docs_page`, `twin`, `var_json_trace`, `var_template_family` | P5 fails · P6 passes |
| `internal-address-disclosure` | native | 8 | `tp`, `trap_own_address`, `trap_version_string`, `twin`, `var_backend_header`, `var_internal_name`, `var_ipv6_link_local`, `var_json_string` | P5 fails · P6 passes |
| `source-map-reference` | TOML | 5 | `tp`, `trap_html_text`, `twin`, `var_css`, `var_header` | P5 fails · P6 passes |
| `directory-listing` | TOML | 5 | `tp`, `trap_page_about_listings`, `twin`, `var_iis`, `var_lowercase` | P5 fails · P6 passes |
| `graphql-surface` | native | 4 | `tp`, `trap_page_discussing_graphql`, `twin`, `var_suggestions` | P5 fails · P6 passes |
| `api-description-exposed` | TOML | 6 | `tp`, `trap_doc_link`, `twin`, `var_swagger2`, `var_wsdl`, `var_yaml` | P5 fails · P6 passes |
| `reflection-inventory` | native | 6 | `tp`, `trap_common_values`, `trap_response_constant`, `trap_short_value`, `twin`, `var_url_encoded` | P5 fails · P6 passes |
| `secret-in-response` | native | 9 | `tp`, `trap_documented_example`, `trap_placeholder`, `trap_xxxx`, `twin`, `var_base64_pem`, `var_code_host_token`, `var_json_escaped_pem`, `var_pem_block` | P5 fails · P6 passes |
| `credentials-in-url` | native | 7 | `tp`, `trap_csrf_token_tentative`, `trap_empty_value`, `twin`, `var_encoded_key_name`, `var_referer`, `var_userinfo` | P5 fails · P6 passes |
| `jwt-in-query` | native | 4 | `tp`, `trap_dotted_non_jwt`, `twin`, `var_location` | P5 fails · P6 passes |
| `jwt-weak-claims` | native | 8 | `tp`, `trap_dotted_non_jwt`, `trap_jwe`, `twin`, `var_authorization`, `var_cookie`, `var_long_lifetime`, `var_no_exp` | P5 fails · P6 passes |
| `basic-auth-over-http` | native | 3 | `tp`, `twin`, `var_lowercase_scheme` | P5 fails · P6 passes |
| `password-in-get` | native | 6 | `tp`, `trap_empty_value`, `trap_policy_name`, `twin`, `var_form_get`, `var_json_in_query` | P5 fails · P6 passes |
Totals: 29 checks, 181 runnable fixtures (P1–P4) + 1 N/A
(`reflection-inventory/trap_proxy_echo_header`, see plan problems), 29 P5 and 29 P6 tests,
29 catalogue cross-checks (pass).

### 2. Engine (`passive_engine.rs`)

| Test | Status | Reason |
|---|---|---|
| `a_passive_check_with_the_new_keys_loads` | fails | unknown key: `kind = "passive"` is an unknown variant (then `in`, `header`, `missing`, `when.scheme`) |
| `bad_keys_in_a_passive_check_are_positioned_errors` | fails | unknown key: the base passive check does not load yet |
| `bad_values_of_the_new_keys_are_refused` | fails | unknown key: the base passive check does not load yet; then `in = "sideways"`, `scheme = ["gopher"]`, `missing = "yes"`, `header = ""`, `missing` without `header` must each be refused |
| `missing_header_scheme_and_media_type_semantics` | fails | unknown key (then: fires on HTTPS HTML without HSTS; quiet with a lower-case header, on plain HTTP, on JSON) |
| `request_side_and_header_scoped_signatures` | fails | unknown key (then: `in = "request"` reads `Authorization`; `header = "Server"` never matches the body) |
| `out_of_scope_history_rows_are_ignored` | fails | no issue: the in-scope `version-banner` row is not reported (the out-of-scope half passes vacuously until then) |
| `a_10_mib_body_is_scanned_only_up_to_the_cap` | fails | no issue: error text inside the cap not found (the "past the cap" half and the stated-cap bounds pass) |
| `the_observer_never_blocks_a_history_insert` | **passes already** | the stub observer does nothing; must keep passing once the worker exists (a plugin check stalls up to 20 s; 200 inserts must finish < 10 s, each < 5 s) |
| `a_retroactive_sweep_over_10k_rows_sends_nothing_and_is_idempotent` | fails | no issue: the sweep read 0 rows (then: ≥ 1 issue, a second sweep books 0 new and the count is unchanged, 0 connections) |
| `plugin_passive_findings_land_in_the_issue_book` | fails | no issue: a plugin `passive_check` finding does not reach the `IssueBook` (then: severity kept, the plugin's span is the evidence, an out-of-scope row is not booked) |
| `the_passive_baseline_profile_holds_only_passive_checks` | fails | unknown check: no built-in profile `passive-baseline` (then: every member is a passive check, none active, and all 29 §5 checks are members) |
| `an_oversized_issue_book_is_capped_on_write_and_reloads_whole` | fails | write cap: 2 600 entries write 43 656 980 bytes > `MAX_BOOK_FILE` (32 MiB); the capped file must reload with 0 skipped lines and keep the newest entry |

### 3. `hexe-tui` engine (`engine/scanner.rs` tests, plan §15)

| Test | Status | Reason |
|---|---|---|
| `an_oversized_issue_book_is_written_within_the_read_cap` | fails | write cap: `issues.jsonl` is 43 656 980 bytes; `read_issue_book` would quarantine it |
| `a_slow_issue_write_does_not_block_record_issues` | fails | lock: `record_issues` waited ~1.7 s behind a ~2.1 s serialisation (`write_issues` calls `to_jsonl` under the book's mutex) |

## Compile stubs added (all inert, marked `SC2 stub: implemented by implementation-engineer`)

`hexe_core::scanner::passive` (re-exported from `scanner`): `PassiveRunner`
(`new`, `builtin`, `with_check`, `with_scope`, `with_plugins`, `with_trusted_origins`,
`check_ids`, `inspect`, `observe`, `observer`, `drain`, `sweep`, `issue_book`),
`PassiveExchange`, `SweepReport`, `MAX_PASSIVE_BODY` (1 MiB placeholder; the value is the
implementer's call, the test only wants 64 KiB ≤ cap < 10 MiB). No spec/parser stub: the
grammar tests fail on `unknown variant \`passive\`` as intended. Names are suggestions; the
implementer may rename with the tests.

## Plan §17 decisions applied (2026-12-02)

The coordinator settled the plan problems below in plan §17. Test changes:
- §17.4 `http-no-https-redirect`: any 3xx to `https://` on the same host is quiet → new traps
  `trap_302_to_https`, `trap_307_to_https`; new variant `var_redirect_https_other_host`
  (https on another host fires). `var_302_to_http` and `trap_308_to_https` unchanged.
- §17.6 `form-without-csrf-token`: token detection ignores attribute order → new trap
  `trap_token_unquoted_attrs` (unquoted attributes, value before name).
- §17.7 trusted origins come from `[scanner] trusted_origins`: the stub seam
  `with_trusted_origins` stays; the config key is asserted in the UI tests below.
- §17.1–3, 5, 8, 11: the tests already expected the decided behaviour; §17.9/10 are
  implementation notes (no test change).

## Plan problems and ambiguities (as raised; decided in plan §17)

1. **`error-text-in-traffic` docs trap vs Q6.** §5 lists the docs page as a trap (→ quiet);
   §11 Q6 decided "docs pages lower to tentative". The fixture `trap_docs_page` expects a
   **tentative** issue (Q6 wins).
2. **`credentials-in-url` CSRF `token` trap** ("→ tentative?"): kept as a tentative
   medium issue (`trap_csrf_token_tentative`) for any `token=` parameter.
3. **`cookie-flags` preference trap vs "tentative for non-session-like".** Read as: a
   low-entropy preference cookie (`theme=dark`) is quiet; a non-session name with a
   high-entropy value is a tentative issue (`var_non_session_entropy`).
4. **`http-no-https-redirect` "302/307/308" variant.** Unclear whether a 302/307/308 *to
   https* fires. The tests use a 302 that stays on http (fires) and a 308 to https (quiet,
   `trap_308_to_https`).
5. **`csp-weak` "directives split across two CSP headers".** Multiple CSP policies
   intersect, so a weak directive mitigated by a strict one in the other header is not weak.
   The fixture puts the only `script-src` (with `'unsafe-inline'`) in the second header.
6. **`form-without-csrf-token` "attribute order variations" (variant → fire).** Read as the
   form's own attributes in another order/case (`<FORM action=… METHOD="POST">`, fires);
   a token in another attribute order is a trap (quiet).
7. **`cors-reflected-origin` "allow-listed origin seen in config".** No such config
   exists; the stub adds `PassiveRunner::with_trusted_origins`. The implementer may source
   it from the project config instead.
8. **`reflection-inventory` "the request echo header the proxy adds".** The plan names no
   header; catalogued N/A until the plan says which one.
9. **Sweep input.** `HistoryStore::for_each_message` yields id, source and bytes but no
   target/scheme, which scope and `hsts-missing` (HTTPS only) need; the sweep needs a richer
   row reader (e.g. `exchanges` pages) or a `for_each_message` variant with the target.
10. **Dedup key and the existing `IssueKey`.** `IssueKey::of` takes an active `Check` and an
    `InsertionTarget` (point label, method). Passive keys are per (check, host[, item]); the
    book needs a passive key path. The tests only read `key.check_id`, `key.host`,
    `occurrences`.
11. **Sweep idempotency.** The plan says "same issue count"; the test also wants a second
    sweep to book 0 new issues (`SweepReport::issues == 0`). Whether a re-swept row adds an
    occurrence is left open (not asserted).
12. **Native check ids.** Native built-ins register through the plugin `passive_check`
    surface, whose ids are namespaced (`vendor.name.surface`). The tests require the
    issue's `check_id` to be the plan id (`csp-weak`, …), while a third-party plugin's
    finding may keep its surface id (the plugin test only wants the id to contain it).
13. Plan SC0 listed a `scanner::passive::PassiveCheck` stub; it was not built in SC0 and is
    not needed by these tests (the plugin trait `plugin::PassiveCheck` is the native
    surface). Not added.

## UI (SC2 Issues list and passive source; `docs/ux/scanner-issues.md`, plan §16)

`crates/hexe-tui/src/tools/scanner/sc2_tests.rs`: **34 tests, all fail as designed** (0 pass
already). Keyboard paths are `Action`s (the spec chooses no chords); mouse paths click the
rendered hit map. Fixtures: two matched tasks of `reflected-input` at `q` (live scans 7/8)
with occurrences txn 21 (0.60) and txn 22 (0.90), one passive `hsts-missing` row (txn 31).

UI compile stubs (inert, `SC2 stub`): `ScannerCmd::{IssueExpand, IssueCollapse, SourceNext,
SourceAll, SourceActive, SourcePassive, ClearPassive, PassiveSweepCancel}` with their §8 ids
(no-ops, **not** in `ScannerCmd::all()`); `Scanner::apply_passive_issue(target, view)`,
`apply_sweep_progress(check, done, total)`, `apply_sweep_done(new, known, cx)` (no-ops; the
implementer may replace them with engine notices and adapt the tests).

| Test | Reason it fails now |
|---|---|
| `the_same_flaw_from_two_runs_is_one_row` | row model: 2 rows for one key |
| `a_row_shows_the_highest_confidence_its_source_word_and_count` | row model: no `90`; chip: no `act 2` |
| `a_lone_occurrence_reads_as_a_dot` | chip: no `act ·` |
| `rows_sort_by_severity_then_confidence` | row model: arrival order |
| `a_passive_issue_is_a_row_with_the_passive_word` | row model / chip: no passive row |
| `at_80_columns_the_chip_is_one_letter_never_absent` | chip: no `A`/`P`, no `source: all` |
| `expand_lists_the_occurrences_and_collapse_hides_them` | expand: no child rows |
| `opening_a_row_opens_its_best_occurrence` | open: loads txn 21, want 22 |
| `opening_an_occurrence_opens_that_one` | open: no child to open |
| `source_next_cycles_all_active_passive` | filter: title never changes |
| `the_filter_hides_rows_and_the_title_counts_them` | filter: no `Issues (1 of 2)` |
| `a_filter_that_hides_everything_says_so` | filter: no `No passive issues.` |
| `a_passive_row_shows_the_seen_card` | seen card: no `Seen in #31` / `no request was sent` |
| `rerun_is_disabled_on_a_passive_row_with_its_reason` | seen card: no Rerun row (`passive · seen, not sent`) |
| `clear_passive_asks_then_clears_only_passive_rows` | clear: no confirm |
| `clear_finished_keeps_passive_rows` | row model: no passive row to keep |
| `the_sweep_shows_progress_and_a_stop_button` | sweep: no progress line / `[ Stop ]` |
| `the_sweep_ends_with_a_result_toast` | sweep: no result toasts |
| `a_noisy_baseline_reads_in_plain_words` | inconclusive: no `? inconclusive` / plain copy |
| `an_exhausted_budget_reads_in_plain_words` | inconclusive: no `stopped at 60 of 60 …` |
| `rerun_with_changes_focuses_the_field_the_reason_names` | inconclusive: form opens on Check |
| `every_sc2_action_is_in_the_palette` | palette: `scanner.issue_expand` … not listed |
| `a_click_on_the_source_word_cycles_the_filter` | mouse: `source: all` not on screen |
| `a_click_on_the_row_glyph_expands_it` | mouse: no `IssueExpand` hit target |
| `a_click_on_stop_cancels_the_sweep` | mouse: `[ Stop ]` not on screen |
| `the_row_menu_lists_the_issue_actions_in_order` | mouse: menu lacks Expand / Rerun |
| `under_the_lens_the_filter_is_a_context_line_chip` | filter: no ` source: all ` chip |
| `the_sweep_has_a_status_line_chip` | sweep: no `passive sweep 4,210/10,000` |
| `the_wide_rail_counts_passive_and_active` | row model: no `passive 1 · active 1` rail line (≥ 150) |
| `the_empty_list_says_passive_reads_in_scope_traffic` | row model: old empty-state copy |
| `scanner_passive_and_trusted_origins_are_config_keys` | config: `unknown key scanner.passive` / `trusted_origins`; no Settings row |
| `practice_has_a_passive_task_and_the_check_reads_the_open_row` | practice: no task / unknown check `issue source is passive` |
| `snapshot_issues_classic_80x24` | new snapshot (accept after UX review of the built list) |
| `snapshot_issues_lens_120x40_and_200x60` | new snapshots (same) |

Not covered here (left to the build item and its tutorial gate): the first-visit tour, the
live tip, tutorial step 4b and its `issues.expand` anchor, the Settings row group screen,
the `passive off` title mark, the one-time first-sweep toast, and the selection following
its key on a re-sort. The snapshot tests must not be accepted before the list is built.
