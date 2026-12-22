---
id: backup-file-probe
title: Unreferenced Backup File Served
status: built
kind: active
vulnerability_class: backup-file-exposure
taxonomy:
  cwe: [CWE-530, CWE-538]
  capec: []
  wstg: [WSTG-CONF-04]
  owasp: []
contexts: [url]
detection: [error-signature, response-diff]
intrusiveness: safe
engine_requirements: [G3]
implementation: crates/hexe-core/src/scanner/checks/backup-file-probe.toml
---

## Summary

Detect that an old or backup copy of a known URL (editor backups, archive suffixes,
dated copies) is served by the target. Such files can disclose source code,
credentials or fixed vulnerabilities. The check requests a small set of templated
backup-name shapes derived from a URL already seen in history and judges the answers.

## Preconditions

- A URL of the target is known from proxy history (the base for the name shapes).
- The target is in scope; the check sends only GET requests for derived names.

## Detection strategy

For each templated name shape (suffix and prefix variants of the base path), send one
GET and compare with the baseline answer for the base URL.

### Matched

A derived name answers 2xx with a body that is not the target's custom error page and
differs from the base URL's answer, or carries a signature of source/config content.

### Not matched

Every derived name answers 404/403 or the same custom error page as a random
nonexistent name (a control request with a random name establishes that baseline).

### Inconclusive

The target answers all names alike (wildcard host), the control request itself
answers 2xx, or responses are truncated.

## Probe contract

- Canary or templated probe shape: backup-name shapes derived from the base URL
  (suffix/prefix templates); a random-name control request.
- Payload source: user-provided file for any real name list (`payloads = "@file"`).
- Required insertion-point capabilities: URL-level targeting (G3), none beyond GET.
- Expected response transformations: none; judge status, length and body similarity.

## Safety and limitations

- Safe class: read-only GETs, small fixed request count, hard `max_requests` budget.
- False positives: wildcard hosts and SPA fallbacks answer everything 2xx — the
  random-name control must catch this, else the run is inconclusive.
- False negatives: names outside the templated shapes are not tried; real name lists
  are user-supplied.

## Engine changes

G3 (URL-level targeting through the one insertion-point model). No matcher changes.

## Validation

Local in-process mock target: (1) matched — a `.bak`-style sibling of a known URL
serves content; (2) not matched — all derived names 404 like the random control;
(3) inconclusive — wildcard host answers every name 2xx; (4) budget cap — a mock that
never answers ends the run `Inconclusive` at `max_requests`.

## As built (SR2, 2026-12-19)

`crates/hexe-core/src/scanner/checks/backup-file-probe.toml`, profile `surface`.

- Point: `path.suffix` of a **GET** row whose baseline is 200 and whose last path segment
  names a file (`when.path`); five suffix shapes (`.bak`, `.old`, `.orig`, `.save`, `~`).
  A POST row, an extension-less route or a non-200 baseline is not applicable, nothing sent.
- Random-name baseline: `control = "sibling"` sends one random name per payload shape
  (`/app/index.php.cbl`, `.pme`, `.psjh`, `.tbwf`, `index.phpa`: same place and length) and every
  probe is judged against **them**, not against the page. Matched = 2xx, and a status or
  body unlike the controls (`diff`), and no error-page title. Server-side source in the copy
  raises it to high / certain.
- A wildcard host is judged, not inconclusive: a probe that answers like the random names
  (catch-all home page, a 200 soft 404 echoing the path, a redirect to login, a router that
  drops the suffix) is not matched; one that stands out from them is a served copy. Budget 11
  (baseline, five controls, five probes); a cut run is inconclusive (`budget exhausted`).

## References

1. OWASP WSTG-CONF-04 Review Old Backup and Unreferenced Files for Sensitive Information — https://owasp.org/www-project-web-security-testing-guide/stable/4-Web_Application_Security_Testing/02-Configuration_and_Deployment_Management_Testing/04-Review_Old_Backup_and_Unreferenced_Files_for_Sensitive_Information — accessed 2026-12-19
2. CWE-530: Exposure of Backup File to an Unauthorized Control Sphere — https://cwe.mitre.org/data/definitions/530.html — accessed 2026-12-19
3. CWE-538: Insertion of Sensitive Information into Externally-Accessible File or Directory — https://cwe.mitre.org/data/definitions/538.html — accessed 2026-12-19
