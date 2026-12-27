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

> **Record corrected 2026-12-23** (coordinator answers to task checks-2 + the clean-room
> proposal): the false-negative claim below is removed — the error leg and the
> ok/error pair leg give in-band signals for engines that never reflect the result.
> In-box payloads are narrowed to tag-wrapped products of two four-digit numbers in
> common delimiters plus a division-by-zero probe, with nothing else inside the
> delimiters. Implemented and green (leases quoted in `docs/design/decisions.md`).
>
> **Split 2026-12-23 (coordinator Review 2)**: the check schema applies detect mode
> check-wide and cannot nest per-member logic, so the smallest way to let the
> evaluated product alone suffice while error texts still need the diff is two
> checks. THIS record now describes the product leg only: payloads `{{1234*5678}}` /
> `${1234*5678}`, a new_only signature alone (no diff member — a ~14-byte product in
> a ~60 KB stable page sits inside the calibration length margin and above the
> similarity floor, verified against matcher/builtins/diff.rs + matcher/calibrate.rs),
> patterns accepting the plain product plus comma/dot/space/no-break-space digit-group
> formats. The error-text leg moved to `ssti-error-signal` (own record, mode "all":
> new_only signature AND diff). The Detection strategy / Probe contract sections below
> describe the pre-split combined design and are superseded by this note. Fixtures:
> `sr3_ssti.rs` (22 runnable + 1 N/A, incl. the red-first `var_big_page`, `var_fmt_*`
> and `trap_calculator_baseline`). Green (red/green leases quoted in `docs/design/decisions.md`); frontmatter left for the coordinator.

## Summary

Detect that a value at an insertion point is evaluated as a template expression by a
server-side template engine — the class behind server-side template injection. The
signal is an arithmetic canary: a templated shape whose evaluated result differs from
its literal text. Besides the reflected canary, two blind legs give an in-band signal
even when the engine never reflects the result: an error probe (division by zero)
whose engine error text is new versus the baseline, and an ok/error pair of
arithmetic shapes judged as a pair.

## Preconditions

- An insertion point whose value is rendered back (reflection inventory ranks these
  first).
- In scope; standard class; hard budget.

## Detection strategy

Send a templated arithmetic-canary shape (an expression that evaluates to a fixed
number) plus a literal control shape, and compare.

### Matched

Any of the three legs separates against the controls:

- Reflected canary: the response contains the canary's evaluated result (the product
  of the two four-digit numbers) where the literal control shows the raw expression
  text — a clean `diff`/reflection separation against controls. The literal expression
  appearing in the answer is reflection, not a hit.
- Error leg (works blind): the division-by-zero probe draws template-engine error
  text new versus baseline (`new_only` signature, complementing the existing
  `error-dialect-template` check with an evaluation signal) — no reflection needed.
- Ok/error pair (works blind): the ok shape (the product) and the error shape
  (division by zero) separate as a `pair` + `diff`; at least two pairs must separate,
  so WAF pages and interference do not read as evaluation.

### Not matched

The expression text comes back verbatim (escaped or raw) in every shape, and no
engine error text appears.

### Inconclusive

No leg can be judged: the value is neither reflected nor evaluated (nothing to
judge), responses are truncated, the engine normalizes whitespace in a way that
blurs the comparison, or fewer than two pairs separate.

## Probe contract

- Canary or templated probe shape: tag-wrapped products of two four-digit numbers
  inside common delimiters (e.g. `{{1234*5678}}`, product 7006652 — chosen so the
  product does not appear in the page by accident) plus a division-by-zero probe
  (`{{1234/0}}`) forming the ok/error pair. NOTHING else inside the delimiters: no
  names, attributes, objects, functions, filters or string methods (coordinator, 2026-12-23).
- Payload source: the in-box arithmetic shapes above, plus a user-provided file
  (`payloads = "@file"`) for engine-specific syntax beyond the common delimiters.
- Required insertion-point capabilities: value points with reflection.
- Expected response transformations: HTML-entity decoding before comparison
  (`decoded` reflection), whitespace normalization.

## Safety and limitations

- Standard class: the canaries evaluate to a harmless constant or raise a
  division-by-zero error; non-destructive and idempotent; no code-execution shapes
  are shipped, and nothing but arithmetic on two numbers sits inside the delimiters.
- False positives: applications that do their own templating on user text
  (mail-merge features) — the issue carries a `verify` note; the pair leg requires
  at least two pairs to separate, which kills WAF pages and interference.
- False negatives: none claimed for blind engines — the error leg and the ok/error
  pair leg give an in-band signal even when the engine never reflects the result
  (record corrected 2026-12-23; this record previously claimed no in-band signal for
  non-reflecting engines). Engines whose syntax is not among the common delimiters
  need user-supplied `@file` shapes.

## Engine changes

None — `reflect` with `decoded`, `diff`, `new_only` signatures and the built
`[[check.pair]]` machinery suffice (the pair leg ships only if the existing pair
schema expresses an ok/error arithmetic pair; otherwise the leg stays described
here and is left to a follow-up).

## Validation

Local mock target: (1) matched — a handler that evaluates the value as an arithmetic
expression returns the evaluated product (reflected leg) and raises an engine-style
error for the division-by-zero probe (blind legs); (2) not matched — a handler that
escapes and echoes verbatim; (3) inconclusive — no reflection and no evaluation
(nothing to judge); (4) budget cap — slow mock ends `Inconclusive`.

## References

1. OWASP WSTG-INPV-18 Testing for Server-side Template Injection — https://owasp.org/www-project-web-security-testing-guide/stable/4-Web_Application_Security_Testing/07-Input_Validation_Testing/18-Testing_for_Server-side_Template_Injection — accessed 2026-12-19
2. CWE-1336: Improper Neutralization of Special Elements Used in a Template Engine — https://cwe.mitre.org/data/definitions/1336.html — accessed 2026-12-19
