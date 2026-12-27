# Interaction spec: keys, chords, mouse, focus

Owner: ux-engineer. Status: A3 signed off (focus chain `a6d9fc3`, titles and
alternates `d82fb6b`). §8 amended in the E1–E3 sign-off review at
`3a7a646`; E1–E3 signed off at `bd98f8d` (§10). §3 amended at the
Ritual sign-off (Start attack row, the `Alt+←/→` rule). Applies to
every tab built after A3. Per-tab specs (`docs/ux/<tab>.md`) refer to this
file and only record deviations.

## 1. Vocabulary

| Term | Meaning |
|---|---|
| **Tool** | A top-level tab: Target, Proxy, Recast, … |
| **Tab** | A sub-tab inside a tool, e.g. Recast tab 3, Ritual attack 2. |
| **Pane** | A focusable bordered region inside a tool (request editor, history list, …). |
| **Action** | A palette entry. Every user-visible capability is an `Action`. |
| **Context** | Where keys are looked up. Derived from the focus path (§4). |

Use these words consistently in titles, status hints and docs. Do not say
"panel", "view" or "window" for a pane.

## 2. Action titles and categories

Palette rows render as `Category: Title` followed by the right-aligned
binding, e.g. `Recast: Cast request          Ctrl+Space`. The help overlay
groups rows by category and shows only the title.

Rules:
- **Verb first, sentence case, no trailing period.** `Send to Recast`,
  `Open command palette`, `Toggle intercept`.
- **Conventional terms verbatim** where the field has one: *Forward*, *Drop*, *Intercept*,
  *Send to Recast/Ritual*, *Scope*, *Site map*, *Issue*, *Attack*.
- **Self-explanatory in isolation.** Titles also show up in status toasts
  with no category next to them, so `Forward` alone is not enough:
  `Forward intercepted message`.
- **No slashes for "or"** unless both halves really are the same action
  (`Search or filter` is fine; `Up / scroll up` becomes `Move up`).
- Top-level tool switches use the tool name once A4 has it:
  `Go to Proxy`, not `Select tab 3` (the `(tool N)` suffix went with
  the classic shell, QA-2767).
- Categories are the tool that *owns the behavior*. Cross-tool sends
  (`Send to Recast`, `Send to Ritual`, `Send to Scry`, …) go into
  one **Message** category, because they are invoked from any message view.
- The `Input`, `Mouse` and `Terminal` categories never appear in the palette
  or help. Pure navigation primitives (`Move up/down`, `Page up/down`,
  `Confirm`, `Cancel`) appear in help but are ranked last in the palette;
  running them from the palette does nothing useful, because the palette
  holds focus.

Titles for the A3 action set (implemented in `d82fb6b`; the A3 column is the
before state):

| id | A3 title | Title | Category |
|---|---|---|---|
| `app.palette` | Command palette | Open command palette | App |
| `app.help` | Keybinding help | Show keyboard shortcuts | App |
| `app.quit` | Quit | Quit hexe | App |
| `tab.next` / `tab.prev` | Next tab / Previous tab | Next tool / Previous tool | Navigation |
| `tab.select.N` | Select tab N | Go to tool N (A4: `Go to <Name>`; no default key since 2026-11-08) | Navigation |
| `nav.up` / `nav.down` | Up / scroll up, … | Move up / Move down | Navigation |
| `nav.context_menu` | Context menu | Open context menu | Navigation |
| `nav.search` | Search / filter | Search or filter | Navigation |
| `recast.history_next/prev` | Next/Previous in history | Next/Previous request in history | Recast |
| `recast.tab_next/prev` | Next/Previous Recast tab | (keep) | Recast |
| `recast.switch_to` | Switch to Recast | Go to Recast | Navigation |
| `recast.send_to` | Send to Recast | (keep) | Message |
| `ritual.send_to` | Send to Ritual | Send to Ritual (selection becomes a payload position) | Message |
| `proxy.forward` / `proxy.drop` | Forward / Drop | Forward intercepted message / Drop intercepted message | Proxy |
| `proxy.intercept_toggle` | Toggle intercept | (keep; status bar shows `Intercept on/off`) | Proxy |
| `editor.external` | Open in external editor | (keep) | Editor |

## 3. Keybinding conventions

1. **Convention parity first** (§9 of the build prompt), then terminal reality:
   each binding that a legacy terminal cannot deliver ships a deliverable
   **alternate** in the default keymap.
2. **Bare printable keys are bound only in non-text contexts** (`list`, and
   pane-kind contexts such as `history` that only sit outside a list), plus
   the global `?`. Never bind a bare letter globally or in a tool context
   (`[proxy]`), because a tool can gain another list later (B7 review).
3. **`alt+<key>` is the alternate namespace.** Ctrl-punctuation chords map to
   the same punctuation with `alt` (`ctrl+.` becomes `alt+.`). Exceptions are
   listed in the alternates table.
4. **Layout-independent alternates for navigation pairs.** Next/previous pairs
   also get an arrow-key alternate, because shifted punctuation differs by
   layout (on a German layout `shift+.` produces `:`, so `alt+>` cannot be
   typed the US way).
5. **Destructive or irreversible actions are never on a single bare key**
   unless that key only opens a confirmation dialog (history `Del`, B7), and
   `Quit` asks for confirmation when anything is held: intercepted messages,
   a running attack or scan, an unsaved project.
6. **`ctrl+c` is copy** (QA-2). With nothing selected it shows the status
   toast `Nothing selected · Ctrl+Q quits`, so habitual ctrl+c is never a
   dead key.
7. **Overlays trap focus.** Palette, help, menus and dialogs bind
   `tab`/`shift+tab` to move within the overlay (or bind nothing). Keys must
   not reach the panes underneath.
8. **Scope-changing keys are undoable (G1 review).** A bare key may change
   policy state that tools obey (Target `a` add to scope, `e` exclude)
   only if (a) it sends nothing, (b) its toast names what changed and the
   undo key (`In scope · shop.test/api · u undoes`), (c) `Undo scope
   change` reverses it, and (d) the change that flips the meaning of the
   whole scope (the first enabled include rule) asks once in a
   non-destructive dialog. Removing rules stays behind a destructive
   confirm (rule 5).

### Default alternates (policy table)

| Action | Primary (kitty protocol) | Legacy-safe alternate(s) | Why |
|---|---|---|---|
| Open command palette | `Ctrl+Shift+P` | `Ctrl+P` | Legacy terminals drop the shift. Windows Terminal takes Ctrl+Shift+P for itself. |
| Next / previous tool | `Ctrl+.` / `Ctrl+,` | `Alt+.` / `Alt+,`, `Ctrl+PgDn` / `Ctrl+PgUp` | Ctrl+punctuation needs kitty. Many terminal emulators take Ctrl+PgUp/PgDn for their own tabs. |
| Next / previous Recast tab | `Ctrl+.` / `Ctrl+,` | `Alt+.` / `Alt+,` | Same as above. Shadows the tool switch inside Recast; this is intended (convention parity). |
| Next / previous request in history | `Ctrl+Shift+.` / `Ctrl+Shift+,` | `Alt+Shift+.` / `Alt+Shift+,`, **`Alt+→` / `Alt+←`** | The arrow pair works on every layout and reads like browser back/forward. |
| Cast request | `Ctrl+Space` | `F5` | macOS and Linux IMEs (ibus, fcitx) often take Ctrl+Space for input-source switching. |
| Send to Ritual | `Ctrl+I` | `Alt+I` | Without kitty, Ctrl+I is the same byte as Tab, so it moves focus instead. |
| Go to Recast | `Ctrl+Shift+R` | `Alt+Shift+R`, `Alt+<n>` | Without kitty it arrives as Ctrl+R (Send to Recast). The resulting toast must say `Sent to Recast #n · Alt+Shift+R shows it` (≤ 44 cells, `shell.md` §5). |
| Open context menu | `Shift+F10`, `Menu` | **`Alt+M`** | VTE terminals (GNOME Terminal, Tilix, Terminator) open their own menu on Shift+F10. Most laptops have no Menu key. Crossterm reports Menu only under kitty. |
| Show keyboard shortcuts | `?` | `F1` | GNOME Terminal takes F1, so `?` stays primary. |
| Quit hexe | `Ctrl+Q` | (palette) | Raw mode clears IXON, so Ctrl+Q always arrives. No bare `q`. |
| Close Recast tab | `Ctrl+W` | `Alt+W` | IDE terminals (VS Code) and some Windows Terminal setups take Ctrl+W. Undo with Reopen closed tab, `Alt+Shift+T` (`recast.md` §6). |
| Go to Proxy intercept / HTTP history | `Alt+Shift+I` / `Alt+Shift+H` | (both legacy-safe) | Global, so the intercept toast can name a key from any tool (`intercept.md` §2). |
| Copy new Oracle payload / Insert Oracle payload | `Alt+C` (global / `[editor]`) | (legacy-safe) | `Ctrl+Shift+C` is the terminal's own copy and never arrives; it stays unbound. In a read-only editor insert falls through to copy (`oracle.md` §7–8). |
| Go to Oracle | `Alt+Shift+C` | (legacy-safe) | Global, so the hit toast can name a key from any tool. |
| Create finding from this | `Alt+F` | (legacy-safe; no kitty primary) | `Ctrl+Shift+F` arrives as `Ctrl+F` (Forward) without kitty and would send a held request, so it is deliberately unbound (`findings.md` §8). |
| Send to Transmuter | `Alt+Shift+D` | (legacy-safe) | The one global `Alt+Shift+` letter that *sends* rather than goes; there is no conventional default. It never switches tools (toast `Sent 23 B to Transmuter`, plus `· <key> goes there` when `tab.select.7` is bound; no default key since 2026-11-08) and replacing Transmuter's input is one undo step, so a user expecting "go to Transmuter" loses nothing (`transmuter.md` §8). |
| Start attack (Ritual) | `Ctrl+Enter` | `F4` | Without kitty Ctrl+Enter arrives as Enter, a line break in the template. **Not `F5`**: F5 is Recast's Cast request, and a Recast habit must never start an attack. The Start chords never answer the questions Start asks (replace results, out of scope), so `F4 F4` sends nothing (`ritual.md` §9). |
| Pause / resume, Cancel attack (Ritual) | `Alt+P`, `Alt+K` | (legacy-safe) | No confirmation: pause is reversible and Cancel keeps every result. `Esc` never cancels an attack. |

**`Alt+←` / `Alt+→` step through the tool's main sequence** (Ritual
sign-off): Recast send history, Oracle request / response,
Ritual views (Positions, Payloads, Options, Results). A chain never
gives the pair two meanings; a tool that gains a second sequence picks
another pair. Editors leave `Alt+←/→` unbound for this reason.

Legacy-safe primaries with no alternate needed (B3-UI/D-UI review):
`Ctrl+T` toggle intercept, `Ctrl+Space` / `Ctrl+D` forward / drop
(Forward is bound in `[proxy]` since 2026-12-21, the chord that casts in
Recast; Drop is global and outside Proxy › Intercept only toasts where to
go), `Ctrl+N` new
Recast tab, `F2` rename tab, `Ctrl+L` edit Recast target.
**Ctrl+F is Find everywhere** (user decision 2026-12-21; it was Forward):
it opens the search of whatever has the focus, a message's bottom bar
(`message-views.md` §3) or a list's filter; `/` still filters in non-text
panes. `Alt+F`
is Create finding from this (V2/V3 review, `findings.md` §8).
**No default may be a kitty-only chord whose legacy collapse is
consequential** (`Ctrl+Shift+<letter>` → `Ctrl+<letter>`, `Ctrl+Enter` →
`Enter`, `Ctrl+I` → `Tab`): it must not land on Forward, Drop, Forward
all, Cast request, Start attack or a delete. A keymap test enforces this
(`findings.md` §8 decision 1); `Ctrl+Shift+F` is therefore unbound. `F5` in `[oracle]` is Poll now
(K5). **Never bind `Alt+Shift+O`** (or `Alt+[`): legacy terminals send
`ESC O` / `ESC [`, the SS3 and CSI prefixes, and the parser waits for
more bytes. **Never bind `Alt+]`** either: an OSC 11 reply that misses the
startup probe's cap arrives as `ESC ]` and reads as `Alt+]` (`theme.md`
§2).

macOS note (shown in help when `TERM_PROGRAM` is `Apple_Terminal` or
`iTerm.app`): every `Alt+` binding needs "Use Option as Meta key". Without it,
Option+key types a symbol.

## 4. Contexts are a focus path, not a single value

Focus is a path, for example `global > recast > editor` or
`global > proxy > list`. Lookup runs from the innermost context outward and
ends at `global`. The text-entry rule (an unmodified typing key never falls
through) applies when the **innermost** context is text entry. That rule
blocks only typing keys, so `Ctrl+Space` still reaches `[recast]` from the
request editor, while `?` and `j` stay text.

- Text entry is a property of the focused widget. The text-entry contexts
  are `[editor]`, `[palette]` and `[text_input]`. Use `[text_input]` for every
  single-line field: search and filter fields opened with `/` in a list,
  settings inputs, payload fields. Example chain:
  `global > proxy > history > list > text_input`.
- Chains are written outermost first in the UI (`global > recast > editor`)
  and innermost first in code (`[Editor, Recast]`). Every chain the UI can
  produce must appear in `keymap::KNOWN_CHAINS`, which drives the startup
  conflict and shadow check. A new pane type adds its chain there.
- `alt+←`/`alt+→` reach `[recast]` from the request editor (history
  navigation). So word-wise caret motion in the built-in editor uses
  `ctrl+←`/`ctrl+→`, never `alt`.
- Help and palette show bindings for the **current path**. A shadowed global
  binding is listed as `Ctrl+. (in Recast: next Recast tab)`.

## 5. Chord display

The canonical form (`ctrl+>`, `alt+shift+r`) is a storage and round-trip
format. It is shown **only** in `keymap.toml`, conflict messages and the
keymap editor's raw field. Every other place uses a separate **display label**.

**Full label** (palette, help, menus, Settings):
- Modifier order and names: `Ctrl+Alt+Shift+Super+Key`, title case.
- Letters uppercase, with shift written out: `Ctrl+R`, `Ctrl+Shift+R`.
- Named keys: `Space Enter Esc Tab Shift+Tab Backspace Del Ins ↑ ↓ ← →
  Home End PgUp PgDn Menu F1…F24`. `backtab` is displayed as `Shift+Tab`.
- **Shifted punctuation is shown as the physical US chord**:
  `ctrl+>` → `Ctrl+Shift+.`, `alt+<` → `Alt+Shift+,`, `?` → `?` (a bare
  printable key keeps its character). This matches common tooling documentation and
  §9 of the build prompt. A `[ui] key_labels = "physical" | "produced"`
  setting switches to the produced character (`Ctrl+>`) for non-US layouts.
  The default is `physical`.
- `+` as a key is shown as `Plus` (`Ctrl+Plus`).

**Compact label** (status bar, narrow widths; ASCII, nano-style):
`^R`, `^Sh-.`, `M-.`, `M-Sh-R`, `Sh-F10`, `F5`, `^Space`. Caret means Ctrl
and `M-` means Alt. Users of nano and readline already know this notation, and
it needs no font support. Do not use ⌃ or ⇧: their width and font coverage
vary across terminals.

**Which binding is shown first.** Each chord carries a "needs enhanced
keyboard" predicate:
- ctrl plus punctuation;
- ctrl+shift plus a letter;
- `ctrl+i`, `ctrl+m`, `ctrl+[`;
- any `super` chord;
- `menu`;
- shift+enter and ctrl+enter.

When the kitty protocol was not negotiated, chords that need it are hidden
from the status bar. In the palette and help they are dimmed with the suffix
`(kitty)`, and the first deliverable alternate is listed first. With kitty
active, the declared order is used.

Help overlay row example (80 columns):

```
 Recast
   Cast request ··························· Ctrl+Space   F5
   Next request in history ·········· Ctrl+Shift+.   Alt+→
   Go to Recast ······················· Alt+Shift+R   Ctrl+Shift+R (kitty)
```

## 6. Mouse model

| Gesture | Meaning |
|---|---|
| Left press | Focus the pane under the pointer **and** act in the same click (click-through, no swallowed first click). Tabs and tool headers select on press. |
| Buttons | Non-destructive buttons fire on press. Destructive buttons (Drop, Start attack, Delete, dialog Confirm) fire on **release inside the same target**, so the user can cancel by dragging off. |
| Double-click (≤ 400 ms, same cell) | Expand selection to token (§10). In a list: open or activate the row, same as `Enter`. |
| Triple-click | Select line. A fourth click starts over at a single click. |
| Drag | Select text, move a splitter or reorder tabs. Any motion while the button is held counts as a drag (cells are coarse, so there is no threshold). |
| Right press | Focus the pane under the pointer. If the cell is outside the current selection, move the cursor or row selection there first, then open the context menu at the pointer. |
| Wheel | Scroll the pane **under the pointer** (hover target) by 3 lines per notch. This does not change focus. Over an open overlay, the wheel scrolls the overlay or nothing. Shift+wheel scrolls horizontally where the terminal reports it. Over the top tab bar the wheel switches tool instead (down/right next, up/left previous; shell.md). |
| Middle button | Ignored. |

The 400 ms interval and the 3-line step go into `config.toml`
(`[mouse] double_click_ms`, `scroll_lines`).

**Nested tokens (recorded with the QA-35 fix, E1).** Where tokens nest,
a double-click selects the **innermost** one and Expand selection
(`Alt+↑`) grows outward one level at a time: a `Host: example.test:8080`
value gives `example.test` (or `8080`), then the whole value; a quoted
cookie value gives the inside, then the quotes, then the cookie list.
This refines BUILD_PROMPT's "header value → whole value", which still
holds for a value with nothing inside it. A form body's last value never
includes a trailing line break.

**[E6] Drag selection in every message pane** (user report 2026-11-04).
Every pane that shows a message selects text by mouse the same way, read-
only or not: Proxy › HTTP history Request and Response, Intercept
(requests and held responses), Recast, Logger, Ritual › Results
Request and Response, Oracle's HTTP detail, the WebSockets message
viewer, the Findings evidence viewer and both Scry diffs.
- Press places the caret, drag extends from the press cell, release ends
  it; the selection is drawn in `selection` and the border status shows
  `N B sel`. A drag only selects when it **starts** on the text: one that
  starts on a border chip (Raw | Render, Request | Response) or a button
  is that control's.
- Past the top or bottom edge the pane scrolls one row per motion event
  and keeps scrolling while the pointer is held still out there; moving
  back inside stops it, and so does any other input.
- Double-click and triple-click keep E1: token (innermost first), then
  line. In the Findings viewer they used to arrive as a plain click (fixed
  with E6).
- Copy (`Ctrl+C`, or Copy in the pane's menu) copies the editor's
  byte-exact selection, never the displayed glyphs (raw bytes are
  authoritative; a non-UTF-8 selection warns as in E2).
- The **Render view** selects its text output the same way and copies the
  text as displayed (`render.md` §3); pictures are not selectable.
- Regression tests drive press → drag → release through the real hit map
  of a drawn frame for each pane (`ui/selection_tests.rs`).

**Shift is not reliable for mouse modifiers.** Most terminals keep
shift+click and shift+drag for their own native selection while mouse capture
is on. So:
1. Shift+click to extend a selection is best-effort. The guaranteed paths are
   drag and `Shift+arrows`.
2. Help and the first-run empty state say *"Hold Shift to use your terminal's
   own selection and middle-click paste."*

**[E5] Hover highlight** (supersedes "no hover affordances in v1"; user
request 2026-11-01). The control under the pointer is slightly highlighted:
buttons (status-bar hints, border buttons, filter chips, dialog buttons),
tool tabs and sub-tab labels, list and table rows, palette rows and menu
rows. Text and editor panes, overlay bodies and backdrops never light up.
The style is the theme token `hover`, a background a step weaker than
`selection`, painted only where the control sits on the plain background,
so a selected row or the active tab keeps its stronger look; 16 colours and
no colour underline instead. A disabled menu row does not light up.
- Hover is purely visual everywhere except **context menus**, where the
  hovered enabled row of the innermost level also becomes the selected row
  (as in desktop menus), so the lit row is what `Enter` and the release run.
  It changes only when the pointer reaches another row, so jitter inside a
  row never takes the selection back from the keyboard; it never opens or
  closes a submenu and never moves the page (§8 rule 11). The **palette
  keeps R1**: hover lights a row but never selects it, because a typed query
  plus arrows must not be overridden by trackpad jitter.
- Motion is coalesced: a run of queued motion events collapses to the last,
  and a redraw happens only when the highlighted control changes.
- The highlight goes away when the pointer moves off the control, when the
  terminal loses focus (the pointer could be anywhere), and when an overlay
  opens over it (its backdrop is on top).
- `[mouse] hover = false` turns it off and asks the terminal for no pointer
  motion at all. Splitters keep their static grip glyph.

### 6.1 What a click does (UX-02-01, 2026-12-02)

Rule: a click gives the same result as the key, and no action exists only
as a double click (`ux-loop/iter-02/roadmap.md` UX-02-01).

| Row type | One click | Click on the already-selected row | Double click |
| --- | --- | --- | --- |
| Value row with its choices drawn (Findings Status/Severity, Settings enum chips) | on a choice: sets it | same | same, once |
| Value row drawn as `‹ value ›` (Ritual Attack/Type/Base/…, Settings steppers) | on `‹` / `›`: steps back / forward, wrapping; elsewhere: selects | runs what Enter does | runs what Enter does, once |
| Boolean (Settings `[x] on`) | anywhere on the row: flips | flips | flips once (not back) |
| Pick list that adds or opens (Transmuter Operations) | selects | adds / opens, as Enter | adds once |
| Text field row (Settings, Ritual form) | selects | opens the field, as Enter | opens the field |

A double click is a click followed by a second click: when the first click
already acted, the second does not act again. A click on a control inside
an unfocused pane focuses the pane and runs the control.

So the second press of a double click (within `[mouse] double_click_ms`, at
most a cell beside the first: a hand slips) does nothing once the first one
opened a window or closed the one it was on (QA-MENU-3). It starts on no row
of a menu, a palette or a picker that opened over the pointer. It presses
nothing that such a list uncovered when its row ran. It does not close what
opened beside the pointer, not even on the button that opened it
(`findings 7`) or on the status line (`^G go to`). A press on the next row of
an open list is meant and works, and so does one on what lay under a window
that a click outside closed. A burst of clicks is one gesture. A click after a
pause works, and so does a left click right after the right press that opened
a menu.

A second left click on the already-selected Traffic row in one column
(under 100 cells) toggles the peek, as `{traffic.peek}` does, once the
double-click interval has passed (400 ms, so a double click still opens
the exchange on the layout it was aimed at); Enter opens it too; a right
press only selects
(`ux-loop/iter-03/roadmap.md` UX-03-02).

## 7. Focus and scroll rules

- **Exactly one focused pane**, shown with a thick `border_focus` border plus
  a title marker. Overlays take focus and restore it on close.
- `Tab` / `Shift+Tab` cycle panes in reading order (left to right, top to
  bottom) within the current tool. Overlays trap the cycle.
- **Keyboard scroll goes to the focused pane. Wheel scroll goes to the hovered
  pane.** Hover-scroll does not move focus, so reading a response while typing
  in the request never steals the caret.
- Switching tools restores each tool's last focused pane and scroll offsets.
- Whatever needs to be visible after an action (a new Recast tab, a selected
  issue) is scrolled into view by the action, never by the renderer.

## 8. Context menus

Every context-menu item is also a palette Action. The menu is a shortcut,
never the only path. Menu rows show the full display label of the item's
binding. The status bar quick-action strip (A4) always ends with
`Alt+M menu` (compact **`M-M menu`**: the compact form upper-cases the
letter, like `M-I` and `M-C`; the earlier `M-m` was a typo) when the
focused pane has a menu with at least one enabled row, last before the
pinned `^Q quit` / `^P palette`.

Decided in the E1–E3 sign-off review (`3a7a646`):

1. **Contents** per surface are listed in `docs/KEYBINDINGS.md` `[menu]`.
   Order: the host's own verbs (Cast request; Forward, Drop, Forward all),
   then Send to Recast / Ritual, then clipboard and selection, then
   copy-as, then view toggles. Groups are separated by a rule; the menu
   drops stray rules.
2. **One submenu level** (Highlight ▸, Convert selection ▸, Insert
   Oracle payload ▸). No deeper nesting: at 80×24 a second level
   has nowhere to go. A submenu that would need a second level becomes
   its own dialog.
3. **No dimming.** Panes underneath lose focus (thin borders), so the
   thick-bordered menu is the one focused thing, but their text is not
   dimmed: the selection the menu acts on must stay readable
   (`theme.md` §5).
4. **Mnemonics.** A letter jumps to the next enabled row starting with
   it and runs it when it is the only one. A menu is never more dangerous
   than the keymap: a destructive item may run on its mnemonic only if
   its own default binding runs it unconfirmed. So `Alt+M d` in Proxy ›
   Intercept drops at once, as `Ctrl+D` does and as Drop does;
   `Delete…` in history opens its confirmation, as `Del` does. With the
   mouse, every row fires on release on the same row.
5. **Ellipsis.** A row whose action opens a dialog or an input field ends
   with `…` (`Comment…`, `Delete…`, `Rename tab…`). The palette title has
   no ellipsis; only the menu label does.
6. **Disabled rows** stay visible, in `text_disabled`, with a short
   lowercase reason in place of the key (`read-only`, `nothing selected`,
   `no item selected`, `request only`). Running one (a click; it cannot be
   highlighted by the keyboard) toasts `<Label>: <reason>` and **the menu
   stays open**: the toast is the answer, and the user picks another row or
   leaves with `Esc`. Two kinds of disabled row differ, each for a reason:
   - A row that **explains itself in a dialog** (`Run ▸` rows that cannot
     run, S3) can be highlighted, and running it closes the menu and opens
     the dialog with the whole reason.
   - A **plugin's row** (the actions of a plugin view, TV5) follows the
     main rule (the menu stays open), with two differences: it can be
     highlighted, so the reason can be asked for by keyboard, and the toast
     is the attributed `◇ <plugin>: <label> · <reason>` the row's button
     says, never `<Label>: <reason>`, because label and reason are the
     plugin's words and must not read as hexe's.
7. **No default keys for Convert selection.** The usual `Ctrl+Shift+U` /
   `Ctrl+Shift+B` arrive as `Ctrl+U` / `Ctrl+B` without kitty and would
   run the opposite conversion. They are palette actions and can be bound
   in `keymap.toml`.
8. **Anchor.** A pointer-opened menu opens at the pointer with nothing
   highlighted. A keyboard-opened menu opens at the caret or the selected
   row, first enabled row highlighted. It is centred only when the pane
   has neither. **As built (QA-2170 follow-up, 2026-11-20):** a right-press
   menu (a pane's, the project name's, the Apprentice chip's) opens with
   the pointer **inside its first enabled row**, on the row's marker cell
   (shifted, never flipped, to stay on screen; held against the top or
   left edge the pointer may land on a border cell, which then counts as
   the nearest row). Nothing is highlighted and the release of the right
   button runs nothing (a row runs on a left press and release on the same
   row, rule 4), so a **left click without moving runs the first enabled
   row**, as in desktop menus; it is never the backdrop. Keyboard-opened
   menus and menus opened by a left click (context-line crumbs, the chip)
   keep their anchor below. Test:
   `testkit::menu_click_tests::a_click_without_moving_after_a_right_press_runs_the_first_row`.
9. **Right press with a menu open** (E3 fix round, QA-33). A right press
   outside the open menu, on a pane, closes it and opens that pane's
   menu at the pointer in the same press (the pointer means "this,
   now"). Where nothing beneath has a menu (the tab bar, empty
   backdrop) the press only closes it. Palettes and dialogs ignore
   right presses.
10. **Mnemonics never start a tool** (S3 review, `target.md` §15.11).
    In a list of rows that run an external tool against a target
    (Target › Services `Run ▸`), a saved Cast or a check (QA-MENU-3), a
    letter only moves to the next matching row, even when it is the only
    match. Enter or a click runs it. A letter typed to navigate must not
    queue a scan.
11. **A list longer than its page keeps its page** (QA-MENU-1,
    2026-12-26), at every level, so the row under the pointer is still that
    row when the button is let go.
    - **A hover or a press never moves the page.** The pointer only reaches
      rows that are in view.
    - **A key or a wheel notch** (each moves the highlight) moves the page
      only when the highlight leaves it, and only as far as the new row
      needs. Moving up, what stands right above the new row and cannot be
      highlighted comes into view with it (the group's header, a separator,
      disabled rows), so at the first enabled row the list stands at its top.
    - **The `▴ n above` / `▾ n more` cues and the scroll bar** page the list
      (`▴ n` / `▾ n` where a narrow list has no room for the word).
      A highlight the new page does not show moves onto it, so `Enter` never
      runs a row that is out of sight. The next key goes on from that page.
    - **The highlighted row is in view**, whatever moved the page: a terminal
      that got smaller, a submenu opened by its letter (QA-MENU-3). While the
      terminal is too small to show the menu, only `Esc` and Quit reach it.
    - **A key, a wheel notch or a resize while the button is down** ends the
      click: it can put another row on the cell, so letting go runs nothing
      (QA-MENU-3). In the palette and the pickers only a key does: after a
      wheel notch letting go runs the pressed row if it is still under the
      pointer, else nothing.
    - Rows that arrive or change while the menu is open leave the page and
      the highlight where they are (a point's dropdown too, when the list of
      recipes comes late). A menu opens at its top, or around the row a
      tutorial step lights (`tour.md` §5.3); one that opens on a certain row
      (a picker on its ticked one) shows that row.

    Tests: `menu::page_tests`,
    `testkit::menu_click_tests::a_scrolled_menu_runs_the_row_that_was_pressed`.

### 8.1 Menu icons (playtest K6, 2026-12-13)

"Context menus get small icons." A menu row may carry an **icon**: one
cell, in a column of its own right after the `▸` marker; where a list has
toggles, their `✓` column stays next to the label.

```
 ▸□ Copy selection              Ctrl+C
  ▣ Paste                       Ctrl+V
    Select all                  Ctrl+A
  ─────────────────────────────────────
  ↦ Send to Ritual              Ctrl+I
  ↻ Cast request            Ctrl+Space
```

| Verb | Icon | Plain | Action ids whose last part starts with |
|---|---|---|---|
| copy | `□` | `=` | `copy`, `yank` |
| paste | `▣` | `"` | `paste` |
| send to another tool | `↦` | `>` | `send` |
| save, export, download | `↓` | `v` | `save`, `export`, `download` |
| delete, remove, clear, drop, cut | `−` | `-` | `delete`, `remove`, `clear`, `drop`, `cut` |
| filter, search | `≡` | `%` | `filter`, `search`, `find` |
| run, scan, cast, launch | `↻` | `~` | `scan`, `run`, `rerun`, `cast`, `launch`, `start` |
| open, go to, show in another tool | `↗` | `^` | `open`, `goto`, `reveal`, `show_in` |
| add to scope | `●` | `*` | `include`, `add_include` |
| exclude from scope | `×` | `x` | `exclude`, `add_exclude` |

Rules:

- **A set of verbs, not of actions.** The same mark means the same thing in
  every menu. An item's icon is read from its action's id: the verb is the
  first word of the id's last part (`message.copy_url`, `recast.send_to`,
  `target.scope.include_host`), so a filter chip (`history.filter.2xx`), a
  view switch (`target.show_scope`) and a plugin's rows get none. A
  submenu's is read from its label (`Send to`). A menu that wants another
  mark, or none, sets it (`Item::icon`). Most rows have no icon: an icon on
  every row would be noise. `↦` is the send mark because `→` already leads
  the pivot rows' labels.
- **One cell, never an emoji, never double width.** The glyphs come from
  the arrow, geometric and mathematical blocks the rest of HEXE's glyphs
  come from (`shell.md` L15); plain glyphs draw the ASCII column above.
- **One column.** A list with at least one icon has the column on every
  row (blank where there is none), so labels stay aligned; a list with no
  icon has no column. Group headers stay at the marker column.
- **Colour:** `text_muted` (the label is what is read); a selected row is
  one style (its band, or reverse video in 16 colours and `none`), a
  disabled row `text_disabled`. The icon is never the only signal: the
  label says the same.
- **Width:** the column costs two cells, and a list with icons may be two
  cells wider than the cap (58 instead of 56; 98 instead of 96 with
  run-time reasons), so no label is cut earlier than before.
- **Keyboard and mouse:** unchanged. The icon cell is part of the row: a
  click on it runs the row; typed letters still match the label.
- `[ui] menu_icons = false` removes the column (`docs/CONFIG.md`).

*Tree schema:* `MenuItem` nodes gain nothing an agent or a screen reader
needs: the icon is decoration of the node's label (not part of the label,
never read out), chosen by the role renderer from the node's primary
action. No node, key or action is added.

*Tutorial checklist (K6):* main tutorial none · first visit none · live tip
none · practice none · last card/help none (the menus are already taught;
the setting is in Settings › Display) · data and test not needed.

### 8.2 Shortcuts in dropdown menus, coloured like the Go to menu [UA7] — **build after ST5**

Status: spec, 2026-12-19, no code; **build after ST5** (the menus are
ported to `Menu` / `MenuItem` nodes and the menu role renderer first; this
item then changes that renderer only). The inventory of the menus it
touches, read from the code on main `91d6daea`, is in `menu-layout.md` §11.

**What is wrong today.** Every dropdown and context menu is drawn by one
renderer, `crates/hexe-tui/src/ui/menu.rs`, and two things in it read as
uncoloured next to the ` Go to ` / ` Mode ` / ` Space ` quick menus:

1. **The chord column** (`Ctrl+C` at a row's right) is drawn
   `Style::default().fg(theme.key)` with **no bold**. The `key` token's
   default is the text colour in every built-in palette (`theme.md` §6.1
   `#d8dce3`, §6.2 `#1f2328`), and the token is meant to be used *with*
   bold (`Theme::key_label()`, as the status line, the palette's chord
   column and help draw it). So the menus are the one place a chord looks
   like body text.
2. **The mnemonic letter is invisible.** A typed letter already runs the
   only enabled row starting with it (§8 rule 4), but nothing on the row
   shows which letter that is. The quick menus draw that letter with the
   shared `ui/quick_menu.rs::letter_style` (`accent`, bold, underlined,
   `shell.md` L19: "the glyph that takes your next keystroke"), and so does
   Settings' Sections list.

The findings dropdown (`ui/findings_menu.rs`, under the stats bar's
`findings N`) draws its bottom-edge key line (`enter open · f filter · ^R
to Recast · esc close`) all in `text_muted`, and the context menus' footers
(`Menu::footer`, Quick Cast's) the same: the keys in them are not set off
from their verbs.

**The rule (one style per meaning, shared with the quick menus):**

| What | Style | Helper |
|---|---|---|
| A row's **mnemonic letter**, when that letter runs this row (it is the only enabled row whose label starts with it, and the row does not start a tool, §8 rule 10) | `accent`, bold, underlined, inside the label (its first letter) | `quick_menu::letter_style` + `lettered` (the same functions, moved to `ui/roles/` with the menu role renderer so both renderers call one) |
| A letter shared by two or more enabled rows (it only moves), a row that starts a tool, a disabled row | no mark (a visible letter never lies; L19) | — |
| The **chord column** of an enabled row | `accent`, bold (user 2026-12-19: "accent color for memorable shortcuts") | the label text from `Labeler::primary_full`, styled with `accent` + bold |
| The chord column of a disabled row | `text_disabled`, its reason in place of the key (unchanged, §8 rule 6) | — |
| A row's tag (danger) or note (muted) | unchanged | — |
| **Key labels inside a footer or key line** (`menu.footer`, the findings dropdown's bottom edge) | the key in `key_label()`, its verb `text_muted`, joined by ` · ` (the status line's hint form, L12) | the status bar's hint spans |
| The selected row | one style: the `selection` band with bold; the letter keeps `accent` + bold + underline over the band (`theme.tint(base, accent, sel)`), the chord column keeps `accent` + bold over the band, tinted the same way as the letter. In 16 colours and `none` (reverse states) the row is one reverse run and the letter keeps only bold + underline | `Theme::tint`, as L19 |
| Hover | the row's `hovered()` background; letter and chord keep their foreground | — |

**Labels come from the live keymap**, never from text in the menu's code:
the chord is `Labeler::primary_full(action, chain)` as today (the item's
first binding in the chain the menu opened from, full label, `kitty`
alternates first only when kitty is active, §5); the mnemonic is the
label's first letter as the menu's matcher reads it (case-insensitive, the
same function `Menu::mnemonic` uses, so the drawn letter and the key that
runs it cannot disagree; a test types every drawn letter and checks it runs
its row). A rebinding changes the chord column in the next frame (hot
reload), never a menu's label.

**Contrast across themes.** No new token. The pairs this uses are already
in the contrast table (`theme.md` §4: `accent` on `surface` ≥ 4.5 in every
built-in palette; `accent` on `selection` 4.4 dark, 7.5 in
`high-contrast-light`; the chord column now uses the same `accent` pairs as the letter). The item
adds the menu's three cases to the contrast test for every built-in palette
(`graphite`, `graphite-light`, `nightshade`, `high-contrast`,
`high-contrast-light`, `ansi`) **and** for a user accent (`[ui] accent`,
§6.7: the same validation warns when a chosen accent fails `accent` on
`selection`): mnemonic on `surface`, mnemonic on `selection`, chord on
`surface`, chord on `selection`. Non-colour cue: the letter is bold + underlined and the chord
bold in every depth, so `color = "none"` still shows both.

**Not changed.** The quick menus (` Go to `, ` Mode `, ` Space `) are the
reference and stay as they are, including their muted direct-chord trail
(L19 anatomy: "the direct chord (muted)"); the menu's widths, order, icons
(§8.1), anchors and mnemonic behaviour; dialog buttons' letters (G1,
`button_letter_style`, which deliberately uses `text` because the button
fill is `accent`).

**Sizes.** No width changes: the letter is inside the label, the chord
column keeps its cells. 80×24 and 60×16 snapshots of a pane menu, the pivot
popup, the method picker and the findings dropdown, each in truecolor, 16
colours and `none`.

*Tree schema:* nothing new. A `MenuItem` node already carries its action;
the role renderer derives the drawn letter from the node's label and the
dispatcher's mnemonic rule, and the chord from the keymap chain on the
focus path (as help and the palette, ST3). The drawn letter is exported
as the `MenuItem`'s access key (AccessKit's access-key property, name
**(verify)** in ST4), only when it runs the row, so a screen reader learns
the same letter the user sees; no new action or node.

*Tutorial checklist (UA7):* main tutorial none · first visit none · live
tip none · practice none · last card/help none (no new action; menus are
already taught) · data and test: not needed beyond the snapshots above; the
tutorial test runs unchanged (no tutorial anchor is a menu's letter or
chord cell).

## 9. E1–E3 sign-off review (at `3a7a646`)

Checked: `menu.rs`, `ui/menu.rs`, `clipboard.rs`, the app's menu and
copy paths, the per-tool `context_menu` builders, the menu snapshots
(`menu/snapshots`, `history_row_menu_120x40`), the status-bar hints in
every snapshot, and the parked requests in `proxy-history.md` #16,
`intercept.md` #11, `recast.md` #11, `editor.md` #12 and
`oracle.md` §13. All parked menu requests are built. Decisions are
recorded in §8 (menus) and `shell.md` §5 (clipboard toasts).

Hint lists: `M-M menu` appears only when the focused pane's menu has an
enabled row, after the tool hints and before `^Q quit` / `^P palette`
(Recast 120×40 and 200×60, Oracle 200 wide). Compliant. Because
it is the lowest tool-side priority, it mostly shows on wide screens
until `theme.md` §9 request 1 frees room.

Requests:
1. **Fix now.** `ui/menu.rs`: the highlighted row sets
   `bg(theme.selection)`, which is `Reset` in 16 colours and `none`, so
   there it is only `▸` and bold, with no band. Use
   `theme.selected().add_modifier(BOLD)` (reverse in low colour,
   `theme.md` §5), and keep the right-hand key in the same style. Add
   the editor menu with the Convert submenu open at 80×24 as C16 and
   no-colour snapshots.
2. **Fix now.** E2 toasts per the `shell.md` §5 table: the first copy of
   a session whose only system sink is OSC 52 says `<verb> <what> · via
   terminal (OSC 52)` at Info, and the too-large toast uses the verb
   (`Cut to hexe only · too big for OSC 52`). Test every `<what>` hexe
   passes at ≤ 44 cells.
3. **Fold into C5.** Proxy › Request / Response and Oracle ›
   Interaction lead their hints with `M-Up expand` when the editor has a
   selection (`shell.md` §4 table; Recast and Intercept already do).
   Also `editor.md` §9 #9 and #10 (adaptive hex rows, escape readout),
   not built in E1.
4. **Fold into B3+.** Reason `a response` becomes `request only`
   (`intercept.md` #11).
5. **Fold into K6.** `oracle.md` "E3 menu review" items 1, 2 and 4.
6. **Fold into J1.** Ellipsis sweep (§8 rule 5: `Rename tab…`,
   `Edit payload note…`, `…with custom data…`), and (**promoted to fix
   now by the V2/V3 review**, `findings.md` §13 #6) `▴` / `▾` in the
   top or bottom border of a menu list that is clipped and scrolls (from
   about 23 rows down, e.g. the 60×16 minimum, the list scrolls with no
   cue).

## 10. E1–E3 fix-round re-check (at `bd98f8d`)

Fix commits `6d3d152` (E3), `feafa01` (E2), `1185bfc` (E1). Checked: the
diffs, `menu_convert_submenu_80x24_c16` / `_no_color` snapshots, the
clipboard unit and app tests, `hit.rs` right-press tests.

1. Request 1 (menu band): **done.** The highlighted row is
   `theme.selected()` + bold: one reverse run from `▸` to the key column
   in 16 colours and no-colour mode (c16 snapshot row `7-43 text@surface
   br`), the submenu's row likewise; the `▸` takes the row's colour.
2. Request 2 (clipboard toasts): **done.** First OSC 52-only copy:
   `<verb> <what> · via terminal (OSC 52)`, Info, once per session; a
   lossy warning defers it; `Cut to hexe only · too big for OSC 52`;
   every `<what>` within 44 cells, the long Oracle ones falling
   back to `<verb> via terminal (OSC 52)` (accepted, `shell.md` §5).
3. Also built and accepted: right press beside an open menu reopens
   there (§8 rule 9); nested Host-header tokens and the form body's last
   value (§6, QA-35).
4. Requests 3–6 stay folded (C5, B3+, K6, J1).

**UX SIGN-OFF [E1-E3]**

## 11. E5 hover highlight review (at `91d617c`, re-snapped `1498b38`)

Reviewed from the five `ui/snapshots/hexe__ui__hover_tests__*` dumps
(truecolor, 16 colours and no colour, before and after), the tests in
`ui/hover_tests.rs`, `app.rs` (`hover_*`, `palette_rows_click_and_scroll_but_never_hover`),
`menu/tests.rs`, `tests/pty_hover.rs`, and the code in `hit.rs`
(`HitTarget::hoverable`, `HitMap::hover_at`), `ui/mod.rs` (`paint_hover`)
and `theme/mod.rs` (`Theme::hovered`). Nothing was built.

**What lights up.** Tabs (with their one-cell padding), status-bar hints
(`^R Recast`), filter chips (`2xx`), table rows (the full row between
the borders), palette rows and enabled menu rows. Panes, editors,
overlay bodies and backdrops are never hover targets (`hoverable` is an
allow-list), so text never lights up. The active tab keeps its accent
block, and a selected row keeps its selection band in truecolor and
256 colours (asserted). A disabled menu row stays dark, and the menu
selection does not move to it (asserted). Hovering a menu row makes it
the selected row, so the snapshot shows the selection style and no
`hover` token. The palette lights a row without selecting it (R1 kept,
asserted).

**Contrast** (computed for this review, WCAG formula):

| | dark | dark 256 | light | light 256 |
|---|---|---|---|---|
| `hover` vs `bg` | 1.31 | 1.29 | 1.27 | 1.27 |
| `hover` vs `surface` (tab bar, status bar) | 1.13 | 1.15 | 1.10 | 1.10 |
| `hover` vs `selection` | 1.32 | | 1.08 (told apart by hue) | |
| `danger` / `warn` / `ok` / `info` on `hover` | 4.8 / 7.1 / 5.5 / 6.3 | | 4.4 / 4.5 / 4.7 / 4.5 | |

On `surface` the step is subtle. That matches the request ("slightly
highlighted"), and on the tab and status bars it lights a short label,
not a band, so it reads. But nothing guards it: `contrast_checks` tests
`hover` against `bg` only, so a custom theme could set `hover = surface`
and the bars would never show a hover (#1). Status colours on `hover`
stay above the 3.0 that the stronger `selection` band is held to.

**The three limits.**

- *No leave event; the highlight sticks.* Accepted. Focus loss clears it,
  the next motion over anything that is not a control clears it, and it
  is the weakest state on screen, so a stale highlight never reads as a
  selection. Clearing it on a key press would be wrong: desktop toolkits
  keep the hover while you type.
- *Splitters do not light up.* Nothing to fix now, because splitters are
  not hit regions yet. When they are (C3/D1 drag), they follow #3, not
  the background token.
- *Large single-button areas light up whole.* Accepted. The lit area is
  exactly what a click does: the Recast target bar is one action
  (`Target … ^E edit`) across the row, and a filter field is
  click-to-focus across its width, like a table row. Lighting only a
  label would understate the target. The one exception is a field that
  is already being edited, which is then a text surface (#2). Recast
  gets this right already (no button while `target_edit` is open);
  Proxy HTTP history and WebSockets history push `Button(Search)` over
  the text area unconditionally.

**16 colours and no colour.** The underline also lands on an
already-reversed selected row or on the active tab (`Theme::hovered`
does not check). That is accepted, since it is the only pointer cue at
those depths and it does not hide the selected state. A hovered menu
row there shows `bur` (selected and under the pointer), which is
correct.

**Checklist.** (1) Obvious: yes, the highlight says "this is clickable".
(2) Keyboard = mouse: hover is a mouse-only cue that runs nothing, and
menus select on hover as desktop menus do. (3) Hidden: `[mouse] hover`
is documented in `CONFIG.md`. (4) Consistent: one token, one rule, every
control family. (5) Sizes: the highlight is region-based and
size-independent. At 60×16 the tab strip padding still shows.

**UX SIGN-OFF [E5]**

Folds (none blocks):
1. `contrast_checks`: add `hover` vs `surface` ≥ 1.08 (built-ins are
   1.10 and 1.13) and a row in `theme.md` §contrast, so a custom theme
   cannot make the tab-bar and status-bar hover vanish.
2. Proxy HTTP history and WebSockets history (and Logger, if it shares
   the filter bar): while the filter or comment input is open, do not
   push `Button(Search)` over the text area, so the field being typed in
   does not light up. Behave as Recast's target bar does.
3. Splitters (when C3/D1 make them hit regions): add `Splitter` to
   `hoverable`, but paint the splitter line and grip `border_focus` (fg)
   instead of the `hover` background. A one-cell line on a weak
   background does not read, and the colour change doubles as the drag
   affordance. In 16 colours and no colour, use bold.
4. Snapshots: one palette with a hovered row next to the selected row
   (truecolor and c16), and one light-variant table row hovered next to
   the selected row. Hover and selection differ mainly by hue in light
   (1.08), so the pair should be on record.

## 12. E6 selection review (at `8290301`)

Reviewed from `88a12db` and `e4091c7` using the snapshots
`ui/snapshots/hexe__ui__selection_tests__e6_{raw_response,render}_selection_80x24`,
the tests in `ui/selection_tests.rs` and `render_view/select.rs`, and the
code in `render_view/{mod,select,draw}.rs`, `editor/status.rs`,
`menu.rs` (`editor_entries`) and the three hosts' `context_menu`. Nothing
was built or run.

**What works.**
- Raw panes: one gesture set everywhere, now pinned by a press → drag →
  release test per pane through a real hit map. The Findings fix (the
  press reaches the editor as it came, so double- and triple-click are
  token and line again) is right.
- Render: presses no longer reach the hidden editor, Copy never falls
  through to its stale selection (`Handled::No` → `Nothing selected`),
  and a new response, a re-render or a renderer switch clears the
  selection. A drag that starts on a chip stays the chip's.
- **Selection style is consistent with the editor.** Both snapshots
  paint `selection` as the background under the text's own foreground
  (`http.status_2xx@selection`, `warn@selection`), only over glyphs,
  with no end-of-line cell, and a wrapped row continues on the next
  row. The ⚠ prefix and the header line stay unpainted when the drag
  starts after them. Same token, same extent rules, same gestures (word
  instead of token, which is right: rendered text has no HTTP tokens).

### Decisions on the open questions

1. **Hex dump: copy the dump as shown. No separate byte copy now.**
   - A drag in a dump runs over glyphs that are not bytes: offsets, two
     hex digits per byte, the ASCII column, wrapped rows. "What you see
     is what you paste" is the only rule a user can predict from the
     highlight. Mapping a ragged glyph range back to bytes (half a hex
     pair, an offset column, ASCII and hex of the same byte both
     selected) needs rules nobody can see.
   - The common byte needs are covered: a run inside the hex column
     pastes as `48 54 54 50`, which Transmuter and every hex tool accept,
     and `Show raw response` (in the menu, `Alt+R`) gives the
     byte-exact editor with its own hex view and Copy.
   - The status unit says which kind of copy this is (request 4: `ch`,
     not `B`).
   - Revisit only if testers ask: a Render-menu `Copy bytes` that maps
     the selected *rows* (whole lines, by their offsets) to bytes is the
     only version that is predictable. Not now.
2. **The Render menu is not complete.** Copy, Select all, Show raw
   response and Next renderer are right for the view. But the same pane
   in Raw offers Send to Recast/Ritual/Scry/Transmuter, and those
   act on the *message*, which has not changed. Switching to Render
   should not take them off the right-click (request 2). The picture
   items (Next image protocol, Save image defaults) stay R3 fold 14.
3. **Select all must not copy the notices.** `Ctrl+A` today selects
   from line 0 of the scrolled output, which starts with the `⚠`
   notices and build notes, so Select all → Copy on a decoded JSON
   body pastes `⚠ Content-Type says …` above the JSON. Select all
   means "the body" (request 1). A drag can still select a notice; that
   is deliberate and fine.

### Checklist

1. *What is this, what next?* The highlight is immediate. In Raw the
   border confirms it (`20 B sel`); in Render nothing but the highlight
   does (request 4).
2. *Keyboard = mouse?* Drag, double, triple, wheel ↔ `Ctrl+A`, Copy
   (`Ctrl+C` and the menu). There is no keyboard caret in Render, so
   shift+arrows have no counterpart; accepted, since the Raw chip is
   one `Alt+R` away and gives the full editor.
3. *Hidden things?* Nothing new is hidden. The `Nothing selected` toast
   and the disabled `Copy` (reason `nothing selected`) explain the empty
   case.
4. *Consistency?* Style and gestures: yes. Off: the Render menu drops
   the send group (decision 2), Render has no selection count (request
   4), and Select all differs from the editor's (decision 3).
5. *Sizes?* At 80×24 the Proxy Raw response border cuts mid-word:
   `┗━ 2:13 · 29/101 B · 20 B sel ━ read- ━┛` (snapshot
   `e6_raw_response_selection_80x24`). `EditorStatus::fit` never drops
   `read-only`, so a selection on a 38-cell read-only pane overflows and
   the buffer clips it. That breaks "drop whole parts" (request 3). The
   Render pane wraps and selects fine at 38 cells.

### Requests

**Fix now:**

1. **Select all selects the body, not the notices.** `TextSelection::
   select_all` anchors at the first text-output line (`notes.len() +
   build_notes.len()`), not at line 0. When the output has no text lines
   (a picture, or notices only), select nothing, as the doc comment of
   `RenderPane::select_all` already promises and as the disabled menu
   row says. Today a picture's notices get selected by `Ctrl+A`. Tests:
   decoded body with a `⚠` notice → Select all → Copy gives the body
   only; a picture with a notice → `Ctrl+A` → `Nothing selected`.
2. **Render menu keeps the message items.** Put the editor's message
   group first, in the editor's order: `send_entries` (Send to
   Recast, Ritual, …), Send to Transmuter, Send to Scry, then a
   separator, then Copy, Select all, separator, Show raw response, Next
   renderer.
   - Send to Recast/Ritual act on the message, as in Raw.
   - Send to Transmuter and Send to Scry take the **rendered
     selection** when there is one (that is the point of selecting a
     decoded gzip body), else the whole response bytes, as in Raw.
   - Extend the Proxy, Recast and Oracle menu tests.
3. **Editor border status never clips mid-part.** In `EditorStatus::
   fit`, after step 3 (charset, kind) and before the caveat, drop
   `read-only` (the read-only refusal toast still explains a blocked
   edit). If it still does not fit, shorten the position to `2:13 · 20 B
   sel` (drop `29/101 B` while a selection exists). Add a `status.rs`
   test at the Proxy 80×24 response width with a selection on a
   read-only editor, and re-snap `e6_raw_response_selection_80x24`.
4. **Render shows the selection size on its bottom border**, left,
   `text_muted`, like the editor: `12 ch sel` (characters, because it is
   displayed text, not bytes; `ch` says so next to Raw's `B`). Nothing
   when there is no selection. Re-snap `e6_render_selection_80x24`.
   This is also the first part on the bottom border that R3 fold 9 will
   share.

**Fold (track under E6+):**

5. The Copy toast in Render reads `Copied 12 ch (as shown)` so the
   hex-dump decision is visible the first time someone copies a dump.
   It fits the 48-cell rule.
6. Pointer autoscroll: the editor and Render both scroll a row per
   event and keep going while held. Put the 50 ms interval in one
   shared constant with the editor's, so they cannot drift.

**UX CHANGES REQUESTED [E6]**

### Landed in QA (E6)

Requests 1–4 and folds 5–6, with tests in `ui/selection_tests.rs`,
`render_view/{select,tests}.rs` and `editor/status.rs`:

1. `Ctrl+A` / menu Select all anchor at the first body line; a picture
   or a notices-only output selects nothing (and clears a stale range).
2. Render menu: host send items (Proxy and Recast: Recast, Ritual;
   Oracle: Recast), Send to Transmuter, Send to Scry (the app's
   Findings pair follows, as in Raw), then Copy,
   Select all, then Show raw response, Next renderer. Transmuter and
   Scry take the rendered selection as shown, else the response
   (`ToolView::render_source`); Scry labels it `… · selection`.
3. `EditorStatus::fit` drops `read-only` after the kind (before the
   caveat), and last, with a selection, the offset: `2:13 · 29/101 B ·
   20 B sel` at the Proxy 80×24 border, `2:13 · 20 B sel` narrower.
   `editor.md` §6 updated.
4. `N ch sel` on the Render bottom border (Proxy, Recast, Oracle).
5. Copy toast `Copied 12 ch (as shown)` (`AppRequest::CopyShown`).
6. One `AUTOSCROLL_EVERY` (the editor's, re-exported by `render_view::select`).

### Re-check (at `2020053`, fix `868cd3e`)

Read from the diff, the re-snapped `e6_raw_response_selection_80x24`,
`e6_render_selection_80x24` and `history_truncated_120x40`, and the new
tests in `ui/selection_tests.rs`, `render_view/{select,tests}.rs` and
`editor/status.rs`. Nothing was built or run.

1. **Select all: done.** `TextSelection::select_all` anchors at
   `notes + build_notes`, so no notices; with no body lines it clears
   both the anchor and any old drag. `RenderPane::select_all` clears
   before a render, and the menu row uses `has_body_text`. The tests
   cover Copy == body with a `⚠` notice, and a picture → `Ctrl+A` →
   nothing.
2. **Render menu: done.** Send items, Transmuter, Scry, then Copy and
   Select all, then the view items. Oracle offers Recast only,
   which matches its Raw menu. Order is pinned in all three hosts.
   `render_source` takes precedence over the hidden editor, so Render
   never says "Nothing to send". Scry's `… · selection` label
   matches Raw's wording.
3. **Whole parts: done.** The Proxy border now reads
   `┗━ 2:13 · 29/101 B · 20 B sel ━━━━━━━━━┛`, with no `read-`. Putting
   the offset last (after the caveat) is the better order: the caveat
   explains the message, the offset is a convenience. The
   `history_truncated_120x40` change is right too. `Showing first 256
   KiB of 5 MiB` in full beats `…` + `read-only`, which the pane's
   refusal toast still explains. The 0..60 sweep pins "never cut
   mid-part".
4. **`N ch sel`: done.** `┗━ 33 ch sel ━…┛`, `text_muted` on the
   left like the editor. The count matches the highlight: 31 cells on
   row 18 plus `st` on row 19. A soft wrap adds no character, and
   `char_count_matches_the_copied_text` proves count == Copy.
5. **Toast: done.** `Copied 7 ch (as shown) · hexe clipboard only`
   and `Copied to hexe clipboard only` for long ones both stay within
   the 48-cell rule.
6. **Autoscroll: done.** The interval is one `pub(crate)` constant,
   re-exported.

Polish (fold, no re-review):

7. The Select all disabled reason `no text shown` is slightly wrong
   for a notices-only output, because text *is* shown. Use `no body
   text` there.
8. The Transmuter/Scry disabled reason `empty` should read `empty
   response`, to match the Raw menu's wording if that differs. A
   one-word check.

**UX SIGN-OFF [E6]**
