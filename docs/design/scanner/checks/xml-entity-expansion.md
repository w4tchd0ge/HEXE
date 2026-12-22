---
id: xml-entity-expansion
title: Recursive XML Entity Expansion (Resource Exhaustion)
status: proposed
kind: active
vulnerability_class: xml-entity-expansion
taxonomy:
  cwe: [CWE-776]
  capec: []
  wstg: [WSTG-INPV-07]
  owasp: []
contexts: [insertion-point]
detection: [timing, response-diff]
intrusiveness: intrusive
engine_requirements: []
implementation: null
---

## Summary

Detect XML entity-expansion denial of service: a document whose recursive entity
definitions expand exponentially and exhaust parser resources (CWE-776). Distinct
from `xml-external-resolution` (OOB resolution, built SC7) and from SR4
`xxe-file-read` (in-band file disclosure): this class is purely about resource
consumption inside the parser. **Intrusive**: a matched run can degrade the target,
so it is off by default, confirm-first, and bounded.

## Preconditions

- An insertion point inside an XML body (SC7 XML detector points) on an in-scope
  target.
- Explicit intrusive-check enablement; per-run confirmation; small fixed request
  count with a hard budget.

## Detection strategy

Send one bounded expansion-canary document (a small, fixed recursion depth whose
expansion factor is capped by construction) plus a plain control document, and judge
timing and response size against controls.

### Matched

The canary document produces a response delay or size far outside the control
distribution (`time`/`diff` beyond the noise margin) while the control document
answers normally — evidence the parser expanded the entities.

### Not matched

The canary answers like the control (parser rejects DTDs or caps expansion).

### Inconclusive

The endpoint does not parse XML, responses are truncated, the delay is within noise,
or the budget ends mid-run. A timeout is **inconclusive, never proof of vulnerability
or of safety**.

## Probe contract

- Canary or templated probe shape: a bounded recursive-entity document template with
a fixed small depth and capped expansion factor; deeper/larger shapes are
  user-supplied and never shipped.
- Payload source: user-provided file (`payloads = "@file"`).
- Required insertion-point capabilities: XML body points (SC7 detector).
- Expected response transformations: none; timing and size judged on raw exchange
  metadata.

## Safety and limitations

- **Intrusive class**: off by default, never in a profile (profile defence-in-depth,
  `profile.rs:468-470`), confirm-first, one canary document per run, hard
  `max_requests`, client timeout enforced.
- The canary's expansion factor is capped by construction so a matched run degrades
  the target only briefly; the issue text says so.
- False positives: slow parsers unrelated to expansion — the control document must
  answer normally in the same run.
- False negatives: parsers that cap expansion silently (correctly not matched).
- Scope validation, request budget, and an explicit execution decision apply; nothing
  in this record auto-sends traffic.

## Engine changes

None — `time`/`diff` matchers, calibration controls, and budgets suffice.

## Validation

Local in-process mock target only: (1) matched — a mock parser that expands the
canary and answers slowly/largely; (2) not matched — a mock that rejects DTDs;
(3) inconclusive — a mock that drops the connection; (4) budget cap — a non-answering
mock ends `Inconclusive` at `max_requests`. No external target is ever contacted.

## References

1. CWE-776: Improper Restriction of Recursive Entity References in DTDs ('XML Entity Expansion') — https://cwe.mitre.org/data/definitions/776.html — accessed 2026-12-19
2. OWASP WSTG-INPV-07 Testing for XML Injection — https://owasp.org/www-project-web-security-testing-guide/stable/4-Web_Application_Security_Testing/07-Input_Validation_Testing/07-Testing_for_XML_Injection — accessed 2026-12-19
