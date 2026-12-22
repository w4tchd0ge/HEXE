---
id: permissions-policy-missing
title: Permissions-Policy Absent
status: built
kind: passive
vulnerability_class: missing-permissions-policy
taxonomy:
  cwe: [CWE-693]
  capec: []
  wstg: []
  owasp: []
contexts: [response]
detection: [header-analysis]
engine_requirements: []
implementation: crates/hexe-core/src/scanner/checks/passive/permissions-policy-missing.toml
---

## Summary

Detect responses that set no `Permissions-Policy` header, leaving browser features
(camera, microphone, geolocation, payment and similar) available to any embedded
content on the page. A hardening gap, reported at info severity.

## Preconditions

- An observed in-scope HTML response.
- Passive only.

## Detection strategy

Inspect the response head for the header.

### Matched

An HTML response carries no `Permissions-Policy` header.

### Not matched

The header is present (any policy).

### Inconclusive

The head is truncated or the content type is not HTML.

## Probe contract

Not applicable. This passive check sends no probes and modifies no traffic.

## Safety and limitations

- Zero requests; per-host dedup; info severity by default (hardening, not a direct
  flaw).
- False positives: sites that control features by other means — tunable per path;
  the issue text says it is a hardening lead.
- Redaction: none needed (header presence only).

## Engine changes

None — the passive `signature` member with `header` + `missing` reads exactly this.

## Validation

Local mock messages: (1) matched — an HTML response without the header; (2) not
matched — the header present; (3) inconclusive — truncated head or non-HTML; plus
malformed-header cases. Assert no network events.

## References

1. OWASP HTTP Security Response Headers Cheat Sheet (Permissions-Policy section) — https://cheatsheetseries.owasp.org/cheatsheets/HTTP_Headers_Cheat_Sheet.html — accessed 2026-12-19
2. CWE-693: Protection Mechanism Failure — https://cwe.mitre.org/data/definitions/693.html — accessed 2026-12-19
