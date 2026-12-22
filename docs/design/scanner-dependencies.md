# Scanner engine-dependency map (verified at main 765aac482)

> **Approved opt-in (user 2026-12-19):** offline cracking (e.g. `jwt-weak-hmac-secret`) is allowed as an **opt-in, per-run armed** feature, never automatic; HEXE must watch available resources (CPU, memory, candidate count, wall-clock) and stay within budget, with zero target egress. This is separate from the SR6 active session/token family, which stays unscheduled.


Status: **documentation only, uncommitted** (2026-12-19). States: `already-present`,
`partial`, `missing`, `unclear` — each with source evidence. Scanner code unchanged
since `91d6daea`. "Approved" refers to user decisions recorded 2026-12-19
(decisions.md Phase SR line; Phase SR items SR1-SR7).

| # | Proposed extension | State | Evidence | Mapping |
|---|---|---|---|---|
| E-1 | Payload variable interpolation in template steps | **already-present** | `send/vars.rs:5` (`payload.*` grows as steps capture); `spec.rs` `StepSpec` | built (SC5) |
| E-2 | Self-contained default request templates for single checks | **missing** | template steps exist (`send/step.rs:29` `StepSource::Template`) but a `single` synthesizes an insertion step over the request under test; no per-check default-request field in `spec.rs` `CheckSpec` | unmapped proposal |
| E-3 | Target-level scheduling (point/request/host/URL) | **partial** | `InsertionTarget` + per-point quick scan exist (`scanner/mod.rs` export, `runner.rs`); no host/URL scan-all producer | approved as opt-in "SR later" (G5 scan-all, user 2026-12-19, after SR2); UI waits for ST5 |
| E-4 | Connection pinning across sequence steps | **partial** | keep-alive reuse built: `SendMode::SequenceSharedConn` (`send/engine.rs:367`, `:423`); framing-controlled pinning for smuggling not built | approved SR7 (G6), intrusive, off by default |
| E-5 | Authenticated scanning and session replay | **missing** (approved decision) | no credential machinery in `scanner/` (grep: only check TOMLs mention credentials) | approved 2026-12-19 (G7): project credentials yes, secrets masked; implementation pending |
| E-6 | Issue dedup and consolidation | **already-present** | `dedup.rs:337` `IssueBook`, `PASSIVE_POINT` `:133`, persisted `scanner/issues.jsonl` | built (SC1/SC2) |
| E-7 | Intrusiveness tagging and profile gating | **already-present** | `spec.rs` `class`; `profile.rs:468-470` never runs intrusive members; `[scanner] intrusive_checks` gate | built (SC6) |
| E-8 | OAST payload minting and callback correlation | **already-present** | `oast.rs:8-22` (`{{oast.*}}`, one mint per payload line), `mod.rs:35-40`, `callback` matcher; OOB checks built (SC3) | built (M8/H4) — the proposal's "deferred to M8" is stale |
| E-9 | Required capture → inconclusive | **already-present** | `spec.rs` `CaptureSpec.required`; `mod.rs:25-26`; `runner.rs:1120` | built (M5) |
| E-10 | Budgets: count / rate / concurrency / size / time | **mostly present; time partial** | count: `check.rs:56` + `runner.rs:760-767`; rate: `spec.rs` `StepSpec.rate`; concurrency: `parallel`/`sync`; response size: `net/client.rs:62` `max_response_body` (default 64 MiB `:291`); scan-wide time budget: **not found** in `scanner/` (only `oast_wait_secs` `check.rs:79-81` + client timeouts) | scan-wide `max_duration` = unmapped proposal |

## Ordering of net-new documentation by verified dependencies

1. **No engine dependency** (current engine suffices): `code-injection`,
   `ssi-injection`, `debug-page` (passive), `viewstate-without-mac` (passive),
   `robots-txt` and `jwk-disclosure` need only G3 URL targeting (approved SR2
   machinery), `debug-endpoints` (G3).
2. **Depends on SR1 (G8 pair context)**: `referer-leakage` (passive pair
   correlation).
3. **Depends on SR1 + intrusive gating**: `xml-entity-expansion` (intrusive class,
   existing gating suffices; no new engine work).
4. **Depends on new schema + consent (OD-1/OD-2)**: `jwt-weak-hmac-secret`
   (offline kind) — blocked until the offline architecture is decided.
5. **Deferred pending capability/source**: `path-relative-stylesheet` (both kinds,
   OD-9 source access), `client-side-desync` and `hidden-http2` (OD-8 capability
   verification), `known-cve` (OD-7 curation policy), `jwt-weak-alg` (SR6 not
   scheduled — user go-ahead required).

Proposal-local labels (E1-E8, milestones A-D, P1-P3) are mapped by meaning above and
are **not** approved project IDs; the approved IDs are SR1-SR7 plus SC0-SC8/H1-H4/M5-M8.
