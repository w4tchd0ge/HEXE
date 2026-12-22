---
id: graphql-get-mutation
title: State-Changing GraphQL Operation Accepted Over GET
status: proposed
kind: active
vulnerability_class: graphql-csrf-get-mutation
taxonomy:
  cwe: [CWE-352]
  capec: []
  wstg: [WSTG-APIT-01]
  owasp: [API-Security]
contexts: [request]
detection: [response-diff, error-signature]
intrusiveness: standard
engine_requirements: []
implementation: null
---

## Summary

Detect that a GraphQL endpoint honours a state-changing operation (mutation) sent as
a GET request. Mutations over GET are CSRF-shaped: a cross-site request can trigger
them without any preflight, per the public GraphQL testing guidance.

## Preconditions

- A GraphQL endpoint seen in history (the SC7 GraphQL detector marks these).
- A known query document from history to reshape; in scope; standard class.

## Detection strategy

Take a observed POST mutation document, re-send it as a GET (query in the URL),
with a canary mutation name, and judge the answer against the POST baseline.

### Matched

The GET carrying the mutation is answered like the POST baseline (success-shaped
answer for the canary mutation), where a GET carrying a query-only document is
refused or answered differently.

### Not matched

The endpoint refuses mutations over GET (405 or a GraphQL error) while answering
queries over GET.

### Inconclusive

No mutation document is known, the endpoint answers everything alike, or responses
are truncated.

## Probe contract

- Canary or templated probe shape: the observed document re-shaped onto a GET with a
  canary operation name; no exploit content.
- Payload source: the observed document from history; extended documents via `@file`.
- Required insertion-point capabilities: request-level re-shaping (method + query
  placement), GraphQL points (SC7).
- Expected response transformations: URL-encoding of the document in the query.

## Safety and limitations

- Standard class: the canary mutation is a harmless named operation; on a real target
  a honoured mutation does change state — the issue text says so and suggests
  verifying with a read-only mutation first.
- False positives: endpoints that answer GET mutations but require an anti-CSRF token
  the check did not send — the control (GET without token) must also succeed for a
  match, else inconclusive.
- False negatives: mutations accepted only via POST with token checks — that is the
  safe behaviour, correctly not matched.

## Engine changes

None — request-level re-shaping and `diff` suffice.

## Validation

Local mock GraphQL target: (1) matched — a mock that executes the mutation on GET;
(2) not matched — a mock that refuses mutations on GET; (3) inconclusive — no known
document; (4) budget cap — slow mock ends `Inconclusive`.

## References

1. OWASP WSTG-APIT-01 Testing GraphQL — https://wstg.owasp.org/v4.2/4-Web_Application_Security_Testing/12-API_Testing/01-Testing_GraphQL/ — accessed 2026-12-19
2. CWE-352: Cross-Site Request Forgery — https://cwe.mitre.org/data/definitions/352.html — accessed 2026-12-19
3. OWASP API Security Project — https://owasp.org/www-project-api-security/ — accessed 2026-12-19
