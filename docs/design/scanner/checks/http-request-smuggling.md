---
id: http-request-smuggling
title: Front-End and Back-End Disagree on Message Framing
status: proposed
kind: active
vulnerability_class: http-request-smuggling
taxonomy:
  cwe: [CWE-444]
  capec: []
  wstg: [WSTG-INPV-15]
  owasp: []
contexts: [request]
detection: [response-diff]
intrusiveness: intrusive
engine_requirements: [G6]
implementation: null
---

## Summary

Detect HTTP request smuggling: a front-end and back-end that disagree on where one
message ends and the next begins, so a smuggled prefix poisons another user's
exchange. This is the most intrusive check in the catalog: a matched run can affect
concurrent users of the target, which is why it is intrusive-class, off by default,
and tested only against local mock targets.

## Preconditions

- A request to an in-scope target whose connection path can be pinned (G6).
- Explicit user enablement of intrusive checks; per-run confirmation.
- Never run against third-party targets; the check refuses non-lab targets unless the
  user overrides with a recorded reason.

## Detection strategy

Send two probes over one pinned keep-alive connection (G6): a framing-ambiguous
probe followed by a canary request, and judge whether the canary's answer shows the
disagreement (a response that belongs to the ambiguous probe, or a canary marker
answered out of turn).

### Matched

The second probe's response shows the first probe's canary content, or the connection
state after the pair proves the back-end parsed a different message boundary than the
front-end — a framing `diff` on raw bytes.

### Not matched

Both probes are answered in order, each with its own content, and the connection
closes cleanly.

### Inconclusive

The connection drops, the front-end normalizes framing before the back-end, responses
are truncated, or the budget ends mid-pair.

## Probe contract

- Canary or templated probe shape: framing-ambiguity templates (header-shape
  variants) plus a canary follow-up request; concrete ambiguity strings are
  user-supplied, not shipped.
- Payload source: user-provided file (`payloads = "@file"`).
- Required insertion-point capabilities: pinned-connection raw send (G6) — the one
  place the shared send engine gains a new mode.
- Expected response transformations: none; raw-byte judging.

## Safety and limitations

- Intrusive class: can desynchronize shared connections and affect other users;
  off by default, confirm-first, small fixed request count, hard budget.
- The check never runs automatically as part of a profile (profile defence-in-depth
  already refuses intrusive members).
- False positives: connection reuse quirks that mimic desync — the canary follow-up
  must actually arrive out of turn.

## Engine changes

G6: a pinned-connection send mode in the F2 send engine (two probes, one connection,
tester-controlled framing bytes). Everything else (scope gate, budget, verdicts,
history persistence) is unchanged and still applies.

## Validation

Local mock front/back-end pair only: (1) matched — a mock back-end that parses the
ambiguous framing differently and answers the canary out of turn; (2) not matched — a
strict mock pair; (3) inconclusive — a mock that drops the connection; (4) budget cap
— a non-answering mock ends `Inconclusive` at `max_requests`. No external target is
ever contacted by the tests.

## References

1. OWASP WSTG-INPV-15 Testing for HTTP Splitting Smuggling — https://owasp.org/www-project-web-security-testing-guide/stable/4-Web_Application_Security_Testing/07-Input_Validation_Testing/15-Testing_for_HTTP_Splitting_Smuggling — accessed 2026-12-19
2. CWE-444: Inconsistent Interpretation of HTTP Requests — https://cwe.mitre.org/data/definitions/444.html — accessed 2026-12-19

---

## Design pass 2026-12-26 (build-free session; worktree `/mnt/junk/scanner-next`, branch `vibe/checks-2`)

Design only — NO CODE. G6 is an engine change (F2 send engine + scanner runner); this
pass specifies it so a reviewer can read the design before any implementation. The
decision frame is unchanged: intrusive, confirm-first, off by default, never in a
profile, local mock targets in tests only, refuses non-lab targets unless the user
overrides with a recorded reason (decided 2026-12-19 — decisions.md,
scanner-open-decisions.md, scanner-automatic-scan.md policy #8; SR7 canonical per
scanner-reconciliation.md C14/C16/C17). Namespace note: "G6" here is the scanner
roadmap gap (roadmap §G6 row); hexglass.md uses a literal "G6" in a different
namespace (Hexglass gap IDs) — unrelated.

### Taxonomy and probe shapes

- **CL.TE** — the front-end frames by Content-Length, the back-end by
  Transfer-Encoding: the probe carries both, disagreeing.
- **TE.CL** — the reverse disagreement.
- **TE.TE** — both support Transfer-Encoding; one is obfuscated into ignoring it.
  The design considers eight header-shape categories for this general framing
  ambiguity, not a copied payload catalogue (general HTTP guidance, references 1–2;
  concrete byte strings stay user-supplied `@file` per the probe contract above):
  (1) an invalid token before the coding name; (2) repeated Transfer-Encoding
  headers with different validity; (3) whitespace after the colon (space or tab);
  (4) whitespace before the colon; (5) trailing whitespace in the value; (6)
  control-character whitespace (vertical tab, form feed) around the value; (7)
  case variation of the header name or value; (8) line folding (obs-fold)
  continuing the header value.
- **Bare 400 = inconclusive, never matched**: a front-end rejection with no canary
  anywhere on the stream says nothing about the back-end.
- **H2 downgrade** (HTTP/2 front-end, HTTP/1.1 back-end) needs an H2 send mode —
  unverified, out of this design's scope. **Client-side desync** is out of scope
  (scanner-open-decisions.md OD-8).

### G6 — pinned-connection send mode (the engine work this record requires)

What exists today (recon, file:line): `SendMode::SequenceSharedConn` reuses one
keep-alive connection across bound steps (send/plan.rs:15-17, :108-114;
send/engine.rs:426-435, :746-753, :764, :805-813; `exchange_shared`
send/engine.rs:659-695) — same target only, `is_reusable()` checked. But it
silently retries a FRESH connection on stale/closed (:680-687) and drops the
connection on any error (:691-693); framing is the step author's raw bytes with
`fix_content_length` off by default (send/step.rs:130, engine.rs:620-631, skipped
for h2/h3), `render()` re-fixes Content-Length after a body rewrite only when the
length was right before (:263-281, "a deliberate framing test is left as written"),
and rewrites appending Content-Length/Transfer-Encoding are refused (:251-257).
Nothing computes Transfer-Encoding or chunked bodies. G6 adds:

1. **Hard pin.** A pinned pair takes ONE connection for its whole duration. On
   close, error or stale state the run ends inconclusive ("connection lost
   mid-pair") — never a silent reconnect. The exchange_shared fallback paths must
   not apply to pinned pairs.
2. **Exclusivity.** The pinned connection is held by the pair and never handed to
   any other request — no other check, recast or user action can be scheduled on
   it while the pair runs; on release the connection is CLOSED, not returned to the
   pool (a desynchronized connection must never be reused by anyone, so nobody
   else's request can ever end up on it).
3. **Framing channel.** The two probes are template steps carrying raw bytes;
   engine-computed framing fields (Content-Length, Transfer-Encoding, chunk sizes)
   are never trusted from payload files — a payload file supplies values and
   content, never framing. For every ordinary send the engine computes
   Content-Length from the actual body bytes as today; on a pinned pair the
   auto-fix paths are disabled and the probe's framing lives in the template bytes
   (concrete ambiguity strings user-supplied `@file` under the confirm-first gate).
   The existing rewrite refusal of framing headers stays in force.
4. **Raw response-boundary judging.** A pinned pair reads the raw byte stream, not
   one parsed response per request. Mechanical definition of "out of turn": after
   both probes are written, the stream is read until two complete responses are
   parsed; if the canary marker appears in the FIRST complete response, or the
   response boundaries do not line up with the requests sent, the back-end treated
   the smuggled prefix as its own request — matched. Bare 400 with no canary
   anywhere = inconclusive (never matched); truncated stream or timeout =
   inconclusive; drop mid-pair = inconclusive.
5. **HTTP/1.1-only guard.** Pinned pairs refuse h2/h3-negotiated targets
   (inconclusive, "pinned pairs are HTTP/1.1 only") — shared-conn over h2/h3 is not
   prevented today; the guard is part of G6. H2-downgrade smuggling needs an H2
   send mode and is out of scope here (unverified).
6. **Limits and asking.** Fixed probe count (two probes, one pair per run), hard
   budget (max_requests small), bounded timeout, no rate games. The check is never
   offered in a profile; when selected manually the runner presents a confirm
   dialog naming the target, the pair shapes and the fact that two raw probes share
   one connection — on confirm the run proceeds, on decline nothing is sent. The
   issue text states that a matched run may have desynchronized the back-end's
   connection state and suggests re-testing against a lab pair.
7. **Tests (when implemented).** An in-process mock front-end + back-end on
   127.0.0.1, the front-end forwarding raw bytes over one keep-alive connection:
   (1) matched — CL.TE shape, front-end frames by CL, back-end by TE, the canary
   answered out of turn; (2) not matched — a strict pair that agrees on framing
   (canary answered in turn); (3) inconclusive — bare 400, connection drop
   mid-pair, truncated stream; (4) budget cap — the pair refused whole. No external
   target is ever contacted.

### Stale citations found during recon (listed for the docs owner, not fixed here)

- scanner-dependencies.md:16 (E-4 row) cites `send/engine.rs:367` and `:423` for
  SequenceSharedConn — actual in this worktree: `:370` (doc comment) and `:426`
  (match arm).
- recast-groups.md:60 cites `exchange_shared` at `send/engine.rs:405` — actual
  `:659`.
