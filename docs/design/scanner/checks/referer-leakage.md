---
id: referer-leakage
title: Cross-Origin Referer Carrying Observed Tokens
status: proposed
kind: passive
vulnerability_class: referer-token-leakage
taxonomy:
  cwe: [CWE-200]
  capec: []
  wstg: []
  owasp: []
contexts: [exchange-pair]
detection: [header-analysis]
engine_requirements: [G8]
implementation: null
---

## Summary

Detect a cross-origin `Referer` header, observed in traffic, that carries a URL
containing a token previously observed in that traffic (query-string session ids,
reset tokens, API keys). The referrer then discloses the token to a third-origin
server. Pure observation: the check correlates stored exchanges and sends nothing.

## Preconditions

- At least two observed in-scope exchanges: one whose URL carried a token-shaped
  value, and a later request whose `Referer` names that URL and whose target origin
  differs (G8 pair/referrer context from the stored rows).
- Passive only.

## Detection strategy

Correlate observed requests: for each request with a cross-origin `Referer`, check
whether the referrer URL matches a previously observed URL that carried a
token-shaped query value (existing `credentials-in-url`/`jwt-in-query` shapes).

### Matched

A cross-origin `Referer` carries a URL whose query contained a token-shaped value
observed earlier in the same project history.

### Not matched

No cross-origin referrer carries a previously observed token-bearing URL, or all
referrers are same-origin.

### Inconclusive

Referrer scheme/origin unknown, heads truncated, or the earlier token-bearing
exchange has been garbage-collected from history.

## Probe contract

Not applicable. This passive check sends no probes and modifies no traffic.

## Safety and limitations

- Zero target egress; dedup per host pair.
- Redaction: token values are masked; only the fact of leakage and the origins are
  recorded.
- False positives: referrers that carry public, non-token query values — the
  token-shape test (existing credential/JWT shapes) must fire.
- False negatives: tokens passed in fragments (never sent in Referer) or referrers
  stripped by policy before observation.
- Privacy: this check reads stored history only; it never contacts the referrer
  target.

## Engine changes

G8 (approved SR1): `PassiveExchange` gains scheme/referrer context from the stored
row so the pair can be judged from observed bytes only.

## Validation

Local mock message pairs: (1) matched — request B (origin X) with Referer naming
request A's token-bearing URL (origin Y); (2) not matched — same-origin referrer or
no token in A; (3) inconclusive — unknown scheme/truncated head; plus redaction and
malformed-header cases. Assert no network events (zero egress).

## References

1. RFC 9110: HTTP Semantics (Referer header field and its privacy considerations) — https://www.rfc-editor.org/rfc/rfc9110.txt — accessed 2026-12-19
2. CWE-200: Exposure of Sensitive Information to an Unauthorized Actor — https://cwe.mitre.org/data/definitions/200.html — accessed 2026-12-19
