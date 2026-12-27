---
id: viewstate-without-mac
title: ViewState Without MAC Protection
status: built
kind: passive
vulnerability_class: viewstate-integrity
taxonomy:
  cwe: [CWE-345]
  capec: []
  wstg: []
  owasp: []
contexts: [response]
detection: [body-analysis]
engine_requirements: []
implementation: crates/hexe-core/src/scanner/passive/builtins/viewstate_without_mac.rs
---

## Summary

Detect ASP.NET ViewState fields observed in traffic that carry no message
authentication code (MAC). Without MAC protection the serialized view state is not
integrity-protected, so a client can tamper with it (CWE-345). The check only
observes: it decodes the value to find where the state ends, and never interprets,
modifies or replays it.

## Preconditions

- An observed in-scope HTML response containing a ViewState-shaped hidden field.
- Passive only: reads `PassiveExchange` bytes (`passive/mod.rs:80`), head cap 64 KiB,
  body cap 1 MiB (`passive/mod.rs:62-64`).

## Detection strategy

Inspect observed response bodies for the well-known ViewState hidden-field marker and
judge whether the value carries MAC protection per the public framework documentation.

### Matched

A ViewState field is present whose value shape indicates no MAC (per the framework's
documented protected/unprotected formats), on a page that posts back.

### Not matched

No ViewState field observed, or the observed value carries the documented protected
format.

### Inconclusive

Body truncated before the field, malformed markup, or the framework version cannot be
determined from observed headers.

### As built (SR8)

A signed value is the serialized state followed by a keyed hash. The check walks the
state's tokens and compares their end with the end of the value: equal means no hash
(matched), bytes left over mean a hash (not matched). Encrypted state has no readable
header. Unknown tokens, cut values, state split over several fields
(`__VIEWSTATEFIELDCOUNT`), partial postbacks and the ASP.NET 1.x text format are quiet.
The token layout is general knowledge of the `ObjectStateFormatter` format, written
without opening a document (SR8.b names one and checks against it), and was not tested against a live ASP.NET server; an error in it makes the walk fail, which is
quiet. Medium: whether tampering leads further depends on the application.

## Probe contract

Not applicable. This passive check sends no probes and modifies no traffic.

## Safety and limitations

- Zero target egress; one issue per host.
- Redaction: the ViewState value itself is never recorded in the issue; only the
  field name and the protection verdict.
- False positives: non-ASP.NET pages that happen to use similar field names — the
  marker requires the framework-specific field name plus a postback form.
- False negatives: ViewState served only to authenticated sessions not present in
  observed traffic.
- Repeated headers and malformed input are handled without panicking (hostile-input
  rule); mixed-case attribute names are normalized.

## Engine changes

None. Native: a signature cannot tell where the state ends.

## Validation

Local mock messages: (1) matched — HTML with an unprotected ViewState field;
(2) not matched — protected-format value or no field; (3) inconclusive — truncated
body; plus malformed-markup and redaction cases. Assert the passive run emits no
network events (zero egress).

## References

1. CWE-345: Insufficient Verification of Data Authenticity — https://cwe.mitre.org/data/definitions/345.html — accessed 2026-12-19
2. Microsoft Learn: Page.EnableViewStateMac Property (ViewState MAC semantics) — https://learn.microsoft.com/en-us/dotnet/api/system.web.ui.page.enableviewstatemac?view=netframework-4.8.1 — accessed 2026-12-19 (automated title extraction was partial; page content confirmed the property and its MAC semantics)
