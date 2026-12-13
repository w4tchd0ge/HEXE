# Audit slice D — Transmutations & Recipes (§7), Oracle/OAST (§9), Canary (§10)

Audited against `docs/hexe-spec.md` §7, §9, §10. Read-only; no code changed.
Status ∈ {Implemented, Partial, Missing, Divergent}. Citations are
`path:line` or symbol; unconfirmed facts are marked **UNVERIFIED**.

## §7 — Transmutations & Recipes

| Feature | Spec § | Status | Code references | Notes/divergences |
|---|---|---|---|---|
| Transmutation = pure deterministic `bytes -> bytes` transform | §7 | Implemented | `crates/hexe-core/src/transmuter/mod.rs:108` (`enum Transform`), `:154` (`CATALOG`); module doc: "Every transform maps bytes to bytes and never panics" | Clean bytes→bytes model; decoders return typed `DecodeError`. serde-serialisable so chains persist. |
| `url_encode` (mode all / special) | §7 | Implemented | `transmuter/mod.rs` `UrlEncode{mode}`, `UrlEncodeMode::{KeyChars,NonUnreserved,AllChars}` (`:48`) | Three modes; spec's "all"=`AllChars`, "special"≈`KeyChars`. Superset. |
| `html_entity` | §7 | Implemented | `HtmlEncode{mode}` + `HtmlEncodeMode` (`:76`); `transmuter/html.rs` | KeyChars/NonAscii/AllChars. |
| `hex` | §7 | Implemented | `Transform::HexEncode`/`HexDecode`; `transmuter/hex.rs` | |
| `unicode_escape` | §7 | Implemented | `UnicodeEscape{mode}`, `UnicodeEscapeMode` (`:89`); `transmuter/unicode.rs` | `\uXXXX`, surrogate pairs. |
| `base64` | §7 | Implemented | `Base64Encode{variant}`, `Base64Variant` (4 variants, `:60`); `transmuter/b64.rs` | |
| `case` (mode; **seed if stochastic**) | §7 | Divergent / Partial | Cauldron ops only: `ops/upper_case.rs`, `ops/lower_case.rs`, `ops/case.rs` (`REGISTRY` `ops/mod.rs:280`). No `Transform::Case`. | Only deterministic upper/lower. **DIVERGENT:** no stochastic random-case op exists, so the spec's seed-reproducibility requirement is moot/unimplemented. `case` is not a transmutation, only a recipe op. |
| `prepend` | §7 | Missing | Not in `Transform` nor `ops/REGISTRY`. (`ritual/process.rs:57` prepend is **Ritual payload processing**, a different layer.) | No transmutation/recipe prepend op. |
| `append` | §7 | Missing | Not in `Transform` nor `ops/REGISTRY`. (`ritual/process.rs:59` is Ritual, not §7.) | |
| `replace` | §7 | Partial / Divergent | `ops/find_replace.rs` (`find-replace`, `regex::bytes`) — recipe op only, not a `Transform` | Present in Cauldron recipes as `find-replace`; not in the Transmuter `Transform` catalog. Name differs from spec's `replace`. |
| `null_pad` | §7 | Missing | Absent from both `Transform` and `ops/REGISTRY` | No null-padding op anywhere. |
| Recipe = saved ordered chain of transmutations | §7 | Implemented | `crates/hexe-core/src/recipe/mod.rs` (`Recipe`, `RecipeOp`), runner `recipe/run.rs` (enabled ops in order, `steps`) | Chain + per-op enable/disable + runner implemented. |
| Recipe over the scanner's `recipe.steps` (shared) | §7/§5 | Missing/UNVERIFIED | Recipe runs over `crate::ops::Operation`; no scanner/matcher engine exists (see §9 row) | Scanner side not built, so the "same `recipe.steps`" reuse is unrealised. |
| Recipe TOML shape `id=` + `[[steps]] op=` | §7 (example) | Divergent | `recipe/mod.rs` — **JSON** format v1: `version`,`name`,`operations[]` with `op`/`args`/`enabled` (`deny_unknown_fields`); CyberChef import supported | **DIVERGENT from spec example:** on-disk is JSON (Cauldron, `docs/ux/cauldron.md`), not TOML `[[steps]]`; key is `operations` not `steps`, and there is no `id` field. |
| Sharing `gzip(toml)→base64→hexe:transmutation:v1:` / `hexe:check:v1:` | §7 | Missing | No `hexe:transmutation`/`hexe:check`/`:v1:` string anywhere (grep of `crates/**.rs`); sharing is file `export`/`import` only (`recipe/library.rs:185,383`) | Typed-prefix clipboard share format does not exist. Neither recipe nor check sharing-string implemented. |
| Live payload workbench tab ("CyberChef-in-terminal") | §7 | Implemented | `crates/hexe-tui/src/tools/transmuter/mod.rs:1` (G2 stacked-panel live chain, Smart decode, JWT) | Panel-stack live chain rather than an explicit named-recipe chain editor, but the workbench intent is met; recipes are the separate Cauldron tool. |
| v1 scope = payload-only (no request-structure mutation) | §7 | Implemented | All transforms/ops are `bytes -> bytes`; no content-type/body-rewrap op present | Consistent with the locked v1 scope. |

## §9 — Oracle (OAST / self-hosted interaction server)

| Feature | Spec § | Status | Code references | Notes/divergences |
|---|---|---|---|---|
| Self-hosted **DNS + HTTP interaction listener (server)** | §9 | Missing | No server crate: workspace `members = ["crates/hexe-core","crates/hexe-tui"]` (`Cargo.toml`). `hexe-oracle` (K3) is **planned only** — referenced in `oast/mod.rs` doc ("K3 (`hexe-oracle`)") and `store/correlate.rs`, no implementation | **The headline "self-hosted, no third party" differentiator ships no server.** Only a client exists. |
| Interactsh backend (K2) | §9 | Implemented | `crates/hexe-core/src/oast/interactsh/{mod.rs,wire.rs,crypto.rs}` (~2298 LOC) | A **client** of an interactsh server (public or user-self-hosted third-party server), not hexe's own server. This is the real "self-hostable" path today. |
| Client model / payloads / polling / persistence (K4) | §9 | Implemented | `oast/mod.rs` (`SecretKey`, `CorrelationId`, `Payload`, `OastClient`, `OastBackend`), `oast/poller.rs`, `oast/store.rs`, `MemoryBackend`, `DisabledBackend` | Keys, local collision-free payload ids, poll+dedup+persist, restore-after-restart all present. |
| Incoming token correlates to exact check + insertion point | §9 | Partial | `oast/key.rs:26` correlation tag `b"hexe-oast-correlation-v1\0"`; `oast/store/correlate.rs` ties payload ids ↔ interactions; payload notes carry `Ritual #N · request M` | Correlates to the **Ritual request/insertion point** via stored notes; correlation to a *scanner check* is unrealised because no check/matcher engine exists. (Note: tag is now `hexe-oast-correlation-v1`, de-hexe'd — CLAUDE.md's "kept `trawl-`" no longer holds post de-hexe rename.) |
| Consumed by `callback` matcher (§5) | §9/§5 | Missing | No matcher engine: `findings/` has no `Matcher`/`Verdict`/`callback`; `crates/hexe-tui/src/tools/scanner.rs` is a 54-line stub | The §5 `callback` matcher that reads Oracle is not built. |
| Oracle tool UI (interactions / payloads / off views) | §9 | Implemented | `crates/hexe-tui/src/tools/oracle/{mod.rs,api.rs,render.rs,table.rs,text.rs}` (K5/K6/K7) | Interactions table, payloads view, off/teaching pane, privacy notice, server-status strip; hostile-content escaping. |
| Canary token doubling as Oracle payload | §9/§10 | Missing | Depends on Canary (§10), which does not exist | Cross-link cannot exist without §10. |

## §10 — Canary

| Feature | Spec § | Status | Code references | Notes/divergences |
|---|---|---|---|---|
| Canary feature (any code at all) | §10 | Missing | **No `canary` module or file** (`find` for `*canary*` dir/file: none); no `cnry_` prefix, no `CanaryToken`/"Canary tab" symbols in `crates/**.rs`; not in `PROJECT_CHECKLIST.md` | Entirely unimplemented. The ffuf/session "canary" grep hits are unrelated reserved-marker strings, not §10. |
| High-entropy `cnry_` tokens, named/labelled | §10 | Missing | No `cnry_` anywhere | — |
| Canary tab finding token across ALL surfaces (proxy/recast/scanner/apprentice) | §10 | Missing | No implementation | Would ride the single transaction store (§2–3), but no consumer exists. |
| Transmutation-aware match set (defaults preset + saved chains; records which form matched) | §10 | Missing | No implementation | Transmuter/recipe engine (§7) exists and could feed it, but no wiring. |
| Two-tier matching: ONE Aho-Corasick automaton on insert; ad-hoc → retroactive scan then promote | §10 | Missing | **No `aho-corasick` dependency** (`Cargo.toml` / crate manifests); no insert-time matcher | Neither indexed nor retroactive path exists. |
| Reverse matching [v2] | §10 | Missing | — | Deferred in spec; also absent. |

## Summary of divergences flagged

- **DIVERGENT (§7 recipe format):** on-disk recipes are JSON v1 (`operations`/`op`/`args`/`enabled`, Cauldron), not the spec's TOML `[[steps]] op=` with `id`.
- **DIVERGENT (§7 case op):** no stochastic random-case transmutation; only deterministic upper/lower recipe ops — the spec's seeded-reproducibility requirement is unimplemented because the stochastic op itself is absent.
- **Missing §7 ops:** `prepend`, `append`, `null_pad` (none); `replace` exists only as the Cauldron `find-replace` recipe op, not as a Transmuter `Transform`.
- **Missing §7 sharing:** no `hexe:transmutation:v1:` / `hexe:check:v1:` typed-prefix share format; sharing is file export/import only.
- **Missing §9 server:** no self-hosted `hexe-oracle` DNS+HTTP listener — only an interactsh client. The "no third party to trust" reason-to-switch is not yet delivered in-tree.
- **Missing §9 matcher:** no `callback` matcher / scanner engine to consume Oracle hits.
- **Missing §10 entirely:** no Canary code of any kind.
