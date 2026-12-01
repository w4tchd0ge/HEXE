# hexe UI conventions baseline (audit pass 1, tag `conv`)

Binary `hexe-before` 0.2.0, default lens shell, branch `ui-audit/2026-11-24`. Standard: hyperskills TUI design skill (cited by section heading). Paths are relative to
`crates/hexe-tui/src/` unless they start with `docs/` or `hexe-core/`. Captures are `captures/before/<id>/<WxH>__<state>` unless they start with `captures/conv/` (my
own reproductions, same naming). Colour claims were read from `.ansi` files with SGR state carried across lines.

**How to use this file.** Section 1 is what a screen must do to count as consistent. Section 3 lists every known split with a ruling; apply "local fix" rulings in your
group and report "owner decision" ones without choosing. Default chords are the owner's to design: report friction, do not propose chords.

**Tooling traps found in pass 1 (they produced false reports in the capture indexes):**
- `hx.sh keys <n> 'M-;'` sends nothing useful: tmux reads a trailing `;` as a command separator. Send `'M-\;'`. With that, `Alt+;` opens the Space menu from the read-only exchange editor (checked; other editors share
  the binding). capB/capG "Alt+; did nothing" is this trap.
- `hx.sh click` on a context-menu row is refused once (`The menu changed · click the row again`) when no pointer motion came first. Send `hx.sh move <col> <row>` and
  then `click` (GLOBAL-07).
- tmux `capture-pane -e` carries SGR state from one line to the next. Parse colours with state, or bold/dim cells at line starts look like default-colour cells.
- Overlays do **not** close on resize (checked live): a dialog and a context menu survived 100x30 and 50x12 (too small) and back, the context menu and Transmuter's
  `Decode as` menu also 80x24 and 200x60, the Space and Go menus, palette and help 100x30. capE's "menus and dialogs close on resize" was not reproducible.
- Tour boxes and tip strips are not modal: the key that dismisses them is also acted on (CONV-18). Dismiss with `Esc` before a scripted key sequence.

---

## 1. Conventions hexe already follows

### 1.1 Keys

| Key | Baseline meaning | Evidence |
|---|---|---|
| `Ctrl+Q` | Quit, always through `Quit hexe?`; second `Ctrl+Q` or `Enter` confirms. The only quit key outside the Space menu (`q` row). Also shown on the too-small screen. | `dlg-quit/*`, `shell-too-small/*`, `dialog.rs:402` |
| `q` | Nothing on lists (checked). Row letter in the Space menu (`quit`) and in Settings sections (`Problems`). Never quits by itself. | keymap.md §3.1 |
| `Esc` | One layer back, never quits: close overlay/menu/dialog → clear a selection or find bar → leave the opened exchange or card back to the list, same row selected → on a top-level list nothing. It does not clear an applied filter (`x` does). While a field is being typed, `Esc` drops the typing. | checked live; `docs/ux/shell.md:124-127` |
| `Enter` | List row: open the next level (Traffic → exchange full screen with the request focused; Map → focus the card; Scans issue → detail; Settings section → fields). Field row: edit. Editor: newline. Dialog: the filled button. Menu / palette / quick menu: run. | `traffic-exchange/*`, `map-card/120x40__enter-on-path`, keymap.md §3.1 |
| `Tab` / `Shift+Tab` | Next / previous pane; inside an overlay or form, next / previous control. Modes rebind it (Insertion: next point; Resize: next boundary). Focus order rail → list → exchange. | keymap.md §3.1 |
| `Space` | Opens the Space menu on 21 list contexts. Where a list needs Space itself (scope rule, discovered URLs, Settings field, canary list, Mark rows, forms, a dialog checkbox) it toggles and the footer reads `M-; menu`. In an editor it types a space; the Space menu is `Alt+;` there. | keymap.md §3.1/§3.2; `shell-status-bar/*` |
| `/` | Filter or search of the focused list (`nav.search` in `[list]`). `Enter` applies, `Esc` drops the typing, `x` clears an applied filter, the context line shows `N of M` and a `clear` chip. Text in editors. | `traffic-filter/*`, `map-surface/*__filter-*` |
| `?` / `F1` | Help overlay (`?` is text in editors, `F1` works everywhere). | `ovl-help/*` |
| `.` | Pivot menu for the selected row (`graph.pivot_open` in `[list]`); the same rows lead the right-click / `Alt+M` menu. | `menu-pivot/*` |
| `v` | Peek: under about 100 columns a bottom peek of the selected row; from 100 it toggles focus list ⇄ exchange column. Traffic, sockets, Map, Apprentice inbox. | `traffic-peek/*`, `map-card/80x24__peek-80x24` |
| `x` | Clear the list's filters (7 list contexts). Exceptions in CONV-08. | keymap.md §3.1 |
| `Del` | Delete or cancel the selected thing, always behind a Cancel-default confirm that repeats the target. | `dlg-history-delete/*`, `dlg-findings-confirm/*` |
| `F2` | Rename or edit the selected item (Recast/Ritual tab, scope rule, credential, canary). | keymap.md §3.1 |
| arrows, `j k g G`, PgUp/PgDn, Home/End | Move in `[list]`. `j/k/g/G` exist only where `[list]` (or `[apprentice]`) is in the chain. Menus and quick menus use arrows only because letters run rows there (accepted, C42). | keymap.md §3.2 |
| `Ctrl+G` | Go to menu (lenses, tools and pages, bench items, learn). Row letters, arrows, `Enter`. | `ovl-go-menu/*` |
| `Ctrl+P` | Command palette: every bindable action with its chord; type to filter; `No matching actions`. | `ovl-palette/*` |
| `F8` | Mode menu: Insertion, Mark rows, Resize panes, Intercept. A mode shows a bar in the status row with its own keys and `Esc leave`. | `ovl-mode-menu/*`, `shell-mode-bar/*` |
| `F9` | Insertion mode on a focused request; from elsewhere a toast says to focus one. | `mode-insertion/*` |
| `Ctrl+C` | Copy. With nothing selected: toast `Nothing selected · Ctrl+Q quits` (never a dead key, never quits). | checked live; `docs/ux/interaction.md:95` |
| `Shift+F10` / `Alt+M` / right click | Context menu of the focused pane or row. | `ovl-context-menu/*` |

### 1.2 Focus

- A titled pane draws its header rule heavy and accented with a bold `▸` before the title when focused (`━ ▸ Request · 155 B ━━`), light when not (`─ Request · 155 B
  ──`). `tools/mod.rs:2006`.
- Panes without a title rule (Traffic list, Map tree, Apprentice inbox, rail) show focus by the row cursor: `▸` bold accent on the selection bar when focused, muted `▸`
  when not.
- NO_COLOR (checked; 16 colours take the same `reverse_states` path): the heavy rule and `▸` stay; the selected row is reverse video only while its pane is focused; the filled dialog button is reverse; the
  active lens chip is bold reverse; the active view chip is bold underlined. Focus survives without hue. `captures/conv/120x40__nocolor-exchange-focused`,
  `captures/conv/120x40__nocolor-delete-dialog`, `shell-main/120x40__nocolor`, `theme/mod.rs:180,216,337,368`.
- Overlays always have a heavy accent box on the `surface` background. Everything behind a modal overlay is recoloured to `border` (`ui/overlay.rs:159-163`); menus and
  the Apprentice window dim nothing.

### 1.3 Screen frame

- Row 0, context line: lens chip (filled accent), view switcher, context, `/ filter…`, filter chips, count at the right as `N noun`; from 100 columns the exchange line
  (`#2 · proxy · 00:49:05 UTC`) sits right of the divider.
- Last row, status bar (`ui/status_bar.rs:1-34`): left = where you are (`2/20` position in a list, a Map node label, else `Tool` or `Tool › Pane`; under an overlay
  `Tool › <overlay title>`); middle = `│ Intercept off`, pending count, caret (`1:1`, `2:5 · 4 B sel`, wide form `Ln 1, Col 1 · 0/155 B`), `│ ◆ project` when there is
  room; right = hints or the current toast.
- Hint format: `key verb · key verb`, key bold, verb lower case, separator ` · ` in `border`. Hints come from the live keymap and hide chords the terminal cannot send.
  Order of giving way at 80 columns: `› Pane`, counts, the listener, then tool hints lowest rank first; `^P palette` is pinned rightmost, then `Space menu` or `M-;
  menu`. 80x24 Traffic keeps `Enter open · ^G go to · v peek · ^P palette · Space menu`.
- Chord spelling has two official forms (`keymap/label.rs:6-9`, `docs/ux/interaction.md:183-208`): **full** (`Ctrl+R`, `Alt+Shift+R`, `Shift+Tab`, `Del`) everywhere a
  person reads prose: palette, help, menus, dialogs, toasts, empty states; **compact** (`^R`, `M-I`, `M-Sh-.`, `Sh-F10`, `^Space`) only in the status row's hints and
  mode bar. Exceptions in CONV-01.
- Under 60x16: `Terminal too small · WxH · hexe needs at least 60×16 · … · Ctrl+Q quits`; the screen and any open overlay come back when the size does.

### 1.4 Help, palette, quick menus

- Help: box titled `Keyboard shortcuts`, filter line, `Project …`, `Here: <context chain>`, then groups (focused contexts first, `Global · <Category>`, mouse and
  terminal notes, elsewhere). Rows are `Title ····· Chord  Chord`, undeliverable chords dimmed with `(kitty)`. Bottom border `↓ N more … Esc close`. No-match line names
  the palette.
- Palette: `Category: Title` left, chord right, `▸` cursor row, `Enter run · Esc close` on the border.
- Space / Go / Mode menus: a bottom or centred sheet, columns with a heading, each row's key is the bold underlined accent letter inside the word or a leading key (`z
  cast a check…`). Status row `letter run · Esc close`. Unavailable rows are drawn in `text_disabled` (GLOBAL-04).

### 1.5 Dialogs (the shared widget, `dialog.rs`, about 40 of 50 dialog captures)

- Heavy accent box, title in the top border ending in `?` for a question, body lines centred, first the exact target (`#5 GET /account`), then the consequence (`It is
  removed from the project for good`), then a muted key line, then centred buttons: the confirming verb first, `[ Cancel ]` last.
- **Destructive** (`Dialog::destructive`, `dialog.rs:448-496`): Cancel is the filled default; the trigger chord again or `Y` confirms; key line `<Trigger> or Y <verb> ·
  Esc <keeps>` (`Del or Y deletes · Esc keeps it`). The destructive button is `danger`.
- **Non-destructive** (`Dialog::affirm`, `dialog.rs:501-508`): the affirmative button is the filled default; key line `Enter <verb> · Esc <stays|cancels|closes>`.
- Status row while open: `Tool › <Title> │ Intercept off │ ◆ project`, no hints. `←/→`, `Tab` move the filled button; a pasted `y⏎` does not confirm (checked).

### 1.6 Context menus (`menu.rs`)

- Heavy accent box at the pointer or row. Sections split by a light rule. Left: label, `…` when it opens a dialog or prompt. Right column: the full-style chord, or for
  an unavailable row the reason in muted text (`no job selected`, `read-only`, `nothing to undo`, `for a scanned service`). `▸` at the right = submenu (`→` opens, `←`
  closes). `✓` at the left = on. Paging on the border: `▾ N more`, `▴ N above`.
- A row menu starts with the pivot section and is then titled `Pivot · <thing>`; other menus have no title.
- Status row: `Tool › Menu … Enter run · Esc close · ^P palette`. A letter jumps to the row starting with it and runs it when unique (`menu.rs:872-898`); this is in no
  footer or help group.

### 1.7 Empty, loading, error states

- Empty (`tools/mod.rs:2352`): centred in the pane; a bold headline (`No traffic yet`, `No jobs yet`, `Nothing to compare yet`, `No request selected`), then one to
  three muted lines that say how to fill it and name the key in full spelling with the key bold (`Ctrl+T turns it on`, `n makes one`, `F4 starts the attack`). Sentence
  case, no full stop. Filter with no hits: `No matching <things>` + `/ edit · x clear filters`.
- Loading: an ellipsis word where the result will appear (`Sending…` + `Esc cancels` in the Recast response, `Comparing…`, `loading…` row in the pivot menu), `↻` on the
  tab or task row, `Scanning…` in the status row. A request in flight has no row in Traffic at all (`traffic-proxy/*__pending-not-listed`).
- Errors: in the pane where the result would be, a bold `danger` headline, the reason, then the next step (`Request failed` / reason / `Check the target and send
  again`, `recast/*__error-refused-target`); header mark `✗ Failed · 0 ms`; list rows `ERR`. Form errors replace the form's hint line in `danger` (`label is empty`).
  Background failures are toasts only (GLOBAL-05).

### 1.8 Toasts (`toast.rs`)

- Right end of the status row in place of the hints; newest only; 4 s info and success, 6 s warning, 8 s error (`toast.rs:24-30`). Level glyph first so it reads without
  colour: none (info), `✓ `, `! `, `✗ `.
- Wording: `<What happened> · <detail> · <key> <what it does>`, sentence case, no full stop, written to fit 44 cells so it survives 80 columns (`toast.rs:45`); the key
  tail is dropped first (`✓ Copied URL` at 80 columns, `shell-toast/80x24__info-copied-url`). Longer ones exist and are cut (CONV-04).

### 1.9 Counts, units, truncation, glyphs

- Sizes: binary units with a space (`155 B`, `1.9 KiB`, `3.0 MiB`). Times: `0 ms`, `6.0 s`. Counts: `N noun` with a real singular (`1 rule`), `N of M` when filtered,
  `pos/total` in the status row, `· N` after a pane title.
- Truncation: `…` at the cut end of a label, path or sentence; `‹ ›` for a clipped editor line or a scrolled tab strip; `+N` for folded items (`+4 Host · User-Agent ·
  …`, `+1 more`). Long paths in lists cut at the right.
- Glyphs that carry meaning, and whether text or position backs them up:

| Glyph | Meaning | Paired with text? |
|---|---|---|
| `▸` | focused pane (in a title), row cursor, submenu or cycle (at the right) | position only (CONV-19) |
| `✓` `!` `✗` | success / warning / failure in toasts, task rows, headers; `✓` also "on" in menus | yes, text follows |
| `●` `○` | Map: in scope / partly or out; Traffic: highlight colour dot; canary active; extension `● ENABLED` | Map and Traffic: no legend on screen (help has a "Site map legend") |
| `◆` | project name | yes |
| `+` | marked row (Mark rows mode) | status bar `N marked` |
| `§` | Ritual position marker in the template | colour only in the text, count in the title |
| `↻` `■` | running / cancelled task or cast | row text or header says so |
| `▲ ▼` | sort direction in a column header; `▼ ▶` tree fold | position |
| `•` | unsent edits on a Recast tab; `•••` masked secret | no text for the tab dot |
| `\xNN` `\u{…}` `»` | escaped byte, hidden character, tab; amber underlined | self-describing |

### 1.10 Status, method, severity colours (from `theme/styles.rs:167-175,248-254`, confirmed in `.ansi`)

2xx `ok` green bold · 3xx `info` blue bold · 4xx `warn` amber bold · 5xx and `ERR` `danger` red bold · 1xx muted bold. Method: bold `text` in lists, bold purple
(`role.keyword`) in editors. Header names blue, values text, strings mint, numbers cyan. Severity by spec: High red bold, Medium amber bold, Low blue, Info muted (not
what all screens draw: CONV-15). The number is always present, so status never depends on hue alone.

---

## 2. Colour slots

Truecolor and 256 paint hexe's own background (`Theme::base`, `theme/mod.rs:194`), so contrast there does not depend on the terminal's theme. 16 colours and NO_COLOR
use the terminal's default foreground and background.

| Slot (`theme/palette.rs:100-175`) | Dark truecolor | 256 | 16 (dark) | NO_COLOR | Used for |
|---|---|---|---|---|---|
| `bg` / `surface` | `#16181d` / `#22252c` | 234 / 235 | default | default | screen / status row, context line, overlays |
| `text` | `#d8dce3` | 253 | default | default | body |
| `text_muted` | `#8f96a3` | 246 | bright black | default | column headers, units, key lines, reasons |
| `text_disabled` | `#636a76` | 242 | bright black | default | placeholders, unavailable rows, zero counts |
| `border` | `#4a505c` | 239 | bright black | default | rules, `·` separators, the modal backdrop |
| `accent` / `border_focus` | `#ff8c42` | 209 | bright yellow | bold / reverse | lens chip, focus rule and `▸`, overlay box, menu keys, plain buttons |
| `selection` | bg `#33415a` | 238 | reverse | reverse | selected row, active view chip, selected text |
| `hover` | bg `#2a2e37` | 236 | underline | underline | control under the pointer |
| `danger` / `warn` / `ok` / `info` | `#f47067` / `#e8b339` / `#5fb86c` / `#6cb6ff` | 203 / 179 / 71 / 75 | bright red / yellow / bright green / bright blue | default (glyph or number carries it) | 5xx, errors, destructive button / 4xx, warnings, intercept on / 2xx, success / 3xx, low |
| `match` | text on `#5c4b00` | 58 | black on yellow | bold underline | filter and canary hits |
| `insertion` | text on `#4d2e12` | 52 | black on magenta | reverse underline | hot or committed insertion point |
| `escape` | `#e8b339` underlined | 179 | yellow underlined | underlined | `\xNN`, `\u{…}` |
| `role.name` / `keyword` / `string` / `literal` | `#6cb6ff` / `#dcbdfb` / `#8ddb8c` / `#56d4dd` | 75 / 183 / 114 / 80 | bright blue / magenta / green / cyan | default | syntax |
| `highlight.*` (9) | red … gray | — | ANSI | default | row highlight dot `●` |

Depth is chosen in `theme/detect.rs:164-207`: `[ui] color` setting, then non-empty `NO_COLOR`, then the chosen terminal profile, then `COLORTERM=truecolor|24bit`, then
`TERM` containing `256color`, else 16. Light or dark: `[ui] theme`, else the OSC 11 answer, else `COLORFGBG`, else dark (`detect.rs:223-232`). A light palette exists
(`palette.rs:256-283`). Confirmed in `shell-main/120x40__{256color,16color,nocolor}.ansi`: only `38;5;n`, only `3x/9x`, only bold/underline/reverse. No blink (SGR 5)
and no faint (SGR 2) in any of the 1700 captures.

**Meanings that rely on hue alone**
- Row highlight colour (`●` in nine colours) in Traffic; in NO_COLOR every dot is the same.
- Diff kinds in Comparer bodies (added / removed / modified backgrounds); the chips name them, the cells do not; without colour: underline or reverse only
  (`theme/mod.rs:309-330`).
- Severity in the Quick Cast and insertion checks menus is one colour for all levels (CONV-15); the word carries it.
- Scope dots `●/○` use shape; the tutorial's "one bright letter" and "lit row" steps are colour only (capI).
- Unavailable rows in the Space menu: `text_disabled` only (GLOBAL-04).

**Contrast (WCAG ratio, computed from the theme values)**

| Pair | Ratio | Note |
|---|---|---|
| `text` on `bg` / `surface` / `selection` | 12.9 / 11.2 / 7.5 | fine |
| `text_muted` on `bg` / `surface` / `selection` | 6.0 / 5.2 / 3.5 | fine on bg and surface; muted cells on a selected row are at 3.5 |
| `text_disabled` on `bg` / `surface` / `selection` | 3.3 / **2.8** / **1.9** | the theme's own check covers `bg` only (`theme/mod.rs:672`): GLOBAL-03 |
| `border` on `bg` / `surface` | 2.2 / 1.9 | meant to recede; it is also the colour of all text behind a modal, including the status row (GLOBAL-10) |
| `insertion` as a foreground on `bg` | **1.45** | candidate insertion points: GLOBAL-02 |
| accent, danger, warn, ok, info on `bg` | 7.7 / 6.2 / 9.3 / 7.2 / 8.3 | fine |
| 16 colours: muted, disabled, border, control | all bright black | depends on the user's palette: GLOBAL-09 |

Unknown or light terminal background: truecolor and 256 are unaffected (own background). In 16 colours with no OSC 11 answer and no `COLORFGBG`, the dark column is
used, so the accent is bright yellow on the user's background; on a light terminal the focus rule and lens chip are weak but the heavy rule and `▸` remain. `[ui] theme
= "light"` or `"ansi"` is the way out. Could not test OSC 11 against a real light terminal (tmux).

---

## 3. Where screens disagree

Format: convention · majority · minority (evidence) · ruling · bucket. Severity in brackets. Tally: 24 items; major 5 (02, 05, 11, 17, 18), minor 13, polish 6;
local fix 19, owner decision 5 (03, 07, 08, 11, 18; 16 in part).

**CONV-01 Chord spelling outside the status-row hints** [minor]
- Majority: full spelling in prose, compact only in status-row hints (1.3).
- Minority, compact in the body: tip strips `^P palette › Don't show again` (`tip-strip/*`, `held/*`, `traffic-exchange/*`; `ui/live.rs:405`); Apprentice lens empty
  state `M-Sh-A opens the window` (`apprentice-lens/120x40__inbox-off`); Ritual `^L edit` and `▶ Resume M-P  ■ Cancel M-K` (`ritual-view-strip/*`); Map card Next rows
  `^R`, `M-I` (`map-card/*`); Recast group dialog `Sh-Up/Sh-Down` (`dlg-recast-group/120x40__edit`). Minority, full in the status row's hints: the tutorial (`Ctrl+G go
  to`, `Ctrl+Space cast`, `tut-chapter/*`). One-offs: `⏎ add · Esc skip` (`dlg-import-followup/*`), `Alt+→` in a toast next to `M-Right view` as the hint for the same
  key (`comparer/*`, `ritual-payloads/*`). Toasts built by `show_fit` use compact (`app.rs:1578`), hand-written ones full (`✓ Sent to Recast #1 · Alt+Shift+R shows
  it`).
- Ruling: compact only in the status row's hint segment and mode bar; everything else, including toasts, buttons, tips, dialog bodies and the tutorial's own hint row
  when it replaces the status hints, uses one form consistently per row. No `⏎`. **Local fix.**
- Accept: no `^X`, `M-`, `Sh-` outside the last row; no `Ctrl+`/`Alt+` inside the hint segment.

**CONV-02 Cancel-default dialogs: key line and what `Enter` does** [major]
- Majority (9 dialogs): `<Trigger> or Y <verb> · Esc <keeps>` with Cancel filled: `dlg-history-delete`, `dlg-findings-confirm`, `dlg-widget` (credential),
  `dlg-scope-confirm/*remove-rule`, `dlg-scan-cancel`, `dlg-recast-close`, `dlg-ritual-start/*close-tab*`, `dlg-recast-group-confirm`, `dlg-logger-clear` (`Y` only).
- Minority: `Tab, Enter replaces them · Esc keeps them` (`dlg-ritual-start/*replace-results`); `Tab, Enter listen there · Esc cancels`, `Tab, Enter stop verifying · Esc
  cancels` (`dlg-settings-guard/*`); `Tab to Run anyway, then Enter · E edits · Esc cancels` (`dlg-run-confirm/*out-of-scope`); `Y or Tab, Enter forgets · Enter or Esc
  stays` (`dlg-tutorial-reset`). None of the majority lines says that `Enter` keeps; capC pressed `Enter` on `Clear the log?` and it closed without clearing.
- Skill: Input, Focus, and Editing › Destructive action.
- Ruling: every Cancel-default dialog uses the majority line and offers `Y`; the line may add `Enter keeps` only if the owner wants it (wording is his). The `Tab,
  Enter` variants move to the majority form. **Local fix.** `[ Cancel scan ]  [ Cancel ]` gets a second label that is not "Cancel" (`Keep scanning`).
- Accept: in each dialog `Y` confirms, `Enter` and `Esc` keep, and the key line names only keys that do that.

**CONV-03 Quit is destructive but `Enter` quits** [minor]
- `dlg-quit/*`: the body says `The temporary project will be deleted`, `[ Quit ]` is the filled `danger` button, key line `Enter or Ctrl+Q quits · Esc stays`
  (`dialog.rs:402-425`). Every other destructive dialog defaults to Cancel. The `Ctrl+Q Ctrl+Q` fast path is deliberate.
- Options: (a) keep; (b) Cancel default only when something is lost (temporary project with traffic, held requests, running attack) and keep `Ctrl+Q` again as the
  confirm; (c) Cancel default always. Recommend (b). **Owner decision.**

**CONV-04 Marking a cut** [minor]
- Majority: `…`. Minority: dialog titles cut by the border with no mark (`dlg-run-confirm/*out-of-scope`, `dlg-scan-cancel/*running-confirm`); body lines cut with `...`
  or nothing (`jobs-browser/*reset-profile-dialog`, `dlg-example-close/80x24`, `dlg-recast-group-confirm/*cast-out-of-scope`); toasts over the 44-cell budget cut at the
  screen edge (`✗ Not run · External tools are unavailable …`, capF); the hex view cuts with `›` and loses the ASCII column (`editor-widget/*request-hex`); raw view of
  a 3 MiB body has no truncation note while the render view says `truncated · 256 KiB of 3.0 MiB`.
- Ruling: a cut label ends in `…`; a dialog wraps its body and ellipsizes its title; a toast is written to 44 cells or ellipsized. **Local fix.**

**CONV-05 `Enter` on a list row that the footer calls `Enter open`** [major]
- Majority: opens the next level (1.1). Minority: sockets list, `Enter` shows nothing while the footer says `Enter open` (`traffic-sockets/120x40__enter-pressed`);
  canary hit, `Enter` only toasts `Hit in Proxy transaction #3` (`signals-canary/*hit-open-toast-only`); pivot row `→ 9006 tcp open`, `Enter` does nothing and says
  nothing (`map-surface/*after-pivot-focus-service`); `Show discovered URLs` changes the footer and draws nothing (`map-urls/*`); Ritual options, `Enter` on Delay
  cycles the value (`ritual-options/*delay-set`).
- Skill: Input, Focus, and Editing › Basic navigation. Owner's rule: pivot path with few steps.
- Ruling: `Enter` on a row opens the thing the row names, or the row is not offered and the footer does not say `Enter open`. A hit, an issue, a pivot row must land on
  the exchange or node. **Local fix** (the footer text now; the missing destinations are in the owning groups' scope).

**CONV-06 `Esc` closes more than one layer** [minor]
- Majority: one layer. Minority: `Esc` in Edit command closes the whole run confirm (`dlg-edit-command`, capF); the tutorial row shows `Esc back · Esc leave` (two
  meanings in one line, capI); `payloads` binds `Esc` to "show interactions"; first-run `Esc` on the statement skips the terminal step and the tutorial question.
- Ruling: one `Esc`, one layer; a stacked dialog returns to the one under it. **Local fix.**

**CONV-07 Rows and keys the Space menu does not show** [minor]
- Majority: every Space-menu row has a visible key. Minority: `variables…`, `hooks…` (App column) have none and run on click or arrows only (`ovl-space-menu/*`,
  `shell/quick_menu.rs:681-685`). `Space ▸ v pipe to shell…` is listed on a list row where it cannot run; the reason appears only in the status row after the key
  (`ovl-space-menu/120x40__pipe-not-here`).
- Ruling: every row gets a key (owner picks it); an unavailable row shows its reason like a context menu does (CONV-17). **Owner decision** for the letters, **local
  fix** for the reason.

**CONV-08 Bare letters that change meaning between lists** [minor]
- `x`: clear filters in history, sockets, interactions, results, sitemap, services, findings, canary hits; **but** unload in Extensions, clear finished in Scanner,
  delete note in Apprentice, clear marks in Insertion.
- `Del`: delete with confirm in six lists; **but** cancel job / cancel scan (Jobs, Scanner), reset to default (Settings field), and on a finished scan only a toast
  `That scan has finished`.
- `n`: new (Findings, Jobs, Canary) **but** nmap scan in services, next new URL, custom payload, deny (Apprentice).
- `s`: sort (history, results, URLs) **but** set status (Findings), show in site map / services, repeat scan.
- `r`: run (Map), rerun (Jobs, Scanner), reload (Extensions), recheck (credentials); `R` reruns with changes.
- `c`: comment (history), note (payloads), copy command (Jobs), clear marks (Mark rows).
- `t`: show in Traffic (Map, Scanner) **but** direction filter (sockets), source filter (canary hits), test (creds).
- Ruling: report where a screen's footer does not name its own meaning for these keys; do not re-letter. `x` = "clear filters" is the baseline; a list with a filter
  must keep it. **Owner decision** (bindings).

**CONV-09 Filter with no result** [polish]
- Majority: `No matching <things>` + `/ edit · x clear filters` (Traffic, Map). Minority: Logger adds `22 requests hidden by the filter` + `x clears filters`; Ritual `9
  hidden · x clears filters`; Logger shows no error for an invalid structured term (`status:abc` gives an empty list, `traffic-all/*filter-invalid`).
- Ruling: headline `No matching <things>`, second line `N hidden · / edit · x clear filters`; an unparsable term says so in the filter slot. **Local fix.**

**CONV-10 Empty states that name the wrong thing** [minor]
- Majority as 1.7. Minority: mouse-only instruction (`Right-click › Show cleared and paused requests`, `traffic-all/*cleared-empty`); classic names under the lens
  (`Select one in HTTP history`, `Or use Add to scope in Site map`, `see Tools`); a fixed `127.0.0.1:8080` or the configured address instead of the live listener
  (`traffic-sockets/*empty`, Held context line, Settings, classic status bar); a paste hint with no key (`Or paste a request or curl command`); `(unbound) makes one`
  while a prompt is open (`signals-canary/*new-prompt-empty-label`); `Shift+F10 menu` named where other screens name `Alt+;`.
- Ruling: an empty state names a key (not only the mouse), the lens name of the place, and the live address. **Local fix.**

**CONV-11 Two vocabularies: lens names and classic tool names** [major]
- The screen says Traffic, Held, Map, Signals, Jobs. Palette, help, toasts and several bodies say Proxy, HTTP history, Intercept, Target, Site map, Oracle, Scanner,
  Tools, Logger: `Proxy: Toggle intercept`, help group `History table`, `Here: global > proxy > history > list`, `Go to Proxy intercept`, `Hit in Proxy transaction #3`,
  `Proxy #7 · response`, `Alt+Shift+S watches results`, `Settings: Settings: Browser` (doubled).
- Skill: Visual Hierarchy and Accessibility (meaningful labels). Owner's rule: a new user must be able to tell what each thing is.
- Options: (a) palette/help category and action titles follow the lens names when the lens shell is on; (b) keep classic names and show them as a subtitle in the lens;
  (c) leave. Recommend (a). **Owner decision.**

**CONV-12 Pane title and count format** [polish]
- Majority: `Title · N` or `Title · N things` (`Findings · 2`, `Credentials · 1`, `Request · 155 B`, `Pending · 3`, `Template · 3 §`). Minority: parentheses (`Issues
  (6)`, `Include (1)`, `Exclude (0)`, `Hits (N)`, `Extensions (3)`); bare number after a label (`Results 9`, `Services 1`, `scope 1`); the Traffic context line shows a
  bare `20` at 120 columns and `20 flows` at 200; `scans · 2 tasks` inline instead of right.
- Ruling: `Title · N` in pane titles, `N noun` right-aligned on the context line, bare numbers only inside switchers. **Local fix.**

**CONV-13 Number and unit format** [polish]
- Majority: `155 B`, `1.9 KiB`, `0 ms`, `6.0 s`. Minority: Recast shows exact bytes with a thousands separator and never switches unit (`1,551 B`, `24,512 B`) and
  milliseconds past a second (`6001 ms`); Ritual results `0ms`; run dialogs `120s`; pipe output `stdout · 2 B` counts the newline; dates without a year and a reversed
  range (`Seen Nov 24 16:00 to Nov 24 01:0x UTC`, `map-surface/*after-import`).
- Ruling: one size formatter and one duration formatter everywhere (space before the unit, `KiB` from 1024 B, `s` from 1000 ms). **Local fix.**

**CONV-14 "More above/below" cues** [polish]
- Menus `▾ N more` / `▴ N above`; help and walkthrough `↓ N more`; Findings detail `↑ N above` / `↓ N more`; cards `+N more`; a 20 000-character wrapped line gives no
  position cue at all (`editor-widget/*hostile-long-raw`).
- Ruling: one pair of glyphs for scroll cues (majority by count of surfaces: `↓ N more` / `↑ N above`); `+N` only for folded items. **Local fix.**

**CONV-15 Severity label and colour** [minor]
- Spec: High red bold, Medium amber bold, Low blue, Info muted (`theme/styles.rs:248-254`). Findings list draws `Info` muted. Quick Cast and insertion-checks menus draw
  `high`, `med` and `low` all in `danger` bold because the menu's right-column tag is always `danger` (`menu.rs:74`, `tools/insertion/mod.rs:281`;
  `menu-quick-cast/120x40__data.ansi`, `menu-insertion-checks/*`). Scans issues draw `low` in plain text and the issue title in accent; tasks say `6 LOW`. Four
  spellings: `low`, `LOW`, `Low`, chips `crit high med low info`.
- Ruling: one helper, the spec's colours, one spelling per width (`High`/`Med`/`Low`/`Info`; lower case only in filter chips). **Local fix.**

**CONV-16 What a clickable control looks like** [minor]
- Majority: `[ Label ]` (Held toolbar, Recast action bar, dialogs, Cast Settings, tips, tutorial). Minority: bare words in a toolbar row (`+ Include  + Exclude  Edit
  Remove  Import…`, `+ Add  Edit  Test unlock  Delete`, `map-scope/*`, `map-creds/*`); `[Add §] [Clear §]` without inner spaces (`ritual-positions/*`); glyph + label +
  compact chord (`▶ Start F4`, `■ Cancel M-K`); chips with `▾` (`Decode as ▾`); a `+ Run a tool` badge on a pane border; `[ Cast ]` drawn enabled with no target set;
  Forward/Drop shown with nothing held.
- Ruling: actions are `[ Label ]`; view switches and filters are chips (bare word, active one on `selection`); a control that cannot act now is `text_disabled`. **Local
  fix** for spacing and disabled state; converting the bare toolbars is **owner decision** (look).

**CONV-17 How an unavailable action explains itself** [major]
- Majority: context-menu row with the reason in the right column (1.6); a key pressed where it cannot act gives a toast (`Read-only message`, `Only for tabs opened from
  a URL · Target sends them`, `That scan has finished`, `External tools are unavailable in the example project`).
- Minority, silent: `Shift+P` and palette `Show Oracle payloads` while Oracle is off (`signals-oracle-payloads/*`); `e` in Extensions while `Loading plugins…` never
  ends (`extensions/*`); `s` on the Findings list (`findings-menu/*status-menu`); click on the group chip `▾` (`recast-group/*mode-menu`); click on `about`
  (`menu-apprentice-about/*`); `g` in discovered URLs; `Run ▸` disabled with no reason in the Map row menu while the pivot variant gives one (`map-menu/*`); Space-menu
  rows dimmed with no reason. Footer still advertises a key that only refuses (`n run` in the example project's Jobs, `jobs/*new-refused-example`).
- Skill: Input, Focus, and Editing (short footer for currently available actions).
- Ruling: never silent. Menu rows carry a reason; a refused key toasts the reason; the footer drops or dims a hint that cannot act. **Local fix.**

**CONV-18 Tour boxes and tip strips pass the dismissing key through** [major]
- Both say `any key carries on` and the key is then acted on: `Down` moved the Map selection, `n` ran Jobs' refusal, `Tab` moved focus (checked live). On Recast the
  Tour box covers the request editor and `Enter` put an unseen blank line into the request, which then cast `/` instead of the intended path
  (`recast/120x40__tour-box-first-visit`, capD). Tips have no key of their own (`tip.ok`, `tip.dismiss_forever` unbound); `[ OK ]` and `[ Don't show again ]` are mouse
  or palette only.
- Skill: Input, Focus, and Editing › Text fields; Anti-Patterns › Global mnemonic shortcuts consume text input.
- Options: (a) a Tour box, which covers content, swallows its dismissing key; a tip strip, which covers nothing, keeps passing it; (b) both swallow; (c) keep, but never
  draw a box over the focused pane. Recommend (a), and a bound key for `Don't show again`. **Owner decision.**
- Accept: first visit to Recast, `Enter`: the box closes and the request is unchanged (`0 B`, no `•` on the tab).

**CONV-19 `▸` means four things; two warning glyphs** [polish]
- `▸` = focused pane, row cursor, submenu, cycle (`HTML text ▸`, `◂ 1/17 ▸`), and `Run ▸` inside a label. On one screen a `▸` row cursor in an unfocused pane sits next
  to the `▸` of the focused title (`settings/*`, `comparer/*`). Warnings are `!` everywhere except `⚠ Image failed` (`render-view/*binary-render`); `Response !` flags a
  body with escapes and has no legend (`editor-widget/*hostile-ansi-raw`).
- Ruling: leave `▸` (owner's look); the unfocused row cursor is already muted. Replace `⚠` with `!`; give `Response !` a hover or status text. **Local fix** for the
  last two.

**CONV-20 Menu titles** [minor]
- Menus that start with pivots are titled `Pivot · <thing>`, others are untitled. The title is wrong when the menu was opened from a response editor (`Pivot · request
  #1` over editor rows, `ovl-context-menu/*editor-menu*`), is a raw UUID for a finding (`Pivot · finding 01a20b21-…`, `findings-menu/*`), and in Scans/Findings the
  pivot block scrolls the tool's own rows (`▴ 6 above`, `scans-menu/*`). The pivot `loading…` row prints the word twice.
- Ruling: title = the thing the menu acts on, in the user's terms (`F-2`, `request #1 · response`); the tool's own rows are visible without scrolling. **Local fix.**

**CONV-21 `j/k` in hand-drawn lists** [polish]
- Work: every `[list]`, the Apprentice window, "Your terminal", the origins list, Jobs output. Do not work: forms' option lists, the Graph view, dialog pickers
  (`dlg-cast-transmute`, rerun-form pickers). Menus and quick menus: letters run rows there (accepted, C42).
- Ruling: a hand-drawn list that takes no text accepts `j/k` like `[list]`. **Local fix**, lowest priority.

**CONV-22 Reachable by one input only** [minor]
- Mouse only (no key, no palette row): tip `[ OK ]`/`[ Don't show again ]` (palette only), status filter chips `2xx…5xx` which exist only at 80 columns
  (`traffic-filter/*chip-*`), a specific sort column (keys only cycle), minimap jump, CVSS metric pick, group chip `▾`, `N new` badge (key: `End`), `brief raw hex`
  switches (palette or mouse), response hex (none at all for a text body).
- Key only (no click target): peek `v`, comment `c`, highlight `h/H`, pivot `.` (mouse gets it via right click), marking rows (needs Mark rows mode), Help and Quit (no
  status-row target).
- A second click on a selected Traffic row does not open it (`traffic-exchange/120x40__mouse-second-click-row`).
- Ruling (owner's parity rule): everything the mouse does has a key or palette row; the main actions (open, peek, pivot, send to Recast) are clickable. Report each gap
  in your group. **Local fix** per gap.

**CONV-23 Filter chips change with width** [minor]
- 80 columns: `2xx 3xx 4xx 5xx static scope`; 120: `static`; 200: `static scope`. Turning one status chip on hides the others. The exchange line takes their room
  (`shell-context-line/*`, `traffic-filter/*`).
- Ruling: the chips a narrow screen shows are not fewer on a wider one; hidden chips stay reachable from the filter menu. **Local fix.**

**CONV-24 Dialog families that do not follow 1.5** [minor]
- Recast-drawn dialogs: buttons above the key line, left-aligned (`dlg-cast-edit-decoded`, `dlg-cast-transmute`); buttons inline after a sentence and no key line
  (`dlg-recast-group`); the status row keeps the editor caret under the modal (`Recast › Group │ … Ln 1, Col 1 · 0/155 B   No body · CRLF`).
- Forms: left-aligned key line (`dlg-scope-rule`, `dlg-cred-form`, `dlg-jobs-new`, `dlg-nmap-scan`, `dlg-findings-transfer`, `dlg-edit-command`); keys only in the
  status row (`dlg-scan-rerun`); status row shows `Scope │ …` without the dialog title; a stale error stays after the input became valid and the dialog changes width
  when an error shows (`dlg-path-prompt/*`).
- Two dialogs visible at once (`dlg-jobs-new/*command-review-stacked`, `dlg-recast-group-confirm/*delete`).
- Ruling: forms may left-align fields, but: key line directly above the buttons, confirm first and Cancel last, status row `Tool › Title`, an error clears when its
  cause does, a follow-up dialog replaces or fully covers the one under it. **Local fix.**

---

## 4. Compatibility checklist (whole app)

### 4.1 Terminal Capability Policy

| Row | Result | Evidence |
|---|---|---|
| Explicit settings first, `NO_COLOR` before colour detection | pass | `theme/detect.rs:164-178`; `[ui] color` overrides; `shell-main/*nocolor.ansi` has no colour codes, bold/underline/reverse kept |
| Interactive terminal | pass | `hexe --example </dev/null \| cat` → `Error: hexe 0.2.0 needs an interactive terminal (stdin and stdout must be a TTY)`, exit 1 (`main.rs:162-164`); plain output exists for `--list-projects`, `--help` |
| `TERM=dumb` | partly | starts the full-screen UI in 16 colours with Unicode glyphs and no notice (checked live); the kitty query is skipped (`terminal.rs:408`) |
| True color | pass | needs `COLORTERM` or a chosen terminal profile, else falls to 256/16 (`detect.rs:185-207`); no terminfo or query, but the fallback is usable |
| 256 / 16 colours | partly | slots mapped at every depth (section 2); labels and focus survive; 16-colour secondary text is all bright black (GLOBAL-09); insertion candidates unreadable in truecolor and 256 (GLOBAL-02) |
| Images | pass (code + capture) | half blocks under tmux (`render-view/*image-png`), protocols negotiated, tmux passthrough off by default (CLAUDE.md R3) |
| Hyperlinks | n/a | no OSC 8 is written (no hit in source or in any `.ansi`) |
| Clipboard | pass | OSC 52 base64, size cap, never read back, written between frames; toast says `via terminal (OSC 52)`; internal copy as fallback (`clipboard.rs:8-14,103-116,331`) |
| Nerd Font icons | pass | none used |
| Unicode layout | **fail** | emoji modifier and flag sequences are measured wider than the terminal draws them: stale cells and shifted dividers (GLOBAL-01) |
| ASCII fallback | partly | `[ui] glyphs = plain` and the "Linux console" profile replace some glyphs; with `LANG=C TERM=linux` the app still draws `│ ─ ━ ▸ … ·` (`captures/conv/100x30__lang-c-term-linux-temp`; `shell/glyphs.rs:59-66`) (GLOBAL-11) |
| Untrusted strings | pass for control sequences, see section 5 | 0 OSC in every hostile `.ansi` (capB–capG and `captures/conv/120x40__hostile-*`) |
| Terminal queries share the input stream | pass (code only) | one reader thread, bounded waits (`terminal/reader.rs`, `terminal/probe.rs:100-112`) |

### 4.2 Input, Focus, and Editing

| Row | Result | Evidence |
|---|---|---|
| Arrows, Enter, Esc, visible focus movement | pass | 1.1, 1.2 |
| Printable keys belong to text fields | pass | text-entry stop (`keymap/mod.rs:401`); `?`, `j`, `/`, Space type in editors; exception CONV-18 |
| Multi-key shortcuts show pending context | pass | no hidden sequences; Space/Go/Mode menus are visible and named in the status row |
| Modal routes input only to itself, restores focus | pass | dialog keys do not reach panes; `Esc` returns to the same row (checked) |
| Destructive action shows target and consequence | pass with CONV-02, CONV-03 | `dlg-history-delete/*` |
| Mouse matches keyboard | partly | CONV-22 |
| Way to turn mouse capture off | **partly** | only `Hold Shift to use your terminal's own selection` (Dashboard, help); Settings › Mouse has double-click, scroll lines, hover only (`settings/120x40__sec-mouse`) (GLOBAL-06) |
| One owner for input parsing | pass (code) | dedicated `hexe-input` thread (`terminal/reader.rs`) |
| Key press / repeat / release | pass (code) | release ignored, repeat handled (`input.rs:53-57`) |
| Kitty protocol negotiated, fallbacks kept | pass | `terminal.rs:307-326`; under tmux the hints show `M-I ritual`, not `^I` |
| Bracketed paste is text | pass | paste `y⏎` into `Delete history item?` did nothing; `quit⏎z` in the palette became `quitz` and ran nothing; a pasted `api⏎v1` in the filter only set the filter to `api` (checked live) |
| Ctrl+C handled deliberately | pass | copy, or `Nothing selected · Ctrl+Q quits` |
| Suspend / resume | **partly** | `Ctrl+Z` is undo in editors and Settings, nothing elsewhere; the process is never stopped (checked: state `Sl+`). Hand-over to an external editor restores and re-enters modes (`terminal.rs:255-282`, code only) (GLOBAL-08) |
| Short footer + contextual help | pass | status hints from the live keymap; `?` groups the focused contexts first |
| Durable errors retrievable | **fail** | toasts are not recorded; the Dashboard "Event log" stayed the welcome text after two errors (`captures/conv/120x40__dashboard-event-log-after-errors`; `app.rs:1558-1565`) (GLOBAL-05) |

### 4.3 Rendering and Terminal Lifecycle

| Row | Result | Evidence |
|---|---|---|
| Buffered rendering, cell diff | pass | ratatui; but see GLOBAL-01 for cells the diff never repaints |
| Synchronized output | n/a | not used; no tearing seen in captures |
| Restored on normal exit | pass | after `Ctrl+Q`, `Enter`: alt screen off, mouse off, cursor on, `echo icanon isig` back (tmux flags + `stty -a`) |
| Restored on signal | pass | `kill -TERM`: same result, exit 0; SIGHUP handled (`app.rs:5592-5600`, code only) |
| Restored on panic / failed start | pass (code only) | panic hook restores first, then prints (`terminal.rs:462-475`); `enter` rolls back on error (`terminal.rs:297-305`); restore pops kitty flags, title, focus reporting, paste, mouse, alt screen, cursor, raw mode (`terminal.rs:419-447`) |
| Resize | pass | resize storm (16 resizes incl. 30x8) survived; too-small notice keeps `Ctrl+Q`; overlays persist |
| Background logging never reaches the screen | pass | log file only; no stray text in 1700 captures |

### 4.4 Visual Hierarchy and Accessibility

| Row | Result | Evidence |
|---|---|---|
| Semantic slots, values out of widget code | pass | `theme/palette.rs`; one exception: the menu tag colour hard-wires `danger` (CONV-15) |
| Dark and light variants when the app sets a background | pass (light not captured) | `palette.rs:227-283`; OSC 11 → `COLORFGBG` → dark |
| Status colours paired with text or shape | pass, exceptions in section 2 | |
| Focus survives monochrome | pass | 1.2 |
| Dim text still readable | partly | GLOBAL-02, GLOBAL-03, GLOBAL-09, GLOBAL-10 |
| No blinking, motion optional | pass | no SGR 5; the only motion is a pending spinner and `↻` |
| Plain / linear presentation | n/a for the TUI | CLI has `--list-projects`; nothing else |

### 4.5 Anti-Patterns

| Anti-pattern | Result | Evidence |
|---|---|---|
| `NO_COLOR` checked after true-color detection | not present | `detect.rs:168-173` |
| Global mnemonic shortcuts consume text input | not present, except tips passing keys into editors | CONV-18 |
| Unicode release cutoff presented as compatibility | present in effect | GLOBAL-01 |
| Async completion overwrites newer state | guarded for menus (`menu.rs:463-470`), which created GLOBAL-07; other views could not be verified |
| Screen clears or escapes from background logging | not present | |
| Lower FPS hides an overloaded queue | could not verify | |
| Only normal exit restores the terminal | not present | 4.3 |

### 4.6 Global findings

Tally: 14 (GLOBAL-14 is in section 5); major 3 (01, 02, 05), minor 10, polish 1; fix now 9 (01, 02, 04, 07, 09, 10, 12, 13, 14), owner decision 5 (03, 05, 06, 08, 11).

**GLOBAL-01 Stale characters and shifted columns after emoji modifiers and flags** · major · fix now
- Evidence: `captures/conv/120x40__wide-residue-after-scroll.txt` (row 12 keeps `a` and `c}` from the previous page), `…__wide-residue-back-in-list.txt` vs
  `…__wide-after-forced-redraw.txt` (a stray `寬` twice on row 31), `…__traffic-list-hostile-path-rows.txt` (row 11: the `│` divider is two cells right). capG saw the
  same (`4}`, `c0`, `寬`). Cause: `👍🏽` (base + U+1F3FB–1F3FF) and `🇩🇪` (regional indicator pairs) are drawn raw because each code point has width 1 or 2
  (`hexe-core/src/http/display.rs:152-160`); the terminal fuses them into one 2-cell glyph, so hexe's cell count is ahead of the screen and the cells it believes are
  covered are never repainted. ZWJ and variation selectors are already escaped; these two classes are not.
- Skill: Terminal Capability Policy › Unicode layout; "Truncate only at grapheme boundaries…".
- Change: a skin-tone modifier and the second flag letter are shown the way ZWJ is (`\u{1f3fd}` in the escape colour) in editors, and as `·` in one-line labels, so
  every drawn cluster is one the terminal measures the same way. No stale glyph remains after scrolling or leaving such content.
- Accept: request `/wide` through the proxy, open it, `Tab`, `PgDn PgDn PgUp PgUp`, `Esc Esc`; capture; resize +1/−1 column; capture again: the two `.txt` files are
  identical. In the Traffic list the `│` of a row whose path holds `👍🏽🇩🇪` is in the same column as its neighbours.

**GLOBAL-02 Candidate insertion points are dark brown on near-black** · major · fix now
- Evidence: `mode-insertion/120x40__data-param-value.ansi` (`search`, `name`, `1`, `127.0.0.1:9000`, the whole User-Agent are `38;2;77;46;18` underlined on `#16181d`);
  `theme/mod.rs:288-296` uses the `insertion` **background** token as a foreground. Ratio 1.45:1 (dark); the light palette's `#ffd6ad` on `#fbfbfc` is worse.
- Skill: Visual Hierarchy and Accessibility › "avoid dimming important values until they become unreadable".
- Change: in Insertion mode every value that can take a payload stays as readable as normal text and is underlined in the accent; the hot one keeps its filled
  background.
- Accept: `F9` on a request: candidate cells have a foreground with ≥ 4.5:1 on `bg` in dark and light.

**GLOBAL-03 `text_disabled` on `surface` and on a selected row is below the theme's own 3:1** · minor · needs owner decision (palette value)
- Evidence: `shell-context-line/120x40__data.ansi` (`filter…` = `#636a76` on `#22252c`, 2.8:1); `ovl-space-menu/120x40__open.ansi` (unavailable rows, zero counts);
  `theme/mod.rs:672` checks `bg` only.
- Skill: Visual Hierarchy and Accessibility (4.5:1 target; dim text readable).
- Options: (a) raise dark `disabled` to about `#6b727e` (3.7 on bg, 3.2 on surface) and add the surface pair to `contrast_checks`; (b) draw placeholders in `text_muted`
  italic and keep `disabled` for unavailable rows; (c) leave. Recommend (a).
- Accept: `contrast_checks` has `TextDisabled` on `Surface` ≥ 3.0 and passes.

**GLOBAL-04 Without colour an unavailable Space-menu row looks available** · minor · fix now
- Evidence: `captures/conv/120x40__nocolor-space-menu.ansi`: `z cast a check…` and `v pipe to shell…` differ from live rows only by a non-bold key letter; in colour
  they are `text_disabled` with no reason.
- Skill: Visual Hierarchy and Accessibility › "Pair status colors with text or shape".
- Change: an unavailable quick-menu row shows a short reason after its label (as context menus do) at every depth.
- Accept: NO_COLOR, Space on a list row: the two rows read e.g. `v pipe to shell… · select bytes first`.

**GLOBAL-05 Errors shown as toasts cannot be read again** · major · needs owner decision
- Evidence: `captures/conv/120x40__dashboard-event-log-after-errors.txt` (after `✗ Not imported · no such file` and a failed request the Event log still holds only the
  welcome lines); `app.rs:1558-1565`; `traffic-proxy/*listener-port-in-use` (the toast is the only error cue next to `Proxy stopped`).
- Skill: Input, Focus, and Editing › "Durable errors need a retrievable location; a disappearing toast cannot be the only record."
- Options: (a) every warning and error toast is appended with its time to the existing Event log (Space ▸ App ▸ `event log`); (b) a key reopens the last message in the
  status row; (c) leave. Recommend (a).
- Accept: after a failed import, Space ▸ App ▸ event log shows a timed line with the same text.

**GLOBAL-06 Mouse capture cannot be turned off** · minor · needs owner decision
- Evidence: `settings/120x40__sec-mouse.txt`; `terminal.rs:310-316` always enables capture.
- Skill: Input, Focus, and Editing › Mouse support.
- Options: (a) `[mouse] capture` setting plus a palette action that toggles it for the session; (b) keep Shift-drag only and say so in Settings › Mouse. Recommend (a);
  the mouse stays a first-class input by default.

**GLOBAL-07 A context-menu click is refused until the pointer has moved** · minor · fix now
- Evidence: `captures/conv/120x40__menu-keyboard-opened-before-click.txt` / `…after-click.txt` (`Alt+M`, wait 1 s, click a row: the row is only highlighted, toast `The
  menu changed · click the row again`); rows that moved when the pivot section loaded stay "unseen" until hovered (`menu.rs:524-556,917`). With hover off no motion
  event ever arrives.
- Skill: State and Async Work › late results; Input, Focus, and Editing › Mouse support.
- Change: a row that has been on screen for a moment (or since the last input) runs on the first click.
- Accept: `Alt+M`, wait 1 s, `hx.sh click` on `Copy URL` → `✓ Copied URL`.

**GLOBAL-08 No suspend** · minor · needs owner decision
- Evidence: 4.2. Options: (a) an unbound `Suspend hexe` palette action that restores the terminal, stops the process and redraws on resume; (b) leave and note it in
  help's Terminal notes. Recommend (a).

**GLOBAL-09 In 16 colours all secondary text is bright black** · minor · fix now
- Evidence: `shell-main/120x40__16color.ansi` (column headers, sizes, `Intercept off`, hint separators, borders all `90`); `theme/palette.rs:106,112,114,146`. On palettes
  where bright black equals the background (Solarized) this text disappears.
- Skill: Terminal Capability Policy › 256/16 colors; Visual Hierarchy and Accessibility.
- Change: in 16 colours `text_muted` uses the default foreground (not bold); bright black stays for borders, decoration and disabled rows.
- Accept: 16-colour capture: `# Method Path` and `Intercept off` carry no `90`.

**GLOBAL-10 The status row behind a modal is drawn in the border colour** · minor · fix now
- Evidence: `dlg-quit/120x40__data.ansi` last row: `› Quit hexe? │ Intercept off │ ◆ example` in `#4a505c` on `#22252c` (1.9:1); `ui/overlay.rs:159-163` recolours the
  whole area although `ui/status_bar.rs:33` says muted. Below 150 columns this is the only place the project name is ever shown (capI `menu-project`).
- Skill: Visual Hierarchy and Accessibility.
- Change: under a dialog, palette or help the status row keeps its left segment and project label in `text_muted`.
- Accept: any dialog `.ansi`: last row text is `143;150;163` or brighter.

**GLOBAL-11 Non-UTF-8 terminals still get Unicode frames** · polish · needs owner decision
- Evidence: `captures/conv/100x30__lang-c-term-linux-temp.txt`. Options: (a) extend `plain` to rules, cursor, ellipsis and separators; (b) refuse to start with a
  one-line message when the locale is not UTF-8; (c) leave. Recommend (c) or (b): low value against the owner's look.

**GLOBAL-12 The Map tree drops a request with an over-long path and says nothing** · minor · fix now
- Evidence: `captures/conv/120x40__map-long-path-missing.txt` (host and service say 9 requests, 8 path rows; the 3000-character path is absent; capF reported the same).
  By design a segment over 1024 bytes is counted at its parent (`hexe-core/src/sitemap/mod.rs:71-74`); the classic site map prints `Long paths cut`
  (`tools/target/render.rs:526-530`), the lens surface prints nothing.
- Skill: State and Async Work (do not drop data silently); Visual Hierarchy.
- Change: the Map shows `Paths cut · 1 request not listed` and offers `t` to see those requests in Traffic.
- Accept: with the request above, the note is on screen at 80x24 and 120x40.

**GLOBAL-13 Settings › Keymap: two texts overlap in the status row** · minor · fix now
- Evidence: `settings-keymap/120x40__global-default.txt` last row: `↓ 633 mRight next · ^G go to …` (the `↓ 633 more` cue is overwritten by the hints). Shared
  status-row composition; owner group 16.
- Accept: the row shows either the cue or the hints, never interleaved.

---

## 5. Hostile content, app-wide

**Mechanisms.** One predicate decides what may not be drawn raw: `is_hidden_char` (`hexe-core/src/http/display.rs:149-187`: controls, zero-width, bidi, tags, anything
not 1 or 2 cells wide). Two renderings sit on it:
1. **Escape model**, lossless: `\xNN` for bytes and controls, `\u{…}` for hidden characters, tab as `»`, in the `escape` colour, underlined. Editors, the render view,
   Comparer, Transmuter, the opened exchange; and `ui/escape.rs:50-107` for prose built from untrusted text (Recast error pane, Jobs, Apprentice, run dialogs).
2. **One-line labels**, lossy: each hidden character becomes `·`. Traffic rows, Map tree and card (`tools/target/surface.rs:1490-1520`), Recast tab titles
   (`tools/recast.rs:2808`), Comparer items (`tools/comparer/mod.rs:290`), Oracle text, project picker, terminal title (`terminal.rs:365-378`, also cut to 128),
   Findings titles. At least nine copies of the same closure.
Behind both, ratatui drops control characters from any string it is given, so an escape sequence cannot reach the terminal through a cell even on a path that forgot to
sanitise.

**Checked and clean.** No OSC in any hostile `.ansi` of capB–capG. With a request line holding ESC, an OSC title, U+202E, U+200B, DEL, BS and a tab (raw socket through
the proxy), no hidden character or ESC byte reached: the Traffic row, the delete dialog, the `Sent to Recast` and `Created F-1` toasts, the pivot menu title, the Recast
tab title, the Findings list and detail (`captures/conv/120x40__hostile-*`, grep for U+202E/U+200B/ESC = 0). Clipboard writes are base64 inside OSC 52 with a size cap
(`clipboard.rs:103-116`). Paste is a text event.

**Paths that do not go through the full predicate**
- **GLOBAL-14 Two value previews replace only control characters** · minor · fix now. `tools/insertion/mod.rs:331-336` (`fit_value`, the Insertion legend's value
  preview) and `external_editor.rs:578-581` test `c.is_control()` only, so a bidi override or zero-width character in a parameter value is drawn raw there. Code reading
  only, no capture. Skill: Terminal Capability Policy › untrusted display data. Change: both use `is_hidden_char`, like every other label. Accept: a request with
  `q=a%E2%80%AEb`, `F9`, `Tab` to that point: the legend shows `a·b`.
- Neither rendering handles emoji modifiers and regional indicators: GLOBAL-01. This is the "stray glyph residue" capG reported; reproduced three times and it is
  deterministic, not a tmux artefact of capture timing.
- Lossy labels hide differences: `/a\x1b[31m` and `/a\u{202e}[31m` both read `/a·[31m` in the list; only the opened exchange tells them apart. Acceptable for a list;
  the row should not be the only evidence in a finding title (`findings/*hostile-wide-title-*` shows the pasted title's ZWJ and accent as `·`).

**Other hostile-content findings for the owning groups** (evidence in the capture indexes)
- A 20 000-character line wraps over the whole pane with no position cue; raw view of a 3 MiB body has no truncation note (group 3).
- Long error strings are shown verbatim and cut mid-word: `ChunkType { type: \u{4}\u{5}…, critical…`, `i/o error: Connection reset by peer (os error 104)` (groups 3,
  6).
- Absolute paths of the user's machine appear in help (`Project example · …/data/temporary/…`), scope header (`Saved to /home/user/.cache/…`), Dashboard (CA file), run
  dialogs (binary path) and are cut from the left or the right inconsistently (groups 1, 11, 16).
- GLOBAL-12: the 3000-character path is absent from the Map tree (reproduced).

---

## 6. What already works well and should be left alone

- The terminal lifecycle: one guard, idempotent restore, panic hook, signals; shell clean after every exit tried.
- `NO_COLOR` and 16-colour handling of focus, selection, buttons and tabs (reverse, bold, underline), and the level glyphs on toasts.
- The status row: hints generated from the live keymap, undeliverable chords hidden, a stated order of giving way, `^P palette` pinned, `Space menu` vs `M-; menu`
  chosen by what Space does in the focused pane.
- Text-entry stop: no bare key steals typing; `Ctrl+C` is never dead and never quits.
- The destructive dialog recipe (exact target, consequence, Cancel default, trigger-again or `Y`).
- Context-menu rows that state why they are unavailable, and `…` on rows that open something.
- The escape model (`\xNN`, `\u{…}`, `»`) in its own colour with underline, and base64-only clipboard writes.
- Overlays, selection and scroll survive resize, including through the too-small screen, which keeps `Ctrl+Q`.
- Empty states that name the next key and the live listener address (where they do).
- Bracketed paste never confirms a dialog or runs a palette row.
- The `Esc` ladder: it goes back one step, returns to the same row, and never quits.

## 7. Could not verify

- OSC 11 light/dark choice and the light palette on a real light terminal (tmux answers for the terminal).
- Kitty keyboard protocol paths and `ctrl+shift` chords (not deliverable under tmux).
- Panic and SIGHUP restoration, external-editor hand-over (code read only).
- Real graphics protocols, native clipboard, real pointer hover timing (synthetic SGR mouse only).
- Behaviour under a fast event stream (queue growth, redraw cost).
- Noticed, left alone (owning groups): the example project's Held line, Settings and classic status bar show `127.0.0.1:8080` instead of the live listener; Extensions
  stays on `Loading plugins…`; Settings saves every edit at once with no unsaved guard; `Alt+.` from the last Recast tab jumps to Ritual; palette search for
  `Open project` ranks `Open example project` first.
