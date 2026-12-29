# The semantic tree: one source of truth for HEXE's UI

**Status: approved 2026-12-12 by the user, with two changes: option C (not C′) and the lens
shell only (the classic shell is removed).** Decision **D13** in
`docs/arch/plugin-contributions.md` §1. O1–O10 settled the same day (§19). WP-T0 starts after `PC6` is handed over. Design written 2026-12-12. Core types, builder, diff and snapshot format built in ST1 (WP-T1, 2026-12-13). ST2 (2026-12-13): Recast's tree is built every frame and its cast bar and message bodies draw from it; the rest of Recast still draws through the compat seam (§17 "As built"). ST5 (lane B, 2026-12-19): Findings and the Jobs lens's Tools view are dispatched from their trees and every click region they draw is a node (`tools/lens_tree.rs`); their tables (the Findings list, the jobs table) draw through the `Table` role; detail rows and the log wait for their roles (schemas in `docs/ux/findings.md` §21 and `docs/ux/jobs.md`). ST5 (lane C, 2026-12-19): Held, sockets, Signals, Scry, Transmuter, Extensions, Settings, the Dashboard, the Jobs lens's Scans view and the Apprentice lens are on the tree too (§5 "As built" notes); ST5 (lane E, 2026-12-19): Ritual and Target (the Map lens, Scope, Credentials, Services) are on the tree too; the `Opaque` shim remains only for plugin tabs (ST6) and test probes. ST6 part 1 (2026-12-20): plugin tabs are on the tree (ST6.1, `tools/plugin_tab/tree.rs`) and the `Opaque` shim is gone (ST6.2): `ToolView::tree` returns a `LensTree` with no default, so a view without a tree does not compile and rule 10 holds for every view.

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
    const VISITED;   // MAP-E2: the thing was requested (a Map path); one only found lacks it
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
| `Place(ToolId)` | a tool with no lens, opened with `Go to …` (Recast, Ritual, Transmuter, Scry, Extensions, plugin tabs; `descriptor.rs` `GoList::Place`) | `TabPanel` | — |
| `Split` | a resizable split; its divider is a child `Splitter` | `Group` + `Splitter` | `SetValue(ratio)` on the splitter |
| `StatsBar` | the lens shell's top bar | `Status` (not a live region) | — |
| `Field(FieldKind)` | a form field; value is a `FieldValue` | Text/Path/Bytes → `TextInput`; Bool/Toggle → `CheckBox`; Choice → `ComboBox`; Int/Float → `TextInput` with numeric value; List → `List`; Map → `DescriptionList` | `SetValue`, field actions |
| ~~`Opaque`~~ | removed in ST6.2 (2026-12-20): every view has a tree (§14) | — | — |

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

**As built (ST5 roles, 2026-12-19).** Two shared role renderers for the
remaining lenses. `Table` (`ui/roles/table.rs`): the table's first child is a
`Row` keyed `header` holding one `ColumnHeader` per column in display order (a
column the width sheds stays, `HIDDEN`; the sorted one's value is `ascending` or
`descending`; its `Primary` action sorts), then one `Row` per row of the
virtualised window, keyed by its domain id (`Ordinal(index)` only for a row not
loaded yet), `SELECTED` / `FOCUSED`, each holding one `Cell` per column in the
headers' order; the table's `Count` is `{ total, first_shown }`. Its look (layout
hints, `table::Look`): column widths and alignment, a heading drawn instead of
the label, a `Tone` per column or per cell (text, strong, muted, a status
colour, a path with its query muted, a bar), fitted cell texts, the row's mark
cell, the scroll bar or minimap, the empty lines, the tutorial anchors. The row
look (lead cue `▸`, selection bar, reversed in 16 colours and `none` only while
focused) is defined there once. A sortable heading is placed as its node
(`HitTarget::Node`, gesture = its sort, now covered by `dispatch::gesture` for
`ColumnHeader`) over the drawn label plus one cell each side; a row keeps the
lens's `HitTarget::Row` (select, open, mark: the list's own gestures) and is
recorded in the layout map. `Document` (`ui/roles/document.rs`): a read-only
viewer; an editor payload draws the raw bytes through the editor (non-UTF-8 as
`\xNN`) with no caret, otherwise the node's value line by line through the
escape model. Exposure (`shell::tree::exposure`): how a view shows what it
holds is `Read` (a table's sort, a message's raw / hex / brief / decoded switch,
the peek); the Render view, filters, highlights, comments and anything that
sends stay `Never`. Core: `NodeSpec::description`. A lens asks the role owner
(ST5 lane A) for any further role.
**Reordering (`ui/roles/reorder.rs`, TX-SHELF).** A list whose order the user owns
gets its drags from the role: an item moves to the gap under the pointer or, let go
outside the list, is taken out; something from outside (an operation) lands in the
gap; `Esc` cancels. `Reorder` holds the state, `Drop` is what letting go does (the
view turns it into its own change, one undo step), `draw_line` and `draw_chip` say it
before it happens. Every drag is also an action: `moves` gives each item its Move up,
Move down and Take out nodes. First user: the recipe's steps.

**As built (ST5 · Traffic, 2026-12-19).** `tools/traffic_view.rs` builds
Traffic › proxy and › all (schema `docs/ux/proxy-history.md` §17) twice from
one `Src`: without layout for the dispatcher (`ToolView::tree`; the table's
window is the list's page) and with it for the frame (shed columns and
undrawn parts `HIDDEN`, never the focused node), then draws from the second
(`traffic_view::model` + `draw`). Rows keep the lens's `HitTarget::Row`
gestures; headings are node gestures. Held and the sockets view still use
the `Opaque` shim (QA-3048).

**As built (ST5 lane C · Held and sockets, 2026-12-19).** Held
(`tools/proxy/intercept_render.rs`, schema `docs/ux/intercept.md` "Tree
schema") and Traffic › sockets (`tools/proxy/websockets/view.rs`, schema
`docs/ux/websockets.md` §9) follow the same `model` → `draw` recipe, so
QA-3048 is fixed and Proxy has no `Opaque` view left. Held's bar is a
`Toolbar` whose buttons offer the bindable actions (`proxy.forward`, …)
while their gestures are the id-carrying release targets they were drawn
for (a layout hint); it keeps its own look (one-cell gaps, coloured verbs)
instead of the `Toolbar` role's, so the screen does not change. Pending is
a `List` of `ListItem`s keyed `intercept:<id>`; the sockets table's rows
are keyed by the new `NodeKey::WsMessage` (`ws-message:<id>`, additive).
Screens unchanged.

**As built (ST5 lane C · Signals and Comparer, 2026-12-19).** Oracle and
Canary (the Signals lens, `tools/oracle/tree.rs`, `tools/canary/tree.rs`, schema
`docs/ux/oracle.md` §20) and Scry (`tools/scry/tree.rs`, schema `docs/ux/scry.md`
§11) are dispatched from their trees and drawn from a frame tree built with the
windows, columns and bar groups the frame draws (the rest `HIDDEN`): pane titles,
headings, cells, rows, chips, tabs and buttons come from the nodes and every click
region is placed as its node (`Nodes::tree`, additive in `tools/lens_tree.rs`).
Rows and viewers keep their `Row` / pane presses; a row's styled line is still
the lens's look over the node's cells. No core `NodeKey` was added: interactions,
payloads, canaries, hits and Scry items are slots spelled from their domain ids.
Screens unchanged. Not nodes yet: the context-line crumbs (shell), the response's
Raw | Render chips (`render_view`, shared) and the scroll bars.

**As built (ST5 lane C · Transmuter, Extensions, Settings, 2026-12-19).**
Each tab builds its tree from state (`tools/transmuter/tree.rs`,
`tools/transmuter/recipe/tree.rs`, `tools/extensions/tree.rs`,
`tools/settings/tree.rs`; the rule form reuses `settings/rules_form.rs`)
and its render places every pane, row and button as that tree's node with
the press it always had (`Nodes::place_as`, shared `lens_tree::Placer`;
additive: `Nodes::get`). Two patterns new here: (1) **controls the frame
discovers** — Settings and Extensions draw buttons inside laid-out text
(chips, steps, footers, wrapped Details buttons), so the tab keeps the
buttons the last frame placed (read back in `on_layout`) and the next
frame's and the dispatcher's tree list them; Settings keys each button by
its action (`settings::tree::control_key`: action id + a hash of the whole
action) and hangs it under the row on its line, else under `Controls`;
(2) **overlays stay raw too** — the recipe picker, dialogs and Suggest are
placed as nodes *and* keep their raw `Overlay` region, because the app
finds an open overlay's rectangle from the raw regions. The only
agent-exposed actions are the Transmuter panels' view chips (`exposure`
gains that arm). Screens unchanged; one tree per scenario (no theme
variants: none of these tabs draws a theme-dependent structure).

**As built (ST5 lane C · Dashboard, Scanner, Apprentice, 2026-12-19; the
Dashboard was removed 2026-12-22, `docs/ux/no-dashboard.md`).**
The last three tab views without a tree. The Dashboard
(`tools/dashboard.rs`: `Place(dashboard)`, one `Region` per pane, schema
`docs/ux/shell.md` L27.1) draws its pane titles from its regions. The
Jobs lens's Scans view (`tools/scanner/tree.rs`: `Lens(jobs)` ›
`TabPanel "Scans"`, schema `docs/ux/scanner-issues.md` §11) and the
Apprentice lens (`tools/apprentice/tree.rs`: `Lens(apprentice)`, schema
`docs/ux/apprentice.md` §17.11.1) follow the Signals recipe: the frame
computes the windows it draws first (`tasks_window`, `issues_window`,
`view_body`), builds the frame tree with them, draws pane titles from the
regions and places every pane, row, button, strip stop, form field and
dropdown row as its node with the press it always had (`Placer`). New
here (additive): `HitMap::mark` / `HitMap::adopt_since` and
`Nodes::adopt_since` — the Apprentice detail draws the window's shared
card component, whose regions are adopted as the card's nodes after it
pushed them (same push order, the old target becomes the node's
gesture). Nothing in these views is offered to agents; a test pins that
no card button (Approve, Run, Deny, Import, …) nor `send_approve` /
`send_deny` passes `agent_may_run`, so the confirm queue stays
fail-closed against `ui_act`. Screens unchanged; one tree capture per
scenario, no theme variants. The `Opaque` shim still stands for Target
(Map), Ritual and plugin tabs, which have no `ToolView::tree` yet
(QA-3063), so it stays.

**As built (ST5 lane E · Ritual and Target, 2026-12-19).** The last
built-in views. Ritual (`tools/ritual/tree.rs`: `Place(ritual)`, schema
`docs/ux/ritual.md` §17) follows the Signals recipe: the frame computes the
form rows, result rows and results columns it draws (`frame_windows`), builds
the frame tree with them (shed columns `HIDDEN`), draws pane titles, the
attack bar's state and the progress line from the nodes and places every
pane, row, step mark, button, heading, chip and the rename field as its
node; the strip's dead tab-drawing branch (the shell's context line draws
the attack tabs) is deleted. Nothing is offered to agents; a test pins that
no `ritual.*` action (Start, Pause, Cancel, points, steps) passes
`agent_may_run` and that `ui_act` refuses each. Target
(`tools/target/nodes.rs`: `Lens(map)`, schema `docs/ux/map.md` §30; the
site-map model keeps the name `target/tree.rs`) nests one node per context
of each pane's chain, so the focus path's chain is the view's exactly in
every view, with a filter field (a `TextInput` under its list) or a modal
(a `MODAL` `Dialog`) open. Its drawing code records presses through a
Target-local `nodes::Placer` whose `push` places each press as the node
the frame tree registered for it (pane, row, row toggle, modal frame) —
the drawing functions are unchanged otherwise. Buttons drawn inside laid
out text are **discovered controls** (the Settings pattern): read back in
`on_layout` (`nodes::discovered`), listed under `Toolbar "Controls"`
keyed by action id + hash by the next frame's and the dispatcher's tree.
The shared Edit command dialog (also drawn by Jobs) records into the bare
map; its regions are adopted afterwards (`Placer::adopt_since`, over lane
D's `Nodes::adopt_since`). Screens unchanged; one tree per scenario, the
Map's WP-01 variant has its base state's tree. With these two ported the
`Opaque` shim is used only by plugin tabs (`PluginTab`, ST6: view kit v2
describes them as nodes) and test probes, so it stays until ST6 removes
it with `View::opaque`, `opaque_chain` and the `Opaque` arm of
`View::chain`.

**As built (ST6 part 1, 2026-12-20).** ST6.1: `PluginTab` is on the tree
(`tools/plugin_tab/tree.rs`, schema `docs/ux/plugin-views.md` "Tree schema:
a plugin tab"; design `plugin-view-kit-v2.md` §3.4, §4): `Place(plugin)`
keyed `plugin:<id>:<view>` with the view's actions, the action bar, and one
`Region` per v1 pane (`List`, `Table`, `Document`, `DescriptionList`, a
`Status` for an unsupported widget); all plugin text `Origin::Plugin`, every
action a plugin causes `never` (O3); presses placed as their nodes, screens
and the PC1 corpus cell pins unchanged, tree pins per corpus view
(`corpus_tree_pins.rs`) and `tree__plugin__*` captures. ST6.2: the `Opaque`
shim is removed — `View::opaque`, `opaque_chain`, the `Opaque` arm of
`View::chain`, the `node_groups` special case and `Role::Opaque` (core);
`ToolView::tree` is required and returns a `LensTree`, so `AppState::ui_view`
always has a ported view; the test probes build small trees standing for
their pane chain (`dispatch::chain_tree`, test-only). QA-3063 is fixed.

**`Field(Path)` carries completion (rule 12, 2026-12-20).** Behaviour
belongs to the role: every `Field(Path)` offers `field.complete` ("Complete
path", Secondary, agent `Never` because the answer lists the local file
system), added only by `ui/roles/field::with_complete` and resolved to
`Action::FieldComplete`. The dispatcher owns its key: `ROLE_KEYS` says it
rides `focus.next`, so `Tab` (or a bare Tab typed into the field) on the
focused path field runs it (`View::key`, `dispatch::completes`); it has no
chord of its own and help lists it on `Tab`; a press never runs it
(`gesture` skips role-owned actions). The state is the kit's
`ui/kit/form::PathComplete` (asks `AssetsApi::complete` off the UI thread,
drops a stale answer, a Tab that would change nothing moves on); the node's
description is the last answer's `CompletionNote`, drawn muted on the
field's problem row. Users: the save prompt (shell `#prompt` dialog), Settings'
wordlist path, the Map's path prompts, the Jobs form's wordlist. The tree
vocabulary test (`testkit/capture/vocabulary.rs`) fails on a path-named
`TextInput` / `Field(Text)` and on a `Field(Path)` without the action.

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
window root plus the active view's subtree (`ToolView::tree()`, Recast) or the `Opaque` shim (removed in ST6.2: every view has a tree)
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

### 8.2 Bar slots (F13, user ask 2026-12-21)

The user: *"make the semantic tree know 3 areas in the top bar and the left bar — left mid
right / top mid bottom. And when we add new or remove entries from there they automatically
snap. That would also allow much deeper customization!"* The shell's two bars stop being
hand-placed rows: each is a `Bar` node with three `BarSlot` children, every entry is a node
inside one slot, and the bar role packs each slot. Adding, removing, hiding or moving an
entry never needs a layout edit, and every bar entry is placed, measured and yielded by the
same code (rule 12).

**Tree shape.** Both bars always have all three slots (an empty slot has no children and
is not `HIDDEN`); entries are their slot's children in packed order:

```text
Bar(top) "Stats bar"                                        #stats
├─ BarSlot(start) "Left"                                    #left  (entries: #stats/<id>)
│  ├─ Button "Intercept" = "off" {proxy.intercept_toggle}   #intercept
│  └─ Button "Held" = "0" {proxy.show_intercept}  …         #held, #rules, #ext
├─ BarSlot(mid) "Middle"                                    #mid
│  └─ Status "Traffic" = "1.2 Mb/s" · Status "Memory"       #traffic, #ram
└─ BarSlot(end) "Right"                                     #right
   └─ Button "Findings" {shell.findings_menu} · Label "Project" · Label "Clock"
Bar(left) "Rail"                                            #rail
├─ BarSlot(start) "Top"     → Button "Project" #project, TabList "Lenses" #lenses,
│                             List "Bench" #bench                         #top
├─ BarSlot(mid) "Middle"    (empty by default)                            #mid
└─ BarSlot(end) "Bottom"    → Button "Apprentice" #apprentice             #bottom
```

The slot is meaning (the user named the areas, and an agent or screen reader hears
"Rail › Bottom › Apprentice"), so it is a node; order within a slot, yield ranks and cell
sizes are layout hints and stay out of `NodeSpec` (§4).

**Ids do not include the slot** (coordinator ruling 2026-12-21, rule 10). A `BarSlot`
node is *transparent* for ids: its children's ids fold from the bar's id, not the slot's
(`tree::build::transparent`; `Tree::path` leaves the slot out, so `by_path` and
`NodeId::of_path` agree). Findings is `#stats/findings` whether `[ui.bars]` puts it left,
mid or right; the Apprentice is `#rail/apprentice` in any slot; tree-watch references,
`ui_act` targets, focus restore and pins survive a move. The slot nodes themselves are
`#stats/left|mid|right` and `#rail/top|mid|bottom`, so no entry may be keyed like a slot
of its bar (the builder would report an `IdCollision`).

**Core vocabulary (additive, `hexe-core/src/tree/role.rs`).**

```rust
/// Which shell bar a `Bar` node is.
pub enum BarEdge { Top, Left }
/// One of a bar's three areas, along the bar's axis (start = left / top).
pub enum SlotPos { Start, Mid, End }
// Role:
Bar(BarEdge),      // replaces `StatsBar`; exported as a toolbar, as `StatsBar` was (a11y/map.rs)
BarSlot(SlotPos),  // exported as a group labelled with the slot's name
```

Slot keys and config names: top bar `left | mid | right`, left bar `top | mid | bottom`
(`SlotPos::name(edge)` / `SlotPos::parse(edge, &str)`).

**Entry declaration (`hexe-tui/src/shell/bars.rs`).** Every built-in entry has one static
definition; the builder and the renderer both read it, and the config overrides it by id:

```rust
pub struct EntryDef {
    pub id: &'static str,     // node key and config key: "findings"
    pub edge: BarEdge,
    pub slot: SlotPos,        // default slot
    pub order: i16,           // default order within the slot, ascending
}
pub const ENTRIES: &[EntryDef];               // the built-in entries, both bars
/// Where an entry sits after `[ui.bars]`: slot, order, hidden.
pub struct Placement { pub slot: SlotPos, pub order: i16, pub hidden: bool }
pub struct BarLayout { /* id → Placement, per edge; built once from config */ }
impl BarLayout {
    pub fn from_config(cfg: &BarsConfig, warn: &mut Vec<String>) -> Self;
    pub fn place(&self, edge: BarEdge, def: &EntryDef) -> Placement;
}
```

Default placement — top bar: `left` intercept 10, held 20, rules 30 (`M&R n`, only while
rules are on), ext 40 (only while browser extensions are loaded); `mid` traffic 10, ram 20;
`right` findings 10, project 20, clock 30 (F12: Findings snaps right). Left bar: `top`
project 10, lenses 20, bench 30; `bottom` apprentice 10 (F11: it sits on the bottom edge
instead of floating above blank rows). The rail's Proxy block (listener, `Intercept off`)
is no entry any more (F3): intercept lives in the top bar, its click action
(`proxy.show_intercept`) is `#stats/left/held`'s, the listener stays on the status line.

**Packing (the `Bar` role, `ui/roles/bar.rs`).** The role renderer gets the bar node, its
rect and one `BarItem` per entry (a layout hint keyed by `NodeId`):

```rust
pub struct BarItem<'a> {
    pub id: NodeId,
    pub forms: Vec<Form<'a>>,   // widest / tallest first; the last may be "gone"
}
pub struct Form<'a> {
    pub size: Size,             // Row: cells; Column: Rows(n) | Fill { min }
    pub rank: u16,              // yield order of the step *to* this form (lower goes first)
    pub paint: ItemPaint<'a>,   // Spans(Vec<Span>) for one-row items, or Draw(&dyn Fn(Rect, &mut Buffer, &mut HitMap))
}
pub fn pack(edge: BarEdge, len: u16, slots: [&[BarItem]; 3]) -> Packed;  // pure; tested alone
```

- **Row (top bar).** `start` packs from the left edge (one cell margin), `end` flush right
  (one cell margin), entries in a slot joined by ` │ ` in `border`. `mid` is centred on the
  whole bar; when centring would come within a separator of `start` or `end` it slides
  into the free gap and is centred there.
- **Column (left bar).** `start` packs from the top, `end` from the bottom (its last entry
  on the bar's last row), entries in a slot one blank row apart; `mid` is centred in the
  gap between them. A `Fill` form takes all rows its slot is left (one `Fill` per slot; a
  `Fill` in `mid` makes `mid` take the whole gap, which is how a view's list fills the
  bar).
- **Narrow widths / short heights.** While the packed slots do not fit, the next yield
  step with the lowest rank is taken: an entry steps to its next form (shorter text, fewer
  rows) or, past its last, is gone. Ties: `mid` before `end` before `start`, and within a
  slot the last entry first. Column gaps are yield steps of rank 0 (they go first). After
  every step is taken, `mid` collapses whole, then the rest is clipped at the bar's end
  (never a panic, never a wrap). Today's give-way orders are kept as ranks: top bar — RAM
  sparkline, traffic sparkline, clock, RAM, project, findings `· n new` → `+n`; intercept,
  held, the traffic number and findings never go. Left bar — gaps, the Apprentice state row
  folds, the bench label, the bench rows, the Apprentice block; the project row and lens
  rows never go.
- **Placement.** Each entry's packed rect is recorded in the layout map as its node
  (`HitMap::place`); its presses stay the chrome's `HitTarget::Button`s until the shell
  chrome is drawn from the tree (§9 "ST3 part 2"): a `Line` form carries its press, a
  `Draw` form (lenses, bench, a view's list) records its own. A yielded entry is simply not
  drawn; its node keeps its place in the tree (only a config `hide` makes it `HIDDEN`).

**As built (bar slots, 2026-12-21).** `ItemPaint` is `Line { spans, press }` (a one-row
entry and what a press on it runs), `Draw(Box<dyn Fn(Rect, &mut Buffer, &mut HitMap)>)` or
`Gone`; `Form::line(spans, press, rank)`, `Form::draw(size, rank, f)`, `Form::gone(rank)`;
`bar::render(edge, area, slots, &Look, buf, hits) -> Packed` draws and returns where each
entry went. `Packed.slots[s][i] = Placed { form, rect: Option<Rect> }`.

**Config (`[ui.bars]`, `docs/CONFIG.md`).** One table per bar, keyed by entry id; a bare
string is the slot:

```toml
[ui.bars.top]
findings = "left"                       # slot only
clock    = { hide = true }
traffic  = { slot = "right", order = 5 }

[ui.bars.left]
apprentice = { slot = "top", order = 99 }
```

Fields: `slot` (that bar's slot names), `order` (integer; an entry moved to another slot without an order packs last there; ties by default order, then id),
`hide` (the node stays in the tree `HIDDEN`, its actions reachable; a layout may hide,
never remove). An unknown bar, entry id, slot name or field, or a wrong type, is one
warning in the config-load report (`[ui.bars.top] unknown entry \`x\` ignored`) and the
entry keeps its default; nothing panics. Applied at load and on reload.

**A view's page on the left bar (F9: the Recast tab list).** The left bar shows one *page*
at a time: the `places` page (the entries above) or the shown view's page. A view offers one
through `ToolView` (all three default to `None`):

```rust
/// The view's own left-bar entries while it is shown (F9), else `None`.
fn side_page(&self) -> Option<SidePage> { None }
pub struct SidePage {
    pub entries: Vec<EntryDef>,   // edge Left; ids unique to the view, never a slot name
}
/// The entry's subtree (key = `id`), resolving its actions under `at`
/// (`at` = the bar's id `.child(id)`: ids never include the slot).
fn side_entry(&self, id: &str, at: NodeId, resolve: &mut Vec<(NodeId, ActionName, Action)>)
    -> Option<NodeSpec> { None }
/// The wheel over the page scrolls the view's own pane under it (a page
/// longer than the bar: the Transmuter's operations); false: nothing moves.
fn side_wheel(&self) -> bool { false }
/// Its forms for the packer (pure; `node` is the entry's node in the window tree).
fn side_item<'a>(&'a self, id: &str, node: &'a Node) -> Option<BarItem<'a>> { None }
```

- **Width.** The bar has one width, whatever page is on it (`levels::rail_width`, LEFTBAR
  2026-12-28, `docs/ux/shell.md` L10): a page is packed into it and never asks for cells.
- **Title.** The bar's first row is the shown view's name, the root's `Button`
  `#view-title` (`shell.go_menu`). It is not an entry: no slot, no `[ui.bars]` key.
- **Narrow terminals.** The bar shows from **100** columns, with the view's page or the
  `places`; under 100 it is hidden, the title stands on the view's own line and the view
  falls back to its own switcher (`levels::rail_shown(width, hidden)`).
- **Focus.** Unlike the shell's chrome (never `FOCUSED`), a page entry's nodes may carry
  `FOCUSED` and a `context`: they join the focus path, the keymap chain and key resolution
  exactly like the view's own nodes (the dispatcher already takes the last `FOCUSED` node in
  tree order, and the bar comes after the view, so the view marks only one of the two).
  The focus path as keys is the id path (`Tree::path`, slots left out), so `restore` finds a
  page entry again by id.
- On a view's page the `places` entries are left out, except those in the `bottom` slot
  (the Apprentice stays put); the view's entries take its slots by the same packing and the
  same `[ui.bars.left]` overrides (keyed by the view's entry ids, e.g. `recast-tabs`). The
  way back (`← Places`) is one of the view's entries, offering an action that shows the
  `places` page until the view changes; the view owns that state and the list's scrolling.

**Plugins.** No plugin API adds bar entries today. When one does, its entries are keyed
`plugin:<id>:<key>`, carry `Origin::Plugin` text, use the same slots and the same
`[ui.bars]` keys (`"plugin:<id>:<key>" = "right"`), default to `mid`, and every action they
cause is `never` for agents (§12).

**The top bar's rows (TOPBAR, 2026-12-22; replaces F4's underline).** The shell gives the
top bar a panel of one to three rows by the screen's height (`docs/ux/shell.md` L10, "The
top bar panel"). That is layout only: the `Bar`, its `BarSlot`s, ids, order, focus and
`[ui.bars]` are the same at every height, and `pack` still packs one row. The bar role
takes the panel's rows as the *reach* of its entries (`Look::reach`): an entry's node rect
and its press cover every row of the panel.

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

- **Only what changed decides, the whole tree goes out** (user decision 2026-12-17, as
  built in ST4). HEXE diffs consecutive trees (`TreeDiff`); an empty diff publishes nothing.
  A non-empty one is sent as a **full** tree through `Molerat::publish(..)`, not
  `Molerat::update(TreeUpdate)`: in molerat 0.1.0 `update` clears the action registry, so
  AT-SPI action requests for nodes sent that way would be dropped. molerat keeps the latest
  full tree for a screen reader that connects late (`ActivationHandler::request_initial_tree`).
- **Virtualised lists**: a list exports the visible window plus the focused row, and its total
  (`Count { total, first_shown }`, exported as AccessKit's `size_of_set` on the list and
  `position_in_set` on each row). Scrolling an agent's view is the `ScrollDown`/`ScrollIntoView` action.
- **Threading**: `Molerat<M>` is `!Send` (its handlers are `Box<dyn Fn>`); it is built and
  lives on a dedicated `hexe-a11y` thread, fed by a bounded channel of whole trees (newest
  wins; the UI thread never waits and never touches D-Bus). Action requests come back to the
  UI thread over a channel and are drained between frames. A panic on the a11y thread is
  contained there and turns a11y off with a toast.
- **Feature flag**: one cargo feature, `a11y` (off by default): `molerat = "=0.1.0"`,
  `default-features = false`, `features = ["atspi"]` (Linux). molerat's `mcp` feature is
  never enabled (it needs rustc 1.93 through `ipc-rpc`, over the 1.88 MSRV; agents use the
  Apprentice server, O1). The dep-vetter's 2026-12-15 REJECT of molerat is overridden by the
  user's decision of 2026-12-17 under these conditions (`docs/design/decisions.md`).

**Spike (ST4, 2026-12-19).** On this box (Debian 13, `at-spi2-core` present, no
`pyatspi`) the probe ran headless on a **private** session bus (`dbus-run-session`, own
`XDG_RUNTIME_DIR`, `org.a11y.Status.IsEnabled = true`; the user's desktop bus untouched),
through the ignored test `a11y::molerat_sink::tests::live_atspi_probe` and `busctl` on the
a11y bus: the app registers with `org.a11y.atspi.Registry`, the tree reads back (`HEXE` →
`Rows` → two `Row`s with names), and `org.a11y.atspi.Action.DoAction(0)` ("click") on a
node published through `publish(..)` reaches HEXE's handler as a `NodeRequest`. Findings:
(1) `accesskit_unix` 0.23 exposes only the **primary** action over AT-SPI (`NActions = 1`,
`DoAction(1)` → false): molerat's custom actions do not reach AT-SPI clients, so secondary
node actions stay on the MCP path (`ui_act`); (2) the AT-SPI application's name is the
executable's file name (AccessKit's choice), HEXE's window is its child named `HEXE`;
(3) the same requests after `update(..)` are dropped (pinned by
`requests_reach_the_handler_after_publish_but_not_after_update`). A real screen reader
(Orca) on a desktop session is untested here (QA-3029).

**Agents (decided O1, built in ST4).** Wire names `ui_snapshot` / `ui_act` (common MCP
clients accept only `[A-Za-z0-9_-]` in tool names). Offered to an MCP client at every
tier; not to the built-in driver (it runs inside HEXE), a background or a Tier-3 role. The UI thread answers through `engine::ui_tree::UiBridge` (queue ≤ 16, 3 s reply
deadline); `ui_act` runs only an action the node lists with exposure `Read` (or `Act` in
the reviewed `a11y::allow::ACT_TABLE`, empty) **and** whose resolved `Action` is in
`a11y::allow::agent_may_run`, through `AppState::apply`; refused while a dialog, menu or
mode is open. The same allowlist gates AT-SPI requests.

**Agents (open decision O1, original text).** HEXE already has an MCP server with tiers, an allowlist and
the scope cage (`hexe-core/src/apprentice/protocol.rs`, `ToolAllow`, `ScopeCage`). The
recommendation is to give agents the tree through **that** server as two tools,
`ui.snapshot` (the visible tree, filtered per §12) and `ui.act` (node + action), and to use
`molerat` for AT-SPI first, with its MCP transport as an experimental second sink. One MCP
surface means one allowlist, one tier model and one audit trail.

**Local watch (tree watch, 2026-12-20).** A third sink, read-only, for a local session
(Claude) that watches the operator use HEXE: `[ui] tree_watch` (off by default; Settings ›
Display › "Tree watch (local)"; the status bar says `Tree watch on` while it listens) opens a
Unix socket at `$XDG_RUNTIME_DIR/hexe/tree-<pid>.sock` (else `~/.local/state/hexe/`; dir
0700, socket 0600, peers of another uid refused by `SO_PEERCRED`; removed on exit and by the
panic hook, rule 6; Linux only). Module `hexe-tui/src/watch/`.
- **Frame hook, not `UiBridge`.** After each drawn frame (`AppState::drawn`, next to
  `a11y_drawn`) the UI thread stores the window tree it built in a shared slot and turns
  what changed into events; `AppState::apply` adds the outermost action it runs (and the
  palette's run). Both are a lock and a push; the socket's threads read only that shared
  state and never reach `AppState`, so no request can act (rule 5; pinned by
  `watch::tests::nothing_on_the_socket_changes_state`).
- **Protocol**: newline-delimited JSON, one request line
  `{"req":"snapshot"|"focus"|"watch","redact":bool,"since":seconds}`; unknown fields or
  requests are refused. `snapshot`: the root and the view's subtree in **the tree snapshot
  format** (§15, equal to the `tree__*` capture of a scenario), the shell's nodes, the focus
  path, view, overlay, size, time. `focus`: the focus path's nodes with their actions.
  `watch`: one event per line (`focus`, `view`, `action` with its id, source
  `key`/`mouse`/`palette`/`other` and target node, `open`/`close` of an overlay, `toast`) from
  a ring of the last 500 (`since` replays the last N seconds); a client that falls behind
  gets `{"kind":"dropped","n":N}`.
- **Privacy**: the socket shows what is on screen, a target's text too, with its `Origin`
  markers kept (`«…»`). `redact` replaces a target's text, a plugin's text and own keys
  (`plugin(id)‹12 bytes›`: a plugin may show what it read from a target), an entity ref's
  host or path (role detail, `entity=` and `entity:` keys) and a toast's text with its byte
  length (`‹12 bytes›`). Overlays are not tree nodes yet, so only their kind is named.
- **Client**: `hexe ui snapshot|watch|focus [--pid N] [--redact] [--since S]` (the newest
  socket that answers without `--pid`). The client checks the server's uid too
  (`SO_PEERCRED`) and refuses a socket another uid serves, so a planted socket cannot write
  to the operator's terminal.

**Full control (`--fully-controlled`, user ask 2026-12-22).** For a run started with this
flag the same socket also takes requests that act, so a local agent can use HEXE as the
person does. Module `watch/control.rs`.
- **Requests**: `act` (node id + action: *any* action a shown, enabled node offers, not only
  §12.3's allowlist), `key` (keymap syntax), `type`, `click` (a cell) and `screen` (the frame
  as text: dialogs and menus are not tree nodes yet, so this is how an agent reads them).
  `nodes` (read-only, also without the flag) lists every node with its id and actions.
  Client: `hexe ui act|key|type|click|screen|nodes`.
- **Path**: the socket thread queues a request (at most 16) for the event loop; keys, text and
  clicks take `process_event`, actions `AppState::apply` (rule 3), so core's checks (scope,
  egress, §12.4) hold as for a key press. The answer waits for the next drawn frame. While a
  dialog, menu or mode is open `act` is refused, as the nodes are behind it.
- **What it gives away**: everything the person can do, on purpose: sending traffic, changing
  scope, running tools, answering confirms and consents, the Apprentice's too. A target's text
  is on that screen, so an agent that follows it can be steered; use it on projects where that
  is acceptable.
- **Bounds**: a flag for one run (never a setting, so no config file or project turns it on);
  an in-app project switch keeps it. Same uid only, by `SO_PEERCRED`. Never on the
  Apprentice's TCP port, which has no authentication: `ui_act` there keeps its allowlist. The
  last row's end says `Agent control on` (`Controlled` under 100 columns) in every state: its
  cells are reserved before anything else is drawn there and written last. `hexe ui watch` marks
  what the agent did (`agent`).

## 12. Security

1. **Untrusted text is marked.** Every `TreeText` carries its `Origin`. Bodies, headers,
   cookies, parameters, reflected values, URLs and anything else a target wrote are
   `Origin::Target`; plugin strings are `Origin::Plugin(id)`. Labels of HEXE's own chrome are
   always `Hexe`; untrusted text goes in `value` or `description`, never concatenated into a
   HEXE label. The export marks such nodes `untrusted: true` (MCP JSON) and passes text
   through the existing escaping (`ui/escape.rs`, `http/display.rs::is_hidden_char`).
2. **Caps.** A node's exported value is at most 4 KiB; message bodies are summarised (length,
   content type, first line). Full bytes stay behind the Apprentice's domain tools, under
   their tiers. Secrets are never in the tree: the value of a credential header or a cookie is
   its length there (`••• (22 B)`), also where the screen shows it.
3. **Agent action surface is an explicit allowlist.** `AgentExposure` defaults to `Never`.
   `Read` actions (focus, scroll, expand, open a view) are offered to agents; `Act` actions
   are listed one by one in a reviewed table. **No action that sends traffic, starts a
   Ritual/scan, forwards or drops an intercepted message, writes a file or changes scope is
   ever exposed through the tree**: those stay on the Apprentice's domain tools with their
   tier, the scope cage and hexe's confirm (D2). The tree cannot become a way around them.
   The one exception is a run the user starts with `--fully-controlled` (§11), on its own
   same-user socket.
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
  `Document`, `KeyValue` → `DescriptionList`, `Unsupported` → a `Region` with a `Status`
  (ST6.1; `Opaque` is gone). Menu items and view
  keys become the nodes' actions; all text is `Origin::Plugin`.
- **Built-in views not yet ported** went through the shim: `ToolView` had a defaulted
  `fn tree(&self) -> Option<…>`; `None` yielded an `Opaque` node standing for the view's own
  chain. **Removed in ST6.2 (2026-12-20):** every view is ported, `ToolView::tree` has no
  default and returns a `LensTree`, so a view without a tree does not compile.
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

**Decision 2026-12-17 (user):** the dep-vetter's 2026-12-15 REJECT of molerat is overridden by
the user's decision of 2026-12-17. Conditions applied: exact pin `=0.1.0`; optional; only
under hexe-tui's feature `a11y` (off by default); `default-features = false`,
`features = ["atspi"]` only — `mcp` never (rustc 1.93 via `ipc-rpc` 3.0.1, a second MCP
stack); nothing of it compiles without the feature; no molerat type outside `a11y/`;
**`publish(..)`** instead of `update(..)` (item 2 below is answered: `update` clears the
action registry, so requests for nodes sent that way never reach `handle_action`); it lives
on its own thread (item 3) with panics contained there.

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
