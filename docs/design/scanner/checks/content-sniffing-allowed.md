---
id: content-sniffing-allowed
title: MIME Sniffing Not Disabled
status: built
kind: passive
vulnerability_class: missing-content-type-protection
taxonomy:
  cwe: [CWE-693]
  capec: []
  wstg: []
  owasp: []
contexts: [response]
detection: [header-analysis]
engine_requirements: []
implementation: crates/hexe-core/src/scanner/checks/passive/content-sniffing-allowed.toml
---

## Summary

Detect responses that could be MIME-sniffed because the server did not send
`X-Content-Type-Options: nosniff`. Without it, a browser may guess a different
content type than the server declared — the classic path from a uploaded text file to
script execution in old browsers, and a hardening gap today.

## Preconditions

- An observed in-scope response whose content could be interpreted as active content
  (HTML, JSON, plain text served from a user-influenced path).
- Passive only: the check reads observed bytes and sends nothing.

## Detection strategy

Inspect the response head of each observed exchange for the header.

### Matched

A response that could be sniffed (HTML-capable or user-influenced content type) lacks
`X-Content-Type-Options: nosniff`.

### Not matched

The header is present with the value `nosniff` (case-insensitive).

### Inconclusive

The head is truncated, the content type is unknown, or the exchange is incomplete.

## Probe contract

Not applicable. This passive check sends no probes and modifies no traffic.

## Safety and limitations

- Zero requests; per-host dedup so one missing header is one issue per host.
- False positives: static assets where sniffing is harmless — severity is info by
  default and tunable per path.
- Redaction: no cookie or auth values are recorded.

## Engine changes

None — the passive `signature` member with `header` + `missing` reads exactly this.

## Validation

Local mock messages: (1) matched — an HTML response without the header; (2) not
matched — the header present; (3) inconclusive — truncated head; plus a redaction
case and a malformed-header case. Assert the passive run emits no network events.

## References

1. OWASP HTTP Security Response Headers Cheat Sheet (X-Content-Type-Options: nosniff) — https://cheatsheetseries.owasp.org/cheatsheets/HTTP_Headers_Cheat_Sheet.html — accessed 2026-12-19
2. CWE-693: Protection Mechanism Failure — https://cwe.mitre.org/data/definitions/693.html — accessed 2026-12-19
