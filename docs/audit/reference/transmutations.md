# Transmutations & Recipes — reference (spec §7)

Audit-phase reference for the input-transform layer. Covers what EXISTS in the
tree today and what the spec (§7) calls for but is NEW (not built / divergent).
Read-only audit; citations are `path:line` or symbol. Unconfirmed claims are
marked **UNVERIFIED**. Spec source: `docs/hexe-spec.md` §7 (lines 274–298).

---

## 0. Layer map

Three distinct artefacts live here; the spec collapses the first two into one
vocabulary ("transmutation" + "recipe"), the code keeps **two parallel codec
surfaces**:

| Layer | Code | Role |
|---|---|---|
| `Transform` (Transmuter) | `crates/hexe-core/src/transmuter/mod.rs` | the pure `bytes→bytes` transmutation primitive + `Chain` |
| Cauldron `ops` + `recipe` | `crates/hexe-core/src/ops/`, `crates/hexe-core/src/recipe/` | registry of operations (mostly adapters over `Transform`) + saved ordered chains (JSON) |
| Live workbench tab | `crates/hexe-tui/src/tools/transmuter/` | the "CyberChef-in-the-terminal" stacked-panel UI |

**Finding (EXISTING, structural):** the spec's single "transmutation = recipe
step" model is realised twice in code — the `Transform` enum (Transmuter tab)
and the `ops::REGISTRY` (Cauldron recipes). Cauldron's codec/hash ops are thin
**adapters** over `Transform` (`ops/mod.rs:9-11`, `ops/adapter.rs`), so there is
one codec implementation but two catalogs with different ids, different
parameterisation, and different on-disk formats. The spec does not distinguish
"Transmuter" from "Cauldron"; that split is an implementation choice.

---

## 1. `Transform` — the transmutation primitive (EXISTING)

`enum Transform` (`transmuter/mod.rs:95`), `#[serde(tag = "op", rename_all =
"snake_case")]`, `Copy`. Module contract (`transmuter/mod.rs:1-8`): *"Every
transform maps bytes to bytes and never panics on arbitrary input; decoders that
can reject their input return a typed [`DecodeError`]."* serde-serialisable so
chains persist in project files.

### Contract / API

- `Transform::apply(&self, input: &[u8]) -> Result<Vec<u8>, DecodeError>` (`:342`) — pure, total, never panics; only decoders fail.
- `Transform::CATALOG: &[Transform]` (`:154`) — every transform with every parameter combination, 28 entries, in menu order.
- `id() -> &'static str` (`:221`) kebab-case stable id; `from_id()` (`:266`); `title()` (`:271`); `direction() -> Direction` (`Encode`/`Decode`/`Hash`, `:316`).
- `Display` = `title()`.

### Ops present (the spec's "set to start")

| Spec §7 op | `Transform` variant | ids | Status |
|---|---|---|---|
| `url_encode` (all / special) | `UrlEncode{mode}` — `UrlEncodeMode::{KeyChars,NonUnreserved,AllChars}` (`:44`) | `url-encode-key` / `url-encode` / `url-encode-all` | EXISTING (superset: 3 modes; spec "all"=`AllChars`, "special"≈`KeyChars`) |
| `html_entity` | `HtmlEncode{mode}` — `HtmlEncodeMode::{KeyChars,NonAscii,AllChars}` (`:71`); `transmuter/html.rs` | `html-encode-key/-nonascii/-all` | EXISTING |
| `hex` | `HexEncode` / `HexDecode`; `transmuter/hex.rs` | `hex-encode` / `hex-decode` | EXISTING |
| `unicode_escape` | `UnicodeEscape{mode}` — `UnicodeEscapeMode::{NonAscii,AllChars}` (`:85`); `UnicodeUnescape` | `unicode-escape(-all)` / `unicode-unescape` | EXISTING (`\uXXXX`, surrogate pairs) |
| `base64` | `Base64Encode{variant}` — `Base64Variant` ×4 (`:57`); `Base64Decode` | `base64(-url)-encode(-nopad)` / `base64-decode` | EXISTING |

Also present beyond the spec's starter set: `UrlDecode{strict,form}`,
`HtmlDecode`, `HexDump` (display-only), `GzipDecode`/`DeflateDecode`
(`MAX_DECOMPRESSED_LEN` = 64 MiB bomb guard, `:30`), and hashes
`Md5`/`Sha1`/`Sha256`/`Sha512` (`Direction::Hash`, lowercase-hex output).

### `DecodeError` (EXISTING)

`transmuter/mod.rs:369` — typed, `thiserror`: `InvalidPercentEscape{offset}`,
`InvalidBase64(String)`, `InvalidHexDigit{offset,byte}`, `OddHexDigits`,
`Decompress(String)`, `OutputTooLarge{limit}`.

### `Chain` (EXISTING)

`#[serde(transparent)] struct Chain { steps: Vec<Transform> }` (`:405`).
`Chain::apply(input) -> ChainOutput` (`:417`): runs first→last, **collects every
step's output**, stops at the first failing step. `ChainOutput { outputs:
Vec<Vec<u8>>, error: Option<ChainError{ step, transform, source }> }` (`:452`);
`is_ok()`, `last_output()`. This is the direct in-memory analog of a "recipe
run" for the Transmuter side (the Cauldron side has its own richer runner, §3).

---

## 2. Cauldron `ops` — operation registry (EXISTING)

`crates/hexe-core/src/ops/mod.rs`. `trait Operation` (`:58`):
`apply_within(&self, input, limit) -> Result<Vec<u8>, OpError>`, output-capped
(`MAX_OUTPUT` = 64 MiB, `:55`), never panics; optional non-fatal `warning()`.
`OpSpec { id, title, build(args) }` (`:205`); `lookup(id)` (`:305`). `OpError`
(`:84`) wraps `DecodeError` plus `OutputTooLarge`/args errors.

`REGISTRY` (`ops/mod.rs:280`) — **21 ops**: `find-replace`, `upper-case`,
`lower-case`, `base64-encode`, `base64-decode`, `url-encode`, `url-decode`,
`hex-encode`, `hex-decode`, `html-encode`, `html-decode`, unicode
`ESCAPE`/`UNESCAPE`, `json-beautify`, `json-minify`, `gzip`/`deflate`
decompress, `md5`, `sha1`, `sha256`, `sha512`.

Codec/hash ops are **adapters over `Transform`** (`ops/adapter.rs`); only
`find-replace` (`ops/find_replace.rs`, `regex::bytes`), the JSON reformatters
(`ops/json_fmt.rs`, hand-rolled, `MAX_JSON_DEPTH`) and the case mappings
(`ops/case.rs`, `upper_case.rs`, `lower_case.rs`) are new code.

---

## 3. Recipes — saved ordered chains (EXISTING, TOML `[[steps]]` — RECONCILED)

`crates/hexe-core/src/recipe/`. Spec: "a recipe = a saved ordered chain of
transmutations (= the scanner's `recipe.steps`)."

### On-disk format (TOML `[[steps]]`, spec §7)

```toml
# recipes/double-url-upper.toml
id = "double-url-upper"       # display name + reference key (alias on read: `name`)
description = "optional note"

[[steps]]
op = "url-encode"             # a registry id (ops::lookup)
mode = "all"                  # op arguments are flattened siblings of `op`

[[steps]]
op = "upper-case"
enabled = false               # optional on/off switch (default true, omitted when true)
```

`op` and `enabled` are the only reserved step keys; **every other key in a
`[[steps]]` table is an operation argument** and is validated by the operation
itself (`ops::parse_args` refuses unknown arguments, so `deny_unknown_fields` is
preserved per-op). The top-level identity is written as `id`; `name` is accepted
as a read alias. Files live in `recipes/` next to `config.toml`, one `*.toml` per
recipe; the file stem is `slug(id)`.

### Model & runner

- `Recipe { name: String, description: Option<String>, operations: Vec<RecipeOp> }` (`recipe/mod.rs`). `name` holds the `id`/`name` value.
- `RecipeOp { op: String, args: Map<String,Value>, enabled: bool }`.
- Caps: `MAX_RECIPE_BYTES` = 1 MiB, `MAX_OPERATIONS` = 100, `MAX_NAME_CHARS` = 80, `MAX_DESCRIPTION_BYTES` = 1 KiB.
- `Recipe::from_toml` / `Recipe::to_toml` — parsed via the `toml` crate, written with `toml_edit` (keeps `op` first). Strict positioned refusal order: size → UTF-8 → TOML syntax → schema (known top-level keys, well-typed `id`/`description`/`steps`, each step a table with a string `op` and a boolean `enabled`) → each `op` known → each builds. Up to `MAX_REPORTED` problems per stage (`· and N more`). Malformed TOML → typed, positioned error, never a panic.
- `recipe::op_from_toml_table(&toml::Table, position)` — the shared `[[steps]]` → `RecipeOp` parser, reused by the scanner's inline check recipe.
- Runner `recipe/run.rs`: `BuiltRecipe::run(input, &RunLimits) -> RunOutput { status: RunStatus, steps }`. `RunStatus` = `Ran` / `NoOperations` / `AllOff` / `Failed{position}` / `TimedOut{position}` / `Cancelled{position}`. Per-op `enabled=false` is skipped but still validated. (Transform engine unchanged: recipes are chains over it; no second codec.)
- Library `recipe/library.rs`: `scan`/`load`/`save`/`import`/`export`, `RECIPES_DIR = "recipes"`, `MAX_LIBRARY_FILES`, `*.toml` files only.
- Sharing: `hexe:transmutation:v1:` = `gzip(toml) → base64 → typed prefix` (`recipe/share.rs`); `hexe:check:v1:` the same for a whole check.

### Remaining spelling divergence (NOT this reconciliation)

Op ids are kebab-case (`url-encode`, `upper-case`, `base64-decode`) where the
spec §7 example writes snake/short names (`url_encode`, `case`). The registry id
is authoritative; the op-name spelling is a separate (open) item.

### De-trawl note

There were no real on-disk recipes before this change (post-de-trawl), so the
switch is clean: the JSON `operations[]` reader was **removed**, not kept behind
a migration. A legacy JSON recipe now fails as `not valid TOML: …` (a clear,
positioned error — no silent breakage).

---

## 4. Live payload workbench tab (EXISTING)

`crates/hexe-tui/src/tools/transmuter/` (G2; `docs/ux/transmuter.md`). A column
of **stacked panels**, input first; picking a transform on panel *i* sets its
transform and puts the result in panel *i+1*, replacing panels below — a live
chain. Editing any panel recomputes everything below (debounced off-thread via
`TransmuterApi::decode` for large inputs; small jobs inline). Views: text / hex /
JWT; *Smart decode* (`transmuter::smart_decode`). Keymap `[transmuter]`
(`keymap.default.toml:466`): `decode_as`/`encode_as`/`hash`/`smart_decode`/
`view_cycle`/`remove_step`/`clear`; send-to `transmuter.send_to`.

This satisfies the spec's "CyberChef-in-the-terminal" / live-workbench intent,
but as a **panel stack over `Transform`/`Chain`**, not as a named-recipe editor.

**Finding (EXISTING gap):** the Cauldron **recipe** engine has NO TUI surface.
`grep -rn recipe\|Recipe crates/hexe-tui/src` returns nothing; `tools/mod.rs`
registers no `cauldron`/`recipe` tool, and there is no `[cauldron]` keymap
context. So recipes (§3) are engine + library + `docs/ux/cauldron.md` only;
the only interactive transmutation surface shipped is the Transmuter panel stack.

---

## 5. NEW-per-spec — missing ops & features

### 5.1 Missing transmutation ops (§7 starter set)

| Spec op | Status | Nearest existing (NOT a transmutation) |
|---|---|---|
| `prepend` | **Missing** | `ritual/process.rs:57` (Ritual payload processing — different layer) |
| `append` | **Missing** | `ritual/process.rs:59` (Ritual) |
| `null_pad` | **Missing** | none |
| `replace` (as a `Transform`) | **Partial / Divergent** | Cauldron `find-replace` op (`ops/find_replace.rs`) only; not in `Transform` catalog; name differs |
| `case` with stochastic mode + **seed** | **Divergent / Partial** | only deterministic `upper-case`/`lower-case` Cauldron ops; no `Transform::Case`; **no random-case op**, so the spec's "stochastic ⇒ must take a seed for byte-identical reproduction" requirement is unimplemented (moot until the op exists) |

Spec contract these must meet when built: pure `bytes→bytes`; any stochastic op
**must** take a seed so a shared recipe reproduces byte-identically
(`hexe-spec.md:278`).

### 5.2 TOML `[[steps]]` recipe format — **RECONCILED (BUILT)**

Done. The on-disk format is TOML `[[steps]]` with `op =` + flattened op args and
a top-level `id` (spec §7); the JSON `operations[]` reader was removed. A check's
`recipe` field accepts a named reference (`recipe = "name"`, resolved from the
recipe store) or inline `[[check.recipe.steps]]`. See §3.

### 5.3 Share strings — **BUILT**

`gzip(toml) → base64 → typed prefix`, now over the TOML recipe/check bytes:
- `hexe:transmutation:v1:…` for a recipe/chain (`recipe/share.rs`),
- `hexe:check:v1:…` for a whole check (`scanner/share.rs`, same scheme).

Decoding caps the inflated size (zip-bomb safe) before handing bytes to the
ordinary `from_toml` loader. `flate2` (gzip) is used directly, independent of the
Transmuter's `GzipDecode` transform.

### 5.4 Recipe == scanner `recipe.steps` — **NEW (unrealised)**

Spec locks recipes as the same object the scanner's `recipe.steps` uses. No
scanner/check engine exists (`plugin/scanner.rs` is reserved metadata only;
scanner is Phase H). So the shared-recipe reuse is **planned-not-built**.

---

## 6. Cross-references (for dependencies.md)

Direction: *consumer → provider*.

- **`check.recipe → transmutations`** (NEW consumer). Spec §5/§7: checks apply a
  recipe (chain of transmutations) to build payloads (`payload.transformed`).
  Provider (`Transform`/`Chain`/`recipe`) EXISTS; consumer (check/scanner engine)
  does NOT (Phase H). Edge is latent.
- **`canary.match → transmutations`** (NEW consumer). Spec §10: a Canary's match
  set is a list of **transmutation chains** applied to the token (`defaults`
  preset: raw/url/url-all/double-url/base64/hex/html-entity/unicode-escape, plus
  any saved chain); each hit records *which form matched*. `Chain` is exactly the
  right provider and already exists; Canary itself is **entirely unbuilt** (no
  `canary` module, no `aho-corasick` dep). Edge latent. See `recast.md` §5 for the
  one-store premise canary rides.
- **`transmutations ↔ storage`** (config side). Recipes are **config** (§3:
  plaintext/git-friendly), stored as JSON under `recipes/` — not in the SQLite
  traffic store. No runtime storage edge; share/export is file I/O.
- **`transmutations (Cauldron ops) → Transform`** (EXISTING internal). Cauldron
  codec/hash ops are adapters over `transmuter::Transform` (`ops/adapter.rs`) —
  one codec, two catalogs.
- **`editor / Ritual → Transform`** (EXISTING). The same `Transform` values back
  the editor's "URL-decode selection" action and Ritual payload processing
  (`transmuter/mod.rs:5-7`).

---

## 7. Status summary

| Area | EXISTING | NEW-per-spec |
|---|---|---|
| `Transform` primitive + `Chain` | url/html/hex/unicode/base64 (+ decode, hash, hexdump, gzip/deflate), typed errors, chain-with-per-step-output | `prepend`, `append`, `null_pad`, `replace`-as-Transform, stochastic `case`+seed |
| Cauldron ops + recipe runner | 21-op registry, JSON v1 recipe, strict validation, runner, file library, CyberChef import | TOML `[[steps]]`+`id` (DIVERGENT); no recipe TUI surface |
| Sharing | file export/import | `hexe:transmutation:v1:` / `hexe:check:v1:` typed share strings |
| Workbench | Transmuter panel-stack tab (live chain, smart decode, JWT) | named-recipe editor (Cauldron) not surfaced in TUI |
| Scanner reuse (`recipe.steps`) | — | whole scanner/check engine (Phase H) |
