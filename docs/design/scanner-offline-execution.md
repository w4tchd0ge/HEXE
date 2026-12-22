# Offline execution architecture (proposal)

> **Approved opt-in (user 2026-12-19):** offline cracking (e.g. `jwt-weak-hmac-secret`) is allowed as an **opt-in, per-run armed** feature, never automatic; HEXE must watch available resources (CPU, memory, candidate count, wall-clock) and stay within budget, with zero target egress. This is separate from the SR6 active session/token family, which stays unscheduled.


Status: **proposal, documentation only, uncommitted** (2026-12-19, main `765aac482`).
Nothing here is built; the `offline` kind is a proposed schema extension (OD-1) and
its consent model is OD-2 — see `scanner-open-decisions.md`.

## 1. Why offline analysis is distinct from passive observation

- **Passive observe** (built, SC2): pure, bounded inspection of one observed
  exchange (`PassiveExchange`, `passive/mod.rs:80`) on the history insert-observer
  chain; head 64 KiB / body 1 MiB caps; 256-job/32 MiB bounded queue; one worker
  thread; automatic execution allowed. Zero target traffic by construction.
- **Offline analyze** (proposed): bounded computation over *stored artifacts and
  user-supplied material* — possibly many exchanges, local files, candidate lists.
  No target traffic either, but potentially significant CPU, memory, file and
  privacy implications (e.g. speculative HMAC secret recovery,
  `checks/jwt-weak-hmac-secret.md`). Because the cost and privacy profile differ,
  offline jobs need their own worker, budgets and consent gate — they must not run
  inside the passive worker (which must stay bounded and non-blocking,
  `passive/mod.rs:116-118`) or inside a short-lived Rhai hook (per-call op/time
  budget unsuited to candidate search).
- **Active probe** (built): generated requests through the engine-mediated send
  path with scope, budgets, rate limits, cancellation and explicit execution
  decisions.

"Automatic" is a **trigger policy, not an execution kind**: passive checks may run
automatically; offline jobs may be queued automatically only after explicit arming;
active checks may run automatically only inside an explicitly confirmed/armed scan
profile. A passive or offline result must never trigger active probes by itself.

## 2. Zero-target-egress guarantee

The offline runner holds **no network client** — no `net::Client`, no OAST handle,
no resolver. It reads the project history store and user-supplied local files only.
Validation asserts zero network events for every offline run (loopback sink sees
nothing), mirroring the apprentice cage's proven zero-accept pattern. Prohibited
unconditionally: contacting the target, fetching a JWKS, following `jku`/`x5u`
URLs, sending modified tokens.

## 3. Input artifact and candidate-source model (OD-2, open)

- Artifacts: stored history rows (raw bytes authoritative, rule 2), decoded views
  computed read-time; user-supplied local files (candidate lists, key material).
- Candidate sources (proposed): explicit user file (`@file`), project-scoped string
  list, keychain-referenced material via the S6 secrets gate. Never implicit
  crawling, never network-sourced candidates.
- Every input is size-capped before allocation; hostile files never panic
  (no-panics-on-untrusted-input rule).

## 4. Explicit consent and scope model

- Offline jobs require **explicit arming per run** (a deliberate user action);
  they are never default-enabled, never part of a profile, never triggered by a
  passive hit.
- Scope: offline jobs read only in-scope project artifacts; out-of-scope rows are
  excluded exactly as the passive filter excludes them.
- Speculative secret recovery additionally requires a per-check consent line
  naming the privacy implication (candidate material may contain secrets).

## 5. Budgets (proposed values, OD-2)

Candidate-count cap, HMAC/operation cap, CPU-time cap, memory cap, input-byte caps,
wall-clock cap. Budget exhaustion is always `Inconclusive` with a reason — never
reported as proof of absence or strength (RFC 7518 §3.2 key-size requirement makes
"absent from wordlist" meaningless as a strength claim).

## 6. Cancellation and fault containment

One cancellation token per job; cancel drops in-flight work immediately. Per-check
fault containment: a panicking check or parser is contained (rule 6 terminal
guarantee untouched); a failed check never aborts sibling jobs. Offline work runs
on the blocking pool / own worker — never the UI thread (rule 5).

## 7. Secret redaction and evidence retention

Recovered secrets never appear in titles, details, logs or stored evidence; evidence
stores a keyed hash plus the candidate-file index. Promotion to a finding is a
manual flow that reveals the secret only on explicit user action. Candidate files
are read locally, never logged, never uploaded. Nothing secret is ever committed
(repo rule: never commit captured traffic, tokens, recovered secrets, project files
or CA keys).

## 8. Offline results and active scans

An offline (or passive) result may **propose** a scan task — a draft the user
reviews — but never enqueues a network probe. Any active follow-up goes through the
ordinary prepare → confirm → run path with per-probe scope re-checks
(`runner.rs:444-445`). See `scanner-automatic-scan.md`.
