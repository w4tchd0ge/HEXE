# Plugin contributions: settings, richer tabs, commands, storage, providers

Status: **Phase 0 design, approved 2026-12-06 (D1–D12 as recommended).** Nothing is built yet. D13 (semantic tree, [`semantic-tree.md`](semantic-tree.md)) approved 2026-12-12 with changes (option C, lens shell only).
Verified against local `main` at `9a9d4171` on 2026-12-06.
Paths are under `crates/` (`hexe-core/src/…`, `hexe-tui/src/…`) unless they start with `docs/`.
Template and method: `docs/arch/tabs-and-views.md` (closed table → registry → built-ins moved behind
a pin test → plugins register).

Goal: new plugins can add settings, richer tabs, global commands, persistent storage and provider
implementations (first: an Oracle backend with its own settings). Every plugin that loads today
loads unchanged and behaves the same.

## 1. Decisions (approved 2026-12-06, each as recommended)

D1–D6 are the brief's. D7–D12 were found while reading the code; section 4 explains each.

| # | Question | Recommendation |
|---|---|---|
| D1 | Third runtime | **(a) process plugins, built last**, as you lean. One addition: a small **host-performed fetch** (the plugin builds a request, hexe sends it to a granted host, the plugin parses the answer; this is option (b) without giving the script a socket) ships **with the Oracle provider phase**. Without it, no non-native Oracle provider can exist before the process runtime, because Rhai has no network. WASM: not now. |
| D2 | May a plugin send traffic? | **Second option first**: a send is only an effect answering a user action, through hexe's own confirm, strict scope, a per-plugin rate cap, and a history row (`ToolSource::Extension` already exists). It is **not** one of the eight phases: it is item `PC9`, gated on the overhaul's outbound confirm (WP-06), so there is one outbound recipe and not a second one for plugins. A granted unattended `send` capability is not designed here. |
| D3 | Autoload | **Approve**: per-plugin opt-in, pinned to a SHA-256 over every file of the plugin; a changed file turns autoload off and asks again. Stored with the grants in the state dir, not in `config.toml` (a shared dotfile must not load code). Built in `PC6`. |
| D4 | Order | **As proposed**, with the fetch from D1 inside the Oracle phase: corpus pins → field vocabulary + settings + storage → commands → forms, dialogs, Input → Message pane + slots → manifest + capabilities → Oracle provider (+ fetch) → process runtime. |
| D5 | Checklist IDs | Prefix **`PC`** (unused). `PC1`..`PC8`, one per phase, plus `PC9` (send effect, D2). Text in section 10. |
| D6 | Relation to the UI overhaul and the shared table (P0.6) | `PC1`–`PC3` touch no overhaul file: **run now**. `PC4` needs the layout kit (**WP-02** first) and puts the form widget there. `PC5` needs **WP-03** (context line) and **WP-08** (entity rows). The overhaul's `ui/kit/table.rs` (WP-02) and the unbuilt P0.6 shared table must be **one component**; the plugin Table pane and the Traffic-column slot use it. **WP-18 is folded into `PC4`/`PC5`** and keeps only its look items. Details in 6.11. |
| D7 | WP-18 plans `VIEW_API_VERSION = 2` (`docs/design/work-packages/WP-18-plugin-contract.md:14`). The brief says stay on major 1, additive only. | `VIEW_API_VERSION` **stays 1 and stops being a gate**. The one gate is the plugin `API_VERSION` minor: 1.4 at `PC2` (SC2 took 1.3 first), then one minor per phase that adds a surface. WP-18's text is corrected when `PC4` starts. |
| D8 | The brief's keymap table `[plugin-<id>]` collides with view tables `[plugin-<plugin>-<view>]`: plugin `a-b`'s commands and plugin `a`'s view `b` both fold to `plugin-a-b`. A user's table for one would bind keys in the other. | A distinct prefix: **`[plugincmd-<key>]`**. Collision-free by construction, no load-order dependence. |
| D9 | A bare `.rhai` script cannot declare an API version: hexe stamps the host's current one (`hexe-tui/src/engine/plugins.rs:470`). "Gate a changed default on the declared version" cannot work for it. | A bare script is **API 1.2 forever** (the last version before manifests). Any version-gated default applies only to a plugin whose `plugin.toml` declares a newer `api`. |
| D10 | Where do a plugin's secret settings live? `[oracle] token` is `Kind::Secret` but sits in `config.toml` in plain text (`hexe-tui/src/config/schema.rs:1013`, `docs/ORACLE.md:234`); the Apprentice API key is in the OS keychain (`hexe-tui/src/engine/apprentice_driver.rs:2375`). | Plugin secrets go to the **keychain** (service `hexe`, account `plugin/<key>/<field>`; corrected by the PC2 review to `plugin/<plugin id>/<field>`); `config.toml` holds nothing for them. No keychain: the field says why and stays empty. No plain-text fallback. |
| D11 | "Project overrides": today `project.toml [settings]` holds only `[settings.render]` and the edited-actions table (`hexe-tui/src/config/project.rs:106`, `hexe-tui/src/tools/settings/mod.rs:932`). There is no general override layer to reuse. | Build the **read path only** in `PC2`: `project.toml [settings.plugins.<key>]`, per field opt-in (`project = true`), project wins. Editing it from Settings waits for the general project-settings UI. Say no and `PC2` drops it. |
| D12 | Which slots, and which first | Four: **entity card section**, **status-line item**, **Traffic column**, **Cast Settings section**. Build the **entity card section first** (the card and plugin pivots exist), the status item second. The Traffic column waits for the shared table (`Col` is a closed enum, `hexe-tui/src/tools/proxy/lens_list.rs:74`); Cast Settings section waits for Cast Settings, which is not built. |
| D13 | **Approved 2026-12-12 by the user, with changes.** The semantic tree as the backbone of HEXE's UI (the brief called it "D7"; D7 is taken). Full spec: [`docs/arch/semantic-tree.md`](semantic-tree.md). | **Option C**: one tree per frame from `AppState` owns meaning, actions, focus and hit areas, and the renderer draws from the tree and a layout only (role renderers; custom widgets with paint payloads). **Lens shell only**: the classic shell is removed first (WP-T0). One dispatcher resolves keys, mouse, palette, agents and plugins to an `Action` on a node (rule 3 unchanged); export through an adapter behind a cargo feature. Changes view kit v2 (`PC4`, `PC5`) and WP-18 into node descriptions. Rollout WP-T0…WP-T6. |

## 2. Agents

> **Process note (2026-12-13):** the `qa-engineer`, `ux-engineer` and `qa-tester` agents named in this plan were retired by the harness change in `docs/design/decisions.md`. Read their rows as the checks each phase needs (fresh-eyes review where the diff is risky, UX review via the `hexe-tui-design` skill, a real-app run via `drive-the-tui`); one owner builds each item and checks it against `CLAUDE.md` "Definition of done".

| Agent | What it is for | Phases |
|---|---|---|
| `implementation-engineer` | Builds one `PC` item: code, unit tests, doc touch-ups, tutorial steps | every phase |
| `qa-engineer` | Reviews each diff, owns the corpus and pin tests, may commit fixes with regression tests | every phase |
| `ux-engineer` | UX spec and review, tutorial checklist | `PC2` (Settings), `PC3` (palette, Space menu), `PC4`, `PC5`, `PC6` (consent, Extensions), `PC7` (Oracle picker) |
| `qa-tester` | Runs the real app by keyboard and mouse, files issues | `PC2`–`PC8`; `PC1` needs none (tests only) |
| `dep-vetter` | Vets a new crate before it is added | `PC6` if a hash or manifest crate is wanted (none expected: `sha2`, `toml`, `serde` are in the tree), `PC8` (none expected) |

Phase 0 (this document) was written in the main session.

## 3. Current state: confirmed

| Claim | Verdict | Where |
|---|---|---|
| Plugin tabs exist (TV1–TV6): registry, `ViewProvider`, 1–4 panes, four widgets, actions, effects, per-view keymap table, layout persistence | Confirmed | `hexe-core/src/plugin/view.rs:57` (`MAX_PANES = 4`), `:591` (`PaneModel`), `:1138` (`ViewEffect`); `hexe-tui/src/keymap/plugin.rs:47` |
| `ViewEvent::Input` is declared, no widget sends it | Confirmed | `hexe-core/src/plugin/view.rs:1059-1061`; the only other use is the Rhai event converter `hexe-core/src/plugin/rhai_views.rs:193` |
| `PluginTab` has no `Modal` capability | Confirmed | `hexe-tui/src/tools/plugin_tab/mod.rs:1153-1155` opts into `Resizable`, `LensData`, `Lifecycle` only; `Purpose::Tool(ToolId)` at `hexe-tui/src/dialog.rs:76` cannot name a plugin tab |
| `SectionId` is a closed enum, `SETTINGS` a `&'static` table | Confirmed | `hexe-tui/src/config/schema.rs:15`, `ALL: [SectionId; 23]` at `:66`, `SETTINGS` at `:572`, `Setting` (all `&'static`, `Copy`) at `:298` |
| A test ties `SETTINGS` to `config.default.toml` | Confirmed, and stricter | `hexe-tui/src/config/schema.rs:1486`: both directions (every default leaf has an entry; every entry is a default key or a documented `unset`) |
| Plugin actions exist only on the plugin's tab or in context menus | Confirmed | `hexe-tui/src/action.rs:416` (`PluginMenuItem`), `:430` (`PluginView`), `:437`, `:440`; no other plugin `Action` |
| Rhai `state_set` is dropped on reload | Confirmed | `hexe-core/src/plugin/rhai_bridge.rs:550` (`forget_state` empties the store); caps `:72-77` (64 keys, 256 KiB) |
| Only graph components persist | Confirmed | `docs/EXTENSIONS.md:583`: components and relations are saved with the project, kept while the plugin is not loaded |
| Plugins get no net client, no oast handle, cannot send | Confirmed | `hexe-core/src/plugin/mod.rs:38-40`, `PluginContext` at `:197` holds only `source` |
| `OastBackend`/`OastClient` traits exist in core | Confirmed | `hexe-core/src/oast/mod.rs:170`, `:212` |
| The Oracle backend is a config enum | Confirmed | `hexe-tui/src/config/settings.rs:613` (`None`, `Interactsh`, `HexeOracle`, `Copy`, serde) |
| A plugin is one `.rhai` file or native Rust compiled in | Confirmed | `hexe-core/src/plugin/mod.rs:138` (`PluginSource::{Native, Rhai}`); discovery `<config>/plugins/*.rhai`, `hexe-tui/src/engine/plugins.rs:430` |
| `PluginMeta` has no capabilities | Confirmed | `hexe-core/src/plugin/mod.rs:163`: `id`, `name`, `version`, `api_version`, `description` |
| API 1.2, `VIEW_API_VERSION` 1 | Confirmed | `hexe-core/src/plugin/mod.rs:103`, `hexe-core/src/plugin/view.rs:50` |
| Loading is explicit | Confirmed | only `extensions.load` discovers and loads (`hexe-tui/src/engine/plugins.rs:616`); nothing loads at startup |

## 4. Current state: corrections and findings

1. **`ops::ArgSpec` is borrowed and `Copy`, and plugin specs are already leaked.** `ArgSpec<'a>` (`hexe-core/src/ops/args.rs:337`) and `ArgKind<'a>` (`:280`) hold `&'a str`. A plugin operation's specs are copied into a process-wide pool capped at 2 MiB (`hexe-core/src/plugin/intern.rs:19`) so the Transmuter form can keep `'static` specs. "Owned strings where plugins declare at runtime" is therefore a new type, not a tweak. Settings and forms change on every reload; they must not use the leak pool. See 6.1.
2. **`ArgKind` has six kinds** (`Text`, `Bool`, `Choice`, `Int`, `Bytes`, `Toggle`), **Settings' `Kind` has eight** (`Bool`, `Enum`, `Int` with step/unit/special, `Float`, `Str` with a hint, `Path`, `Secret`, `AutoOrInt`; `hexe-tui/src/config/schema.rs:248`). They overlap on four. One vocabulary needs `Float`, `Path`, `List`, `Map` on the ops side and keeps `Bytes`/`Toggle` out of Settings. Mapping in 6.1.
3. **The only field form in the TUI is the Transmuter recipe's** (`hexe-tui/src/tools/transmuter/recipe/{model,render}.rs`). Settings draws its rows with its own code. The Form pane, the Ask dialog and plugin settings need one widget; today there are two unrelated ones.
4. **An unknown top-level config table is a warning today** (`hexe-tui/src/config/mod.rs:777`; shown under Settings › Problems, `hexe-tui/src/tools/settings/model.rs:212-228`). A `[plugins.x]` table written before the loader knows `plugins` would raise `unknown key`. The J5 dry run accepts an edit only when it adds no new warning, so the loader change must land in the same commit as the first plugin-settings write.
5. **`Surface` has 12 variants**, not the 5–6 of the tabs design: `Http`, `Passive`, `ContextMenu`, `InsertionDetector`, `Matcher`, `View`, `GraphComponent`, `GraphRelation`, `GraphSystem`, `GraphPivot`, `Operation`, `Register` (`hexe-core/src/plugin/registry.rs:51`). The corpus pins (Phase 1) cover all of them.
6. **A bare script's API version is the host's** (D9), `hexe-tui/src/engine/plugins.rs:470`. Its id is `script.<stem>` (`:467`), its version `—`.
7. **A plugin is never told a history id.** `ObservedExchange` carries the request, the response and the source (`hexe-core/src/plugin/surface.rs:177`). A Message pane names a history id, so plugins need a way to learn one. See 6.3.
8. **`OastBackendChoice::Custom(Arc<dyn OastBackend>)` already exists** in the engine, marked test-only (`hexe-tui/src/engine/mod.rs:355`, used at `:2375`). The engine side of a provider is a config-to-choice mapping, not new plumbing.
9. **`OastClient::generate_payload` is synchronous** and the client exposes `secret_key()` and `state()` (`hexe-core/src/oast/mod.rs:174-197`). A script cannot implement the trait directly (it would hold key material and block). Scripted providers get an adapter that owns keys, state and the buffer. See 6.9.
10. **`ToolSource::Extension` already exists** in the history store (`hexe-core/src/history/mod.rs:104`). D2's send needs no schema change.
11. **Keymap table collision** (D8): `TABLE_PREFIX = "plugin-"`, names are `plugin-<plugin with . as ->-<view>` (`hexe-tui/src/keymap/plugin.rs:47`, `hexe-core/src/plugin/view.rs:196`).
12. **The Space menu already has a plugin group**, but only the active plugin tab's own actions (`hexe-tui/src/shell/app_quick.rs:505-539`); the Go menu lists plugin tabs under `Plugins` (`:183-219`). Global commands add rows to the first, not a new menu.
13. **Rhai calls run under 250 ms and 500 000 operations** (`hexe-core/src/plugin/rhai_bridge.rs:336`). No script call may wait for a network answer. Any fetch is asynchronous on the host side (6.10).
14. **`SectionId` is used 263 times in 29 files.** As with `ToolId`, the work is table-to-registry: the enum stays for the built-ins.
15. **The overhaul already plans plugin view additions** (`docs/design/REDESIGN.md` §5, WP-18): entity rows, empty states, consequences, the filter field wired to `ViewEvent::Input`, more style roles. This design must not produce a second, different set. See D6, D7 and 6.11.
16. **`PaneKind`, `PaneModel`, `ViewEvent`, `ViewEffect`, `StyleRole` are `#[non_exhaustive]`** (`view.rs:229`, `:590`, `:1034`, `:1137`, `:416`). `ViewSpec`, `ViewModel`, `ActionDecl` are plain structs with public fields: adding a field to them changes their shape. New per-view data therefore comes through new defaulted trait methods (6.3).

## 5. Use sites that change, by kind

| Kind | Sites | Becomes |
|---|---|---|
| `SectionId::ALL` walks (`tools/settings/mod.rs:652`, `:657`, `model.rs:163`, `actions.rs:142`) | 4 | `SettingsRegistry::sections()` |
| `schema::SETTINGS` reads (`tools/settings/mod.rs:701`, `:713`, `:2370`, `model.rs:156`, `:220`) | 5 non-test | `SettingsRegistry::rows()` / `find()` |
| `Setting` row rendering and editing (`tools/settings/mod.rs`, `render.rs`) | one code path | the shared field widget (6.1), fed by `FieldSpec` |
| Unknown-key walk (`config/mod.rs:777`, `tools/settings/model.rs:212`) | 2 | `plugins.*` is known and opaque |
| `OracleBackend` matches (`config/settings.rs:613`, the config → `OastBackendChoice` mapping, the Settings chips) | about 6 | `OracleSel::{Builtin(OracleBackend), Plugin{plugin, name}}` |
| `Action` plugin variants (`action.rs:416-440`, ids `:1156-1159`) | 4 | plus `PluginCommand`, `PluginAnswer` |
| Dialog routing `Purpose::Tool(ToolId)` (`dialog.rs:76`) | 1 variant | plus `Purpose::Plugin { plugin, token }` |
| Recipe argument form (`tools/transmuter/recipe/render.rs`, `model.rs`) | one widget | moves to `ui/kit/form.rs`; the recipe view calls it |
| Everything else that names `SectionId::X` (259 sites) | stays | built-in sections keep their enum; a plugin section is `SectionKey::Plugin` |

## 6. Final design

Shared rules for every point below:

- **Additive on major 1.** New `Registrar` methods, new variants of `#[non_exhaustive]` enums, new defaulted trait methods, new optional Rhai functions. No existing type changes shape; no existing Rhai function changes meaning.
- **Off the UI thread, contained, budgeted.** Every new call runs on the plugin's worker thread (the TV3 threads) under `contain::contained`; Rhai under `Budget`.
- **Refused, not faulted.** A registration that breaks a cap, a name rule or a missing grant is recorded with its reason (the `RefusedView` pattern, `registry.rs:145`), listed in Extensions, announced once. The plugin's other surfaces stand.
- **Untrusted text.** Every plugin string passes the escape model; every plugin-fed surface carries the plugin mark `◇` and the plugin's name; hexe draws all chrome.
- **Rule 3.** Every new user-triggered path is an `Action`.

### 6.1 One field vocabulary (`hexe-core/src/field.rs`, new)

```rust
/// Owned, serde. What Settings, Form panes and Ask dialogs are built from.
pub struct FieldSpec {
    pub key: String,          // [a-z0-9_]{1,32}
    pub label: String,        // <= 64 chars
    pub help: String,         // <= 120 chars, may be empty
    pub secret: bool,
    pub required: bool,
    pub kind: FieldKind,
}
#[non_exhaustive]
pub enum FieldKind {
    Text   { max: usize, default: String, hint: String },
    Bool   { default: bool },
    Choice { choices: Vec<FieldChoice>, default: String },
    Int    { min: i64, max: i64, step: i64, unit: String, default: i64 },
    Float  { min: f64, max: f64, step: f64, default: f64 },
    Path   { dir: bool, default: String },
    List   { item: Box<FieldKind>, max_items: usize },          // items: Text, Int, Choice, Path
    Map    { value: Box<FieldKind>, max_entries: usize },       // string keys; values: Text, Int, Bool
    Bytes  { max: usize, formats: Vec<ByteFormat>, default_format: ByteFormat, default: String },
    Toggle { options: Vec<FieldChoice>, default_option: String, max: usize, default: String },
}
#[non_exhaustive]
pub enum FieldValue { Text(String), Bool(bool), Choice(String), Int(i64), Float(f64), Path(String),
                      List(Vec<FieldValue>), Map(Vec<(String, FieldValue)>), Bytes{..}, Toggle{..} }
impl FieldSpec {
    pub fn parse(&self, raw: &toml::Value) -> Result<FieldValue, FieldError>;  // the one validator
    pub fn clamp(&mut self);                                                    // caps below, never panics
}
impl From<&ArgSpec<'_>> for FieldSpec { .. }        // every built-in operation argument is a FieldSpec
```

- **`ops::ArgKind` gains `Path`, `List`, `Map`, `Float`** as the brief asks, so operations can use them; `ArgSpec`/`ArgKind` keep their borrowed form and their intern pool. `ArgKind::parse` and `FieldSpec::parse` share one implementation (the ops one moves to `field.rs` and is called from both), so a value is validated the same way wherever it is entered. Adding variants to `ArgKind` touches only in-tree matches (it is not a plugin-facing enum a script can see).
- **Settings' `Kind`** stays as the built-ins' static declaration and converts: `Bool→Bool`, `Enum→Choice`, `Int→Int` (the `special` value stays a Settings-only decoration), `Float→Float`, `Str→Text`, `Path→Path`, `Secret→Text + secret`, `AutoOrInt` stays built-in only. `Bytes` and `Toggle` are not offered in Settings.
- **Caps** (in `clamp`): 32 fields per form or section, text 4 KiB, 64 choices, 64 list items, 64 map entries, nesting depth 1 (a list of lists is refused).
- **Rhai**: a field is a map, the same shape `operations()` already uses for arguments (`rhai_ops.rs:276`): `#{ key: "token", label: "Token", kind: "text", secret: true }`; new kinds `"float"`, `"path"`, `"list"` (`item: "text"`), `"map"`.
- **TUI**: `ui/kit/form.rs` draws a `&[FieldSpec]` with values, validation messages and the secret mask. Three callers: the recipe argument form (moved, pinned by its existing snapshots), Settings rows, plugin Form panes and Ask dialogs.

### 6.2 Settings contributions

```rust
// hexe-core/src/plugin/settings.rs
pub struct SettingsSection { pub title: String, pub fields: Vec<FieldSpec> }   // one section per plugin
pub struct SettingsHandle { .. }             // cheap clone, any thread
impl SettingsHandle {
    pub fn get(&self, key: &str) -> Option<FieldValue>;     // validated value, or the default
    pub fn secret(&self, key: &str) -> Option<Secret>;      // keychain, D10
    pub fn all(&self) -> Vec<(String, FieldValue)>;
}
impl Registrar<'_> { pub fn settings(&self, section: SettingsSection) -> Result<SettingsHandle, PluginError>; }
pub trait Plugin { fn on_settings_changed(&self, _keys: &[String]) {} }        // new, defaulted

// hexe-tui/src/config/registry.rs
pub enum SectionKey { Builtin(SectionId), Plugin(String /* config key */) }
pub struct SettingsRegistry { .. }           // sections in order, rows per section
```

- **Built-ins register first**, from `SectionId::ALL` and `SETTINGS`. Pin test (written before the move): the registry's sections and rows equal the two constants, row for row, and every Settings snapshot is unchanged. The `config.default.toml` test keeps running over the built-in rows.
- **Plugin sections** come after a muted `Plugins` heading, as `◇ <name>`. Rows are drawn and validated by hexe with the shared widget. The footer path reads `[plugins.<key>] <field>`. A plugin never draws a setting and never sees a key press.
- **Storage**: `config.toml`, table `[plugins.<key>]`. `<key>` is the plugin id with `.` written `-` (the same fold as `view::config_key`). Two ids that fold to one key: the second section is refused (`config key taken by <plugin>`).
- **Isolation**: the table path is built by hexe from the plugin's identity; a field key is `[a-z0-9_]{1,32}` (no dot, so no nested path). A plugin has **no write call**: it declares fields, reads values and is told what changed. So it cannot declare or change a key outside its table, or inside it behind the user's back.
- **Loader**: `plugins` is a known top-level table whose sub-tables are opaque. No `unknown key` for anything under it. Scalar keys directly under `[plugins]` are reserved for hexe. Values are checked against the specs only while the plugin is loaded: a bad value reads as the default and adds one Problems row (`◇ <plugin>: <field> · <reason>`).
- **Writes**: `KeyEdit::set(&["plugins", key], field, value)` (`config/edit.rs:254`) on the existing write queue with the candidate dry run. The writer edits spans, so the table of a plugin that is not loaded is kept byte for byte (test, like the keymap one in TV4).
- **Change notification**: after a reload that changed a plugin's table, `on_settings_changed(keys)` runs on the plugin's worker, contained. Rhai: `fn on_settings_changed(keys)`.
- **Secrets** (D10): a `secret` field is stored in the keychain, shown masked with the existing 30 s reveal, never written to `config.toml`, never in a log or a Problems row.
- **Project overrides** (D11): `project.toml [settings.plugins.<key>]`, read only, for fields declared `project: true`; a row with an override shows the existing project mark.
- **Rhai contract**: `fn settings()` returns `#{ title: "…", fields: [ … ] }` (optional, read once at registration); `setting(key)` returns the value or `()`; `setting_secret(key)` returns the secret text or `()`.
- **Before code runs**: once manifests exist (6.7), a directory plugin declares its fields in `plugin.toml`, so Settings shows and edits them while the plugin is not loaded.

**As built (PC2).** The TUI half: `config/registry.rs` (`SettingsRegistry`,
`SectionKey::{Builtin, Plugin}`) is what the Settings tool walks; `[plugins]`
is a known top-level table whose sub-tables are opaque (`PluginTables`), a
scalar under it warns `reserved for hexe`. `engine/plugin_settings.rs`
(`SettingsSvc`) hands the user's and the project's tables to
`PluginRegistry::set_values` / `set_project_values`, reads secrets from the
keychain on the blocking pool (`set_secrets`), and builds the delivered
`EngineNotice::PluginSettings`. `settings_changed(plugin, keys)` runs on the
plugin's view worker (the TV3 queue, a settings job), never on the UI thread
or a tokio worker. Writes are ordinary Settings writes whose path is
`["plugins", <key>]` from the registry entry, never from plugin text; a list
or map is rewritten whole per operation. The shared field widget is
`ui/kit/form.rs` (value text, pieces, parse, step, TOML text), used by plugin
rows and by the recipe form's Float, Path, List and Map arguments. Core
additions over the first half: `SettingsSection::with_project`,
`SettingsProblem::project`, `PluginRegistry::{set_project_values,
project_overrides, set_secrets}`.

### 6.3 View kit v2 (additive)

> **ST6 (2026-12-20):** under D13 view kit v2 is a set of node descriptions; the design note is [`plugin-view-kit-v2.md`](plugin-view-kit-v2.md) (open questions O1–O4). The shapes below are `PC4` / `PC5`'s and become node templates there.

```rust
#[non_exhaustive] pub enum PaneKind  { .., Form, Input, Tree, Message }
#[non_exhaustive] pub enum PaneModel { ..,
    Form    { title: Option<String>, fields: Vec<FieldSpec>, values: Vec<(String, FieldValue)>,
              submit: String, truncated: Option<Truncation> },
    Input   { title: Option<String>, prompt: String, text: String, placeholder: String },
    Tree    { title: Option<String>, rows: Vec<TreeRow>, truncated: Option<Truncation> },
    Message { title: Option<String>, history: HistoryId, show: MessageSide },   // hexe's own viewer
}
pub struct TreeRow { pub depth: u8, pub line: StyledLine, pub state: TreeState /* Leaf, Open, Closed */ }
#[non_exhaustive] pub enum ViewEvent { ..,
    Submit       { pane: usize, values: Vec<(String, FieldValue)> },   // user pressed the submit button
    InputChanged { pane: usize, text: String },                        // typing, debounced 150 ms
    Expand       { pane: usize, row: usize, open: bool },
    SubView      { id: ViewId },
    Answer       { token: u32, outcome: AskOutcome },                  // Confirmed(values) | Cancelled
}
#[non_exhaustive] pub enum ViewEffect { ..,
    Ask(AskSpec),        // title, <= 4 fields, confirm label
    Confirm(ConfirmSpec) // one question, confirm label, destructive: bool
}
pub trait ViewProvider { ..
    fn view_extras(&self, _view: &ViewId) -> ViewExtras { ViewExtras::default() }   // new, defaulted
}
#[non_exhaustive] pub struct ViewExtras { pub sub_views: Vec<(ViewId, String)>, pub hint: String }
```

- **Form**: drawn by the shared widget; the plugin gets one `Submit` with validated values. No per-key events.
- **Input**: one text line. `Enter` sends the existing `ViewEvent::Input { pane, text }` (its meaning does not change: it still allows effects). Typing sends the new `InputChanged`, which never allows effects. This is also the overhaul's filter field (REDESIGN §5.3); one mechanism.
- **Tree**: flat rows with a depth; the plugin owns the open state and answers `Expand` with a new model. `Select` and `Activate` work as on a List. Cap: 5000 rows, depth 16.
- **Sub-views**: a view switcher on the tab's context line, labels from `view_extras`; choosing one sends `SubView`; the plugin answers with the model for it. Cap 8.
- **Ask / Confirm**: effects, so only in answer to a user event. Hexe draws its own dialog titled `◇ <plugin>` (a plugin cannot set a title that reads as hexe's), Cancel is the default, one open dialog per plugin, the answer comes back as `ViewEvent::Answer` with the token hexe handed out. A `Confirmed` answer allows effects; `Cancelled` does not. `PluginTab` gains the `Modal` capability; routing is `Purpose::Plugin { plugin, token }`.
- **Message pane**: hexe's read-only request/response viewer for a history id, with hexe's own context menu, selection, send-to verbs and pivots. The plugin names an id and a side, nothing else: it receives no bytes, no selection and no menu event from the pane. A missing id draws `No such exchange`.
- **Learning a history id** (finding 7), additive: Rhai's `on_response(req, resp)` request map gains the key `id` once the row is stored (a map key added, nothing removed); native gets a new defaulted `HttpHandler::on_recorded(&self, id: HistoryId, ex: &ObservedExchange<'_>, cx: &PluginContext)`.
- **Limits** join `ViewModel::clamp`: a form's fields as in 6.1, input text 4 KiB (`MAX_INPUT_BYTES` exists), at most one Message pane per view.
- **Old plugins**: a 1.2 plugin never produces the new variants; a host always knows them. Rhai names the kinds as strings (`"form"`, `"input"`, `"tree"`, `"message"`; effects `"ask"`, `"confirm"`), which older hosts already turn into `Unsupported` or skip.
- **The plugin still never draws and never reads a key.**

### 6.4 Slots in built-in tabs

```rust
#[non_exhaustive] pub enum Slot { EntityCard, StatusItem, TrafficColumn, CastSettingsSection }
pub trait SlotProvider: Send + Sync {
    fn slots(&self) -> Vec<SlotDecl>;                         // which slots, a title each
    fn fill(&self, slot: &SlotDecl, about: SlotSubject) -> SlotContent;
}
#[non_exhaustive] pub enum SlotSubject { Entity(EntityRef), None, Exchange(HistoryId), Bytes(Vec<u8>) }
#[non_exhaustive] pub enum SlotContent { Lines(Vec<(String, StyledLine)>), Cell(StyledLine), Nothing }
impl Registrar<'_> { pub fn slot(&self, p: Arc<dyn SlotProvider>) -> Result<SlotNotifier, PluginError>; }
```

| Slot | Subject | What hexe draws | Cap | Needs | Order |
|---|---|---|---|---|---|
| Entity card section | an entity | a section `◇ <plugin> · <title>` of label/value lines at the end of the card | 8 lines, 2 sections per plugin | nothing new | **first** (`PC5`) |
| Status-line item | none | one cell group on the right, first to give way | 16 cells, 1 per plugin, 4 shown | WP-03 for the final placement | second (`PC5`) |
| Traffic column | a history id | an optional column, off by default, picked in the column menu | 24 cells | the shared table | after P0.6 / WP-02 |
| Cast Settings section | selected bytes (≤ 64 KiB) | a section under hexe's own decodings | 16 lines | Cast Settings | after Cast Settings |

Pull model: hexe asks off-thread for what is on screen, caches per subject, shows nothing while it waits; the plugin invalidates through the notifier. A slot never takes focus and has no keys of its own; an action on it is the plugin's context-menu contribution, as today.

### 6.5 Global commands

```rust
pub struct CommandDecl { pub id: String /* [a-z0-9_]{1,32} */, pub title: String, pub hint: String,
                         pub key: Option<String> /* suggestion, shown, never auto-bound */ }
pub trait CommandProvider: Send + Sync {
    fn commands(&self) -> Vec<CommandDecl>;
    fn run(&self, id: &str, cx: &MenuContext) -> ViewResponse;      // effects allowed: the user asked
}
impl Registrar<'_> { pub fn command(&self, p: Arc<dyn CommandProvider>) -> Result<(), PluginError>; }
// hexe-tui: Action::PluginCommand { plugin: String, command: String }   id "plugin.command"
```

- **Palette**: one runtime row per command, `◇ <plugin>: <title>`, category Extensions, with its live key. Exempt from the static action list like `PluginMenuItem`.
- **Keymap** (D8): table `[plugincmd-<key>]`, entries `<command id> = "<chord>"`. Bound by the user only. A plugin's suggested key is shown in Extensions and in the palette row's hint; it is **not** bound automatically, because a global chord would shadow every context. The table of a plugin that is not loaded is kept, like view tables.
- **Space menu**: a `◇ Plugins` group at the end of the App column, no letters (a plugin's titles cannot be promised free ones), at most 6 rows then `more in the palette`.
- **Caps**: 16 commands per plugin, 128 in all.
- **Rule 3**: key → keymap → `Action::PluginCommand` → `apply_global` → engine → the plugin's worker. The answer's effects travel the existing `PluginViewEffects` path.
- **Rhai**: `fn commands()` returns `[#{ id, title, hint, key }]`; `fn run_command(id, cx)` returns `#{ effects: [...] }`. `cx` is the map `context_menu(cx)` already gets.

**As built (PC3).** Core: `plugin/command.rs` (types, `CommandError` with the
refusal texts, `clean_text`, `PluginRegistry::{register_command, commands,
command_refusals, run_command}`), `plugin/rhai_commands.rs`; `Surface::Command`
for faults; `API_VERSION` 1.5. A duplicate cleaned title gets ` · <id>`. TUI:
the run goes to the plugin's TV3 worker (`engine/plugin_views.rs`,
`Ask::Command`); the engine announces `EngineNotice::PluginCommands` (with each
plugin's fault and loading state, sent when the set changed) and answers
`EngineNotice::PluginCommandDone` (`Done(effects)` / `Failed(text)` /
`Dropped` when the registration changed meanwhile, the queue was full or the
plugin went). The app keeps one run per plugin (`tools/plugin_tab/commands.rs`,
included in `app.rs`), refuses a second with a toast, and carries the effects
out through the same function a view's answer uses (`carry_out_effects`, split
out of `run_view_effects`; a command needs no tab on screen). Its `cx` is the
selection of the focused editor, else an empty list-row context. Keymap:
`keymap/plugin_cmd.rs`; the live commands sit in the `[global]` index (a
built-in `[global]` chord wins and is warned about at load, an inner context's
binding shadows the command only inside it). The Space menu's cue row is
`Action::PluginCommand` with an empty plugin (no new action id). The status
line's busy segment rides the middle segment at the width that shows the
Oracle indicator; while the Space cursor is on a command row the status line's
title reads `◇ <plugin> · <hint>`. Extensions: `↑`/`↓` in the detail pane move
a command cursor, Enter runs it, the context menu has `Copy keymap line`.

### 6.6 Storage

```rust
pub enum StoreScope { Project, User }
impl Registrar<'_> { pub fn store(&self, scope: StoreScope) -> Result<PluginStore, PluginError>; }
impl PluginStore {
    pub fn get(&self, key: &str) -> Option<serde_json::Value>;
    pub fn set(&self, key: &str, value: Option<serde_json::Value>) -> Result<(), StoreError>;  // None removes
    pub fn keys(&self) -> Vec<String>;
}
```

- **Caps**: 256 keys, key 64 bytes, value 64 KiB, 1 MiB per store, nesting depth 16. A write over a cap is an error to the plugin, never a cut.
- **On disk**: project scope `<project>/plugins/<key>/store.json`; user scope `<data dir>/plugins/<key>/store.json` (`directories` data dir, beside the other hexe data). Mode 0600, written atomically off the UI thread, at most once a second, flushed on unload and on quit.
- **Format**: `{ "format": "hexe.plugin-store/v1", "plugin": "<id>", "entries": { … } }`. A file with another format tag or over 1 MiB is refused and left alone; the plugin sees an empty store and Extensions says why.
- **Lifetime**: survives reload, unload and restart. A store whose plugin is not loaded is never touched. Extensions offers `Delete stored data` per plugin and scope, with a confirm.
- **No project open**: the project store is refused with a reason; the user store works.
- **Rhai**: `store_get(scope, key)`, `store_set(scope, key, value)` with scope `"project"` or `"user"`. `state_get`/`state_set` keep their meaning (session only, emptied on reload). As with `state_set`, a write inside `view(id)` is refused.

**As built (PC2).** `SettingsSvc` sets the store roots when the engine
starts (`<project>/plugins`, `<data dir>/plugins`), writes dirty stores at
most once a second on the blocking pool, and once more on shutdown (the
engine is per project, so a project switch is a shutdown). Extensions shows
`stored` per scope with one confirm per delete
(`extensions.delete_store.project` / `.user`); a file hexe cannot read is
left alone and can be deleted the same way. Review fixes: stores are read
at registration (never by a store call, which may run on the UI thread) and
again when a folder moves; secrets (keychain account `plugin/<plugin
id>/<field>`, correcting D10's `<key>`) and stores are owned by the plugin
id, so two ids folding to one key never share either, and Delete never
removes another plugin's file; file reads, writes and deletes take turns
so a delete is never undone by a flush.

### 6.7 Manifest

```toml
# <config>/plugins/acme-oast/plugin.toml
[plugin]
id          = "acme.oast"          # [a-z0-9_.-]{1,64}; not "script.*", not "hexe.*"
name        = "Acme OAST"
version     = "0.3.0"
api         = "1.6"
description = "Oracle provider for Acme's interaction server"
runtime     = "rhai"               # "process" from PC8
entry       = "main.rhai"
capabilities = ["oracle.provider", "net:oast.acme.example"]

[settings]
title = "Acme OAST"
[[settings.field]]
key = "server"; label = "Server"; kind = "text"; default = "oast.acme.example"
[[settings.field]]
key = "token";  label = "Token";  kind = "text"; secret = true

[[oracle]]
name = "acme"; title = "Acme OAST"
```

- `deny_unknown_fields`, at most 64 KiB, at most 64 files and 4 MiB per plugin directory, never panics on a hostile file (property test). Written on separate lines in real files; `;` above is for space.
- **Before any code runs**, Extensions lists the plugin (name, version, API, requested capabilities, declared surfaces) and Settings lists its section. What the code later registers must be a subset of what the manifest declares for settings, capabilities and providers; more is refused.
- **A bare `<stem>.rhai`** keeps working as an implicit manifest: id `script.<stem>`, API 1.2 (D9), no capabilities, settings from `fn settings()` at load.
- `PluginSource` gains nothing: a directory plugin with `runtime = "rhai"` is `Rhai`. `Process` is added in `PC8` (the enum is `Copy` and matched in-tree only).

**As built (PC6).** Core: `plugin/manifest.rs` (`parse_manifest`: the key sets are checked by hand against fixed lists, so every refusal is the exact §13.3 reason; `[settings]` goes through the same `rhai_fields` reader as `fn settings()` via a TOML→`Dynamic` conversion; property tests over any bytes, near-manifests and deep nesting), `plugin/package.rs` (`scan_dir`, `read_package`, `hash_files`: SHA-256 over the tag `hexe.plugin-hash/v1\0`, then per file sorted by path bytes its kind byte, path length, path, content length, content). **Symlinks are never followed**: one inside the folder is hashed by its target text (kind `L`), a symlinked `plugin.toml` or entry is refused as outside the folder, FIFOs, sockets and devices are refused unread, and a file is opened after `lstat` and checked against `fstat` (dev, inode) so a swap between the two is refused. The plugin is compiled from `Package::entry_source`, the very bytes hashed. `rhai_bridge::load_rhai_with` registers the manifest's section for a script with no `fn settings()`. TUI: `engine/plugin_packages.rs` holds the scan, the grants and the hash each loaded directory plugin runs, behind one mutex never held across I/O or plugin code; all of it runs on the plugin threads. `extensions.load` loads directory plugins that ask nothing or are answered for their current files; one that asks is only listed. Changed files on a reload of a gated plugin with no answer unload it (`files changed · enable to review`).

### 6.8 Capabilities with consent

| Capability | Lets the plugin | Asked |
|---|---|---|
| (none) | everything a plugin can do today, plus settings, storage, commands, view kit v2, slots | no |
| `history.read` | query past exchanges (bounded digests, then bytes by id) beyond what its hooks saw | yes |
| `secrets` | read its own secret settings from the keychain | yes |
| `oracle.provider` | be chosen as the Oracle backend: sees every payload and every interaction | yes |
| `net:<host>` (≤ 8, exact names, no wildcard) | have hexe send its requests to that host (6.10) | yes, each host named |
| `send` (D2, `PC9`) | ask hexe to send one request to a target, after hexe's confirm | yes |
| `exec` (`PC8`) | run as a program of its own | yes, with the command line shown |

- **Asked on first enable**: hexe's own dialog, each capability in one plain sentence, `[ Cancel ]` default, `[ Enable without these ]`, `[ Grant and enable ]`.
- **Persisted** in `<state dir>/plugins/grants.toml` (machine-local, 0600), per plugin id: the SHA-256 over every file of the plugin, the granted set, and `autoload` (D3). A changed hash forgets the grants and autoload and asks again.
- **Shown** in the Extensions detail: requested, granted, refused, with `Revoke`.
- **Ungranted registration**: refused with the reason `needs <capability> · not granted` (the refused-view pattern), never a fault. A bare script has no manifest, so a gated registration from it is refused with `needs a plugin.toml`.
- **Native plugins** declare through a new defaulted `Plugin::capabilities()`. Decided 2026-12-12: a native that declares `secrets` holds it without a dialog (it is compiled into the hexe binary the user already runs) and is listed with it in Extensions; one that does not declare it is refused (`needs secrets · not granted`). No other capability is granted to a native yet.

```rust
#[non_exhaustive] pub enum Capability { HistoryRead, Secrets, OracleProvider, Net(String), Send, Exec }
pub trait Plugin { fn capabilities(&self) -> Vec<Capability> { Vec::new() } }   // new, defaulted
```

**As built (PC6).** Core: `plugin/capability.rs` (parse, display, the §13.4 sentences and §13.5 hints, `available()` false for `send`/`exec`), `plugin/grants.rs` (`GrantStore`: `<state dir>/plugins/grants.toml`, format tag `hexe.plugin-grants/v1`, strict parse that fails closed, ≤ 1 MiB and 256 entries, atomic 0600 writes through `project::fsutil::write_atomic`, never written over an unreadable file), `plugin/access.rs` (per-plugin `PluginAccess` in the registry; `gate` records refusals with counts, at most 16 reasons). The `state dir` is hexe's data directory, the one `--data-dir` moves (beside `tutorial.toml`). **Wired gates:** only `secrets` has a surface today (`SettingsHandle::secret`, Rhai `setting_secret`); `history.read`, `oracle.provider` and `net:` have their gate ready for PC7. The settings **subset rule** is enforced in `Registrar::settings`. **Bare scripts and `secrets` (user decision 2026-12-12, QA-2724; corrects PC2's unreleased behaviour):** every plugin's secret read goes through the gate. A bare script holds nothing (D9): `setting_secret` answers `()` and a `secret: true` field of its `settings()` is left out of its section (a section left with no field is refused), each recorded as `needs a plugin.toml`, never a fault. **Native plugins:** one that declares `secrets` in `Plugin::capabilities()` holds it without a dialog (it is part of the hexe binary) and Extensions lists it (`access ✓ secrets built in`); one that does not is refused `needs secrets · not granted`. No other capability is granted to a native yet. The settings subset rule compares each field's key, kind and `secret` mark with the manifest's. A plugin folder holds at most 64 folders (8 deep) besides its 64 files. Revoke withdraws in the registry at once and rewrites the entry (hash and autoload unchanged).

### 6.9 Provider surfaces: `OracleProvider`

```rust
pub struct OracleProviderMeta { pub name: String /* [a-z0-9_]{1,32} */, pub title: String }
pub trait OracleProvider: Send + Sync {
    fn meta(&self) -> OracleProviderMeta;
    /// Built from the plugin's settings (6.2). A native plugin returns its own backend.
    fn backend(&self, settings: &SettingsHandle) -> Result<Arc<dyn OastBackend>, OastError>;
}
impl Registrar<'_> { pub fn oracle_provider(&self, p: Arc<dyn OracleProvider>) -> Result<(), PluginError>; }
```

- **Selection**: `[oracle] backend = "plugin:<id>/<name>"`. `OracleBackend` stays; config parses into `OracleSel::{Builtin(OracleBackend), Plugin { plugin, name }}`. Settings › Oracle lists registered providers after the built-ins as `◇ <title>`. The provider's own fields are the plugin's settings section; the Oracle section links to it.
- **Never a silent fallback.** Provider not loaded, not granted, or failing to build: Oracle is **off** with the reason on the Oracle tab. Hexe never switches to another backend on its own, so a payload never goes to a server the user did not pick.
- **Engine**: the choice maps to the existing `OastBackendChoice::Custom`. Poller, store, filter and the Oracle tab are unchanged.
- **Scripted providers** (Rhai, later process) do not implement `OastClient`. Core's `ScriptedBackend` adapter does, and owns the secret key, correlation ids, client state and the interaction buffer. The script supplies five pure functions; hexe does the I/O through 6.10:

| Rhai function | Returns |
|---|---|
| `oracle_providers()` | `[#{ name, title }]` |
| `oracle_register(name, cfg, session)` | a request map (or `()` when the server needs none) |
| `oracle_payload(name, cfg, session, id)` | the payload host name for a correlation id; pure, no I/O |
| `oracle_poll(name, cfg, session)` | a request map |
| `oracle_parse(name, cfg, session, response)` | `[#{ id, protocol, remote, at, raw }]`, capped at 1000 per poll |

- **Threat model.** The provider learns every payload hexe mints and every interaction: protocol, source address, time, raw DNS/HTTP/SMTP content. That content can hold cookies, tokens and internal host names of the target (`docs/ORACLE.md:31`). A malicious or broken provider can also invent interactions (false findings) or drop them (missed findings), and its server operator sees the same data. Therefore: `oracle.provider` is granted by name in the consent dialog with exactly that sentence; choosing a plugin backend in Settings asks once more, naming the plugin and the granted hosts; interactions from a provider carry `◇ <plugin>` on the Oracle tab and in findings evidence; the adapter validates and caps what the script returns (unknown correlation ids dropped and counted, sizes capped, timestamps clamped); the script never sees the secret key; scope and send paths are untouched because a provider does not send to targets.
- **Later provider candidates** (same boundary, not designed here): tool-output importer into the graph, findings exporter, Ritual payload source, Apprentice tool.

### 6.10 Runtimes

| | (a) Process, JSON-RPC over stdio | (b) Host-performed fetch for Rhai | (c) WASM |
|---|---|---|---|
| Isolation | OS process; network namespace wrapper where available (the PDF worker's `bwrap`/`unshare` pattern), rlimits, no inherited fds | the script stays in the Rhai sandbox and never holds a socket; hexe sends to granted hosts only | strong in-process sandbox |
| Kill-ability | SIGKILL of the process group: a stuck plugin is finally killable (a stuck native call is not, tabs-and-views §6.6) | nothing to kill: script calls stay under the 250 ms budget, requests have a host-side timeout | fuel/epoch interruption |
| Packaging | any language; the user installs a program | one directory, no build | needs a toolchain; a runtime crate in hexe (large, MSRV risk at 1.88) |
| Qubes use | the command line is the operator's: it may be a program that forwards stdio to another qube. Hexe knows only "an executable and its pipes"; nothing Qubes-specific in the repo | runs in hexe's qube; reaches only granted hosts through hexe's network | runs in hexe's qube |
| Oracle provider | full `OastClient` semantics over RPC through the same `ScriptedBackend` adapter; the process may hold a long connection | enough for poll-based servers (register, poll, parse) | like (b), with more compute |
| Cost | protocol, framing caps, lifecycle, sandbox, docs | small: one request path over `net::Client` | high, and a new dependency |

Recommendation (D1): **(b) inside `PC7`, (a) as `PC8`, (c) not now.**

**Fetch contract (b).** A script never waits. Effect `#{ kind: "fetch", id: 7, request: #{ method, url, headers, body } }` from a user-triggered answer, or a request map returned by an `oracle_*` function. Hexe checks the host against the granted `net:` list (exact match, redirects not followed), allows `http://` only to a literal loopback address (QA-3018: a token or interaction data never travels in clear; a name that resolves to loopback does not count), sends through its own client (never the proxy listener, no cookies, 5 s timeout, 2 MiB answer cap, 60 requests a minute per plugin), and calls `fn on_fetch(id, response)` later, under the normal budget. Fetches are **not** target traffic: a host that is in the project's scope is refused for `net:` (`in scope · use send`), so fetch cannot be used to reach a target around scope, rate limits or the request budget. The same holds for addresses (QA-3014): a name is resolved once, every address it resolves to is checked, and hexe dials the checked address (no second resolution); loopback, link-local, private, shared, unique-local, unspecified, multicast and broadcast addresses are refused unless the grant names that IP literally; in-scope IPs and hexe's own listeners always are. Every fetch is a line in the Extensions activity log.

**Process contract (a), outline.** Newline-delimited JSON-RPC 2.0 (the Apprentice MCP server's framing and 1 MiB line cap, `hexe_core::apprentice::protocol`), hexe is the client. Methods mirror the Rhai functions one to one (`views`, `view`, `on_view_event`, `settings`, `commands`, `run_command`, `oracle_*`, …), so the corpus of Rhai contracts is the protocol's test plan. Per-call timeout, then kill. Details are a design note at the start of `PC8`. That note is [`plugin-process-runtime.md`](plugin-process-runtime.md) (2026-12-15, open questions O1–O7).

### 6.11 What the view kit shares with the UI overhaul and P0.6 (D6)

| Shared thing | Owner | Must land before |
|---|---|---|
| Table (column fitting, one flex column, cuts) | WP-02 `ui/kit/table.rs` = the P0.6 shared table: **one component** | Traffic-column slot; the plugin Table pane moves onto it when it exists |
| Form widget | `PC2` creates `ui/kit/form.rs` in the layout kit's folder | `PC2` itself; WP-02 adopts it |
| Context line (switcher, filter field, count) | WP-03 | the final look of sub-views and the Input-as-filter in `PC4`; until then they draw in the tab's own context row (`plugin_tab/render.rs`) |
| Entity rows, pivots | WP-08 | `entity` on rows (WP-18 item, stays in WP-18) |
| Outbound confirm | WP-06 | `PC9` |
| Style roles, empty states, consequences | WP-18 | independent; additive in the same way (new variants, `view_extras`) |

WP-18 keeps: entity rows, style roles, empty states, consequences, the reference look. WP-18 loses to this plan: the filter field (`PC4`), sub-views (`PC4`), the `VIEW_API_VERSION = 2` bump (D7).

### 6.12 Plugin tools (PC10, added 2026-12-16)

A plugin declares **tools**: pure sandboxed computation the user runs as a job
(`Permute subdomains`, `Decode this list`). A plugin tool is a job kind that
calls into the plugin on a worker thread instead of spawning a process. Engine
surface, Rhai bridge, tests and docs only; the Jobs tab TUI integration is a
follow-up.

**Six binding decisions** (logged in `docs/design/decisions.md`):

1. **Rhai-native only.** No external binary declaration from plugins, not even
   behind a capability: a plugin never declares binary + args and never routes
   arbitrary process execution through consent. External tools remain
   `config.toml`-only (`[tools.<id>]`). PC7's host-performed fetch speaks HTTP(S)
   only, to granted hosts, and does not change this trust class; fetch is **not**
   wired into tools in v1.
2. **No capability in v1.** The Rhai sandbox is the security boundary, as for
   Transmuter ops (TX-T10): no process, network or file access; the op, time
   and memory budgets apply.
3. **Never auto-runs.** Every tool run is one explicit user action (rule 9).
4. **Scope cage.** Input `"hosts"` receives only hosts whose `TargetPolicy`
   decision is `Allowed`. The public registry dispatch requires a policy; a
   jobs request defaults to `AlwaysConfirm`, never `AlwaysAllow`. A nonempty
   host set with no allowed host is refused before provider dispatch. Hexe
   mediates and shapes all input; plugins never read history directly.
5. **JSON-RPC-mirrorable.** `tools()` and `tool_run(id, input, args)` are pure
   data-in/data-out (§6.10): each call uses a fresh sandbox and empty scope
   with no settings, secrets, stores, state, linked views or callbacks. Every
   value is explicit in `input`/`args`; a hidden function call is an error,
   never a hidden read or write. No value requires a handle that cannot later
   be expressed as newline-delimited JSON-RPC params/results.
6. **Engine-only.** Lines go to job scrollback and findings go to drafts, full
   stop. Plugin tool output is **not** filed into the Map in v1;
   `JobImport::Filed`/`MapFiled` is for external tools and out of scope.

**Contract.**

```rust
pub struct ToolDecl { pub id: String /* [a-z0-9_]{1,32} */, pub title: String /* cleaned ≤32 */,
                      pub hint: String /* cleaned ≤80 */, pub input: ToolInput, pub args: Vec<FieldSpec> }
pub enum ToolInput { Hosts, Exchanges, Selection, None }   // "hosts" | "exchanges" | "selection" | "none"
pub struct ToolInputData { pub hosts: Vec<String>, pub exchanges: Vec<String>, pub selection: Option<String> }
pub type ToolArgs = HashMap<String, FieldValue>;
pub struct ToolOutput { pub lines: Vec<String>, pub findings: Vec<PluginFinding> }
pub trait ToolProvider: Send + Sync {
    fn tools(&self) -> Vec<ToolDecl>;
    fn refused_tools(&self) -> Vec<(String, ToolError)> { Vec::new() }
    fn run(&self, id: &str, input: &ToolInputData, args: &ToolArgs) -> ToolOutput;
}
impl Registrar<'_> { pub fn tool(&self, p: Arc<dyn ToolProvider>) -> Result<(), PluginError>; }
```

- **Rhai**: `fn tools()` returns `[#{ id, title, hint, input, args: [ <field map> ] }]`
  (field maps through the same `rhai_fields` reader as settings and operation
  arguments); `fn tool_run(id, input, args)` returns
  `#{ lines: [ … ], findings: [ … ] }`. The `input` map follows the
  declaration: `#{ hosts: […] }`, `#{ exchanges: […] }`, `#{ text }` for
  selection, `#{}` for none. `args` is a map of field values. A script that
  defines `tools()` but not `tool_run(id, input, args)` fails load with a
  clear reason; `tools()` failing or returning a non-array fails the load.
  The whole Rhai-bounded declaration array is processed, so malformed early
  entries cannot hide a valid tail. An absent optional `title`, `hint` or
  `input` takes its default; a present non-string value (including a
  non-string `id`) refuses that entry with `ToolError::BadArg`, while valid
  siblings stand.
- **Refused, not faulted**, as every PC surface: a bad id, a duplicate, a cap
  or a bad argument spec is recorded with its reason; the plugin's other tools
  and surfaces stand. Each registration generation owns a bounded 64-row
  refusal log and its overflow accounting. When it fills, one
  `RefusalOverflow(count)` row accounts for every omitted row in that
  generation instead of silently dropping them. Live generations keep only
  their own rows. Direct handle drop destroys exactly that generation;
  simultaneous handles cannot expose one another's dropped rows. Each host
  ticket has one shared result payload and a one-shot run claim behind a
  `Pending → Accepted | Cancelled` cohort. `PluginHost::finish` accepts only
  when the result ticket, plugin, registry and shared origin match the current
  pending entry; a mismatched pair is rejected without taking its payload or
  cancelling its generation. Only acceptance permits loaded-but-disabled
  suspension, and accepted validity is terminal for stale-result drops. The
  first pending/owner result cancels only its own cohort on abandonment;
  duplicate run handles are non-owning on drop. Unload cancels pending tickets
  before a late run. Cancelled runs skip access creation and tool storage, and
  cancellation destroys every owned slot, refusal and overflow log. Access
  ownership is ticketed so an older cancellation cannot erase a newer
  generation's record; an access preset alone never revives dropped rows.
  Unload/reload and re-registration start fresh. Script errors, budget
  overruns and wrong outer result shapes in `tool_run` panic inside
  containment, producing plugin FAULTED like `run_command`; a fault disables
  only that plugin.
- **Hexe mediates all input** (decision 4): the single registry dispatch
  validates arguments against the declared `FieldSpec`s (`FieldSpec::validate`
  / `clamp` at registration, the one `parse_json` validator at run; missing
  non-required arguments are filled with their default), shapes native and
  Rhai input to the declaration, and cages `hosts` through the required scope
  policy before anything reaches the provider. Target parsing, normalization
  and authority checks are shared with other engine tools; invalid targets and
  `FUZZ` authorities fail closed. Mixed input dispatches only the allowed
  subset and reports dropped hosts; an all-dropped nonempty set returns
  `ToolCallError::ScopeDenied` without calling the provider.
- **Output**: lines are cut to ≤ 4096 lines and ≤ 512 bytes a line (character
  boundary cuts), then stream through the jobs redaction path into a bounded
  `Scrollback`; findings become `FindingDraft`s (decision 6: drafts, never
  stored, never filed into the Map). A non-map result or a present non-array
  `lines`/`findings` field is a wrong **outer** shape and faults. Inside those
  arrays the general malformed-element rule applies: non-string lines and
  finding elements that are not maps with a string `title` are skipped while
  valid siblings survive. Optional finding fields use the shared Rhai
  readers' defaults; they do not turn an element-level type error into an
  outer-shape fault.
- **Caps**: 8 tools per plugin, 64 in all; title ≤ 32 and hint ≤ 80 characters
  (cleaned with `clean_text`, cut never refused); id `[a-z0-9_]{1,32}`; the
  `fold_plugin_id` config-key collision check follows `command.rs`. Title
  clash handling reserves room for ` · <id>` before cutting the base. If the
  id is too long for that suffix, a deterministic id/numeric fallback is
  checked for uniqueness; the final cleaned title is always unique within the
  plugin and at most 32 characters, or the entry is refused.
- **Engine caller in PC10**: an explicit engine caller builds
  `jobs::PluginToolRequest`, supplies mediated input, validated-data `args`
  and a scope policy, then calls `jobs::PluginToolJob::start` once for the
  user's action. `PluginToolRequest::new` defaults to `AlwaysConfirm`;
  `AlwaysAllow` is only an explicit trusted-automation/test choice. The
  worker calls the same scoped registry dispatch and routes lines/drafts as
  above. Manifest settings are **not** implicit tool arguments; a tool that
  needs a value declares it in `ToolDecl.args` and receives it in `args`.
- **Later**: the Jobs tab rows, an `Action` per run (rule 3), one run per
  plugin at a time, and the JSON-RPC mirror of `tools` / `tool_run` come with
  the TUI follow-up and PC8 (§6.10 (a)). No Jobs row or Action is implied by
  the PC10 engine surface or its examples.

## 7. Proof

### 7.1 A Rhai plugin with two settings and a form

File `<config>/plugins/tagger.rhai` (a bare script; no manifest needed because nothing is gated):

1. `fn settings()` returns the section:
   `#{ title: "Tagger", fields: [ #{ key: "prefix", label: "Tag prefix", kind: "text", default: "todo" }, #{ key: "limit", label: "Rows kept", kind: "int", min: 10, max: 5000, default: 200 } ] }`.
2. `fn views()` returns one view with two panes: `[#{ id: "tagger", title: "Tagger", panes: [#{ title: "Add", kind: "form" }, #{ title: "Tags", kind: "list" }] }]`.
3. `fn view(id)` returns the model: the form pane `#{ kind: "form", submit: "Add", fields: [#{ key: "host", label: "Host", kind: "text", required: true }, #{ key: "note", label: "Note", kind: "text" }] }` and the list built from `store_get("project", "tags")`.
4. `fn on_view_event(id, ev)`: on `ev.kind == "submit"`, read `ev.values.host`, prepend `setting("prefix")`, cut the list to `setting("limit")`, `store_set("project", "tags", list)`, return `#{ effects: [#{ kind: "notice", text: "Tagged" }] }`.
5. Optional: `fn on_settings_changed(keys)` re-cuts the list when `limit` changed.

In hexe: `extensions.load`. The tab `◇ Tagger` appears; Settings shows `Plugins › ◇ Tagger` with two rows; editing `limit` writes `[plugins.script-tagger] limit = 100` and nothing else in the file; the tags survive a restart. No Rust, no hexe change, no consent prompt.

### 7.2 An Oracle provider plugin

Directory `<config>/plugins/acme-oast/`:

1. `plugin.toml` as in 6.7: id `acme.oast`, `api = "1.7"`, `capabilities = ["oracle.provider", "net:oast.acme.example"]`, the `server` and `token` fields, one `[[oracle]]` entry `acme`.
2. `main.rhai`:
   - `fn oracle_providers()` returns `[#{ name: "acme", title: "Acme OAST" }]`.
   - `fn oracle_register(name, cfg, session)` returns `#{ method: "POST", url: "https://" + cfg.server + "/register", headers: #{ authorization: setting_secret("token") }, body: session.public_id }`.
   - `fn oracle_payload(name, cfg, session, id)` returns `id + "." + cfg.server`.
   - `fn oracle_poll(name, cfg, session)` returns the `GET …/poll?id=…` request map.
   - `fn oracle_parse(name, cfg, session, response)` maps the JSON answer to `[#{ id, protocol, remote, at, raw }]`.
3. In hexe: `extensions.load` lists `Acme OAST` with its two requested capabilities before any code runs. Enable asks for the grant, naming `oast.acme.example` and the sentence about interactions.
4. Settings › `Plugins › ◇ Acme OAST`: set the server; the token goes to the keychain.
5. Settings › Oracle › Backend: pick `◇ Acme OAST`; confirm. `config.toml` now holds `[oracle] backend = "plugin:acme.oast/acme"` and `[plugins.acme-oast] server = "…"`.
6. The Oracle tab shows the provider's name and health; payloads end in the server's name; interactions arrive marked `◇ acme.oast`.

Editing `main.rhai` later changes the hash: the grant is gone, Oracle is off with `provider not granted`, and hexe asks again on the next enable.

## 8. On-disk and config formats (summary)

| What | Where | Written by |
|---|---|---|
| Plugin settings | `config.toml` `[plugins.<key>]` | Settings, J5 span writer |
| Project override (D11) | `project.toml` `[settings.plugins.<key>]` | the user, by hand |
| Plugin secrets | OS keychain, service `hexe`, account `plugin/<plugin id>/<field>` | Settings |
| Command keys | `keymap.toml` `[plugincmd-<key>]` | the user; Settings › Keymap later |
| View keys, layouts (unchanged) | `[plugin-<plugin>-<view>]`, `[layout.plugin-<plugin>-<view>.*]` | as today |
| Oracle provider choice | `config.toml` `[oracle] backend = "plugin:<id>/<name>"` | Settings |
| Store, project | `<project>/plugins/<key>/store.json` | engine, 0600, atomic |
| Store, user | `<data dir>/plugins/<key>/store.json` | engine, 0600, atomic |
| Grants, hashes, autoload | `<state dir>/plugins/grants.toml` | engine, 0600, atomic |
| Directory plugin | `<config>/plugins/<dir>/plugin.toml` + entry file | the plugin author |
| Bare script (unchanged) | `<config>/plugins/<stem>.rhai` | the plugin author |

## 9. Phases

Every phase gate: `cargo fmt`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`, run by the agent and again by the main session. **From `PC2` on, the `PC1` corpus must pass with no corpus file and no pin edited.** One implementation commit per phase, then fix-round commits.

| Phase | Scope | API | Agents | Acceptance |
|---|---|---|---|---|
| `PC1` Corpus | `crates/hexe-core/tests/plugin_corpus/`: copies of the 7 `docs/examples/plugins/*.rhai`, the sources of the two Rhai demos, the graph example. Pins: each plugin's registered surfaces (all 12 kinds), view specs, keys, operations, graph declarations, models after a scripted traffic fixture; TUI snapshots of every corpus view at 80×24 and 120×40, classic and lens; the native demo's surfaces and views. A test holds each corpus file's SHA-256. All loaded as API 1.2 | 1.2 | impl, qa-engineer | Tests only, no product code. Changing a corpus byte fails a test. Pins taken at the current `main` |
| `PC2` Fields, settings, storage | `field.rs`, `ui/kit/form.rs` (recipe form moved), `SettingsRegistry` with built-ins behind the pin test, plugin sections, `[plugins.<key>]`, loader, notification, keychain secrets, D11 read path, `PluginStore` both scopes | 1.4 (SC2 took 1.3 first) | impl, qa-engineer, ux-engineer, qa-tester | Registry rows equal `SETTINGS` row for row; Settings snapshots unchanged; recipe form snapshots unchanged; a not-loaded plugin's table survives a write byte for byte; a plugin cannot name a key outside its table (test); store caps, restart, hostile store file; proof 7.1 steps 1 and 5 run |
| `PC3` Commands | `Registrar::command`, `Action::PluginCommand`, palette rows, `[plugincmd-<key>]`, Space menu group | 1.5 | impl, qa-engineer, ux-engineer, qa-tester | Keyboard and mouse run a command; an unbound suggestion is shown, not bound; a not-loaded plugin's table is kept; caps refused with a reason |
| `PC4` Forms, dialogs, Input | Form, Input, Tree, sub-views, Ask/Confirm, `Modal` on `PluginTab`, `view_extras` | next free minor | impl, qa-engineer, ux-engineer, qa-tester | Proof 7.1 runs end to end; `InputChanged` never carries effects; a dialog title cannot imitate hexe's; Cancel default; one dialog per plugin; clamp property tests extended |
| `PC5` Message pane, slots | `PaneModel::Message`, history id to hooks, entity card section, status-line item | next free minor | impl, qa-engineer, ux-engineer, qa-tester | The Message pane's menu is hexe's and the plugin hears nothing from it; a slow slot provider never delays a frame; slot text escaped and marked |
| `PC6` Manifest, capabilities | `plugin.toml`, directory plugins, grants file, consent dialog, Extensions detail, autoload with hash (D3) | 1.6 | impl, qa-engineer, ux-engineer, qa-tester | A hostile manifest never panics (property test); Settings and Extensions show a plugin before its code runs; a changed file asks again and stops autoload; an ungranted registration is refused, not a fault; a bare script behaves as before |
| `PC7` Oracle provider + fetch | `OracleProvider`, `OracleSel`, `ScriptedBackend`, host-performed fetch, Settings › Oracle picker | next free minor | impl, qa-engineer, ux-engineer, qa-tester | Proof 7.2 runs against a loopback server; no silent fallback (test); a provider cannot name a host outside its grant or inside scope; forged and oversized interactions are dropped and counted; `[oracle]` files of today parse unchanged |
| `PC8` Process runtime | design note first, then `runtime = "process"`, JSON-RPC, sandbox, kill | next free minor | impl, qa-engineer, qa-tester, dep-vetter if needed | A stuck process plugin is killed and its tab shows the fault; the Rhai corpus contracts pass over RPC with a reference process plugin; no inherited fds (test) |
| `PC9` Send effect (D2) | `ViewEffect::Send`, hexe's confirm, strict scope, rate cap, `ToolSource::Extension` row | +1 | all four | Depends on WP-06. Out-of-scope refused before any byte leaves; never without the confirm; never from a non-user event |

## 10. Proposed `PROJECT_CHECKLIST.md` items

Added to `PROJECT_CHECKLIST.md` on approval (2026-12-06):

```
## Phase PC — Plugin contributions (P1, added 2026-12-06 from the user's brief)  ·  design: `docs/arch/plugin-contributions.md`

- [ ] **PC1** — Frozen conformance corpus: copies of the example and demo plugins under `crates/hexe-core/tests/plugin_corpus/`, pins of their registered surfaces and view snapshots, a hash test that fails on any edit; no product code (design §9).
- [ ] **PC2** — Field vocabulary, settings contributions and storage: `hexe_core::field`, the shared form widget, `SettingsRegistry` with the built-ins behind a pin test, plugin sections in `[plugins.<key>]`, keychain secrets, per-plugin key-value stores; plugin API 1.4 (§6.1, §6.2, §6.6). `depends: PC1`
- [ ] **PC3** — Global plugin commands: `Registrar::command`, `Action::PluginCommand`, palette rows, `[plugincmd-<key>]`, Space menu group; API 1.5 (§6.5). `depends: PC2`
- [ ] **PC4** — View kit v2, part 1: Form, Input, Tree, sub-views, Ask/Confirm dialogs, `Modal` on `PluginTab`; API: next free minor (§6.3). `depends: PC2, WP-02`
- [ ] **PC5** — View kit v2, part 2: Message pane, history ids for hooks, entity card section and status-line item slots; API: next free minor (§6.3, §6.4). `depends: PC4, WP-03`
- [ ] **PC6** — Manifest and capabilities: `plugin.toml` directory plugins, consent on first enable, grants and hashes, autoload opt-in; API 1.6 (§6.7, §6.8). `depends: PC2`
- [ ] **PC7** — Oracle provider: `OracleProvider`, `[oracle] backend = "plugin:<id>/<name>"`, the scripted adapter, host-performed fetch to granted hosts; API: next free minor (§6.9, §6.10). `depends: PC6`
- [ ] **PC8** — Process runtime: design note, then JSON-RPC plugins over stdio with sandbox and kill; API: next free minor (§6.10). `depends: PC7`
- [ ] **PC9** — Plugin send effect: one request, hexe's confirm, strict scope, rate cap, history row. `depends: PC6, WP-06`
```

## 11. Tutorial-gate impact

| Phase | UX doc that gets the tutorial checklist | Expected answer |
|---|---|---|
| `PC1` | none (no interactive surface) | — |
| `PC2` | `docs/ux/settings.md` (new section "Plugin sections") | one row in the Settings chapter's last card (`Plugins` heading); no new step: the tutorial loads no plugin |
| `PC3` | `docs/ux/plugin-views.md` (commands) | `none` for steps; one last-card row naming `extensions.load` |
| `PC4`, `PC5` | `docs/ux/plugin-views.md` | `none` for steps; the headless tutorial test must stay green with the demo plugin loaded |
| `PC6` | `docs/ux/plugin-views.md` (consent), Extensions section | a first-visit tip on the Extensions tab only if ux-engineer asks for one; the consent dialog must never open during the tutorial |
| `PC7` | `docs/ux/oracle.md` | `none`; the tutorial's Oracle state is unchanged (`backend = "none"`) |
| `PC8`, `PC9` | their own UX notes | decided in those phases |

Process: every phase from `PC2` on fills the checklist section (`none` is valid, empty is not), and qa-tester plays any new step by keyboard and mouse.

## 12. Risks

1. **A "small" additive change alters an old plugin.** Mitigation: the `PC1` corpus, frozen and hashed, run in every later phase.
2. **Settings regress when the table becomes a registry** (263 `SectionId` sites). Mitigation: the row-for-row pin and unchanged snapshots; built-in sections keep their enum.
3. **Two field widgets drift apart again.** Mitigation: the recipe form moves to the shared widget in `PC2`, not later.
4. **Config writes to `[plugins.*]` raise new warnings and are refused by the dry run.** Mitigation: loader and first write in one commit (finding 4).
5. **Overlap with the UI overhaul** (WP-02, WP-03, WP-18 edit `view.rs` and `plugin_tab/`). Mitigation: D6 and D7 settled first; WP-18's text corrected; merge `main` before each phase.
6. **Consent fatigue.** Mitigation: only six gated capabilities; everything a plugin can do today stays ungated.
7. **A provider plugin leaks or forges interactions.** Mitigation: 6.9 threat model, the adapter's validation, the plugin mark on every interaction, no silent fallback.
8. **Fetch used to reach targets.** Mitigation: exact granted hosts, in-scope hosts refused, rate cap, activity log.
9. **Key folding collisions** (`a.b` and `a-b`) across settings, stores, keymap tables. Mitigation: one fold function, one "config key taken" refusal for all of them.
10. **Hash prompts on every edit annoy plugin authors.** Mitigation: the hash gates only grants and autoload; an ungated plugin reloads freely.
11. **The process runtime grows into a second plugin API.** Mitigation: its methods mirror the Rhai functions one to one; the corpus contracts are its tests.
12. **Branch base.** Work is on local `main`; the overhaul lane edits the same files. Mitigation: `PC1`–`PC3` first (no overhaul file), merge before each phase.
