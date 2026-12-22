---
id: debug-endpoints
title: Debug or Administrative Endpoint Reachable
status: proposed
kind: active
vulnerability_class: debug-endpoint-exposure
taxonomy:
  cwe: [CWE-215]
  capec: []
  wstg: [WSTG-CONF-05]
  owasp: []
contexts: [url, host]
detection: [response-diff, error-signature]
intrusiveness: safe
engine_requirements: [G3]
implementation: null
---

## Summary

Actively probe a small set of well-known debug/administrative endpoint path shapes
(framework console, trace viewer, environment dump, health-with-details) and report
ones that answer with debug content. This is the active twin of the passive
`debug-page` record; the two cross-link. One technology-agnostic record is kept —
per-technology IDs only if evidence later justifies them.

## Preconditions

- The host root (or a known path prefix) is in scope.
- Safe class: read-only GETs, small fixed path set, hard budget, random-name control.

## Detection strategy

GET each templated path shape and judge the answer against the random-name control
and the site's custom 404.

### Matched

A probed path answers 2xx with debug-marker content (trace tables, environment
dumps, route maps) that the control path does not produce.

### Not matched

Every probed path answers like the random-name control (404/custom error).

### Inconclusive

Wildcard host answering everything 2xx (control also 2xx), truncated responses, or
an auth wall answering all paths alike.

## Probe contract

- Canary or templated probe shape: fixed well-known debug/admin path templates plus
  a random-name control; no payload content.
- Payload source: user-provided file for extended path lists (`payloads = "@file"`).
- Required insertion-point capabilities: URL-level targeting (G3).
- Expected response transformations: none; status/length/body-similarity judging.

## Safety and limitations

- Safe class: read-only GETs only; no state-changing method is probed (PUT/DELETE
  coverage belongs to SR2 `http-methods-probe`).
- False positives: wildcard/SPA fallbacks — the random-name control must catch them,
  else the run is inconclusive.
- False negatives: debug endpoints under unguessable paths or behind auth.
- Nothing in this record auto-sends; scope gate and budget apply to every probe.

## Engine changes

G3 (URL-level targeting). No matcher changes.

## Validation

Local mock target: (1) matched — a debug path serving a trace page; (2) not matched
— all paths 404 like the control; (3) inconclusive — wildcard 2xx host; (4) budget
cap — a non-answering mock ends `Inconclusive` at `max_requests`.

## References

1. CWE-215: Insertion of Sensitive Information Into Debugging Code — https://cwe.mitre.org/data/definitions/215.html — accessed 2026-12-19
2. OWASP WSTG-CONF-05 Enumerate Infrastructure and Application Admin Interfaces — https://owasp.org/www-project-web-security-testing-guide/stable/4-Web_Application_Security_Testing/02-Configuration_and_Deployment_Management_Testing/05-Enumerate_Infrastructure_and_Application_Admin_Interfaces — accessed 2026-12-19
