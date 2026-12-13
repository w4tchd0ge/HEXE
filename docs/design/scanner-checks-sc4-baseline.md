# SC4 baseline — structural points, tests first (2026-12-06)

Phase 2 of milestone SC4 (plan `docs/design/scanner-checks-plan.md` §3 SC4, §7 "SC4").
Every case below was run once against the SC4 compile stubs before any production logic.
Engine tests only; the reveal's "structural" row is specified by UX later.

Accepted failure reasons: `unknown check`, `not discovered` (no structural point),
`unimplemented label`, `build`. No case fails with `HARNESS ERROR`.

## Stubs (compile only, no behaviour)

- `insertion::Context` gains `Method`, `PathSuffix`, `HeaderAppend`, `ParamAppend`,
  `BodyFormAppend`, `BodyJsonAppend(path)`, `BodyJsonRaw(path)` with their `address()`
  labels. `path.full` reuses the existing `PathFull`; names and keys reuse `param.name`,
  `body.form.name` and `body.json.key`. `from_taxonomy`, `json_path`, `display_label`,
  `default_encoding` and query matching are left as before (TODOs).
- `DiscoverOptions::structural` (off by default) and `Discovery::structural` (always empty).
  Every `DiscoverOptions { … }` literal in both crates now says `structural: false`.
- `send::Step::unresolved_rewrites(&request)` reports labels that resolve to nothing
  (today: everything but `header.value:Name`).
- Harness: `fixture::find_point` takes `@<label>[#<name>]` for structural points; `Req`
  records the method and `query_all`/`form_all`/`header_all`; the fixture server sends no
  body to `HEAD`; SC4 budgets; scorecard section "Structural-point checks (SC4)".
- `scanner::tests::builtin_checks_declare_class_and_verify_text` now expects exactly
  `mass-assignment` and `prototype-pollution-server` to be intrusive (passes today: neither
  exists yet).

## 1. SC4.a — discovery and build (`src/insertion/sc4_tests.rs`)

`cargo test -p hexe-core --lib insertion::sc4_tests`: **19 fail, 1 pass** (the proptest
passes because there are no structural points yet).

| Test | Fails with |
|---|---|
| `new_labels_round_trip_and_are_not_plugin_labels` | unimplemented label (parses as `Plugin`) |
| `structural_contexts_render_their_labels` | unimplemented label (`json_path` of raw/append) |
| `broad_value_queries_do_not_match_structural_points` | unimplemented label (`param` matches `param.append`) |
| `structural_points_are_off_by_default_and_never_join_points` | not discovered |
| `every_structural_point_is_valid_alone` | not discovered |
| `method_point_keeps_body_and_framing`, `method_point_never_splits_the_request_line` | not discovered |
| `path_full_replaces_…`, `path_full_encodes_line_breaking_bytes`, `path_suffix_appends_to_the_path` | not discovered |
| `header_append_adds_exactly_one_header_…`, `header_append_payload_with_a_line_break_…` | not discovered |
| `param_append_per_existing_name_and_a_new_pair`, `param_append_without_a_query_starts_one` | not discovered |
| `body_form_append_adds_one_field_and_fixes_the_length` | not discovered |
| `body_json_append_adds_one_member_per_object`, `…_into_an_empty_object_adds_no_comma` | not discovered |
| `body_json_raw_covers_the_whole_value_with_quotes` | not discovered |
| `names_and_keys_are_structural_points` | not discovered |
| `structural_discovery_never_panics` (proptest) | passes |

## 2. SC4.b — `rewrite.point` (`src/send/step/sc4_tests.rs`)

`cargo test -p hexe-core --lib send::step::sc4_tests`: **12 fail, 1 pass**. Every failure
is `unimplemented label: <label>`: `body.form.csrf`, `param.value:id`, `param.id`,
`cookie.session`, `body.json.token`, `body.json.role` (nested), `method`, `path.full`,
`header.append`, the form-encoded value, form + header together, and the
"skipped and reported" list. Passes: `line_break_in_a_body_rewrite_never_splits_the_head`.
The existing `unresolved_point_is_skipped` still passes.

## 3. SC4.c — ground truth (`tests/scanner_gt/checks/structural.rs`)

`cargo test -p hexe-core --test scanner_gt structural`: **99 fail, 10 pass** (the 9
`catalogue_matches_the_tests` plus `catalogue::every_sc4_check_is_catalogued_with_tp_and_twin`).
Each fixture test and T5/T6/T9 fails with `unknown check`.

| Check | Point | Fixtures (fail: unknown check) | + standard |
|---|---|---|---|
| `host-override-headers` | `@header.append` | `tp`, `twin`, `trap_header_echo`, `trap_random_500`, `var_forwarded`, `var_second_header_wins` (+ N/A `var_cookie`) | T5 T6 T9×3 |
| `forbidden-bypass-header` | `@header.append` | `tp`, `twin`, `trap_soft_403`, `trap_403_to_404`, `trap_random_500`, `trap_baseline_200`, `var_real_ip_only` | T5 T6 T9×3 |
| `forbidden-bypass-path` | `@path.full` | the same six plus `var_trailing_slash`, `var_case_change`, `var_dot_segment` | T5 T6 T9×3 |
| `forbidden-bypass-method` | `@method` | the same six plus `var_head` | T5 T6 T9×3 |
| `method-override` | `@header.append`, `@param.append#` | `tp`, `twin`, `trap_405_lists_methods`, `trap_dynamic`, `var_param` | T5 T6 T9×3 |
| `parameter-pollution` | `@param.append#q`, `@body.form.append#q` | `tp` (last wins), `var_first_wins`, `twin` (400 on duplicate), `trap_first_only`, `var_form` | T5 T6 T9×3 |
| `mass-assignment` | `@body.json.append#`, `#user`, `@body.form.append#name` | `tp`, `twin` (stripped), `trap_error_quotes_key`, `var_nested`, `var_form` | T5 T6 T9×3 |
| `prototype-pollution-server` | `@body.json.key#prefs` | `tp` (shared state on an unrelated response), `twin`, `trap_same_response_echo` | T5 T6 T9×3 |
| `operator-shape` | `@body.json.raw#pass` | `tp`, `twin` (400 for an object), `trap_random_500` | T5 T6 T9×3 |

Extras: `baseline_200_sends_no_probe` (≤ 1 request on a 200 baseline, all three bypass
checks), `method_override_sends_only_safe_overrides` (no override naming a state-changing
method), `sc4_check_classes` (intrusive = the two above), `value_checks_are_not_offered_at_structural_points`
(not discovered) — all fail for the reasons in brackets or `unknown check`.

Grades (plan §7): host-override medium/firm; forbidden-bypass-* medium/**firm** on the
TP (coordinator decision 5: 403 → 200 via one change can be routing variance); method-override
low/tentative; parameter-pollution info/firm; mass-assignment medium/firm (key comes back
with its value); prototype-pollution-server high/firm; operator-shape medium/tentative.

Unchanged: the SC0–SC2 cases still pass (`catalogue::*` and every other `catalogue_matches`).

## Decisions taken in the tests (for the coordinator)

1. **One flag.** `DiscoverOptions::structural` turns on every structural point; they live in
   `Discovery::structural`, never in `points` (they overlap value points and each other).
2. **Payload shapes.** `header.append`: a whole `Name: value` line (CR/LF never splits it).
   `param.append` / `body.form.append`: one point per distinct existing name (named after it;
   an empty name when there is none); a payload with `=` is a new `name=value` pair (split at
   the first `=`, each side form-encoded), one without `=` is a second copy of the point's
   name. `body.json.append`: one point per object, named by its json-path (root `""`), payload
   a raw member text, comma added only when the object is non-empty. `body.json.raw`: the
   whole value with quotes, named by its key.
3. **Value checks never at structural points:** broad queries (`param`, `header`, `body.json`)
   do not match structural contexts; only an explicit label does.
4. **Rewrite values are context-encoded** like payloads (`a b&c=d` → `a%20b%26c%3Dd` in a form).
5. **Names and keys** (`param.name`, `body.form.name`, `body.json.key`) are structural points,
   so Ritual's default set is unchanged.

## Coordinator decisions (2026-12-06)

1. One `structural` flag for now; per-family flags only if a user asks.
2. The payload rules above (decision 2 of "Decisions taken in the tests") are accepted as written.
3. Accepted: broad queries never match structural points.
4. Accepted: rewrite values are context-encoded.
5. The forbidden-bypass TP is **firm**, not certain: a 403 → 200 via a header can be
   routing variance. The three TP fixtures now expect `Band::Firm`.
6. No path-segment-index addressing (`path.segment:1`) in SC4. Follow-up: index addressing
   for `rewrite.point` on path segments.
7. The commit trailer stays as it is.

## Coordinator decisions on the SC4 implementation (2026-12-07)

1. **`forbidden-bypass-path` moves to SC5.** `path.full` replaces the whole path, so an
   equivalent spelling of the original path needs SC5's `source = "original"` / `@base`.
   Its fixtures stay in the catalogue as SC5-pending (`checks::structural::PENDING`): the
   fixture and standard tests are `#[ignore]`d with that reason, the scorecard lists it under
   "Pending", and `baseline_200_sends_no_probe` covers the other two bypass checks. QA's
   recommendation (QA-2634): keep the TOML, disabled (in no profile, not offered), still
   loadable so the fixtures keep scoring it.
2. **`forbidden-bypass-method::trap_soft_403` fixed, not retired.** A soft denial answered
   to `HEAD` is a 200 with no body, byte-identical to the `var_head` bypass, so no check can
   tell them apart. The trap keeps its soft denial for the methods that carry a body (where
   "access denied" is visible) and leaves `HEAD` at 403; the HEAD bypass is `var_head`'s case.
3. **qc2 `insertion_dropdown_with_casts` snapshots accepted** (80×24 and 120×40): the
   structural strip shows under the menu, the point legend moves one row down.
