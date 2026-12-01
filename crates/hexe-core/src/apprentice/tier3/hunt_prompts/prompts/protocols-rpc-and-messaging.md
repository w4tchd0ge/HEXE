# Protocols, RPC, and messaging hunting (DAST)

Ported from `security-audit-skill/PROTOCOLS-RPC-AND-MESSAGING.md`. Read
`_core-discipline.md` first. Use this cell when the target exposes RPC or messaging over
a network surface you can reach: GraphQL and gRPC-web over HTTP, JSON-RPC, custom
HTTP-framed protocols, streaming RPC, and webhook/callback endpoints.

**DAST vantage.** You exercise the parts a **network peer** can drive over the wire: the
request/response of an RPC call, the webhook the target sends or receives, the envelope
vs. body an endpoint honors. Broker ACLs, service-mesh identity, queue topology, and
internal consumer wiring are **not observable** from outside — those become
`needs_validation` with the exact owner-side check. Use `PROTOCOLS` for logical message
interpretation and routing; use `web-protocol-and-auth.md` for HTTP framing and
`resource-and-availability.md` for amplification.

## Core discipline for this cell

```
- "Internal" is not authentication. For every reachable RPC/message endpoint, name the
  peer identity the target can actually verify at this hop and show how a caller-supplied
  field becomes the application principal.
- Schema validation proves shape, not provenance, authority, ordering, or safe values.
  Drive decoded fields to policy and side effects.
- Parser/interpretation disagreement needs two concrete consumers or wire
  representations and one security-relevant divergent value. From outside you usually see
  only one consumer — when the second is an internal service, record needs_validation.
- confirmed from a reproduced transaction where a reachable endpoint accepts an invalid
  identity/ordering/value and produces a cross-principal effect. needs_validation for
  broker ACL, mesh identity, topic attachment, or internal-consumer behavior.
```

## HEXE checks to lean on

No RPC-specific bundled check ships; drive with `send_request` against the RPC endpoint
and reuse `injection.md` checks on decoded fields (`error-dialect-*`, `reflected-input`,
`time-blind`), `access-control-and-logic.md` for per-item authorization, and
`identifier-enumeration` on predictable correlation/reply ids. Contexts `graphql.field`
/ `protobuf.field` are reserved plugin detectors — until a detector is present, address
these as `body.json.value` / `custom`.

## Framing, schema, and interpretation attack classes

**Message boundary / canonicalization disagreement.** Duplicate fields, unknown fields,
numeric width, encoding, or envelope-vs-body precedence interpreted differently. For
GraphQL: duplicate operation names, aliased fields, fragment cycles. For JSON-RPC:
duplicate keys, batch vs. single. Send the ambiguous shape and read which principal,
resource, or operation the response reflects. When the divergence is between your
endpoint and an internal consumer you cannot see, it is `needs_validation`.

**Union, enum, and default confusion.** Unknown variants, missing discriminators, zero
values, or compatibility mappings that reach code assuming a validated case. Send the
unknown/default variant and observe whether it maps to a privileged default.

**Envelope / payload identity mismatch.** Authorization uses routing or envelope metadata
(a header, a path, a `tenant` in the URL) while the handler acts on a conflicting
tenant/account/subject/object in the body. Put one identity in the envelope and another
in the body; observe which one the side effect follows. This is a high-value,
black-box-observable finding.

## RPC identity and authorization attack classes

**Interceptor / method-path inconsistency.** An authn/authz layer applied to unary
methods but not streams, reflection, health, gateway-transcoded paths, or compatibility
services. Enumerate every route to the same operation from history and probe the one that
skips the check (e.g. the REST-transcoded path of a gRPC method, GraphQL introspection
revealing an unguarded mutation).

**Peer-identity → principal confusion.** The channel authenticates (bearer metadata,
forwarded identity) but a caller-controlled field selects the user/tenant. Send a valid
channel credential with a body field naming another principal; observe acceptance.

**Per-item / streaming authorization gaps.** A batch, subscription, or stream authorized
once, where later items name different resources or continue after revocation. In a GraphQL
batch or a JSON-RPC batch, mix an authorized and an unauthorized item and observe whether
the second is served.

**Callback / reply-correlation confusion** (`identifier-enumeration`). Predictable,
reused, or cross-tenant correlation/request ids let a response, webhook, or ack satisfy
another caller's pending operation. Probe id predictability and whether a reply bound to
one id is accepted for another.

## Broker, queue, and delivery attack classes (mostly needs_validation)

**Topic/subscription scope, dead-letter disclosure, untrusted-producer-as-control-plane,
duplicate delivery / idempotency, out-of-order acceptance, ack/commit ordering, partial
multi-consumer transitions** — these live behind the broker and internal consumers. From
a DAST vantage you can sometimes reach them through a **public webhook/ingest endpoint**:

- **Untrusted producer as control plane.** A webhook/ingest endpoint that accepts a body
  declaring itself an admin event, provider callback, or replication record without an
  independently authenticated producer. Send the privileged event type to the public
  endpoint and observe whether it is honored — directly black-box observable and
  high-value.
- **Duplicate delivery / idempotency.** Re-POST the same webhook/event and observe a
  repeated non-idempotent side effect (keep it to one reversible duplicate).
- **Replay / stale acceptance.** Replay an old signed event and observe acceptance.

Everything that needs the broker's internal ACL, partition, or consumer wiring →
`needs_validation` with the exact broker/mesh fact and the owner-observed check.

## Universal moves

- For each reachable message family, draw producer → transport → your endpoint →
  observable effect. Mark where the authenticated peer and the authoritative
  tenant/resource field are, and where you can only infer the internal hop.
- Feed the same small fixture in each wire form the endpoint accepts (duplicate, missing,
  unknown, boundary, replayed, reordered) and diff the observable response. Do not
  produce load.
- Compare normal, retry, gateway-transcoded, reflection, and batch routes — policy must
  survive the transport change.

## Validation rules (before writing ANY finding here)

1. Name the realistic peer/producer, the accepted message, the identity the target could
   verify, the affected principal/resource, and the transaction ids of the request and
   the response/effect.
2. For disagreement claims, cite both consumers and the divergent decoded value; if the
   second consumer is internal, record `needs_validation`.
3. For replay/order/idempotency, reproduce the invariant failure with the minimum
   reversible duplicate — never a flood.
4. For authorization/isolation, verify every layer you can reach (transcoded path, batch
   item, correlation id). Broker ACLs and mesh identity are `needs_validation`.
5. Return `confirmed` only with the reproduced transaction and a meaningful
   cross-principal result. Return `needs_validation` with the exact broker, service
   identity, route, or delivery fact required.
