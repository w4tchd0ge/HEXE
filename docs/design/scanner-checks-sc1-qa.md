# Scanner checks — SC1 Phase 4 QA

QA review of the SC1 implementation (`924b5ce6..c8e2e2d3`, 23 commits) on
`feat/scanner-checks`, independent of the implementer. Plan
`docs/design/scanner-checks-plan.md` (§2, §4, §11, §13); baseline
`docs/design/scanner-checks-sc1-baseline.md`.

**Verdict (re-check after the fix round `4ab57077..017fbea7`): clean.** First pass: back to the implementer (F1–F9, §6); all nine re-verified fixed, see §7.

## 1. The `t5_dedup` claim and the implementer's test edits

- **`t5_dedup` — the claim is right; test fixed** (`test(scanner): T5 records repeat runs against
  one server`). `fixture::run` binds a fresh server on an ephemeral port per run and the plan's
  key includes the port (SC1.a); the old T5 asked the book to merge issues from three different
  origins. The later runs are now recorded against the first run's target, as
  `dedup.rs::two_identical_runs…` already did. The second-point run keeps its own `/2/` request,
  so path-template collapse is still exercised. Since the port was then untested, QA added
  `dedup::another_port_gives_two_issues`.
- **`scanner/tests.rs` built-in count 20 → 21: accepted** (`time-delay` is the one new check).
- **`builtin_checks_declare_class_and_verify_text` narrowed to a negated `diff`: accepted.** The
  test's intent is the access-control "nothing changed" family (`control = "repeat"` + verify
  text). `cache-key-candidate` now has a negated *signature* ("not private / no-store") that is
  not that family and must not need `control = "repeat"`. Its verify text is still held:
  `cache-key-candidate/tp` grades with the band and the TOML carries `verify`.
- **9 tutorial / dropdown snapshots (11 → 12 checks at `param.value`): accepted**: the only diff
  is the count line, caused by `time-delay`.
- **`tutorial.rs` compact callout shows the wrong-step line first: accepted** (production UI,
  not a test edit). Minor note: `compact_line` finds the "what went wrong" line by
  `style.fg == theme.warn`; under a theme where another extra line shares the warn colour (or
  `none`/16-colour themes collapse colours) it could pick the wrong line. No unit test pins it.
  Follow-up, not a blocker.

## 2. Adversarial cases (QA, written before reading the check/matcher diffs)

`crates/hexe-core/tests/scanner_gt/checks/adversarial.rs`, `adv_*` slugs listed in each check's
`fixture_tests!` block (so they are scored and covered by `catalogue_matches`), plus harness
support: chunked replies, gzip replies (best compression; the fixture asserts no plain text
survives), a per-fixture client body cap, `Expect::NoIssue`, `OastMode::{After(ms), At(secs)}`.

35 fixtures + 3 standalone tests. **Fail at `c8e2e2d3` (16 + the demo test):** marked ✗.

| Check | Case | Kind | Expect | Result |
|---|---|---|---|---|
| reflected-input | `adv_trap_marker_sometimes` (marker on every other response, never the baseline) | FP trap | quiet | ✗ fires 0.85 (F6) |
| reflected-input | `adv_var_chunked_split` (chunk boundary inside the marker) | FN | firm | ✗ diff-only lead, 0.32 (F2) |
| reflected-input | `adv_var_gzip` (gzip-encoded echo) | FN | firm | ✗ diff-only lead, 0.30 (F1) |
| reflected-input | `adv_var_waf_specials` (only the plain marker passes a WAF) | FN | firm | ✓ |
| reflection-context | `adv_var_chunked_split` | FN | fire | ✗ not matched (F2) |
| reflection-context | `adv_var_gzip` | FN | fire | ✗ not matched (F1) |
| error-dialect-sql | `adv_trap_error_sometimes` (SQL error on every other response) | FP trap | quiet | ✓ |
| error-dialect-sql | `adv_trap_quoted_error_echo` (error in baseline + input echo) | FP trap | quiet | ✓ |
| error-dialect-stacktrace | `adv_var_gzip` | FN | fire | ✗ not matched (F1) |
| path-traversal | `adv_trap_quoted_file_echo` (passwd lines in baseline + input echo) | FP trap | quiet | ✗ **high, certain 0.95** (F3) |
| cache-key-candidate | `adv_trap_public_and_private` | FP trap | quiet | ✓ |
| cache-key-candidate | `adv_trap_no_cache` (`public, no-cache, max-age=60`) | FP trap | quiet | ✗ fires (F7, judgement call) |
| cache-key-candidate | `adv_trap_private_second_line` | FP trap | quiet | ✓ |
| cache-key-candidate | `adv_var_s_maxage` | FN | fire | ✗ (F7) |
| cache-key-candidate | `adv_var_max_age_0_s_maxage` | FN | fire | ✗ (F7) |
| json-type-confusion | `adv_var_bom` (UTF-8 BOM before JSON) | FN | fire | ✓ |
| json-type-confusion | `adv_var_array_text_plain` (top-level array as text/plain) | FN | fire | ✓ |
| json-type-confusion | `adv_trap_two_500s_in_a_row` (value-independent 500 on the probe and its repeat) | FP trap | quiet | ✗ fires 0.85 (F5) |
| boundary-input | `adv_trap_two_500s_in_a_row` (here: one 500 on the probe) | FP trap | quiet | ✗ fires (F5) |
| time-blind / time-delay | `adv_trap_slow_spread_baseline` (2x threshold ±10 % for all) | FP trap | quiet | ✓ ✓ |
| time-blind / time-delay | `adv_var_slow_baseline_plus_delay` | FN | fire | ✓ ✓ |
| time-blind / time-delay | `adv_var_baseline_stalled_once` (baseline stalls 1.6x once) | FN | fire | ✓ ✓ |
| time-blind / time-delay | `adv_trap_stalled_second` | FP trap | quiet | ✓ ✓ |
| time-blind / time-delay | `adv_var_noisy_baseline_tentative` (added after mutation M10) | FN/grade | high, tentative | ✓ ✓ |
| oob-interaction | `adv_var_callback_during_response` (callback at probe time, response 300 ms later) | FN | fire | ✓ |
| oob-interaction | `adv_var_callback_after_response` (+300 ms) | FN | fire | ✓ |
| oob-interaction | `adv_var_oracle_clock_behind` (Oracle clock −5 s) | FN | fire | ✓ |
| open-redirect | `adv_trap_marker_in_userinfo` (`https://<marker>@shop.test/`) | FP trap | quiet | ✗ medium, certain (F4) |
| open-redirect | `adv_trap_marker_as_own_subdomain` (`https://<marker>.shop.test/`) | FP trap | quiet | ✗ medium, certain (F4) |
| open-redirect | `adv_trap_scheme_stripped_relative` (`<marker>/home`, relative) | FP trap | quiet | ✗ medium, certain (F4) |
| open-redirect | `adv_var_marker_after_userinfo` (`https://shop.test@<marker>/`) | FN | fire | ✗ (F4) |
| session-not-enforced | `adv_trap_truncated_identical` (4 KiB cap, identical kept prefix) | FP trap | no issue | ✓ |
| — | `adversarial::deeply_nested_json_is_bounded` (64 / 1 000 / 100 000 deep, json and text/plain) | robustness | bounded, shallow point kept | ✓ |
| — | `adversarial::two_500s_land_on_a_probe` (pins the trap's placement) | harness | — | ✓ |
| — | `dedup::another_port_gives_two_issues` | dedup | 2 issues | ✓ |
| — | `demo_shop::sc1_checks_against_the_demo_shop` | e2e | §4 | ✗ (F8, F9, F6b) |

## 3. Mutation sanity

Each mutation applied alone to `src/`, the whole `scanner_gt` binary run (scorecard skipped),
failures compared with the unmutated baseline (the 16 failing adversarial cases subtracted),
then reverted. Script: `target/qa-mut/` (not committed).

| # | Mutation | Killed by |
|---|---|---|
| M1 | IssueBook never merges | 28 tests (all `t5_dedup`, `dedup::*`) |
| M2 | `path_template` never collapses digits | 23 (`t5_dedup` second point, `dedup::numeric_path_segments…`) |
| M3 | UUID never recognised | `dedup::path_templates_collapse_numbers_and_uuids_only` |
| M4 | lower confidence wins | `dedup::a_lower_confidence_repeat_does_not_lower_the_confidence` |
| M5 | no `variant` in the key | `reflection_context_tests::t5_dedup`, `dedup::each_class…` |
| M6 | port dropped from the key | **survived** before QA → `dedup::another_port_gives_two_issues` (new) |
| M7 | reflect: no baseline guard | `reflected_input_tests::trap_marker_in_baseline` |
| M8 | time scale not applied | 14 (`time_*::tp`, variants, `t5_dedup`, adv) |
| M9 | time: baseline min instead of max (spread) | `identifier_enumeration_tests::trap_jitter` |
| M10 | time: no noisy-baseline cap | **survived** → `adv_var_noisy_baseline_tentative` ×2 (new) |
| M11 | truncation guard off | 5 × `t9_huge_body` (access family, reflected-input) |
| M12 | stale-interaction filter off | `oob_interaction_tests::trap_stale_label` |
| M13 | no clock-skew allowance | **would have survived** → `adv_var_oracle_clock_behind` (new, QA) |
| M14 | `[[check.raise]]` ignored | host-injection/tp, reflection-context/tp, oob tp + var_http_only |
| M15 | `max_confidence` ignored | 16 grade tests |
| M16 | `corroborate` off | `path_traversal_tests::var_two_shapes_certain` |
| M17 | json-type-confusion `repeat = 1` | 6 (tp, variants, t5) |
| M18 | json-type-confusion: one quorum removed (either member) | survives — the two `min_matched = 2` are redundant under `all`; removing **both** is killed by `trap_random_500` (accepted) |
| M19 | cache-key: `private`/`no-store` negation off | 8 (trap_private, adv traps, …) |
| M20 | cache-key: `Age`/`X-Cache` pattern dropped | var_age_only, var_x_cache_hit |
| M21 | sql: MySQL pattern dropped | 8 (tp, variants, cross-check) |
| M22 | stacktrace: Traceback pattern dropped | 8 |
| M23 | open-redirect: 3xx member accepts any status | `trap_200_prints_url` |
| M24 | text/plain JSON walk off | 6 (`var_content_type` ×4, adv array, nested-json bound) |
| M25 | reflected-input: plain-marker payload dropped | **would have survived** → `adv_var_waf_specials` (new, QA) |
| M26 | path-traversal: second shape dropped | `var_two_shapes_certain` |
| M27 | session-not-enforced: `negate` off | 7 |
| M28 | identifier-enumeration: `time` member neutralised | `var_time_only` |
| M29 | time-delay: payload loses the marker | 7 |
| M30 | host-injection raise to 0.5 | `host_injection_tests::tp` |
| M31 | reflection-context medium raise off | `reflection_context_tests::tp` |
| M32 | oob http raise off | oob tp, var_http_only |

Note: plan §4 says error-dialect and path-traversal signatures are `new_only`; no shipped TOML
sets `new_only`, so "remove `new_only`" could not be mutated — the QA traps
`adv_trap_quoted_error_echo` (passes: the calibrated `diff` saves it) and
`adv_trap_quoted_file_echo` (fails, F3) test the behaviour instead.

## 4. Demo shop end to end

`demo_shop::sc1_checks_against_the_demo_shop`: the 20-request session played against a
loopback `DemoShop`, then every offered SC1 check at every discovered point of each distinct
request (≈ 26 s). Oracle attached with no callbacks (`oob-interaction` → Inconclusive
everywhere: correct).

Planted flaws vs SC1:

| Flaw | SC1 result | Verdict |
|---|---|---|
| `/search?q=` unescaped | `reflected-input` (info, 0.85) and `reflection-context` (medium for `<>` / `"`, low for the rest) at `q` | **TP** |
| export stack trace | not found by `error-dialect-stacktrace` | **correct**: `/api/v1/export` is the same 500 for every input (baseline already has it) — a passive finding (SC2), not in-band |
| negative cart `qty` | quiet (`json-type-confusion`: 400; `boundary-input` `-1`: 201, no 5xx) | not claimed — SC5 business-logic |
| IDOR `/api/v1/users/{id}` | not found | not claimed — SC5 `object-reference-neighbour` |

Accepted leads (in the test's `ACCEPTED`): `session-not-enforced` at `sid` on `/search` (public
page, Q5) and on `/api/v1/*` (the API never checks the session — true, same root as the IDOR).

**FPs (the test fails on these):**
- `session-not-enforced` at the **`prefs`** cookie on 7 requests (info, 0.50) — F8.
- `identifier-enumeration` at `POST /login` `user` (info, 0.50): the template is a *successful*
  login (302), the probe a failed one (200) — F9.
- `reflection-context` at `PUT /api/v1/users/42` `name` ×5 (low, 0.85): reflected inside a JSON
  string of an `application/json` response — F6b.

## 5. Flakiness and gate

- `scanner_gt` 5 runs in a row: 350 pass / 17 fail each time, **identical failure set**
  (the 16 adversarial cases + the demo test); 37–42 s per run. No flake.
- Workspace: `cargo fmt --all -- --check` ✓, `cargo clippy --workspace --all-targets -- -D
  warnings` ✓, `cargo test --workspace --no-fail-fast`: every other binary green (66 ok
  results); only `scanner_gt` fails, on exactly those 17 QA tests. **Gate red by design until
  F1–F9 are fixed.**
- Scorecard regenerated (`docs/design/scanner-scorecard.md`): 112 TP · 8 FP · 96 TN · 7 FN
  (grades are not scored there; the chunked/gzip reflected-input diff-only leads count as TP).

## 6. Findings

| # | QA id | Sev. | Finding | Failing test(s) |
|---|---|---|---|---|
| F1 | QA-2596 | major | Matchers read the **content-encoded** body: a gzip (or br/deflate) response hides every reflection and error text. Real proxied templates carry the browser's `Accept-Encoding`, so this is the normal case. `reflect`/`signature` should search the R1-decoded body (`http::decode`) and map spans back (or span the encoded body as a whole). | `adv_var_gzip` ×3 |
| F2 | QA-2597 | minor | Same root for `Transfer-Encoding: chunked`: `HttpMessage::body()` is the wire body, so a marker straddling a chunk boundary is missed (reflected-input falls back to a 0.32 diff-only lead, reflection-context misses). | `adv_var_chunked_split` ×2 |
| F3 | QA-2598 | major | `path-traversal` reports **high / certain** on a docs page that always quotes passwd lines and echoes the input: the file signature is not `new_only` (plan §4) and the echo makes `diff` fire, then `corroborate` raises it. Same gap for error-dialect is covered only by the calibrated `diff` today. | `path_traversal_tests::adv_trap_quoted_file_echo` |
| F4 | QA-2599 | major | `open-redirect` Location regex `(https?:)?/{0,2}hexe-redirect-probe\.example` has no authority end and no userinfo handling: `https://<marker>.shop.test/`, `https://<marker>@shop.test/` and the relative `<marker>/home` all report **certain**; `https://shop.test@<marker>/` (a real redirect to the marker) is missed. | 4 × `open_redirect_tests::adv_*` |
| F5 | QA-2600 | minor | 5xx checks: `boundary-input` fires on **one** value-independent 500 landing on its probe (the `random-500` trap passes by seed only); `json-type-confusion`'s repeat is defeated by two 500s in a row (probe + its repeat). A control sent between/after the repeats would separate them. | `adv_trap_two_500s_in_a_row` ×2 |
| F6 | QA-2601 | minor | `reflect`'s "already in the baseline" guard checks the baseline only, not the calibration controls: a marker shown on alternate responses whatever the input fires 0.85. | `reflected_input_tests::adv_trap_marker_sometimes` |
| F6b | QA-2601 | minor | `reflection-context` reports low/0.85 for classes surviving inside a JSON string of an `application/json` response (demo shop `PUT /api/v1/users/42 name`); plan's demo bar says "nothing else". Lower to info/tentative or require an HTML/text response. | demo shop |
| F7 | QA-2602 | minor | `cache-key-candidate`: `s-maxage=…` (with or without `max-age=0`) is not a cache indicator (FN); `public, no-cache` fires though a shared cache must revalidate every use (judgement call, same as the plan's `max-age=0` trap). | `adv_var_s_maxage`, `adv_var_max_age_0_s_maxage`, `adv_trap_no_cache` |
| F8 | QA-2603 | major | `session-not-enforced` is offered at **every** `cookie.value`: on the demo shop it reports the non-session `prefs` cookie on 7 of 20 requests. Needs a session-like name filter (`sid`, `session`, `*sess*`, `token`, `auth`, …) or a "changing it changes the page" precondition. | demo shop |
| F9 | QA-2604 | minor | `identifier-enumeration` treats a **successful-login** template as the reference: the unknown-user probe gets the failure page, which differs, so it fires (demo shop `POST /login user`). Precondition: the template response must itself be a failure (not 3xx to a signed-in page / no `Set-Cookie` session). | demo shop |

Observation (not filed): the `time` matcher now compares the fastest test sample with the
**slowest** baseline/control sample; one baseline sample stalled by more than
`delay − threshold` hides a real delay (QA's `adv_var_baseline_stalled_once` uses 1.6x and
passes; 2.5x would not). A median or min+k·MAD reference would be more robust. Tentative
grading under noise works (pinned by `adv_var_noisy_baseline_tentative`).

## 7. Re-check of the fix round (`4ab57077..017fbea7`)

Every QA-2596..2604 case passes; marked fixed in `docs/qa/ISSUES.md`.

**Disputed test** (`scanner_builtin_checks.rs::session_not_enforced_is_quiet_when_the_session_is_checked`,
`theme` case): kept, split (`6c37bdf5`). The quiet behaviour (a cookie the page renders stays
quiet because repeat controls never tamper) now runs at `sid`; a new assertion pins that the
check is **not** offered at `theme` (QA-2603). Dropping the case would have lost the first half.

**New QA tests:** `adv_trap_json_response` (reflection-context media gate),
`adv_trap_successful_login_template` (identifier precondition), `adv_trap_gzip_past_cap`
(decode cap → inconclusive), `chunked_split_span_is_exact` (span map), `adv_trap_500_burst`,
`adv_trap_quoted_error_validation`, `adv_var_bogus_gzip_header`.

**Mutations on the new code** (22, each alone, whole `scanner_gt`):

| Mutation | Killed by |
|---|---|
| judged view always the raw response | 7 (gzip ×3, chunked ×3, decode cap) |
| chunked body mapped as opaque (whole body) | `chunked_split_span_is_exact` (new) |
| `to_raw` a no-op / runner skips span mapping | `chunked_split_span_is_exact` (new) |
| decode cap ignored (prefix judged) | `adv_trap_gzip_past_cap` (new) |
| corrupt / unsupported coding judged as the partial decode | **survives — equivalent on every reachable fixture** (a body nothing decodes is identity before that branch). Note: after de-chunking, a failing inner coding falls back to the *chunked* raw body, so a split marker is missed there; judging the de-chunked bytes would be better. Minor follow-up, not a blocker. |
| confirm: `Lost` treated as held | `adv_trap_two_500s_in_a_row` ×2 |
| confirm: control result not added to the noise | survived → `adv_trap_500_burst` (new) |
| confirm: re-sends the payload instead of a control | `adv_trap_500_burst` (new) |
| `confirm = false` (boundary-input / json-type-confusion) | the two-500 traps |
| open-redirect: no userinfo group / no host terminator / relative allowed | `adv_var_marker_after_userinfo` / subdomain + userinfo traps / `adv_trap_scheme_stripped_relative` |
| session-not-enforced offered at any `cookie.value` | demo-shop test; `scanner_builtin_checks` `theme` assertion |
| reflect: controls not consulted | `adv_trap_marker_sometimes` |
| reflection-context gate admits JSON | `adv_trap_json_response` (new), demo shop |
| identifier-enumeration admits a 302 original | `adv_trap_successful_login_template` (new), demo shop |
| cache-key: `no-cache` / `s-maxage` dropped | `adv_trap_no_cache` / `adv_var_s_maxage` + `adv_var_max_age_0_s_maxage` |
| path-traversal `new_only = false` | `adv_trap_quoted_file_echo` |
| error-dialect-sql `new_only = false` | survived → `adv_trap_quoted_error_validation` (new) |

**Accepted limits — neither is a blocker:**
- Dotted cookie names (`connect.sid`, Express's default) are not offered. A real gap for Node
  apps, but the check is an info lead with verify text and a user copy under `checks/` covers
  it. Follow-up: an exact-name addressing form for dotted names.
- A 2xx successful sign-in as the original still fires identifier-enumeration (info, tentative,
  verify text says so). Related and also minor: a failed sign-in answered `302 → /login?error`
  (common) is now **not applicable**, so enumeration on such apps is missed. Follow-up:
  judge success by a session `Set-Cookie` / `Location` target rather than by status.

**Demo shop:** passes — the `/search?q=` reflection (both checks) and the accepted `sid` leads,
nothing else. Export trace / negative qty / IDOR as in §4.

**Scorecard:** 120 TP · 0 FP · 109 TN · 0 FN · 16 N/A.

**Gate (re-check):** `scanner_gt` 5× 374/374, no flake (34–35 s each); `cargo fmt --all --
--check` ✓; `cargo clippy --workspace --all-targets -- -D warnings` ✓; `cargo test --workspace`
✓ (67 binaries, 0 failures).
