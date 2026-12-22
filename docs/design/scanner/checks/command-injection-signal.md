---
id: command-injection-signal
title: OS Command Interpreted from Input
status: proposed
kind: active
vulnerability_class: os-command-injection
taxonomy:
  cwe: [CWE-78]
  capec: []
  wstg: [WSTG-INPV-12]
  owasp: []
contexts: [insertion-point]
detection: [error-signature, timing, response-diff]
intrusiveness: standard
engine_requirements: []
implementation: null
---

## Summary

Detect that a value at an insertion point reaches an operating-system command
interpreter on the target. The check escalates through three public techniques:
error text from the shell, a response difference between two templated shapes, and a
server-side delay — the same escalation ladder HEXE already uses for the SQL family.

## Preconditions

- An insertion point whose value is plausibly passed to a system command (name or
  value hints rank it first; they never hide the check).
- In scope; standard class; hard `max_requests` budget.

## Detection strategy

Send templated probe shapes at the point and judge the responses.

### Matched

Any of: (a) shell/parser error text appears that the baseline and controls do not
contain (`new_only` signature); (b) a paired true/false shape pair separates cleanly
against the control distribution (`diff`); (c) a delay shape delays the response
beyond the timing threshold across samples (`time`, with the existing scale
corroboration).

### Not matched

All shapes answer like the controls: no new error text, no separation, no delay.

### Inconclusive

Required captures missing, responses truncated, timing noise above the threshold
margin, or the budget exhausted mid-run.

## Probe contract

- Canary or templated probe shape: benign marker canaries plus templated
  command-separator and delay shapes; the concrete separator/delay strings are NOT
  shipped — they come from a user-supplied file.
- Payload source: user-provided file (`payloads = "@file"`); in-box shapes are
  non-functional placeholders.
- Required insertion-point capabilities: value points (param/body/cookie/header).
- Expected response transformations: error-text normalization, encoding-aware
  reflection judging.

## Safety and limitations

- Standard class: probe shapes are non-destructive canaries; real command strings are
  user-supplied and the user's responsibility.
- False positives: error pages that quote shell text — mitigated by `new_only` and
  the control distribution.
- False negatives: blind injection with no error, no diff and no delay — the OOB
  family (`blind-injection-oast`) covers that channel.

## Engine changes

None — the existing matchers, calibration and budgets suffice.

## Validation

Local mock target: (1) matched — a handler that passes the value to a shell and leaks
its error text; (2) not matched — a handler that treats the value as data; (3)
inconclusive — truncated responses; (4) budget cap — a slow mock ends the run
`Inconclusive` at `max_requests`. FP trap: a docs page quoting shell errors stays
quiet.

## References

1. OWASP WSTG-INPV-12 Testing for Command Injection — https://owasp.org/www-project-web-security-testing-guide/stable/4-Web_Application_Security_Testing/07-Input_Validation_Testing/12-Testing_for_Command_Injection — accessed 2026-12-19
2. OWASP OS Command Injection Defense Cheat Sheet — https://cheatsheetseries.owasp.org/cheatsheets/OS_Command_Injection_Defense_Cheat_Sheet.html — accessed 2026-12-19
3. CWE-78: Improper Neutralization of Special Elements used in an OS Command — https://cwe.mitre.org/data/definitions/78.html — accessed 2026-12-19
