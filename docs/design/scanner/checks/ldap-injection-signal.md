---
id: ldap-injection-signal
title: LDAP Query Altered by Input
status: proposed
kind: active
vulnerability_class: ldap-injection
taxonomy:
  cwe: [CWE-90]
  capec: []
  wstg: [WSTG-INPV-06]
  owasp: []
contexts: [insertion-point]
detection: [error-signature, response-diff]
intrusiveness: standard
engine_requirements: []
implementation: null
---

## Summary

Detect that a value at an insertion point alters the meaning of an LDAP query built
on the target (filter or DN context), per the public description of LDAP injection.

## Preconditions

- An insertion point whose name/value hints suggest a directory lookup (login, user,
  group, mail fields rank first).
- In scope; standard class; hard budget.

## Detection strategy

Send templated filter-metacharacter shapes at the point and judge the answers.

### Matched

LDAP parser error text new versus baseline/controls (`new_only` signature), or a
paired shape pair separates the responses against the control distribution (`diff`):
one shape behaves like the original value, the other changes the answer.

### Not matched

All shapes answer like the controls.

### Inconclusive

Truncated responses, missing required captures, budget exhausted, or a WAF-style
uniform refusal that answers every shape alike (recorded as inconclusive, not clean).

## Probe contract

- Canary or templated probe shape: benign marker plus templated filter-metacharacter
  shapes; concrete metacharacter strings are user-supplied, not shipped.
- Payload source: user-provided file (`payloads = "@file"`).
- Required insertion-point capabilities: value points.
- Expected response transformations: error-text normalization.

## Safety and limitations

- Standard class: non-destructive canary shapes only.
- False positives: applications that echo filter syntax in help text — `new_only`
  plus controls mitigate.
- False negatives: blind LDAP injection without error or diff — no in-band signal;
  recorded as not matched with a `verify` note.

## Engine changes

None — existing matchers and calibration suffice.

## Validation

Local mock target: (1) matched — a handler that builds an LDAP filter from the value
and leaks a parser error; (2) not matched — a handler that escapes the value;
(3) inconclusive — truncated responses; (4) budget cap — slow mock ends
`Inconclusive` at `max_requests`.

## References

1. OWASP WSTG-INPV-06 Testing for LDAP Injection — https://owasp.org/www-project-web-security-testing-guide/stable/4-Web_Application_Security_Testing/07-Input_Validation_Testing/06-Testing_for_LDAP_Injection — accessed 2026-12-19
2. CWE-90: Improper Neutralization of Special Elements used in an LDAP Query — https://cwe.mitre.org/data/definitions/90.html — accessed 2026-12-19
3. OWASP LDAP Injection Prevention Cheat Sheet — https://cheatsheetseries.owasp.org/cheatsheets/LDAP_Injection_Prevention_Cheat_Sheet.html — accessed 2026-12-19
