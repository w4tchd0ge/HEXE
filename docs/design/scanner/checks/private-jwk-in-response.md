---
id: private-jwk-in-response
title: Private JSON Web Key in a Response
status: built
kind: passive
vulnerability_class: key-material-disclosure
taxonomy:
  cwe: [CWE-200]
  capec: []
  wstg: []
  owasp: []
contexts: [response]
detection: [body-analysis]
engine_requirements: []
implementation: crates/hexe-core/src/scanner/passive/builtins/private_jwk_in_response.rs
---

## Summary

Report a JSON response that contains a JSON Web Key with its private or symmetric part.
Published key sets carry public members only, so there is hardly an innocent reason for a private one.
`secret-in-response` covers PEM keys and vendor tokens, not this form;
`jwk-disclosure` (not built) actively looks for key sets.

## Preconditions

- An in-scope JSON response within the 1 MiB body cap.

## Detection strategy

Parse the document and look at each object with a `kty`.

### Matched

RSA with `n` and `d`, EC or OKP with `crv` and `d`, or `oct` with `k`, where the secret
member is base64url text that looks random. A private key is high and certain. A
symmetric key (`oct`) is medium and firm with advice of its own: it has no public part
to publish, and some protocols share one on purpose.

### Not matched

A Clear Key licence (W3C Encrypted Media Extensions: `keys` with the `type`
`temporary` or `persistent-license`), public keys, masked or elided members, other objects with a `d` member, keys under an
`example` or `examples` member of an API description.

### Inconclusive

A document that does not parse or is cut at the cap: quiet.

## Safety and limitations

- One issue per host and key (a short hash of it). The key is never recorded.
- False positives: test keys served on purpose; clients that keep their own key.
- False negatives: keys in HTML, in scripts, or as a JSON string inside JSON.

## Probe contract

Not applicable. This passive check sends no probes and modifies no traffic.

## Validation

`crates/hexe-core/tests/scanner_gt/checks/passive/sr8.rs`: matched, not matched and
quiet cases from ordinary traffic, masking, one issue for 50 repeats, no connection
made; the check is also run over the fixtures of every other passive check, and its
cost is checked to grow linearly with the body. Parsers have proptests.

## References

1. RFC 7517: JSON Web Key (JWK) — https://www.rfc-editor.org/rfc/rfc7517.txt — accessed 2026-12-19
2. RFC 7518: JSON Web Algorithms (JWA), §6 — https://www.rfc-editor.org/rfc/rfc7518.txt — accessed 2026-12-19 (§3.2 read then; §6 to verify)
3. CWE-200: Exposure of Sensitive Information to an Unauthorized Actor — https://cwe.mitre.org/data/definitions/200.html — accessed 2026-12-19
