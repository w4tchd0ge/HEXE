# Plugin tabs: UX spec (TV3, TV4, TV5)

Status: spec for review, 2026-11-27. Inputs: `docs/arch/tabs-and-views.md` §1 (D2, D3) and §6.4–6.7 (approved, not redesigned here), `shell.md` (lens L1–L25, shared Part 3), `theme.md` §3 and §5, `interaction.md` §7–§8, `menu-layout.md`, the Extensions tab (`tools/extensions/`).

Phase tags: **[TV3]** read-only tab (list + detail example, no events), **[TV4]** events, actions, keys, mouse, **[TV5]** runtime add/remove, layout persistence, Rhai views.

Rules this spec obeys: **no new colour token** (every role below maps to an existing one); **no default chord chosen** (keys are `{action.id}` placeholders, suggestions are in the appendix); plugins draw nothing, hexe draws everything from the model; plugin text is untrusted.

## 1. What this is

A plugin view is a top-level tab drawn by one generic `PluginTab` from a model the plugin sends. The user sees four things a built-in tab does not have: a **plugin marker** (who owns this), a **strip/context line** carrying the model's one-line status and actions, **plugin-supplied pane titles** (sanitised) and **fault states** (error, waiting, unsupported). Everything else (lists, focus, scroll, menus, gutters) is the existing behaviour.

## 2. Identity and trust cues [TV3]

The plugin's text can never imitate hexe's chrome: the marker, the plugin name and every state notice are drawn by hexe, outside anything the plugin controls.

**Marker glyph `◇`** (hollow; the project label already uses solid `◆`). `[ui] glyphs = "plain"` falls back to `~`. Plugin titles have `◇` and `~` at the start stripped.

| Place | Form |
|---|---|
| Lens context line | chip ` ◇ Title ` (`active_tab()`) when no rail; with a rail the chip still shows (a place has no lens, `shell.md` L7 item 1); crumb `<plugin id>` (`text_muted`). Under a hinted lens the chip is the lens and the view item is `◇ Title` (§7) |
| Lens status line, left | `◇ <plugin>: <Title> › <Pane>`. Give-way: drop `<plugin>: `, then `› <Pane>`, never the marker |
| Palette | row title `Go to <Title>` (the existing form), category column `Plugin · <plugin>`, category glyph `◇` leads the row in `text_muted`. Plugin action rows: `<label>`, category `Plugin · <plugin>`; palette search matches the plugin id |
| Help overlay | one section per active plugin tab: heading `◇ <plugin> · <Title>` in `text_muted` bold; rows are the view's actions with live keys (§5.5); a trailing muted line `Keys suggested by <plugin>` precedes any row whose key is only a suggestion |
| Navigation menu, Space menu | `◇ ` leads the row (§7) |

**Titles.** Sanitised before they reach any chrome: hidden characters (control, bidi, zero-width) become `·` (the project-label rule), runs of whitespace collapse to one space, leading/trailing space trimmed. Cap **32 characters** at registration (more is cut, not refused). Where a title is drawn it has a cell budget; over budget it ends in `…` (never cut mid-word-less glyph pair, single-width cells only; a double-width character that does not fit is dropped and `…` follows). Budgets: tab bar 24 cells (23 + `…`), context line chip 24, status left 20, palette row 40, toast 16. An empty title after sanitising becomes the view id. Two plugin tabs that truncate to the same label are told apart in the status bar, which shows the full title (up to 32).

**Pane titles** (from the model) get the same sanitising, cap 24 characters, drawn inside the pane border/rule where they replace a built-in title. They never carry the marker, so the pane title can't pose as a hexe pane in a screenshot: the strip/context line above always names `◇ <plugin>`.

Colour-mode fallbacks: 16 colours and `none` keep the marker and the `plugin id` crumb; nothing relies on colour. Contrast: only existing token pairs.

## 3. Layout

### 3.1 Lens [TV3] (the classic layout went with the classic shell, ST0)

```
 context line   ◇ Host notes   host-notes · <model status>                    5 hosts
 pane rule      ─ Title · meta ─                       (focused: ━ ▸ Title)
 pane body
 …
 status line
```

- Frameless, per `shell.md` L5/L6: a header rule per pane, `─` `border` unfocused, `━` `border_focus` with `▸ Title` bold `accent` focused; meta in `text_muted`; the 16-colour and `none` cues are the L6/§5.1 ones (the `▸` and `━` are the second signal).
- **Width levels:** <100 one column, every pane stacked (percentages kept as row shares); 100–149 the view's own split; ≥150 rail (17) + the view's split in the rest. A plugin tab is a place, so the rail draws with no active item (the chip names it); a hinted view sits under its lens and the rail marks that lens.
- Panes: the view's `split`. Rows/cols percentages go through `PaneSet`; clamping to minimum pane size, the narrow auto-stack and the gutters (drag, `layout.pane_grow`/`pane_shrink`/`split_toggle`) are the existing rules. Focus order is declaration order; `{focus.next}` / `{focus.prev}` move along it.
- **Too short:** below 4 content rows per pane (60×16 with 3+ panes) the view shows **one pane at a time** (the focused one) with the title meta `pane 2 of 4 · {focus.next}`; the context and status lines stay.
- The context line's **give-way** order (first dropped first): the model's status; crumb `<plugin id>`; action chips from the right (the `[ ⋯ ]` more chip stays last); the count. The chip and the count never drop. The status is a unit: it is shortened with `…` to 12 cells before it drops.
- **Count**: row count of the first List/Table pane (`text` bold; `N+` when clamped; ` of M` never, plugins don't filter here); none when the first pane is Text/KeyValue.
- Pane meta: List/Table `N rows` (`N+ rows` clamped), Text `42%` once scrolled, KeyValue none.

## 4. Widgets [TV3]

Common: each pane draws inside the standard pane chrome (the lens rule). Pane **title** from the declaration/model (sanitised, ≤24 chars); meta as above. Every span is `StyledSpan { text, role }`. Text is shown through the existing escape model: control, bidi and zero-width characters appear as `\xNN` / `\u{…}` in the `escape` token (`warn` + underline); `\t` expands to the next 4-column stop; `\n` inside a cell or list span is shown as the escape `\n` (rows are the model's unit, a span never breaks a row). An unknown role draws as `plain`.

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
- Position cue: the pane meta `N rows`; when rows exceed the pane, the selected position `12/340` right-aligned on the rule, `text_muted`. No scrollbar.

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
- **Hinted view.** `lens_hint = "Traffic"` (or Held, Map, Findings, Signals, Jobs, Apprentice) adds the item `◇ Title` **last** in that lens's view switcher (`shell.md` L7 item 2; `active_subtab()` when active, `text_muted` otherwise; state markers none). Selecting it runs the same `Go to <Title>` action, so the keymap and palette have one route. In it: chip = the lens (no rail) or nothing (rail names the lens); switcher group; then crumb `<plugin id>`; filter prompt **none** (plugin models are not filterable by hexe); count as §3.1. Give-way: after the switcher collapses to the active view (a `◇` view collapses with the rest), the plugin crumb goes before any built-in crumb. An unknown `lens_hint` is ignored (the view is a place) and noted in Extensions (§8).
- **Sizes.** 60×16: one pane at a time (§3.1), context line: marker + status only (buttons give way to `[ ⋯ ]`). 80×24: mockups below. ≥150 lens: rail 17 + body.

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

### 8.1 Settings and stored data lines [PC2]

Two more blocks in the detail pane, **after `surfaces`, before `views`**, same label style, shown while the plugin is loaded: `settings` (`7 fields · open`, a hit target that runs `settings.open_plugin`; `✗ refused · <reason>` in `danger` when the section was refused) and `stored` (`project 12 keys · 3.4 KiB · user 0 keys`, with `[ Delete project… ]  [ Delete user… ]` under it and a confirm that defaults to Cancel). The row menu gains `Open settings` and the two delete rows; toasts about them start `◇ <plugin>: ` as every toast about a plugin. Copy, states, dialog text and keys: `settings.md` §18.2 and §18.11–§18.12.

## 9. Mockups

Elided rows are marked `⋮`; the real frame is 24 rows, panes fill the gap. Plugin `host-notes`, view `hosts` titled `Host notes`. Focused pane drawn thick. Active tab/lens chip is an accent block (not drawn).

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

## 12. Plugin commands [PC3]

Status: spec, 2026-12-07. Binding design: `docs/arch/plugin-contributions.md` §6.5, §9 (`PC3`, API **1.5**), §11, D8. Plugin API 1.5 adds `Registrar::command`; nothing here changes a view or its tab. Rules this section obeys: **no new colour token**; **no default chord** (a command is bound by the user in `keymap.toml` only, a suggestion is only ever displayed, §12.6; keys below are `{action.id}` placeholders; the new ids are for the provisional table `keybindings.md` §3.11, §12.11); plugin text is untrusted (§12.2); `◇` is HEXE's own mark and every message about a plugin starts with it and the plugin's id.

### 12.1 What it is

A plugin may declare up to 16 **commands**: things the user can run from anywhere (`Scan hosts`, `Clean cache`), not tied to one tab. The user meets them in four places and runs them from four, so none is mouse-only or keyboard-only:

| Where | What the user sees | Runs by |
|---|---|---|
| Command palette (`{app.palette}`) | one row per command, `Extensions: ◇ <plugin>: <title>` (§12.2) | `{nav.confirm}` or click |
| Space menu (`{leader.open}`) | group `◇ Plugins` at the end of the App column (§12.3) | arrows/Tab + `{nav.confirm}`, or click; **no letters** |
| A key the user bound (`[plugincmd-<key>]`, §12.6) | listed in help (`?`), the palette row and Extensions | the chord |
| Extensions detail, `commands` block (§12.5) | each command with its key or suggestion | click or `{nav.confirm}` on the row |

Every route sends the same `Action::PluginCommand { plugin, command }` (`plugin.command`); the Action is **not** in the static action list (like `PluginMenuItem`, design §6.5): the palette, the Space menu and help read the live registry. Nothing is bound by default: a user who never edits `keymap.toml` reaches commands through the palette, the Space menu and Extensions.

### 12.2 Palette rows

**Label.** `Extensions: ◇ <plugin>: <title>` (the palette's own `<Category>: ` prefix, category Extensions; the action's title is `◇ <plugin>: <title>`; in plain glyphs `~` for `◇`). Left-aligned after the selection marker, like every row.

- `<plugin>` is the plugin id, cleaned (below) and cut to **16 cells** (`…`). `<title>` is cleaned and capped at **32 characters at registration** (more is cut, not refused); an empty title after cleaning becomes the command id. Two commands of one plugin with the same cleaned title get ` · <id>` appended to the later one (ids are `a-z0-9_`, so it cannot imitate anything).
- **Hint** (`CommandDecl.hint`, cleaned, one line, capped at **80 characters at registration**): appended as ` · <hint>` in `text_muted` **only while at least 12 cells remain** for it after the label and the key column; it is cut with `…` and never pushes the key column. It is not matched by the query (the query matches the whole label, id included); two plugins' rows are told apart by the id.
- **Key column** (right-aligned, the palette's existing column; the key text in the `key` token as other rows): the **live** chord when the user has bound one (`Ctrl+K`, house capitalisation; a second chord is shown as for any action). When none is bound **and the plugin suggests one that the keymap could take**: `suggests F5` in `text_muted`. When none is bound and no (usable) suggestion: the column is empty, as for any unbound action. A suggestion that is not a valid chord, or that is already bound to something else in `[global]`, is **not** shown here (Extensions says so, §12.5), because a palette cell reading `suggests Ctrl+Q` would lie. The column is **never** a plugin string: the chord is parsed and re-rendered by HEXE.
- **Order.** Among Extensions rows (no query): the static Extensions rows first, in their existing order, then plugin rows sorted by cleaned plugin id (case-folded, then raw id), each plugin's rows in declared order. With a query the palette's own fuzzy ranking applies and ties fall back to this order. A palette opened from a tool lists the tool's own category first, as today.
- **Plugin state.**

| Plugin state | Row | Enter / click |
|---|---|---|
| ENABLED, idle | normal | runs |
| ENABLED, a command of it in flight | shown, `text_disabled`, reason `busy · running` in the hint place | toast `◇ <plugin>: busy · still running`, palette stays open |
| LOADING | shown, `text_disabled`, reason `loading` | toast `◇ <plugin>: <title> · loading` |
| FAULTED | shown, `text_disabled`, reason `faulted, reload it` | toast `◇ <plugin>: <title> · faulted, reload it` |
| DISABLED / UNLOADED / never loaded | **no row** (the registration handle is gone; a key kept in `keymap.toml` stays, §12.6) | — |

- **Cleaning (every plugin string above).** The **chrome rule** of `settings.md` §18.7: control, bidi and zero-width characters become `·`; whitespace runs collapse to one space, trimmed; **box-drawing and block characters (U+2500–U+259F) become `·`** so a title cannot draw a rule; **a leading run of mark glyphs** (`◇ ◆ ▸ ◂ • ✓ ✗ ! ↻ ~ …`) is stripped so a title cannot start like a HEXE row or a second marker. Applied in the core at registration and again at draw time (idempotent). The plugin id comes from the loader and is folded the same way. A title such as `\u{202e}◇ Quit ──` reads `Quit ··` after the row's own `◇ <plugin>: ` and can never be mistaken for a built-in row, because HEXE draws the category, the marker and the id.
- **Widths.** The box is the palette's (`min(W−4, 90)` cells wide at 120, 70 at 80, full width less 2 at 60). Label budget = inner width − selection marker (2) − key column − 2; below **20 cells** the title is cut first (`…`), then the id (to 8, then 4). At 80×24 an id of 16 and a title of 17 fit whole with `Ctrl+K`.
- **Footer.** The palette's `Enter run · Esc close` is unchanged. A disabled row's Enter toasts (table above) and does not close the palette.
- **Mouse.** Click a row: run and close (or toast for a disabled one); hover highlights as every row; wheel scrolls.

### 12.3 Space menu: the `◇ Plugins` group

- **Position.** The last group of the **App** column, after its built-in rows (`modes…`, `extensions`, `settings`, `variables…`, `hooks…`, `keys`, `quit`) and after the active tool's own group there (on Proxy: `Proxy`, `mark response as A`, `compare with A`; review U7): one blank row, a heading `◇ Plugins` (`text_muted`, plain `~ Plugins`), then rows. When the active tab is a plugin tab its own group (`◇ <plugin>`, §7) comes **before** `◇ Plugins`: the view's group is never cut for this one.
- **Rows.** `◇ <title>` (`text`; marker `text_muted`), no letter, no key column, the title cut to `column − 4` cells with `…` (21 at 100 wide, 16 at 80, 11 at 60). Only commands of **ENABLED, idle** plugins are listed (a faulted or loading plugin's rows are in the palette with their reason, §12.2); order as in the palette; **at most 6 rows**. With 7 or more commands the group shows **5 commands then the cue row** `more in the palette` (`text_muted`; `more · palette` when the column is under **22** cells, so at 80 columns too: R2), so the group is never taller than 6 rows. When two shown rows have the same cleaned title, both read `◇ <plugin>: <title>` (id cut to 8) so they are told apart.
- **Cursor and status line.** Arrows and Tab move over the group's rows like the plugin tab group's rows; while the cursor is on a command the status line's **first hint slot** (where the menu's own hints start; R3) reads `◇ <plugin> · <hint>` (hint cleaned, cut to the free width; `◇ <plugin>` alone when there is no hint), so the id and the hint are one look away.
- **Keys and mouse.** `{nav.confirm}` or a click runs the command and closes the menu first (focus unchanged); the hover state is the menu's `hovered()`; a click outside closes and is swallowed, as today. A letter pressed in the menu never reaches a plugin row (none has one). The cue row: `{nav.confirm}` or a click **closes the menu and opens the palette with the query `Extensions: ◇ ` (plain: `Extensions: ~ `) and the first plugin row selected**, so it lists exactly this group's source, in the palette's order.
- **Empty state.** No plugin command registered (or none runnable): **no group, no blank row, no heading**; the menu is exactly as before (existing Space menu snapshots are byte-identical with no plugin loaded).
- **Height and widths.** The group grows the menu downward from the App column's last row (the tool's own group included, U7): at most 8 rows more (blank, heading, 6 rows). The menu is never taller than `H − 2`: when it does not fit the group gives way **from the bottom** (rows, then the cue stays as the last row), and below `blank + heading + 1 row` the group is dropped whole. At 80×24 the six-row group fits (the menu body is 19 rows on Proxy); **at 60×16 and 60×12 it is dropped whole** (the App column's built-in rows and the `Proxy` group fill the menu; R1). Column width is `min(W,100)/4`: 25 at ≥100, 20 at 80, 15 at 60.
- **Plain/none.** `◇` is `~`; the heading and the cue stay muted; with colour off the cursor row is reverse video, as other rows.

### 12.4 Running a command

1. **Dispatch.** Palette/menu/Extensions rows close their overlay first; a key is delivered only when no overlay owns the keyboard. The Action goes through `apply_global` to the engine and to the plugin's **worker**, never run on the UI thread (the UI stays live: scroll, resize, other tabs). The command receives the same `cx` map a context menu of the tab on screen would get (the selection of the active tab, sanitised by the core; nothing from other tabs).
2. **In flight.** Nothing is drawn for the first **250 ms**, so an instant command never flashes. After that the status line shows a segment `running ◇ <plugin>: <title>…` in `text_muted` (plain: `running ~ <plugin>: <title>...`), cut to 40 cells (title first, then id). It gives way **before** the key hints (a row too short for both keeps the hints) and **outranks the listener address**, which goes first (R4; the history count goes before both). After **2 s** without an answer it reads `◇ <plugin>: <title> · waiting…` in `warn` (the TV3 waiting state's cue and word, §5.1). There is **no cancel**: a native call cannot be killed (design §6.10), and a Rhai call is bounded by the **250 ms / 500 000 operation budget** (design §4, item 13), so the longest wait for a Rhai plugin is 250 ms. The segment ends when the answer arrives.
3. **One in flight per plugin.** A second run of **any** command of the same plugin while one is in flight is **refused, not queued**: toast Warn `◇ <plugin>: busy · still running`; the palette and Space menu rows of that plugin read `busy · running` meanwhile. Commands of different plugins run in parallel.
4. **Answer.** The `ViewResponse` effects take the existing `PluginViewEffects` path, as an action invoked from a tab does (§5.4): `SendToRecast` opens a preloaded Recast tab and toasts the standard `Sent to Recast #N · {recast.switch_to} shows it` (never auto-sends); `OpenExchange` opens the exchange; `EmitFinding` toasts `Finding recorded · {findings.show}`; `Notify` toasts `◇ <plugin>: <text>` (cleaned, cut to 44). **When the answer carries no effect and no notice**, toast Info `◇ <plugin>: <title> · done`, so a command is never silent. Effects are only ever applied for a command the user started (rule 9); an answer that arrives after the plugin was disabled, unloaded or reloaded is dropped whole, with no toast (the lifecycle toast already said so).
5. **Faults.** A Rhai command over budget faults the plugin (as a view does): Error toast `◇ <plugin>: <title> · over 250 ms budget`; a panic or error: `◇ <plugin>: <title> · failed`; either way the plugin is FAULTED, its tab (if any) shows the error pane (§5.1), its command rows turn disabled, and Extensions holds the full reason.
6. **A bound key for a plugin that is not enabled.** DISABLED/UNLOADED: the chord is not in the live keymap (§12.6): nothing happens, no toast. LOADING/FAULTED: the refusal toasts of §12.2.

### 12.5 Extensions detail: the `commands` block

A block after `settings` and `stored` (§8.1) and before `views`, shown while the plugin registered at least one command, same label style (9-cell label column, `text_muted` labels):

```
┌ Details ───────────────────────────────────────────────────────────────────┐
│Acme OAST                                                                   │
│id        acme.oast                                                         │
│version   1.2  api 1.5                                                      │
│source    Rhai  state ENABLED                                               │
│surfaces  view http command                                                 │
│settings  7 fields · open                                                   │
│commands  ◇ scan    Scan hosts      Ctrl+K                                  │
│          ◇ clean   Clean cache     suggests F5 · unbound                   │
│          ◇ export  Export notes    unbound                                 │
│          ✗ Bad!    refused         bad id (use a-z, 0-9, _ up to 32)       │
│          ✗ dump    Dump            Ctrl+Q · taken · used by Quit           │
│          bind in keymap.toml: [plugincmd-acme-oast]  scan = "ctrl+k"       │
│views     ◇ notes   Acme notes      1 pane · place                          │
└────────────────────────────────────────────────────────────────────────────┘
```

- A command row: `◇ <id>` (`text`; id folded to the cap of a column, 8 cells + `…`), the cleaned title, then the state cell:
  - `Ctrl+K` : the live chord the user bound (`key` token);
  - `suggests F5 · unbound`: the plugin's suggestion, **not bound** (`text_muted`); the word `unbound` is the cue that pressing F5 does nothing;
  - `unbound`: no suggestion;
  - a bound or suggested chord that cannot take effect: `✗` row in `text_muted`, the chord, `taken · used by <action title>` (the winner's palette title, as §5.3), e.g. `✗ dump  Dump  Ctrl+Q · taken · used by Quit`; a suggestion that is not a valid chord reads `unbound` and nothing else (the raw text is never shown).
- The row is a **hit target**: click or `{nav.confirm}` runs the command (`plugin.command`); disabled with the reason as a toast when the plugin is not enabled (`◇ <plugin>: <title> · loading` / `faulted, reload it` / `disabled`, 34 cells for the last).
- **How to bind.** The last line of the block, shown while any command is unbound: `bind in keymap.toml: [plugincmd-<key>]  <id> = "<chord>"`, with the first unbound command, its suggestion as the chord when it has a usable one, else the literal `<chord>`. A click on the line, or **Copy keymap line** in the row's context menu (`{nav.context_menu}`; action `extensions.copy_command_key`), copies the two lines `[plugincmd-<key>]` and `<id> = "<chord>"` of that command (its live chord, else the suggestion, else `<chord>`) and toasts `◇ <plugin>: keymap line copied`. Every line keeps **one cell** free before the pane's right border (U6). When the line does not fit, the table part and the entry go on two lines (`bind in keymap.toml: [plugincmd-<key>]`, then `<id> = "<chord>"` under it; so at 120×40); when even the table part does not fit, it reads `bind: keymap.toml [plugincmd-<key>]`, wrapped under the gutter (so at 80×24). Each of its lines is the copy target.
- **Cursor and scrolling (review U1, U2).** Down/Up in the detail pane move a cursor over the command rows; the cursor row is drawn in the `selection` style across the pane (one row, its wrapped state line included), and the bind line names its command. At the first or last command (or with no cursor, up) the arrows scroll the pane instead, so the blocks below (`views`, `keys`, …) stay reachable by keyboard. The pane scrolls to keep the cursor row on screen whenever a key moves it. The **mouse wheel always scrolls** the pane and never moves the cursor. The scroll stops with the last line at the pane's bottom.
- **Wrapping (review U3).** A part that does not fit goes on the lines below, hung under its column, never back at the pane's left edge: a command's state cell under the title column, a refused row's reason under the id column, a kept entry under the gutter.
- **Refused commands** are listed after the accepted ones, at most 3 rows then a muted `+N more refused`, each `✗ <id> refused <reason>` (`✗` and reason in `danger`, id cleaned), the reason exactly one of:

| Reason (exact) | When |
|---|---|
| `bad id (use a-z, 0-9, _ up to 32)` | the id is empty, longer than 32, or has another character |
| `duplicate id` | the id is already registered by this plugin |
| `too many commands (16 per plugin)` | the 17th and later of one plugin |
| `too many plugin commands (128)` | the 129th and later in the whole session |

  Once per load a Warn toast `◇ <plugin>: N commands refused · {extensions.show}` (`1 command refused`; cut order: the key, then the word `commands`, then the id) points here. A refused command never reaches the palette, the Space menu or help. The accepted ones are kept (a cap refuses the excess, not the plugin).
- A plugin that is **not loaded** but listed (UNLOADED row) shows its kept table in the same block as muted rows `Ctrl+K → <id> · plugin not loaded` (the title is unknown); a kept entry for an id the loaded plugin does not declare reads `✗ Ctrl+K → <id> · no such command`. Neither is an error and neither is deleted.

### 12.6 Keymap

- **Table.** `[plugincmd-<key>]` in `keymap.toml`, `<key>` the plugin's bare config key (the same fold as `[plugin-<plugin>-<view>]`; table names that do not parse are ignored with the loader's existing warning). Entries: `<command id> = "<chord>"` or `["<chord>", "<chord>"]`; an empty list means unbound. Nothing is bound by default and **a suggestion is never copied into the table or the live keymap** (D8): a global chord would shadow every pane.
- **Level.** A binding is a `[global]` binding: it follows the focus chain like any user binding in `[global]`. A pane context (`[list]`, `[editor]`, a tool's own table) that binds the same chord wins **inside that pane**: reported as a **Shadow** (Info), listed in help with the `↳` aside the Space chord has (`keybindings.md` §3.9), and never an error.
- **Conflicts.** A chord bound in `[global]` (built-in or the user's) **wins**; the plugin binding never fires. This is the keymap's **Conflict** (Error), reported exactly as every other conflict is, in `config::keymap::layer`'s warnings (startup toast and the Settings Keymap problems), in its words: ``[global] `ctrl+q` is bound to both `app.quit` and `plugin.command`; `plugin.command` never fires; ignoring your binding for `scan` in [plugincmd-acme-oast] and keeping the default``. The entry stays in the file untouched, is left out of the live keymap, and Extensions shows it `✗ … taken · used by <action title>` (§12.5). The check is on the chord and so runs at startup, before the plugin loads (a command id need not resolve). Two `[plugincmd-*]` entries on one chord: the entry in the table that sorts first (then the command id) wins, the other is the loser of the same warning.
- **Plugin not loaded / disabled / unloaded.** The table is **kept as written**, is no error, is not in the live keymap (so its chord stays free for others and a press does nothing), and is shown: help (`?`) lists it under `Plugin commands` as a muted row `Ctrl+K  ◇ <plugin>: <id> · plugin not loaded`; the palette has no row for it (no title is known); Extensions shows it on the plugin's row (§12.5). Loading the plugin (`{extensions.load}`) binds it with no further step.
- **Help overlay** (`{app.help}`): a section `Plugin commands`, the **last one above the `Elsewhere · not active in this pane` rule** (the keys are `[global]`, live in every pane; review U4), absent when there is nothing to list: one **one-line** row per registered command (U5), **key column** the live chord, or a muted `no key` when unbound; **label** `◇ <plugin>: <title>`; an unbound command with a usable suggestion adds ` · suggests F5` (muted) after the label on the same line; a lost chord adds ` · <chord> taken by <action title>` (e.g. ` · F1 taken by Show keyboard shortcuts`, the TV4 form, R6) after the label and nothing in the key column; kept-but-inert rows as above (` · plugin not loaded` after the label, the kept chord in the key column). The section scrolls with the overlay and has no cap of its own.

### 12.7 Copy table (every string; cells for the example plugin `acme.oast`, title `Scan hosts`)

Toasts are ≤ **44** cells. The builder is the plugin-attributed one (`◇ <plugin>: <rest>`): when over budget the **title** is cut first (to 4 cells), then the **id** (to 4, then its first letter), the reason last; a trailing `{key}` goes first of all.

| Where | Severity | Copy | Example | Cells |
|---|---|---|---|---|
| Run, no effect, no notice | Info | `◇ <plugin>: <title> · done` | `◇ acme.oast: Scan hosts · done` | 30 |
| Run, `Notify` effect | Info | `◇ <plugin>: <text>` | `◇ acme.oast: found 3 open hosts` | 31 |
| Second run, plugin busy | Warn | `◇ <plugin>: busy · still running` | `◇ acme.oast: busy · still running` | 33 |
| Run, plugin loading | Warn | `◇ <plugin>: <title> · loading` | `◇ acme.oast: Scan hosts · loading` | 33 |
| Run, plugin faulted | Warn | `◇ <plugin>: <title> · faulted, reload it` | `◇ acme.oast: Scan hosts · faulted, reload it` | 44 |
| Run, plugin disabled (Extensions row, plugin not enabled) | Warn | `◇ <plugin>: <title> · disabled` | `◇ acme.oast: Scan hosts · disabled` | 34 |
| Rhai command over budget | Error | `◇ <plugin>: <title> · over 250 ms budget` | `◇ acme.oast: Scan hosts · over 250 ms budget` | 44 |
| Command raised an error or panicked | Error | `◇ <plugin>: <title> · failed` | `◇ acme.oast: Scan hosts · failed` | 32 |
| Commands refused at load (once per load) | Warn | `◇ <plugin>: N commands refused · {extensions.show}` | `◇ acme.oast: 2 commands refused` | 31 + key |
| Keymap line copied | Info | `◇ <plugin>: keymap line copied` | `◇ acme.oast: keymap line copied` | 31 |

| String | Copy | Cells |
|---|---|---|
| Palette key cell, suggestion only | `suggests F5` | n/a (cut to the place) |
| Palette disabled reasons | `busy · running`, `loading`, `faulted, reload it` | n/a (cut to the place) |
| Space menu overflow cue | `more in the palette` | 19 |
| Space menu overflow cue, column under 22 | `more · palette` | 14 |
| Space menu heading | `◇ Plugins` | 9 |
| Status segment, in flight (after 250 ms) | `running ◇ acme.oast: Scan hosts…` | 32 |
| Status segment, in flight (after 2 s) | `◇ acme.oast: Scan hosts · waiting…` | 34 |
| Extensions state cells | `Ctrl+K`, `suggests F5 · unbound`, `unbound`, `Ctrl+Q · taken · used by Quit` | n/a (cut to the place) |
| Extensions, kept key of an unloaded plugin | `Ctrl+K → scan · plugin not loaded` | 33 |
| Extensions, key of an undeclared command | `✗ Ctrl+K → old_cmd · no such command` | 36 |
| Extensions bind line | `bind in keymap.toml: [plugincmd-acme-oast]  scan = "ctrl+k"` | 59 |
| Extensions bind line, narrow | `bind: keymap.toml [plugincmd-acme-oast]` | 39 |
| Extensions refused reasons | `bad id (use a-z, 0-9, _ up to 32)` (33), `duplicate id` (12), `too many commands (16 per plugin)` (33), `too many plugin commands (128)` (30) | n/a (cut to the place) |
| Help section and rows | `Plugin commands`; `no key`; ` · suggests F5`; `plugin not loaded` | n/a (cut to the place) |

### 12.8 Mock-ups

Palette after `more in the palette` (query prefilled), 120×40, box 90 wide; the first plugin row selected, hint shown while room, `suggests F5` unbound, the faulted plugin's row disabled with its reason in the hint place:

```
┏ Command palette ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┓
┃› ◇                                                                                     ┃
┃▸ Extensions: ◇ acme.oast: Scan hosts · sweep the host list                      Ctrl+K ┃
┃  Extensions: ◇ acme.oast: Clean cache · drop the cached DNS                suggests F5 ┃
┃  Extensions: ◇ acme.oast: Export notes                                                 ┃
┃  Extensions: ◇ notes: Open scratchpad                                            Alt+N ┃
┃  Extensions: ◇ slowpoke: Rebuild index · faulted, reload it                            ┃
┗━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━ Enter run · Esc close ┛
```

Palette at 80×24 (70 wide; hints give way, the suggestion stays):

```
┏ Command palette ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┓
┃› ◇                                                                 ┃
┃▸ Extensions: ◇ acme.oast: Scan hosts                        Ctrl+K ┃
┃  Extensions: ◇ acme.oast: Clean cache                  suggests F5 ┃
┃  Extensions: ◇ acme.oast: Export notes                             ┃
┃  Extensions: ◇ notes: Open scratchpad                        Alt+N ┃
┃  Extensions: ◇ slowpoke: Rebuild index · faulted                   ┃
┗━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━ Enter run · Esc close ┛
```

Space menu at 120×40 on Proxy (menu 100 wide, column 25; three commands, no cue; the App column holds the `Proxy` group before `◇ Plugins`, review U7):

```
━ Space ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━
  Go                       Act · nothing selected   Find                     App
▸ l Dashboard              recast                   / filter                 modes…
  Proxy                    ritual                   ; search bodies          extensions
  u Logger                 pick scan points…        . pivot                  , settings
  Target              0    z cast…      pick one    go to id…                variables…
  Scanner             0    d compare with…          palette                  hooks…
  Findings                 x transmute…                                      ? keys
  Oracle              0    v pipe…      pick one                             quit
  Canary              0    copy as…
  j Tools             0    make a finding                                    Proxy
                                                                             mark response as A
                                                                             compare with A

                                                                             ◇ Plugins
                                                                             ◇ Scan hosts
                                                                             ◇ Clear callbacks
                                                                             ◇ Export notes
```

Space menu at 80×24 on Proxy (column 20; seven commands: five and the short cue, column under 22; the menu body is 19 rows):

```
━ Space ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━
  Go                  Act · nothing sel…  Find                App
▸ l Dashboard         recast              / filter            modes…
  Proxy               ritual              ; search bodies     extensions
  u Logger            scan points         . pivot             , settings
  Target         0    z cast a check…     go to id…           variables…
  Scanner        0    d compare with…     palette             hooks…
  Findings            x transmute…                            ? keys
  Oracle         0    v pipe to shell…                        quit
  Canary         0    copy as…
  j Tools        0    make a finding                          Proxy
                                                              mark response a…
                                                              compare with A

                                                              ◇ Plugins
                                                              ◇ Command numbe…
                                                              ◇ Command numbe…
                                                              ◇ Command numbe…
                                                              ◇ Command numbe…
                                                              ◇ Command numbe…
                                                              more · palette
```

At 60×16 (column 15) the App column and the `Proxy` group fill the menu: the `◇ Plugins` group is dropped whole (R1), and the commands are in the palette and Extensions.

Extensions detail at 80×24 (the detail pane is 42 wide inside; one cell kept free at the right; the state cell wraps under the title, a refused reason hangs under the id column, the bind line shortens and wraps under the gutter; `clean`'s `F8` is taken; with the cursor on a row, that row and its wrapped line are drawn in `selection`):

```
┌ Details ─────────────────────────────────┐
│commands ◇ scan    Scan hosts             │
│                   suggests F5 · unbound  │
│         ✗ clean   Clear callbacks        │
│                   F8 · taken · used by   │
│                   Open mode menu         │
│         ✗ Bad!    refused  bad id (use   │
│                   a-z, 0-9, _ up to 32)  │
│         ✗ F12 → ghost · no such command  │
│         bind: keymap.toml                │
│         [plugincmd-acme-oast]            │
└──────────────────────────────────────────┘
```

The title column is as wide as the plugin's longest title and a two-cell gap, at most 16, so short titles keep the state cell on their line.

### 12.9 Mouse and keyboard parity (review item 2)

| Action | Keyboard | Mouse |
|---|---|---|
| Run from the palette | `{app.palette}`, type, `{nav.confirm}` | open it by its status-bar hint, click the row |
| Run from the Space menu | `{leader.open}`, arrows/Tab to a `◇` row, `{nav.confirm}` | click the status line's `Space menu`, click the row |
| Open the rest | `{nav.confirm}` on the cue row | click the cue row |
| Run from Extensions | `{extensions.show}`, arrows to the row, `{nav.confirm}` | click the row |
| Copy the keymap line | `{nav.context_menu}` on the row, `Copy keymap line` | click the bind line, or right-click the row |
| Bind a key | edit `keymap.toml` (the line is on the clipboard) | same |
| Find a command | palette query, help (`{app.help}`) `Plugin commands`, Extensions | the same by click |

Nothing is hidden: every command is in the palette and in Extensions with no key at all; the two places that show a key show whether it is bound.

### 12.10 Acceptance list (qa-tester: keyboard and mouse; each also a snapshot or headless test)

1. With no plugin loaded: the palette has no `◇` row, the Space menu has no group and no blank row; every existing palette, Space menu, help and Extensions snapshot is **unchanged**.
2. A Rhai plugin registers two commands (one with a suggested key): the palette lists `Extensions: ◇ <plugin>: <title>` for both, after the static Extensions rows; the unbound one with a suggestion shows `suggests <key>`; **pressing that key does nothing** (headless: the live keymap holds no binding for it).
3. Binding `[plugincmd-<key>] <id> = "ctrl+k"` (via a keymap file in the test): the palette row shows `Ctrl+K`, the chord runs the command, help lists it with the key, Extensions shows it as the bound key.
4. A command whose title has `\u{202e}`, `\u{200b}`, `◇`, `──`, a newline and 60 characters: the row shows `·` for each, no rule, no second marker, the title cut at 32 characters, the id cut at 16 cells; the hint is one line.
5. Enter runs from the palette, click runs from the palette, `{nav.confirm}` and click run from the Space menu and Extensions: five routes, one `Action::PluginCommand`.
6. The Space menu group sits at the end of the App column after one blank row, has no letter (pressing a letter that equals a title's first letter runs nothing), shows 6 commands whole, and with 7 shows 5 plus `more in the palette`; the cue's Enter and click open the palette with `Extensions: ◇ ` typed and a plugin row selected.
7. Space menu at 80×24 and 120×40: group present, widths as the mock-ups (the App column with the active tool's group, U7); **at 60×16 and 60×12 the group is dropped whole** (R1); with the active tab a plugin tab, its group is above `◇ Plugins` and intact.
8. A command that sleeps 600 ms (native plugin): the UI renders and scrolls meanwhile; nothing is drawn for 250 ms, then `running ◇ <plugin>: <title>…`; after 2 s `· waiting…`; a second run (key, palette, menu, Extensions) toasts `busy · still running` and does not queue; a command of another plugin runs.
9. A command returning `SendToRecast` opens a preloaded Recast tab and never sends; one returning nothing toasts `<title> · done`; one returning `Notify` toasts the cleaned text, prefixed, ≤44 cells.
10. A Rhai command over budget faults the plugin: Error toast, rows disabled with `faulted, reload it`, Extensions has the reason; `{extensions.reload}` restores the rows.
11. The answer of a command whose plugin was unloaded meanwhile applies **no** effect and shows no toast.
12. Plugin disabled or unloaded: its palette and Space rows vanish at once; its `[plugincmd-<key>]` table is **byte-identical** in the file; the chord does nothing; help shows the muted `plugin not loaded` row; reloading restores the row with the key live.
13. Extensions: the `commands` block lists accepted and refused commands with the exact reasons of §12.5, at most 3 refused rows then `+N more refused`; a plugin with 20 commands shows 16 and the cap refusal; a second plugin pushing past 128 total gets `too many plugin commands (128)`; the Warn toast once per load.
14. `[plugincmd-x] scan = "ctrl+q"` (a built-in global chord): the loader warning names both actions, the live keymap keeps the built-in, the file is untouched, Extensions shows `✗ … taken · used by Quit`; a chord also bound in a pane context is a Shadow (Info), not an error.
15. The `bind` line and `Copy keymap line` copy the two lines; the toast reads `◇ <plugin>: keymap line copied`.
16. Every message of §12.7 at 44 cells with a 16-cell id and a 32-character title (cut order as stated), with `color = "none"` and `glyphs = "plain"` (no `◇`/`✗`/`…`, every cue still carried by a word), and at 60×16.
17. The tutorial's headless run (chapters 1 to 7 and the last card) passes with a plugin that registers commands loaded; no plugin command row is selected by any step; the last card's new row renders (§12.12).
18. Terminal below the minimum (smaller than 60×16): the existing "terminal too small" state is shown; no command runs; nothing here draws.

### 12.11 Keys (action ids only, no chords chosen)

New ids; **rows to add to `keybindings.md` §3.11**, all ⓟ none (the user decides defaults in one pass):

| Action id | Title (palette) | Context | Suggested chord | Default |
|---|---|---|---|---|
| `plugin.command` | `◇ <plugin>: <title>` (runtime rows, category Extensions; not in the static list) | global, only via `[plugincmd-<key>]` | none: the user's, per command | none |
| `extensions.copy_command_key` | `Extensions: Copy keymap line` | `[extensions]` | none | none |

Reused: `app.palette`, `leader.open`, `nav.confirm`, `nav.context_menu`, `app.help`, `extensions.show`, `extensions.load`, `extensions.reload`, `recast.switch_to`, `findings.show`.

### 12.12 Open points

1. **The last-card row against QA-2305. Decided 2026-12-07 (orchestrator): help only.** Design §11 asked for a last-card row naming `extensions.load`, but the card lists only keys a chapter taught (`the_last_card_lists_only_taught_keys_each_once`) and no chapter loads a plugin; a prose line would still show an untaught key. So, as PC2 did for `settings.open_plugin`, `extensions.load` is reached through help (§12.6, the Extensions rows) and Extensions' empty state; the tutorial and its tests do not change.
2. **Keymap editor (J2).** Should Settings › Keymap list `plugin.command` rows? Recommendation: not in PC3: rows exist only while a plugin is loaded and need runtime ids; the `keymap.toml` line and the copy action are the path; revisit with PC6.
3. **Space menu height** with both groups (a plugin tab on screen and plugin commands) is up to 14 rows; recommendation: keep the rule in §12.3 (bottom group gives way first) rather than capping the plugin tab's group.

### 12.13 Tutorial checklist (PC3, plugin commands)
- Main tutorial:  none (the tutorial loads no plugin; no chapter step reaches the Space menu's App column or the palette's Extensions rows, and with no plugin loaded neither changes)
- First visit:    none (no lens or tool is new: the palette and the Space menu already have tours or none; a command is found through `◇` rows the palette and the Space menu already draw, and Extensions' empty state names `{extensions.load}`)
- Live tip:       none (a tip would need a new fixed state check, `a plugin registered commands`, for little; the group, the palette rows and the Extensions block already point)
- Practice:       none (a task would need a loaded plugin, which the tutorial never loads for the user; Practice list rule, `tour.md` §15)
- Last card/help: help only (decision in §12.12 item 1): the help's `Plugin commands` section (§12.6) and the Extensions rows show `extensions.load` with its live key, never a hard-coded key; no last-card row (QA-2305: the card lists only keys a chapter taught)
- Data and test:  no tutorial data changes; the tutorial's headless run passes with a command plugin loaded (acceptance 17)

## 13. Manifest, capabilities and consent [PC6]

Status: spec, 2026-12-07. Binding design: `docs/arch/plugin-contributions.md` §6.7 (manifest), §6.8 (capabilities), D3 (autoload), D9 (bare script = API 1.2), §9 (`PC6`, plugin API **1.6**; PC3 took 1.5), §11. This section adds a **directory plugin** to what Extensions lists, a **consent dialog**, a **capability and autoload block** in the detail pane, and a **not-yet-loaded section** in Settings. It builds on §8, §8.1 and §12 and changes none of their rows. Rules obeyed: **no new colour token** (`ok`, `warn`, `danger`, `accent`, `text_muted`, `text_disabled`, `selection` as everywhere); **no default chord** (every key below is an `{action.id}` placeholder; the new ids go to the provisional table, §13.13); `◇` (plain `~`) is HEXE's mark and every message about a plugin starts with it and the plugin's id; plugin text is untrusted (§13.5).

### 13.1 What it is, in one paragraph

A plugin can now be a **folder** with a `plugin.toml` (`<config>/plugins/<dir>/`), which says before any code runs what the plugin is, what it wants to be allowed to do and which settings it has. HEXE shows that, asks once, and remembers the answer **against the exact bytes of the plugin**: change a file and HEXE asks again. A plugin that wants nothing sensitive never asks. A bare `<stem>.rhai` keeps working exactly as before and can hold no permission. Nothing here ever runs a plugin's code to find out what it is.

### 13.2 What HEXE says before a plugin's code runs

A **scan** (reads `plugin.toml` and hashes the files, **never on the UI thread**, never runs code) happens at startup, when Extensions is shown, after `{extensions.load}` and on `{extensions.rescan}` (no file watcher in this item). Each folder under `<config>/plugins/` that holds a `plugin.toml` is one row; each top-level `*.rhai` is one row; a folder with `*.rhai` files and **no** `plugin.toml` is one row too, `INVALID` (`no plugin.toml`), so a user who dropped scripts into a folder learns why nothing happens; other folders are ignored.

**List row** (existing layout of §8: state word first, name fills; the state words are the existing ones plus `INVALID`, so the column does not widen): `UNLOADED  Acme OAST   asks`. After the name, right-aligned, one **tag** in `warn` (hidden first when the row is narrow; the detail pane carries it): `asks` (needs consent), `changed` (files changed since the grant), `partial` (running with some access refused). No tag: nothing to decide. `INVALID` is in `danger`; its row name is the **folder name** escaped (the manifest cannot be trusted for a name).

**Detail** (same label column of 9 cells, `text_muted` labels; the new rows are marked ★; every plugin-supplied value goes through the cleaning of §13.5):

| Row | Not loaded (from the manifest) | Bare script | Loaded |
|---|---|---|---|
| title (bold) | `name`, cleaned, 32 | the file stem | as manifest |
| `id` | `id` | `script.<stem>` | as now |
| `version` | `version` + `api 1.6` | `—  api 1.2` (D9: a script cannot say) | as now |
| `source` ★ | `Rhai · directory plugins/<dir>` | `Rhai · script <stem>.rhai` | as now plus the folder |
| `state` | `UNLOADED` + the cue below | `UNLOADED` | `ENABLED · N of M allowed` when it asked |
| `surfaces` | **declared** surfaces, from the manifest (`settings`, `oracle`, and `commands`/`views` only when the manifest names them) with a muted `declared` | `unknown until loaded` (muted) | **registered** surfaces as now |
| `access` ★ | one row per requested capability, §13.6 | `none · a script cannot hold access` | §13.6 |
| `autoload` ★ | §13.7 | `off · needs a plugin.toml` (muted, no button) | §13.7 |
| `description` | `description`, cleaned, 2 lines + `…` (full text is not hidden: it is the first thing the dialog shows) | none | as now |
| `settings` | `2 fields · open` (§13.8) | none until loaded | as now (§8.1) |

The state cue after the word, in the detail's `state` row:

| Situation | State word | Cue (exact) | Colour |
|---|---|---|---|
| No gated capability requested | `UNLOADED` | `ready · nothing to approve` | `text_muted` |
| Gated capabilities, no grants entry for this hash | `UNLOADED` | `asks before it loads · N access requests` (`1 access request`) | `warn` |
| Entry for this hash, all granted | `UNLOADED` | `approved · N of N allowed` | `text_muted` |
| Entry for this hash, some refused (declined or revoked) | `UNLOADED` | `approved · M of N allowed` | `text_muted` |
| Entry exists for an **older** hash | `UNLOADED` | `files changed · asks again` | `warn` |
| Loaded, all granted / none requested | `ENABLED` | `N of N allowed` / none | `ok` word as now |
| Loaded, some refused | `ENABLED` | `M of N allowed` | word as now; cue `warn` |
| A gated registration was refused (§13.9) | `ENABLED` (not `FAULTED`) | `M of N allowed · K refused` | cue `warn` |
| Manifest or files rejected | `INVALID` | the reason line (§13.3), `danger`, 2 lines max, hung under the 9-cell label column | `danger` |
| Files changed on disk after the plugin loaded | unchanged | `files changed since load · reload to review` | `warn` |

A plugin whose files changed **after** it loaded keeps running the bytes the user approved (the host read the files once, hashed and ran those same bytes); its stored grant stops counting at the next start (§13.7) and a reload asks again.

### 13.3 When the manifest is invalid

State `INVALID`, never loadable (`extensions.enable` is disabled with the reason as its toast, `◇ <plugin>: invalid manifest`; the row menu says `Enable (invalid manifest)` in `text_disabled`). The detail shows the folder, the **reason**, and nothing the manifest claims. The reason line is one of these (exact; `<x>` is manifest text through the **escape model** of `settings.md` §4.4 (`\xNN`, `\u{…}`, `escape` style) and cut to 40 cells in the middle; the whole reason wraps to at most 2 lines and then ends `…`):

| Reason (exact) | When |
|---|---|
| `no plugin.toml` | folder with scripts and no manifest |
| `plugin.toml over 64 KiB` | size cap (design §6.7) |
| `plugin.toml is not UTF-8 text` | bytes are not valid UTF-8 |
| `plugin.toml line N: <message>` | TOML syntax; message is the parser's, escaped, cut to the line |
| `plugin.toml: unknown field "<x>"` | `deny_unknown_fields` |
| `plugin.toml: missing "<x>"` | `id`, `name`, `version`, `api`, `runtime` or `entry` missing |
| `id "<x>" not allowed (a-z 0-9 . _ - up to 64)` | character or length |
| `id "<x>" is reserved (script.* and hexe.*)` | reserved prefix |
| `id "<x>" is also used by <folder>` | two folders, one id (the **later by folder name** is `INVALID`, the first keeps its row) |
| `api "<x>" is not 1.x` | major other than 1, or unparsable |
| `api 1.9 needs a newer hexe` | minor above the build's (1.6) |
| `runtime "<x>" is not supported` / `runtime "process" needs a newer hexe` | unknown / PC8 not built |
| `unknown capability "<x>"` | a name outside the §13.5 table (a typo must not silently mean "none") |
| `net:<host> not allowed (exact names, no wildcard)` | host with `*`, a space, a scheme, a port or a path; hosts are `[a-z0-9.-]`, lower case, 1–253 |
| `more than 8 net hosts` | cap |
| `entry "<x>" not found` / `entry "<x>" is outside the folder` | missing, or `..`/absolute/symlink out of the folder |
| `too many files (64)` / `over 4 MiB` | directory caps |
| `file "<x>" cannot be read` | permission or I/O (the OS reason is not shown: it may carry a path outside the plugin) |
| `plugin.toml is outside the folder` | `plugin.toml` is a symlink (never followed; PC6 playtest, QA-2736) |

The row stays in the list **after** a fix: the next scan replaces it. A folder that disappears leaves no row; its grants entry stays in `grants.toml` untouched (never deleted by HEXE; §13.12 item 3).

### 13.4 The consent dialog

**When it opens.** Only by a **user's enable action** on a plugin that requests at least one gated capability for which this hash has no answer: `{extensions.enable}` or `{extensions.load}` (row menu, palette, detail, click on `[ Enable… ]`), or `{extensions.review_access}` (`[ Grant… ]` on an enabled plugin, §13.6; the dialog then lists only the ungranted ones and its title is `Allow more for <plugin>?`). It **never** opens: at startup (autoload loads only what is already approved, §13.7); from a plugin, hook, command or timer; because a scan found a plugin; while the tutorial is active (§13.14); or while another modal owns the screen (the enable waits for that modal to close; it is not queued past it: the user presses enable again). A plugin that requests nothing gated is enabled with **no** dialog and no grants entry. Bare scripts never get a dialog.

**Shape.** HEXE's own heavy-border dialog frame (as `Delete project data…` in `settings.md` §18.11 and the Apprentice start confirm): title `Enable <plugin>?` (plugin id cleaned, cut to 20 cells), **`[ Cancel ]` is the focused button when it opens** and the default of Enter and Esc; **no letter accelerators**; the key line `Tab, arrows move · Enter picks · Esc cancels` (`text_muted`) sits **under** the buttons. The title and every label of the frame are drawn by HEXE; the plugin's name, version, description and hosts appear only as values in the body, after the chrome rule, so a plugin cannot title or restyle the dialog (design §9 `PC4` rule carried over).

**Body, top to bottom** (width inner − 4):

1. `<name> <version> · api <api> · plugins/<folder>` (name cleaned and cut; the folder is the real folder name, escaped).
2. The plugin's description, cleaned, wrapped, **at most 2 lines** (`…` after); it is plugin text and is marked by sitting under the identity line, not by being styled like HEXE's sentence.
3. `It asks to:` and **one bullet per request**, in the design's table order, each one plain sentence (a bullet wraps under its first letter; **a bullet is never cut**, the body scrolls instead, §13.4 sizes):

| Request | Sentence (exact) |
|---|---|
| `history.read` | `read past exchanges from your history, beyond what its hooks saw` |
| `secrets` | `read its own secret settings from the keychain` |
| `oracle.provider` | `be your Oracle backend: it sees every payload and every interaction` |
| `net:<host>`, one bullet **per host**, in manifest order | `have HEXE send requests to <host>` (the host exactly as stored; at most 8 bullets, so each host is on screen or one scroll away, never summarised as "and 3 more hosts") |
| `send` (PC9; before PC9 builds) | `ask HEXE to send one request, after HEXE's own confirm` |
| `exec` (PC8; before PC8 builds) | `run as a program of its own: <command line>`; the command line is a `text` value in the escape model, **wrapped in full, never cut**, so the user sees exactly what would run |

   A capability the running HEXE does not implement yet (`send`, `exec` before PC9/PC8) is listed under a muted line `Not available in this version:` as `✗ <name>`, cannot be granted and is not counted in `Grant and enable`; the plugin can still be enabled without it.
4. A closing line in `text_muted`: `Nothing runs until you choose. Cancel changes nothing.` (when the dialog is a **re-ask** after changed files, it begins instead `Its files changed since you last allowed it.` and the line after it `Read what it asks again.`).

**Buttons** (left to right, least to most access; stacked in the same order top to bottom when they do not fit on one line, never split):

| Button | Does |
|---|---|
| `[ Cancel ]` (default, focused first) | Closes. Nothing written, nothing loaded, no grants entry. Toast Info `◇ <plugin>: not enabled`. Esc and a click outside the dialog do the same (a click outside is swallowed). |
| `[ Enable without these ]` | Loads the plugin with **no** gated capability. Writes the entry for this hash with `granted = []` (so it is not asked again for this hash; `Grant…` in Extensions reopens the question). Toast `◇ <plugin>: enabled · 0 of N allowed`. A gated registration is then refused `needs <cap> · not granted` (§13.9). |
| `[ Grant and enable ]` | Writes the entry (hash, every listed capability that can be granted) and loads the plugin. Toast `◇ <plugin>: enabled · N of N allowed`. Not offered as the default and never focused first. |

On `Grant…` for an already-enabled plugin the buttons are `[ Cancel ]  [ Grant ]` (no load happens; the new grants apply at once; a provider registered earlier and refused is **not** re-registered by itself: the toast says `reload to use it`, `◇ <plugin>: access granted · reload to use`).

**Keyboard and mouse.** `Tab`/`Shift+Tab` and left/right (up/down when stacked) move between buttons; `{nav.confirm}` presses the focused one; `{nav.cancel}` is Cancel; `PgUp`/`PgDn` and the wheel scroll the body while it is taller than the frame (buttons and key line are **pinned**, never scrolled off, and a muted `↓ N more` / `↑` cue sits at the body's edge when it scrolls, **in cells no body text uses**: `↓ N more` has the body's last row to itself, right-aligned, and the text is wrapped two cells short of the right edge so `↑` has a column of its own; a body that fits has neither and keeps its full width). Mouse: a button fires **on release inside its target** (`interaction.md` §6; a press then a drag off cancels the press), hover highlights it, the wheel scrolls the body. **Both grant buttons are disabled for 400 ms after the dialog opens** (input arrives; a key held from a previous action cannot grant), drawn `text_disabled`, a press in that window does nothing and does not move focus. A click, a held `{nav.confirm}` or a paste that was in flight when the dialog opened cannot press anything.

**Sizes.** Dialog width `min(72, W−4)` (72 at 120 and at 80, 56 at 60), centred; height = content + 2, at most `H−2` (14 at 60×16; 22 at 24 rows). Buttons on one line need 61 cells of inner width; below that (the 60-column case) they stack.

```
┏ Enable acme.oast? ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┓
┃                                                                      ┃
┃  Acme OAST 0.3.0 · api 1.6 · plugins/acme-oast                       ┃
┃  Oracle provider for Acme's interaction server                       ┃
┃                                                                      ┃
┃  It asks to:                                                         ┃
┃   • read past exchanges from your history, beyond what its           ┃
┃     hooks saw                                                        ┃
┃   • be your Oracle backend: it sees every payload and every          ┃
┃     interaction                                                      ┃
┃   • have HEXE send requests to oast.acme.example                     ┃
┃                                                                      ┃
┃  Nothing runs until you choose. Cancel changes nothing.              ┃
┃                                                                      ┃
┃  [ Cancel ]   [ Enable without these ]   [ Grant and enable ]        ┃
┃      Tab, arrows move · Enter picks · Esc cancels                    ┃
┃                                                                      ┃
┗━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┛
```

120×40 (the dialog above is what a 120×40 terminal shows, centred, 72 wide, 18 high; nothing behind it is dimmed differently from other dialogs). At 80×24, the same frame with the blank rows and the folder dropped and the same width; the description line stays (UX ruling R2, PC6 fix round: what the plugin says it is belongs beside what it asks):

```
┏ Enable acme.oast? ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┓
┃  Acme OAST 0.3.0 · api 1.6                                           ┃
┃  Oracle provider for Acme's interaction server                       ┃
┃  It asks to:                                                         ┃
┃   • read past exchanges from your history, beyond what its           ┃
┃     hooks saw                                                        ┃
┃   • be your Oracle backend: it sees every payload and every          ┃
┃     interaction                                                      ┃
┃   • have HEXE send requests to oast.acme.example                     ┃
┃  Nothing runs until you choose.                                      ┃
┃                                                                      ┃
┃  [ Cancel ]   [ Enable without these ]   [ Grant and enable ]        ┃
┃      Tab, arrows move · Enter picks · Esc cancels                    ┃
┗━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┛
```

At 60×16 (56 wide; shown 44 here to fit the page; at 56 each line is the same words with two more cells of room): three stacked buttons, the body scrolls above them; the cue has the body's last row to itself (it never shares a row with a bullet, so no host or sentence is cut; UX U1, PC6 fix round):

```
┏ Enable acme.oast? ━━━━━━━━━━━━━━━━━━━━━━━┓
┃  Acme OAST 0.3.0 · api 1.6               ┃
┃  Oracle provider for Acme's interaction  ┃
┃  It asks to:                             ┃
┃   • read past exchanges from your        ┃
┃     history, beyond what its hooks       ┃
┃                              ↓ 5 more    ┃
┃  [ Cancel ]                              ┃
┃  [ Enable without these ]                ┃
┃  [ Grant and enable ]                    ┃
┃  Tab move · Enter pick · Esc cancels     ┃
┗━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┛
```

Below 60×16 the existing "terminal too small" state is shown and **no dialog opens** (the enable toasts `◇ <plugin>: terminal too small`; nothing is granted or written).

**If the files change while the dialog is open.** The dialog holds the hash it was opened for. On **any** grant or enable press HEXE re-reads and re-hashes once, **loading exactly the bytes it hashed**. If the hash differs: nothing is granted or loaded, the dialog stays open but is **rebuilt from the new files** with the re-ask opening (§13.4 body 4), `[ Cancel ]` focused, and the toast Warn `◇ <plugin>: files changed · review again`. If the new manifest is invalid the dialog closes and the toast reads `◇ <plugin>: invalid manifest` (the row says why). `[ Cancel ]` never re-reads.

### 13.5 Capabilities as Extensions names them

One word list for the dialog, the detail and the toasts (design §6.8). A capability name is shown as written in the manifest (`history.read`, `net:oast.acme.example`); the table says what the row's second line reads, in Extensions only (the dialog uses the sentences of §13.4):

| Name | Detail hint (muted, after the row when the pane is ≥ 100 cells wide) |
|---|---|
| `history.read` | `reads past exchanges` |
| `secrets` | `reads its own secrets` |
| `oracle.provider` | `sees every payload and interaction` |
| `net:<host>` | `HEXE sends requests there` |
| `send` | `PC9 · not available yet` |
| `exec` | `PC8 · not available yet` |

**Cleaning.** Every plugin string on these surfaces (name, description, version, hosts, folder name, the exec command line) goes through the **chrome rule** of `settings.md` §18.7 (control, bidi and zero-width characters, box-drawing and block characters become `·`, a leading run of mark glyphs is stripped, whitespace collapses), **except** values that must be exact to be honest: a host and an exec command line are shown in the **escape model**, never cleaned (a host with a hidden character is a manifest error, §13.3, so a host on screen is always plain). HEXE draws the `◇`, the frame, the verbs and the buttons; a manifest cannot add a row, a button, a rule or a second marker.

### 13.6 Extensions detail: the `access` block

A block after `surfaces` and before `settings` (§8.1), same label style, shown for every plugin that requests at least one capability (a plugin that requests none shows `access  none requested` in `text_muted` when loaded, and no row while not loaded). One row per requested capability, in manifest order, **one state each**:

| State | Mark and word | Colour | Button |
|---|---|---|---|
| Not yet answered (never enabled for this hash) | `– requested` | `text_muted` | none (the row's plugin has `[ Enable… ]` in the header) |
| Granted | `✓ granted` | `ok` | `[ Revoke ]` |
| Refused (the user declined, or revoked, or files changed) | `✗ refused` (`asks again` after a change) | `warn` | `[ Grant… ]` (opens the dialog for the ungranted ones) |
| Not available in this version (`send`, `exec`) | `✗ not available` | `text_muted` | none |

A line under a refused row counts what the plugin tried: `1 registration refused · needs oracle.provider` (wraps hung under the label column). The count is of **this load** (it resets on reload).

- **Revoke** (action `extensions.revoke`, `[ Revoke ]`, row menu `Revoke <capability>`): no confirm (it only narrows access). It **withdraws the capability at once and does not unload or fault the plugin**: registrations that depend on it are dropped through their handles (an Oracle provider stops being selectable and, if it was the selected backend, `[oracle]` shows `backend "plugin:<id>/<name>" · plugin lacks access` and **does not fall back** to another backend; PC7 owns that wording), a `net:<host>` fetch answers "refused", `history.read` and `secrets` calls answer empty. Each such refusal is counted on the row (`N refused`) and never a fault. The entry in `grants.toml` is updated (the capability leaves `granted`; the hash stays; autoload is **not** changed). Toast Info `◇ <plugin>: <capability> revoked`; the row becomes `✗ refused` with `[ Grant… ]`. Reload or restart does not re-grant it.
- **`[ Grant… ]`** (action `extensions.review_access`; also an `Enable…` row menu entry for an unloaded plugin) opens the consent dialog (§13.4) for the ungranted capabilities only.
- **Cursor and scrolling** as the `commands` block (§12.5): Up/Down move a cursor over the capability rows (`selection` style across the pane), arrows at the ends scroll the pane, the wheel always scrolls and never moves the cursor. `{nav.confirm}` on a row presses its button. Each button is a hit target; a button is never split (it goes to the next line behind the 9-cell indent first).
- **Header button.** An `UNLOADED` plugin that asks shows `[ Enable… ]` under `state` (the ellipsis says a question follows); one that asks nothing shows `[ Enable ]`. Both run `extensions.enable`.

Extensions detail at 120×40, an enabled plugin with one capability refused and autoload off (the pane is wider; this is the same text at 76 cells):

```
┌ Details ─────────────────────────────────────────────────────────────────┐
│Acme OAST                                                                 │
│id        acme.oast                                                       │
│version   0.3.0  api 1.6                                                  │
│source    Rhai · directory plugins/acme-oast                              │
│state     ENABLED · 2 of 3 allowed                                        │
│surfaces  oracle settings                                                 │
│access    ✓ history.read            granted  [ Revoke ]                   │
│          ✓ net:oast.acme.example   granted  [ Revoke ]                   │
│          ✗ oracle.provider         refused  [ Grant… ]                   │
│            1 registration refused · needs oracle.provider                │
│autoload  off · [ Turn on ]                                               │
│settings  2 fields · open                                                 │
│stored    project 0 keys · user 0 keys                                    │
└──────────────────────────────────────────────────────────────────────────┘
```

At 80×24 the pane is the narrower right column; a **changed** plugin, unloaded, asks again; the autoload row is exactly the design's line, wrapped:

```
┌ Details ─────────────────────────────────────────┐
│Acme OAST                                         │
│id        acme.oast                               │
│version   0.3.1  api 1.6                          │
│state     UNLOADED · files changed                │
│access    – history.read          asks again      │
│          – net:oast.acme.example asks again      │
│autoload  files changed · autoload off            │
│          · enable to review                      │
└──────────────────────────────────────────────────┘
```

**Native plugins** (user decision 2026-12-12). A plugin compiled into hexe has no manifest, no dialog and no autoload row. One that declares capabilities in `Plugin::capabilities()` gets an `access` block with no button: `✓ secrets  built in` (`ok`) for `secrets`, which it holds because it is part of the hexe binary; `✗ <capability>  not granted` (`text_muted`) for any other; under them, in `warn`, `K refused · <reason>` for what it tried without. One that declares nothing and was refused nothing shows no `access` row, as before PC6; one that declares nothing and read a secret shows `access  none declared` and `K refused · needs secrets · not granted`.

### 13.7 Autoload

Row `autoload`, after `access`:

| State | Row text | Button |
|---|---|---|
| Never turned on | `off` | `[ Turn on ]` (enabled only while the plugin is `ENABLED` and its files still hash to the grants entry; else `text_disabled` with the reason on press: `enable it first` / `reload to review first`) |
| On, hash unchanged | `on · pinned 9f3c1a2b` (first 8 hex digits of the SHA-256, `text_muted`) | `[ Turn off ]` |
| Was on, files changed | `files changed · autoload off · enable to review` (`warn`) | none: the way back is the enable action, which asks again |
| No plugin.toml (bare script) | `off · needs a plugin.toml` (`text_muted`) | none |
| Plugin `INVALID` | no row | |

- **What it means.** At startup HEXE loads a plugin by itself only if its entry in `grants.toml` says `autoload = true` **and** the SHA-256 over every file of the plugin (sorted by relative path, name and bytes) equals the entry's hash. Nothing else loads at start, ever: a plugin dropped into the folder, or edited, waits for the user.
- **Where it lives.** `<state dir>/plugins/grants.toml` (0600, written atomically as the store files are, `project::fsutil::write_atomic`), per plugin id: hash, granted list, `autoload`. **Never** `config.toml` (a shared dotfile must not load code; D3), never `project.toml`. Extensions says so once, in the row's tooltip/help line: `kept in this machine's state folder, not in config.toml`.
- **Turn on** (`extensions.autoload`): one action, **no extra dialog** (the user's own click on a visible button, pinned to what they just approved; the toast states the pin): Info `◇ <plugin>: autoload on · pinned 9f3c1a2b`. It re-hashes first; if the files differ from the running plugin the row says `reload to review first` and nothing is written. **Turn off**: Info `◇ <plugin>: autoload off`.
- **Changed files.** At the next scan the entry's hash no longer matches: the grants stop counting and autoload is off for that plugin **in effect** from that moment; the file is only rewritten when the user acts (enable → asks again → writes the new hash; HEXE never deletes an entry for a plugin it cannot see). Extensions shows the row (`UNLOADED · changed`, the `autoload` line above, the access rows `– … asks again`).
- **At startup.** The scan runs on the background pool; autoload-on plugins with unchanged hashes load as `LOADING` then `ENABLED` and their toasts are the ordinary lifecycle ones. For ones **skipped because their files changed** HEXE shows **one** Warn toast (per start, not per plugin when several): one plugin `◇ <plugin>: files changed · autoload off`; more `N plugins changed · autoload off` (+ the trailing key `{extensions.show}` when it fits); the Extensions rows are the detail. Status bar: Extensions gets no badge. A skipped plugin never opens a dialog.
- **Grants file unreadable** (wrong tag, unparsable, over 1 MiB): HEXE treats everything as ungranted and autoload as off, leaves the file **untouched**, shows `grants.toml unreadable · nothing granted` (`danger`) as the first line of Extensions' list pane, and **refuses every enable that needs to write an entry** (`◇ <plugin>: grants not saved · not enabled`): fail closed. The same text if a write fails.

### 13.8 Settings for a plugin that has not run

`settings.md` §18.10 says a not-loaded plugin has no section. PC6 changes that **for directory plugins only**, because their settings are in the manifest (`[settings]`, the same `FieldSpec` as code registers). Decision: the section **shows and is editable**.

- **Where and how.** Under the `── Plugins ──` heading in load order, then not-loaded ones by id; row `◇ <name>` with the **name in `text_muted`** (not `text_disabled`, which §18.1 uses for "no search match"); count slot and `!N` as for any section. The pane's pinned line (§18.7 measure 3) reads `◇ <plugin> · not loaded · applies when it is enabled` instead of its usual text; the footer for a field says `applies when enabled` where a loaded plugin's says `applies now`.
- **Why editable.** The fields are plain data validated by the same code as a loaded plugin's; editing writes `[plugins.<key>]` through the ordinary Settings write, which already survives a plugin that is not loaded byte for byte (PC2 acceptance). A user needs to set a server or a token **before** enabling, so the first run is already configured. A `secret` field goes to the keychain as always; no keychain: the field says why and stays empty (D10).
- **Not shown** for: `INVALID` plugins (their manifest is not trusted to describe anything), bare scripts (settings come from `fn settings()` at load, as before), and a plugin with no `[settings]`.
- **Changed files.** The section is built from the **current** manifest and the pinned line adds `files changed`. Values are never dropped by a manifest edit (unknown keys stay in the file).
- **Once loaded** the section is what the code registered (PC2). The **subset rule**: registered settings must be a subset of the manifest's; the excess is refused with the reason `not declared in plugin.toml` (shown on the Extensions `settings` line, `✗ refused · …`, as §8.1's refused case). Manifest-only fields that the code does not register stop being shown while it runs; their values stay in the file.
- **Plugin settings and consent never mix**: Settings has no consent control and never opens the dialog; its pinned line for a plugin that asks reads `not loaded · asks before it loads · Extensions` (`Extensions` is a link, `accent` and underlined, and a hit target that runs `extensions.show`; when the line gives way to a shorter form the word is not drawn and nothing there is clickable. As built in the PC6 fix round it shows Extensions without moving its selection; selecting that plugin's row is a follow-up).

### 13.9 Refused registrations

A registration that needs a capability the plugin does not hold, or is not in the manifest, is **refused and recorded**, never a fault (design §6.8, the `RefusedView` pattern); the plugin's other surfaces stand and it stays `ENABLED`.

| Case | Row reason (exact), in the block of its surface and counted in `access` | Plugin |
|---|---|---|
| Gated registration, capability not granted | `needs <capability> · not granted` | manifest plugin |
| Gated registration from a bare script | `needs a plugin.toml` | bare script |
| `setting_secret(key)` in a bare script (answers `()`), and each `secret: true` field of its `settings()` (left out of its section; the other fields work, a section of only secret fields is refused) | `needs a plugin.toml` | bare script (user decision 2026-12-12, design D9) |
| A native plugin reads a secret without declaring `secrets` in `Plugin::capabilities()` | `needs secrets · not granted` | native |
| Registers a settings section, provider or capability the manifest did not declare | `not declared in plugin.toml` | manifest plugin |
| Declares a capability in code that the manifest did not request | `not declared in plugin.toml` | manifest plugin |

Refused rows use the existing refused style (`✗` and reason in `danger`, id cleaned; §8). A Warn toast once per load: `◇ <plugin>: K refused · not granted` (for the `not declared` cases `◇ <plugin>: K refused · not declared`), cut order: the key, then the id. They are never a hard error, so a plugin that asks for more than it was given still works.

### 13.10 Copy table (every string; example plugin `acme.oast`, cells counted, `◇` and `…` one cell each)

Toasts are ≤ **44** cells; the attributed builder of §12.7 applies (cut order: trailing key, then the capability or title, then the id to 4, the reason last).

| Where | Severity | Copy | Cells |
|---|---|---|---|
| Enabled, all granted | Info | `◇ acme.oast: enabled · 3 of 3 allowed` | 37 |
| Enabled, some or none | Info | `◇ acme.oast: enabled · 1 of 3 allowed` | 37 |
| Dialog cancelled | Info | `◇ acme.oast: not enabled` | 24 |
| `Allow more for …` cancelled (plugin stays as it was) | Info | `◇ acme.oast: access unchanged` | 29 |
| Access added to a running plugin | Info | `◇ acme.oast: access granted · reload to use` | 43 |
| Revoked | Info | `◇ acme.oast: net:oast.acme.example revoked` | 42 |
| Autoload on | Info | `◇ acme.oast: autoload on · pinned 9f3c1a2b` | 42 |
| Autoload off | Info | `◇ acme.oast: autoload off` | 25 |
| Autoload press, plugin not enabled | Warn | `◇ acme.oast: enable it first` | 28 |
| Autoload press, files differ from the running plugin | Warn | `◇ acme.oast: reload to review first` | 35 |
| Startup, one skipped | Warn | `◇ acme.oast: files changed · autoload off` | 41 |
| Startup, several skipped | Warn | `3 plugins changed · autoload off` (+ ` · {extensions.show}` when it fits) | 32 |
| Files changed while dialog open | Warn | `◇ acme.oast: files changed · review again` | 41 |
| Enable of an invalid manifest | Error | `◇ acme.oast: invalid manifest` | 29 |
| Enable while the tutorial runs | Info | `◇ acme.oast: asks after the tutorial` | 36 |
| Enable below 60×16 | Warn | `◇ acme.oast: terminal too small` | 32 |
| Grants not saved (write or read failed) | Error | `◇ acme.oast: grants not saved · not enabled` | 43 |
| Registrations refused, once per load | Warn | `◇ acme.oast: 2 refused · not granted` | 36 |
| Registrations refused, undeclared | Warn | `◇ acme.oast: 2 refused · not declared` | 37 |
| Script gated registration | Warn | `◇ script.mine: 1 refused · no plugin.toml` | 42 |

| String | Copy | Where |
|---|---|---|
| Dialog title | `Enable acme.oast?` / `Allow more for acme.oast?` | frame |
| Dialog intro | `It asks to:` / re-ask opening `Its files changed since you last allowed it.` + `Read what it asks again.` | body |
| Dialog closing | `Nothing runs until you choose. Cancel changes nothing.` | body (80 cols: `Nothing runs until you choose.`) |
| Dialog key line | `Tab, arrows move · Enter picks · Esc cancels` (44) | under buttons; at 56 wide `Tab move · Enter pick · Esc cancels` (35) |
| Buttons | `[ Cancel ]` `[ Enable without these ]` `[ Grant and enable ]` `[ Grant ]` | dialog |
| Detail buttons | `[ Enable… ]` `[ Enable ]` `[ Revoke ]` `[ Grant… ]` `[ Turn on ]` `[ Turn off ]` | Extensions |
| List tags | `asks` `changed` `partial` | list row |
| Cues | `ready · nothing to approve`, `asks before it loads · N access requests`, `approved · M of N allowed`, `files changed · asks again`, `files changed since load · reload to review` | `state` row |
| Autoload row | `off`, `on · pinned 9f3c1a2b`, `files changed · autoload off · enable to review` (47), `off · needs a plugin.toml` | detail |
| Access states | `– requested`, `✓ granted`, `✗ refused`, `✗ not available`, `asks again` | detail |
| Access refusal count | `1 registration refused · needs oracle.provider`, `N registrations refused` | detail |
| Grants-file line | `grants.toml unreadable · nothing granted` (40) | list pane |
| Not-available line | `Not available in this version:` | dialog |
| Settings pinned line | `◇ acme.oast · not loaded · applies when it is enabled` | Settings pane |
| Plain/no-colour | `◇` is `~`, `✓` `+`, `✗` `x`, `–` `-`, `…` `...`; every state still carries a word (`granted`, `refused`, `requested`, `asks again`) | all |

### 13.11 Mouse and menus

- **List row**: click selects; the row menu (right-click, `{nav.context_menu}`) gains, for an unloaded plugin, `Enable…` (or `Enable`, `extensions.enable`), `Review access…` (for a loaded plugin with ungranted capabilities), `Revoke <capability>` (one per granted one; at most 8) and `Autoload on` / `Autoload off`; `INVALID` rows show `Enable (invalid manifest)` disabled. All are also palette rows (category Extensions) and, where they act on the detail cursor, hit targets there.
- **Detail**: every `[ … ]` is a hit target and an action; the capability rows are cursor rows (§13.6); the `autoload` row's button is a target; `settings  … open` is as §8.1.
- **Keyboard parity**: each button is reachable by arrows and Enter in the pane **and** by its palette action; nothing is mouse-only; nothing but the dialog's own keys is hidden (the dialog's key line is on screen).

### 13.12 Persistence, in one place

1. `<state dir>/plugins/grants.toml`: per plugin id, `hash = "<sha256 hex>"`, `granted = [...]`, `autoload = bool`, 0600, atomic write, ≤ 1 MiB, ≤ 256 entries (oldest not-seen entries are **not** pruned automatically; see open point 5).
2. The hash covers every file of the plugin (relative path and bytes, sorted), so a renamed or added file changes it; ignored: nothing inside the folder (a hidden file counts). The 64-file and 4 MiB caps (§6.7) bound the work; hashing is on the background pool.
3. HEXE **never deletes** an entry for a folder it cannot see (a plugin on an unmounted disk keeps its answers) and never writes anything for `INVALID`, bare scripts, or a cancelled dialog.
4. Autoload and grants never enter `config.toml`, `project.toml`, the keymap, a plugin's store, or a log line.

### 13.13 Keys (action ids only, no chords chosen)

New ids; **rows to add to `keybindings.md` §3.11**, all ⓟ none:

| Action id | Title (palette) | Context | Default |
|---|---|---|---|
| `extensions.review_access` | `Extensions: Review access of <plugin>…` (opens the consent dialog for the ungranted capabilities; disabled with `nothing to review`) | `[extensions]` | none |
| `extensions.revoke` | `Extensions: Revoke <capability> of <plugin>` (the capability under the detail cursor; disabled `select a granted capability`) | `[extensions]` | none |
| `extensions.autoload` | `Extensions: Autoload on/off for <plugin>` (toggle; disabled with the reasons of §13.7) | `[extensions]` | none |
| `extensions.rescan` | `Extensions: Rescan plugin folder` | `[extensions]` | none |

As built (PC6 fix round, U4): with the palette opened over Extensions the three titles name the selected plugin (its id cleaned and cut to 20 cells) and, for revoke, the capability under the detail cursor: `Extensions: Review access of acme.oast…`, `Extensions: Revoke history.read of acme.oast`, `Extensions: Autoload on for acme.oast` / `Autoload off for …`. An action that cannot run is listed disabled with its reason and runs nothing: `nothing to review`, `reload to review first`, `select a granted capability`, and for autoload `built in · always loaded`, `needs a plugin.toml`, `invalid manifest`, `enable it first`, `reload to review first`, `select a plugin`. Opened over another tool the rows keep their static titles.

Reused unchanged: `extensions.enable`, `extensions.load`, `extensions.show`, `extensions.reload`, `extensions.disable`, `extensions.unload`, `nav.confirm`, `nav.cancel`, `nav.context_menu`, `app.palette`, `app.help`. The consent dialog's keys are the dialog frame's own (`Tab`, arrows, `{nav.confirm}`, `{nav.cancel}`), no action ids and no chords. The help overlay lists the four new actions in its Extensions rows with their live key or `no key`.

### 13.14 The consent dialog never opens in the tutorial

Three independent guards, each tested (acceptance 17):

1. **The tutorial loads no plugin and scans none**: its sandbox profile has an empty `plugins/` folder and an empty grants file, so nothing there can ask.
2. **Source guard.** `Purpose::PluginConsent` is constructed in exactly one place, the handler of `extensions.enable` / `extensions.review_access` for a **user** `Action`; the startup autoload path, plugin events and every tutorial step have no route to it. The constructor is private to that handler (`pub(super)`), and a unit test dispatches every other entry point (startup autoload, plugin events, timers, tour and practice steps) and asserts no consent dialog is ever pushed.
3. **Runtime guard.** If a user's real config dir somehow shows plugins during a tutorial run, `enable` on one that would ask does **not** open the dialog: toast Info `◇ <plugin>: asks after the tutorial`, nothing written. (A plugin that asks nothing may still be enabled; the tutorial's headless run never presses that.)

### 13.15 Acceptance list (qa-tester: keyboard and mouse; each also a snapshot or headless test)

1. A `plugin.toml` folder is listed `UNLOADED` with name, version, `api 1.6`, description, requested capabilities and declared surfaces **before any code runs** (test: the script runtime is never constructed during the scan; a plugin whose `entry` file is a syntax error still lists).
2. Settings shows the same plugin's section from the manifest (name muted, pinned line `not loaded · applies when it is enabled`), a value edited there lands in `[plugins.<key>]` and is what the plugin reads on first load.
3. A bare `acme.rhai` lists as `script.acme`, `api 1.2`, `access none`, `autoload off · needs a plugin.toml`, enables with no dialog, and a gated registration from it is refused `needs a plugin.toml` and the plugin stays `ENABLED`.
4. The state matrix of §13.2 (all ten rows) renders with the exact cues at 120×40 and 80×24, and `color = "none"`/`glyphs = "plain"` still shows every state by word.
5. Hostile manifests (control, bidi, zero-width, box-drawing, `◇` start, 10 000-character values, a 64 KiB+1 file, invalid UTF-8, 1 000 hosts, a host `*.x`, a path-escaping `entry`, a symlink, a folder named `\u{202e}x`) never panic (property test), list as `INVALID` with the **exact reason of §13.3** where one applies, and every plugin string on screen is escaped or cleaned per §13.5; no row can draw a rule or a second `◇`.
6. Enable on a plugin that asks opens the dialog with `[ Cancel ]` focused; Enter on it closes, writes nothing, loads nothing, toasts `not enabled`; Esc and a click outside do the same.
7. The dialog lists **one sentence per request**, in order, with one bullet per `net:` host (8 hosts all present, scrollable), the exec command line wrapped whole, and `Not available in this version` for `send`/`exec` before PC9/PC8; plain text, no truncation of a bullet.
8. `[ Enable without these ]` loads the plugin with no capability, writes `granted = []` for the hash, does not ask again for that hash, and later gated registrations are refused `needs <cap> · not granted`; `[ Grant and enable ]` grants and loads; a registration that needs a granted capability works.
9. Both grant buttons ignore presses for 400 ms after the dialog opens; a held key or a click in flight cannot grant (headless test with an input queued before the dialog).
10. A button fires on release inside its target; press on `[ Grant and enable ]` and release elsewhere does nothing.
11. Sizes: the dialog at 120×40, 80×24 (one-line buttons, 72 wide), 60×16 (stacked buttons, body scrolls, buttons and key line pinned, `↓ N more`); below 60×16 no dialog opens and the toast says so.
12. Files edited while the dialog is open: the next grant press grants nothing, loads nothing, rebuilds the dialog with the re-ask opening and `[ Cancel ]` focused (toast `files changed · review again`); the loaded bytes are exactly the hashed bytes (test with a file swapped between hash and load).
13. Extensions `access` block: requested/granted/refused rows with the exact words, buttons and counts; `[ Revoke ]` withdraws at once, **does not unload or fault**, drops the dependent registration, counts later refusals, updates `grants.toml` (hash unchanged, autoload unchanged) and survives reload; `[ Grant… ]` opens the dialog for the ungranted ones only; cursor, scroll and wheel as §12.5.
14. Autoload: `[ Turn on ]` only while enabled and unchanged; stored in `<state dir>/plugins/grants.toml` and in **no other file** (test: `config.toml` bytes unchanged); at the next start the plugin loads by itself; after any byte of any file changes it does not load, the row reads `files changed · autoload off · enable to review`, one Warn toast at start (`N plugins changed · autoload off` for several), and **no dialog**.
15. Changed files after load: the running plugin continues; the row says `files changed since load · reload to review`; reload asks again; the old grants no longer count at the next start.
16. Grants file unreadable or unwritable: nothing granted, autoload off, file untouched, `grants.toml unreadable · nothing granted`, every enable that needs an entry fails with `grants not saved · not enabled`.
17. **Tutorial guard**: the tutorial's headless run (chapters 1 to 7 and the last card) passes with a consent-needing directory plugin planted in the user config dir; in no frame is the consent dialog drawn; `grants.toml` is byte-identical before and after; `extensions.enable` on that plugin during the run toasts `asks after the tutorial`; a unit test pins that `Purpose::PluginConsent` is built only from the user's enable/review actions and never from autoload, a plugin event, a timer, a tour or a practice step.
18. Every copy string of §13.10 at 44 cells with a 16-cell id (cut order as stated), under `color = "none"` and `glyphs = "plain"`, and the dialog title with a 40-character id (cut to 20 cells).
19. Extensions with no directory plugin and no script: byte-identical to today's snapshots (the new rows and blocks appear only for a plugin that needs them); Settings with no plugin: unchanged.
20. The PC1 corpus passes with no corpus file or pin edited (the seven bare example scripts load as API 1.2, with no consent and no new row differences beyond the `access`/`autoload` lines for scripts, which are new snapshots).
21. Terminal smaller than 60×16: the existing "terminal too small" state; nothing here draws; no action runs.

### 13.16 Open points (the design does not settle these)

1. **Does `Turn on` for autoload need its own confirm?** The design pins autoload to the hash and keeps it out of `config.toml`; it does not say whether turning it on is a question. *Recommendation:* no extra dialog; the user clicked a visible button, the toast states the pin, and autoload only ever repeats what they already approved (every extra confirm trains users to press through). Revisit if a user report says otherwise.
2. **Revoke semantics.** The design says Extensions shows `Revoke`, not what it does to a running plugin. *Recommendation (specified above):* withdraw at once, drop dependent registrations, refuse later gated calls with an empty answer and a count, never unload and never fault; a user who wants the plugin gone uses `extensions.unload`. A revoke does not change autoload.
3. **What `[ Enable without these ]` records.** *Recommendation:* an entry with `granted = []` and the hash, so the same bytes are not asked again; `Grant…` is the way back. (The alternative, asking at every enable, makes the safe choice annoying.)
4. **Settings: editable or read-only before load.** *Recommendation (specified):* editable, with the pinned line saying it applies on enable. Read-only would force "enable first, then configure", which for a provider that needs a server and a token means a first run with a wrong configuration.
5. **Stale entries in `grants.toml`.** A removed plugin's entry stays forever (a cap of 256 entries). *Recommendation:* keep them (an unmounted plugin directory must not lose its answers); add a `Forget` row in the row menu of an `UNLOADED` row later if the file grows, not now; at the cap, refuse new entries with `grants not saved · not enabled`.
6. **A first-visit tour card on Extensions.** The design allows one only if asked for. *Recommendation:* **no**: Extensions already has an empty state that names `{extensions.load}`; the dialog teaches itself with one sentence per request; a card would sit on top of a security decision. Live tip: none (§13.17).
7. **Directory without a manifest listed as `INVALID`.** *Recommendation:* yes (§13.2), because the other outcomes are silence or loading unreviewed code. Costs one row for a stray folder.
8. **A plugin that edits its own folder at run time** (writes a file next to its code) changes its own hash and loses autoload. *Recommendation:* accept; plugins have a store (`PC2`) for data, and the user sees `files changed` as the cue to look.

### 13.17 Tutorial checklist (PC6, plugin manifest, capabilities and consent)
- Main tutorial:  none (the tutorial loads no plugin; chapter 7's Settings steps are unchanged, and a step that enabled a plugin would have to open the consent dialog, which §13.14 forbids)
- First visit:    none (no new lens or tool; Extensions has an empty state naming `{extensions.load}`, the dialog explains itself, and a card over a security decision is worse than none, §13.16 point 6)
- Live tip:       none (a tip would need a new fixed state check, `a plugin asks to be approved`, and would fire on the Extensions list for a plugin the user has chosen to put there; the `asks` tag and the state cue already point)
- Practice:       none (a task needs a plugin folder the tutorial never provides; `tour.md` §15)
- Last card/help: help only: the help overlay's Extensions rows list `extensions.enable`, `extensions.review_access`, `extensions.revoke`, `extensions.autoload` and `extensions.rescan` with their live keys or `no key`, never a hard-coded key; no last-card row (QA-2305: the card lists only keys a chapter taught)
- Data and test:  no tutorial data changes; the headless tutorial run passes with a consent-needing directory plugin in the user config dir and proves the dialog never opens (acceptance 17)

## 14. Install from ZIP… [PC11 UI] — **build after ST5**

Status: spec, 2026-12-19, no code. The engine is **PC11**, being built on
`feat/plugin-zip-install` (`hexe_core::plugin::install::install_zip`,
`EngineHandle::plugins().install_zip(path, overwrite)`, `InstallError`,
`Installed`; user-facing rules in `docs/EXTENSIONS.md` "Installing from a
ZIP archive"). The UI waits for **ST5** (user, 2026-12-19) and is built
on the Extensions place's tree (rule 10: tree builder plus role renderers,
no new `HitTarget` kind, no private focus enum); lens shell only. Keys are
`{action.id}` placeholders (`keybindings.md` §3.11, "Post-ST UI specs").
Checklist: **PC11 UI** (`depends: PC11, ST5`).

**What it is, in one paragraph.** The user picks a `.zip`; HEXE checks it
off the UI thread and, if it is a valid plugin, writes it as
`<config>/plugins/<id>`. That is all it does: **installing runs no plugin
code, grants nothing, loads nothing and never turns autoload on** (PC11).
The installed folder is then exactly like one copied in by hand: an
`UNLOADED` row in Extensions, whose `Enable…` opens the consent dialog of
§13.4 when it asks for anything. The install hands the user to that
decision; it never makes it.

### 14.1 Where

- **Extensions, list pane**: a button row under the list's rule,
  `[ Install from ZIP… ]` (`extensions.install_zip`), beside the existing
  `Load`/`Rescan` affordances; the list's context menu (a row on the
  background and on every row: `Install from ZIP…`); the palette
  (`Install plugin from ZIP…`; `zip`, `install`, `plugin` find it).
- **Empty state** (§8; today `No plugins loaded · {extensions.load} loads
  plugins · scripts live in the plugins dir`) gains one line:
  `{extensions.install_zip} installs one from a .zip`.
- Not from the Space menu (its App group is full) and not from Settings.
  No default key.

### 14.2 Picking the file

The one-line path prompt above the status line (`message-views.md` §2.3:
the `Save to file` prompt's component, `PromptKind`), titled
`Install from ZIP`:

```text
━ Install from ZIP ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━
  > ~/Downloads/acme-oast-0.3.0.zip▏
    a .zip with plugin.toml · Tab completes · nothing runs
 Extensions › Install from ZIP │ Enter install · Tab complete · Esc cancel
```

- Opens holding the last folder used for an install this session, else
  `~/Downloads/` when it exists, else the working directory; caret at the
  end.
- **Tab** completes through the engine's path completion (off the UI
  thread), `.zip` files and folders first in the listed names. A path that
  names a folder is not installed (`Not installed · that is a folder`), so
  a folder is always one more Tab away, never an accident.
- **Enter** sends the path to `install_zip(path, overwrite = false)` on the
  blocking pool; the note row reads `checking acme-oast-0.3.0.zip…` (muted,
  spinner). The prompt stays until the engine answers; `Esc` closes it and
  the answer, when it comes, is still reported by its toast (the engine
  install is atomic either way: a refusal or a failure leaves no trace).

### 14.3 When the archive is refused

The prompt stays open with the path as typed and the **reason on the note
row** in `warn` bold, worded by the engine's `InstallError` (archive text
in it is escaped and cut by the core's `quote`, and escaped again on
screen); editing the path takes the reason back. One table, the engine's
words after `Not installed · `:

| Case | Note row (exact) |
|---|---|
| no plugins folder configured | `Not installed · no plugins folder` |
| unreadable, over 8 MiB, not a ZIP | `… · the archive cannot be read`, `… · the archive is over 8 MiB`, `… · not a valid ZIP archive` |
| too many entries | `… · too many entries in the archive (256)` |
| a bad entry path | `… · entry "<name>": <rule>` (`absolute path`, `".." in the path`, `backslash in the name`, `reserved device name`, `too deep (8 folders)`, …) |
| duplicate, symlink, special file, encrypted, compression | `… · entry "<name>" is in the archive twice` / `is a symlink` / `is not a file or folder` / `is encrypted` / `uses an unsupported compression` |
| sizes and bombs | `… · entry "<name>" is over 4 MiB`, `… · the plugin is over 4 MiB`, `… · entry "<name>" inflates too much`, `… · entry "<name>" is damaged` |
| the manifest or folder rules | `… · <the §13.3 reason>` (`no plugin.toml`, `plugin.toml line 4: …`, `unknown capability "<x>"`, `api 1.9 needs a newer hexe`, …), the same words Extensions shows for an `INVALID` folder |
| an id that cannot name a folder | `… · id "<x>" cannot name a folder` |
| write failure | `… · could not write the plugin folder (<step>)` (the OS reason is in the log only) |
| changed while installing | `… · the staged files changed while they were installed` |
| already installed | **not an error on screen**: §14.4 |

A reason longer than the row wraps to a second note row (the prompt grows
to three rows), then ends `…`; the status line shows it whole.

### 14.4 Already installed: the replace question

`InstallError::Exists { id, folder }` opens a confirm (the standard heavy
dialog, as `Delete project data…`, `settings.md` §18.11):

```text
┏ Replace acme.oast? ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┓
┃  plugins/acme.oast is installed: Acme OAST 0.2.1 · ENABLED       ┃
┃  The archive replaces every file in that folder. The plugin is   ┃
┃  unloaded first, and asks for its access again when you enable   ┃
┃  it (new files, new answer).                                     ┃
┃                                                                  ┃
┃                          [ Cancel ]   [ Replace ]                ┃
┃       Tab, arrows move · Enter picks · Esc cancels               ┃
┗━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┛
```

- The installed plugin's name, version and state come from the Extensions
  scan (already in state; cleaned by §13.5's chrome rule); `id` and folder
  from the engine. With identical files the engine keeps the answer: the
  third sentence then reads `Its files are the same, so its access answer
  is kept.` only when the scan's hash equals the archive's (the engine
  reports it on the replace; before that the generic sentence stands).
- **`[ Cancel ]` is focused first and is the default** of Enter and Esc; no
  letter accelerators; `[ Replace ]` is destructive (`button(true, …)`),
  acts **on release**, and is disabled for the first 400 ms (§13.4's rule
  against a held key).
- Replace calls `install_zip(path, overwrite = true)`. A plugin loaded from
  the folder is **unloaded first** by the engine (every `Registration`
  dropped), so its tab, commands and views go away in the same frame the
  toast arrives; the user is told: toast `◇ acme.oast: replaced · enable
  to review access`.
- Cancel: nothing written; toast Info `◇ acme.oast: not replaced`.

### 14.5 After an install: the hand-off to consent

- Toast (Success): `◇ <id>: installed · enable to review access` when the
  manifest requests any gated capability; `◇ <id>: installed · enable to
  load it` when it requests none; `◇ <id>: replaced · …` on a replace.
- Extensions rescans (the engine's install already wrote the folder; the
  scan is the normal one) and **selects the new row**, scrolled into view;
  focus moves to the detail pane's `[ Enable… ]` button (drawn focused,
  **not pressed**). The row carries its usual tag (`asks`, §13.2).
- Nothing else happens: no dialog opens by itself. The consent dialog opens
  only from the user's own enable action (§13.4 "When it opens" is
  unchanged and binding: an install is not an enable action; neither is
  the toast or the focus move).
- **Autoload** stays off for the new hash (§13.7); a replaced plugin's
  pinned autoload no longer matches, and the detail's `autoload` row says
  so (`off · files changed`).
- While the tutorial runs, `extensions.install_zip` is disabled with the
  reason `not during the tutorial` (installing writes into the user's
  config folder; §13.14's rule for consent extends to installs).

### 14.6 Mouse and keyboard

Button: press opens the prompt. Prompt: as `message-views.md` §2.3 (Esc, a
right press or a click outside closes it, nothing installed). Replace
dialog: as §13.4 (release-to-act for `[ Replace ]`, hover, Tab/arrows,
`{nav.confirm}` / `{nav.cancel}`). Every action is a palette row; help
lists `extensions.install_zip` in its Extensions rows with its live key or
`no key`.

### 14.7 Sizes

80×24: the prompt is three rows above the status line (path, note, and a
second note row only for a long reason); the replace dialog `min(68, W−4)`
wide, 9 rows. 60×16: the dialog's buttons stack (`[ Cancel ]` first), the
body wraps; below 60×16 the too-small state, and the install action toasts
`◇ terminal too small` (nothing written). 200×60: unchanged sizes, centred.

### 14.8 Tree schema (rule 10)

Under `Place(extensions)`:

```text
Toolbar "Plugins"                                             #extensions/bar
   Button "Install from ZIP…" [disabled? — "not during the tutorial"] {extensions.install_zip}   #install-zip
Dialog "Install from ZIP" [modal]                             #install-zip-prompt
   Field(Path) "Archive" = «~/Downloads/acme-oast-0.3.0.zip»
      {SetValue, nav.confirm (install), nav.focus_next (complete), nav.cancel}   #install-zip-prompt/path
   Status "Note" = "a .zip with plugin.toml · …" | "checking …" [busy] | «Not installed · …» [invalid]   #install-zip-prompt/note
AlertDialog "Replace <id>?" [modal]                           #install-zip-replace
   Paragraph "Installed" = «Acme OAST 0.2.1 · ENABLED»        (Origin::Plugin(<id>) for name and version)
   Paragraph "What Replace does" (HEXE's words)
   Button "Cancel" (Primary, focused first) {nav.cancel}   ·   Button "Replace" (Destructive, on release, disabled 400 ms) {nav.confirm}
```

- **Keys**: fixed slots; the replace dialog is one at a time; the new row
  in the list is keyed by its plugin id as every Extensions row
  (`plugin:<id>`), so selecting it after the scan is a focus restore by key.
- **Untrusted text**: every string out of the archive (entry names in a
  reason, the manifest's id, name, version) is untrusted: the manifest's
  fields are `Origin::Plugin(<id>)`, entry names in a refusal (no valid
  manifest yet) `Origin::Target`; values only, escaped, cut; the dialog's
  title is HEXE's with the id
  cleaned (§13.5) and cut to 20 cells.
- **Agent exposure**: `extensions.install_zip`, the path field, Install and
  Replace are **`Never`**: they write files into the user's config and
  bring in code (`semantic-tree.md` §12: no file writes through the tree).
  Nothing on this surface is `Read` except focus and scroll.
- **Layout**: prompt above the status line, dialog centred; the note's
  second row is the first to go when short.
- Today's code: `Overlay::GoToId` with a new `PromptKind` and the existing
  dialog; no new overlay, no new hit-target kind.

### 14.9 Tutorial checklist (PC11 UI)

- Main tutorial:  none (no chapter installs or loads a plugin; the tutorial never writes into the user's config).
- First visit:    none (Extensions has no tour; a card over a security decision is worse than none, §13.16 point 6).
- Live tip:       none (the empty state names `{extensions.install_zip}`; the toast after an install names the next step).
- Practice:       none.
- Last card/help: none on the last card (QA-2305: no chapter teaches it); help lists `extensions.install_zip` with its live key.
- Data and test:  not needed; the tutorial test runs unchanged, plus a headless test that the action is disabled while the tutorial is active.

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

## Tree schema: the Extensions tab [ST5, built]

The Extensions tab's semantic tree (`docs/arch/semantic-tree.md`, D13,
WP-T5; builder `crates/hexe-tui/src/tools/extensions/tree.rs`, pinned by the
`tree__extensions__<scenario>` snapshots in `tools/extensions/snapshots/`
and the captures `docs/design/captures/tree__extensions__<state>.txt`).
Ported as the tab is (user, 2026-12-17). A plugin's name and fault text are
the plugin's (`Origin::Plugin`, shown `plugin(<id>)«…»`). Nothing is
agent-exposed: every control changes a plugin's state or its data.

```text
Window "HEXE"                                                     #root
└─ Place(extensions) "Extensions" ctx=extensions                  #extensions
   ├─ Region "Extensions" = "3 loaded"                            #list
   │  └─ List "Plugins" ctx=list count={total, first on screen}   #plugins
   │     └─ ListItem "enabled" | "disabled" | "faulted" | … = plugin(id)«name»
   │          — plugin(id)«fault» [selected?, invalid: faulted]   #<plugin id>   (rows on screen)
   └─ Region "Details" = plugin(id)«name» [focused?]               #detail
      ├─ List "Views" count=…                                     #views   (the plugin's views, rows on screen)
      └─ Group "Controls"                                         #controls
         └─ Button "Settings: ◇ plugin section" | "Delete project data…" | … {<action id>}   #ordinal:k
```

Chain: `list` then `extensions` on the list, `extensions` on Details.
The Details buttons are the ones the last frame drew (wrapped buttons that
did not fit are not nodes until they are drawn; QA follow-up in
`docs/qa/ISSUES.md`). Every click target keeps its old press.

## Tree schema: a plugin tab [ST6.1, built]

A plugin view's tab on the semantic tree (`docs/arch/plugin-view-kit-v2.md`
§3.4, §4; D13, WP-T6; builder `crates/hexe-tui/src/tools/plugin_tab/tree.rs`,
pinned by the `tree__plugin__*` snapshots in `tools/plugin_tab/snapshots/`
(states and every frozen-corpus view) and the captures
`docs/design/captures/tree__plugin__<corpus>.txt`). Ported as the tab is
(ST5 rule, user 2026-12-17): no screen changed, the PC1 corpus cell pins are
byte-identical. Each frame builds the tree with the rows each pane draws
(and its selected row), a pane the frame does not draw `HIDDEN`; pane titles
are drawn from the region nodes and every press the tab draws is placed as
its node with the press it always had (buttons, chip, crumb, panes, rows).
Keys after `#`; `plugin(<id>)«…»` is text the plugin sent, `"…"` HEXE's.

```text
Window "HEXE"                                                          #root
└─ Place(plugin) plugin(id)«Title» ctx=plugin-<id>-<view> [focusable]  #plugin:<id>:<view>
   {<every action id that can run now>, plugin_view.actions (when it has actions),
    plugin_view.reload (while faulted)}
   ├─ Label "◇ plugin" = plugin(id)«<id>»                              #owner
   ├─ Button "Lens menu" = plugin(id)«Title» {shell.lens_menu}          #chip
   ├─ Button "in <Lens>" {<the lens's go action>}  (a hinted view)      #crumb
   ├─ Status "Status" = plugin(id)«status»                              #status
   │  | Status "Waiting for the plugin" = plugin(id)«<id>» [busy] — "open Extensions to disable it"?
   ├─ Toolbar "Actions" — "first 32 actions shown"?  (when it has actions)   #actions
   │  ├─ Button plugin(id)«Refresh» {refresh}                           #plugin:<id>:refresh
   │  ├─ Button plugin(id)«Export» [disabled] — plugin(id)«reason» | "unavailable" | "<id> is not answering" {export}
   │  └─ Button "⋯" {plugin_view.actions}                               #more
   └─ Split "Panes"                                                      #panes
      ├─ Region plugin(id)«Hosts» | "Pane N" ctx=list [focused?, hidden?]   #ordinal:0
      │  ├─ List "Rows" count={total, first shown}                     #rows   (v1 List)
      │  │  └─ ListItem plugin(id)«row text» [selected?, focused?] {nav.confirm}   #ordinal:n
      │  ├─ Table "Rows" count=…                                       #rows   (v1 Table)
      │  │  ├─ Row "Header row" → ColumnHeader plugin(id)«Host» …          #header
      │  │  └─ Row plugin(id)«first cell» [selected?, focused?] {nav.confirm}   #ordinal:n
      │  │     └─ Cell plugin(id)«Host» = plugin(id)«a.example» …       #ordinal:c
      │  ├─ Document "Text" = plugin(id)«first line» — "N lines" count [read-only]   #text   (v1 Text)
      │  ├─ DescriptionList "Key/value pairs" count=…                          #pairs  (v1 KeyValue)
      │  │  ├─ Term plugin(id)«label»                                    #term-n
      │  │  └─ Definition plugin(id)«label» = plugin(id)«value»          #def-n
      │  ├─ Status "Unsupported widget" — "needs a newer hexe"          #unsupported
      │  ├─ List "Rows" | Table "Rows" count=…                          #rows   (v2 Rows, API 1.9)
      │  │  ├─ Row "Header row" → ColumnHeader plugin(id)«Host» …        #header   (a table)
      │  │  ├─ ListItem | Row plugin(id)«first cell» [selected?, focused?] entity=host:a.example
      │  │  │  {nav.confirm, <each runnable row action id>, graph.pivot_open "Pivot (next actions)" navigation agent=read (with an entity)}
      │  │  │                                                            #plugin:<id>:<row key>
      │  │  │  └─ Cell plugin(id)«Host» = plugin(id)«a.example» …       #ordinal:c   (a table)
      │  │  └─ ListItem | Row plugin(id)«…» — "no usable key" [selected?, focused?] (entity?)   #ordinal:n
      │  ├─ Status "Nothing to show" — "the plugin sent nothing for this pane" | plugin(id)«empty line»   #empty
      │  └─ Status "Truncated" = "first 5000 rows shown" | …             #cut
      │  └─ Status "Rows fixed" = "2 rows without a usable key · 1 bad link · 1 unknown row action"   #fixed   (v2; the screen's notice joins it to the cut's: "first 5000 rows shown · …")
      └─ Region …                                                        (one per declared pane)
```

States (pane 0's region, `ctx=list`, stands in for the body):
- **Fault:** `Alert "Plugin failed" = plugin(id)«<id>» — plugin(id)«fault»`,
  `Button "Reload plugin" {plugin_view.reload}` `#reload`,
  `Button "Open Extensions" {extensions.show}` `#extensions`; no status, no
  action bar.
- **Loading:** `Status "Loading" = plugin(id)«Title»` (`busy` while the
  plugin is overdue) `#loading`.
- **Empty view:** `Status "Nothing to show" — "the plugin sent an empty view"`.

- **Chain (pinned):** `list` on the focused pane's region, then the view's
  `plugin-<id>-<view>` table on the place: exactly the pane chain.
- **Keys:** v1 rows have no id, so a row is `Ordinal(index)` (selection kept
  by index, as before); the place and the buttons use `NodeKey::Plugin`.
- **Actions:** a plugin action on the place or its button resolves to
  `Action::PluginView { tab, action }`; a row's `nav.confirm` to
  `Action::Confirm` (the plugin's `Activate`). Keys still reach the view
  through its keymap table (`plugin_view.run` is no node action, so the
  dispatcher keeps the keymap's action).
- **Agents (O3, 2026-12-20):** every action a plugin causes (its actions,
  a row's activate, the actions menu, reload) is `never` and none is in
  `a11y/allow.rs`, so `ui_act` refuses each; only HEXE's own navigation
  (the lens chip, the crumb, Open Extensions) keeps the shell's exposure.
- **Help and palette** come from the focus path's nodes: a group whose view
  is a plugin's is titled `◇ <id> · <Title>` (`~` under plain glyphs), then
  `· <pane title>` for the pane, so a plugin title never stands alone as a
  HEXE group.
- **`Rows` panes [ST6.4, built]:** a keyed row is `#plugin:<id>:<key>`;
  the selection follows the key across models (a vanished key keeps the
  index, clamped); its `nav.confirm` is `Action::Confirm` (the plugin's
  `RowActivate`), each row action id `Action::PluginRow { tab, pane, key,
  action }` (`RowInvoke`), offered only while the view action can run (a
  disabled one is in the row's menu with its reason). A row without a usable
  key is `#ordinal:n`, described `"no usable key"`, and offers nothing of
  the plugin's. Row actions lead the row's context menu under `◇ <id> · row`
  and are palette rows `… on the row`.
- **Entity and pivot [ST6.4, built]:** a row's `entity` is the node's
  `entity` (exported as its ref text). The dispatcher's finishing pass
  (`dispatch::finish_entities`, every view, not only plugins) gives every
  node with an entity `graph.pivot_open` (`Action::PivotOpen`, navigation,
  agent `read`, already in `a11y/allow.rs`) unless it has it; the pivot
  popup asks `tools::graph_node_of`, which falls back to the focus path's
  nearest entity when a view's own `graph_node` has none. The plugin hears
  nothing of a pivot (O2); the menu names the entity from the world.
- **Not yet:** buttons that do not fit marked `HIDDEN` (today every action is
  a button node; the `⋯` menu lists them all); the free-form `nodes` pane
  (O1: with `PC4`).

## Tutorial checklist
- Main tutorial:  none (plugins are an add-on the demo shop does not use; chapter 7's Settings steps never load code, and a tutorial step that needs a plugin would need the user to load one)
- First visit:    Plugin tab (first time any plugin tab is active with its view in it): **one look-only card**, as every first-visit tour is since QA-2304 (one card, never modal, nothing to press to get past it; `tour.md` "As built since the playtest"). Its words: `A plugin's view, drawn by HEXE: the ◇ and the name here say whose. {plugin_view.actions} lists its actions, {extensions.show} its state and keys.` (`~` for `◇` under plain glyphs, QA-2561). Anchors, first one found: `button:plugin_view.actions` (the `[ ⋯ ]` button), then `region:plugin strip`; the tab's render records both. No Press step and no completion on `plugin_view.actions`: the card names the action, the user is not made to run it. The tour never invokes a plugin action itself.
- Live tip:       the first time a plugin tab shows an error pane → `{plugin_view.reload} reloads it · {extensions.show} shows why`; the first time a suggested key loses a conflict → `A key suggested by a plugin is taken · {extensions.show} lists it` (tips are static data, so the tip cannot name the plugin; Extensions, where the tip leads, does). TV5 adds none: the lifecycle is reached from Extensions, whose empty state and row menu name every action, and a closed tab says why in its toast.
- Practice:       none. Decided in TV5 (TV4 left it open). The practice list is the example project's unguided tasks against the demo shop's planted flaws, each done with what a chapter taught and checked against the shop (`tour.md` §15). A plugin task would need the user to load code first, which no chapter teaches and the tutorial never does by itself (`tour.md`: it never acts for the user), and it would practise nothing about the shop. The demo plugin's view is introduced where a user meets it: its first-visit card.
- Last card/help: **help: built in TV4** (the help overlay's section for the plugin tab on screen: `◇ <plugin> · <Title>`, the view's actions with their live keys, the suggested keys that lost, the row `List the view's actions`; `extensions.show` in the help's ordinary rows). TV5's lifecycle actions (`extensions.load` / `enable` / `disable` / `reload` / `unload`) are in the help's Extensions rows and the palette with their live keys. **Last card: none.** Decided in TV5: the last card lists only keys a chapter taught (QA-2305, held by `the_last_card_lists_only_taught_keys_each_once`), and no chapter teaches a plugin tab (Main tutorial: none), so `plugin_view.actions` and `extensions.show` do not belong on it.
- Data and test:  the tour is `plugin-tab` in `assets/tutorial/tours.toml` (one look-only card; anchors `button:plugin_view.actions` and `region:plugin strip`; when: a plugin tab with its view in it), the tips are `plugin-error` and `plugin-key-lost` in `tips.toml`; every key is a placeholder. The headless test loads the demo plugin and resolves the tour's anchors at 80×24 and 160×45 (`tutorial::headless_tests::every_tour_and_practice_anchor_resolves`). TV5 adds `tools::plugin_tab::tests::the_tour_card_points_at_the_more_button_and_names_the_marker_on_screen` (the card's anchor is `[ ⋯ ]`, its tail is under it at 80, 120 and 160 columns, and the words name the marker the tab draws). No new step, tour, tip or task in TV5, so no new tutorial data. ST6.1 (the tab on the semantic tree) adds none either: the screens are unchanged and the tour's anchor `button:plugin_view.actions` is the `⋯` button node's press (the anchor resolver reads lowered node gestures); the headless tutorial test stays green. ST6 part 2 (API 1.9, `Rows` panes, entity pivots) adds none: no chapter teaches a plugin tab, a `Rows` pane looks and moves like the list and table the card already covers, and the pivot is HEXE's existing `graph.pivot_open` taught where pivots are; steps `none`, tour card unchanged, no tip, no practice task, no last-card row.
