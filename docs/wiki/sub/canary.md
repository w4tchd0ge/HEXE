# Canary

> Cross-surface token tracking. Paste a `cnry_` token anywhere, and HEXE finds **every** request
> or response that carried or reflected it — across proxy, Recast, Ritual, Scanner, Apprentice —
> automatically. The key idea: **a canary is not "a string to find"; it is "a string + the forms
> it might wear."**

Spec: `docs/hexe-spec.md` §10 (cross-refs §2–3 store, §7 transmutations, §9 Oracle). Engine: `crates/hexe-core/src/canary/`. UI: `crates/hexe-tui/src/tools/canary/`.

---

## Purpose

HEXE can ask "where did this token *ever* appear?", because every surface records into the one
transaction store (F1): one log → one query.
A **Canary** is a user-created, short, high-entropy token with an eyeballable prefix
(`cnry_7fQ2xZ`) and a human label ("admin-id-probe"). A dedicated Canary tab then shows every
transaction that carried or reflected it, **surface-labelled for free** — and tells you *which form*
it wore, so you read how input flows and mutates through the system, not merely that it reflected.

## How it works

### The token and its forms

`CanaryId` (`crates/hexe-core/src/canary/mod.rs:74`) is `cnry_` (`ID_PREFIX`) + 10 base62 chars
(≈59 bits from the system CSPRNG): short enough to spot in a raw buffer, long enough that a match is
unambiguous. A `Canary` (`mod.rs:216`) is `{ id, label, active, forms }`; an inactive canary stops
matching new traffic but keeps its hits.

**The transmutation-aware match set.** A `MatchForm` (`mod.rs:124`) is `{ label, chain }` — one
shape the token might wear, produced by applying a transmutation `Chain` (the **existing** Transmuter
engine, not a second codec) to the token. The eight-form `defaults` preset covers raw, URL-encode,
URL-encode-all, double-URL, Base64, hex, HTML-entity and Unicode-escape, each mapping onto an
existing `Transform`; a user adds any saved Recipe (`base64 -> url_encode`). Each hit records *which
form matched where* → "sent raw in the request, came back base64 in the response body."

### Two-tier matching

**Tier 1 — indexed, insert-time.** Every active canary × form variant compiles into **one**
Aho-Corasick automaton (`canary/index.rs`), so a scan of a blob is a single `O(blob length)` pass
however many canaries/forms are active — this is what scales on a busy proxy. Overlapping iteration
reports every matching variant (nested forms never hide each other); matching is byte-exact (a
high-entropy token must match precisely). The automaton is rebuilt **only** when the active set
changes, never per insert. `CanaryEngine` (`mod.rs:310`) is the store's `InsertObserver`:
`observe_insert` (`mod.rs:544`) runs its single pass over each new row's raw request/response bytes,
hooked via `HistoryStore::set_insert_observer` (`history/store.rs:229`) — the **one** place every
producer's rows enter, so coverage is automatic and uniform across surfaces.

**Tier 2 — ad-hoc, retroactive.** `add_form` (`mod.rs`) appends a chain and rebuilds the automaton
(so new traffic is watched), then the caller re-feeds existing blobs through `CanaryEngine::scan`
over `HistoryStore::for_each_message` (`history/store.rs:250`) to backfill the new form's historical
hits — **no re-sending**. Deduplication (a `seen` set over `(canary, form, location)`) makes the
sweep idempotent, so only genuinely new hits are recorded. Realise "try hex too" mid-engagement, add
it, and HEXE both re-sweeps history and watches new traffic.

Each `CanaryHit` (`mod.rs:247`) carries the canary, transaction, `source` (`ToolSource`), request/
response `side`, matching `form_index`/`form_label` and the byte range; `span()` yields an
`EvidenceSpan` into the **store-backed `HitRecord`** model shared with the scanner, findings and
Apprentice (`MATCHER_ID = "builtin.canary"`), so a canary hit slots into the same evidence spine as
any matcher's verdict. The engine never panics on hostile/huge/non-UTF-8 input: it runs over raw
bytes and clamps offsets into the span's `u32` range.

### The Canary tab

`crates/hexe-tui/src/tools/canary/` (`ToolId::Canary`, keymap `[canary]`/`[canary_list]`/
`[canary_forms]`/`[canary_hits]`) is a live four-pane workbench: a token list, a **forms strip**
(a toggle row of raw/url/base64/hex/+chain that re-filters the hit view instantly via a `HitQuery`),
the hit list and a hit viewer. Standing on a hit pivots to the carrying transaction in whatever
surface produced it. It is wired through `EngineHandle::canary()` + `canary_*` mutation methods
(`crates/hexe-tui/src/engine/canary.rs`). Definitions persist as plaintext/git-friendly config
(`canary.toml`); hits are a derived view over the store, never copied out.

## Design choices & rationale

- **"A string + the forms it might wear."** Real applications encode input — URL, Base64, HTML
  entities, JSON escapes — so a raw-string search misses most reflections. Precomputing the token's
  transmutations and matching them all is what makes Canary catch a token that went in raw and came
  back Base64. The forms *are* the feature.
- **Reuse the Transmuter engine, don't fork a codec.** The match set is built from the same
  `Transform`/`Chain`/Recipe engine the rest of HEXE uses, so a form is any recipe a user already
  has, and the two subsystems can never disagree about what "Base64" means.
- **One automaton on the one insert hook.** Matching all variants of all canaries in a single
  Aho-Corasick pass per insert keeps the hot proxy path `O(blob length)` regardless of how many
  canaries are active — the design that lets Canary run always-on without a throughput cost. It
  hooks the generic `InsertObserver`, the single choke point every surface's rows pass through, so
  "across ALL surfaces" is free rather than per-surface plumbing.
- **Two tiers because the question changes mid-engagement.** Insert-time indexing is cheap and
  always-on; a retroactive sweep + promotion handles "I want to look for a new form now" without
  re-sending traffic — the payoff of being able to *modify what you're looking for*. Dedup makes
  the sweep safe to re-run.
- **Config vs traffic.** The canary *definition* is git-friendly config that belongs in the
  engagement repo; the *hits* are a view over the SQLite store, never duplicated out of it.

## Use cases

- **Create a Canary → inspect reflections.** Mint `cnry_…`, paste it into a `name` field, send;
  the tab shows it reflected raw in the response and HTML-entity-encoded in an error page.
- **Find an encoding boundary.** A hit that went in raw and came back Base64 pinpoints where the app
  re-encodes input — a candidate for a filter bypass.
- **Add a form retroactively.** Realise the app might double-URL-encode; add that form, HEXE
  re-sweeps history and watches new traffic, no re-sends.
- **Cross-surface trace.** See the same token's hits from Proxy, Recast and Ritual in one list, each
  surface-labelled, and pivot to any carrying transaction.

## See also

- [Home](../Home.md) · [Architecture](../01-Architecture.md) · [Tutorials & workflows](../10-Tutorials.md)
- [Transmutations & Cauldron](transmuter.md) — the `Transform`/`Chain`/Recipe engine the match set reuses.
- [Transaction store](store.md) — the one store and its `InsertObserver` hook both tiers ride.
- [Scanner](scanner.md) — shares the store-backed `HitRecord` evidence spine; `reflect`/`callback` overlap the canary idea.
- [Entity graph](graph.md) — a canary hit is reachable as evidence on the carrying transaction node.
- [Oracle / OAST](oracle.md) — the deferred cross-link where a canary token doubles as an OAST payload (in-band + out-of-band with one probe).
- Reference: `docs/audit/reference/canary.md` · `docs/hexe-spec.md` §10.
