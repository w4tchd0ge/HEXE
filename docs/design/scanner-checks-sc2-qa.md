# Scanner checks — SC2 Phase 4 QA

QA review of the SC2 implementation (`33b383c1..6aa5b338`; part 1 engine and 29 checks,
part 2 UI `57747930`, `536d500a`, `4532cede`, `e81857af`, `9aff4d6f`) on
`feat/scanner-checks`, independent of the implementer. Plan
`docs/design/scanner-checks-plan.md` §2, §5, §15–§18; UX spec `docs/ux/scanner-issues.md`;
baseline `docs/design/scanner-checks-sc2-baseline.md`.

**Verdict: back to the implementer.** Three majors (QA-2611 encoded bodies, QA-2612 re-sweep
inflates ×N, QA-2615 the list merges book keys), four minors/trivia (QA-2613, 2614, 2616,
2617). The failing tests are committed and named in each issue.

## 1. Audit of the implementer's test and snapshot edits

- **`lifecycle_pins`, `lens_data_pins`, `applies_matches_the_docs`: not edited.**
  `git diff 33b383c1^..6aa5b338` touches none of the three tests. The implementer designed
  around them instead (QA-2610 items 5 and 6: Scanner kept hookless, `[scanner]` rows kept
  `Restart`). That is a placement call; UX's must-fix 1 (the "on restart" copy is false) owns
  it, not a test violation.
- **Snapshots (35 re-accepted): all accepted as the intended SC2 effect.**
  - `scanner__tests__*` (6) and `q5_tests__*` (6, through `4532cede` then back in
    `9aff4d6f`): the new Issues row model (`sev conf s × check`, the `A`/`P` chip, `·` for ×1),
    `Issues (N) · source: all` title, and the §5 empty states replacing "No issues yet /
    Matched checks show here". In `9aff4d6f` the q5 form snapshots drop the lens
    `source: all` chip again (no issues on screen; chip only with issues) — consistent.
  - `shell__context_ui_tests__{ctx_scanner,jobs_scans_*}`, `shell__ui_tests__lens_scanner_*`,
    `ui__tests__tool_scanner_80x24`: the same row/title/empty-state change plus the lens chip
    and, at 160 wide, the `passive 0 · active 1` badge (QA-2610 item 4, accepted by UX).
  - `q8_practice_*` (12): `of 9` → `of 10` and the new "Find a passive issue in the demo shop"
    row. `q8_settings_tutorial_200x60*` (4): the new `[x] Passive issue` tip row. Both are the
    spec's tutorial checklist items.
  - Nothing else moved in those frames (checked line by line: no unrelated text, colour or
    layout change).
- **The three new SC2 snapshots** (`sc2_issues_80x24`, `sc2_issues_lens_120x40`, `200x60`)
  stay **pending for UX** (`.snap.new`, unaccepted; 200x60 not yet produced). Their two tests
  fail until UX accepts; that is expected, not a regression.

## 2. QA-2609 rulings (commit `b10b5992`)

1. **`a_click_on_stop_cancels_the_sweep` — test fixed, driver unchanged.** The driver records
   key-dispatched actions only by design (`App::actions` doc: "dispatched from keys");
   `app::process_event` resolves a click internally and returns nothing, so recording clicks
   needs a production seam, out of QA's remit. The test now asserts what the click must do:
   `[ Stop ]` carries `HitTarget::Button(scanner.passive_sweep_cancel)`, and after the click
   the sweep line and `[ Stop ]` are gone and a toast shows.
2. **`the_filter_hides_rows_and_the_title_counts_them` — test fixed.** §3: the filter hides
   issue rows only. The assertion is scoped to the Issues pane (cut at its title's border
   column) and the test now also asserts the Scan tasks pane still names its task (a view,
   never a delete).
3. **`the_shipped_data_parses` — count pins replaced.** Every `Moment` has exactly one tip
   (an exhaustive match makes a new moment fail to compile until listed), tip and practice ids
   are unique, every practice task has task/hint/anchor, and every promised task id (Q8's
   seven, `tag-host`, `recipe-dark`, `passive-issue`) is present.

## 3. Adversarial cases (written before reading the passive check code)

`crates/hexe-core/tests/scanner_gt/checks/passive/adversarial.rs` (32 catalogued `adv_*`
fixtures, listed in each check's `passive_tests!` block, scored) and
`crates/hexe-core/tests/scanner_gt/passive_adv.rs` (engine cases).

| Area | Cases | Result |
|---|---|---|
| Header names elsewhere | HSTS/CSP name in another header's value or the body; duplicate HSTS | ✓ |
| CSP | `unsafe-inline` in style-src only; weak policy only in `-Report-Only` | ✓ |
| Banners | `shopd/2.4`; version only in body; version-shaped unrelated headers; 2,000 headers | ✓ |
| Cookies | flags spelled in value/path; `Expires` comma; third Set-Cookie; `Domain=SHOP.TEST`; prefix in value; `public, no-store` | ✓ |
| CORS | `evilshop.test`, `shop.test.evil.example` reflected (+`Vary`); fixed ACAO without Origin; `*`+creds+`Vary` | ✓ |
| Addresses | `110.0.0.15`, `172.32.0.1` quiet; `172.31.255.1` fires; request-side `X-Forwarded-For` | ✓ |
| Chunk split | SQL error across chunks; PEM marker across chunks | ✗ QA-2611 |
| gzip | PEM in a gzip body | ✗ QA-2611 |
| JWT | ~16 KB JWT (fires); bad base64 `eyJ…`; no-dot `state=eyJ…`; 270 KB JWT bounded | ✓ |
| Secrets in URLs | `tokenizer=`/`passwordless=`; `/forgot-password?email=`; Basic as body text | ✓ |
| Raw bytes | invalid UTF-8 in headers/body/request line; corrupt gzip; 64 MiB gzip bomb; obs-fold and comma-folded Set-Cookie; 20k headers; 5k cookies | ✓ no panic, bounded |
| Scope | out of scope, then added; shop.test removed: next row follows the scope, sweep too | ✓ |
| Sweep | cancelled from its progress callback, rerun = one full sweep; pre-cancelled reads nothing | ✓ |
| Sweep ×N | 50 live rows then a sweep (and engine off→on) | ✗ QA-2612 |
| IssueBook | exactly 10,000; repeat at cap is an occurrence; 10,001st drops only the oldest; full book round-trips | ✓ |
| Engine | start config `passive = false` judges no row, off→on tells the UI and sweeps; start `trusted_origins` apply to the first row | ✓ (`engine/passive_tests.rs`) |
| UI | two book keys of one check on one host → two rows | ✗ QA-2615 |

## 4. Mutation sanity

Hand mutants (`target/qa-mut/mut.py`: exact-string replace, build, run, restore), each
against `scanner_gt -- passive` (core) or the filtered `hexe-tui` suite. "Killed by" names
the test that caught it; ⊕ = killed only by a test QA added in this phase.

| Mutant | Result | Killed by / note |
|---|---|---|
| runner: out-of-scope rows read | killed | `out_of_scope_history_rows_are_ignored`, plugin scope |
| runner: Scanner/Ritual rows read | killed ⊕ | `scanner_and_ritual_probe_rows_are_not_judged` (sweep path; the live path has a second, redundant filter) |
| runner: re-sweep guard removed | survived | the guard is ineffective anyway (QA-2612) |
| sweep: cancel ignored | killed ⊕ | `a_sweep_cancelled_part_way_then_rerun…` |
| sweep: progress never reported | killed ⊕ | same |
| body copy cap (`cut`) removed | survived | equivalent for detection (each check caps its own read); memory-only |
| TOML `missing` inverted | killed | 22 fixtures |
| TOML `in = request` reads the response | killed | `trap_docs_page`, `trap_api_path`, engine grammar |
| TOML `header` scope ignored | killed | 12 fixtures |
| TOML `when.scheme` ignored | killed | `hsts trap_plain_http`, engine grammar |
| dedup: host dropped from the key | killed ⊕ | rotation, scope change, sweep tests |
| dedup: every check per path | killed ⊕ | `per_host_checks_ignore_the_path…` |
| book: rotate at `>` not `>=` | killed ⊕ | `the_issue_book_rotates_at_exactly_max_entries` |
| book: rotation drops the newest | killed ⊕ | same |
| book: write cap removed | killed | `an_oversized_issue_book_is_capped_on_write…` |
| cookie-flags: Secure not checked | killed ⊕ | `adv_var_only_secure_missing` |
| cookie-flags: entropy rule | killed | `var_non_session_entropy` |
| cookie-prefix: `__Host-` path | killed | `var_host_path` |
| cors: ACAC value ignored | killed | `wildcard trap_credentials_false` (+ ⊕ reflected `adv_trap_credentials_false`) |
| cors: same-site ignored | killed | `trap_same_site` |
| cacheable: `no-store` ignored | killed ⊕ | `adv_trap_public_no_store` |
| csp-weak: `restricting == 0` dropped | survived | equivalent (a weak source implies a restricting policy) |
| redirect: other host accepted | killed | `var_redirect_https_other_host` |
| secret: entropy floor removed | killed | `trap_placeholder` |
| password-in-get: empty value | killed | `trap_empty_value` |
| reflection-inventory: min length | killed | `trap_short_value` |
| csrf: token ignored | killed | 4 traps |
| jwt: lifetime line at 15 days / `>=` | killed ⊕ | `adv_trap_lifetime_exactly_30_days` |
| basic-auth: scheme ignored | killed | `twin` |
| internal-address: own address | killed | `trap_own_address` |

TUI mutants (`cargo test -p hexe-tui --bin hexe`, filtered):

| Mutant | Result | Killed by / note |
|---|---|---|
| filter: `passive` keeps active rows | killed | 5 `sc2_tests` |
| filter: `active` keeps passive rows | killed ⊕ | `the_active_filter_hides_passive_rows` |
| passive row key ignores the origin | killed ⊕ | `passive_issues_of_two_origins_are_two_rows` |
| kept-occurrence cap (20) removed | killed ⊕ | `a_busy_passive_row_keeps_twenty_occurrences…` |
| tutorial hold-back ignored | killed | `last_fix_tests::the_scan_step…` |
| rows not sorted by severity | killed | `rows_sort_by_severity_then_confidence` |
| engine: start config not applied before the observer | killed ⊕ | `engine::passive_tests` (both start-config tests) |
| engine: no sweep on off→on | killed ⊕ | `passive_off_in_the_start_config_judges_no_row` |
| engine: passive off still observes | killed ⊕ | same |
| dispatcher ignores the passive gate | killed | `a_row_the_passive_runner_takes_is_not_checked_twice` |
| engine never fills the passive gate | **survived** | no end-to-end test (a plugin passive check through the real proxy): the dispatcher test stubs the gate. Follow-up, not filed as a defect. |

Survivors overall: 4 (re-sweep guard — ineffective, QA-2612; body copy cap and csp
`restricting` — equivalent; the engine gate wiring — test gap above).

## 5. Scorecard and demo shop

Scorecard regenerated (`HEXE_SCORECARD_WRITE=1`), committed with this doc. Passive section:
`passive` **all: 112 TP · 0 FP · 103 TN · 3 FN** (477 fixtures catalogued). The 3 FN are QA's `adv_var_chunk_split`, `adv_var_pem_chunk_split` (QA-2611) and `adv_var_sample_rate_nearby` (QA-2613).

Demo shop (`demo_shop::sc2_demo_shop_recorded_session`: the recorded twenty-request session
through `PassiveRunner::builtin()`, scope `127.0.0.1`, a second copy of every row aimed at a
counting listener → **0 connections**):

| Entry | Verdict |
|---|---|
| `version-banner` `Server: shopd/2.4` ×20 | TP (expected) |
| `error-text-in-traffic` `/api/v1/export` `Traceback (most recent call last)` | TP (expected, the planted export trace) |
| `reflection-inventory` `/search` `q` (`%3Cscript%3E`) | TP lead (the planted unescaped `q`) |
| `referrer-policy-missing` ×8 | TP (the shop sends none) |
| `cookie-flags` `prefs` (low, 0.45) | **FP** — QA-2616 (base64 JSON preference) |

No FN against the plan's expectation. Not booked and correct: HSTS (plain HTTP), CSP/framing
(the shop sends `Content-Security-Policy`), CSRF (the shop's forms carry a `csrf` field).

## 6. Flakiness and the gate

Build env `CARGO_INCREMENTAL=0 CARGO_BUILD_JOBS=1` (one cargo at a time; two OOM kills
during mutant builds, `signal: 9`, were rerun).

- `scanner_gt` 5×: 717 passed / 6 failed every run, the same six deterministic QA cases
  (QA-2611 ×3, QA-2612, QA-2613, QA-2614). No flake.
- `cargo fmt --all -- --check`: clean. `cargo clippy --workspace --all-targets -- -D warnings`:
  clean.
- `cargo test --workspace --no-fail-fast` (run alone, completed — the implementer's run had
  been OOM-killed): every suite green except `scanner_gt` (the six above) and `hexe-tui`
  (4404 passed, 4 failed: `switching_passive_off_and_on…` QA-2612,
  `two_book_keys_of_one_check…` QA-2615, and the two pending UX snapshots
  `snapshot_issues_classic_80x24` / `…lens_120x40_and_200x60`). QA-2607/2608 did not recur.
  **Gate red only on QA's committed defect tests and the UX-pending snapshots.**

## 8. Fix-round re-test (48d19836..8e6b81de)

**Issues.** QA-2611, 2614, 2615, 2616, 2617 resolved. QA-2612 and QA-2613 partly:
the reload case (QA-2618, major: a reloaded entry only knows the rows its kept
evidence names, so a re-sweep after reopening goes ×50 → ×99) and the snake_case
label (QA-2619, minor: `traces_sample_rate` still silences a key) stay open, each
pinned by a failing test. UX-review tests (8383a4a6) all pass except the four
UX-pending snapshot tests; added `under_the_lens_the_filter_is_said_once_with_any_rows`
(the rule no longer says the filter under the lens, so the chip must, also for a
passive-only book).

**Mutation sanity on the new code** (`target/qa-mut/r3.sh`, `r4.sh`):

| Mutant | Result | Killed by |
|---|---|---|
| passive checks read the raw response (no decoded view) | killed | `adv_var_chunk_split`, `adv_var_pem_chunk_split`, `a_gzip_encoded_body_is_read_decoded` |
| response spans not mapped back to raw | killed (after new test) | `a_hit_in_a_chunked_body_names_the_raw_bytes` |
| `record_row` ignores the row memory | killed | `a_sweep_after_live_traffic_does_not_count_rows_twice` |
| row set never merges (no 64-range cap) | killed | `dedup::tests::a_row_set_is_exact_until_its_cap_then_merges_gaps` |
| cap merges the widest gap, not the closest | survived | precision only (a merged gap reads as counted either way); accepted |
| reloaded entry knows no rows | masked | QA-2618's test already fails on the real code; it guards this once fixed |
| no per-row key cap | killed | `one_response_with_5000_session_cookies_cannot_flood_the_book` |
| one key cap shared by all checks | killed (after new test) | `the_per_row_key_cap_is_per_check` |
| label word: any front | killed (after new test) | `adv_var_resample_nearby` |
| label word: any end | killed (after new test) | `adv_var_sampler_nearby` |
| passive `RowKey` without the book key | killed | `two_book_keys_of_one_check_and_host_are_two_rows` |
| engine never fills the passive gate | killed | `a_proxied_in_scope_row_runs_plugin_passive_checks_once` |

**Snapshots re-accepted outside the SC2 set**, audited: `scanner_results_80x24/90x24`,
`scanner_marked_120x40` (check name dropped whole, `source:` kept: correct per should-fix 2/3);
`jobs_scans_80x24/160x45`, `lens_scanner_80x24` (the rule loses `source: all`, the context
chip says it once; with no issue there is no chip by design); `tutorial_last_*` (one more
row, `palette issue source`: `scanner.source_next` has no default chord, so the card shows
`palette`; layout fits at 80x24 and 160x45; the wording is for UX).

**Stability and demo shop.** scanner_gt 5×: 727 pass, the same 2 intended failures every
run. Demo shop recorded session: 8 entries, all true leads, `prefs` no longer booked
(QA-2616), loopback only.
