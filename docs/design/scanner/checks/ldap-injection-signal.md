---
id: ldap-injection-signal
title: LDAP Query Altered by Input
status: implemented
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
implementation: f4fc7a7e02de577c51acb973777f5fc947801f85
---

> **User decision 2026-12-22 — exception for this check only** (the
> no-metacharacter rule stays for every other check): the two in-box probes
> are minimal non-destructive syntax breakers, `hexeLDAP(` and `hexeLDAP)`,
> one unbalanced parenthesis each. No wildcards, no always-true filters,
> nothing that widens or changes a query; richer filter-metacharacter strings
> stay user-supplied.
>
> **Superseded 2026-12-22 (same day, user decision):** the payload rule was
> loosened globally — non-destructive syntax breakers may ship in-box for
> every check; working exploit strings stay user-supplied. This note is kept
> as the historical record of the per-check exception.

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

## Built (2026-12-22)

- Implementation: `crates/hexe-core/src/scanner/checks/ldap-injection-signal.toml` (BUILTIN_CHECKS entry in `check.rs`, member of `injection-signals.profile.toml`), fixtures `crates/hexe-core/tests/scanner_gt/checks/sr3.rs`. Red runs at `eabc6c8ae` (22 failed, unknown check) and `a66e369f4` (10 failed, no issue); green run at `c39735574`: `test result: ok. 24 passed; 0 failed; 0 ignored; 0 measured; 1566 filtered out`. Scorecard: 8 TP · 0 FP · 9 TN · 0 FN · 1 N/A.
- Payloads are the two minimal non-destructive syntax breakers `hexeLDAP(` and `hexeLDAP)` (one unbalanced parenthesis each) — the user-decision exception of 2026-12-22 recorded above; no wildcards, no always-true filters, nothing that widens a query. The vulnerable fixture builds `(uid=<value>)` by raw interpolation and errors on the unbalanced filter; the safe twin escapes per RFC 4515 and stays quiet; an app showing an LDAP error on every request gives no finding.
- Deviation from the Detect section above: detect mode is `all` (signature AND diff, the error-dialect configuration), not "Any of" — a lone diff signal reads WAF/dynamic pages as injection. The "uniform WAF refusal → inconclusive" clause is deferred: the engine has no per-host refusal grammar yet.
- `command-injection-signal` (same family) is record-only for now: its timing test stays in the check but not in the default profile (short bounded delays, repeated measurement against a baseline).
