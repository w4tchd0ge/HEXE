---
id: ssti-error-signal
title: Template Engine Error Signal
status: proposed
kind: active
vulnerability_class: server-side-template-injection
taxonomy:
  cwe: [CWE-1336]
  capec: []
  wstg: [WSTG-INPV-18]
  owasp: []
contexts: [insertion-point]
detection: [error-signature, diff]
intrusiveness: standard
engine_requirements: []
implementation: null
---

> **Origin 2026-12-23 (coordinator Review 2)**: split out of `ssti-expression-eval`.
> The check schema applies detect mode check-wide and cannot nest per-member logic,
> so the smallest way to let the evaluated product alone suffice (product leg, see
> the `ssti-expression-eval` record) while error texts still need the diff is two
> checks. This record is the error-text leg, implemented and green (red/green
> leases quoted in `docs/design/decisions.md`); frontmatter left for the coordinator.

## Summary

Detect that a value at an insertion point reaches a server-side template engine by
sending division-by-zero probes inside common delimiters and judging the responses.
The signal is interpreter behaviour: engine error text new versus the baseline,
corroborated by a divergence from the calibrated controls. Engines that never
reflect the result still give an in-band signal through the error leg.

## Preconditions

- An insertion point whose value is plausibly rendered through a template
  (template/mail-merge-ish field names rank first via hints).
- In scope; standard class; hard budget.

## Detection strategy

Send division-by-zero probe shapes (`{{1234/0}}`, `${1234/0}` — nothing else inside
the delimiters) and judge the responses with the family error-dialect configuration:
mode "all" — a `new_only` signature for public engine error text AND a `diff` member
(length + body similarity against the calibrated controls).

### Matched

Engine error text new versus baseline/controls (`new_only` signature) AND the
response diverges from the control distribution (`diff`). Both members must fire:
a lone diff reads WAF block pages and dynamic pages as injection.

### Not matched

All shapes answer like the plain-text controls, or the error text is not new (the
baseline already shows it — help text, quoted errors).

### Inconclusive

Truncated responses, missing captures, budget exhausted.

## Probe contract

- Canary or templated probe shape: division-by-zero probes inside common delimiters;
  NOTHING else inside the delimiters (no names, attributes, objects, functions,
  filters, string methods) — coordinator, 2026-12-23.
- Payload source: the in-box shapes above, plus a user-provided file
  (`payloads = "@file"`) for engine-specific syntax beyond the common delimiters.
- Required insertion-point capabilities: value points.
- Expected response transformations: context decoding (`decoded`).

## Safety and limitations

- Standard class: arithmetic shapes only; nothing that runs commands, reads files or
  exfiltrates.
- False positives: apps that validate formats and error distinctly — the `verify`
  note asks whether a template engine actually evaluated the shape; mode "all"
  requires the diff to corroborate.
- False negatives: engines that fail silently or swallow template errors — no
  in-band signal; the evaluated-product leg (`ssti-expression-eval`) covers engines
  that render the result instead of erroring.

## Engine changes

None — `signature` (`new_only`) and `diff` suffice. The per-member nesting this check
would need (error texts require the diff while the product does not) is exactly what
the schema cannot express, hence the two-check split (coordinator Review 2,
2026-12-23).

## Validation

Local mock target (`tests/scanner_gt/checks/sr3_ssti_error.rs`, 6 runnable fixtures):
(1) matched — a handler that evaluates the division shape and leaks engine error text
whose response diverges from the controls; (2) not matched — a handler treating the
value as opaque text (verbatim echo); (3) traps — a help page saying "division by
zero" on every answer (Review 2 item 4b), a generic 500, a WAF block page (diff can
fire alone, signature misses, mode "all" stays quiet); (4) budget cap — patched
`max_requests` ends `Inconclusive`.

## References

Carried over verbatim from the `ssti-expression-eval` record (same sources, same
actual access dates):

1. OWASP WSTG-INPV-18 Testing for Server-side Template Injection — https://owasp.org/www-project-web-security-testing-guide/stable/4-Web_Application_Security_Testing/07-Input_Validation_Testing/18-Testing_for_Server-side_Template_Injection — accessed 2026-12-19
2. CWE-1336: Improper Neutralization of Special Elements Used in a Template Engine — https://cwe.mitre.org/data/definitions/1336.html — accessed 2026-12-19
