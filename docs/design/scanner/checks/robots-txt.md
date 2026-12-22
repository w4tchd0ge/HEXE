---
id: robots-txt
title: Robots Exclusion File Discloses Hidden Paths
status: proposed
kind: active
vulnerability_class: robots-txt-disclosure
taxonomy:
  cwe: [CWE-200]
  capec: []
  wstg: [WSTG-INFO-03]
  owasp: []
contexts: [url, host]
detection: [error-signature, response-diff]
intrusiveness: safe
engine_requirements: [G3]
implementation: null
---

## Summary

Fetch and parse the target's robots exclusion file (RFC 9309) and report disallowed
paths that look sensitive (admin, backup, internal). The file is a public
courtesy signal, but its `Disallow` entries frequently enumerate paths the operator
did not intend to publish (WSTG-INFO-03, review of webserver metafiles).

## Preconditions

- The host root is in scope; the check sends exactly one GET for the well-known file
  location plus one random-name control.
- Safe class; hard budget.

## Detection strategy

GET the well-known robots location, parse `User-agent`/`Disallow`/`Allow` rules per
RFC 9309, and judge the disclosed paths.

### Matched

The file is served (2xx, text plane) and its rules name paths matching
sensitive-looking shapes (admin, internal, backup, .git-style), beyond what the
random-name control answers.

### Not matched

The file is absent (404 like the control), or its rules name only public paths.

### Inconclusive

The file is served but unparseable, truncated, or behind an auth wall that answers
all paths alike.

## Probe contract

- Canary or templated probe shape: the fixed well-known file path plus a random-name
  control; no payload content.
- Payload source: not applicable; extended path lists via `@file` if ever needed.
- Required insertion-point capabilities: URL-level targeting (G3).
- Expected response transformations: none; rule parsing per RFC 9309.

## Safety and limitations

- Safe class: two read-only GETs per host.
- False positives: robots files that legitimately disallow public-but-crawled paths —
  severity is info/low by default and the issue lists the matched paths for review.
- False negatives: sites that serve different robots content per user agent (the
  check sends one standard agent string).
- Privacy: disallowed paths are recorded as paths only; no crawling of the disclosed
  paths happens in this check.

## Engine changes

G3 (URL-level targeting through the one insertion-point model). No matcher changes.

## Validation

Local mock target: (1) matched — a robots file disallowing an admin-shaped path;
(2) not matched — 404 or public-only rules; (3) inconclusive — malformed file;
(4) budget cap — a non-answering mock ends `Inconclusive` at `max_requests`.

## References

1. RFC 9309: Robots Exclusion Protocol — https://www.rfc-editor.org/rfc/rfc9309.html — accessed 2026-12-19
2. OWASP WSTG-INFO-03 Review Webserver Metafiles for Information Leakage — https://owasp.org/www-project-web-security-testing-guide/stable/4-Web_Application_Security_Testing/01-Information_Gathering/03-Review_Webserver_Metafiles_for_Information_Leakage — accessed 2026-12-19
3. CWE-200: Exposure of Sensitive Information to an Unauthorized Actor — https://cwe.mitre.org/data/definitions/200.html — accessed 2026-12-19
