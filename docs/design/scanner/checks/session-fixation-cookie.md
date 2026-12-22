---
id: session-fixation-cookie
title: Session Identifier Not Rotated at Login
status: proposed
kind: active
vulnerability_class: session-fixation
taxonomy:
  cwe: [CWE-384]
  capec: []
  wstg: [WSTG-SESS-03]
  owasp: []
contexts: [sequence]
detection: [response-diff]
intrusiveness: standard
engine_requirements: [G7]
implementation: null
---

## Summary

Detect session fixation: the session identifier issued before authentication is still
valid after the user logs in, because the application did not rotate it. The check
runs a short sequence — capture the pre-login cookie, authenticate with a test
credential, and compare the session identifier before and after.

## Preconditions

- A login endpoint and a test credential (G7: an S6 project credential injected as a
  secret scan-time parameter; masked in the persisted task spec).
- In scope; standard class; the sequence sends only the login request and one
  authenticated re-request.

## Detection strategy

Step 1: GET the login page, capture the session cookie. Step 2: POST the login with
the test credential (template step, captures rewritten). Step 3: re-request a
known authenticated page with the pre-login cookie value.

### Matched

The pre-login session identifier still answers the authenticated page after login
(the identifier was not rotated), judged by `diff` against the post-login cookie's
own answer.

### Not matched

The pre-login identifier is refused after login (rotated or invalidated), while the
post-login identifier works.

### Inconclusive

No cookie is issued pre-login, the login fails for credential reasons, captures are
missing, or responses are truncated.

## Probe contract

- Canary or templated probe shape: no payload content — the check compares cookie
  values across a login sequence; the credential is a user-supplied secret parameter.
- Payload source: user-provided credential via `[check.params]` (`secret = true`).
- Required insertion-point capabilities: sequence steps with capture/rewrite (built),
  authenticated scanning (G7).
- Expected response transformations: cookie-jar continuity across steps.

## Safety and limitations

- Standard class: one login with a test credential the user supplied; the check does
  not attempt to hijack anything.
- False positives: applications that keep the same cookie value but rotate the
  server-side session — the authenticated re-request with the OLD value must actually
  succeed for a match.
- Gate: this family was previously halted by the automated safety check (see roadmap
  open question 4); schedule only with explicit user go-ahead.

## Engine changes

G7 (authenticated scanning: S6 credential as a masked scan-time parameter).

## Validation

Local mock target with a scripted login: (1) matched — the mock keeps the pre-login
session valid after authentication; (2) not matched — the mock rotates the identifier
at login; (3) inconclusive — no pre-login cookie; (4) budget cap — a slow mock ends
`Inconclusive` at `max_requests`.

## References

1. OWASP WSTG-SESS-03 Testing for Session Fixation — https://owasp.org/www-project-web-security-testing-guide/stable/4-Web_Application_Security_Testing/06-Session_Management_Testing/03-Testing_for_Session_Fixation — accessed 2026-12-19
2. CWE-384: Session Fixation — https://cwe.mitre.org/data/definitions/384.html — accessed 2026-12-19
3. OWASP Session Management Cheat Sheet — https://cheatsheetseries.owasp.org/cheatsheets/Session_Management_Cheat_Sheet.html — accessed 2026-12-19
