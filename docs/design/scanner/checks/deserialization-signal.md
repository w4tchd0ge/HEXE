---
id: deserialization-signal
title: Serialized Object Interpreted Server-Side
status: proposed
kind: active
vulnerability_class: insecure-deserialization
taxonomy:
  cwe: [CWE-502]
  capec: []
  wstg: []
  owasp: []
contexts: [insertion-point]
detection: [error-signature, anomaly]
intrusiveness: standard
engine_requirements: []
implementation: null
---

## Summary

Detect that a value at an insertion point is deserialized by the target — the class
behind insecure deserialization. The signal is interpreter behaviour: error text from
a deserializer, or an anomalous response to a serialized-looking shape versus plain
text controls.

## Preconditions

- An insertion point whose value is plausibly deserialized (cookie values, hidden
  form fields, base64-looking bodies rank first via hints).
- In scope; standard class; hard budget.

## Detection strategy

Send templated serialized-object shapes (format markers per family) alongside plain
text controls and judge the responses.

### Matched

Deserializer error text new versus baseline/controls (`new_only` signature), or the
serialized shapes produce responses outside the control distribution (`anomaly`) in a
way plain-text controls do not.

### Not matched

All shapes answer like the plain-text controls.

### Inconclusive

Uniform refusals, truncated responses, missing captures, budget exhausted.

## Probe contract

- Canary or templated probe shape: format-marker templates (serialized-object header
  shapes) plus plain-text twins; working gadget chains are NEVER shipped — real
  serialized objects are user-supplied.
- Payload source: user-provided file (`payloads = "@file"`).
- Required insertion-point capabilities: value points (cookie/body/header).
- Expected response transformations: base64/encoding-aware judging (`decoded`).

## Safety and limitations

- Standard class: marker shapes only; no gadget chains, no code execution shapes.
- False positives: apps that validate formats and error distinctly — the `verify`
  note asks whether deserialization actually occurred.
- False negatives: deserializers that fail silently — no in-band signal.

## Engine changes

None — `signature` (`new_only`) and `anomaly` suffice.

## Validation

Local mock target: (1) matched — a handler that deserializes the value and leaks a
deserializer error; (2) not matched — a handler treating the value as opaque text;
(3) inconclusive — uniform refusal; (4) budget cap — slow mock ends `Inconclusive`.

## References

1. CWE-502: Deserialization of Untrusted Data — https://cwe.mitre.org/data/definitions/502.html — accessed 2026-12-19
2. OWASP Deserialization Cheat Sheet — https://cheatsheetseries.owasp.org/cheatsheets/Deserialization_Cheat_Sheet.html — accessed 2026-12-19
