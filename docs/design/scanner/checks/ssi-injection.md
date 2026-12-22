---
id: ssi-injection
title: Server-Side Include Directive Interpreted from Input
status: proposed
kind: active
vulnerability_class: ssi-injection
taxonomy:
  cwe: [CWE-97]
  capec: []
  wstg: [WSTG-INPV-08]
  owasp: []
contexts: [insertion-point]
detection: [error-signature, reflection, response-diff]
intrusiveness: standard
engine_requirements: []
implementation: null
---

## Summary

Detect that a value at an insertion point is interpreted as a server-side include
(SSI) directive by the target's web server, per WSTG-INPV-08. The signal is a
directive canary whose effect (an included fragment or an error) appears in the
response.

## Preconditions

- An insertion point whose value is written into a page the server parses for SSI
  directives (hints rank HTML-fragment values first).
- In scope; standard class; hard budget.

## Detection strategy

Send a templated SSI-directive canary shape plus a literal twin and judge the
responses.

### Matched

The directive's effect appears in the response (an included canary fragment, or a
directive-processor error naming SSI) where the literal twin shows raw text —
`reflect`/`diff` separation against controls, or a `new_only` error signature.

### Not matched

The directive text comes back verbatim (escaped or raw) in every shape.

### Inconclusive

The value is not reflected into an SSI-parsed page, responses are truncated, or the
server answers all shapes uniformly.

## Probe contract

- Canary or templated probe shape: an SSI directive template naming a canary fragment
  plus its literal twin; concrete directive syntax strings are user-supplied, not
  shipped.
- Payload source: user-provided file (`payloads = "@file"`).
- Required insertion-point capabilities: value points on HTML-fragment contexts.
- Expected response transformations: HTML-entity decoding before comparison.

## Safety and limitations

- Standard class: the canary directive only includes a harmless fixed fragment; no
  file-read or exec directive shapes are shipped.
- False positives: pages that document SSI syntax — the literal twin must not produce
  the effect.
- False negatives: servers with SSI disabled answer uniformly (correctly not matched).
- Scope validation, request budget, and an explicit execution decision apply; nothing
  auto-sends.

## Engine changes

None — `reflect`, `diff`, and `new_only` signatures suffice.

## Validation

Local mock target: (1) matched — a handler that processes the directive and includes
the canary fragment; (2) not matched — a handler that echoes verbatim; (3)
inconclusive — no reflection; (4) budget cap — a slow mock ends `Inconclusive` at
`max_requests`.

## References

1. OWASP WSTG-INPV-08 Testing for SSI Injection — https://owasp.org/www-project-web-security-testing-guide/stable/4-Web_Application_Security_Testing/07-Input_Validation_Testing/08-Testing_for_SSI_Injection — accessed 2026-12-19
2. CWE-97: Improper Neutralization of Server-Side Includes (SSI) Within a Web Page — https://cwe.mitre.org/data/definitions/97.html — accessed 2026-12-19
