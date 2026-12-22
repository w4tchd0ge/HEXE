---
id: http-request-smuggling
title: Front-End and Back-End Disagree on Message Framing
status: proposed
kind: active
vulnerability_class: http-request-smuggling
taxonomy:
  cwe: [CWE-444]
  capec: []
  wstg: [WSTG-INPV-15]
  owasp: []
contexts: [request]
detection: [response-diff]
intrusiveness: intrusive
engine_requirements: [G6]
implementation: null
---

## Summary

Detect HTTP request smuggling: a front-end and back-end that disagree on where one
message ends and the next begins, so a smuggled prefix poisons another user's
exchange. This is the most intrusive check in the catalog: a matched run can affect
concurrent users of the target, which is why it is intrusive-class, off by default,
and tested only against local mock targets.

## Preconditions

- A request to an in-scope target whose connection path can be pinned (G6).
- Explicit user enablement of intrusive checks; per-run confirmation.
- Never run against third-party targets; the check refuses non-lab targets unless the
  user overrides with a recorded reason.

## Detection strategy

Send two probes over one pinned keep-alive connection (G6): a framing-ambiguous
probe followed by a canary request, and judge whether the canary's answer shows the
disagreement (a response that belongs to the ambiguous probe, or a canary marker
answered out of turn).

### Matched

The second probe's response shows the first probe's canary content, or the connection
state after the pair proves the back-end parsed a different message boundary than the
front-end — a framing `diff` on raw bytes.

### Not matched

Both probes are answered in order, each with its own content, and the connection
closes cleanly.

### Inconclusive

The connection drops, the front-end normalizes framing before the back-end, responses
are truncated, or the budget ends mid-pair.

## Probe contract

- Canary or templated probe shape: framing-ambiguity templates (header-shape
  variants) plus a canary follow-up request; concrete ambiguity strings are
  user-supplied, not shipped.
- Payload source: user-provided file (`payloads = "@file"`).
- Required insertion-point capabilities: pinned-connection raw send (G6) — the one
  place the shared send engine gains a new mode.
- Expected response transformations: none; raw-byte judging.

## Safety and limitations

- Intrusive class: can desynchronize shared connections and affect other users;
  off by default, confirm-first, small fixed request count, hard budget.
- The check never runs automatically as part of a profile (profile defence-in-depth
  already refuses intrusive members).
- False positives: connection reuse quirks that mimic desync — the canary follow-up
  must actually arrive out of turn.

## Engine changes

G6: a pinned-connection send mode in the F2 send engine (two probes, one connection,
tester-controlled framing bytes). Everything else (scope gate, budget, verdicts,
history persistence) is unchanged and still applies.

## Validation

Local mock front/back-end pair only: (1) matched — a mock back-end that parses the
ambiguous framing differently and answers the canary out of turn; (2) not matched — a
strict mock pair; (3) inconclusive — a mock that drops the connection; (4) budget cap
— a non-answering mock ends `Inconclusive` at `max_requests`. No external target is
ever contacted by the tests.

## References

1. OWASP WSTG-INPV-15 Testing for HTTP Splitting Smuggling — https://owasp.org/www-project-web-security-testing-guide/stable/4-Web_Application_Security_Testing/07-Input_Validation_Testing/15-Testing_for_HTTP_Splitting_Smuggling — accessed 2026-12-19
2. CWE-444: Inconsistent Interpretation of HTTP Requests — https://cwe.mitre.org/data/definitions/444.html — accessed 2026-12-19
