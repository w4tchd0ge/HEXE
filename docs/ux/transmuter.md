# Transmuter spec (G2, G2-UI)

*Older keymap names `[decoder]` / `decoder.*` (from before the witch-theme
renames) still load as aliases, see `KEYBINDINGS.md`.*

Owner: ux-engineer. Status: **built; reviewed at `26e31d5` (§8), changes
requested.** Follows
`interaction.md` (keys, mouse, menus) and `shell.md` (panes, status bar,
empty states); this file records the Transmuter's own layout and deviations.
Domain model: the Transmuter, stacked panels with *Decode as*, *Encode as*,
*Hash* and *Smart decode* per panel. Code: `crates/hexe-tui/src/tools/transmuter/`.

## 1. Layout

This is the **`panels` view**. The tab's second view, `recipe` (an ordered,
saved recipe with per-step results; TX-T8), is specified in
`transmuter-recipe.md`; the view switch is the lens context line or the
classic sub-tab strip.

```
┏━ ▸ Input · 8 B ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┓
┃  Text  Hex   Decode as ▾  Encode as ▾  Hash with ▾  Smart decode             ┃
┃aGVsbG8=                                                                      ┃
┗━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┛
┌ Output 1 · Base64 decode · 5 B ──────────────────────────────────────── ✕ ─┐
│  Text  Hex   Decode as ▾  Encode as ▾  Hash with ▾  Smart decode             │
│hello                                                                         │
└──────────────────────────────────────────────────────────────────────────────┘
```

- A column of **panels**, input first; each is a pane (Tab order, click
  focus, wheel scrolls the hovered one). Panel `i + 1` exists exactly when
  panel `i` has a transform; the last panel never has one.
- Title: `Input` or `Output n`, the transform that made it, its size, and
  its state (`working…`, `✗ <transform>` on failure, `JWT` in the JWT
  view). Outputs carry a `✕` at the right of the title: it removes the
  transform that made the panel and every panel below (fires on release,
  `interaction.md` §6; no confirmation, nothing typed is lost: the input
  and the panels above stay).
- Bar (one row; chip labels start one cell in, in the body text's
  column, the body being padded one cell off the border): view chips `Text` `Hex`
  (`JWT` only when the panel holds a JWT; the current one in the
  selection style), a gap, then the pickers and *Smart decode*. When the
  long labels do not fit they shorten (`Decode ▾` … `Smart`); then the
  rightmost go first.
- Body: the built-in editor (`editor.md`) in a plain mode: no HTTP
  parsing or highlighting, non-UTF-8 as `\xNN`, soft wrap on, no line
  numbers. *Text* is editable; *Hex* is the editor's read-only hex view
  of every byte; *JWT* is a read-only text of header, payload, time
  claims (`exp … · expired`, `nbf … · not valid yet`), signature (hex,
  `not verified`) and notes (`!` for findings such as `alg none`).
- Panels share the height evenly, at least 6 rows each (border, bar,
  3 text rows). When they do not fit, the stack shows a window around the
  focused panel with `▲ n more above` / `▼ n more below` rows (buttons that
  focus the next hidden panel). **Decided (§8):** a row is reserved only
  when it has something to say; the row a missing `▲`/`▼` would take goes
  to the panels (built so after the QA round; a window at either end can
  then fit one more panel). At 80×24 three panels fit, at 60×16 two.
  Below 60×16 the shell's "terminal too small" notice applies.
- At most 10 panels; Apply on the last says
  `Transmuter holds 10 panels · remove a transform`.

## 2. Behaviour

- **Apply** (picker row, palette `Transmuter: Apply <transform>`): sets the
  focused panel's transform, replaces the panels below with one new
  output, and focuses it so the next picker chains. The
  same transform again just focuses the panel below.
- **Edit** any panel (typing, paste, cut, undo): every panel below is
  recomputed from it. Upstream wins: a hand edit in an output is replaced
  when something above it changes.
- **Smart decode**: guesses a chain (URL, HTML, Unicode, hex, base64,
  gzip; core `smart_decode`) and rebuilds the panels below with it,
  focusing the last. `Smart decode · n steps` (Success);
  `Nothing to decode · no known encoding` (Info). A JWT stops the guess:
  the panel switches to the JWT view, `Looks like a JWT · showing the JWT
  view`.
- **Failure**: the panel a failing step makes is empty with
  `This transform failed` (bold `danger`), the reason (`Hex decode:
  invalid hex digit 0x67 at byte 2`) and `Pick another one in the panel
  above`; panels below say `Waiting for the step above`.
- **Send to Transmuter** (`Alt+Shift+D`, palette, every editor's menu):
  the selection, or the whole message, replaces the input and runs
  through the existing chain (so a recipe can be reused on new input).
  It never switches tools: `Sent 23 B to Transmuter · <key> goes there`,
  where `<key>` is the live `tab.select.7` binding; with none (the
  default since 2026-11-08) the toast is `Sent 23 B to Transmuter`.
  **Decided (§8):** replacing the input is one undo step in the Input
  (`Ctrl+Z` brings back what was there); the go-to key in the toast is
  derived from Transmuter's tab position, not hard-coded; sent from a
  Transmuter panel, the toast is `Sent 5 B to the input` (no go-to key, you
  are there).
  With no editor focused: `Nothing to send · select text in a message`.

## 3. Off the UI thread (G2-UI)

A recompute runs from one panel down. Jobs whose buffers all stay within
16 KiB and that decompress nothing run at once on the UI thread (a
keystroke updates every panel in the same frame). Anything bigger is
debounced (120 ms) and runs on the engine's blocking pool; the reply is
an engine notice tagged with its request id. One job is in flight at a
time; edits meanwhile wait. When the reply lands it is dropped if a
change at or above its start happened since, applied down to the
changed panel if the change was further down, and the waiting job is
sent. Waiting panels keep their old bytes and say `working…` in the
title (`Working on 10.0 MiB` if they are empty). A 10 MiB input never
blocks typing or drawing (tested on the real engine).

Caps (QA G2): smart decode only runs inline when its guess needs no
gunzip (base64 of a gzip bomb is a few KiB), and no step may produce more
than 64 MiB (the decompression cap): a step that would is refused before
it allocates and fails with `<transform>: output exceeds 67108864 bytes`
(§8.3 F1: should read `64 MiB`),
so ten panels hold at most ~640 MiB however the chain is built.

## 4. Empty and state text

Drawn centred over an empty editor (headline bold, then `text_muted`):

| Panel | Headline | Lines |
|---|---|---|
| Input, empty | Nothing to decode yet | Type or paste text here / {transmuter.send_to} sends a selection from any message |
| Output, failed | This transform failed (`danger`) | the reason / Pick another one in the panel above |
| Output, upstream failed | Waiting for the step above | A transform further up failed |
| Output, working, empty | Working on {size of the panel above} | |
| Output, empty result | Empty result | The transform produced no bytes |

## 5. Status bar

`Transmuter › Input` / `Transmuter › Output n`. Hints (give-way rule of
`shell.md` §4 unchanged):

| State | Hints |
|---|---|
| panel with bytes | `M-S smart` · `M-D decode` · `M-E encode` · `M-H hash` |
| selection | `M-Up expand` · `M-S smart` · `M-D decode` · `M-E encode` |
| panel holds a JWT | `M-T view` · `M-D decode` · `M-E encode` · `M-H hash` |
| empty panel | none |

Toasts: `Hex view is read-only · Alt+T shows text`, `The JWT view is
read-only`, `No JWT in this panel`, `No transform to remove`,
`Transmuter cleared`, `Transmuter job failed · see the panel` (Error).

## 6. Keys, palette, menus

`[transmuter]` (chain `global > transmuter > editor`): `Alt+D` Decode as,
`Alt+E` Encode as, `Alt+H` Hash with, `Alt+S` Smart decode, `Alt+T`
switch view. Global: `Alt+Shift+D` Send to Transmuter. Pickers open as menus
anchored under their button (first row highlighted, a letter jumps or
runs; the current transform is ticked), rows grouped by family. Every
transform is a palette action `transmuter.apply.<id>`; *Show panel as
text / hex / JWT*, *Remove transform* and *Clear Transmuter* are palette and
menu only. The panel menu: Decode as ▸, Encode as ▸, Hash with ▸, Smart
decode · View ▸ (ticked, JWT disabled `no JWT here`), Remove transform
(`no transform`), Send to the input (`this is the input`) · Cut, Copy, Paste, Select all · Line wrap, Clear
Transmuter.

## 7. Open questions (answered in §8.1)

1. `editor.md` §7 plans `M-D` for a future "decompressed view" of encoded
   HTTP bodies. If that lands in `[editor]` it would shadow Transmuter's
   `Alt+D` (editor is innermost). Proposal: bind it in the tool contexts
   that show HTTP bodies, not in `[editor]`.
2. Hex view is read-only (the editor's hex view is). Hex
   editing could be added by a later editor item.
3. Panels share height evenly; a focused-panel-grows layout may read
   better at 80×24 with three panels.
4. Conventional *Encode as / Decode as* menus include octal, binary and ASCII hex;
   the core catalog does not (G2+).

## 8. Review at `26e31d5`: UX CHANGES REQUESTED [G2]

Checked: the eight snapshots (80×24, 60×16, 100×30), the layout and bar
code, the job model, the keymap, and the mouse tests (picker by
press-drag-release, view chips, Smart, `✕`, `▲` rows, right-click). No
pty run (code is being reviewed concurrently; snapshots cover the
states). The tab is clear about what it is and what to do next, every
action has a key, a click and a palette row, and it degrades well from
200×60 to 60×16. Two things must change before sign-off.

### 8.1 Answers to the open questions

1. **Panel height: share evenly. Do not grow the focused panel.** A
   focus-grows stack moves every bar and `✕` when focus changes, and a
   click focuses, so the target moves under the pointer between press
   and release (`interaction.md` §6 fires on release). Even rows also
   read as the Transmuter stack. Remainder rows go to the lower panels as built.
   Revisit only if users ask for a zoom, and then as an explicit toggle
   (a `Maximise panel` palette row), not as a side effect of focus.
2. **Hex view read-only: accepted for G2.** The toast
   (`Hex view is read-only · Alt+T shows text`) teaches the way back.
   Hex editing belongs to the editor (one model for every hex view);
   record it as a later editor item, not a Transmuter one.
3. **Upstream overwrites hand edits in outputs: accepted** (an edited
   output is the input of the panels below it, never of the
   panels above). Typed work in the **Input** is a different matter: it
   is the only panel that holds something the user made, so whatever
   replaces it wholesale (Send to Transmuter) must be undoable (request 1).
4. **`M-D` in `[editor]`: agreed with the proposal.** The future
   decompressed view binds `Alt+D` in the tool contexts that show HTTP
   bodies (`proxy`, `history`, `recast`, `ritual`, `sitemap`, …),
   never in `[editor]`, so it can never shadow Transmuter's picker.
   Recorded in `editor.md` §7.
5. **Send to Transmuter does not switch tools.** Same rule as Send to
   Recast and Send to Ritual in hexe (`interaction.md`, alternates
   table): sending is cheap and repeatable, so it must not yank the user
   out of the message they are reading; the toast names the key that
   goes there. (A tab highlight is the nearest thing to switching;
   a tool-level "new content" mark on the tab bar is a shell concern for
   all send targets, not a Transmuter one, and is not requested here.)
6. **Octal / binary / ASCII hex (§7.4):** G2+, as proposed.

### 8.2 Requests

1. **Fix now. Send to Transmuter must be undoable in the Input.** As built
   `receive` calls `set_bytes` → `Editor::set_message`, which clears the
   undo history, so a stray `Alt+Shift+D` from Recast wipes typed input
   for good. This matters more because every other global `Alt+Shift+`
   letter (`I`, `H`, `C`, `R`) *goes to* a tool and changes nothing, so a
   user guessing "Alt+Shift+D goes to Transmuter" will hit it. Make the
   replacement one undoable edit of the Input (replace-all through the
   editor's edit path), so `Ctrl+Z` in the Input restores the old bytes
   and recomputes the chain. Regression test: type, send from Recast,
   go to Transmuter, `Ctrl+Z`, input and outputs are back. (An empty Input
   needs no undo step.)
2. **Fix now. No blank row at the bottom of a scrolled stack.**
   `layout` reserves both the `▲` and `▼` rows whenever the stack
   scrolls, so at 60×16 with the last panel focused
   (`transmuter_chain_60x16`, `transmuter_scrolled_60x16`) a dead row sits
   above the status bar and reads as a rendering bug. Reserve a row only
   for an arrow that is drawn and give the spare row to the panels
   (re-run `window` with the height that is really left). Update both
   snapshots.
3. **Fold. Go-to key in the Send toast is hard-coded** as
   `{tab.select.7}` in `transmuter/mod.rs`; derive it from
   `ToolId::Transmuter.index() + 1` so a tab-order change cannot make the
   toast lie.
4. **Fold. Sending from a Transmuter panel** (focused_editor is a Transmuter
   panel) says `Sent 5 B to the input`, without `· Alt+7 goes there`.
   Add `Send to the input` to the panel menu between Remove transform and
   Cut, enabled on outputs, disabled `this is the input` on the Input, so
   the keyboard path has a mouse twin.
5. **Fold. Text and bar share a left edge.** The bar is indented one cell
   and each chip pads its label, so chip text starts at column 2 while
   the body text sits flush at column 0, touching the border
   (`│hello`). Drop the bar's one-cell indent and give the body a
   one-cell left pad: chip labels and text then both start at column 1
   inside the border (`│ Text  Hex …` / `│ hello`). Mouse hit-testing of
   the body shifts with it.
6. **Fold. An empty Input's title says `Input · 0 B`.** Drop the size
   when it is 0 (the centred empty state already says it); keep it on
   outputs, where `0 B` is a result.
7. **Fold. `Clear Transmuter` gives no feedback** and cannot be undone.
   It is menu/palette only, so no dialog; show
   `Transmuter cleared` (Info) so a palette slip is at least visible.

**UX CHANGES REQUESTED [G2]**: 1 and 2 before the box is ticked; 3–7
fold into the next Transmuter item (G2+).

### 8.3 Re-check of 5d38a0f (main 5d1c572)

All seven 8.2 requests landed and are covered by tests or snapshots:

1. Send to Transmuter replaces a non-empty Input as one editor edit;
   `send_to_transmuter_is_undoable_in_the_input` sends from Recast, undoes,
   and sees the input and the recomputed chain. An empty Input gets no step.
2. `window` sizes for one arrow at either end and two only in the middle;
   `layout` reserves a row per drawn arrow. `transmuter_chain_60x16` and
   `transmuter_scrolled_60x16` end on the panel border with no blank row above
   the status bar, and `▼ n more below` still shows mid-stack.
3. The go-to key is `{tab.select.N}` with N from `ToolId::Transmuter.index() + 1`.
4. A send from a panel toasts `Sent N B to the input` (no go-to hint). The panel
   menu has `Send to the input` between Remove transform and Cut, disabled
   `this is the input` on the Input (`transmuter_panel_menu_80x24`).
5. Chip labels and body text both start at column 1 inside the border
   (`│ Text  Hex …` / `│ aGVsbG8=`) in every Transmuter snapshot and in
   `tool_transmuter_80x24`.
6. An empty Input's title is `▸ Input`. An empty output keeps `· 0 B`.
7. `Transmuter cleared` (Info).

New caps (QA): a step over 64 MiB fails before allocating and the panel shows
the usual failed state: bold `This transform failed`, then
`Hex encode: output exceeds 67108864 bytes`, then
`Pick another one in the panel above`. It fits at 60 columns and
follows the failure grammar. Two fold items (next Transmuter item):

- F1. Say the limit as a size: `output exceeds 64 MiB`. Elsewhere, Transmuter
  sizes use `size_label`, and an eight-digit byte count is hard to read at a
  glance. Map `OutputTooLarge` in the TUI, or format it in core.
- F2. For `OutputTooLarge` the third line should be
  `Remove a step or shorten the input`, because picking another transform
  rarely helps when the input itself is the problem.

**UX SIGN-OFF [G2]**, with F1 and F2 folded into the next Transmuter item.


## Find and replace [PT042-A P6, built]

The user (2026-12-22): "transmuter input field should have find + match &
replace". Every panel that holds bytes has the message role's bottom bar
(`message-views.md` §3, `ui/roles/message/find.rs`: the same modes, keys,
node and code), and so have Input and Output of the recipe view. Panels
shown as text and the recipe's Input are edited, so they have the replace
row; Output, hex and JWT have find only (`Read-only message · find only`).
A replace is an edit like a typed one: the chain below the panel, or the
bake, runs again, and one undo takes it back. An empty panel has no bar.
The presses of the panels view name their panel (`find::Side::Panel`).
Tutorial checklist: none (the bar teaches itself in Recast and Traffic).

## Tree schema [ST5, built]

The panels view's semantic tree (`docs/arch/semantic-tree.md`, D13, WP-T5;
builder `crates/hexe-tui/src/tools/transmuter/tree.rs`, pinned by the
`tree__transmuter__panels-*` snapshots in `tools/transmuter/snapshots/` and
the captures `docs/design/captures/tree__transmuter__<state>.txt`). Ported as
the lens is (user, 2026-12-17). Keys after `#`, actions in `{}`;
`agent=read` marks the only agent-exposed actions (a panel's view chips: they
change how bytes are shown, never the bytes). Size-independent: a bar button
that does not fit is `hidden`, panels outside the stack's window are
`above`/`below` buttons, never removed nodes.

```text
Window "HEXE"                                                     #root
└─ Place(transmuter) "Transmuter" = "panels" ctx=transmuter       #transmuter
   ├─ MultilineTextInput "Input" = "12 B" [focused?] ctx=editor   #input
   │  │   (Document [read-only] in a hex/JWT view; [busy] while working,
   │  │    [invalid] — «why» when the transform failed)
   │  └─ Toolbar "Panel actions"                                  #bar
   │     ├─ Button "Text" | "Hex" | "JWT" [selected: the view; hidden: no room]
   │     │    {mouse.transmuter_panel (agent=read)}               #text, #hex, #jwt
   │     └─ Button "Decode as" | "Encode as" | "Hash with" | "Smart decode"
   │          {mouse.transmuter_panel}                            #decode, #encode, #hash, #smart
   ├─ MultilineTextInput "Output N" = "Base64 decode · 7 B" …      #output-N
   │  ├─ Toolbar "Panel actions" (as above)                       #bar
   │  └─ Button "Remove transform" {mouse.transmuter_panel}       #remove
   ├─ Button "More above" = "1 more above" {mouse.transmuter_panel}  #above
   └─ Button "More below" = "2 more below" {mouse.transmuter_panel}  #below
```

Chain: the focused panel's `editor`, then `transmuter`. Every click target
the panels draw (pane, chip, ✕, ▲/▼ rows) is placed as its node with the
press it always had, so mouse behaviour is unchanged. The recipe view's
schema is in `transmuter-recipe.md` "Tree schema".
