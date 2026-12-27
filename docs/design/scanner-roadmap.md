# HEXE scanner roadmap — design proposal

Status: **proposal, docs only.** Nothing here is built; the user approves before any
milestone is scheduled. Written 2026-12-19 against `main` `91d6daea` on branch
`docs/scanner-roadmap`. Every current-state claim was verified in source (file:line
refs below); every proposed check cites public sources (§7), all fetched and
title-checked on 2026-12-19.

Clean-room note: this roadmap is grounded only in HEXE's own code and docs and in the
public sources listed in §7 (OWASP WSTG, Cheat Sheet Series and API Security, CWE
entries, and public security guidance). No commercial scanner is
named, quoted, or used as the organizing scheme; coverage is organized by public
taxonomy (WSTG test ids / CWE), and every check id and name is HEXE's own. HEXE never
ships working exploit payloads: in-box checks carry canaries, templated probe shapes and
minimal non-destructive syntax-breakers (which cannot widen, alter or damage a query), and
real exploit strings come from user files (`payloads = "@file"`). No working payload lists
appear in this document.

---

## 1. Where the scanner stands today (verified at `main` 91d6daea)

**Engine and check format.** A check is a TOML `[check]` document, `kind = "single" |
"sequence" | "passive"` (`crates/hexe-core/src/scanner/spec.rs:24`), deserialized with
`deny_unknown_fields` at every level so a hostile or mistyped check file is a
positioned error, never a panic (`spec.rs:1-8`). A `single` check is a degenerate
one-step sequence — the loader synthesizes the insertion step and the runner always
drives a sequence, so there is exactly one execution path (`scanner/mod.rs:9-11`).
A check layers three orthogonal pieces on the shared send primitive: dumb payloads
(inline, `@file`, or `"@base"` = the point's own value), an optional recipe
(transmutation chain), and a `detect` matcher expression (`mod.rs:3-7`; `CheckSpec`
`spec.rs:50`, steps `spec.rs:477`, run knobs `spec.rs:421`).

**Matchers.** Six flat matchers — `reflect`, `signature`, `diff`, `time`, `callback`,
`anomaly` — plus `plugin:<id>` members (`spec.rs:287` `MatcherSpec`), blended
`any`/`all` with weights, negation, quorums (`min_matched`), confidence caps
(`max_confidence`), `new_only` signatures, and grade raises (`[[check.raise]]`).
Evidence is a store-backed `HitRecord` (transaction ids + byte spans), shared with
findings, Canary and the Apprentice. Calibration sends the original request plus
benign controls so `diff`/`anomaly` judge against a control distribution, not raw
responses.

**Runner guarantees.**
- Scope is enforced strictly on every probe send (`runner.rs:270-273` `with_scope`,
 `:444-445`); a runner without a scope attached does **not** gate, and the producer
 must always attach the project scope (`runner.rs:285-289`).
- A hard per-run request budget: `DEFAULT_MAX_REQUESTS = 200`, user-override ceiling
 `MAX_OVERRIDE_REQUESTS = 1000` (`check.rs:56`, `:65`); exhausting it mid-run yields
 `Inconclusive` with reason "budget exhausted" (`runner.rs:73`, `:760-767`), never a
 silent partial "clean".
- Four-state verdicts: `Matched(Issue) | NotMatched | NotApplicable | Inconclusive`
 (`outcome.rs:18`); a required capture that produces nothing is `Inconclusive`,
 distinct from "no vuln" (`mod.rs:25-26`).
- Every probe exchange is persisted to history as `ToolSource::Scanner` with
 `origin_ref = scan:<id>/check:<id>/step:<id>` and `session_id = scan:<id>`
 (`mod.rs:20-21`; `docs/design/scan-tasks.md` "Built").
- A matched `Issue` promotes one-way to a `FindingDraft` (`OriginKind::ScanIssue`,
 `outcome.rs:109`); the tester promotes, the scanner never writes findings directly.

**Built-in coverage today** (compiled in via `check.rs:2918` `builtin_check_files`):
49 active TOML checks and 10 passive TOML checks under
`crates/hexe-core/src/scanner/checks/`, 17 native passive built-ins under
`scanner/passive/builtins/`, and 7 profiles (`profile.rs:571`, `:587`):
`quick-web`, `reflection`, `injection-signals`, `api-json`, `access-control`, `oast`
(offered only when an Oracle backend is configured), `state-changing` (offered only
with `[scanner] intrusive_checks` on, `profile.rs:600-606`), `passive-baseline`.
Active coverage already includes: reflection family (`reflected-input`,
`reflection-context`, `header-reflection`, `stored-reflection`, `stored-input-tracer`),
error dialects (SQL / XML / template / stack trace), `path-traversal`, `time-blind`,
`time-delay`, `boolean-differential`, open redirect, host-header family
(`host-injection`, `host-override-headers`), access-control family
(`forbidden-bypass-{header,path,method}`, `auth-header-not-enforced`,
`session-not-enforced`, `object-reference-neighbour`, `identifier-enumeration`,
`normalisation-collision`), CSRF/origin (`csrf-token-not-validated`,
`origin-not-validated`), cache (`cache-key-candidate`, `cache-poisoning-confirm`),
GraphQL (introspection, field suggestions, alias batching), JSON/mass-assignment
family, upload handling, `xml-external-resolution`, `prototype-pollution-server`,
out-of-band family (`oob-interaction`, `external-interaction`, `blind-injection-oast`,
`mail-interaction`, `rendered-fetch`, `canary-oracle`), race/rate family
(`limit-overrun`, `parallel-divergence`, `rate-limit-missing`), `parameter-pollution`,
`method-override`, `boundary-input`. Passive coverage already includes: HSTS/CSP/
framing/referrer-policy missing, cookie flags/domain/prefix, CORS (reflected origin,
null origin, wildcard+credentials), cacheable-sensitive, version banners, error text,
internal-address disclosure, source maps, directory listing, secrets and credentials
in responses/URLs, JWT observations, Basic-auth-over-HTTP, password-in-GET,
form-without-CSRF-token, API-description exposure, broad `Allow`, GraphQL surface,
reflection inventory.

**Intrusiveness.** `class = "intrusive"` checks are never offered unless the user
enables `[scanner] intrusive_checks`, and a profile run never executes an intrusive
member even if a profile bundles one (defence in depth, `profile.rs:468-470`).

**Passive engine.** `kind = "passive"` checks judge observed exchanges only — no
payloads, steps or run knobs (`spec.rs:24`). They run on the history `InsertObserver`
chain beside Canary: each in-scope row's head (≤ 64 KiB) plus body (≤ 1 MiB) goes onto
a bounded queue (256 jobs / 32 MiB) to a worker thread (`passive/mod.rs:13-19`,
`:62-67`); a retroactive `sweep` re-reads stored history when a check is added or
edited (`passive/mod.rs:19`, `SweepReport` `:95`). Dedup is per host (or host+path)
through the persisted `IssueBook` (`dedup.rs:337`, `PASSIVE_POINT` `:133`,
`scanner/issues.jsonl`). Book listeners are called outside the book's lock, on the
worker thread, and must not block (`passive/mod.rs:116-118`) — the UI thread never
blocks (architecture rule 5).

**Out-of-band (Oracle/OAST).** A check plants `{{oast.host}}` / `{{oast.url}}` /
`{{oast.payload}}` / `{{oast.id}}`; the runner mints one fresh payload per payload line
through `OastProbe`, waits `oast_wait_secs` (default 10, max 120; `check.rs:79-81`),
and correlates interactions back by payload id into the `callback` matcher
(`mod.rs:35-40`; `oast.rs:8-22`). A miss, or the Oracle off, is `Inconclusive`.

**Scan tasks.** A task keeps a `ScanSpec` — copied base bytes, the insertion point,
the check *as run* with its SHA-256 digest, recipe choice, `RunOverrides`, target —
persisted as `<project>/scanner/tasks.jsonl` (0600, append log, bounded at 200 tasks,
running → interrupted on reload) (`task.rs:13`, `:196`; `docs/design/scan-tasks.md`).
Rerun and rerun-with-changes re-enter through the same scope-attached runner; the
intrusive gate is re-evaluated on every rerun.

**Ground truth.** Phase SC built a test-first harness
(`crates/hexe-core/tests/scanner_gt/`, 762 catalogued fixtures: TP, safe twin, FP
traps, FN variants, dedup, scope, budget) with a generated scorecard
(`docs/design/scanner-scorecard.md`): e.g. SC1 active 127 TP · 0 FP · 117 TN · 0 FN,
SC2 passive 121 TP · 0 FP. Phase rules: fixtures committed failing before the
implementation commit, only QA changes tests, one commit per check.

**Deferred or owed — do not duplicate.** M6 follow-ups (multi-point scan-all, scan
filtering/sort); SC7's `jwt-signature-not-verified` and `jwt-expired-accepted` (owed;
their tests stay `#[ignore]`d after an automated safety check halted the pass —
`docs/design/scanner-checks-plan.md` §SC7 close-out); SC8.b authorization differential
and SC8.d identities (owed, same halt); SC8.e backend profile (deferred by design);
H1/H2 checklist boxes still unticked although built via Phase SC; K3/K8 (native
Oracle server, docs) built and awaiting review; insertion-point discovery still runs
on the UI thread at reveal (SC7 review follow-up item).

**The gap this roadmap fills** (each item has a public source and no existing check):
command / LDAP / XPath injection signals, server-side template evaluation, in-band
SSRF, XXE local-file read, deserialization signals, CRLF response splitting, HTTP
request smuggling, backup and version-control metadata files, cross-domain policy
files, HTTP method probing, web cache deception, session fixation, business-logic
negative values, GraphQL mutations over GET; and passively: MIME-sniffing not
disabled, mixed content, cookies observed over cleartext, weak HSTS, missing
Permissions-Policy.

---

## 2. Engine changes

All changes stay inside HEXE's architecture rules: engine ⟂ TUI (rule 1), raw bytes
authoritative (rule 2), one insertion-point model shared by Ritual and Scanner
(rule 7), nothing auto-sends (rule 9), blocking work off the UI thread (rule 5).

| # | Change | What it enables | Code it touches | Size | Risk | Depends on |
|---|---|---|---|---|---|---|
| G1 | **One shared scan gate.** A single scope+budget object consumed by both the active `ScanRunner` (`runner.rs:273`) and the `PassiveRunner` (`passive/mod.rs:236`), instead of two separate attachments | A scope change mid-engagement applies to live passive judging and active probes alike; one place to audit "nothing out of scope is ever touched" | `scanner/runner.rs`, `scanner/passive/mod.rs`, engine glue | S | low | — |
| G2 | **One request budget per scan.** A scan-level budget account shared by every check in a profile run (today: per-check `max_requests` hard cap `check.rs:56` + profile whole-run `request_budget` ceiling) | N checks × M points cannot multiply past the ceiling; exhaustion still ends `Inconclusive` with a reason | `scanner/check.rs`, `scanner/profile.rs`, `scanner/runner.rs` | M | medium | G1 |
| G3 | **One insertion-point model for the new contexts.** Every new active check declares `contexts` and runs at points of the one `insertion::Context` taxonomy; host/URL-context checks (backup files, methods, policy files) address history URLs through the same `InsertionTarget`, not a second point model | The catalog in §3 needs no parallel targeting system | `scanner/registry.rs` (`checks_for` `:68`, `checks_for_point` `:91`), `insertion/` | M | medium | — |
| G4 | **Nothing auto-sends, made explicit for new surfaces.** Every new check carries `class`; profiles never bundle intrusive members (`profile.rs:468-470`); any scan-all or authenticated run is opt-in and confirm-first; the Apprentice cage is unchanged | The new host/URL and session checks cannot fire without the existing prepare → confirm handshake | docs + `scanner/profile.rs`, engine glue | S | low | — |
| G5 | **Target-level scheduling (scan-all).** A producer that walks the in-scope URLs of a host from history and runs a profile over them, reusing the scope-attached `ScanRunner` per request, off the UI thread, bounded | Host/URL checks (§3 CONF group) run over a whole surface instead of one request at a time | engine `scanner` glue, `scanner/task.rs` | L | medium | G1, G2, G3 |
| G6 | **Pinned-connection send mode.** An F2 `SendEngine` step option that sends two probes over one keep-alive connection with tester-controlled framing bytes | Only `http-request-smuggling` (§3) needs it; intrusive class, local mock targets in tests only | `send/` (F2), `scanner/runner.rs` | L | high | G4 |
| G7 | **Authenticated scanning.** A project credential (checklist item S6) injected as a scan-time check parameter (`[check.params]` already supports `secret = true` masking, `spec.rs` `ParamDeclSpec`); secret values are masked in the persisted task spec | `session-fixation-cookie` and the owed SC8.b authorization differential | `scanner/spec.rs`, `scanner/task.rs`, engine glue | M | medium | S6 (built), G4 |
| G8 | **Passive pair context.** `PassiveExchange` (`passive/mod.rs:80`) gains the exchange's scheme and referring-page context from the stored row, so cross-message passive checks judge observed bytes only | `mixed-content-observed`, `cookie-sent-over-http` (§4) | `scanner/passive/mod.rs`, `scanner/passive/rules.rs` | S | low | — |
| G9 | **Backend profile (optional, later).** Per-host fingerprints select which payload family a check sends — the SC8.e item deferred by design | Fewer wasted probes on injection families | `scanner/profile.rs`, passive fingerprints | M | medium | M3–M4 proven first |
| G10 | **Plugin surfaces unchanged.** New checks ship as built-in TOML; plugin matchers (SC7) can extend detection; no plugin-API change is requested in this roadmap | Third-party checks keep working | docs only | S | low | — |

**How active and passive share the gate, the budget and the point model (G1–G4).**
Today the active runner and the passive runner each take their own scope attachment;
G1 makes the project scope one object both consume, so "in scope" has one meaning for
probing *and* for observing. The request budget becomes one account per scan (G2):
active probes spend from it, passive checks spend nothing by construction (they send
zero requests), and a sweep is bounded by row caps, not by a send budget. The
insertion-point model stays single (G3): active checks place payloads at
`insertion::Context` points; passive checks carry the reserved `passive` point
(`dedup.rs:133`) and never invent points of their own. And nothing auto-sends (G4):
every active run — quick scan, profile run, rerun, scan-all, authenticated run —
goes through the same scope-attached runner behind the existing confirm handshake,
and intrusive checks stay off unless deliberately enabled.

---

## 3. Active check catalog (grouped by WSTG category)

Technique keys: **refl** = reflection, **sig** = error/signature, **diff** = response
diff, **time** = timing, **oob** = out-of-band. Contexts use the `insertion::Context`
taxonomy. Intrusiveness: **safe** / **standard** / **intrusive**. Sources refer to §7.
One small design record per check ships in `docs/design/scanner/checks/<id>.md`.

**WSTG-CONF — Configuration and deployment management**

| HEXE id | HEXE name | Detects | Technique | Context | Intrusiveness | Engine | Sources |
|---|---|---|---|---|---|---|---|
| `backup-file-probe` | Unreferenced backup file served | A backup/old copy of a known URL answers with content | sig + diff | URL (history row) | safe | G3 | S1, S27, S28 |
| `vcs-metadata-exposed` | Version-control metadata directory served | A `.git`/`​.svn`-style metadata path answers | sig | URL | safe | G3 | S1, S28 |
| `crossdomain-policy-probe` | Overly permissive cross-domain policy file | A cross-domain policy file grants untrusted domains | sig | URL | safe | G3 | S4, S33 |
| `http-methods-probe` | Dangerous HTTP method honoured | TRACE/PUT/DELETE answered on a resource that should be read-only | diff + sig | request / host | safe | G3 | S2, S31 |
| `web-cache-deception` | Personalised response cached under a shared URL | A path-confused URL makes a shared cache store a private response | diff | URL / path | standard | G3 | S42, S26 |

**WSTG-INPV — Input validation**

| HEXE id | HEXE name | Detects | Technique | Context | Intrusiveness | Engine | Sources |
|---|---|---|---|---|---|---|---|
| `command-injection-signal` | OS command interpreted from input | Input reaches an OS command interpreter | time + oob + sig | insertion point | standard | oast | S8, S41, S17 |
| `command-injection-intrusive` | OS command interpreted from input (intrusive) | Aggressive shapes (quote breakout, chaining, Windows waits) reach an OS command interpreter | time + oob + sig | insertion point | intrusive | oast | S8, S41, S17 |
| `ldap-injection-signal` | LDAP query altered by input | Input changes an LDAP query's meaning | sig + diff | insertion point | standard | — | S5, S18, S36 |
| `xpath-injection-signal` | XPath query altered by input | Input changes an XPath query's meaning | sig + diff | insertion point | standard | — | S7, S19 |
| `ssti-expression-eval` | Template expression evaluated server-side | A templated arithmetic canary comes back evaluated | diff | insertion point | standard | — | S10, S34 |
| `ssrf-internal-reach` | Internal address fetched through input (in-band) | A URL-shaped input makes the server fetch an internal address, judged in-band | diff | insertion point (URL-shaped value) | standard | — | S11, S32 |
| `xxe-file-read` | Local file disclosed through XML external entity | An XML body input makes the parser read a local file into the response | diff + sig | insertion point (XML body) | standard | — | S6, S29 |
| `deserialization-signal` | Serialized object interpreted server-side | Input reaches a deserializer (error text, type confusion) | sig + anomaly | insertion point | standard | — | S25, S38 |
| `crlf-response-splitting` | Input breaks into response headers | A header-value input injects CRLF into the response head | sig | insertion point (header value) | standard | — | S9, S20 |
| `http-request-smuggling` | Front-end and back-end disagree on message framing | Two probes on one pinned connection desynchronise the back-end | diff (framing) | request | **intrusive** | G6 | S9, S24 |

**WSTG-SESS — Session management**

| HEXE id | HEXE name | Detects | Technique | Context | Intrusiveness | Engine | Sources |
|---|---|---|---|---|---|---|---|
| `session-fixation-cookie` | Session identifier not rotated at login | The pre-login session id still works after authentication | diff (sequence) | sequence (login twice) | standard | G7 | S13, S23, S37 |

**WSTG-BUSL — Business logic**

| HEXE id | HEXE name | Detects | Technique | Context | Intrusiveness | Engine | Sources |
|---|---|---|---|---|---|---|---|
| `negative-value-accepted` | Negative quantity accepted by business logic | A negative/out-of-range value is accepted where the workflow forbids it | diff | insertion point | standard | — | S14, S16 |

**WSTG-APIT — API testing**

| HEXE id | HEXE name | Detects | Technique | Context | Intrusiveness | Engine | Sources |
|---|---|---|---|---|---|---|---|
| `graphql-get-mutation` | State-changing GraphQL operation accepted over GET | A mutation is honoured on a GET request (CSRF-shaped) | diff + sig | request | standard | — | S15, S22, S43 |

---

## 4. Passive check catalog

Same columns minus intrusiveness — passive checks send nothing, so intrusiveness does
not apply. All five judge observed bytes only.

| HEXE id | HEXE name | Detects | Technique | Context | Engine | Sources |
|---|---|---|---|---|---|---|
| `content-sniffing-allowed` | MIME sniffing not disabled | An HTML-capable response lacks `X-Content-Type-Options: nosniff` | header analysis | response header | — | S39, S30 |
| `mixed-content-observed` | HTTPS page loading a cleartext subresource | An https page references an `http://` subresource | request+response pair | exchange pair | G8 | S40, S21 |
| `cookie-sent-over-http` | Cookie observed over cleartext HTTP | A `Set-Cookie` (or Cookie) travels on an `http://` exchange | scheme + header | exchange pair | G8 | S12, S21 |
| `hsts-weak` | HSTS present but weak | HSTS without `includeSubDomains` or with a short `max-age` | header analysis | response header | — | S3, S35, S21 |
| `permissions-policy-missing` | Permissions-Policy absent | A response sets no `Permissions-Policy` | header analysis | response header | — | S39, S30 |

**How passive scanning hooks in without blocking the UI thread.** Live rows arrive on
the history `InsertObserver` chain (`passive/mod.rs:13`, `:347`, `:836`): the runner
copies the head (≤ 64 KiB) and body (≤ 1 MiB) of each in-scope exchange onto a bounded
queue (256 jobs / 32 MiB, `passive/mod.rs:62-67`) and a worker thread judges them;
book listeners run outside the book's lock on that worker thread and must not block
(`passive/mod.rs:116-118`). Retroactive analysis is an explicit `sweep` over stored
history (`passive/mod.rs:19`, `SweepReport` `:95`), also off the UI thread, cancellable
and progress-reporting every 250 rows. Issues are deduplicated per host (or host +
path template) in the persisted `IssueBook` (`dedup.rs:337`), so a missing header is
one issue per host, not one per response. Rendering stays a pure function of state
(rule 4); the UI only polls coalesced notices (rule 5). G8 adds the scheme/referrer
context two of the new checks need, still from stored bytes only.

---

## 5. Milestones (recommended order; each shippable on its own)

Definition of done for every milestone, following the Phase SC rules: ground-truth
fixtures in `crates/hexe-core/tests/scanner_gt/` committed failing first — **matched**,
**not matched**, **inconclusive**, and **budget cap** cases per check (plus FP traps
and FN variants where they apply); checks wired into a profile; docs updated; public
sources listed per check; one commit per check; no working payload strings (canaries
and templated shapes only, real probes via `@file`).

- **M1 — Shared gate, budget and passive pair context (engine only).** G1, G2, G8.
 DoD: scope-change-mid-run test (active + passive), scan-level budget account test
 (profile of N checks cannot exceed the ceiling; exhaustion → `Inconclusive`),
 passive pair-context fixtures. No new checks. Unblocks M2–M5.
- **M2 — Safe host/URL surface checks.** `backup-file-probe`, `vcs-metadata-exposed`,
 `crossdomain-policy-probe`, `http-methods-probe` (G3). DoD: per check the four
 fixture cases against local in-process mock targets; new safe `surface` profile;
 runnable per URL from a history row (scan-all G5 deliberately *not* required).
- **M3 — Injection signal family.** `command-injection-signal`,
 `ldap-injection-signal`, `xpath-injection-signal`, `ssti-expression-eval`,
 `crlf-response-splitting`, `deserialization-signal`. DoD: fixtures incl. error-text
 traps (pages that quote error text must stay quiet — `new_only` signatures);
 wired into `injection-signals`.
 Progress 2026-12-23: `command-injection-signal`, `ldap-injection-signal` and
 `xpath-injection-signal` merged on `next/after-0.4.2` (`7060f0334`);
 `crlf-response-splitting` implemented on `vibe/checks-2` (red → green at base
 `7060f0334`, family filter `sr3`: 96 passed / 0 failed) with the head-anchoring
 fix green (red lease `lease-1a2a41f03fc-3444bf` trap_body_reflection false hit →
 green lease `lease-1a2a42c1e5e-c99bae`); `ssti-expression-eval` record corrected,
 then split per Review 2 into `ssti-expression-eval` (evaluated-product leg,
 signature alone) and `ssti-error-signal` (error-text leg, mode all), both green
 (red lease `lease-1a2a41f03fc-3444bf`: var_big_page/var_fmt_* miss under the
 pre-split config → green lease `lease-1a2a42c1e5e-c99bae` filter `sr3`:
 `ok. 161 passed; 0 failed`); `deserialization-signal` active leg green (red
 unknown-check lease `lease-1a2a43865ff-841156` → green above) — its passive
 companion `serialized-object-observed` is already built on the base. Whole
 `hexe-core` suite unfiltered at `71665f724` (lease `lease-1a2a452773f-44c3ce`):
 exit 0, scanner_gt `ok. 1790 passed; 0 failed`.
 SR3 rework 2026-12-26 (`feat/sr3-cmdi-rework`): `command-injection-signal`
 reworked to the 2026-12-26 payload policy (time + OAST + error-lead shapes; the
 2026-12-22 benign-syntax build is superseded) and the aggressive variants split
 into the new `command-injection-intrusive` sibling (`class = intrusive`, gated
 off by default, refused to the Apprentice). Not wired into any default-on
 profile. Finding: the x2 time-scale corroboration can't run in an OAST-using
 check (the runner defers every payload, bypassing the inline `scale_probe`), so
 the time leg is firm-only and `[check.scale]` is omitted — reported, engine
 unchanged per the item's rule.
- **M4 — In-band confirmation family.** `ssrf-internal-reach`, `xxe-file-read`,
 `web-cache-deception`, `negative-value-accepted`, `graphql-get-mutation`.
 DoD: fixtures incl. safe twins (external fetch refused, file not readable, cache
 keyed correctly); wired into `injection-signals` / `api-json` as fits.
 Progress 2026-12-23 (build-free session, worktree `/mnt/junk/scanner-next`):
 `negative-value-accepted` coded NOT COMPILED/UNTESTED — intrusive class, fixed
 numeric shapes `-1`/`0`/`999999999999` (Review 3), required `success_markers`
 scan-time param, no default profile; red-first procedure in its commit message;
 `xxe-file-read` coded NOT COMPILED/UNTESTED — made-up canary path entity document
 plus plain control document, mode all, value-point plumbing (raw-body XML endpoints
 need an engine send mode — gap in REPORT.md);
 `web-cache-deception` coded NOT COMPILED/UNTESTED — two steps, one suffixed URL
 (insertion step + original step with suffix/cookie rewrites), required
 `personalised_markers` param, mode all (marker + cache-header signatures);
 no-cache-headers reads not-matched not inconclusive, cross-step reference not
 expressible (gaps in REPORT.md);
 `graphql-get-mutation` coded NOT COMPILED/UNTESTED — INTRUSIVE per Elli's
 2026-12-22 decision (record said standard), user-supplied mutation document as
 required param + canary-operation param, re-shape via step rewrites (method →
 GET, param.append query=document, body emptied), mode all (negated diff vs POST
 baseline + canary-name signature + negated errors signature); query-only control
 leg not sent (unjudgeable in-engine — comparator note in REPORT.md);
 `ssrf-internal-reach` coded NOT COMPILED/UNTESTED — Elli's 2026-12-26 fixed
 shapes (a = TEST-NET-1 192.0.2.1, b = 127.0.0.1 ports 9/7 only), standard class,
 boolean-differential pair+diff configuration with default canary controls;
 validator-distinct-error FP class documented not loosened (REPORT.md).
- **M5 — Passive additions.** `content-sniffing-allowed`, `mixed-content-observed`,
 `cookie-sent-over-http`, `hsts-weak`, `permissions-policy-missing` (G8 for the two
 pair checks). DoD: live-row and sweep fixtures, per-host dedup asserted, zero
 network events asserted; wired into `passive-baseline`.
- **M6 — Session family.** `session-fixation-cookie` (G7 authenticated scanning).
 DoD: fixtures with a mock login; secret params masked in the persisted task spec.
 **Gate:** the session/token family (this check, the owed SC7 JWT checks, owed SC8.b)
 was previously halted by the automated safety check — schedule only with the user's
 explicit go-ahead (open question 4).
- **M7 — Protocol level.** `http-request-smuggling` (G6 pinned-connection send mode),
 intrusive, off by default. DoD: fixtures against a local mock front/back-end pair
 only; budget cap asserted; no external targets in tests.
 Design pass 2026-12-26 (build-free session, worktree `/mnt/junk/scanner-next`): the
 record's G6 section now specifies hard pin, exclusivity (connection closed on
 release, never pooled), framing channel (engine-computed framing never from
 payload files), raw response-boundary judging (bare 400 = inconclusive), HTTP/1.1-only
 guard, fixed limits + confirm dialog, CL.TE/TE.CL/TE.TE taxonomy with eight TE.TE
 header-shape categories — NO CODE (G6 is an engine change; a reviewer reads the
 design first).
- **Later / optional:** G5 scan-all (after M2 proves the host/URL checks per-URL),
 G9 backend profile (after M3–M4 show which families matter).

---

## 6. Open questions for the user (one line each, with recommendation)

1. Scan-all over a host's history URLs (G5)? **Recommend:** yes, but opt-in,
 scope-gated and confirm-first, and only after M2 proves the checks per-URL.
2. Authenticated scanning with project credentials (checklist S6, G7)? **Recommend:** yes,
 opt-in per profile, secret values masked in persisted task specs.
3. Smuggling checks behind a pinned-connection send mode, intrusive-only (G6)?
 **Recommend:** yes; local mock targets in tests, never external ones.
4. The session/token family was halted by the automated safety check (owed SC7 JWT
 checks, owed SC8.b, and M6 here)? **Recommend:** the user explicitly re-approves
 that family before M6 is scheduled; this roadmap does not reword those items.
5. DOM/client-side checks (DOM XSS, `postMessage`)? **Recommend:** out of scope until
 a JS engine exists; noted here so the gap is visible.
6. TLS configuration checks? **Recommend:** leave to the external-tools launcher, not
 scanner checks.
7. Per-check design records in `docs/design/scanner/checks/<id>.md`? **Recommend:**
 yes — this proposal ships them there (22 records).
8. Citation policy for check records? **Recommend:** OWASP / CWE / CAPEC / public
 guidance pages and cheat sheets / published research only — no payload repositories
 and no vendor-named sites (the repo's check-names gate forbids them in files);
 this roadmap follows that.

---

---

## 7. Sources (all fetched and title-checked 2026-12-19)

**OWASP Web Security Testing Guide, v4.2 (stable):**
1. S1 — WSTG-CONF-04 Review Old Backup and Unreferenced Files for Sensitive Information — https://owasp.org/www-project-web-security-testing-guide/stable/4-Web_Application_Security_Testing/02-Configuration_and_Deployment_Management_Testing/04-Review_Old_Backup_and_Unreferenced_Files_for_Sensitive_Information
2. S2 — WSTG-CONF-06 Test HTTP Methods — https://owasp.org/www-project-web-security-testing-guide/stable/4-Web_Application_Security_Testing/02-Configuration_and_Deployment_Management_Testing/06-Test_HTTP_Methods
3. S3 — WSTG-CONF-07 Test HTTP Strict Transport Security — https://owasp.org/www-project-web-security-testing-guide/stable/4-Web_Application_Security_Testing/02-Configuration_and_Deployment_Management_Testing/07-Test_HTTP_Strict_Transport_Security
4. S4 — WSTG-CONF-08 Test RIA Cross Domain Policy — https://owasp.org/www-project-web-security-testing-guide/stable/4-Web_Application_Security_Testing/02-Configuration_and_Deployment_Management_Testing/08-Test_RIA_Cross_Domain_Policy
5. S5 — WSTG-INPV-06 Testing for LDAP Injection — https://owasp.org/www-project-web-security-testing-guide/stable/4-Web_Application_Security_Testing/07-Input_Validation_Testing/06-Testing_for_LDAP_Injection
6. S6 — WSTG-INPV-07 Testing for XML Injection — https://owasp.org/www-project-web-security-testing-guide/stable/4-Web_Application_Security_Testing/07-Input_Validation_Testing/07-Testing_for_XML_Injection
7. S7 — WSTG-INPV-09 Testing for XPath Injection — https://owasp.org/www-project-web-security-testing-guide/stable/4-Web_Application_Security_Testing/07-Input_Validation_Testing/09-Testing_for_XPath_Injection
8. S8 — WSTG-INPV-12 Testing for Command Injection — https://owasp.org/www-project-web-security-testing-guide/stable/4-Web_Application_Security_Testing/07-Input_Validation_Testing/12-Testing_for_Command_Injection
9. S9 — WSTG-INPV-15 Testing for HTTP Splitting Smuggling — https://owasp.org/www-project-web-security-testing-guide/stable/4-Web_Application_Security_Testing/07-Input_Validation_Testing/15-Testing_for_HTTP_Splitting_Smuggling
10. S10 — WSTG-INPV-18 Testing for Server-side Template Injection — https://owasp.org/www-project-web-security-testing-guide/stable/4-Web_Application_Security_Testing/07-Input_Validation_Testing/18-Testing_for_Server-side_Template_Injection
11. S11 — WSTG-INPV-19 Testing for Server-Side Request Forgery — https://wstg.owasp.org/v4.2/4-Web_Application_Security_Testing/07-Input_Validation_Testing/19-Testing_for_Server-Side_Request_Forgery/
12. S12 — WSTG-SESS-02 Testing for Cookies Attributes — https://owasp.org/www-project-web-security-testing-guide/stable/4-Web_Application_Security_Testing/06-Session_Management_Testing/02-Testing_for_Cookies_Attributes
13. S13 — WSTG-SESS-03 Testing for Session Fixation — https://owasp.org/www-project-web-security-testing-guide/stable/4-Web_Application_Security_Testing/06-Session_Management_Testing/03-Testing_for_Session_Fixation
14. S14 — WSTG-BUSL-01 Test Business Logic Data Validation — https://owasp.org/www-project-web-security-testing-guide/stable/4-Web_Application_Security_Testing/10-Business_Logic_Testing/01-Test_Business_Logic_Data_Validation
15. S15 — WSTG-APIT-01 Testing GraphQL — https://wstg.owasp.org/v4.2/4-Web_Application_Security_Testing/12-API_Testing/01-Testing_GraphQL/

**CWE entries** (https://cwe.mitre.org/data/definitions/&lt;id&gt;.html):
16. S16 — CWE-20 Improper Input Validation — https://cwe.mitre.org/data/definitions/20.html
17. S17 — CWE-78 OS Command Injection — https://cwe.mitre.org/data/definitions/78.html
18. S18 — CWE-90 LDAP Injection — https://cwe.mitre.org/data/definitions/90.html
19. S19 — CWE-91 XML Injection (XPath) — https://cwe.mitre.org/data/definitions/91.html
20. S20 — CWE-113 CRLF Sequences in HTTP Headers — https://cwe.mitre.org/data/definitions/113.html
21. S21 — CWE-319 Cleartext Transmission of Sensitive Information — https://cwe.mitre.org/data/definitions/319.html
22. S22 — CWE-352 Cross-Site Request Forgery — https://cwe.mitre.org/data/definitions/352.html
23. S23 — CWE-384 Session Fixation — https://cwe.mitre.org/data/definitions/384.html
24. S24 — CWE-444 Inconsistent Interpretation of HTTP Requests — https://cwe.mitre.org/data/definitions/444.html
25. S25 — CWE-502 Deserialization of Untrusted Data — https://cwe.mitre.org/data/definitions/502.html
26. S26 — CWE-525 Use of Web Browser Cache Containing Sensitive Information — https://cwe.mitre.org/data/definitions/525.html
27. S27 — CWE-530 Exposure of Backup File to an Unauthorized Control Sphere — https://cwe.mitre.org/data/definitions/530.html
28. S28 — CWE-538 Insertion of Sensitive Information into Externally-Accessible File or Directory — https://cwe.mitre.org/data/definitions/538.html
29. S29 — CWE-611 XML External Entity Reference — https://cwe.mitre.org/data/definitions/611.html
30. S30 — CWE-693 Protection Mechanism Failure — https://cwe.mitre.org/data/definitions/693.html
31. S31 — CWE-749 Exposed Dangerous Method or Function — https://cwe.mitre.org/data/definitions/749.html
32. S32 — CWE-918 Server-Side Request Forgery — https://cwe.mitre.org/data/definitions/918.html
33. S33 — CWE-942 Permissive Cross-domain Security Policy with Untrusted Domains — https://cwe.mitre.org/data/definitions/942.html
34. S34 — CWE-1336 Template Engine Injection — https://cwe.mitre.org/data/definitions/1336.html

**OWASP Cheat Sheet Series:**
35. S35 — HTTP Strict Transport Security Cheat Sheet — https://cheatsheetseries.owasp.org/cheatsheets/HTTP_Strict_Transport_Security_Cheat_Sheet.html
36. S36 — LDAP Injection Prevention Cheat Sheet — https://cheatsheetseries.owasp.org/cheatsheets/LDAP_Injection_Prevention_Cheat_Sheet.html
37. S37 — Session Management Cheat Sheet — https://cheatsheetseries.owasp.org/cheatsheets/Session_Management_Cheat_Sheet.html
38. S38 — Deserialization Cheat Sheet — https://cheatsheetseries.owasp.org/cheatsheets/Deserialization_Cheat_Sheet.html
39. S39 — HTTP Security Response Headers Cheat Sheet — https://cheatsheetseries.owasp.org/cheatsheets/HTTP_Headers_Cheat_Sheet.html
40. S40 — HTML5 Security Cheat Sheet — https://cheatsheetseries.owasp.org/cheatsheets/HTML5_Security_Cheat_Sheet.html
41. S41 — OS Command Injection Defense Cheat Sheet — https://cheatsheetseries.owasp.org/cheatsheets/OS_Command_Injection_Defense_Cheat_Sheet.html
42. S42 — Web Cache Security Cheat Sheet (covers cache deception and cache poisoning) — https://cheatsheetseries.owasp.org/cheatsheets/Web_Cache_Security_Cheat_Sheet.html

**OWASP API Security:**
43. S43 — OWASP API Security Project — https://owasp.org/www-project-api-security/
