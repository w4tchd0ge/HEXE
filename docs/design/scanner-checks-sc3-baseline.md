# SC3 baseline — out-of-band checks, tests first (2026-12-06)

Phase 2 of milestone SC3 (plan `docs/design/scanner-checks-plan.md` §3 SC3, §6). Every case
below was run once against the SC3 compile stubs (all inert) before any production logic.
The scorecard is `docs/design/scanner-scorecard.md` (section "Out-of-band checks (SC3)").

Run: `cargo test -p hexe-core --test scanner_gt` → **745 passed, 116 failed** at first; after plan §20 **744 passed, 117 failed** (the extra one is `oob-interaction/var_dns_only`, grade). Every failure
is an SC3 case; every SC0–SC2 case still passes. Accepted failure reasons only: `unknown
check` (111 fixture and standard tests, the shape tests and `every_sc3_check_is_a_builtin`),
`unknown check: no built-in profile oast` (1), and `no issue: … left no late watch` (1).
No case fails with `HARNESS ERROR`.

## How the SC3 harness works

- `tests/scanner_gt/checks/sc3.rs` holds the fixtures. The Oracle mock is
  `MemoryBackend::simulate` (domain `oast.test`). It fires only when the value **at the
  point** carries a minted label (`fetch_from(src)`), so a label that reaches the app
  elsewhere does not count. Every check's wait is patched to 1 s with the wildcard patch
  `ANY_OAST_WAIT` (`oast_wait_secs = *`, which matches any shipped wait).
- New mock modes (`server.rs`): `Prefetch` is a DNS-only hit on the right label stamped
  120 s before the probe, so the time order rules it out (the runner's skew is 30 s).
  `Outage` calls `MemoryBackend::set_outage` when the probe arrives, then records the
  dns and http hits, which no poll can fetch.
- New evidence kinds (`fixture.rs`): `OastKinds(&[kind])` requires the issue's
  interactions to include each kind (smtp, dns-only, http-only). `SpanAndOast(needle)`
  requires a response span **and** an interaction on one issue (`canary-oracle` both).
- `Run` now carries `late: Option<LateWatch>` from `ScanRunner::run_watched`, plus the
  run's Oracle client and backend, so late interactions can be fetched or crafted.
- `assert::sends_nothing` checks the expectation plus 0 probes and 0 app requests. It covers
  Oracle off and the value-shape precondition.
- Budgets (T7, `fixture::budget`) come from plan §6: external 8, blind 20, rendered 4,
  mail 4, canary 2.

## Work list for the implementer

### 1. Checks (`sc3.rs`): every fixture and standard test fails `unknown check`

| Check | Runnable fixtures (all fail: unknown check) | N/A | Extra tests |
|---|---|---|---|
| `external-interaction` | `tp` (medium·certain, http kind), `twin` (inconclusive), `trap_not_url_like` (n/a), `trap_other_payload_id`, `trap_stale_label`, `trap_prefetch_before_probe`, `trap_oracle_down`, `trap_oracle_off` (all inconclusive), `var_dns_only` (**low**·certain), `var_http_only` (medium·certain), `var_referer`, `var_scheme_less_host`, `var_host_header`, `var_forwarded_host`, `var_nested_json`, `var_header`, `var_cookie` | — | `not_url_like_sends_nothing`, `oracle_off_sends_nothing` |
| `blind-injection-oast` | `tp` (callback: high·certain), `trap_delay_only` (inconclusive, §20.1), `tp_error_text` (signature: high·tentative, span), `twin`, `trap_jitter`, `trap_quoted_error`, the 5 common traps (all inconclusive), `var_dns_only`, `var_http_only`, `var_nested_json`, `var_header`, `var_cookie` | — | `oracle_off_sends_nothing` |
| `rendered-fetch` | `tp` (in-window: medium·certain), `twin`, `trap_late_in_run` (the run is inconclusive), the 5 common traps, `var_dns_only`, `var_http_only`, `var_nested_json`, `var_header`, `var_cookie` | — | `oracle_off_sends_nothing` |
| `mail-interaction` | `tp` (smtp: low·certain, smtp kind), `twin`, `trap_dns_mx_only` (**fires** low·tentative, "address resolved, no mail"), `trap_not_email_like` (n/a), `var_dns_and_smtp` (low·certain), the 5 common traps, `var_nested_json`, `var_header`, `var_cookie` | `var_http_only` (an http fetch is not mail) | `not_email_like_sends_nothing`, `oracle_off_sends_nothing` |
| `canary-oracle` | `tp` (callback), `tp_reflect` (span on the label), `tp_both` (**one** issue with span + interaction), all info·firm; `twin`, the 5 common traps; `var_dns_only`, `var_http_only`, `var_nested_json` (reflect), `var_header` (callback), `var_cookie` (reflect) | `trap_encoded` (a DNS label is unchanged by escaping, as D1) | `oracle_off_sends_nothing` |

The 5 common traps are `trap_other_payload_id`, `trap_stale_label`,
`trap_prefetch_before_probe`, `trap_oracle_down` and `trap_oracle_off`. Each check also runs
`standard_tests!`: T5 dedup, T6 scope, T9 cancel, huge body and endless body. All of them
fail `unknown check` (24 + 22 + 19 + 20 + 20 tests). The T7 budget and T6 egress bars run on
every fixture.

What the checks must ship, as the tests read it:
- A value-shape `[check.when] value` on `external-interaction` (URL, or a scheme-less host
  such as `cdn.shop.test`/`shop.test`; `hello` is refused) and on `mail-interaction`
  (`alice@shop.test` passes; `alice` is refused).
- Contexts that offer `external-interaction` at `param.value`, `body.json.value`,
  `header.value:custom`, `cookie.value`, `header.Referer`, `X-Forwarded-Host` and
  `header:Host`. The other checks need the value contexts plus `header.value:custom` and
  `cookie.value`.
- `mail-interaction` uses `callback` with the `smtp` channel. It also needs a DNS member capped
  below 0.6.
- `external-interaction` is low on dns and raised to medium on http.
- `canary-oracle`: `any(reflect, callback)` on one token (`{{oast.host}}`), so that both
  results give one issue.

### 2. Engine (`sc3_engine.rs`)

| Test | Status | Reason |
|---|---|---|
| `rendered_fetch_late_callback_gives_a_late_issue` | fails | unknown check (then: run inconclusive → `run.late` is Some → the real callback 2.5 s later, fetched from the Oracle, judges to an issue with `is_late()`, medium·certain, interactions, the run's probe txn) |
| `rendered_fetch_virtual_callback_30s_after_the_scan` | fails | unknown check (then the same with a crafted hit stamped +30 s) |
| `late_watch_ignores_other_ids_and_stale_hits` | fails | unknown check (then a hit for another payload id and one an hour old judge to `None`) |
| `oob_interaction_late_callback_gives_a_late_issue` | fails | **no issue: the inconclusive out-of-band run left no late watch** (the rule applies to the shipped check too) |
| `an_in_window_issue_is_not_late` | fails | unknown check |
| `a_late_issue_reopens_its_task` | fails | unknown check (then `TaskBook::record_late` → true, state `Matched`, 1 issue, worst medium, journalled) |
| `a_late_hit_for_a_deleted_task_is_dropped` | fails | unknown check (then `record_late` on a cleared task → false, nothing comes back, no panic) |
| `sc3_checks_are_classed_as_the_plan_says` | fails | unknown check (then every SC3 check `uses_oast` + `has_callback`; intrusive = `rendered-fetch`, `mail-interaction` only) |
| `sc3_detect_members_are_as_the_plan_says` | fails | unknown check (blind: signature + time + callback; canary: reflect + callback) |
| `the_oast_profile_is_offered_with_a_backend` | fails | unknown check: no built-in profile `oast` (then: offered beside every other profile; runs `oob-interaction`, `external-interaction`, `canary-oracle`; nothing intrusive, nothing time-based) |
| `no_oast_profile_without_a_backend` | **passes already** | must keep passing |
| `a_callback_member_may_listen_on_smtp` | **passes already** | the `smtp` channel already parses (`OobChannel::Smtp`) |
| `a_dns_http_check_ignores_an_smtp_only_hit` | **passes already** | `oob-interaction` stays inconclusive on an smtp-only hit |
| `catalogue::every_sc3_check_is_a_builtin` | fails | unknown check (all five) |

## Compile stubs (all inert, marked `SC3 stub: implemented by implementation-engineer`)

- `hexe_core::scanner::late` (re-exports `LateWatch`): `LateWatch { check_id(),
  payload_ids(), judge(&[Interaction]) -> Option<Issue> }`,
  `ScanRunner::run_watched(..) -> Result<(RunReport, Option<LateWatch>), ScanError>`
  (today: `run` + `None`), `Issue::is_late()` (today `false`), `TaskBook::record_late(id,
  issue, now_ms) -> bool` (today `false`).
- `scanner::profile::offered_builtin_profiles(oast_backend: bool)` (today: every built-in
  profile, whatever the flag).
- The names are suggestions; the implementer may rename them along with the tests.

## Open questions for the coordinator

1. **`blind-injection-oast` vs R4.** It has a `time` member, so the existing
   `builtin_profiles_run_no_time_based_check` and my `oast` test keep it out of the enabled
   `oast` profile. The options are: keep it disabled in `oast`, or split the time member out.
2. **"One check per family".** Plan §6 says `blind-injection-oast` is a family, "one check per
   family as `time-delay`". The tests treat it as **one** check id. Per-family ids
   (`blind-injection-oast-sql`, …) would need their own fixtures.
3. **`external-interaction` dns-only grade.** The plan says "low (dns), certain". The tests
   follow it (low·certain), but `oob-interaction` grades dns-only **firm**. Is that intended?
4. **`mail-interaction` DNS-MX trap fires.** Plan §6 makes it a tentative lead. The tests
   expect an issue (low·tentative), not quiet.
5. **Engine and UI side of late hits.** Polling after the run, a `late` chip in the Issues list,
   and the IssueBook are out of these core tests. Do they need a UX review and tutorial
   checklist in SC3?

## Plan §20 decisions applied (2026-12-06)

- **§20.1:** `blind-injection-oast/tp_delay` became `trap_delay_only` (expected inconclusive).
  The check loses its time member, so a delay alone is not its evidence; `time-delay` covers
  delays. `sc3_detect_members_are_as_the_plan_says` now wants signature + callback **and no
  time member**. `the_oast_profile_is_offered_with_a_backend` now also wants
  `blind-injection-oast` enabled in `oast`.
- **§20.3:** `external-interaction/var_dns_only` changes from low·certain to **low·firm**.
  The shipped `oob-interaction/var_dns_only` changes from medium·firm to **low·firm**: it now
  **fails `grade: severity Medium, plan says Low`**. The implementer makes `oob-interaction`
  low and raises it to medium on http, as `external-interaction` does.
- §20.2 needs no test change. §20.4 is UX work in `docs/ux`; no test change.

## Test disputes from the SC3 implementation, decided by QA (2026-12-07)

1. **`canary-oracle` `tp_reflect`/`tp_both`/`var_nested_json`/`var_cookie`: the fixture was
   wrong.** `echo_from` used `req::html_encode`, which turns every non-alphanumeric
   character into `&#NN;`. That is the harness's "encoded" trap helper, and it turned the
   label's dots into `&#46;`. Template engines escape only `& < > " '`, which leave a DNS
   label unchanged, as the `trap_encoded` N/A note says. The echo now uses `text_escape`.
   The check is not required to match the all-characters entity form.
2. **`scanner::tests::builtin_checks_declare_class_and_verify_text`**: the plan (§6 and Q4)
   wins over the older test. Only `rendered-fetch` and `mail-interaction` are intrusive.
3. **`registry::join_filters_by_context` and the TUI
   `insertion::{dropdown_joins_checks_against_the_point_context,
   reveal_offers_the_host_header_point_and_its_check}`**: the plan (§6, `header:Host`)
   wins. Host offers `host-injection` and `external-interaction`, ordered by severity.

## Phase 4 QA additions (2026-12-07)

- 17 adversarial fixtures (`checks/sc3_adv.rs`), written before reading the code:
  - precondition edges: a version number, protocol-relative, an IP literal, `@domain`,
    `local@`, a `+tag`;
  - the Oracle down 300 ms and then recovering inside the wait (new mock mode
    `OutageBrief`);
  - duplicate hits, so one issue;
  - smtp-only hits on dns/http checks, and http-only on mail;
  - a generic 500 and the error on every response;
  - error plus callback, so one certain issue;
  - a reflection in a response header;
  - the Oracle off with a reflecting app;
  - a foreign label in the page.
- 5 late-hit engine cases: a repeated late hit counts once, a flood of 10 000 hits is
  bounded, a late hit on an unclaimed channel is dropped, a hostile interaction id is
  bounded, a late DNS-only mail hit stays tentative.
- Two cases fail and are filed: `adv_trap_version_number` (QA-2626) and
  `qa_a_repeated_late_hit_counts_once_on_its_task` (QA-2627).
- Mutation sanity: 5 of 5 mutants were killed.
  - Late judge without the time order: 2 tests fail.
  - Callback accepting any channel: 3 fail.
  - `is_late` always false: 5 fail.
  - The `oast` profile offered without a backend: 1 fails.
  - The value-shape precondition always holding: 4 fail.

### Final round (2026-12-07)

- `q8_settings_tutorial_*` (8 snapshots) re-accepted: the only change is the new `late-hit` row in Settings › Tutorial › Live tips, plus at 80×24 a one-cell padding move in the status line (`Intercept off more` → `Intercept off  more`). Nothing is clipped and every hint and key stays. Removing the tip restores the old frame exactly, so the shift comes from the added row and is not a layout regression.
- `transport_failures_end_cleanly_and_leave_the_driver_ready` (apprentice) failed once under the full workspace load. Run alone it passed 3 of 3 (0.45 s each), so it is noted as a load flake and not filed.
- QA-2628 was fixed in 987ddaa3 and QA-2629 in 53e106ff. Both are marked resolved.
