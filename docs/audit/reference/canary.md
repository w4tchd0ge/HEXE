# Canary — cross-surface token reflection tracking (reference)

*HEXE audit Phase 2 · spec §10 (cross-refs §2–3 store, §7 transmutations, §9 Oracle) · built M7 2026-11-14*

> **Status: BUILT (M7).** The forward design below is implemented. Engine:
> `crates/hexe-core/src/canary/{mod,index,config}.rs` (token model, `MatchForm` over
> `transmuter::Chain`, the `defaults` preset, `CanaryEngine` two-tier matcher, `canary.toml`
> persistence) on the new `aho-corasick` dependency; the store insert hook is the generic
> `history::InsertObserver` (`HistoryStore::set_insert_observer`) plus streaming
> `HistoryStore::for_each_message` for retroactive sweeps. TUI: `crates/hexe-tui/src/tools/canary/`
> (new `ToolId::Canary` after Oracle, `Action::Canary`/`Category::Canary`, keymap
> `[canary]`/`[canary_list]`/`[canary_forms]`/`[canary_hits]`), wired through
> `EngineHandle::canary()` + `canary_*` mutation methods (`crates/hexe-tui/src/engine/canary.rs`).
> **[v2], not built:** reverse-matching deep-scan (§7) and the Canary↔Oracle payload cross-link (§6).

This document records the §10 **contract** (what Canary must do) and the **existing
substrate** it rides on. Markers below: **[EXISTS]** = pre-existing substrate; the forward
design (token model, match set, two-tier matching, the tab) is now **[BUILT]** per the status
block above.

---

## 1. Purpose

A **Canary** is a user-created short, high-entropy token with an eyeballable prefix
(`cnry_7fQ2xZ`), named/labelled ("admin-id-probe"), pasted into requests anywhere. A
dedicated **Canary tab** then finds **every** request/response that carried or
reflected that token **across ALL surfaces** — proxy history, Recast, scanner,
Apprentice — automatically. This is "free" precisely because of the single transaction
store (§2–3): one log → one query.

The differentiator: proxy software that keeps separate logs for the proxy, request
re-sending and fuzzing cannot ask "where did this token ever appear?" HEXE can, by
construction.

---

## 2. Token model **[NEW-PER-SPEC]**

```toml
[canary]
id    = "cnry_7fQ2xZ"
label = "admin-id-probe"
match = ["defaults", "base64 -> url_encode"]   # presets + any saved chain
active = true
```

- **`cnry_` prefix**: eyeballable, so an operator spots a canary in a raw buffer.
- **High-entropy body**: unguessable, so a match is unambiguous (no false reflection
  of a common string).
- **`label`**: human name for the probe.
- **`active`**: a canary can be toggled off without deleting it (stops matching, keeps
  history of its hits).
- **Config, not traffic** (§3): the canary *definition* is plaintext/git-friendly
  config (it belongs with scope/recipes in the engagement repo); the *hits* are a
  view over the SQLite traffic store, never copied out.

---

## 3. Transmutation-aware match set **[NEW-PER-SPEC]**

A canary is **not** "a string to find"; it is "a string + the forms it might wear."
The `match` field is a list of **transmutation chains** applied to the token
(identity = raw).

- **`defaults` preset**: raw, url-encode, url-encode-all, double-url, base64, hex,
  html-entity, unicode-escape.
- **Named/saved chains**: any Recipe (§7), e.g. `"base64 -> url_encode"`.
- **Per-hit provenance**: each hit records **which form matched** → *"sent raw in the
  request → came back base64 in the response body."* You read how input flows through
  the system, not merely that it reflected.

→ **Cross-link (Canary ↔ transmutations, §7).** The match-set forms are produced by
the **existing** Transmuter/Recipe engine — this is the reuse point, not a second
codec. **[EXISTS]**: `crates/hexe-core/src/transmuter/mod.rs` (`enum Transform`,
`CATALOG`; every transform is a deterministic `bytes -> bytes`, serde-serialisable so a
chain persists) and `crates/hexe-core/src/recipe/{mod.rs,run.rs}` (`Recipe`,
`RecipeOp`, ordered runner). The `defaults` preset maps onto existing transforms
(`UrlEncode` modes, `Base64Encode`, `HexEncode`, `HtmlEncode`, `UnicodeEscape`).
Caveat: spec §7 ops `prepend`/`append`/`null_pad` are Missing and `case` has no
stochastic/seeded variant, but none are needed for the default match set.

---

## 4. Two-tier matching **[NEW-PER-SPEC]**

### Tier 1 — indexed, insert-time
Defaults + any chain marked persistent are **precomputed at canary creation** into
variant byte-strings. All active variants across all canaries compile into **one
Aho-Corasick automaton**, so each transaction insert is a single `O(blob length)` pass
regardless of how many canaries/forms are active — this is what scales on a busy proxy.
(Requires adding an `aho-corasick` dependency — currently absent.)

### Tier 2 — ad-hoc, retroactive
Adding a new chain later triggers a **retroactive scan** over existing stored blobs
(cheap — one store, one pass), then **promotes** the chain into the indexed automaton.
Payoff of "modify what we're looking for": realise "try hex too" mid-engagement, add
it, HEXE re-sweeps history *and* watches new traffic — **no re-sending**.

→ **Cross-link (Canary ↔ storage, §2–3).** Both tiers ride the **single transaction
store** and its **one insert hook**. **[EXISTS]**:
- Insert hook: `crates/hexe-core/src/history/store.rs:202`
  `HistoryStore::insert(&self, entries: Vec<NewEntry>)` — the **one** place every
  producer's rows enter. Tier-1 matching hooks here: run the automaton over each new
  `request`/`response` blob as it is inserted.
- Blobs: `messages` table (`history/schema.rs:64-68`, `request BLOB`, `response BLOB`).
  **Divergence to note**: blobs are stored **inline, one per entry id — no
  content-addressing/dedupe** (spec §3 wants hashed/deduped blobs). A retroactive scan
  re-reads every blob rather than every *unique* blob; still one pass, just less cheap
  than the spec assumes.
- Cross-surface coverage: rows carry a `source` tag (`ToolSource`,
  `history/mod.rs:85`: `Proxy|Recast|Ritual|Scanner|Extension|Tool`). A canary hit is
  surface-labelled for free. **Gap**: there is **no `apprentice` source value** yet
  (spec names `proxy|recast|scanner|apprentice`; code has no `apprentice`), and
  `scanner` is defined but never written — so "across ALL surfaces" currently reaches
  proxy/Recast/Ritual only.
- Hit storage: a canary needs a token table + a hit table keyed by
  `(canary_id, entry_id, matched_form, where)`. Spec §3: *"Canary becomes a token
  table + insert-time matcher."* No such table exists.

---

## 5. The Canary tab — live workbench **[NEW-PER-SPEC]**

A live view: a **toggle row of forms** (raw / url / base64 / hex / +custom chain) that
re-filters the hit view **instantly**. Standing on a hit pivots to the carrying
transaction in whatever surface produced it. (UX pattern mirrors the existing
Transmuter workbench and Oracle interactions table, but no Canary UI exists.)

---

## 6. Oracle cross-link **[NEW-PER-SPEC, deferred/optional]**

Spec §9/§10: a canary token can **double as an Oracle (OAST) payload** (§9), covering
in-band reflection (Canary) **and** out-of-band callback (Oracle) with one probe.

→ **Cross-link (Canary ↔ Oracle).** The join is the payload/token layer: a canary's
token is also minted as an Oracle `Payload` under a correlation id
(`SecretKey::correlation_id()`, frozen tag `hexe-oast-correlation-v1`), so a hit on
either channel resolves to the same probe. Both sides are absent today (Oracle server
unbuilt for the self-hosted case; Canary wholly unbuilt). See
`docs/reference/oracle.md` §5. Marked "Deferred / optional" in §10.

---

## 7. Reverse matching **[NEW-PER-SPEC, v2]**

Spec §10 defers this: take a suspicious response region, run **decode** chains over it,
and see if the canary **falls out** (catches encodings you did not predict). Ambiguous
and heavier, so it is a manual *"deep-scan this response"* action — **not** insert-time.
Depends on the (absent) forward Canary feature and the decode direction of the
Transmuter engine (`HexDecode`/base64 decode etc. **[EXISTS]** in `Transform`).

---

## 8. Dependency edges (for dependencies.md)

- **Canary → storage insert hook** — Tier-1 matcher runs inside
  `HistoryStore::insert` (`history/store.rs:202`); Tier-2 retroactive scan reads
  `messages` blobs. Substrate **[EXISTS]**; matcher **[NEW-PER-SPEC]**.
- **Canary → transmutations (§7)** — match-set forms = Transmuter `Transform` chains /
  Recipes. Engine **[EXISTS]** (`transmuter/`, `recipe/`); wiring **[NEW-PER-SPEC]**.
- **Canary → `aho-corasick`** — new dependency for the single-automaton insert pass.
  **[NEW-PER-SPEC]** (not in any manifest).
- **Canary → `source`/`ToolSource` tag** — per-surface labelling of hits. Tag column
  **[EXISTS]**; needs an `apprentice` value and scanner rows written.
- **Canary → Oracle** — token doubling as OAST payload. **[NEW-PER-SPEC, optional]**.
- **Canary ← Apprentice** — Apprentice traffic (`source = apprentice`, port 8081)
  is one of the ALL-surfaces a canary must span. **[NEW-PER-SPEC]** (both absent).
