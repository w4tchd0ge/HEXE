---
id: code-injection
title: Code Interpreted from Input
status: proposed
kind: active
vulnerability_class: code-injection
taxonomy:
  cwe: [CWE-94]
  capec: []
  wstg: [WSTG-INPV-11]
  owasp: []
contexts: [insertion-point]
detection: [error-signature, response-diff]
intrusiveness: standard
engine_requirements: []
implementation: null
---

## Summary

Detect that a value at an insertion point is evaluated as code by the target
(language-level `eval`-style interpretation), per WSTG-INPV-11. Distinct from OS
command injection (SR3 `command-injection-signal`, CWE-78) and from template
evaluation (SR3 `ssti-expression-eval`): this class is general-purpose code
evaluation in the application's own language.

## Preconditions

- An insertion point whose value plausibly reaches an evaluator (hints rank
  expression-shaped values first).
- In scope; standard class; hard `max_requests` budget.

## Detection strategy

Send templated code-evaluation canary shapes (an expression that evaluates to a fixed
constant) plus literal twins, and judge the responses.

### Matched

The evaluated constant appears where the literal twin shows the raw expression — a
clean `diff`/reflection separation against controls — or language runtime error text
appears that the baseline and controls do not contain (`new_only` signature).

### Not matched

Every shape answers like its literal twin and the controls.

### Inconclusive

The value is not reflected, responses are truncated, a WAF answers all shapes
uniformly, or the budget is exhausted mid-run.

## Probe contract

- Canary or templated probe shape: an arithmetic/evaluates-to-constant canary template
  plus its literal twin; concrete per-language syntax strings are user-supplied, not
  shipped.
- Payload source: user-provided file (`payloads = "@file"`).
- Required insertion-point capabilities: value points (param/body/cookie/header).
- Expected response transformations: encoding-aware reflection judging (`decoded`),
  error-text normalization.

## Safety and limitations

- Standard class: canaries evaluate to harmless constants; no code-execution payload
  strings are shipped.
- False positives: applications that do their own expression evaluation on user text
  (rule engines, formula fields) — the issue carries a `verify` note.
- False negatives: evaluators that never reflect results — no in-band signal; the OOB
  family covers that channel.
- Scope validation, request budget, and an explicit execution decision apply; nothing
  in this record auto-sends traffic.

## Engine changes

None — `reflect` (`decoded`), `diff`, and `new_only` signatures suffice.

## Validation

Local in-process mock target: (1) matched — a handler that evaluates the value and
returns the constant; (2) not matched — a handler that treats the value as data;
(3) inconclusive — no reflection/truncated responses; (4) budget cap — a slow mock
ends the run `Inconclusive` at `max_requests`. FP trap: a page quoting code samples
stays quiet (`new_only`).

## References

1. OWASP WSTG-INPV-11 Testing for Code Injection — https://owasp.org/www-project-web-security-testing-guide/stable/4-Web_Application_Security_Testing/07-Input_Validation_Testing/11-Testing_for_Code_Injection — accessed 2026-12-19
2. CWE-94: Improper Control of Generation of Code — https://cwe.mitre.org/data/definitions/94.html — accessed 2026-12-19
