---
name: hexe-tui-design
description: Design and build HEXE's terminal UI (ratatui) so that it looks deliberate, feels instant, is fully keyboard-driven, stays consistent, works on any terminal and can be restyled and rebound by the user. Use when adding or changing any interactive surface in crates/hexe-tui (a tool tab, pane, view, overlay, dialog, menu, drawer, status-bar hint, empty state, toast, list or table, editor overlay), when writing or reviewing a docs/ux/*.md spec, or when touching theme tokens, glyphs, layout or copy.
---

# HEXE terminal UI design

HEXE is a **professional instrument**: a web-security workbench people keep open
for eight hours while they read raw HTTP. Its look is already decided. Your job is
to make each new surface feel like it was always part of it: precise, calm,
dense where data lives, sparse where decisions are made.

The visual direction is **restrained workbench with one accent**. A graphite
surface, neutral text, and one accent (ember orange on the dark palettes, plum on
the light ones; the user can choose their own, `theme.md` §6.7) that means *only*
"you are here / you can press this". The witch flavour (Recast, Ritual, Cauldron, Transmuter, Oracle,
Coven, Apprentice, Canary) lives in **names**, not in decoration: no runes, no
moons, no purple gradients, no ASCII-art banners in working panes.

What makes a HEXE screen memorable is **that nothing on it is accidental**: exactly
one thick border, columns that line up to the cell, a status bar that always says
the next useful key, and a byte that is never hidden or faked.

Three qualities come before everything else: it is **snappy** (§6), it is
**keyboard first** (§7), and **the user can modify it** (§8). Then come the
small reactions that make it pleasant to use (§9).

## 0. Read before you design

Specs are authoritative. This skill is a summary and a way of thinking, not a
replacement. In this order:

1. `docs/ux/theme.md`: tokens, palettes, contrast targets, state styles (§5).
2. `docs/ux/shell.md`: Part 1 the lens shell (grid, width levels, context line,
   frameless panes, rail, Space menu, status line); Part 2 the classic shell is
   historical (removed in ST0); Part 3 shared: status hint rules, toasts,
   empty-state copy table, palette, dialogs, too-small state.
3. `docs/arch/semantic-tree.md`: the tree every surface is built from (rule 10);
   your spec needs a tree schema section.
4. `docs/ux/interaction.md`: action titles, chords and alternates, mouse model,
   context menus, hover, selection.
5. `docs/ux/menu-layout.md`: where a new surface attaches (tab, view, drawer,
   pivot), mouse-parity matrix, 80×24 / 200×60 behaviour.
6. The tool's own `docs/ux/<tool>.md` if it exists. If it does not, write a short
   one first (purpose, panes, states, copy, keys, mouse, sizes, tree schema), so
   the decisions are reviewable before code makes them expensive.

If the spec and this skill disagree, the spec wins. If the spec is silent, decide,
then write the decision into the spec with a `[<item-id>]` tag.

## 1. Design thinking (do this before code)

Answer these in a few lines, ideally in the tool's UX doc:

1. **Purpose and workflow.** What is the user holding (a request, a host, a
   finding, a payload set)? Where did it come from, where does it go next
   (Send to Recast/Ritual/Scry, pivot, scan)? The next step must be one key
   or one click away and named in the status bar.
2. **Density.** Data panes (history, results, sitemap, interactions) are dense:
   one row per item, aligned columns, no blank lines. Decision surfaces (confirm
   dialogs, scope prompts, argv review, onboarding) are sparse: few words, one
   default, Cancel where something is at risk.
3. **States.** List every state up front: empty, loading/pending, partial, error,
   unavailable (with the reason), no-match after filter, too-small, overlay on
   top. Each gets copy and a look. "Empty" is never a blank pane.
4. **The one distinctive thing.** Pick one detail that makes this surface
   excellent: a span-exact evidence overlay, a give-way rule that keeps the right
   hint visible, a count chip that never lies (`N+`), a breadcrumb you can click.
   Spend polish there, not on ornament.
5. **What the tutorial teaches about it.** Which step of the main tutorial, which
   first-visit tour step, live tip or practice task does this surface need, and
   what is its anchor (a hit target the render records) and its completion (an
   `Action`)? Write the answer as the **Tutorial checklist** at the end of the
   tool's UX doc (`none` is valid, empty is not; template in §14, spec in
   `docs/ux/tour.md`).

## 2. Architecture constraints that shape design

These come from the architecture rules in `CLAUDE.md`; a design that needs to
break one is a question for the user, not a local call.

- **Rendering is pure** (`fn render(&AppState, &mut Frame)`): no I/O, no clocks
  read during draw, no engine calls. Anything slow arrives as an `EngineNotice`
  and is drawn from state. Animation = state that a tick advances.
- **Every action is an `Action`**, listed in the palette with its live binding.
  Feature code doesn't handle raw `KeyEvent`/`MouseEvent`; a button, a menu row
  and a key all dispatch the same `Action`, so rebinding and mouse parity come
  for free.
- **The semantic tree drives the surface** (rule 10): a tree builder plus role
  renderers, no new `HitTarget` kinds, no private focus enum, every action
  visible on a node. Text a target or plugin wrote is marked untrusted.
- **Behaviour belongs to the role, not the feature** (rule 12). Before wiring
  behaviour into a feature, check whether a role or `FieldKind` already exists
  for it, and put it there. A path input is a `Field(Path)`
  (`ui/roles/field::PATH`) and gets Tab completion from the role
  (`field::with_complete` on the node, the kit's `PathComplete` for the
  state, `dispatch::completes` for the key); never a raw `LineInput` with its
  own Tab handler. The tree vocabulary test
  (`testkit/capture/vocabulary.rs`) fails on a path-named text field that is
  not a `Field(Path)`.
- **Mouse parity.** Rendering records hit regions (`HitMap::push(rect,
  HitTarget::…)`); every clickable thing is also a palette action. Buttons and
  tabs act on press; destructive buttons on release (`HitTarget::ReleaseButton`).
- **Raw bytes are authoritative.** Don't "clean up" content for display: invalid
  UTF-8 and C0 controls are `\xNN`, invisible/bidi/zero-width are `\u{…}`
  (`escape` token, underlined). One byte ↔ one glyph; no spoofing.
- **Send-to-tool never auto-sends.** Design flows so the user sees and confirms
  before anything touches a target; scope prompts and argv review are part of the
  look, not an afterthought.
- **Don't block the UI thread.** If a design needs data that is not in state,
  show a `loading…` row (muted) and fill it from the notice, like the pivot menu.

## 3. Colour: semantic tokens only

Draw code asks `theme::Theme` for a token and doesn't write `Color::Rgb`,
`Color::Red` or a hex value outside `crates/hexe-tui/src/theme/`, so every
colour stays reachable from `theme.toml`. Prefer the
style helpers over raw fields: `base()`, `muted()`, `accented()`, `key_label()`,
`selected()`, `hovered(st)`, `on_selection(st)`, `search_hit(st)`,
`insertion_mark(st)`, `active_tab()`, `active_subtab()`,
`button(destructive, selected)`, `highlight(h)`, `theme.syntax`, `theme.severity`.

How the palette is spent:

- **`accent` (ember / plum / the user's) is a pointer, not a paint.** Focus title and marker, the
  active tool tab, palette prompt and fuzzy-match characters, `‹ ›` controls,
  accent chips such as `N new ↓`. Nothing else. A second accent-coloured thing on
  screen weakens the first.
- **Neutral by default.** Most text is `text`; secondary facts are `text_muted`;
  things you cannot use right now are `text_disabled`.
- **Status colours carry status only:** `danger`, `warn`, `ok`, `info`. Severity
  colours a 4-cell badge (`HIGH`, `MED `, `LOW `, `INFO`), never a row background.
- **Overlays stack in one order:** syntax → `insertion` → `match` → `selection`.
  Each overlay sets fg and bg together so contrast stays known.
- **Colour is never the only signal.** Every state also has a glyph, a border
  change, bold/underline/reverse or a word. Check the screen with
  `[ui] color = "none"`: focus, selection, active tab and search hits must still
  be distinguishable.

A new token is a last resort. If you need one: add it to `docs/ux/theme.md` §3
with its use, give dark and light values with `c256` and `c16` fallbacks, add
its pair to the contrast table test, and make it overridable in `theme.toml`.

## 4. Rules, focus and glyphs

There is one shell, the lens shell (the classic shell was removed in ST0,
CLAUDE.md rule 11). Draw panes through `tools::pane_block` rather than your own
frame, so chrome stays consistent and themeable. Spec: `docs/ux/shell.md` Part 1.

Focus is where the pointer is, and nothing else: exactly one cue on screen, so
the user never has to search for it.

- **Panes.** A pane is a header **rule** row plus content, no frame:
  `─ Title · meta ─── switch ─`. Focused: the rule is `━` in `border_focus` and
  the title is `▸ Title` in bold accent. Unfocused: `─` in `border`, title in
  `text`. The list has no rule; its cue is the selected row (`▸` in accent on
  `selection` when focused; `▸` in `text_muted` when not). In 16 colours and
  `none` a **reverse bar is the focus cue**: the focused list row is reverse +
  bold + `▸`, an unfocused one keeps only the `▸`. The rail's `▸` is accent
  only while the rail has focus. Columns are separated by one `│` in `border`
  (it is also the drag handle for resizing). Content has 1 cell of left
  padding, none on the right.
- Overlays (palette, help, dialogs, Space menu, drawer) own focus; every pane
  underneath draws unfocused. A context menu does not dim.
- Don't invent new border or rule styles (double, rounded, dashed frames) for
  one surface. `┄` is allowed only as the dashed rule inside one pane (between
  a stacked request and response).

**Glyph vocabulary.** Reuse these before adding new ones; a glyph means the same
thing in every tool.

| Glyph | Meaning | Plain fallback |
|---|---|---|
| `▸` | focus marker, selected row, highlighted menu row | n/a |
| `━` / `─` | focused / unfocused pane rule | n/a |
| `‹ ›` | more tabs off-screen (clickable) / clipped line | n/a |
| `·` | separator inside one segment (`^F forward · ^D drop`) | n/a |
| `│` | separator between status segments, deck titles, **lens column separator** | n/a |
| `┄` | dashed rule between a stacked request and response inside one pane | `-` |
| `▏▎▍▌▋▊▉█` | size-bar steps (8 per cell, 4 cells) | `#` |
| `★` / `☆` | a favourite / offered on the highlighted row | `*` / `o` |
| `▀` | minimap cell: two list slices (fg upper, bg lower) | not drawn |
| `▄` | the Map's status bar, one cell per status class (reserved, U8) | worst class in text (`4xx`) |
| `▎` | change mark (merge phase), `warn` | `*` |
| `●` | user row highlight (`highlight.*`); rail proxy dot (`ok`) | n/a |
| `◆` | the open project | n/a |
| `↻` / `✗` / `•` | sending / failed / unsent edits (sub-tab and bench state) | n/a |
| `✓` `!` `✗` | toast level: success / warn / error; `!` also marks an unfocused pane's caveat | n/a |
| `»` | tab character in editor text (`control` token) | n/a |
| `⠋⠙⠹⠸⠼⠴⠦⠧` | spinner (`render_view::SPINNER`) | n/a |
| `N+` | a count capped for speed (never a fake exact number) | n/a |

A new glyph must be single-width in every common terminal font (no emoji, no
Nerd Font icons, no East Asian ambiguous-width symbols), must have a text
fallback for `none` mode if it carries meaning, and goes into this table and
into the UX spec's glyph table. Check `color = "none"` and 16 colours: in 16
colours `border`, `text_muted` and `text_disabled` are all bright black, so one
of them alone can't tell two states apart.

## 5. Layout

The grid (`shell.md` Part 1; brief `docs/design/lens-shell.md`):

```
row 0        context line, one per column (surface)
rows 1..h-2  body: columns separated by one `│`; no frames
row h-1      status line (surface), full width
```

| Terminal width | Columns |
|---|---|
| under 100 | one: the list, or the opened exchange after `Enter` (`Esc` returns); `v` peeks under the list |
| 100 to 149 | two: list (max(56, 48 %)) │ exchange |
| 150 and up | three: rail (17) │ list (62) │ exchange (the rest) |

- **Spend columns, not rows.** A full-width bar costs 1/24 of an 80×24 screen;
  a framed pane costs 2 rows and 4 columns. No tab bar, no sub-tab strips, no
  frames. Fold what says nothing (constant columns become crumbs).
- Request and response: preview = request above response; opened exchange and
  Recast = request left │ response right 50/50 (stack below 80 cells); the peek
  stacks its two briefs under 110 cells. Recast keeps request │ response.
- The **context line** (chip, views, crumbs, filter, chips, count) replaces
  the tab bar, strips and filter row; its items drop as whole units, the count
  never. Editor status (`Ln, Col`, caveat, encoding) lives in the **status
  line** for the focused editor only. Everything on either line is a hit target
  and a palette action.
- **Space menu**: `Space` in non-text contexts plus a text-entry chord (see
  `docs/ux/keybindings.md`; `F8` became the Mode menu in Phase Q); one letter
  runs a visible row; `Esc` closes. Rare actions get a leader letter, not a new
  chord.
- Lens names are working titles kept in one table in code; use them from there.
- **Splits** are per-tool percentages (`Split::Rows` / `Split::Cols`) with
  runtime ratio overrides (`[layout]`). Below 80 columns a `Cols` split becomes
  `Rows` with the same order.
- **Decks** instead of cramped stacks: if a stacked pane would get fewer than 4
  content rows, put the panes in one slot and show their titles as clickable
  tabs in the rule (`tools/deck.rs`).
- **Sizes.** 80×24 is the design target. Check 80×24, 120×40, 160×45 and
  200×60 (60×16 minimum). Below 60×16 show the "terminal too small" state
  rather than a broken layout.
- **Reading order = Tab order:** left to right, then top to bottom (lens: rail,
  list, exchange).
- **Wide screens earn more columns, not more padding.** Add a column (rail,
  exchange beside the list), don't stretch a table to 200 cells of whitespace.
- **Tables:** fixed-width columns for status, method, length, time (right-align
  numbers); the flexible column (path, URL, title) takes the rest and truncates
  with `…` at the end. Keep the column order the same across Proxy, Logger,
  Ritual and Scanner. Lens: Path never drops below 32 cells while an optional
  column remains.
- **Truncate predictably.** Titles shrink in steps (full, short, bare) before the
  rule or border cuts them. Status-line hints give way in the order `shell.md`
  sets out. A key label is never cut in half; context-line items drop whole.
- **Overlays** (palette, dialogs, menus, help) are centred or anchored to what
  they act on, with a `surface` background and a `border_focus` frame (the
  Space menu: a `━` top edge). A context menu doesn't dim the panes; a modal
  overlay does.

## 6. Snappy and fast

HEXE should feel instant. The user presses a key and the screen has already
changed. Performance is part of the design, not a later optimisation.

**Budgets (the default for every surface):**

| Thing | Budget |
|---|---|
| Key or click → visible response | next frame (< 16 ms of UI-thread work) |
| One `render` of the whole screen | < 4 ms at 200×60 in a release build |
| Opening a tool, menu, palette or overlay | next frame, with a `loading…` row if data is pending |
| Anything that may take longer | off the UI thread, with progress shown |

**How to stay inside them:**

- **Draw only what is visible.** Lists and tables render the visible window from
  a scroll offset; don't build `Line`s for 100 000 rows. Editors lay out only
  visible lines. Count with caps (`N+`) instead of scanning everything.
- **No work in render.** Precompute and cache (parsed spans, column widths,
  filtered row indices) in state when the data changes, not every frame.
- **Optimistic local response.** Selection, focus, scrolling, toggling a filter
  chip and typing in a field update state immediately; the engine catches up.
  The user doesn't wait for a round trip to see their own keypress.
- **Stream, don't batch.** Long results (history, Ritual results, scan issues,
  job output) appear as they arrive through coalesced `EngineNotice`s. The first
  row is more important than the last.
- **Coalesce, don't queue.** Bursts (a flood of proxied requests, wheel flicks,
  resize storms) update one counter or one redraw, not one per event.
- **Keep the old picture while the new one loads.** On resize or reflow, keep the
  previous layout on screen until the new one is ready (as Render does) instead
  of flashing blank.
- **Animation is cheap and optional.** A spinner advances on the tick only while
  something is pending, and only when it is visible. No decorative motion: no
  typing effects, wipes, fades or startup banners. They cost time and say
  nothing.
- **Measure.** Add a test with `testkit::cpu` or a timing assert when a surface
  handles large data. Test with 100k history rows and a 10 MiB body.

## 7. Keyboard first (mouse equally good)

A user who never touches the mouse must be able to do everything, quickly. A
user who only uses the mouse must too.

- **Everything is an `Action`.** A new capability gets an action id
  (`tool.verb`), a title in sentence case, a `Category`, a default binding in
  `crates/hexe-tui/assets/keymap.default.toml`, and an entry in the palette.
- **Common things take one key.** In lists and panes, bare keys act on the
  selection (`Enter` open, `/` filter, `.` pivot menu, `Del` remove). Global
  actions use `Ctrl`; `Ctrl+Shift` for less common ones. Don't make a frequent
  action a two-step chord.
- **Consistency across tools.** The same key does the same thing everywhere:
  `Ctrl+R` → Recast, `Ctrl+I` → Ritual, `Esc` back/close, `Tab`/`Shift+Tab` next/
  previous pane, `↑↓`/`PgUp`/`PgDn`/`Home`/`End` move in lists, `?` help,
  `Ctrl+Shift+P` palette. Read `interaction.md` §3 before choosing a default.
- **Alternates for chords terminals swallow.** If a default needs kitty
  (`Ctrl+Shift+…`, `Ctrl+.`), ship a fallback that works everywhere and show both
  (primary first) in help and the palette. Avoid `Alt`-only defaults.
- **Don't trap focus.** `Esc` gets the user out of any mode, overlay or
  field. A modal state says it is modal (title, status bar) and how to leave.
- **Show the key where the action is.** The status bar shows the 3–5 most useful
  keys for the current focus, with the `key` token. Buttons and menu rows show
  their binding at the right. Empty states name the live key with
  `{action.id}` placeholders rather than a hard-coded chord, so a rebinding
  shows up everywhere.
- **Type to act.** Lists with many items support type-to-filter or `/`. The
  palette fuzzy-matches action titles. Fields accept paste.
- **Mouse parity:** every visible control records a hit region; click focuses
  and acts in the same press; wheel scrolls what is under the pointer without
  moving focus; right-click opens the same context menu as the keyboard menu key.

## 8. Users can modify the UI

HEXE's look and feel belongs to the user. Every design choice that is a
*preference* rather than a *correctness rule* should be a setting.

**What already exists (use it, extend it, don't bypass it):**

| Layer | File | What it controls |
|---|---|---|
| Theme | `theme.toml` (`inherits`, `[palette]`, `[ui]`, `[syntax]`, `[severity]`, `[highlight]`) | every colour token, with hex/`c256`/`c16` and bold/italic/underline |
| Keymap | `keymap.toml` (one table per context) | every binding; `[]` unbinds; lists give alternates |
| UI config | `config.toml` `[ui]`, `[mouse]`, `[render]`, … | theme choice, colour depth, key-label style, hover, scroll lines, double-click time |
| Settings tab | edits `config.toml` / `keymap.toml` in place | key-by-key edits that keep comments, validated through the real loader, undoable |

All three files **hot-reload** (~200 ms after save); a bad file keeps the last
good config and shows the loader's message as a toast.

**Rules when you add a surface:**

- **Colours via tokens** only, so `theme.toml` reaches them. A colour the user
  cannot change is a bug.
- **Bindings via the keymap** only, so `keymap.toml` and Settings › Keymap reach
  them. A key handled outside the keymap is a bug.
- **Expose real preferences as config keys**: column visibility and order, a
  split ratio, default view, wrap on/off, timestamp format, density. Give
  each key a default that suits 80×24, document it in `docs/CONFIG.md`, validate
  it in the loader (warn and keep the default on a bad value), make it
  hot-reloadable, and make it editable in Settings.
- **Remember what the user did, quietly.** A changed column width, a chosen deck
  pane or a collapsed group may be saved as per-project state, never as a
  surprise rewrite of `config.toml`. Offer "Save as default" (the Render view's
  pattern) when a session choice should become config.
- **Live preview.** A visual setting changes the screen as soon as it is changed
  in Settings, so the user sees the effect before leaving the field.
- **Customisation can't break legibility.** `Theme::validate()` warns when a
  user theme fails a contrast target; layout settings are clamped so a pane can
  never shrink below its minimum; an unbound essential action (`Esc`, quit,
  palette) stays reachable through the palette.
- **Don't customise correctness.** Raw-byte escaping, scope confirmations and
  "never auto-send" are not preferences.

## 9. Sweet details: the screen answers the hand

Small, immediate reactions are what make HEXE feel alive. Every one of them is
a state change drawn in the next frame, not a timed animation, and every one
has a non-colour form. Rule of thumb: if it can be pressed, it reacts before
it is pressed; if it was pressed, it shows that it was.

**Hover (pointer over a control).** Built in E5 (`interaction.md` §6, §11):
`HitTarget::hoverable` is an allow-list, `Theme::hovered(st)` paints the
`hover` background (underline in 16 colours and `none`).

- Lights up: buttons, tool tabs and sub-tabs, deck titles, filter chips,
  status-bar hints, list and table rows, palette and menu rows, breadcrumb
  crumbs, `‹ ›` and `+` controls.
- **Fields light up too.** A text input, search box, target bar or settings
  value under the pointer gets the `hover` background across its whole width
  (and its placeholder stays readable), so the user sees where a click will put
  the caret. A focused field keeps its focus style; hover never replaces it.
- Never lights up: body text, editor content, pane backgrounds, backdrops,
  disabled rows. Hover never moves focus or selection (exception: a context
  menu row, where hovered = selected).
- A stronger state always wins: selection, active tab, a filled or destructive
  button keep their look under the pointer.
- A new clickable thing is not finished until it is in the allow-list and has a
  hover snapshot (truecolor, 16, `none`).

**Finding injection points.** The reveal is one concept with three entries
(`menu-layout.md` §4): `F9` / `Alt+G`, the pane's context menu or the `Points`
chip, and holding Ctrl while moving the pointer over a request pane.

- On reveal, every candidate is drawn as `OverlayKind::Candidate`: brackets
  `[ ]` plus a dim accent underline, so the request suddenly shows where it can
  be probed without changing a byte.
- The candidate under the pointer or keyboard cursor is hot: inverted
  (`insertion_fg` on `insertion`), and the legend row names it in the taxonomy
  (`param.value  id=7`). Moving the pointer moves the hot point in the same
  frame. Marked points carry a leading `+`.
- A click or `Enter` on the hot point opens the checks menu for exactly that
  context; a no-match says `no checks for <label>`, never an empty menu.
- Ctrl-reveal **latches**: terminals don't report a bare modifier release, so
  it stays until `Esc`, a click outside or leaving the pane. No flicker.
- Status: the keyboard entry, candidate overlays, hot point and legend are
  built (M6); the latched Ctrl-pointer entry is specified but still a
  follow-up. Build it to this description; don't invent a second model.
- The same "reveal on demand" pattern suits other hidden structure: show it
  while asked for, name the thing under the cursor, leave on `Esc`.

**More details worth adding wherever they fit:**

- **Press feedback.** A pressed button draws selected until release;
  destructive buttons act on release, so sliding off cancels.
- **Caret and selection are always visible** in a focused field; an unfocused
  field keeps its selection in a muted form so context is not lost.
- **The thing you acted on stays in view.** After Send to Recast, a filter or a
  delete, the selection lands on the sensible neighbour; lists never jump to
  the top.
- **Arrival is signalled, not forced.** New rows while scrolled away show an
  accent chip (`N new ↓`); a click or `End` follows. Auto-scroll only when the
  user is already at the bottom.
- **Scroll position is legible:** a position indicator in the border
  (`12–40 of 3 120`) and `‹ ›` clip markers for horizontally cut lines.
- **Counts and badges update in place** (`Intercept 3`, `2 pending`), without
  moving their neighbours: reserve the width.
- **Copy confirms** with a toast naming what was copied; a toggle changes its
  own label (`Intercept on` / `Intercept off`), so the control is the feedback.
- **Disabled explains itself:** a disabled row shows its reason where the key
  label would be.
- **Drag affordances:** anything draggable (a splitter, a selection edge) shows
  a grip glyph and a hover state before the drag starts.
- **Matching brackets, the token under the cursor and all its other
  occurrences** may be marked in editors with `match`-family tokens; cheap,
  span-exact and off by a config key.

Each detail still obeys §6 (next frame, no work in render), §7 (a keyboard
form exists) and §8 (its colour is a token; a behaviour some users won't want
is a config key, like `[mouse] hover`).

## 10. Copy: empty states, toasts, hints

The terminal is all typography; the words are the interface.

- **Tone:** plain, calm, second person, sentence case. No exclamation marks, no
  "simply", no jokes in working panes. The witch names are the only flavour.
- **Empty states** (`shell.md` §6): a bold headline that names the state
  (`No traffic yet`, `No request selected`), then at most 2 `text_muted`
  teaching lines naming the next step with live values (`{proxy.listener}`,
  `{recast.send_to}`). Every line fits the pane at 80×24 or wraps at a word.
- **Toasts:** `What happened · next step`, ≤ 44 cells measured with the longest
  key label, a level glyph (`✓ ! ✗`), one at a time, bursts coalesced into a
  count. Durations: Info/Success 4 s, Warn 6 s, Error 8 s.
- **Unavailable is honest.** Say why and what fixes it
  (`engine not built — see docs`, `needs credentials`), never fake data or a
  silent no-op.
- **Numbers:** right-aligned, units always (`69 B`, `1.2 KiB`, `312 ms`), capped
  counts as `N+`.
- **Hints:** `key label` + verb (`^F forward`), joined by ` · `.

## 11. Prove it: tests and checks

- **Snapshots** with `ratatui::backend::TestBackend` + `insta`, through the
  testkit driver (`testkit::driver` — `sized(w, h)`, `keys`, `click`, `wheel`,
  `hover`, `resize`, `notice`) and `testkit::style::{styled_text, plain_text}`
  so tokens, not raw colours, appear in snapshots.
- Snapshot each new surface at **80×24** and **200×60**, in each state from §1,
  and once with `color = "none"` (and 16 colours if it uses state styles).
- **Mouse paths:** a test that clicks, scrolls and right-clicks the new controls
  through the hit map, not only the keyboard.
- **Hostile content:** long URLs, non-UTF-8 bytes, bidi characters, 100k rows,
  a 10 MiB body. Nothing panics, nothing reflows the whole screen.
- **Customisation:** a test that a theme override reaches the new surface and a
  keymap rebinding changes its hint and help line.
- **Real terminal:** run `hexe` in tmux and `tmux capture-pane -p -e` to check
  colours and the mouse (the `drive-the-tui` skill has the recipes). Gate:
  `/gate`.

## 12. Anti-patterns

- Colour literals, or a colour as the only signal of a state.
- A second accent-coloured element that isn't focus or a control.
- Two thick borders, or a focus you cannot find in `none` mode.
- Decorative motion, ASCII-art banners, emoji, Nerd Font icons.
- A blank pane, a spinner with no label, a silent failure.
- Hard-coded key names in copy; a key handled outside the keymap.
- Work in `render`, or a UI-thread wait for disk, network or a subprocess.
- Building rows that aren't visible; exact counts that scan a whole table.
- A preference baked into code instead of a config key or token.
- "Cleaning" raw bytes for display.
- Behaviour wired into one feature that a role or `FieldKind` already owns
  (a feature's own Tab completion, its own path field).

## 13. Review checklist

Use it on your own finished surface, or hand it with the diff to a fresh-eyes
reviewer.

1. Is it obvious what this is and what to do next?
2. Does every key give feedback in the next frame? Is anything slow off-thread
   and streamed?
3. Can every action be done by keyboard and by mouse (click, drag, wheel,
   right-click menu), and is it in the palette and help? Nothing hidden without
   a discoverable path (palette, help, status hint).
4. Same keys, glyphs, colours, layout and words as the other tools?
5. Can the user restyle and rebind it through `theme.toml`, `keymap.toml` and
   Settings? Are real preferences config keys?
6. Does it hold at 80×24 and 200×60, degrade below 60×16, and read in `none`?
7. Is the UX spec updated, with decisions tagged by item id, and does it have a
   tree schema section (rule 10)?
8. Is the tutorial checklist at the end of the UX doc filled in (`none` is
   valid), built in the same item, and is the tutorial test green?

## 14. Tutorial checklist (template)

Every interactive feature's `docs/ux/<feature>.md` ends with this section,
filled in (`none` is a valid answer, an empty section is not). It says what the
tutorial, the first-visit tours, the live tips and the practice list teach about
the feature, so no new surface is one a newcomer can't find.
`docs/ux/tour.md` is the tutorial's spec; `docs/design/tutorial.md` the brief.

```
## Tutorial checklist
- Main tutorial:  none | chapter N, after step M: <lit> · <words> · <completes when>
- First visit:    none | <lens or tool>: <step> · <step> · <step>
- Live tip:       none | <moment> → <one line>
- Practice:       none | <task> · hint: <hint> · done when: <check>
- Last card/help: none | <action id> — <what it does> (never a hard-coded key)
- Data and test:  the steps are in the tutorial data and the tutorial test passes | not needed
```

Name anchors as hit targets the feature's rendering records, completions as an
`Action` or one of the fixed state checks (`tour.md` §6.2), and keys as
`{action.id}` placeholders rather than hard-coded chords: the user decides the
default keymap in one pass, and suggested chords go on the table in
`keybindings.md` §3.11.
