# Oracle / OAST

> Subsystem page · part of the [HEXE Wiki](../Home.md). See also
> [Architecture](../01-Architecture.md) and the sibling
> [Proxy & capture](proxy.md), [Transaction store](store.md), and
> [Scope, net & certificates](scope-net-cert.md) pages. Source is cited
> `path/file.rs:line`. Companion reference:
> [`docs/audit/reference/oracle.md`](../../audit/reference/oracle.md).

## Purpose

HEXE's out-of-band (OAST) interaction layer — the self-hosted equivalent of a
Collaborator: a payload carries a token, and when a blind SSRF / XXE / RCE makes
the target reach out of band (DNS / HTTP(S) / SMTP(S)), the hit is recorded and
the token correlates it back to the exact probe that fired it.

## How it works

**Clean-room interactsh *client* (what exists today).** HEXE ships a clean-room
client of ProjectDiscovery's open interactsh protocol, usable against the public
servers or a user-run `interactsh-server`. Core model in
`crates/hexe-core/src/oast/mod.rs`:
- **Secret key** (`oast/key.rs`): 32 CSPRNG bytes, treated as a credential —
  `Debug` redacts, no `Display`, constant-time `ct_eq`.
- **Correlation id** (`SecretKey::correlation_id()`, `oast/key.rs:89`): a one-way
  `SHA-256(CORRELATION_TAG ++ key)` truncated to 96 bits, rendered base32hex as a
  20-char xid-shaped string, re-derived on every start. A payload reveals *which
  client* it belongs to without revealing the key.
- **Correlation tag** (`oast/key.rs:26`): `CORRELATION_TAG =
  b"hexe-oast-correlation-v1\0"` — **load-bearing and frozen**: changing it would
  orphan every payload already handed out. (This is CLAUDE.md's
  `trawl-oast-correlation-v1`, kept as a stable tag.)
- **Payload** (`oast/payload.rs`): a DNS label `[<custom>.]<correlation 20><nonce
  13>[.<domain>]`, minted **locally with no round trip** — collision-free per
  client and unguessable (the 20+13 split matches interactsh's `-cidl 20`/`-cidn
  13`).

**interactsh backend** (`oast/interactsh/{mod,wire,crypto}.rs`): RSA-2048 + UUID
poll-secret register → local payload minting → `GET /poll` returns an RSA-wrapped
AES-256 key plus AES-CTR interactions, decrypted and mapped. `ClientState`
persists URL + poll secret + RSA key so a restored client decrypts hits that
arrived while offline. **No default server is set** (`PUBLIC_SERVERS` is listed for
settings UIs only) — a hit reveals target IPs to whoever owns the server, so the
operator must pick explicitly.

**Poller & store.** `oast/poller.rs` runs one client on an interval with backoff,
dedup and persist, emitting `EngineEvent::OastInteraction`/`Status`/`Polled`; every
interaction is delivered exactly once across `poll` and `interactions(filter)`.
`oast/store.rs` is the OAST's **own** SQLite DB — `application_id` `hxoa`
(`oast/store.rs:78`) at `<project>/oast/…`, kept separate from the engagement DB
(it's out of the F5 convergence; see [store](store.md)). It holds client state
(owner-only file), generated payloads, and received interactions.
`oast/store/correlate.rs` ties payload ids ↔ interactions (`PayloadHit{seq,kind}`,
bounded by `MAX_HIT_IDS`/`MAX_HIT_ROWS`). Backends include `MemoryBackend` (tests,
`record` simulates a hit) and `DisabledBackend` (Oracle off).

**Ritual Oracle payloads.** `crates/hexe-core/src/ritual/oracle.rs`
(`PayloadSet::Oracle`) mints one fresh OAST payload per Ritual request — never
blocks, never floods (ids derived locally on a blocking thread, records batched).
Each `AttackResult` carries its minted ids and each payload note reads
`<attack note> · request <n>`, so an interaction names its Ritual row both ways
and survives a restart.

**The Oracle tool / tab.** `crates/hexe-tui/src/tools/oracle/{mod,api,render,table,
text}.rs`, per `docs/ux/oracle.md`. Views: **Interactions** (live table of
DNS/HTTP/SMTP hits with kind + payload chips, follow mode, "N new" badge, a
read-only viewer), **Payloads** (every payload with note + hit count; `n` mint
custom, `c` edit note) and **Off** (teaching pane when no backend). A server-status
strip carries `[ Poll now ]`. Every server-controlled string is hostile input: it
passes through `text::clean` and the viewer escapes bytes itself; toasts carry only
counts/kinds/local names. Commands flow through `OastCmd` (`oracle/actions.rs`).

**The `callback` matcher consumes it.** Oracle's intended scanner-side consumer is
the spec §5 `callback` matcher — a detection primitive whose `evaluate(ctx)` reads
an `oast[]` field of interactions keyed by the payload's correlation id, combining
into check expressions (e.g. blind SQLi = `time OR callback OR signature`). See
[matchers](matchers.md). **Status: this matcher is not built yet** — no matcher/
`Verdict` engine exists, so today the only consumer is the Ritual UI, which merely
displays correlated hits. When the scanner lands, the `callback` matcher is the
bridge from an Oracle hit to a scan verdict.

## Native self-hosted server is PLANNED (M8 / K3)

**There is no HEXE OAST server yet.** The headline reason-to-switch — a
self-hosted DNS + HTTP(S) + SMTP(S) listener on your own VPS so there's "no third
party to trust with callback data" — is **planned only** (checklist K3; also
`docs/ORACLE.md`, K8). No server crate exists: the workspace is just
`hexe-core` + `hexe-tui`. The binary will be `hexe-oracle`, referenced in
`oast/mod.rs` and `oast/store/correlate.rs` doc comments. The client already fixes
the contract that server must honour: it groups hits by the payload's correlation
and derives the **same** `SecretKey::correlation_id()`, so — unlike interactsh —
**no per-payload registration is needed**; any K3 server must honour the frozen
`hexe-oast-correlation-v1` tag and the 20-char xid-shaped id or existing payloads
stop correlating. The wire protocol will be HEXE's own, clean-room. So today the
"self-hostable, no third party" promise is met **only** by self-hosting *interactsh*
(a third-party server you run), not HEXE's own.

## Design choices & rationale

- **Clean-room, no third-party server protocol** (CLAUDE.md OAST): interactsh first
  (K2, open protocol, public or self-hosted), native `hexe-oracle` server second
  (K3). No vendored Collaborator protocol.
- **Correlation tag frozen (`hexe-oast-correlation-v1`)** — changing it orphans
  every payload already handed out, so it's immutable even across the trawl→HEXE
  rename.
- **Local, round-trip-free payload minting** — ids are derived from the key, so
  minting never blocks and never floods the server (Ritual mints one per request).
- **No default server** — a hit discloses target IPs to the server owner, so the
  operator must choose explicitly; nothing phones home by default.
- **Hostile-input discipline** — every server-controlled string is cleaned and
  byte-escaped before display; the OAST DB is kept **separate** from the engagement
  file (out of F5 scope) because its lifecycle and privacy profile differ.

## Use cases / when you'd use it

- Detect blind/out-of-band vulns (SSRF, XXE, blind RCE, blind SQLi) where no
  in-band response signals success.
- Fire a Ritual attack with `PayloadSet::Oracle` and watch interactions land,
  each naming the exact request that triggered it.
- Mint a custom payload (`n`) to drop into a manual probe and correlate the hit.
- (Planned) point Oracle at your own `hexe-oracle` server so callback data never
  leaves infrastructure you control.

## See also

- [Transaction store](store.md) — why the OAST DB (`hxoa`) stays separate.
- [Scope, net & certificates](scope-net-cert.md) — the engine Oracle's transport
  sits on.
- [Matchers](matchers.md) — the `callback` matcher that will consume Oracle hits.
- [Ritual](ritual.md) · [Canary](canary.md) (a canary token may double as an OAST
  payload — planned).
- [Architecture](../01-Architecture.md) · [Home](../Home.md)
- Reference: [`docs/audit/reference/oracle.md`](../../audit/reference/oracle.md) ·
  UX: `docs/ux/oracle.md`, `docs/ux/interaction.md`.
