---
id: vcs-metadata-exposed
title: Version-Control Metadata Directory Served
status: built
kind: active
vulnerability_class: vcs-metadata-exposure
taxonomy:
  cwe: [CWE-538]
  capec: []
  wstg: [WSTG-CONF-04]
  owasp: []
contexts: [url]
detection: [error-signature]
intrusiveness: safe
engine_requirements: [G3]
implementation: crates/hexe-core/src/scanner/checks/vcs-metadata-exposed.toml
---

## Summary

Detect that a version-control metadata directory (`.git`, `.svn`, `.hg` style) is
served by the target. Exposed metadata can disclose the full source history,
credentials in old revisions, and internal hostnames.

## Preconditions

- A host root (or known path prefix) of the target is in scope.
- The check sends only GET requests for a small fixed set of metadata paths.

## Detection strategy

Request a small set of well-known metadata paths (HEAD-style marker files of each
system) and look for their signatures.

### Matched

A metadata marker path answers 2xx with content matching that system's marker
signature (e.g. a ref/head-style text file), confirmed against the random-name
control.

### Not matched

All marker paths answer 404/403 or the custom error page, like the random control.

### Inconclusive

Wildcard answering (control also 2xx), truncated responses, or auth walls that answer
everything 401 alike.

## Probe contract

- Canary or templated probe shape: fixed metadata marker path templates plus one
  random-name control; no exploit content is requested or reconstructed.
- Payload source: user-provided file for extended path lists (`payloads = "@file"`).
- Required insertion-point capabilities: URL-level targeting (G3).
- Expected response transformations: none.

## Safety and limitations

- Safe class: a handful of read-only GETs per host, bounded by `max_requests`.
- The check reports exposure of metadata only; it never downloads or rebuilds
  history content beyond the marker response needed as evidence.
- False positives: a docs page that quotes marker text — mitigated by requiring the
  marker signature on the marker path itself, not anywhere in the site.

## Engine changes

G3 (URL-level targeting). No matcher changes.

## Validation

Local mock target: (1) matched — a marker path serves marker content; (2) not matched
— all marker paths 404 like the control; (3) inconclusive — wildcard 2xx host;
(4) budget cap — non-answering mock ends `Inconclusive` at `max_requests`.

## As built (SR2, 2026-12-19)

`crates/hexe-core/src/scanner/checks/vcs-metadata-exposed.toml`, profile `surface`.

- Point: `path.full` of any **GET** row, replaced by the root marker files `/.git/HEAD`,
  `/.git/config`, `/.hg/requires`, `/.svn/wc.db` (the host root only; a prefix such as
  `/app/.git/` is a follow-up). `dedup = "host"`: one issue per host, whichever row found it.
- Matched = 2xx, the body **is** the marker file from start to end (anchored shapes: a ref
  line or object id, a `[core]` section with `repositoryformatversion`, a requirements list
  with `revlogv1`, a database header), and the answer differs from two random names in the
  same directory (`control = "sibling"`: `/.git/IFBE`). A page quoting the marker text, a
  host answering every name alike (even with the marker text), a 403 directory: not
  matched. A response cut at the size limit: inconclusive. Budget 7.

## References

1. OWASP WSTG-CONF-04 Review Old Backup and Unreferenced Files for Sensitive Information — https://owasp.org/www-project-web-security-testing-guide/stable/4-Web_Application_Security_Testing/02-Configuration_and_Deployment_Management_Testing/04-Review_Old_Backup_and_Unreferenced_Files_for_Sensitive_Information — accessed 2026-12-19
2. CWE-538: Insertion of Sensitive Information into Externally-Accessible File or Directory — https://cwe.mitre.org/data/definitions/538.html — accessed 2026-12-19
