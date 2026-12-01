# Scope, net & certificates

> Subsystem page · part of the [HEXE Wiki](../Home.md). See also
> [Architecture](../01-Architecture.md) and the sibling
> [Proxy & capture](proxy.md), [Transaction store](store.md), and
> [Oracle / OAST](oracle.md) pages. Source is cited `path/file.rs:line`.

## Purpose

The three engine primitives every surface leans on: **scope** (which URLs/hosts
you're allowed to test), the **request/connection engine** (`net::Client` — the
one send primitive behind the proxy, Recast and Ritual), and the **local CA**
that signs per-host leaves for TLS interception.

## How it works

### Scope (B6) — `crates/hexe-core/src/scope/`

A `Scope` (`scope/mod.rs:234`) is two ordered rule lists, `include` and `exclude`:
a URL is in scope when some enabled include rule matches and **no** exclude rule
does (exclude always wins). A `ScopeRule` (`scope/rule.rs`) constrains any
combination of **protocol × host × port × path**, each part defaulting to "any".
Host matching (`scope/host.rs`, `HostMatcher`) covers exact, `*.wildcard`, regex,
IP, and **CIDR v4/v6** — all purely literal, **no DNS is ever resolved**: a
hostname that resolves to an in-scope IP is *not* in scope, and vice versa.
Normalisation is hardened (lower-case, trailing dot stripped, IP literals
canonicalised, and ambiguous forms like `127.1`, `0x7f.1`, `%`-escapes, zone ids
refused); IPv4-mapped IPv6 and IPv4-embedding transition forms are reconciled so
excludes can't be dodged (`scope/host.rs:1-18`).

Matching APIs are pure (no I/O):
- `Scope::is_in_scope` (`mod.rs:289`) — strict: nothing is in scope without an
  include rule (used by the scanner).
- `Scope::in_scope_or_everything` — the app's lenient reading for intercept,
  history (`in_scope_only`) and the sitemap: with no enabled include rule,
  everything not excluded is in scope.
- `host_in_scope` (`mod.rs:399`) / `host_status`, `connect_status` (`mod.rs:424`),
  `request_in_scope` (`mod.rs:380`), `exchange_in_scope` — one each for tools,
  CONNECT and full exchanges.

**Operator-vs-agent `ScopeMode`.** `ScopeHooks` (`scope/hooks.rs`) wraps the inner
proxy hooks (intercept, rules) and goes **outermost** — `ScopeHooks →
InterceptController → inner hooks` — so pass-through (out-of-scope) traffic can
never even be parked for intercept. With `passthrough_out_of_scope` on, an
out-of-scope CONNECT gets `ConnectDecision::Tunnel` (bytes relayed raw, no TLS
intercepted, nothing recorded); the scope is read fresh per decision, and a
response always takes its request's path (decided once) so a mid-exchange toggle
never splits one. `ScopeMode` (`scope/hooks.rs`, re-exported `mod.rs:76`) names
whose listener the hooks guard — the operator's (8080) or the Apprentice's (8081)
— and that difference on an out-of-scope target is decided **in code, not by
config**: the agent cage is a compile-time property, not a toggle. Scope
serialises to git-diffable TOML (`Scope::to_toml`/`from_toml`, `mod.rs:529`) and
JSON (`scope/json.rs`), and installs into the store as the `hexe_in_scope` SQL fn
via `HistoryStore::set_scope` (see [store](store.md)).

### Net — `crates/hexe-core/src/net/`

`Client::send` (`net/client.rs:253`/`337`) is **the one send primitive**: it
connects to a `Target`, writes the request and returns an `Exchange`
(`net/client.rs:100`) holding the raw response bytes and `Timings`
(`net/client.rs:87`: `connect`, `tls`, `ttfb`, total). Recast, Ritual and the
proxy all send through it (`net/mod.rs:11-13`). Fidelity is strict:
- **HTTP/1.x goes on the wire byte-for-byte** as stored in the `HttpMessage` — no
  header normalisation, no reordering, no re-framing (`net/h1.rs`). Raw bytes stay
  authoritative (architecture rule 2).
- **HTTP/2** (start-line `… HTTP/2`) offers ALPN `h2` then `http/1.1`; if the
  server picks h2 the text is mapped to frames (`net/h2conv.rs`), else it's
  downgraded to HTTP/1.1 and the *downgraded* bytes are what `Exchange::request`
  records.

Cancellation is by dropping the future or a `CancellationToken` in `SendOptions`
(`net/client.rs:78`); a `Connection` can be reused for repeated sends (no global
pool yet). TLS configs (`net/tls.rs`) are built on an explicit **`ring`**
`CryptoProvider` — never a process-wide default, never `aws-lc-rs`. Upstream trust
uses the Mozilla root set compiled in via **`webpki-roots`** plus caller-supplied
extra roots (`UpstreamTls::Verify`); `InsecureNoVerify` is for test targets.

### Cert — `crates/hexe-core/src/cert/`

`CertAuthority` (`cert/mod.rs:192`) owns a self-signed root CA (the user installs
it in their browser/OS trust store) and mints short-lived per-host leaves for the
MITM proxy. `load_or_create` (`cert/mod.rs:216`) persists two PEM files in a
caller-chosen directory (the config dir, never the repo): `KEY_FILE`
(`hexe-ca-key.pem`, PKCS#8, `0600` on unix) and `CERT_FILE` (`hexe-ca-cert.pem`).
Loading is **strict**: a corrupt/incomplete/mismatched pair is a typed `CertError`
and is **never** silently regenerated — that would invalidate the trust the user
already granted. `leaf_for(host)` (`cert/mod.rs:392`) mints (and LRU-caches,
`lru::LruCache`) a leaf signed by the CA; both CA and leaves use **ECDSA P-256 /
SHA-256**, accepted everywhere and effectively free to generate — which matters
because the proxy mints a fresh key per intercepted host on the connection path
(`cert/mod.rs:16-24`). CA validity is 10 years, leaves 365 days
(`cert/mod.rs:58-60`), re-minted within a day of expiry.

**On-load adoption of legacy CAs.** Per CLAUDE.md, the CA is never regenerated:
old `trawl-ca-*.pem` files are renamed in place on load, the old `trawl CA …`
subject kept; only newly *created* CAs get the `HEXE CA …` subject
(`cert/mod.rs:250`, `format!("HEXE CA …")`).

## Design choices & rationale

- **Literal scope, no DNS** (`scope/host.rs`) — resolution is attacker-influenceable
  and time-varying; matching only what's written keeps scope auditable and
  reproducible. Transition-form reconciliation stops excludes being dodged.
- **`ScopeMode` decided in code, not config** — the Apprentice cage is a
  compile-time property of which listener you're on, so no toggle can widen the
  agent's reach (the three-core-bets "caged by code, not by prompt").
- **One `net::Client` behind proxy/Recast/Ritual** — one place that guarantees
  byte-exact send, so every surface sends identically (shared send-plan primitive).
- **`ring` everywhere, `webpki-roots`** (CLAUDE.md TLS) — identical on every
  platform, no keychain/file access at start-up, deterministic in tests, no
  aws-lc.
- **ECDSA P-256 leaves** — key-gen is free, so per-host MITM adds no latency.
- **Strict CA load, never regenerate** — silently minting a new CA would break the
  trust the user installed; legacy `trawl` CAs are adopted in place, not replaced.

## Use cases / when you'd use it

- Define what's in bounds before capturing or scanning; export scope as git-diffable
  TOML to share with a team.
- Run the proxy with pass-through so only in-scope hosts are MITM'd and recorded.
- Send a hand-crafted byte-exact request from [Recast](recast.md)/Ritual and read
  back precise `Timings`.
- Install the CA once to intercept HTTPS; trust the existing CA across upgrades.

## See also

- [Proxy & capture](proxy.md) — consumes `ScopeHooks`, `net::Client` and the CA.
- [Transaction store](store.md) — `set_scope` installs the `hexe_in_scope` SQL fn.
- [Oracle / OAST](oracle.md) · [Entity graph](graph.md) · [Apprentice](apprentice.md)
- [Architecture](../01-Architecture.md) · [Home](../Home.md)
- UX: `docs/ux/target.md` (scope/Target surface).
