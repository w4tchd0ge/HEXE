---
id: hsts-weak
title: HSTS Present but Weak
status: built
kind: passive
vulnerability_class: weak-transport-security-policy
taxonomy:
  cwe: [CWE-319]
  capec: []
  wstg: [WSTG-CONF-07]
  owasp: []
contexts: [response]
detection: [header-analysis]
engine_requirements: []
implementation: crates/hexe-core/src/scanner/passive/builtins/hsts_weak.rs
---

## Summary

Detect a weak HTTP Strict Transport Security policy on an observed HTTPS response:
the header is present (so `hsts-missing` stays quiet) but omits `includeSubDomains`
or carries a short `max-age`, leaving subdomains or returning visitors exposed.

## Preconditions

- An observed in-scope HTTPS response.
- Passive only.

## Detection strategy

Parse the `Strict-Transport-Security` header of each observed HTTPS response.

### Matched

HSTS is present but `max-age` is below the public recommended minimum (the cheat
sheet's guidance), or `includeSubDomains` is absent on a host that has subdomains in
scope.

### Not matched

HSTS is present with a long `max-age` and `includeSubDomains`.

### Inconclusive

The head is truncated, the header is malformed, or the exchange scheme is unknown.

## Probe contract

Not applicable. This passive check sends no probes and modifies no traffic.

## Safety and limitations

- Zero requests; per-host dedup.
- False positives: a short max-age during a deliberate rollout — the issue carries a
  `verify` note; severity info by default.
- `max-age=0` (HSTS disabled) is reported by the existing `hsts-missing` family as
  "disabled"; this check covers the weak-but-present middle ground.

## Engine changes

None — the passive `signature` member with `header` reads the header; threshold
values are check parameters.

## Validation

Local mock messages: (1) matched — HSTS with short max-age / no includeSubDomains;
(2) not matched — strong HSTS; (3) inconclusive — malformed header; plus mixed-case
header-name cases. Assert no network events.

## References

1. OWASP WSTG-CONF-07 Test HTTP Strict Transport Security — https://owasp.org/www-project-web-security-testing-guide/stable/4-Web_Application_Security_Testing/02-Configuration_and_Deployment_Management_Testing/07-Test_HTTP_Strict_Transport_Security — accessed 2026-12-19
2. OWASP HTTP Strict Transport Security Cheat Sheet — https://cheatsheetseries.owasp.org/cheatsheets/HTTP_Strict_Transport_Security_Cheat_Sheet.html — accessed 2026-12-19
3. CWE-319: Cleartext Transmission of Sensitive Information — https://cwe.mitre.org/data/definitions/319.html — accessed 2026-12-19
