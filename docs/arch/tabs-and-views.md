# Tabs and views: registry, descriptors, plugin tabs

Status: **Phase 0 design, waiting for approval.** Nothing is built yet.
Verified against local `main` at `b8bfb5d1` (branch `feat/tabs-and-views`) on 2026-11-26.
All paths are under `crates/hexe-tui/src/` unless they start with `hexe-core/`.

Goals:

1. Adding a built-in tab touches one module plus one registration line.
2. Per-tab knowledge lives in one place.
3. Native and Rhai plugins can add tabs at runtime.

## 1. Decisions needed before Phase 1

Each has a recommendation. Section 4 explains the conflicts behind them.

| # | Question | Recommendation |
|---|---|---|
| D1 | The brief says `TabId` replaces the raw index in `AppState.active` and `HitTarget`, and also that existing tests pass unchanged through Phases 1 and 2. Both cannot hold: about 650 test sites use `ToolId::X.index()`, `state.active`, `tools[i]` and `HitTarget { tool: usize }`. | Phases 1 and 2 keep those fields as `usize` holding the tab's slot number (`TabId.0`). A mechanical type switch to `TabId` is its own commit at the start of Phase 3 and edits tests without changing any assertion. |
| D2 | There is no Extensions lens. The 7 lenses are Traffic, Held, Map, Findings, Signals, Jobs, Apprentice. Extensions is a "place" (`shell/lens.rs:379`). | A plugin tab is a place by default: a `Go to <title>` row after Extensions. With `lens_hint` it is also a view in that lens's switcher. |
| D3 | New config keys for plugin tabs (new keys, no existing key changes). | Keymap table `[plugin-<plugin>-<view>]`, layout table `[layout.plugin-<plugin>-<view>]`. Bare TOML keys, so the J5 span writer needs no quoting support. The display and persistence form stays `plugin:<plugin>/<view>`. |
| D4 | The brief wants one commit per phase. The repo's definition of done produces review-fix and checklist commits. | One implementation commit per phase, then fix-round commits. No squashing. |
| D5 | `implementation-engineer` is defined around one `PROJECT_CHECKLIST.md` item. | Add checklist items `TV1`..`TV6` (one per phase; Phase 6 gets `TV6a`.. per capability group). |

## 2. Agents

> **Process note (2026-12-13):** the `qa-engineer`, `ux-engineer` and `qa-tester` agents named in this plan were retired by the harness change in `docs/design/decisions.md`. Read their rows as the checks each phase needs (fresh-eyes review where the diff is risky, UX review via the `hexe-tui-design` skill, a real-app run via `drive-the-tui`); one owner builds each item and checks it against `CLAUDE.md` "Definition of done".

| Agent | What it is for | Phases |
|---|---|---|
| `implementation-engineer` | Builds one checklist item: code, unit tests, doc touch-ups | 1 to 6, one invocation per phase (per capability group in 6) |
| `qa-engineer` | Reviews each diff, owns the test harness, may commit fixes with regression tests | 1 to 6, after each implementation |
| `ux-engineer` | UX specs and review of interactive surfaces, tutorial checklist | 3, 4, 5 (plugin tab look, keys, overflow, `docs/ux/plugin-views.md`) |
| `qa-tester` | Runs the real app by keyboard and mouse, files issues in `docs/qa/ISSUES.md` | 3, 4, 5; a smoke pass after 2 and 6 |
| `playtester` | First-time-user experience report | Not used. Optional once after Phase 5 |

No repo agent does architecture design, so Phase 0 (this document) was written in the main session. Plugin-author docs in Phase 5 go to `implementation-engineer` as doc touch-ups.

## 3. Current state: confirmed

| Claim | Verdict | Where now |
|---|---|---|
| `ToolId` is a closed enum of 16 tools; `ALL` fixes the order | Confirmed | `tools/mod.rs:87`, `ALL` at `:125` |
| `all_tools()` boxes one struct per `ToolId` | Confirmed | `tools/mod.rs:2438` |
| `AppState.tools: Vec<Box<dyn ToolView>>`, `active: usize` | Confirmed | `app.rs:467`, `:469` |
| All tools live for the whole session | Confirmed | built once at `app.rs:816` |
| Only `id`, `panes`, `panes_mut` are required | Confirmed | `tools/mod.rs:1166`, `:1184`, `:1187` |
| Two shells draw the same tools | Confirmed | `ui/tab_bar.rs`, `shell/lens.rs` |
| Key → chain → `Action` → `apply_action` → tool → `apply_global` | Confirmed | `chain` `app.rs:1491`, `apply_action` `:1931`, `apply_global` `:3746` |
| Tools do no I/O; they use `EngineHandle` or `AppRequest` via `ToolCx` | Confirmed | `tools/mod.rs:442` |
| `on_engine` runs on every tool | Confirmed | `app.rs:5252` |
| `ui::render(&AppState, &mut Frame) -> HitMap` is pure | Confirmed | `ui/mod.rs:62` |
| `Surface` has 5 variants, all data | Confirmed | `hexe-core/src/plugin/registry.rs` |
| Extensions is the smallest real `ToolView` | Confirmed | 465 lines, 14 trait methods overridden |

## 4. Current state: corrections

1. **`ToolView` has 97 methods**, lines `tools/mod.rs:1164-1862`. `render` and `on_layout` receive the tool's own tab index as a parameter.
2. **`PaneSet` is no longer flat.** It owns a `layout::LayoutTree` (PL1). Layouts are saved per view as `[layout.<tool>.<view>]` (PL2) through `layout_views`, `view_tree`, `view_pair`. A descriptor's `layout_key` names the tool part only.
3. **`PaneSpec` is `'static`.** `PaneSet.specs` is `&'static [PaneSpec]` and `focused_title()` returns `&'static str`. A plugin's pane titles are runtime strings. See 6.5.
4. **Keymap contexts are a closed `Copy` enum**, `keymap::Context`, 54 variants, with `Context::ALL`, `name() -> &'static str` and a static `KNOWN_CHAINS` table. Contexts come from `ToolView::tool_context()`, not from `ToolId`. A per-plugin-view context needs a new dynamic variant. See 6.4.
5. **There are only 6 `match`es on `ToolId` outside tool modules.** The real spread is static tables and index comparisons (section 5). The work is table-to-registry, not match-to-registry.
6. **The classic tab bar already scrolls on overflow** with markers on both sides (`ui/tab_bar.rs:37`, `strip`). Phase 5 only adds tests with more than 16 tabs.
7. **Only `tab.select.1`..`9` exist** (`SELECT_TAB_SLOTS`, `action.rs:649`), with hard-coded titles in `SELECT_TAB_TITLES` and a sync test. Plugin tabs sit at slot 16 and later, so they never collide with these ids.
8. **No Extensions lens exists** (D2). Lens tables are `LENSES` (7) and `VIEWS` (15), and `LensView` is a closed enum.
9. **`hexe_core::plugin::host::PluginView` already exists** (a row for the Extensions tab). The new TUI struct is named `PluginTab`. Core types live in `hexe_core::plugin::view`.
10. **`Purpose::Tool(ToolId)`** routes dialog answers back to a tool: 71 non-test call sites. Not in the brief's list.
11. **Three toasts hard-code slot numbers** (`{tab.select.8}`, `{tab.select.4}`, `Transmuter.index() + 1`): `tools/scry/mod.rs:1224`, `tools/ritual/mod.rs:719`, `tools/transmuter/mod.rs:1347`.
12. **Plugin hooks already run on an engine dispatch thread** under `contain::contained` (`engine/plugins.rs:410`), and Rhai calls run under an operation and time `Budget`. Plugin views reuse both.

## 5. `ToolId` use sites, by kind

Total: 1115 occurrences in 114 files. 608 are in tests. `crates/hexe-tui/tests/` and snapshots have none.

| Kind | Sites | Becomes |
|---|---|---|
| `match` on `ToolId`: `title` `tools/mod.rs:146`, `category` `:169`, `config_id` `:196` | 3 | Fields of `TabDescriptor`; the methods read the descriptor |
| Factory `all_tools` `tools/mod.rs:2442` | 1 | The registration site (stays, justified) |
| `match t.id()` → Settings section `app.rs:4144` | 1 | `TabDescriptor.settings_section` |
| `places()` `shell/lens.rs:391` | 1 | Derived from descriptors with no lens placement |
| Lens tables `LENSES`/`VIEWS` `.tool` `shell/lens.rs:114-271`, `Lens::opens` `:326`, `LensView::action` `:351` | 22 rows | `TabDescriptor.lens: Vec<LensPlacement>`; tables built from the registry |
| Rail and menus: `lens_count` `shell/app_rail.rs:37`, `BENCH_TOOLS` `:267`, `go_tool_rows` `shell/quick_menu.rs:491`, count and label tables `shell/app_quick.rs:152-176`, `:296-310` | about 40 | Descriptor fields (`bench: bool`) plus the existing `menu_count()` |
| Index comparisons `self.active == ToolId::X.index()`: `app.rs` 12, `app_quick.rs` 5, 6 other files | 24 non-test | `self.active_is(ToolId::X)`. Stay: each is an app feature tied to one built-in (for example the Apprentice leave confirm, `app.rs:3706`) |
| Typed dispatch `run_in(ToolId, ..)` `app.rs:4538` and `.tools.get(_mut)` (53 non-test) | about 55 | `registry.builtin(ToolId)` / `registry.get(TabId)` |
| `HitTarget::{Tab, Pane, PaneGutter, Row, Point}` carrying `usize` | about 254 incl. tests | Slot number in Phases 1 and 2, `TabId` from Phase 3 (D1) |
| `Action::SelectTab(usize)`, `TabNext`, `TabPrev` `action.rs:199-203`, `app.rs:3800` | 3 variants | `SelectTab(n)` = n-th tab in registry order; next/prev walk `iter_ordered` |
| `Purpose::Tool(ToolId)` `dialog.rs:76` | 71 calls | Stays. Plugin tabs open no dialogs in v1 |
| Config: `config_id()` at `app.rs:992`, `:3639`, `:3649`, `tutorial/app_tutorial.rs:312` | 4 | `TabDescriptor.layout_key` |
| Hard-coded slot toasts (correction 11) | 3 | `{tab.select:<key>}` resolved through the registry |
| Tutorial `tours_ready` `tutorial/app_live.rs:394` | 5 | Stays: tutorial data is about named built-ins |
| Tests | 608 | Unchanged in Phases 1 and 2 |

Remaining `match ToolId` after Phase 2: only the registration site.

## 6. Final design

### 6.1 Identity

```rust
// hexe-tui: tools/tab.rs
pub enum TabKey { Builtin(ToolId), Plugin { plugin: PluginId, view: ViewId } }
pub struct TabId(u32);   // slot number, never reused within a session
```

- `TabKey` string form: `proxy`, `plugin:<plugin>/<view>`. Parsing is the inverse.
- A built-in's slot equals `ToolId::index()`. Plugin tabs get slots from 16 up.
- A slot is never reused, so a stale `HitMap` or queued `Action` naming a removed tab resolves to `None` and does nothing.
- `PluginId` and `ViewId` are validated `[a-z0-9_]{1,32}` newtypes in `hexe-core`. A view with a bad id is refused at registration and reported as a plugin fault.

**As built (TV3).** Plugin ids already in use are `vendor.name` (`hexe.demo`, `script.<stem>`), so one rule for both ids does not fit:

- **Plugin id** in a tab key: `[a-z0-9_.-]{1,64}` (`hexe_core::plugin::view::valid_plugin_id`). There is no `PluginId` newtype: `PluginMeta.id` stays a `String`, and a plugin whose id is outside the rule loads as before but every view it offers is refused (`bad plugin id`).
- **View id**: `[a-z0-9_]{1,32}`, the `ViewId` newtype (`ViewId::new` fails for anything else, so a `ViewSpec` cannot hold a bad one).
- `TabKey`'s string form stays `plugin:<plugin>/<view>` and round-trips (`plugin:hexe.demo/hosts`); `tools/tab.rs` validates with the core functions.
- **Config key** (D3): `plugin-<plugin>-<view>` with every `.` of the plugin id written `-` (`view::config_key`, `TabKey::config_key`; the tab's `layout_key`). `a.b` and `a-b` fold to the same key, so the registry refuses a view whose key another plugin's view holds (`config key taken by <plugin>`). Nothing reads or writes a table under the key before TV4 (keymap) and TV5 (layout).
- **Caps** are enforced in core at registration: 8 views per plugin (over every `Registrar::view` call of the plugin), 32 plugin views in all. A refused view is not a plugin fault: it is recorded with its reason (`PluginRegistry::view_refusals`), sent with the set of views, listed in the Extensions detail and announced once by a toast. The other views of the plugin stand.
- `TabRegistry::unregister` drops empty slots at the end, so the slots do not grow with every plugin tab the session ever had; the next plugin slot still only grows, so no number is used twice.
- `ToolView::id()` has no value for a plugin tab (`ToolId` is the closed set of built-ins). `PluginTab::id()` answers `ToolId::Extensions`, and code that must know which **built-in** is active asks the registry's key instead: `TabRegistry::builtin_id(TabId)` / `AppState::active_builtin()` (`None` for a plugin tab). The lens menu's check mark, the verbs' origin tool, the pivot filter, `apply_layouts`, layout saving and the test kit's `App::active()` use it. `ToolView::plugin_spec()` (`None` for built-ins) is the one new trait method.

### 6.2 `TabRegistry`

```rust
pub struct TabEntry { pub id: TabId, pub key: TabKey, pub desc: TabDescriptor, pub view: Box<dyn ToolView> }
impl TabRegistry {
    pub fn register(&mut self, key: TabKey, desc: TabDescriptor, view: Box<dyn ToolView>) -> Result<TabId, TabError>;
    pub fn unregister(&mut self, id: TabId) -> Option<TabEntry>;
    pub fn get(&self, id: TabId) -> Option<&TabEntry>;      // also get_mut
    pub fn by_key(&self, key: &TabKey) -> Option<TabId>;
    pub fn builtin(&self, id: ToolId) -> Option<&dyn ToolView>;
    pub fn iter_ordered(&self) -> impl Iterator<Item = &TabEntry>;
    pub fn position(&self, id: TabId) -> Option<usize>;      // tab-bar position
}
```

- Storage is `Vec<Option<TabEntry>>` indexed by slot. `AppState.tools` keeps its name and gains `get`, `get_mut`, `len`, `iter`, `Index<usize>`, so existing call sites and tests compile unchanged.
- Caps: 32 plugin tabs in total, 8 views per plugin. Over the cap is a refused registration, shown in Extensions.
- Unregistering the active tab moves focus to Extensions and runs the normal `on_hide`/`on_show` path.
- The engine notice loop iterates the registry, so hidden plugin tabs stay current.

**As built (TV3, the D1 switch).** `AppState.active`, `HitTarget::{Tab, Pane, PaneGutter, Row, Point}`, `Action::SelectTab` and the `index` of `ToolView::render`/`on_layout` carry a `TabId`; `ToolId::tab()` gives a built-in's. The registration call is `register_with(key, desc, view)` (no form without a descriptor). `view(TabId)`/`view_mut(TabId)` give the view, `get(TabId)` the entry; the slot-number surface (`get(usize)`, `Index<usize>`, `len`) stays for code that walks slots or reaches a built-in by `ToolId::index()`. `HitMap::note`/`notes_for` take `impl Into<usize>`: the owner of a layout note is a tab or one of the app's own keys (`SCREEN_NOTE` and the like), so it stays a number.

### 6.3 `TabDescriptor`

```rust
pub struct TabDescriptor {
    pub title: Cow<'static, str>,
    pub keymap_context: Option<Context>,
    pub layout_key: Cow<'static, str>,
    pub category: Option<Category>,
    pub settings_section: Option<SectionId>,
    pub lens: Vec<LensPlacement>,   // lens, view label, action to run on select
    pub bench: bool,
    pub palette: Vec<PaletteEntry>, // runtime "Go to <tab>" rows
}
```

- Each built-in module exports `pub fn descriptor() -> TabDescriptor`.
- One macro line per built-in generates the `ToolId` variant, its `ALL` entry and its registration:
  `builtin_tabs! { Proxy => proxy, … }`. Slot 0 was the Dashboard's and stays empty (2026-12-22), so a built-in's slot is its place in `ALL` plus `FIRST_BUILTIN_SLOT`.
- Tab bar, `LENSES`/`VIEWS`, `places()`, rail counts, palette rows, the keymap chain and `[layout.*]` lookup read the registry.
- Lens layout must not change: a test compares the derived tables with the current constants, row for row, before the constants are deleted.

**As built (TV2).** `tools/descriptor.rs`; the pins are `tools/tab_pins.rs`.

- A built-in's descriptor is `pub static DESCRIPTOR` in its module, and `lens` / `palette` are `Cow<'static, [..]>`, not `Vec`. `LENSES`, `VIEWS` and `BENCH_TOOLS` stay `const` arrays (existing tests iterate them by value), so they are built from the descriptors by `const fn`: a lens without a home tab, or a view no tab shows, fails the build. `ToolId::desc()` gives a built-in's descriptor; `TabRegistry::desc(slot)` the registered one.
- `LensPlacement` is either a lens's home (`view: None`: the tab `Go to <lens>` opens, with the action and what the lens counts) or one view (label, action). The lens-level rows (id, title, view order, rail placement) stay in `shell/lens.rs`: they belong to no tab.
- `PaletteEntry` carries a list (`GoList`: tabs, pages, App, App under the lens shell, places), a rank within the list and a `Count` (where the row's number comes from). `places()` reads the `Place` rows; a test holds "a tab is a place exactly when it has no lens placement".
- `register(key, view)` keeps its two arguments, because the TV1 tests call it; it takes the descriptor of the built-in the tab stands for. `register_with(key, desc, view)` is the form that takes a descriptor.
- `ToolView::tool_context()` stays: each built-in returns `DESCRIPTOR.keymap_context`. Test doubles that borrow a built-in's `ToolId` keep having no tab context.
- The zero-argument tables (`LENSES`, `places()`, `go_tool_rows()`, …) read the built-ins' descriptors, not the registry: a plugin tab's rows join them in TV3. The tab bar, `[layout.<key>]`, the Settings section and the palette's home category read the registry entry.
- Not derived: `SELECT_TAB_TITLES` (`Action::title()` is `&'static str`, with a sync test against `ToolId::title()`).

### 6.4 Keymap context for plugin views

`Context` gains one variant: `Context::PluginView(CtxSlot)` with `CtxSlot(u16)`. The keymap owns a small table from slot to name. `name()` returns the interned name; names are leaked once per distinct key, bounded by the 32-tab cap.

- Chain for a plugin pane: `[<pane context>, PluginView(slot)]`, then `global`. Pane contexts are the existing `List` and `Editor` (read-only text).
- A plugin's suggested keys load as the lowest layer of its own table. User config wins. Any key bound in `[global]` or in the pane context wins over a plugin suggestion; the loser is reported in Extensions, not silently dropped.
- `KNOWN_CHAINS` conflict checks run over the plugin chains when the tab registers.

**As built (TV4).** `keymap/plugin.rs`.

- `Context::PluginView(CtxSlot)`, `CtxSlot(u16)` a `Copy` interned id. The slot → name table is a process-wide static in `keymap::plugin` (`intern`, `name`, `find`), because `Context::name()` takes no keymap; a name is leaked once per distinct key, at most 256 in a session (past that a view gets no context of its own and keeps the pane keys). The name and the TOML table are the bare config key `plugin-<plugin>-<view>`. `Context::ALL` stays the 54 built-ins; **`Keymap::contexts()`** yields them and then the live plugin contexts, and is what the help, `Keymap::elsewhere`, the tutorial's key lookups and the Settings key search iterate. Not routed through it: the Settings › Keymap **editor's** context picker (its rows are `Action` ids of hexe's own tables; a plugin view's table is edited in `keymap.toml` and shown in Extensions).
- The chain of a focused plugin pane is `[list, plugin-<plugin>-<view>]`, then `global` (`PluginTab::pane_chain`; every widget is in `Context::List`).
- A view's table, lowest layer first: the plugin's **suggestions** (`ViewSpec::keys`, fixed at registration like the title; a model cannot change keys), hexe's **own keys** for every plugin view (`HOST_KEYS`: `leader.open` on `space`, the same provisional key the built-in list contexts carry, QA-2541), the **user's** `[plugin-<plugin>-<view>]` table. In the user's table an id without a `.` is an action of the plugin, one with a `.` an action of hexe (`"plugin_view.actions" = "a"`, `"leader.open" = []`); plugin action ids can never contain a `.`, so the two cannot be confused.
- Who wins (`Keymap::rebuild_plugin_view`, run at registration, on every `merge` and when a reloaded keymap adopts the live views, `adopt_plugin_views`): a **suggestion** loses to any chord bound in `[global]` or in a pane context, to hexe's own key in the table and to another action that already has the chord; a **user** binding may shadow `[global]` (as in any context) but one the pane context takes can never fire and is listed as lost too. Every loser is kept as a `LostKey` (`PluginKeys::lost`) with what has the key; the Extensions detail and the help list it. A user binding for an action the view does not declare stays bound (the tab answers `no such action here`) and is listed as unresolved once a model said what the view can run (`PluginKeys::unresolved`).
- `Keymap::merge` keeps a `[plugin-…]` table under its name whether or not the plugin is loaded (only its chords are checked: `KeymapError::BadPluginChord`); `config::keymap::layer` does not warn about one and drops only an entry with a bad chord. The J5 writer edits spans, so such a table survives a keymap write byte for byte (tested).
- Conflict checks: there is no static chain for a plugin view in `KNOWN_CHAINS`; conflicts are resolved by construction when the table is built (a chord has one owner per table), and shadowing of pane contexts cannot happen because those chords are never bound in the view's table.

### 6.5 Plugin view model (`hexe-core/src/plugin/view.rs`, no ratatui)

```rust
pub const VIEW_API_VERSION: u32 = 1;
pub struct ViewSpec  { pub id: ViewId, pub title: String, pub panes: Vec<PaneDecl>, pub split: SplitDecl,
                       pub lens_hint: Option<LensName>, pub keys: Vec<KeyHint> }
pub struct ViewModel { pub rev: u64, pub panes: Vec<PaneModel>, pub actions: Vec<ActionDecl>, pub status: Option<StyledLine> }
#[non_exhaustive] pub enum PaneModel { List{..}, Table{..}, Text{..}, KeyValue{..} }
pub struct StyledSpan { pub text: String, pub role: StyleRole }   // semantic roles; the theme picks colours
pub enum ViewEvent { Opened, Closed, Select{pane,row}, Activate{pane,row}, Invoke{action: ActionId}, Input{pane,text} }
pub struct ViewResponse { pub model: Option<ViewModel>, pub effects: Vec<ViewEffect> }
#[non_exhaustive] pub enum ViewEffect { SendToRecast(..), OpenExchange(HistoryId), EmitFinding(PluginFinding), Notify(..) }
pub trait ViewProvider: Send + Sync {
    fn view_specs(&self) -> Vec<ViewSpec>;
    fn view_model(&self, view: &ViewId) -> ViewModel;
    fn on_view_event(&self, view: &ViewId, event: ViewEvent) -> ViewResponse;
}
```

- Registered with `Registrar::view(provider)` → `Surface::View`, returning a `Registration` handle (architecture rule 8).
- **Limits**, enforced in core by `ViewModel::clamp()` before the model leaves the engine: 4 panes, 5000 rows per pane, 16 columns, 512 bytes per cell, 256 KiB of text per pane, 32 actions, 8 effects per response. A clamped model carries a `truncated` flag that the pane shows.
- All plugin text passes through the existing escape model (control, bidi and zero-width characters shown as escapes).
- **Effects** are accepted only in a response to a user event, never from a background model push. `SendToRecast` opens a preloaded tab and never sends (rule 9). `EmitFinding` uses the existing plugin-finding path.
- **Pane specs.** `PluginTab` uses a static catalogue of `PaneSpec`s per widget kind, so `PaneSet` stays `'static`. Titles come from the model. `focused_title()` changes its return type from `&'static str` to `Cow<'static, str>`.
- **Unknown widget.** A `PaneModel` variant the TUI does not know draws `unsupported widget · needs a newer hexe`.
- **Rhai.** `fn views()` returns an array of maps, `fn view(id)` a map, `fn on_view_event(id, ev)` a map. Converted to the same types, then clamped. Runs under the existing `Budget`.

**As built (TV3, read-only).** `hexe-core/src/plugin/view.rs`.

- `ViewSpec { id, title, panes: Vec<PaneDecl { title, kind }>, split: SplitDecl { axis, shares }, lens_hint: Option<LensName>, keys }`. `LensName` is 1 to 16 ASCII letters; whether a lens has that name is the front end's business (TV5 places the view; TV3 only names the hint in Extensions). `ViewSpec::validate` refuses 0 or more than 4 panes; `ViewSpec::clamp` cuts titles (32 and 24 characters) and drops shares of the wrong arity.
- `ViewModel { rev, panes, actions, status, panes_truncated, actions_truncated }`. `PaneModel` is `List`, `Table` (columns carry `align: Option<Align>`, UX open question 1), `Text`, `KeyValue`, each with an optional title and a per-pane `truncated: Option<Truncation>`, plus `Unsupported { title, kind }`: what a converter yields for a widget name this build does not know (the Rhai bridge, TV5), so the placeholder is reachable and testable today. The enum is `#[non_exhaustive]`; the TUI draws any other variant the same way.
- `ViewModel::clamp()` enforces the limits and never panics: 4 panes, 5000 rows (list rows, table rows, key/value pairs), 16 columns, 512 bytes per cell (a list row, a table cell or header, a label, a value, the status), 256 KiB of text per pane (each line costs its bytes plus one, so empty lines are bounded too), 32 actions, and 32 spans per line. Cuts land on `char` boundaries. One `Truncation` per pane, the greatest of `Rows > Text > Columns > Cells` (`Columns` is an addition: its notice reads `! first 16 columns shown`). It is idempotent, and `within_limits()` states the invariant the property tests check.
- `ViewProvider { view_specs(), view_model(&ViewId), on_view_event(..) }`. `on_view_event`, `ViewEvent`, `ViewResponse` and `ViewEffect` are declared (the method has a default) and nothing calls them. `ActionDecl` is data: not drawn, not invocable.
- `Registrar::view(provider)` keeps the `Registration` like every other surface and returns a `ViewNotifier`: `invalidate(&ViewId)` is how a plugin says its model changed (cheap, any thread, deduplicated). `Surface::View` is the sixth surface; a panic in `view_model` is contained, recorded as a `PluginFault` on it and disables the plugin like any hook panic.
- **Pane specs.** `PluginTab` stands on one static `[PaneSpec; 4]` (generic title, sliced to the pane count); the titles a user sees come from the view, and the keymap context from `pane_context(kind)` through `ToolView::pane_chain`. Every widget is in `Context::List` in this step: a text pane moves to the read-only editor context when it gains selection and copy. The layout tree's defaults must be `'static` too, so the tab starts from equal shares and sets the view's shares over them.
- `focused_title()` returns `&str` borrowed from the tool, not `Cow<'static, str>`: built-ins keep returning their constants unchanged (no override was edited), a plugin tab returns its cached, cleaned pane title. `ToolView::title()` changed the same way (the status line names a plugin tab `◇ <plugin>: <Title>`).
- The example is the native demo plugin's `Hosts seen` view (`plugin/demo.rs`): the hosts its HTTP handler has seen with a request count each, and a key/value pane about the view. It is one more surface of `hexe.demo`, so the tab appears when the user loads plugins (`extensions.load`) and never at startup.

**As built (TV4, interactive).** `VIEW_API_VERSION` stays 1: the trait and the TV3 types keep their shape; the additions are new variants of `#[non_exhaustive]` enums, new constructors and tighter clamps.

- `ViewEvent { Opened, Closed, Select, Activate, Invoke, Input }` (`Input` is declared; no widget sends it). `ViewEvent::allows_effects()` is true for `Activate`, `Invoke` and `Input` only: **effects exist only in the answer to an event the user made on purpose**. The answers to `Opened`, `Closed` and `Select` have theirs removed in core (`ViewResponse::clamp_for`), so showing a tab or moving the selection can never open a Recast tab or post a notice; a model a plugin pushes on its own (`view_model`) has no effects by type.
- `ViewEffect { SendToRecast(RecastRequest { request, host, port, tls }), OpenExchange(HistoryId), EmitFinding(PluginFinding), Notify(String) }`, `#[non_exhaustive]`. Caps, enforced in `ViewResponse::clamp_for` before anything leaves the engine: 8 effects per response (counted before unusable ones are dropped), a notice 120 characters, a request for Recast 1 MiB with a host that is one and a port, a finding title 120 characters and detail 16 KiB, a history id above 0. An effect that cannot be carried out is dropped, not cut.
- `ActionDecl` ids are `[a-z0-9_]{1,32}` (`valid_action_id`); `ViewModel::clamp` cuts an id to 32 bytes as before and then drops the action when what is left is not an id. `ViewSpec::clamp` drops a suggested key for an id that is not one. Spans without text are dropped from every line (QA-2534: a text pane could hold 32 of them per one-byte line).
- **Key hints** are on `ViewSpec` only (`ViewSpec::key(chord, action)`), not on `ActionDecl`: keys are fixed at registration, like the title, so a model cannot move keys under the user.
- `PluginRegistry::view_event(plugin, view, event)`: contained, clamped, a panic is the plugin's fault as in `view_model`; an event with an action id that is not one answers nothing without calling the plugin.
- The demo view: selecting a host answers with a model whose detail pane is about it; `Note this host` (a notice and a mark on the row; Enter or a double click does the same), `Send to Recast` (the last request it saw for the host, target guessed from the `Host` header; opened, never sent), `Record as a finding` (an Info draft). Each is disabled with a reason when no host is selected. It suggests `n` and `s`, both free in a list; `Record as a finding` has no key (TV4 fix round: a suggested `g` always lost to the list's own Go to top, so every user who loaded the demo met a `taken` row and a tip; the lost-key path is covered by a test fixture). `OpenExchange` has no demo action: a plugin's HTTP handler is not told history ids, so the demo cannot name a row; it is covered by tests.

### 6.6 Engine plumbing

- `EngineHandle::plugin_views().event(plugin, view, event) -> RequestId`, answered on the existing plugin dispatch thread under `contained`.
- `EngineNotice::PluginViews(Vec<ViewSpecRow>)`: the set of views changed (load, enable, disable, unload, fault). Delivered. The app registers and unregisters tabs from it.
- `EngineNotice::PluginView { plugin, view, model }`: coalesced per `(plugin, view)`, newest `rev` wins.
- `EngineNotice::PluginViewEffects { plugin, view, effects }`: delivered, never coalesced.
- A plugin marks a view dirty through a handle from registration; the dispatcher then calls `view_model` once per batch of hook calls.
- **Failure.** A panic or Rhai budget overrun is contained; the tab shows an error pane with the fault text and a reload hint. A native plugin that never returns blocks only the dispatch thread: after 2 s the tab shows `waiting for <plugin>…` over the last model, and frames keep drawing. A stuck native call cannot be killed; this is stated in the author docs.

**As built (TV3).** `engine/plugin_views.rs`.

- Views have **their own OS threads**, apart from the task that runs the HTTP hooks and from the runtime's workers (QA-2533, fix round):
  - One **coordinator** thread (`hexe-plugin-views`). It announces the set of views, moves dirty views onto their plugins' queues and starts worker threads. It **never calls plugin code**, so `PluginViews` never waits behind a provider: disabling or unloading any plugin, a stuck one included, removes its tab at once. It is the only caller of `announce`, so two announcements cannot cross.
  - One **worker** thread per plugin (`hexe-plugin-view`), started when the plugin is first asked for a model: the only place that plugin's `ViewProvider` is called after registration. Each worker has its own queue, so a provider of plugin A that never returns holds A's views only (they show `waiting`); B's keep updating.
  - **Abandoning.** A worker's entry in the service's state is its licence. An announcement drops the entries of plugins that have no callable view any more (unloaded, disabled, faulted). An idle thread then ends; a thread inside a call is left behind, **never joined**, and whatever the call returns is thrown away. A plugin that comes back gets a new worker. A request for a plugin with no such view ends its worker at once.
  - **Locks.** One mutex guards the queues; no lock is held across a provider call, and the UI thread only takes that mutex to queue a request (it never waits on anything a provider can hold). During a call the worker holds only a weak reference to the service and a clone of the registry handle, so shutdown (dropping the service, or the runtime) does not wait for a stuck provider and the service is freed while the call still runs.
  - **Bound.** At most `MAX_WORKER_THREADS` (64 = 2 × the 32-view cap) worker threads are alive, abandoned ones included. Past that a view waits (loading or `waiting`) until a thread ends; it is only reached by reloading plugins whose calls never return.
  - Known limit: a stuck plugin that is disabled and enabled again before the coordinator has run once (both inside one wake) keeps its old worker, so the re-enabled view waits behind the stuck call until the plugin is disabled or unloaded once more.
- A tokio task forwards what the threads produce.
- `EngineHandle::plugin_views().model(plugin, view) -> RequestId` asks for a view's current model (events are TV4). `.refresh()` asks for the set again.
- `EngineNotice::PluginViews(Box<ViewsUpdate { views, refused }>)` is delivered after a load, enable, disable, unload or contained fault, and only when the set changed. A **faulted** plugin's views stay in the set with `fault: Some(text)`: nothing calls them, and their tabs show the error pane until the plugin is reloaded (fault cleared, the tab asks for its model again) or unloaded (tab removed). An empty set is not announced while none was.
- `EngineNotice::PluginView { plugin, view, request, model: ViewUpdate }` with `ViewUpdate::{Model(Arc<ViewModel>), Waiting, Failed(String)}`. Coalesced per `(plugin, view)` in the forwarder: an entry is taken only once the UI channel has room, and while it waits a newer model replaces it (the greater `rev` wins; an equal `rev` too). `Waiting` is sent once a call has run for 2 s, for that view and for every view of the same plugin queued behind it; the next model clears it. `Failed` carries the panic text; the set of views with the fault follows.
- `PluginViewEffects` does not exist yet (TV4).
- Known limit, unchanged from I2: `plugins().enable()` runs the plugin's `register` (and so `view_specs`) on the caller's thread. Moving it off the UI thread is not part of this step.

**As built (TV4).**

- `EngineHandle::plugin_views().event(plugin, view, event) -> RequestId` queues the event on **that plugin's worker** (the TV3 threads: the coordinator never calls plugin code). A job is now a model to fetch or an event to hand over (`Ask`); both run on the worker, contained.
- **The queue.** At most 16 events wait per plugin (`MAX_QUEUED_EVENTS`). A `Select` replaces the `Select` of the same view that is last in the queue (never one with an action behind it, so an action always runs on the row it was asked on); a `Select` or a tab switch that does not fit is dropped; an `Activate`, `Invoke` or `Input` that does not fit is refused with the delivered `EngineNotice::PluginViewDropped { plugin, view, request }`, which the app turns into a toast. Model requests are not counted against the cap.
- **The answer.** Its model goes out through the coalesced `PluginView` path (the greater `rev` wins). Its effects go out as `EngineNotice::PluginViewEffects { plugin, view, request, effects }` on the delivered, ordered queue (never coalesced), and only when the view is in the set the UI was last told and not faulted: an answer that comes after its view was unregistered, or from a worker that was abandoned meanwhile, asks for nothing.
- **Waiting.** A call that runs for 2 s flags its view (and those queued behind it) as before. An event answered without a model after that is followed by a fetch of the model, whose arrival ends the wait on screen (`Worker::overdue`).
- Not done here (QA-2534, carried): a plugin that blocks in `register` still holds the host mutex, so the next enable/disable/unload waits for it. The coordinator no longer does (QA-2553, TV4 fix round): `announce` reads the host with `try_lock`; while a load holds it the set of views is announced from the registry alone (a faulted view keeps the fault text it had, or `the plugin stopped`) and the coordinator asks again every 250 ms (`HOST_RETRY`) until it can settle the faults, so dirty models and the view set of every other plugin keep flowing.

### 6.7 `PluginTab` (TUI)

- One generic `PluginTab: ToolView` caches the newest `ViewModel`. Selection, scroll and focus are local state.
- `Action::PluginView { tab: TabId, action: ActionId }` covers every plugin action. It is not bindable as such; keys come from the plugin view's keymap table. It is exempt from the static palette list like `PluginMenuItem`, and appears in the palette as runtime rows from the descriptor.
- Rows record `HitTarget::Row`, buttons `HitTarget::Button(Action::PluginView{..})`. No new mouse path.
- `handle` only queues an event to the engine. `render` reads the cache.

**As built (TV3).** `tools/plugin_tab/` (`mod.rs`, `render.rs`, `text.rs`, `app.rs`).

- The app registers a tab per view of `PluginViews` (`AppState::sync_plugin_tabs`, before the tabs hear the notice) with a `TabDescriptor` built from the **spec**: cleaned title (hidden characters as `·`, whitespace collapsed, a leading `◇`/`~` stripped, 32 characters; the view id when nothing is left), `layout_key` = the config key, no keymap context, no lens, one `Go to <title>` place row. A view that is gone loses its tab; if it was active, `select_tool(Extensions)` runs first, so the hide and show are the ordinary ones. A view whose declaration changed gets a new tab (a new slot) under the same key and keeps the focus.
- A plugin tab neither reads nor writes a layout (TV5): `apply_layouts`, `save_tool_layout` and `tool_layout_edits` skip tabs that are not built-ins. Its split is resizable for the session through the default `PaneSet` hooks.
- Row 0 of the tab is its own (`strip_row()`): the classic strip `◇ <plugin id> · <status>`, or under the lens shell its context line (chip ` ◇ Title `, the plugin id, the status, a bare bold `N` or `N+`), drawn by the tab (`ContextLine.owned`) because the shared line's chip is `&'static str`. Under the lens shell below 100 cells the panes stack (a second, stacked layout tree; no gutters there); a stack too short for its panes shows the focused pane only (`pane 2 of 4`).
- All plugin text becomes cells through core's escape model (`text.rs`): control bytes as `\xNN` (a line break in a row reads `\x0a`, not the spec's `\n`), bidi and zero-width characters as `\u{…}`, tabs to 4-column stops. Cutting and wrapping work on cells, so a cut never lands inside an escape.
- Selection, scroll position and focus are local: lists and tables keep a selected row (kept by index across models) and a window the wheel moves; text and key/value panes scroll by wrapped row, addressed as (line, row within the line) so only the lines on screen are wrapped per frame. `on_layout` stores what the frame drew.
- Places: the tab bar (after the built-ins; `ui::tab_bar::tab_title` cleans the title again, cuts it to 24 cells and leads it with the marker), `Next/Previous tab`, the navigation menu (rows after Extensions, the plugin id as the trail, no letter; four at most, then `+N more`, which opens the palette), the lens menu, the palette (`Palette::runtime` rows `◇ Plugin · <plugin>: Go to <Title>`). `tab.select.N` never names one.
- Not built in TV3 (they need events or belong to TV5): action buttons and their menus, the `+N cols` menu, copy from a text pane, the `Plugins` heading in the navigation menu, Extensions view rows as hit targets, the help-overlay section, placing a hinted view in a lens switcher, the `Plugins` heading's give-way at 60×16.
- **As built (TV4).** `handle` turns a moved selection into `Select`, Enter or a double click on a row into `Activate`, an action into `Invoke`, and `on_show`/`on_hide` into `Opened`/`Closed`; each is one call that queues to the engine and returns. `Action::PluginView { tab, action }` is the one plugin action: the tab runs it only when `tab` is its own id, and the app drops one that no tab took, so a stale key or button never acts on another view. `Action::PluginViewActions` (`plugin_view.actions`) and `Action::PluginViewReload` (`plugin_view.reload`) are ordinary palette actions, unbound by default. The actions show as strip / context-line buttons (`HitTarget::Button`; whole buttons give way from the right, `[ ⋯ ]` stays), in the actions menu, at the head of the row's context menu (`ToolView::context_menu`, with `Copy row text` / `Copy pane text` after them; `point_at` selects the row under a right press first), as runtime palette rows for the tab on screen, and in the help overlay's plugin section. A disabled action keeps its place and its reason everywhere; running it (button, key, palette, and a disabled row of either menu, which runs its action instead of the menu's own `<label>: <reason>`) toasts `◇ <plugin>: <label> unavailable · <reason>`. While the plugin is not answering every action is refused with `◇ <plugin>: not answering`, and after 30 s (`WAITING_LONG`, advanced by `on_tick`) the strip adds `· {extensions.show} opens Extensions to disable it`.
- **Effects** (`app::plugin_tabs::run_view_effects`) run only for the tab on screen, through hexe's own paths with a fresh request chain (depth 0): `SendToRecast` → `AppRequest::SendToRecast` (a preloaded tab; nothing is sent), `OpenExchange` → `AppRequest::ShowInTraffic`, `EmitFinding` → the Extensions activity log (the path a passive check's findings take; a draft, nothing is written to the findings store) and a toast, `Notify` → a toast. Every toast about a plugin starts `◇ <plugin>: ` (`~` in plain glyphs) and is cut to 44 cells. Two builders in `tools/plugin_tab/mod.rs`: `notice` for the plugin's own words (text escaped, the id whole, the end of the text cut) and `attributed` for hexe's words about a plugin or one of its actions (the id is cut first, then the label, then the id to its first letter, the reason last). The tab builds its toasts and menu headings itself, so the app tells the tab on screen which marker the theme draws before every action (`AppState::sync_plugin_marker`). One Recast tab and one exchange per answer; further ones are dropped.
- **Deviations from the UX spec**, each with its reason: the status bar shows `{plugin_view.actions} actions` (when bound) but not per-action hints (the status bar's hints are `&'static` verbs; the actions are in four other places); the Space menu has no plugin group; a finding's toast reads `◇ <plugin>: finding draft · <title>` rather than `Finding recorded` (it is a draft in Extensions, not a finding in the store); text and key/value panes have no selection (they are no editor widgets): `editor.copy` copies the selected row or the whole pane as shown, escapes included.
- Fix round: titles lose every character hexe's chrome draws between names (the box-drawing block, `|`, `¦`, `›`, `‹`, `▸`, `◇`, `◆`), wherever it stands, so `Notes │ Proxy` cannot read as two tabs. The status line names the tab `◇ <plugin>: <Title> › <Pane>` with the title cut to 20 cells; where the row cannot keep the pane beside the full name, `<plugin>: ` goes first (`ui/status_bar.rs` `plugin_tool_name`) and the ordinary rules then decide about `› <Pane>`. Under the lens shell a pinned hint still wins over the pane (L12), so at 80 cells the line reads `◇ <Title>`.

### 6.9 As built (TV5): lifecycle and polish

**Lifecycle.** `hexe-core/src/plugin/host.rs`, `engine/plugins.rs`, `tools/plugin_tab/app.rs`.

- **`register` runs outside the host** (QA-2534). `PluginHost::begin_load` / `begin_enable` / `begin_reload` do the checks and hand out a `PendingRegister`; `PendingRegister::run` calls the plugin's `register` (contained) with **no lock held**; `PluginHost::finish` takes the result. `PluginHost::load` and `enable` keep their old one-call form on top of these. A plugin whose `register` is running is `PluginState::Loading` (`LOADING`): `begin_*` and `disable` answer `PluginError::Busy`, `unload` forgets it and `finish` then drops what it registered.
- **No `PluginsApi` call runs on the caller's thread.** `list`, `load`, `enable`, `reload`, `disable` and `unload` return at once; the work runs on a thread of its own (`hexe-plugin-load`, never joined, so the runtime's shutdown does not wait for a stuck `register`) and takes the host's mutex only around the bookkeeping. A call that has not finished after 300 ms sends `PluginsChanged` with the rows as they are, so the `LOADING` row shows. The registry is kept beside the host, so `PluginsSlot::registry()` takes no lock.
- **Reload** (`PluginsApi::reload`) drops the plugin's registrations and registers it again; a script (`script.<stem>`) is read again from its file first, and one that no longer compiles is reported while the loaded one stays.
- **Generation.** `RegisteredView.generation` (the registry's slot id) and `ViewRow.generation` tell a re-registered view from the one before. `sync_plugin_tabs` replaces a tab whose generation changed (a new slot under the same key; the tab on screen keeps the focus), and the coordinator's `announce` drops what the old provider still owed (pending models and flags) and retires its worker, so a late answer of the old code never reaches the new tab.
- **From the UI.** `Action::Extensions(_)` is handled in `apply_global` (`AppState::extensions_action`): `Load` runs in place; on a plugin tab the other four become `AppRequest::ExtensionsPlugin { cmd, plugin }` for the plugin that owns the tab; on the Extensions tab they run on its selection; from any other tab nothing runs: Extensions is shown and a toast says to pick the plugin there (fix round, QA-2585). `plugin_view.reload` is the same request. The Extensions tab takes the request in `receive`, selects the row and asks the engine. A tab that goes while it is on screen hands over to Extensions (`select_tool`, the ordinary hide and show) and a toast says why: `◇ <plugin>: disabled · its tab closed`, `unloaded · …`, or `stopped · …` when hexe did not ask for it.
- **Seeing the failure states.** `hexe_core::plugin::faulty`: `hexe.demo.faulty` (a view whose actions panic or stall) and `hexe.demo.slow_start` (a slow `register`). The engine adds them to the samples only when `HEXE_DEMO_PLUGINS` names `faulty` (read on every load); never by default.

**Layout.** A plugin tab has two layout views, `main` (the view's split) and `stacked` (the lens shell's one-column form), each a tree: `[layout.plugin-<plugin>-<view>.main]` and `….stacked`, written by the same `tool_layout_edits` / J5 layout writer as a built-in's and read by `AppState::apply_tab_layout` (per tab, by the descriptor's `layout_key`; `apply_layouts` is the loop over it). It is applied when the tab registers. The declared shares are the trees' default (`static_shares`: each distinct split leaked once, at most 256 kept), so a reset removes the keys. The stacked form records its own gutters; `PluginTab` routes the resize hooks to the tree on screen.

**Rhai views.** `hexe-core/src/plugin/rhai_views.rs`, `rhai_bridge.rs`.

- `fn views()`, `fn view(id)`, `fn on_view_event(id, ev)`: maps and arrays converted to `ViewSpec`, `ViewModel` and `ViewResponse`, then validated and clamped by the registry exactly as a native provider's. The converter takes one element past each cap so the clamp still flags the cut.
- **Faults.** A declaration that cannot be read is a refused view (`ViewProvider::refused_specs`, a new defaulted method; `ViewError::Malformed`); `views()` failing fails the load; a model or answer of the wrong shape, a script error and a budget overrun panic inside the registry's containment, so the tab shows the error pane with the reason. An unknown pane kind is `PaneModel::Unsupported`; an unknown effect is skipped.
- **State and "my view changed".** A script keeps nothing between calls, so each loaded script has a bounded store (`state_get` / `state_set`: 64 keys, 256 KiB, shared by all its functions). A call that wrote to it marks the script's views dirty through the `ViewNotifier`; `view(id)` runs read-only (a model that wrote would be asked for without end). `rev` is the bridge's counter.
- The example is `docs/examples/plugins/header-tally.rhai`; `VIEW_API_VERSION` stays 1 (one defaulted trait method, one error variant, one field).

**Placement and polish.** `lens_hint`: `plugin_tab::hinted_lens`; `ui::render` appends `AppState::hinted_views(lens)` to the context line's view switcher of every tab that shows that lens; `lens_shown` counts a hinted plugin tab as its lens (rail, lens menu). The navigation menu's `Plugins` heading and the Space menu's plugin group are `quick_menu::Menu::group_headings`. Extensions view rows are `HitTarget::Row { pane: DETAIL }` (recorded while no line above wraps) and `AppRequest::ShowPluginView`. Toasts: `attributed` cuts the label first and the id last; `notice` shows plugin text by the row rule. A plugin's disabled menu row carries `Item::says` and keeps the menu open.

**Fix round (TV5 review).**

- **A failed re-register is a fault** (QA-2581). `PluginHost::finish` on an `Err` of a reload or an enable (`Registering::load == false`) calls `register_failed`: handles and surfaces are cleared, the registry's disabled set gets the id (`PluginRegistry::mark_faulted`) and the host keeps a `PluginFault { surface: Surface::Register, message }` (one line, 80 characters), so the row is `FAULTED` with the reason and Enable or Reload retry. A first load that fails still leaves nothing.
- **A reload starts from scratch.** `Plugin::forget_state` (a defaulted method; the Rhai bridge empties the script's store) is called by `PendingRegister::run` before `register` on a reload only, contained and with no lock held. So the store is emptied also when the script's file is gone and the loaded code registers again; a disable and enable keeps it; an unload drops the plugin with its store.
- **Why a request was not carried out** is `PluginsFailure::{Busy(plugin), Other(text)}` in `EngineNotice::Plugins`. The app (`plugin_view_notice`) says a busy plugin as `◇ <plugin>: busy · still starting` (it has the theme's marker; the Extensions tab says nothing for `Busy`) and forgets `plugin_closing` for that plugin; `remove_plugin_tab` reads `plugin_closing` once and never keeps it past the tab it was about.
- **Script files** are read by `read_script`: regular files only, and through `take(MAX_SCRIPT_BYTES + 1)`, so a file that grows after its size was looked at, or a FIFO named `*.rhai`, is never slurped or waited for.
- **Hinted tab.** `plugin_tab::render::context_row` draws `in <Lens>` after the chip (`lens_crumb`), a `HitTarget::Button` running `Lens::go_action()`. It is kept while it fits whole beside `[ ⋯ ]`; the status, the plugin id and the other buttons give way before it.
- **Extensions.** The row menu's Reload carries the note `re-read scripts` and is disabled on a `DISABLED` row (`enable first`; `command_on` refuses it the same way). `LOADING` is `~` in plain glyphs. The demo aids' names and titles say `test aid` (`plugin::faulty`).

**Not built in TV5** (each with its reason in `docs/ux/plugin-views.md` "As built: TV5"): per-action status-bar hints, the `+N cols` menu, plugin tables in the Settings › Keymap picker, drag selection in text panes, the lens's switcher on the hinted tab's own context line (the tab names its lens in a crumb instead).

**`match` on `ToolId`: the brief's acceptance check, final answer.** Outside the tool modules there is **no** `match` on `ToolId` in non-test code (`grep -rnE "ToolId::[A-Za-z]+\)? (\||=>)" crates/hexe-tui/src`, tests excluded, finds nothing; the `match … .id()` hits are other ids: a Recast tab's, a job form's tool name, a tutorial anchor's). What remains by design:

| Where | What | Why it stays |
|---|---|---|
| `tools/mod.rs` `builtin_tabs!` | the one registration line per built-in (variant, `ALL`, descriptor, factory) | the registration site |
| `app.rs`, `shell/app_quick.rs` and six other files | comparisons `self.active == ToolId::X.tab()` / `active_builtin() == Some(ToolId::X)` | each is an app feature tied to one built-in (the Apprentice leave confirm, the Oracle unseen count, Extensions' activity flag) |
| `run_in(ToolId::X, …)`, `tools.builtin(ToolId::X)` | typed dispatch to one built-in | an action that belongs to that tool (`Action::Logger`, `Action::Extensions`) |
| `dialog::Purpose::Tool(ToolId)` | a dialog's answer goes back to its tool | plugin tabs open no dialogs |

### 6.8 Slim `ToolView` (Phase 6)

Core (7 required or near-required): `descriptor`, `panes`, `panes_mut`, `handle`, `render`, `on_engine`, `receive`.
Capability traits behind `Option`-returning accessors, one commit each, in this order:

| # | Capability | Methods moved (about) |
|---|---|---|
| 1 | `Resizable` (split, per-view layouts) | 18 |
| 2 | `Marks` and bench (`BenchSource`) | 9 |
| 3 | `Sources` (insertion host, compare, render, finding, graph node) | 11 |
| 4 | `LensData` (context line, exchange line, level, counts, go-to-id) | 10 |
| 5 | `Lifecycle` (attach, show, hide, tick, quit, config and project notices) | 14 |
| 6 | `Modal` and dialogs (modal keys, captures, dialog answers) | 10 |
| 7 | `TutorialFacts` | 4 |

The rest (focus, scroll, hints, menus) stays on the core trait with defaults.

**As built / plan (TV6).** This block is the contract for the seven steps `TV6a`..`TV6g`. It was written against the trait at `9ff178ee`: 101 methods, 3 required (`id`, `panes`, `panes_mut`), 17 registered implementors (the 16 built-ins and `PluginTab`) and 9 test doubles. Every method stands under exactly one heading. A step moves one group, changes no behaviour and no snapshot, and edits tests only where a call moved.

Corrections to the table above: the trait has no `descriptor` method (the descriptor lives in the registry entry); the core is larger than seven methods because focus, hints, menus and scrolling stay; the real counts are below.

| Step | Trait | Accessors on `ToolView` | Methods | Overridden today by | Tools without it |
|---|---|---|---|---|---|
| — | core `ToolView` (32 + 1) | — | `id`, `title`, `plugin_spec`, `plugin_tab`, `plugin_tab_mut`, `tab_warn`, `tool_context`, `panes`, `panes_mut`, `pane_rects`, `focus_at_edge`, `focus_edge`, `pane_chain`, `focus_chain`, `focused_title`, `focused_editor`, `focus_next`, `focus_prev`, `focus_pane`, `scroll_pane`, `hints`, `point_at`, `context_menu`, `has_context_menu`, `menu_default`, `on_layout`, `on_engine`, `receive`, `received_id` (merged later), `handle`, `render`, and under `cfg(test)` `as_any`, `as_any_mut` | every tab | — |
| `TV6a` | `Resizable` (16) | `resizable() -> &dyn Resizable`, `resizable_mut()` (not `Option`) | `split_ratio`, `restore_split_ratio`, `split_boundary_horizontal`, `resize_split`, `resize_focused_split`, `toggle_split`, `toggle_split_at`, `split_persist`, `apply_split`, `reset_split`, `layout_views`, `view_tree`, `view_tree_mut`, `view_pair`, `apply_view_pair`, `no_split_reason` | Proxy, Recast, Ritual, Target, Scanner, Scry, Logger, Findings, Oracle, Canary, `PluginTab` (11) | Dashboard, Transmuter, Jobs, Extensions, Settings, Apprentice and the test doubles: the accessor's default hands out the tool's own `PaneSet`, which implements `Resizable` with the old defaults |
| `TV6b` | `Marks` (8) | `marks() -> Option<&dyn Marks>`, `marks_mut()` | `marks_supported`, `marked_count`, `mark`, `mark_advances`, `is_marked_row`, `marked_menu`, `bench_items`, `bench_active` | Proxy, Recast (marks); Recast, Ritual, Scanner (bench) | `None` = the old defaults: no marks (`false`, `0`, `None`), an empty bench |
| `TV6c` | `Sources` (10 + 4) | `sources() -> Option<&dyn Sources>`, `sources_mut()` | `insertion_host`, `insertion_target`, `insertion_base_row`, `compare_source`, `render_source`, `finding_source`, `no_response_toast`, `graph_node`, `adjust_pivots`, `payload_note`, and merged later `quick_cast_source`, `scry_source`, `scry_anchor_changed`, `scry_marks`, `graph_selection` | Proxy, Recast, Ritual, Target, Scanner, Scry, Logger, Findings, Oracle, Canary (and the `Source` test double); the merged methods, verified at `TV6c`: `quick_cast_source` Proxy, Recast, Ritual, Logger; `scry_source` Proxy, Recast; `scry_anchor_changed` Recast; `scry_marks` Ritual, Scanner; `graph_selection` Proxy, Recast | `None` = the old defaults: every `Option` is `None`, `finding_source` is `Err(NO_SOURCE)`, `quick_cast_source` is `Err(QUICK_CAST_NO_REQUEST)`, `no_response_toast` is `"No response here · select a row with one"`, `adjust_pivots` and `scry_anchor_changed` do nothing |
| `TV6d` | `LensData` (9) | `lens_data() -> Option<&dyn LensData>`, `lens_data_mut()` | `context_line`, `strip_row`, `exchange_line`, `set_level`, `menu_count`, `goes_to_id`, `go_to_id`, `search_bodies`, `space_act_rows` | Proxy, Recast, Ritual, Target, Scanner, Logger, Findings, Jobs, Oracle, Canary, Settings, Apprentice, `PluginTab` (13) | `None` = the old defaults; `context_line` is the one that is not a constant: the call site falls back to `ContextLine::chip(tool.id().title())` through one free function beside the trait (`context_line_of`), and inside the trait it is required |
| `TV6e` | `Lifecycle` (13) | `lifecycle_mut() -> Option<&mut dyn Lifecycle>`, `lifecycle()` (for `deadline`) | `on_attach`, `on_show`, `on_hide`, `on_tick`, `deadline`, `on_quit`, `render_config`, `actions_config`, `findings_config`, `config_applied`, `config_failed`, `project_shown`, `example_project` | every tab but Dashboard and Scanner (15) | `None` = no-ops, `deadline` is `None` |
| `TV6f` | `Modal` (9) | `modal() -> Option<&dyn Modal>`, `modal_mut()` | `modal_keys`, `modal_window`, `modal_open`, `captures_keys`, `held`, `on_dialog`, `on_dialog_checked`, `on_dialog_extra`, `menu_opening` | Proxy, Recast, Ritual, Target, Scanner, Logger, Findings, Jobs, Oracle, Canary, Settings, Apprentice (12; the `Answers` and `Recorder` test doubles) | `None` = no modal (`None`, `false`, empty `held`), a dialog answer is dropped. `on_dialog_checked` and `on_dialog_extra` keep their defaults inside the trait (both call `on_dialog`) |
| `TV6g` | `TutorialFacts` (4) | `tutorial() -> Option<&dyn TutorialFacts>`, `tutorial_mut()` | `tutorial_facts`, `tutorial_preview`, `tutorial_rows`, `intrusive_on_screen` | Proxy, Recast, Target, Scanner, Findings, Settings | `None` = `ToolFacts::default()`, no-ops, `false` |

32 + 16 + 8 + 10 + 9 + 13 + 9 + 4 = 101. Methods the design's list did not place, and where they went: `pane_rects` stays in the core (the default `render` and the tools' own renders call it; no resize path does); `no_split_reason` is `Resizable`; `menu_count` and `space_act_rows` are `LensData`; `payload_note` and `adjust_pivots` are `Sources`; `held` is `Modal` (it feeds the quit dialog); `example_project` is `Lifecycle`; `intrusive_on_screen` is `TutorialFacts` (it is read for the live tip, after a state change, like the facts); `point_at`, `menu_default` and `has_context_menu` stay in the core beside `context_menu`.

`ToolView` has 87 methods after `TV6a` (101 − 16 + 2 accessors) and 46 after `TV6g` (the 32 of the core and 14 accessors). With the five methods merged after the plan (see "As built (TV6b)" and "As built (TV6d)"), the count after `TV6g` is 47 (the 33 of the core and 14 accessors).

**The two fallback mechanisms.**

- **A default that drives the `PaneSet`** (`Resizable`, the only such group): the accessor is **not** an `Option`. `PaneSet` itself implements `Resizable` (the flat behaviour, the trait's provided methods), and `ToolView::resizable()` / `resizable_mut()` default to `self.panes()` / `self.panes_mut()`. A tool with a layout of its own implements `Resizable` and points both accessors at itself with the one line `resizable_self!();` in its `ToolView` impl. `Resizable` requires `split_panes()` / `split_panes_mut()` (the `PaneSet` the provided methods drive), so a tool that overrides only some methods keeps the flat default for the rest, exactly as before. No tab can have neither, and no call site has a fallback branch: `tool.resizable().split_ratio()`.
- **A default that is a constant or a no-op** (groups 2–7): `Option`-returning accessors, `None` by default. A call site reads `tool.marks().is_some_and(|m| m.marks_supported())`, `tool.sources().and_then(|s| s.graph_node())`, `if let Some(l) = tool.lifecycle_mut() { l.on_show(cx) }`; the value for `None` is the old default from the table, never a panic. A provided method of a capability trait keeps today's default body, so a tool that implements the trait for one method changes nothing else. Where the old default needs the tool (`LensData::context_line`), a free function beside the trait takes `&dyn ToolView` and does the fallback, so call sites stay one line.

A tool opts in with both accessors of a pair (`x()` and `x_mut()`); a test per step walks every registered tab and holds that the two agree (same object), and pins a few answers against the code before the move (`tools/resize_pins.rs` for `TV6a`). Test doubles need a change only when they override a moved method.

**As built (TV6a).** `tools/mod.rs`: `pub trait Resizable` after `ToolView`, `impl Resizable for PaneSet`, the `resizable_self!` macro and the two accessors. The 11 tools of the table each got an `impl crate::tools::Resizable for <Tool>` right after their `ToolView` impl, holding the methods they overrode, moved verbatim; `split_panes()` is `ToolView::panes(self)` for all of them. Call sites read `tool.resizable().…` / `tool.resizable_mut().…` (`app.rs` `apply_tab_layout`, `resize_panes`, `drag_gutter`, `tool_layout_edits`; `shell/app_quick.rs` Resize panes; `ui/status_bar.rs`). No test double overrode a resize method, so none changed. `ToolView` now has 87 methods.

**As built (TV6b).** `tools/mod.rs`: `pub trait Marks` after `resizable_self!` (the 8 methods with their old default bodies and docs), a private `NoMarks` that implements it with those defaults, `marks_of(&dyn ToolView) -> &dyn Marks` (the one fallback: `tool.marks().unwrap_or(&NoMarks)`), the `marks_self!` macro and the two accessors `marks()` / `marks_mut()` (default `None`). Proxy (5 methods), Recast (7), Ritual (2) and Scanner (2) each got an `impl crate::tools::Marks for <Tool>` after their `Resizable` impl, the methods moved verbatim, and `marks_self!();` beside `resizable_self!();`. Since the one-entry-per-tool Bench (`docs/design/lens-shell-bench-statsbar.md`), `bench_items` and `bench_active` are replaced by `bench_count` (the items the tab holds, the number on its Bench row): `bench_has_content` says when the shared empty state must not stand in for the tab, and the descriptor's `bench` is an `Option<BenchEntry>` (the empty state's two lines and hints) instead of a `bool`. Reads go through `marks_of(t).…` (`app.rs`, `shell/app_quick.rs`, `shell/app_rail.rs` bench, `ui/mod.rs` `+` cue, `ui/status_bar.rs`, `tutorial/app_live.rs`); `mark` goes through `marks_mut()` (`None` = the old no-op). The plan held: no call site relied on a non-constant default. No test double overrode a marks method. `tools/marks_pins.rs` pins every tab's answers (classic and lens) and a mark round trip on Proxy and Recast. `ToolView` now has 86 methods: 81 by this plan's count, plus five that came in with merges from `main` after the plan was written and that no heading places yet (`quick_cast_source`, `scry_source`, `scry_anchor_changed`, `scry_marks`, `received_id`; `scry_marks` is a Scry source answer, not a Mark rows one, so it stays out of `Marks`).

**The five merged methods (placed at TV6d).** `quick_cast_source` is `Sources`: it says what Quick Cast fires from the focused pane, the same kind of answer as `insertion_target`. `scry_source` is `Sources`: what Scry's *Mark response as A* / *Compare with A* take, beside `compare_source`. `scry_marks` is `Sources`: the rows Scanner marks to compare, a Scry source answer (not Mark rows). `scry_anchor_changed` is `Sources`: Scry's write-back of anchor A so a tool can badge the item it answers `scry_source` with (only Recast overrides it), so the three Scry methods stay together. `received_id` stays in the core beside `receive`: it is the answer to the last `receive` (Scry's `#N`), and `receive` is core. None of the five is `LensData` or `Lifecycle`. `Sources` is on hold (`TV6c`), so the four wait there; the expected counts are `Sources` 14 and core 33.

**As built (TV6d).** `tools/mod.rs`: `pub trait LensData` after `marks_self!` (the 9 methods with their old docs; every provided method keeps its old default body; `context_line` is required, because its old default needed the tool's id), `context_line_of(&dyn ToolView, &RenderCx) -> ContextLine` (the one fallback: the tab's own line, else `ContextLine::chip(tool.id().title())`), the `lens_data_self!` macro and the two accessors `lens_data()` / `lens_data_mut()` (default `None`). The 13 tools of the table each got an `impl crate::tools::LensData for <Tool>` right after their `ToolView` impl, the methods moved verbatim, and `lens_data_self!();` beside the other accessor macros. No private `NoLensData`: every other default is `None`, `false` or a no-op and reads as one combinator at the call site (`tool.lens_data().and_then(|l| l.menu_count())`, `.is_some_and(|l| l.goes_to_id())`, `lens_data_mut().map_or(GoTo::Unsupported, …)` as before). Call sites: `app.rs` (`lens_shown`, `open_view_menu`, `set_level` before `on_layout`), `ui/mod.rs` (strip row, context line, exchange line), `shell/app_quick.rs` (Space menu Act and Find rows, go to id, search bodies, the Findings count), `shell/app_rail.rs` (rail count), `tutorial/app_live.rs`, `tutorial/app_tutorial.rs`. The plan held: no call site relied on a non-constant default beyond `context_line`. No test double overrode a lens method. `tools/lens_data_pins.rs` pins every tab's answers (classic and lens; count, go-to-id, strip row, exchange line, Space act rows and the context line as drawn) and that both accessors name the same object. The apprentice module's own data struct is also called `LensData` (`tools::apprentice::LensData`); the trait is always named by path there. `ToolView` now has 79 methods (86 − 9 + 2).

**As built (TV6e).** `tools/mod.rs`: `pub trait Lifecycle` after `lens_data_self!` (the 13 methods with their old docs and no-op default bodies; `deadline` is `None` by default), the `lifecycle_self!` macro and the two accessors `lifecycle()` / `lifecycle_mut()` (default `None`). No fallback type: every default is a no-op or `None`, so a call site reads one combinator. The 15 tools of the table (all built-ins but Dashboard and Scanner, plus `PluginTab`; the plan held) each got an `impl crate::tools::Lifecycle for <Tool>` right after their `ToolView` impl, the methods moved verbatim, and `lifecycle_self!();` beside the other accessor macros. Call sites: `app.rs` (`share_config`, `actions_config` and `findings_config` on reload, `render_config`, `config_failed`, `next_deadline`, `tick`, `on_hide`/`on_show` when a tab is selected, `start_project`, `before_exit`, `attach_engine`), `config/app_notice.rs` (`config_failed`), `tutorial/app_example.rs` (`example_project`), `shell/app_quick.rs` (`on_attach` of a lens tab). Every fan-out still walks every slot in tab order and still builds a `ToolCx` and runs its requests for each slot; only the call itself is skipped for a tab without hooks, which was the no-op. `next_deadline` reads `tools.iter().filter_map(|t| t.lifecycle().and_then(|l| l.deadline()))`, the tick loop `get(i).and_then(|t| t.lifecycle()).and_then(|l| l.deadline())`: no allocation, the same order, and a tab without hooks contributes no deadline, as before. No test double overrode a lifecycle method. Tests that called a hook on a concrete tool import `Lifecycle`. `tools/lifecycle_pins.rs` pins, written against the old trait first: every tab's answers to each hook in a fixed order (state changed, requests queued, timer armed; with and without an engine), the app's fan-out order and receivers through a recording stand-in on every slot and a plugin slot (attach, select, tick only on due tabs, reload, reload failure, project, example project, quit), and that both accessors name the same object. `ToolView` now has 68 methods (79 − 13 + 2).

**As built (TV6f).** `tools/mod.rs`: `pub trait Modal` after `lifecycle_self!` (the 9 methods with their old docs and default bodies: `None`, `false`, an empty `held`, no-op `on_dialog` and `menu_opening`; `on_dialog_checked` and `on_dialog_extra` keep their defaults that call `on_dialog`), the `modal_self!` macro and the two accessors `modal()` / `modal_mut()` (default `None`). No fallback type: every default is a constant or a no-op, so a call site reads one combinator. The 12 built-ins of the table each got an `impl crate::tools::Modal for <Tool>` right after their `ToolView` impl, the methods moved verbatim, and `modal_self!();` beside the other accessor macros (the plan held: Proxy, Recast, Ritual, Target, Scanner, Logger, Findings, Jobs, Oracle, Canary, Settings, Apprentice; `PluginTab` overrides none). Target keeps its own `Modal` enum; the trait is always named by path there, and tests import it as `use crate::tools::Modal as _;`. Call sites: `app.rs` (`capturing_keys` reads the active tab's `modal().is_some_and(|m| m.captures_keys())` with no overlay, so the keymap chain and raw-key capture are decided exactly as before; `answer_dialog`, `answer_checked_dialog` and the extra-button path reach `tools.get_mut(tool.index()).and_then(|t| t.modal_mut())`, the same built-in slot as before, so a tab without `Modal` drops the answer as the old no-op did and a plugin tab still never hears a `Purpose::Tool` answer; `open_menu`'s `menu_opening`; `held_items` walks every tab in tab order), `ui/status_bar.rs` (modal keys, the self-naming window, no hints while a tool modal is open), `tutorial/app_live.rs`. The `Answers` (app tests) and `Recorder` (`target/run.rs` tests) doubles implement `Modal`. `tools/modal_pins.rs` pins, written against the old trait first: every tab's reads and its answers to a stray dialog and a menu opening, the app reading the active tab's modal (raw-key capture, status line wide and narrow, a self-naming window, the quit dialog's `held` lines in tab order) through a stand-in, dialog answers routed through `Purpose::Tool` (confirm, cancel, checked, extra, not shown) to a tab that answers, to Scry (no `Modal`: nothing changes) and past a plugin tab, and that both accessors name the same object. `ToolView` now has 61 methods (68 − 9 + 2).

**Merged after TV6f (main `4e7ddbec`, EG5/EG6).** `graph_node` now returns `hexe_core::graph::view::EntityRef` and `adjust_pivots` takes `&EntityRef`; both stay `Sources` (TV6c), unchanged in place. One new method: `graph_selection() -> Option<GraphSelection>` (a param or cookie name selected in a request editor, overridden by Proxy and Recast) is `Sources`, beside `graph_node`; `Sources` is 15 at `TV6c`. Target's `Lifecycle` impl took main's `deadline` (the Graph view and live card deadlines) and `on_tick` (the Graph view's live tick, held by `ToolCx::held()` and the Target's own modal; the live card tick) changes; the app's tick loop builds its `ToolCx` with `.holding(self.live_holds())` and calls `lifecycle_mut()`. `ToolView` now has 62 methods.

**As built (TV6g).** `tools/mod.rs`: `pub trait TutorialFacts` after `modal_self!` (the 4 methods with their old docs and default bodies: `ToolFacts::default()`, no-op `tutorial_preview` and `tutorial_rows`, `false`; the name does not collide with the `crate::tutorial::check::ToolFacts` struct), `tutorial_facts_of(&dyn ToolView) -> ToolFacts` (the one fallback, because the default is a value, not a constant: the tab's own facts, else `ToolFacts::default()`), the `tutorial_self!` macro and the two accessors `tutorial()` / `tutorial_mut()` (default `None`). The 6 tools of the table each got an `impl crate::tools::TutorialFacts for <Tool>` right after their `ToolView` impl, the methods moved verbatim, and `tutorial_self!();` beside the other accessor macros (the plan held: Proxy, Recast, Target, Scanner, Findings, Settings; Target is the only `intrusive_on_screen`, Settings the only `tutorial_preview` / `tutorial_rows`; no test double overrode one). Call sites: `tutorial/app_tutorial.rs` (the named checks' facts of the active tab, Scanner's and Findings' slots), `tutorial/app_live.rs` (first-visit tour triggers on Recast's facts; `intrusive_moment` reads the active tab's `tutorial().is_some_and(|t| t.intrusive_on_screen())`, the U9 live tip's rising edge and its only reader, so a tab without the capability is `false` as before; `preview_sync` / `preview_end` / the tip rows reach the Settings slot's `tutorial_mut()`, so the preview and rows still go to Settings alone), `ui/tutorial.rs` (the card's facts). Every read keeps its `Option` shape: a missing tab is still `None`, a tab without the capability still answers `ToolFacts::default()`. `tools/tutorial_facts_pins.rs` pins, written against the old trait first: every tab's facts and intrusive row (classic and lens, Proxy with twenty rows, Recast with a response), which tabs change state or screen when handed the preview (on, off) and the tip rows (only Settings' rows draw), the rows reaching Settings › Tutorial, and that both accessors name the same object. `ToolView` now has 60 methods (62 − 4 + 2).

**As built (TV6c).** `tools/mod.rs`: `pub trait Sources` after `tutorial_self!` (the 15 methods with their old docs and default bodies), a private `NoSources` that implements it with those defaults, `sources_of(&dyn ToolView) -> &dyn Sources` (the one fallback for the 13 reads: `tool.sources().unwrap_or(&NoSources)`), the `sources_self!` macro and the two accessors `sources()` / `sources_mut()` (default `None`). The non-trivial defaults are written once, in the trait's provided bodies: `finding_source` is `Err(NO_SOURCE)`, `quick_cast_source` is `Err(QUICK_CAST_NO_REQUEST)`, `no_response_toast` is `"No response here · select a row with one"`; `NoSources` only inherits them, so no call site repeats one. The two writes go through `sources_mut()`, where `None` is the old default: `tool.sources_mut().and_then(|s| s.insertion_host())` (no host) and `if let Some(s) = tool.sources_mut() { s.scry_anchor_changed(key) }` (nothing to badge). `insertion_host` keeps its borrow shape: the app still takes `self.tools.view_mut(tab)` (a borrow of the `tools` field alone) and gets a `&mut Editor` that lives as long as that borrow, so `enter_insertion`, `leave_insertion` and `sync_insertion_overlays` read and write the other `AppState` fields around it as before, and they ask the same tab (the active one on entry, `InsertionView::tool()` afterwards). The 10 built-ins of the table each got an `impl crate::tools::Sources for <Tool>` right after their `ToolView` impl, the methods moved verbatim, and `sources_self!();` beside the other accessor macros: Proxy (11 methods), Recast (12), Ritual (5), Target (4), Scanner (3), Scry (3), Logger (4), Findings (3), Oracle (2), Canary (3). `PluginTab` overrides none and stays without the capability; the `Source` double of the Findings tests implements `Sources` for its `finding_source`. Implementors of the merged methods, verified: `quick_cast_source` Proxy, Recast, Ritual, Logger; `scry_source` Proxy, Recast; `scry_anchor_changed` Recast; `scry_marks` Ritual, Scanner; `graph_selection` Proxy, Recast. `adjust_pivots` is Target's alone. Call sites: `app.rs` (Scry mark, compare and anchor sync; the pivot popup's `graph_selection` / `graph_node` and `adjust_pivots` on the active tab; insertion mode's host, target and base row; Quick Cast; the menu reasons of Create finding and Quick Cast; Send to Scry with the Render fallback and the no-response toast; Create finding / Add as evidence; the Oracle payload note), `tools/quick_cast_ask.rs`, `apprentice/app_window.rs` (the window's "about"), `verbs/app.rs` (Send to Transmuter's Render source, the scan target), `shell/app_quick.rs` (Space menu rows and the Act title), `tutorial/app_tutorial.rs` (the scripted replace). Every read still asks the same tab; a tab without the capability answers exactly the old defaults. Two calls inside tools name the trait (`Proxy::message_compare_source` imports it for `render_source`; Target's hints call `Sources::finding_source(self)`). `config::Sources` and the engine world's `Sources` are other types; the trait is named by path (`crate::tools::Sources`) outside `tools/mod.rs`, and tests of a concrete tool import it as `use crate::tools::Sources as _;`. `tools/sources_pins.rs` pins, written against the old trait first: every tab's answers to the 13 reads and `insertion_host` with each of its panes focused in turn (Proxy with a selected row, Recast with a response), that a fresh tab keeps the pivots as answered, that only Recast changes when Scry's anchor is set, and that both accessors name the same object.

**TV6 is complete.** `ToolView` has 47 methods: the 33 of the core (31 and, under `cfg(test)`, `as_any` / `as_any_mut`) and the 14 accessors (60 − 15 + 2). Per capability trait: `Resizable` 16 (and its two required `split_panes` / `split_panes_mut`), `Marks` 8, `Sources` 15, `LensData` 9, `Lifecycle` 13, `Modal` 9, `TutorialFacts` 4; 74 moved in all. 33 + 74 = 107: the 101 of the plan, the five merged before `TV6d` and `graph_selection`.

**Merged after TV6 (main `3f740f0b`, EG5b).** Three new methods, none in the core: `edit_entity() -> Option<EntityRef>` (what `graph.tag_add` / `graph.tag_remove` / `graph.note_edit` edit; default `self.graph_node()`) is `Sources`, beside `graph_node`. `menu_edit() -> Option<MenuEdit>` (the `Edit` group of an entity's own context menu, with why its rows are disabled; default `None`) is `Sources`, beside `edit_entity`, whose answer it is built from. `untagged_busy_host_on_screen() -> bool` (the tags live tip; default `false`) is `TutorialFacts`, beside `intrusive_on_screen`. Target alone overrides the three, in its `Sources` and `TutorialFacts` impls; its `tutorial_facts` took main's `entity_tagged`. Call sites: `app.rs` (`sources_of(tool).menu_edit()` when the menu is built), `app_entity_edit.rs` (`sources_of(t).edit_entity()`), `tutorial/app_live.rs` (`tutorial().is_some_and(|t| t.untagged_busy_host_on_screen())`). A tab without the capability answers the old defaults (`None`, `None`, `false`). `ToolView` stays at 47 methods; `Sources` is 17, `TutorialFacts` 5; 77 moved in all.

## 7. Proof: adding a built-in tab with sub-views

A hypothetical `Notes` tab with views `all` and `pinned`, shown in the Findings lens:

1. Create `tools/notes/mod.rs`: the `Notes` struct, `impl ToolView`, and `pub fn descriptor()` naming title `Notes`, layout key `notes`, layout views `all`/`pinned`, two `LensPlacement`s in `Lens::Findings`, and its palette rows.
2. Add `Notes => notes,` to `builtin_tabs!` (appended last, so `tab.select.N` targets do not move).

That is all for a tab that uses existing actions and pane contexts. Tab bar, lens switcher, rail count, `Go to Notes`, layout persistence and the keymap chain follow from the registry.

Two things are deliberately outside this path:

- New commands for the tab are new `Action` variants (`action.rs`). Architecture rule 3 makes `Action` the single choke point.
- A tool-level keymap table `[notes]` needs a `Context` variant and a section in `assets/keymap.default.toml`.

## 8. Phases

| Phase | Scope | Agents | Acceptance |
|---|---|---|---|
| 1 Registry | `TabKey`, `TabId`, `TabRegistry`, built-ins only | impl, qa-engineer | No test edited. New tests: registry order, slot = `ToolId::index()`, stale id resolves to `None` |
| 2 Descriptors | `TabDescriptor`, `builtin_tabs!`, derived tables | impl, qa-engineer, qa-tester smoke | No test edited. Derived lens tables equal the old constants. `grep` shows `match` on `ToolId` only at the registration site |
| 3 Read-only plugin tab | D1 type switch commit, `Surface::View`, model, plumbing, `PluginTab`, native example (list + detail) | impl, qa-engineer, ux-engineer, qa-tester | Tests: model caps, error pane, unknown widget placeholder |
| 4 Interaction | Events, `Action::PluginView`, effects, keymap context, mouse | same four | Keyboard and mouse both drive the example |
| 5 Lifecycle and polish | Runtime register/unregister, layout persistence, overflow tests, Rhai bindings and example, author docs, tutorial checklist | same four | Load adds the tab, unload removes it, no restart. Test: unregistering the active tab focuses Extensions |
| 6 Slim `ToolView` | Section 6.8, one group per invocation | impl, qa-engineer, qa-tester smoke at the end | No behaviour change; snapshot tests unchanged |

Every phase gate: `cargo fmt`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`, run by the agent and again by the main session.

## 9. Risks

1. **Lens tables drift.** Deriving `LENSES`/`VIEWS` could reorder a switcher. Mitigation: the row-for-row equality test in Phase 2.
2. **`Context` stops being a plain closed enum.** Code that iterates `Context::ALL` (help, keymap docs, conflict checks) must also visit plugin contexts. Mitigation: one `Keymap::contexts()` iterator replaces direct `ALL` use in Phase 4.
3. **The D1 type switch is a large mechanical diff** (about 650 test sites). Mitigation: its own commit, no other change in it.
4. **A stuck native plugin holds the dispatch thread**, which also runs HTTP hooks. Mitigation: views get their own dispatch thread, separate from hook dispatch.
5. **Hostile or sloppy view models** (huge tables, escape sequences). Mitigation: clamp in core, escape model in the TUI, both tested with property tests.
6. **Plugin key suggestions shadowing user habits.** Mitigation: `[global]` and pane contexts always win; conflicts are listed in Extensions.
7. **Phase 6 touches every tool.** Mitigation: one capability per commit, snapshots as the oracle.
8. **Tutorial gate.** Phases 3 to 5 are interactive, so `docs/ux/plugin-views.md` needs a tutorial checklist and the headless tutorial test must stay green.
9. **Branch base.** Work is on local `main`; other lanes editing `app.rs` and `tools/mod.rs` will conflict. Mitigation: merge `main` into the branch before each phase.
