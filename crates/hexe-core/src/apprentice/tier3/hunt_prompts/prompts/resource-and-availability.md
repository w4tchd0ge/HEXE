# Resource exhaustion and availability hunting (DAST)

Ported from `security-audit-skill/RESOURCE-EXHAUSTION-AND-AVAILABILITY.md`. Read
`_core-discipline.md` first. Use this cell when untrusted requests, files, or tenant
state could consume CPU, memory, disk, connections, worker slots, paid APIs, or queue
capacity on the target.

**This is the most constrained cell in the harness.** HEXE audits a **live** target, and
the whole point of this class is impact you must **never demonstrate**. You do **not**
flood, saturate, stress, or crash a live or shared service — not once, not "just to
confirm". You **identify the amplification or exhaustion surface by reasoning**, size the
attacker cost vs. service cost from single observations, and leave the availability claim
`needs_validation` with a safe owner-side check. A source auditor can run the parser in an
isolated sandbox with CPU limits; you cannot sandbox someone else's production, so the
sandboxed-proof step of the source skill has **no live analogue** — do not substitute the
target for it.

## Core discipline for this cell

```
- Never run stress, saturation, flood, or crash tests against the target. One probe to
  characterize a response is fine; a burst to demonstrate exhaustion is forbidden and the
  cage/operator gate is not a license to try it.
- Require an input-to-cost path, a missing effective bound, and impact on another user,
  the shared service, or operator-owned spend. Self-limiting work in your own session is
  not a service vulnerability.
- A missing rate limit is not enough. Reason about body/file caps, pagination, timeouts,
  and quotas from single observed responses before calling a path unbounded.
- Size the finding from attacker cost vs. observed service cost on ONE request (a single
  slow response, a single large expansion, a single error shape), not from volume.
- Availability impact is reasoned, not shown. Confirmed here means a safely-observable
  amplification primitive (one small input → one disproportionate, measured response);
  the service-down conclusion stays needs_validation.
```

## HEXE checks to lean on

`time-blind` is the one adjacent primitive — it measures a **bounded** delay from a
single request, which is exactly how you characterize a superlinear path safely (one
input, one measured response time, no repetition to failure). `boundary-input` surfaces
inputs a parser mishandles. Everything else is single-observation reasoning over
`query_history` and at most one characterizing `send_request`.

## Computational amplification attack classes (characterize, never exhaust)

**Superlinear parsing/matching/evaluation.** A small input driving catastrophic regex
backtracking, nested parsing, recursive validation, or template expansion. Send **one**
input at a modest size and measure the response time (`time-blind`-style); if a
small increase in input size yields a disproportionate single-response delay, you have the
amplification signal. **Do not** climb the curve to a timeout or send the payload
repeatedly — one or two safely-bounded points establish the shape; the rest is reasoning.

**Decompression / representation amplification.** Compressed, nested, or encoded input
that expands far beyond its transfer size (zip bombs, billion-laughs XML, deeply nested
JSON). Confirm the endpoint *accepts* the compact form and reason about the expansion from
its declared/observed limits; do not actually submit a payload sized to exhaust memory.
Where you cannot see the post-expansion bound, it is `needs_validation`.

**Database/downstream query amplification.** A small request that fans out to broad scans,
pathological joins, or many downstream calls because depth/cardinality/pagination is
unbounded — e.g. a GraphQL query with deep nesting or large `first:`, an API filter with
no page cap. Send **one** modest query and observe latency/response size growth; reason
about the fan-out. Confirm authorization does not intentionally permit that scope.

## Resource accumulation and quota attack classes

**Unbounded buffering / cardinality, descriptor/handle leaks, detached work after
cancellation, quota-accounting scope gaps, worker/pool starvation.** From outside, these
are observed as *characteristics*, not demonstrated by accumulation: an endpoint that
accepts an unbounded body or an unbounded number of items per request; a quota keyed on an
attacker-influenceable dimension (IP, header, key prefix) you can observe resetting; a
cancellation (client disconnect) that you can reason leaves work running. Record the
missing bound and the reasoned blast radius; the actual accumulation/leak is
`needs_validation` with the owner-side check (metrics, a bounded internal test).

**Pre-authentication work imbalance.** Expensive work (parsing, crypto, decompression, an
external fetch) happening before authentication and the earliest size/rate gate. A single
unauthenticated request whose response time reveals heavy pre-auth work is the signal;
compare minimal attacker effort to observed server cost. Do not repeat it to load the
service.

## Failure and recovery attack classes

**Reachable fatal error.** An untrusted input that reaches a crash/abort/unhandled
exception in a shared process. **Do not try to crash the target.** If a `boundary-input`
or malformed request returns a 500 with a stack trace, that is an error-handling/disclosure
finding (see `obvious-exposures.md`), and the *potential* for a fatal path is
`needs_validation` — you do not escalate a single error into a crash attempt.

**Retry storm / fail-open amplification, poison-record / head-of-line blocking, unsafe
recovery.** These are internal dynamics you cannot safely trigger. Reason about them from
observable behavior (does one failing request trigger visible retries? does a malformed
item block a visible queue?) and record `needs_validation` with the owner-observed check.

## Universal moves

- Build an input-to-resource table from observation: earliest accepted size/cardinality,
  work visible before auth, downstream fan-out you can infer, and any limit the response
  reveals. Compare aggregate vs. per-object limits (ten thousand tiny items can evade a
  per-item cap).
- Use single, bounded observations — one characterizing request, one measured time, one
  size — and reason to the conclusion. The moment a probe would need repetition or scale to
  prove the point, stop and write `needs_validation`.
- Prioritize by low attacker cost, unauthenticated reachability, cross-tenant scope, and
  persistence — but never validate by availability impact.

## Validation rules (before writing ANY finding here)

1. Name the untrusted input, the minimal attacker effort, the amplification or retained
   resource you *reasoned* (with the single observation that supports it), the shared blast
   radius, and recovery. Missing limits without a concrete shared-impact argument are
   hardening notes.
2. Confirm no observable upstream/parser/pagination/quota bound already prevents the path;
   unknown deployed controls are `needs_validation`.
3. For superlinear behavior, cite the one or two safely-bounded data points that establish
   the curve — never a run to timeout or failure.
4. A `confirmed` here is a safely-observable amplification primitive (one small input → one
   disproportionate, measured response). The availability/service-down conclusion itself is
   **always** `needs_validation` with the safe owner-side check (an isolated internal test,
   load test in a non-production environment, or metrics review) — HEXE does not demonstrate
   it against the live target.
5. If you catch yourself about to send a burst, a flood, or a crash payload: don't. Write
   the surface as `needs_validation` and move on.
