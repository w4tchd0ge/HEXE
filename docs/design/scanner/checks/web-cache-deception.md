---
id: web-cache-deception
title: Personalised Response Cached Under a Shared URL
status: proposed
kind: active
vulnerability_class: web-cache-deception
taxonomy:
  cwe: [CWE-525]
  capec: []
  wstg: []
  owasp: []
contexts: [url, path]
detection: [response-diff]
intrusiveness: standard
engine_requirements: [G3]
implementation: null
---

> **Coded 2026-12-26 (build-free session, user instruction; worktree `/mnt/junk/scanner-next`)**:
> implemented build-free — NOT COMPILED, UNTESTED; red-first procedure in the commit
> message. How the record maps to the engine: the probe is two steps sending the SAME
> suffixed URL — step `personal` is the check's one `insertion` step (compile() allows
> exactly one; the payload is baked at `path.suffix`, cookie jar on) and step `anon`
> re-sends the request under test (`source = "original"`, the `cache-poisoning-confirm`
> shape) with the same suffix patched back on (`path.suffix` rewrite reading
> `{{payload.transformed}}`; the in-box shapes avoid every character the path encoding
> would transform, so both URLs are byte-identical), the Cookie and Authorization
> headers rewritten to an invalid marker and `no_cookie_jar` — this realizes the
> record's "two identities or one anonymous re-request" without an engine change.
> Deviations vs this record: (1) the personalised markers are a REQUIRED scan-time
> parameter (`personalised_markers`, regex, min 4 chars — the dedicated test identity's
> display name, never real user data) interpolated into the signature pattern; without
> it the run is refused pre-send (MissingParams/ParamRefused) instead of judging
> inconclusive — no traffic either way; (2) "no cache headers present" and "the target
> normalises the suffix away" read NOT-MATCHED, not inconclusive — the engine has no
> member whose absence yields inconclusive (`twin_no_cache` pins the quiet reading);
> (3) an anonymous answer to the ORIGINAL url as reference (excluding public pages
> in-engine) is not expressible — detect members judge one step's answer only; a public
> page showing the marker to everyone behind a caching CDN can still fire (this
> record's own false-positive class) — the verify text puts the manual confirmation on
> the operator; engine gap listed in REPORT.md, no engine change made; (4) the suffix
> list ships as in-box static-looking shapes with the per-probe nonce (non-destructive
> fresh GET URLs) instead of `payloads = "@file"` — a built-in cannot use `@file`
> (NoFileResolver); a project copy can, as with `path-traversal`; (5) no [check.hints]
> table (QA-2821 contract); (6) severity high (the record names none; CWE-525 private
> data served cross-user, same grade as `cache-poisoning-confirm`), both detect members
> capped at 0.8 (firm) — a human confirms before action. Sessions carried outside the
> Cookie/Authorization headers (URL tokens) are not stripped. status/implementation
> left for the coordinator until green.

## Summary

Detect web cache deception: a path-confused URL (a static-looking suffix appended to
a personalised page) makes a shared cache store the private response under a URL
other users can then fetch. Distinct from the existing `cache-poisoning-confirm`
check, which plants a marker in an unkeyed header; this check confuses the cache key
via the path.

## Preconditions

- A personalised baseline response (answers differently per session) from history.
- A caching layer in front of the target (judged from response headers).

## Detection strategy

Request the baseline URL with a templated static-looking path suffix, twice: once
with the tester's session and once without (or with a second identity). Judge whether
the second request receives the first request's personalised content.

### Matched

The suffixed URL answers the second (unauthenticated) request with content that
matches the first request's personalised markers, and cache headers indicate the
response was stored.

### Not matched

The suffixed URL answers 404, or answers each request with its own session's content
(no cross-request leakage).

### Inconclusive

No cache headers present, responses truncated, or the target normalises the suffix
away (answers identical to baseline for both requests).

## Probe contract

- Canary or templated probe shape: static-suffix path templates plus a per-probe
  nonce marker in the personalised content; no exploit strings.
- Payload source: user-provided file for suffix lists (`payloads = "@file"`).
- Required insertion-point capabilities: URL/path-level targeting (G3); two
  identities or one anonymous re-request.
- Expected response transformations: body similarity against the personalised
  baseline, cache-header signature.

## Safety and limitations

- Standard class: two to four GETs; stores nothing on the target, but a matched run
  does cause a shared cache to hold a private response briefly — the issue text says
  so and suggests cache-purge verification.
- False positives: CDNs that cache anonymous content only — the unauthenticated
  re-request must actually return the personalised markers.

## Engine changes

G3 (URL/path targeting). Uses the existing `diff` matcher and calibration controls.

## Validation

Local mock target with a scripted cache: (1) matched — cache stores the personalised
suffixed response and serves it to the anonymous request; (2) not matched — cache
keys include the session or the suffix 404s; (3) inconclusive — no cache layer;
(4) budget cap — non-answering mock ends `Inconclusive` at `max_requests`.

## References

1. OWASP Web Cache Security Cheat Sheet (covers web cache deception and web cache poisoning) — https://cheatsheetseries.owasp.org/cheatsheets/Web_Cache_Security_Cheat_Sheet.html — accessed 2026-12-19
2. CWE-525: Use of Web Browser Cache Containing Sensitive Information — https://cwe.mitre.org/data/definitions/525.html — accessed 2026-12-19
