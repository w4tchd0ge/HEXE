# Plugin tabs: UX spec (TV3, TV4, TV5)

Status: spec for review, 2026-11-27. Inputs: `docs/arch/tabs-and-views.md` §1 (D2, D3) and §6.4–6.7 (approved, not redesigned here), `shell.md` (lens L1–L25, classic Part 2, shared Part 3), `theme.md` §3 and §5, `interaction.md` §7–§8, `menu-layout.md`, the Extensions tab (`tools/extensions/`).

Phase tags: **[TV3]** read-only tab (list + detail example, no events), **[TV4]** events, actions, keys, mouse, **[TV5]** runtime add/remove, layout persistence, Rhai views.

Rules this spec obeys: **no new colour token** (every role below maps to an existing one); **no default chord chosen** (keys are `{action.id}` placeholders, suggestions are in the appendix); plugins draw nothing, hexe draws everything from the model; plugin text is untrusted.

## 1. What this is

A plugin view is a top-level tab drawn by one generic `PluginTab` from a model the plugin sends. The user sees four things a built-in tab does not have: a **plugin marker** (who owns this), a **strip/context line** carrying the model's one-line status and actions, **plugin-supplied pane titles** (sanitised) and **fault states** (error, waiting, unsupported). Everything else (lists, focus, scroll, menus, gutters) is the existing behaviour.

## 2. Identity and trust cues [TV3]

The plugin's text can never imitate hexe's chrome: the marker, the plugin name and every state notice are drawn by hexe, outside anything the plugin controls.

**Marker glyph `◇`** (hollow; the project label already uses solid `◆`). `[ui] glyphs = "plain"` falls back to `~`. Plugin titles have `◇` and `~` at the start stripped.

| Place | Form |
|---|---|
| Classic tab bar | ` ◇ Host notes ` (padded like every label; marker + 1 space + title). Inactive `text_muted` (marker too), active `accent_fg` on `accent`, bold; 16 colours reverse + bold; `none` reverse + bold. The marker alone tells it apart in every colour mode. |
| Classic strip (§3.1) | first item `◇ <plugin id>` in `text_muted`: the owner's name, always visible while the tab is active |
| Classic status bar, left | `◇ <plugin>: <Title> › <Pane>`. Give-way: drop `<plugin>: `, then `› <Pane>`, never the marker |
| Lens context line | chip ` ◇ Title ` (`active_tab()`) when no rail; with a rail the chip still shows (a place has no lens, `shell.md` L7 item 1); crumb `<plugin id>` (`text_muted`). Under a hinted lens the chip is the lens and the view item is `◇ Title` (§7) |
| Lens status line, left | same form as classic status bar |
| Palette | row title `Go to <Title>` (the existing form), category column `Plugin · <plugin>`, category glyph `◇` leads the row in `text_muted`. Plugin action rows: `<label>`, category `Plugin · <plugin>`; palette search matches the plugin id |
| Help overlay | one section per active plugin tab: heading `◇ <plugin> · <Title>` in `text_muted` bold; rows are the view's actions with live keys (§5.5); a trailing muted line `Keys suggested by <plugin>` precedes any row whose key is only a suggestion |
| Navigation menu, Space menu | `◇ ` leads the row (§7) |

**Titles.** Sanitised before they reach any chrome: hidden characters (control, bidi, zero-width) become `·` (the project-label rule), runs of whitespace collapse to one space, leading/trailing space trimmed. Cap **32 characters** at registration (more is cut, not refused). Where a title is drawn it has a cell budget; over budget it ends in `…` (never cut mid-word-less glyph pair, single-width cells only; a double-width character that does not fit is dropped and `…` follows). Budgets: tab bar 24 cells (23 + `…`), context line chip 24, status left 20, palette row 40, toast 16. An empty title after sanitising becomes the view id. Two plugin tabs that truncate to the same label are told apart in the status bar, which shows the full title (up to 32).

**Pane titles** (from the model) get the same sanitising, cap 24 characters, drawn inside the pane border/rule where they replace a built-in title. They never carry the marker, so the pane title can't pose as a hexe pane in a screenshot: the strip/context line above always names `◇ <plugin>`.

Colour-mode fallbacks: 16 colours and `none` keep the marker and the `plugin id` crumb; nothing relies on colour. Contrast: only existing token pairs.

## 3. Layout

### 3.1 Classic [TV3]

```
 tab bar
 strip:   ◇ <plugin id> · <model status>                    [ Action ] [ Action ] [ ⋯ ]
 panes    (1–4, the view's split)
 status bar
```

- The **strip** is one row (like the sub-tab strips of `shell.md` §2.1). Left: `◇ <plugin id>` (`text_muted`), then ` · ` (`border`) and the model's one-line status (`text`, spans by role; sanitised; truncates with `…` to a minimum of 12 cells before it drops). Right: action buttons (§5.2). If the model has neither status nor actions the strip still shows `◇ <plugin id>` so the owner is always on screen.
- Panes: the view's `split`. Rows/cols percentages go through `PaneSet`; clamping to minimum pane size, the narrow auto-stack and the gutters (drag, `layout.pane_grow`/`pane_shrink`/`split_toggle`) are the existing rules. Focus: thick `border_focus` border on exactly one pane, `▸ ` and the pane title in `accent` bold, as `theme.md` §5. Focus order is declaration order; `{focus.next}` / `{focus.prev}` move along it.
- Rows given to panes at 80×24: 24 − tab bar − strip − status = 21. A stacked view below 5 content rows per pane (4 panes at 60×16) shows **one pane at a time** (the focused one) with the title meta `pane 2 of 4 · {focus.next}`; the strip and status stay.

### 3.2 Lens [TV3]

```
 context line   ◇ Host notes   host-notes · <model status>                    5 hosts
 pane rule      ─ Title · meta ─                       (focused: ━ ▸ Title)
 pane body
 …
 status line
```

- Frameless, per `shell.md` L5/L6: a header rule per pane, `─` `border` unfocused, `━` `border_focus` with `▸ Title` bold `accent` focused; meta in `text_muted`; the 16-colour and `none` cues are the L6/§5.1 ones (the `▸` and `━` are the second signal).
- **Width levels:** <100 one column, every pane stacked (percentages kept as row shares); 100–149 the view's own split; ≥150 rail (17) + the view's split in the rest. A plugin tab is a place, so the rail draws with no active item (the chip names it); a hinted view sits under its lens and the rail marks that lens.
- **Too short:** same one-pane-at-a-time rule as classic (§3.1) below 4 content rows per pane (60×16 with 3+ panes).
- The context line's **give-way** order (first dropped first): the model's status; crumb `<plugin id>`; action chips from the right (the `[ ⋯ ]` more chip stays last); the count. The chip and the count never drop. The status is a unit: it is shortened with `…` to 12 cells before it drops.
- **Count**: row count of the first List/Table pane (`text` bold; `N+` when clamped; ` of M` never, plugins don't filter here); none when the first pane is Text/KeyValue.
- Pane meta: List/Table `N rows` (`N+ rows` clamped), Text `42%` once scrolled, KeyValue none.

## 4. Widgets [TV3]

Common: each pane draws inside the standard pane chrome (classic border / lens rule). Pane **title** from the declaration/model (sanitised, ≤24 chars); meta as above. Every span is `StyledSpan { text, role }`. Text is shown through the existing escape model: control, bidi and zero-width characters appear as `\xNN` / `\u{…}` in the `escape` token (`warn` + underline); `\t` expands to the next 4-column stop; `\n` inside a cell or list span is shown as the escape `\n` (rows are the model's unit, a span never breaks a row). An unknown role draws as `plain`.

**Row structure [TV4, QA-2540].** A row's text (a list row, a table cell) cannot imitate the row's own structure. Two rules, both the escape model's "show what is there":

- A glyph hexe itself draws as structure inside a pane is shown as its escape, in the `escape` token: the box-drawing block (`│` reads `\u{2502}`), the focus and selection markers `▸` `▶`, the plugin and project markers `◇` `◆`. The ASCII bar `|` and a leading `~` stay as typed: both are ordinary in paths and commands, a row never carries a marker of its own, and the selection marker column is hexe's.
- A run of spaces **inside** one span is one space, so text from traffic (`x.test  99999`) cannot fake a second column. The spaces a span starts or ends with stay (that is how a plugin spaces two spans apart, as `host` + `  3`); columns that must line up belong in a Table.
- Every other blank counts as a space and is drawn as one (QA-2552): the no-break space, the U+2000–U+200A spaces, U+202F, U+205F, the ideographic space U+3000 (two cells wide), the braille blank and the Hangul fillers. A run of them is one space too.

Text and KeyValue panes are not rows and keep their spacing. Copy copies the row as shown.

### 4.1 Role → token map

| Role | truecolor / 256 | 16 colours | `none` |
|---|---|---|---|
| `plain` | `text` | default | plain |
| `muted` | `text_muted` | bright black + the row stays readable (§5.1 rule: not a lone signal) | plain |
| `accent` | `accent` | `c16(accent)` | bold |
| `ok` | `ok` | green | plain |
| `warn` | `warn` | yellow | bold |
| `error` | `danger` | red | bold |
| `heading` | `text` bold | bold | bold |
| `code` | `info` | cyan | plain |

No new token. In `none` mode `ok`/`warn`/`error`/`code` cannot be told apart by colour; hexe does not add glyphs to plugin text, so the author doc (TV5) says: put the meaning in words, never in colour alone. On a **selected** row every span keeps its role colour except `muted`/`plain`, which take `selection_fg`; 16 colours/`none` reverse the row like any list (`theme.md` §5).

### 4.2 List

- One row, one line; a row is a sequence of spans. No wrapping; the row ends in `…` at the pane's inner width (a span cut in the middle keeps its role).
- Marker column 0: `▸ ` on the selected row, two spaces otherwise (the Extensions/History rule). Focused pane: `selection_fg` on `selection`, `▸` bold `accent`. Unfocused pane: the `selection` stays, `▸` in `text_muted`; 16 colours/`none`: no reverse when unfocused, `▸` only (`theme.md` §5.1). Hover: `hover` bg / underline (E5).
- Exactly one selected row once the model has rows (row 0 on first model; kept by row index across model updates, clamped).
- Position cue: the pane meta `N rows`; when rows exceed the pane, the selected position `12/340` right-aligned on the bottom border (classic) or the rule (lens), `text_muted`. No scrollbar.

### 4.3 Table

- Header row (not selectable, always visible): `text_muted` bold, 16 colours bold, `none` bold + underline. Up to 16 columns. Cell text spans by role, one line, `…` at the column's end.
- **Sizing** (computed per model, from the header and the first 200 rows only, so widths do not jump while scrolling): natural width = widest cell (≤40). Gap 2 cells. If the sum fits, the last column takes the spare room. If not, the widest columns shrink first, down to 6 cells (headers truncate with `…`); if it still does not fit, columns drop **whole from the right**, the first column never drops, and the header's last cell reads `+N cols` in `text_muted`. As built it is a count, not a hit target (TV5 fix round: nothing is drawn as a target that does nothing); `Copy row text` copies every cell of the row, dropped columns included. The menu of dropped columns (`Copy <header>`, §5.3) is a follow-up (QA-2570).
- Alignment: left, unless the model's column declares right (`align`; see open question 1). Selected row: as List (marker in column 0, row highlight across every column).
- Row selection/activation, position cue, hover: as List.

### 4.4 Text

- Read-only styled lines; **wraps at word boundaries** (hard-wrap for an unbroken token), continuation lines indented 0 and not marked. No wrap-off in v1.
- Scrolls with `{nav.up}`/`{nav.down}`/`{nav.page_up}`/`{nav.page_down}` (the `[editor]` read-only context, so selection and copy work; **Copy copies what is shown, escapes included**: the `\u{202e}` is copied as text, never as the character).
- Cue: meta `42%` once scrolled (`top` and `end` are not drawn). No cursor, no selection marker of its own.
- Clamped (256 KiB): last line `! cut at 256 KiB` (§4.6).

### 4.5 KeyValue

- Two columns, no header. Label column: `text_muted`, left-aligned, width = longest label capped at 24 and at one third of the pane (min 6); an over-long label ends in `…`. Gap 2. Value: spans by role, wraps at word boundaries under the value column (continuation lines align to it). Rows are not selectable; the pane scrolls like Text and takes focus for that.
- Empty value shows `–` in `text_disabled`.

### 4.6 Truncated model [TV3]

A model the engine clamped (`truncated`) says so inside the pane, never silently: the pane's last row is a fixed notice (not selectable, not scrolled away), in `text_muted` with a leading `!` in `warn` (the L15 caveat glyph):

| Cause | Notice |
|---|---|
| rows > 5000 | `! first 5000 rows shown` |
| text > 256 KiB | `! cut at 256 KiB` |
| cell > 512 bytes | `! long cells cut` (rows keep their `…`) |
| actions > 32 | strip/menu: last menu row `! first 32 actions shown` (muted, disabled look) |
| panes > 4 | the view is refused instead (§6.6) |

The pane meta reads `5000+ rows` in the first case. One notice per pane: rows win over cells.

## 5. States, copy and actions

### 5.1 States and exact copy [TV3 unless tagged]

Voice per `shell.md` §6: headline states the state (bold `text`), up to 2 teaching lines in `text_muted`, no trailing period, no exclamation. `{…}` are live keys. `<plugin>` is the plugin id, sanitised, cap 16 cells.

| State | Where | Copy |
|---|---|---|
| Loading (no model yet) | every pane area (one block, first pane) | `Loading <Title>` / `<plugin> has not sent this view yet` |
| Empty pane (0 rows / 0 lines / 0 pairs) | that pane | `Nothing to show` / `<plugin> sent no <rows\|text\|details> for this pane` |
| Model without panes | body | `Nothing to show` / `<plugin> sent an empty view` |
| **Error** (panic, Rhai budget overrun, fault) | replaces the whole body; strip keeps `◇ <plugin>` and drops status/actions | headline `✗ <plugin> failed` (`danger`, bold) / fault text: sanitised, ≤3 lines of the inner width, `text_muted`, ends `…` when longer; the full text is in Extensions / `{plugin_view.reload} reloads it · {extensions.show} opens Extensions` and buttons `[ Reload plugin ]` `[ Open Extensions ]` (**[TV4]** buttons act; **[TV3]** text only, keys named only if bound) |
| **Waiting** (no answer for 2 s) | the last model stays drawn; strip/context status is replaced by `waiting for <plugin>…` in `warn` (`…` is the second cue); each pane meta gains `stale`; action buttons draw as disabled (reason `<plugin> is not answering`); cleared silently on the next answer. A first-ever model that never arrives: the Loading block's second line becomes `waiting for <plugin>…` | as left |
| **Unsupported widget** | that pane only; pane chrome and title stay | headline `Unsupported widget` / `needs a newer hexe` |
| Tab clamped | §4.6 | |
| Plugin disabled while active **[TV5]** | tab removed, focus to Extensions, row selected on that plugin | toast Info `<plugin> disabled · its tab closed` (≤44 cells with the name capped at 16) |
| Plugin unloaded while active **[TV5]** | same | toast Info `<plugin> unloaded · its tab closed` |
| Plugin reloaded while active **[TV5]** | the tab is re-registered under the same key (new slot, never reused); focus follows to it; no toast. If the key is gone after reload, the unload rule applies | |
| Plugin disabled/unloaded while inactive **[TV5]** | tab disappears; if the user was elsewhere, nothing else changes. The tab bar keeps the active tab visible (window rule) | no toast |
| View refused at registration **[TV3 for the cap/id check, listing TV5]** | no tab; Extensions detail (§8); once per load, Warn toast `<plugin>: N view(s) refused · {extensions.show}` (the plugin name cut to fit 44) | reasons in §8 |

Waiting is state advanced by the tick (the render is pure and reads no clock); a tick that sees the request older than 2 s flips it. The waiting state also refuses new events: no more than one event is ever queued per view (newest select wins; invokes are refused while waiting with the disabled reason above).

### 5.2 Where a view's actions show [TV4]

Up to 32 actions, in the model's order. Every action is an `Action::PluginView { tab, action }` and reaches the user in **five** places, so none is mouse-only or keyboard-only:

1. **Strip / context line buttons.** `[ Label ]`: `text`, brackets `border`, as other buttons; the first button is the view's leading action. They give way from the right as whole buttons; a last `[ ⋯ ]` button (always kept while any action exists) opens the **actions menu** (item 2). Disabled: `text_disabled`; in `none` the reason is the toast on click.
2. **Actions menu** (`{plugin_view.actions}`; the `[ ⋯ ]` button; and the head of the right-click menu, item 3). Title ` <plugin> `; rows in model order: label left, key label right (`key` token), disabled rows in `text_disabled` with the **reason replacing the key label** (menu-layout E3); letters: none (a plugin label's letters collide, and a letter that moves when a plugin renames an action is worse than none: arrows, Enter, click; see open question 3).
3. **Right-click / `{nav.context_menu}` menu** over a row: the plugin's actions first (header row `◇ <plugin>` muted), a separator, then the standard rows (`Copy row text`; `Copy <column>` on a Table cell). Right-click moves the selection to the row first (`interaction.md` §6 rule) which sends one Select event.
4. **Palette**: runtime rows `<label>`, category `Plugin · <plugin>`, live key at the right; disabled rows draw in `text_disabled` with the reason and do nothing on Enter (toast it).
5. **Status-bar hints**: after the pane's top hint, `{plugin_view.actions} actions` (always), then up to two **enabled actions that have a bound key** as `<key> <label>`; labels > 12 cells are cut with `…`. An action with no bound key is never a hint (it has a button). Hints are clickable as usual.

Disabled invoke by any route (button, key, palette, a disabled row of the actions menu or the row menu) toasts Info `◇ <plugin>: <label> unavailable · <reason>` (no reason → `◇ <plugin>: <label> unavailable`). At 44 cells the plugin id is cut first, then the label (each to 4 cells, then the id to its first letter); the reason is cut last.

### 5.3 Suggested keys [TV4]

- Shown exactly like user keys, in the menu, palette, help and hints. In help and the Extensions detail a key that is **only** a suggestion carries a muted `suggested` tag; a key the user rebound shows the user's.
- A suggestion that loses to `[global]`, a pane context (`[list]`, `[editor]`) or a user binding is **not** bound. It stays listed in Extensions (§8) as `✗ <key> → <label>`, reason `taken · used by <action title>` (the winning action's palette title; on its own lines below the row, wrapped, when the pane is too narrow for it) and also in help under the plugin's section as a row `<label> · <key> taken by <action title>` with nothing in the key column. Never silent.
- A suggestion that wins is live only while that plugin tab is the active tab (its own table `[plugin-<plugin>-<view>]` is in the chain only there).

### 5.4 Events and what the user feels [TV4]

- Moving the selection sends **Select** (latest wins; at most one in flight, so holding an arrow key never queues dozens); **Enter**/double-click sends **Activate**; an action sends **Invoke**.
- The model returned replaces the cache; selection is kept by row index, clamped. No spinner: the 2 s waiting state is the only delay cue.
- Effects (only from a user event; rule 9 holds): `SendToRecast` opens a preloaded Recast tab and toasts the standard `Sent to Recast #N · {recast.switch_to} shows it` (never auto-sends); `OpenExchange` opens it in Proxy history/Traffic as Pivot's Open request does; `EmitFinding` toasts `Finding recorded · {findings.show}`; `Notify` shows the plugin's text as a toast prefixed `◇ <plugin>: ` (Info, text sanitised, cut at 44 cells). Every toast about a plugin starts with the marker and its id.

### 5.5 Help overlay [TV4]

Per plugin tab, one section (§2): `◇ <plugin> · <Title>` then rows `key  label` from the live keymap plus rows for actions without a key shown with a muted `no key` and their button location, so nothing is discoverable only by guessing.

## 6. Mouse [TV3 hit targets, TV4 behaviour]

All through hit targets the render records (`HitTarget::Row`, `HitTarget::Button(Action::PluginView{..})`, `HitTarget::Pane`, `HitTarget::PaneGutter`); no new mouse path.

| Gesture | Result |
|---|---|
| Click row (List/Table) | focus the pane, select the row, Select event |
| Double-click row, or `Enter` | Activate event |
| Click pane (Text/KeyValue/empty area) | focus it |
| Wheel over a pane | scrolls the viewport 3 lines (existing `scroll_lines`), does not move the selection; over the strip/tab bar as built |
| Right-click | focus + select under pointer, open the §5.2 item 3 menu; on a non-row area (Text/KeyValue, strip) the menu holds the plugin's actions and `Copy` only |
| Click `[ Label ]` / `[ ⋯ ]` | Invoke / open menu; a disabled button toasts its reason |
| Click `+N cols` | nothing: the cell is a count, not a target (as built; the menu of dropped columns is a follow-up, QA-2570) |
| Drag a gutter | resize; persisted in `[layout.plugin-<plugin>-<view>]` **[TV5]** (identical to other tools, `ratio` of the first pane) |
| Hover | `hover` bg (underline in 16/`none`) on rows, buttons, menu rows; no tooltip |
| Click Error pane buttons | `[ Reload plugin ]` = `plugin_view.reload`; `[ Open Extensions ]` = `extensions.show` |

Keyboard parity: arrows/PageUp/PageDown/Home/End (the `[list]` context) move the selection; `Enter` Activate; `{nav.context_menu}` the row menu; `{plugin_view.actions}` the actions menu; `{focus.next}` pane; every action by palette. Nothing is mouse-only.

## 7. Lens shell placement [TV3 places, TV4 interaction]

- **Place by default (D2).** Navigation menu (`shell.go_menu`): a muted `Plugins` heading after the `Extensions` row in the right column, then one row per plugin tab: `◇ <Title>` (`text`) and the plugin id right-aligned in `text_muted`. **No letter** (a plugin title cannot be guaranteed a unique letter; same reason as §5.2): the row is reached by arrows/Tab, click or Enter. Up to 4 rows; more show a last row `+N more` that opens the palette. At 60×16 the block gives way after `Learn`, as a whole, the heading going with it; the palette still lists every plugin tab as `Go to <Title>`.
- **Space menu**: when a plugin tab is active, a last group `◇ <plugin>` listing that view's actions (no letters, §5.2); other tabs: no plugin rows.
- **Rail**: a place is not in the rail; no count, no bench item. A `lens_hint` view does not change the rail's count for that lens.
- **Hinted view.** `lens_hint = "Traffic"` (or Held, Map, Findings, Signals, Jobs, Apprentice) adds the item `◇ Title` **last** in that lens's view switcher (`shell.md` L7 item 2; `active_subtab()` when active, `text_muted` otherwise; state markers none). Selecting it runs the same `Go to <Title>` action, so the keymap and palette have one route. In it: chip = the lens (no rail) or nothing (rail names the lens); switcher group; then crumb `<plugin id>`; filter prompt **none** (plugin models are not filterable by hexe); count as §3.2. Give-way: after the switcher collapses to the active view (a `◇` view collapses with the rest), the plugin crumb goes before any built-in crumb. An unknown `lens_hint` is ignored (the view is a place) and noted in Extensions (§8).
- **Classic shell**: tab appended after the 16 built-ins; the tab bar's `‹ ›` window and the wheel stepping apply unchanged; `tab.select.N` never targets a plugin tab (it numbers built-ins only). Plugin tabs are reached by Next/Previous tab, click, palette (`Go to <Title>`), and the navigation menu's `Plugins` block (also in classic; same rows).
- **Sizes.** 60×16: one pane at a time (§3.1), strip/context line: marker + status only (buttons give way to `[ ⋯ ]`). 80×24: mockups below. ≥150 lens: rail 17 + body.

## 8. Extensions tab additions [TV3 views list, TV4 keys, TV5 refused/reloads]

The existing detail pane (id, version, api, source, state, surfaces, description, fault, activity) gains, **after `surfaces` and before the description**, a `views` block when the plugin registered any. Same label style (`text_muted` labels, `text` values, 9-cell label column).

```
views     ◇ hosts       Host notes      2 panes · place
          ◇ audit       Audit trail     1 pane  · in Findings
          ✗ bad id!     refused         bad id (use a-z, 0-9, _ up to 32)
keys      r → Refresh                   suggested
          ✗ x → Export                  taken · used by Go to Extensions
```

- A view row: `◇ <view id>`, title, `N panes`, `place` or `in <Lens>` (hint honoured). The row is a hit target: click or `{nav.confirm}` on it runs `Go to <Title>` (disabled with reason `plugin is disabled` when it is not enabled).
- A refused view: `✗` in `danger`, id sanitised, reason text exact: `bad id (use a-z, 0-9, _ up to 32)`; `too many views (8 per plugin)`; `too many plugin tabs (32)`; `no panes`; `more than 4 panes`; `unknown pane widget` (never: unknown widgets show the placeholder). A `lens_hint` the build does not know is **not** a refusal: the row reads `place · lens "<hint>" unknown` in `text_muted`.
- Keys: each suggested key with its action label; won keys end `suggested` (or `yours` when the user rebound), lost keys `✗ <key> → <label>` in `text_muted` + the reason `taken · used by <action title>`.
- A faulted plugin's `fault:` line already shows; the views block shows its views as `◇ <id> … error pane` while the tab exists.
- The list row of a plugin that has tabs gains nothing (state first, name fills), keeping the row layout.
- `extensions.reload` / `.disable` / `.unload` keep their meaning; a reload keeps the active tab (§5.1).

## 9. Mockups

Elided rows are marked `⋮`; the real frame is 24 rows, panes fill the gap. Plugin `host-notes`, view `hosts` titled `Host notes`. Focused pane drawn thick. Active tab/lens chip is an accent block (not drawn).

### 9.1 List + detail, classic, 80×24 [TV3]

```
‹ Comparer  Logger  Findings  Tools  Oracle  Canary  Extensions  Settings  ◇ Host notes
 ◇ host-notes · 5 hosts, 2 flagged                            [ Refresh ] [ Add note ] [ ⋯ ]
┏━ ▸ Hosts · 5 rows ━━━━━━━━━━━━━┓╭─ Notes ─────────────────────────────────────────────╮
┃▸ api.shop.test               3 ┃│ host     api.shop.test                              │
┃  www.shop.test               1 ┃│ scope    in scope                                    │
┃  cdn.shop.test               0 ┃│ notes    3                                           │
┃  admin.shop.test             2 ┃│                                                      │
┃  mail.shop.test              0 ┃│ 1  token in the URL of /v1/export                    │
┃                                ┃│ 2  CORS allows any origin                            │
┃                                ┃│ 3  old build id leaks in /health                     │
⋮                                                                      (rows 11–21 empty)
 ◇ host-notes: Host notes › Hosts │ Intercept off            ↵ open · ⋯ actions · ^P palette
```

### 9.2 List + detail, lens, 80×24 (<100: stacked) [TV3]

```
  ◇ Host notes   host-notes · 2 flagged                                          5 hosts
━ ▸ Hosts · 5 rows ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━
▸ api.shop.test                                                                      3
  www.shop.test                                                                      1
  cdn.shop.test                                                                      0
  admin.shop.test                                                                    2
─ Notes ───────────────────────────────────────────────────────────────────────────────
 host     api.shop.test
 scope    in scope
 1  token in the URL of /v1/export
⋮
 ◇ host-notes: Host notes › Hosts │ Intercept off      ↵ open · ⋯ actions · ^P palette
```

### 9.3 List + detail, lens, 160 wide (rail + split) [TV3]

```
 Traffic        23 │  ◇ Host notes   host-notes · 2 flagged                                    5 hosts
 Held            0 │ ━ ▸ Hosts · 5 rows ━━━━━━━━━━━━━━━━━━━━━━━┓─ Notes ─────────────────────────────
 Map             1 │ ▸ api.shop.test                         3 │ host     api.shop.test
 Findings        0 │   www.shop.test                         1 │ scope    in scope
 Signals         0 │   cdn.shop.test                         0 │ 1  token in the URL of /v1/export
 Jobs            0 │   admin.shop.test                       2 │ 2  CORS allows any origin
 Apprentice      2 │
 ⋮
```

(The rail names no active lens: this is a place. The two panes are the 40/60 split; the gutter is draggable.)

### 9.4 Table pane (classic, 120 wide excerpt) [TV3]

```
 ◇ host-notes · 5 hosts, 2 flagged                                    [ Refresh ] [ Add note ] [ ⋯ ]
┏━ ▸ Hosts · 5 rows ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┓
┃  Host              Open ports   Last seen         Owner                          Flag +1 cols ┃
┃▸ api.shop.test     3            2026-11-27 09:14  platform                       yes           ┃
┃  www.shop.test     1            2026-11-27 09:02  web                            –             ┃
┃  admin.shop.test   2            2026-11-26 17:40  platform                       yes           ┃
```

At 80 cols the same table drops `Owner` (`+1 cols` in the header's last cell); the first column never drops.

### 9.5 Error pane, classic, 80×24 [TV3]

```
‹ Comparer  Logger  Findings  Tools  Oracle  Canary  Extensions  Settings  ◇ Host notes
 ◇ host-notes
╭─ Host notes ─────────────────────────────────────────────────────────────────────────╮
│                                                                                      │
│ ✗ host-notes failed                                                                  │
│ panic: index out of bounds: the len is 3 but the index is 7                          │
│                                                                                      │
│ {plugin_view.reload} reloads it · {extensions.show} opens Extensions                 │
│ [ Reload plugin ]  [ Open Extensions ]                                               │
⋮
 ◇ host-notes: Host notes │ Intercept off                            ⋯ · ^P palette
```

(Placeholders resolve to live key labels; unbound ones read the palette route, `shell.md` hint rule 2. The frame is the body, not a pane: one plain border, since nothing inside it is focusable but the two buttons.)

### 9.6 Waiting (excerpt: strip and top of the list) [TV3]

```
 ◇ host-notes · waiting for host-notes…                       [ Refresh ] [ Add note ] [ ⋯ ]
┏━ ▸ Hosts · stale ━━━━━━━━━━━━━┓╭─ Notes · stale ─────────────────────────────────────╮
┃▸ api.shop.test               3 ┃│ host     api.shop.test                              │
```

(`waiting for host-notes…` in `warn`; the three buttons in `text_disabled`.) With no model ever received, the first pane shows `Loading Host notes` / `waiting for host-notes…`.

### 9.7 Unsupported widget (excerpt) [TV3]

```
┏━ ▸ Hosts · 5 rows ━━━━━━━━━━━━━┓╭─ Graph ─────────────────────────────────────────────╮
┃▸ api.shop.test               3 ┃│                                                      │
┃  www.shop.test               1 ┃│ Unsupported widget                                   │
┃                                ┃│ needs a newer hexe                                   │
```

## 10. Open questions for the user

1. **Right-aligned table columns.** The approved model has no `align` on a column. Recommendation: add an optional `align = right` to the column decl in `ViewModel` (view API v1, one field, defaults left); until then every column is left-aligned and numbers do not line up.
2. **Plugin action keys in the Space and navigation menus.** Recommendation: no letters (§5.2, §7): stable, never collide; the cost is arrow/click reach for those rows.
3. **Plugin tab counts in the lens rail.** Recommendation: none in this version (a place has no rail row; a hinted view does not alter its lens's count): a plugin could otherwise forge a number in hexe's chrome.
4. **`tab.select.N` for plugin tabs.** Recommendation: none; the numbers stay frozen (`shell.md` §2) and plugin tabs are reached by Next/Previous, click, palette and the navigation menu's `Plugins` block.
5. **Waiting copy under a faulted native call.** `waiting for <plugin>…` never ends by itself if the native call never returns (design §6.6). Recommendation: after 30 s the strip adds `· {extensions.show} to disable` (not a kill; honest about it). Needs the user's go because it names a limit.

## 11. Where the approved design pushes against a UX rule

- **D3 (`[plugin-<plugin>-<view>]`) and the "actions are bindable" rule.** `Action::PluginView` is "not bindable as such" (design §6.7): a user who wants to bind a plugin action to a key does so in the plugin's table with the action id; the table name makes this possible, but `keymap.toml` linting cannot validate the action list until the plugin is loaded. Spec §5.3 lists unresolved bindings in Extensions instead of failing the load.
- **Lens L19 ("one highlighted letter per row").** Plugin rows have none (§5.2, §7); the uniqueness lint for menu letters must skip plugin rows.
- **Design §6.5 "titles come from the model"** versus identity: a model could change a title on every update to impersonate hexe chrome. Spec: the tab title is the **view spec's** title (registration time); only pane titles come from the model, sanitised, never carrying the marker.

## Appendix: suggested provisional chords (not a decision)

For `docs/ux/keybindings.md` §3.11, the user's later keymap pass. No default is chosen by this spec.

| Action id | Meaning | Suggestion | Known conflicts |
|---|---|---|---|
| `plugin_view.actions` | open the active plugin view's actions menu | `F6`? | `nav.context_menu` is `Shift+F10`/`Menu`/`Alt+M`; `F6` unused in `[list]` as far as checked, but pane-cycling in some terminals; alternative `alt+a` (no Alt default rule: would need a non-Alt primary) |
| `plugin_view.reload` | reload the plugin that owns the active tab | none (the error pane has the `[ Reload plugin ]` button; `extensions.reload` is `r` inside Extensions) | none |
| Plugin-suggested keys | per plugin table `[plugin-<plugin>-<view>]` | plugin's own | lose to `[global]` and pane contexts by rule (§5.3) |

Existing actions reused, no new chord: `extensions.show`, `nav.context_menu`, `nav.confirm`, `focus.next`/`focus.prev`, `layout.pane_grow`/`pane_shrink`/`split_toggle`, `shell.go_menu`, `findings.show`, `tutorial.*`.

## As built: TV4 (interaction), 2026-11-27

What differs from the sections above, and why. The design note has the same list (`docs/arch/tabs-and-views.md` §6.7 "As built (TV4)").

- **§5.1 Error pane.** The line reads `<key> reloads it · <key> opens Extensions`, each part only when its action has a key; with neither bound there is no key line. `[ Reload plugin ] [ Open Extensions ]` are always there and act.
- **§5.1 Waiting.** Selections still go out (the engine keeps the newest); `Activate` and every action are refused with the one line `◇ <plugin>: not answering` (the label is left out so the reason is never cut at 44 cells); a disabled row's reason in the menus reads `<plugin> is not answering`. The strip gives the notice its full width while waiting; the buttons, which cannot run, give way to `[ ⋯ ]`. After 30 s the strip adds `· <key> opens Extensions to disable it` (`· open Extensions to disable it` when no key is bound): question 5 of §10, built as recommended.
- **§5.2 item 2.** The actions menu has no title bar of its own: its first row is the muted heading `◇ <plugin>` (`~ <plugin>` in plain glyphs), the same as in the row menu.
- **§5.2 item 4.** A disabled palette row reads `<label> (unavailable · <reason>)`; choosing it toasts the reason.
- **§5.2 item 5.** The status bar shows `{plugin_view.actions} actions` when that action has a key. Per-action hints are not built (the status bar's hints carry static verbs).
- **§5.3.** In Extensions a lost key reads `✗ <key> → <label>  taken · used by <action title>`; in the help it is a row `<label> · <key> taken by <action title>` with no key in the key column (fix round: a key there read as bound), and the section's first row says `Keys here are the plugin's suggestions · yours win` while any key is a suggestion. A user binding for an action the view does not have reads `? <key> → <id>  unresolved`. In a pane too narrow for a reason, the reason wraps on the lines below its row.
- **Toasts (fix round, QA-2551).** Every toast about a plugin starts `◇ <plugin>: ` (`~` in plain glyphs): `◇ <plugin>: <label> unavailable · <reason>`, `◇ <plugin>: not answering`, `◇ <plugin>: no actions · it offers none`, `◇ <plugin>: reloading…`, `◇ <plugin>: busy · not run, try again`, `◇ <plugin>: N view(s) refused · <key>`. A disabled row of the actions menu or the row menu, chosen anyway, says the same toast as the button. (TV4 closed the menu there. **Superseded by TV5:** the menu stays open, as for every disabled row, `interaction.md` §8 item 6.)
- **Demo plugin (fix round).** `Hosts seen` suggests `n` and `s` only. Its third action has no key: `g` always lost to the list's Move to top, so every user who loaded the demo met a `taken` row and the `plugin-key-lost` tip.
- **§5.4.** `EmitFinding` toasts `◇ <plugin>: finding draft · <title>` (with the key for Extensions when bound): the draft is in the Extensions activity log, not in Findings, so `Finding recorded` would be false. One Recast tab and one exchange per answer.
- **§4.4 Text.** Text and KeyValue panes stay in the `[list]` context and have no selection; `editor.copy` copies the whole pane as shown, a list or table the selected row. Drag selection needs the editor widget and is left.
- **§7 Space menu.** No plugin group; plain `Space` opens the Space menu on a plugin tab (QA-2541).
- **§2 Help overlay.** One section for the plugin tab under the overlay (not for every plugin tab).

## As built: TV5 (lifecycle and polish), 2026-11-27

What differs from the sections above, and why. The design note has the engineering side (`docs/arch/tabs-and-views.md` §6.9).

- **§5.1 Lifecycle rows.** Load, Enable, Disable, Reload and Unload are in the Extensions tab (keys, row menu) and in the palette on every tab. On a plugin tab the last four act on the plugin that owns the tab; in the Extensions tab on its selected row; from any other tab they act on nothing (fix round, QA-2585: the row selected in Extensions is not on screen there): Extensions is shown, its selection untouched, and a toast says `<Command>: select a plugin here first`. `Load plugins` runs in place. The toasts read `◇ <plugin>: disabled · its tab closed` and `◇ <plugin>: unloaded · its tab closed` (the marker and `:` as every toast about a plugin since TV4; `stopped · its tab closed` when the tab went without the user asking). Extensions takes the focus with that plugin's row selected. A reload replaces the tab under the same key, keeps the focus on it and says nothing but the tab's own `reloading…`.
- **New state: `LOADING`.** A plugin whose `register` has not returned is listed `◌ LOADING` (`warn`). Enable, Disable and Reload of it answer `◇ <plugin>: busy · still starting` (fix round: attributed like every toast about a plugin, `~` in plain glyphs, the id cut as `attributed` cuts it); its menu rows are disabled with `still starting`; Unload removes it. Not in the spec; it is the "busy" state QA-2534 asked for.
- **Reload** is offered for every enabled or faulted plugin (TV4: only for a faulted one): it is how an edited script is read again, and the row menu says so (`Reload plugin   re-read scripts`, the note muted in the key column). On a `DISABLED` plugin the row is disabled with `enable first` and the key says `Reload plugin: enable first` (fix round). A reload or an enable whose `register` fails leaves the plugin `FAULTED` with the reason (QA-2581).
- **`LOADING` in plain glyphs** is `~ LOADING` (`◌` otherwise); with no colour the state word carries the meaning (snapshots at 60×16, 90×24 and `none`).
- **§5.2 item 5, status-bar hints.** Still `{plugin_view.actions} actions` only. **Per-action hints are not built:** the status bar's hints are `&'static` verb tables per tool, read on every frame; a plugin's labels are runtime strings, so this needs the hint type changed for all tools. Every action stays reachable in five places (button, actions menu, row menu, palette, Space menu).
- **§5.2 disabled invoke, toast order (TV4 re-check).** `◇ <plugin>: <label> · <reason>`; the word `unavailable` is said only when the model gives no reason. At 44 cells the label is cut first (to 4 cells), then the plugin id (to 4, then to its first letter), the reason last. The demo's own case fits whole at 44 (`◇ hexe.demo: Note this host · select a host` is 43 cells); the cut form `◇ hexe.demo: Note this ho… · select a host` is what a 42-cell budget gives, and is pinned by a test of the same builder.
- **Disabled menu rows.** A plugin's disabled row keeps the menu open and toasts the attributed reason (it can be highlighted, so the keyboard reaches it). This is the built-in rule (a disabled row toasts `<Label>: <reason>` and the menu stays), recorded in `interaction.md` §8 item 6 (Context menus, "Disabled rows"). TV4 closed the menu.
- **§4.3 `+N cols`.** The header cell is drawn; **its menu is not built.** It needs an action that copies one cell of a dropped column (`Action` carries no free text; a new variant with palette, keymap and tutorial wiring) and was left for a follow-up. `Copy row text` copies every cell of the row, dropped columns included.
- **§4.4 Drag selection in text panes: not built.** Text and KeyValue panes are drawn from cells, not by the editor widget that owns selections (caret, anchors, token-aware expansion, the selection overlay). Reusing it would mean a second widget kind in the tab; copying the whole pane (`editor.copy`) and the row menu's `Copy pane text` stay.
- **§6 Gutters.** The stacked lens form has its gutter (the lower pane's header rule); a drag and the layout keys resize the form on screen. Both forms persist: `[layout.plugin-<plugin>-<view>.main]` and `….stacked`, a `tree` each (the spec's `ratio` of the first pane became the tree every tree-backed view saves).
- **§6 Actions menu.** Opens under `[ ⋯ ]` by every route (QA-2562).
- **§7 Navigation menu.** The `Plugins` heading stands (with a blank row before it, like `Learn` and `Bench`). The give-way is by screen height: below 20 rows the block is left out whole.
- **§7 Space menu.** On a plugin tab the view's actions close the App column under `◇ <plugin>`: four at most, then `+N more`, which opens the actions menu. No letters. A disabled row's reason shows where it fits whole; chosen, it toasts the attributed reason and the menu stays.
- **§7 Hinted view.** The item `◇ Title` is the last of the lens's view switcher on every tab of that lens, and the hinted tab counts as that lens for the rail and the lens menu. **On the hinted tab itself the context line stays the tab's own** (chip `◇ Title`, the plugin id): the lens's switcher is not drawn there, because the tab's row 0 is its own (runtime title, marker, status, buttons, count) and the shared context line's chip is static. **Fix round:** the line names the lens in a crumb right after the chip, `in <Lens>` (`in ` muted, the name in `text`): ` ◇ Host notes  in Findings   host-notes · 5 hosts, 2 flagged … 5` at 80 columns. The crumb is a hit target that runs the lens's `Go to <Lens>` action; by keyboard `{shell.go_menu}` lists the lens from the hinted tab. Give-way on that line: the status, the plugin id, the action buttons down to `[ ⋯ ]`, then the crumb (whole), never the title before it and never the count. At every width hexe draws (60 columns and up) the crumb fits. The rail and the lens menu lead back too.
- **§8 Extensions.** A hinted view reads `in <Lens>`. View rows are hit targets while no line above them wraps (the detail pane wraps long lines, so in a narrow pane only `Enter` works); `Enter` on a plugin goes to its first view. With several views the others are reached by click, the navigation menu or the palette.
- **§2 Settings › Keymap picker: not built.** The picker edits hexe's own action tables; a plugin's table has action ids only the loaded plugin knows. Plugin tables are edited in `keymap.toml` and shown in Extensions and in the help overlay.
- **Rhai views.** Same model, as maps (author guide: `docs/PLUGIN_VIEWS.md`). A malformed declaration is a refused row in the views block (`✗ <id>  refused · malformed: no `panes``); a malformed model is the error pane.
- **QA-2561.** The tour card says `~` where the tab shows `~`. Its tail under `[ ⋯ ]` could not be reproduced as wrong; a test pins it at 80, 120 and 160 columns with the demo's three buttons.
- **Debug aids (fix round).** The two plugins `HEXE_DEMO_PLUGINS=faulty` adds say what they are: names `Demo faults (HEXE_DEMO_PLUGINS)` and `Demo slow start (HEXE_DEMO_PLUGINS)`, tab titles `Fault states · test aid` and `Slow start · test aid`, and each view starts with a `warn` line (`Test aid · panics and stalls on purpose`, `Test aid · slow to register on purpose`).
- **Closed-tab toast (fix round, review item 6): unchanged.** Naming where the focus went does not fit the 44-cell toast budget (§5.1): `◇ <plugin>: unloaded · its tab closed` is 30 cells plus the id, and the shortest addition that names the place (` → Extensions`) is 13, so only a one-letter id would keep both. The toast stays as it is; Extensions takes the focus with the plugin's row selected and the status line names the tab.

## Review: TV3 (read-only tab), 2026-11-27

**Verdict: sign off after must-fixes.** Identity cues, the widgets, the states and the layouts follow the spec. Snapshots carry no colour, so the role→token map was checked in `text.rs:157-179`; it matches §4.1. A plugin cannot pass as chrome: titles lose a leading `◇`/`~`/`◆`, and the strip, chip and status path are hexe-drawn.

Deviations accepted: List context for text panes and `\x0a` in a row; whole-body loading; kept views on a fault; `&str` titles. Deferred as the spec's tags say: text selection/copy (TV4); the `Plugins` heading, Extensions view-row hit targets, the `<plugin>: ` give-way and the stacked-lens gutters (TV4/TV5).

1. **must-fix** `plugin_error_*` (all sizes). The copy reads "Open Extensions and reload the plugin there", with no key. Spec §5.1 wants "`{extensions.show}` opens Extensions", with the key resolved from the live keymap. If `extensions.show` is bound, use `{extensions.show} opens Extensions · reload the plugin there`. If it is unbound, keep the current text. Add a snapshot for each case. — fixed (the key was already read from the live keymap; `extensions.show` has no default binding outside the menus, so the default snapshots show the unbound text. Added `plugin_error_bound_classic_80x24` and `plugin_error_bound_lens_80x24` with a user binding.)
2. **must-fix** `plugin_table_classic_80x24`. The last column ("Region", "eu-west") touches the right border. Keep 1 cell of padding inside the border, dropping or shortening a column first. The lens form is correct. — fixed (classic only: one cell kept before the border; the columns shrink first)
3. **should-fix** `app_quick.rs:181`. The navigation menu lists every plugin tab. Spec §7 caps it at 4 rows plus `+N more`, which opens the palette. With up to 32 tabs the menu overflows 80×24. — fixed (`+N more` runs `app.palette`)
4. **should-fix** `status_bar.rs:1700`. The status-left name is `◇ <id>: <Title>` at full length. Spec §2 caps the title at 20 cells with `…`. The pane crumb is also dropped before `<plugin>: ` (`plugin_list_detail_lens_80x24` shows `Host notes` with no `› Hosts`). The spec's order is the reverse, so drop `<plugin>: ` first. — fixed (title cut to 20 cells; `<plugin>: ` goes whenever the row cannot keep the pane beside the full name. Under the lens shell the pane still gives way to a pinned hint, L12, so at 80×24 the freed room goes to `F8 mode` and the line reads `◇ Host notes`; `◇ Host notes › Hosts` shows at 86–93 cells, for one. Never `<plugin>: ` without the pane.)
5. **should-fix** `extensions_views_100x24`. The refused-views toast reads "2 views refused" with no key. Spec: `<plugin>: N view(s) refused · {extensions.show}`. Show the key, or cut the name before the key. — fixed (the key was already there when bound; now the name is cut before the key at 44 cells, tested with and without a binding)
6. **should-fix** `plugin_truncated_lens_80x24`. The position reads `1/5000` beside the `5000+ rows` meta. Make it `1/5000+`. The context-line count repeats the pane meta ("5000+ rows" and "5 rows"). Spec §3.2 wants a bare bold `N`/`N+`. — fixed
7. **should-fix** Add a 60×16 snapshot with 3 or more panes, classic and lens. `a_short_terminal_shows_one_pane_at_a_time` exists but nothing pins the rendered `pane 2 of 4 · {focus.next}` meta. — fixed (`plugin_one_pane_classic_60x16`, `plugin_one_pane_lens_60x16`)
8. **defer TV4** `plugin_waiting_*`: disabled action buttons and the `<plugin> is not answering` reason. — deferred to TV4

Keyboard and palette: the palette lists `◇ Plugin · <plugin>: Go to <Title>`, and the tab is reached by Next/Previous tab and the navigation menu. Enough for TV3. Nothing is due on the Tutorial checklist in TV3. `tour.md` §18 and the TV4 tour are still owed.

Re-check wanted for items 1 and 4 after the fix round.

## Review: TV4 (interaction), 2026-11-27

**Verdict: sign off after must-fixes.** Actions reach all five places, and no action is mouse-only or keyboard-only. Toasts carry `◇ <plugin>:`, the Extensions block and help are legible, and the docs name no default key. Read from snapshots, code and the tutorial data only (nothing was built or run). Mouse is judged from the test names only: no test was found for double-click, wheel or gutter drag, so those rows of §6 are unconfirmed.

1. **must-fix** `assets/tutorial/tours.toml` plugin-tab: the checklist "First visit" row promises three steps and a Press on `plugin_view.actions`. The data is one look card. Rewrite the row to match the data and name the QA-2304 look-only rule, or build the steps. — fixed (the one look card stays; the checklist row now describes it and names the QA-2304 rule)
2. **must-fix** The checklist says the Last card/help row is TV5's but the row is filled in. Say which part is built now, or mark it deferred. — fixed (the row says what is built now, the help section, and what is TV5's, the last card)
3. **must-fix** `tools/plugin_tab/mod.rs:436-441`: `<label> unavailable · <reason>` is plugin text in an unattributed toast. Make it `◇ <plugin>: <label> unavailable · <reason>`, ellipsized as `app.rs` `attributed` does. — fixed (QA-2551: `◇ <plugin>: <label> unavailable · <reason>`, also from a disabled menu row; the id is cut first, then the label, the reason last; `~` in plain glyphs. The other toasts that name a plugin, not answering, no actions, reloading, busy, views refused, tab not added, carry the marker too)
4. **must-fix** The demo's `g` suggestion loses to the list's Go to top. Every user who loads it gets a `plugin-key-lost` tip and a `✗ g` row. Drop `g` from the shipped demo and keep it in a test fixture. — fixed (the demo suggests `n` and `s`; the losing `g` lives on in the tests' `keyed_spec` fixture)
5. **should-fix** `extensions_keys_block_lens_80x24`: the reasons are cut to `taken · us…` and `taken…`, so the winner is lost. Drop the `suggested` tag column at narrow widths or wrap, so `used by <title>` stays whole. — fixed (a reason that does not fit beside its key wraps on the lines below it, whole, at every width)
6. **should-fix** `plugin_help_classic_100x40`: a lost key prints `g` at the right edge with `not bound` below it, which reads as bound. Drop the key from the right and put it in the text: `Export · g taken by Move to top`. Add a line under the section heading saying these keys are the plugin's suggestions. — fixed (`Export · g taken by Move to top`, nothing in the key column, no `not bound`; first row `Keys here are the plugin's suggestions · yours win`)
7. **should-fix** `tips.toml` plugin-key-lost: spec copy names `<plugin>`. Tips are static, so accept the generic wording and fix the spec line. — fixed (the checklist's Live tip row has the generic wording)
8. **should-fix** The actions-menu heading uses `◇` in plain glyphs. Use `marker()`. — fixed (the tab is told the theme's marker before every action; headings and toasts use it)
9. **defer TV5** Per-action status hints, the `+N cols` menu, drag selection in text panes, the Space-menu plugin group (a spec row, so TV5 must build it), plugin contexts in the Settings › Keymap picker. — deferred to TV5

Accepted: key hints on the view spec only; effects kept only for Activate/Invoke/Input answers; the `finding draft` toast; one Recast tab and one exchange per answer; the Settings › Tutorial snapshot changes.

User decisions (recommendations): keep the demo's `n` and `s` suggestions (a plugin's overridable suggestions, shown everywhere, no hidden sequence); ship `plugin_view.actions` unbound, as built.

Re-check wanted for items 3 and 4 after the fix round.

Fix round notes. At 44 cells a toast with a long plugin id, a long label and a long reason keeps little of the first two (`◇ hex…: Note th… unavailable · select a host`): the order (id, label, reason last) is the brief's; dropping the word `unavailable` would give the names more room and is left for the re-check to decide. Also fixed in this round from the QA review: QA-2552 (every Unicode blank in a row is one space) and QA-2553 (a plugin stuck in `register` no longer stops the other plugins' view list and models).

## Review: TV5 (lifecycle and polish), 2026-11-27

Read from the docs, the snapshot list, `engine/plugins.rs` and `faulty.rs`. Nothing was built or run. Pane contents of the changed snapshots were not inspected, except the hinted-Findings one (classic, 80×24).

**Verdict: sign off after must-fixes.** Lifecycle, menus and author guide are sound. Two copy or doc contradictions need fixing.

1. **must-fix** Busy copy: `Plugins · <plugin> is busy · still starting` has no `◇ <plugin>:` marker, and the plugin name sits in a hexe-voiced toast. Every other plugin toast carries the marker (QA-2551). Wanted: `◇ <plugin>: busy · still starting` (id cut as in `attributed`). — fixed (`◇ <plugin>: busy · still starting`; the app says it, since the Extensions tab has no theme to read the marker from; `~` in plain glyphs; the id is cut by `attributed`)
2. **must-fix** `plugin-views.md:372` (TV4 fix-round note) still says a disabled row "closes the menu". TV5 keeps it open, per `interaction.md` §6 item 6. Fix the line or mark it superseded. The as-built note cites "§8 #6"; the rule is §6 item 6. — fixed (the TV4 note is marked superseded; the citation now reads `interaction.md` §8 item 6: the rule is item 6 of §8 "Context menus", §6 is the mouse table and has no items, so the review's "§6 item 6" was a slip)
3. **must-fix** Stranding on a hinted tab is acceptable only if the way back is findable. The tab shows no lens switcher, and the rail exists only from 150 columns. Wanted: the hinted tab's context-line chip names the lens, `◇ Title · <Lens>` or an `in <Lens>` crumb (spec §7: "chip = the lens"). Back is then `{shell.go_menu}`, one key, plus a click on that crumb. If that is not built, add a test that `{shell.go_menu}` lists the lens from the hinted tab; a missing switcher is then a follow-up. — fixed (the crumb `in <Lens>` right after the chip, a hit target running `Go to <Lens>`; a test that `{shell.go_menu}` lists the lens from the hinted tab; snapshots `plugin_hinted_crumb_lens_80x24` and `_160x40`)
4. **should-fix** The `Fault states` tab and `Demo faults` plugin names do not say they are test aids. Name them `Fault states · test aid`, and the plugin `Demo faults (HEXE_DEMO_PLUGINS)`. The tab body should start with a `warn` line: `Test aid · panics and stalls on purpose`. — fixed (and the slow-start demo the same way: `Demo slow start (HEXE_DEMO_PLUGINS)`, `Slow start · test aid`, `Test aid · slow to register on purpose`)
5. **should-fix** Reload for any plugin is right (it is how an edited script is re-read). Say in the row-menu label or reason what it does: `Reload  re-read scripts`. A reload on a disabled plugin should be disabled with `enable first`; confirm that. — fixed (`Reload plugin   re-read scripts`; Reload on a `DISABLED` plugin was enabled and switched the plugin on: now disabled with `enable first`, by menu, key and palette)
6. **should-fix** Name the lens in the closed-tab toast when focus jumps. `◇ hexe.demo: unloaded · its tab closed` is right as is. — not built (does not fit the 44-cell toast budget: see "Closed-tab toast" in As built: TV5; the base toast stays)
7. **follow-up** Per-action status hints (QA-2570). Accept for launch: five routes exist and the status bar always shows `{plugin_view.actions}`. Lowest cost later: show only the selected action's label as a runtime string in the status line. — follow-up (QA-2570)
8. **follow-up** `+N cols` menu. Accept; `Copy row text` covers it. Drop "clickable" from the header cell's hint, or make a click toast `Copy row text copies hidden columns`, so a drawn target does not do nothing. — fixed (the cell never was a hit target in the code; the spec's §4.3 and §6 rows that called it one are corrected, and a test holds that a press there does nothing; the menu itself stays a follow-up, QA-2570)
9. **follow-up** Drag selection in text panes. Accept: `Copy pane text` exists. — follow-up (QA-2570)
10. **follow-up** Plugin contexts in the Settings › Keymap picker. Accept: `keymap.toml`, Extensions and help show them. — follow-up (QA-2570)
11. **follow-up** The hinted-tab switcher is accepted once item 3 is done. Otherwise it is must-fix. — covered by item 3
12. **Tutorial checklist.** All six rows are filled. `none` for Practice and Last card is truthful under the Tutorial gate, because no chapter teaches plugins and QA-2305 holds. A live tip for the lifecycle is unneeded. — no change needed
13. **Author guide** (should-fix). The key-precedence statement is correct, but item 1 of the list says `[global]` "always wins", which only holds for suggestions. Reword: "A key in `[global]` or the list keys always beats a *suggestion*." Also say that a hinted view loses its switcher while active. No other proxy product is named and no default chord is chosen. — fixed
14. **Fallbacks** (should-fix). The 28-tab bar snapshots exist at 60, 80 and 120. Add 60×16 and `none`-colour snapshots for the Extensions row menu and the `LOADING` row (`◌` becomes `~`; the state word carries the meaning). — fixed (`extensions_loading_row_*` and `extensions_row_menu_loading_*` at 60×16 and 90×24 under both shells, `*_60x16_styled_none`, `extensions_loading_row_plain_60x16`; `◌` is `~` in plain glyphs)

User decisions (recommendations): hinted-tab navigation — show the lens name on the tab (item 3), keep the switcher out; debug-tab naming — the visible `test aid` label (item 4).

Re-check wanted for items 1–3 after the fix round.

Fix round notes. Also fixed in this round from the QA review: QA-2581 (a reload or enable whose `register` fails leaves the plugin `FAULTED` with the reason), QA-2584 (the waiting-state and stuck-plugin tests wait on conditions, not on time windows) and the QA-2585 notes (lifecycle commands act only on a plugin the user can see; the closing reason is forgotten after a busy refusal; a reload always empties a script's store; script files are read under a hard cap).

## Tutorial checklist
- Main tutorial:  none (plugins are an add-on the demo shop does not use; chapter 7's Settings steps never load code, and a tutorial step that needs a plugin would need the user to load one)
- First visit:    Plugin tab (first time any plugin tab is active with its view in it): **one look-only card**, as every first-visit tour is since QA-2304 (one card, never modal, nothing to press to get past it; `tour.md` "As built since the playtest"). Its words: `A plugin's view, drawn by HEXE: the ◇ and the name here say whose. {plugin_view.actions} lists its actions, {extensions.show} its state and keys.` (`~` for `◇` under plain glyphs, QA-2561). Anchors, first one found: `button:plugin_view.actions` (the `[ ⋯ ]` button), then `region:plugin strip`; the tab's render records both. No Press step and no completion on `plugin_view.actions`: the card names the action, the user is not made to run it. The tour never invokes a plugin action itself.
- Live tip:       the first time a plugin tab shows an error pane → `{plugin_view.reload} reloads it · {extensions.show} shows why`; the first time a suggested key loses a conflict → `A key suggested by a plugin is taken · {extensions.show} lists it` (tips are static data, so the tip cannot name the plugin; Extensions, where the tip leads, does). TV5 adds none: the lifecycle is reached from Extensions, whose empty state and row menu name every action, and a closed tab says why in its toast.
- Practice:       none. Decided in TV5 (TV4 left it open). The practice list is the example project's unguided tasks against the demo shop's planted flaws, each done with what a chapter taught and checked against the shop (`tour.md` §15). A plugin task would need the user to load code first, which no chapter teaches and the tutorial never does by itself (`tour.md`: it never acts for the user), and it would practise nothing about the shop. The demo plugin's view is introduced where a user meets it: its first-visit card.
- Last card/help: **help: built in TV4** (the help overlay's section for the plugin tab on screen: `◇ <plugin> · <Title>`, the view's actions with their live keys, the suggested keys that lost, the row `List the view's actions`; `extensions.show` in the help's ordinary rows). TV5's lifecycle actions (`extensions.load` / `enable` / `disable` / `reload` / `unload`) are in the help's Extensions rows and the palette with their live keys. **Last card: none.** Decided in TV5: the last card lists only keys a chapter taught (QA-2305, held by `the_last_card_lists_only_taught_keys_each_once`), and no chapter teaches a plugin tab (Main tutorial: none), so `plugin_view.actions` and `extensions.show` do not belong on it.
- Data and test:  the tour is `plugin-tab` in `assets/tutorial/tours.toml` (one look-only card; anchors `button:plugin_view.actions` and `region:plugin strip`; when: a plugin tab with its view in it), the tips are `plugin-error` and `plugin-key-lost` in `tips.toml`; every key is a placeholder. The headless test loads the demo plugin and resolves the tour's anchors at 80×24 and 160×45 (`tutorial::headless_tests::every_tour_and_practice_anchor_resolves`). TV5 adds `tools::plugin_tab::tests::the_tour_card_points_at_the_more_button_and_names_the_marker_on_screen` (the card's anchor is `[ ⋯ ]`, its tail is under it at 80, 120 and 160 columns, and the words name the marker the tab draws). No new step, tour, tip or task in TV5, so no new tutorial data.
