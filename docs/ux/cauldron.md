# Cauldron spec (N1–N5)

> **Superseded (2026-11-30, TX-T8):** Cauldron is built as the Transmuter
> tab's `recipe` view, specified in `transmuter-recipe.md`. That file says
> which sections here it replaces (§1–§8, §10–§14) and which it still reads
> by reference (§3.3–§3.7: undo, library, Open picker, dialogs). Ids are
> `transmuter.recipe.*`, not `cauldron.*`; the chord table of §6 is void
> under the keys rule (`keybindings.md` §3.11).

Owner: ux-engineer. Status: **proposed, 2026-11-07 (spec before build).**
Follows `interaction.md` (keys, mouse, menus, dialogs), `shell.md` (panes,
decks, status bar, toasts, empty states) and `theme.md` (tokens); this file
records Cauldron's own layout, copy and deviations. Naming follows the witch
renames: Recast is **Recast**, Ritual **Ritual**, Decoder **Transmuter**,
Cast request **Cast Request**. The words *recipe* and *operation* are kept.

> **Format update (2026-11-15):** the on-disk recipe format is now **TOML
> `[[steps]]`** (spec §7), not JSON — top-level `id` (read alias `name`),
> `[[steps]]` tables with `op =` plus flattened op arguments, `enabled` optional.
> Files are `recipes/*.toml`; the share string is still `hexe:transmutation:v1:`
> (gzip of the TOML). Where this spec still says *JSON* / `*.json` / "version 1"
> below (Open/Save/Import/Export copy, §3.6–3.7 refusal table), read **TOML** /
> `*.toml`; refusal messages are the `recipe::RecipeError` strings in
> `crates/hexe-core/src/recipe/mod.rs` (`not valid TOML: …`, `"id" is …`,
> `"steps" is …`, `step N: …`). The copy here is not re-typed because the
> Cauldron TUI is not built yet. See `docs/CONFIG.md` → Transmutation recipes.

Cauldron is two surfaces over one operation engine:

1. **The Cauldron tool**: build a **recipe** (an ordered list of
   **operations**, each with arguments and an on/off switch), run it live
   on a scratch input, save it to a recipe library, import and export it
   as JSON.
2. **Transform selection**: a small overlay that opens on the text
   selection in any message view and runs one operation (or a saved
   recipe) on it, with a preview that the user confirms before anything
   is written back.

**How it differs from Transmuter.** Transmuter is exploratory: a stack of
panels, one transform per panel, every intermediate visible, *Smart decode*
guesses, JWT view. Cauldron is repeatable: a named recipe that runs as one
unit, can be switched step by step, is saved, shared and applied to
selections anywhere. The overlapping codecs are the *same code* (§14.3);
nothing is duplicated.

Vocabulary in the UI: *recipe*, *operation*, *arguments* (never "args",
"step" or "ingredient" on screen), *library* (the recipe folder), *input*,
*output*. Errors name a position as `operation 2`.

---

## 1. Layout

### 1.1 80×24 (design target)

```
‹  Ritual  Target  Scanner  Transmuter  Cauldron  Comparer  Logger  Findings  ›
 Recipe  jwt-payload •    New  Open…  Save  Save as…  Import…  Export…
┌─ Operations · 16 ────────┐┌─ Input · 61 B ───────────────────────────────────┐
│ › b64                    ││ eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxMjMiLCJhZG1pbiI │
│▸ Base64 decode           ││ 6dHJ1ZX0.c2ln                                    │
│  Base64 encode           ││                                                  │
│                          ││                                                  │
│                          ││                                                  │
│                          ││                                                  │
└──────────────────────────┘│                                                  │
┏━ ▸ Recipe · 3 ━━━━━━━━━━━┓└──────────────────────────────────────────────────┘
┃▸≡ 1 [x] Find & replace ✕ ┃┌─ Output · 35 B ───────────────────── Text │ Hex ─┐
┃   Find    ^[^.]*\.([^.]*…┃│ {                                                │
┃   Replace $1             ┃│   "sub": "123",                                  │
┃   [x] Regex  [x] Global  ┃│   "admin": true                                  │
┃   [x] Match case         ┃│ }                                                │
┃   [ ] Whole word         ┃│                                                  │
┃ ≡ 2 [x] Base64 decode  ✕ ┃│                                                  │
┃ ≡ 3 [x] JSON beautify  ✕ ┃│                                                  │
┃                          ┃│                                                  │
┃                          ┃│                                                  │
┃                          ┃│                                                  │
┗━━━━━━━━━━━━━━━━━━━━━━━━━━┛└──────────────────────────────────────────────────┘
 Cauldron › Recipe │ Intercept off    Enter edit · Space on/off · ^P palette
```

- **Row 1, the recipe bar** (a view bar, `shell.md` §2.1: not a pane, takes
  no focus, everything in it is also a palette action): `Recipe`
  (`text_muted`), the recipe name (`text`, bold; `Untitled` in
  `text_muted` when it has none; at most 24 cells, cut with `…`, hidden
  characters escaped as in J1), the unsaved marker `•` (`warn`, §3.4),
  then the buttons `New` `Open…` `Save` `Save as…` `Import…` `Export…`.
  When they do not fit, buttons go from the right (`Export…`, `Import…`,
  `Save as…`); they stay in the palette and the Recipe menu.
- **Body: two columns.** Left column `clamp(28, 30 %, 40)` cells, split
  `Rows`: Operations `clamp(6, 38 %, 12)` rows, Recipe the rest (the
  recipe is the work, the catalog a picker). Right column: Input 45 %,
  Output 55 % (Output is what you read).
- Pane order and Tab order: **Operations → Recipe → Input → Output**
  (column by column, the workflow order; `shell.md` §1 reading order
  applied to columns).
- Titles: `Operations · 16` (the count shown, `· 3 of 16` while
  filtering), `Recipe · 3` (operation count, `Recipe` when empty),
  `Input · 61 B` (no size when empty, Transmuter §8.2.6), `Output · 35 B`
  plus run state (§3.2).

### 1.2 Wide (from 140 columns): three columns

At 140 columns and up the left column splits into two side-by-side
columns, CyberChef's order: **Operations** `clamp(24, 16 %, 36)` ·
**Recipe** `clamp(32, 24 %, 56)` · **Input over Output** (the rest, 40/60).
Each pane gets the full body height. Recipe rows show the argument summary
and the per-operation output size (§2.2):

```
┌─ Operations · 16 ──┐┏━ ▸ Recipe · 3 ━━━━━━━━━━━━━━━━━━━┓┌─ Input · 61 B ───────────────────────┐
│ ›                  │┃▸≡ 1 [x] Find & replace    61 B ✕ ┃│ eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIx…   │
│ Text               │┃   Find    ^[^.]*\.([^.]*)\..*$   ┃│                                      │
│▸ Find & replace    │┃   Replace $1                     ┃│                                      │
│  Upper case        │┃   [x] Regex  [x] Match case      ┃└──────────────────────────────────────┘
│  Lower case        │┃   [ ] Whole word  [x] Global     ┃┌─ Output · 35 B ───────── Text │ Hex ─┐
│ Encoding           │┃ ≡ 2 [x] Base64 decode     26 B ✕ ┃│ {                                    │
│  Base64 encode     │┃ ≡ 3 [x] JSON beautify     35 B ✕ ┃│   "sub": "123",                      │
│  …                 │┃                                  ┃│   "admin": true                      │
│                    │┃                                  ┃│ }                                    │
└────────────────────┘┗━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┛└──────────────────────────────────────┘
```

(Scaled down to 98 columns to fit this page; at 200×60 the widths are
36 · 48 · 116 and every pane is 57 rows tall. Sizes are right-aligned
before `✕`; the argument summary of collapsed rows sits between title and
size when it fits.)

### 1.3 60–79 columns: two decks

Below 80 columns `Cols` stacks (`shell.md` §1, R10), but four stacked panes
in 13 rows would leave 1–2 content rows each, so Cauldron uses **two deck
slots** (`shell.md` §1, Decks): **[Operations │ Recipe]** on top (45 %) and
**[Input │ Output]** below (55 %). A slot shows its focused pane, else the
one shown last; defaults are Recipe and Output, so the core loop (edit an
argument, watch the output) shows both. At 60×16:

```
‹  Scanner  Transmuter  Cauldron  Comparer  Logger       ›
 Recipe  jwt-payload •   New  Open…  Save  Save as…
┏━ ▸ Recipe · 3 │ Operations ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┓
┃▸≡ 1 [x] Find & replace  /^[^.]*\.([^.]*)\..*$/ → $1   ✕ ┃
┃ ≡ 2 [x] Base64 decode                                 ✕ ┃
┃ ≡ 3 [x] JSON beautify                                 ✕ ┃
┃                                                         ┃
┗━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┛
┌─ Output · 35 B │ Input ─────────────────── Text │ Hex ─┐
│ {                                                       │
│   "sub": "123",                                         │
│   "admin": true                                         │
│ }                                                       │
│                                                         │
└─────────────────────────────────────────────────────────┘
 Cauldron │ Intercept off    Enter edit · ^P palette
```

- While Input is shown (typing), Output is hidden in the same slot, so the
  Input title carries the result: `Input · 61 B → 35 B` (`→ ✗ 2` on
  failure, `→ working…` while running). Only in deck mode.
- An expanded operation (§2.2) scrolls the Recipe pane to keep the focused
  argument visible; at 4 content rows it shows the row and three fields.

### 1.4 Below 60×16

The shell's "Terminal too small" notice (`shell.md` §9). Overlays still
draw (quit works).

---

## 2. Panes

### 2.1 Operations (the catalog)

- First row: a search field `› ` (always live while the pane has focus,
  like the palette): typing filters, `Backspace` edits, `Esc` clears the
  query (with an empty query, `Esc` moves focus to Recipe).
- With an empty query the list is grouped under muted, unselectable
  headings in this order: **Text** (Find & replace, Upper case, Lower
  case), **Encoding** (Base64, Base32, URL, Hex, HTML entity: encode then decode
  for each), **Formats** (JSON beautify, JSON minify), **Hashing** (MD5,
  SHA-1, SHA-256).
- With a query the list is flat and ranked (palette matcher: word-start
  run, then subsequence), matched characters in `accent`. Each operation
  also matches its keywords: Base64 `b64 atob btoa`, Base32 `b32 rfc4648`, URL `percent`, HTML
  `entity entities`, Find & replace `regex sed substitute sub`, JSON
  `pretty format indent compact`, hashes `hash digest`, case ops `case`.
- `Enter` (or a double click) **adds** the selected operation to the
  recipe, right after the Recipe's selected row (at the end when nothing
  is selected), and selects the new row.
  - An operation that cannot do anything with its defaults (Find &
    replace: `Find` is empty) is added **expanded** and focus moves to
    its first field.
  - Every other operation is added collapsed and focus stays in
    Operations, with the query selected (typing replaces it), so
    `b64 Enter json Enter` builds a two-operation recipe without leaving
    the field.

### 2.2 Recipe

A list of operation rows. Selecting a row never expands it (a click must
not move rows under the pointer, Transmuter §8.1.1); expanding is an
explicit `Enter`, double click, or a click on the title.

**Row anatomy** (one row, left to right):

| Part | Glyph | Style | Notes |
|---|---|---|---|
| focus marker | `▸` | `accent` | selected row while the pane has focus (plus the `selection` band) |
| grip | `≡` | `border`; `border_focus` under the pointer | drag handle (§6) |
| position | `1` | `text_muted` | `✗` in `danger` on the failing operation; `!` in `warn` on a warning (Find is empty) |
| switch | `[x]` / `[ ]` | `key` | on / off; an off row's title is `text_disabled` |
| title | `Find & replace` | `text` | `danger` when failing; `text_disabled` for rows after a failure (not run) |
| summary | `/^[^.]*…/ → $1` | `text_muted` | argument summary, only when at least 8 cells are left |
| size | `61 B` | `text_muted` | this operation's output size, only when the pane is 36+ cells wide (inner 34) |
| remove | `✕` | `text_muted`; `danger` under the pointer | removes on **release** (Transmuter `✕` rule) |

The glyphs carry every state without colour (`[ ]` off, `✗` failed, `!`
warning, `▸` selected), so 16-colour and no-colour modes need no extra
rules.

**Arguments** (expanded row): fields indented 3 cells under the row, a
label column of 8 cells, flowing checkboxes two per line when they fit.

| Operation | Fields (default) |
|---|---|
| Find & replace | `Find` text · `Replace` text · `[ ] Regex` · `[x] Match case` · `[ ] Whole word` · `[x] Global` |
| Base64 encode | `Alphabet ‹ Standard ›` (Standard, URL-safe) · `[x] Padding` |
| URL encode | `Encode ‹ Key characters ›` (Key characters, All but unreserved, Every byte) |
| URL decode | `[ ] Form (+ is a space)` · `[ ] Strict` |
| HTML encode | `Encode ‹ Key characters ›` (Key characters, Key + non-ASCII, Every character) |
| JSON beautify | `Indent ‹ 2 spaces ›` (2 spaces, 4 spaces, Tab) |
| Upper case, Lower case | `[ ] ASCII only` |
| Base64 decode, Base32 encode, Base32 decode, Hex encode, Hex decode, HTML decode, JSON minify, MD5, SHA-1, SHA-256 | none (`Enter` toasts `<Title> has no arguments`) |

- Text fields show their value on a `surface` band, invisible and
  non-UTF-8 characters as `\xNN` / `\u{…}` in `escape` (the editor's
  rule), cut with `…` when not being edited and scrolled horizontally
  while being edited.
- A field error shows on the next line in `danger`, indented with the
  value: `regex: unclosed group at 7`, `$3: the pattern has 2 groups`.
  The row gets `✗` and the run stops there (§3.2).
- **Changes apply live** (each keystroke re-runs the recipe, §3.1).
  `Enter` finishes editing (back to the row); `Esc` reverts the field
  being edited to the value it had when editing began, then finishes. A
  whole editing session of one field is one undo step (§3.3).

### 2.3 Input

The built-in editor in Transmuter's plain mode (`editor.md`): no HTTP
parsing, non-UTF-8 as `\xNN`, soft wrap on, no line numbers, editable,
bracketed paste. It holds the scratch input; nothing in it is linked to
the message it came from (§9).

### 2.4 Output

The built-in editor, **read-only**, plain mode. Two views, chips in the
top border (`Text │ Hex`, the shown one in the `selection` style, a click
switches):

- **Text**: the output decoded as UTF-8. Invalid bytes are shown as
  `\xNN` in the `escape` style (hexe's editor rule, 1:1 byte↔glyph), not
  as U+FFFD: it is the readable "lossy" view without hiding which byte
  was wrong. Copy follows the clipboard rules (E2: a non-UTF-8 copy warns
  `Copied · non-UTF-8 bytes became U+FFFD`).
- **Hex**: the editor's read-only hex view (offset, hex, ASCII), the same
  dump Transmuter shows.

Typing into Output toasts `Output is read-only · edit Input`.

---

## 3. Behaviour

### 3.1 Running

The recipe runs on the input after every change: input edit, operation
added, removed, moved, switched, or an argument edited. Enabled operations
run in order; off ones are skipped. There is no "Bake" button.

Off the UI thread exactly as Transmuter §3: a run whose input is at most
16 KiB runs inline (same frame as the keystroke) with a 1 MiB budget for
any intermediate output; a run over that budget, or a larger input, is
debounced 120 ms and runs on the engine's blocking pool; one run in
flight, newer changes wait, a stale reply is dropped. While waiting the
Output keeps its old bytes and the title says `working…` (`Working on
10.0 MiB` centred when Output is empty).

### 3.2 Output states

| State | Output title | Body |
|---|---|---|
| ran | `Output · 35 B` | the bytes |
| no operations | `Output · no operations · 61 B` | the input, unchanged |
| every operation off | `Output · all off · 61 B` | the input, unchanged |
| running | `Output · working…` | old bytes, or `Working on 10.0 MiB` |
| failed | `Output · ✗ operation 2` | failure state (§10) |
| empty input | `Output` | empty state (§10) |

Passing the input through when nothing runs keeps the pane meaningful and
shows that an off switch really is off.

### 3.3 Undo

- **Recipe undo** (`Ctrl+Z` / `Ctrl+Y` from Operations or Recipe; the
  editors keep their own text undo): every structural change, every
  switch, and each field-editing session is one step. New, Open and
  Import replace the recipe as one step, so they need no "discard
  changes?" dialog. 100 steps, session only.
- **Input undo** is the editor's. Replacing the input from outside (Send
  to Cauldron, Open in Cauldron, Use output as input) is one editor edit,
  so `Ctrl+Z` in Input brings the old text back (Transmuter §8.2.1). An
  empty input gets no step.

### 3.4 Recipe lifecycle

- **New** (`Ctrl+N`): an empty `Untitled` recipe (undoable). On an
  already empty untitled recipe: `Recipe is already empty`.
- **Open…** (`Ctrl+O`): the library picker (§3.6). Choosing a recipe
  replaces the current one (undoable).
- **Save** (`Ctrl+S`):
  - opened from the library: writes back to that file. If the file
    changed on disk since it was opened, ask first (§3.7);
  - untitled, imported, or the file was removed: opens **Save as…**;
  - empty recipe: `Nothing to save · add an operation first`.
- **Save as…**: dialog with the name (§3.7); writes a new library file.
- **Import…**: path prompt; validates; replaces the current recipe
  (undoable). The imported recipe is not in the library until saved, so
  it shows `•`.
- **Export…**: path prompt; writes the recipe JSON anywhere.
- **`•` (unsaved)** means: the recipe differs from its library file, or
  it has no library file. A clicked name opens Save as….

### 3.5 Library

- Folder: `recipes/` in hexe's config directory, the one that holds
  `config.toml` (`~/.config/hexe/recipes/` on Linux, the platform config
  dir elsewhere). Shown in copy as `{cauldron.dir}`.
- Loaded off the UI thread at startup, again whenever the Open picker or
  the *Apply saved recipe* submenu opens, after every Save, and on
  `Reload recipe library`. Reads only `*.toml` directly in the folder
  (no subfolders, no hidden files, no symlinks), at most 500 files of at
  most 1 MiB each.
- Listed by name (case-insensitive), then file name. Two recipes with the
  same name both show, with the file name in `text_muted` beside them.
- A file that does not validate is listed (picker only) as disabled with
  its reason (§3.6); it never appears in the Apply submenu.

### 3.6 Open recipe picker

```
┏ Open recipe ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┓
┃ › jw                                                     ┃
┃                                                          ┃
┃▸ jwt-payload        3 operations   today 14:02           ┃
┃  jwt-header         2 operations   2026-11-01            ┃
┃  ! old.json         unknown operation "xor"              ┃
┃                                                          ┃
┃ ~/.config/hexe/recipes · 3 recipes, 1 unreadable         ┃
┃ Enter opens · Esc closes                                 ┃
┗━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┛
```

- The project picker's pattern and anchor (`projects.md` §4): filter
  field, list, a muted footer with the folder (cut from the left) and
  counts, the key line.
- Rows: name, operation count, modified time (`today 14:02`, else the
  date). An unreadable file: `!` (`warn`), the file name, the reason in
  `text_muted`, disabled; `Enter` on it toasts the reason in full.
- Mouse: click selects, release on the same row opens, wheel scrolls,
  click outside closes.
- Empty library: headline `No saved recipes yet`, lines `Save one with
  {cauldron.save}` / `Recipes live in {cauldron.dir}`.

### 3.7 Dialogs

All follow `shell.md` §8 (verb buttons, affirmative first, Cancel last;
destructive ones default to Cancel) and the path-field rules of the
Findings export review (`findings.md` §16 #19–20: paths resolved to
absolute without I/O, `~name/` refused, shown with `~/`, cut from the
left; symlinks refused for writing).

| Dialog | Title | Fields and copy | Buttons |
|---|---|---|---|
| Save as | `Save recipe as` | `Name` prefilled with the name (selected); help `Saved to {cauldron.dir}/jwt-payload.json` (live file name); keys `Enter saves · Esc cancels`. Errors in place of the help: `Name is empty`, `Name is over 80 characters`, `Name has control characters` | `[ Save ]` `[ Cancel ]` |
| Name taken | `Replace "jwt-payload"?` | `jwt-payload.json in the library will be overwritten` · `Y replaces it · Esc keeps it` | `[ Replace ]` `[ Cancel ]` (Cancel default) |
| Changed on disk | `Replace jwt-payload.json?` | `It changed on disk after you opened it` · `Ctrl+S or Y replaces it · Esc keeps it` | `[ Replace ]` `[ Cancel ]` (Cancel default) |
| Import | `Import recipe` | `File`, placeholder `~/recipe.json`; help `A hexe recipe (JSON, version 1) · ~ is your home`; keys `Enter imports · Esc cancels`; while working `Working…` | (prompt, no buttons) |
| Export | `Export recipe` | `File` prefilled `~/jwt-payload.json` (selected); help `Writes recipe JSON any hexe can import`; existing file asks `Replace jwt-payload.json?` (destructive) | (prompt) |

File names come from the name: lower-case ASCII letters, digits and `-`
(everything else becomes `-`, runs collapse, ends trimmed, at most 64),
`recipe` when nothing is left, `-2`, `-3`, … only through Save as
(collisions on Save as ask, they do not renumber silently).

Import refusals stay in the prompt's help line in `danger` (the user can
fix the path or the file and press `Enter` again):

| Cause | Help line |
|---|---|
| no file | `Not imported · no such file ~/x.json` |
| too big | `Not imported · file is over 1 MiB` |
| not JSON | `Not imported · not JSON (line 3, column 7)` |
| CyberChef format | `Not imported · looks like a CyberChef recipe (not supported yet)` |
| no `version` | `Not imported · not a hexe recipe (no "version")` |
| bad `version` | `Not imported · "version" must be a whole number` |
| newer | `Not imported · version 2 is newer than this hexe reads (1)` |
| no name | `Not imported · "name" is missing or empty` |
| unknown op | `Not imported · operation 3: unknown operation "xor"` |
| bad argument | `Not imported · operation 2 (Find & replace): unknown argument "flags"` |
| invalid argument | `Not imported · operation 2 (Find & replace): regex: unclosed group at 7` |
| too many | `Not imported · 120 operations (at most 100)` |

Only the first problem is shown, plus `· and 2 more` when there are more
(the wrapped line may cover the key line, as in Findings). The newer
version check runs before anything else in the file is looked at, so a
newer file never reports its new operations as "unknown".

---

## 4. Focus and region navigation

- Exactly one focused pane (thick border, `▸`, accent title). The recipe
  bar never takes focus.
- `Tab` / `Shift+Tab`: Operations → Recipe → Input → Output → Operations.
  In deck mode the slot switches to show the focused pane.
- Shortcuts between regions, all in non-typing places:
  - Recipe: `a` or `/` jumps to the Operations search ("add").
  - Operations: `Esc` with an empty query returns to Recipe; `Enter` on
    an operation that needs arguments moves to its first field.
  - Recipe, editing arguments: `Enter` / `Esc` return to the row.
- Switching away from Cauldron and back restores the focused pane, the
  selected row, the expanded rows and the scroll offsets
  (`interaction.md` §7).
- Focus chains (add to `keymap::KNOWN_CHAINS`):

| Where | Chain (outermost first) | Text entry |
|---|---|---|
| Operations | `global > cauldron > catalog` | yes, like `[palette]` |
| Recipe | `global > cauldron > recipe > list` | no |
| Recipe, editing arguments | `global > cauldron > recipe_args` | yes, like `[palette]` |
| Input, Output | `global > cauldron > editor` | yes |
| Transform preview, Find & replace | `global > transform_preview` (overlay, traps keys) | fields only |

---

## 5. Mouse

Everything below also has a key, a palette row, or both (§7, §12).

| Where | Gesture | Result |
|---|---|---|
| recipe bar | press on a button | runs it (non-destructive, on press) |
| recipe bar | press on the name | Save as… |
| Operations | click a row | selects it |
| Operations | double click a row | adds it (as `Enter`) |
| Operations | drag a row into Recipe | adds it at the drop line |
| Recipe | click a row | selects it (no expansion) |
| Recipe | click the title, or double click the row | expands or collapses the arguments |
| Recipe | click `[x]` | switches the operation on or off |
| Recipe | press and release on `✕` | removes the operation (on release; drag off to cancel) |
| Recipe | drag `≡` up or down | moves the operation; an `accent` line `────` shows where it lands; the list scrolls at the edges (E6 autoscroll); `Esc` while dragging cancels |
| arguments | click a text field | places the caret there and starts editing |
| arguments | click a checkbox or its label | toggles it |
| arguments | click `‹` / `›` | previous / next choice |
| Output | click `Text` / `Hex` | switches the view |
| Input, Output | drag, double, triple click | E6 selection (byte-exact) |
| any pane | right click | the pane's menu (§12.2) |
| any pane | wheel | scrolls the hovered pane (focus unchanged) |
| deck title | click | shows and focuses that pane (decks as built) |

Hover (E5): bar buttons, chips, catalog and recipe rows, `≡`, `[x]`, `✕`,
`‹ ›` are hover targets; fields and editors are not.

---

## 6. Keys

### 6.1 Constraints

- **No `Alt` in any default** (the user is removing Alt from every
  default binding; terminals take it).
- No kitty-only chord as a default; nothing whose legacy collapse lands
  somewhere consequential (`interaction.md` §3).
- Bare keys only where nothing is being typed (Recipe list).
- Checked against `crates/hexe-tui/assets/keymap.default.toml` (at
  `1ea8ddc9`).

### 6.2 Proposed defaults

```toml
[global]
# Transform selection (docs/ux/cauldron.md section 8): opens on the
# selection in any editor or Render view. ctrl+k is a single control byte
# every terminal delivers; f6 for VS Code's terminal, which takes ctrl+k as
# a chord prefix.
"cauldron.selection" = ["ctrl+k", "f6"]
"cauldron.show" = "f7"
# Menus, palette and the Transform selection overlay only:
"cauldron.send_to" = []
"cauldron.open_with" = []
"cauldron.selection.find_replace" = []
"cauldron.selection.apply_recipe" = []
# cauldron.selection.<op> for the eight encodings: palette only

[cauldron]
"cauldron.new" = "ctrl+n"
"cauldron.open" = "ctrl+o"
"cauldron.save" = "ctrl+s"
"cauldron.view_cycle" = "f8"
"cauldron.undo" = "ctrl+z"
"cauldron.redo" = ["ctrl+y", "ctrl+shift+z"]
"cauldron.save_as" = []
"cauldron.import" = []
"cauldron.export" = []

[catalog]
# Operations: typing filters (like [palette]).
"nav.up" = "up"
"nav.down" = "down"
"nav.page_up" = "pageup"
"nav.page_down" = "pagedown"
"cauldron.add_op" = "enter"

[recipe]
# Recipe rows (list > recipe > cauldron). Bare keys are safe: no text here.
"cauldron.edit_args" = "enter"
"cauldron.toggle_op" = "space"
"cauldron.remove_op" = "delete"
"cauldron.move_up" = ["shift+up", "shift+k"]
"cauldron.move_down" = ["shift+down", "shift+j"]
"cauldron.focus_catalog" = ["a", "/"]

[recipe_args]
"nav.up" = "up"
"nav.down" = "down"
"cauldron.args_done" = "enter"
"cauldron.args_cancel" = "esc"

[transform_preview]
"cauldron.view_cycle" = "f8"
```

Inside an argument form, `Space` (checkbox), `←` / `→` (choice; caret in
a text field) and caret keys are built into the form, like the editor's
caret keys, and are not rebindable.

### 6.3 Collision check

| Chord | Where | Finding |
|---|---|---|
| `Ctrl+K` | global | Unbound everywhere. The single-line field widget (`recast/input.rs`, Recast target bar and other prompts) handles `Ctrl+K` itself as kill-to-end before the keymap, as it does `Ctrl+W`/`Ctrl+U`; that stays, and Transform selection does not apply to those fields. VS Code's integrated terminal swallows `Ctrl+K` as a chord prefix (`terminal.integrated.allowChords`), hence `F6`. Zellij's defaults take nearly every Ctrl letter hexe uses; out of scope. |
| `F6` / `F7` | global | Unbound. Delivered by every terminal (macOS laptops: `fn`). The keymap tests that use `f8`, `f9`, `f11`, `f12` as "free" user keys stay valid: none of those is global here. |
| `Ctrl+N` / `Ctrl+S` | `[cauldron]` | Same meaning as in `[recast]`/`[ritual]`/`[findings]` (new, save); separate chains. Raw mode clears IXON, so `Ctrl+S` arrives. |
| `Ctrl+O` | `[cauldron]` | Unbound today. `app.project_open` has no default; if it ever gets `Ctrl+O`, Cauldron shadows it and help shows the `↳` line. |
| `F8` | `[cauldron]`, `[transform_preview]` | Unbound. Proposed as the Text/Hex key for every tool when Alt goes (Transmuter, Comparer and WebSockets use `Alt+T` today). |
| `Ctrl+Z` / `Ctrl+Y` | `[cauldron]` | `[editor]` is inner in Input/Output, so text undo wins there; Recipe and Operations get recipe undo (Settings does the same). `Ctrl+Shift+Z` collapses to `Ctrl+Z` without kitty: undo instead of redo, harmless. |
| `Enter`, `Space`, `Del` | `[recipe]` | `Del` removes without a dialog: it is undoable and the toast says how (`interaction.md` §3 rule 8 pattern). |
| `Shift+↑/↓`, `Shift+K/J` | `[recipe]` | `[list]` binds `k`/`j`/`g`/`G`, not `K`/`J`. `Shift+K/J` cover terminals that eat `Shift+↑/↓`. |
| `a`, `/` | `[recipe]` | `/` shadows `[list]` `nav.search` on purpose (the recipe has no filter). |
| `Esc` | `[catalog]`, `[recipe_args]` | Inner to global `nav.cancel`. |

Help (`?`) gets a note when `TERM_PROGRAM=vscode`: `VS Code's terminal
takes Ctrl+K · F6 opens Transform selection`.

---

## 7. Palette

Every capability is an Action (rule 3). Titles verb first, sentence case,
no ellipsis in the palette (`interaction.md` §2, §8 rule 5).

| id | Title | Category | Default |
|---|---|---|---|
| `cauldron.show` | Go to Cauldron | Navigation | `F7` |
| `cauldron.selection` | Transform selection | Cauldron | `Ctrl+K`, `F6` |
| `cauldron.selection.find_replace` | Find and replace in selection | Cauldron | |
| `cauldron.selection.apply_recipe` | Apply saved recipe to selection | Cauldron | |
| `cauldron.selection.<op>` ×8 | Base64-encode selection, Base64-decode selection, URL-encode selection, URL-decode selection, Hex-encode selection, Hex-decode selection, HTML-encode selection, HTML-decode selection | Cauldron | |
| `cauldron.send_to` | Send to Cauldron | Message | |
| `cauldron.open_with` | Open in Cauldron | Message | |
| `cauldron.new` | New recipe | Cauldron | `Ctrl+N` |
| `cauldron.open` | Open recipe from library | Cauldron | `Ctrl+O` |
| `cauldron.save` | Save recipe | Cauldron | `Ctrl+S` |
| `cauldron.save_as` | Save recipe as | Cauldron | |
| `cauldron.import` | Import recipe from file | Cauldron | |
| `cauldron.export` | Export recipe to file | Cauldron | |
| `cauldron.add.<op>` ×16 | Add operation: Base64 decode (one per operation) | Cauldron | |
| `cauldron.add_op` | Add selected operation | Cauldron | `Enter` in Operations |
| `cauldron.edit_args` | Edit operation arguments | Cauldron | `Enter` in Recipe |
| `cauldron.toggle_op` | Turn operation on or off | Cauldron | `Space` |
| `cauldron.remove_op` | Remove operation | Cauldron | `Del` |
| `cauldron.move_up` / `move_down` | Move operation up / down | Cauldron | `Shift+↑` / `Shift+↓` |
| `cauldron.duplicate_op` | Duplicate operation | Cauldron | |
| `cauldron.focus_catalog` | Add operation | Cauldron | `a` |
| `cauldron.undo` / `redo` | Undo recipe change / Redo recipe change | Cauldron | `Ctrl+Z` / `Ctrl+Y` |
| `cauldron.view_cycle` | Switch output text and hex | Cauldron | `F8` |
| `cauldron.view_text` / `view_hex` | Show output as text / hex | Cauldron | |
| `cauldron.copy_output` | Copy output | Cauldron | |
| `cauldron.use_output` | Use output as input | Cauldron | |
| `cauldron.clear_input` | Clear input | Cauldron | |
| `cauldron.reload_library` | Reload recipe library | Cauldron | |
| `cauldron.copy_dir` | Copy recipe folder path | Cauldron | |

- Run from another tool, the tool-local rows (`cauldron.add.*`,
  `cauldron.new`, …) act on Cauldron without switching and toast with the
  go-to key (`Added Base64 decode · F7 goes there`).
- The existing editor actions `editor.url_decode`, `editor.url_encode`,
  `editor.base64_decode`, `editor.base64_encode` (Convert selection) become
  aliases of the matching `cauldron.selection.<op>` ids, so user keymaps
  keep working; they now go through the preview (§8.3).

---

## 8. Transform selection (surface 2)

### 8.1 Where it works

| Context | Selection | Result |
|---|---|---|
| Recast request editor, Ritual template, Proxy Intercept (held message), Transmuter panels, Cauldron Input, Findings Markdown | bytes | **written back** after confirm |
| Proxy history Request/Response, Recast response, Logger, Ritual results, Oracle, WebSockets viewer, Findings evidence, Comparer items, Cauldron Output | bytes | **read-only**: copy |
| Render view (any host) | displayed text (`ch`) | read-only: copy |

The rule is the editor's own flag: a selection in an editor that is not
read-only is written back, anything else is copied. The rows above are
examples, not a list to maintain.

Single-line fields (filters, target bars, prompts) are out of scope;
`Ctrl+K` there keeps its field meaning.

### 8.2 Opening

- `Ctrl+K` / `F6`, palette `Transform selection`, or the editor menu row
  `Transform selection…` (which **replaces** the `Convert selection ▸`
  submenu at the same position; Render menus gain the row too, before
  Copy).
- With no selection: nothing opens; `Transform selection: nothing
  selected` (Info). The menu row is disabled with `nothing selected`. The
  status hint only shows with a selection (hint rule 6).
- Over 64 MiB: `Selection too large · at most 64 MiB` (Warn).
- It is a **menu** (the context-menu widget: keyboard, mouse, mnemonics,
  hover, `▴`/`▾` scroll cues come free), anchored at the selection when
  opened by key and at the pointer when opened from a pointer menu
  (`interaction.md` §8 rule 8). Title shows what it acts on.

```
┏ Transform selection · 25 B ━━━━┓
┃▸ Base64 encode…                ┃
┃  Base64 decode…                ┃
┃  URL encode…                   ┃
┃  URL decode…                   ┃
┃  Hex encode…                   ┃
┃  Hex decode…                   ┃
┃  HTML encode…                  ┃
┃  HTML decode…                  ┃
┃ ────────────────────────────── ┃
┃  Find & replace…               ┃
┃  Apply saved recipe          ▸ ┃
┃ ────────────────────────────── ┃
┃  Open in Cauldron              ┃
┗━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┛
```

- 15 rows: fits 80×24; at 60×16 it scrolls with the menu's `▴`/`▾`.
- Encoding rows use the defaults of the existing Convert actions: Base64
  standard with padding, URL key characters, lowercase hex, HTML key
  characters. Other variants are a recipe away (Open in Cauldron).
- Mnemonics per the menu rules: `b` moves between the Base64 rows, `u`
  URL, `h` Hex/HTML, `f` runs Find & replace…, `a` opens the submenu, `o`
  runs Open in Cauldron. Nothing here is destructive (every write waits
  for the preview).
- **No chain builder here**: one operation, or one saved recipe.

### 8.3 Preview (encodings and saved recipes)

```
┏ URL decode · 25 B → 17 B ━━━━━━━━━━━━━━━━━━━━━━━ Text │ Hex ━┓
┃ Selection                                                    ┃
┃ q%3Dhello%20world%26x%3D1                                    ┃
┃                                                              ┃
┃ Result                                                       ┃
┃ q=hello world&x=1                                            ┃
┃                                                              ┃
┃                                                              ┃
┃ Enter replaces the selection · Ctrl+Z undoes · Esc cancels   ┃
┃                                                              ┃
┃           [ Replace ]   [ Copy ]   [ Cancel ]                ┃
┗━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┛
```

- Title: `<operation> · <in> → <out>` (`Recipe jwt-payload · 61 B → 35 B`
  for a saved recipe, name cut at 20 cells).
- Two read-only areas (plain editor mode, wrap on): **Selection** (40 %)
  and **Result** (60 %); wheel scrolls the hovered one, `↑ ↓ PgUp PgDn`
  scroll Result. `Text │ Hex` chips switch both (`F8`). Below 18 inner
  rows Selection shrinks to one row.
- **Writable host**: buttons `[ Replace ]` (default) `[ Copy ]`
  `[ Cancel ]`; key line `Enter replaces the selection · Ctrl+Z undoes ·
  Esc cancels`. Not destructive (one editor undo step), so `Replace` is
  the default (`shell.md` §8).
- **Read-only host**: `Selection · read-only`; buttons `[ Copy ]`
  (default) `[ Cancel ]`; lines `This message is read-only · the result
  is copied` / `Enter copies · Esc cancels`.
- **No change** (result equals selection): Result says `Same as the
  selection`; Replace disabled; `Esc closes`.
- **Failure**: Result area shows `URL decode failed` (bold `danger`),
  the reason, `Try another operation or Open in Cauldron`; buttons
  `[ Cancel ]` only. For a recipe: `Operation 2 (Base64 decode) failed`.
  A recipe with everything off: `Recipe does nothing · every operation is
  off`.
- Large selections compute off the UI thread (§3.1 rules): Result shows
  `Working on 2.0 MiB…`, Replace/Copy disabled until done.
- `Tab`/`←`/`→` move between buttons, `Enter` activates, `Esc` cancels;
  buttons fire on release (dialog rule). Keys never reach the pane below.

### 8.4 Find and replace (Kate-style, same operation)

```
┏ Find and replace in selection · 39 B ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┓
┃ Find     session=([^;]+)                                             ┃
┃ Replace  session=$1-x                                                ┃
┃          [x] Regex  [x] Match case  [ ] Whole word  [x] Global       ┃
┃                                                                      ┃
┃ Selection · 2 matches                                                ┃
┃ session=abc123; theme=dark; session=zz9                              ┃
┃ Result                                                               ┃
┃ session=abc123-x; theme=dark; session=zz9-x                          ┃
┃                                                                      ┃
┃ Enter replaces 2 matches · Tab next field · Esc cancels              ┃
┃                                                                      ┃
┃           [ Replace ]   [ Copy ]   [ Cancel ]                        ┃
┗━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┛
```

- One dialog is both input and preview: matches are painted in `match`
  in the Selection area as you type; Result updates live.
- Tab order (trapped): Find → Replace → Regex → Match case → Whole word
  → Global → buttons. `Space` toggles the focused checkbox; a click on a
  box or its label toggles it. `Enter` from anywhere runs the default
  button.
- Count line: `Selection · 2 matches`, `Selection · no matches` (`warn`;
  Replace disabled), or the error under the field in `danger` (`Find:
  regex: unclosed group at 7`, `Replace: $3 but the pattern has 2
  groups`; Replace disabled).
- The last Find, Replace and options are remembered for the session.
- Width: up to 72, at least 56; at 60×16 the options wrap to two rows and
  the Selection area is one row.
- Semantics are the `find-replace` operation's (§14.4), so a recipe and
  this dialog never disagree.

### 8.5 Apply saved recipe ▸

- Submenu rows: recipe name, `3 operations` in the key column
  (`text_muted`). Sorted as the library (§3.5). Unreadable files are not
  listed.
- Empty library: the parent row is disabled with `no saved recipes`
  (running it toasts `Apply saved recipe: no saved recipes`). While the
  first scan runs: disabled `loading…`.
- Choosing one opens the preview (§8.3). The recipe is never changed.

### 8.6 Write-back rules

- Replace is **one editor edit** through the editor's normal edit path
  (as paste): the host's usual consequences apply (Recast marks unsent
  edits, Intercept marks the held message edited `•`, Ritual insertion
  points follow the editor's paste rules, Transmuter recomputes below).
  The new bytes stay selected, so a second quick action chains.
- **Stale guard**: if the editor's buffer revision changed while the
  overlay was open (an engine reply landed, a Transmuter panel was
  recomputed), nothing is written: `Selection changed · nothing replaced`
  (Warn). If the host is gone (the held message was forwarded by a
  timeout): `The message is gone · nothing replaced`.
- Copy uses the clipboard rules and toasts (E2).

### 8.7 Into Cauldron

- **Open in Cauldron** (overlay row, palette): the selection replaces
  Cauldron's input (one undo step), **switches to Cauldron** and focuses
  Input. The user chose "open"; the overlay already took them out of the
  message. Toast only when something was replaced: `Input replaced ·
  Ctrl+Z undoes` (focus is already in Input).
- **Send to Cauldron** (editor and Render menus, next to Send to
  Transmuter; palette): the same hand-off **without switching**, like
  every other send (Transmuter §8.1.5): `Sent 25 B to Cauldron · F7 goes
  there`. From Cauldron's own Output: `Sent 5 B to the input`.
- Neither changes the current recipe. The recipe then runs on the new
  input as Cauldron always does (§3.1); that output is Cauldron's own
  view and nothing flows back to the source message (§9).

---

## 9. Rule 9 (send-to-tool never auto-sends)

- Nothing in Cauldron touches the network. The hand-off to Cauldron is a
  **copy** into a scratch buffer; Cauldron keeps no link to the message
  it came from and never writes back to it.
- The only path from a transform back into a message is surface 2, and
  it always stops at a preview the user confirms (`Replace`), is one undo
  step, and is guarded against a changed buffer. Running the recipe live
  on Cauldron's own input is the tool's display, not an "apply" to
  anything the user did not put there.
- Send to Cauldron does not switch tools; Open in Cauldron does, because
  that is what the user asked for. Neither one sends a request, starts a
  Ritual attack, or changes the recipe.
- Later (Ritual payload processing with recipes, §15 N+): a recipe may be
  *chosen* as a processing rule; choosing it never starts an attack.

---

## 10. Empty and state text

Centred over the pane (headline bold `text`, lines `text_muted`, keys in
`key`; `shell.md` §6 rules):

| Pane, state | Headline | Lines |
|---|---|---|
| Operations, no match | No operations match "xor" | Backspace edits the search / {app.palette} searches every action |
| Recipe, empty | No operations yet | Pick one in Operations and press Enter / {cauldron.open} opens a saved one |
| Input, empty | No input yet | Type or paste text here / Or {cauldron.selection} › Open in Cauldron on any selection |
| Output, input empty | No output yet | Appears as you type in Input |
| Output, failed | Operation 2 failed (`danger`) | the reason (`Hex decode: invalid hex digit 0x67 at byte 2`) / Fix its arguments, turn it off or remove it |
| Output, failed on size | Operation 2 failed (`danger`) | `Hex encode: output exceeds 64 MiB` / Remove an operation or shorten the input (Transmuter F1/F2 wording) |
| Output, working, empty | Working on 10.0 MiB | |
| Output, empty result | Empty result | The recipe produced no bytes |
| Open picker, empty library | No saved recipes yet | Save one with {cauldron.save} / Recipes live in {cauldron.dir} |
| Open picker, no match | No recipes match "jw" | Backspace edits the search |

Failure reasons from operations (`OpError` display, prefixed by the
operation title): `invalid base64: …`, `invalid hex digit 0x67 at byte 2`,
`odd number of hex digits`, `invalid percent-escape at byte 4` (strict
URL), `invalid JSON at byte 17: expected ':'`, `JSON nested deeper than
256`, `output exceeds 64 MiB`.

---

## 11. Toasts

All ≤ 44 cells with the longest key label (`shell.md` §5). To stay in
budget, sizes go first (`Base64 encode · Ctrl+Z undoes`), then a recipe
or operation name is cut with `…`; the key and the verb never go.

| When | Toast | Level |
|---|---|---|
| saved | `Saved jwt-payload` | Success |
| save failed | `Not saved · {reason}` (e.g. `recipes folder is not writable`) | Error |
| save, empty recipe | `Nothing to save · add an operation first` | Info |
| opened (previous non-empty) | `Opened jwt-payload · Ctrl+Z goes back` | Info |
| new (previous non-empty) | `New recipe · Ctrl+Z goes back` | Info |
| new on an empty untitled recipe | `Recipe is already empty` | Info |
| imported | `Imported jwt-payload · 3 operations` | Success |
| exported | `Exported jwt-payload · ~/jwt-payload.json` (path cut from the left) | Success |
| removed operation | `Removed Find & replace · Ctrl+Z restores it` | Info |
| Enter on an operation without arguments | `Base64 decode has no arguments` | Info |
| move past an end | `Already first` / `Already last` | Info |
| typing in Output | `Output is read-only · edit Input` | Info |
| use output as input | `Output is the input now · Ctrl+Z undoes` | Info |
| library reloaded | `Recipe library: 4 recipes · 1 unreadable` | Info |
| library folder missing | `No recipes folder yet · Save creates it` | Info |
| added from another tool | `Added Base64 decode · F7 goes there` | Info |
| Send to Cauldron | `Sent 25 B to Cauldron · F7 goes there` | Info |
| Send from Cauldron's Output | `Sent 5 B to the input` | Info |
| Open in Cauldron replaced input | `Input replaced · Ctrl+Z undoes` | Info |
| transform replaced | `URL decode · 25 B → 17 B · Ctrl+Z undoes`; recipes `Applied jwt-payload · Ctrl+Z undoes` (name cut) | Success |
| transform copied | E2 table, `<what>` = `result` | per E2 |
| nothing selected | `Transform selection: nothing selected` | Info |
| too large | `Selection too large · at most 64 MiB` | Warn |
| stale | `Selection changed · nothing replaced` | Warn |
| host gone | `The message is gone · nothing replaced` | Warn |

---

## 12. Status bar and menus

### 12.1 Hints (`shell.md` §4 table rows to add)

| Tool › pane, state | Hints, highest priority first |
|---|---|
| Cauldron › Operations | `Enter add` · `^S save` · `^O open`; with a query `Esc clear` first |
| Cauldron › Recipe, row selected | `Enter edit` (only with arguments) · `Space on/off` · `Del remove` · `Sh-Up move` · `^Z undo` (only with something to undo) |
| Cauldron › Recipe, empty | `a add` · `^O open` |
| Cauldron › Recipe, editing arguments | `Enter done` · `Esc revert` |
| Cauldron › Input | `^K transform` (selection only) · `^S save` · `^O open` |
| Cauldron › Output | `F8 hex` (`F8 text` in hex) · `^K transform` (selection only) |
| any editor or Render view with a selection | add `^K transform` right after the expand hint |
| Transform selection open | `Enter run` · `Esc close` |
| preview, Find & replace, Open picker, dialogs | none (they print their own keys; picker `Enter open · Esc close`) |

Left segment: `Cauldron › Operations` / `Recipe` / `Input` / `Output`.

### 12.2 Context menus

Order per `interaction.md` §8 (host verbs, sends, clipboard, view):

- **Operations row**: Add to recipe (`Enter`), Add at the end · Clear
  search (`clear search` disabled when empty).
- **Recipe row**: Edit arguments (`Enter`; disabled `no arguments`),
  Turn off / Turn on (`Space`), Move up, Move down (`already first` /
  `already last`), Duplicate operation, Remove (`Del`) · Undo recipe
  change, Redo recipe change (`nothing to undo`/`nothing to redo`) · New
  recipe, Open recipe…, Save recipe, Save recipe as…, Import recipe…,
  Export recipe… (Save/Export disabled `empty recipe`).
- **Recipe, empty area**: Add operation (focuses the search) · the recipe
  file group.
- **Input**: the editor menu (with `Transform selection…` in place of
  Convert selection) · Clear input (`empty`).
- **Output**: Copy (`nothing selected`), Copy output (`empty output` /
  `the recipe failed`), Use output as input (same reasons), Send to
  Transmuter, Send to Comparer, Send to Cauldron (labelled `Send to the
  input`) · Transform selection… · View ▸ (Text, Hex, ticked) · Line
  wrap.
- **Every message editor and Render view**: `Transform selection…`
  replaces `Convert selection ▸`; `Send to Cauldron` after `Send to
  Transmuter`.

---

## 13. Theme

No new tokens. Recipe and overlay states use `text`, `text_muted`,
`text_disabled`, `key` (`[x]`), `border`/`border_focus` (grip), `accent`
(drop line, matched characters), `danger` (`✗`, failure, `✕` hover),
`warn` (`•`, `!`), `match` (Find & replace hits), `escape` (`\xNN`),
`selection` (rows, active chip), `surface` (field band). Every state also
has a glyph, so c16 and no-colour need nothing extra; the drop line is
bold there.

---

## 14. Engine and design note

### 14.1 Where it lives

- `hexe-core::ops`: the shared operation engine. `Operation` trait,
  `OpError`, `ArgsError`, the registry, one module per operation
  (`ops/find_replace.rs`, `ops/base64_encode.rs`, …), and the JSON
  reformatter `ops/json_fmt.rs`. No TUI types (rule 1).
- `hexe-core::recipe`: `Recipe`, the JSON file format, validation, the
  runner, the library (scan, save, import, export).
- TUI: `crates/hexe-tui/src/tools/cauldron/` (the tool) and
  `crates/hexe-tui/src/transform_selection.rs` (surface 2: overlay,
  previews, Find & replace dialog), both over core only via `Command` /
  `EngineEvent` for anything async or on disk.

### 14.2 Trait and registry

```rust
/// One bytes → bytes operation with its arguments already validated.
pub trait Operation: Send + Sync + std::fmt::Debug {
    /// Registry id, e.g. "base64-decode".
    fn id(&self) -> &'static str;
    /// Applies the operation. Never panics on any input.
    fn apply(&self, input: &[u8]) -> Result<Vec<u8>, OpError>;
}

/// A registry entry: metadata plus a constructor from JSON arguments.
pub struct OpSpec {
    pub id: &'static str,
    pub title: &'static str,
    pub group: OpGroup,                 // Text, Encoding, Formats, Hashing
    pub keywords: &'static [&'static str],
    pub args: &'static [ArgSpec],       // drives the generic argument form
    pub build: fn(&serde_json::Value) -> Result<Box<dyn Operation>, ArgsError>,
}
pub static REGISTRY: &[OpSpec] = &[find_replace::SPEC, base64_encode::SPEC, /* … */];
pub fn lookup(id: &str) -> Option<&'static OpSpec>;
```

- Each operation module has a `#[serde(deny_unknown_fields, default)]`
  args struct (its config), `SPEC`, and `impl Operation`. Adding an
  operation is one module plus one `REGISTRY` line.
- `build` does all validation (regex compile, group references, caps),
  so a built operation fails only on its input, never on its arguments.
- `ArgSpec { key, label, kind: Text { max } | Bool | Choice(&[(value,
  label)]), }` is what the TUI renders; the form is generic, no per-op UI
  code. `summary(&Value) -> String` for the collapsed row.
- The runner enforces the output cap after each operation; operations
  that can grow output (Find & replace, HTML encode every character)
  check it while building and fail with `OutputTooLarge` before
  allocating past it.

### 14.3 Reuse of the Transmuter engine

Overlapping operations are thin adapters over Transmuter's `Transform`
(`hexe_core::decoder`, being renamed to `transmuter`): the adapter maps
its args to one `Transform` value and calls `Transform::apply`; the codec
code stays in one place, and `DecodeError` converts into
`OpError::Decode`.

| Cauldron id | Arguments | Implementation |
|---|---|---|
| `base64-encode` | `alphabet` (`standard`/`url_safe`), `padding` | `Transform::Base64Encode { variant }` (2×2 → the 4 variants) |
| `base64-decode` | | `Transform::Base64Decode` |
| `base32-encode` / `base32-decode` | | `Transform::Base32Encode` / `Base32Decode` (RFC 4648 §6, hand-rolled; encode pads with `=`, decode takes either case and optional padding; split every 5 input bytes) |
| `url-encode` | `mode` (`key_chars`/`non_unreserved`/`all_chars`, default `key_chars`) | `Transform::UrlEncode { mode }` |
| `url-decode` | `form`, `strict` | `Transform::UrlDecode { strict, form }` |
| `hex-encode` / `hex-decode` | | `Transform::HexEncode` / `HexDecode` |
| `html-encode` | `mode` (`key_chars`/`non_ascii`/`all_chars`) | `Transform::HtmlEncode { mode }` |
| `html-decode` | | `Transform::HtmlDecode` |
| `md5` / `sha1` / `sha256` | | `Transform::Md5` / `Sha1` / `Sha256` |
| `find-replace` | §14.4 | **new** (`regex::bytes`, already a core dependency) |
| `json-beautify` | `indent` (`2`/`4`/`tab`) | **new** (`json_fmt`) |
| `json-minify` | | **new** (`json_fmt`) |
| `upper-case` / `lower-case` | `ascii_only` | **new** |

Not mapped in v1 (Transmuter-only): Unicode escape/unescape, hex dump,
gzip/deflate, SHA-512, smart decode, JWT. XOR and gzip/deflate come later
(N+); SHA-512 is one adapter if wanted. Cauldron ids are their own
namespace (kebab-case like `Transform::id`, but arguments are separate
fields, so `url-encode` with its default `key_chars` is not
`Transform::id() == "url-encode"`, which means non-unreserved; the
mapping table above is the only bridge).

### 14.4 New operations

- **Find & replace** (`find`, `replace`, `regex` = false, `case_sensitive`
  = true, `whole_word` = false, `global` = true):
  - one engine for both modes: plaintext is `regex::escape(find)`, so
    case and whole-word behave identically; `regex::bytes::Regex`, Unicode
    on (matches UTF-8 text; invalid bytes reachable with `(?-u:\xFF)`);
    `RegexBuilder::size_limit` 1 MiB, pattern at most 4 KiB, linear time
    (no backtracking, no look-around: the crate's error says so);
  - whole word wraps `\b(?:…)\b`; case-insensitive sets the builder flag;
    `global = false` replaces the first match only; empty matches follow
    `replace_all` semantics;
  - **plaintext means literal in both fields**. In regex mode Replace
    understands `$0`–`$n` (digits only: `$1a` is group 1 then `a`, unlike
    the crate's `$name` rule), `${n}` / `${name}`, `$$`, and `\n \r \t \0
    \\ \xNN`. A reference to a group the pattern does not have is an
    argument error at build time;
  - empty `find`: passes the input through and marks the row `!` (`Find
    is empty`), so adding the operation never flashes a failure.
- **JSON beautify / minify**: a hand-rolled, byte-level, whitespace-only
  reformatter. It validates strict RFC 8259 and re-emits every string and
  number **verbatim**, so key order, duplicate keys, escapes, big
  integers and `1.0` survive (a `serde_json::Value` round trip would
  lose them). Depth cap 256; a leading UTF-8 BOM is skipped; empty `{}` /
  `[]` stay compact; no trailing newline. Errors carry the byte offset
  and what was expected.
- **Upper / lower case**: valid UTF-8 runs are case-mapped with Rust's
  full Unicode mapping (lengths may change: `ß` → `SS`); invalid bytes
  pass through unchanged. `ascii_only` maps only `A–Z`/`a–z`, which
  testers need because Unicode mapping is itself a filter-bypass vector
  (`ſ` → `S`, `K` (Kelvin) → `k`).

### 14.5 Recipe format (version 1)

```json
{
  "version": 1,
  "name": "jwt-payload",
  "operations": [
    {
      "op": "find-replace",
      "args": { "find": "^[^.]*\\.([^.]*)\\..*$", "replace": "$1", "regex": true },
      "enabled": true
    },
    { "op": "base64-decode", "args": {}, "enabled": true },
    { "op": "json-beautify", "args": { "indent": "2" }, "enabled": true }
  ]
}
```

- Required: `version`, `name` (1–80 characters, no control characters),
  `operations` (0–100 entries; an empty recipe can be exported). Optional:
  `description` (string, ≤ 1 KiB; shown in the Open picker's footer when
  selected). `args` defaults to `{}` (every argument has a default),
  `enabled` to `true`. Unknown keys are refused at every level.
- Written pretty (2 spaces), keys in this order, trailing newline,
  atomically (temp file + rename), mode 0600 (Find/Replace strings may
  hold tokens), the library folder created 0700 on first save; writing
  through a symlink is refused.
- Validation order (first failure wins, collected up to 5 for "and N
  more"): size ≤ 1 MiB → JSON syntax → CyberChef shape (a top-level array
  of `{op, args}`) → `version` present and integer → `version` ≤ 1 →
  schema → each `op` known → each `build`. All errors are typed
  (`RecipeError`) with the operation position and title.
- Caps also bound text fields: `find`/`replace` ≤ 64 KiB each.

### 14.6 Engine messages and threading

- `Command::Cauldron(…)`: `Run { id, recipe, input }`, `ScanLibrary`,
  `Save { recipe, target }`, `Import { path }`, `Export { recipe, path,
  replace }`; replies as `EngineEvent::Cauldron(…)` tagged with the
  request id. Disk I/O only on the engine (rule 5); inline runs (§3.1)
  call the pure runner directly.
- Surface 2 previews use the same `Run` for large selections; a single
  operation is a one-entry recipe.

### 14.7 Persistence

The current recipe (including unsaved edits) and the output view are kept
in the project, like Recast tabs, so a restart does not lose a recipe in
progress. The scratch input is **not** persisted (Transmuter persists
nothing either, and it is often pasted traffic); see open question 4.

### 14.8 Tool position

`ToolId::Cauldron` goes **right after Transmuter**: they are siblings and
the user will look for them together. This shifts every later tool's
number by one; with the Alt removal the `Alt+N` tool numbers go anyway,
so it is no extra keymap break if both land together (open question 1).
Width: 15 tools need about 145 columns for the full tab bar; below that
the overflow window applies (`shell.md` §2).

---

## 15. Proposed checklist items

(For `PROJECT_CHECKLIST.md`, new phase **N — Cauldron (P1)**; not added
there by this spec.)

- **N1** — Operation engine (`hexe-core::ops`): `Operation` trait,
  `OpError`/`ArgsError`, registry with `ArgSpec`, 16 v1 operations (10
  Transmuter adapters, Find & replace, JSON beautify/minify, upper/lower
  case), output cap. `depends: G2`. *(no UI; no ux gate)*
- **N2** — Recipes and library (`hexe-core::recipe`): format v1,
  validation with typed errors, runner, library scan/save/save-as/
  import/export over `Command`/`EngineEvent`, atomic 0600 writes, symlink
  refusal, current recipe in the project file. `depends: N1, V0`.
- **N3** — Cauldron tool (TUI): `ToolId::Cauldron`, layouts (80×24,
  decks below 80, three columns from 140), Operations search and add,
  Recipe rows (switch, remove, reorder by key and drag, inline argument
  forms, recipe undo), live Input → Output with off-thread runs,
  Text/Hex, recipe bar, Open picker, Save as/Import/Export dialogs,
  empty/error states, hints, menus, palette, keymap contexts and
  `KNOWN_CHAINS`, Send to / Open in Cauldron. `depends: N2, A4, C3, E3,
  E6`.
- **N4** — Transform selection (surface 2): the overlay in every editor
  and Render view, eight encoding quick actions, preview dialog
  (writable, read-only, no change, failure, off-thread), Apply saved
  recipe ▸, Open in Cauldron, stale guard, `Convert selection ▸` replaced
  and its action ids aliased. `depends: N2, N3 (hand-off), E3, E6`.
- **N5** — Find and replace in selection (Kate-style dialog) over the
  `find-replace` operation: live match highlighting and count, field
  errors, session-remembered options. `depends: N4`.
- **N+** (later) — XOR and gzip/deflate operations (Transmuter's
  decompressors behind the 64 MiB cap); CyberChef recipe import;
  Transmuter "Open chain as recipe"; recipes as Ritual payload
  processing rules; "Apply back to source" from Cauldron (open question
  3).

---

## 16. Test plan

**Core (N1, N2)**
- Registry: ids unique, kebab-case, `lookup` round-trips; every `SPEC`
  builds from `{}`; every `ArgSpec` default matches the struct default.
- Adapters ≡ Transmuter: proptest that each mapped operation gives the
  same bytes (or error) as its `Transform` on arbitrary input.
- Every operation: golden vectors; never panics (proptest, arbitrary
  bytes and arbitrary arguments); output cap refused before allocating
  (`html-encode` every char on 10 MiB, `find-replace` growth).
- Find & replace table: plain vs regex, case, whole word, first vs
  global, `$0` `$1` `$10` `$1a` `${name}` `$$`, `\n`/`\xNN` in regex mode
  and literal in plain mode, empty pattern, empty matches, invalid UTF-8
  input, missing group refused at build, oversize pattern.
- JSON: key order, duplicate keys, `1.0`, `1e400`, big integers, `\u`
  escapes kept byte-exact; beautify∘minify = minify; minify idempotent;
  depth 257 refused; error offsets.
- Recipe validation: one test per row of §3.7's refusal table, including
  "newer version with unknown ops reports the version"; serde round trip;
  export → import equality; caps (1 MiB, 100 operations, 64 KiB strings).
- Library: hidden, non-JSON, subfolder and symlink entries skipped;
  500-file cap; unreadable files reported with reasons; atomic save
  (no partial file on a failed write); 0600/0700 modes; slugs (unicode,
  empty, reserved names).

**TUI (N3–N5)**
- Snapshots (truecolor plus c16 and no-colour for the recipe states):
  `cauldron_empty_80x24`, `cauldron_recipe_80x24` (§1.1),
  `cauldron_args_80x24`, `cauldron_failed_80x24`, `cauldron_hex_80x24`,
  `cauldron_decks_60x16` (Recipe+Output and Input with `→ 35 B`),
  `cauldron_200x60`, `cauldron_catalog_no_match_80x24`,
  `cauldron_open_picker_80x24` (with an unreadable file),
  `cauldron_save_as_80x24`, `cauldron_import_refused_60x16`;
  `transform_menu_80x24` (from Recast), `transform_menu_60x16` (scroll
  cues), `transform_preview_{writable,read_only,no_change,failed}_80x24`
  and `_60x16`, `find_replace_{matches,no_match,regex_error}_80x24`,
  `apply_recipe_submenu_empty_80x24`.
- Keyboard flows: `b64 Enter json Enter` builds two operations without
  leaving Operations; Find & replace added → focus on Find; `Shift+↑`,
  `Shift+K`; `Space`; `Del` then `Ctrl+Z`; `Esc` reverts a field; Tab
  order including deck switching.
- Mouse flows through a drawn frame's hit map: bar buttons, `[x]`, `✕`
  on release (and drag-off cancels), `≡` drag reorder with autoscroll,
  catalog → Recipe drag, double click add, chips, deck titles, argument
  checkboxes and `‹ ›`, right-click menus.
- Hand-off: Send to Cauldron from Recast keeps the tool, toasts the go-to
  key, `Ctrl+Z` in Input restores; Open in Cauldron switches and focuses
  Input; neither changes the recipe.
- Surface 2: Replace is one undo step; the new bytes stay selected; stale
  revision refuses; read-only hosts only copy; Render view uses displayed
  text; `Convert selection` ids still run (through the preview).
- Off-thread: 10 MiB input never blocks typing or drawing (engine test as
  Transmuter's); stale replies dropped; the inline budget re-queues.
- Keymap: no default uses Alt; no kitty-only default; new chains in
  `KNOWN_CHAINS`; startup conflict/shadow check clean; existing tests that
  treat `f8`/`f9` as free globally still pass; help lists `Transform
  selection  Ctrl+K  F6` in every editor chain; palette lists every
  `cauldron.*` with its live binding.
- Copy fits: every toast in §11 ≤ 44 cells with the longest labels;
  every empty state fits 80×24 inner widths.
- qa-tester: tmux at 80×24, 120×40, 200×60, 60×16 and 59×16; keyboard
  only, then mouse only; VS Code terminal (`F6`), a legacy terminal
  without kitty.

---

## 17. Open questions for the user

1. **Tool position and go-to key.** Right after Transmuter (renumbers
   later tools) or at the end (keeps numbers)? `Alt+1…9` are unbound
   by default since 2026-11-08 (`keymap-no-alt.md`), so nothing
   replaces them by default. `F7` for Go to Cauldron is proposed, but F-keys
   are a small pool; if tool switching gets a new scheme, `F7` can go.
2. **Lossy UTF-8.** The spec shows invalid bytes as `\xNN` (the editor's
   rule) instead of U+FFFD. Is that acceptable, or should Text be a true
   lossy view?
3. **Write-back from Cauldron.** v1 never writes back to the source
   message from the tool (only surface 2 does). Is an "Apply back to the
   source" button wanted later?
4. **Persist the scratch input** in the project (capped at 1 MiB), or
   keep it session-only like Transmuter?
5. **Strict unknown keys.** Recipes with unknown keys are refused (clear
   errors, nothing silently ignored). This means a recipe saved by a
   newer hexe that only *added* an argument is refused by an older one
   with `unknown argument`. Acceptable, or should unknown *arguments* be
   ignored with a warning?
6. **SHA-512** costs one adapter; include it in v1 even though it was not
   requested?
7. **Send to Cauldron vs Open in Cauldron.** Two actions (one switches,
   one does not) or only Open in Cauldron?
