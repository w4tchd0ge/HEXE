# SC8 design note — architecture-only ideas

Recon at `37cdc7966` (2026-12-12), read-only. For the user's review before any engine
work beyond SC8.a. Source: `docs/design/scanner-check-ideas.md` §8.

## Findings that change the plan

- §8.3 (retroactive sweep) is already built in SC2 (`PassiveRunner::sweep_with`). SC8 has four ideas.
- Canary forms cannot carry the tracer's verdict: a `cnry_` token is base62, so its raw and
  entity-encoded forms are byte-identical. The verdict must come from the bytes planted around the token.
- S6 has no web-session identity (`CredKind` = Password, NtlmHash, Token, KeyFile). Only `Token` maps onto a header.
- S6 says secrets are never in SQLite, but every probe is recorded in history: a keychain token sent in a probe would land there.
- No backend profile exists, and no built-in check has per-family payloads, so a backend filter has nothing to filter.
- `[check.when]` already has `name`/`value` regexes and the registry already sorts the dropdown: hints are nearly free.

## 1. Stored-input tracer (M)

A check plants a unique marker; if it surfaces later in any recorded transaction, an issue is
raised with the plant and the surfacing as evidence.
- Reuse: `CanaryEngine` finds the token; a `late.rs`-style watch judges it (template: `LateWatch`,
  `TaskBook::record_late`); the check's `reflect` member runs over the surfacing response with the full
  planted payload; the issue goes to the `IssueBook` and reopens the task; plants persist in the task book.
- New: payload variable `{{canary}}`; `Canary.owner: Option<ScanId>` (not saved to `canary.toml`, hidden
  from the Canary tab; raw form only); batch `add_canaries`; `stored-input-tracer.toml`, class intrusive;
  a "late" badge as in SC3.
- Tests: TP (surfaces raw on a second URL through a proxy row, later on the test clock); safe twin
  (entity-encoded → info); FP traps (echo in the plant's own response; marker in a later request; dynamic
  page); FN variants (nested JSON, cookie, scanner row); tab count unchanged; watch survives a restart.
- Risks: stores data on the target → intrusive, off by default; cap scan-owned canaries (512, oldest
  evicted); judge only in-scope rows.
- Decisions: listen window = project lifetime (recommended) or `MAX_LISTEN`; scan-owned canaries behind
  a filter in the Canary tab — recommend no.

## 2. Authorization differential (L; the `none` identity alone S–M)

Replay chosen history rows as identity B and flag rows where B gets the owner's answer.
- Reuse: one TOML check at an SC4 structural point with a negated `diff`, `control = "repeat"`,
  `when.status` (shape of `session-not-enforced`); the batch is N ordinary `scan_quick` requests, one
  task per row; dedup by path template in the `IssueBook`; `redact::SECRET_HEADERS` names what to strip.
- New: `[check.identity]` step rewrite (strip credential headers, apply B); `ScanSpec.identity =
  none | row:<HistoryId> | cred:<CredentialId>` (ids only, never bytes); an `IdentitySource` resolver
  handed to the runner like `OastProbe`; handle call `scan_rows(rows, check, identity)`; UI: a Logger
  multi-select action + identity picker (UX spec + tutorial gate).
- Tests: TP (B gets the same body); safe twin (403); FP traps (public row: one extra anonymous probe,
  same answer ⇒ NotApplicable; dynamic; a 200 "please log in" page); FN variants (JSON API, cookie
  identity, header identity); zero out-of-scope requests; secret sweep over log, task book, issues,
  notices, Apprentice output.
- Risks: FPs on public or per-user-identical pages (tentative, with `verify` text); cap 50 rows × 5
  requests; GET/HEAD only (other methods intrusive); `cred:` probe rows recorded with the injected
  header redacted; scrub evidence and error text; the Apprentice refuses `cred:` identities.
- Decisions: identity sources — `none` + donor history row first, S6 `Token` after (recommended);
  redact `cred:` probe rows (recommended; a recorded exception to "raw bytes authoritative") or do not
  offer `cred:`; graph "also answers for B" edge — defer.

## 3. Scan hints (S)

A check declares the name and value shapes it suits; matching checks lead the dropdown.
- Reuse: `CheckRegistry::checks_for_point` gains a sort key (hint match, then severity); regexes as `WhenSpec`.
- New: `[check.hints] name = "regex"`, `value = "regex"`; `Check::hinted(point)`; hints on
  `open-redirect`, `external-interaction`, `object-reference-neighbour`, `path-traversal`; a "suggested" cue.
- Tests: `next` holding a URL ranks both checks first; `next=5` leaves the order unchanged; a param
  named `name`; bad regex = positioned load error; huge value capped; zero requests.
- Risks: reorders only — cannot cause an FP or FN.
- Decisions: hints never hide a check (recommended); pivot-popup Scan section — defer.

## 4. Backend profile (S–M, no built-in consumer)

A per-host family derived from passive fingerprints; checks declare `backends`.
- If built: a pure function over the `IssueBook`'s passive entries; rank and annotate, never hide
  (a wrong fingerprint that filters is a silent FN).
- Decision: defer until per-family payload lists exist (recommended).

## Recommended split, in build order

1. SC8.a — hints (S).
2. SC8.b — authorization differential with the `none` identity + the row batch (M). No secrets.
3. SC8.c — tracer (M).
4. SC8.d — identity B: donor row, then S6 `Token` with redaction (M).
5. SC8.e — backend profile, rank-only (S), optional.

Cut or defer with least loss: SC8.e; the pivot Scan section; graph reverse enrichment; the S6 `Token`
identity (a donor row covers most use).

Should not be built: backend profile as a filter; Password/NTLM/key-file credentials as identities
(would need a login-flow engine); Canary-form-based verdicts; §8.3 (already done).

## Decided (2026-12-12)

The user left the choice to the coordinator ("I trust you"). Coordinator decision: build SC8.a, SC8.b,
SC8.c and SC8.d in that order with the recommended defaults above; defer SC8.e (backend profile), the
pivot Scan section and the graph "also answers for B" edge. SC8.d builds the donor-row identity first;
the S6 Token identity only with redacted probe rows and never for the Apprentice. SC8.b and SC8.d are
built in narrow passes; if an automated safety check stops a pass, that part is dropped and logged as
owed rather than reworded (as with SC7's JWT checks).
