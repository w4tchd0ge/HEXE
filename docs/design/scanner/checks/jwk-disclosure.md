---
id: jwk-disclosure
title: Public Verification Keys Disclosed at Well-Known Locations
status: proposed
kind: active
vulnerability_class: jwk-set-disclosure
taxonomy:
  cwe: [CWE-200]
  capec: []
  wstg: []
  owasp: [API-Security]
contexts: [url, host]
detection: [error-signature, response-diff]
intrusiveness: safe
engine_requirements: [G3]
implementation: null
---

## Summary

Detect JWK Sets (RFC 7517) served at well-known locations. Public verification keys
are meant to be public, so exposure alone is informational — the finding matters when
the set also contains private key material, unexpected issuers, or keys for
environments that should not be reachable (privacy review required). The check never
uses a discovered key to forge or verify anything.

## Preconditions

- The host root is in scope; safe class; read-only GETs with a random-name control.

## Detection strategy

GET well-known JWKS path shapes and judge whether the answer is a JSON key set per
RFC 7517.

### Matched

A probed path answers 2xx with a JSON document whose structure matches a JWK Set
(`keys` array with `kty` members), where the random-name control does not.

### Not matched

Every probed path answers like the control, or the JSON is not a key set.

### Inconclusive

Truncated bodies, wildcard 2xx hosts, or auth walls answering all paths alike.

## Probe contract

- Canary or templated probe shape: fixed well-known JWKS path templates plus a
  random-name control; no key material is generated or used.
- Payload source: user-provided file for extended path lists (`payloads = "@file"`).
- Required insertion-point capabilities: URL-level targeting (G3).
- Expected response transformations: JSON parsing with size caps; hostile JSON never
  panics the parser.

## Safety and limitations

- Safe class: read-only GETs; the check does not fetch `jku`/`x5u` URLs found inside
  tokens and does not send modified tokens (see the offline record
  `jwt-weak-hmac-secret` for the related prohibitions).
- Privacy review (required before enabling): record key IDs and algorithms only;
  never record private key material if present — mask `d`, `p`, `q`, `dp`, `dq`,
  `qi`, `k` members in the issue.
- False positives: intended public JWKS endpoints — severity info by default; the
  issue states that public keys are expected to be public.
- False negatives: key sets served only to authenticated callers.

## Engine changes

G3 (URL-level targeting). No matcher changes.

## Validation

Local mock target: (1) matched — a path serving a RFC 7517 key set; (2) not matched
— 404 or non-JWKS JSON; (3) inconclusive — truncated body; (4) budget cap — a
non-answering mock ends `Inconclusive`; plus a redaction case asserting private key
members never reach the issue text.

## References

1. RFC 7517: JSON Web Key (JWK) — https://www.rfc-editor.org/rfc/rfc7517.txt — accessed 2026-12-19
2. CWE-200: Exposure of Sensitive Information to an Unauthorized Actor — https://cwe.mitre.org/data/definitions/200.html — accessed 2026-12-19
3. OWASP API Security Project — https://owasp.org/www-project-api-security/ — accessed 2026-12-19
