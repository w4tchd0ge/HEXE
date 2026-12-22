---
id: crossdomain-policy-probe
title: Overly Permissive Cross-Domain Policy File
status: built
kind: active
vulnerability_class: cross-domain-policy-exposure
taxonomy:
  cwe: [CWE-942]
  capec: []
  wstg: [WSTG-CONF-08]
  owasp: []
contexts: [url]
detection: [error-signature]
intrusiveness: safe
engine_requirements: [G3]
implementation: crates/hexe-core/src/scanner/checks/crossdomain-policy-probe.toml
---

## Summary

Detect that a rich-client cross-domain policy file (XML policy granted to browser
plugins) is served with an overly permissive rule — for example an allow-from rule
covering every domain, or covering untrusted domains. Such a policy lets any site
read the target's data cross-domain.

## Preconditions

- The host root is in scope; the check requests the well-known policy file paths.

## Detection strategy

GET the well-known policy paths; when a policy document is served, parse its
allow-rules and judge their breadth.

### Matched

A served policy document contains an allow rule that covers all domains or an
untrusted domain pattern (wildcard host rules), per the public description of the
policy format.

### Not matched

No policy file is served (404 like the random control), or the served policy names
only specific trusted domains.

### Inconclusive

The policy document is malformed, truncated, or behind an auth wall that answers all
paths alike.

## Probe contract

- Canary or templated probe shape: the fixed well-known policy path templates plus a
  random-name control; the check parses, it does not craft policy content.
- Payload source: not applicable (fixed paths); extended path lists via `@file`.
- Required insertion-point capabilities: URL-level targeting (G3).
- Expected response transformations: XML parsing of the served document only.

## Safety and limitations

- Safe class: two or three read-only GETs per host.
- False positives: a policy file served for a different, unrelated product on the
  same host — the issue text states the path so a person can verify.
- Scope note: these policy files matter for legacy rich-client plugins; severity is
info by default and tunable.

## Engine changes

G3 (URL-level targeting). Parsing uses the existing XML reader; no matcher changes.

## Validation

Local mock target: (1) matched — a policy file with a wildcard allow rule is served;
(2) not matched — 404, or a policy naming one specific domain; (3) inconclusive —
malformed XML; (4) budget cap — non-answering mock ends `Inconclusive`.

## As built (SR2, 2026-12-19)

`crates/hexe-core/src/scanner/checks/crossdomain-policy-probe.toml`, profile `surface`.

- Point: `path.full` of any **GET** row, replaced by `/crossdomain.xml` and
  `/clientaccesspolicy.xml`; two requests, no controls. `dedup = "host"`. Severity low.
- Matched = 2xx, the body starts as the policy document itself (its root element after an
  optional XML declaration, comments or doctype), and it holds a rule granting every domain
  (`domain="*"` on an allow rule, `uri="*"` / `http://*`). A page quoting a policy as text,
  a catch-all home page, a redirect to login, a policy naming one domain: not matched.
- No random-name control, by design: a host that serves the same permissive policy for
  every name serves it at the well-known path too, which is the flaw. Malformed XML is
  judged as text (not matched unless both shapes are present), not inconclusive; a cut
  response is inconclusive.

## References

1. OWASP WSTG-CONF-08 Test RIA Cross Domain Policy — https://owasp.org/www-project-web-security-testing-guide/stable/4-Web_Application_Security_Testing/02-Configuration_and_Deployment_Management_Testing/08-Test_RIA_Cross_Domain_Policy — accessed 2026-12-19
2. CWE-942: Permissive Cross-domain Security Policy with Untrusted Domains — https://cwe.mitre.org/data/definitions/942.html — accessed 2026-12-19
