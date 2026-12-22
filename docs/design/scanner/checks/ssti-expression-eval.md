---
id: ssti-expression-eval
title: Template Expression Evaluated Server-Side
status: proposed
kind: active
vulnerability_class: server-side-template-injection
taxonomy:
  cwe: [CWE-1336]
  capec: []
  wstg: [WSTG-INPV-18]
  owasp: []
contexts: [insertion-point]
detection: [response-diff, error-signature]
intrusiveness: standard
engine_requirements: []
implementation: null
---

## Summary

Detect that a value at an insertion point is evaluated as a template expression by a
server-side template engine — the class behind server-side template injection. The
signal is an arithmetic canary: a templated shape whose evaluated result differs from
its literal text.

## Preconditions

- An insertion point whose value is rendered back (reflection inventory ranks these
  first).
- In scope; standard class; hard budget.

## Detection strategy

Send a templated arithmetic-canary shape (an expression that evaluates to a fixed
number) plus a literal control shape, and compare.

### Matched

The response contains the canary's evaluated result where the literal control shows
the raw expression text — a clean `diff`/reflection separation against controls; or
template-engine error text new versus baseline (`new_only` signature, complementing
the existing `error-dialect-template` check with an evaluation signal).

### Not matched

The expression text comes back verbatim (escaped or raw) in every shape.

### Inconclusive

The value is not reflected at all (nothing to judge), responses truncated, or the
engine normalizes whitespace in a way that blurs the comparison.

## Probe contract

- Canary or templated probe shape: an arithmetic canary template (e.g. a shape that
  would evaluate to a fixed small integer) plus its literal twin; concrete engine
  syntax strings are user-supplied, not shipped.
- Payload source: user-provided file (`payloads = "@file"`) for engine-specific
  syntax.
- Required insertion-point capabilities: value points with reflection.
- Expected response transformations: HTML-entity decoding before comparison
  (`decoded` reflection), whitespace normalization.

## Safety and limitations

- Standard class: the canary evaluates to a harmless constant; no code-execution
  shapes are shipped.
- False positives: applications that do their own templating on user text
  (mail-merge features) — the issue carries a `verify` note.
- False negatives: engines that evaluate but never reflect the result — no in-band
  signal.

## Engine changes

None — `reflect` with `decoded`, `diff` and `new_only` signatures suffice.

## Validation

Local mock target: (1) matched — a handler that renders the value through a template
engine returns the evaluated canary; (2) not matched — a handler that escapes and
echoes verbatim; (3) inconclusive — no reflection; (4) budget cap — slow mock ends
`Inconclusive`.

## References

1. OWASP WSTG-INPV-18 Testing for Server-side Template Injection — https://owasp.org/www-project-web-security-testing-guide/stable/4-Web_Application_Security_Testing/07-Input_Validation_Testing/18-Testing_for_Server-side_Template_Injection — accessed 2026-12-19
2. CWE-1336: Improper Neutralization of Special Elements Used in a Template Engine — https://cwe.mitre.org/data/definitions/1336.html — accessed 2026-12-19
