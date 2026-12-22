---
id: http-methods-probe
title: Dangerous HTTP Method Honoured
status: built
kind: active
vulnerability_class: dangerous-method-exposure
taxonomy:
  cwe: [CWE-749]
  capec: []
  wstg: [WSTG-CONF-06]
  owasp: []
contexts: [request, host]
detection: [response-diff, error-signature]
intrusiveness: safe
engine_requirements: [G3]
implementation: crates/hexe-core/src/scanner/checks/http-methods-probe.toml
---

## Summary

Detect that the target honours HTTP methods that a read-only resource should refuse —
in particular TRACE (which can enable cross-site tracing when combined with a
script-readable response) and state-changing methods such as PUT or DELETE answered
on static paths. The check re-sends one known request with a different method and
judges the answer.

## Preconditions

- A known request (from history) whose baseline method is GET/HEAD, in scope.
- The check sends one request per probed method; no body is modified.

## Detection strategy

Re-send the baseline request with each probed method (OPTIONS-style enumeration
first, then the individual methods) and compare status and body with the baseline.

### Matched

TRACE is answered 2xx with the request echoed back, or PUT/DELETE is answered 2xx on
a path whose baseline GET is a static resource.

### Not matched

Every probed method answers 405/501 or the same refusal as the baseline's error
behaviour.

### Inconclusive

The server answers all methods identically 2xx (framework fallback), or responses are
truncated.

## Probe contract

- Canary or templated probe shape: the baseline request re-sent with a method
  template (method name substituted); no payload content.
- Payload source: not applicable; method list is fixed and small.
- Required insertion-point capabilities: request-level method substitution (G3).
- Expected response transformations: status and body comparison only.

## Safety and limitations

- Safe class: method substitution on a read-only baseline; PUT/DELETE probes carry no
  body, so nothing is created or deleted even if honoured — but a honoured DELETE on
  a real resource is still a state risk, so the check refuses baselines whose path
  looks state-changing (user-tunable).
- False positives: APIs that legitimately answer OPTIONS with an Allow list — the
  check judges the individual methods, not the Allow header alone.

## Engine changes

G3 (request-level targeting). No matcher changes.

## Validation

Local mock target: (1) matched — TRACE echoes the request; (2) not matched — all
probed methods 405; (3) inconclusive — framework answers every method 2xx;
(4) budget cap — non-answering mock ends `Inconclusive` at `max_requests`.

## As built (SR2, 2026-12-19)

`crates/hexe-core/src/scanner/checks/http-methods-probe.toml`, profile `surface`.

- **Safe means OPTIONS only** (SR2 brief: GET/HEAD/OPTIONS, no state change). The check
  never sends TRACE, PUT or DELETE: it asks once with `OPTIONS` (the `method` point of a
  GET/HEAD row whose path is not an API route, `when.path_not`) and reads the response's
  own `Allow` / `Public` header in the head. Matched = 2xx and that header offers
  TRACE/TRACK, PUT, DELETE or a WebDAV write method. Tentative (max 0.5) and low: it reports
  what the server claims; `verify` says how to confirm by hand.
- Not matched: a 405 that lists methods, CORS `Access-Control-Allow-Methods`, a redirect, a
  body that mentions methods. Not applicable: an API route, a POST row. A cut response:
  inconclusive. Budget 1.
- Open: confirming TRACE by its echo (RFC 9110 lists TRACE as a safe method) would need a
  TRACE probe, outside the brief's method list; left for the user (checklist follow-up).

## References

1. OWASP WSTG-CONF-06 Test HTTP Methods — https://owasp.org/www-project-web-security-testing-guide/stable/4-Web_Application_Security_Testing/02-Configuration_and_Deployment_Management_Testing/06-Test_HTTP_Methods — accessed 2026-12-19
2. CWE-749: Exposed Dangerous Method or Function — https://cwe.mitre.org/data/definitions/749.html — accessed 2026-12-19
