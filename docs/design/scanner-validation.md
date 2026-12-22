# Scanner validation matrix (proposal)

> **Approved opt-in (user 2026-12-19):** offline cracking (e.g. `jwt-weak-hmac-secret`) is allowed as an **opt-in, per-run armed** feature, never automatic; HEXE must watch available resources (CPU, memory, candidate count, wall-clock) and stay within budget, with zero target egress. This is separate from the SR6 active session/token family, which stays unscheduled.


Status: **documentation only, uncommitted** (2026-12-19, main `765aac482`). Maps the
required validation cases onto HEXE's existing ground-truth harness conventions
(`crates/hexe-core/tests/scanner_gt/`, Phase SC rules: fixtures committed failing
first, TP / safe twin / FP traps / FN variants / dedup / scope / budget; only QA
changes tests; one commit per check — when implementation is separately authorized).

| Case | Passive records | Offline record (`jwt-weak-hmac-secret`) | Active records |
|---|---|---|---|
| Matched | mock exchange carrying the marker (e.g. unprotected ViewState, debug marker set, cross-origin token referrer) | synthetic HS256 token whose secret is in the candidate file; issue text contains no secret | mock target exhibiting the class (evaluator, SSI processor, debug path, JWKS path, robots file) |
| Not matched | safe twin: protected format / plain error page / same-origin referrer | no candidate matches; reported with the "not proof of strength" caveat | mock target treating input as data / refusing / 404 like control |
| Inconclusive | truncated head/body, unknown scheme, malformed markup | malformed token, missing signing input, incomplete candidates | truncated responses, wildcard 2xx host, uniform WAF refusal, missing required capture |
| Not applicable | wrong content type / non-HTML where the check requires HTML (`[check.when]`) | unsupported algorithm (`none`, RS256) — refused, never "strong" | `[check.when]` preconditions fail (wrong method, non-XML body, baseline not 403) → `NotApplicable` (`outcome.rs:18`) |
| False-positive traps | docs page quoting debug output; non-ASP.NET lookalike field names; public-only robots rules; intended public JWKS | candidate that almost-matches (wrong secret) must not match | pages quoting code/SSI syntax; wildcard/SPA fallbacks (random-name control); URL validators that reject internal names distinctly |
| False-negative variants | markers beyond the 1 MiB body cap; auth-only pages absent from traffic | secret outside the candidate set (reported not-matched with caveat) | blind variants with no in-band signal (OOB family covers); parsers that cap expansion silently |
| Budget cap | queue full → row dropped + counted (`passive/mod.rs:16-18`); sweep cancelled → `SweepReport.cancelled` | candidate/CPU/time cap hit mid-run → `Inconclusive`, never "strong" | `max_requests` exhausted → `Inconclusive` "budget exhausted" (`runner.rs:73`, `:760-767`) |
| Malformed / hostile input | malformed headers/HTML/JSON parsed defensively, no panic | malformed token, hostile candidate file — no panic, size-capped before allocation | hostile responses and check files — positioned TOML errors, no panic |
| Response normalization | mixed-case header names, repeated headers, entity-encoded bodies judged on raw bytes (rule 2) | base64url decoding variants of the same token | encoding-aware reflection (`decoded`), error-text normalization, chunked/gzip replies (SC1 hardening) |
| Redaction / privacy | ViewState values, referrer tokens, debug-dump secrets masked; paths only | recovered secret nowhere in title/detail/logs/evidence; keyed hash + file index only; manual promotion | cookie/auth values masked in issues; JWKS private members masked |
| Zero-egress proof | passive run emits **zero network events** (loopback sink asserts) | offline runner holds no network client; loopback sink asserts zero events; no JWKS fetch, no `jku`/`x5u`, no modified token | n/a (active by definition) — instead: scope proof below |
| Scope + budget proof | in-scope filter only; scanner/Ritual/Recast/Apprentice rows excluded | in-scope artifacts only | out-of-scope target refused pre-send (`runner.rs:296`, `:444-445`); zero accepted connections on the local server; budget cap asserted |

Every future implementation of these records gets its fixtures in `scanner_gt`
(or the offline equivalent) committed failing before the implementation commit, per
the Phase SC test-first rule.
