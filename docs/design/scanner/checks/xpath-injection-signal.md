---
id: xpath-injection-signal
title: XPath Query Altered by Input
status: proposed
kind: active
vulnerability_class: xpath-injection
taxonomy:
  cwe: [CWE-91]
  capec: []
  wstg: [WSTG-INPV-09]
  owasp: []
contexts: [insertion-point]
detection: [error-signature, response-diff]
intrusiveness: standard
engine_requirements: []
implementation: null
---

## Summary

Detect that a value at an insertion point alters an XPath query evaluated on the
target (login lookups, config readers), per the public description of XPath
injection.

## Preconditions

- An insertion point whose hints suggest a query-built lookup.
- In scope; standard class; hard budget.

## Detection strategy

Send templated XPath-metacharacter shapes and judge the answers.

### Matched

XPath parser error text new versus baseline (`new_only` signature), or a paired
true/false shape pair separates against the control distribution (`diff`) — the
classic boolean-blind signal described publicly for this class.

### Not matched

All shapes answer like the controls.

### Inconclusive

Truncated responses, uniform refusals, missing captures, budget exhausted.

## Probe contract

- Canary or templated probe shape: benign marker plus templated XPath metacharacter
  shapes; concrete strings user-supplied.
- Payload source: user-provided file (`payloads = "@file"`).
- Required insertion-point capabilities: value points.
- Expected response transformations: error-text normalization, boolean-pair judging.

## Safety and limitations

- Standard class: canary shapes only.
- False positives: pages quoting XPath syntax — `new_only` and controls mitigate.
- False negatives: fully blind variants — recorded with a `verify` note.

## Engine changes

None — existing matchers suffice (`pair` + `diff` from SC5 covers the boolean case).

## Validation

Local mock target: (1) matched — a handler evaluating an XPath built from the value
leaks an error or separates a boolean pair; (2) not matched — a parameterized
handler; (3) inconclusive — truncated responses; (4) budget cap — slow mock ends
`Inconclusive`.

## References

1. OWASP WSTG-INPV-09 Testing for XPath Injection — https://owasp.org/www-project-web-security-testing-guide/stable/4-Web_Application_Security_Testing/07-Input_Validation_Testing/09-Testing_for_XPath_Injection — accessed 2026-12-19
2. CWE-91: XML Injection (covers XPath query alteration) — https://cwe.mitre.org/data/definitions/91.html — accessed 2026-12-19
