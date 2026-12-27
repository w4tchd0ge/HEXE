# Transmuter › recipe view (TX-T8) and its selection entry points (TX-T9)

Owner: ux-engineer. Status: **built (2026-11-30); layout and drags redone by
TX-SHELF (2026-12-22).** Design note:
`docs/design/transmutations-engine.md` (§2 operation model, §4 format and
secrets, §5 executor and reports, §6 profiles, §9 TUI). Neighbours:
`transmuter.md` (the panels view, unchanged), `shell.md` (lens L5–L7, L12,
L19; classic §2.1, §4; shared §6–§9), `panels.md` (layout tree, gutters),
`interaction.md` (mouse, menus, dialogs), `editor.md` (`\xNN`, hex view),
`quick-cast.md`, `recast.md` C.5, `tour.md`.

**Keys rule (user decision 2026-11-18).** This spec names **action ids**
and chooses no chord. Mocks draw a live key as `□`; the real status line,
help and palette read it from the keymap (or show the palette route when
unbound). Suggested chords are on the provisional table,
`keybindings.md` §3.11 (row "Transmuter recipe view"). Not used anywhere
here: `ctrl+shift+l` (redraw) and `alt+l` (line numbers).

**Decisions taken here** (the design note's §11 q1 and §9 items):

1. **One tab, two views.** Transmuter gains a `recipe` view beside today's
   `panels` view; no new `ToolId`. The view is the Cauldron layout, built
   on the PL layout tree.
2. **Ids are `transmuter.recipe.*`**, not `cauldron.*`: Cauldron was never
   built, so nothing on disk or in a user keymap uses `cauldron.*`, and the
   palette groups every Transmuter action under one prefix.
3. **On screen a recipe has *steps*** (core errors already say `step N`);
   a step runs an *operation*. "Bake" is the verb for running the recipe
   (the word CyberChef users know; `run` stays the core word).

**What this supersedes in `cauldron.md`:** §1–§7 and §10–§13 (the tool,
layout, keys, palette, copy; its id table is renamed here, its chord table
is dropped by the keys rule), §8 (Transform selection: replaced by §9 here
and `recast.md` C.5), §14 (replaced by the design note). Kept and reused by
reference: §3.3 undo model, §3.5 library rules, §3.6 Open picker, §3.7
dialog rules and file-name slugging, read with TOML for JSON.

---

## 1. Layout [TX-SHELF, 2026-12-22]

Operations is a **page on the left bar** (as Recast's tabs and the Map's
hosts are), so the body is only what changes while you work: **Recipe**
beside **Input over Output**. Pane ids stay `catalog` (Operations),
`recipe`, `input`, `output`; Tab order Operations → Recipe → Input → Output.

The left bar shows the page from 100 columns. The form of the body follows
the **tool area** `A` (the terminal's width less the bar):

| Terminal, `A` | Form | Operations |
|---|---|---|
| ≥ 100 columns, page shown | **shelf**: Recipe `clamp(34, 46 %, 70)` │ Input over Output (38/62); under 80 body cells Recipe over Input over Output | the page (30 cells asked) |
| `A` ≥ 100, after `← Places` | the same form | picker (§2.3) |
| `A` 80–99 without the page | **two columns**: Recipe │ Input over Output | picker |
| `A` 60–79 without the page | **two deck slots**, stacked: `[Recipe │ Input]` (45 %) over `[Output]` | picker |
| below 60×16 | the shell's "Terminal too small" (`shell.md` §9) | |

The body's gutters drag and reset; the shelf and the two columns persist as
`[layout.transmuter.recipe_shelf]` and `[layout.transmuter.recipe_two]`.
(`recipe` and `recipe_two_ops` held the forms with Operations as a pane and
are no longer read.) No step, action or key depends on the bar: without the
page the picker and the row `+ add step…` offer the same.

### 1.1 120×40 (the page, a step being dragged in)

```
 ← Places                      │━ ▸ Recipe · 2 steps ━━━━━━━━━━━━━━│─ Input · 48 B ─────────
   Operations · 146            │ ≡ 1 [x] ✗ Base64 decode    error  │ eyJ1c2VyIjoiZGVtbyIsIn…
 › search                      │       ✗ invalid Base64 …          │
                               │ ──▸ URL decode lands as step 2 ── │
 Favourites                 12 │ ≡ 2 [x] · Hex decode     not run  │─ Output · … copy text hex
 ▸ URL decode                ★ │                                   │
   Base64 decode             ★ │                                   │
 …                             │                                   │
 ───────────────────────────── │                                   │
 URL decode                    │                                   │
 what it does, two rows        │                                   │
```

### 1.2 80×24 (no page)

```
━ ▸ Recipe · 2 steps ━━━━━━━━━━━━━━━━━━│─ Input · 48 B ─────────────────────────
 ≡ 1 [x] ✓ URL decode           46 B   │ eyJ1c2VyIjoi…
       → eyJ1c2VyIjoiZGVtbyIsInJvbGU…  │
 ≡ 2 [x] ✓ Base64 decode        34 B ✕ │─ Output · 34 B ───── copy  text  hex ──
       → {"user":"demo","role":"admin… │ {"user":"demo","role":"admin"}
 + add step…                           │
```

The cell snapshots (`shelf_*` in `tools/transmuter/recipe/snapshots/`) and
the captures (`transmuter__recipe*`) are the exact pictures.

- **Context line**: chip ` Transmuter `, views `panels  recipe`, the recipe
  name (`Untitled` in `text_muted`, ≤ 24 cells) and `•` when unsaved; right:
  state chips (`2 to fill in`, `auto-bake off`, `payload-safe` / `not for
  payloads · 2`), then `open` `save` `share`. **Give-way:** `share`, `open`,
  `save` → the payload chip → the description crumb; a name the user
  gave, `•`, `to fill in` and `auto-bake off` never drop. `Untitled` says
  nothing yet and gives way before the command chips.
- The description is the first recipe row (`text_muted`, one line) when the
  recipe has one; a click opens Details (§6).
- The expanded step's last line is the **focused field's help**.
- **Decks**: the top slot shows Recipe by default; while Input shows, its
  rule carries the result (`Input · 24 B → 17 B`, `→ ✗ step 4`).

---

## 2. Operations (`catalog`) [TX-SHELF]

### 2.1 The page

Bar entries `transmuter-back` (`← Places`) and `transmuter-operations`:
the title with the count (`Operations · 146`, `· 3 of 146` for a search),
the search row, the list, and from ten list rows on the highlighted
operation's title and help at the foot. A press on the title or the search
gives them the keys (`transmuter.recipe.add_op` does the same). The wheel
over the page scrolls the list (`ToolView::side_wheel`).

`← Places` (`transmuter.recipe.places`) puts the places back on the bar;
`transmuter.recipe.add_op`, or leaving and returning to the view, brings
Operations again. While a step is dragged the page is where it leaves the
recipe: `✕ drop here to take it out`, and over the page the list steps aside
for `✕ Drop the step here / to take it out`.

### 2.2 Favourites

The list starts with **Favourites** (a heading with their count), in the
order of `[transmutations] favourites`, then every group; a favourite stays
in its group too. A favourite carries `★` at the right end of its row, the
highlighted row offers `☆` (`*` / `o` in plain glyphs). A click on it,
`transmuter.recipe.favourite` (the highlighted operation, or the selected
step's) or the row's menu toggles; the toast says which (`URL decode is a
favourite`). The list is saved to `config.toml` through the settings queue
(comments kept); in the tutorial, the Settings preview, the example project
and without a config folder it holds for the session (`· this session`).
Unknown ids are skipped, one named twice counts once, `[]` lists none. A
search is one ranked list without the section.

### 2.3 The picker

Where the bar does not show the page, `transmuter.recipe.add_op` (or
`+ add step…`) opens the same list as an overlay anchored over the Recipe
column at full body height (`┏ Add operation · 146 ┓`, modal, the shell's
overlay rules: it owns focus, the rest draws unfocused). It lies over the
recipe, so nothing is dragged out of it. A terminal that gets wider hands
the keys from the picker to the page.

```
┏━ Add operation · 5 of 96 ━━━━━━━━━━━━━━━━━━┓
┃ › sha                                      ┃
┃▸ SHA-2                          Hashing ☆  ┃
┃  SHA-3                          Hashing    ┃
┃  HMAC              key           Crypto    ┃
┃  Sha-shuffle ◇ my-plugin        Plugins    ┃
┃ ────────────────────────────────────────── ┃
┃ SHA-2 · digest with SHA-224/256/384/512    ┃
┃ size ‹ 256 › · rounds 64                   ┃
┃ □ add · □ details · □ close                ┃
┗━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┛
```

### 2.4 Both

- **Search** (first row `› `, live while focused, like the palette):
  `OpRegistry::search` (title, alias, id, then help line; one matcher with
  the palette). Matched characters `accent`. An alias match shows the
  alias muted after the title (`= To Base64`).
- **Empty query: grouped** (after the Favourites) under muted, unselectable headings with counts,
  catalog order: Text 15, Encoding 35, Formats 2, Compression 2, Hashing
  16, Extract 7, Crypto 10, Flow 9, then Plugins (only when loaded) and
  any later group. **With a query: flat, ranked**, the group in a muted
  right column (the picker; the page is too narrow for it).
- **Tags** between title and group, `text_muted`, words not colours:
  `key` (has a required argument, `ArgSpec::required`), `slow`
  (`OpClass::Kdf` / `BruteForce`), `flow` (flow control). **Plugin
  operations** show `◇ <plugin-id>` (`~` in plain glyphs, the shared plugin marker of `plugin-views.md`) in `text_muted` (the glyph is a mark,
  not a pointer, so never `accent`; the plugin id is the word cue in every
  colour mode) and are listed under Plugins; their Recipe rows carry the
  same marker before the title.
- **Footer** (the picker: 3 rows; the page: title and help): the highlighted operation's title · help line; its
  arguments with defaults (`key ? · hash ‹ sha256 ›`; `?` = required, a
  secret shows `secret`); the key line. `transmuter.recipe.op_help`
  replaces the footer with the description paragraph (up to 6 rows; again
  or `nav.cancel` returns).
- **Adding** (`nav.confirm`, double click, a click on the row the last click
  highlighted, or drag a row of the page into Recipe, which lands at the drop
  row): the
  step goes **after the selected step, in its block** (inside a Fork body
  when the selection is there), at the end when nothing is selected; the
  new step is selected. An operation with a required argument is added
  **expanded** with focus on its first required field. Otherwise the
  picker keeps focus with the query selected, so `b64 ⏎ json ⏎` chains.
  The overlay closes on `nav.cancel` (the query first, if any) or after a
  required-argument add.

---

## 3. Recipe pane

### 3.1 Step rows

```
▸ ≡ 12 [x] ✓ │ │ Find & replace  /a+/ → b  ⊘  ×12  16 B ✕
```

| Part | Glyph | Style | Notes |
|---|---|---|---|
| focus marker | `▸` | `accent` (focused pane), `text_muted` (unfocused) | plus the `selection` band (L6 rules) |
| grip | `≡` | `border`; `border_focus` hovered | the mark; the **whole row** drags (§7.3) |
| position | `12` | `text_muted` | the index in `[[steps]]`, comments included (matches core `step N`) |
| switch | `[x]` / `[ ]` | `key` | off rows: title `text_disabled` |
| status | see §3.2 | | always one cell |
| nesting | `│ ` per open block, `└ ` on a `merge` | `border` | 2 cells per level |
| title | op title | `text`; `danger` on error | ≥ 6 cells, then `…` |
| summary | `OpDef::summarize` | `text_muted` | every row from a Recipe pane of 56 cells; selected row only below; secrets `••••` |
| payload mark | `⊘` | `text_muted` | the step is refused in a payload context (§8.4) |
| meta | size or state word | `text_muted` | right-aligned; see §3.2 |
| delete | `✕` | `text_muted`, `danger` hovered | selected and hovered rows only; fires on release |

Under a row, indented to the title, at most **one detail line**, always
shown (not only when selected) for: an error (`✗ <message>`, `danger`), a
missing argument (`? <key>: fill in`, `warn`), a jump at its limit
(`! jumped 10 times, fell through`, `warn`), a `merge` that closes nothing
(`! closes nothing`, `warn`). The selected row adds `⊘ <why>` when it is
refused in payloads.

**The value line** [TX-SHELF]. Under every step that ran, `→ ` and the start
of the bytes it made, in one row (core `StepReport::value`: the first 512
bytes and the full length). `\n`, `\r`, `\t` and other control characters,
invalid UTF-8 and invisible marks are drawn as escapes (`escape`), so what a
target wrote stays on its row; `…` when there is more, `(empty)` for no
bytes. Inside a block it is that of the first branch that got through, and
says which (`→ 2 of 12 · …`; a click opens that branch). A result belongs to
the steps it was made from: once a step moved, came, went or changed, every
line reads `→ ↻ baking` until the new bake lands, or `→ not baked yet` when
none is on its way (auto-bake off, cancelled, a bake that failed), never what
the step in that place made before. When only the input changed, each step
keeps its own last value until then, in `text_disabled` and marked
(`→ old · …`; the node's value is `old`). A plugin loaded, unloaded or
reloaded counts as changed steps. While one branch is previewed after a
change, no count of branches is shown until all of them ran again. A step that
is off, did not run or is a comment has none. **To read the whole value,
click the line**: Output shows it (§4, `after step 2 of 3`), the same click
or `final` goes back; `transmuter.recipe.preview_step` does it by key, menu
and Space menu, and the arrows then walk the steps.

### 3.2 Status

| State (`StepState`, or derived) | Status cell | Meta | `none` / 16 colours |
|---|---|---|---|
| ran | `✓` (`ok`) | bytes out, `17 B`; per branch `×12  768 B` | glyph + size |
| failed | `✗` (`danger`) | `error`; in a block `1 of 12 failed` | glyph + words |
| needs input (required or withheld) | `?` (`warn`) | `fill in` | glyph + words |
| disabled | `○` (`text_disabled`) | `off` | `[ ]` + `○` + `off` |
| not run (after a failure, or not baked yet) | `·` | `not run` | |
| skipped (block not entered, after `return`, jumped over) | `–` | `skipped` | |
| note (comment, merge, label) | blank | merge: `closes 2` when `all` closes more than one | |
| built at run (reads a register) | as ran/failed | `$` before the size (`$ 16 B`) | |
| recipe changed, no bake of it yet | `·` | `not run` | the value line says `↻ baking` or `not baked yet` |
| stale (input changed, no bake of it yet) | the last state, `text_disabled` | | the Output rule says `baking` or `stale` |

### 3.3 Flow steps

- `fork` / `subsection` open a block: the rows below, up to the `merge`
  that closes it (rules of §5.1 rows 1–3), are indented with `│ `; the
  closing `merge` draws `└ Merge`. A `merge` with `all = true` closing
  several draws one `└` per level (`└└ Merge`) and meta `closes 2`.
- Titles carry the defining arguments: `Fork \n → \r\n` (split → join,
  escaped), `Subsection :(.*)$`, `Label again`, `Jump to again ↑ 3/10`
  (`↑`/`↓` = the label is above/below; the counter from the last bake),
  `Jump if ^.{0,31}$ to again ↑`, `Register ^(\w+): $R0 $R1` (the numbers
  it owns), `Return`.
- A **disabled** `fork`/`subsection` opens no block (its body is drawn at
  the outer level) but still pairs a `merge` (core rule); a disabled
  `merge` closes nothing, so the body runs on (indentation follows).
- **Moving** is one step at a time (the flat model, as stored and as
  CyberChef). Indentation is re-derived on every move, so moving a `fork`
  or `merge` visibly takes rows in or out of the block; nothing else
  changes. Nesting over 8 is a build error on the 9th opener.
- **Comment** rows: `# text` in `text_muted`, no status, no size; Enter
  edits the text.

### 3.4 Arguments (the expanded step)

`transmuter.recipe.edit_arg` (or double click, or a click on the title)
expands the selected step and focuses its first field (the first
required-and-missing one if any). Fields are indented under the title, one
per row; a label column as wide as the longest label (≤ 10); values on a
`surface` band. Changes **apply live** (each edit re-bakes, §5).
`transmuter.recipe.arg_done` returns to the row; `transmuter.recipe.arg_revert`
puts the field back to its value when editing began, then returns. One
field editing session = one recipe undo step.

| `ArgKind` | Field | Keys inside the field (built in, not rebindable) |
|---|---|---|
| `Bool` | `[x] Global` | `Space` toggles; click |
| `Int { min, max }` | `Iterations  10000        1–10,000,000` (range `text_muted`) | digits; wheel over the field ±1; out of range: `must be 1 to 10,000,000` under it |
| `Choice` | `Hash  ‹ sha256 ›` | `←`/`→` cycle; click on the value opens a menu of all choices |
| `Text { max }` | band, `\xNN` / `\u{…}` escapes in `escape` | caret keys, paste; `max` refused with `at most 4096 characters` |
| `Bytes { formats }` | `Key  hex ▾ 00 11 22 33` | text as for Text; `transmuter.recipe.arg_format` (or click `hex ▾`) cycles/opens the formats the spec allows |
| `Toggle { options }` | `Find  regex ▾ a+` | as Bytes, the chip is the option (regex / simple / extended) |

- **Byte format change** re-writes the source text so the *bytes* stay the
  same (`hex 6c 69` → `utf8 li`). When the bytes cannot be written in the
  target format (not UTF-8 for `utf8`, a byte over 0x7F has no `latin1`
  issue, any bytes have `hex`) the change is refused in place:
  `these bytes are not valid UTF-8 · stays hex`. A parse error shows under
  the field with the character index, from core (`hex: odd number of
  digits at 5`); the step gets `✗` and does not build.
- **Required, not given** (`ArgsError::Missing`): the value shows
  `fill in` in `warn` italic; the row's status is `?`.
- **Secret** (`ArgSpec::secret`): the value is drawn `••••••••` (always 8
  dots, the length is not shown) with a `reveal` button right of it
  (`transmuter.recipe.arg_reveal`). Revealed shows the text and the button
  reads `hide`; it masks again when the step collapses, the view changes or
  the tab is left. Editing a masked field shows one `•` per typed
  character (the length of what you type, never of what was there). A
  **withheld** secret (`ArgValue::Placeholder`) shows `withheld · fill in`
  (`warn`) and its hint as the help line (`hmac key`). Summaries,
  Apprentice cards and toasts only ever show `••••`.
- **Random** (`[ random ]` after the value, `transmuter.recipe.arg_random`)
  on byte arguments the spec marks as random-fillable (salt, IV, nonce,
  seed): fills them **once** from the OS RNG in the field's format; the
  value is saved with the recipe (design §2, determinism). *Needs a spec
  flag* (`ArgSpec::random_len` or equivalent) in T8; until then no button.
- **`checked when run`**: an argument that contains a live `$R<n>` shows
  `$R0 · checked when run` as its help line, and is not validated at edit.

---

## 4. Per-step output

- **Final** output is the default. `transmuter.recipe.preview_step` on the
  selected step `k` shows the output **after step `k`** (`stop_after = k`,
  open blocks closed); the Output rule reads
  `Output · after step 3 of 7 · 16 B` and gains a `final` button (the same
  action again, or `nav.cancel` in Output, returns). The selected row's position
  is drawn bold `accent` while it is previewed. Moving the selection while
  previewing previews the new step (it follows the cursor).
- **Inside a Fork/Subsection** the preview is the joined result of every
  branch up to `k`; the rule adds a stepper `‹ all 12 ›`
  (`transmuter.recipe.branch_prev` / `branch_next`; order: all, 1 … n,
  all). One branch (`RunLimits::focus`) reads `‹ branch 3 of 12 ›`. In
  nested blocks `n` counts every inner branch of every outer one, in
  order, and the label names the path too: `‹ branch 2.3 · 5 of 9 ›`
  (outer branch 2, its inner branch 3). A block closed above the step
  always runs whole. On a step with failures the stepper opens on the
  first failed branch of its block.
- **Failure.** The run stops (`on_error = stop`). The Output shows the
  bytes **the failing top-level step received** (core: `RunOutput.output`),
  with one banner line above them, not part of the bytes:
  `✗ Step 5 · Hex decode, branch 2: invalid hex digit 0x75 at byte 0`
  (`danger` bold). For a top-level step the byte at the error's offset is
  marked (`danger` underline, `none`: reverse) and scrolled into view. The
  rule reads `Output · stopped at step 5 · 41 B in` (the size gives way
  before the `text` / `hex` chips do; the Input rule has it too). Under `keep`/`drop`
  the run goes on; the fork row shows `1 of 12 failed` and the Output is
  final.
- **Size and caps.** The rule shows the size; a step over the workbench's
  64 MiB fails (`output exceeds 64 MiB`, the core text). Big outputs are
  the editor's (read-only, soft wrap, scroll; 10 MiB tested in the panels
  view); `transmuter.recipe.copy_output` copies all of it.
- **Non-UTF-8.** `text` view draws invalid bytes as `\xNN` in `escape`
  (the editor's 1:1 rule), the rule adds `· binary`; `hex` view is the
  editor's dump. The view is the user's choice; it never switches by
  itself. A copy of non-UTF-8 bytes follows E2 (`non-UTF-8 bytes became
  U+FFFD` toast).

---

## 5. Baking

- **Auto-bake is on by default**: every input edit, step add/move/delete/
  toggle and argument edit re-bakes. Inside the inline budget (design §2:
  input ≤ 16 KiB, output ≤ 64 KiB, work 4,096, 256 runs, no plugin step)
  the bake finishes in the same frame. Otherwise it goes off the UI thread
  (`EngineHandle::recipe_run`, debounced 120 ms, latest wins, the
  superseded bake cancelled).
- **While a bake is in flight** the Output keeps its last bytes and the
  rule reads `Output · ↻ baking 1.4 s · cancel` (`cancel` is a rule button,
  `transmuter.recipe.cancel`); rows as in §3.2 (recipe or input changed).
  A bake that fails outright leaves the Output `stale`. When empty:
  `Baking 10.0 MiB…` centred.
- **Cancelled**: `Output · cancelled · last bake shown`; rows go `stale`.
- **Auto-bake off** (`transmuter.recipe.auto_bake` toggles; context chip
  `auto-bake off`, `warn`): changes mark the Output `stale · bake` (`bake`
  = `transmuter.recipe.bake`) and rows `stale`. `bake` also works with
  auto-bake on (re-bakes now).
- **Workbench budget hit** is a step error, humanised from the typed
  `OpError::Cost`: `✗ Step 5 · Argon2: needs 126 G work units, the
  workbench allows 268 M` / help line `Lower its cost arguments`. Run
  budget: `✗ Step 6 · Jump: 1,000,000 step runs, the workbench limit`.
  Deadline: `✗ Step 5 · PBKDF2: timed out`.
- **A slow recipe**: when the last bake took over 1 s, the status line's
  first hint is `□ auto-bake off`.
- Every recipe edit is a pure state change; the render reads the last
  `RunOutput`. Checkpoints (design §5.2) are invisible to the user.

---

## 6. Save, load, share

- **Library**: `<config>/recipes/*.toml` (`cauldron.md` §3.5 rules, TOML).
  **Save** writes the library file **with** secrets (0600, folder 0700);
  a recipe holding a secret shows `key in file` in the Open picker row
  and, in the recipe bar, after the name (`prefs-dark • key in file`,
  `text_muted`).
- **Open…** (`transmuter.recipe.open`): `cauldron.md` §3.6 picker; rows
  `name · 5 steps · key in file · today 14:02`; unreadable files listed
  disabled with the core reason. Replaces the recipe (undoable).
- **New**, **Save**, **Save as…**: `cauldron.md` §3.4/§3.7. Save as has
  **Name** and **Description** fields. **Details…**
  (`transmuter.recipe.details`, or a click on the name or description)
  edits both without saving (`•` appears).
- **Share…** (`transmuter.recipe.share`) copies the
  `hexe:transmutation:v1:` string:

```
┏━ Share prefs-dark ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┓
┃ Copies a hexe:transmutation:v1: string to the clipboard   ┃
┃                                                           ┃
┃ [ ] Include secrets (1: hmac key)                         ┃
┃     Left out, the reader fills it in                      ┃
┃                                                           ┃
┃                    [ Copy ]   [ Cancel ]                  ┃
┗━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┛
```

  With the box ticked the help line reads `The string holds 1 secret in
  clear text` (`warn`), the button becomes `[ Copy with secrets ]` and
  **Cancel becomes the default** (`shell.md` §8, sensitive). No secrets:
  no box. **Export…** (`transmuter.recipe.export`) is the same dialog with
  a `File` field (`cauldron.md` §3.7 path rules) and writes TOML.
- **Import…** (`transmuter.recipe.import`): one field, `Share string or
  file`; text starting `hexe:transmutation:` is decoded, anything else is a
  path. Refusals stay in the help line (`Not imported · step 3: unknown
  operation "xor"`, the core strings). The imported recipe replaces the
  current one (undoable), unsaved.
- **Fill-in flow.** A recipe with withheld secrets or missing required
  arguments loads; the bar shows `N to fill in` (`warn`; click or
  `transmuter.recipe.next_error` selects the first such step, expands it
  and focuses the field); the Output shows the fill-in empty state (§8).
  Each filled argument drops the count; at 0 it bakes.
- **From the panels view**: `transmuter.recipe.from_panels` makes a new
  recipe from the panels chain (`Recipe::from_chain`) and the panels'
  input, and switches to the recipe view (undoable).

---

## 7. Actions, contexts, mouse

### 7.1 Contexts

| Where | Chain (outermost first) | Text entry |
|---|---|---|
| Recipe rows | `global > transmuter_recipe > transmuter_steps > list` | no |
| Argument form | `global > transmuter_recipe > transmuter_args` | yes (like `[palette]`) |
| Operations (pane or overlay) | `global > transmuter_recipe > transmuter_catalog` | yes |
| Input, Output | `global > transmuter_recipe > editor` | yes |

`[transmuter]` (the panels view's pickers) is **not** on the recipe view's
chain. The view switch ids are in `[global]` so they work from anywhere.

### 7.2 Actions (all palette-listed, category Transmuter; no default chords)

| Id | Context | Palette label |
|---|---|---|
| `transmuter.show_recipe` | global | Transmuter: recipe view |
| `transmuter.show_panels` | global | Transmuter: panels view |
| `transmuter.recipe.add_op` | transmuter_recipe | Add step… (opens or focuses Operations) |
| `transmuter.recipe.add.<op-id>` | runtime, palette only | Add step: Base64 decode (one per registry operation, plugins included) |
| `transmuter.recipe.favourite` | transmuter_catalog, transmuter_steps | Add or remove favourite operation |
| `transmuter.recipe.places` | transmuter_recipe | Show places instead of operations |
| `transmuter.recipe.op_help` | transmuter_catalog, transmuter_steps | Describe operation |
| `transmuter.recipe.edit_arg` | transmuter_steps | Edit step arguments |
| `transmuter.recipe.arg_done` | transmuter_args | Done editing argument |
| `transmuter.recipe.arg_revert` | transmuter_args | Revert argument |
| `transmuter.recipe.arg_format` | transmuter_args | Change byte format or option |
| `transmuter.recipe.arg_reveal` | transmuter_args, transmuter_steps | Reveal or hide secret |
| `transmuter.recipe.arg_random` | transmuter_args | Fill with random bytes |
| `transmuter.recipe.move_up` / `move_down` | transmuter_steps | Move step up / down |
| `transmuter.recipe.toggle_step` | transmuter_steps | Turn step on or off |
| `transmuter.recipe.delete_step` | transmuter_steps | Delete step |
| `transmuter.recipe.duplicate_step` | transmuter_steps | Duplicate step |
| `transmuter.recipe.next_error` | transmuter_recipe | Go to next problem step (error or fill in) |
| `transmuter.recipe.next_refused` | transmuter_recipe | Go to next step refused in payloads |
| `transmuter.recipe.preview_step` | transmuter_steps, editor (Output) | Preview output after this step / Show final output |
| `transmuter.recipe.branch_next` / `branch_prev` | transmuter_recipe | Next branch / Previous branch |
| `transmuter.recipe.bake` | transmuter_recipe | Bake now |
| `transmuter.recipe.auto_bake` | transmuter_recipe | Turn auto-bake on or off |
| `transmuter.recipe.cancel` | transmuter_recipe | Cancel bake |
| `transmuter.recipe.undo` / `redo` | transmuter_steps, transmuter_catalog | Undo recipe change / Redo recipe change |
| `transmuter.recipe.new` | transmuter_recipe | New recipe |
| `transmuter.recipe.open` | transmuter_recipe | Open recipe from library |
| `transmuter.recipe.save` / `save_as` | transmuter_recipe | Save recipe / Save recipe as |
| `transmuter.recipe.details` | transmuter_recipe | Edit recipe name and description |
| `transmuter.recipe.share` | transmuter_recipe | Copy recipe share string |
| `transmuter.recipe.import` | transmuter_recipe | Import recipe (share string or file) |
| `transmuter.recipe.export` | transmuter_recipe | Export recipe to file |
| `transmuter.recipe.reload_library` | transmuter_recipe | Reload recipe library |
| `transmuter.recipe.from_panels` | global | New recipe from the panels chain |
| `transmuter.recipe.output_view` | transmuter_recipe | Switch output text and hex |
| `transmuter.recipe.copy_output` | transmuter_recipe | Copy output |
| `transmuter.recipe.use_output` | transmuter_recipe | Use output as input |
| `transmuter.recipe.clear_input` | transmuter_recipe | Clear input |
| `transmuter.recipe.on_selection` | global (selection verb) | Transmute with recipe… (§9) |
| `transmuter.recipe.suggest` | transmuter_recipe | Suggest recipe (Magic)… (§16, TX-T17) |

Reused, not new: `focus.next` / `focus.prev` (pane order §1),
`nav.*` (list movement; `nav.confirm` adds in Operations),
`layout.*` (resize, turn), `transmuter.send_to` (§9),
`shell.mode_menu`, `app.palette`, `app.help`.

### 7.3 Mouse (every row also has a key, a palette row or a menu row)

| Where | Gesture | Result (Action) |
|---|---|---|
| context line / strip | click `panels` / `recipe` | `show_panels` / `show_recipe` |
| | click name or description | `details` |
| | click `open` `save` `share` | the action |
| | click `N to fill in` / `not for payloads · N` / `auto-bake off` | `next_error` / `next_refused` / `auto_bake` |
| Operations | click row · double click · drag from the page into Recipe | select · add · add at the drop row; let go elsewhere: nothing |
| | click `★` / `☆` | `favourite` |
| | click `← Places` | `places` |
| | wheel | scroll |
| Recipe, no page | click `+ add step…` or the empty recipe | `add_op` |
| Recipe | click row | select (never expands) |
| | click title, double click row | `edit_arg` (expand / collapse) |
| | click `[x]` | `toggle_step` |
| | press and release on `✕` | `delete_step` (drag off to cancel) |
| | click the value line | the whole value in Output, again: back to final |
| | **drag any part of a step** (not `✕`) | over the recipe: a drop row says `Hex decode becomes step 1`, the list autoscrolls at its edges, release moves (one undo step). Outside it: the step is struck out, `✕ take out` follows the pointer, release deletes it (undo restores it). `nav.cancel` cancels |
| | click a `✗`/`?` detail line or the meta | select the step and focus the error's field / `preview_step` with the first failed branch |
| Arguments | click field · checkbox · `‹ ›` · `hex ▾` · `reveal` · `random` | edit · toggle · cycle · format menu · `arg_reveal` · `arg_random` |
| Output rule | click `copy` · `text` / `hex` · `final` · `‹` `›` · `cancel` · `bake` | `copy_output` · `output_view` · `preview_step` · `branch_prev/next` · `cancel` · `bake` |
| Input, Output | drag, double, triple click | editor selection (E6) |
| gutters | drag / double click | PL resize / reset |
| any pane | right click | the pane's menu (§7.4) |

**Drag-reorder fits the existing machinery.** `hit.rs` already turns a
left-button drag into `Action::Drag { from, to }` / `DragEnd`, where
`from` keeps the press target; the app only claims drags whose press
target is a `PaneGutter` and passes the rest to the tool (Ritual handles
`Action::Drag` itself). The recipe view claims drags whose press target is
a grip (`HitTarget::Button(transmuter.recipe.move_*)` with the row) or a
catalog row; `Drag` sets a pure-state drop index, `DragEnd` moves or adds.
No conflict with PL3 pane moves: those start on a header rule, not a row.
Hit targets: `HitTarget::Row { tool: Transmuter, pane, row }` for catalog
and recipe rows; `Button(Action)` with the row index for `≡`, `[x]`, `✕`,
status/meta and every field widget.

### 7.4 Context menus

- **Step row**: Edit arguments (`no arguments`), Turn off / on, Preview
  output after this step, Move up, Move down (`already first` / `already
  last`), Duplicate, Delete · Add step after… · Undo, Redo · Describe
  operation.
- **Recipe, empty area**: Add step… · New, Open…, Save, Save as…,
  Details…, Share…, Import…, Export… (`empty recipe` disables Save, Share,
  Export).
- **Operations row**: Add after step N, Add at the end · Describe
  operation · Add to / Remove from favourites · Clear search. The step row's
  menu has the favourites row for its operation too.
- **Output**: the read-only editor menu · Copy output, Use output as
  input, Send to Transmuter panels, Send to Scry · Show final output
  (when previewing) · View ▸ text, hex.

---

## 8. Empty states, errors, copy

Empty states follow `shell.md` §6 (headline bold `text`, lines
`text_muted`, keys as live placeholders).

| Where, state | Headline | Lines |
|---|---|---|
| Recipe, no steps | No steps yet | `{transmuter.recipe.add_op} adds an operation` / `{transmuter.recipe.open} opens a saved recipe`; beside the page `Drag or double-click an operation` / `{transmuter.recipe.open} loads a saved one` (with some input: `{transmuter.recipe.suggest} guesses the Input's layers`) |
| Operations, no match | No operation matches "xor9" | `Backspace edits the search` / `Names, ids and keywords are searched` |
| Input, empty | No input yet | `Type or paste here` / `{transmuter.send_to} sends a selection from any message` |
| Output, input empty | No output yet | `It bakes as you type in Input` |
| Output, needs input | Fill in 2 arguments to bake | `Step 3 · HMAC: key (secret, withheld)` / `{transmuter.recipe.next_error} goes there` |
| Output, empty result | Empty result | `The recipe produced no bytes` |
| Output, baking, empty | Baking 10.0 MiB… | |
| Open picker, empty | No saved recipes yet | `Save one with {transmuter.recipe.save}` / `Recipes live in {recipes.dir}` |

Rule states: `Output · no steps · 24 B` and `Output · all steps off ·
24 B` (input passed through), `Output · stale · bake`, `Output · ↻ baking
1.4 s · cancel`, `Output · cancelled · last bake shown`, `Output · stopped
at step 5 · 41 B in`, `Output · after step 3 of 7 · 16 B · final`.

### 8.1 Step messages (detail line and Output banner)

| Case | Detail line under the row | Output banner |
|---|---|---|
| operation error | `✗ invalid hex digit 0x67 at byte 2` | `✗ Step 4 · Hex decode: invalid hex digit 0x67 at byte 2` |
| in a branch | `✗ branch 2: …` | `✗ Step 5 · Hex decode, branch 2: …` |
| argument error (build) | `✗ find: regex: unclosed group at 7` | `✗ Step 2 · Find & replace: find: regex: unclosed group at 7` |
| required missing | `? key: fill in` | (needs-input empty state) |
| secret withheld | `? key: withheld secret "hmac key" · fill in` | (same) |
| over the budget | `✗ needs 126 G work units, the workbench allows 268 M` | `✗ Step 5 · Argon2: needs 126 G work units, the workbench allows 268 M` |
| output too large | `✗ output exceeds 64 MiB` | `✗ Step 3 · Hex encode: output exceeds 64 MiB` |
| plugin gone | `✗ plugin my-plugin: plugin unloaded` | same, prefixed |
| unknown label | `✗ no label "agian" in this block` | same, prefixed |
| unset register | `✗ $R5: no register 5 here (2 set)` | same, prefixed |

Secrets never appear in any of these (core guarantees it; the TUI adds
nothing from argument values to messages).

### 8.2 Toasts (≤ 44 cells)

`Saved prefs-dark` · `Not saved · {reason}` · `Nothing to save · add a step
first` · `Opened prefs-dark · {transmuter.recipe.undo} goes back` · `New
recipe · {transmuter.recipe.undo} goes back` · `Imported uid-sign · 1 to
fill in` · `Share string copied · 1 secret left out` · `Share string
copied · with 1 secret` · `Deleted HMAC · {transmuter.recipe.undo}
restores it` · `Already first` / `Already last` · `Output is read-only ·
edit Input` · `Output is the input now · {transmuter.recipe.undo} undoes`
· `Recipe from 3 panel steps` · `Bake cancelled`.

### 8.3 Over the inline budget

Not an error and not announced: the bake goes off-thread and the rule
says `↻ baking`. Only the workbench budget (above) is user-visible.

### 8.4 Payload contexts, seen from the workbench

The recipe view always builds with `Profile::Workbench`. To show what a
payload consumer (§9.2) would refuse, it also **builds with
`Profile::Payload`** after each edit (a build, no run; cheap). Steps it
refuses get `⊘`; the bar shows `payload-safe` (`text_muted`) or `not for
payloads · N` (`warn`). The selected refused step's detail line, and the
refusal in every payload picker (§9.2), read:

| Cause | Text |
|---|---|
| `label` / `jump` / `jump-if` | `⊘ loops are not allowed in payloads` |
| `OpClass::Kdf` / `BruteForce` | `⊘ key derivation and brute force are not allowed in payloads` |
| plugin operation, not opted in | `⊘ plugin_ops_outside_workbench is off ([transmutations])` (the key first, so it survives a narrow column) |
| cost over the payload budget | `⊘ too costly for a payload: needs 9 M work units, a payload allows 4 M` |

---

## 9. Entry points from a selection (TX-T9)

### 9.1 Into the workbench (Workbench profile)

- **`transmuter.send_to`** (existing; Space ▸ Act `transmute…`, editor
  menus, palette) sends to **the view shown last** in Transmuter: in
  `recipe`, the selection replaces the recipe view's Input (one Input undo
  step) and the recipe bakes. Toast `Sent 25 B to Transmuter › recipe`.
  Each view keeps its own input.
- **`transmuter.recipe.on_selection`** "Transmute with recipe…" (palette;
  every editor menu's `Selection ▸` submenu beside `Pipe to shell…`; Space
  menu row with no letter until the user assigns one): a quick menu
  (`shell.md` L19) titled `Transmute 25 B with`:
  1. `Current recipe · prefs-dark` (the recipe view's, when it has steps);
  2. the saved recipes (`name · N steps`; a recipe that needs filling is
     disabled with `1 to fill in`);
  3. separator, `Open in the recipe view` (the selection becomes its Input,
     Transmuter shows the recipe view; undoable).
  A recipe opens the **preview** (`cauldron.md` §8.3 layout: Selection,
  Result, `Text │ Hex`; baked off-thread, `Baking 2.0 MiB…`; a failure
  shows the §8.1 banner and only `[ Open in Transmuter ]` `[ Cancel ]`).
  **Writable buffer**: `[ Replace ]` (default; one editor undo step, the
  stale guard of `cauldron.md` §8.6), `[ Copy ]`, `[ Open in Transmuter ]`,
  `[ Cancel ]`. **Read-only buffer** (history, responses, Logger):
  `Selection · read-only`, `[ Copy ]` (default), `[ Open in Transmuter ]`,
  `[ Cancel ]`. *Open in Transmuter* loads that recipe and the selection
  into the recipe view (undoable). Nothing is ever sent (rule 9).
- Recast Cast Settings `[ Transmute… ]` (`recast.md` C.5) and its
  picker list the same saved recipes as rows (design §6).

### 9.2 As an encoding step (Payload profile)

Every place that takes a recipe for payloads lists the saved recipes with
the same row and the refusals of §8.4 as disabled reasons (`not for
payloads · step 2: loops are not allowed`):

- **Quick Cast / Cast**: the `New Cast…` configurator gains a **Recipe**
  field after Encode (`none | <saved recipe>`, `←/→` cycles, click opens
  the list); the preview line applies it; a Cast file's `recipe = "<name>"`
  that is refused or missing shows the core error in the Quick Cast menu
  row (`Quick Cast · recipe prefs-dark: …`).
- **Insertion dropdown**: a `Checks with recipe ▸` submenu row (design §6; §14.3).
- **Ritual payload processing**: a `Recipe…` rule beside the transforms.

---

## 10. Accessibility

- **Never colour-only**: every state is a glyph plus a word (§3.2 table);
  the drop row is words (`URL decode lands as step 1`), bold in `none`; a
  step being taken out is struck out and says so; the focused pane's rule is `━` +
  `▸` (L6); the previewed step's position is bold + `accent` (bold alone in
  `none`); error bytes are underlined (reverse in `none`).
- **16 colours**: `ok`/`danger`/`warn` map through `c16`; `selection`
  becomes reverse (one reverse bar on screen, L6).
- **Narrow**: the form ladder of §1; below 80 the picker is full width and
  Input carries the result in its rule; summaries collapse to the selected
  row; meta words shorten (`not run` → `·`, `1 of 12 failed` → `1/12 ✗`)
  before titles cut; nothing goes below 60×16.
- **Linear order** (screen readers that read rows left to right, and the
  snapshot text): context line → Operations → Recipe (description, then
  each row: position, switch, status, title, summary, meta, then its detail
  line) → Input → Output (rule state, banner, bytes) → status line. Every
  glyph has a word next to it or in the meta, so a row reads
  `2 [x] ✗ Hex decode error ✗ invalid hex digit 0x67 at byte 2`.

---

## 11. Status line hints (`shell.md` §4 / L12 rows to add)

| Pane, state | Hints, highest first |
|---|---|
| Recipe, step selected | `edit` (only with arguments) · `on/off` · `move` · `preview` · `add step` |
| Recipe, a problem exists | `next problem` first |
| Recipe, empty | `add step` · `open` |
| Arguments | `done` · `revert` · `next field`; Bytes/Toggle add `format`; secret adds `reveal` |
| Operations | `add` · `describe`; with a query `clear` (`nav.cancel`) first |
| Output, previewing | `final` · `branch` (in a block) |
| baking | `cancel` first; last bake > 1 s: `auto-bake off` first |

Left segment: `Transmuter › Recipe` / `Operations` / `Input` / `Output`.

---

## 12. Open questions for the user (the build follows the recommendation)

1. **Ids** `transmuter.recipe.*` instead of the design note's `cauldron.*`.
   *Recommendation:* `transmuter.recipe.*` (nothing shipped uses `cauldron.*`).
2. **The working recipe across restarts.** *Recommendation:* session only,
   like the panels view; the quit dialog's list names `an unsaved recipe`.
3. **Random-fillable arguments** need a spec flag in core (§3.4).
   *Recommendation:* add `ArgSpec::random_len: Option<usize>` in T8.
4. **`transmuter.send_to` follows the view shown last** (§9.1).
   *Recommendation:* yes; the toast names the view.

---

## 13. As built (TX-T8, 2026-11-30)

Built on `feat/tx-t8-recipe-view`: `tools/transmuter/recipe/` (state and
actions `mod.rs`, ids `cmd.rs`, rows and messages `model.rs`, drawing
`render.rs`, dialogs `dialog.rs`), the engine's `recipe_run` /
`recipe_cancel` / `recipe_library` (`engine/recipe_run.rs`, notices
`RecipeBaked` and `RecipeLibrary`), contexts `[transmuter_recipe]`,
`[transmuter_steps]`, `[transmuter_args]`, `[transmuter_catalog]`. The four
open questions of §12 were taken as recommended (the user may overrule).
Where the build differs from the sections above:

- **Layout persistence.** The four forms are PL layout trees and their
  gutters drag and reset in the session (each form keeps its own sizes);
  TX-T9 saves the three wide forms (§14.4).
- **Classic Output view chips** read `Text  Hex` (each padded, as the lens
  `text  hex`), not `Text│Hex`. Under the room they give way first, then the
  title is cut; the state buttons (`cancel`, `bake`, the stepper, `final`)
  stay.
- **Arguments.** One field per row (mock 1.1's two checkboxes on one row
  are not copied). A Choice shows its place (`‹ SHA-256 › 3 of 6`); a
  click on the value, `Space` in the field or `arg_format` opens the menu
  of every choice, `←`/`→` cycle. An Int steps with `up`/`down` in the field; the wheel does not.
  Text fields edit with the one-line input, so a Text value with a control
  character loses it when edited (no built-in Text argument takes one; byte
  arguments use the `escaped` format for those).
- **The error byte** is marked reverse + underline in every colour mode (the
  editor's marks carry no theme colour).
- **Dialogs.** Save as onto an existing file name is refused in place,
  never renamed (`Not saved · prefs-dark already exists · Save as… picks
  another name`); Save over a file that changed on disk is refused the
  same way (`Not saved · prefs-dark changed on disk · Save as… keeps
  both`); TX-T9 added the `Replace …?` confirmations of `cauldron.md`
  §3.7 on top (§14.4). One request per dialog: while it is out, Enter is ignored (a
  toast says so); with no engine the help line says so. `Tab` reaches the
  buttons; Enter runs the focused one, else the default (Cancel once
  Include secrets is ticked). The status line names each dialog's keys. Export never replaces
  an existing file. The Open picker rows show name, steps, `key in file`
  and `N to fill in`, not the modified time.
- **`transmuter.recipe.on_selection`**: T8 shipped the entry point only;
  TX-T9 built the menu of recipes and the preview (§14.2).
- **Incremental re-run** (design note §5.2 checkpoints) is not built: every
  bake runs the whole recipe (inline under the budget, else off-thread).
- **`transmuter.recipe.from_panels`** is titled `Recipe from panels` in the
  palette (not `New recipe from the panels chain`): the live tip names it by
  its palette route while it is unbound, and the long title did not fit the
  tip's 78 cells (56 for the short form). For the same reason
  `transmuter.recipe.preview_step` is `Preview step output`, and the
  first-visit card names add and save only (the card has three lines and
  unbound keys read as palette routes; `on_selection`'s menu is TX-T9):
  `A recipe's steps run on Input as you change it. {add_op} adds one,
  {save} keeps it.` (TX-SHELF: it names dragging instead of save, whose
  chip is on the context line.)
- **Open picker** (QA-TX8-T6): unreadable files are listed disabled with
  the core's reason and Enter says it in the help line; symlinks,
  subfolders and non-UTF-8 file names are left out by the library scan
  (`cauldron.md` §3.5 rules), not listed.
- **Plugin operations** (§2, §7.2): the catalog and the
  `transmuter.recipe.add.<op-id>` rows read the built-in registry; no
  plugin operation can exist yet (the plugin surface is TX-T10), so the
  live registry and the plugin rows come with it. The plugin mark is drawn
  from `CatalogEntry::plugin` already.
- **`Add step: …` palette rows** show only for a query while the recipe
  view is shown; the Operations picker is the way in.
- **Status hints**: the recipe actions ship unbound and the status bar drops
  an unbound hint, so each set leads with bound keys (`Enter` edit / done
  / add, `Esc` revert / back / final, `Tab`, the menu).
- **The lens context line** carries the name (and `•`) as a crumb, the state
  chips as badges and `open save share` as command chips; the description
  is the Recipe pane's first row, not a crumb.

---

## 14. T9 entry points (TX-T9, 2026-11-30)

What §9 left open, settled for the build. Actions are named by id; none
gets a default chord (the user picks chords later).

### 14.1 The library list every picker reads

One list of the saved recipes, read off the UI thread (the engine's
`recipe_library` with a new `Shelf` request: the library scan plus each
recipe as loaded) and kept by the app. It is read again when a picker
below opens and after every save, so a picker shows the list as of its
last read; while the first read is out, a picker shows one disabled row
`Saved recipes · loading…`. Unreadable files are left out (the Open
picker lists them, §13); an unreadable folder gives one disabled row
`Recipe library unreadable` with the reason, never `No saved recipes`.
A recipe is named by its **library name**, the file stem (`prefs-dark`
for `prefs-dark.toml`), the same reference a check's `recipe = "…"`
uses; rows show the recipe's own name, with the library name in the key
column when the two differ. The engine keeps the last list too, for
Ritual's rule (§14.3).

### 14.2 Transmute with recipe… (Workbench)

- **Entry points** of `transmuter.recipe.on_selection` (title `Transmute
  with recipe…`): the palette; every editor and Render menu's
  `Selection ▸` submenu, after `Pipe to shell…`; the Quick Cast menu, as
  the last row after a separator; the Transmuter's own Input and Output.
  With nothing selected the whole message is the subject (the verbs
  rule); an empty one toasts `Nothing to send · select text in a
  message`.
- **The menu** (a quick menu, `shell.md` L19), title `Transmute 25 B
  with`, anchored at the caret:
  1. `Current recipe · <name>` (the recipe view's working recipe; left
     out when it has no steps; disabled with its first problem when it
     does not build);
  2. one row per saved recipe, `<name>`, key column `N steps`; a recipe
     with arguments to fill reads `N to fill in` and stays pickable: it
     opens in the recipe view with the selection as Input and toasts
     `prefs-dark needs 2 values · fill them in there`; an empty library
     gives one disabled row `No saved recipes · save one in the recipe
     view`;
  3. a separator, `Open in the recipe view` (the T8 behaviour: the
     selection becomes the recipe view's Input, Transmuter shows it).
- **Baking**: a pick builds the recipe with `Profile::Workbench` and bakes
  it off the UI thread on the engine (`recipe_run`, the view's own path
  and 30 s deadline), whatever the size. The toast `Transmuting 25 B
  with prefs-dark…` says it started; a second pick replaces the first
  (it is cancelled). The preview opens when the bake lands; if another
  window is open by then, nothing opens and the toast says `Transmute
  ended under another window · not shown`.
- **The preview** is a review dialog (the Pipe result's layout):
  title `Recipe prefs-dark · 25 B → 17 B` (name cut at 20 cells); rows
  `Selection · 25 B` (`· read-only` added for a read-only buffer) and
  its first 6 lines, a blank row, then `Result · 17 B` and its first 12
  lines, drawn exactly (escapes visible); a result equal to the
  selection reads `Same as the selection`. Only the shown lines are
  escaped (each cut at 200 cells), the rest counted (`… N more lines`),
  so a 64 MiB selection costs no more on the UI thread than a small one;
  the selection is shared with the bake and the result moves into the
  preview, never copied. Buttons and keys:

  | Buffer | Buttons (default first) | Key line |
  |---|---|---|
  | writable | `[ Replace ]` r · `[ Copy ]` c · `[ To Transmuter ]` t · `[ Close ]` | `Enter replaces the selection · Esc closes` |
  | read-only request | `[ Copy ]` c · `[ To Recast ]` e · `[ To Transmuter ]` t · `[ Close ]` | `Read-only · Enter copies · To Recast edits a copy` |
  | read-only response or Render view | `[ Copy ]` c · `[ To Transmuter ]` t · `[ Close ]` | `Read-only here · Enter copies · Esc closes` |
  | the recipe failed | `[ To Transmuter ]` t · `[ Close ]` | `Enter opens it in Transmuter · Esc closes` |

  `Close`, not `Cancel` (as the Pipe result): four buttons must fit the
  56 inner cells of the review dialog at 80 columns; when the row would
  touch the frame the gaps shrink from 3 cells to 2 (every dialog).

  A failed bake leads with the §8.1 banner as a warn row (`! Step 2 (Hex
  decode) failed · invalid hex digit 0x67 at byte 2`) and shows no
  Result. A result equal to the selection drops `[ Replace ]`.
- **Replace** is one editor edit (`ReplaceSelection`, one `Ctrl+Z`
  undoes it). Stale guard as the Pipe's: the same tool must still show
  the same message with the same selection, else `Transmute · the
  selection changed, nothing replaced` (Info).
- **Copy** copies text as it is; a result that is not UTF-8 is copied as
  lower-case hex (the clipboard takes text) and the toast says `binary
  result as hex`.
- **To Recast** sends the request (`recast.send_to`, a preloaded tab,
  never sent: rule 9) if the same tool still shows the same message;
  after a tab switch nothing is sent (`Transmute · the request changed,
  nothing sent`).
- **To Transmuter** opens the recipe (the saved one, or keeps the working
  one) in the recipe view with the selection as Input, both undoable
  there, and shows the view. A saved recipe opens **as itself** (its file
  and stamp, as Open… would: no `•` until edited, Save writes back to the
  same file). Nothing is ever sent.
- **Menus** (QA-TX9-T6): a list whose disabled rows carry a run-time
  reason (these pickers) may grow to 96 cells, screen allowing; the
  reason gives way before the label; such rows can be highlighted, and
  the status line then shows the whole reason. The Space menu's Act
  group does not list it (QA-TX9-T4, spec changed): that group is a
  fixed set where every row has a letter, and letters are the user's
  keymap call; a row there waits for that pass. A hex-view (binary) body is read-only
  for the verbs: no `[ Replace ]` there. The preview leaves the status
  line in view.

### 14.3 Payload recipes (Payload profile)

Every surface builds the recipe with `Profile::Payload` **before any
request goes out**. A refused step is named: the core's text
(`step 2 (Jump): loops are not allowed in payloads`), or in a picker
the §8.4 copy as the disabled reason (`not for payloads · step 2: loops
are not allowed in payloads`). A recipe that fails on one payload skips
that payload (no request) and counts it; nothing half-transformed is
sent.

- **Ritual** (`ritual.md` payload processing): a rule kind `Saved recipe`
  at the end of the kind cycle. `Enter` on it opens a menu of the saved
  recipes (shown name, library name in the key column when it differs,
  refused ones disabled with the §8.4 reason); without the list (not
  read yet, or empty) it asks `Recipe (library name)`, and a typed name
  is checked against the list when there is one (a shown name is taken
  for its library name; `No saved recipe "x" · saved: prefs-dark,
  upper`; a refused one says why). The rule line reads `Recipe
  prefs-dark`; an empty name is refused (`Name a saved recipe`). The
  library is read again when the attack starts: a recipe refused for
  payloads, or renamed or deleted since, refuses the start with the
  core's error (`payload set 1: rule 2 (recipe prefs-dark): no saved
  recipe "prefs-dark" in the library (renamed or deleted?)`). A payload
  the recipe fails on is an error row (`payload processing: rule 2
  (recipe prefs-dark): step 1 (Hex decode) failed …`), not sent. Every
  Ritual message numbers payload sets, rules and steps from 1.
- **Cast files**: `recipe = "<library name>"` in `[cast]`; it runs after
  the `encode` chain, as the last processing rule, and is resolved when
  the Cast fires (the Ritual rule above). The New Cast… configurator's
  Recipe field is not built (follow-up).
- **Insertion dropdown** (`Checks with recipe ▸`, the last row, after a
  separator below the checks; only when a check matches, and not while
  the tutorial lists the checks flat; its key column reads `none` or the
  armed recipe's name): its submenu lists `No recipe` (ticked when none
  is armed) and the saved recipes, refused ones disabled with the §8.4
  reason. A pick arms the recipe for this insertion session and reopens
  the dropdown; the insertion legend under the pane ends `· recipe
  prefs-dark` while one is armed (`s` repeats with it). A check fired
  from the dropdown (or `s`) reads the recipe from the library then, off
  the UI thread, and runs `Check::with_recipe` with it; a recipe that is
  gone or refused toasts a short form that fits whole (`Not scanned ·
  recipe "prefs-dark" is gone` / `… not for payloads` / `… unreadable`),
  and a hot point that moved meanwhile `Not scanned · the insertion
  point changed`; nothing is sent. While the mode is on, its status bar
  shows such a toast (any but Info) beside `Esc leave`, and the legend
  under the pane keeps the whole reason (`! Not scanned · recipe
  prefs-dark: no saved recipe …`) until the next scan or arm.
- **Scanner checks** keep their own `recipe = "…"` (resolved when the
  checks load) and the rerun form's Recipe picker; a check whose named
  recipe is gone fails to load with `no saved recipe "x" in the library
  (renamed or deleted?)` in the load warning, never a silent no-op.
- **Not in T9** (follow-ups, §13 below): Canary match forms naming a
  recipe (the `canary.toml` form format changes), the Cast Settings pane's
  Transmute… recipe rows (its picker builds a transform chain, not a
  recipe), the Quick Cast configurator's Recipe field.

### 14.4 The rest of the §13 list

- **Layout**: the recipe view's wide forms persist their sizes
  through the J5 config writer, each as a PL2 view table with its
  `tree`: `[layout.transmuter.recipe_shelf]`,
  `[layout.transmuter.recipe_two]` (TX-SHELF, §1)
  (the panels view is `[layout.transmuter.main]`; the decks keep none).
- **`Replace …?`** (`cauldron.md` §3.7): built. Save as onto a taken
  name and Save over a file changed on disk ask `Replace "prefs-dark"?`
  (`prefs-dark.toml in the library will be overwritten` / `It changed on
  disk after you opened it`; `Y replaces it · Esc keeps it`; `[ Replace
  ]` `[ Cancel ]`, Cancel default). Replace writes over it; Cancel
  leaves the T8 refusal in the dialog's help line.
- **Incremental re-bake**: not built (whole-recipe bakes stay; the
  checkpoint cache is more than a small change).

---

## 15. Plugin operations (TX-T10, 2026-11-30)

Replaces the §13 "Plugin operations" deferral.

- **Live registry.** The view lists and builds with the engine's live
  registry (`RecipeView::set_ops` when the engine attaches): the picker,
  search, `Add step: …` actions, rows, argument forms, problems and bakes
  all see a plugin's operations while it is loaded and enabled. When a
  plugin loads, unloads, reloads, is turned off or faults, the view builds
  again on the next action, engine notice or tick, and bakes again.
- **Picker.** As §2: under **Plugins** (only when one is loaded), `◇
  <plugin-id>` in `text_muted` after the title, the group shown on the
  right also without a query. Added like any operation (Enter, double click,
  drag).
- **`Add step: …` rows.** `transmuter.recipe.add.plugin.<plugin-id>.<name>`,
  label `Transmuter: Add step: <title> ◇ <plugin-id>`, palette runtime rows
  present only while the operation is listed and (like the built-ins') only
  for a query while the recipe view is shown. Never bound. Run after its
  plugin went away, it adds nothing and toasts `Plugin not loaded ·
  <plugin-id>`.
- **A step whose plugin is not loaded** keeps its row: `◇ <plugin-id>`
  before the title (the raw id is the title), the detail line `✗ plugin <plugin-id> not
  loaded or off · load it in Extensions` (also while it is only turned off), and the bake refuses the recipe
  (Output banner as §8.1) unless the step is off. Save, Share and Export
  keep the step; Share and Export withhold all its arguments (which are
  secret cannot be told).
- **Payload mark.** `⊘ plugin_ops_outside_workbench is off ([transmutations])`
  unless that key is `true`. Scanner checks, Ritual and the Apprentice say
  `step N: plugin_ops_outside_workbench is off ([transmutations] in
  config.toml): plugin operation "<id>" runs only in the recipe view`. A step
  whose plugin is not loaded or faulted is counted as not for payloads (not
  `payload-safe`).
- **A plugin that faulted** (a panic in its operation): Extensions shows it
  FAULTED with the reason; its steps read `✗ plugin <id> panicked: … · it is
  off until you reload it in Extensions`. A step over its plugin time or Rhai
  operations reads `plugin time (ms): N is over the budget of M` / `plugin
  operations: …` as in payloads.
- **Extensions tab.** The detail pane's `ops` block lists the plugin's
  operations by id (`◇ plugin.hexe.demo.rot-n`) and the refused ones
  (`✗ <offered> refused · <why>`); the surfaces line names `operation`.

## 16. Suggest recipe (Magic, TX-T17, 2026-12-02)

Design: `docs/design/transmutations-engine.md` §16. As built:

- **Action** `transmuter.recipe.suggest`, palette `Transmuter: Suggest
  recipe (Magic)…`, context `transmuter_recipe`, no chord. Also in the
  Recipe menus: the empty area's `Suggest recipe…` (after `Add step…`) and
  a step row's `Suggest steps after…`.
- **Depth**: Suggest searches to depth 3 (recipes of at most three
  steps; the `magic` operation's default). The `magic` step itself takes
  0–5.
- **What it examines**: the bytes at the insertion point, the same place
  `Add step` uses: after the selected step, else after the last; with no
  steps, the Input. The engine runs the steps above it first (a step that
  does not build there: toast `Fix the recipe first · Suggest runs the steps
  above`, nothing opens; a step that fails on the data: the overlay says
  `! the steps above fail · step 2 (Hex decode): …`). Inside a fork body it
  examines the joined bytes (the preview rule, §4).
- **Overlay** (modal, the dialogs' chain `text_input > transmuter_recipe`),
  title `Suggest recipe · for the input` / `· after step 2` / `· before step
  1`, 76 × 22 at most (80×24 and 120×40 snapshots, both shells):

```
┏ Suggest recipe · for the input ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┓
┃ Crib                                                       [ ] Intensive ┃
┃                                                                          ┃
┃ ▸ Base64 decode → Hex decode                                        66.0 ┃
┃   Base64 decode                                                     31.9 ┃
┃ ──────────────────────────────────────────────────────────────────────── ┃
┃ hello world                                                              ┃
┃ English · valid UTF-8 · printable 100 % · entropy 2.85                   ┃
┃ 2 steps · result 11 B                                                    ┃
┃                                                                          ┃
┃                          [ Insert ]   [ Close ]                          ┃
┗━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┛
```

  Rows are the candidate recipes (the input as it is is never a row), best
  first, score on the right; under the rule, the highlighted one's result
  (escaped, one line), its properties and size. The help row above the
  buttons says `first 1 MiB examined`, `stopped early: <the report's
  reason>` and `N calls skipped · over the budget` when they apply, and
  while Intensive has the keyboard `Intensive also tries 1-byte XOR keys and
  bit rotations · slower`. Rows carry muted tags before the score (`crib
  ✓`, `file PNG`, the language, `UTF-8`) under a muted `score` header; the
  empty crib, unfocused, reads `text the result holds · any case,
  not a regex` (muted). Inside a block the title names it (`· after step 2
  in fork 1`). With Intensive on, the nothing-found line suggests only a
  crib. States: `Searching…  Esc closes`; `!
  <why>` (`danger`); `Nothing of interest found` / `Try intensive mode, or a
  crib you expect in the result` (with a crib: `No result holds the crib ·
  edit or clear it`).
- **Keys** (status line: `↑↓ choose · Enter insert · type a crib · Tab next
  · Esc close`): typing edits the crib (a new search 250 ms after the last
  edit, the old one cancelled and its reply ignored); ↑↓ / PgUp PgDn /
  wheel choose; `Tab` goes crib → Intensive → Insert → Close; `Space` on
  Intensive toggles it (a new search at once); `Enter` inserts (on Close:
  closes); `Esc` closes and cancels the search.
- **Mouse**: click a row to highlight it, click it again (or double click)
  to insert; click the crib, `[ ] Intensive`, `[ Insert ]`, `[ Close ]`.
- **Insert** puts every step of the candidate, with its arguments, at the
  insertion point as **one undo step**, selects the last one, bakes, and
  toasts `Inserted 2 steps · {transmuter.recipe.undo} goes back`, or, when
  steps follow, `Inserted 2 steps · later steps now run on its result`.
  The empty recipe pane, with some input, adds
  `{transmuter.recipe.suggest} guesses the Input's layers`. Over the
  100-step cap it refuses (`A recipe holds 100 steps`). Nothing is sent.
- **Payload mark**: a `magic` step (the operation, added from the picker)
  is refused in payloads and samples: `⊘ Magic runs in the recipe view
  only`; a payload picker's toast drops its `not for payloads ·` prefix
  so the step and the reason fit (QA-TX17-T8).

## 17. Script steps on the flow canvas (PT-L2, PT-L3) — **build after ST5**

Note, 2026-12-19, no redesign. The flow editor is **approved** as written
in `docs/design/proposals/playtest-L1-flow-editor.md` (PT-L1.1 list
builder, PT-L1.2a graph derivation, PT-L1.2b canvas; decisions 1–5 there).
The python step (`playtest-L2-python-steps.md`, PT-L2.*) and the shell step
(`playtest-L3-shell-step.md`, PT-L3.*) need nothing new from the canvas;
this section only ties them together so the three lanes build one thing:

- **A script step is an ordinary box.** `python` and `shell` are recipe
  steps like any other, so the canvas derives their boxes from `[[steps]]`
  exactly as for `HMAC` (L1 §5: one step = one box, nothing stored). Title
  and meta follow §3.3's rule (defining arguments in the title): `Python ·
  sign.py`, `Shell · jq -r .token` (the command cut in the middle, escaped,
  `Origin::Target`-style untrusted text, since a recipe arrives by share
  string or file), the output size in the box's meta as every box.
- **Its state is a box state, not a new glyph.** The states the L2/L3 rows
  carry (`runs a script`, `not isolated on this machine`, `off · not
  approved` for a step imported from a share string, `needs confirmation`
  before its first run, `untrusted project`) are drawn in the box's meta
  line with the existing tokens (`warn` for not isolated / needs
  confirmation, `text_disabled` for off), and the box keeps the list row's
  `✓ ✗ ○` status glyph. A script box is never `payload-safe` (L2 §4.6).
- **Editing stays in the Step pane.** The canvas edits nothing inside a box
  (L1 §5); the Step pane under the canvas is §3.4's argument form, so the
  L2 §4.7 fields (`Source`, `Timeout`, `Network`, the interpreter line,
  `log · 1 line · show`) and the L3 command field appear there unchanged,
  with `transmuter.recipe.edit_script` and `show_log` on the box's node.
- **Baking.** A canvas with a script box bakes only on
  `transmuter.recipe.bake` (L2 §4.6), and the first run of a new command
  line or changed code opens L3 §4.5's `Run this command?` confirm
  (`[ Cancel ]` default) from the canvas exactly as from the list. Moving a
  script box (drag onto a wire, `canvas.*` actions) is a step move like any
  other and changes no approval: approvals are keyed by the command's
  bytes, not its position.
- **Wires.** A script step has one data input and one output like every
  step (L1 §5 "What does not fit": no second input); a register it reads is
  a dashed wire to its argument field, as for any step.
- **Tree schema.** The box is the canvas's `TreeItem step:<n>` (L1 §5) with
  the L2 §4.7 `Field` children and the `Link log` child (`Log`, untrusted
  text) in the Step pane's region; actions: the step actions,
  `transmuter.recipe.edit_script`, `show_log`, the `canvas.*` moves. None
  is on the agent surface (`Never`): a script runs code on the user's
  machine, and the Apprentice can neither list, cook nor run one (L3 §4.5).
- **Order.** Build after ST5 (user, 2026-12-19: every UI change waits for
  the semantic-tree redesign): PT-L1.2b's canvas and the script steps' UI
  (PT-L2.3, the L3 step's confirm and row from PT-L3.3) land as tree
  builders plus role renderers. The engines (PT-L2.1, PT-L2.2, PT-L3.1,
  PT-L3.3 engine part) are not UI and are not held.
- **Tutorial checklist (script steps on the canvas):** main tutorial none
  · first visit none · live tip none · practice none (the tutorial never
  runs code on the user's machine) · last card/help none (help lists the
  step and canvas actions with their live keys) · data and test not
  needed; the PT-L1.2b canvas brings its own checklist when it is built.

## Tree schema [ST5, built]

PT042-A P6: Input and Output hold the message role's `SearchBox "Find"`
and `Status "Size"` (`message-views.md` §3.3, `transmuter.md` "Find and
replace") while they have bytes.

The recipe workbench's semantic tree (`docs/arch/semantic-tree.md`, D13,
WP-T5; builder `crates/hexe-tui/src/tools/transmuter/recipe/tree.rs`, pinned
by the `tree__transmuter__recipe-*` snapshots in
`tools/transmuter/snapshots/`). Ported as the workbench is (user,
2026-12-17). Nothing here is agent-exposed: every action edits the recipe or
its input. `«…»` is the user's text (an argument, a step summary, a dialog
field).

```text
Window "HEXE"                                                     #root
└─ Place(transmuter) "Transmuter" = "recipe" ctx=transmuter_recipe   #transmuter
   ├─ Dialog "Operations" = "146 of 146" [modal] ctx=transmuter_catalog   #catalog   (the picker, while open)
   │  ├─ TextInput "Search" = «query»                             #search
   │  └─ ListBox "Operations" count={total, first on screen}      #operations
   │     └─ ListBoxOption "Operation" = "Find & replace" [selected?]   #<op id> | #favourite:<op id>   (rows on screen)
   │        │    actions: Add to the recipe
   │        └─ CheckBox "Favourite" = on|off                      #favourite
   ├─ Region "Recipe" = "2 steps"                                 #recipe
   │  ├─ Button "Description" / "Show input" {mouse.transmuter_recipe}   #description, #show-input
   │  ├─ Group "Steps" ctx=transmuter_steps                       #steps
   │  │  └─ List "Steps" ctx=list count=…                         #list
   │  │     └─ ListItem "Step N" = "Base64 decode" — «summary» [selected?, expanded?]   #ordinal:i
   │  │        ├─ Button "Move", CheckBox "On", Button "Edit", Button "Problem"
   │  │        │    {mouse.transmuter_recipe}                     #move, #switch, #edit, #problem
   │  │        ├─ Button "Show the whole value" (a step that ran)  #value
   │  │        ├─ Label "↻ baking" | "not baked yet" (instead, §3.1)  #waiting
   │  │        └─ Button "Move up" | "Move down" | "Take out"     #up, #down, #delete   (the reorder role's; what would change nothing is left out)
   │  ├─ Button "Add step" (no page)                              #add
   │  └─ Group "Arguments" = "step N" ctx=transmuter_args          #args
   │     └─ Field(<kind>) "Find" = «value» [invalid: fill in] {mouse.transmuter_recipe}   #field-k
   │        └─ Button "Previous"/"Next"/"Format"/"Reveal"/"Random"   #prev, #next, #format, #reveal, #random
   ├─ MultilineTextInput "Input" = "8 B" ctx=editor               #input
   │  └─ Button "Show recipe" (decks)                             #show-recipe
   ├─ Document "Output" = "5 B" [read-only] ctx=editor            #output
   │  └─ Toolbar "Output actions" → Cancel | Bake | ‹ | Branch | › | Final | Copy | Text | Hex   #bar/<key>
   ├─ Dialog "Dialog" = «Save recipe as» [modal] ctx=text_input    #dialog   (save, open, rename …)
   │  ├─ TextInput «field» {mouse.transmuter_recipe}               #field-n
   │  ├─ ListItem per library row                                  #rows/ordinal:i
   │  └─ Button "Save" | "Cancel" | CheckBox                       #confirm, #cancel, #check
   └─ Dialog "Suggest recipe" [modal] ctx=text_input               #suggest
      ├─ ListItem per candidate «steps» [selected?]                #candidates/ordinal:i
      └─ Button "Insert" [disabled: none chosen] | "Close" | CheckBox "Intensive" | TextInput "Crib"
```

While the left bar shows the page (§2.1) the catalog is under the bar's
entry instead, with the same rows and actions:

```text
Bar(left) "Rail"                                                  #rail
├─ Button "Places"                                                #transmuter-back
└─ Region "Operations page" ctx=transmuter_recipe                 #transmuter-operations
   └─ Region "Operations" = "146 of 146" ctx=transmuter_catalog   #catalog   (search, operations: as above)
```

Dragging is the role's (`ui/roles/reorder.rs`): `Reorder` holds the state,
`Drop` says what letting go does, `draw_line` and `draw_chip` draw it, and
`moves` gives every item its Move up, Move down and Take out nodes, so any
list whose order the user owns gets the same drags and the same actions.
Target-controlled text: the value line and Output (drawn escaped; the tree
carries no value text, only its button).

Chain: the holder (dialog, then suggest, then picker, then the focused
pane) gives the contexts the pane chain already had. Every click target is
placed as its node with its old press; the picker, dialog and suggest
overlays keep their raw `Overlay` region too (the app finds an open
overlay's rectangle from the raw regions).

## Tutorial checklist

- Main tutorial:  none (the mission teaches Traffic, Recast, insertion points and Scan; Transmuter stays outside it, as today; the tour, tip and practice task below cover the recipe view). TX-T9 adds none: `Transmute with recipe…` is a selection verb found where Pipe to shell… is (the editor menus' `Selection ▸`, the Quick Cast menu's last row, the palette); the Ritual `Saved recipe` rule and the insertion dropdown's `Checks with recipe ▸` sit in surfaces whose tour and steps already teach them, and the mission uses no recipe. TX-T10 adds none: a plugin operation is one more picker row (marked `◇ <plugin>`) and only exists once the user loads a plugin from Extensions; no tour card, tip, practice task or last-card row. TX-SHELF adds none for the same reason
- First visit:    Transmuter recipe view (`tours.toml` id `transmuter-recipe`, shown the first time the recipe view is shown, instead of the panels view's card; one card, `tour.md` §11): lit `button:transmuter.show_recipe` (the classic strip's tab) / fallback `region:context line` · "A recipe's steps run on Input as you change it. `{transmuter.recipe.add_op}` adds one; drag a step to move it, or out of the recipe to remove it." [TX-SHELF] (built, §13; `on_selection` is a selection verb since TX-T9, not taught on the card)
- Live tip:       the panels view reaches three transforms for the first time → `A chain you use again can be a recipe: {transmuter.recipe.from_panels}.` (short: `Make it a recipe: {transmuter.recipe.from_panels}.`). TX-T17 adds one: the recipe view shows an empty recipe over some input (a rising edge, `tips.toml` id `transmuter-suggest`) → `Unknown encoding? {transmuter.recipe.suggest} guesses the layers.` (short: `Guess the layers: {transmuter.recipe.suggest}.`); no tour card, practice task or last-card row for Suggest (it is in the palette and both Recipe menus, and the tip names it where the question arises)
- Practice:       "Turn the prefs cookie dark with a recipe" (the example project's `prefs` cookie, `eyJ0aGVtZSI6ImxpZ2h0In0=`) · hint: `Send the prefs cookie to a recipe: decode, light → dark, encode.` · done when: `recipe output is` `eyJ0aGVtZSI6ImRhcmsifQ==` (a check added to `tour.md` §6.2 by this item: the recipe view's last completed bake equals the bytes, final output, not a preview)
- Last card/help: none on the last card; help and palette list every `transmuter.recipe.*` action from the live keymap (no hand-written row)
- Data and test:  the tour card, the tip and the practice task are in the tutorial data (`tours.toml`, the tips table, the practice list) and the tutorial test passes (the tour's anchor resolves at 80×24 and 160×45 in both shells; the practice check is performed headlessly by building the three-step recipe through `transmuter.recipe.add.*` actions and by mouse via double clicks on the Operations page)
