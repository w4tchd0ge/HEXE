---
id: xpath-injection-signal
title: XPath Query Altered by Input
status: implemented
kind: active
vulnerability_class: xpath-injection
taxonomy:
  cwe: [CWE-91]
  capec: []
  wstg: [WSTG-INPV-09]
  owasp: []
contexts: [insertion-point]
detection: [error-signature, response-diff]
intrusiveness: standard
engine_requirements: []
implementation: 0108e4f3741a97d8a1a5f3257893423fd175f54c
---

## Summary

Detect that a value at an insertion point alters an XPath query evaluated on the
target (login lookups, config readers), per the public description of XPath
injection.

## Preconditions

- An insertion point whose hints suggest a query-built lookup.
- In scope; standard class; hard budget.

## Detection strategy

Send templated XPath-metacharacter shapes and judge the answers.

### Matched

XPath parser error text new versus baseline (`new_only` signature), or a paired
true/false shape pair separates against the control distribution (`diff`) — the
classic boolean-blind signal described publicly for this class.

### Not matched

All shapes answer like the controls.

### Inconclusive

Truncated responses, uniform refusals, missing captures, budget exhausted.

## Probe contract

- Canary or templated probe shape: two minimal non-destructive syntax breakers ship
  in-box (`hexeXPath(` and `hexeXPath)`, one unbalanced parenthesis each — user
  decision 2026-12-22, payload rule loosened globally); richer metacharacter shapes
  stay user-supplied.
- Payload source: in-box syntax breakers, plus a user-provided file
  (`payloads = "@xpath.txt"` in a project copy) for working strings.
- Required insertion-point capabilities: value points.
- Expected response transformations: error-text normalization, boolean-pair judging.

## Safety and limitations

- Standard class: canary shapes only.
- False positives: pages quoting XPath syntax — `new_only` and controls mitigate.
- False negatives: fully blind variants — recorded with a `verify` note.

## Engine changes

None — existing matchers suffice (`pair` + `diff` from SC5 covers the boolean case).

## Validation

Local mock target: (1) matched — a handler evaluating an XPath built from the value
leaks an error or separates a boolean pair; (2) not matched — a parameterized
handler; (3) inconclusive — truncated responses; (4) budget cap — slow mock ends
`Inconclusive`.

## References

1. OWASP WSTG-INPV-09 Testing for XPath Injection — https://owasp.org/www-project-web-security-testing-guide/stable/4-Web_Application_Security_Testing/07-Input_Validation_Testing/09-Testing_for_XPath_Injection — accessed 2026-12-19
2. CWE-91: XML Injection (covers XPath query alteration) — https://cwe.mitre.org/data/definitions/91.html — accessed 2026-12-19

## Built (2026-12-22)

- Implementation: `crates/hexe-core/src/scanner/checks/xpath-injection-signal.toml` (BUILTIN_CHECKS entry in `check.rs`, member of `injection-signals.profile.toml`), fixtures `crates/hexe-core/tests/scanner_gt/checks/sr3_xpath.rs`. Red run on the working tree at HEAD `e4191cd9b`: `test result: FAILED. 1 passed; 22 failed; 0 ignored; 0 measured; 1590 filtered out` (all `unknown check`). Green run (filter `sr3`, same tree): `test result: ok. 47 passed; 0 failed; 0 ignored; 0 measured; 1566 filtered out` — the built-in probes alone detect the vulnerable mock; the parameter-bound twin, the quoted-error negative and every trap stay quiet; truncation and budget cap end inconclusive. `cargo clippy --workspace --all-targets -- -D warnings` clean; `cargo fmt --all -- --check` clean.
- Payloads are the two minimal non-destructive syntax breakers `hexeXPath(` and `hexeXPath)` (one unbalanced parenthesis each) under the global payload-rule loosening of 2026-12-22 (user decision; no per-check exception needed) — no wildcards, no always-true expressions, nothing that widens or changes a query. The vulnerable fixture builds `//users[<value>]` by raw interpolation into predicate position and errors when the expression is unbalanced; the safe twin binds the value as an XPath variable, so the value never enters the expression text; an app showing an XPath error on every request gives no finding (`new_only`).
- Deviation from the Detection strategy above: detect mode is `all` (signature AND diff, the error-dialect configuration), not "or" — a lone diff reads WAF block pages and dynamic pages as injection; the boolean-blind pair channel stays with `boolean-differential`'s user-pointed pair. The "uniform refusals → inconclusive" clause is deferred: the engine has no per-host refusal grammar yet.
- Status follow-ups (2026-12-22): scorecard regenerated — row 8 TP · 0 FP · 9 TN · 0 FN · 1 N/A (lease `lease-1a2a2bf344e-b3270d`, exit=0; `test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 1612 filtered out; finished in 107.49s`). Still open: 7 hexe-tui tool snapshot tests need regeneration for the check-catalogue growth (mechanical drift, includes the LDAP session's drift) — the instructed `INSTA_UPDATE=always` lease form was refused by the build guard (`environment assignment not allowed: INSTA_UPDATE`), so regeneration is blocked pending a coordinator-approved form; the `.snap.new` proposals from the earlier workspace run remain on disk, uncommitted.
