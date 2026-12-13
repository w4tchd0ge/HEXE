# Transmutations operation engine — design note

Status: **proposed, revised after design review 2026-11-30. Design only; no code yet.**
Base: `main` @ `79816fb9`. Branch `feat/transmutations-engine`.

Target: a CyberChef-equivalent recipe engine (input → ordered operations → output,
re-run on any change) with flow control, about 145 operations in tiers, a registry
that is also the plugin seam, and one execution path for every consumer.

Vocabulary is the existing one (`docs/ux/cauldron.md`): *recipe*, *operation*,
*arguments*, *library*, *input*, *output*; the code verb is `run`.

---

## 1. What exists today, and the gap

| Capability | Module | State |
|---|---|---|
| Byte transforms: `Transform` (19 variants), `Chain`, `ChainOutput` with every intermediate | `hexe_core::transmuter` | built; the codec code lives here once |
| Smart decode, JWT decode (`jwt_decode`, `JwtParts`) | `transmuter::{smart, jwt}` | built |
| Selection transform: peel layers, `encode_back`, `transform_selection` | `transmuter::selection` | built (Q4) |
| Operation engine: `Operation` (built op, `apply_within(input, limit)`), `OpSpec` (`id`, `title`, `group`, `keywords`, `args`, `build`, `summary`), static `REGISTRY`, `lookup` | `hexe_core::ops` | built (N1): **23 operations**, 5 groups |
| Arguments: `ArgSpec`/`ArgKind::{Text, Bool, Choice}`, strict `parse_args` | `ops::args` | built; no Int, bytes, toggle or secret |
| Adapters over `Transform`, chunked on homomorphic boundaries, `Capped`, `MAX_OUTPUT` 64 MiB | `ops::adapter` | built |
| Find & replace (`regex::bytes`), JSON beautify/minify, case | `ops::{find_replace, json_fmt, case}` | built |
| Recipe: TOML `[[steps]]` (`op`, `enabled`, flattened arguments), staged validation, `build()` → `BuiltRecipe` | `hexe_core::recipe` | built (N2) |
| Runner: linear, `RunLimits { max_output, deadline, cancel, stop_after }`, `StepReport` | `recipe::run` | built; **no flow control, no cost model** |
| Library (`recipes/*.toml`, atomic 0600), share string `hexe:transmutation:v1:` | `recipe::{library, share}` | built |
| Transmuter tab: ≤10 panels, one `Transform` each, inline ≤16 KiB else blocking pool | `tools::transmuter`, `engine::transmute` | built (G2); `ToolId::Transmuter`, `[transmuter]` |
| Recipe workbench tab | `docs/ux/cauldron.md` §1–§13 (N3) | **specified, not built**; no `ToolId::Cauldron`, no `cauldron.*` action |
| Selection overlay, Find & replace in selection (N4, N5) | `cauldron.md` §8 | not built; the Cast Settings pane's `Transmute…` is the built part, over `Chain` |
| Callers of `Recipe::build`: scanner check `recipe` (`check.rs:802`, `:958`), Apprentice sample run (`handoff.rs:1871`), `cook_recipe` | `scanner`, `apprentice` | built |
| Users of `Chain`/`Transform` (never the recipe runner): Canary `MatchForm`, Ritual `ProcessingRule::Transform`, Cast `encode`, Cast Settings Transmute… | `canary`, `ritual::process`, `cast` | built |
| Plugin operations | `plugin` | **built (TX-T10)**: `Registrar::operation`, Rhai `operations()`, `ApiVersion` 1.2; see §3 "As built (T10)" |
| Fuzzy matcher | `hexe-tui::palette::fuzzy_match` | built |
| `dep-vetter` agent | `.claude/agents/dep-vetter.md` | exists |

**Two id namespaces.** `Transform::id()` bakes variants into the id
(`url-encode-all`); operation ids carry them as arguments (`url-encode` + `mode`).
They collide once (`url-encode`: non-unreserved vs `key_chars`).
`ops::transmuter_transform` is the only bridge and stays so.

**The gap.** No help/description/aliases; no Int, bytes, toggle or secret
arguments; a static registry (no plugin entry); no flow control or registers; no
cost model and no cancel inside an operation; 23 of about 145 operations; no
workbench tab; two execution loops (`Chain::apply`, `BuiltRecipe::run`).

---

## 2. Operation model

**Decision: evolve `hexe_core::ops`.** Its shape — a registry entry *builds* a
validated operation that then fails only on its input — fits a recipe that runs
once per payload (regex compiled once; argument errors shown before any input).
The requested `run(&self, input, args)` is `OpDef::run`.

```rust
/// A registry entry. Built-ins: the existing static `OpSpec` implements it.
pub trait OpDef: Send + Sync {
    fn meta(&self) -> OpMeta<'_>;
    /// `args` is already validated against `meta().args`, defaults filled.
    fn build(&self, args: &Args) -> Result<Box<dyn Operation>, ArgsError>;
    fn run(&self, input: &[u8], args: &Args, cx: &OpCx<'_>) -> Result<Vec<u8>, OpError> {
        self.build(args).map_err(OpError::Args)?.run(input, cx)
    }
}
/// A built operation (existing trait; changes marked).
pub trait Operation: Send + Sync + fmt::Debug {
    fn id(&self) -> &str;                                   // was &'static str
    fn apply_within(&self, input: &[u8], limit: usize) -> Result<Vec<u8>, OpError>;
    /// New, defaulted. Long loops override it and call `cx.check()?` every 64 KiB of work.
    fn run(&self, input: &[u8], cx: &OpCx<'_>) -> Result<Vec<u8>, OpError> {
        self.apply_within(input, cx.limit)
    }
    /// New, defaulted: what one call on `input_len` bytes costs, from the arguments.
    fn cost(&self, input_len: usize) -> Cost { Cost::linear(input_len) }
    fn warning(&self) -> Option<&'static str> { None }
    fn transform(&self) -> Option<Transform> { None }
}
/// `work`: 1 unit ≈ one 64-byte hash compression. `memory`: peak bytes beyond input and output.
pub struct Cost { pub work: u64, pub memory: u64 }

pub struct OpMeta<'a> {
    pub id: &'a str, pub title: &'a str, pub group: OpGroup,
    pub help: &'a str,            // one line
    pub description: &'a str,     // a paragraph
    pub names: &'a [&'a str],     // other names it resolves by ("To Base58"); unique in a registry
    pub keywords: &'a [&'a str],  // search words; never resolved
    pub args: &'a [ArgSpec<'a>],
    pub flow: bool, pub plugin: bool,
}
pub struct ArgSpec<'a> { pub key: &'a str, pub label: &'a str, pub help: &'a str,
                         pub secret: bool, pub kind: ArgKind<'a> }
pub enum ArgKind<'a> {
    Text   { max: usize, default: &'a str },                 // exists
    Bool   { default: bool },                                // exists
    Choice { choices: &'a [Choice<'a>], default: &'a str },  // exists
    Int    { min: i64, max: i64, default: i64 },
    /// A byte value with a format selector; one format = a plain byte array.
    Bytes  { max: usize, formats: &'a [ByteFormat], default_format: ByteFormat, default: &'a str },
    /// A text value plus a selector that is not a byte format (simple / extended / regex).
    Toggle { options: &'a [Choice<'a>], default_option: &'a str, max: usize, default: &'a str },
}
pub enum ByteFormat { Hex, Base64, Utf8, Latin1, Escaped, Decimal, Binary }
pub enum ArgValue {
    Text(String), Bool(bool), Choice(String), Int(i64),
    /// `source` is the text as written and is what the writer emits; `bytes` is its decoding.
    Bytes { format: ByteFormat, source: String, bytes: Vec<u8> },
    Toggle { option: String, value: String },
    /// A withheld secret (§4): building with it is `ArgsError::SecretMissing`.
    Placeholder { hint: String },
}
pub struct Args { /* BTreeMap<String, ArgValue>; Debug prints secret values as `<secret>` */ }
impl Args {
    pub fn parse(specs: &[ArgSpec<'_>], raw: &serde_json::Value) -> Result<Args, ArgsError>;
    pub fn text(&self, k: &str) -> &str;   pub fn int(&self, k: &str) -> i64;
    pub fn flag(&self, k: &str) -> bool;   pub fn choice(&self, k: &str) -> &str;
    pub fn bytes(&self, k: &str) -> &[u8]; pub fn toggle(&self, k: &str) -> (&str, &str);
    pub fn to_value(&self) -> serde_json::Value;      // the wire form recipes store
}
pub struct OpCx<'a> { pub limit: usize, pub cancel: &'a AtomicBool, pub deadline: Option<Instant> }
impl OpCx<'_> { pub fn check(&self) -> Result<(), OpError>; }   // Cancelled | TimedOut

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum OpError {
    #[error(transparent)] Decode(#[from] DecodeError),                                  // exists
    #[error("output exceeds {}", format_size(*limit))] OutputTooLarge { limit: usize }, // exists
    #[error(transparent)] Json(#[from] JsonError),                                      // exists
    #[error("{message} at byte {offset}")] Invalid { offset: usize, message: String },
    #[error("{0}")] Refused(String),                    // bad tag, bad signature
    #[error("not valid UTF-8 at byte {offset}")] NotUtf8 { offset: usize },
    #[error(transparent)] Args(ArgsError),              // an argument resolved at run time (§5)
    #[error("{what}: {need} over the budget of {have}")] Cost { what: &'static str, need: u64, have: u64 },
    #[error("cancelled")] Cancelled,
    #[error("timed out")] TimedOut,
    #[error("plugin {plugin}: {message}")] Plugin { plugin: String, message: String },
}
```

`OpError` carries the byte offset in the operation's input; the executor adds the
step position and branch path. No error text, `Debug` output or `tracing` field
ever contains an argument value of a `secret` spec.

**Byte formats** (parsing is strict; an error names the character index):
`hex` — pairs of hex digits, either case, optional whitespace or `:` between pairs;
`base64` — RFC 4648 standard or URL-safe alphabet, padding optional;
`utf8` — the text's bytes; `latin1` — one byte per character, a character above
U+00FF is an error; `escaped` — UTF-8 text where `\n \r \t \0 \\ \xNN` are escapes
and any other `\` is an error; `decimal` — integers 0–255 separated by spaces
and/or commas; `binary` — groups of exactly eight `0`/`1`, optional whitespace
between groups.

**Migration (T0), honestly.** `impl OpDef for OpSpec` calls the existing
`fn(&Value)` with `args.to_value()`, so no operation's logic changes. But adding
`help` and `secret` to `ArgSpec` edits every `ArgSpec` literal in the 23 modules,
and the new `ArgKind` variants break the exhaustive matches in `ArgSpec::check`,
`default_value`, `OpSpec::summarize` and `apprentice/tools.rs:1306`
(`describe_args`); T0 updates them all. `Args::parse` is today's `parse_args`
validation, so there is still one strict parser (`UNKNOWN_ARGUMENTS = Refuse`).

**Cost model.** There is no static "slow" flag. A built operation reports
`cost(input_len)` from its arguments, and the executor charges it against the
run's budgets **before** the call, so a crate KDF is never entered over budget.

| Operation | work | memory |
|---|---|---|
| default (`Cost::linear`) | `input_len / 64 + 1` | 0 (output is bounded by `cx.limit`) |
| `pbkdf2` | `iterations × ⌈key_len / hash_len⌉ × 2` | 0 |
| `bcrypt` | `2^cost × 1024` | 0 |
| `scrypt` | `N × r × p × 4` | `128 × N × r` |
| `argon2` | `memory_kib × passes × 16` | `memory_kib × 1024` |
| `xor-brute-force` | `256^key_len × sample_len / 64` | 0 |
| plugin operation | 0; charged in wall time against `plugin_time` (§3) | 0 |

Budgets belong to the `Profile` (§6), are per run, and cannot be raised by a
recipe or a caller:

| | `Workbench` | `Sample` | `Payload` |
|---|---|---|---|
| `work` (sum over the run) | 2^28 | 2^20 | 2^22 (100 steps each reading and writing 1 MiB, which a check could always do, is 3,277,000) |
| bytes held by blocks at once, all nesting levels | 192 MiB | 4 MiB | 4 MiB |
| `memory` (per call) | 256 MiB | 64 MiB | 8 MiB |
| `runs` (step executions, §5) | 1,000,000 | 100,000 | 10,000 |
| branches per fork/subsection | 10,000 | 1,000 | 256 |
| output per step, live branch bytes | 64 MiB | 1 MiB | the consumer's cap, ≤ 1 MiB |
| wall-clock deadline | yes | yes | **none** (bytes must not depend on timing) |
| `plugin_time` | 5 s | 0 | 0, or 250 ms by operator config |

Three checks, all before the work happens:
1. **Build**: an operation whose argument-only cost (`cost(0)`) exceeds the
   profile's `work` or `memory` is refused with a positioned error. So argon2 at
   64 MiB builds in the workbench and is refused in a check, with no flag involved.
2. **Fork / Subsection entry**: at most one piece more than the branch cap is ever
   looked for; then, before any branch runs, the executor checks that
   `n × Σ cost(0)` of the block's steps can be paid (a check: the calls are charged
   as they run).
   *10,000 branches × argon2 (256 MiB, 3 passes)*: one call is
   262,144 × 3 × 16 = 12,582,912 units; × 10,000 = 1.26 × 10^11 > 2^28, so the fork
   step fails with `Cost` and argon2 is never called. One such call fits; 21 fit;
   22 do not. Memory is a per-call ceiling because branches run one after another.
3. **Each call**: `cost(input.len())` is charged before it and the size of its
   output after it (growth is work); a jump loop pays again each pass. Every regex
   scan of a flow step (register, subsection, conditional jump) is charged by input
   length scaled by pattern length, and every build of a step from register
   references is charged. A budget or cap that is hit ends the run: `keep` / `drop`
   never swallow it.

Absolute argument caps stay at build as well (bcrypt cost ≤ 15, scrypt N ≤ 2^20,
argon2 passes ≤ 16 and lanes ≤ 8, PBKDF2 iterations ≤ 10,000,000, brute-force key
length ≤ 2). **One uncancellable call** (TX-T1R): the key derivations cannot be
interrupted once entered, so one call may declare at most
`ops::UNCANCELLABLE_WORK` = 2^25 units, refused at build with the parameter and
its maximum (bcrypt cost ≤ 15; scrypt N × r × p ≤ 2^23; Argon2 memory_kib × passes
≤ 2^21; PBKDF2 iterations ≤ 2^25 / (blocks × 4, 9 or 11 by hash)). Measured
2026-11-30 in release: a unit is ~50 ns for bcrypt, scrypt and weighted PBKDF2,
33–39 ns for Argon2, so a call stays under ~1.7 s (QA measured scrypt p = 255 at
8.0 s and bcrypt cost 16 at 3.7 s before). Debug builds match for bcrypt, scrypt
and Argon2 (their crates are optimised in the dev profile) and PBKDF2 is ~9×
slower there (its generic HMAC loop compiles with hexe-core). **Inline budget** (UI thread): the same executor with `work` 4,096,
`memory` 0, `runs` 256, input ≤ 16 KiB, output ≤ 64 KiB and no plugin operation;
a run that hits any of them stops at once with `RunStatus::OverInline` and is
re-sent off-thread, so a fork or loop that turns out large never runs inline.

Other hostile-input rules: every write goes through `Capped` (decompressors stream
into it); only the `regex` crate (linear time; program ≤ 1 MiB, pattern ≤ 4 KiB);
long loops call `cx.check()`; plugin calls are contained (§3).

**Determinism.** `ops` has no ambient randomness or clock. Random bytes are an
argument (`salt`, `iv`, `seed`) and "now" is an argument (`jwt-verify` `now`;
absent = expiry not checked). The form's *Random* button fills the argument once,
at edit time; the value is saved. A run is a pure function of (recipe, input).
*Differs from CyberChef*, which draws a salt per bake.

**Non-UTF-8.** Bytes in, bytes out. Line and delimiter operations split on bytes;
regex operations use `regex::bytes`. An operation that needs characters maps valid
UTF-8 runs and passes invalid bytes through, or fails with `NotUtf8`; the backlog
says which. Display (`\xNN`, Text/Hex) is a view. CyberChef's typed dishes do not
exist here: a number is decimal ASCII, and no operation emits HTML.

**Streaming/chunking.** The engine stays whole-buffer. The existing chunking is
internal to `TransformOp` and **survives unchanged**. No streaming trait is added.

---

## 3. Registry and search

```rust
pub struct OpRegistry { /* built-ins: per-group static slices; dynamic: RwLock<Vec<(String, Arc<dyn OpDef>)>> */ }
impl OpRegistry {
    pub fn builtin() -> &'static OpRegistry;
    pub fn lookup(&self, id: &str) -> Option<Arc<dyn OpDef>>;       // exact
    pub fn resolve(&self, written: &str) -> Option<Arc<dyn OpDef>>; // lenient spelling
    pub fn catalog(&self) -> Vec<CatalogEntry>;
}
pub trait OpLookup { fn op(&self, id: &str) -> Option<Arc<dyn OpDef>>; }
```

**Ids.** Existing: kebab-case, 23 ids on disk (recipes, built-in checks,
`CONFIG.md`, the example project, share strings). Spec §7 writes `url_encode`;
`apprentice::tools::canonical_op` already accepts `_`, space and case.
**Recommendation: kebab-case stays the written form; `resolve` applies that
normalisation for every reader; the writer emits kebab-case.** Nothing on disk
changes. Argument keys and choice values stay snake_case.

**New ids.** Codec pairs `<format>-encode` / `-decode` (CyberChef's "To Hex" is an
alias); digests by name; cipher pairs `<cipher>-encrypt` / `-decrypt`; the rest
`<verb>-<noun>` or the noun. Flow: `fork`, `merge`, `register`, `subsection`,
`label`, `jump`, `jump-if`, `return`, `comment`. Plugin operations:
`plugin.<plugin-id>.<name>` (the EG6 form).

**Categories.** `OpGroup` keeps Text, Encoding, Formats, Compression, Hashing and
gains Extract, Crypto, Date and time, Public key, Logic, Flow, Plugins.

**Search.** `OpRegistry::search(query)` is in core (built in T0): the palette's
matcher moved to `hexe_core::fuzzy` and the palette re-exports it, so there is one
matcher. Tiers: title, alias, id (all fuzzy), then the help line (the query as a
contiguous part, since a subsequence of a sentence matches almost anything);
within a tier by score, then catalog order. An empty query lists by group.
`resolve` also accepts an operation's other **names** (`To Base64`), so CyberChef
names read; search **keywords** (`sed`, `zlib`) never resolve. A definition added
to a registry is refused unless its id is in canonical spelling and neither the id
nor a name already resolves to something, so a built-in cannot be shadowed.

**Plugin seam.** One new surface, shaped like matchers:

```rust
impl PluginRegistry { pub fn register_operation(&self, plugin_id: &str, def: Arc<dyn OpDef>) -> Registration; }
impl Registrar<'_>  { pub fn operation(&self, def: Arc<dyn OpDef>) -> Result<(), PluginError>; }
// Surface::Operation; ApiVersion 1.1 -> 1.2 (additive).
```

- *Native*: implements `OpDef`/`Operation`. *Rhai*: `fn operations()` returns maps
  (`id`, `title`, `group`, `help`, `args`); `fn run_operation(id, input, args)`
  takes and returns a blob; the bridge wraps it.
- The id is forced under `plugin.<plugin-id>.`; a clash is a `PluginError`.
- Arguments reach a plugin only after `Args::parse` against its declared specs.
- **Containment**: `build` and `run` go through `contain::contained`; a panic is
  `OpError::Plugin`, a `PluginFault`, and the plugin is disabled.
- **Budgets**: each call under the Rhai `Budget` (500,000 operations, 250 ms);
  native and Rhai calls are both charged in wall time against the run's
  `plugin_time`; over it is `OpError::Cost`.
- **Liveness**: the registry wraps every built plugin operation with a token
  owned by its `Registration`. Unload or disable clears the token; a cached
  `BuiltRecipe` (checks keep `Arc<BuiltRecipe>`) then fails that step with
  `OpError::Plugin { message: "plugin unloaded" }` and never calls into the plugin.
- **Payload contexts**: the `OpLookup` the engine hands to a `Payload` build
  contains no plugin operations unless the operator set
  `[transmutations] plugin_ops_in_payloads = true` in `config.toml`. It is never a
  key in a recipe, check or Cast.

**As built (T10, 2026-11-30).** The key is `[transmutations]
plugin_ops_outside_workbench` (it covers `Sample` too) and is read through
`OpLookup::plugins_outside_workbench`, which only the engine's live registry
answers; `Profile::budgets_for` turns plugins on with 250 ms. The engine's
registry is `OpRegistry::live()` owned by `PluginRegistry::operations()` and
installed as `OpRegistry::installed()` for the consumers not handed one. A
plugin's definition id is its name (`rot-n`), filed as
`plugin.<plugin-id>.<name>`. A Rhai script error is that step's
`OpError::Plugin`, not a fault; only a panic disables the plugin. A recipe
naming an unloaded plugin operation loads (`RecipeError::PluginNotLoaded` at
build). Details: `docs/EXTENSIONS.md` "Transmutation operations",
`docs/design/decisions.md` (TX-T10).

---

## 4. Recipe format

`[[steps]]` is extended, not replaced. `op` and `enabled` stay the only reserved
step keys; **flow control and comments are operations**, so the grammar,
`op_from_toml_table`, the scanner's inline `[[check.recipe.steps]]` and
`deny_unknown_fields` are untouched. Caps stay (1 MiB, 100 steps).

```toml
id = "session-cookie-forge"
description = "Per line: keep the user id, sign the rest"
[[steps]]
op = "comment"
text = "input: one `uid:payload` per line"
[[steps]]
op = "register"                 # captures -> $R0, $R1 ...
pattern = "^(\\w+):"
multiline = true
[[steps]]
op = "fork"
split = "\\n"                   # Bytes, default format `escaped`: the two characters \n = LF
join = { hex = "0d0a" }         # Bytes: a one-key table names the format
on_error = "stop"               # "stop" | "keep" | "drop"
[[steps]]
op = "subsection"
pattern = ":(.*)$"              # group 1 if it took part, else the whole match
global = true
[[steps]]
op = "hmac"
hash = "sha256"                 # Choice
key = { secret = "hmac key" }   # a withheld secret: fill before running
[[steps]]
op = "merge"
all = false                     # closes the subsection only (default true: every open block)
[[steps]]
op = "label"
name = "again"
[[steps]]
op = "base64-encode"
alphabet = "url_safe"
enabled = false                 # a disabled step
[[steps]]
op = "jump-if"                  # `jump` is the same without `pattern` / `invert`
pattern = "^.{0,31}$"
label = "again"
max_jumps = 10                  # Int
[[steps]]
op = "count-occurrences"
search = { regex = "a+" }       # Toggle: a one-key table names the option
[[steps]]
op = "return"                   # ends this branch
[[steps]]
op = "merge"                    # closes the fork
```

- **Typed arguments.** Text, Choice → string; Bool → boolean; Int → integer; Bytes
  and Toggle → a one-key inline table, or a plain string in the default
  format/option. The writer emits `ArgValue::Bytes.source` verbatim under its
  format, so `{ hex = "DE AD" }` round-trips byte for byte. `to_toml` learns inline
  tables (today `json_to_toml` drops objects).
- **Secrets.** Arguments whose spec has `secret = true` (HMAC, AES, DES, Blowfish,
  RC4 and JWT keys; PBKDF2 passphrase):
  - shown as `••••` in recipe rows, summaries and Apprentice cards; the Apprentice
    digest and recipe card replace the value before they are built, with
    `hexe_core::redact`'s mask form;
  - **share strings and exports strip them by default**: the value is written as
    `key = { secret = "<label>" }`, which reads back as `ArgValue::Placeholder`.
    A recipe with a placeholder loads, shows `fill in` on the row, and does not
    build (`ArgsError::SecretMissing`). "Include secrets" is an explicit, confirmed
    choice at export;
  - a v1 reader **fails loudly**: every secret argument belongs to an operation
    v1 does not have, so it stops at `step N: unknown operation "hmac"` before it
    reaches the placeholder. No v1 operation gains a secret argument;
  - **library files** (recommendation; a user decision, §11 q15): the value is
    stored in the file (0600, folder 0700, as today), and the row and the Open
    picker show a `key in file` mark.
- **Secrets, as built (T2).** `recipe::Secrets::{Strip, Include}`; `share::encode_recipe`
  and `recipe::export` strip, `recipe::save` (the library) stores; `Recipe::without_secrets`,
  `has_secrets`, `missing_secrets`; an operation the registry does not know has every
  argument withheld; the `*_with` forms take the engine's registry.
- **Disabled flow steps.** A disabled `merge` is ignored (CyberChef, verified); a
  disabled `fork`/`subsection` opens no block but still pairs with its `merge`
  (CyberChef counts it too); a disabled `label` is not a target.
- **Backward compatibility.** Every existing recipe file, inline check recipe and
  share string parses to the same `Recipe` and builds the same operations, pinned
  by a test over the current fixtures.
- **Share string stays `hexe:transmutation:v1:`** (recommendation). `v1` versions
  the framing and the step grammar; neither changes. A new operation read by an
  older HEXE is refused with the existing positioned `unknown operation`, as
  `sha3` would be; a `v2` prefix would only make old-compatible recipes unreadable.
- **Unknown keys stay refused** at every level.

---

## 5. Executor

`recipe::run` becomes one executor for every consumer (§6). A recipe without flow
steps gives today's `RunOutput`.

### 5.1 CyberChef's behaviour, pinned

Read on 2026-11-30 from `gchq/CyberChef` `master` (Apache-2.0):
`src/core/Recipe.mjs`, `src/core/lib/FlowControl.mjs`,
`src/core/operations/{Fork,Merge,Register,Subsection,Jump,ConditionalJump,Label,Comment,Return}.mjs`
and `tests/operations/tests/{Fork,Register,Subsection,ConditionalJump,Jump}.mjs`.
All rows are **verified from source**; behaviour is restated, no code is copied.

| # | Point | CyberChef | HEXE | Why, if different |
|---|---|---|---|---|
| 1 | Where a Fork/Subsection body ends | At the first enabled Merge with *Merge All* on (its default), whatever the nesting; a Merge with it off closes only the innermost open Fork/Subsection; else the end of the recipe | Same; `merge` `all` defaults to `true` | — |
| 2 | Disabled Merge | Ignored; the body runs on to the next enabled Merge | Same | — |
| 3 | Disabled Fork/Subsection | Still counted when pairing Merges | Same | — |
| 4 | Fork split / join | Literal delimiter; outputs joined between branches, no trailing delimiter | Same, on bytes | — |
| 5 | Fork on empty input | No branches; the body then runs once on the empty data as ordinary steps | One empty branch | Same output without the fall-through |
| 6 | Operation error inside a branch | An *expected* operation error replaces that branch's data with the **error message** and ends the branch; other branches go on, whatever *Ignore errors* says. Then the steps after the failing one run again on the **joined** output (the resume position comes from the last branch) | `on_error = "stop"` (default): the run fails at that step with the branch path. Error text never enters the data; body steps never run on the joined output | The output may become a payload or be written back into a request |
| 7 | Fork default on error | *Ignore errors* off: an *unexpected* exception aborts the bake; on: the branch keeps the bytes it had and is ended | `stop` is the default; `keep` = the bytes the branch held; `drop` = branch omitted | HEXE has one error class; `keep` is the nearest to *Ignore errors* |
| 8 | Registers across branches | Substituted arguments are reset for every branch, and the register count a branch starts with is the parent's: a register set in a branch is seen by that branch only, not by later branches or by steps after the Merge. Registers set before the Fork are seen in every branch | Same | — |
| 9 | What Register substitutes | When it runs, it rewrites `$R<n>` textually, once, in the string and toggle-string arguments of every **later, enabled step by position** in the same list, flow steps and later Registers included | Same positions and the same textual rule, but resolved from a register table each time a step executes | A loop that re-runs a `register` then updates the values (CyberChef keeps the first, since the tokens are gone) |
| 10 | Steps above a Register reached by a backward jump | Never substituted (only later positions are) | Same: interpolation is by position, never by execution order | — |
| 11 | No match | Nothing happens; `$R<n>` stays in the arguments as literal text | `if_unmatched = "fail"` (default: step failure) or `"leave"` (CyberChef). A reference to a register whose step never ran (it was jumped over) is a run error either way | A literal `$R0` silently sent as a payload is a wrong test |
| 12 | Unmatched optional group | The text `undefined` is inserted | An empty register | A JavaScript artefact |
| 13 | Token and escaping | `$R` + 1–2 digits. Preceded by an odd number of `\`: one `\` is removed and the token stays literal; an even number: the backslashes stay as they are and the value follows. A number that names no register of *this* Register step is left as written | Same token and escape rule. A number that names no register in scope is a **build error** | Numbering is static in HEXE (below), so a typo is caught instead of sent |
| 14 | Register defaults | Pattern `([\s\S]*)`, case-insensitive **on** | Same defaults | — |
| 15 | Subsection section | Group 1 when the pattern has a group, located by searching its text inside the match; else the whole match. Case sensitive and global on by default | Group 1 when it took part in the match, by its real byte offsets; else the whole match | The text search picks the wrong place when the text occurs earlier in the match |
| 16 | Subsection, no match / empty | No match: the body is skipped, data unchanged. Empty input or empty pattern: Subsection does nothing and the body runs on the whole data | No match or empty input: body skipped. Empty pattern: build error | The fall-through is a surprise |
| 17 | Subsection, zero-length matches | The match loop does not advance | `regex` iterates safely; a zero-length section runs the body on empty bytes | Termination |
| 18 | Jump counter | **One counter per (sub-)recipe execution**, shared by every Jump and Conditional Jump, compared with each step's own maximum (default 10). At the limit the step falls through and the counter is reset to 0; a Conditional Jump whose test fails also resets it. Two backward jumps can therefore loop for ever | Same shared counter, same resets, same default. The `runs` budget ends any loop | Termination (§2) |
| 19 | Jump target | The first Label with that name in the current list (the Fork body when inside one), disabled or not; an unknown or empty name falls through silently. After the jump, execution continues after the Label | The first enabled `label` of that name in the same block; an unknown name is a build error; an empty name falls through | Typos are caught; a disabled step has no effect anywhere else |
| 20 | Conditional Jump test | JavaScript regex search on the data as text; empty pattern never jumps | `regex::bytes` search; empty pattern never jumps | Dialect (§11 q9) |
| 21 | Return | Ends the current (sub-)recipe: inside a Fork/Subsection body it ends that branch only; at top level it ends the recipe | Same (`op = "return"`) | — |
| 22 | Merge, Label, Comment at run time | No effect | Same | — |

### 5.2 Model

**Build: flat steps → a block tree**, by rules 1–3: `fork`/`subsection` open a
block; `merge` with `all = false` closes the innermost, with `all = true` every
open block; the end of the recipe closes the rest. A `merge` with nothing open is a
no-op marked `!`. Nesting over 8 is a build error. Comments and disabled steps are
not in the tree (still validated).

**State.**

```rust
struct Frame<'r> { data: Vec<u8>, registers: Registers<'r>, ip: usize, jumps: u32 }
struct Budgets { work: u64, runs: u32, plugin_time: Duration, live_bytes: usize }  // one per run
```

`run_block` loops `ip` over a block's nodes and recurses into child blocks.
**One `run` = one execution of one step in one branch**, comments excluded; a
`fork` step counts once plus its body's steps per branch. The workbench's
1,000,000 covers the largest legitimate shape (100 steps × 10,000 branches).

**Fork.** Splits on `split` (empty is a build error) into at most the profile's
branch count; charges the block's cost for all branches first (§2); runs the block
on each piece in its own frame; joins with `join`. Live branch bytes count against
the output cap. `on_error` as rows 6–7; with `keep`/`drop` the fork row shows
`k of n failed`.

**Subsection.** Rows 15–17. Sections are non-overlapping byte ranges, left to
right; each result replaces its range; the rest is copied. Same branch cap, cost
pre-charge and `on_error` as Fork.

**Registers.** Values are bytes (≤ 64 KiB each, ≤ 100 registers). Numbering is
**static**: a `register` step with *g* capture groups owns the next *g* numbers
after those of the register steps above it in its block and the enclosing blocks.
So the build knows which later arguments contain a live `$R<n>`; those steps are
built at each execution (`checked when run` on the row; an argument error is then
`OpError::Args`). Interpolation is textual, on the argument **as written** — Text,
Toggle values and the `source` of Bytes arguments in any format — and the format
is decoded afterwards (as CyberChef). The register must be valid UTF-8 to enter
text, else the step fails. Never interpolated: Choice, Int, Bool, a `register` step's
own arguments (its numbering is static) and the names in `label` / `jump` /
`jump-if`; every other flow argument is (a fork's delimiters, a subsection's or
conditional jump's pattern), and such a step is likewise built when it runs. A step
with no `register` step above it in the recipe is never scanned; below one, an
unescaped reference to a register that is not in scope there is a build error.

Worked examples (each becomes a T1 test):

| Case | Recipe fragment | Result |
|---|---|---|
| Hex key from the input | `register` `pattern = "^(.{32})"` on `0011…ff<rest>`; later `key = { hex = "$R0" }` | the source becomes the 32 hex digits, then decodes to 16 bytes |
| Unmatched optional group | `pattern = "(a)|(b)"` on `b` | `$R0` = empty, `$R1` = `b` (CyberChef: `$R0` = `undefined`) |
| Jump back above the register | `label L` · `find-replace` `replace = "$R0"` · `register` · `jump L` | the `find-replace` is above the `register`: `$R0` is not a register reference there, on any pass; Find & replace reads it by its own rules (regex mode: the existing `lone $ at 0` build error; plain mode: the literal text) |
| Loop re-running a register | `label L` · `register "(.)"` · `find-replace find="^." replace="[$R0]"` · `jump L` | each pass captures again and the replace uses the new value (CyberChef: the first value on every pass) |
| `$R0` vs Find & replace groups | `replace = "$1-$R0"`, R0 = `x` | interpolated first to `$1-x`, then parsed by Find & replace. Without a register in scope `$R0` is Find & replace's own existing `lone $` build error, so no valid recipe today changes meaning |
| Unset register | two registers in scope, argument `"$R5"` | build error `$R5: no register 5 here (2 set)`; write `\$R5` for the literal |
| Escape, TOML basic string | `replace = "\\$R0"` (TOML → `\$R0`) | one backslash, odd: the literal text `$R0` |
| Escape, TOML literal string | `replace = '\\$R0'` (TOML → `\\$R0`) | two backslashes, even: both stay, followed by the value |
| Escaped format | `split = "$R0"`, R0 = the two characters `\t` | substituted, then `escaped` decodes it to a TAB |

**Jumps.** Rows 18–20. `max_jumps` default 10, at most 10,000. **Termination**:
every step execution spends a `run` and its `work`; the run ends with `Cost` when
either is gone, or on the deadline or cancel.

**Reports.**

```rust
pub struct StepReport { pub title: Arc<str>, pub state: StepState,   // title was &'static str: plugin titles are owned
                        pub runs: u32, pub branches: Option<BranchStats> }
pub struct BranchStats { pub total: u32, pub failed: u32, pub first_failed: Option<u32> }
// RunStatus::Failed { position, title: Arc<str>, branch: Vec<u32>, error }
// StepState::Ran { len } = bytes out, summed over every execution in the run
// (branches and loop passes; built so in T1: one rule, no "last pass" bookkeeping).
// StepState::Note = a comment or a merge (never executed).
// On failure RunOutput.output = the bytes held before the failing top-level step.
```

A row shows `×120` when it ran per branch. **Intermediates** are not stored. The
per-step preview keeps `stop_after = k`, defined as *the recipe truncated after
step k* (open blocks close at the end), so a step inside a fork previews the
joined result of every branch up to it; a jump to a label beyond k falls through.
`RunLimits::focus: Vec<u32>` (empty = all) previews one branch (the "branch 3 of 120" stepper):
one branch number per block **that holds step k** (still open there), outermost first; a
block closed before k runs every branch. Each `StepReport::block_runs` of a fork/subsection
lists its runs (the path of enclosing branches and the branch count, ≤ 4,096 kept), so the
stepper can number every inner branch of every outer one (TX-REV).

**Threading.** Inline within the inline budget (§2; `BuiltRecipe::run_inline`, which
returns `None` instead of a `RunStatus::OverInline`); otherwise debounced (120 ms)
through a new `EngineHandle::recipe_run` (T8) to the blocking pool, answered by an
`EngineNotice` tagged with the request id; one run in flight, latest wins, the
superseded run is cancelled. Rendering reads the last `RunOutput`.

**Incremental re-run (built with the workbench, T8; the executor has no
checkpoints yet).** Checkpoints `(data, registers)` after each top-level node,
LRU within 64 MiB, keyed by the fingerprint of the enabled non-comment steps
before it and the input generation. An edit to step k restarts before the
top-level node containing k; a comment or a disabled step re-runs nothing.
Checkpoints stop at the first top-level `label`.

---

## 6. Consumers: one execution path

**`Profile` is enforced by construction.**

```rust
pub enum Profile { Workbench, Sample, Payload }       // budgets in §2; no Default impl
impl Recipe {
    /// The only way to get a runnable recipe. `build()` without arguments is removed.
    pub fn build(&self, ops: &dyn OpLookup, profile: Profile) -> Result<BuiltRecipe, RecipeErrors>;
}
impl BuiltRecipe {
    pub fn profile(&self) -> Profile;
    /// `limits` can lower the profile's budgets, never raise them.
    pub fn run(&self, input: &[u8], limits: &RunLimits) -> RunOutput;
    /// For payload consumers: the bytes, or the failure. Never a half-transformed buffer.
    pub fn apply(&self, input: &[u8]) -> Result<Vec<u8>, RunFailure>;
}
```

`Payload` additionally refuses `label`/`jump`/`jump-if` at build: a loop makes
cost depend on data and no encoder needs one. Fork, Merge, Register, Subsection,
Return and Comment are allowed (bounded by the input). Expensive operations are
refused by their cost, plugin operations by the lookup (§3).

**The argument-less `build()` is gone since T0, with every caller switched in the
same commit**, so nothing can reach a payload context unprofiled between milestones:
`scanner/check.rs:802` and `:958` → `Payload`; `apprentice/handoff.rs:1871`
(sample run) → `Sample`; `Recipe::validate`/`from_toml` check with `Workbench`
and return no runnable object; `scanner/task.rs` (a stored rerun recipe) →
`Payload`. Until the operator opt-in exists (T10), `Sample` and `Payload` refuse a
plugin operation at build as well as by lookup. Canary and Ritual run `Transform`s today and never
call the recipe runner; when they gain recipes (T9) `build(_, Profile::Payload)`
is the only entry there is. T1 also fixes `Check::transform`, which today sends
the bytes the failing step received: it uses `apply`, and a failed payload is
skipped and counted.

| Consumer | Profile | Change |
|---|---|---|
| Scanner check `recipe`, rerun form | Payload | T1 (above) |
| Insertion-mode dropdown ("recipe suffix", deferred in M6) | Payload | T9: a `with recipe ▸` row via `Check::with_recipe` |
| Ritual payload processing | Payload | T9: `ProcessingRule::Recipe(Arc<BuiltRecipe>)` (the enum is `non_exhaustive`) |
| Quick Cast / Cast | Payload | T9: optional `recipe = "<name>"` in `[cast]`; `encode` unchanged |
| Canary `MatchForm` | Payload | T9: a form may name a saved recipe; variants computed once per form |
| Apprentice `cook_recipe`, recipe card | Sample | T1; `describe_args` learns the new kinds; catalog offered by group; secrets masked |
| Selection → workbench (`transmuter.send_to`, Space ▸ Act `transmute…`) | Workbench | T9: opens the recipe view preloaded |
| Cast Settings `Transmute…` | Workbench | T9: the picker also lists saved recipes; write-back rules unchanged |
| Transmuter panel stack | Workbench | T9: each step runs as a one-operation recipe (`Recipe::from_chain`); `Chain::apply` becomes a wrapper |

`Chain` stays the serialised subset it is on disk (`canary.toml`, Cast `encode`).

---

## 7. Dependencies

Facts from `Cargo.lock` and `cargo info`, 2026-11-30. MSRV 1.88. None is added by
this note; **new ones go to the `dep-vetter` agent** (`.claude/agents/dep-vetter.md`).

| Crate | Version | Licence | MSRV | Rust / C | In tree | Recommendation |
|---|---|---|---|---|---|---|
| `base64` | 0.22.1 | MIT OR Apache-2.0 | — | Rust | direct | keep |
| `hex`, `base32`, `data-encoding`, `percent-encoding` | — | — | — | Rust | some transitive | **not used**: hand-rolled in `transmuter`, one codec |
| `bs58` | 0.5.1 | MIT/Apache-2.0 | not declared | Rust | new | use, no default features + `alloc` |
| Base85 (`base85` is MPL-2.0; `ascii85`, `z85` one alphabet each) | | | | | | **hand-roll** (an encoding, ~100 lines) |
| `quoted_printable` | 0.5.2 | 0BSD | not declared | Rust, no deps | new | use |
| `idna` | 1.1.0 | MIT OR Apache-2.0 | 1.57 | Rust | transitive | **not used** (as a direct dependency it adds 24 ICU crates): punycode is hand-rolled from RFC 3492 |
| `encoding_rs` | 0.8.44 | (Apache-2.0 OR MIT) AND BSD-3-Clause | 1.88 | Rust | direct | Tier 3 charset operations |
| `regex`, `regex-syntax` | 1.13.1, 0.8.11 | MIT OR Apache-2.0 | — | Rust | direct | use; no `fancy-regex` |
| `md-5`, `sha1`, `sha2` | 0.11.0, 0.11.0, 0.11.1 | MIT OR Apache-2.0 | 1.85 | Rust | direct (`digest` 0.11) | keep |
| `sha3` (SHA-3, Keccak) | 0.12.0 | MIT OR Apache-2.0 | 1.85 | Rust | new | use |
| `ripemd` | 0.2.0 | MIT OR Apache-2.0 | 1.85 | Rust | new | use |
| `md4` | 0.11.0 | MIT OR Apache-2.0 | 1.85 | Rust | new | Tier 3 |
| `hmac` | 0.13.0 | MIT OR Apache-2.0 | 1.85 | Rust | 0.12.1 transitive | use 0.13 (a second `hmac` line) |
| `pbkdf2` | 0.13.0 | MIT OR Apache-2.0 | 1.85 | Rust | new | use, no default features |
| `crc32fast` | 1.5.3 | MIT OR Apache-2.0 | 1.63 | Rust | transitive | direct dep |
| `bcrypt` | 0.19.3 | MIT | not declared | Rust | new; pulls `blowfish` 0.10 → **`cipher` 0.5, a second `cipher` line already in Tier 1**, and `base64` 0.23 | use, no default features |
| `scrypt` | 0.12.0 | MIT OR Apache-2.0 | 1.85 | Rust | new; pulls `salsa20` | use, no default features |
| `argon2` | 0.6.0 | MIT OR Apache-2.0 | 1.85 | Rust | new; pulls `blake2` | use, no default features |
| `aes` | 0.8.4 | MIT OR Apache-2.0 | 1.56 | Rust | direct, pinned (0.9.4 needs 1.89) | keep; AES modes stay on `cipher` 0.4 |
| `cbc` | 0.1.2 | MIT OR Apache-2.0 | 1.56 | Rust | transitive | direct dep |
| `ctr` | 0.9.2 | MIT OR Apache-2.0 | 1.56 | Rust | new | use (0.10 is `cipher` 0.5) |
| `aes-gcm` | 0.10.3 | Apache-2.0 OR MIT | 1.56 | Rust | new; pulls `aead`, `ghash` | use; `ring::aead` is the no-new-crate fallback (96-bit IV, no AES-192) |
| `des`, `blowfish`, `rc4` | =0.8.1, =0.9.1, =0.1.0 | MIT OR Apache-2.0 | ≤ 1.85 | Rust | added (TX-T2P), `cipher` 0.4 | Tier 2, with `cbc` 0.1.2 / `ctr` 0.9.2 (0.9/0.10/0.2 are `cipher` 0.5) |
| `rc2` | 0.9.0 | | | | new | not needed: skip |
| `flate2` | 1.1.10 (`rust_backend`) | MIT OR Apache-2.0 | — | Rust | direct | gzip/zlib/deflate both ways |
| `bzip2` | 0.6.1 | MIT OR Apache-2.0 | 1.82 | default backend `libbz2-rs-sys` 0.2.7: a Rust port with much `unsafe` (licence `bzip2-1.0.6`); `bzip2-sys` feature is C | new | **rejected**: a large `unsafe` port parsing hostile input breaks the brotli/ruzstd precedent |
| `bzip2-rs` | 0.1.2 | MIT/Apache-2.0 | not declared | Rust, decode only (safety to be confirmed by dep-vetter) | new | **use for `bzip2-decode`; `bzip2-encode` skipped**. If the vet fails, both are skipped (user decision, §11 q4) |
| `xz2` | 0.1.7 | MIT/Apache-2.0 | — | **C** | new | **rejected**; use `lzma-rust2` 0.26.0 (Apache-2.0, MSRV 1.85, Rust, encode + decode, LZMA/LZMA2/XZ) |
| `lz4_flex` | 0.14.2 | MIT | 1.81 | Rust | new; `frame` pulls `twox-hash` | use |
| `jsonwebtoken` | 12.0.0 | MIT | 1.88 | backends `aws_lc_rs` (banned) or `rust_crypto` (`ed25519-dalek`, `p256`, `p384`, `rsa`, `hmac`, `sha2`); none on `ring` | new | **rejected**; `transmuter::jwt` + `ring` cover HS/RS/PS/ES/EdDSA with no new crate, and allow `alg: none` and bad tokens |
| `ring` | 0.17.14 | Apache-2.0 AND ISC | 1.66 | Rust with C and assembly; the project's one accepted exception (TLS, CA) | direct | JWT signatures; no new exposure |
| `rsa` | 0.9.10 | MIT OR Apache-2.0 | 1.65 | Rust | direct | RSA keys `ring` refuses, if wanted |
| `chrono` | 0.4.45 | MIT OR Apache-2.0 | 1.62 | Rust | new | **not used**: `time` 0.3.55 is direct. Lost: strftime strings, named zones |
| `x509-parser`, `der-parser`, `pem` | 0.18.1, 10.0.0, 4 | MIT OR Apache-2.0 | ≤ 1.67 | Rust | direct / transitive / direct | use |
| `quick-xml` | 0.37 | MIT | — | Rust | direct | XML beautify/minify |
| `sqlformat` | 0.5.0 | MIT OR Apache-2.0 | 1.84 | Rust; pulls `winnow` | new | Tier 2, vet; else SQL is skipped |
| Diff | | | | | `compare::myers` (own) | reuse |

**Breaks precedent as suggested:** `xz2`, `jsonwebtoken`, `bzip2`.
**To vet (18):** `bs58`, `quoted_printable`, `sha3`, `ripemd`, `md4`, `hmac` 0.13,
`pbkdf2`, `bcrypt`, `scrypt`, `argon2`, `ctr`, `aes-gcm`, `des`, `blowfish`, `rc4`,
`lz4_flex`, `lzma-rust2`, `bzip2-rs`; plus `sqlformat` if wanted.

---

## 8. Operation backlog

State: **E** exists as an operation; **T** exists in `transmuter` only; **N** new.
"own" = written here (encodings and text only; no hand-rolled cryptography or
compression). Parity notes are what a test pins (sources in §10).

| Ids | Group | Tier | State | Crate | Parity notes / quirks |
|---|---|---|---|---|---|
| `base64-encode`, `base64-decode` | Encoding | 1 | E, E | base64 | CyberChef decode drops non-alphabet characters by default: add `strict` (q12) |
| `base32-encode`, `base32-decode` | Encoding | 1 | E, E | own | |
| `base58-encode`, `base58-decode` | Encoding | 1 | N, N | bs58 | alphabets Bitcoin, Ripple |
| `base85-encode`, `base85-decode` | Encoding | 1 | N, N | own | Standard, Z85, IPv6; `z` group; optional `<~ ~>` |
| `hex-encode`, `hex-decode` | Encoding | 1 | E, E | own | CyberChef "To Hex" is space-delimited by default: add `delimiter`, `bytes_per_line`; decode gains `Auto` (q12) |
| `charcode-encode`, `charcode-decode` | Encoding | 1 | N, N | own | delimiter, base 16; invalid UTF-8 is `NotUtf8` |
| `decimal-`, `binary-`, `octal-` `encode` / `decode` | Encoding | 1 | N ×6 | own | delimiter; decimal `signed` |
| `url-encode`, `url-decode` | Encoding | 1 | E, E | own | CyberChef has two levels, HEXE three modes; mapping tested |
| `html-encode`, `html-decode` | Encoding | 1 | E, E | own | named-entity choice pinned |
| `quoted-printable-encode`, `-decode` | Encoding | 1 | N, N | quoted_printable | soft breaks at 76 |
| `punycode-encode`, `punycode-decode` | Encoding | 1 | N, N | own (RFC 3492; `idna` was rejected at the vet: +24 ICU crates) | `idn` flag |
| `hexdump-encode`, `hexdump-decode` | Encoding | 1 | T, N | own | existing `hex-dump` layout pinned first |
| `ip-format` | Encoding | 1 | N | own | dotted decimal / decimal / octal / hex |
| `defang-ip`, `fang-ip`, `defang-url`, `fang-url` | Encoding | 1 | N ×4 | own | `fang-ip` has no CyberChef counterpart |
| `unicode-escape`, `unicode-unescape` | Encoding | — | E, E | own | exist; outside the tiers |
| `find-replace` | Text | 1 | E | regex | RE2 dialect |
| `filter`, `sort`, `unique`, `reverse`, `head`, `tail`, `split` | Text | 1 | N ×7 | own, regex | sort orders: alphabetical (both cases), IP, numeric, hex, length; head/tail negative n. *Differs:* `unique` with `display_count` keeps input order (CyberChef lists integer-like items first, a JavaScript object-key quirk; said in the description) |
| `remove-whitespace`, `remove-null-bytes`, `pad-lines` | Text | 1 | N ×3 | own | |
| `upper-case`, `lower-case` | Text | 1 | E, E | own | |
| `count-occurrences` | Text | 1 | N | regex | Toggle search; decimal ASCII out |
| `diff` | Text | 1 | N | compare::myers | samples split on a blank line; by character or word the changes are written inline as `[-removed-]{+added+}`, by line each line is prefixed `-`, `+` or a space (CyberChef: coloured HTML); fails rather than give a coarse result |
| `md5`, `sha1`, `sha256`, `sha512` | Hashing | 1 | E ×4 | md-5, sha1, sha2 | lower-case hex text out |
| `sha224`, `sha384`, `sha3`, `keccak`, `ripemd` | Hashing | 1 | N ×5 | sha2, sha3, ripemd | `size` argument on the last three |
| `hmac` | Hashing | 1 | N | hmac | `hash` choice; **secret** key. *Differs:* default hash SHA-256 (CyberChef MD5, a poor default for a MAC; said in the help) |
| `crc32` | Hashing | 1 | N | crc32fast | 8 hex digits |
| `bcrypt`, `scrypt`, `argon2` | Hashing | 1 | N ×3 | bcrypt, scrypt, argon2 | **explicit `salt`**; cost from arguments (§2); CyberChef defaults for rounds/N/r/p/memory |
| `regex` | Extract | 1 | N | regex | list matches / groups; no "highlight" (HTML). `unicode` off by default as in CyberChef (`\w` ASCII). *Differs:* with it off `.` is one byte, CyberChef one UTF-16 unit (said in the description) |
| `strings` | Extract | 1 | N | own | single byte, 16-bit LE/BE; minimum 4 |
| `extract-ips`, `-emails`, `-urls`, `-domains`, `-hashes` | Extract | 1 | N ×5 | regex | sort, unique, total; domains pattern-only |
| `xor`, `xor-brute-force` | Crypto | 1 | N, N | own | schemes; null preserving; brute force key length 1–2, crib |
| `rot13`, `rot47` | Crypto | 1 | N, N | own | |
| `aes-encrypt`, `aes-decrypt` | Crypto | 1 | N, N | aes, cbc, ctr, aes-gcm | CBC, CTR, GCM; **secret** key, **explicit `iv`**; raw or hex; GCM tag appended / an argument (CyberChef prints `Tag:` text) |
| `jwt-decode` | Crypto | 1 | T | transmuter::jwt | payload JSON; `part` |
| `jwt-verify`, `jwt-sign` | Crypto | 1 | N, N | ring (rsa) | **secret** key; `none`; `now` argument; bad signature is `Refused` |
| `pbkdf2` | Crypto | 1 | N | pbkdf2 | **secret** passphrase; hex out |
| `fork`, `merge`, `register`, `subsection`, `label`, `jump`, `jump-if`, `return`, `comment` | Flow | 1 | N ×9 | — | §5 |
| `gzip-decode`, `deflate-decode` | Compression | 2 | E, E | flate2 | unchanged, and so is the name `Zlib Inflate` (TX-T2R); the strict zlib-only `zlib-decode` is `Zlib Inflate (strict)` |
| `gzip-encode`, `zlib-encode`, `zlib-decode`, `deflate-encode` | Compression | 2 | **done** ×4 | flate2 | own RFC 1952 header (mtime argument, default 0; XFL 0, OS 255; name/comment; FHCRC); `level` dynamic or none (*no fixed Huffman*: flate2 cannot write it); `zlib-decode` `start_index`, `verify` |
| `bzip2-decode` | Compression | 2 | **done** | bzip2-rs | inside `contain::contained`; `bzip2-encode` **skipped**, no acceptable crate |
| `lzma-encode`, `lzma-decode`, `lz4-encode`, `lz4-decode` | Compression | 2 | **done** ×4 | lzma-rust2, lz4_flex | `format` lzma / xz (no separate xz ids); LZMA decode limited to the call's memory budget (a payload refuses an `lzma -6` stream, a sample an `xz -9` one); LZ4 frame, CyberChef's linked 4 MiB layout byte-identical; LZ4 decode declares 16 MiB, so a payload call refuses it (TX-INT2) |
| `des-`, `triple-des-`, `blowfish-` `encrypt` / `decrypt`; `rc4` | Crypto | 2 | **done** ×7 | des, blowfish, rc4, cbc, ctr | **secret**, required keys and IVs; CBC, CTR (whole-block 64-bit counter: *differs* from CyberChef/forge only where the low 32 bits wrap), ECB, no-padding variants; **no CFB/OFB**; RC4 key 1–256 bytes, CyberChef's RC4 Drop is `drop` in bytes (its default 192 words = 768); vectors confirmed against FIPS 81, SP 800-17, SP 800-67r1, Eric Young's Blowfish set, RFC 6229 |
| `vigenere-`, `affine-`, `rail-fence-`, `a1z26-`, `bacon-` `encode` / `decode`; `atbash` | Crypto | 2 | **done** ×11 | own (classical) | non-letters pass through; ASCII letters only (CyberChef's JS case mapping also catches a few non-ASCII ones); Rail Fence refuses invalid UTF-8; A1Z26 decode takes whole decimals only; Bacon without CyberChef's `replace(undefined)` quirk |
| `unix-to-datetime`, `datetime-to-unix`, `translate-datetime`, `filetime-to-unix`, `unix-to-filetime` | Date and time | 2 | **done** ×5 | time | UTC and fixed `±hh:mm` offsets only (named zones and *Treat as UTC* become an offset); a fixed layout list, no Moment/strftime strings; years −9999..9999; exact decimals, no floats; strict parsing (a bad date is an error, not `Invalid format.`) |
| `x509-parse`, `asn1-parse`, `pem-to-hex`, `hex-to-pem` | Public key | 2 | **done** ×4 | x509-parser, der-parser, pem | report layout is HEXE's own; input ≤ 1 MiB; ASN.1 walked one element at a time (depth ≤ 64, ≤ 100,000 elements); PEM body strict Base64 (CyberChef drops stray characters); CyberChef's private-key cases not committed |
| `add`, `sub`, `and`, `or`, `not`, `shift-left`, `shift-right`, `rotate-left`, `rotate-right` | Logic | 2 | **done** ×9 | own | key optional, **empty key = input unchanged** (CyberChef: `00`, so its AND zeroes everything); shifts 0..=7 both ways; arithmetic right shift by 0 is the identity; negative rotate refused; odd-length hex key refused |
| `json-beautify`, `json-minify` | Formats | 2 | E, E | own | beautify gains `custom_indent`, `sort_keys` (UTF-16 key order, stable); empty input gives empty output (CyberChef) |
| `xml-beautify`, `xml-minify`, `sql-beautify`, `sql-minify` | Formats | 2 | **done** ×4 | quick-xml, sqlformat | XML as a tokeniser only (no entities, no DTD), mixed content copied as written; SQL input ≤ 16 KiB, depth ≤ 64, never inline; `sql-minify` removes only whitespace (comments kept) |
| `html-beautify`, `html-minify` | Formats | 2 | **skipped** | — | no safe whitespace rule without a full HTML model (inline elements, CSS `white-space`) |
| `magic` | Extract | 3 | **done** (TX-T17, §16) | own | suggests, never applies; checks on 28 decoders; `OpClass::Search`, workbench only |

**Tier 1 as built (2026-11-30, after integrating T3–T7): 96 operations in the
registry** — Text 15, Encoding 35, Formats 2, Compression 2, Hashing 16, Extract 7,
Crypto 10, Flow 9. Every Tier-1 id of the table above is **done**; two more exist
(`sha512-224`, `sha512-256`). Skipped *within* operations, with the reason:

| Skipped | Reason |
|---|---|
| AES CFB and OFB modes (`aes-encrypt` / `-decrypt`) | no vetted crate for them in the tree (`cfb-mode` / `ofb` were not in the vet); CBC, CTR, GCM and ECB are built |
| JWT ES512 (verify and sign) | `ring` has no P-521 |
| JWT signing with ES256/ES384 and PS256/384/512 | `ring` signs them with fresh randomness, and a recipe draws none (verification of both is built) |
| CRC variants other than CRC-32 (IEEE) | `crc32fast` is IEEE only; the others wait for a vetted `crc` crate |
| `bzip2-encode` (Tier 2) | no acceptable pure-Rust encoder |
| `html-minify` (Tier 2) | no safe whitespace rule without a full HTML model |
| Regex `highlight` output, diff as HTML | HEXE has no HTML dish; the data stays bytes |

Rules the integration settled: a key, IV, salt or passphrase is a **required**
argument (`ArgSpec::required`): it has no default, a step without it loads and says
`fill in <key>` (`Recipe::missing_arguments`), and an explicitly empty value counts as
given. Key derivation and brute force carry an `OpClass`; `Sample` and `Payload`
refuse them outright, whatever their parameters, so scrypt keeps CyberChef's default
N = 16384. Argument keys may hold digits after the first character (`ipv4`).

**Tier 2 as built (2026-12-01, after integrating T11–T16, TX-INT2): 145
operations in the registry** — Text 15, Encoding 35, Formats 6, Compression 11,
Hashing 16, Extract 7, Crypto 28, Date and time 5, Public key 4, Logic 9, Flow 9.
Every Tier-2 row above is done except `html-beautify` (49 new operations).
Not built in Tier 2, with the reason:

| Not built | Reason |
|---|---|
| `bzip2-encode` | no acceptable pure-Rust encoder (`bzip2` is a large `unsafe` C port) |
| `html-beautify`, `html-minify` | inserting or removing whitespace between tags is visible (inline elements, CSS `white-space`) without a full HTML model |
| CFB and OFB for DES, Triple DES, Blowfish (as for AES) | no vetted crate in the tree |
| Deflate "Fixed Huffman Coding" | `flate2` cannot write it |
| Parse DateTime, DateTime Delta, Get Time | outside the backlog; Get Time would read the clock, which no operation does |
| Sum, Subtract, Multiply, Divide, Mean, Median | numeric list operations, outside the T15 row |
| Parse X.509 CRL, Hex to / from Object Identifier | outside the backlog |
| CSS / JavaScript beautify and minify | outside the backlog, and each would need a parser |
| LZString, Zip / Unzip | outside the backlog |

Rules the integration settled: **memory** — `OpCx::memory` carries the call's
budget, and a decoder whose allocation follows its headers rather than its input
length is either held to it at run (LZMA, refused with the limit named) or declares
its worst case (LZ4, 16 MiB, so a payload call refuses it). **Optional keys** — a
key stays `required` where its absence would silently weaken a cipher or MAC (Tier
1 rule); the logic operations' key is optional with an empty key meaning the
identity, as for `xor`, because those are byte arithmetic, not encryption.
**Apprentice** — the `cook_recipe` schema of the 145 built-ins is 27,645 bytes;
the bound is 32 KiB (it was 24), and a further tier needs a compact catalog.

**Count: 145 registry entries planned** — 9 flow; 79 Tier 1 (33 data format, 15
utils, 14 hashing, 7 extractors, 10 crypto); 54 Tier 2 (11 compression, 18
ciphers, 5 date, 4 public key, 9 logic, 7 formats); 1 Tier 3; 2 existing outside
the tiers. **23 exist**; 2 need only an adapter; **120 are new**. Skipped under
the recommendations: `bzip2-encode`, `html-minify`; at risk: SQL (2).

---

## 9. TUI

`docs/ux/cauldron.md` §1–§13 already specifies the workbench: panes Operations,
Recipe, Input, Output; three layouts; the mouse table; action ids
(`cauldron.add_op`, `remove_op`, `toggle_op`, `move_up`, `move_down`,
`duplicate_op`, `edit_args`, `args_done`, `args_cancel`, `undo`, `redo`, `new`,
`open`, `save`, `save_as`, `import`, `export`, `reload_library`, `focus_catalog`,
`view_cycle`, `copy_output`, `use_output`, `clear_input`, `send_to`, `show`);
contexts `[cauldron]`, `[recipe]`, `[recipe_args]`. **No chords are chosen here.**

For the ux-engineer to decide, beyond that spec:

1. Where it lives: a second view of the Transmuter tool, or its own tab (q1).
2. Fields for Int, Bytes (value + format), Toggle; the *Random* fill; secret
   fields (masked, reveal, `key in file` mark, `fill in` placeholder); the export
   dialog's "include secrets" choice; `checked when run`.
3. Flow rows: indentation of a body, which block a `merge` closes (`all`), label
   names, comment rows, `!` on a jump at its limit, what moving a `fork` shows.
4. Per-step results: size, `×N`, `k of n failed`, the error under the row, the
   cost refusal text, the per-step preview and the branch stepper.
5. The catalog at 145 rows: group headings, help line, description, alias matches,
   the mark on plugin operations.
6. Off-thread states (`working…`, cancel) and a run stopped on a budget.
7. New action ids (proposals): `cauldron.preview_step`, `cauldron.branch_next`,
   `cauldron.branch_prev`, `cauldron.arg_random`, `cauldron.arg_reveal`,
   `cauldron.copy_share`, `cauldron.paste_share`, `cauldron.help_op`.
8. The tutorial checklist (tutorial gate).

**Pane model, hit-testing, Actions.** Four panes in one `PaneSet`; rows record
`HitTarget::Row { tool, pane, row }`, row widgets `HitTarget::Button(Action)` with
runtime actions carrying the row index; Input and Output are the built-in `Editor`.

**Mouse drag-reorder fits without new machinery.** `hit.rs` already emits
`Action::Drag { from, to }` / `DragEnd`, where `from` keeps the press target; the
app routes gutter drags to `drag_gutter` and passes the rest to the tool (Ritual
handles `Action::Drag` itself). The workbench handles a drag whose press target is
a recipe row's `≡`: `Drag` sets a drop line (pure state), `DragEnd` moves the step,
`Esc` cancels; a catalog row dragged into Recipe is the same.

---

## 10. Build plan

**Test vectors: sources (plan; the attribution is a user decision, §11 q16).**
Nothing is "recorded from the running app".

| Category | Source of input/output pairs |
|---|---|
| Codecs | RFC 4648 (Base64/32/16), RFC 1924 and ZeroMQ RFC 32 (Base85 alphabets), RFC 2045 (quoted-printable), RFC 3492 (punycode), RFC 3986 |
| Hashes | RFC 1321, RFC 3174, FIPS 180-4 and FIPS 202 examples (NIST CAVP), the RIPEMD-160 authors' vectors, the Keccak team's known-answer tests, RFC 2202 and RFC 4231 (HMAC), the CRC-32 check value |
| KDFs | RFC 6070 and RFC 7914 (PBKDF2), RFC 7914 (scrypt), RFC 9106 (argon2), the bcrypt vectors published with the crate, cross-checked with OpenBSD's |
| Ciphers | NIST SP 800-38A (AES-CBC/CTR), the GCM specification's test cases, NIST SP 800-67 (DES/3DES), the published Blowfish vectors, RFC 6229 (RC4) |
| JWT | RFC 7515 appendix A, RFC 7519 |
| Compression, X.509, dates | fixtures produced once by the reference tools (`gzip`, `xz`, `lz4`, `bzip2`, `rcgen` in-test), checked in as bytes, plus round trips |
| No standard: utils, extractors, flow control, defang, hexdump layout, classical ciphers, CyberChef-specific defaults | CyberChef's own `tests/operations/tests/*.mjs` `input` / `expectedOutput` pairs, **quoted as data** in `crates/hexe-core/src/ops/testdata/cyberchef/<Operation>.toml` |

Each quoted file starts with the upstream path, the upstream commit hash and
`Crown Copyright, Apache-2.0`; a new `THIRD_PARTY_NOTICES.md` at the repository
root lists the directory once. Only data pairs are quoted, never code. Where HEXE
deliberately differs (§5.1), the test states CyberChef's expected output in a
comment and asserts HEXE's.

| # | Scope | Tests | Leaves working |
|---|---|---|---|
| **T0** | `ops`: `OpDef`, `OpMeta`, `ArgSpec<'a>` (+ `help`, `secret`), Int/Bytes/Toggle/Placeholder, `Args`, `OpCx`, `Cost`, `OpError` additions, `OpRegistry` + `resolve` + `search` (`hexe_core::fuzzy`), new `OpGroup`s; `Profile` + `Budgets` as a required argument of `Recipe::build`, build-time cost and plugin refusals, work charged before each call, every caller switched; owned step titles. **One directory per group** (`ops/<group>/mod.rs` with its own `mod` lines and `CATALOG` slice; a `tests.rs` once the group has an operation), created for every group; the 23 modules move into them; `ops/mod.rs` only lists the groups | every existing test; a known-answer vector per migrated operation; registry, search, arg-kind, byte-format, secret and profile-refusal tests (a fake costly and a fake plugin operation); fixture and v1 share-string pins; proptest: `Args::parse` and the byte formats never panic | everything as today |
| **T0b** | `dep-vetter` on the §7 list; one commit adds the accepted crates + decisions.md lines | gate | — |
| **T1** | Executor: block tree, the nine flow operations, budgets and cost pre-charge, `Profile` as a required argument with **every caller switched**, `apply` and the skipped-payload fix, reports, `stop_after` + `focus` | one test per row of §5.1 and per worked example; the argon2 × 10,000 refusal; termination proptest; quoted CyberChef flow pairs | linear recipes byte-identical (golden test) |
| **T2** | Format: inline tables, secrets strip/placeholder, flow steps round-trip, share string | round-trip proptest (source text preserved); current fixtures and a v1 share string still load; a stripped export never contains the secret | old files, checks, share strings |
| **T3–T7** | Tier 1: data format (23), utils (12), hashing (10), extractors (7), crypto (10) | per operation: one pair from §10's source for its category, a hostile-input proptest, cost and cap refusals | — |
| **T8** | TUI workbench (after the UX spec update), tutorial steps | `insta` snapshots; keyboard and mouse tests; headless tutorial run | Transmuter tab unchanged |
| **T9** | Integrations (§6 table), `Recipe::from_chain`, `Chain::apply` wrapper | an integration test per consumer; `Payload` refusals | one executor |
| **T10** | Plugin seam: `Surface::Operation`, Rhai bridge, liveness token, `plugin_time`, `ApiVersion` 1.2, demo operation, `EXTENSIONS.md` | panic containment, budget overrun, unload with a cached `BuiltRecipe`, id clash | — |
| **T11** | Tier 2, one lane per group | as T3–T7 | — |
| **T12** | Magic, niche operations (own note first) | | — |
| **T13** | Closing report in `docs/design/`: per category, implemented / skipped (why) / remaining backlog, and the parity differences list | the registry count matches the report (a test) | — |

**Order and lanes.** T0 → T0b → T1 → T2 are sequential. After T0b, T3–T7 are five
parallel lanes: each works only inside its own `ops/<group>/` directory and adds
no dependency. The two shared files are written once, in T0 (`ops/mod.rs`) and T0b
(`Cargo.toml`); a lane that needs to touch either stops and reports. T10 (under
`plugin/`) and T8 (under `hexe-tui`) run beside them; T9 follows T2 (core) and T8
(TUI).

---

## 11. Open questions for the user

The build proceeds on the recommendation if there is no answer.

1. **One tab or two.** *Recommendation:* the Transmuter tab gets a second view,
   `recipe` (the Cauldron layout); no new `ToolId`; ids keep `cauldron.*`.
2. **Id spelling.** *Recommendation:* kebab-case written, `url_encode` accepted on
   read; nothing on disk changes.
3. **Share-string version.** *Recommendation:* stay `v1`.
4. **bzip2.** *Recommendation:* decode only via `bzip2-rs` if it passes the vet,
   else skip both; not the `unsafe` port.
5. **LZMA.** *Recommendation:* `lzma-rust2`, not `xz2`.
6. **JWT.** *Recommendation:* no `jsonwebtoken`; sign and verify on `ring`.
7. **Duplicate crate lines** (`hmac` 0.13 beside 0.12; `cipher` 0.5 beside 0.4
   from Tier 1 on, via `bcrypt`). *Recommendation:* accept until the MSRV passes 1.89.
8. **No ambient randomness**: salts and IVs are arguments, filled at edit time.
   *Recommendation:* yes.
9. **Regex dialect**: `regex`, no look-around or back-references.
   *Recommendation:* keep.
10. **Flow differences from CyberChef** (§5.1 rows 5–7, 11–13, 15–19): no error
    text in data, stop by default, `register` fails on no match, unset registers
    and unknown labels are build errors. *Recommendation:* as written.
11. **Payload contexts**: no loops; cost-refused operations; plugin operations
    only by operator config. *Recommendation:* yes.
12. **Defaults of existing operations** (`hex-encode`, `base64-decode`,
    `url-encode`) differ from CyberChef's. *Recommendation:* keep HEXE's; make
    CyberChef's reachable by arguments and test it.
13. **Plugin operation ids** `plugin.<plugin-id>.<name>`, `ApiVersion` 1.2.
    *Recommendation:* yes.
14. **Names.** No "Brew"/"Rune". *Recommendation:* keep recipe / operation / `run`.
15. **Secrets in library files.** *Recommendation:* stored in the 0600 file with a
    visible mark; stripped from share strings and exports unless confirmed.
16. **Quoting CyberChef test pairs** (Apache-2.0 data, attributed per file and in
    `THIRD_PARTY_NOTICES.md`) for behaviour with no standard.
    *Recommendation:* yes; otherwise those tests use hand-derived pairs only.

---

## 16. Magic (TX-T17)

*Numbered 16 so it does not collide with the recipe view's §12–§15 in
`docs/ux/transmuter-recipe.md`.* Behaviour read on 2026-12-02 from CyberChef
`master`: `src/core/lib/Magic.mjs`, `src/core/operations/Magic.mjs`, the
`checks` of its decoders and `tests/operations/tests/Magic.mjs`. Restated in
our words; no code or table is copied.

**What CyberChef does.** Each decoder declares *checks*: a regex its input
should match (with flags), the arguments to use when it does, optionally an
entropy range, a check on the *output*, and a `useful` mark. Magic records the
input's properties (language by byte-frequency chi-squared, file type by magic
bytes, valid UTF-8, entropy, which checks match, crib), runs every matching
check's operation, and recurses on each output to a depth (default 3).
*Intensive* also branches on 1-byte XOR, bit rotations and charsets of a
100-byte sample. Results with no language, file type, UTF-8, matching check or
crib are pruned; the rest sort by language score, boosted by UTF-8, file type
and `useful`, plus recipe length and entropy; a result with no steps but
matching checks sorts below any recipe. A crib keeps only matching results.

**Detection data.** `OpMeta::checks: &[MagicCheck]` (empty for most):
`pattern` (`regex::bytes`, Unicode off, must start with `^` so a failing check
stops early, ≤ 1 KiB), `case_insensitive`, `args` (the step's arguments as
JSON object text, validated like a recipe step), `entropy: Option<(f32, f32)>`
(a check with no pattern), `output: Option<&str>` (a pattern the output must
match) and `useful`. Built-ins declare theirs in **one table**,
`ops/magic/checks.rs`, keyed by id (no operation module changes; a test pins
that every id exists, every pattern compiles and every `args` builds). A native
plugin operation sets `OpMeta::checks` itself; Rhai operations declare none
yet (follow-up). Declared for: Base64 (standard, URL-safe), Base32, Base58,
Base85, hex (bare, spaced, colon, comma, `0x`, `\x`), charcode, decimal,
binary, octal, URL, HTML entity, quoted-printable, punycode, Unicode escapes,
hexdump, gzip / zlib / bzip2 / xz / lzma / lz4 magic bytes, raw deflate (by
entropy), JWT, PEM, X.509 PEM, A1Z26, Bacon, UNIX time, defang IP (with an
output check).

**Search.** Breadth first, one depth level at a time, so the hard caps prune
the deepest level first. A *node* is (steps, bytes). Each node records:
entropy, valid UTF-8, printable share, the language fit, the file type (a
built-in magic-byte table: gzip, zlib, bzip2, xz, lz4, zip, pdf, png, jpeg,
gif, ELF, PE, class, sqlite, wasm, DER), crib, and the matching checks in
registry order then check order. Children: each matching check of an
operation that is **built-in, class `Plain`, not flow and not `magic`**
(plugin checks are listed as *claimed by* and never run). A child is dropped
when the call fails, its output is empty, equal to its input, refused by the
output check, or equal to bytes already seen at any node (the first, so the
shortest, recipe keeps them). *Intensive*: per node (the input included), XOR
with each key 1–255 and `rotate-right` 1–7 run on a 256-byte sample; at most
8 whose sample is most printable (≥ 90 %) become children, run on the whole
data; no brute-force child directly under another; a result with a
brute-force step anywhere in its recipe is reported only when clearly
readable (a language, a file type or the crib), so a key that maps printable
text to printable text never evicts a real decode (QA-TX17-T3). Arguments: `depth` 0–5
(default 3), `intensive`, `extensive_language`, `crib` (plain text, matched
case-insensitively; *differs:* CyberChef takes a regex).

**Scoring** (higher is better, an integer, so ordering is exact):
`printable` share × 30, valid UTF-8 + 10, language fit × 40 (English letter
frequencies: the mean log-likelihood ratio of the letters against a uniform
alphabet, mapped to 0–1, times a plausibility factor (at least 4 distinct
letters and not only a–f, no letter above 30 %, 15–65 % vowels, more than one
word of 2–12 letters on average), weighted by the
share of letters and spaces; *extensive* adds German, French, Spanish,
Italian, Portuguese and Dutch; the script of non-Latin UTF-8 text is named
either way: Cyrillic, Greek, Hebrew, Arabic, Devanagari, Han, Kana, Hangul,
Thai), file
type floor 55, `useful` floor 60, crib + 100, minus 3 per step, minus entropy
(0–8) × 2. Kept: language fit, file type, UTF-8, a matching check or the crib
(as CyberChef). Order: score, then fewer steps, then discovery order. The
input itself (no steps) is ranked last when any recipe exists. A crib keeps
only candidates that contain it. Frequencies are public letter-frequency
facts, written here; *differs:* CyberChef's byte tables per language.

**Safety.** A Magic run is **one call** of the `magic` operation, so it runs
under the executor and its profile like any step. Its class is the new
`OpClass::Search`: `Sample` and `Payload` refuse it at build (`heavy` off),
like key derivation. It declares `cost = 2^24` work (charged before the call;
the workbench has 2^28) and spends that inside: every inner call is charged
its own `cost(len)` before it runs and its output after, every node's
property pass and check scan is charged its length; the search stops (and
reports what it found, `stopped: budget`) when the budget is spent. Hard caps:
the first **1 MiB** of input is examined (the report says so), **256 nodes**,
**512** inner calls, each inner output ≤ 4 MiB (and the step's cap), memory
per call ≤ the run's `OpCx::memory`. `cx.check()` runs between calls, so
cancel and the deadline stop it. Output ≤ 20 candidates. Never randomness or
time: the same input and arguments give byte-identical output.

**Output.** `magic` (group Extract) writes a text report: per candidate its
rank, steps (`base64-decode · hex-decode delimiter=" "`), score, properties
(`valid UTF-8 · English-like · entropy 3.1 · file gzip · crib`), the first 80
characters of the result (escaped); `Nothing of interest was found` when
empty. Core API `ops::magic::search(input, &MagicOptions, &OpCx) ->
MagicReport` (candidates with `steps: Vec<RecipeOp>`, preview ≤ 256 bytes,
score, properties) for front ends.

**Recipe view: Suggest recipe.** Action `transmuter.recipe.suggest` ("Suggest
recipe…", no chord). It examines the bytes at the insertion point (after the
selected step, else the final output, else the input): the engine runs the
recipe up to there and then the search, off the UI thread
(`EngineHandle::recipe_magic`, blocking pool, cancellable, 30 s) and answers
`EngineNotice::MagicSuggested`. An overlay `Suggest recipe` lists candidates
(steps, score, properties) with the highlighted one's preview below, a
`Crib` field and an `[ ] Intensive` box (an edit re-runs, latest wins);
`Enter` / double click / `[ Insert ]` inserts the steps at the insertion
point as **one undo step**, `Esc` / `[ Close ]` cancels. Inside a fork body
it examines the joined bytes (the preview rule).

**Tutorial checklist** (`docs/ux/transmuter-recipe.md`): a **live tip**, the
first time the recipe view shows with an empty recipe and a non-empty Input:
`Not sure what this is? {transmuter.recipe.suggest} suggests a recipe.`
(short: `Unknown input? {transmuter.recipe.suggest}.`). No tour card, practice
task or last-card row: the action is in the palette and the Recipe menu.

**As built (TX-T17, 2026-12-02).** `ops::magic` (`checks.rs` table: 28
operations, 37 checks; `score.rs`; `search`, `MagicReport::render`), the
`magic` step in Extract, `OpMeta::checks` + `MagicCheck`, plugin checks
validated and copied at registration (`plugin/registry_ops.rs`, at most 8;
listed in a report's `next:` as claims, never run). Settled in the build:
non-Latin scripts are named and scored with or without *extensive* (it adds
only the six Latin languages); the inner calls' output cap is Magic's own 4
MiB, never the caller's, so the report does not depend on the step's cap; a
call whose declared cost alone is more than the budget left (Base58 decode is
quadratic) is **skipped and counted** (`N operation calls were skipped`), not
the end of the search. Recipe view: `EngineHandle::recipe_magic` +
`MagicJob` (`engine/recipe_run.rs`), `EngineNotice::MagicSuggested`, overlay
`tools/transmuter/recipe/suggest.rs` + `draw_suggest`; as built in
`docs/ux/transmuter-recipe.md` §16. CyberChef's 17 Magic cases are quoted in
`ops/testdata/cyberchef/magic.toml`: the top suggestion matches for every
case with a recipe to suggest (hex rank, three Base64, Hex → Hexdump →
Base64, Charcode → Octal → Base32, Decimal → Base32 → Base32, Raw Inflate,
Defang IP), the A1Z26 match/no-match and Defang-invalid cases hold, and the
three below differ by design.

**Review round (TX-T17 fixes, 2026-12-02).** Every node is charged for
its property pass (×2), its crib scan and its check scans (a quarter unit per
64 bytes per pattern, built-in and plugin), so the work budget, not only the
node cap, bounds a search (a 0.9 MiB input matching many checks spends over
half of it). The crib is matched with one lower-casing pass and
`memchr::memmem` (was input × crib length). Results are deduplicated by hash
*and* bytes; the bytes kept for that count against the 64 MiB cap
(cumulative, `stopped: 64 MiB of results were kept`). A deadline ends the
search with what it found (`stopped: the deadline passed`); only a cancel is
an error. A plugin check may be entropy-only (no pattern). File types gained
zlib and DER.

**Expected differences from CyberChef's Magic tests:** no Render Image (the
JPEG case reports the file type instead), no charset operations (the mojibake
case), script detection instead of 284 language tables (the Yiddish case names
Hebrew script).
