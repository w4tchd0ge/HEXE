# SC8.a baseline — scan hints, tests first (2026-12-12)

Phase 2 of SC8.a (design `docs/design/scanner-sc8.md` §3; bar
`docs/design/scanner-checks-plan.md` §2). Run against the SC8.a compile stubs
on `feat/scanner-sc8` (tip `19dc4f52b`), before any hint exists.

## Stubs (compile only; each says "SC8.a compile stub")

- `scanner::Check::hinted(&self, &InsertionPoint) -> bool` — always `false`.
- `scanner::HINT_VALUE_CAP = 4096` — the most value bytes a hint regex reads.
- `[check.hints]` is **not** added to the spec: it is still an unknown key, so
  every test that loads hints fails with `unknown field \`hints\``.

## hexe-core — `crates/hexe-core/tests/sc8_hints.rs`

`cargo test -p hexe-core --test sc8_hints`: **1 pass, 10 fail**. Every failure
is `unknown field \`hints\`` (TOML) or the stub's `hinted = false` (built-in
order unchanged, nothing hinted). No harness error.

| QA | Test | Fails today because |
|---|---|---|
| QA-2820 | `next=https://…` ranks `open-redirect`, `external-interaction` first (medium before low), full order contract | order is still severity: `time-blind`, `time-delay` lead |
| QA-2821 | `next=5`: nothing hinted, order = stable severity order | **passes (pin)** |
| QA-2822 | built-in hints: `id=1042` → `object-reference-neighbour`, `file=docs/report.pdf` → `path-traversal`, `q=hello` → none of the four; the four carry `[check.hints]` | nothing hinted |
| QA-2823 | `name` hint reads the point's name, `value` hint its value (a param literally named `name`, a value literally `name`); both declared ⇒ both must hold; no hints ⇒ never | unknown field `hints` |
| QA-2824 | unknown key under `[check.hints]` is a positioned TOML error naming the key | message names `hints`, not `nmae` |
| QA-2824 | bad `hints.name`/`hints.value` regex = `Invalid` naming the key with `line N` | unknown field `hints` |
| QA-2825 | value cut to `HINT_VALUE_CAP` before the regex: shape inside read, past the cap not; 200 × 8 MiB in < 2 s | unknown field `hints` |
| QA-2826 | offered set identical with/without hints at every point of a mixed request; hinted = prefix; severity then registration order inside each group | nothing hinted (vacuity guard) |
| QA-2827 | ranking opens no connection (loopback listener counts 0) | nothing hinted (vacuity guard) |
| QA-2828 | `hexe:check:v1:` share round trip keeps hints | unknown field `hints` |
| QA-2829 | a project check shadowing a built-in brings its own hints, not the built-in's | unknown field `hints` |

## hexe-tui — `crates/hexe-tui/src/tools/quick_cast_sc8_tests.rs`

`cargo test -p hexe-tui --bin hexe sc8_hint_tests`: **1 pass, 2 fail**; no snapshot written.

| QA | Test | Fails today because |
|---|---|---|
| QA-2830 | dropdown at `next=https://…`, 80×24, TrueColor / 16 colours / `none`: the `open-redirect` row contains `suggested`, `path-traversal`'s does not, exactly one such row; snapshots `quick_cast_sc8_suggested_80x24_{c16,none}` **pending** (`.snap.new`, written only once the cue asserts pass) | the `open-redirect` row has no `suggested` (the cue test does not assert order) |
| QA-2831 | `next=5`: no `suggested` anywhere | **passes (pin)** |
| QA-2832 | real engine: intrusive checks hidden while off (hidden count unchanged), offered once on; `open-redirect` leads either way | `open-redirect` is not first |

## Defaults chosen by QA (open for the coordinator / user)

1. **AND semantics:** with both `name` and `value` declared, both must hold
   (like `[check.when]`). A check with no `[check.hints]` is never hinted.
2. **`next=5` stays unhinted**, so `object-reference-neighbour`'s hint must
   include an id-like *name* (`id`, `…_id`, …), not only `^[0-9]+$`.
3. Hints read `base_value` raw (as `when.value` does), cut to
   `HINT_VALUE_CAP = 4096` bytes; the name is read whole (names are short).
4. Order inside the hinted group: severity, then registration order (so
   `open-redirect` medium leads `external-interaction` low).
5. A bad hint regex is `CheckLoadError::Invalid` naming `hints.name` /
   `hints.value` **and** its line (`line N`), stricter than today's
   unpositioned `when.value` error.
6. The cue is the word `suggested` on the row (so it holds in `none`); its
   place and style are the implementer's/UX's (the test only needs it on the
   row's screen line). External-interaction is held as `needs Oracle` without
   a backend, so only `open-redirect` shows the cue in the default fixture.
7. Hints are evaluated in `checks_for_point` (pure, no I/O); the pivot-popup
   Scan section stays deferred (design §3).

## Review round (2026-12-12, code at `be0b6ca42` + `b40631531`)

Test changes, each with its reason:

- **QA-2832 test fix (not a bug):** with `intrusive_checks` on it expected all 5
  intrusive checks offered; `mail-interaction` and `rendered-fetch` are intrusive
  *and* out-of-band, so without an Oracle backend they stay in the SC3
  `needs Oracle` hold, which predates hints. The test now expects the
  intrusive, not-out-of-band ones and pins the Oracle-held set as unchanged.
- **QA-2833 (pinned, agreed):** an empty `[check.hints]` table is a load error
  (a hint table that can never hold is a typo, silent otherwise); hints on a
  passive check are a load error (no point to hint at). Both name why.
- **QA-2834:** hostile values (non-UTF-8, NUL/CRLF, exactly the cap, a
  multi-byte char split by the cap, a shape straddling the cap) never panic and
  bytes past the cap are never read.
- **QA-2835 (UX should-fix):** cue on a row that is *not* selected: `accent` in
  16 colours, the bare word (no reverse) in `none`; the highlight is elsewhere.
- **QA-2836 (UX should-fix):** give-way sweep over right-column widths: the
  tag/note stays whole, the cue is dropped whole (never `sugg…`) once the label
  would go under 12 cells, the label is cut last.
- Snapshots reviewed and accepted: `quick_cast_sc8_suggested_80x24_{c16,none}`
  (cue inside the one reverse bar of the selected row: one cue) and
  `quick_cast_sc8_suggested_unselected_80x24_{c16,none}`.

Accepted defaults / follow-ups (not blocking):

- AND-only hints: `next=/account` (a relative path) is not suggested for
  `open-redirect`, whose hint needs an absolute or scheme-relative URL. It is
  still offered and runnable; only the order differs. Accepted default.
- The point *name* is read whole (not capped). Names come from traffic, so a
  hostile multi-MiB name costs a linear regex pass per hinted check per
  dropdown open (bounded, no backtracking). Follow-up: cap names like values.
- The value cut can make a `$`-anchored hint (path-traversal's extension
  shape) match at the cut on a > 4 KiB value. Ordering only; harmless.

---

# SC8.b baseline — authorization differential, the `none` identity, tests first (2026-12-12)

Phase 2 of SC8.b (design `docs/design/scanner-sc8.md` §2; bar
`docs/design/scanner-checks-plan.md` §2). Run against the SC8.b compile stubs
on `feat/scanner-sc8`, before any identity logic exists. `none` only: B =
anonymous (credential headers stripped). No stored secrets this pass.

## Stubs (compile only)

- `scanner::Identity { None, Row(i64), Cred(String) }` (in `task.rs`, exported
  from `scanner`), `Default = None`, `Identity::parse("none"|"row:N"|"cred:ID")`,
  `Identity::resolved()` (`true` only for `None`). `row`/`cred` parse but do not
  resolve (SC8.d).
- `ScanSpec.identity: Identity` (defaults to `None`; `ScanSpec::new` and the
  task-record rebuild set it). No persistence to the task record yet.
- `[check.identity]` is **not** added to the check spec: still an unknown key,
  so every test that loads the authorization-differential check fails with
  `unknown field \`identity\``.

## Defaults chosen (settled in these tests; implementer may revisit with QA)

1. **Anchor point = `path.full`** (an SC4 structural point present on every
   request, creds or not). The identity rewrite is request-level, not a value
   swap; anchoring at the whole path means the public row (no cookie) still has
   a point, so its refusal is "nothing to strip", not "no point".
2. **Public FP ⇒ `NotApplicable`** via "no credential header to strip" (the
   public row carries no session cookie). This is the only *deterministic*
   signal for a pure replay: a broken owner-only page and a public page both
   answer identically to anon, so a cookie-carrying public page is an accepted
   tentative FP (verify text), not a quiet case. Design §2's "identical answer"
   wording is the same idea read from the row's credentials.
3. **"please log in" (200, not the owner body) and "dynamic" stay quiet** via
   the `body_similarity` dimension and the owner page's 403 for anon
   respectively — not a new matcher.
4. **GET/HEAD only**: a non-safe method row ends `NotApplicable`, 0 probes
   (expressed as `[check.when] method = ["GET","HEAD"]`; "refused as intrusive"
   is the same gate). Enforced per row before any send.
5. **`none` sends no secret** (QA-2854): the baseline is the chosen row's
   stored owner answer, **not** a re-sent authenticated request, so no probe
   ever carries the cookie. The test asserts the cookie is absent from the
   fixture request log, the issue book, the task book and the issue fields.
   This pins the baseline mechanism: phase 3 must not re-send credentials.
6. **Dedup by path template** reuses the existing `IssueBook`/`path_template`
   (SC1.a); `/account/1042` and `/account/7` fold into one issue.
7. The **batch** (`scan_rows`, N `scan_quick` requests, one task per row) is an
   engine/handle surface tested in the TUI pass; core tests here pin the
   single-row replay detection, the enum/spec stub, the method gate, the dedup
   key and the secret guard. The "notices" sweep is likewise the TUI pass.

## hexe-core — `crates/hexe-core/tests/scanner_gt/sc8_authz.rs`

`cargo test -p hexe-core --test scanner_gt sc8_authz`: QA-2840..QA-2854
(15 tests). Expected: **2 pass (stubs), 13 fail** — each failure is
`unimplemented: [check.identity] does not load: unknown field \`identity\``
(the behavioural and load tests all load the check first), or `no issue` once
the key loads but the strip is unbuilt. No harness error.

| QA | Test | Area | Fails today because |
|---|---|---|---|
| QA-2840 | `identity_enum_parses_none_and_defers_row_and_cred` | stub | **passes (pin)** |
| QA-2841 | `scanspec_defaults_to_the_none_identity` | stub | **passes (pin)** |
| QA-2842 | `authz_check_loads_with_identity_none` | load | unknown field `identity` |
| QA-2843 | `tp_anonymous_replay_gets_owner_body_fires` | TP | unknown field `identity` → no issue |
| QA-2844 | `safe_twin_anonymous_gets_403_is_quiet` | safe twin | unknown field `identity` |
| QA-2845 | `public_row_without_credentials_is_not_applicable` | FP public | unknown field `identity` |
| QA-2846 | `dynamic_safe_page_stays_quiet` | FP dynamic | unknown field `identity` |
| QA-2847 | `please_login_200_is_not_the_owner_body_quiet` | FP please-login | unknown field `identity` |
| QA-2848 | `fn_variant_json_api_body_fires` | FN json | unknown field `identity` |
| QA-2849 | `fn_variant_path_param_id_fires` | FN path-param | unknown field `identity` |
| QA-2850 | `get_head_only_a_post_row_is_refused` | method | unknown field `identity` |
| QA-2851 | `t6_out_of_scope_sends_nothing` | T6 scope | unknown field `identity` |
| QA-2852 | `budget_never_exceeds_the_attempts` | budget | unknown field `identity` |
| QA-2853 | `dedup_collapses_the_path_template` | dedup | `path_template` pins pass; the two-row fold fails at load |
| QA-2854 | `secret_sweep_auth_cookie_absent_from_artifacts` | secret sweep | asserts the issue fires first → `no issue` |

Mutations (temp worktree, own target, `-p hexe-core --test sc8_hints`, deleted
after): **9/9 killed** — hint key dropped, hinted last, severity before hint,
unstable sort, no cap, cap + 4, name hint OR instead of AND, empty table
accepted, passive hints accepted.

Gate: fmt, clippy `--workspace --all-targets -D warnings`, check-names clean;
capture-ui 356 unchanged; workspace 10526 passed / 1 failed / 54 ignored — the
one failure, `tutorial_app::tests::snapshots_at_160x45` (detail pane not yet
loaded), passes on rerun alone: a timing flake under workspace load, not SC8.

## SC8.b deferred (owed, 2026-12-12)

The SC8.b implementation is **deferred and owed**: the build was stopped by the
automated safety check during read-in, twice for this identity-replay family.
The coordinator will not reword to evade it. The 15 tests stay in the tree; the
13 behavioural ones are `#[ignore]`d (reason: "deferred: authorization
differential (SC8.b) not built — build halted by the automated safety check;
owed per plan"), the 2 stubs (QA-2840 enum, QA-2841 `ScanSpec.identity`) stay
active and green.

**Harness gap a future attempt must close.** The fixture `InsertionTarget` has
no response field, so there is **no stored owner answer** to pin the
`none`-identity verdicts to:

- QA-2843 (TP: anon gets the owner body ⇒ fire) and QA-2847 (FP: a 200 "please
  log in" page that is *not* the owner body ⇒ quiet) cannot be told apart
  without the owner's authenticated response to diff against.
- QA-2844 (safe twin: anon gets 403 ⇒ quiet) needs the owner baseline the
  harness never supplies.

A future attempt must **seed a stored owner response** — a response field on
`InsertionTarget`, or a pre-inserted history row the runner reads as the
baseline (which also satisfies "none sends no secret": the baseline is read,
not re-sent) — or else change QA-2854's sweep accordingly.

# SC8.c baseline — stored-input tracer, tests first (2026-12-12)

Ground-truth tests only (Phase 2). The tracer plants a unique benign marker —
a scan-owned `Canary` token wrapped in verdict-bearing context bytes
(`<hexeTRACE:cnry_…>`) — during a scan; if the marker later **surfaces** in any
recorded transaction, an issue is raised naming the plant and the surfacing as
evidence, marked late (as SC3). No working payloads; the surfacings in the
tests are synthetic recorded transactions judged on a fixed test clock, so
nothing leaves the process.

## Stubs (compile only; wired in Phase 3)

- `canary::Canary.owner: Option<ScanId>` + `Canary::scan_owned(id, owner)` +
  `Canary::is_scan_owned()` — a scan-owned canary (raw form only).
- `canary::CanaryEngine::add_canaries(Vec<Canary>)` (batch, one rebuild) —
  **does not evict** yet (cap test fails).
- `canary::CanaryEngine::tab_canaries()` — returns **every** canary today
  (tab-hide / tab-count tests fail).
- `canary::MAX_SCAN_OWNED_CANARIES = 512`.
- `scanner::Check::uses_canary()` — recognises `{{canary}}` in the check source
  (real helper; the recognition test passes).
- `scanner::tracer::{StoredInputTracer, TracerPlant, Surfacing, PersistedPlant}`
  — a `late.rs`-style watch. `from_check`/`rebuilt`/`persisted` are wired;
  `judge(&Surfacing)` is a **stub returning `None`** (every "must fire" test
  fails with `no issue`).

## hexe-core — `crates/hexe-core/tests/scanner_gt/sc8_tracer.rs`

| QA | test | area | Phase-2 result / reason |
|---|---|---|---|
| QA-2860 | `canary_var_is_recognised` | stub/parse | pass (`{{canary}}` recognised, ≠ `{{nonce}}`) |
| QA-2877 | `tracer_check_is_intrusive` | stub/parse | pass (`class = "intrusive"`) |
| QA-2861 | `scan_owned_canary_is_not_saved` | save skip | **fail**: scan-owned still written to `canary.toml` |
| QA-2862 | `scan_owned_canary_hidden_from_tab` | tab hide | **fail**: `tab_canaries` includes scan-owned |
| QA-2863 | `tab_count_unchanged_by_scan_owned` | tab count | **fail**: count changes |
| QA-2864 | `tp_raw_surfacing_on_second_url_is_a_late_issue` | TP | **fail**: `no issue` (automaton finds the hit; judge is stub) |
| QA-2865 | `safe_twin_entity_encoded_surfacing_is_info` | safe twin | **fail**: `no issue` (expected info) |
| QA-2866 | `fp_echo_in_plants_own_response_is_quiet` | FP | pass (quiet guard; same txn as plant) |
| QA-2867 | `fp_marker_only_in_a_later_request_is_quiet` | FP | pass (quiet guard; side = request) |
| QA-2868 | `fp_dynamic_page_without_the_marker_is_quiet` | FP | pass (no marker, 0 hits) |
| QA-2869 | `fn_surfacing_nested_in_json_fires` | FN | **fail**: `no issue` |
| QA-2870 | `fn_surfacing_in_a_cookie_fires` | FN | **fail**: `no issue` |
| QA-2871 | `fn_surfacing_in_a_scanner_row_fires` | FN | **fail**: `no issue` |
| QA-2872 | `t5_dedup_same_surfacing_counts_once` | T5 dedup | **fail**: asserts the issue fires first → `no issue` |
| QA-2873 | `t6_out_of_scope_surfacing_is_not_judged` | T6 scope | pass (quiet guard; `in_scope = false`) |
| QA-2874 | `t9_huge_surfacing_is_bounded` | T9 | pass (64 MiB, linear, no panic) |
| QA-2875 | `watch_survives_save_reload` | reload | **fail**: plants round-trip; rebuilt judge is stub → `no issue` |
| QA-2876 | `scan_owned_cap_evicts_oldest` | 512 cap | **fail**: 513 kept, no eviction |

"Must be quiet" guards (QA-2866/2867/2868/2873/2874) pass vacuously against the
`None`-returning stub and become meaningful once `judge` is built; the "must
fire" and stub-behaviour cases are the red set.

## Defaults chosen (settled in these tests; implementer may revisit with QA)

- **Marker shape:** `<hexeTRACE:{{canary}}>` — the base62 `cnry_` token is
  byte-identical raw vs entity-encoded, so the verdict comes from the
  surrounding `<…>`: a raw surfacing grades at the check's severity (medium), an
  entity-encoded one (`&lt;…&gt;`) at **info** only (output is encoded).
- **Side:** only a **response** surfacing fires; a marker only in a later
  *request* is quiet (a stored finding is about output).
- **Own response:** a surfacing in the plant's **own** transaction (same txn
  id) is an in-band reflection, not stored → quiet.
- **Late:** a surfacing fires a **late** issue (`Issue::is_late`), as SC3; the
  test clock stamps the surfacing 20 min after the plant.
- **Evidence:** the issue names **both** the plant txn and the surfacing txn
  (`hit.txns`), mirroring `single = degenerate sequence`.
- **Scope:** only in-scope rows are judged (`Surfacing.in_scope`).
- **Surface:** every surface's rows are watched (proxy *and* scanner rows fire).
- **Persistence:** plants persist in the task-book entry as `PersistedPlant`
  (canary id, raw+transformed payload, txn, plant time — never live bytes); the
  watch is rebuilt on project open (`StoredInputTracer::rebuilt`). Scan-owned
  canaries are **not** written to `canary.toml`.
- **Cap:** at most `MAX_SCAN_OWNED_CANARIES = 512` scan-owned canaries; the
  oldest is evicted past the cap.
- **Class:** intrusive (stores data on the target); off by default, always
  refused to the Apprentice (enforced elsewhere).
- **Listen window:** project lifetime (the design's recommended default), not
  `MAX_LISTEN`.
