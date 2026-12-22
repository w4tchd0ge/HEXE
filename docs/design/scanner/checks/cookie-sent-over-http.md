---
id: cookie-sent-over-http
title: Cookie Observed Over Cleartext HTTP
status: built
kind: passive
vulnerability_class: cleartext-cookie-transmission
taxonomy:
  cwe: [CWE-319]
  capec: []
  wstg: [WSTG-SESS-02]
  owasp: []
contexts: [exchange-pair]
detection: [header-analysis]
engine_requirements: [G8]
implementation: crates/hexe-core/src/scanner/passive/builtins/cookie_sent_over_http.rs
---

## Summary

Detect a cookie travelling over cleartext HTTP in observed traffic — either a
`Set-Cookie` issued on an `http://` response or a `Cookie` header sent on an
`http://` request. Anyone on the path can read it. Complements the existing
`cookie-flags` check (which judges missing attributes on HTTPS) with the observed
transmission itself.

## Preconditions

- An observed in-scope exchange over `http://` carrying a cookie header (G8 scheme
  context).
- Passive only.

## Detection strategy

Inspect the scheme of each observed exchange and the presence of cookie headers.

### Matched

An `http://` exchange carries a `Set-Cookie` (response) or `Cookie` (request) header
with a non-empty value.

### Not matched

No cookie header appears on any cleartext exchange, or every cookie exchange is
HTTPS.

### Inconclusive

The scheme of the exchange is unknown, the head is truncated, or the cookie value is
empty (a deletion cookie).

## Probe contract

Not applicable. This passive check sends no probes and modifies no traffic.

## Safety and limitations

- Zero requests; per-host+cookie-name dedup.
- Redaction: cookie values are masked in the issue; only the name and the fact of
  cleartext transmission are recorded.
- False positives: deliberately non-sensitive cookies on HTTP (tracking pixels) —
  severity is low by default and tunable per cookie name.

## Engine changes

G8: the exchange scheme must be visible to the passive judge (from the stored row).

## Validation

Local mock messages: (1) matched — an HTTP response with Set-Cookie; (2) not matched
— the same cookie only over HTTPS; (3) inconclusive — unknown scheme or truncated
head; plus value-redaction and deletion-cookie cases. Assert no network events.

## References

1. OWASP WSTG-SESS-02 Testing for Cookies Attributes — https://owasp.org/www-project-web-security-testing-guide/stable/4-Web_Application_Security_Testing/06-Session_Management_Testing/02-Testing_for_Cookies_Attributes — accessed 2026-12-19
2. CWE-319: Cleartext Transmission of Sensitive Information — https://cwe.mitre.org/data/definitions/319.html — accessed 2026-12-19
