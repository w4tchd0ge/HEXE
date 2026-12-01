# Transmutations & Cauldron

> The input-transform layer: a deterministic `bytes → bytes` engine, saved recipes,
> typed share strings, and a **CyberChef-in-the-terminal** live workbench. Part of
> the wiki; see [Architecture](../01-Architecture.md) and the
> [Tutorials](../10-Tutorials.md).

## Purpose

*Transmutation* (alchemical transformation — themed and self-explanatory) is HEXE's
name for one pure, deterministic transform. The layer gives you:

1. **The `Transform` / `Chain` engine** — the primitive codec/hash set, used by the
   editor's "URL-decode selection", by Ritual payload processing, and by the
   Transmuter tab.
2. **Recipes** — saved, ordered chains that run as one unit, shareable as a typed
   string.
3. **The Transmuter tab** — the shipped live payload workbench, a stack of panels
   where you watch an input mutate down a chain.
4. **The Cauldron ops registry** — a parallel operation catalog (adapters over
   `Transform` plus a few native ops) behind the recipe engine; the Cauldron *tool*
   UI is specified but not yet built (see below).

## How it works

### `Transform` — the transmutation primitive

`enum Transform` (`crates/hexe-core/src/transmuter/mod.rs:95`), `#[serde(tag =
"op")]`, `Copy`. Contract: *every transform maps bytes to bytes and never panics on
arbitrary input; decoders that can reject their input return a typed `DecodeError`*.

- `Transform::apply(&self, &[u8]) -> Result<Vec<u8>, DecodeError>`
  (`transmuter/mod.rs:338`) — pure, total, never panics; only decoders fail.
- `Transform::CATALOG` (`:154`) lists every transform × parameter combination in menu
  order: URL/HTML/hex/unicode/base64/base32 encode + decode, hex-dump (display-only),
  gzip/deflate/brotli/zstd decode (with a 64 MiB decompression-bomb guard), and the
  `Sha*`/`Md5` hashes.
- `DecodeError` (`:370`) is typed and `thiserror` (`InvalidPercentEscape{offset}`,
  `OddHexDigits`, `OutputTooLarge{limit}`, …).
- **`Chain`** (`:406`): `Chain::apply` (`:419`) runs first → last, **collects every
  step's output** (so the workbench can show each intermediate) and stops at the
  first failing step, reporting a `ChainError` with the step index.

Any stochastic transform (e.g. random-case) **must** take a seed so a shared recipe
reproduces byte-identically — the spec's non-negotiable for blind sharing.

### Recipes & the Cauldron ops registry

The Cauldron side (`crates/hexe-core/src/ops/`, `crates/hexe-core/src/recipe/`) is a
second catalog *over the same codec code*: `trait Operation`
(`ops/mod.rs:58`), `OpSpec { id, title, build }` (`:205`), the `REGISTRY` (`:280`,
≈21 ops) and `lookup` (`:305`). Codec/hash ops are thin **adapters over `Transform`**
(`ops/adapter.rs`) — one codec implementation, two catalogs; only `find-replace`
(`regex::bytes`), the hand-rolled JSON beautify/minify (`ops/json_fmt.rs`) and the
case mappings are new code.

A **`Recipe`** (`crates/hexe-core/src/recipe/mod.rs`, `#[serde(deny_unknown_
fields)]`) is `{ name, description?, operations: Vec<RecipeOp> }` with a strict
positioned validation walk and caps (1 MiB, 100 ops). On disk it is **TOML**: a
top-level `id =` (read alias `name`) plus `[[steps]]` tables, each with an `op =`
registry id and the op's args flattened as sibling keys (`enabled` optional,
default true). The runner (`recipe/run.rs`) enforces the output cap after each
operation. The library (`recipe/library.rs`) scans / loads / saves / imports /
exports `*.toml` under a `recipes/` config folder, with CyberChef import supported.

> **Format note (spec §7, reconciled 2026-11-15).** The on-disk recipe format is
> the TOML `[[steps]]` shape the spec §7 shows; a check references a recipe by
> name (`recipe = "double-url-upper"`) or inlines `[[check.recipe.steps]]`. The
> pre-reconciliation JSON `operations[]` reader was dropped (no users post-de-trawl).

### Share strings

`crates/hexe-core/src/recipe/share.rs` encodes a recipe as the typed prefix
`hexe:transmutation:v1:` (`:24`) — `gzip(toml) → base64 → prefix`, the same scheme as
the scanner's `hexe:check:v1:` (`encode`, `:48`; `decode`, `:67`). The `v1` is the
format's evolution hook. This is what the [Apprentice](apprentice.md)'s `cook_recipe`
hands back for *you* to import — the agent builds a recipe but never applies it.

### The Transmuter tab (the shipped workbench)

`crates/hexe-tui/src/tools/transmuter/` (G2) is the live "CyberChef-in-the-terminal":
a column of **stacked panels**, input first. Picking a transform on panel *i* sets
its transform and puts the result in panel *i+1*, replacing panels below — a live
chain. Editing any panel recomputes everything below, debounced off-thread for large
inputs (16 KiB / no-decompress jobs run inline, same frame; bigger ones go to the
blocking pool, one job in flight). Views: Text / Hex / **JWT** (header, payload, time
claims, signature, `!` findings like `alg none`). **Smart decode**
(`transmuter::smart`) guesses a chain (URL, HTML, Unicode, hex, base64, gzip).
*Send to Transmuter* (`Alt+Shift+D`) replaces the input as one undoable edit and runs
it through the existing chain. Full layout and keys in
[`docs/ux/transmuter.md`](../../ux/transmuter.md).

> **Cauldron tool status.** The Cauldron *engine* (ops + recipe + share) is built and
> tested; the Cauldron *TUI tool* (a named-recipe editor plus the "Transform
> selection" overlay on any message selection) is **specified but not yet built** —
> no `tools/cauldron/` or `transform_selection.rs` exists today. The Transmuter
> panel-stack is the only interactive transmutation surface currently shipped. The
> full Cauldron design lives in [`docs/ux/cauldron.md`](../../ux/cauldron.md).

## Design choices & rationale

- **Deterministic `bytes → bytes`, never a panic.** Transforms run on untrusted
  traffic bytes; the contract (total, panic-free, typed decode errors) is what lets
  the engine chew on anything a tester pastes. Stochastic ops must be seeded so a
  shared recipe is byte-reproducible.
- **One codec, two catalogs.** Cauldron ops are adapters over `Transform`, so the
  Transmuter tab and recipes share the exact same encoders — no second
  implementation to drift or re-audit.
- **Chain keeps every intermediate.** `Chain::apply` collecting per-step output is
  what makes the panel stack *show its work* and what makes a failing step's cause
  obvious.
- **Hand-rolled JSON reformat and tokenizers over `syntect`.** Span-exact,
  byte-aligned transforms (and verbatim JSON strings/numbers, no `Value` round-trip)
  matter more than a library's line-oriented model.
- **Typed share strings, not raw files.** A `hexe:transmutation:v1:` token is
  copy-pasteable, self-describing and versioned — safe for an agent to hand you or a
  teammate to import; the `v1` lets the format grow.
- **Recipes are payload-only (v1, locked).** They do not mutate request structure
  (content-type flips, body re-wrapping) — that belongs to the check/insertion layer
  — which keeps a recipe composable and safe to share blind.

## Use cases

- **Decode-as-you-go:** paste a captured `Authorization` value, Smart-decode it,
  watch base64 → JSON → JWT claims fall out panel by panel.
- **Build a payload recipe:** chain url-encode-all → upper-case, save it, reuse it on
  Ritual payload processing.
- **Share a transform:** export a recipe as `hexe:transmutation:v1:…` and paste it to
  a teammate, or receive one from the Apprentice.
- **JWT triage:** drop a token in, read the time claims and the `alg none` finding
  in the JWT view.

## See also

- [Home](../Home.md) · [Architecture](../01-Architecture.md) · [Tutorials](../10-Tutorials.md)
- Siblings: [Ritual](ritual.md) (payload processing uses `Transform`),
  [Scanner](scanner.md) (`recipe.steps` reuse, Phase H), [Canary](canary.md)
  (transmutation-aware match set of chains), [Apprentice](apprentice.md)
  (`cook_recipe` share strings), [TUI shell](tui-shell.md) (the editor's convert
  actions)
- Reference: [`docs/audit/reference/transmutations.md`](../../audit/reference/transmutations.md),
  [`docs/ux/transmuter.md`](../../ux/transmuter.md),
  [`docs/ux/cauldron.md`](../../ux/cauldron.md),
  [`docs/hexe-spec.md`](../../hexe-spec.md) §7
