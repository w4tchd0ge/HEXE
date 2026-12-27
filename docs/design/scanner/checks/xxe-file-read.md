---
id: xxe-file-read
title: Local File Disclosed Through XML External Entity
status: proposed
kind: active
vulnerability_class: xml-external-entity-file-read
taxonomy:
  cwe: [CWE-611]
  capec: []
  wstg: [WSTG-INPV-07]
  owasp: []
contexts: [insertion-point]
detection: [response-diff, error-signature]
intrusiveness: standard
engine_requirements: []
implementation: null
---

> **Coded 2026-12-26 (build-free session, user instruction; worktree `/mnt/junk/scanner-next`)**:
> implemented build-free — NOT COMPILED, UNTESTED; red-first procedure in the commit
> message. Deviations vs this record: (1) detection ships mode "all" (signature AND diff)
> where this record says "or" — a lone diff fires on WAF block pages (family error-dialect
> configuration, as with the SR3 siblings); (2) the control document is realized as the
> plain-document payload `<r>hexe</r>` inside the payload set (calibration canaries are not
> XML-shaped); (3) signature patterns are error-phrase and content-marker only, never the
> canary path itself, so echo apps (this record's false-positive case) stay quiet —
> `trap_echo` pins it; (4) contexts are the three value points param/form/json — documents
> ride as decoded values, so no engine change was needed for field-borne XML; raw-body XML
> endpoints (the body IS the document) are NOT covered and need a raw-body send mode
> (engine gap listed in REPORT.md); (5) no [check.hints] table (QA-2821 contract).
> status/implementation left for the coordinator until green.

## Summary

Detect that an XML body input makes the target's parser resolve an external entity
that reads a local file into the response. Complements the existing
`xml-external-resolution` check, which watches out-of-band resolution through the
Oracle; this check judges the in-band file-content signal.

## Preconditions

- An insertion point inside an XML body (the XML detector from SC7 emits these
  points), or a value point on an XML-accepting endpoint.
- In scope; standard class; hard budget.

## Detection strategy

Send a templated XML document shape whose external entity names a canary file
(a fixed, harmless path template), plus a control document without the entity.

### Matched

The response contains content matching the canary file template (reflection of the
file's expected marker) that the control document does not produce — a clean `diff`
separation; or XML parser error text naming entity resolution, new versus baseline.

### Not matched

The entity is not resolved: the response matches the control, or the parser refuses
external entities uniformly.

### Inconclusive

The endpoint does not parse XML (answers both documents alike with a generic error),
responses are truncated, or the file content is reflected only partially.

## Probe contract

- Canary or templated probe shape: an XML document template with an external-entity
  declaration naming a canary file path; the concrete entity syntax per parser family
  is user-supplied, not shipped.
- Payload source: user-provided file (`payloads = "@file"`).
- Required insertion-point capabilities: XML body points (SC7 detector) or raw body
  value points.
- Expected response transformations: XML escaping normalization before comparison.

## Safety and limitations

- Standard class: the canary file is a fixed harmless path template; the check never
  reads real sensitive files unless the user supplies the path.
- False positives: applications that echo the submitted XML back — the control
  document (same shape, no entity) must not produce the marker.
- False negatives: parsers that resolve entities but never reflect content — covered
  by the OOB check.

## Engine changes

None — XML points (SC7), `diff` and `new_only` signatures suffice.

## Validation

Local mock target: (1) matched — a handler whose XML parser resolves the entity and
includes the canary file content; (2) not matched — a handler with external entities
disabled; (3) inconclusive — a handler that rejects all XML uniformly; (4) budget cap
— slow mock ends `Inconclusive`.

## References

1. OWASP WSTG-INPV-07 Testing for XML Injection — https://owasp.org/www-project-web-security-testing-guide/stable/4-Web_Application_Security_Testing/07-Input_Validation_Testing/07-Testing_for_XML_Injection — accessed 2026-12-19
2. CWE-611: Improper Restriction of XML External Entity Reference — https://cwe.mitre.org/data/definitions/611.html — accessed 2026-12-19
