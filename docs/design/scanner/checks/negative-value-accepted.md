---
id: negative-value-accepted
title: Negative Quantity Accepted by Business Logic
status: proposed
kind: active
vulnerability_class: business-logic-data-validation
taxonomy:
  cwe: [CWE-20]
  capec: []
  wstg: [WSTG-BUSL-01]
  owasp: []
contexts: [insertion-point]
detection: [response-diff]
intrusiveness: intrusive
engine_requirements: []
implementation: null
---

> **Coded 2026-12-23 (build-free session, user instruction; worktree `/mnt/junk/scanner-next`)**:
> implemented build-free — NOT COMPILED, UNTESTED; red-first procedure in the commit
> message. Deviations vs this record: (1) payloads are fixed numeric shapes (`-1`, `0`,
> `999999999999`, coordinator Review 3) instead of @base-derived twins — the engine's
> derivations (derive.rs) have no negate/zero/above-max; the gap is listed in REPORT.md;
> (2) without the required `success_markers` parameter the run is REFUSED before any send
> (ScanError::MissingParams / ParamRefused, zero requests), not judged inconclusive —
> safer for an intrusive check; (3) no [check.hints] table (QA-2821: a numeric value hint
> would match `next=5`); (4) contexts are the three value points param/form/json
> (cookie/header/multipart are N/A fixtures); (5) intrusiveness corrected to `intrusive`
> in the frontmatter above. status/implementation left for the coordinator until green.

## Summary

Detect business-logic data-validation gaps: a numeric input that accepts a negative
or out-of-range value where the workflow forbids it (quantity, price, age, count).
The public business-logic testing guidance names exactly this class. HEXE's own demo
shop plants a negative-quantity flaw, which gives the check a natural local target.

## Preconditions

- A numeric insertion point (value hints rank numeric points first).
- In scope; standard class; the probe changes only the numeric value.

## Detection strategy

Send paired numeric shapes at the point: the original value, a negative twin, and an
out-of-range twin, and judge the answers against controls.

### Matched

The negative or out-of-range shape is accepted with a success-shaped answer (2xx with
the workflow's success markers) where the control distribution shows refusals for
invalid input — a `diff` separation that says the validation boundary is missing.

### Not matched

Invalid shapes are refused like the controls (4xx with the validation error).

### Inconclusive

The point is not numeric in practice, the workflow's success markers are unknown
(the check asks for them as a parameter), or responses are truncated.

## Probe contract

- Canary or templated probe shape: numeric twin templates derived from the point's
  own value (`@base` derivation: negate, scale beyond range); no exploit content.
- Payload source: derived from the base value; extended lists via `@file`.
- Required insertion-point capabilities: numeric value points, `@base` derivation
  (SC5).
- Expected response transformations: success-marker signature supplied as a
  scan-time parameter.

## Safety and limitations

- Standard class: one changed numeric value per probe; on a real shop this can create
  a negative line item — the issue text warns and the check prefers read-only
  workflows (cart preview) when available.
- False positives: workflows that legitimately allow negative values (corrections,
  offsets) — the `verify` note asks what the value means.
- False negatives: validation that happens only at commit time, not at input time.

## Engine changes

None — `@base` derivation, `pair` and `diff` (SC5) suffice.

## Validation

Local mock target (the demo shop pattern): (1) matched — a handler that accepts a
negative quantity and answers with the success marker; (2) not matched — a handler
that refuses negatives with a validation error; (3) inconclusive — unknown success
markers; (4) budget cap — slow mock ends `Inconclusive`.

## References

1. OWASP WSTG-BUSL-01 Test Business Logic Data Validation — https://owasp.org/www-project-web-security-testing-guide/stable/4-Web_Application_Security_Testing/10-Business_Logic_Testing/01-Test_Business_Logic_Data_Validation — accessed 2026-12-19
2. CWE-20: Improper Input Validation — https://cwe.mitre.org/data/definitions/20.html — accessed 2026-12-19
