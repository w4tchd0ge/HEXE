# Comparer, Logger & Findings

*Part of the [HEXE wiki](../Home.md). See also [Architecture](../01-Architecture.md) ·
[Tutorials](../10-Tutorials.md).*

Three small tools that share one idea: **the engagement's evidence already lives in the
store — these are views and distillations of it, not new copies.** The **Comparer** diffs
two raw buffers byte-exactly; the **Logger** is the unified traffic log across every tool;
**Findings** is the curated, reportable stash of vulnerabilities with pinned evidence.

---

## Comparer

### Purpose

Answer "what changed between these two responses?" on **raw bytes** — never on a decoded or
reflowed view — so the highlighted ranges line up with the real message a tester will quote.

### How it works

`hexe_core::compare::compare` reads two byte slices (item 1 = left, item 2 = right) and
returns `Hunk`s whose ranges are byte offsets into each side (`hexe-core/src/compare/mod.rs:1`).
A hunk is one difference — `Modified`, `Removed`, or `Added` — and everything *between* two
hunks is equal and the same length on both sides, so the hunks alone describe the whole
alignment. Two **modes**: `Bytes` diffs byte-by-byte; `Words` first splits each side into
tokens (runs of word bytes — letters, digits, `_`, any byte ≥ 0x80 so UTF-8 stays whole —
plus each other non-whitespace byte alone), diffs the tokens as units like git's word diff,
then compares the bytes between matched tokens, so a changed word highlights whole and a
whitespace-only change still shows.

The engine underneath is a **hand-rolled linear-space Myers diff with a deterministic work
budget** (`compare/myers.rs:1`): divide-and-conquer middle-snake search, `O(D)` memory,
with the diagonal-search depth capped at `D_LIMIT` and recursion at `MAX_DEPTH`. When the
budget runs out the sub-problem is reported as one changed region and the result marked
*coarse* — still correct (equal regions really are equal), just not minimal. A cancellation
flag is read every `CHECK_EVERY` units. Adversarial input therefore costs **at most the
budget plus linear prefix/suffix scans**.

In the TUI (`hexe-tui/src/tools/comparer/mod.rs:1`) items are byte copies added by *Send to
Comparer* from any editor (the selection, else the whole message), from Proxy history and
Ritual rows, or by paste. The diff shows in two read-only editors with differences drawn as
`OverlayKind::Change` overlays; scrolling and *Next/Previous difference* move both sides in
lock-step. Small pairs run inline (`CompareJob::run_inline`); larger ones go to the engine's
blocking pool and only the latest request counts.

### Design choices & rationale (WHY)

- **Own Myers, not `similar`.** HEXE needs *deterministic, testable caps* (a byte budget),
  not `similar`'s only bound — a wall-clock deadline that makes a huge diff non-reproducible
  across machines (CLAUDE.md, "Comparer diff"). Coarse-but-correct beats slow-or-flaky.
- **Byte offsets, not display positions.** Rule 2 (raw bytes authoritative): a diff a tester
  pastes into a finding must index the same bytes the editor selects and the scanner injects.

---

## Logger

### Purpose

One searchable log of **every HTTP request from every tool** — proxy, Recast, Ritual — with
a Tool column, costing no extra disk.

### How it works

**One store, many views.** The proxy, Recast and Ritual already record every exchange into
the project's history store, each row tagged with its `ToolSource`
(`hexe-core/src/history/mod.rs:85`). Proxy history is the view over `source = proxy`; the
Logger is the view over *all* sources. A "view" is a `HistoryBase` carried on the queries
(`history/query.rs:150`): a set of `ToolSource`s plus hidden id ranges. Nothing is stored
twice, so a Ritual attack's thousands of requests are logged for free (Ritual keeps them
anyway — its results reopen their requests from the store).

**Pause and Clear** change what the Logger *shows*, never what the project *keeps*: they are
session-scoped `hidden_ids` ranges in the `HistoryBase`, so the store filters them and the
counts stay exact (`history/query.rs:155`). Pause leaves the requests recorded while paused
out of the view; Clear hides everything logged so far; *Show cleared and paused requests*
brings them back. The table is the shared, virtualised, keyset-paged `HistoryTable`, filtered
by `host:`/`method:`/`status:`/`source:` terms and source chips
(`hexe-tui/src/tools/logger/mod.rs:1`). (Per CLAUDE.md, schema migrations rewrite legacy
`repeater`/`intruder` source tags to `recast`/`ritual`.)

### Design choices & rationale (WHY)

- **A view, not a second store.** Duplicating traffic into a Logger table would double disk
  and risk drift; tagging the one store by `ToolSource` and projecting it keeps a single
  source of truth and exact tallies (CLAUDE.md, "Logger (G3)").
- **Pause/Clear as hidden id ranges.** The tools still need those rows (Proxy history, Ritual
  results), so the Logger must never delete — hiding by id range is reversible and leaves the
  counts honest.

---

## Findings

### Purpose

The tester's curated, reportable output: a `Finding` is a *statement* ("Stored XSS in
/profile `bio`, High, CVSS 4.0 …") with pinned evidence that survives even if the traffic it
came from is later cleared. **There is no report generator** — findings are a
Markdown/evidence stash you export for a real reporting tool (SysReptor); see the memory note
"No report generator".

### How it works

A `Finding` (`hexe-core/src/findings/mod.rs:1`) carries a title, `Status`, `Severity`
(derived from the `Cvss4` score when a vector is set, hand-chosen otherwise), affected
`Asset`s, Markdown description/risk/remediation, `Reference`s, tags and ordered `Evidence`.
Ids are UUIDv7; each project also numbers findings `F-1`, `F-2`, … (never reused). Storage is
`<project>/findings.sqlite` (0600, WAL, `application_id` `"hxfi"`). **Evidence bytes are
copied into ref-counted, content-addressed blobs**, so clearing history never touches a
finding; a history id is kept only as provenance. Over-cap input is *refused* with a typed
`ValidationError`, never truncated — except evidence pinned from a tool, kept as a cut prefix
with a `*_truncated` flag so a finding can still be filed against a 50 MB download.

**CVSS 4.0 (V1).** A `Cvss4` can only be built by parsing a vector string or by changing one
metric of another; the score is always *computed*, never typed (`findings/cvss.rs:1`).
Validation is HEXE's own and strict — prefix `CVSS:4.0`, case-sensitive keys/values, unknown
or duplicate or missing-mandatory metrics rejected — and the stored vector is canonicalised
(spec order, `X` dropped) so two spellings compare equal. **Only vectors HEXE has already
accepted** are then handed to RustSec's `cvss` crate for MacroVector scoring (CLAUDE.md,
"CVSS 4.0 (V1)").

**Issue → FindingDraft (from the scanner).** A scanner `Issue` promotes *one-way* to a
`FindingDraft` (`OriginKind::ScanIssue`) carrying the matcher's evidence
(`hexe-core/src/scanner/outcome.rs:2`); scanner issues stay separate automated output and
*convert* into findings rather than being findings.

**Export (V5).** `findings/export.rs:1` writes Markdown (one file, or a directory with one
file per finding) and the `hexe.findings/v1` JSON document, atomically and owner-only.
Because finding text is attacker-influenced (a title prefilled from a request path, a pasted
payload), the Markdown escaping is **renderer-independent**: one-line fields are fully
escaped (`&`/`<`/`>` → entities, every other inline-meaning ASCII backslash-escaped), evidence
goes in fences HEXE re-emits itself with `\xNN`/`\u{…}` escapes, and the shared
`hexe_core::redact` masks auth/cookie header values **on a copy** (highlights touching a
redacted value are dropped). Import refuses any id collision — no silent duplication, ids stay
stable.

In the TUI (`hexe-tui/src/tools/findings/mod.rs:1`): a **Findings** list (virtualised),
**Detail**, and a **Viewer** (Markdown editor or read-only C3 evidence viewer with highlights
as overlays). Everything goes through the engine's request-id `api` — the UI never touches
SQLite. Edits save one update at a time against the version they're based on; a **conflict**
reloads and says so, never overwriting. *Create finding from this* arrives as
`AppRequest::CreateFinding`, and a debounced duplicate probe (V4) may offer Open or **Merge
evidence**.

### Design choices & rationale (WHY)

- **No report generator; stash + export instead.** Reports belong in a dedicated tool
  (SysReptor); HEXE's job is to make *clean, structured, redacted* findings and get out of the
  way — V7 was dropped on purpose (memory: "No report generator").
- **Content-addressed evidence blobs.** Evidence must outlive the traffic it was pinned from;
  copying bytes into ref-counted blobs decouples a finding's integrity from history retention
  (`findings/mod.rs` Storage).
- **Validate-then-score CVSS.** Feeding a scoring crate only canonical, HEXE-validated vectors
  means the score is reproducible and a malformed vector is a clear typed error, not a wrong
  number (`findings/cvss.rs:1`).
- **Escape as attacker text.** Findings are quoted into GitHub/GitLab/pandoc/IDE previews;
  renderer-independent escaping + our own fences guarantee a pasted payload can never run or
  reshape the document (`findings/export.rs` Markdown escaping).

---

## Use cases

- **Spot-the-diff:** send two Recast responses (toggled one header) to the Comparer, jump
  difference-to-difference to confirm a reflected-value change.
- **Audit trail:** open the Logger, filter `source:ritual status:500` to find which attack
  payload broke the server, Enter to open the exact request.
- **File and export:** *Create finding from this* on a scanner issue or a proxy row, set a
  CVSS:4.0 vector (severity derives itself), export redacted Markdown into SysReptor.

---

## See also

- [Architecture](../01-Architecture.md) — raw-bytes rule, the `EngineHandle` `.findings()`
  API, the `AppRequest::{SendToComparer,CreateFinding,AddEvidence}` inter-tool effects.
- [Transaction store](store.md) — the one history store the Logger views and findings pin from.
- [Scanner](scanner.md) — where an `Issue` and its matcher evidence originate.
- [Tools, Target & Services](tools-target.md) — tool discoveries that become findings.
- [TUI shell](tui-shell.md) — the editor overlays, virtualised tables and dialog plumbing.
- UX specs: [`docs/ux/comparer.md`](../../ux/comparer.md),
  [`docs/ux/logger.md`](../../ux/logger.md), [`docs/ux/findings.md`](../../ux/findings.md) ·
  [`docs/FINDINGS.md`](../../FINDINGS.md).
- Decision log: [`CLAUDE.md`](../../../CLAUDE.md) — Comparer diff, Logger (G3), CVSS 4.0,
  Findings export (V5).
