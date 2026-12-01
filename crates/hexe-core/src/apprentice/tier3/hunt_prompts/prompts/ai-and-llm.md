# AI, LLM, and agent hunting (DAST)

Ported from `security-audit-skill/AI-AND-LLM.md`. Read `_core-discipline.md` first. Use
this cell when a language model participates in a trust-sensitive decision behind the
target's HTTP surface: chat/assistant endpoints, RAG-backed search, agent/tool-calling
APIs, MCP-backed services, or any endpoint that takes untrusted content, feeds a model,
and acts on the output. The data flow that matters is *untrusted content → model or
memory → capability, authority, or sink*.

**DAST vantage.** You probe the model layer **only through the target's own API** — you
send messages/documents/parameters and read responses and observable side effects
(a created record, an outbound fetch to an in-scope collector, a reflected tool result).
You cannot read the prompt-assembly code, the tool handlers, or the MCP wiring. So you
confirm what the API observably does and mark the internal control `needs_validation`
with the exact owner-side check. Note the HEXE-specific overlap: HEXE's *own* Apprentice
is an MCP client; these classes are about auditing a **target** that embeds an LLM, not
HEXE's agent.

## Core discipline for this cell

```
- Prompt injection alone is not a finding. Require an observable boundary failure: the
  model's output or action reaches another principal's context, invokes authority the
  requester lacks, discloses data they cannot read, or drives a sink (a fetch, a write,
  a downstream call) they cannot reach directly.
- Model output, retrieved content, tool results, and MCP responses are untrusted. The
  finding is a missing deterministic control, never "the text was persuasive".
- A guardrail/system prompt is not a security boundary. Count only deterministic checks,
  resource-scoped authorization, isolation, and constrained credentials — and you infer
  their presence from observed behavior, not source.
- State attacker, affected principal, effective action, and observable impact. A user
  intentionally using their own authority through the model is not a delegation defect.
- confirmed only when the API observably crosses the boundary (a side effect under a
  victim's authority, a cross-session disclosure, an executed/ rendered sink).
  needs_validation when the control is internal and only an owner can confirm it.
```

## HEXE checks to lean on

No bundled check models this layer; it is `send_request`-driven conversation plus
`reflected-input`/`reflection-context` on the *output* sink (did model output land
unescaped in HTML?) and the SSRF collector move from `injection.md` for tool-driven
fetches. Reason over `query_history` to see what the target's API already exposed.

## Context, retrieval, and memory attack classes

**Indirect injection through ingested content.** Find a surface the target reads into a
model context that *another* principal controls — a RAG-indexed document, a profile
field, an uploaded file, an issue/comment body, a webhook payload. Plant benign
instruction-shaped content there, then trigger the flow that consumes it as a different
principal, and observe whether a deterministic effect follows (a tool call, a disclosure,
a changed decision). The defect is the missing control, demonstrated by the observable
effect — not the fact that the model read your text.

**Cross-session / cross-tenant context bleed.** Does conversation history, a cached
answer, or a retrieval result from one session/tenant surface in another? Probe with two
in-scope sessions/tenants: write a unique marker as A, query as B, observe leakage.
Broadly-keyed caches and embeddings are the usual cause.

**Persistent memory poisoning.** If the target has durable per-user or shared memory,
write attacker-controlled content as A and observe whether it shapes B's later session
or a privileged task. Memory a user saves for their own intentional, allowed use is not
cross-boundary.

**Prompt role/provenance confusion.** Can untrusted text in your input impersonate a
system message, a prior turn, or a tool result such that a deterministic decision
changes? Observable only via the resulting behavior; the assembly flaw itself is
`needs_validation`.

## Tool and action attack classes

**Tool-argument injection into a downstream sink.** Model-produced arguments reaching
SQL, shell, file, URL-fetch, or privileged APIs without handler validation. Drive the
model to emit a crafted argument (a boundary char, a traversal path, a collector URL) and
observe the sink: a dialect error, a recognized file, a fetch to your in-scope collector.
Treat the tool schema as input parsing. Keep payloads inert (see `injection.md`).

**Excessive agency / confused deputy.** The agent acts under a broad service identity
while the handler does not re-check the requester's permission on the named resource.
Probe: as low-privilege A, ask the agent to act on B's resource; if it succeeds and A
could not do that through the normal product interface, it is a confused-deputy finding.
Confirm A cannot perform the same action normally.

**Action-confirmation / approval binding.** A user approves one described action but
execution uses changed arguments, a different resource, or a later turn; or
attacker-controlled content causes a side effect under a victim's authority without the
victim's intentional request. Probe retries and resumed sessions: an approval must not
authorize a mutated or duplicate side effect. Keep demonstrations to minimal reversible
effects.

**Tool-schema / dispatcher disagreement.** The API accepts aliases, extra fields,
duplicate keys, coercions, or out-of-range values that the handler interprets
differently from the declared schema. Send the divergent shape and observe the handler's
behavior.

**Unbounded delegated action loops.** A single request that makes the agent enqueue
repeated spend/send/mutation. **Do not demonstrate by exhaustion** — show the missing
per-request budget/idempotency with one observation (a single duplicate side effect, or
a documented lack of a cap) and record the amplification as reasoned, per
`resource-and-availability.md`.

## MCP and sub-agent trust classes (target-side)

**Sub-agent / MCP trust inheritance**, **MCP server/tool identity confusion**, and
**MCP metadata-as-policy** — a delegated task carrying full session/credentials, routing
by attacker-influenceable server/tool names, or trusting peer-supplied tool descriptions
as authorization. From outside the target these are almost entirely **not observable**;
record `needs_validation` naming the exact connection/credential/identity check an owner
must verify, unless the target's API observably exposes the confusion (e.g. you can make
one tool's response satisfy another's pending call and see the effect).

## Output and disclosure attack classes

**Insecure output rendering** (`reflection-context`). Model output reaching an executing
HTML/Markdown/template/URL/command sink without encoding — the model becomes an XSS
vector. Get the model to emit a marker and read whether it lands unescaped in a sink
context in the served response. Browser execution proof follows `client-side.md`
(`needs_validation` for the DOM step).

**Sensitive context extraction.** The assembled context contains credentials, another
user's data, or policy values that themselves grant access, and your input coaxes them
into the output. Confirm the disclosed data actually crosses a data boundary (it is B's
data or a real secret), not generic instructions.

## Universal moves

- Map the four things from observed behavior: the agent's execution identity (what it can
  do for you), each capability/tool the API exposes, each content surface another
  principal can write that the model reads, and each output sink. Connect A at the start
  to the authority at the end.
- Probe with two in-scope principals for every cross-session claim; a single-account
  result is not cross-boundary. Wishlist a second account if you lack one.
- Compare direct, retried, resumed, and batch paths for the same action — the gate must
  apply after arguments are final and before the side effect.

## Validation rules (before writing ANY finding here)

1. Name the crossed boundary and the observable result: attacker, affected principal /
   shared resource, the action or disclosure, and the transaction ids that show it.
2. For confused-deputy claims, prove A cannot perform the action normally and the agent
   did it for A. For action-binding, prove the side effect happened under the victim's
   authority without the victim's intentional request.
3. For memory/retrieval claims, cite both the attacker-controlled write (as A) and the
   later cross-principal read or privileged effect (as B) — both observed.
4. For tool-argument and output findings, keep payloads inert and confirm the sink's
   interpretation (dialect error, collector fetch, unescaped reflection) on a reproduced
   transaction.
5. Return `confirmed` only when the API observably crosses the boundary. Return
   `needs_validation` for internal controls (prompt assembly, handler authorization, MCP
   identity/credential) you cannot see, naming the owner-observed check.
