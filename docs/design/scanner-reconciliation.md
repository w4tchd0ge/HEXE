# Scanner reconciliation report — proposals vs current source

> **Approved opt-in (user 2026-12-19):** offline cracking (e.g. `jwt-weak-hmac-secret`) is allowed as an **opt-in, per-run armed** feature, never automatic; HEXE must watch available resources (CPU, memory, candidate count, wall-clock) and stay within budget, with zero target egress. This is separate from the SR6 active session/token family, which stays unscheduled.


Status: **documentation only, uncommitted.** Research task "HEXE v0.3.1" (2026-12-19).
Reviewed commit: **main `765aac482`** (`docs(ux): user decisions on the post-ST specs…`).
Scanner/matcher/send code is **unchanged since `91d6daea`** (0 commits touching
`crates/` in `91d6daea..main`); all current-state claims below were re-verified
against `main` with `git grep`/`git show` because the `/home/user/HEXE` working copy
is checked out on the stale branch `ui-audit/2026-11-24` — working-tree greps there
read old files (they showed Cargo `0.2.0` and plugin API `1.0`; `main` actually has
Cargo **0.3.1**, MSRV **1.88** (`Cargo.toml` `rust-version`), plugin
**API_VERSION { major: 1, minor: 7 }** (`crates/hexe-core/src/plugin/mod.rs:163`)).

Clean-room guidance: **no `clean-room.md` exists in the repo** (`git ls-files` finds
none). The binding clean-room rules live in `CLAUDE.md` (clean-room Apache-2.0,
never ships working payloads), `docs/design/decisions.md` (NAMES-3: no file names
another proxy product or its hosted services) and `scripts/check-names.sh`, which
enforces NAMES-3 mechanically — including vendor names inside citation URLs. The
`clean-room.md` the supplied proposals refer to is not a repo file; it was not opened.

## 1. Actual scanner architecture (verified at main 765aac482)

- TOML `[check]` documents, `kind = "single" | "sequence" | "passive"`
  (`crates/hexe-core/src/scanner/spec.rs:24`), `deny_unknown_fields` at every level.
  A `single` is a degenerate one-step sequence; one execution path
  (`scanner/mod.rs:9-11`). Payloads dumb (inline / `@file` / `"@base"`), optional
  recipe, `detect` matcher expression (`mod.rs:3-7`; `CheckSpec` `spec.rs:50`).
- Six flat matchers `reflect|signature|diff|time|callback|anomaly` plus
  `plugin:<id>` (`spec.rs:287` `MatcherSpec`); weighted `any`/`all`, `negate`,
  `min_matched`, `max_confidence`, `new_only`, `[[check.raise]]` grade floors.
- Full current TOML anatomy (verified in `spec.rs`): `when` preconditions,
  `raise`, `pair`, `derive`, `params` (incl. `secret`, `min_length`, `one_of`),
  `scale`, `hints`, `dedup`, `description`/`remediation`/`verify`/`references`,
  `class` (`active`/`intrusive`), `disabled`, `run` knobs (`calibrate`, `control`,
  `control_samples`, `stop_on_first`, `corroborate`, `recheck`, `max_requests`,
  `shared_cookies`, `oast_wait_secs`, `require_nonce`, `contrast`, `unmodified`),
  steps with `source = insertion|template|original`, `capture`/`rewrite`,
  `parallel`/`sync`/`repeat`/`rate`.

## 2. Actual passive pipeline and guarantees

- `PassiveRunner` lives at `crates/hexe-core/src/scanner/passive/` (NOT a new
  top-level `src/passive/`). Input view is **`PassiveExchange`**
  (`passive/mod.rs:80`: history row id, `ToolSource`, `Target`, raw request bytes,
  optional raw response bytes) — no `ExchangeView` type exists.
- Runs on the history `InsertObserver` chain beside Canary (`passive/mod.rs:13`,
  `:347`, `:836`); head cap **64 KiB** (`MAX_PASSIVE_HEAD`, `:64`), body cap
  **1 MiB** (`MAX_PASSIVE_BODY`, `:62`) — not the proposed 64 KiB body cap.
- Bounded queue **256 jobs / 32 MiB** (`QUEUE_JOBS`/`QUEUE_BYTES` `:66-68`);
  one worker thread; listeners run outside the book lock on the worker thread and
  must not block (`passive/mod.rs:116-118`). Overload behaviour: a full queue **drops the incoming row and counts it**
  (`PassiveRunner::dropped`, `passive/mod.rs:16-18`, `:351`, `:386-388`) — not drop-oldest.
- Live rows are **in-scope proxied rows only**; scanner/Ritual/Recast/Apprentice
  traffic is excluded — narrower than "all traffic for a target".
- Retroactive `sweep` over stored history (`passive/mod.rs:19`, `SweepReport` `:95`).
- Hits book an **`Issue` in the `IssueBook` first** (`dedup.rs:337`,
  `PASSIVE_POINT` `:133`, persisted `scanner/issues.jsonl`); promotion to
  `FindingDraft` is one-way and human (`outcome.rs:109`, `OriginKind::ScanIssue`).
  No `OriginKind::PassiveScan` exists or is approved; passive issues carry the
  reserved `passive` point, not a new origin variant.
- Native built-ins register on the `passive_check` plugin surface and are rerouted
  into the Issues stream (SC2); plugin passive hits also reach a
  `PluginHitListener` (`passive/mod.rs:119`).

## 3. Actual active runner, verdicts, matchers, OAST, scope, budgets

- Verdicts are **four-state**: `Matched(Issue) | NotMatched | NotApplicable |
  Inconclusive` (`outcome.rs:18`) — not three-state. Required capture missing →
  `Inconclusive` (`mod.rs:25-26`); budget exhausted → `Inconclusive`
  ("budget exhausted", `runner.rs:73`, `:760-767`).
- Scope gate on **every** probe send (`runner.rs:270-273`, `:444-445`); a runner
  without scope does not gate (`:285-289`). Hard per-run budget
  `DEFAULT_MAX_REQUESTS = 200`, override ceiling 1000 (`check.rs:56`, `:65`).
- **OAST is already built (M8/H4)**, not deferred: `scanner/oast.rs` with
  `{{oast.host|url|payload|id}}` (`:8-11`), one minted payload per payload line
  (`:13`), deferred `callback` judging after `oast_wait_secs`
  (`check.rs:79-81`), miss/Oracle-off = `Inconclusive`; built-in OOB checks
  (`oob-interaction`, `external-interaction`, `blind-injection-oast`,
  `mail-interaction` incl. `smtp` channel, `rendered-fetch` late hits,
  `canary-oracle`) and the `oast` profile exist.
- Every probe persists to history as `ToolSource::Scanner` with
  `origin_ref = scan:<id>/check/<id>/step/<id>` and `session_id` (`mod.rs:20-21`).

## 4. Plugin surfaces and limits

- Current `API_VERSION = { major: 1, minor: 7 }` (`plugin/mod.rs:163` on main) —
  not 1.6. Surfaces: passive `inspect`/`on_request`/`on_response`, insertion
  `detect`, plugin matchers in checks (SC7), context menus; **active plugin checks
  stay reserved** (decisions I1/I2). Matchers stay native-only except
  `plugin:<id>` members.

## 5. Conflict register (supplied proposals vs current source)

| # | Proposal claim | Current source (evidence) | Resolution |
|---|---|---|---|
| C1 | New `crates/hexe-core/src/passive/` module | `scanner/passive/` exists (`passive/mod.rs:1-20`) | Rejected: extend the existing module |
| C2 | `ExchangeView` input type | `PassiveExchange` (`passive/mod.rs:80`) | Rejected: use the actual view |
| C3 | 64 KiB body cap | 1 MiB body / 64 KiB head (`passive/mod.rs:62-64`) | Rejected: document actual caps |
| C4 | Drop-oldest queue overload | Bounded 256/32 MiB; full queue drops + counts the row (`:16-18`, `:351`, `:386-388`) | Rejected: document actual behaviour |
| C5 | Worker pool | One worker thread (`:13-19`) | Rejected: document actual shape |
| C6 | "All traffic for a target" | In-scope proxied rows only; scanner/Ritual/Recast/Apprentice excluded | Rejected: document actual filter |
| C7 | Hits become `FindingDraft`s directly | `Issue` in `IssueBook` first; human promotion (`outcome.rs:109`) | Rejected: keep Issue-first |
| C8 | `OriginKind::PassiveScan` open | Only `OriginKind::ScanIssue`; passive point `dedup.rs:133` | Open decision OD-3 (do not assume a new variant) |
| C9 | Callback/OAST deferred to M8 | M8 built (`oast.rs`, `{{oast.*}}`, callback matcher, OOB checks) | Rejected: already-present |
| C10 | Three-state verdict | Four-state incl. `NotApplicable` (`outcome.rs:18`) | Rejected: document four states |
| C11 | Outdated TOML anatomy | Full anatomy present (`spec.rs:50-510`) | Rejected: inventory in §1 |
| C12 | Plugin API 1.6 | **1.7** (`plugin/mod.rs:163` on main) | Rejected: record actual version |
| C13 | Label "v0.3.1" | Cargo `version = "0.3.1"` on main — **matches** | Confirmed (stale checkout showed 0.2.0) |
| C14 | Proposal-local IDs E1-E8, M8, P1-P3, milestones A-D | Collide with existing usage; real approved IDs are **SR1-SR7** (Phase SR, `PROJECT_CHECKLIST.md`) plus SC0-SC8, H1-H4, M5-M8 | Map by meaning; never present proposal labels as approved IDs |
| C15 | Brief allows product names in citations | NAMES-3 + `check-names.sh` forbid vendor names in files **including URLs** | Repo gate wins: citations stay vendor-name-free (see research log) |
| C16 | Roadmap G-labels / milestones M1-M7 | Approved as **Phase SR SR1-SR7** (user 2026-12-19 "approve it as recommended"); G-labels are proposal-local history | Reference SR IDs; G-labels only as history |
| C17 | Open questions from the roadmap | **Decided 2026-12-19** (decisions.md Phase SR line): scan-all yes opt-in after SR2; authenticated scanning yes, secrets masked; smuggling pinned-connection intrusive off-by-default; SR6 session/token family NOT scheduled; DOM out of scope; TLS external tools; citations OWASP/CWE/CAPEC/cheat sheets/research only | Record as decided; do not re-open |

Older design docs (`docs/design/scanner.md` Detector architecture, 3-state verdict)
are historical; current source and binding decisions take precedence (recorded here,
not rewritten).
