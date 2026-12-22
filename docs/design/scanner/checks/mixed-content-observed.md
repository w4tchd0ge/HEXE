---
id: mixed-content-observed
title: HTTPS Page Loading a Cleartext Subresource
status: built
kind: passive
vulnerability_class: mixed-content
taxonomy:
  cwe: [CWE-319]
  capec: []
  wstg: []
  owasp: []
contexts: [exchange-pair]
detection: [header-analysis, body-analysis]
engine_requirements: [G8]
implementation: crates/hexe-core/src/scanner/passive/builtins/mixed_content_observed.rs
---

## Summary

Detect mixed content observed in traffic: a page served over HTTPS that references or
loads a subresource over plain HTTP. Active mixed content (scripts, iframes) lets a
network attacker alter the secure page; passive mixed content (images) leaks
behaviour. The check judges observed exchanges only.

## Preconditions

- An observed HTTPS exchange whose body references `http://` URLs, or an observed
  plain-HTTP subresource request whose referrer is an HTTPS page (G8 pair context).
- Passive only.

## Detection strategy

Scan observed HTTPS response bodies for cleartext subresource references, and observed
HTTP requests whose referring page was HTTPS.

### Matched

An HTTPS page body contains an `http://` subresource reference (script, iframe,
stylesheet, image), or an HTTP request arrives with an HTTPS referrer for a
subresource path.

### Not matched

All subresource references on HTTPS pages are `https://` or relative, and no HTTP
request carries an HTTPS referrer.

### Inconclusive

The body is truncated before any reference, the scheme of the referring page is
unknown, or the exchange pair is incomplete.

## Probe contract

Not applicable. This passive check sends no probes and modifies no traffic.

## Safety and limitations

- Zero requests; per-host+path dedup.
- False positives: `http://` URLs in text content (documentation, comments) — the
  check matches reference-shaped contexts (src/href/action attributes), not prose.
- Redaction: URLs are recorded as paths, query values masked.

## Engine changes

G8: `PassiveExchange` gains the exchange scheme and referring-page context from the
stored row, so the pair can be judged from observed bytes only.

## Validation

Local mock messages: (1) matched — an HTTPS HTML body with an `http://` script src;
(2) not matched — all references https/relative; (3) inconclusive — truncated body or
unknown referrer scheme; plus redaction and malformed-markup cases. Assert no network
events.

## References

1. OWASP HTML5 Security Cheat Sheet (mixed content guidance) — https://cheatsheetseries.owasp.org/cheatsheets/HTML5_Security_Cheat_Sheet.html — accessed 2026-12-19
2. CWE-319: Cleartext Transmission of Sensitive Information — https://cwe.mitre.org/data/definitions/319.html — accessed 2026-12-19
