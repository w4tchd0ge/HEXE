---
id: referer-leakage
title: Cross-Origin Referer Carrying Observed Tokens
status: built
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
implementation: crates/hexe-core/src/scanner/passive/builtins/referer_leakage.rs
---

## Summary

Detect a cross-origin `Referer` header, observed in traffic, that carries a URL
containing a token previously observed in that traffic (query-string session ids,
reset tokens, API keys). The referrer then discloses the token to a third-origin
server. Pure observation: the check correlates stored exchanges and sends nothing.

## Preconditions

- One observed request whose `Referer` is a page in scope (see As built; the plan asked
  for two exchanges: one whose URL carried a token-shaped value, and a later request whose `Referer` names that URL and whose target origin
  differs, G8 pair/referrer context from the stored rows).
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

### As built (SR8)

Judged from one request: its `Referer` names another host and has a query parameter
that is named like a credential and looks random, is named like a password, or holds a
JWT. No earlier exchange is needed, because the `Referer` shows the whole URL. A bare
`token` is tentative. Values made of words (`building-reliable-systems`) do not
count. Another port or
scheme on the same host is not reported. `credentials-in-url` skips what is reported
here, so a leak is one issue, and reports the rest (past 16 parameters, short values).

**The page must be in scope** (SCANNER-1). The check asks the scope about the page the
`Referer` names and stays quiet when it is outside. `credentials-in-url` does not read
such a `Referer` either.

**The receiving host may be out of scope** (SR8.a, user decision 2026-12-23). This check
declares that it reads such a row (`Native::reads_third_party`); no other check does and
the plugin API has no way to. The runner (`Core::leaking_page`) opens a row to a host out
of scope only when it is proxied and its first `Referer` is an absolute URL in scope; a
missing, relative or unreadable one is no match. It then hands this check alone the
request, without the response.

**What counts as a third party** (technical choice, 2026-12-24). The scope covers neither
the receiving host as a whole (`Scope::host_in_scope`) nor the one service the row went to,
its scheme, host and port (`Scope::service_in_scope`). So a path excluded from a service in
scope is no third party's and stays unread, whatever other rules say about the host's other
ports and protocols. An excluded host does count as a receiver, and so does an excluded port
or protocol: the site map writes an excluded host as an exclude for its scheme and port.

Such an issue is filed under the page's scheme, host and port; its item is the receiver
and the parameter, so a repeated leak is one issue. The title names the receiver first, with
its port when that is not the usual one (`Referer leaked to cdn.other.test: api_key`). The
page or a link chose the parameter's name, so title and detail show at most 64 characters of
it. The evidence points at the name in the stored row.

**A page is listed with at most 32 of them** (`MAX_THIRD_PARTY_PER_PAGE`). Further hosts and
parameters are counted on one more issue, `Referer leaked to further hosts: counted, not
listed`. A receiver picks its own host names and could otherwise fill the issue book, which
drops its oldest passive issues when it is full.

The issue carries the tag `third-party-receiver`, and nothing sends that request from it. Its
menus list Send to Recast and Send to Ritual disabled with the reason (a missing row would
come back as a pivot of the request), the keys and the palette answer with the same reason,
the message node has no send action, and the findings menu refuses. A finding made from it
holds a note naming the row instead of a copy of the exchange. Open the row in Traffic and it
is a recorded request like any other.

**Limit:** the row has to be recorded. With out-of-scope pass-through on, HTTPS to other
hosts is tunnelled and there is nothing to read. Of the leaks to a third party, only the
values this check accepts are reported (`credentials-in-url` does not read these rows).
Out of scope is what was true when the row was read: after a change of the scope the entry
stays, and the same leak seen again can be listed a second time, filed the other way round
(SR8.c).

## Probe contract

Not applicable. This passive check sends no probes and modifies no traffic.

## Safety and limitations

- Zero target egress; one issue per host pair and parameter, at most 32 per page for third
  parties. The scope is not changed and no host or target is added for a third party.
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
