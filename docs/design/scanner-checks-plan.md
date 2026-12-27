# Scanner checks — build plan (Phase SC)

Status: **plan, awaiting the user's review** (2026-12-02). Nothing below is built by this
document. Source of truth for *what*: `docs/design/scanner-check-ideas.md` (the "ideas"
doc, written at `0452f52`). This plan is written against the code at `89ecb3d4`.

Format: the milestones follow `docs/roadmap.md` (Goal · Tasks · Closes · Touches ·
Prereqs, status after the title: ✅ DONE / 🔶 IN PROGRESS / none), and the items follow
`PROJECT_CHECKLIST.md` (`- [ ] **ID** — text. \`depends: …\``, status key
` `/`~`/`x`/`!`). Section 9 is the block to paste into `PROJECT_CHECKLIST.md` as
**Phase SC**. Each check has a spec block (section 4–8) with the fields the brief asks for.

Rule kept from the ideas doc: **no working exploit strings** in the repo. In-box checks
carry benign `hexe…` markers and non-destructive probe *shapes* — minimal syntax-breakers
(e.g. an unbalanced parenthesis, a bare separator) included, since they cannot widen, alter
or damage a query or command; strings that actually execute, write, exfiltrate or damage stay
user-supplied `@file`s. The fixtures respond to the benign shapes, so tests prove the
detection logic, not a working payload.

---

## 1. Where the code is today (recon at `89ecb3d4`)

The ideas doc is partly overtaken. Since it was written, `7ecc414b`, `17ec034f`,
`9bce9860` and `28aef67e` shipped most of Tier A, the §4.2 family and the OAST hook.

| Ideas-doc item | State | Evidence |
|---|---|---|
| E1 check files from `<config>/checks`, `<project>/checks` | built | `scanner/loader.rs:129`, `hexe-tui/src/engine/scanner.rs:621` |
| E2 point-aware join | built | `scanner/registry.rs:88,114` |
| E3 structural points | **partial** — only `header:Host` | `insertion/discover.rs:41,107`; method/path/names/append points never emitted |
| E4 `negate`, `min_matched` | built | `matcher/expr.rs:27-98` |
| E5 control kinds | built | `scanner/check.rs:244`, `runner.rs:337` |
| E6 `[check.when]` + `NotApplicable` | built | `check.rs:272`, `runner.rs:262,319` |
| E7 `@base`, `{{nonce}}`, scan-time params | **not built** (only `{{oast.*}}`) | `scanner/oast.rs:1-52` |
| E8 `source = "original"`, `payload.*` in templates | **not built** | `send/step.rs:19-26` |
| E9 paired payloads | **not built** | — |
| E10 `new_only` | built | `matcher/builtins/signature.rs:53` |
| E11 description/remediation/verify/references/class | built | `check.rs:260`, `outcome.rs:88`; `[scanner] intrusive_checks` gate |
| E12 `stop_on_first` | built | `runner.rs:452`, `outcome.rs:167` |
| L5 `rewrite.point` beyond headers | **not built** | `send/step.rs:332` (also roadmap N2) |
| L6 OAST minting (H4) | built, awaiting review | `runner.rs:376-470`, built-in `oob-interaction` |
| F1, F2, F4 | fixed | `check.rs:566` (time repeat), Host point, per-pattern weights |
| F3 plugin detectors reach the reveal | **not built** | `plugin/registry.rs:725` has no caller |
| H1 passive checks → Issues | **not built** | plugin passive output goes to the Extensions log (`engine/plugins.rs:735`) |
| H2 issue dedup | **not built** | only evidence txns are deduped (`matcher/hit.rs:166`) |
| A check can use a plugin matcher | **not built** | `check.rs:1304` accepts only the six built-in types |

**Shipped checks (20):** `reflected-input`, `reflection-context`, `header-reflection`,
`open-redirect`, `host-injection`, `oob-interaction`, `time-blind`,
`error-dialect-{sql,xml,template,stacktrace}`, `path-traversal`, `json-type-confusion`,
`cache-key-candidate`, `boundary-input`, `session-not-enforced`,
`auth-header-not-enforced`, `csrf-token-not-validated`, `origin-not-validated`,
`identifier-enumeration`. **Profiles (5):** `quick-web` (already includes
`open-redirect` and `header-reflection`, as §9 of the ideas doc asks), `reflection`,
`injection-signals`, `api-json`, `access-control`.

**Tests today:** `crates/hexe-core/tests/scanner_{check,builtin_checks,oast}.rs`. Each file
copies its own raw-tokio fixture server (`start_server(Handler)`). Every shipped check has
three fixtures (fires / quiet / quiet on per-request junk). There are no FP traps beyond
junk, no FN variants, no dedup, scope or budget assertions per check, no fake clock (time
tests really sleep), and no scorecard. OAST is mocked with
`oast::MemoryBackend::simulate`.

**Reporting:** `Verdict::{Matched(Issue), NotMatched, NotApplicable, Inconclusive}`;
`Issue { check_id, severity, confidence: f64, insertion, payload, hit: HitRecord, info,
oast }`; `Severity::{Info, Low, Medium, High, Critical}`. Throughout this plan the confidence
bands are **certain ≥ 0.9, firm 0.6–0.9, tentative < 0.6** (H1's words over the `f64`).

**Example project:** `hexe_core::demo::shop` has four planted flaws: the export stack trace,
the negative `qty`, unescaped `q` on `/search`, and the IDOR on `/api/v1/users/{id}`. The
Phase 4 "run against the example project" step uses it. The expected result is exactly
those four leads plus the passive findings the shop really has, and nothing else.

---

## 2. The acceptance bar every check is held to

Each check's "Acceptance" list in sections 4–8 names its **specific** cases. On top of
those, every check gets the standard cases below. A fixture that cannot apply to a check,
such as "in a cookie" for a check whose contexts exclude cookies, is marked **N/A** with a
one-line reason in the fixture catalogue. QA reviews every N/A.

**Active checks (T1–T9):**

- **T1 TP.** The vulnerable endpoint gives exactly one `Issue`. It carries the stated
  `check_id`, the severity, a confidence inside the stated band, and evidence: `hit.txns`
  name the probe transaction, and a `spans` entry covers the stated bytes of the response.
- **T2 TN twin.** A twin with the same route, shape and status that is not vulnerable gives
  `NotMatched`, or `NotApplicable` where a precondition says so.
- **T3 FP traps.** Each relevant trap from the common set stays quiet:
  - `encoded`: the reflection comes back HTML-entity, URL or JSON-escaped.
  - `generic-error`: the same 500 page for every input.
  - `random-500`: seeded, p = 0.3.
  - `waf-block`: a 403 "request blocked" page for any non-alphanumeric input.
  - `jitter`: seeded latency of ±150 ms.
  - `dynamic`: a timestamp, nonce and CSRF token on every response.
  - `quoted-error`: a help page that always contains error text.
- **T4 FN variants.** Each relevant variant fires:
  - `nested-json`: the point is 3 levels deep, or inside an array.
  - `header`: a custom header value.
  - `cookie`: a cookie value.
  - `encoded`: the server URL-decodes or base64-decodes the value before using it.
  - `content-type`: JSON sent as `text/plain`, a form with `charset=`, or `application/*+json`.
  - `second-order`: the effect shows on a *second* fixed URL. Only checks that claim it.
- **T5 Dedup.** Running the check twice at the same point, and once at a second point that
  maps to the same flaw, leaves one issue in the `IssueBook` (SC1.a). The second run is
  recorded on that issue as another occurrence.
- **T6 Scope.** Two listeners run, one in scope and one out. The out-of-scope listener counts
  0 requests on every fixture, including when the target redirects or calls back to it.
- **T7 Budget.** `requests_sent` ≤ the stated budget on TP, TN and every trap.
- **T8 Determinism.** Every fixture is seeded. The check's suite passes 5 runs in a row.
- **T9 Cancel and huge.** A cancelled run stops within one request. A 64 MiB response or a
  never-ending body ends `Inconclusive` or `NotMatched` within the client timeout and never
  panics.

**Passive checks (P1–P6):**

- **P1 TP.** The exchange fires with the stated evidence span.
- **P2 TN twin.** The safe twin stays quiet.
- **P3 FP traps.** The traps named per check stay quiet.
- **P4 FN variants.** The variants named per check fire. Common ones: header case, repeated
  headers, folded or whitespace variants, and the value in a second `Set-Cookie`.
- **P5 Dedup.** 50 exchanges from one host give one issue per (check, host[, item]).
- **P6 Zero egress.** The run uses **no client**: the passive runner takes no `SendEngine`.
  The fixture listener counts 0 connections.

---

## 3. Milestones (roadmap format)

### SC0 — Ground-truth harness and scorecard
- **Goal:** a deterministic local target that every check is scored against, before any new
  check code.
- **Tasks:**
  1. Write the shared test module `crates/hexe-core/tests/scanner_gt/` as one integration
     test binary, so the copied fixture servers fold into it. It provides:
     - a raw-tokio fixture server with routes, a request log, two listeners (in and out of
       scope), seeded RNG for `random-500` and `jitter`, deterministic per-route latency, and
       a byte cap;
     - the fixture catalogue
       `Fixture { id, check, case: Tp | Twin | Trap(kind) | Variant(kind), expect: Fire | Quiet | NotApplicable, request, point, route }`;
     - an OAST mock over `MemoryBackend::simulate` with "late" and "never" modes;
     - a passive driver over a temporary `HistoryStore`;
     - helpers that assert T1–T9 and P1–P6.
  2. Write the scorecard test `scanner_scorecard`. It runs every catalogued fixture and
     prints the TP/FP/TN/FN matrix. With `HEXE_SCORECARD_WRITE=1` it rewrites
     `docs/design/scanner-scorecard.md`. Its pass/fail lives in the per-check tests, so the
     scorecard stays a report.
  3. Add the minimal stubs so the tests compile:
     - `scanner::IssueBook` (dedup, SC1.a);
     - `scanner::passive::{PassiveRunner, PassiveCheck}` (SC2.a);
     - placeholder ids for checks that do not exist yet, so `builtin(id)` returns
       "unknown check".
  4. Run the suite and record which cases fail and why. Accepted reasons are "unknown check",
     "no issue" or "unexpected issue". A harness error is not accepted.
- **Closes:** the "test bar" of ideas doc §12, raised to the brief's bar.
- **Touches:** `tests/scanner_gt/`, `docs/design/scanner-scorecard.md`.
- **Prereqs:** none.

### SC1 — Harden the shipped checks, add `time-delay`, issue dedup (H2, active half)
- **Goal:** the 20 shipped checks pass the full bar. These are the cheapest and most
  valuable checks: they are already offered in the dropdown.
- **Tasks:** `IssueBook` dedup (SC1.a); one hardening pass per shipped check, with fixes
  limited to the TOML or a matcher bug the tests expose; the new Tier A `time-delay` check;
  the time-scale seam (open question Q2).
- **Closes:** ideas §3 Tier A, §4.2 (except `object-reference-neighbour`), H2 for active
  issues.
- **Touches:** `scanner/checks/*.toml`, `matcher/builtins/*`, `scanner/dedup.rs`, the Scanner
  Issues list (one row per `IssueBook` key).
- **Prereqs:** SC0.

### SC2 — Passive baseline (H1 passive half, H2 per host, §8.3 sweep)
- **Goal:** about 30 zero-request checks over observed traffic, reported as scanner Issues.
- **Tasks:**
  - SC2.a: `kind = "passive"` TOML checks.
    - `signature` gains `in = request | response`, `header = "<name>"` and `missing = true`
      (a negated header match).
    - `[check.when]` gains `scheme` and a response `media_type`.
    - A `PassiveRunner` runs on the history `InsertObserver` (beside Canary and hooks), off
      the insert task, bounded like the P0.5 hook worker.
  - SC2.b: native passive built-ins for the structured cases (cookie attributes, CORS, JWT,
    key-shaped secrets). They register through the **existing** `Registrar::passive_check`
    surface, and its output is rerouted from the Extensions log into the Issues stream.
  - SC2.c: the retroactive sweep over `HistoryStore::for_each_message` when a passive check
    is added or edited.
  - SC2.d: the `passive-baseline` profile (on by default) and **in-scope traffic only**.
- **Closes:** H1 (passive), ideas §6, §8.3.
- **Touches:** `scanner/passive/`, `plugin/registry.rs:643`, `engine/plugins.rs:735`,
  `history` observers, the Scanner Issues list (a "passive" source chip).
- **Prereqs:** SC0, SC1.a.

### SC3 — Out-of-band checks (Tier C, Oracle already wired)
- **Goal:** turn the built H4 hook into a small family of checks.
- **Tasks:**
  - Add a value-shape precondition (`[check.when] value` already exists; reuse it).
  - Add the `smtp` channel to `callback` (the Oracle server already captures SMTP).
  - Add late hits: an interaction arriving after `oast_wait_secs` reopens the task as an
    issue marked `late`.
  - Add the `oast` profile, offered only when a backend is configured.
- **Closes:** ideas §5 (except `xml-external-resolution`, which moves to SC7), H4 review.
- **Touches:** `matcher/builtins/callback.rs`, `scanner/oast.rs`, `oast::OobChannel`.
- **Prereqs:** SC0, SC1.a; N1 of `docs/roadmap/ROADMAP.md` (H4 review).

### SC4 — Structural points (E3, L5)
- **Goal:** points that are not "replace a value": append a header, the method, the whole
  path, a path suffix, names and keys, append a parameter or member, and a JSON value with
  its quotes. `rewrite.point` addresses every taxonomy label.
- **Tasks:**
  - SC4.a: `discover.rs` emits the new points behind `DiscoverOptions` flags. The reveal
    shows them as a separate "structural" row, so the editor overlay stays readable.
    `Context` gets `header.append`, `method`, `path.full`, `path.suffix`, `param.append`,
    `body.json.append`, `body.form.append` and `body.json.raw`. Labels that already exist
    are reused.
  - SC4.b: L5, taxonomy addressing in `send/step.rs` (this is roadmap N2).
  - SC4.c: the checks below.
- **Closes:** ideas §4.3, L1 (rest), L5.
- **Touches:** `insertion/{mod,discover,build}.rs`, `send/step.rs`,
  `hexe-tui/src/tools/insertion/`.
- **Prereqs:** SC0, SC1.a.

### SC5 — Payload variables, steps and pairs (E7, E8, E9)
- **Goal:** derived payloads, per-probe nonces, scan-time parameters, an `original` step,
  `payload.*` in templates, and paired payloads.
- **Tasks:**
  - SC5.a: `payloads = "@base"`, `{{nonce}}`, and `[check.params]` asked at scan time (the
    dropdown opens a short form; the Apprentice must pass them).
  - SC5.b: `source = "original"` and `payload.*` in template steps.
  - SC5.c: `[[check.pair]]`: two payloads judged against each other with `diff`.
  - SC5.d: the checks below.
- **Closes:** ideas §4.4, §4.6, E7–E9.
- **Touches:** `scanner/{spec,check,runner}.rs`, `send/vars.rs`, the insertion dropdown (the
  params form).
- **Prereqs:** SC4.b (rewrite addressing).

### SC6 — Race and rate (intrusive, off by default)
- **Goal:** the only checks that use the single-packet race engine.
- **Tasks:** the three checks below; the `state-changing` profile (never part of another
  profile); `class = "intrusive"` enforced end to end (UI, profile, Apprentice).
- **Closes:** ideas §4.5, §9 `state-changing`.
- **Touches:** `scanner/checks/`, `send/race.rs` (read-only use).
- **Prereqs:** SC5.a (scan-time parameters).

### SC7 — Insertion detectors and plugin extension (§7, F3)
- **Goal:** new kinds of point. Every existing value check then runs inside them.
- **Tasks:**
  - SC7.a: F3. `PluginRegistry::discover_insertion_points` feeds the reveal and Ritual.
  - SC7.b: a check may name a plugin matcher (`type = "plugin:<id>"`).
  - SC7.c: detectors, nested encodings first (a chain-valued `Encoding`), then JWT, XML,
    GraphQL and multipart metadata.
  - SC7.d: the checks below.
- **Closes:** ideas §7, F3, the "plugins can extend it" review criterion.
- **Touches:** `insertion/`, `plugin/`, `transmuter` (read-only reuse).
- **Prereqs:** SC4.a, SC3 (for `xml-external-resolution`).

### SC8 — Architecture-only ideas (§8)
- **Goal:** the stored-input tracer, the authorization differential, scan hints and the
  backend profile.
- **Prereqs:** SC2 (passive fingerprints), SC5 (nonce), M7 Canary (built). The
  authorization differential also needs S6 credentials (built).

---

## 4. SC1 — shipped checks (harden) and `time-delay`

Every SC1 check is **active**, **safe by default** unless a block says otherwise, and does
**not** use the Oracle unless a block says so. The standard bar T1–T9 applies. The fields
below give the check-specific cases.

**SC1.a — `IssueBook` (H2, active).**
- **Key:** `(check_id, scheme, host, port, method, path template, point label)`. The path
  template collapses numeric and UUID segments. A check with `stop_on_first = false`
  (e.g. `reflection-context`) adds a `variant` (the payload's class label) to the key, so
  each surviving class stays its own issue (D3).
- **Occurrences:** a repeat is counted as an occurrence on the existing issue.
- **Confidence:** the highest confidence seen wins.
- **Persistence:** persisted with the scan tasks.
- **Acceptance:**
  - two identical runs give 1 issue with 2 occurrences;
  - `/users/1` and `/users/2` give 1 issue;
  - another check at the same point gives 2 issues;
  - another host gives 2 issues;
  - a lower-confidence repeat does not lower the confidence.

#### `reflected-input` — unencoded reflection (exists)
- **Points:** `param.value`, `body.form.value`, `path.segment`, `header.value:custom`.
- **Detect:** the payload comes back raw in the body (`reflect`), with a calibrated `diff`
  as a secondary signal.
- **Evidence:** the probe txn and the span of the raw marker in the body.
- **Severity / confidence:** info, firm.
  - Raised by: the reflection inside an HTML tag context.
  - Lowered by: the reflection only inside a JSON string.
- **Safety / budget:** safe, 40.
- **Acceptance:**
  - TP: raw echo on `/search?q=`.
  - Twin: the value is used but not echoed (D1: an alphanumeric marker is unchanged by
    every encoding, so encoded echoes are `reflection-context`'s job, not this check's).
  - Traps: `encoded` ×3 N/A (D1), `dynamic`, `quoted-error`; the marker already present in the
    baseline is **not** a hit.
  - Variants: `nested-json` is N/A (not in contexts); `header`; `encoded` (server
    URL-decodes); `content-type`; `second-order` is N/A.

#### `reflection-context` — which syntax class survives (exists)
- **Points:** all value contexts and `path.segment`.
- **Detect:** marker + one character class per payload, most serious class first,
  `stop_on_first = false`. Reports every surviving class (`more_issues`).
- **Evidence:** the span of marker + class.
- **Severity / confidence:** low, firm. Raised to medium when `<` or `"` survives in an HTML
  body.
- **Safety / budget:** safe, 12.
- **Acceptance:**
  - TP: `<` and `"` survive.
  - Twin: everything encoded.
  - Traps: `encoded` (each class encoded differently), `waf-block` for `<` only, which
    leaves the remaining classes reported.
  - Variants: `nested-json`, `cookie`, `header`, `content-type`.
  - Dedup: one issue per (point, class).

#### `header-reflection` — input echoed into a response header (exists)
- **Detect:** `reflect where = "headers"`.
- **Evidence:** the header line span.
- **Severity / confidence:** low, firm. Raised to medium when the reflected bytes contain
  CR/LF raw: a header-splitting lead, flagged in `verify`.
- **Safety / budget:** safe, 4.
- **Acceptance:**
  - TP: the value echoed in `X-Echo`.
  - Twin: echoed in the body only.
  - Traps: `encoded` N/A (D1), `dynamic` (a per-request header).
  - Variants: `cookie` (echoed in `Set-Cookie`), `nested-json`, `encoded`.

#### `open-redirect` (exists)
- **Points:** `param.value`, `body.form.value`, `path.segment`.
- **Detect:** `all` of a 3xx status line and a `Location` naming the marker host.
- **Evidence:** the status line and `Location` spans.
- **Severity / confidence:** medium, firm.
  - Raised to certain: the marker host appears in the authority of an absolute or
    scheme-relative `Location`.
  - The host only in the path or query of `Location` is not a redirect to it: quiet (D2).
- **Safety / budget:** safe, 6.
- **Acceptance:**
  - TP: `?next=` → 302 to the marker host.
  - Twin: an allow-listed redirect to the own host.
  - Traps:
    - the marker in `Location`'s query (`/login?from=marker`);
    - a 200 page that prints the URL;
    - a meta-refresh to the own host;
    - `waf-block`.
  - Variants: scheme-relative; `encoded` (server URL-decodes); a 307/308;
    `body.form.value` on POST.
  - **New gap the test exposes:** a JS or meta-refresh redirect. Write it as a test **marked
    expected-quiet with the reason "not claimed"**. Open question Q7.

#### `host-injection` (exists)
- **Points:** `header:Host`.
- **Detect:** the marker host is reflected in the body or in a URL-bearing header.
- **Evidence:** the span.
- **Severity / confidence:** medium, firm.
  - Raised by: the reflection in an absolute URL (link, `Location`).
  - Lowered by: a plain text echo.
- **Safety / budget:** safe, 20.
- **Acceptance:**
  - TP: links built from Host.
  - Twin: a fixed canonical host.
  - Traps: `misdirected` (421 for unknown hosts, like the demo shop), `dynamic`.
  - Variants: reflected in `Location`; in a `<link rel=canonical>`; in a JSON body.

#### `error-dialect-{sql,xml,template,stacktrace}` (exist, 4 checks)
- **Points:** all value contexts except `path.segment`.
- **Detect:** `all` of the family's error-text `signature` (`new_only = true`) and a
  calibrated `diff` on length or similarity.
- **Evidence:** the span of the error text and the probe txn.
- **Severity / confidence:** medium, firm.
  - Most patterns are family-specific (weight 1.0), so firm is the norm (D5); lowered to
    tentative when only a generic pattern matched.
  - Lowered by: only generic patterns.
- **Safety / budget:** safe, 20 each.
- **Acceptance (per family):**
  - TP: an unbalanced delimiter → the family's error.
  - Twin: the same 500 page without error text.
  - Traps:
    - `generic-error`;
    - `quoted-error` (the baseline already has the text);
    - `random-500`;
    - `waf-block`;
    - **another family's error**: `-sql` stays quiet on a template error and so on.
  - Variants: `nested-json`, `cookie`, `header`, `encoded`, `content-type`.
  - Cross-check: exactly one family fires per fixture.

#### `path-traversal` (exists, template)
- **Points:** `param.value`, `path.segment`, `header.value:custom`.
- **Detect:** `all` of a file-content `signature` (`new_only`) and `diff`.
- **Evidence:** the span of the file marker.
- **Severity / confidence:** high, firm. Raised to certain when two distinct file markers
  appear for two payload shapes.
- **Safety / budget:** safe (reads only), 30.
- **Acceptance:**
  - TP: a benign marker "file" served for the traversal shape.
  - Twin: the shape rejected with a 400.
  - Traps: `quoted-error` (a docs page quoting file content), `generic-error`, `waf-block`.
  - Variants: `encoded` (double URL-decoded by the server), `header`, `nested-json` N/A.

#### `json-type-confusion` (exists)
- **Points:** `body.json.value` (number and literal only).
- **Detect:** `all` of a 5xx `signature` and `diff` on status.
- **Evidence:** the status line and the probe txn.
- **Severity / confidence:** low, firm.
- **Safety / budget:** safe, 12.
- **Acceptance:**
  - TP: the wrong type → 500.
  - Twin: a 400 validation error.
  - Traps: `random-500`; **invalid JSON → 500 for any input** (already in the control
    distribution, so quiet).
  - Variants: `nested-json` (a number in an array in an object); `content-type`
    (`application/vnd.x+json`).

#### `cache-key-candidate` (exists)
- **Points:** `header.value`.
- **Detect:** `all` of `reflect` and cache-indicator `signature`.
- **Evidence:** both spans.
- **Severity / confidence:** low, tentative. The verify step says to confirm with
  `cache-poisoning-confirm` (SC5).
- **Safety / budget:** safe, 4.
- **Acceptance:**
  - TP: reflected and `Cache-Control: public, max-age=60`.
  - Twin: reflected but `no-store`.
  - Traps: `max-age=0`; `private`; a cache header present without reflection.
  - Variants: `Age:` only; `X-Cache: HIT`; header-name case.

#### `boundary-input` (exists)
- **Points:** all value contexts.
- **Detect:** `all` of a 5xx `signature` and a status `diff`.
- **Severity / confidence:** info, tentative.
- **Safety / budget:** safe, 12.
- **Acceptance:**
  - TP: a long value → 500.
  - Twin: a long value → 413 or 400.
  - Traps: `random-500`, `generic-error`, `waf-block`.
  - Variants: `cookie`, `header`, `nested-json`, `content-type`.

#### `time-blind` (exists) and `time-delay` (new, Tier A)
- **Points:** value contexts and `header.value:custom`.
- **Detect:** `time`: fastest test sample − fastest baseline sample ≥ `threshold_ms` over
  `samples` ≥ 2. `time-delay` is the per-family variant with user `@file` delay shapes,
  plus a benign built-in marker shape the fixtures understand.
- **Evidence:** all probe txns, `set_summary`, and the timings.
- **Severity / confidence:** high, firm.
  - Raised to certain by: a second, longer delay shape scaling the delay (needs E9 →
    upgraded in SC5).
  - Lowered to tentative by: a baseline with high variance.
- **Safety:** **time-based → off by default in profiles, opt-in per scan.**
- **Budget:** 30 (`time-blind`), 30 (`time-delay`).
- **Acceptance:**
  - TP: the marker delays every sample by 3× the threshold.
  - Twin: no delay.
  - Traps:
    - `jitter` (±150 ms with a threshold of 600 ms in the scaled test);
    - **one stalled response out of two** (F1 regression);
    - **a slow endpoint whose baseline is slow too**;
    - `random-500`.
  - Variants: `nested-json`, `header`, `content-type`.
  - Clock: **Q2**.

#### `oob-interaction` (exists, **uses the Oracle**)
- **Points:** `param.value`, `body.form.value`, `body.json.value`, `header.value:custom`.
- **Detect:** `callback`, with the interaction correlated to this check × point × payload.
- **Evidence:** the probe txn and `Issue::oast` (kind, time, client IP).
- **Severity / confidence:** medium, certain (http), firm (dns only).
- **Safety / budget:** safe, 10. Waits `oast_wait_secs`.
- **Acceptance:**
  - TP: the fixture calls `simulate` for the minted label.
  - Twin: no callback → `Inconclusive` (**never** `NotMatched`).
  - Traps:
    - a callback for **another** payload id;
    - a callback for the right label, but before the probe was sent (a replayed or stale
      label);
    - Oracle off → `Inconclusive`, with 0 probes sent.
  - Variants: dns only; http only; label in `nested-json`.

#### Access-control family (exist): `session-not-enforced`, `auth-header-not-enforced`, `csrf-token-not-validated`, `origin-not-validated`, `identifier-enumeration`
- **Points:**
  - `session-not-enforced`: `cookie.value`.
  - `auth-header-not-enforced`: `header.Authorization`.
  - `csrf-token-not-validated`: token-named form, JSON or header points.
  - `origin-not-validated`: `header.Origin`, `header.Referer`.
  - `identifier-enumeration`: user-like names.
- **Detect:** a negated `diff` (status + body similarity) against `control = "repeat"`.
  `identifier-enumeration` uses a positive `any(diff, time)` instead.
- **Evidence:** the probe txn plus the repeat controls (`set_summary`).
- **Severity / confidence:** info, tentative (capped 0.5 by negation);
  `csrf-token-not-validated` ships as **low** and stays low (D4). The `verify` text
  says what to check.
- **Safety / budget:** safe, 6–12.
  - **csrf** sends a state-changing request by definition (precondition `method` ≠ GET):
    open question Q4 on whether it is `intrusive`.
- **Acceptance (each):**
  - TP: the tampered credential gives the same page.
  - Twin: tampered → 302 to login or 401.
  - Traps:
    - **a public page** whose session cookie does not matter; it must report tentative
      with the verify text and must **not** report on a page with no auth marker. This
      changes the check; see Q5.
    - `dynamic` (a per-response CSRF token must not read as "changed");
    - `random-500` in the controls.
  - Variants:
    - session in a second cookie;
    - a `Bearer` vs a `Basic` scheme;
    - the token as a header (`X-CSRF-Token`);
    - the token in nested JSON.
  - `identifier-enumeration`:
    - TP: the unknown user gives a different message.
    - Trap: `jitter` with a 150 ms threshold, which needs Q2.
    - Variant: a time-only difference.

---

## 5. SC2 — passive checks

All are **passive** (no points, no requests, no Oracle) and **safe**. They read exchanges
from in-scope history. Standard bar P1–P6. The **dedup key** is per host unless the table
says otherwise. "Engine" says whether the check is a TOML `kind = "passive"` (SC2.a) or a
native built-in (SC2.b).

| Id | Engine | Fires when (detection) | Evidence | Sev · conf | Specific traps (P3) → quiet | Specific variants (P4) → fire |
|---|---|---|---|---|---|---|
| `hsts-missing` | TOML | HTTPS response, no `Strict-Transport-Security` | response head | low · certain | plain HTTP; HSTS present but in a different case | `max-age=0` (reported as "disabled") |
| `csp-missing` | TOML | HTML response, no CSP header and no CSP meta | head | low · certain | non-HTML; CSP in `<meta http-equiv>` | CSP only as `-Report-Only` (fires, noted) |
| `csp-weak` | native | CSP with `'unsafe-inline'` (no nonce/hash) or `*`/`data:`/`http:` in script-src/default-src | header span | low · firm | `'unsafe-inline'` + nonce; `*` in `img-src` only | directives split across two CSP headers |
| `framing-missing` | TOML | HTML, no `X-Frame-Options` and no CSP `frame-ancestors` | head | info · certain | `frame-ancestors` present; non-HTML | XFO `ALLOW-FROM` (obsolete → fires) |
| `referrer-policy-missing` | TOML | HTML, no `Referrer-Policy` | head | info · certain | meta referrer present | `unsafe-url` (fires as weak) |
| `http-no-https-redirect` | native | an `http://` request to a host also seen over HTTPS answered without a redirect to `https://` | request line + status | low · firm | 301 to https; host never seen over HTTPS | 302/307/308; HSTS-preloaded host is still reported |
| `cookie-flags` (key: host + cookie name) | native | session-like cookie (name list + value entropy) missing `Secure` (on HTTPS), `HttpOnly` or `SameSite` | the `Set-Cookie` span | low · firm (tentative for non-session-like) | a deletion cookie (`Max-Age=0`/past `Expires`); a non-session preference cookie | flags in odd case/spacing; second `Set-Cookie`; `SameSite=None` without `Secure` |
| `cookie-domain-broad` | native | `Domain` is a parent of the host covering more than one label | span | info · firm | `Domain` equal to the host | leading dot form |
| `cookie-prefix-violation` | native | `__Host-` with `Domain`/non-`/` path/no `Secure`; `__Secure-` without `Secure` | span | low · certain | valid prefixed cookies | prefix in mixed case |
| `cors-reflected-origin` (key: host + path template) | native | ACAO equals the request's `Origin` **and** `Access-Control-Allow-Credentials: true`, Origin not same-site | both header spans + request Origin span | medium · firm | ACAO equal to an allow-listed origin seen in config; ACAO without credentials | preflight response; `Vary: Origin` present (still fires) |
| `cors-null-origin` | native | `ACAO: null` with credentials | spans | medium · firm | `null` without credentials | — |
| `cors-wildcard-credentials` | native | `ACAO: *` with credentials (browsers refuse; reported as a misconfiguration lead) | spans | info · certain | `*` without credentials | — |
| `cacheable-sensitive` (key: host + path template) | native | response sets a cookie or answers a request carrying `Authorization`/session cookie, with `public` or `s-maxage` | spans | low · firm | `private`/`no-store`; static asset with no cookie | `Expires` in the future + no `Cache-Control` |
| `version-banner` (key: host + header) | TOML | `Server`/`X-Powered-By`/`X-AspNet-Version` carry a version number | span | info · certain | product name without version | version in `Via` |
| `error-text-in-traffic` (key: host + path template + family) | TOML | the four §SC1 error-dialect pattern sets in ordinary responses | span | low · firm | a docs page about errors (needs URL hint `/docs`? → **Q6**) | stack trace in a JSON `error.trace` string |
| `internal-address-disclosure` | native | RFC1918/loopback/link-local IPv4/IPv6 or `*.internal`/`*.local`/`*.corp` names in body or headers | span | info · firm | the target's own private address (lab targets); version strings like `10.0.0.1` in `?v=` | address in a JSON string; in `X-Backend-Server` |
| `source-map-reference` | TOML | `sourceMappingURL=` in JS/CSS or `SourceMap:` header | span | info · certain | the comment in an HTML text paragraph | header form |
| `directory-listing` | TOML | HTML title/body shapes of auto-index pages | span | low · firm | a page *about* directory listings | lowercase/other server variants |
| `secret-in-response` (key: host + secret hash) | native | key-shaped tokens (provider prefixes + entropy ≥ threshold) or a PEM private-key block | span (value masked in the issue text via `hexe_core::redact`) | high · firm (certain for PEM block) | low-entropy placeholders (`AKIAEXAMPLE…`, `xxxx`); documentation strings marked `example` | key split across a JSON string with `\/` escapes; base64 PEM in JSON |
| `credentials-in-url` | native | `user:pass@` in a URL or query keys like `password`, `token`, `api_key`, `session` with a value | request-line span | medium · firm | empty value; `token` holding a CSRF token on a GET form? → tentative | in a `Referer` header; URL-encoded key names |
| `jwt-in-query` | native | a JWT-shaped value in the query string | span | low · certain | a dotted non-JWT value (base64 of non-JSON) | in a fragment-less redirect `Location` |
| `jwt-weak-claims` (key: host + issuer) | native | observed JWT with `alg: none`, no `exp`, or `exp − iat` > 30 days | the token span + decoded claim | medium (none) / low · certain | a JWE (5 parts); a non-JWT dotted string | token in a cookie; in `Authorization`; in a JSON body |
| `basic-auth-over-http` | native | `Authorization: Basic` on `http://` | span (value masked) | medium · certain | Basic over HTTPS | lower-case scheme |
| `password-in-get` | native | a GET with a password-named parameter with a value | span (masked) | medium · firm | empty value; `password_policy=` style names | form-submitted GET; JSON-in-query |
| `form-without-csrf-token` | native | HTML `<form method=post>` with no token-like hidden field and no `SameSite=Strict/Lax` session cookie | form span | info · tentative | a search form (GET); a form with a hidden token under any common name | token rendered by attribute order variations |
| `reflection-inventory` (key: host + path template + param) | native | a request value ≥ 6 chars, not common (`true`, numbers < 4 digits), appears in the response | both spans | info · firm; **feeds the dropdown ranking (SC8.c)** | value equal to a response constant (e.g. `en-US`); value only in the request echo header the proxy adds | value reflected URL-encoded (reported with the form) |
| `graphql-surface` | native | introspection result shapes (`__schema`) or "Did you mean" field suggestions in a response | span | info · certain | a page discussing GraphQL | suggestions inside `errors[].message` |
| `api-description-exposed` | TOML | an OpenAPI/Swagger/WSDL document served | span | info · certain | a doc page linking to one | YAML form |
| `broad-allow` | TOML | `Allow`/`Access-Control-Allow-Methods` listing `PUT`/`DELETE`/`TRACE` on a non-API path | span | info · tentative | API under `/api/` with REST verbs | lowercase methods |

**SC2-specific acceptance:**
- the out-of-scope history row is ignored;
- a 10 MiB body is scanned only up to the cap and the cap is stated;
- the observer never blocks the history insert (a test with a stalled worker);
- a retroactive sweep over 10k rows finishes without re-sending (0 egress) and is
  idempotent (run twice → same issue count).

---

## 6. SC3 — out-of-band checks (all **use the Oracle**; miss = `Inconclusive`, never clean)

Common: `callback` with a minted label per check × point × payload. Off unless an Oracle
backend is configured (SC3 profile `oast`). Common traps: wrong payload id; a stale label;
the Oracle down mid-scan; a DNS-only resolver prefetch that hits **before** the probe (time
order is checked). Common variants: dns only; http only; label in `nested-json`, `header`,
`cookie`.

#### `external-interaction`
- **Points:** URL-like values (precondition `value` matches a URL/host shape),
  `header.Referer`, forwarding headers (needs SC4 append-header for the "absent" case;
  present ones work now), `header:Host`.
- **Detect:** `callback`.
- **Evidence:** the probe txn and the interaction.
- **Severity / confidence:** medium (http) / low (dns), certain.
- **Safety / budget:** safe, 8.
- **Acceptance:**
  - TP: `?url=` fetched by the fixture.
  - Twin: the URL validated, no fetch.
  - Trap: a value that is not URL-like → `NotApplicable`, 0 requests.
  - Variants: the `Referer` fetched; a scheme-less host.

#### `blind-injection-oast` (family, one check per family as `time-delay`)
- **Points:** value contexts.
- **Detect:** `any` of `signature`, `time`, `callback`, ranked.
- **Evidence:** whichever fired, plus the interaction.
- **Severity / confidence:** high.
  - certain: callback;
  - firm: time;
  - tentative: signature only.
- **Safety:** shapes are user `@file`s; the built-in carries only the benign label shape;
  **time member ⇒ time-based opt-in**.
- **Budget:** 20.
- **Acceptance:**
  - TP: the callback; separately the delay; separately the error text.
  - Twin: nothing.
  - Traps: `jitter`, `quoted-error`.

#### `rendered-fetch`
- **Points:** values that are stored and rendered later.
- **Detect:** `callback`, including hits **after** the wait window (the late hit reopens the
  task).
- **Severity / confidence:** medium, certain.
- **Safety / budget:** active, 4. Leaves a stored value: **intrusive?** → Q4.
- **Acceptance:**
  - TP: the callback 30 s (virtual) after the scan ends gives a `late` issue.
  - Twin: never.
  - Trap: a late hit for a label of a **deleted** task is dropped, not crashed.

#### `mail-interaction`
- **Points:** email-like values (precondition).
- **Detect:** `callback` with `channels = ["smtp"]` (new channel).
- **Severity / confidence:** low, certain.
- **Safety / budget:** **sends mail through the target** → intrusive, off by default; 4.
- **Acceptance:**
  - TP: the SMTP interaction.
  - Trap: a DNS-only MX lookup → fires as low, tentative "address resolved, no mail".

#### `canary-oracle`
- **Points:** any value.
- **Detect:** `any` of `reflect` and `callback` on one token that is both an in-band canary
  and an OAST label.
- **Severity / confidence:** info, firm.
- **Safety / budget:** safe, 2.
- **Acceptance:**
  - TP-reflect.
  - TP-callback.
  - Both → one issue with two evidence kinds (dedup).

---

## 7. SC4 / SC5 / SC6 — structural, derived and race checks

#### SC4 (structural points, new contexts in brackets)

- **`host-override-headers`**
  - **Points:** [`header.append`] with the forwarded-host header names.
  - **Detect:** `reflect` of the marker host (as `host-injection`).
  - **Severity / confidence:** medium, firm.
  - **Safety / budget:** safe, 12.
  - **Acceptance:**
    - TP: the app trusts `X-Forwarded-Host`.
    - Twin: ignores it.
    - Traps: the header reflected only in a debug echo of request headers (`/echo`).
    - Variants: `Forwarded: host=`; the second of two headers wins.
- **`forbidden-bypass-header`**, **`forbidden-bypass-path`**, **`forbidden-bypass-method`**
  - **Points:** respectively [`header.append`] (attribution headers with an internal
    address), [`path.full`] (an equivalent spelling of the same path), [`method`].
  - **Precondition:** baseline 401/403.
  - **Detect:** `all` of `diff` on status and a 2xx `signature`.
  - **Evidence:** the baseline and the probe status lines.
  - **Severity / confidence:** medium, firm. Raised to certain when the 2xx body differs from
    the login and error pages.
  - **Safety / budget:** safe, 12 each.
  - **Acceptance:**
    - TP: a bypass returns 200 + content.
    - Twin: still 403.
    - Traps:
      - 403 → 200 "access denied" page (soft 403);
      - 403 → 404;
      - `random-500`;
      - baseline 200 → `NotApplicable` with 0 probes.
    - Variants: a trailing-slash path, a case change and a dot segment, each separately; a
      `HEAD` vs `GET` method.
- **`method-override`**
  - **Points:** [`header.append`], [`param.append`].
  - **Detect:** `diff` and `signature` on the method-specific response.
  - **Severity / confidence:** low, tentative.
  - **Safety:** an override naming a state-changing method is **intrusive**; only
    `GET`/`HEAD` overrides are safe by default.
  - **Budget:** 8.
  - **Acceptance:**
    - TP: `X-HTTP-Method-Override: HEAD` honoured.
    - Twin: ignored.
    - Trap: a 405 page that lists methods.
- **`parameter-pollution`**
  - **Points:** [`param.append`] (a second copy with a marker).
  - **Detect:** `reflect` or `diff`. It reports which copy wins.
  - **Severity / confidence:** info, firm.
  - **Safety / budget:** safe, 4.
  - **Acceptance:**
    - TP first wins.
    - TP last wins (both reported with the winner).
    - Twin: 400 on a duplicate.
    - Variant: in a form body.
- **`mass-assignment`**
  - **Points:** [`body.json.append`], [`body.form.append`].
  - **Detect:** `reflect` on the marker key in the response, or `diff`.
  - **Severity / confidence:** medium, tentative (firm when the marker key comes back with
    the value).
  - **Safety:** **state-changing (writes a field)** → intrusive. The marker key only is safe
    by default; user name lists are opt-in.
  - **Budget:** 6.
  - **Acceptance:**
    - TP: the echo of an unknown member.
    - Twin: the unknown member stripped.
    - Trap: the error message quotes the unknown key.
    - Variant: in a nested object.
- **`prototype-pollution-server`**
  - **Points:** `body.json.key` [names/keys].
  - **Detect:** a 2-step sequence (spec §6 example); `signature` on the observe step.
  - **Severity / confidence:** high, firm.
  - **Safety:** **affects shared server state** → intrusive.
  - **Budget:** 6.
  - **Acceptance:**
    - TP: the polluted property appears in an unrelated response.
    - Twin: no.
    - Trap: the key echoed in the same response only.
- **`operator-shape`**
  - **Points:** [`body.json.raw`] (a scalar swapped for an object).
  - **Detect:** `diff` + a 2xx `signature`, with the auth result differing.
  - **Severity / confidence:** medium, tentative.
  - **Safety / budget:** safe, 6.
  - **Acceptance:**
    - TP: an object accepted and changing the result.
    - Twin: a 400 for an object.
    - Trap: `random-500`.

**SC4 enabler acceptance:**
- discovery emits each new point with a valid empty or whole span (rule 7);
- `build_request` produces exactly one added header or parameter;
- the method point keeps the body and framing valid;
- `rewrite.point` resolves `body.form.csrf` and `param.value:id`;
- an unknown label is still skipped and reported, never faked.

#### SC5 (variables, steps, pairs)

- **`object-reference-neighbour`**
  - **Points:** id-like values (precondition `value = "^[0-9]{1,12}$"` or a UUID).
  - **Payloads:** `@base` + a numeric neighbour recipe.
  - **Detect:** `all` of a 2xx `signature` and `diff` on body.
  - **Evidence:** the baseline and neighbour txns.
  - **Severity / confidence:** medium, tentative. The verify step asks for an ownership
    check.
  - **Safety / budget:** safe (GET only, precondition), 4.
  - **Acceptance:**
    - TP: the demo shop's `/api/v1/users/{id}`.
    - Twin: 403 for a neighbour.
    - Traps: a neighbour that returns a generic "not found" 200 page; `dynamic`.
    - Variants: the id in `nested-json` (POST lookup); a UUID → `NotApplicable`.
- **`stored-reflection`**
  - **Steps:** step 1 plants a `{{nonce}}` marker; step 2 is `source = "original"` or a URL
    param.
  - **Detect:** `reflect` on step 2.
  - **Severity / confidence:** medium, firm.
  - **Safety / budget:** stores data → active, labelled; 4.
  - **Acceptance:**
    - TP: shows on the second URL.
    - Twin: not stored.
    - Trap: the step-1 response echoes but step 2 does not.
    - Variant: **second-order** reflection on a different page.
- **`cache-poisoning-confirm`**
  - **Steps:** step 1 sends a marker header + a `{{nonce}}` cache-buster; step 2 sends the
    original + the same buster.
  - **Detect:** `reflect` on step 2.
  - **Severity / confidence:** high, certain.
  - **Safety:** **intrusive; refuses to run without the buster** (a load-time check).
  - **Budget:** 4.
  - **Acceptance:**
    - TP: the cache serves the poisoned entry.
    - Twin: unkeyed but not cached.
    - Trap: a per-user cache (`Vary: Cookie`).
    - A check file without `{{nonce}}` is refused at load.
- **`persistent-mass-assignment`**
  - **Steps:** step 1 is `body.json.append`; step 2 is a read URL param.
  - **Detect:** `reflect`.
  - **Severity / confidence:** high, firm.
  - **Safety:** **intrusive, state-changing.**
  - **Budget:** 4.
- **`normalisation-collision`**
  - **Payloads:** `@base` + recipes (case, trailing space, NFKC).
  - **Detect:** a negated `diff` against the original.
  - **Severity / confidence:** low, tentative.
  - **Safety / budget:** safe, 8.
  - **Acceptance:**
    - TP: `Admin` treated as `admin`.
    - Twin: different.
    - Trap: a case-insensitive *search* field (precondition on login-like names).
- **`boolean-differential`** (E9)
  - **Pairs:** a true-shape vs a false-shape (user `@file`; a benign built-in pair).
  - **Detect:** pair A ≈ baseline and pair B diverges.
  - **Severity / confidence:** high, firm.
  - **Safety / budget:** safe, 12.
  - **Acceptance:**
    - TP.
    - Twin: both equal.
    - Traps: `dynamic`; both diverge (`waf-block`).
- **`time-delay` upgrade** (E9 delay scaling)
  - **Detect:** two shapes with delays d and 2d; the delta must scale. This raises the
    confidence to certain.
  - **Acceptance:** a constant-slow endpoint is not certain.

#### SC6 (all **intrusive**, off by default, `state-changing` profile only)

- **`limit-overrun`**
  - **Steps:** N parallel copies of the unmodified request, `sync = "single_packet"`,
    `calibrate = false`.
  - **Detect:** a success-marker `signature` (a `[check.params]` value) with
    `min_matched = 2`.
  - **Evidence:** the whole set and `set_summary`.
  - **Severity / confidence:** high, firm.
  - **Budget:** N ≤ 20.
  - **Acceptance:**
    - TP: the fixture's coupon redeemed twice under the race.
    - Twin: locked, once.
    - Traps: a success page for every request because the marker param is too generic
      (the param is required and validated); `random-500`.
    - Variant: the race over HTTP/1 keep-alive is disabled.
- **`parallel-divergence`**
  - **Steps:** N parallel copies with a benign marker.
  - **Detect:** `anomaly`.
  - **Severity / confidence:** info, tentative.
  - **Budget:** 10.
  - **Acceptance:** TP: one response differs. Trap: `dynamic`.
- **`rate-limit-missing`**
  - **Steps:** `repeat = N` at `rate = R`.
  - **Detect:** a negated throttling `signature` (429/`Retry-After`/lockout text) over the
    whole set.
  - **Severity / confidence:** low, tentative.
  - **Safety:** **can lock an account** → N ≤ 10 by default, needs the param `account_safe
    = true`.
  - **Acceptance:**
    - TP: no throttling.
    - Twin: 429 after 5.
    - Trap: the throttling text present in the baseline (`new_only`).

---

## 8. SC7 / SC8 — detectors and architecture ideas

#### SC7 detectors (each an `InsertionDetector` on the plugin boundary; built-ins register like third-party ones)

- **SC7.a — F3 wiring.**
  - Acceptance:
    - a test plugin detector's point appears in the reveal and in Ritual Auto;
    - an invalid label is skipped;
    - a panicking detector is contained.
- **SC7.b — plugin matcher in a check.**
  - Acceptance:
    - a check naming `plugin:x` loads only when `x` is registered, otherwise a positioned
      load error;
    - unloading the plugin removes the check from the dropdown.
- **`nested-encoding` detector.**
  - **What:** a base64- or URL-encoded JSON or form blob gets inner points; the encoding is a
    Transmuter chain (a new chain-valued `Encoding`).
  - **Acceptance:**
    - `reflected-input` and the error dialects fire inside `cookie=base64(json)`;
    - re-encoding round-trips byte-exactly;
    - 3-level nesting is capped.
- **`jwt` detector** (`jwt.claim`) and its checks:
  - **`jwt-signature-not-verified`**
    - **Detect:** change a claim, keep the signature, then a negated `diff`.
    - **Severity / confidence:** high, firm.
    - **Safety / budget:** safe, 4.
  - **`jwt-expired-accepted`**
    - **Detect:** move `exp` into the past.
    - **Severity / confidence:** medium, firm.
  - **Acceptance:**
    - TP: unverified.
    - Twin: 401.
    - Traps: a public endpoint that ignores the token (precondition: the baseline without a
      token is 401; a third request, budget +1); `dynamic`.
- **`xml` detector** (`body.xml.text`, `body.xml.attr`, via `quick-xml`) and
  **`xml-external-resolution`**:
  - **Detect:** `callback` (Oracle).
  - **Severity / confidence:** high, certain.
  - **Safety:** safe shape (a label lookup only).
  - **Acceptance:**
    - TP: callback.
    - Twin: the parser refuses DTDs.
    - Trap: an XML echo service.
    - Variant: SOAP; `application/*+xml`.
- **`graphql` detector** (`graphql.field`) and its checks:
  - **`graphql-introspection-enabled`** (info, certain, safe, 1 request).
  - **`graphql-field-suggestions`** (info, certain).
  - **`graphql-alias-batching`** (low, firm; **intrusive**: it is a rate-limit probe).
- **`multipart-meta` detector** (filename and part content type). Its checks:
  - **`upload-filename-reflection`**: `reflect` of the filename marker (low, firm).
  - **`upload-type-trust`**: the content type echoed or accepted as declared (info,
    tentative).
  - Both are **intrusive**: they store a file.
  - Scope is uncertain, see Q8.

#### SC8 architecture ideas

- **SC8.a — `stored-input-tracer`.**
  - **What:** a per-probe canary registered as scan-owned (not in `canary.toml`). An issue
    is raised when the token surfaces on any later transaction.
  - **Evidence:** a two-txn `HitRecord` (planting probe + surfacing response) + the matched
    form.
  - **Severity / confidence:** medium, firm when the form is raw with significant
    characters; info when entity-encoded.
  - **Acceptance:**
    - surfaces 20 (virtual) min later through a proxy row;
    - the Canary tab is not flooded;
    - the scan-owned canaries expire with the project.
- **SC8.b — `authz-differential`.**
  - **What:** a batch over selected history rows replayed under identity B (an S6
    credential or none); the §4.2 negated-diff logic; lineage via `parent_id`.
  - **Safety:** **GET/HEAD only by default; others intrusive.**
  - **Acceptance:**
    - TP: identity B gets the same body;
    - Twin: 403;
    - Trap: public rows;
    - 0 requests outside scope;
    - credential secrets never in argv or logs.
- **SC8.c — scan hints.**
  - **What:** `[check.hints] name = "…", value = "…"` ranks the dropdown and fills the graph
    pivot Scan section.
  - **Acceptance:** `next=https://…` ranks `open-redirect` and `external-interaction` first.
- **SC8.d — backend profile.**
  - **What:** passive fingerprints build a per-host profile; `[check] backends = [...]`
    filters.
  - **Acceptance:**
    - a host fingerprinted as family X gets only X's `time-delay`;
    - an unknown host gets all of them.

---

## 9. Checklist block (paste into `PROJECT_CHECKLIST.md` as Phase SC)

```markdown
## Phase SC — Scanner checks (P1, added 2026-12-02 from the user's brief)  ·  plan: `docs/design/scanner-checks-plan.md`  ·  ideas: `docs/design/scanner-check-ideas.md`

Tests first for every item: the ground-truth fixtures (TP, safe twin, FP traps, FN variants, dedup, scope, budget) are committed and failing for the right reason before the implementation commit. Only QA changes tests, each change with a written reason. One commit per check.

- [ ] **SC0** — Ground-truth harness (`tests/scanner_gt/`: fixture server with two listeners, seeded traps, OAST mock, passive driver), the fixture catalogue, the `scanner_scorecard` test writing `docs/design/scanner-scorecard.md`, compile stubs. `depends: —`
- [ ] **SC1** — Issue dedup `IssueBook` (H2 active half) + the 20 shipped checks hardened to the full bar + `time-delay` + the time-scale seam. `depends: SC0`
- [ ] **SC2** — Passive baseline: `kind = "passive"` TOML, native passive built-ins on the `passive_check` surface rerouted to Issues, per-host dedup, retroactive sweep, `passive-baseline` profile (H1 passive half). `depends: SC0, SC1`
- [ ] **SC3** — Out-of-band checks: `external-interaction`, `blind-injection-oast`, `rendered-fetch` (late hits), `mail-interaction` (`smtp` channel), `canary-oracle`; `oast` profile. `depends: SC1, H4 review`
- [ ] **SC4** — Structural points (append-header/param/member, method, whole path, path suffix, names/keys, JSON raw value) + taxonomy `rewrite.point` (L5/N2) + `host-override-headers`, `forbidden-bypass-{header,path,method}`, `method-override`, `parameter-pollution`, `mass-assignment`, `prototype-pollution-server`, `operator-shape`. `depends: SC1`
- [ ] **SC5** — `@base`, `{{nonce}}`, scan-time `[check.params]`, `source = "original"`, `payload.*` in templates, `[[check.pair]]` + `object-reference-neighbour`, `stored-reflection`, `cache-poisoning-confirm`, `persistent-mass-assignment`, `normalisation-collision`, `boolean-differential`, `time-delay` scaling. `depends: SC4`
- [ ] **SC6** — Race and rate (intrusive, off by default): `limit-overrun`, `parallel-divergence`, `rate-limit-missing`; `state-changing` profile. `depends: SC5`
- [ ] **SC7** — F3 detectors reach the reveal and Ritual; plugin matchers in checks; detectors: nested encodings, JWT, XML, GraphQL, multipart metadata, and their checks. `depends: SC4, SC3`
- [ ] **SC8** — Stored-input tracer, authorization differential, scan hints, backend profile. `depends: SC2, SC5`
```

---

## 10. Open questions

1. **Scope of this run.** The plan covers 9 milestones and about 75 checks. I propose
   running SC0 → SC1 → SC2 now and stopping after each milestone for your summary. SC4+
   change the engine (new contexts, new spec fields). Do you want those after SC3, or a
   different order? For example, SC4 before SC2 if `forbidden-bypass` matters more than
   passive hygiene.
2. **Time-based tests.** There is no fake clock. The runner reads real `net::Client`
   timings. The shipped thresholds (5000 ms × 2 samples) would make each time test take
   10–20 s, and jitter traps would be flaky. I recommend a test-visible seam
   `ScanRunner::with_time_scale(f64)` that scales `threshold_ms` (and the fixture's delays
   in step), plus a `time` matcher unit test with synthetic timings for the exact edges.
   That is a small production change in SC0. The alternative is a `Clock` trait injected
   into `net::Client`, which is larger and touches every send.
3. **Hardening vs "tests fail first".** For the 20 shipped checks, many new tests will
   *pass* on the first run. The brief's "fail for the right reason" applies to new checks
   and to the FP/FN cases that expose real bugs. I'll record per case "passes already" vs
   "fails: no issue / unexpected issue". OK?
4. **Intrusive classification.** These checks write state but are not destructive:
   `csrf-token-not-validated` (sends a state-changing method), `stored-reflection` and
   `rendered-fetch` (store a marker), and `mass-assignment` with the marker key only.
   Intrusive (off by default) or active (on, labelled)? I recommend intrusive for all of
   them except `csrf-token-not-validated`, which already ships as active and keeps the
   precondition.
5. **Access-control FPs on public pages.** `session-not-enforced` fires on every public page
   by design (info, tentative). The FP-trap bar would force a change. I propose a
   precondition: the baseline response must contain an "authenticated" marker. That is
   either a scan-time param (SC5) or a heuristic: a logout link, or the user's name from
   the login. Until SC5, keep it and mark the public-page trap as *expected fire, tentative
   with verify text*?
6. **`error-text-in-traffic` vs docs pages.** Passive has no calibration. Should a page
   whose URL or title marks it as documentation suppress the issue, or only lower it to
   tentative?
7. **Gaps the hardening exposes.** Examples are JS/meta-refresh redirects for
   `open-redirect` and CRLF in `header-reflection`. When a new FN variant shows a gap the
   check never claimed, should QA (a) keep it as an expected-quiet "not claimed" test and
   file a follow-up, or (b) treat it as an FN the implementer must fix in this milestone? I
   recommend (a), except where the check's own description claims the case.
8. **Multipart upload checks.** The ideas doc only says "for upload-handling checks". I
   wrote two benign ones; confirm or drop.
9. **Confidence bands.** The `Issue` carries `f64`. Should SC1 also surface H1's
   CERTAIN/FIRM/TENTATIVE (with the ≥ 0.9 / ≥ 0.6 bands) in the Issues list and the finding
   draft? It is a UI change, so it would need a UX review and a tutorial checklist.
10. **The reviewer role.** There is no `reviewer` agent. I'll use `qa-engineer` for Phase 4
    (adversarial tests, mutation sanity, the scorecard, flakiness) and a separate fresh
    `general-purpose` agent with the brief's review role pasted in for Phase 5, so review
    is independent of QA. For milestones that touch the UI (SC2 issue source chip, SC4
    reveal row, SC5 params form), `ux-engineer` plus the tutorial-checklist gate from
    CLAUDE.md apply too.
11. **Branch and merge.** I work on `feat/scanner-checks` in the coordinator worktree,
    commit per phase and per check, and never push (NOTICE: no pushes) or merge to `main`.
    Is that right, given that this worktree is the coordinator's own?

---

## 11. Decided by the user (2026-12-02)

- **Q1:** order SC0 → SC1 → SC2, stopping for a summary after each milestone; SC3+ later.
- **Q2:** yes — the test-visible seam `ScanRunner::with_time_scale(f64)` (scales `threshold_ms`; fixtures scale their delays with it).
- **Q3–Q11:** the recommended defaults in §10 apply (user did not object): Q3 per-case "passes already / fails: …" log; Q4 intrusive for `stored-reflection`, `rendered-fetch`, `mass-assignment`, `csrf-token-not-validated` stays active; Q5 public-page trap expects a tentative issue with verify text until SC5; Q6 docs pages lower to tentative; Q7 unclaimed gaps become expected-quiet "not claimed" tests + a follow-up line, unless the check's own text claims the case; Q8 multipart checks stay in SC7, re-asked then; Q9 no UI confidence bands in SC1; Q10 qa-engineer for Phase 4, a fresh general-purpose reviewer for Phase 5; Q11 branch `feat/scanner-checks`, no push, no merge to main.

---

## 12. Follow-ups from the SC1 tests (2026-12-02)

- **Q7, `open-redirect`:** client-side redirects are not claimed. A JS redirect
  (`window.location = "<value>"`) and a meta refresh to the value stay quiet in
  `open_redirect_tests::js_redirect_not_claimed` and `meta_refresh_not_claimed`. Follow-up:
  a separate `client-side-redirect` check (body `signature` on the marker host inside a
  `location` assignment or a `refresh` meta), not part of SC1.
- The SC1 baseline, the bugs it found and the plan conflicts it exposed are in
  `docs/design/scanner-checks-sc1-baseline.md`.

## 13. Coordinator decisions on the SC1 test review (2026-12-02)

- **D1** `reflected-input` / `header-reflection` report an *echo*; with an alphanumeric marker
  encoding cannot be told apart, so the `encoded` traps are N/A for them and the safe twin is
  "used, not echoed". Encoding is `reflection-context`'s job.
- **D2** `open-redirect`: the marker only in `Location`'s path or query stays quiet (the trap wins).
- **D3** `IssueBook` key gains `variant: Option<String>` for `stop_on_first = false` checks.
- **D4** `csrf-token-not-validated` keeps its shipped severity `low`.
- **D5** error-dialect: firm is the norm; no "raised" case.

## 14. SC1 review round (2026-12-02, coordinator decisions on the Phase 5 review)

Must-fix (tests first by QA, then the implementer):
- **R1 `time` matcher:** compare the test against the *fastest* baseline sample plus the noise
  term (tentative when the noise term was needed); a baseline whose spread is too wide for
  the threshold ends `Inconclusive("baseline too noisy")`, never `NotMatched`. A delay of
  exactly `threshold_ms` against a quiet baseline fires.
- **R2 budget exhaustion:** a run that hits `max_requests` with payloads (or confirm/raise
  sends) left ends `Inconclusive("budget exhausted")`, never `NotMatched`.
  `json-type-confusion` budget **12 → 20** so a full run fits.
- **R3 `IssueBook` consumer:** the engine's scan path records every issue into the project's
  `IssueBook` and persists it with the scan tasks. The Issues list showing one row per key
  (with an occurrence count) is a UI change → **moved to SC2** (UX review + tutorial gate there).
- **R4 profiles:** no on-by-default built-in profile contains a time-based check;
  `time-blind` leaves `injection-signals`.

Nits taken in the same round: `IssueKey` host lowercased; a repeat with a higher severity
keeps the higher severity; `cache-key-candidate` does not count `X-Cache: MISS` or `Age`
alone; the `reflection-context` raise matches only its own payload's class; `path-traversal`
`corroborate` needs two distinct file markers.

Follow-ups (not SC1): HTML with no `Content-Type` in `reflection-context`; fixed markers vs
stored reflections from an earlier scan (needs `{{nonce}}`, SC5); `confirm` renamed to avoid
the scope-confirm word (rename now, cheap: **`[check.run] recheck`**, in this round); count/order trivia tests;
dotted session cookie names (`connect.sid`); 2xx sign-in in `identifier-enumeration`;
chunked + failed inner decode fallback.

## 15. SC1 re-review nits → follow-ups (2026-12-02; re-review verdict: zero must-fix)

- **Into SC2** (it touches the Issues list and the book anyway): `IssueBook::to_jsonl` has no
  write cap while reads cap at 32 MiB (a large book would be quarantined on the next load —
  cap/rotate on write); `engine/scanner.rs` `write_issues` serialises under the std mutex that
  `record_issues` takes on an async task (snapshot, then serialise outside the lock).
- `time`: a delay of exactly the threshold over a baseline spread between T/10 and T misses
  without a "too noisy" note (should say so).
- Runner: a last payload cut mid-`repeat` by the budget can fail `min_matched` and end
  NotMatched without the "budget exhausted" reason.
- `Raise::applies_to` compares OAST payloads after the Oracle host is planted, so a
  `payloads` filter never applies to them.
- Carried from §14: HTML with no `Content-Type` in `reflection-context`; fixed markers vs
  earlier stored reflections (SC5 `{{nonce}}`); dotted session cookie names (`connect.sid`);
  2xx sign-in in `identifier-enumeration`; chunked + failed inner decode fallback.

## 16. SC2 UX open points, decided (2026-12-02; spec `docs/ux/scanner-issues.md`)

1. The practice row's new state check `issue source is passive` is built in SC2 (tour.md §6.2).
2. No demo-shop change: the shop's `Server: shopd/2.4` banner is what `version-banner`
   flags, so the passive practice step has something real to find.
3. Passive checks are switched by `[scanner] passive = true | false` (default `true`, the
   `passive-baseline` profile); the Settings row group edits that key.
4. A retroactive sweep sends nothing, so it never asks for confirmation (toast only).

## 17. SC2 test-review decisions (2026-12-02; baseline `docs/design/scanner-checks-sc2-baseline.md`)

1. `error-text-in-traffic` docs page → tentative issue (Q6). 2. `credentials-in-url` token on
a GET form → tentative issue. 3. `cookie-flags` preference cookie: low-entropy value → quiet,
high-entropy → tentative (QA's reading). 4. `http-no-https-redirect`: any 3xx whose `Location`
is `https://` on the same host is quiet; the check fires only without such a redirect.
5. `csp-weak` two-header fixture accepted. 6. `form-without-csrf-token`: token detection is
independent of attribute order (quiet with the token in any order). 7. `cors-reflected-origin`
trusted origins come from `[scanner] trusted_origins` (default empty; the stub's
`with_trusted_origins` is the seam). 8. `reflection-inventory` proxy-echo trap N/A accepted.
9. `HistoryStore::for_each_message` gains the row's target/scheme (needed for scope + HTTPS
checks). 10. `IssueKey` gets a passive path (check × scheme/host/port [× item]).
11. Native passive checks report the plan's check ids as `check_id`; surface namespacing stays
internal.

## 18. SC2 part-1 decisions (2026-12-06)

- Plugin `ApiVersion` 1.2 → **1.3** (passive checks gained the optional `observe` method — a
  boundary change).
- A plugin passive check runs **once** per row; its result feeds both the Extensions log and
  the IssueBook (part 2).
- `[scanner] passive` / `trusted_origins` are applied **before** the passive observer is
  registered, so no row is judged with defaults (part 2).
- `trusted_origins` gets a Settings row beside `passive` (part 2, UX spec's Settings group).
- `profile.rs` count test: QA replaces the exact count with "every built-in profile loads and
  resolves".
- Known: part 1's per-check commits compile only together at `aecc8a30` (resumed after a usage
  limit); accepted, the tip is green.

## 19. SC2 review round (2026-12-06; independent review: 5 must-fix; UX: c16/none double cue)

Must-fix (tests first by QA, then the implementer):
- **V1 hostile text:** every server-controlled string in a passive (or plugin) issue's title or
  detail (cookie names, JWT issuer, addresses, parameter names, plugin titles) goes through
  the shared visible-escape model (control/bidi/zero-width → escapes) and is cut to a fixed
  length with `…`, before it reaches `ScanIssueView`.
- **V2 restart re-sweep:** the book persists, per user passive check, the fingerprint it last
  swept with, and each entry's counted-row memory; an unchanged check is not swept at start, and
  an off→on switch re-sweeps without counting rows already counted.
- **V3 load race:** the loaded book is **merged** with whatever was booked in memory before the
  load finished (same key → occurrences/rows/confidence/severity merged), never replaced.
- **V4 notice flood:** a repeat that changes nothing visible sends no notice; notices for one
  key are coalesced; the Issues list keeps a key→row index (no prefix scans, no O(N²)
  `all_rows`); the book is marked dirty only on a visible change.
- **V5 CORS same-site:** no last-two-labels guess and no new dependency. Same-site = the same
  host, or the origin is a subdomain of the request host. Anything else with credentials is
  reported (a lead, as before).
- **UX:** in c16/none, an unfocused list's selected row keeps only `▸` (no reverse bar) — U0.

Nits taken: history sweep pages by bytes (bounded memory), not by 200 rows; at the book cap,
evict the oldest **passive** entry before any active issue; the `PASSIVE_KEEP` trim also runs
while the tutorial is quiet; passive checks read **proxy** rows only (spec §187), not Recast /
Apprentice rows; CORS "reflects any origin" claims only what one exchange shows (wording +
confidence ≤ 0.6 unless two different origins were reflected); lens list at 200 cols spells
`active`/`passive` (UX nit).
Follow-up: a row the passive queue drops never gets its plugin passive checks (counted today).

## 19b. SC2 close (2026-12-07)

SC2 closed at `59b73230`: re-review zero must-fix; QA re-check found QA-2620/2621/2623, all fixed; UX signed off the c16/`none` snapshots (`bcdacaf6`). Gate: fmt/clippy clean, workspace 9261 passed / 0 failed, scanner_gt 739/739. Passive scorecard 121 TP · 0 FP · 103 TN · 0 FN.

Follow-ups (not blocking):
- `tools/scanner` `sel_issue()` rebuilds rows on every read while a selection is held (one extra build per render).
- `dedup.rs` `merge` rebuilds the key map per eviction into a full book (O(n²) worst case at 10k).
- Empty `impl PassiveSlot {}` in `engine/passive.rs`.
- Coalescer pending notices dropped at shutdown (harmless, the book holds them).
- A stalled UI piles up parked notice tasks over time (QA, logged).
- QA-2622 was a test bug (overlay writer race), fixed in the test.

## 20. SC3 test decisions (2026-12-06; baseline `docs/design/scanner-checks-sc3-baseline.md`)

1. **`blind-injection-oast` has no `time` member** (a delay is `time-delay`'s job), so it runs
   in the enabled `oast` profile (R4 holds). Detect is `any(signature, callback)`, with callback
   certain and signature tentative. A delay with no callback and no error text is a miss
   (inconclusive).
2. **One check id** `blind-injection-oast`. Per-family payloads come later as `@file` lists.
3. **Dns-only is low · firm** for both `external-interaction` and `oob-interaction`, because
   resolvers and prefetch leave DNS alone short of certain. Both checks are low and are raised
   to medium on http.
4. **The late mark in the Issues list is UI.** UX writes the spec and the tutorial checklist
   (`docs/ux`) in parallel with the SC3 build.

## 21. SC3 implementation notes (2026-12-06, phase 3)

- **Late hits:** `ScanRunner::run_watched` returns a `LateWatch` for an inconclusive
  out-of-band run. It judges later interactions with the check's `callback` members and
  callback raises only (the in-band responses are not kept); an `all` detect with other
  members leaves no watch. The listen window is the check's wait × 60, at most 10 min.
  The engine polls every 5 s off the UI thread (`engine::scanner::listen_late`); a hit
  reopens the task (`TaskBook::record_late`), books the issue and tells the UI
  (`ScanUpdate::Issue`, `::Interactions`, `::Task`). A deleted task drops the hit. Only
  operator scans listen; an Apprentice `run_check` does not (follow-up). Nothing listens
  after a restart (the labels are in memory only; UX §9 asks for a resume: follow-up).
- **Payload shapes and the fixture mock:** the mock reads labels from the raw request, so a
  label right after a percent-encoded `/` or `@` (`%2Flabel`, `%40label`) is not seen.
  `rendered-fetch` also sends the bare host, `mail-interaction` puts the label in the local
  part too (`<label>@<label>.<domain>`); both are honest shapes for a real target as well.
- **UX review round (SC3):** the insertion dropdown lists an out-of-band check with no
  Oracle as a disabled `needs Oracle` row that opens Settings (UX §3's fallback host).
  There is still **no operator profile picker** (Run profile… does not exist in the TUI;
  `offered_builtin_profiles` is the seam), so the `oast` profile row and its
  `needs an Oracle backend` hint have nothing to live in: deferred until a picker exists
  (UX review 3). The live tip (`late-hit-elsewhere`) is built but its commit waits on QA
  listing the new `Moment` in `tutorial::model` tests' exhaustive list.
- **Still deferred:** the Settings › Oracle line, the smtp envelope line, the `scan: N
  late` status chip and the rail's `late N`; the chapter 6 Look card (chapter steps have
  no "only with an Oracle backend" condition and the demo shop has no Oracle, so the card
  would always be skipped; the checklist line says so).

## 22. SC3 close (2026-12-07)

SC3 closed at `436a24b5` (main 0.3.0 merged in as `f3e4fbe6`). Review: zero must-fix (should-fixes applied: verdict kept while listening, capped listeners holding only id/name/context, shutdown token + monotonic deadline). UX: signed off (`20317340`), its fix round applied, first-visit Scanner tour `scan-oast` and c16/`none` snapshots built for the tutorial gate. QA: QA-2626..2629 found and fixed; disputes settled (canary fixture over-escaped; plan wins on intrusive class and Host). Gate: fmt + clippy clean, workspace 9612 passed / 0 failed, scanner_gt 886/886 (3× without flakes earlier in the round). Scorecard SC3: 44 TP · 0 FP · 46 TN · 0 FN.

Follow-ups (not blocking):
- The `oast` profile hint row has no profile picker to live in (UX-accepted deferral).
- Late-hit listening does not resume after a restart (UX §9).
- Apprentice-started scans do not listen for late hits.
- Chapter 6 has no out-of-band card (the demo shop has no Oracle); the live tip and tour stand in.
- The fixture OAST mock can't read labels after `%2F`/`%40`.
- Load flakes seen, not filed: `pty_startup`, `many_scanned_hosts_in_scope_rebuild_in_linear_time`, apprentice `transport_failures_end_cleanly_and_leave_the_driver_ready`.

## 23. SC4 follow-ups (2026-12-07)

- **Structural `×N` instances by mouse (UX should-fix 7).** A click on a `×N` chip opens an
  instance menu (one row per instance, its subject right), and the wheel over a chip steps
  through its instances. Keyboard-only today (`Tab` / the families menu).
- **SC4 tutorial items (owed, user decision 2026-12-07, option c).** Built but never committed
  (the permission system refused the commit; the user chose to close SC4 without them). Kept
  as `~/Claudes_Stuff/patches/sc4-tutorial-items-7b221343.patch`. Owed: chapter-4 Press on
  `insertion.structural` with a click path, a three-step `insertion-strip` tour, tip
  `forbidden-reveal`, practice `method-change`, plus QA's test-owner changes (headless reveal
  fixture, `tutorial::model` counts, `mouse_tests.rs` row). Recorded exception to the
  CLAUDE.md tutorial gate.
- **80-column hint order (UX nit).** At 80 columns `s repeat · m mark` drop together with the
  structural hint; the hint alone should go first.
- **`forbidden-bypass-path`, `prototype-pollution-server`** are `disabled` until SC5's
  `source = "original"` (SC5 re-enables them).

## 24. SC4 close (2026-12-07)

SC4 closed at `7b221343` (main 0.3.0 merged in as `2ac66519`). Built in narrow passes after a
safety stop on the first implementer (user: "SC4 continue"): SC4.a/b plumbing, the Structural
strip, then the check definitions. Review: 3 must-fix (stale `Content-Length` after body
rewrites, O(n²) name discovery on the UI thread, a check hard-coded to a toy endpoint) — all
fixed. UX: signed off (`3bb66269`). QA: QA-2631..2637 found and fixed; approved. Gate: fmt +
clippy clean, workspace 9629 passed / 0 failed, scanner_gt 830 passed / 22 ignored. Scorecard
SC4: 16 TP · 0 FP · 22 TN · 0 FN (two checks pending SC5).

## 25. SC5 close (2026-12-07)

SC5 closed at `ed26d0153` (main `f5c3d814` merged in as `9df6102c1`). Review: zero must-fix; should-fixes applied (CR/LF never reaches a head, secrets masked after recipe transforms and whole-field for <4 bytes, params dropped when the check is unknown, `pair_a` reset, `diff(b vs a)` required, `//host` URLs). UX: the four must-builds landed (pair/step strips + b-vs-a diff, Check-card params, Parameters row in Rerun with changes…, tutorial tip/tour/last-card row). Coordinator decisions: secret masking by `secret = true` OR a secret-looking name (QA-2649); tutorial chapter-6 step and practice task are `none` (both param checks are intrusive and hidden by default). QA: QA-2641..2649 settled; approved. Gate: fmt + clippy + check-names + capture check clean, workspace 10114 passed / 0 failed, scanner_gt 1141 / 0. Scorecard SC5: 19 TP · 0 FP · 23 TN · 0 FN.

Follow-ups (not blocking):
- Remembered param values last only for the session (QA-2643), not in `scanner-params.toml`.
- Under the lens shell, Settings shows no "more" cue at all after the d25c46e15 fix (QA, non-blocking).
- Process: QA mutation runs only in a temporary worktree with its own target dir.

## 26. SC6 implementation notes (2026-12-07, phase 3; review fix round applied)

- **QA-2800 + review 2:** a test pass the budget cut below what the insertion step declares
  (`parallel` × `repeat`: a narrower race, or fewer repeats) is still sent and judged (a
  match is still an issue), but a miss ends `Inconclusive("budget exhausted · the race / the
  repeats sent k of n …")`. So `rate-limit-missing` never says "never throttled" on fewer
  attempts than it declares (a rerun lowering `max_requests`).
- **Grammar added (all checked at load, all refused in a passive check):**
  - `[check.run] unmodified = true` — every probe is the request under test byte for byte
    (needs `payloads = "@base"` with no `derive`, recipe or scale); the insertion step
    never uses the cookie jar then, so repeats stay byte-exact too. `limit-overrun` uses it
    at the `method` point, which only names where the check is offered.
  - `{{params.<name>}}` inside a `signature` pattern of `[check.detect]` (not in a raise):
    the name must be a declared, required parameter; the members are compiled with a
    stand-in at load and rebuilt per run with the trimmed, regex-escaped value. A value
    that is not UTF-8, or a pattern that does not compile, is `ParamRefused` naming the
    parameter.
  - `refuse_generic = true` on a `signature`: matching **every** response of a set whose
    answers differ — in status, or in the next four letter-only words after the match
    (numbers, ids, balances and tokens skipped) — is a miss with the `TOO_GENERIC` note,
    which the runner reports as inconclusive. Identical answers, or answers that differ only
    by an order id or balance, still match (review 3). The baseline's literal rule "a marker
    matching every response is too generic" would make the TP inconclusive (every racy copy
    really succeeds), hence this reading.
  - `within_set = true` on an `anomaly`: each response is judged against the **other**
    responses of the set (leave one out, at least three), not against calibration; such a
    member does not count as needing calibration (review 1).
  - `[check.params.<name>] min_length` / `one_of` (trimmed, ASCII case folded): a value
    that breaks the rule is `ScanError::ParamRefused` before any send; a default its own
    rule refuses is a load error. (`ParamSpec` is unchanged; the rules live on
    `Check::param_rules`.)
- **Checks:** `limit-overrun` (method, 10 copies `single_packet`, no baseline, ≤20,
  `success_marker` ≥4, `min_matched = 2`, high/firm); `parallel-divergence` (value points,
  8 racing marker copies compared with each other — `within_set` anomaly, no calibration, so
  a page echoing the marker is no lead; ≤10, info/tentative); `rate-limit-missing` (value
  points, baseline + 9 attempts at 5/s = 10, `account_safe` `one_of = ["true"]`, `all` of a
  negated `new_only` throttling signature and a negated "account locked" signature so an
  account locked before the scan is not reported, low/tentative). All `class = "intrusive"`.
- **Profile:** `state-changing` (`checks/state-changing.profile.toml`, the three SC6
  checks, member cap 20, run budget 60) is loaded by `load_intrusive_builtin_profiles` and
  offered by `offered_profiles` only with `intrusive_checks`; it is not in
  `builtin_profile_sources`. `Profile::run` itself never runs an intrusive member (review 4):
  each is `ScanError::Intrusive`, nothing sent. So today the profile is a listing of the
  intrusive set; its checks run one at a time from the insertion dropdown with their
  parameters (`success_marker`, `account_safe`), which a profile run has no form for.

## 27. SC6 close (2026-12-07)

SC6 closed at `ad21475d4` (QA commits to `6074d9878`, main `b8a6fab5` merged in as `fabeefa86`). Tests first in two passes after a safety stop on the first attempt (user: "i trust u bro" → narrower passes): core fixtures `288002d1e`, TUI/Apprentice gating `f6803bcf4`. Review: zero must-fix; should-fixes taken with regression tests first (`0c91d1a3c`): `parallel-divergence` compares the race copies with each other (`anomaly within_set`, no echo false lead); a cut repeat is inconclusive like a cut race; `refuse_generic` ignores ids/numbers after the marker (order-id overruns fire); `Profile::run` refuses intrusive members itself. QA: 17 adversarial cases, 8/8 core mutations caught, scanner_gt 5× (one load flake, QA-2801). Scorecard SC6: 12 TP · 0 FP · 12 TN · 0 FN (3 N/A). Tutorial checklist: `none` — SC6 adds no interactive surface (the checks appear in the existing dropdown only with intrusive checks enabled; the tutorial never teaches enabling them).

Defaults chosen by QA, accepted by the coordinator, open for the user's review: `limit-overrun` offered only at `@method`; `success_marker` required, ≥4 bytes, inconclusive when it matches every response and the answers differ in status/shape; `rate-limit-missing` ≤10 requests incl. baseline, ≤10/s, `account_safe = true` required; `state-changing` kept out of `load_builtin_profiles`.

Follow-ups (not blocking):
- `state-changing` is a listing only: `Profile::run` refuses every intrusive member until a profile picker with a parameter form (for `success_marker`/`account_safe`) and an explicit intrusive opt-in exists.
- The three hexe-tui gating mutations were not run (disk rule: hexe-core-only mutation worktree).
- QA-2801: `t8_seeded_traps_are_deterministic` failed once under load.

## 28. SC7 implementation notes (2026-12-07, phase 3, core)

- **Merge (SC7.a, QA-2802):** `discover_all_points` keeps built-in points (plugin id
  `builtin`) first, then plugin points that overlap no kept neighbour; chain-encoded points
  go to `layered` (≤ 256 per detector). `discover_insertion_points` = its `points`.
- **Encodings:** `Encoding::Chain` splices the payload (encoded by `inner_encoding`, itself
  possibly a chain) into the decoded document and runs the Transmuter `layers`; detectors
  only emit a chain whose untouched value rebuilds the carrier byte for byte. New
  `Encoding::{Xml, PartHeader, GraphqlString { json }}` and `Encoding::decode`
  (`derive::decode_value` delegates). New contexts `body.xml.prolog` (structural),
  `body.multipart.filename`, `body.multipart.type` (real variants, not `Plugin` labels, so a
  broad query never reaches the prolog).
- **Detectors** (`plugin/detectors/`): own strict, iterative JSON scanner (depth 64);
  carriers ≤ 16 KiB (nested, JWT; each layered point keeps a copy of the decoded document),
  GraphQL documents ≤ 64 KiB, XML bodies ≤ 4 MiB. Nested: ≤ 3 percent/base64 layers per
  level, a blob is a JSON container or a form with ≥ 2 pairs (so `q=a%3Db` is none), a
  JSON string carrier nests only when written without escapes. JWT: cookies and
  `Authorization: Bearer`, header must name `alg`, the point's span is the one segment it
  rebuilds. GraphQL: a JSON carrier is spliced as written (offset map through the JSON
  escapes, `GraphqlString { json: true }`), a URL carrier through a round-tripping
  `UrlEncode` mode; a `?query=` without any `%` is not offered (no round-trip-safe layer).
  XML: well-formed documents only (quick-xml, end names checked), no prolog point when a
  DOCTYPE exists, `xmlns` attributes skipped.
- **Plugin matchers (SC7.b):** resolved at load into `MatcherSpec::plugin`
  (`PluginMatcher`), evaluated through the registry; `PLUGIN_UNAVAILABLE` → inconclusive,
  also when the member is negated.
- **Checks (SC7.d):** six built; `reflected-input` is now offered at `cookie.value` (the
  baseline default 2). `upload-filename-reflection` uses an alphanumeric marker (no
  extension: the encoded-echo variant HTML-encodes `.`).
- **Deferred, pending the user:** `jwt-signature-not-verified` and `jwt-expired-accepted`
  (not designed or built in this pass). The JWT *point detector* ships.
- **Test questions for QA:** `error_dialect_xml_fires_inside_a_base64_json_cookie` — the
  fixture sink errors only on `' " \ )`, none of which `error-dialect-xml`'s payloads carry;
  `reflected_input_stays_quiet_inside_a_cookie_that_is_not_echoed` — the twin's page changes
  with the value's length, so the check's `diff` member raises its usual 0.41 lead (same as
  at any other point).

## 29. SC7 close (2026-12-12)

SC7 closed at `30660169a` (+ real-app test `88fe511a7`; main `a79410f2` merged in as `12101a5c3`). Built: QA-2802 fix, `discover_all_points` (built-in wins, separate `layered` list), `Encoding::Chain` + detectors (nested, JWT, XML, GraphQL, multipart metadata), plugin matchers by name, six checks (`xml-external-resolution`, `graphql-introspection-enabled`, `graphql-field-suggestions`, `graphql-alias-batching`, `upload-filename-reflection`, `upload-type-trust`; the last three intrusive), `reflected-input` at cookie values, the Inside strip, Ritual layered points, tutorial tour/tip/last-card row. Review: 2 must-fix + 3 should-fix fixed with regression tests first (Ritual Auto uses the plugin registry; user checks load plugin matchers; XML prolog chip; plugin chain rebuild check; `insertion_host()` request). QA: QA-2803..2808 fixed, 11/13 mutations killed (two survivors are a backup cap behind a holding cap), scanner_gt 5× stable; UX signed off; real-app test passed. Gate: fmt + clippy + check-names clean, capture-ui 356 unchanged, workspace 10509 passed / 0 failed / 54 ignored. Scorecard SC7: 20 TP · 0 FP · 19 TN · 0 FN.

**Deferred (owed), recorded exception:** `jwt-signature-not-verified` and `jwt-expired-accepted` are not built. An automated safety check stopped the implementer while designing them; the coordinator did not reword the task and dropped the two checks from SC7 (user: "go on" to that recommendation). Their 27 tests are kept `#[ignore]`d with the reason; the scorecard lists them as deferred, not FN. The JWT *point detector* is built.

Defaults accepted by the coordinator, open for the user's review: the 15 items in `docs/design/scanner-checks-sc7-baseline.md` (layered names `prefs>lang`, nesting ≤3, ≤256 points per detector, GraphQL checks replace the document, intrusive classes).

Follow-ups (not blocking):
- Discovery runs on the UI thread at reveal (review S5): move it off-thread.
- UX should-fixes: clause cut with `…` and repeated in the dropdown's layers line; tip text keeps "a scan encodes for you"; in `none` drop `=value` before collapsing layers; a `capped 256` snapshot.
- Real-app test: QA-2810 (strips blank after re-entering the reveal until the next event), QA-2811 (dismissing a tour/tip with Enter/Esc also performs the key), QA-2812 (two cut-off texts), QA-2813 (undo with the Ritual Positions pane focused). The tutorial's last-card row was not played by the tester.
- `point_label`/`is_stale` recompute per frame (review nit).

## 30. SC8.a implementation notes (2026-12-12, phase 3)

Scan hints (`docs/design/scanner-sc8.md` §3; tests `cbc458a72`, baseline `scanner-checks-sc8-baseline.md`).

- **Spec:** `[check.hints] name` / `value` (`spec::HintsSpec`, `deny_unknown_fields`; values are `toml::Spanned`, so a bad regex is `CheckLoadError::Invalid` naming `hints.name` / `hints.value` and its line). Compiled like `[check.when]` (`regex::bytes`, same size limits) into `check::Hints`. An empty table and hints on a passive check are load errors.
- **`Check::hinted(point)`:** every declared hint must hold; the name is read whole, the value's first `HINT_VALUE_CAP` (4096) bytes, raw (`base_value`). An anchored value shape (`…$`) is therefore judged on the 4 KiB prefix — it can only mis-rank, never mis-detect.
- **Order:** `CheckRegistry::checks_for_point` sorts stably by (hinted, severity), so registration order holds inside a band; hints are read once per check per call (`sort_by_cached_key`). The filter is untouched: same offered set, no I/O. `checks_for` (context only, no point) is unchanged. The engine's `scanner_checks*` filters keep the order.
- **Built-in hints:** `open-redirect` and `external-interaction` — value is an absolute or scheme-relative URL (also URL-encoded); `object-reference-neighbour` — id-like name **and** a 1–12 digit value; `path-traversal` — file-like name **and** a path or a file name with an extension. Limit of AND-only hints: `next=/account` (a relative path under a redirect-like name) is not suggested for `open-redirect`, since a name-only hint would also fire at `next=5`.
- **Cue:** `menu::Item::cue` (`quick_cast::SUGGESTED` = `suggested`), drawn in `accent` two cells left of the severity tag; the label gives way (cut with `…`), and a row that would keep under 12 label cells drops the cue. A word, so it holds in 16 colours and `none`; a selected row keeps its one style. Shown in the `Checks for …` submenu at a point and for a classified selection; not on the tutorial's flat `Quick scan for …` rows (no room at 80×24), not on the `needs Oracle` held rows, not in the any-check list.
- **Deferred:** the pivot-popup Scan section (design §3); OR between name and value hints.

## 31. SC8.c implementation notes (2026-12-12, phase 3, core)

Stored-input tracer (`docs/design/scanner-sc8.md` §1; tests `9b0ebda21`, baseline `scanner-checks-sc8-baseline.md` "SC8.c").

- **`{{canary}}`:** filled in `runner.rs` beside `{{nonce}}`, one fresh `CanaryId` per probe (payload text, and the `canary` variable for a step or rewrite). A check that plants it must have a non-negated `reflect` member (load error otherwise). Its run needs `ScanRunner::with_tracer(book, canaries)` and a real `ScanId`; without them it ends inconclusive **before anything is sent** (an unwatched marker is never planted).
- **Run:** the plant's own response is never judged; the run ends `inconclusive` · `marker planted in N request(s) · listening for it to surface in a later response`, and leaves a `StoredInputTracer` in the `TracerBook` (also when cancelled: what went out is on the target). `TracerBook::register` adds the scan-owned canaries in one batch **after** the run, so a surfacing inside the same run's own later probes is not seen (the built-in check has one payload).
- **Scan-owned canaries:** `owner: Some(ScanId)`, raw form only; `canary::save` skips them, `CanaryEngine::tab_canaries`/`tab_hits` leave them out, `scan_owned_count` counts them apart. `add_canaries` (and `add_canary`) keep at most 512: the oldest are evicted with their hits; user canaries never are. An evicted canary's watch stays in the book but can no longer be reached by `observe`.
- **Judge (`StoredInputTracer::judge`):** in-scope rows only, response side only, never the plant's own transaction; the token is located by `memmem`, then the check's `reflect` members run over the surfacing response with the full planted payload. Whole payload back → the check's severity and the member's confidence; only the token (context encoded or cut) → `Severity::Info`, confidence 0.5, the token's span as evidence. Evidence order: plant, then surfacing. The raw response is judged (as the canary automaton reads it): a compressed surfacing is not found.
- **Late:** `Issue` has no field for it (test literals build it), so a tracer issue is marked by `hit.matcher_id = builtin.stored-input-tracer`; `Issue::is_late` reads that too. `Issue::late_by` stays the Oracle's; the tracer's delay is `Traced::late_by` (surfacing time − plant time).
- **Insert-time path:** `TracerBook::observe(canaries, scope, row…)` — to sit after the canary engine on the history insert chain: one index lookup for a row without a scan-owned response hit, else the strict scope check on the request head and the judge; one issue per watching scan.
- **Persistence:** `ScanTask::plants` (`PersistedPlant`: token, raw + as-sent payload, plant row, plant time; ≤64 per task, payloads ≤4 KiB, never response bytes) rides `tasks.jsonl`; `TracerBook::rebuild(tasks, canaries)` restores watches and canaries on open, oldest task first. `TracerBook::remove` drops a deleted task's watch and canaries. Listen window = project lifetime, bounded by the 512 cap.
- **Check:** `stored-input-tracer.toml`, `class = "intrusive"`, `<hexeTRACE:{{canary}}>`, `max_requests = 2`, no calibration. `scanner::STORED_INPUT_TRACER_CHECK`, **a built-in** (in `BUILTIN_CHECKS` since the engine pass below): offered only with `[scanner] intrusive_checks`, refused to the Apprentice like every intrusive check (its runner also has no tracer attached).

### 31.1 Engine and Scanner tab (2026-12-12, hexe-tui)

All of the list owed above is built (`engine/tracer.rs`, `TracerSlot`):

- [x] **Run:** `with_tracer` on the quick-scan runner only (`run_scan`), never the Apprentice's. `finish` copies `plants_of` into the task on every way out (also cancelled or failed after a plant).
- [x] **Insert chain:** `TracerSlot` is an `InsertObserver` right after Canary. An empty book costs nothing; a row without a scan-owned response hit costs one index lookup. The judge runs on the inserting thread (one linear pass over one response); the UI is told from a task of its own, so an insert never waits for the UI.
- [x] **Late issue:** each `Traced` → `TaskBook::record_late` (SC3's) → `IssueBook` entry (key from the task's kept spec; a task that kept no request is keyed by target, point and check) → `EngineNotice::ScanLate { task, issue, late_by_ms }`.
- [x] **Decision (coordinator): keyed by the task, no `RequestId`.** A task reopened after a restart has no live request id, so `ScanLate` carries the task-book entry and no id at all (also for a task of this session: one path). The Scanner tab finds the row by the task-book id, keeps the row's own id (`0` for a loaded task), ties the issue row to its task through a side table (`traced`, by `ScanId`), and shows the SC3 badges unchanged: `! late` in the State column and the title's `· N late` (both read `ScanTask::late`, so they survive a restart), `! late ·` on the issue row, the `Late hit · … · {scanner.open_late}` toast, and `scanner.open_late` selects it. The Ran card reads `Matched · late · the planted marker surfaced in another response …`; the detail's note line names both rows (`stored input · planted in #A · surfaced in #B · late +4m`). No new action or key.
- [x] **Listening ends** when the whole marker came back (an issue as severe as the check): the watch and its canaries are dropped. A token-only lead (`info`) keeps the watch; a later raw surfacing **raises** the same task (`issues`, `worst`, `late` + 1, a second issue and notice). The same or a weaker surfacing again changes nothing and writes nothing.
- [x] **Open:** `TracerSlot::rebuild` runs after the task book loads (checks come with the stored tasks, so the registry is not needed) on the blocking pool; tasks whose marker already surfaced whole are not watched again.
- [x] **Delete:** Clear finished prunes the watches (and canaries) of tasks that are gone; a surfacing for a task the book dropped (`MAX_TASKS`) removes its watch then.
- [x] **Hidden:** the Canary tab and the Apprentice's canary `list`/`hits` read `tab_canaries`/`tab_hits`; `CanaryEngine::hits_since` (the entity graph's follower) skips scan-owned hits.

Review should-fixes (fix round, 2026-12-12):

- [x] **Batch removal:** `TracerBook::remove` drops a watch's canaries through `CanaryEngine::remove_canaries` — one automaton rebuild, reindex and notify for the whole watch, not one per plant (`bb034f36d`).
- [x] **Ritual's `◆` flag (QA-2878):** `txns_hit_since`/`has_hits`/`hits_for` leave out scan-owned hits like `hits_since`; the tracer asks `scan_owned_response_hit` instead (`bdbf8db3d`).

Limits: rows recorded between engine start and the end of `rebuild` (the task-book load) are not judged; a task that kept no request and whose check is gone books no `IssueBook` entry (it has no watch either). **Tests owed (QA):** engine tests for this wiring (plant → proxied row → `ScanLate` with both rows; restart → rebuild → late hit names the task; info lead then raw raises; Clear finished drops the watch) and Scanner-tab tests/snapshot for the late row of a loaded task — an implementation pass may not add test files here.

## 32. SC8 close (2026-12-12) — PARTIAL

SC8 closed PARTIAL at `b1f1aa56d` (main `e6aa6214`/merge 62 merged in). Design note `docs/design/scanner-sc8.md`; the user left scope to the coordinator ("I trust you").

Built and QA-approved:
- **SC8.a — scan hints:** `[check.hints]` name/value regexes, `checks_for_point` orders hint matches first then severity (never hides, zero requests), a `suggested` cue (word, 16-colour/`none`-safe); hints on open-redirect, external-interaction, object-reference-neighbour, path-traversal. Review 0 must-fix; UX signed (`docs/ux/scan-hints.md`); tutorial checklist `none` (reorders an existing menu). Reorder-only on the scorecard.
- **SC8.c — stored-input tracer:** `{{canary}}` payload var, a scan-owned canary (hidden from the Canary tab, `canary.toml`, the Apprentice, the graph; 512-cap, oldest evicted), a late-hit watch (SC3 `record_late` + IssueBook, surfacing judged response-only/in-scope/not-own-response, both-transaction store-backed evidence), `stored-input-tracer.toml` class intrusive. Late finding keyed to the task (no RequestId; reopened-task decision). Review 1 should-fix taken (batch `remove_canaries`, QA-2878 Ritual-flag leak) with regression tests; 8/8 mutations killed. Scorecard: 4 TP · 1 info · 0 FP · 0 FN · 3 TN. Tutorial checklist `none` (intrusive check, reuses SC3's late badge; the tutorial never teaches enabling intrusive checks).

**OWED (recorded exceptions):**
- **SC8.b authorization differential + SC8.d identities** — the implementation pass was halted by the automated safety check during read-in (as SC7's JWT checks were). Per the recorded plan the coordinator did NOT reword to evade it and dropped these two, logged as owed. SC8.b's 13 behavioural tests stay `#[ignore]`d with the reason; a future attempt also needs the harness gap fixed (the fixture `InsertionTarget` has no stored owner response — see the "SC8.b deferred" note in `scanner-checks-sc8-baseline.md`).
- **SC8.e backend profile** — deferred by design (no built-in per-family payload consumer; a filter on a fingerprint that can lie is a silent FN).

Follow-ups (not blocking): QA-2879 (rows before the open-time rebuild unjudged, accepted startup-race limit); the review nits (`Surfacing.source` unused; display-only id-0 rows for project-loaded tasks — worth a qa-tester check). No real-app test was run for SC8.c's late badge (reuses SC3's snapshotted path); a qa-tester pass is a light follow-up.
