# The semantic tree: one source of truth for HEXE's UI

**Status: approved 2026-12-12 by the user, with two changes: option C (not C′) and the lens
shell only (the classic shell is removed).** Decision **D13** in
`docs/arch/plugin-contributions.md` §1. O1–O10 settled the same day (§19). WP-T0 starts after `PC6` is handed over. Design written 2026-12-12. Core types, builder, diff and snapshot format built in ST1 (WP-T1, 2026-12-13). ST2 (2026-12-13): Recast's tree is built every frame and its cast bar and message bodies draw from it; the rest of Recast still draws through the compat seam (§17 "As built").

The brief called this decision "D7". The Phase 0 design was already approved (D1–D12,
2026-12-06) and its D7 is the `VIEW_API_VERSION` decision, so this one is **D13**. Linked
from `plugin-contributions.md`; it changes that design's view kit v2 (`PC4`, `PC5`) and
WP-18, nothing in `PC1`–`PC3`, `PC6`–`PC8`.

Sources checked for this design (2026-12-12): the HEXE tree at `feat/pc6-plugin-manifest`
(views, hit-testing, keymap, focus, entity graph, field vocabulary, Apprentice MCP, captures;
file references below), `molerat` 0.1.0 on docs.rs and crates.io, `accesskit` 0.25.2 on
docs.rs. What could not be verified is marked **(verify)** and has a spike in WP-T4.

---

## 1. Summary

Every frame HEXE builds a **semantic tree** from `AppState`: nodes with a stable id, a role,
a label, a value, state, the actions they offer and their children. Three things consume it:

1. **The renderer** draws it to cells, and records which node owns which rectangle.
2. **The export adapter** publishes what changed to screen readers (AT-SPI) and agents (MCP),
   behind a cargo feature, so no adapter type reaches HEXE's own code.
3. **The dispatcher** turns every input into an `Action` *on a node*: keys (through the
   focus path), mouse (through the node under the pointer), the palette, the Apprentice and
   the Familiar (through node ids), plugins (through their own nodes).

`Action` stays the single choke point (CLAUDE.md rule 3): the dispatcher's output is an
`Action`, never a side door. Rendering stays a pure function of state (rule 4): the tree is
a pure function of state, and the renderer a pure function of the tree plus a layout.

## 2. Options considered

| | Option | For | Against |
|---|---|---|---|
| A | Keep today's model (per-tool `render` + `HitMap` + keymap contexts), add an export that scrapes cells | No migration | Cells carry no meaning; an agent or screen reader gets a picture, not a UI. Every tool keeps its own focus and hit rules |
| B | A tree built **beside** rendering, only for export | Small; no renderer change | Two descriptions of every screen drift apart; mouse, keys and help still use the old paths; agents can see things the user cannot act on and the reverse |
| C | **Tree as the backbone**: semantics, actions, focus and hit areas come from the tree; drawing reads it | One description; help, palette, mouse, agents and tests all agree by construction; plugins and built-ins share one vocabulary | Largest migration; per-frame build cost; needs a shim for every tool and plugin not yet ported |
| C′ | C, **semantics-first**: the tree owns meaning, focus, actions and hit areas; each lens keeps its own cell drawing, which reads the tree; generic role renderers only for kit components | Gets C's guarantees without rewriting 20 renderers; ports lens by lens | Drawing code still per lens (by design: hex view, diff and editors need it) |

**Decision (user, 2026-12-12): C**, the tree drives everything including drawing, and **the
lens shell only**: the classic shell is removed (WP-T0). The cost is accepted: every lens's
drawing is ported to role renderers over time. Rolled out as seven work packages (§16), the
Recast pilot first after the core types.

## 3. Placement and boundaries

| Piece | Crate / module | Depends on |
|---|---|---|
| Node vocabulary: `NodeKey`, `NodeId`, `Role`, `NodeState`, `NodeAction`, `Origin`, `NodeSpec` (owned, serde) | `hexe-core/src/tree/` (new) | nothing UI; reuses `hexe_core::field`, `graph::view::EntityRef`, domain ids |
| Tree type, builder, diff | `hexe-tui/src/tree/` (new) | the core vocabulary; `AppState` |
| Layout map (rect → node), role renderers | `hexe-tui/src/ui/` (`ui/kit/` for the generic ones) | ratatui |
| Dispatcher | `hexe-tui/src/input.rs`, `hit.rs`, `app.rs` (`apply_action`) | tree, keymap |
| Export adapter | `hexe-tui/src/a11y/` behind feature `a11y` (sub-features `a11y-atspi`, `a11y-mcp`) | `molerat`, `accesskit` (only here) |

Engine ⟂ TUI (rule 1) holds: the vocabulary is plain data in core because plugins describe
nodes; nothing in core knows about cells. `molerat` and `accesskit` types never leave
`a11y/` (a `deny` lint in CI: no `accesskit::`/`molerat::` path outside it).

## 4. Node model

```rust
// hexe-core/src/tree/mod.rs
/// One segment of a node's identity. Derived from domain ids wherever they exist.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum NodeKey {
    /// A structural slot named in code: "recast", "request", "tabs".
    Slot(Cow<'static, str>),
    History(HistoryId),
    Finding(FindingId),
    RecastTab(u64),            // recast::TabId (session-local; see §13)
    Entity(EntityRef),         // graph::view::EntityRef (DurableKey or NodeId)
    Insertion { start: u32, end: u32 },  // byte span in the message being edited
    Job(JobId), Scan(ScanId), Intercept(InterceptId), Thread(ThreadId),
    Plugin { plugin: String, key: String },   // a plugin's own key, ≤ 64 bytes
    /// Last resort for items with no domain id (e.g. a header line). Discouraged:
    /// the builder lint lists every use; never used for list rows that have an id.
    Ordinal(u32),
}

/// Stable id: FNV-1a 64 over the canonical byte encoding of the key path from the root.
/// Survives re-renders, scrolling and reordering because no key is a screen position.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct NodeId(pub u64);

#[non_exhaustive]
pub enum Origin { Hexe, Plugin(String), Target }   // who wrote a text (§12)

pub struct TreeText { pub text: String, pub origin: Origin }

bitflags! { pub struct NodeState: u16 {
    const FOCUSABLE; const FOCUSED; const SELECTED; const EXPANDED; const COLLAPSED;
    const DISABLED; const BUSY; const INVALID; const READ_ONLY; const HIDDEN; const MODAL;
} }

pub struct NodeAction {
    pub name: ActionName,          // keymap id, e.g. "recast.cast", "nav.confirm", "graph.pivot"
    pub label: TreeText,           // "Cast", always Origin::Hexe for built-ins
    pub kind: ActionKind,          // Primary | Secondary | Destructive | Navigation
    pub agent: AgentExposure,      // Never (default) | Read | Act   (§12)
}

pub struct NodeSpec {              // what a builder or a plugin hands in
    pub key: NodeKey,
    pub role: Role,
    pub label: TreeText,
    pub value: Option<TreeText>,   // capped (§12); bodies are summarised
    pub description: Option<TreeText>,
    pub state: NodeState,
    pub actions: Vec<NodeAction>,
    pub context: Option<ContextName>,   // keymap context this node contributes to the chain
    pub count: Option<Count>,      // virtualised lists: { total, first_shown }
    pub children: Vec<NodeSpec>,
}
```

**Layout is separate from meaning.** `LayoutHint` (width class, split ratio, min size,
priority to give way) lives in a side table keyed by `NodeId` in `hexe-tui`, never in
`NodeSpec`. Two layouts of one lens produce the same tree.

**Ids.** The key path, not the position, is the identity: a history row is
`…/traffic/list/History(42)` wherever it scrolls. A debug-build collision check runs per
frame (two different paths, one hash → panic in tests, logged in release). `NodeId(u64)`
converts to `accesskit::NodeId` in the adapter (`From<u64>` exists; the inner type alias is
**(verify)**).

**As built (ST1).** Canonical segment text: a slot is its name; every other key is
`tag:payload` (`history:42`, `recast-tab:3`, `entity:<ref text>`, `insertion:118-123`,
`plugin:<id>:<key>`, `ordinal:3`, …); text payloads escape `%`, `/` and ASCII controls as
`%XX` (and `:` in slots and plugin ids); numbers are plain decimal; only the canonical
spelling decodes. The path is the segments joined by `/`, and `NodeId` is FNV-1a 64 of its
UTF-8 bytes (a child's id continues its parent's fold); golden values pinned in
`hexe-core/src/tree/key.rs`. The collision check is not debug-only and never panics: the
builder drops a node whose id is taken (a sibling with the same key, `DuplicateKey`, or
another path on the same hash, `IdCollision`), a bad key, anything past depth 64 or 262,144
nodes, and lists each in `Tree::problems()`; texts are capped to 4 KiB there.

## 5. Roles

Generic roles mirror AccessKit's names (all verified to exist in `accesskit` 0.25.2):
`Window, Region, Group, Toolbar, TabList, Tab, TabPanel, List, ListItem, ListBox,
ListBoxOption, Table, Row, Cell, ColumnHeader, Tree, TreeItem, DescriptionList, Term,
Definition, Heading, Paragraph, Label, Document, Code, Button, CheckBox, ComboBox,
TextInput, MultilineTextInput, Menu, MenuItem, Dialog, AlertDialog, Status, Alert, Log,
Splitter, Mark, Link, Article`.

HEXE roles carry meaning AccessKit has no word for; each maps to one AccessKit role plus a
role description (the description property name is **(verify)**):

| HEXE role | Meaning | AccessKit role | Built-in actions |
|---|---|---|---|
| `EntityRef(EntityRef)` | a reference to a graph entity (host, endpoint, param, request, finding…) | `Link` | `graph.pivot` (auto, §6), `nav.confirm` = open |
| `RequestView { editable }` | an HTTP request, raw bytes authoritative (rule 2) | `MultilineTextInput` / `Document` | edit actions when editable |
| `ResponseView` | an HTTP response | `Document` | view mode, search |
| `InsertionPoint` | a byte range + encoding (rule 7) | `Mark` | remove, send to Ritual |
| `Finding(FindingId)` | a finding row or card | `Article` | open, triage |
| `Lens(LensName)` | one lens of the shell | `TabPanel` | — |
| `Place(ToolId)` | a tool with no lens, opened with `Go to …` (Recast, Ritual, Transmuter, Scry, Dashboard, Extensions, plugin tabs; `descriptor.rs` `GoList::Place`) | `TabPanel` | — |
| `Split` | a resizable split; its divider is a child `Splitter` | `Group` + `Splitter` | `SetValue(ratio)` on the splitter |
| `StatsBar` | the lens shell's top bar | `Status` (not a live region) | — |
| `Field(FieldKind)` | a form field; value is a `FieldValue` | Text/Path/Bytes → `TextInput`; Bool/Toggle → `CheckBox`; Choice → `ComboBox`; Int/Float → `TextInput` with numeric value; List → `List`; Map → `DescriptionList` | `SetValue`, field actions |
| `Opaque` | a legacy view not yet described (§14) | `Group` | its keymap bindings |

**One field vocabulary.** `Field` uses `hexe_core::field::FieldKind` (the same ten kinds as
`ops::ArgKind`, PC2), so settings contributions, Cast Settings, recipe arguments, plugin
forms (PC4) and the tree share one validator (`field::read_kind`). A `secret` field's value
is **never in the tree**: only `set` / `unset`.

**As built (QA-2777, 2026-12-15).** The `Field` role renderer is `ui/roles/field.rs`, drawn
inside a form `Dialog` (`ui/roles/form.rs`). One row: an optional cue column (`▸` when the
row has focus), the label (muted, padded to the value column), then the value by kind —
Text/Path/Bytes: the `PaintItem::Input` line input through the shared
`line_input::spans` (underlined, selection, terminal cursor at the caret) while `FOCUSED`,
else the node's value cut to fit; any other kind: the node's value (`▾` after a Choice,
underlined while focused when the look asks), then the description as a note in
parentheses. `DISABLED`: label and value in `text_disabled`, no caret, no press.
`INVALID`: the description is the problem, drawn in `danger` on the row the layout gives
it. A press runs the field's Primary action (the dispatcher's gesture, which now covers
`Field`, `ListItem` and `ListBoxOption`). How a field sits in its row (cue, indent, label
width, value cells, underline, problem row, a label override naming target text) is a
layout hint (`field::Look`), never in the tree. The form role places every other
descendant from the lens's `Form` layout (a rect and a look per `NodeId`): `Toolbar` as a
left-aligned button row after a muted lead (Primary = default, `FOCUSED` bold +
underlined, `DISABLED` in `text_disabled`, runs on release), a `List` as a one-row strip,
anything else as a row of toned `Piece`s after an optional cue (`▸` / `›`). Used by
Recast's group dialog and Cast Settings' Edit decoded / Transmute… (schema in
`docs/ux/recast.md`); a value is set through the field's own actions today (`SetValue`
waits for an agent surface that may set fields, ST4).

## 6. Built-in pivot

The tree's finishing pass gives **every** `EntityRef` node the action `graph.pivot`
(`Action::PivotOpen` on that entity, today's `.`), and the context menu lists the entity's
`PivotAction`s first (`graph/pivot.rs`). Builders and plugins only say "this is an
`EntityRef`"; they never write pivot code. Plugin view rows gain an optional
`entity: Option<EntityRef>` (view kit v2, `PC4`); a row with one becomes an `EntityRef` node
and pivots for free. `ToolView::graph_node()` (`tools/mod.rs:2582`) becomes "the focused
node's nearest `EntityRef`".

## 7. Actions and the dispatcher

```text
key ─► keymap(chain from focus path) ─► ActionName ─┐
mouse ─► layout map ─► (NodeId, gesture) ───────────┤
palette ─► (NodeId on focus path, ActionName) ──────┼─► resolve(tree, node, name, data) ─► Action ─► apply_action
agent/Familiar ─► (NodeId, ActionName, data) ──────┤          (allowlist for agents, §12)
plugin effect ─► (its own NodeId, ActionName) ──────┘
```

- **Resolution.** `fn resolve(&Tree, NodeId, &ActionName, Option<ActionData>) -> Option<Action>`.
  An action resolves only if that node, **as it is in the current tree**, offers it. The
  mapping from `(role, name, node key)` to an `Action` value is one table per lens
  (e.g. `("recast.cast", RequestView under RecastTab(t))` → `Action::CastRequest` for tab `t`).
- **Keys.** The keymap chain is the `context`s along the focus path, deepest first, then
  `global` (replaces `App::chain()`, `app.rs:2126`). A chord's action runs on the deepest node
  on the focus path that offers it.
- **Help and palette** are generated from the focus path: every action offered by a node on
  it, with its live key; then globals. The help overlay groups by node (`Recast · Request`,
  `Recast · tab #3`); the palette shows the same rows.
- **Conflicts.** Deeper node wins over ancestor (today's context rule). Two actions on one
  node bound to one chord is a keymap load error (as today). A plugin node can never shadow a
  built-in action of an ancestor: plugin contexts are leaves and the shadow is reported
  (PC3's rule, generalised).
- **Agents** never invoke an action that is not offered by a node currently in the tree (no
  blind typing), and only actions exposed to them (§12).

**As built (ST3 part 1, 2026-12-15).** `crates/hexe-tui/src/dispatch.rs`: a `View` is the
window root plus the active view's subtree (`ToolView::tree()`, Recast) or the `Opaque` shim
(§14); `View::resolve` honours "offered by that node as it is now" and skips `DISABLED`
nodes; `View::key` runs the keymap's action on the deepest focus-path node offering its id,
else keeps the keymap's action (the shim and `global`); `AppState::tool_chain` is
`View::chain`. Overlays are not nodes yet: their chains still come first in `App::chain()`,
and keys under them skip the tree. Help and palette read the same chain, so they list what
the focus path offers.

**As built (ST3 part 2, 2026-12-15).** `View::node_groups` is the focus path's nodes that
offer an action or add a context, deepest first except that a node whose context is a generic
widget's (editor, list, text input) comes after the others, so the view's own keys lead (J1
UX review #2, as the context groups did: over Recast `Recast`, then `Recast · Request`). Each
is titled with the view's label and its own (the view's own node is `Recast`). The help
overlay's Here section lists one group per node: the node's own actions (each with the chords
of the first chain level that declares it; an action with no chord is left to the palette),
which no other group repeats, then the bindings its context declares that no earlier group
listed; chain contexts no node adds keep their context groups after them. The palette
prefixes those rows with the group title (`Recast · Request: Cut`) and, with an empty query,
lists them first in the same order; its other rows and the query ranking are unchanged. The `Opaque` shim has no
groups, so unported views keep their context grouping. The `Here:` breadcrumb still shows
the chain.

## 8. Focus and navigation

- **Focus is a key path** (`Vec<NodeKey>`), not an index. After any change, focus is restored
  by identity; if the node is gone: its next sibling, else previous, else parent (REDESIGN
  §3.2 "each lens remembers its focus by identity").
- **Same rules in every lens** (REDESIGN §3.2, `docs/ux/interaction.md` §7):
  Tab / Shift+Tab move between `FOCUSABLE` regions in tree order; arrows move within the
  focused List / Table / Tree / TabList / Menu by role; Enter runs the node's `Primary`
  action; Esc climbs (close overlay → parent region → lens); `.` pivots on the nearest
  `EntityRef`; the context-menu key runs `ShowContextMenu`. A `MODAL` node traps focus and
  restores it on close.
- Local per-modal `Focus` enums (`scan_params.rs:64`, `entity_edit.rs:107`, …) become
  subtrees under a `Dialog`.
- **As built (ST3 part 1).** The focus path is computed from the tree: inside the topmost
  visible `MODAL` node (else the root), the last visible `FOCUSED` node in tree order, and
  its ancestors. A view's own state stays what marks `FOCUSED` (Recast's pane index and
  flags; the dispatcher builds Recast's tree with focus shown, so an overlay never moves
  it). `dispatch::restore(old, new, path)` implements the identity rule above for the
  first lens that needs it.
- **As built (ST3 part 2).** The shell's navigation hangs under the window root after the
  view (`AppState::window_view` = `ui_view` + `View::with_shell`; builder
  `hexe-tui/src/shell/tree.rs`, schema `docs/ux/shell.md` L27): stats bar, the rail's
  lenses, the places, the three quick menus with their rows, the status line's hints. No
  shell node is `FOCUSED` or `MODAL`, so focus, chain and keys are the same with or without
  them; the key path builds the lean `ui_view` (QA-2998).

### 8.1 Shells are layouts over one tree

HEXE keeps **only the lens shell** today (user decision 2026-12-12). The classic shell
(`Shell::Classic`, `[ui] shell = "classic"`: framed panes, a tab per tool) is removed in
WP-T0, before the tree work. A config that still says `shell = "classic"` loads, is
ignored, and gets one notice (`classic shell removed · using lens`); Settings drops the row.

A second shell is planned (user, 2026-12-12): a **"hacker's" shell with very few UI
elements**. It is not designed yet, but the tree is built so that it costs a layout, not a
rewrite:

- **A shell is a navigation subtree plus a layout**, nothing else. Content subtrees (a
  lens's list, `Place(Recast)`, a dialog) have the same nodes, keys and actions in every
  shell; a test builds every scenario per shell and compares the content subtrees.
- **Ids never start at a shell-specific parent** (`#traffic/…`, `#recast/…`), so focus
  survives a shell switch and Coven focus sharing works across shells.
- **No feature may depend on a piece of chrome existing.** Everything reachable through a
  bar, strip or button is also a node action (so the palette, keys and agents reach it
  when a minimal shell draws no such chrome). A layout may hide nodes (`HIDDEN`), never
  remove meaning.
- `Shell` stays an enum with one variant after WP-T0, so the second shell is an added
  variant, a navigation builder and a layout set.

## 9. Mouse

The renderer writes a **layout map** `Vec<(Rect, NodeId, Part)>` (part = body, header,
divider, scrollbar) alongside the cells; it replaces `HitMap` regions step by step
(`HitTarget::Node(NodeId)` is added first so both coexist). Gestures become node actions:
left click → `Focus` then `Primary`; double click → `Primary` on rows; right click →
`ShowContextMenu`; wheel → `ScrollUp/Down` on the nearest scrollable node; drag on a
`Splitter` → `SetValue(ratio)` (today's `Resizable`, `tools/mod.rs:1809`). A rect with no
node is inert; a test asserts every clickable rect has an owner.

**As built (ST3 part 1).** `HitMap::place_node(rect, id, part, gesture)` records the layout
map entry and a `HitTarget::Node(id)` region; the node's gesture comes from the drawn tree
(`dispatch::gesture`: a control's Primary, else Secondary, action on press; a toolbar spot
swallows double and middle presses) or from a custom widget (Recast's message views keep
`HitTarget::Pane`, which their editor gestures need). The hit map's readers meet a node as
its gesture (`HitMap::lower`), so ST2's two Recast bridges are gone and every mouse test
holds unchanged. A node with no gesture is inert.

**ST3 part 2.** The shell's chrome (stats bar, rail, quick menus, status line) is in the
tree but not drawn from it yet: it keeps its `HitTarget::Button`s, and a test asserts every
such click runs an action some node offers (rule 11). Its `HitTarget::Node` comes with the
shell's port to role renderers.

## 10. Renderer

Option C: **the renderer reads only the tree and the layout, never `AppState`**:
`fn draw(&Tree, &Layout, &Paint, &mut Frame) -> LayoutMap`.

1. **Role renderers** (`hexe-tui/src/ui/roles/`), one per role: List, Table, Tree,
   DescriptionList, TabList, Toolbar/Button, Field (PC2's `ui/kit/form.rs`), Menu, Dialog,
   Status, Alert, Document, `RequestView`, `ResponseView`, `StatsBar`, `EntityRef`, … The
   look of a role is defined once; a lens cannot draw a list differently from another lens.
2. **Layout** (per lens and place, by width class) assigns rects to nodes (WP-02's layout
   kit / `layout::LayoutTree`). Layout never adds or removes meaning.
3. **Custom widgets** are role renderers too, for `Custom { widget }` nodes: hex view, diff
   (Scry), sparklines, the request editor. The data they need beyond the node's text is a
   **paint payload** in a side table keyed by `NodeId` (`Paint`, in `hexe-tui`, cheap
   `Arc` handles to bytes, diff hunks, samples), never in `NodeSpec` and never exported. A
   custom widget still declares its semantics: a role (`Document`, `RequestView`…), a
   summary value, its actions, and children for what a user can act on (insertion points as
   `Mark`s, diff hunks as `ListItem`s).

Build cost: the tree is built when HEXE renders (render is already on change); lists are
virtualised (§11); heavy data travels as `Arc` handles. Budget: < 1 ms tree build and
< 2 ms draw at 200×60 for a typical screen, measured by a bench in WP-T1 before WP-T2.
**Measured (ST1, 2026-12-13, `cargo bench -p hexe-tui --bench tree`, release, median of 21,
16-core dev box under load from other builds):** a busy Traffic screen at 200×60 (10,000-row
history virtualised to 55 rows × 9 cells, two 20-header detail panes; 677 nodes) costs
**66 µs** to build plus 94 µs to make its `NodeSpec`s, and **31 µs** to diff against the
next frame (scrolled one row, focus moved; 24 ids). Unvirtualised 10,000 rows (100,127
nodes, headroom only): 22 ms build, 23 ms diff — lists must stay virtualised. **Measured (ST2, 2026-12-14, `cargo test --release budget -- --nocapture`
in `tools/recast/tree_tests.rs`, median of 21, same loaded box):** Recast with one
answered tab, 31 nodes: **18 µs** to build (spec + tree); a whole Recast frame
(tree build, bar and message bodies from the tree, the rest through the compat
seam, `TestBackend`) **3.3 ms at 200×60, 3.1 ms at 80×24** — over the 2 ms draw
budget. The tree's share is ~20 µs; the rest is the existing editor and rule
drawing (not measured separately before ST2, so the baseline is open: QA-2775).
**Measured again (ST2 part 2, 2026-12-15, same test, release):** baseline on
75a40262 **3.1 ms at 200×60, 2.9 ms at 80×24**; after the model/draw split and the
editor fix (cb49bb30: `point_cells` walks the rows once, not once per cell) **0.38 ms
at 200×60, 0.21 ms at 80×24** — model (tree + layout + hints) 19 µs, `draw(&Model)`
210 µs / 154 µs, both editors 57 µs / 32 µs, an empty `TestBackend` frame 117 µs /
18 µs; 33 nodes, 20 µs to build. Within the 2 ms budget (QA-2775 fixed).

## 11. Export adapter

```rust
// hexe-tui/src/a11y/mod.rs — the only module that names molerat/accesskit
pub trait TreeSink {                         // implemented by MoleratSink (feature a11y-*)
    fn publish(&mut self, diff: &TreeDiff);  // changed nodes + parents whose children changed
    fn take_requests(&mut self) -> Vec<NodeRequest>;  // drained on the UI thread
}
pub struct NodeRequest { pub node: NodeId, pub action: ActionName, pub data: Option<ActionData> }
```

- **Only what changed.** HEXE diffs consecutive trees (`TreeDiff`) and the adapter turns it
  into one `accesskit::TreeUpdate` with exactly AccessKit's rule: every new or changed node,
  sent whole; a parent whenever its child list changed; removed children by omission; `focus`
  on every update; `tree` only the first time. It calls `Molerat::update(TreeUpdate)`, not
  `publish(..)` (which rebuilds the whole tree each call).
- **Virtualised lists**: a list exports the visible window plus the focused row, and its total
  (`Count { total, first_shown }`, exported as AccessKit's set-size / row-count properties —
  **(verify)** names). Scrolling an agent's view is the `ScrollDown`/`ScrollIntoView` action.
- **Threading**: `Molerat` is `!Send`; it lives on the UI thread, requests are drained between
  frames (molerat's own model). Publishing never blocks: the adapter drops intermediate diffs
  if a transport lags and sends a full update when it catches up.
- **Feature flags**: `a11y` off by default; `a11y-atspi` (`molerat/atspi`, Linux) and
  `a11y-mcp` (`molerat/mcp`, which brings `rmcp`, `ipc-rpc`, `schemars`, `tokio`, a
  `molerat-mcp` bridge binary). New crates go through `dep-vetter` before WP-T4.

**Agents (open decision O1).** HEXE already has an MCP server with tiers, an allowlist and
the scope cage (`hexe-core/src/apprentice/protocol.rs`, `ToolAllow`, `ScopeCage`). The
recommendation is to give agents the tree through **that** server as two tools,
`ui.snapshot` (the visible tree, filtered per §12) and `ui.act` (node + action), and to use
`molerat` for AT-SPI first, with its MCP transport as an experimental second sink. One MCP
surface means one allowlist, one tier model and one audit trail.

## 12. Security

1. **Untrusted text is marked.** Every `TreeText` carries its `Origin`. Bodies, headers,
   cookies, parameters, reflected values, URLs and anything else a target wrote are
   `Origin::Target`; plugin strings are `Origin::Plugin(id)`. Labels of HEXE's own chrome are
   always `Hexe`; untrusted text goes in `value` or `description`, never concatenated into a
   HEXE label. The export marks such nodes `untrusted: true` (MCP JSON) and passes text
   through the existing escaping (`ui/escape.rs`, `http/display.rs::is_hidden_char`).
2. **Caps.** A node's exported value is at most 4 KiB; message bodies are summarised (length,
   content type, first line). Full bytes stay behind the Apprentice's domain tools, under
   their tiers. Secrets are never in the tree.
3. **Agent action surface is an explicit allowlist.** `AgentExposure` defaults to `Never`.
   `Read` actions (focus, scroll, expand, open a view) are offered to agents; `Act` actions
   are listed one by one in a reviewed table. **No action that sends traffic, starts a
   Ritual/scan, forwards or drops an intercepted message, writes a file or changes scope is
   ever exposed through the tree**: those stay on the Apprentice's domain tools with their
   tier, the scope cage and hexe's confirm (D2). The tree cannot become a way around them.
4. **Enforcement stays in core.** Scope and egress are checked in the engine
   (`EngineHandle`, `ScopeCage`), never only in the UI; a tree action resolves to an `Action`
   that goes through the same checks as a key press.
5. **Familiar**: fail-closed and HEXE as sole egress (`docs/coordination/familiar-*.md`)
   are unchanged. The Familiar role sees no tree tools unless its offer names them
   (`ToolAllow::Only`); an empty offer permits nothing.
6. **AT-SPI** exposes what a sighted user sees, minus secrets, to local assistive technology;
   it is off unless built with the feature and enabled in settings.

## 13. Coven hook (design only)

Because ids are key paths, a teammate's focus can be shared as `(member, lens, focus path)`.
**Presence**: each member's focus path is broadcast over Coven's change feed (opt-in, keys
only, never text). **Follow mode**: apply a member's path when it resolves in my tree,
else its nearest resolving ancestor, with a `following <member>` status chip and Esc to stop.
Session-local keys (`RecastTab(u64)`, `EntityId`) need durable keys before this works across
machines: Recast tabs gain a durable id, entities use `DurableKey` (already the `EntityRef`
text form). Nothing is built for Coven now.

## 14. Backward compatibility

- **Plugins on API 1.2 / TV1–TV6** keep working unchanged. Their `PaneModel`s map to nodes
  without plugin changes: `List` → `List`/`ListItem`, `Table` → `Table`/`Row`/`Cell`, `Text` →
  `Document`, `KeyValue` → `DescriptionList`, `Unsupported` → `Opaque`. Menu items and view
  keys become the nodes' actions; all text is `Origin::Plugin`.
- **Built-in views not yet ported** go through the shim: `ToolView` gains a defaulted
  `fn tree(&self, cx) -> Option<NodeSpec>`; `None` yields an `Opaque` node labelled with the
  pane title, carrying as actions the bindings declared in its keymap contexts. Its cells and
  `HitMap` keep working until it is ported.
- **Conformance test**: for every plugin in the frozen PC1 corpus, the generated subtree is
  pinned, and its action set equals what the view offered before (menu + keys). Cell
  snapshots of plugin tabs stay byte-identical.

## 15. Testing

- **Tree snapshots are the main UI test**: an indented text form,
  `Role "label" [state] {actions} #key`, via insta; untrusted values shown as `«…»`. Cell
  snapshots stay as the secondary check of drawing.
- **Captures**: `scripts/capture-ui.sh` writes `docs/design/captures/tree__<view>__<scenario>.txt`
  next to the cell captures (same scenarios, one tree per scenario; size-independent, so one
  file, not three); `--check` covers both.
- **Dispatcher tests**: for each lens, every action in the tree resolves to an `Action`, and
  every key in the help overlay resolves to a node action (help and behaviour cannot drift).
- **MCP smoke test** (agent-runnable): `crates/hexe-tui/tests/ui_mcp_smoke.rs` starts headless
  HEXE with a test backend, connects over the Apprentice MCP stdio transport, calls
  `ui.snapshot`, `ui.act(<recast tab>, nav.confirm)`, checks the focus moved, and checks that a
  sending action is refused. `scripts/ui-smoke.sh` runs it for agents in this repo.

## 16. Work packages

| WP | Scope | May touch | Must not touch |
|---|---|---|---|
| **WP-T0** Remove the classic shell | `Shell::Classic` and its code paths, the Settings row, tutorial and docs mentions. Measured 2026-12-12: the test kit and the PTY kit pin classic, so about 760 tests and 779 snapshots render classic (61 by name), plus 18 captures, about 285 branch sites in 48 files, about 1.2k classic-only lines (tab bar, seven sub-tab strips, the framed branch, the default-shell note) and lens pane geometry that is computed through the classic path. Two stages: **a** the kits default to lens and classic-rendered tests move to lens (existing lens snapshots byte-identical); **b** the classic code, setting, captures and docs go; `shell = "classic"` read, ignored, one notice; regression test | `shell/`, `theme/`, `tools/**` (classic branches only), `ui/` (classic chrome), `config/` (the row + migration), tutorial text, docs, snapshot/capture deletions | behaviour of the lens shell (lens snapshots stay byte-identical), plugin API, keymap ids |
| **WP-T1** Core types | `hexe-core/src/tree/` vocabulary, key encoding, FNV id, collision check, `TreeText`/`Origin`, `NodeSpec` serde, property tests; `hexe-tui/src/tree/` builder skeleton, diff, snapshot format, the < 1 ms bench | those two new modules, `lib.rs`/`mod` lines | any renderer, input, keymap, plugin API, `Action` |
| **WP-T2** Recast pilot | Recast's builder (§17), its layout, its drawing ported to role renderers (custom widgets for the editor and body), layout map, tree snapshots and captures; Recast's cell snapshots may change only where a role renderer unifies a look (each listed) | `tools/recast/**`, `tools/cast_settings/**`, `ui/hit.rs` (add `HitTarget::Node` only), capture scenarios for Recast | other tools, keymap, dispatcher, plugin code |
| **WP-T3** Dispatcher | keys and mouse through the tree for ported lenses; chain from focus path; help and palette from nodes; focus by key path; `Opaque` shim for the rest | `input.rs`, `hit.rs`, `app.rs` (`apply_action`, `chain`, mouse routing), `help.rs`, `palette.rs`, `keymap/` (chain only) | `Action` variants' meaning, keymap file format, tool internals beyond `fn tree` |
| **WP-T4** Export adapter | spike first (§19 risks), then `a11y/` with `TreeSink`, `MoleratSink`, features, `ui.snapshot`/`ui.act` on the Apprentice server, allowlist table, smoke test | `hexe-tui/src/a11y/**`, `Cargo.toml` features (after dep-vetter), `apprentice/tools.rs` (two tools), tests | everything outside; no adapter type outside `a11y/` |
| **WP-T5** Remaining lenses and places | one at a time, each with its REDESIGN WP (09–16): builder, layout, drawing via role renderers, layout map, snapshots; remove its `HitMap` regions and its old render code | that lens's tool module(s) and its captures | other lenses, shared kit (except bug fixes) |
| **WP-T6** Plugin API | view kit v2 describes nodes: `PaneModel` rows gain `entity`, `NodeSpec` for custom panes, `AgentExposure` for plugin actions (default `Never`), conformance test; folds into `PC4`/`PC5` and WP-18 | `hexe-core/src/plugin/view.rs` (additive), plugin tab module, EXTENSIONS/PLUGIN_VIEWS docs | API major (stays 1), the frozen corpus |

Order: T0 → T1 → T2 → T3 → (T4 ∥ T5) → T6. `PC4` waits for T1 and T6's design (it already waits for WP-02).

## 17. Pilot: Recast

Tree for one open Recast tab (keys after `#`, actions in `{}`; `RT(t)` = `RecastTab(t)`):

```text
Window "HEXE"                                              #root
├─ StatsBar "project · clock"                              #stats
├─ TabList "Tabs"                                          #tabs-bar {nav.next, nav.prev}
│  └─ Tab "Recast" [selected]                              #tab:recast
├─ Place(Recast) "Recast"                                  #recast   context=recast
│  ├─ TabList "Recast tabs"                                #tabs
│  │  └─ Tab "#3 GET /login" [selected] {nav.confirm=recast.select_tab, recast.close_tab, recast.group.*}   #RT(3)
│  ├─ Toolbar "Cast bar"                                   #RT(3)/bar
│  │  ├─ Button "Cast" {recast.cast (Primary)}             #cast
│  │  ├─ EntityRef(host) «app.example.test» {graph.pivot}  #target
│  │  ├─ Button "‹" {recast.history_back}  Button "›" {recast.history_forward}
│  │  └─ Button "Cast Settings" [expanded?] {cast_settings.toggle}
│  ├─ Split "Request | Response"                           #RT(3)/split
│  │  ├─ RequestView{editable} "Request" value=«POST /login HTTP/1.1 · 312 B» context=editor   #request
│  │  │  {editor.*, recast.add_point, recast.send_to_ritual, scry.anchor}
│  │  │  ├─ InsertionPoint "user" «alice» {insertion.remove, recast.send_to_ritual}   #Insertion{118,123}
│  │  │  └─ EntityRef(endpoint) «/login» {graph.pivot}      #entity:endpoint:…
│  │  ├─ Splitter value=0.50 {SetValue}                     #divider
│  │  └─ ResponseView "Response" value=«200 OK · 1.2 KiB · 84 ms»   #response
│  │     ├─ TabList "View" → Tab "Raw" | "Pretty" | "Render" {recast.view_mode}
│  │     ├─ DescriptionList "Headers" → Term «Set-Cookie» / Definition «…»   (Origin::Target)
│  │     └─ Document "Body" value=«first line…» count={total_lines}
│  └─ Region "Cast Settings" [hidden unless open]          #RT(3)/settings  context=cast_settings
│     └─ Field(Bool) "Follow redirects" … Field(Int) "Timeout" … (FieldKind, §5)
└─ Status "status line"                                    #status
   └─ Alert «toast text»                                   (transient)
```

**Actions**: the ~31 existing `recast.*` ids attach to these nodes; `CastSettings(..)`,
`RecastGroup(..)` and editor commands attach to their regions. No new behaviour.
**What gets ported in WP-T2**: the builder (`tools/recast/tree.rs`), the layout map for
Recast's render (`tools/recast/render.rs:44` records `(Rect, NodeId)`), tree snapshots for
the existing Recast scenarios (96 cell snapshots stay), Recast capture trees. The editor and
response body stay custom widgets (§10.3) that declare their semantics.
**Agent exposure in the pilot**: focus, select tab, scroll, view mode, open Cast Settings —
`Read`. `recast.cast` is **`Never`** (sending stays on the Apprentice's tiered `cast` tool).

**As built (ST2, 2026-12-13).** Schema and settled details in `docs/ux/recast.md`
"Tree schema" and `docs/design/decisions.md`: the shown item's parts hang under a
`TabPanel` keyed `RecastTab(t)` (so `#RT(3)/bar` is `root/recast/recast-tab:3/bar`);
the window root holds only `Place(recast)` until ST3 adds the shell's nodes; the
lens's resolve table is built with the tree (`RecastTree::resolve`). Drawn from the
tree: the cast bar (`ui/roles/toolbar.rs`, the first role renderer; layout hints keyed
by `NodeId`) and the request editor / response body (`ui/roles/message.rs`, custom
widget over a `Paint` of borrowed `&Editor` handles). The layout map is
`HitMap::place(rect, NodeId, Part)`; the bar's and panes' hit regions are bridged from
it, and `HitTarget::Node` waits for ST3. **Part 2 (2026-12-15):** a frame is
`tools/recast/model.rs::build` (the only reader of Recast's state: tree, layout, hints,
paint payloads) then `render.rs::draw(&Model)`; the context line, the message rules and
their view `TabList` (incl. E6's `decoded`), the template / not-kept / `From the
browser` rows, the empty state, Cast Settings' pane and the rename / paste / custom
method dialogs draw through `ui/roles/{context,rule,notice,label,dialog}`; the group
dialog and Cast Settings' Edit decoded / Transmute… dialogs through
`ui/roles/{form,field}` (QA-2777, the `Field` role, §5). Tree snapshots `tree__recast__<scenario>` and captures
`docs/design/captures/tree__recast__<state>.txt` (written and checked by
`scripts/capture-ui.sh`).

## 18. Handoff to the design overhaul

`docs/design/REDESIGN.md` and its work packages should define **each lens as a tree schema
plus a layout**:

- **Schema**: the node outline as in §17 (roles, keys, which actions on which node, which
  nodes are `EntityRef`, what is `Origin::Target`), independent of terminal size.
- **Layout**: for the lens shell only, per width class (60, 80, 120, 200), which nodes get which rects, what gives
  way first, the split ratios. Layout never adds or removes meaning; a node hidden by layout
  is still in the tree (`HIDDEN` state).
- **Captures**: each scenario gains `tree__<view>__<scenario>.txt` beside its cell captures;
  a WP's "before/after" compares trees first (what changed in meaning), cells second.
- WP-02 (layout kit) provides the layout half; WP-07 (mouse model) and WP-04/05 (keymap,
  navigation, help) are realised by WP-T3; WP-18 (plugin contract) is realised by WP-T6.

## 19. Decisions (all settled 2026-12-12)

| # | Question | Recommendation | Why |
|---|---|---|---|
| O1 | Agents through `molerat`'s MCP bridge or HEXE's existing Apprentice MCP server? | **Decided (user, as recommended): Apprentice server** (`ui.snapshot`, `ui.act`); molerat MCP experimental | One allowlist, one tier model, one audit trail; no second MCP stack (`rmcp`, `ipc-rpc`, bridge binary) |
| O2 | `molerat` 0.1 or `accesskit_unix` directly for AT-SPI? | **Decided (user, as recommended): molerat behind `a11y-atspi`, exact-version pin**, fallback to `accesskit_unix` if the spike fails | Saves adapter work; the adapter boundary keeps the switch cheap |
| O3 | Id hash | **Decided (user, as recommended): FNV-1a 64** over a documented canonical encoding of the key path | Stable across Rust versions (unlike `DefaultHasher`); cheap; collisions caught in tests |
| O4 | Vocabulary in core or TUI? | **Decided (user, as recommended): core** (`hexe-core/src/tree/`) | Plugins must describe nodes; it is plain data (rule 1 holds) |
| O5 | Fully generic rendering? | **Decided (user): yes, option C** | Every look defined once per role; custom widgets are role renderers with paint payloads |
| O6 | Number of this decision | **Decided: D13** | D7 is taken by `VIEW_API_VERSION` |
| O10 | A config that still says `shell = "classic"` | **Load, ignore, one notice**; Settings drops the row | No user is locked out by an old dotfile; nothing silently half-works |
| O7 | `AgentExposure` defaults for plugin actions | **Decided (user, as recommended): `Never`**, raised only by the user per plugin (with PC6 grants) | Plugins are untrusted; consistent with PC6 consent |
| O8 | Tree text for bodies | **Decided (user, as recommended): summaries only** (≤ 4 KiB, first line) | Size and prompt-injection risk; full bytes stay behind tiered domain tools |
| O9 | Where Recast's tab id becomes durable | **Decided (user, as recommended):** WP-T5 or the Coven work, not the pilot | Only Coven needs cross-machine ids |

## 20. Risks found in `molerat` (0.1.0)

1. **Very new and small**: 0.1.0 published 2026-12-09 (0.1.0-rc.0 on 2026-11-03), one
   maintainer, 26 downloads, pre-1.0. Expect breaking changes; pin exactly; keep it behind
   the adapter so it can be dropped.
2. **Incremental path unproven**: `publish(|ui| …)` rebuilds the whole tree and is where
   action handlers are registered (`on_click`, `on_action`, `custom_action` return a message
   `M`). Whether requests for nodes sent through the raw `update(TreeUpdate)` path reach
   `handle_action`/`messages()` is **not documented** — the WP-T4 spike checks it first. If
   not, the options are `publish` with HEXE's own change filter, or `accesskit_unix` directly.
3. **`!Send`/`!Sync`**: fine on the UI thread, but all export work happens there; the adapter
   must stay cheap and never block (it drops intermediate diffs under back-pressure).
4. **MCP transport** needs a separate `molerat-mcp` bridge binary over `ipc-rpc`, plus
   `rmcp`, `schemars`, `tokio`, `dirs`; HTTP/SSE support not documented. A second MCP stack
   beside the Apprentice server (hence O1).
5. **Platform**: AT-SPI only (Linux, via `accesskit_unix` 0.23); no Windows or macOS adapter
   documented.
6. **Toolchain**: edition 2024, `rust-version` 1.88 — compatible with HEXE (1.88 MSRV,
   toolchain 1.100); `accesskit` 0.25 is new to the tree; `dep-vetter` before WP-T4.
7. The constructors `new_atspi` / `new_mcp` appear in its README but not in the default docs.rs
   build (feature-gated, **(verify)** in the spike).
