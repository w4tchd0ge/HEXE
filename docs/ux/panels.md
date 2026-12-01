# Panel layout: resize and move every panel [PL0]

Status: spec, no code (2026-11-20). Brief: the user's requirement of
2026-11-20, "every panel in every view can be both resized and dragged or
moved, by mouse and by keyboard, and layouts persist across sessions".
Roadmap: `PROJECT_CHECKLIST.md` Phase PL (PL0 this spec; PL1 the shared
layout tree; PL2 persistence per view; PL3 move; PL4 views adopt it; PL5
chrome and standing windows; PL6 docs, tutorial, the pass). Audit of the
current state: the PL audit of 2026-11-20 (summarised in section 14).
Neighbours: `shell.md` (width levels L1/L2, decks, give-way, too-small
state, L23 Resize panes), `interaction.md` (mouse model), `keybindings.md`
section 3.11 (the one provisional key table), `tour.md` (tutorial).

**Keys rule (user decision 2026-11-18).** This spec names **actions** and
chooses no default chord. Where a mock needs a hint it shows the action's
label, and the real status line reads the key from the live keymap
(`{layout.grow}` and so on). The only keys mentioned are those already
shipped (`layout.pane_grow/pane_shrink/split_toggle` and the `[resize]`
context's keys), and they stay.

**Assumptions awaiting the user.** Three scope questions are open and this
spec is written on the recommended answer to each, marked
`[assumed, user to confirm]` where first used and collected in section 17.

---

## 1. What a panel is

A **panel** (a **pane** in code, `PaneSet`) is a standing, framed or ruled
region of a view that shows one thing and owns focus, scrolling and
selection: the History list, the Request editor, the Response, the Pending
queue, the Findings detail, a Settings field list, the Graph's neighbour
groups. A view is a set of panes laid out in one area under the chrome.

A panel can be:

- **resized** (its share of a split, by dragging a gutter or by keys);
- **moved** (re-ordered, swapped, re-docked on another side of a neighbour,
  or joined into a neighbour's deck);
- **remembered** (it comes back after a restart, section 11).

**Counts as a panel**

- every pane a view's `PaneSet` (or its bespoke equivalent) lays out,
  including the lens columns: list, exchange (and the request and response
  inside it), and the **peek** under the list at one column;
- the **rail** (lens, from 150 cells), as a standing pane of the shell
  (width and side; section 9);
- the **Apprentice window** (and, under 100 cells, its sheet), a standing
  window (section 12);
- **table columns**, for **width only** `[assumed, user to confirm]`
  (section 10).

**Does not count (stays content-sized and anchored)**
`[assumed, user to confirm]`

- transient overlays: dialogs and tool-owned modals, context menus, quick
  menus (Go to, Mode, Space), the command palette, the `?` help overlay,
  the project picker, onboarding steps, the go-to-id prompt, **tutorial
  cards, callouts and the tip strip**, toasts (a status-line segment). They
  appear for one task, are sized to their content, and are placed by the
  thing that opened them; a user-sized dialog would have to remember a size
  for something shown once a week, and would make the tutorial's anchors
  unreliable.
- one-row bars and strips: tab bar, context line, status line, Recast's
  action bar, attempts strip and target bar, Proxy's filter bar and header,
  the Oracle payload bar, Settings' doc footer. They are controls or status,
  one row of fixed content; resizing one has no meaning and moving one
  would break the "same place in every tool" rule of the shell. The
  **keymap capture panel** in Settings is an inline editor with a fixed
  seven rows and also stays fixed.
- panes **inside** a pane that have no frame of their own: a response's
  render-view deck and image areas, an editor's gutter, a card's button row.

A view with **one** pane (Ritual Payloads and Options, Target Scope and
Credentials, Oracle Payloads and Off, Apprentice thread, activity and cage)
has nothing to resize or move **within** it. Panes never move **between**
views or tools (a Response cannot leave Recast for Findings): the unit of a
layout is the view. Layout mode on a one-pane view says so (section 8,
copy table).

---

## 2. The layout model the user sees

Every view's arrangement is a small **tree**:

- a **split** has an **axis** (`columns`: side by side; `rows`: stacked), two
  or more children and a **ratio** (shares that sum to 100);
- a **slot** is a leaf and holds **one pane** (a plain pane) or **several**
  (a **deck**, shown as one pane with a tab per member in its header rule,
  `shell.md` section 1);
- the **gutter** is the one-cell separator between two children of a split,
  the thing that is dragged.

The user does not need the word "tree". They see: panes side by side or
stacked; a line between them that can be pulled; a pane's title that can be
grabbed; panes that share a slot as tabs. The default tree of each view is
today's layout, exactly (PL1 changes nothing visible).

**Minimum sizes.** Every pane declares a minimum (columns and content rows).
The hard floor is `MIN_PANE_COLS` 6 and `MIN_PANE_ROWS` 3, a pane never
shrinks below it and never vanishes. A view may declare more (the lens list
44 and exchange 36, `shell.md` L2; an editor needs width to be useful).
Drags, keys and drops are clamped to the declared minimum; a move that
cannot satisfy every minimum is refused with the reason (section 6.4).

**Narrow terminals.** The stored layout is the user's intent and is never
rewritten by a narrow terminal. Each frame shows the **effective** layout,
`fit(stored tree, area)`:

1. A `columns` split whose children's minimums do not fit side by side
   **stacks** (becomes `rows`) if they fit stacked; today's auto-stack
   below `STACK_BELOW` (80 cells) is this rule with the minimum set to the
   panes' own. The ratio is kept across the turn.
2. If they do not fit stacked either (`deck::too_short`: a stacked pane would
   have fewer than `MIN_CONTENT_ROWS` 4 content rows), the **trailing**
   children fold into a **deck** in the first child's slot, in order, the
   focused pane (else the one last shown) being the visible tab.
3. If even one pane cannot meet its floor, the shared **too-small state**
   (`shell.md` section 9, below 60x16) replaces the screen.

When the terminal widens the same function returns the stored tree, so the
layout **comes back by itself**. Nothing is written when a terminal is
narrow, and nothing the fit did (a turn, a fold) is saved.
Re-sizing a visible gutter works while stacked (the ratio is axis-free, as
today); **moving panes is refused while the effective layout differs from
the stored one** (`Rearranging needs more room: widen the terminal to 80
columns`) so a drop never means something the user cannot see.

**Lens width levels** (`shell.md` L1/L2) stay a property of the terminal,
not of the layout: below 100 cells one column (list with the peek under
it), 100 to 149 list and exchange, from 150 rail, list and exchange. The
thresholds are **fixed** (a user value would change which tools are usable
at a given width, and the tutorial and snapshot tests assume them). The
user layout works **inside** a level. See section 9.

**Forms of a view.** Some views are laid out differently by shell or width
and the stored tree is per **form**: `classic` (the plain key), `lens`, and
`lens-narrow` (under 100 cells, the list-with-peek form). Views that look
the same in both shells (Recast, Dashboard, Extensions) have one form.

---

## 3. Gestures: resize

### 3.1 Drag a gutter

- **Hit area.** The gutter's own cells (one column for a vertical gutter,
  one row for a horizontal one) **plus**, for a vertical gutter, the cell on
  each side when that cell is border or blank, never text, a control or a
  scrollbar. (Cells are coarse; a one-cell target is a frustrating target.)
  A header rule's **grab** (section 4) yields to the gutter in the two cells
  where they meet; a border control (a switch chip, the Oracle `new ↓`
  badge, a deck tab) always wins over both, as `note_gutters` does today.
- **Hover cue.** On pointer motion over a gutter (no button) the gutter is
  drawn heavy (`┃` or `━`) in `border_focus`, and a short grip (`⋮` or `⋯`)
  sits at its middle in `text_muted`. Terminals cannot reliably change the
  pointer shape; an OSC 22 shape is **never relied on** and is out of
  scope. With `color = "none"` or 16 colours the heavy glyph and the grip
  are the cue (colour is only the second cue).
- **Press** starts a resize and does **not** move focus (resizing is not
  selection). The press snapshots the base ratio (as `drag_gutter` does),
  so the whole drag resizes from the origin with no drift.
- **Live feedback.** Every motion event re-lays-out the view in the **next
  frame** (events are coalesced to the latest per frame). A small badge on
  the gutter shows the shares (`48/52`); the status line shows the same
  with the split's name (`Resize · list ↔ exchange 48/52 %`).
- **Snapping.** The drag snaps, within 2 cells, to **50/50** (badge adds
  `· even`), to the view's **default** ratio (`· default`) and to a pane's
  **minimum** (`· at minimum`, the gutter stops there; nothing else
  happens). Holding **Shift** while dragging suppresses snapping.
  Snapping only moves the proposed ratio; it never overrides a minimum.
- **Release** ends the drag and writes once (section 11). **Esc** during a
  drag cancels: the base ratio comes back, nothing is written.
- **Double-click** on a gutter resets **that split** to the view's default
  ratio (and clears its saved key). Where the split was turned, the turn is
  kept; "Reset view" resets everything (section 8).
- **Right-click** on a gutter opens a small menu: `Reset this split`,
  `Turn split`, `Even split`, `Layout…` (enters layout mode on this
  boundary). The menu is the pointer route to everything the keys do.
- **Wheel** on a gutter does nothing (it would otherwise scroll the pane
  beneath; the gutter is not scrollable).

### 3.2 Keyboard resize (no mode needed)

`layout.pane_grow`, `layout.pane_shrink` and `layout.split_toggle` keep
working as shipped: they act on the focused pane's nearest split and write
once, after a short settle (see 11.3), not per press. Two fixes: they act
only when the focused pane **has** a split (otherwise a toast `One pane in
this view` and **nothing is written**; today `split_toggle` writes an
orientation no render reads), and they work whether or not a gutter was
drawn last frame (the tree, not the last frame, knows).

---

## 4. Gestures: move

### 4.1 Grab

A pane's **header rule** (lens: `─ Title · meta ─`; classic: the top border
with its title) is its **handle**. The handle is the rule's text and its
blank filler, **except** any control on it (switch items, chips, a deck's
tab titles, a pane's `×`, the peek's `v`). Press then any motion starts a
**move**; press and release without motion is the ordinary click (it focuses
the pane, as now). While no button is pressed, hovering the handle shows
the grip `⠿` before the title (`shell.md` focus cues untouched: the `▸ `
focus marker stays in its place and the grip precedes it only on hover and
during the drag). In a deck, dragging a **tab title** grabs that member;
dragging the rule's filler grabs the shown member.

The handle is deliberately the rule and not the whole pane: a drag inside a
pane's body is text selection (E6, `interaction.md`) and must stay so.

### 4.2 Drag in progress and the drop cue

Once a move starts: the grabbed pane's rule is drawn in reverse (`selection`
background; in 16-colour and `none`, with a leading `▌` and the title kept
bold), the pane's body is **not** dimmed (it is still readable context), and
the status line names the move (`Move · Response → …`). The pane under the
pointer is divided into **drop zones**, and exactly **one** is highlighted
at a time with a drawn cue:

| Pointer is over | Zone | Result | Cue (drawn on the target pane) |
|---|---|---|---|
| the target's header rule | **swap** | the two panes trade places (each keeps its own ratio share and deck) | both rules show `⇄`; the target's rule in reverse |
| the outer quarter at the left, right, top or bottom of the target's body (at least 3 cells wide, 2 rows tall) | **split there** | the grabbed pane becomes a new sibling on that side, taking 40 % of the target's space | a heavy `┃` or `━` line on that edge of the target, the half it would occupy filled with `░` |
| the middle of the target's body | **join deck** | the grabbed pane becomes a tab of the target's slot, after its shown tab, and is shown | a `[ + tab ]` label centred on the target, its frame drawn heavy |
| a gutter | **between** | the grabbed pane is inserted between the two neighbours of a split of the same axis; for a split of the other axis, between is not offered (that zone becomes the nearer pane's edge) | the gutter drawn heavy with `+` at the pointer |
| the outer cell ring of the whole panes area | **dock at the view edge** | the grabbed pane becomes the first or last child of the root, 30 % | a heavy line along that edge of the panes area |
| anywhere else (chrome, another view, outside) | none | drop does nothing | no highlight; the status line says `Drop on a pane` |

The cue is drawn **in the next frame**, using glyphs and weight (heavy line,
`░` fill, `⇄`, `[ + tab ]`) so it reads with `color = "none"`; colour
(`accent` for the cue, `warn` for refusal) is the second cue only.
A zone the drop would **refuse** (it would break a minimum, it is the
pane's own slot, or the pane is fixed) is drawn the same but in `warn` with
`✕` and the status line gives the reason (`No room: Response needs 36
columns`). Releasing on a refused zone does nothing (a toast repeats the
reason).

### 4.3 Drop, cancel, focus

- **Release** on an offered zone applies the move as **one undoable step**
  in the layout mode's undo (section 5), writes once, and keeps the moved
  pane **focused** (exactly one focused pane, always obvious; the focus cue
  follows the pane to its new place). A pane that joins a deck becomes the
  shown tab, and a focused pane is always the shown tab of its deck.
- **Esc** (or releasing outside every zone) cancels: nothing changes, nothing
  is written. `Esc` in a drag is taken before any other `Esc` meaning
  (overlays cannot be open during a drag).
- A drop never changes the **set** of panes of the view, only where they sit.
  No drop closes, hides or discards a pane; a pane that is not shown is a
  **deck tab** and its tab is in a header rule.
- Dragging to a deck of one view's pane from another view's area is not
  possible: the pointer must be over the same view's panes.
- Moves under the lens at one column: the list and the peek can be swapped
  (peek above the list) and docked as columns only if both minimums fit
  (they usually do not at 80 cells and then the drop is refused with the
  reason).

### 4.4 Leaving a deck

Drag a tab title out of its rule (move starts; the pane is a normal grabbed
pane); or `Leave deck` from the right-click menu or by `layout.deck_leave`.
Without a drop target the pane returns **beside its former slot on the
split's side by axis** (right of the slot for columns, below for rows) taking
40 %, never an unseen place. A deck reduced to one member is a plain pane
again.

---

## 5. Keyboard equivalents and the layout mode

Every gesture has a **named action** and a keyboard route; none is
mouse-only (checklist review question 2).

### 5.1 Actions

| Action id | What it does | Mouse equivalent |
|---|---|---|
| `mode.layout` (the Resize panes mode, grown; the old palette row `Mode: resize panes` stays as an alias that opens the same mode) | enter layout mode | Mode menu row `Layout`, the status-line hint, right-click `Layout…` |
| `layout.pane_grow`, `layout.pane_shrink` (shipped) | grow or shrink the focused pane along its split | drag a gutter |
| `layout.split_toggle` (shipped) | turn the focused pane's split (columns to rows and back) | right-click gutter `Turn split` |
| `layout.focus_next`, `layout.focus_prev` (mode) | pick the next or previous **boundary or pane** (today's `Tab`) | click a gutter or a pane's rule |
| `layout.size`, `layout.move` (mode) | switch the mode's operation: **Size** (arrows move the boundary or the window edge) or **Move** (arrows move the picked pane) | n/a (the gesture decides) |
| `layout.step_left/right/up/down` (mode) | in Size, move the boundary by 2 cells (8 with the large step); in Move, move the picked pane one place in that direction (below) | drag |
| `layout.swap_next`, `layout.swap_prev` | swap the focused pane with its next or previous neighbour in tree order, from outside the mode too | drop on a rule |
| `layout.deck_join` | open a small menu `Join deck ▸` listing the view's other panes (one letter each); the focused pane joins the chosen pane's slot | drop on a pane's middle |
| `layout.deck_leave` | the focused pane leaves its deck (4.4) | drag a tab out |
| `layout.deck_next`, `layout.deck_prev` | the existing deck switch, named for completeness (decks already switch by click and `Tab`) | click a tab |
| `layout.even` (mode) | set the active split to even shares | right-click `Even split` |
| `layout.reset_split` (mode) | reset the active boundary to the view's default | double-click a gutter |
| `layout.reset_pane` | reset the focused pane's slot: its ratio and its deck membership return to default | right-click rule `Reset pane` |
| `layout.reset_view` | reset every split, order and deck of this view (confirm, Cancel default) | right-click rule `Reset view` |
| `layout.reset_all` | reset every saved layout (dialog, Cancel default; Settings row too) | Settings row |
| `layout.undo` (mode) | undo the last step of this mode session | n/a (every drop is one step) |
| `layout.columns` (mode) | include table column boundaries in the cycle of `layout.focus_next` | drag a column boundary |

All are palette actions with their live binding (architecture rule 3), and
appear in `?` help generated from the keymap. Where the user has no key for
one, the palette row and the context menu still reach it.

**Move semantics (keyboard).** `layout.move` plus a direction acts on the
picked pane P:

1. If P has a sibling in that direction along its parent split's axis, P
   **swaps** with it.
2. If the direction crosses the axis, or P is already last in that
   direction, P **docks** on that side of the nearest pane in that
   direction (the same result as dropping on that pane's edge), or, with no
   pane there, at the view edge.
3. If P already sits at the view edge in that direction, nothing changes:
   `At the edge`.

A press moves one place; the status line shows the result. Joining a deck
is `layout.deck_join`, never implied by an arrow.

### 5.2 The layout mode

`mode.layout` grows the Resize panes mode (`shell.md` L23, `[resize]`
context) and keeps what it does today: it is **transient**, opened from the
Mode menu, the palette or the key; its first target is the focused pane's
boundary; `Esc` leaves.

- **Targets.** `layout.focus_next/prev` cycles **boundaries** (every gutter
  of the view), then **panes** (for Move and the deck actions), then, with
  `layout.columns` on and a table focused, **column boundaries**; and the
  standing windows when open (section 12).
- **Cue.** The active boundary is drawn heavy (`┃` `━`) in `border_focus`
  (as L23 already does); the active pane's rule is drawn in reverse with
  `▌`; the active column boundary is a heavy `┃` through the header row;
  non-colour cues are the weights and glyphs, never the colour alone.
- **Status line** (always visible while the mode is on; it names the mode
  and the target, the numbers, and the live keys for the next moves, all
  read from the keymap):
  - Size: `Layout · Size · list ↔ exchange 48/52 % · {layout.step_left}{layout.step_right} move · {layout.focus_next} next · {layout.move} Move · {layout.split_toggle} turn · {layout.reset_split} reset · Esc done`
  - Move: `Layout · Move · Response · {layout.step_left}{layout.step_right}{layout.step_up}{layout.step_down} place · {layout.deck_join} join deck · {layout.focus_next} next · {layout.size} Size · Esc done`
  - at a limit it adds `· at minimum` or `· at the edge`; after a refused step
    the reason replaces the hint for one beat (never a toast alone).
  - on a narrow terminal the hint **gives way** by the shell's rule (the
    mode name, target and numbers stay; `Esc done` last to go).
- **Mouse in the mode.** Everything still works (drag a gutter, grab a
  rule); a click on a gutter or a rule makes it the active target.
- **Undo.** `layout.undo` steps back the mode session's changes (resizes,
  moves, joins, resets); `Esc` leaves and keeps what is shown. The writes
  happen when the mode **ends**, once, and nothing is written for a
  mode session that changed nothing.
- **Modal safety.** While the mode is on, keys that are not the mode's pass
  to the pane as today **except** that no key can send a request; the mode
  names itself in the status line and `Esc` always leaves (`shell.md` L21).
  The tutorial's example project can enter the mode, and leaves nothing
  behind (section 11.4).

---

## 6. States and copy

### 6.1 Counts and refusals (exact copy)

| Situation | What the user sees |
|---|---|
| a pane at its minimum | the gutter stops; the badge or mode line says `at minimum`; status for a drag: `list at minimum (44)` |
| a split that cannot turn (the columns would break a minimum even stacked) | `Can't turn: Response needs 36 columns` (toast and mode line) |
| a view with one pane | mode opens with `One pane in this view: nothing to resize or move`; `layout.pane_grow` and friends toast `One pane in this view` and write nothing |
| nothing to move to (a direction with no way) | `At the edge` |
| drop refused: no room | cue in `warn` with `✕`; status `No room: <pane> needs <n> columns`; toast on release |
| drop refused: onto itself | status `Drop on another pane` |
| drop refused: pane fixed | status `<Pane> can't be moved here` (only for the deliberate list in section 13) |
| rearranging while folded or stacked by the terminal | `Rearranging needs more room: widen the terminal to 80 columns`; resizing a visible gutter still works |
| a saved layout ignored | one warning in Settings › Problems and the log: `Layout for recast ignored: pane "cast_settings" unknown (using the default)` |
| `Reset view` / `Reset all` | dialog: `Reset the layout of <view>?` / `Reset every saved layout?`, buttons `[ Reset ]` `[ Cancel ]`, Cancel default; success toast `Layout reset` |
| a write fails | toast with the one-line reason from the J5 writer (`cannot write config.toml: …`); the layout stays as shown for this session |

### 6.2 Empty states

A deck member that is not shown is **named** in the deck's rule; a deck
reduced to one tab stops being a deck. There is no state in which a pane is
absent from the screen without a visible tab for it.

---

## 7. Both shells

**Lens.** Panes have **header rules**, not frames; the rule is the handle
(section 4.1). Gutters are the rule/column separators that exist today
(the vertical `│` between list and exchange, the horizontal rule between
request and response); a gutter is hover-heavy (3.1). The context line,
status line and rail frame are not touched.

**Classic.** Panes have **rounded borders** and the top border is the
handle; the gutter is the shared border line between two panes. Everything
else is identical, and a view's `classic` and `lens` forms share a stored
tree where the panes are the same (Recast, Dashboard, Extensions, Findings,
Canary, Comparer, Jobs, Settings…); forms are separate only where the lens
arranges differently (Proxy and Logger history: the exchange column and the
peek; Apprentice inbox).

**Both.** Layout mode, actions, drop cues and persistence are the same in
both, so the tutorial teaches one thing.

---

## 8. Reset

- **Reset a split** (double-click a gutter, `layout.reset_split`): that
  split's ratio to the view's default; its saved key is removed.
- **Reset a pane** (`layout.reset_pane`): its slot's ratio, order and deck
  membership return to default.
- **Reset a view** (`layout.reset_view`; right-click rule; Settings row per
  view): the view's whole tree, orientation and column widths; the
  `[layout.<tool>.<view>]` table is **removed**, not set to defaults, so the
  config keeps no stale keys.
- **Reset all** (`layout.reset_all`, Settings › `Layout`, palette): every
  `[layout.*]` table and the rail and window places.
- Settings rows: `Layout › Reset this view`, `Reset all layouts`, and the
  rail, window and column rows of sections 9 to 12 (so a layout is
  discoverable and reversible without the mouse).

---

## 9. Lens shell specifics: columns, rail, levels

**Columns** `rail | list | exchange`:

| Boundary | User-resizable | User-movable | Persisted | Notes |
|---|---|---|---|---|
| list ↔ exchange (≥100) | yes, as today (drag, keys, mode) | the two can **swap** (exchange left of list) | yes (`[layout.<tool>.<view>.lens]`) | minimums list 44, exchange 36 (L2); the ratio is a share of the space **beside the rail**, so one number serves 100 to 149 and 150+ |
| rail ↔ list (≥150) | **yes**, rail width 12 to 30 cells (default 17, `RAIL`); drag the gutter, keys in the mode | the rail can dock on the **left or right** of the screen (swap with the panes area); its blocks (lens switcher, bench, Apprentice block) are **not** re-orderable here (the bench has its own order, `recast.md`) `[later]` | yes (`[layout.shell]`: `rail_width`, `rail_side`, `rail_hidden`) | the rail's hidden state is saved too (today session-only) |
| request over response inside the exchange | yes, a gutter is drawn (today a hard-coded half) | swap, or turn to columns | yes | follows the turn like the opened exchange |
| list ↔ peek (<100) | yes (a gutter is drawn; peek 3 to rows-5, list keeps 5, as today's limits) | swap (peek above list) | yes (`lens-narrow` form) | |
| opened exchange request ↔ response | yes | swap, turn | yes (shared with classic) | |

**Width levels and a user layout.** The level is chosen by the terminal
width alone (100 and 150, fixed). Moving from 150 to 120 cells hides the
rail (its width, side and hidden flag stay stored) and the list/exchange
ratio is re-clamped by the minimums, never rewritten. From 120 back to 150
the same stored layout returns. Widths under 100 select the `lens-narrow`
form (its own stored tree), so a layout made at one column does not disturb
the two-column one. The layout mode and drops follow section 2: a rearrangement is
refused while the effective layout differs from the stored one.

**Fixed on purpose in the lens shell:** the tab-less shell frame, the
context line and status line rows, the width thresholds 100/150, and the
header rules' content (a user layout changes where panes are, never what a
rule says; `shell.md` L18).

---

## 10. Table columns `[assumed, user to confirm]`

Column **width** counts; column **order and visibility** are later (they
need per-table column catalogues and sort semantics; none exists today and
no width state exists either).

- **Model.** Each table declares its columns with a stable id, a **minimum**
  (a single digit column 3; text columns 6), and exactly one **flex**
  column (the one that today absorbs the remainder: URL, summary, message).
  A user width is a fixed number of cells for a non-flex column; the flex
  column takes what is left and cannot be set (dragging next to it sets the
  neighbour's width).
- **Mouse.** In the header row, the **boundary** between two columns is a
  hit target (the left column's last cell and the gap; header row only, so
  a click or drag in body rows is never a column drag and selecting rows is
  untouched). Hover draws it heavy `┃` through the header; drag resizes
  live, snaps to the column's content width within 2 cells (badge `fit`),
  stops at the minimum (`at minimum`). Double-click **fits to content**
  (the visible rows, capped at 60 cells). Sorting by clicking the header
  text keeps working; the boundary cells are not the text. Right-click the
  header: `Columns ▸ Fit to content`, `Reset column widths`.
- **Keyboard.** In the layout mode, with `layout.columns` on and a table
  focused, `layout.focus_next` also visits the column boundaries after the
  pane boundaries; `layout.step_left/right` resize that column; the reset
  actions cover columns (`layout.reset_pane` resets the pane's table).
- **Persistence.** `[layout.<tool>.<view>.columns]` `<column id> = <cells>`;
  one write on drag end or mode end. A width below the minimum is raised to
  it; an unknown column id is ignored; a table too narrow for its fixed
  columns shrinks them proportionally to their minimums (a layout never
  hides a column or the flex column's last 6 cells).
- **Copy.** `Reset column widths` toast `Column widths reset`.

Tables in scope: Proxy history, Logger, WebSockets, Ritual results,
Scanner tasks and issues, Findings, Canary lists and hits, Target tables
(services, URLs, Scope rule rows), Jobs, Oracle interactions, Extensions,
Comparer lists. The list is the PL4 pass's, per view; a table with one
column or a fixed layout is listed as `fixed` in its view's tests.

---

## 11. Persistence

### 11.1 Keys (global, `config.toml`) `[assumed, user to confirm]`

```toml
[layout.recast]              # old shape: the tool's default view, still read and written
orientation = "columns"
ratio = [55, 45]

[layout.recast.main]         # new: <tool>.<view> (PL2); the old [layout.recast] is read as this
version = 1
tree = "cols(55:request, 45:rows(60:response, 40:cast_settings))"

[layout.proxy.history.lens]  # a form suffix where the lens differs
tree = "cols(48:list, 52:rows(50:request, 50:response))"

[layout.proxy.history.columns]
id = 5
time = 12

[layout.shell]
rail_width = 17
rail_side = "left"      # or "right"
rail_hidden = false

[layout.apprentice.window]
anchor = "bottom-right"  # nearest corner
dx = 0                   # cells in from that corner
dy = 1
width = 68
height = 20
```

- **Tree grammar.** `cols(<share>:<node>, …)`, `rows(…)`, and
  `tabs(<pane>, <pane>; shown=<pane>)` for a deck; leaves are the view's
  stable **pane ids** (kebab-case, documented per view in the per-view table
  and the PL6 `CONFIG.md`). Shares are integers summing to 100 (normalised
  on load as `ratio` is today). A tree is **written only when it is not the
  view's default shape**; a default-shape layout with a changed ratio keeps
  writing the old `orientation`/`ratio` pair, so an older hexe still reads
  what it understands.
- **Per view, not per tool.** Today one `[layout.<tool>]` vector cannot hold
  a multi-view tool (Target, Oracle, Ritual). Every view restores **at
  startup and on first show**, not only the one the tool's `panes_mut`
  returned (the Services ratio restored onto Site map, `[layout.oast]`
  dropped when Oracle starts off and `[layout.ritual]` landing on the
  no-tab set are fixed by this; PL2).
- **Version.** `version` is per table; a number higher than this hexe knows
  is ignored whole with a warning (`Layout for <view> is from a newer hexe`),
  never half-applied; it is kept verbatim in the file (a newer hexe's data
  is not dropped).
- **Stale or hostile config.** Unknown pane id, duplicate id, a share that
  does not sum, a share below the minimum, an absurd length, a bad grammar,
  a tree nested deeper than 6 or with more than 12 leaves: the **whole
  tree** for that view is ignored (default shown) with one warning in
  Settings › Problems and the log, never a panic, never a half layout. A
  pane the tree **omits** (a pane added by a newer hexe) is appended to the
  first slot's deck, so nothing a user saved discards a new pane and no pane
  is ever lost. A column width below its minimum is raised; a window offset
  off screen is clamped.
- **Scope.** Layouts are **global**, one set for all projects
  `[assumed, user to confirm]`; they describe the user's screen and habits,
  not the engagement. Presentation state does not belong in a project file
  that may be committed and shared.

### 11.2 Where it is written

Through the **J5 writer** on the shared config write queue
(`WriteJob::Layout`, `write_layout`): span-level edits, comments kept,
candidate dry-run through the real loader, atomic, **off the UI thread**.
`write_layout` grows from `(tool, orientation, ratio)` to
`(tool, view, form, payload)`; a reset removes the table.

### 11.3 When

**Once per gesture**: on drag **release** (not per motion event), on mode
**end**, on drop, on reset. A burst of `layout.pane_grow` presses is
settled (the last one within 400 ms writes). Per-event writes are a bug
(section 16). Nothing is written for a gesture that changed nothing or was
cancelled.

### 11.4 The tutorial never writes the user's layout

The tutorial's layout chapter runs against the **in-memory preview layer**
of the Settings chapter (`tour.md`): its resizes and moves are applied on
screen and dropped when the chapter ends; nothing is written to
`config.toml`, nothing from the user's saved layout is shown changed, and
the example project (temporary) never writes `[layout]`.

---

## 12. The Apprentice window `[assumed, user to confirm]`

The Apprentice window is a **standing window** (the peek of the Apprentice
lens, `apprentice.md`): the one overlay that is a panel.

- **Move.** Grab the window's **title row** and drag (a grip `⠿` shows on
  hover); the window follows in the next frame; **release** drops it. It
  never leaves the screen: clamped so at least its title row, the first 20
  cells of it, and its close/hide control stay visible; the whole window is
  kept inside the screen where it fits (it is not allowed to cover the
  status line; the bottom edge stops one row above it). **Esc** cancels the
  drag.
- **Resize.** From any **edge** (the 1-cell border) or **corner** (the
  corner cell); hover draws that edge heavy; minimum 40x10, maximum the
  screen minus the chrome and the status line. Double-click on the title
  resets size and place.
- **Keyboard.** In the layout mode the window is a target (`layout.focus_next`
  includes it while open): in **Move**, the step actions move it by 2 cells
  (8 large); in **Size**, they resize the right and bottom edges (the
  `layout.pane_grow/shrink` pair does the same from outside the mode while
  the window has focus). No dragging is needed.
- **Remembered.** `[layout.apprentice.window]` anchor corner, offset and size
  (11.1); relative to the nearest corner so a terminal resize keeps it in the
  corner the user chose; clamped, never rewritten by a small terminal.
  Under 100 cells it is the **sheet** (a bottom sheet above the status line,
  up to half the rows): not movable (it spans the width); **resizable by its
  top edge** between 30 % and 70 % of the rows; the height is stored.
- **Not dimmed** when other panes are focused (unchanged), and a move or
  resize of the window never changes what is a **pending send** (fail-closed
  rules in `apprentice.md` are untouched: hiding or resizing is not
  leaving).
- A hidden window (closed) keeps its saved place.

---

## 13. Deliberately fixed, and why

| What | Why |
|---|---|
| One-row bars and strips (tab bar, context line, status line, Recast action bar / attempts strip / target bar, Proxy filter bar and header, Oracle payload bar, tip strip, Settings doc footer) | controls and status, not panes; same place in every tool |
| Settings' keymap capture panel (7 rows) | an inline editor that needs its rows; not a pane the user arranges |
| Lens width thresholds 100 and 150 | a property of the terminal; tutorial and snapshots depend on them |
| Transient overlays and the tutorial, tip and toast surfaces | `[assumed, user to confirm]` section 1 |
| Header rule content, order of switch items (`shell.md` L18) | the rule says what the pane shows; a layout changes where, not what |
| Panes cannot leave their view; no pane can be hidden or closed by layout | a layout never loses a pane |
| Minimum sizes and the 60x16 too-small floor | usability and snapshot tests |
| Rail block order, table column order and visibility | later items `[assumed, user to confirm]` |
| Single-pane views (Payloads, Options, Scope, Credentials, Off, thread, activity, cage) | nothing to arrange within; layout mode says so |

---

## 14. Per-view table (PL4 and PL5)

Pane ids are the stable ids stored in `tree`. "Resize" and "Move" read as
*what the spec means*; **turn** = `layout.split_toggle`. Every line also
gets: persistence per view (`[layout.<tool>.<view>]`), the layout mode, the
right-click menu, reset, and the mouse/keyboard parity of section 15.

### PL4: views

| Line | Panes (ids) | Resize | Move and dock | Notes |
|---|---|---|---|---|
| **Dashboard** | `tasks`, `events` | as today | swap; turn; deck | `PaneSet` path migrates unchanged |
| **Proxy › History (classic)** | `history`, `request`, `response` | history↔detail gets a **turn** (axis no longer fixed); request↔response as today | swap any pair; drop request/response to the right of history (columns) or deck them; history can be a deck member | filter bar and header: **fixed rows** (13) |
| **Proxy / Logger › lens, under 100** (`lens-narrow` form) | `list`, `peek` | a **gutter is drawn** between list and peek; peek 3 rows to rows minus list 5 | swap (peek above list); dock side by side only where both minimums fit | the peek's request/response parts become panes `peek_request`, `peek_response` of a deck-or-stack with their own ratio |
| **Proxy / Logger › lens, from 100** (`lens` form) | `list`, `request`, `response` (the exchange column's request over response) | list↔exchange as today; request/response get a **gutter** (today a hard half) and the **turn** | swap list↔exchange; swap request/response; deck them; opened exchange: request↔response, shared with classic | the width ratio is the share beside the rail (section 9) |
| **Proxy › Intercept** | `message`, `queue` | gutter drawn; the content-sized `Length` becomes a ratio with the content as default | swap, turn, deck | hooks no longer return early off History (PL1) |
| **Proxy › WebSockets** | `table`, `message` | gutter drawn (today literal 55/45) | swap, turn, deck | lens peek as above |
| **Logger (classic)** | `log`, `request`, `response` | as today + log↔detail **turn** | as Proxy history | |
| **Recast** | `request`, `response`, `cast_settings` | request↔response as today; Cast Settings under the response, **as a third column** (from 182 cells with the rail hidden or the width the code names; every width the model can fit) and as a **deck**: all get a gutter or tab drawn; the stray request↔response gutter in the three-column form is removed | Cast Settings may sit under, beside or as a tab of Response; request/response swap or turn | action bar, attempts strip, target bar: **fixed** |
| **Ritual › Positions** | `template`, `positions` | gutter recorded (cheap win; `PaneSet` already drives it), grow/shrink, turn | swap, deck | saved to the right view (PL2) |
| **Ritual › Results** | `table`, `request`, `response` | literal 50 becomes a ratio; request↔response too; the unused `Rows(50,25,25)` is dropped | swap, turn, deck | |
| **Ritual › Payloads, Options** | one pane each | n/a | n/a (`One pane in this view`) | the PL4 line's "move/dock only" is satisfied by the honest state, section 1 |
| **Target › Site map** | `tree`, `contents`, `request`, `response` | literal 40/60, 45/55, 50/50 become ratios with gutters | swap, deck (membership by the user, not by the render, with today's as default) | `map_panes` ratio becomes the stored one |
| **Target › Services** | `tree`, `details`, with the URL table: `urls`, `url_detail` | tree↔details restored (PL2); URL table/detail get a gutter; the 12-row selected-URL detail becomes a default, not a constant | swap, turn, deck | restore lands on Services, not Site map |
| **Target › Graph** | at ≥120 cells: `neighbours`, `focus`, `enrichment` (three panes replace the three internal columns); under 120 one stacked, scrollable pane (no gutters: the 80x24 form is the single pane) | gutters between the three; defaults 27/43/rest | swap, deck | the breadcrumb stays in the header rule |
| **Target › Scope, Credentials** | one pane each | n/a | n/a | |
| **Scanner** | `tasks`, `issues`, `detail` | top row↔detail + the **turn**; tasks↔issues gutter (today literal 42/58, 50/50 from 120) and boundary 1 | swap, deck | |
| **Transmuter** | `input`, `output` (as many as panels) | gutter between each pair; `PaneSet` stops being rebuilt per panel count (the tree carries them) | swap, turn, deck | persisted per **panel** count class |
| **Comparer** | `item1`, `item2`, `diff1`, `diff2` | lists row↔diffs + the **turn**; item1↔item2 and diff1↔diff2 gutters | swap (including swapping the two items' places), deck | the "unresized" default formula stays the default |
| **Findings** | `list`, `detail`, `viewer` | list↔(detail, viewer) + the **turn**; detail↔viewer gutter (today literal 55/45) | swap, deck | |
| **Tools / Jobs** | `table`, `output` | gutter recorded (cheap win); `rects_in` is used so a turn keeps the lens separator | swap, turn, deck | persisted per view |
| **Oracle › Interactions** | `table`, `detail` | as today; restores when Oracle starts off | swap, turn, deck | payload bar: **fixed** row |
| **Oracle › Payloads, Off** | one pane each | n/a | n/a | |
| **Canary** | `canaries`, `forms`, `hits`, `detail` | top row↔detail + the **turn**; `canaries` gets a gutter (default `Length(30)`, 5 rows stacked); `forms` strip height 4 to 12 | swap, deck | |
| **Extensions** | `list`, `detail` | as today | swap, turn, deck | |
| **Settings** | `sections`, `fields` | gutter drawn (default clamp(18, 24 %, 26), user range 14 to 50) | swap, deck | doc footer 3 rows and the keymap capture panel: **fixed** |
| **Apprentice lens › inbox** | `list`, `card` | list↔card gutter with a stored ratio at ≥100; list over card at <100 gets a gutter in the `lens-narrow` form | swap, turn, deck | |
| **Apprentice lens › thread, activity, cage** | one pane each | n/a | n/a | |

### PL5: chrome and standing windows

| Line | Spec |
|---|---|
| **Rail** | width 12 to 30, side left or right, hide/show saved; blocks not re-orderable (later); section 9 |
| **Lens width levels** | **fixed** thresholds 100/150; the list share inside is the user's |
| **Tab bar, context line, status line, tip strip** | **fixed** rows (section 1) |
| **Apprentice window / sheet** | movable and resizable, remembered; sheet height only (section 12) |
| **Tutorial card, callout, tour box** | not panels; **fixed** by anchor `[assumed]` |
| **Palette, project picker, help, onboarding** | not panels; centred and capped `[assumed]` |
| **Dialogs, menus, quick menus, go-to-id** | not panels; content-sized `[assumed]` |
| **Tool-owned modals** | not panels; fixed max widths `[assumed]` |

---

## 15. Mouse parity

| Gesture | Action (palette-listed) | Keyboard route |
|---|---|---|
| drag a gutter | `layout.pane_grow` / `pane_shrink`; `layout.step_*` in Size | the keys, or the mode |
| double-click a gutter | `layout.reset_split` | the mode |
| right-click a gutter | menu rows: `layout.reset_split`, `layout.split_toggle`, `layout.even`, `mode.layout` | palette |
| drag a rule to a rule | `layout.swap_next/prev`; `layout.move` + a direction | the mode |
| drag a rule to an edge | `layout.move` + a direction (dock) | the mode |
| drag a rule to the middle | `layout.deck_join` | the menu `Join deck ▸` |
| drag a tab out | `layout.deck_leave` | the key or menu |
| right-click a rule | `Layout ▸ Move…`, `Swap with ▸`, `Join deck ▸`, `Leave deck`, `Turn split`, `Reset pane`, `Reset view` | palette |
| drag a column boundary | `layout.step_*` with `layout.columns` | the mode |
| double-click a column boundary | fit to content (`layout.reset_pane` resets) | palette `Columns: fit` |
| drag the Apprentice window title or edge | `layout.move` / `layout.size` on the window target | the mode |
| `Esc` in a drag | cancels | n/a |

---

## 16. Rules and what must never happen

**Accessibility without colour** (16-colour and `color = "none"`). Every cue
is a glyph or a weight first: heavy `┃ ━` for the active gutter, `⋮ ⋯`
grip, `⠿` handle, `⇄` swap, `░` fill for the half a dock would take,
`[ + tab ]` label, `▌` before a grabbed or picked rule, `✕` for refusal, and
text in the status line for every state. Reverse video is allowed in 16
colours; nothing relies on hue.

**Performance.** Drag feedback shows in the **next frame**; motion events are
coalesced to the latest per frame; the tree is walked only for the visible
view and its depth is capped (6 levels, 12 leaves) so layout cost is tiny;
no layout work in render beyond the visible tree; rendering stays a pure
function of state (rule 4) and **records** gutters, rule handles, drop
zones, column boundaries and window edges into the hit map; persistence is
written **once** per gesture, **off the UI thread**.

**Must never happen**

- a pane shrinking below its minimum, or vanishing (a pane not shown is a
  deck tab with a visible title);
- a layout that traps focus (no shown pane focusable, or two focused
  panes: exactly one, always obvious; the focused pane is always the shown
  tab of its deck);
- losing a pane (a stale or short tree loses nothing; a hostile one is
  ignored whole);
- a config write per drag event, or a write for a cancelled or no-op gesture;
- a layout change on the UI thread's critical path: blocking I/O;
- the tutorial's layout changes written to the user's config;
- a drop that sends, discards or changes the meaning of a pane (a layout
  changes where panes are, never what a request says; raw bytes untouched);
- an `Esc` that does not leave the mode or cancel the drag;
- a narrow terminal rewriting the stored layout;
- text selection starting from a rule handle or a gutter drag (the press
  target decides, as `drag_gutter` already does).

---

## 17. Open questions for the user

Each was answered by the orchestrator's recommendation in this spec; none is
built until the user confirms.

1. **Transient overlays out of scope** `[assumed, user to confirm]`.
   Dialogs, menus, palette, help, tutorial cards, toasts are content-sized
   and anchored; only the **Apprentice window** is movable and resizable.
   *Alternative:* user-sized, movable overlays (help, palette, dialogs).
   *What would change:* remembered sizes per overlay, keyboard move for
   each, and every tutorial anchor and snapshot becomes layout-dependent;
   PL5 grows by ~6 lines and the tutorial needs a fall-back placement rule.
2. **Column width yes, order/visibility later** `[assumed, user to
   confirm]`. *Alternative:* order and visibility now. *What would change:*
   a column catalogue per table, a menu to hide/show, sort and the filter
   grammar interplay, persistence of lists, a new PL item; no change to the
   width design here.
3. **Layouts global, in `config.toml`** `[assumed, user to confirm]`.
   *Alternative:* per project (`project.toml`). *What would change:* a
   second write path and precedence (project over global), stale layouts
   travelling with a shared project, and the example project would need to
   suppress writes; the tree and grammar here do not change.
4. **Smaller assumptions made on the way** (cheap to flip): rail width
   resizable 12 to 30 and the rail dockable left or right; the 100/150
   level thresholds fixed; moves refused while the terminal has folded or
   stacked the view; `forms` for lens/narrow stored separately.

---

## 18. Engine and implementation notes for PL1 to PL3

**The shared layout tree.** One pure module (`tools/layout/`), no I/O:

```
enum Node { Split { axis, shares: Vec<u16>, children: Vec<Node> },
            Slot  { panes: Vec<PaneId>, shown: usize } }
struct ViewLayout { tree: Node, default: Node }          // default = today's
fn fit(&Node, Rect, &Mins) -> Effective                   // stack, fold, too-small
fn rects(&Effective) -> Vec<(PaneId, Rect)>               // with the deck member rects
fn gutters(&Effective) -> Vec<GutterRef { path, rect, axis }>
fn apply(&mut Node, Edit) -> Result<(), Refused>          // resize/swap/dock/join/leave/reset
fn parse(&str) / fn render(&Node) -> String               // the grammar of 11.1, bounded
```

Everything (drag, keys, mode, drops, the area note, persistence) is a
function of this tree. `Edit` is the one choke point for every gesture, so
the mouse and keyboard cannot diverge (architecture rule 3: every edit is an
`Action`; the drag handlers produce the same `Action`s the keys do).
Refusals are typed (`Refused::{NoRoom{pane,need}, SamePane, Fixed(pane),
Folded}`) and carry the copy of section 6.

**Migration with no visible change first.** (1) Build the tree and `fit`
with golden tests that reproduce every current layout: `PaneSet::rects`
(flat path, with `STACK_BELOW`, `MIN_PANE_*`, `deck::too_short`), the
`SplitPct` users (Proxy, Logger, Scanner, Findings, Canary, Comparer, Cast
Settings) and `shell/levels.rs` columns. (2) Re-express `PaneSet` as a
**thin adapter** over a `ViewLayout` (static `Split` becomes the default
tree; runtime `ratio`/`orientation` become shares and axis); the eight
`ToolView` resize hooks gain a default implementation over the tree, and
the bespoke tools delete their overrides one at a time, each behind its
unchanged snapshot. (3) Then add gutters where none exists, the turn where
it is a no-op, and the per-view persistence; only then the move half.

**Hit targets needed** (`hit.rs`): `PaneGutter{tool, boundary}` exists;
add `PaneGrab{tool, pane}` (the rule's handle, recorded **beneath**
controls with `HitMap::push_beneath_controls`), `DropZone{tool, pane,
zone}` (recorded only during a move so the idle hit map stays small),
`ColumnBoundary{tool, table, column}` (header row only),
`WindowEdge{window, edge|corner}` and `WindowGrab`. All are recorded by
render, as today; the drag state machine lives in `AppState::drag_*` next
to `drag_gutter`, gated on the **press target** (as now) so no text
selection starts, with the press snapshot for no-drift.

**Writer.** `write_layout(path, tool, view, form, payload)` over `toml_edit`
spans; reset removes the table; one queue (`WriteJob::Layout`); the load
side parses with the bounds of 11.1 through the real loader's
warning channel. Settings rows are `config::edit` rows like any other.

**The five audit bugs** (folded into PL1/PL2, each with a regression test):
1. `layout.split_toggle` is ungated (`app.rs:3287`): it writes an
   orientation no render reads; gate on "this view has a split" (section 3.2).
2. Target › Services' ratio is saved and restored onto Site map, dropped by
   arity (`tools/mod.rs:933`, `app.rs:897-912`): restore **per view** at
   startup and on first show.
3. `[layout.oast]` is dropped when Oracle starts off (`tools/oracle/mod.rs:575-596`):
   same fix.
4. `[layout.ritual]` lands on the no-tab set (`tools/ritual/mod.rs:2305`):
   same fix.
5. Recast's three-column form records the request↔response gutter that is
   not shown (`tools/recast/render.rs:248`): derive gutters from the
   effective tree so a gutter that is not drawn cannot be dragged.

**Audit notes.** (a) The audit lists Cast Settings' third column "from 182
cells", the code's `SETTINGS_COLUMN_MIN` (`tools/recast/render.rs:272`); the
brief in `CLAUDE.md` says "from 200 cells". They differ by the rail; the
number in docs is stale (PL6 should quote the code). (b) The spec uses the shipped name "Cast Settings".
(c) "Unverified" items affecting this spec: Comparer/Canary/Scope column
internals (section 10 assumes a flex column per table; PL4 must confirm per
table), and whether render-view decks or image panes are panes (taken as
internal, section 1).

**Tests (PL1 to PL3).** Golden snapshots of every default; property tests
on `fit` and `apply` (a pane is never lost, shares sum to 100, minimums hold,
`parse(render(t)) == t`, hostile strings never panic); a headless drag test
(press, motion, release through the hit map) for each gesture; persistence
tests that count writes (exactly one per gesture, zero for a cancel); a
width sweep 60 to 200 asserting the stored tree is unchanged by `fit`.

---

## 19. Mocks

Glyphs in the mocks show shapes; the real status line draws keys from the
keymap (shown here as the action label where no key is settled).

### 19.1 Resizing a gutter, 80x24 (lens, Recast; dragging request | response)

```
 Recast · #3 /api/login · https://shop.test · attempts 200 401 ──────────────
 [ Cast ]  [ Cast group ]  [ Group… ]  [ Cast Settings ]  [ + New ]
━ ▸ Request · 212 B ━━━━━━━━━━━━━━━┃48/52┃─ Response · 148 B · 41 ms ───────
 POST /api/login HTTP/1.1          ┃     ┃ HTTP/1.1 401 Unauthorized
 Host: shop.test                   ┃     ┃ Content-Type: application/json
 Content-Type: application/json    ┃     ┃
                                   ┃     ┃ {"error":"bad credentials"}
 {"user":"a","pass":"b"}           ┃     ┃
                                   ┃     ┃
                                   ┃     ┃
 ...
 Resize · request ↔ response 48/52 % · drag · double-click resets · Esc cancels
```

(the heavy `┃` and the `48/52` badge are the live feedback; at the 44-cell
minimum the badge reads `at minimum`.)

### 19.2 Resizing, 160x45 (lens Traffic, three columns; dragging list | exchange)

```
 rail 17 │ list                                  ┃ exchange
 Traffic │ Traffic · 1 284 ──────────────────────┃─ #4821 · proxy · 14:02:11 ────────
 Held    │ ▸ 4821 GET  /api/users        200 ... ┃ ─ Request · 212 B ─────────────────
 Map     │   4820 POST /api/login        401 ... ┃   GET /api/users HTTP/1.1
 …       │                                       ┃ ─ Response · 1.2 KB · 38 ms ───────
 bench   │                                       ┃   HTTP/1.1 200 OK
 1 Recast│                                       ┃
         │                                       ┃
 Resize · list ↔ exchange 52/48 % · even · Esc cancels
```

### 19.3 A move in progress with drop cues, 80x24 (Findings: grabbing `viewer`, pointer on the right quarter of `detail`)

```
 Findings · 12 ──────────────────────────────────────────────────────────────
 ─ ▸ List · 12 ──────────────────────────────────────────────────────────────
   H  Reflected XSS   /search      #3
 ─ Detail ───────────────────────────────────────────────────────────────────
  Reflected XSS in /search            ┃░░░░░░░░░░░░░░░░░░░░░░░░░░░
  Parameter q is echoed unescaped.    ┃░░░░░░░░░░░░░░░░░░░░░░░░░░░   right quarter:
                                      ┃░░░░░░░░░░░░░░░░░░░░░░░░░░░   split right (shown)
 ─ ⠿▌ Viewer ────────────────────────────────────────────────────────────────
 Move · Viewer → split right of Detail · release to drop · Esc cancels
```

(exactly one zone is highlighted at once: the heavy edge and the `░` half
it would occupy. The middle shows `[ + tab ]` when it is the target; the
rule shows `⇄` for a swap; a refused zone is drawn in `warn` with `✕` and
the status line says why.)

### 19.4 A move in progress, 160x45 (Proxy lens, grabbing `response`, pointer on the gutter)

```
 list                       ┃ exchange
 ─ Traffic · 1 284 ─────────┃─ Request · 212 B ──────────────────────────────
 ▸ 4821 GET /api/users 200  ┃  GET /api/users HTTP/1.1
   4820 POST /login    401  ┃
                            ┃ ─+──────────────────────────────────────────── ← between (heavy, `+` at the pointer)
                            ┃ ─ ⠿▌ Response · 1.2 KB · 38 ms ──────────────── (grabbed, reversed)
 Move · Response → between Request and (end) ... drop to place · Esc cancels
```

### 19.5 The layout mode's status line (Size, Move, at a limit), 80x24

```
 Layout · Size · list ↔ exchange 48/52 % · ←→ move · Tab next · Move · O turn · 0 reset · Esc done
 Layout · Size · list ↔ exchange 44/56 % · at minimum · Esc done
 Layout · Move · Response · ←→↑↓ place · J join deck · Tab next · Size · Esc done
 Layout · Move · Response · At the edge · Esc done
 Layout · One pane in this view: nothing to resize or move · Esc done
```

(the keys come from the live keymap; at 80 columns the hint gives way and
the mode, the target, the numbers and `Esc done` remain.)

### 19.6 A deck after docking, 80x24 (Recast: Cast Settings joined Response's slot)

```
 Recast · #3 /api/login · https://shop.test · attempts 200 401 ──────────────
 [ Cast ]  [ Cast group ]  [ Group… ]  [ Cast Settings ]  [ + New ]
━ ▸ Request · 212 B ━━━━━━━━━━━━━━┃─ Response · 148 B │ Cast Settings ───────
 POST /api/login HTTP/1.1         ┃ HTTP/1.1 401 Unauthorized
 Host: shop.test                  ┃ Content-Type: application/json
 ...                              ┃ {"error":"bad credentials"}
```

At 160x45 with the room for it the user can pull the tab out again into a
column or under the response (`layout.deck_leave`).

### 19.7 The right-click menu on a rule, 80x24

```
 ─ Response · 148 B ─────────
        ┌ Layout ────────────┐
        │ Move…              │
        │ Swap with        ▸ │
        │ Join deck        ▸ │
        │ Leave deck         │
        │ Turn split         │
        │ Reset pane         │
        │ Reset view         │
        └────────────────────┘
```

---

## Tutorial checklist

- Main tutorial:  chapter 8 (a new chapter after Settings, kept optional like Navigation): **Layout** · Look: panes can be pulled and moved; Press `{mode.layout}` (the Mode menu) · Do: drag the gutter between Request and Response (anchor: the Recast `PaneGutter` hit target) and see the badge; Do: grab Response by its rule and drop it left of Request (anchor: the `PaneGrab` and a `DropZone`), then Press `{layout.reset_view}` · completes when: the action runs / the state check `layout_changed` and then `layout_reset` (fixed named checks, never free code); runs in the in-memory preview layer, nothing is written to the user's config
- First visit:    Recast and Proxy lenses: this pane has a rule you can grab · the line between panes can be pulled · `{mode.layout}` arranges by keys
- Live tip:       after the user presses `{layout.pane_grow}` five times in a row, or drags a gutter by hand for the first time → "Double-click the line to reset it, or `{mode.layout}` to move panes by keys." (harmless, at most three showings)
- Practice:       "Make Response the left pane of Recast" · hint: grab its title and drop it on the left edge of Request · done when: the state check `recast_response_left`
- Last card/help: `mode.layout` — arrange, resize and move panes by keys; `layout.reset_view` — put this view back (never a hard-coded key)
- Data and test:  the steps are in the tutorial data and the tutorial test passes (PL6 builds the steps and the headless run plays every one; anchors `PaneGutter`, `PaneGrab`, `DropZone` are recorded by render)
