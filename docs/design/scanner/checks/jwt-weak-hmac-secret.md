---
id: jwt-weak-hmac-secret
title: Speculative HMAC Secret Recovery from Candidate Material
status: proposed
kind: offline
vulnerability_class: weak-hmac-secret
taxonomy:
  cwe: [CWE-326]
  capec: []
  wstg: []
  owasp: []
contexts: [offline-artifact]
detection: [offline-computation]
engine_requirements: [OD-1, OD-2]
implementation: null
---

> **Approved opt-in (user 2026-12-19):** allowed as an opt-in, per-run armed offline feature; HEXE watches available resources (CPU, memory, candidate count, wall-clock) and stays within budget; zero target egress; recovered secret redacted, manual promotion. Separate from the unscheduled SR6 active family.

> **Frontmatter decision (open, OD-1):** `kind: offline` is a **proposed schema
> extension**. The current loader accepts only `single | sequence | passive`
> (`crates/hexe-core/src/scanner/spec.rs:24`). This record does not silently label
> the check `active` or `passive`; the schema extension and its consent model are
> open decisions (see `docs/design/scanner-open-decisions.md` OD-1/OD-2 and
> `docs/design/scanner-offline-execution.md`).

## Summary

Speculatively recover an HMAC signing secret for an observed JWT by testing
user-supplied candidate material offline. Three distinct operations must not be
conflated:

1. **Passive observation** (already built): decoding a token and inspecting `alg`,
   `exp`, `iat` or other claims — native `jwt-in-query` / `jwt-weak-claims`.
2. **Deterministic offline verification**: verifying a signature with a key the user
   already supplied — no search, no speculation.
3. **Speculative recovery** (this record): trying candidate secrets against an
   observed token's signing input. This is a separate, **explicitly consented**
   offline operation with CPU/time/candidate budgets and strict redaction.

No existing check provides capability 3 (existing JWT checks only observe; the SC7
active JWT pair is owed and SR6 is not scheduled).

## Preconditions

- An observed JWT with an HMAC algorithm (`HS256/384/512`) in stored history.
- **Explicit opt-in per run** (arming); the operation never runs automatically.
- Candidate material supplied by the user (wordlist file, project strings); the
  candidate source model is an open decision (OD-2).
- Zero target egress: the operation reads stored artifacts and local files only.

## Detection strategy

Offline computation over the observed token's signing input (header + payload,
RFC 7515) and each candidate: compute the HMAC per RFC 7518 and compare with the
observed signature.

### Matched

Exactly one candidate reproduces the observed signature. The issue records **that a
candidate matched and which candidate-file entry index it was** — never the secret
itself.

### Not matched

Every candidate was tried within budget and none reproduced the signature. This says
only that the secret is not in the supplied candidate set — **not** that the secret
is strong.

### Inconclusive

Budget exhausted before all candidates were tried, unsupported algorithm, malformed
token, missing signing input, or incomplete candidate data. **Budget exhaustion and
the other inconclusive outcomes must never be reported as proof that a secret is
strong** (RFC 7518 §3.2 requires keys at least the hash output size; absence from a
wordlist proves nothing about entropy).

## Probe contract

Not applicable. This offline check sends no probes, contacts no target, fetches no
JWKS, follows no `jku`/`x5u` URL, and sends no modified token. It reads stored
artifacts and user-supplied local files only.

## Safety and limitations

- **Explicit consent**: armed per run by the user; never automatic, never part of a
  profile, never triggered by a passive hit.
- **Budgets** (proposed values, OD-2): candidate-count cap, HMAC-operation cap, CPU
  time cap, memory cap; cancellation effective mid-run; per-check fault containment
  (a panicking candidate parser never takes down the worker or the terminal).
- **Redaction**: a recovered secret never appears in the check title, detail, logs,
  or stored evidence. Evidence stores a keyed hash of the matched candidate plus its
  file index; promotion to a finding is a manual flow that re-displays the secret
  only on explicit user action.
- **Zero egress proof**: the offline runner holds no network client; validation
  asserts zero network events.
- Why not inside the passive worker or a short-lived Rhai hook: speculative recovery
  is unbounded CPU work with privacy implications; the passive worker must stay
  bounded and non-blocking (`passive/mod.rs:116-118`), and a Rhai hook has a
  per-call op/time budget unsuited to candidate search. Offline jobs get their own
  worker, budgets, and consent gate (see `scanner-offline-execution.md`).
- False positives: a candidate that collides by chance (negligible for full HMAC
  output; the match is exact-signature).
- False negatives: secrets outside the candidate set — reported as not-matched with
  the explicit caveat above, never as "strong secret".
- Privacy: candidate files may themselves contain secrets; they are read locally,
  never uploaded, never logged.

## Engine changes

OD-1: a proposed `kind = "offline"` schema extension (loader, runner, verdict
plumbing) with its own worker and budgets. OD-2: consent/arming and candidate-source
model. Neither exists in current source; both are open decisions, not approved work.

## Validation

Local synthetic tokens and canary candidates only:
(1) correct-candidate — a synthetic HS256 token whose secret is in the candidate
file matches, and the issue text contains no secret material;
(2) wrong-candidate — no candidate matches, reported not-matched with the caveat;
(3) malformed-token — inconclusive, no panic;
(4) unsupported-algorithm (e.g. `none`, RS256) — inconclusive/refused, never
"strong";
(5) budget-cap — candidate cap hit mid-run, inconclusive, never "strong";
(6) cancellation — mid-run cancel leaves no partial evidence;
(7) redaction — assert the secret string appears nowhere in title/detail/logs/
stored evidence;
(8) zero-egress — assert zero network events across the whole run.

## References

1. RFC 7515: JSON Web Signature (JWS) — https://www.rfc-editor.org/rfc/rfc7515.txt — accessed 2026-12-19
2. RFC 7518: JSON Web Algorithms (JWA), §3.2 — "A key of the same size as the hash output (for instance, 256 bits for HS256) or larger MUST be used" — https://www.rfc-editor.org/rfc/rfc7518.txt — accessed 2026-12-19
3. RFC 7519: JSON Web Token (JWT) — https://www.rfc-editor.org/rfc/rfc7519.txt — accessed 2026-12-19
4. OWASP JSON Web Token Cheat Sheet (HMAC key guidance; `kid`/`iss` key-confusion cautions) — https://cheatsheetseries.owasp.org/cheatsheets/JSON_Web_Token_Cheat_Sheet.html — accessed 2026-12-19
5. CWE-326: Inadequate Encryption Strength — https://cwe.mitre.org/data/definitions/326.html — accessed 2026-12-19
