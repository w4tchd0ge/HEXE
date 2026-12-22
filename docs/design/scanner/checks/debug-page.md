---
id: debug-page
title: Framework Debug Page Observed
status: proposed
kind: passive
vulnerability_class: debug-information-exposure
taxonomy:
  cwe: [CWE-215]
  capec: []
  wstg: [WSTG-CONF-05]
  owasp: []
contexts: [response]
detection: [body-analysis, header-analysis]
engine_requirements: []
implementation: null
---

## Summary

Detect framework debug pages observed in traffic — error pages that disclose stack
traces, configuration, environment variables, or route maps because a framework is
running in debug mode. Active discovery of such endpoints is the separate
`debug-endpoints` record; this record covers the passive observation twin.

## Preconditions

- An observed in-scope response whose body or headers carry debug-page markers.
- Passive only: reads `PassiveExchange` bytes with the actual caps (head 64 KiB,
  body 1 MiB, `passive/mod.rs:62-64`).

## Detection strategy

Match documented debug-page marker shapes (framework signature headings, trace
tables, environment dumps) in observed response bodies, new versus the page's normal
content.

### Matched

A response carries a documented debug-page marker set (e.g. a framework trace heading
plus environment/route disclosure) with high specificity.

### Not matched

No marker set present; ordinary error pages without framework internals.

### Inconclusive

Body truncated before markers, markers partially present (single generic word), or
the response is behind an auth wall observed only as 401/403.

## Probe contract

Not applicable. This passive check sends no probes and modifies no traffic.

## Safety and limitations

- Zero target egress; per-host+path dedup.
- Redaction: any secrets visible inside a debug dump are masked in the issue; only
  marker spans are recorded.
- False positives: documentation pages that quote debug output — require the marker
  set (heading + trace table + environment section), not a single word.
- False negatives: debug pages served only to authenticated users or specific paths
  not present in observed traffic.
- Malformed/hostile HTML is parsed defensively; no panic on untrusted input.

## Engine changes

None — passive `signature` members over the body suffice.

## Validation

Local mock messages: (1) matched — a response with a full debug marker set;
(2) not matched — a plain 500 page; (3) inconclusive — truncated body; plus a
docs-page-quoting-debug-output FP trap and redaction cases. Assert no network events.

## References

1. CWE-215: Insertion of Sensitive Information Into Debugging Code — https://cwe.mitre.org/data/definitions/215.html — accessed 2026-12-19
2. OWASP WSTG-CONF-05 Enumerate Infrastructure and Application Admin Interfaces — https://owasp.org/www-project-web-security-testing-guide/stable/4-Web_Application_Security_Testing/02-Configuration_and_Deployment_Management_Testing/05-Enumerate_Infrastructure_and_Application_Admin_Interfaces — accessed 2026-12-19
