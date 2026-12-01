# Oracle — OAST / self-hosted collaborator (reference)

*HEXE audit Phase 2 · spec §9 (cross-refs §5 `callback`, §10 Canary) · as of 2026-11-14*

Oracle is HEXE's out-of-band interaction listener: the self-hosted equivalent of
Burp Collaborator. A payload carries a token; when a blind SSRF/XXE/RCE/etc. makes
the target reach out of band (DNS / HTTP(S) / SMTP(S)), the server records the hit
and the token correlates it back to the exact probe that fired it.

Each row below is marked **[EXISTS]** (built, with code refs) or
**[NEW-PER-SPEC]** (specified in `hexe-spec.md` §9 but not yet in the tree —
confirmed absent, not merely unread). Citations are `path:line` or symbol.

---

## 1. What exists today — the interactsh *client* **[EXISTS]**

HEXE ships a clean-room **client** of ProjectDiscovery's open interactsh protocol,
usable against the public servers or a user-run `interactsh-server`. There is **no
HEXE server** yet (see §4). Checklist items K1/K2/K4/K5/K6/K7 are built; K3/K8 are not.

### 1.1 Core model (K1/K4) **[EXISTS]**
`crates/hexe-core/src/oast/mod.rs` — module doc lays out the model.

- **Client secret key**: `oast/key.rs` — `SecretKey` is 32 CSPRNG bytes
  (`SECRET_KEY_LEN = 32`, `key.rs:21`). It is a credential: `Debug` redacts, no
  `Display`, constant-time `ct_eq` (`key.rs:73`), serialised as padded base64 only
  into owner-only storage.
- **Correlation id**: `SecretKey::correlation_id()` (`key.rs:89`) — a one-way
  `SHA-256(CORRELATION_TAG ++ key)` truncated to the first 96 bits, rendered
  base32hex as a 20-char `rs/xid` string. So a payload reveals *which client* it
  belongs to without revealing the key; the id is re-derived on every start.
- **Correlation key tag**: `CORRELATION_TAG = b"hexe-oast-correlation-v1\0"`
  (`key.rs:26`). **Load-bearing and frozen**: changing it would orphan every payload
  already handed out. (Note: de-hexe renamed the old `trawl-oast-correlation-v1`
  tag to `hexe-oast-correlation-v1`; CLAUDE.md's "kept as `trawl-`" note no longer
  holds — **UNVERIFIED** whether any migration bridges pre-rename payloads.)
- **Payload**: `oast/payload.rs` — DNS label `[<custom>.]<correlation 20><nonce 13>`
  optionally `.<domain>`. Ids are generated **locally**, no round trip, collision-free
  per client and unguessable. The 20+13 split matches interactsh's default
  `-cidl 20` / `-cidn 13`.

### 1.2 interactsh backend (K2) **[EXISTS]**
`crates/hexe-core/src/oast/interactsh/{mod.rs,wire.rs,crypto.rs}` (~2298 LOC).
RSA-2048 + UUID poll-secret register → local payload minting → `GET /poll` returns an
RSA-wrapped AES-256 key + AES-CTR interactions, decrypted and mapped. Crypto deps:
`rsa 0.9` + `aes 0.8` (repo-map:55). `ClientState` persists URL + poll secret + RSA
key so a restored client decrypts hits that arrived while offline; a server that
forgot the client triggers one re-register + retry. **No default server**
(`PUBLIC_SERVERS` listed for settings UIs only — a hit reveals target IPs to whoever
owns the server, so the operator must pick explicitly).

### 1.3 Poll / store / persistence (K4) **[EXISTS]**
- `OastBackend` (factory) + `OastClient` (per-key handle); also `MemoryBackend`
  (tests/demos, `record` simulates a hit) and `DisabledBackend` (Oracle off).
- `oast/poller.rs` — one client, interval poll with backoff, dedup, persist, emits
  `EngineEvent::OastInteraction/Status/Polled` (repo-map:161). Every interaction is
  delivered exactly once across `poll` and `interactions(filter)`.
- `oast/store.rs` — own SQLite DB, `application_id` `hxoa` (`oast/store.rs:77`),
  at `<project>/oast/…` (repo-map:206). Keeps client state (owner-only file),
  generated payloads, and received interactions per project.

### 1.4 Ritual Oracle payloads (K6) **[EXISTS]**
`crates/hexe-core/src/ritual/oracle.rs` — `PayloadSet::Oracle` mints one fresh OAST
payload per Ritual request. **Never blocks, never floods**: ids derived locally
(CSPRNG on the producer's blocking thread), records written in batches
(`RECORD_BATCH`, cut short on `RECORD_LINGER`). **Correlation**: each `AttackResult`
carries its minted ids; each payload note reads `<attack note> · request <n>`, so an
interaction names its Ritual row in both directions and survives a restart.

### 1.5 Oracle tool UI (K5/K6/K7) **[EXISTS]**
`crates/hexe-tui/src/tools/oracle/{mod.rs,api.rs,render.rs,table.rs,text.rs}`, per
`docs/ux/oracle.md`. Views: **Interactions** (live table of DNS/HTTP/SMTP hits with
kind + payload chips, follow mode, "N new" badge, read-only C3 viewer), **Payloads**
(every payload with note + hit count; `n` mint custom, `c` edit note), **Off**
(teaching pane when no backend / privacy notice declined). Server-status strip with
`[ Poll now ]`. **Hostile content**: every server-controlled string passes through
`text::clean` and the viewer escapes bytes itself; toasts carry only counts/kinds/local
names. Commands via `OastCmd` (`oracle/actions.rs:10`).

---

## 2. Correlation — payload ↔ interaction **[EXISTS, partial per spec]**
`oast/store/correlate.rs` ("Store additions for Ritual's Oracle payloads"). Ties
payload ids ↔ interactions; `PayloadHit { seq, kind }`; `hits_for` bounded by
`MAX_HIT_IDS = 500` / `MAX_HIT_ROWS = 100_000`.

**Spec §9 says the token correlates back to "the exact check + insertion point."**
Today it correlates to the **Ritual request / insertion point** (via the stored note).
Correlation to a **scanner check** is **[NEW-PER-SPEC]** — unrealised because no
scanner check/matcher engine exists (`tools/scanner.rs` is a stub; `plugin/scanner.rs`
is reserved metadata).

---

## 3. The `callback` matcher — Oracle's consumer **[NEW-PER-SPEC]**
Spec §5 defines a `callback` matcher: *"out-of-band hit carries the injected token
(reads Oracle); args: `channels: dns/http`."* It is part of the detection contract
`evaluate(ctx) -> Verdict`, where `ctx` includes an `oast[]` field — the Oracle
interactions the matcher inspects. In a check it combines in an expression, e.g. blind
SQLi = `time OR callback OR signature` (§5).

**Status: Missing.** No matcher engine exists: `findings/` has no `Matcher`/`Verdict`/
`callback` type; the detection primitive is not a named type in code (the `Matcher`
enums that *do* exist — `intercept/rules.rs:274`, `scope/host.rs:409` — are intercept/
scope matchers, unrelated). So nothing yet *consumes* Oracle hits as scan verdicts;
today the only consumer is the Ritual UI, which merely displays correlated hits.

→ **Cross-link (Oracle ↔ matchers).** When the scanner lands, the `callback`
matcher is the bridge: the Oracle poller writes interactions to `hxoa`; a check's
`callback` matcher reads them via the correlation path (§2) keyed by the payload's
correlation id (§1.1) and emits a `Verdict`. The contract field is `ctx.oast[]`.

---

## 4. Self-hosted `hexe-oracle` DNS+HTTP server (K3) **[NEW-PER-SPEC]**
Spec §9's headline reason-to-switch: a self-hosted **DNS + HTTP(S) + SMTP(S)
interaction listener** on the user's own VPS/jump host — *"no third party to trust
with my callback data."*

**Status: Missing.** No server crate exists — workspace `members =
["crates/hexe-core","crates/hexe-tui"]` (`Cargo.toml`). `hexe-oracle` is **planned
only**, referenced in two doc comments: `oast/mod.rs` ("K3 (`hexe-oracle`)") and
`oast/store/correlate.rs`. The planned binary is `hexe-oracle`; `docs/ORACLE.md`
(K8) is also planned, not written.

**Contract the client already fixes for that server (`oast/mod.rs` doc):** the server
groups hits by `PayloadId::correlation` (parsed with `Payload::parse_from_host`) and
serves them to polls authenticated by the `SecretKey`. The server derives the **same**
`SecretKey::correlation_id()` (§1.1), so — unlike interactsh — **no per-payload
registration is needed**. Any K3 server must therefore honour the frozen
`hexe-oast-correlation-v1` tag and the 20-char xid-shaped correlation id, or existing
payloads stop correlating. The wire protocol is HEXE's own (clean-room, not
interactsh's).

So today the "self-hostable, no third party" promise is met **only** via self-hosting
*interactsh* (a third-party server the user runs); HEXE's own server is unbuilt.

---

## 5. Canary ↔ Oracle cross-link **[NEW-PER-SPEC]**
Spec §9 and §10: a **Canary** token (`cnry_…`, §10) can optionally **double as an
Oracle payload**, so one probe covers in-band reflection (Canary) *and* out-of-band
callback (Oracle) at once. Spec §10 lists this under "Deferred / optional."

**Status: Missing on both ends.** Canary does not exist at all (no `canary` module,
no `cnry_` prefix — see `docs/reference/canary.md`), so the cross-link has nothing to
join. When built, the join point is the payload layer: a canary's match-set token
would also be minted as an Oracle `Payload` (§1.1) under the same correlation id, so a
hit on either channel resolves to the same probe. See `canary.md` §6.

---

## 6. Dependency edges (for dependencies.md)

- **Oracle (client) → `net`/HTTP + `rsa 0.9`/`aes 0.8`** — interactsh transport &
  crypto. **[EXISTS]**
- **Ritual → Oracle** — `PayloadSet::Oracle` mints per request, notes correlate.
  **[EXISTS]** (`ritual/oracle.rs`)
- **Oracle poller → `hxoa` store + EngineEvent → Oracle TUI** — poll/persist/display.
  **[EXISTS]**
- **matchers (`callback`) → Oracle** — scanner reads `ctx.oast[]` to emit verdicts.
  **[NEW-PER-SPEC]** (blocked on scanner/matcher engine)
- **scanner check + insertion point → Oracle correlation** — payload ties back to the
  firing check/point. **[NEW-PER-SPEC]** (today only Ritual request/point ties back)
- **`hexe-oracle` server (K3) → correlation-id contract** — must derive the same
  `hexe-oast-correlation-v1` id; no registration. **[NEW-PER-SPEC]**
- **Canary → Oracle** — a canary token doubling as an OAST payload. **[NEW-PER-SPEC,
  v2/optional]** (blocked on Canary; see canary.md)
