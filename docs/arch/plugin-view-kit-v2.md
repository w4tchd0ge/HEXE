# Plugin view kit v2 as node descriptions (ST6): design note

Status: **design note, 2026-12-20.** The open questions in §10 (O1–O4) were decided by the user on
2026-12-20, all as recommended (`docs/design/decisions.md`); the build is under way (ST6.1/ST6.2 first). Item `ST6` in `PROJECT_CHECKLIST.md` (WP-T6 in
[`semantic-tree.md`](semantic-tree.md) §16); it folds into `PC4` / `PC5` and WP-18. Verified
against local `main` at `8b09028a9`. Paths are under `crates/` unless they start with `docs/`.

A document of its own, like [`plugin-process-runtime.md`](plugin-process-runtime.md):
[`plugin-contributions.md`](plugin-contributions.md) is the PC1–PC9 phase plan and already long,
and this note has to sit between it and the semantic-tree spec. `plugin-contributions.md` §6.3
points here.

## 1. What is already decided, and what this note builds on

| Source | What it fixes for ST6 |
|---|---|
| D13 (2026-12-12), `semantic-tree.md` §1, §19 | Option C: the tree is the UI's one source of truth; view kit v2 (`PC4`, `PC5`) and WP-18 become **node descriptions**; plugins dispatch through the same dispatcher (rule 3, rule 10) |
| Plugin contributions (2026-12-06), §6 shared rules | **Additive on plugin API major 1**: new `Registrar` methods, new variants of `#[non_exhaustive]` enums, new defaulted trait methods, new optional Rhai keys and kinds; no existing type changes shape. One API minor per phase that adds a surface |
| D7 | `VIEW_API_VERSION` stays 1 and is no gate; the one gate is `API_VERSION` |
| D9 | A bare `.rhai` script is API 1.2 forever for version-gated defaults; it may still declare new surfaces (it declares commands and tools today) |
| `semantic-tree.md` O7 | `AgentExposure` of plugin actions defaults to **`Never`**, raised only by the user per plugin (with the PC6 grants) |
| `semantic-tree.md` §12, rule 10 | Plugin text is `Origin::Plugin(id)`, exported `untrusted: true`, escaped; nothing that sends traffic or changes scope is reachable through the agent surface |
| `semantic-tree.md` §14 | v1 panes map to nodes without plugin changes; the conformance test pins each corpus view's subtree and its action set; plugin-tab cell snapshots stay byte-identical |
| PC1 corpus README | The corpus files and `plugin_corpus_pins/` are a hard freeze (add-only); the TUI corpus snapshots change only in a look-only commit, never in one that adds an API surface |
| PC8 decision (2026-12-17), `plugin-process-runtime.md` §4.2 | A process plugin's answers are JSON → Rhai `Dynamic` and read by **the same readers** (`rhai_views`, …), so whatever Rhai can declare, a process plugin can, with the same caps |
| ST5 (user 2026-12-17) | Views are ported to the tree **as they are**: screens unchanged, redesign looks later |
| ST5 lane E, QA-3063 | Only `PluginTab` and test probes still use the `Opaque` shim; ST6 removes it |

## 2. Current state (verified)

| Claim | Where |
|---|---|
| The view kit on main is **v1** (TV3–TV6): panes `List`, `Table`, `Text`, `KeyValue` (+ `Unsupported`), view-level `ActionDecl`s, index-based events (`Select`, `Activate { pane, row }`, `Invoke { action }`, `Input`) | `hexe-core/src/plugin/view.rs:237`, `:598`, `:839`, `:1042` |
| `PC4` / `PC5` (the planned v2 panes Form, Input, Tree, Message, sub-views, dialogs, slots) are **not built**; their §6.3 shapes are design only | checklist `PC4`, `PC5` unticked |
| `API_VERSION` is **1.8** (PC10, plugin tools). `feat/pc8-process-runtime` and `feat/plugin-zip-install` are at 1.7 and claim nothing past 1.8 | `hexe-core/src/plugin/mod.rs:177` |
| `PluginTab` draws itself (`render.rs`) and records `HitTarget::Button` / `Pane` / `Row`; it has no `ToolView::tree`, so `AppState::ui_view` meets it as the `Opaque` shim | `hexe-tui/src/app.rs:2184-2199`, `dispatch.rs:89-127`, `:161`, `:272` |
| The vocabulary has what plugins need: `NodeKey::Plugin { plugin, key }` (key ≤ 64 bytes, spelled `plugin:<id>:<key>`), `TreeText::plugin(..)` (`Origin::Plugin`), `AgentExposure`, `Count` | `hexe-core/src/tree/key.rs:89`, `text.rs:60`, `action.rs:80`, `mod.rs:38` |
| Role renderers exist for `Table`, `Document`, `Toolbar`, `Field`/`Form`, `Dialog`, notices, rules, context line, label, message; none yet for a bare `List` or a `DescriptionList` | `hexe-tui/src/ui/roles/` |
| **No pivot finishing pass**: `NodeSpec` has no entity; `Role::EntityRef` is used once (Recast's target); `ToolView::graph_node` is still per view | `semantic-tree.md` §6 (design), `tools/recast/tree.rs:415`, `tools/mod.rs:2775` |
| Agents: `ui_act` needs `listed(exposure)` **and** `agent_may_run(action)`; no plugin `Action` is in `agent_may_run`, and the same gate answers AT-SPI requests | `hexe-tui/src/a11y/allow.rs`, `shell/tree.rs:48` |
| The **frozen corpus exists** (PC1): 11 files at API 1.2 (7 examples, 2 Rhai demos, `limits.rhai`, `fixture.rs`), SHA-256 per file, core pins in `plugin_corpus_pins/`, cell pins of every corpus view (lens, 80×24 and 120×40) in `tools/plugin_tab/corpus_pins.rs` | `hexe-core/tests/plugin_corpus/README.md` |
| `docs/ux/plugin-views.md` has no tree schema section yet (the DoD tree gate) | — |
| Open: QA-2570 (trivial TV5 leftovers; per-action status hints fall out of node actions), QA-3063 (the shim, plugin part), QA-2998 (per-frame tree cache), QA-3049 (repeated group names in help/palette) | `docs/qa/ISSUES.md` |

## 3. What a plugin declares

### 3.1 The rule: panes stay, each pane is a node template

A plugin still never draws, never reads a key, never places a hit region. It declares **meaning**:
for each view its panes, and in each pane its rows with a stable key, the entity a row stands
for, and the actions a row offers. HEXE turns every pane kind into a fixed **node template**
(below) over the existing roles; layout, look, focus, keys and hit areas stay HEXE's.

Why templates over the plugin handing in a raw `NodeSpec`: `NodeSpec` carries fields a plugin
must not set (`Origin::Hexe` text, `AgentExposure`, `context`, `count`, arbitrary roles such as
`RequestView` or `Dialog` with `MODAL`), and it is HEXE's internal vocabulary, which must stay
free to change. A plugin's declaration is a narrower, plugin-owned type that HEXE **converts**;
the conversion is where every cap, every `Origin::Plugin` and every `Never` is applied, once.
A free-form "nodes" pane is designed in §3.5; it ships with `PC4` (**O1**, decided 2026-12-20).

### 3.2 v2 additions (core, `hexe-core/src/plugin/view.rs`, additive)

```rust
#[non_exhaustive] pub enum PaneKind  { .., Rows }
#[non_exhaustive] pub enum PaneModel { .., Rows(RowsPane) }

/// A list (no columns) or a table (columns) whose rows have identity. New in API 1.9.
#[non_exhaustive] pub struct RowsPane {
    pub title: Option<String>,
    pub columns: Vec<Column>,          // empty: a list, one cell per row
    pub rows: Vec<RowDecl>,
    pub empty: Option<StyledLine>,     // the empty state's second line (WP-18 "empty states")
    pub truncated: Option<Truncation>,
    pub rejected: RowRejects,          // what the clamp fixed: duplicate/bad keys, bad entities, unknown actions
}
#[non_exhaustive] pub struct RowDecl {
    pub key: String,                   // the plugin's domain id, unique in the pane, 1..=64 bytes
    pub cells: Vec<StyledLine>,        // one per column (one for a list)
    pub entity: Option<String>,        // entity ref text: `host:a.example`, `request:42`, `entity:<durable key>` …
    pub actions: Vec<ActionId>,        // ids of the view's ActionDecls this row offers, <= 8
}
impl RowDecl { pub fn new(key, cells) -> Self; pub fn entity(self, r: &EntityRef) -> Self; pub fn action(self, id) -> Self }

#[non_exhaustive] pub enum ViewEvent { ..,
    RowSelect   { pane: usize, key: String },
    RowActivate { pane: usize, key: String },
    RowInvoke   { pane: usize, key: String, action: ActionId },   // an action run on a row
}
```

- **Only `Rows` panes get the `Row*` events**; a v1 pane keeps getting `Select` / `Activate`
  by index and view-level `Invoke`, so no v1 plugin sees an event it does not know.
  `RowSelect` is like `Select` (no effects, newest wins); `RowActivate` and `RowInvoke` allow
  effects (`ViewEvent::allows_effects`).
- **Keys.** Any UTF-8 without controls, 1–64 bytes (`tree::MAX_PLUGIN_KEY`). A missing, bad or
  repeated key does not hide the row: the clamp keys it by its index and counts it in
  `rejected` (the pane's truncation note says `2 rows without a usable key`). The tree then
  keys that row `Ordinal(index)`.
- **Entity.** Parsed in the clamp (`EntityRef::from_str`, ≤ 256 bytes); a ref that does not
  parse is dropped from the row and counted. Whether it *resolves* is asked only when the user
  pivots (off the UI thread, as today's pivot popup does). Scope of what a plugin may link: **O2**.
- **Row actions** must name an `ActionDecl` of the same model; others are dropped and counted.
  A disabled `ActionDecl` makes the row's action disabled too, with its reason.
- **No action kinds, no consequences.** WP-18's `Destroys` is `PC4`'s `Confirm` effect (the
  plugin asks, HEXE draws the dialog, Cancel is default); `Sends` is `PC9` through the outbound
  confirm. Every plugin action is `ActionKind::Secondary` in the tree, a row's activate is
  `Primary`.
- **Style roles stay paint**: `StyleRole` on spans colours the cells (a layout hint, never in
  the tree, never exported). WP-18's extra roles (severity, status, scope, method) are additive
  `StyleRole` variants and stay WP-18's.

### 3.3 Rhai and process plugins (one reader)

```text
pane    #{ kind: "rows", title, columns: [ "Header" | #{ header, align } ], empty: line,
           rows: [ #{ key, cells: [ line ] | line: line, entity: "host:a.example", actions: [ "scan" ] } ] }
ev      #{ kind: "row_select" | "row_activate" | "row_invoke", pane, key, action }
```

A new kind, not new keys on old shapes: a v1 list row `#{ text, role }` is a span map, and a
`key` added to it would silently change a 1.2 script's tree. `kind: "rows"` is unknown to every
older host (`Unsupported` placeholder) and a manifest declaring `api = "1.9"` is refused there
first. A bare script may use it (D9 gates only defaults). PC8 needs nothing of its own: a process
plugin's `view` / `on_view_event` answers go through `rhai_views` after JSON → `Dynamic`
(PC8 §4.2), so the shape, caps and refusals are the same by construction.

### 3.4 How every pane kind maps to nodes

The view's subtree, `NodeKey`s in `#…`, plugin text in `«…»` (`Origin::Plugin(id)`), HEXE's in
`"…"`:

```text
Place("plugin") «Hosts seen» #plugin:<id>:<view>   context plugin-<id>-<view>   {<every view action>, plugin_view.actions}
├─ Label "◇ plugin" value «<id>»                    identity cue (HEXE chrome, never plugin-styled)
├─ Status «12 hosts»                                 model.status (absent when none)
├─ Toolbar "Actions" #actions
│  ├─ Button «Refresh» #plugin:<id>:refresh {refresh}          one per ActionDecl, model order
│  ├─ Button «Export» [disabled] description «CA expired» {export}
│  └─ Button "⋯" #more {plugin_view.actions}
└─ Split #panes
   ├─ Region «Hosts» #pane-0 context list [focused]
   │  └─ Table … count {total, first_shown}
   │     ├─ Row #header → ColumnHeader «Host» …
   │     └─ Row #plugin:<id>:<row key> [selected, focused] entity host:a.example
   │        {nav.confirm (Primary → RowActivate), scan (→ RowInvoke), graph.pivot}
   │        └─ Cell «a.example» …
   └─ Region «Detail» #pane-1 → DescriptionList / Document
```

| Declared | Nodes | Row key |
|---|---|---|
| v1 `List` | `List` › `ListItem` (label = the line's text) | `Ordinal(i)` (v1 rows have no id) |
| v1 `Table` | `Table` › header `Row` of `ColumnHeader` + `Row` › `Cell` (the ST5 `Table` shape) | `Ordinal(i)` |
| v1 `Text` | `Document`; drawn from a paint payload (the cached lines, `Arc`), value = first line + length (≤ 4 KiB) | — |
| v1 `KeyValue` | `DescriptionList` › `Term` + `Definition` | `Ordinal(i)` |
| v1 `Unsupported` | `Region` › `Status "Unsupported widget"` description `"needs a newer hexe"` | — |
| v2 `Rows` | as `List` (no columns) or `Table`, rows keyed `Plugin { id, key }`, `entity` set, row actions | the plugin's key |
| States | Loading → `Status "Loading <Title>"`; waiting → `Status` `BUSY` + buttons `DISABLED`; fault → `Alert "✗ <id> failed"` with `plugin_view.reload` and `extensions.show`; empty pane → `Status "Nothing to show"` | — |

v1 rows keep index semantics exactly as today (selection kept by index, `Select` by index): the
corpus forbids a change. A `Rows` pane keeps the selection **by key** across models (the focus
rule of `semantic-tree.md` §8), which is the point of keys.

### 3.5 Free-form nodes pane (designed here; ships with PC4, O1)

```text
pane  #{ kind: "nodes", title, nodes: [ node ] }
node  #{ key, role, label, value, entity, actions: [ id ], children: [ node ] }
role  "group" | "heading" | "paragraph" | "list" | "item" | "terms" | "term" | "definition" | "status" | "button"
```

A closed role set (no `Dialog`, `Field`, `RequestView`, `MODAL`, `Window`), depth ≤ 4, ≤ 512
nodes per pane, drawn by one flow layout (a column of blocks). `button` offers exactly one view
action. Everything else as `Rows`: keys, entity, `Origin::Plugin`, `Never`.

### 3.6 What a plugin can not do

- Draw a cell, choose a colour, place or size a hit region, set focus or a key.
- Write HEXE text: every string it sends is `Origin::Plugin(id)`; HEXE's chrome (the `◇` cue,
  state copy, `⋯`, group prefixes in help and palette) is HEXE's and never concatenated with
  plugin text in one label.
- Reach the agent surface: every node action it causes is `AgentExposure::Never` (§5.4, O3).
- Send traffic, open a socket or change scope through a node (unchanged: `PC9` is the only send).
- Name a HEXE action: plugin action ids have no `.` and HEXE's all do (`keymap/plugin.rs`), so a
  plugin action can never resolve to a built-in one.

## 4. How HEXE builds the tree

### 4.1 Builder, cost, caps

`tools/plugin_tab/tree.rs` builds the subtree from the tab's cached, already clamped model; it
never calls plugin code (rule 5). Twice per frame, as ST5's views do: lean for the dispatcher
(window = the list's page) and with the frame's layout for drawing (shed columns `HIDDEN`).

- **Virtualised.** Only the drawn window of each pane plus the selected row become nodes, with
  `Count { total, first_shown }`. Worst case per view: 4 panes × (page + 1) rows × (16 cells + 1)
  + ~40 chrome nodes ≈ 4,400 nodes at 60 rows; a typical 2-pane view at 200×60 is ~600 nodes,
  the ST1 bench's Traffic screen (66 µs build). The bench gains a 5,000 × 16 plugin table.
- **Text** is cut to 4 KiB per node by the builder (as for every node); a Text pane draws from a
  paint payload (`Arc` of the model's lines), never from the 4 KiB value.
- **No per-model conversion cache** is needed: escaping and key encoding run for window rows
  only, what `render.rs` already does per frame. The general per-frame cache stays QA-2998.
- **Hostile sizes** are cut twice: the core clamp (4 panes, 5,000 rows, 16 columns, 512 B cells,
  256 KiB text, 32 actions, 8 row actions, key and entity lengths, the nodes pane's 512 / depth 4)
  before the model leaves the engine, then the tree builder's own caps (depth 64, 262,144 nodes,
  duplicate/colliding ids dropped and listed in `Tree::problems()`). A plugin cannot make the
  builder panic or allocate past the clamp.

### 4.2 Actions and the dispatcher (rule 3)

| Node action | Offered by | Resolves to | Event to the plugin |
|---|---|---|---|
| `<id>` (bare plugin action id) | the `Place` node (so keys find it on the focus path) and its `Button` | `Action::PluginView { tab, action }` | `Invoke { action }` |
| `<id>` on a row | that `Row` / `ListItem` | new `Action::PluginRow { tab, pane, key, action }` | `RowInvoke` |
| `nav.confirm` | every row | `PluginView` activate (v1) / `PluginRow` activate (v2) | `Activate` / `RowActivate` |
| `plugin_view.actions`, `plugin_view.reload` | `Place` (`reload` only while faulted) | as today | — |
| `graph.pivot` | every node with an entity | `Action::PivotOpen` on it | **none** |

The resolve table is `tools/plugin_tab/tree.rs`'s; an action resolves only if the node offers it
in the current tree (`View::resolve`), so a stale key, a vanished row or an action the model
dropped does nothing. Disabled actions are `DISABLED` nodes and keep today's toast. The keymap
chain is unchanged: `plugin-<id>-<view>` on the `Place` node, `list` on the pane, then `global`;
plugin suggestions still lose to both (`keymap/plugin.rs`).

**Entity pivots** need two pieces ST6 builds for everyone, not only plugins:
`NodeSpec::entity: Option<EntityRef>` (serde default; a row stays a `Row`, which the `Table`
role needs, rather than becoming `Role::EntityRef` as §6 sketched; `Role::EntityRef` stays for
standalone links) and the §6 **finishing pass** that gives every node with an entity
`graph.pivot` and puts its pivots first in the context menu. `ToolView::graph_node` then
defaults to "the focus path's nearest entity", and `PluginTab` needs no code of its own for it.
The plugin hears nothing about a pivot.

### 4.3 Focus, help, palette

Focus is the tab's pane index and each pane's selection, marked `FOCUSED` / `SELECTED`; the
focus path is computed from the tree (ST3). Keyed rows are restored by identity; v1 rows by index.
Help and palette come from `View::node_groups`: `◇ <id> · <Title>` for the view, `… · <pane
title>` for a pane; the `◇ <id>` prefix is HEXE's and always present, so a plugin title cannot
pose as a HEXE group (QA-3049's repetition rule applies unchanged). Per-action status hints
(QA-2570's first point) come from the focus path's node actions. The tour card anchor
`button:plugin_view.actions` is the `⋯` button node.

### 4.4 Export: AT-SPI and `ui_snapshot`

The subtree is exported like any other: plugin text marked `untrusted: true`, escaped, ≤ 4 KiB;
`entity` exported as its ref text; `Count` as set size and position. `ui_snapshot` lists for a
plugin node only the actions an agent may run: in ST6 none but `graph.pivot` (O3). `ui_act` on a
plugin action is refused `not offered to agents` by `allow::listed` (exposure `Never`) and again
by `agent_may_run` (no `PluginView` / `PluginRow` in the table). AT-SPI's primary action on a
plugin row is refused by the same gate, as for every built-in action not in the table; the
keyboard is how a screen-reader user acts, as today.

## 5. Compatibility and version

- **v1 keeps working through the adapter** (§3.4), no plugin change. This is decided, not open:
  the 2026-12-06 rule (additive on major 1), WP-T6's "API major stays 1", D7 and the corpus rule
  ("every plugin here loads unchanged and behaves the same in every later version of major 1")
  leave no room for a clean break without a major 2, which nobody asked for.
- **Version: plugin API 1.9**, an additive minor: a new `PaneKind`/`PaneModel` variant, new
  `#[non_exhaustive]` types with constructors, new `ViewEvent` variants sent only to `Rows`
  panes, a new Rhai pane kind and event kinds. No existing type changes shape, no existing Rhai
  function changes meaning. If `PC8` or another surface merges first, ST6 takes the next free
  minor (the number is set in ST6.3's commit, with `API_VERSION`'s pin tests). `VIEW_API_VERSION`
  stays 1 (D7).
- **Same surface for Rhai, process and native plugins** (§3.3). The v1 kinds are not deprecated;
  `docs/PLUGIN_VIEWS.md` recommends `rows` for new plugins.
- **Corpus**: the 1.2 files and pins are not touched; cell pins stay byte-identical (§6).

## 6. Conformance test on the frozen corpus

The corpus exists (PC1, §2). ST6 adds, without editing a corpus file or pin:

1. **Tree pins** for every corpus view after the scripted traffic fixture: one insta snapshot
   per view in the tree snapshot form of `semantic-tree.md` §15 (`Role "label" [state] {actions} #key`, plugin text as `«…»`),
   in a new pin file set beside `corpus_pins.rs`; and a `tree__plugin__<corpus>` capture.
2. **Parity**: the subtree's action set equals what the view offered before (its `ActionDecl`s,
   the menu rows, the bound keys); every key the help overlay shows resolves to a node action;
   every node action resolves to an `Action`.
3. **Unchanged cells**: the existing `corpus_pins.rs` snapshots pass byte for byte on the port
   commit (screens unchanged, ST5's rule).
4. **Untrusted marking**: every text node under the view whose bytes came from the plugin is
   `Origin::Plugin(<id>)`; no `Origin::Hexe` text contains a plugin string (checked by search
   for every plugin string ≥ 3 bytes in HEXE-origin labels).
5. **No agent reach**: every plugin-caused node action has `AgentExposure::Never`; `allow::resolve`
   refuses each; only `graph.pivot` passes.
6. **Hostile declarations**: `limits.rhai` builds within the caps with no panic and only expected
   `Tree::problems()`; a proptest drives arbitrary v2 models (random/duplicate/huge keys, bad
   entities, unknown row actions, 5,000 × 16 tables, deep nodes panes) through clamp → build →
   export and checks: no panic, within caps, ids unique, every `rejected` count matches.
7. **New frozen entries** (add-only, with hashes): `rows-v2.rhai` (keyed rows, entities, row
   actions, a list and a table), `limits-v2.rhai` (asks past every v2 cap), and `nodes-v2.rhai`
   if O1 puts the nodes pane in ST6; their core and tree pins taken at API 1.9 and frozen from
   then on. PC8's reference process plugin later answers the same contracts over RPC.

## 7. Removing the `Opaque` shim

Once `PluginTab` has `ToolView::tree` (ST6.1), in its own commit (ST6.2):

- delete `dispatch::View::opaque`, the `opaque_chain` field, the `Opaque` arm of `View::chain`
  (`dispatch.rs:272`) and the `node_groups` special case (`:161`);
- `AppState::ui_view` takes `tool.tree()` only; `ToolView::tree` loses its default and returns a
  tree, not an `Option`, so a new view that has no tree **does not compile** (rule 10 enforced
  by the type system);
- delete `Role::Opaque` (core `tree/role.rs:134`, `:193`), its mention in the export's fallback arm (`a11y/map.rs:117`) and
  its snapshot spelling; `Unsupported` maps to a `Region` (§3.4);
- move the test probes in `dispatch/tests.rs` onto small ported trees;
- update `semantic-tree.md` §5, §14, §17 "as built", close QA-3063.

## 8. Testing

| What | How |
|---|---|
| The port changes no screen | `corpus_pins.rs` and every `plugin_tab` cell snapshot byte-identical; `scripts/capture-ui.sh --check` green with only new `tree__plugin__*` files |
| Tree | tree snapshots per state (loading, waiting, fault, empty, populated, unsupported, clamped) and per corpus view; dispatcher tests (actions resolve, help keys resolve) |
| v2 core | unit + proptest of `RowsPane` clamp and the Rhai reader (`rows`, row events), PC1-style pins of `rows-v2.rhai` |
| Selection by key | a model that inserts above the selected row keeps the selection on its key; v1 still by index |
| Entity | a row with `host:` pivots (`graph.pivot` on the node, the pivot popup leads the context menu); a bad ref is dropped and counted; the plugin gets no event from a pivot |
| Agents | `ui_mcp_smoke` gains a plugin tab: `ui_snapshot` marks plugin text untrusted and offers no plugin action; `ui_act` refuses each |
| Cost | the tree bench gains a 5,000 × 16 plugin table at 200×60 (target: within `semantic-tree.md` §10's budget) |
| Real app | native demo and two corpus scripts by keyboard and mouse: rows, buttons, `⋯`, right-click menu, palette, help, a pivot from an entity row, the tour card |
| Tutorial | `docs/ux/plugin-views.md` tutorial checklist filled (expected: steps `none`, tour card unchanged); the headless tutorial test green |

## 9. Build plan

| Part | Content | Size |
|---|---|---|
| ST6.1 | Port `PluginTab` to the tree **as it is**: `tools/plugin_tab/tree.rs` (v1 adapter, states, resolve table), `ToolView::tree`, drawing from the frame tree (`Table` / `Document` roles where cells stay identical, else the tab's look over the node's cells, the ST5 recipe), every press placed as its node, tree snapshots and captures, tree schema in `docs/ux/plugin-views.md`. No API change | M |
| ST6.2 | Remove the `Opaque` shim (§7) | S |
| ST6.3 | Core API 1.9: `RowsPane`, `RowDecl`, row events, clamp (keys, entity parse, row actions, `rejected`), Rhai reader, `API_VERSION` + pins, `docs/PLUGIN_VIEWS.md` / `docs/EXTENSIONS.md`, new corpus entries | M |
| ST6.4 | TUI for v2: keyed rows and selection by key, `Action::PluginRow`, row actions in the row menu and palette; `NodeSpec::entity`, the pivot finishing pass, `graph_node` from the focus path | M |
| ST6.5 | Conformance suite (§6), the MCP smoke case, the bench, real-app run | S–M |
| (ST6.6) | Only if O1 = (a): the `nodes` pane (core, reader, flow layout, corpus entry) | M |

ST6.1 and ST6.2 need no decision and can start first. Each part is one commit or a small series;
one gate at the end.

## 10. Open questions for the user (all decided 2026-12-20)

1. **O1 — The free-form `nodes` pane (§3.5).** (a) Build it in ST6. (b) ST6 ships pane templates
   and keyed `rows` only; the `nodes` pane ships with `PC4`, which brings the other roles a free
   pane wants (form, input, tree, sub-views) and their renderers. (c) Never; templates only.
   **Recommended: (b).** Every guarantee (ids, entity, actions, export, caps) comes with the
   templates; a free pane mostly adds a layout HEXE would build twice if done before PC4.
   **Decided 2026-12-20: (b)** — the `nodes` pane ships with `PC4`; ST6 has no ST6.6.
2. **O2 — What a row may link to (`entity`).** (a) Any ref that parses (`host:`, `service:`,
   `endpoint:`, `request:`, `finding:`, `param:`, `entity:<durable key>` …). (b) Only the
   plugin's own graph entities and hosts/endpoints. (c) As (a), but `request:` / `finding:`
   need the `history.read` grant. **Recommended: (a).** A link gives the plugin nothing back
   (no event, no data); the pivot menu is titled by HEXE from the world, so a row that links to
   something else than it says shows HEXE's name for the real entity; an unknown ref says
   `not in the map`.
   **Decided 2026-12-20: (a)** — any ref that parses; the plugin gets nothing back; HEXE names the
   entity in the pivot menu.
3. **O3 — Agents and plugin actions.** (a) ST6: agents read plugin views (`ui_snapshot`), run
   nothing a plugin declares; only HEXE's own `graph.pivot` on an entity row is offered. (b) Also
   let a plugin mark actions `read_only`, runnable by agents once the user allows it for that
   plugin (O7's per-plugin raise, a consent row), delivered to the plugin with effects stripped.
   **Recommended: (a) now**, (b) as a later item if wanted: a plugin's "read only" cannot be
   checked, and an agent-originated event still runs third-party code.
   **Decided 2026-12-20: (a)** — agents run no plugin-declared action; a per-plugin read-only mark
   (b) may come later as its own item.
4. **O4 — Order with `PC4` / `PC5` and the overhaul waves.** (a) ST6 first; `PC4` and `PC5` then
   add their panes as node templates on it and **drop their WP-02 / WP-03 waits** (the `Field` /
   `Form` / `Table` roles exist; ST5 ported "as they are"); WP-18 keeps only its look items
   (context line, style roles, the reference look). (b) Keep `PC4` waiting for WP-02 and `PC5`
   for WP-03. **Recommended: (a).**
   **Decided 2026-12-20: (a)** — ST6 first; `PC4` / `PC5` no longer wait for WP-02 / WP-03; WP-18
   keeps only its look items.

## 11. As built: ST6 part 2 (ST6.3–ST6.5, plugin API 1.9), 2026-12-20

- **Core (ST6.3).** `API_VERSION` 1.9. `plugin/view/rows.rs`: `RowsPane`,
  `RowDecl`, `RowRejects`, `MAX_ROW_KEY` (64, the tree's plugin key cap),
  `MAX_ENTITY_BYTES` (256), `MAX_ROW_ACTIONS` (8), `valid_row_key`,
  `parse_entity`; `PaneKind::Rows`, `PaneModel::Rows(RowsPane)` and
  `ViewEvent::RowSelect` / `RowActivate` / `RowInvoke` (row keys checked by
  `ViewEvent::clamp`). As §3.2 with these choices:
  - a missing, bad or repeated key is **cleared** (empty), not replaced by an
    index text that could meet a real key; `rejected.keys` is recounted on
    every clamp (the clamp stays idempotent). A row without a key is shown,
    keyed `Ordinal(index)` in the tree, and **never named to the plugin**: no
    event, no row action, no activate (its menu offers none);
  - the entity is kept as the plugin's text when it parses (not
    re-spelled), so the pin shows what the plugin sent;
  - row actions are checked after the model's own actions are final
    (`ViewModel::clamp`'s last step); unknown, repeated, not-an-id and past
    eight are dropped and counted;
  - Rhai: `kind: "rows"` with `#{ key, cells | line, entity, actions }`
    rows; a number is accepted as a key or a ref (its text); events
    `row_select` / `row_activate` / `row_invoke` with `key` (and `action`).
    A row that is not a map is the script's fault like any other unreadable
    row. Process plugins need nothing: their answers go through these
    readers (PC8 §4.2).
  - The engine's event queue coalesces by `ViewEvent::must_arrive` (a
    `RowSelect` replaces a waiting one like `Select`).
- **TUI (ST6.4).** `Rows` draws through the list and table code (a
  `RowCells` trait over v1 rows and `RowDecl`), keyed rows
  `plugin:<id>:<key>`, the selection kept by key across models (a vanished
  key keeps the index, clamped), `Action::PluginRow { tab, pane, key, action }`
  (id `plugin_view.row`, not bindable, never agent-runnable), row actions on
  the row node (runnable ones only), first in the row's context menu under
  `◇ <id> · row`, and palette rows `… on the row`. The pane's notice is the
  truncation, else HEXE's `N rows without a usable key · N bad links · N
  unknown row actions` (tree: `Status "Rows fixed"`).
  - `NodeSpec::entity: Option<EntityRef>` (serde: ref text, default none;
    `Node::entity`, snapshot ` entity=…`). The **finishing pass** is
    `dispatch::finish_entities`, run by `View::ported` for every view: a node
    with an entity gets `graph.pivot_open` (the existing `Action::PivotOpen`,
    unchanged in shape; `Navigation`, agent `read`, already in
    `a11y/allow.rs`, which is unchanged) unless it offers it. A row stays a
    `Row` / `ListItem` (the role is unchanged).
  - `tools::graph_node_of(tool)` = the view's own `Sources::graph_node`,
    else the focus path's nearest entity; the pivot popup, the Space menu's
    Pivot row, the Act menu's title and the Apprentice's "about" ask it, so
    a plugin row pivots with no code of `PluginTab`'s own and the plugin
    hears nothing.
  - Export: `ExportNode::entity` / `UiNode::entity` (escaped ref text) in
    `ui_snapshot`; AT-SPI does not carry it yet (follow-up).
- **Conformance (ST6.5).** New frozen corpus entries `rows-v2.rhai` and
  `limits-v2.rhai` (loaded as API 1.9; their hashes and core pins added to
  `plugin_corpus.rs`, which now also describes a `Rows` pane field by field
  and sends the row events for it), cell pins `corpus_tab_rows_v2_*` and
  `corpus_tab_limits_v2_*`, tree pins `tree__plugin__rows-v2` and
  `tree__plugin__limits-v2-{keys,over}` with the shared checks (build
  clean, chain, every node action resolves, parity, untrusted marking, no
  agent reach) plus `pivots_reach_agents` (every entity node offers the
  pivot `read`, and `allow::resolve` runs it). The v1 corpus pins (core and
  cell) are unchanged. Proptests: the `Rows` clamp (no panic, within caps,
  keys unique, every reject counted, idempotent) and the entity parser.
  The tree bench gains a `plugin` case (5,000 × 16 `Rows` table, 55 rows
  shown).
- Not built (as decided): the `nodes` pane (O1, with `PC4`); per-plugin
  read-only actions for agents (O3 (b)).
