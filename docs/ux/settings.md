# Settings spec (J5 Settings editor; J2 keymap editor; slot for K7)

Owner: ux-engineer. Status: **built** (`67fa608`, `f34b97d`), reviewed
at `cdbb9b2` (§16). Spec written at `3aea86a`. Keymap editor (J2) built,
§11.1.1.
J5 turns the Settings tool from a placeholder into an editor for
`config.toml`. Interaction rules: `interaction.md`. Shell rules (grid,
decks, hints, toasts, empty states, dialogs): `shell.md`. Colours:
`theme.md`. What every key means: `docs/CONFIG.md`. This file records
only what is specific to Settings.

## 1. Purpose and principles

Settings edits **your `config.toml`** in place, one key at a time. The
file remains the source of truth. Settings is just another editor of it,
like vim. Five rules follow from that:

1. **One write per committed change, then hot reload.** There is no
   Save button and no unsaved state (§6).
2. **Same validation as load.** A write is allowed only when the
   resulting file loads with no error and **no new warning**. The
   messages are the loader's own, produced by the same code (§5).
3. **The file is never reformatted.** `toml_edit` changes only the
   bytes of the edited key. Comments, order, blank lines, inline tables
   and dotted keys stay as written (§6.3).
4. **The file can always win.** An edit made outside hexe in the
   meantime is never silently overwritten (§7).
5. **Settings never makes hexe less safe by accident.** Values that
   weaken a security property ask first (§5.4). Secrets are masked (§4.8).

Vocabulary: a **section** is a `config.toml` table shown as one entry in
Sections (`[mouse]` is *Mouse*). A **setting** is one key. A setting is
**set** when your file contains the key (whatever the value) and
**default** when it does not. *Reset to default* removes the key. The
UI never writes a default value explicitly (CONFIG.md: "your file only
needs the keys that differ").

## 2. Place in the shell

- `ToolId::Settings` stays the **last tool** (14). It is reached from the tab
  bar, the palette (`Go to Settings`) and the new palette action `Open
  settings for this tool` (§10). There is no default chord (open question 9).
- Tool context `[settings]` (modified chords only). Pane-kind contexts
  `[settings_sections]` and `[settings_fields]` hold the bare keys
  (`interaction.md` §3 rule 2). Single-line inputs push `[text_input]`.
  New chains go into `keymap::KNOWN_CHAINS`:
  `global > settings > settings_sections > list`,
  `global > settings > settings_fields > list`,
  `global > settings > settings_fields > text_input`.
- The placeholder's `Split::Rows(&[40, 60])` is replaced (§3).

## 3. Layout

Two panes in reading order: **Sections** (left) and **Settings**
(right). The Sections column has a fixed width: `clamp(18, 24 %, 26)`
cells including borders. At 80 columns it is 20 cells. A percentage
alone would waste 50 cells of list at 200 columns. Below 80 columns
the two panes **share one deck slot** (`shell.md` §1 Decks), because
a stacked Sections pane at 60×16 would leave the Settings pane 5 rows.

### 3.1 80×24 (design target)

```
 Dashboard  Proxy  Recast  Ritual  …  Extensions │Settings│          ◆ acme
┌ Sections ────────┐┏ ▸ Mouse · [mouse] ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┓
│ ! Problems     1 │┃                                                          ┃
│                  │┃   Double-click         400 ms                    50–2000 ┃
│   Proxy          │┃ ▸ Scroll lines       • 5 lines                     1–100 ┃
│   Display     •1 │┃   Hover highlight      [x] on                            ┃
│ ▸ Mouse       •1 │┃                                                          ┃
│   Clipboard      │┃                                                          ┃
│   Editors        │┃                                                          ┃
│   Render      •2 │┃                                                          ┃
│   Oracle   │┃                                                          ┃
│   Jobs           │┃                                                          ┃
│   Findings       │┃                                                          ┃
│   Wordlists    3 │┃                                                          ┃
│   Logging        │┃                                                          ┃
│ ── read-only ──  │┃                                                          ┃
│   Tools        1 │┃                                                          ┃
│   Actions      2 │┃                                                          ┃
│   Project        │┃                                                          ┃
│   Keymap         │┃ [mouse] scroll_lines ────────────────────────────────────┃
│   Files          │┃ Lines scrolled per mouse-wheel notch                     ┃
│                  │┃ Default 3 · set in config.toml:14 · [ Reset to 3 ]       ┃
└──────────────────┘┗━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┛
 Settings › Mouse │ Intercept off │ ◆ acme  Right more · Del reset · ^P palette
```

**Sections pane.**
- Order: `Problems` first, and only while there is one (§8). Then the
  editable sections, ordered by how often they are changed: Proxy, Display
  (`[ui]`), Mouse, Clipboard, Editors, Render, Oracle, Jobs,
  Findings, Wordlists, Logging. After a `── read-only ──` separator
  (`border` colour, not selectable) come Tools (`[tools.*]`), Actions
  (`[[actions]]`), Project, Keymap (the J2 slot, §11) and Files.
- Right-aligned count, `text_muted`: `•N` is the number of keys set in that
  section. Wordlists, Tools and Actions show their entry count. Problems
  shows its count in `warn` (`danger` when one of the problems is an error).
- Selecting a row (keys or click) shows that section at once. `Enter` or
  `→` moves focus to Settings.

**Settings pane.** Its title is `<Section> · [table]` (`Render ·
[render]`), plus `· restart` when every key in the section applies only
at startup. Each row has a fixed grid:

```
cell 1      ▸ selection marker (accent)
cell 3..    label, column width = longest label in the section, 12..=24
then        1 space, then `•` if set (`text`), `✗` invalid (danger), `!` warning (warn), else space
then        1 space, then the value widget (§4)
right edge  range or choice hint, `text_muted`, 1 cell of padding; dropped first when narrow
```

- Values that are **set** are drawn in `text`. Default values are drawn in
  `text_muted`. The `•` repeats this without colour.
- Sub-tables are drawn as headings inside their section (`Renderers ──`,
  `Chromium ──`, `PDF ──`, `Limits ──` under Render). They are not separate
  sections, so the Sections list fits 20 rows.
- **Doc footer** (bottom 3 rows, separated by a rule in `border`
  colour that names the key): the key path, the one-line doc, then `Default
  <v>`, the source (`set in config.toml:14` / `default` / `◆ set by project
  acme`), when it applies (`applies now` / `restart`), and the `[ Reset
  to <v> ]` button when the key is set. Parts are dropped from the end
  when they do not fit, but the button stays: it is the mouse path for
  reset.

### 3.2 200×60

At 140 columns and wider, the one-line doc becomes a **fourth column**
on every row, `text_muted`, starting 3 cells after the range hint. The
footer then shows the full CONFIG.md paragraph for the selected key,
word-wrapped to at most 6 rows. The sketch is cut at 130 columns:

```
┌ Sections ──────────────┐┏ ▸ Jobs · [jobs] · restart ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┓
│ ! Problems           1 │┃                                                                                                      ┃
│                        │┃   Max concurrent        4                           1–64   Jobs running at once, over all hosts      ┃
│   Proxy                │┃ ▸ Per host            • 2                           1–16   Jobs at once against the same host        ┃
│   Display           •1 │┃   Min interval / host   0 ms                   0–3600000   Least time between starts on one host     ┃
│ ▸ Jobs              •1 │┃   Timeout               3600 s                  0–604800   A longer job is stopped; 0 never          ┃
│                        │┃   Kill grace            3000 ms                100–60000   SIGTERM, then SIGKILL after this          ┃
│                        │┃   Scrollback            5000 lines            100–100000   Output lines kept per job                 ┃
│                        │┃   Temp dir              unset · system temp ✓              Where job directories are made            ┃
└────────────────────────┘┗━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┛
```

### 3.3 60×16 (minimum): one deck slot

```
┏ Sections │ ▸ Settings · Mouse ━━━━━━━━━━━━━━━━━━━━━━━━━━━┓
┃                                                          ┃
┃   Double-click       400 ms                      50–2000 ┃
┃ ▸ Scroll lines     • 5 lines                       1–100 ┃
┃   Hover highlight    [x] on                              ┃
┃                                                          ┃
┃                                                          ┃
┃                                                          ┃
┃                                                          ┃
┃                                                          ┃
┃                                                          ┃
┃                                                          ┃
┃ Lines scrolled per wheel notch · default 3               ┃
┗━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┛
 Settings │ Intercept off           Right more · ^P palette
```

```
┏ ▸ Sections │ Settings · Mouse ━━━━━━━━━━━━━━━━━━━━━━━━━━━┓
┃ ! Problems                                             1 ┃
┃   Proxy                                                  ┃
┃   Display                                             •1 ┃
┃ ▸ Mouse                                               •1 ┃
┃   Clipboard                                              ┃
┃   Editors                                                ┃
┃   Render                                              •2 ┃
┃   Oracle                                           ┃
┃   Jobs                                                   ┃
┃   Findings                                               ┃
┃   Wordlists                                            3 ┃
┃                                                          ┃
┗ ↓ 8 more ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┛
 Settings │ Intercept off          Enter open · ^P palette
```

- The deck shows whichever pane has focus. `Enter`/`→` in Sections flips
  to Settings; `Esc`, `←` on a row without a value to step, and
  `Shift+Tab` flip back. Either title in the border is a click target.
- The footer shrinks to **one row** (`<doc> · default <v>`), then to just the
  doc, and is hidden when the pane has fewer than 6 content rows.
- Range hints are dropped before values are cut. Chip groups collapse to
  the cycler (§4.2) when they do not fit.
- Below 60×16 the shell's `Terminal too small` screen applies.

## 4. Field widgets

Each setting has one widget kind, taken from the schema (§9). In every widget
the value can be read without colour.

### 4.1 Bool

`[x] on` / `[ ] off`. The word is always written. `Space` or `Enter`
toggles; `→` sets on, `←` sets off. A click on the box or the word toggles
it. Each toggle is one write.

### 4.2 Enum: chips or cycler

- **Chips** when all choices fit on the row: `[interactsh]  none`. The
  current value is `[bracketed]` in the active-sub-tab style (`theme.md`
  §5), the others are `text_muted`, and choices are separated by 2 spaces.
  This is the same chip vocabulary as Findings' status row.
- **Cycler** when they do not fit: `‹ kitty ›` with the hint `1 of 5`
  (position of the value) at the right edge. `‹` and `›` are click
  targets.
- `→`/`←` select the next/previous choice and stop at the ends (no
  wrap-around, so holding a key does not loop through every theme).
  `Space` selects the next choice and does wrap. `Enter` opens a **value
  menu**, an anchored context menu that lists every choice with a
  one-line doc (`halfblocks   Unicode half blocks; work everywhere`).
  This is how users find out what each value means without leaving hexe.
- A choice that is not available in this build is listed in
  `text_disabled`, with the reason in the menu row (`ratatui-image · not
  in this build`). Stepping skips it. Picking it in the menu does nothing
  and the reason stays shown.
- **Value not in the list** (`theme = "sepia"`, which loads with a warning
  and means `auto`): the file's value is shown as an extra chip, with
  `!` in the marker cell: `! [sepia]  auto  dark  light  ansi`. Below the
  row is the loader's warning, `[ui] theme \`sepia\` is not auto, dark,
  light or ansi; using auto`, in `warn`. Stepping away from it is
  allowed, and a write that removes a warning is always allowed.
- **Aliases** (`key_labels = "full"`, the legacy `[render] graphics`):
  the row shows the canonical choice, and the footer says `written as
  full (an alias)`. A change writes the canonical value; for
  `graphics` it also removes the old key. The footer says so before
  the change.

### 4.3 Number with range

`400 ms` with the unit (`ms`, `s`, `lines`, `MiB`, `B`, `px`, none) and
the range hint `50–2000`. A value with a special meaning names it:
`0 s · never` (Jobs timeout), `0 ms · no gap`.

- `→`/`←` step by the schema step: 1 by default, 50 for `double_click_ms`,
  0.05 for the similarity. `Shift+→`/`Shift+←` step ×10. Steps stop at
  the range ends. A run of steps on the same key is written **once, 300 ms
  after the last step**, and counts as one undo entry. The row shows `…` in
  the marker cell until the write lands.
- `Enter`, a double click, or typing a digit, `-` or `.` opens an
  inline input on the value (§4.9). A typed digit opens the input
  prefilled with that digit.
- The wheel **never** changes a value. It scrolls the pane, so scrolling
  through settings cannot change them.
- `[render.chromium] viewport` is `auto` or a number: chips `[auto]
  pixels…`. Choosing `pixels…` opens the number input (320–2560).

### 4.4 String

The value is shown as written. Control and invisible characters are shown
as `\xNN` / `\u{…}` escapes in the `escape` style, as in the editor, so a
hidden character in a command line is visible. A long value is cut in the
middle with `…` (both ends identify it). Unset is shown as `unset` in
`text_muted`, plus the effective fallback where there is one: `unset ·
searches PATH`, `unset · uses default`. `Enter` or a double click edits
it inline.

### 4.5 Path

Like a string, plus a **status** after the value: `✓` (exists, of the
right kind), `! not found`, `! not a directory`, `! not a file`. The
check is a `stat` done off the UI thread, because a network mount can
block. It runs again when the row is shown and after each edit. Until
it answers nothing is shown, never a spinner. `~` stays as written; the
footer shows the expanded path. A missing path is **not** an error,
because the loader does not reject it: the status warns and the write
goes ahead.

### 4.6 Key → value map (Wordlists, editor templates)

*Wordlists built in L3* (`tools/settings/tests/wordlists.rs`, snapshots
`settings_wordlists{,_adding}_{80x24,200x60}`): listed with the editable
sections, between Findings and Startup; rows sorted by name with the
§4.5 status; Enter edits the path inline, Del removes the entry (one
write, undoable), `+ add wordlist` turns into `name [▏ ]`, then `<name> =
[▏ ]`; a name that exists (`common already exists`) or breaks the rule
(`a name is 1-64 of a-z 0-9 _ -`) and an empty path (`Type the wordlist's
path`) are refused under the row. The footer reads `[wordlists] <name>`,
the expanded path when it starts with `~`, and `used by <action ids>` (or
`no action uses it`). Status hints: `Enter edit · Del remove`. Rename is
not built (type the new name with `+ add wordlist`, then Del the old).
Editor templates stay read-only.

Each entry is its own row: `common   ~/wordlists/…/common.txt ✓`. The
label column holds the name and the value widget is a path (Wordlists) or
a string (templates). The last row is `+ add wordlist` (`+ add template`)
in `accent`.
- `Enter` on an entry edits its value. `Del` removes the entry (one write,
  undoable, no dialog). If an action uses that wordlist, the footer says
  `used by smb.nxc.spray` before the user deletes it.
- `Enter` on `+ add …` opens a two-step input: name, then value. A name
  that already exists is refused inline (`common already exists`). Names
  follow the loader's rule.
- Rename is in the row menu and the palette (`Rename wordlist…`). It is
  written as one edit (remove + insert) and keeps the entry's comment.
- **Tab completes the path (playtest K4).** In the path field of `+ add
  wordlist` and of an entry being edited, `Tab` completes what is typed:
  the longest common prefix of the matches goes into the field, a directory
  gets its `/`, `~` and `~/` are the home directory, and with several
  matches a short list of names is drawn under the row (the same list as
  the Target import prompt: as many as fit, then `… N more`). The lookup
  runs off the UI thread (the engine's path completion, the one the import
  prompt uses); the field stays editable while it runs and an answer for
  text that has changed since is dropped. A click on a listed name
  completes with it.
  **The way out:** `Shift+Tab` always leaves the field. `Tab` leaves too
  when there is nothing to complete: the field is empty, or the last `Tab`
  found no match for this text. Leaving by either key ends the input as a
  click elsewhere does (§4.9: an edited path is saved if valid; a new
  wordlist is dropped with the toast `New wordlist dropped · not
  saved`), and then the focus moves to the other pane: the field never
  stays open without the focus (QA-2916). This holds for every inline
  input of §4.9, not only paths. The hint line
  under the field says so: `Tab completes, else moves on · Shift+Tab out ·
  Enter saves · Esc drops`. (The longer `Tab completes (or moves on if
  nothing matches)` does not fit the pane at 80 columns beside `Shift+Tab
  out`, so this shorter true form is used at every width. At 80×24 the
  line ends after `Shift+Tab out`; `Enter` and `Esc` are on the status
  line there.)
  Tree schema (rule 10): the path field is the row's `input` child; while
  names are listed it has a `candidates` child of role `list`, each name a
  `option` child (target of `mouse.settings_path_pick`; the names are file
  names from the user's disk, drawn escaped). Completion reads directory
  names only and writes nothing.

### 4.7 String list (ordered)

The first editable users are `[tools.<id>] args` and `version_args`
(once Tools become editable, open question 6) and later J2's chord
lists. In J5 the widget is only used read-only, in the Tools section.
Each element is an indented sub-row, `    1  --version`, followed by `    + add`.
`Enter` edits an element, `Del` removes it, and `Alt+↑`/`Alt+↓` move it.
The menu has the same three. The summary row reads `3 items`.

### 4.8 Secret (Oracle `token`; keychain later)

- Hidden: `•••••••• set` (always 8 bullets, so the length is not shown) or
  `unset`. Hint `v show` at the right edge; a click on it toggles.
- `v` (or the click) reveals the value **on this row only**. It hides again
  when the selection leaves the row, the user switches tools, the
  terminal loses focus, or after 30 s. Revealed, the row reads
  `s3cr3t-value · v hide`.
- Editing: `Enter` opens an input whose characters are drawn as `•`
  unless the row is revealed. Paste is accepted. The typed text is never
  echoed in a toast, the footer, a hint or the log.
- `Ctrl+C` and *Copy value* work only while the value is revealed.
  Hidden, they toast `Token hidden · v shows it first` (31).
- An undo entry for a secret holds the old value in memory only, never
  on disk, and its toast says `Undid Token` with no value.
- K7 moves the token to the OS keychain (`hexe_core::creds`). The
  widget is the same; only the footer's source changes (`stored in the
  keychain`).

### 4.9 Inline input (strings, numbers, paths, secrets)

```
┃   Double-click         400 ms                    50–2000 ┃
┃ ▸ Scroll lines       • [0▏               ]         1–100 ┃
┃     0 is out of range 1..=100                            ┃
┃   Hover highlight      [x] on                            ┃
```

- A single-line `[text_input]` in place of the value, with the caret
  `▏`. Readline motions as everywhere else.
- **Live validation**: each keystroke runs the schema's own check, and the
  loader's message appears on the row below in `danger`. The row below is
  inserted, so the rows under it move down by one.
- `Enter` commits. If the value is invalid, nothing is written, the input
  stays open, and the message stays.
- `Esc` cancels and restores the value that was shown.
- Clicking another row or pane commits if the value is valid. If it is
  invalid, the edit is dropped with the toast `Not saved · <message>`, cut
  to 44 cells. If the value needs confirmation (§5.4), the edit is
  dropped with `Not saved · Enter asks first` (28). Open question 3
  covers the alternative.
- Status hints while open: `Enter save · Esc cancel`.

### 4.10 Button rows

Buttons sit on their own row: `[ Check server ]` (K7) or `[ Open
config.toml ]`. `Enter` or a click runs it, and the result appears on
the same row after the button (`✓ reachable · 120 ms` in `ok`, `✗
<cleaned error>` in `danger`). These are the only rows that do not
edit a value.

### 4.11 Read-only rows

Read-only rows use `text_muted` for the value and show `read-only` as
the hint. `Enter`, `Space` and the arrows do nothing and toast `Read-only
here · Ctrl+E opens config.toml` (41). Copy still works.

## 5. Validation

### 5.1 One rule

On commit, the worker builds the **candidate file text** (the current
file plus this one edit), then runs `config::from_sources` on it with the
current `keymap.toml` and `theme.toml`. That is the same function the
loader and the watcher use. The edit is written only if that returns
`Ok` and its warnings are a subset of the current warnings. So:

- Settings can never write a file that hexe would refuse at the next
  start.
- Settings never adds a warning. It can remove one, so fixing a bad value
  or deleting an unknown key is always allowed.
- `[[actions]]` and `[tools.*]` checks (which reject the whole file)
  are covered without any special code.

The live check while typing (§4.9) uses the schema's per-key validator,
for instant feedback. That validator calls the same functions as the
deserializers (`in_range` and its constants, `normalize_server_url`, the
editor command splitter, render's `clamp`/fallback). Both paths therefore
produce **the same text**. A test asserts this for every
key: for one bad value per key, the live message equals the loader's
message with its `config.toml:L:C: ` prefix removed.

### 5.2 Copy (the loader's words)

| Kind | Inline message (as the loader writes it) |
|---|---|
| Range (serde sections) | `0 is out of range 1..=100` |
| Type | `invalid type: string "three", expected i64` |
| Socket address | the `SocketAddr` parse error, e.g. `invalid socket address syntax`. The row hint reads `ip:port` |
| Render hard maximum | `500 is over the hard maximum 20` (the loader's `[render] pdf.max_pages = 500 is over the hard maximum 20; using 20`, without the key and the `; using …` tail: the row already names the key, and Settings does not clamp, it refuses) |
| Render not allowed | the loader's fallback warning without its `; using …` tail |
| Unknown enum value (`[ui] theme`) | the loader's warning, shown under the row (§4.2) |
| Editor command | the loader's unbalanced-quote warning |
| Server URL | `normalize_server_url`'s message |
| Map name taken | `<name> already exists` (Settings' own; the loader has no equivalent) |

The range hint uses an en dash (`1–100`) because it is a label. The
message keeps `1..=100` because users search for it and find it in the
log. The two forms are allowed to differ (open question 4).

### 5.3 Cross-field requirements

Where the loader accepts a combination but the feature cannot work
(`backend = interactsh` without `server_url`), the section shows a `warn`
row under the dependent field (`! interactsh needs a server URL`). The
row never blocks a write. A user filling in a form one field at a time must
not hit a write that is refused because a later field is still empty.

### 5.4 Values that weaken safety ask first

A write that **lands on** one of these values opens a dialog first. The
trigger does not matter: a step, `Enter`, a chip click, the menu or Undo.

| Setting | Asks when | Title | Affirmative |
|---|---|---|---|
| `[proxy] listen` | the IP is not loopback | `Listen on 0.0.0.0:8080?` (the typed address) | `Listen there` |
| `[proxy] upstream_tls_verify` | it goes from `true` to off (`false` is the default since playtest B1, so this is also a reset or a write that removes the key; turning it on never asks) | `Stop verifying upstream certificates?` | `Stop verifying` |
| `[upstream_proxy] allow_unchecked_names` | `true` | `Let names through unchecked?` | `Allow` |
| `[oracle] accept_invalid_certs` | `true` | `Skip Oracle certificate checks?` | `Skip checks` |
| `[oracle] server_url` | `http://` and the host is not loopback | `Use plain http for Oracle?` | `Use http` |
| `[render] allow_tmux_passthrough` | `true` | `Let ratatui-image change tmux?` | `Allow` |

- The body is the consequence, taken from CONFIG.md and `oracle.md`
  §12.1 (for example, `Anyone who can reach this machine on port 8080 can
  use your proxy, and their traffic lands in your history. Only on
  networks you trust.`). It is word-wrapped and left-aligned, like
  the consent dialog.
- **`Cancel` is the default. There are no letter accelerators**, because
  these choices weaken security and must not be confirmed by a stray key
  (the same reasoning as `oracle.md` §12.2). There is no input grace:
  the user started the change. Key line: `Tab, Enter <verb> · Esc
  cancels`.
- Moving back to the safe value never asks. Reset to default never asks
  where the default is safe, which is every guarded key but one:
  `upstream_tls_verify` is off by default (playtest B1), so a reset or a
  toggle that takes it from `true` to off asks like any other way there. A
  write that changes nothing in effect (dropping an explicit `false`, or
  undoing that) never asks. With verification off by default the row shows
  the `!` and the consequence line from the first start; that is intended.
- While the value holds, the row's marker cell shows `!` in `warn`, and the
  footer repeats the consequence in one line.

## 6. When a write happens

### 6.1 Recommendation: commit per field

Each committed change is written at once: a toggle, a chip, `Enter` in an
input, a remove, a reset, or a debounced step run (§4.3). There is no
Save button, no dirty state and no "unsaved changes" question on quit or
tool switch.

Why commit per field rather than an explicit save:
- hexe already applies `config.toml` on save (hot reload). With a staging
  area, the screen would show values that are not in effect, which makes
  two truths to explain. With per-field writes, what Settings shows is
  what is in effect (or, for `restart` keys, what will be).
- The conflict window shrinks to one key and a few milliseconds (§7).
  With staging, minutes of unsaved edits would collide with a vim session
  on the same file.
- Nothing is lost on a crash, quit or project switch, and the quit dialog
  needs no new line.
- In comparable tools, settings apply immediately too. The only part that
  "saves" is project/user option files, which hexe does not need.
- The cost (several writes for related fields, e.g. Oracle
  backend + URL + token) is harmless. Each write is atomic and
  validated, cross-field gaps only warn (§5.3), and Oracle is read at
  startup anyway.

The alternative (explicit `Ctrl+S` with a dirty marker per field) stays
open question 1. Everything else in this spec works with either.

### 6.2 The write pipeline (off the UI thread)

1. The UI sends `SettingsEdit { file: Config, path: ["mouse"], key:
   "scroll_lines", op: Set(value) | Remove, expect }`. `expect` is the
   key's raw value as the UI last saw it (`None` = absent). It goes to
   `EngineHandle::save_settings`, which returns a `RequestId`.
2. One worker, one write at a time. Queued edits for the same key collapse
   to the newest, so a fast run of steps is one write. Render's existing
   "Save … as default" writes go through **the same queue** (generalise
   `engine::render::write_values` into `config::edit`). Two writers of
   one file must never race each other.
3. In `spawn_blocking`: read (1 MiB cap, UTF-8, regular file, symlink
   followed, a dangling link refused: everything `write_values` already
   does), parse with `toml_edit`, compare the key's current value with
   `expect` (§7), apply the edit, dry-run the load (§5.1), and write
   atomically (temp file in the same directory, `sync_all`, rename,
   permissions kept). A new file is created `0600`.
4. Answer: `EngineNotice::SettingsSaved { request, result }`, where
   `result` is `Ok(Saved { line })` or one of `Conflict { now }`,
   `Invalid(ConfigError)`, `Unparseable(String)` or `Io(String)`.
5. **The UI then asks for a reload** instead of waiting for the watcher.
   The watcher does not see a write through a `config.toml` symlink into
   another directory (CONFIG.md), or when the watch failed. The
   watcher's `Sources` comparison makes the duplicate reload a no-op. The
   generic `Config reloaded` toast is suppressed for a reload whose
   `config.toml` text equals the text Settings just wrote. The save toast
   (§6.4) is the feedback.

### 6.3 What `toml_edit` must keep

These are requirements, each with a test.
- Bytes outside the edited key are unchanged (test: a line diff touches
  only the key's lines).
- **Replacing a value keeps its decor.** The trailing `# comment` on the
  line and the leading comment lines survive. Today's `write_values` does
  `at[key] = toml_edit::value(..)`, which drops the old item's decor.
  Fix that when generalising, with a regression test.
- A key in an inline table (`mouse = { scroll_lines = 3 }`) or a dotted
  key (`mouse.scroll_lines = 3`) is edited where it is.
- A new key goes at the end of its table if the table exists. Otherwise
  a `[mouse]` (or `[render.pdf]`) header is added at the end of the
  file.
- Remove: the key and its own line go, the comment lines above it stay,
  and an emptied table header the user wrote stays (open question 5).
- The first write to a missing `config.toml` creates it with one header
  comment: `# hexe settings. Only keys that differ from the defaults;`
  `# see hexe --print-default-config for every key.` CONFIG.md's "hexe
  never creates them for you" gets "unless you change a setting in the
  Settings tool" (docs touch-up with the build).

### 6.4 Feedback

| When | Toast (≤ 44) | Level |
|---|---|---|
| saved, applies now | `Saved <Label> · Ctrl+Z undoes`, then `Saved <Label>` if that is too long, then `Saved` | Success |
| saved, `restart` key | `Saved · applies on next start` (29) | Success |
| first write created the file | `Created config.toml · see Files` (31) | Success |
| reset | `Reset <Label> · Ctrl+Z undoes` (same fallbacks) | Success |
| undo | `Undid <Label>` / `Nothing to undo` | Info |
| conflict (§7) | `Not saved · config.toml changed meanwhile` (41) | Warn |
| write failed | `Not saved · <reason>` (`permission denied`, `disk full`), cut | Error |
| refused by validation on commit | (no toast: the message is inline) | |

A row with a pending write shows `…` in its marker cell. A row whose last
write failed shows `✗ not saved: <reason>` under it until the next
attempt. A `restart` key that changed this session shows `restart to
apply` in `warn` as its hint, and its Sections entry gets a `↻`.

### 6.5 Undo

`Ctrl+Z` in `[settings]` (and *Undo last change* in the row menu and the
palette) undoes the last Settings write of this session. It writes the
previous raw value back, or removes the key if it was absent before,
through the same pipeline with the same `expect` check, so undo cannot
clobber an outside edit. The stack holds 50 entries and is not
persisted. There is no redo in v1. Undoing onto an unsafe value asks first
(§5.4). Writes made outside Settings (vim, Render's Save as default) are
not on the stack.

## 7. Edits outside hexe, and conflicts

Settings always shows the **last loaded** config. Edits outside hexe
arrive through hot reload and simply re-render the rows. The selected
row's footer adds `changed outside hexe at 14:02:11` once.

A conflict exists only **per key**: someone else changed *this* key
between the time the UI showed it and the time the worker writes it.
Edits to other keys in the same file are not conflicts and are kept,
because each write is a read-modify-write of the current file.

```
┃   Double-click         400 ms                    50–2000 ┃
┃ ▸ Scroll lines       • [7▏               ]         1–100 ┃
┃   ! Changed in config.toml to 5 meanwhile                ┃
┃     Enter overwrites with 7 · Esc keeps 5                ┃
┃   Hover highlight      [x] on                            ┃
```

- **Input open, reload changes that key:** the input keeps the user's text,
  and the `warn` block above appears at once. `Enter` writes with `expect`
  set to the new value, an explicit overwrite. `Esc` closes the input,
  and the row shows the file's value.
- **Write refused by `expect`** (the change came in after the UI's
  last reload, before the write): the toast from §6.4, then the same block,
  with the input reopened on the user's value.
- A one-shot change (toggle, chip, reset) that hits a conflict is not
  retried. The row shows the file's value and the Warn toast. The user
  repeats the change if they still want it.
- There is a residual race: an outside write in the few milliseconds
  between the worker's read and its rename is lost, the same as with any two
  editors. This is accepted and documented. The watcher's reload then
  shows the result.

## 8. Errors in the file

These states appear after a hot reload that failed (the last good config
stays active) and, since playtest #6, at startup: a file that does not load
then runs on its built-in defaults and the banner reads `The built-in
defaults are in use` / `Showing the built-in defaults, read-only · fix the
file and it reloads` instead of "last good settings". Settings shows it,
together with the problem.

**As built (QA-2320, 2026-11-20):** at startup the first frame opens a
dialog `Config file not loaded` naming the file, line and column, what HEXE
did and how to fix or reset (move the file aside, or `--config-dir` an
empty directory), with `[ Open Settings ]` (Settings › Problems) and
`[ Continue with defaults ]` (Esc). The broken file is never written: Settings
edits are refused while it does not load (except the edit that fixes the bad
value, §8.2), and so are layout saves, Render's "Save as default" and the
first-start writes. The watcher picks the file up as soon as it loads (a
`… loads again · applied` toast); a reload that still has only the files that
were already on their defaults applies the rest. Only broken built-in
defaults still refuse to start.

### 8.1 The file does not parse (TOML syntax, unreadable, not UTF-8, > 1 MiB, not a regular file)

```
┏ ▸ Mouse · [mouse] · read-only ━━━━━━━━━━━━━━━━━━━━━━━━━━━┓
┃ ✗ config.toml:12:5: expected `=`, found newline          ┃
┃   The file does not parse, so hexe will not rewrite it.  ┃
┃   Showing the last good settings, read-only.             ┃
┃                                                          ┃
┃   [ Open config.toml ]  [ Copy path ]                    ┃
┃                                                          ┃
┃   Double-click         400 ms                    50–2000 ┃
┃   Scroll lines       • 5 lines                     1–100 ┃
┃   Hover highlight      [x] on                            ┃
┃                                                          ┃
┃                                                          ┃
┃                                                          ┃
┃                                                          ┃
┃ Fix the file and save; this pane follows the reload      ┃
┗━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┛
```

Every section is read-only and carries this banner. The error is the
`ConfigError` text with the config dir shortened to `config.toml`.
Problems lists it first. The writer would refuse anyway (`write_values`
never rewrites a file it cannot parse). The banner says why, so the
refusal is not a surprise.

### 8.2 The file parses but a value is invalid (wrong type, out of range, a bad `[[actions]]` entry)

```
┏ ▸ Mouse · [mouse] ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┓
┃ ✗ config.toml:5:16: invalid type: string "three",        ┃
┃   expected i64                                           ┃
┃   The last good settings stay active · fix this value    ┃
┃                                                          ┃
┃   Double-click         400 ms                    50–2000 ┃
┃ ▸ Scroll lines       ✗ "three"                     1–100 ┃
┃     invalid type: string "three", expected i64           ┃
┃   Hover highlight      [x] on                            ┃
┃                                                          ┃
┃ ! colour               unknown key · ignored         Del ┃
┃                                                          ┃
┃ [mouse] scroll_lines ──────────────────────────────────  ┃
┃ Lines scrolled per mouse-wheel notch                     ┃
┃ Default 3 · Enter fixes it · Del removes the value       ┃
┗━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┛
```

- The error's location is mapped to a key through `toml_edit` spans. That
  row shows the **raw file text** with `✗`. The pane opens on this
  section with that row selected when the user arrives through
  Problems.
- **The broken row is editable**: `Enter` fixes it and `Del` removes it.
  By the rule in §5.1, a write that makes the file load is allowed. Edits
  to other rows are refused with the inline message `Fix config.toml:5:16
  first`, because the dry run still fails. If the error is in
  `[[actions]]` (not editable here), only `[ Open config.toml ]` helps,
  and the banner says so.
- **Unknown keys** appear at the end of their section as `!` rows,
  `colour   unknown key · ignored`. `Del` removes the key from the file:
  one write, undoable, no dialog. Unknown top-level tables are listed in
  Problems. The `render.chromium.no_sandbox`-style isolation keys show the
  loader's own explanation.

### 8.3 Problems section

Problems is a list of every `ConfigError` and `ConfigWarning` of the
last load, for all three files, newest load only. Each row has the
level glyph, `file:line` and the loader's message. `Enter` jumps to the
setting when the problem maps to one (§8.2). Otherwise (a keymap or
theme warning) it offers `[ Open keymap.toml ]`. Problems is hidden
while it is empty. Its count is the sum of the rows, and its colour
follows the worst level.

### 8.4 Other failures

- **Write failed** (read-only `--config-dir`, permissions, disk full): see
  §6.4. After a failure that means every write will fail (`EACCES`,
  `EROFS`), the pane title gains `· read-only (permission denied)` until
  a later write succeeds.
- **Watching failed** (`ConfigError::Watch`): Files shows `! not watching:
  <reason>`. Settings still works, because of §6.2 step 5.
- **Symlinked `config.toml`**: Files shows `link → ~/dotfiles/hexe/config.toml`.
  The write goes through the link (the link stays a link), and the
  reload is requested explicitly (§6.2).

## 9. The schema behind the screen

One table in code (`config::schema`) drives everything: section, key path,
label, widget kind, unit, range and step, choices with one-line docs,
`applies` (`Now` or `Restart`), `secret`, the safety guard (§5.4), and
the one-line doc (≤ 56 cells, so it fits the 80×24 footer). Defaults
are **not** copied into it. They come from `default_settings()` (the
embedded `config.default.toml`). Tests:

- every leaf key of `config.default.toml` (including the commented-out
  `[editors]` contexts) has a schema entry, and every schema entry is a
  real key;
- every doc line fits in 56 cells and every choice has a doc;
- live message equals loader message for one bad value per key (§5.1);
- `applies` matches CONFIG.md's "Read at startup" sections.

### 9.1 Catalogue (J5 scope)

| Section | Key | Label | Widget | Applies | Guard |
|---|---|---|---|---|---|
| Proxy | `listen` | Listen address | string `ip:port` | restart | non-loopback |
| | `intercept_on_start` | Intercept on start | bool | restart | |
| | `upstream_tls_verify` | Verify upstream TLS | bool | now (QA confirms) | off |
| Display | `key_labels` | Key labels | enum physical, produced | now | |
| | `theme` | Theme | enum auto, dark, light, ansi | now | |
| | `color` | Colour depth | enum auto, truecolor, 256, 16, none | now | |
| | `set_title` | Window title | bool | now | |
| | `eyecandy` | Eye candy | bool (`Field(Bool)`) | now | |
| | `reduced_motion` | Reduced motion | bool (`Field(Bool)`) | now | |
| | `tree_watch` | Tree watch (local) | bool, help `hexe ui reads the screen's tree over a local socket` | now | |
| Mouse | `double_click_ms` | Double-click | number ms 50–2000, step 50 | now | |
| | `scroll_lines` | Scroll lines | number 1–100 | now | |
| | `hover` | Hover highlight | bool | now | |
| Clipboard | `backend` | Clipboard | enum auto, osc52, native, internal | now | |
| | `osc52_max_bytes` | OSC 52 limit | number B 1024–10485760, step 1024 | now | |
| Editors | `default` | Default editor | enum builtin, $EDITOR, each template, `command…` | now | |
| | `recast`, `ritual`, `body` | Recast request, Ritual base, Bodies | as above, plus `unset · uses default` | now | |
| | *templates* | Templates ── | map name → string | now | |
| Render | `enabled`, `image_backend`, `protocol`, `allow_tmux_passthrough`, `cache_mb` | Render view, Image backend, Protocol, tmux passthrough, Cache | bool, enum, enum, bool, number MiB 1–1024 | now | passthrough on |
| | `renderer.{html,pdf,image,svg}` | HTML, PDF, Images, SVG | enum auto, off, ids | now | |
| | `chromium.{binary,timeout_secs,viewport,images}` | Binary, Timeout, Viewport, Images | path (file), number s 1–30, auto or px, enum | now | |
| | `pdf.{max_pages,dpi}` | Max pages, DPI | numbers 1–20, 36–200 | now | |
| | `limits.max_body_mb.{html,svg,pdf,image}`, `limits.max_images` | Max HTML body … , Max images | numbers MiB (≤ 16, 8, 32, 32), 0–200 | now | |
| Oracle | `backend`, `server_url`, `payload_domain`, `token`, `poll_interval_secs`, `accept_invalid_certs` | Backend, Server URL, Payload domain, Token, Poll interval, Invalid certs | enum, string URL, string DNS name (QA-3066), secret, number s 1–3600, bool | restart | plain http, invalid certs on |
| Jobs | the seven keys of CONFIG.md `[jobs]` | §3.2 sketch | numbers, path (dir) | restart | |
| Findings | `duplicate_title_similarity` | Duplicate similarity | number 0.0–1.0, step 0.05 | now | |
| Wordlists | *names* | (the name) | map name → path (file) | now | |
| Logging | `level` | Log level | enum error … trace | restart | |

The Logging footer adds `HEXE_LOG and --debug win over this`. Display ›
Theme adds `theme.toml inherits = "light" decides` when that is so.
Clipboard › `native` is disabled without the `native-clipboard` feature.

### 9.2 Read-only sections

- **Tools**: one row per `[tools.<id>]`, showing the id, name, binary
  (with a path status) and args as a string list. The footer reads `Edit
  [tools.<id>] in config.toml · Ctrl+E opens it`. Tools that failed
  validation show the loader's warning.
- **Actions**: your `[[actions]]` (id, label, class in `danger` for
  intrusive), then `+ N built-in` in muted text. These are commands hexe
  runs against targets, so editing them stays a reviewed text edit for now
  (open question 6).
- **Files**: the config dir (`[ Copy path ]`), each of the three files
  (`present · 0600`, `absent`, `link → …`), the layers line `built-in ›
  config.toml › project acme (read-only)`, the time of the last reload with
  its result, the watch state, and `[ Open config.toml ]`.

## 10. Keys and mouse

### 10.1 Keys

| Action id | Title | Default | Context |
|---|---|---|---|
| `settings.show` | Go to Settings | (palette, tab bar) | global |
| `settings.show_for_tool` | Open settings for this tool | (palette) | global: opens the active tool's section (Proxy → Proxy, Recast → Editors, Oracle → Oracle, Tools → Jobs, Findings → Findings, Proxy › Response → Render) |
| `settings.edit` | Edit setting | `Enter` | `[settings_fields]`: edit / toggle / value menu / run button |
| `settings.toggle` | Toggle or next value | `Space` | `[settings_fields]` |
| `settings.next_value` / `settings.prev_value` | Next value / Previous value | `→` `l` / `←` `h` | `[settings_fields]` (step for numbers) |
| `settings.next_value_big` / `…prev_value_big` | Step ×10 | `Shift+→` / `Shift+←` | `[settings_fields]` |
| `settings.reset` | Reset to default | `Del` | `[settings_fields]` (on a map entry: remove it; on an unknown key: remove it) |
| `settings.undo` | Undo last settings change | `Ctrl+Z` | `[settings]` |
| `settings.reveal` | Show or hide secret | `v` | `[settings_fields]` |
| `settings.open_file` | Open config.toml in external editor | `Ctrl+E` | `[settings]`: `[editors] default` if external, else `$EDITOR`, else toast `No external editor · Ctrl+C copies the path` |
| `settings.copy_key` | Copy setting key | (menu, palette) | copies `mouse.scroll_lines` |
| `nav.search` | Search or filter | `/` | both panes: searches labels, keys and docs across **all** sections |
| `editor.copy` | Copy | `Ctrl+C` | the value (secrets: only revealed) |

| `settings.section.<id>` (one per section) | Settings: Proxy, … | provisional letters (below) | `[settings_sections]`: opens that section and focuses its settings |

- **Section letters** (`shell.md` L19 "second-level letters", 2026-11-20):
  while Sections has focus each row draws one letter, highlighted as in the
  quick menus (inside the name, `accent` bold underlined; a key not in the
  name drawn before it); the letter opens the section with its settings
  focused, as `Enter` on the row. Drawn plain whenever the list is not
  focused. Arriving by `settings.show` (the navigation menu's Settings row,
  the palette) puts the focus on Sections (a value being typed keeps it),
  so ` Go to ` › Settings › letter is one visible chain. Provisional letters
  (`docs/ux/keybindings.md` §3.11): Problems `q`·, Proxy `p`, Browser `b`,
  Display `d`, Mouse `m`, Clipboard `c`, Editors `e`, Render `r`, Oracle `l`,
  Apprentice `a`, Scanner `s`, Jobs `o`, Findings `f`, Target `t`, Wordlists
  `w`, Startup `u`, Tutorial `h`·, Logging `n`, Tools `v`·, Actions `x`·,
  Project `z`·, Keymap `y`, Files `i` (· drawn before the name: 23 sections,
  19 free letters inside the names; `j k g` and `/ .` are the list's).
  **As built (fix, 2026-11-20):** unfocused, a row whose key is drawn
  before the name keeps that key cell blank, so no name moves when the list
  gains or loses focus (before, Problems, Tutorial, Tools, Actions and
  Project shifted two cells left; regression test
  `no_section_name_moves_when_the_list_loses_focus_regression`).
- `Enter`/`→` in Sections focus Settings. `Esc` in Settings returns to
  Sections (and flips the deck at 60 columns). `Tab`/`Shift+Tab` as
  everywhere.
- **Search**: `/` opens a filter field at the top of the Settings pane. The
  matching rows from every section are listed under section headings, and
  the title reads `Settings · 4 matches for "tls"`. Sections without a match
  are shown in `text_disabled` in the Sections pane. `Esc` clears the filter
  and returns to the section that was selected.
- No action is only reachable by key: every row action is also in the
  row's context menu, and every `settings.*` action is in the palette.

### 10.2 Mouse

| Gesture | Effect |
|---|---|
| click a Sections row | show that section (focus Sections) |
| click a Settings row | select it |
| click `[x] on` / a chip / `‹` `›` / `v show` | toggle / set / step / reveal (one write each; guards still ask) |
| double click a string or number value | inline input |
| click `[ Reset to 3 ]` in the footer | reset |
| click `+ add …` | the add input |
| click a button row, a banner button | run it |
| click outside an open input | commit if valid (§4.9) |
| right click a row | context menu: Edit, Toggle, Reset to default (disabled with `not set`), Show/Hide (secret), Copy value, Copy setting key, Rename… / Move up / Move down (map, list), Open config.toml, Undo last settings change |
| wheel | scrolls the hovered pane, never changes a value |
| click a deck title (below 80 columns) | show that pane |

### 10.3 Status bar hints (highest priority first)

| Tool › pane, row | Hints |
|---|---|
| Settings › Sections | `Enter open` · `/ search` |
| Settings › *section*, bool | `Space toggle` · `Del reset` (when set) · `^Z undo` (when the stack is not empty) |
| … enum | `Right next` · `Left prev` · `Enter values` · `Del reset` |
| … number | `Right more` · `Left less` · `Enter edit` · `Del reset` |
| … string, path | `Enter edit` · `Del reset` |
| … secret | `v show` / `v hide` · `Enter edit` · `Del reset` |
| … map entry, `+ add` | `Enter edit` · `Del remove` / `Enter add` |
| … button row | `Enter run` |
| … read-only row, read-only section | `^E open file` |
| input open | `Enter save` · `Esc cancel` |
| conflict block shown | `Enter overwrite` · `Esc keep theirs` |

## 11. Slots for later items

### 11.1 Keymap editor (J2)

In J5 the Keymap section is read-only. It shows `keymap.toml · 4
overrides · 1 warning`, one row per override (context, action title, its
chords as full labels), the keymap warnings, and two buttons,
`[ Show keyboard shortcuts ]` (`app.help`) and `[ Open keymap.toml ]`.

J2 replaced the section's content and kept the frame (built: see §11.1.1
for what shipped and how it differs from this sketch):
- Rows are actions grouped by category, with chips for the contexts
  (`global proxy recast …`) at the top. Each row shows its chords as
  full labels, with `•` when overridden in `keymap.toml`.
- A new widget kind, **chord**: `Enter` opens a capture overlay (`Press the
  new chord · Esc cancels`). Kitty-only chords are marked `(kitty)`, and
  the legacy collapse is checked (`findings.md` §8 decision 4).
- J2 writes `keymap.toml` through the same pipeline (§6.2) with
  `file: Keymap`. The dry run is `keymap::layer`, so a new conflict is a
  new warning and is refused by the same rule (§5.1). The message is the
  loader's (`… conflicts with …`).
- Reset, undo, the conflict handling of §7, Problems and the footer
  all carry over unchanged. Nothing in J5 may assume that "file" means
  `config.toml`: the edit carries the file.

#### 11.1.1 As built (J2)

Keymap is listed with the editable sections now (after Logging, above
`── read-only ──`), with `•N` = entries in `keymap.toml`. The pane title is
`Keymap · keymap.toml`.

```
┏ ▸ Keymap · keymap.toml ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┓
┃   Context               ‹ Recast ›   [recast] · inherit… ┃
┃   Search                / an action's title, id or key   ┃
┃   keymap.toml · 1 override · 0 warnings                  ┃
┃                                                          ┃
┃   Bound here ────────────────────────────────────────    ┃
┃   Cast request        •  F9  + add                       ┃
┃ ▸ Previous request i…   [Ctrl+Shift+, (kitty)]…  + add   ┃
┃   Next Recast tab        Ctrl+. (kitty)  Alt+.  + add    ┃
┃   …                                                      ┃
┃   From Global ───────────────────────────────────────    ┃
┃   Quit hexe              Ctrl+Q · global  + add          ┃
┃ [recast] "recast.history_prev" ──────────────────────────┃
┃ Previous request in history · Enter changes Ctrl+Shift+,…┃
┃ Default Ctrl+Shift+,, Alt+Shift+,, Alt+← · [ Reset to default ] ┃
┗━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┛
```

- **Context row** instead of 32 chips (they do not fit 80 columns):
  `‹ Recast ›`, stepped with `←` `→` (or `Space`) and the `‹` `›`
  clicks; `Enter` lists every context in a menu. The context's table name,
  `inherits Global` and how many actions it binds follow, muted.
- **Search row**: `/` (anywhere in the pane) or `Enter` on it opens the
  field; typing filters live; every word must match the action's title,
  its id or one of its keys, canonical or labelled (`ctrl+e`, `Ctrl+E`).
  The word `alt-only` (or `/alt-only`) keeps only bindings whose keys are
  all Alt chords, except a kitty-only primary with an Alt fallback
  (`keymap-no-alt.md`); such a row's detail line reads `<full title> ·
  Alt-only: unreliable on macOS and some multiplexers; add a Ctrl or
  F-key`. `Enter` lands on the first match, `Esc` clears the search.
- **Groups**: `Bound here` (the context has an entry, including an explicit
  `[]`, shown `unbound here`), `From Global` (other contexts only: what
  they inherit, keys muted with `· global`), `Not bound` (Global always;
  other contexts only while searching, so any action can be bound there),
  and `In other contexts` (search only, the other contexts' bindings,
  tagged `in Recast`, edited in their context). Within a group, actions are
  ordered by category, then palette order. Without a search a context
  other than Global ends with `/ finds any action, to bind it in this
  context too`.
- **Key chips**: each key of the entry, in file order (the order the user
  edits), as a full label; `(kitty)` and dimmed when this terminal cannot
  send it. `←` `→` select a chip; the last chip is `+ add`. Keys that do
  not fit are counted before `+ add` (`+2`); the selected chip and `+ add`
  always stay, and a long kitty-only key gives way to shorter fallbacks.
  Inherited Global keys are not chips: they are edited in Global.
- **Width**: the title column is at most a third of the pane (titles are
  cut, the keys matter more); at 140+ columns the action id is the doc
  column.

Keys (all through `Action`):

| Key | On the context row | On a binding row |
|---|---|---|
| `Enter` / `Space` | context menu / next context | capture: change the selected key, or add on `+ add` |
| `←` `→` | previous / next context | previous / next chip (`←` on the first goes back to Sections) |
| `Del` | | remove the selected key; on `+ add`, reset to default |
| `/` | search | search |
| `Ctrl+C` | | copy the entry's keys (`ctrl+space, f5`) |
| `Ctrl+Z` | undo the last Settings change (keymap writes included) | |
| `Ctrl+E` | copy the `keymap.toml` path | |

New palette actions, no default key: `settings.key_add` (Add key to
action), `settings.key_remove` (Remove key from action),
`settings.key_reset` (Reset action's keys to default). The row menu has
Change key… / Add key… / Remove key / Reset to default / Copy keys / Copy
action id / Copy keymap.toml path / Undo.

Mouse: click a row to select it; click a chip to select it, double click to
change it; click `+ add` to capture a new key; click `‹` `›` to step the
context; the footer's `[ Reset to default ]`; the capture panel's buttons;
right click for the menu. A click anywhere else cancels a capture.

**Capture panel** (replaces the footer, 7 rows):

```
┃ Cast request · [recast] · change Ctrl+Space ─────────────┃
┃ Press the new key · Esc cancels                          ┃
┃ Every key counts, even Ctrl+Q and Ctrl+C · a click canc… ┃
┃ No kitty keyboard protocol here: some chords arrive as … ┃
┃                                                          ┃
┃                                                          ┃
┃ [ Cancel ]                                               ┃
```

While it waits, the input layer reads keys **raw** (the active tool's
`captures_keys()`; keys become `Action::CapturedKey` with what crossterm
decoded, before any binding), so `Ctrl+Q`, `Ctrl+C`, `Tab` and `?` can
all be captured. `Esc` cancels (it cannot be bound here; write it in
`keymap.toml`), as does any click. Key repeats are dropped.

```
┃ Cast request · [recast] · change Ctrl+Space ─────────────┃
┃ Got Ctrl+I · the terminal sent 'i' + Ctrl                ┃
┃ ! It hides [global] Send to Ritual (selection becomes a… ┃
┃ ! Needs the kitty keyboard protocol, which is off here:… ┃
┃                                                          ┃
┃                                                          ┃
┃ [ Bind ]  [ Bind, unbind it ]  [ Other key ]  [ Cancel ] ┃
```

The review names the chord and **what the terminal sent** (`'i' + Ctrl`,
`Tab`, `LeftShift + Shift` for a key hexe cannot bind), then, most serious
first:

- `✗ Ctrl+Q is Quit hexe here: only one can have it`: the same context
  binds it to another action; the loader would drop one, so there is no
  plain `Bind`, only `Bind, unbind it` (both in one write).
- `! In [editor] Alt+C is Insert Oracle payload, which wins there`: an
  inner context hides the new key.
- `! It hides [global] Toggle intercept wherever [recast] has focus`: the
  new key hides an inherited one (legitimate; `Bind, unbind it` offers
  to unbind the Global one too).
- `! In Editor it types text instead` / `! x is typing in Editor: bound,
  it no longer types`: text fields.
- `! Needs the kitty keyboard protocol, which is off here: this terminal
  sends Tab` (or `… a terminal without it sends Tab` when it is on;
  `sends nothing` for Super and Menu).
- `! Without the kitty protocol Ctrl+Shift+R arrives as Ctrl+R too`: the
  legacy collapse the other way (`KeyChord::legacy_twins`).
- `! AltGr types a character with this chord on some layouts`.
- `Ctrl+Q is already a key of Quit hexe here` (muted; only Other key and
  Cancel).

Each `Bind…` button is dry-run against the loader when the review opens
(§5.1); a refused one is dimmed and the loader's message is shown as `✗
…`. **`Enter` binds only when `Bind` touches nothing else**; when the only
way is `Bind, unbind it`, the default is `Other key`, so two Enters never
take Quit's key away. A key that types (a letter, Space, Enter, Tab) may
be pasted text on a terminal without bracketed paste, its newline arriving
as `Enter`, so its review defaults to `Cancel` (QA-266): binding it takes
`←` back to `Bind` and `Enter`, or a click. `←` `→` (and Tab) move between
buttons. Review warnings wrap to a second line instead of being cut.

**Writes.** Binding writes the action's whole key list in that context:
a string for one key, an array otherwise, `[]` to unbind; when the list
equals the default the entry is removed instead (the editor never writes a
default back). Old spellings of the entry (`[repeater] "repeater.send"`,
`[collaborator]`) are removed in the same write, so the new name never
meets the old one. Binding in a context other than Global adds an entry
to that context only: the Global keys keep working there. Toasts: `Bound
Ctrl+I · ^Z undoes`, `Removed F9`, `Reset to default`; `Created
keymap.toml · see Files` for the first write (a new file starts with a
two-line header comment and is `0600`). `Ctrl+Z` undoes a write as one
step, including the other action it unbound.

**Way back** (QA-260). A write that leaves Quit hexe or Open command
palette without a Global key every terminal sends (none, or only
kitty-only chords) is refused: the review's `Bind, unbind it` is dimmed
with `✗ Quit hexe needs a key` (`… needs a key without kitty`), `Del`
toasts `Not saved · …`. A file that already lacks such a key is not judged
again. The capture ends on a paste, focus loss or a resize as on `Esc`
(QA-264); a keymap change waits while the previous write or its reload is
on its way (QA-263); the other entries of a write (the binding it unbinds,
old spellings) are conflict-checked like the main one (QA-262).

**Live reload.** As for `config.toml`, Settings asks for a reload after
the write; the app's keymap, the help overlay, the palette and the status
hints all read the live keymap, so the new key works at once.

Open questions: binding `Esc` from the capture (today: `keymap.toml`
only); key sequences stay out (no leader key, `keymap-no-alt.md`); the
emptied `[global]` header an undo leaves behind (open question 5).

#### 11.1.2 J2 UX review (2026-11-08)
Verdict: UX SIGN-OFF [J2], with should-fixes below (none block).
- Learnable: the context row, `+ add`, the search hint and the Bound here / From Global / Not bound / In other contexts groups read without docs.
- Capture says "Press the new key · Esc cancels · a click cancels" and has [ Cancel ]. The conflict flow offers only "Bind, unbind it"; it is never the Enter default.
- Fits 80x24: 12 binding rows, detail block and "↓ N more" all visible.
Should-fix:
1. Wrap review warnings (up to 2 lines) instead of cutting at 80 columns (keymap_kitty_80x24: shadow and kitty lines lose their action).
2. Show "+N" instead of a bare "…" for collapsed chips, so legacy fallbacks stay visible (keymap_recast_80x24).
3. Repeat the full title of the selected row in the detail line.
4. Add "Del remove · / search" to the binding-row status hint.
5. Alt-only actions (docs/ux/keymap-no-alt.md): a muted detail-line note plus a "/alt-only" search filter. No per-row marker (about 15 rows would be noisy). Skip rows with a kitty-only primary followed by an Alt fallback.

Fixed in `66c37e37` (`fix(settings): J2 review fixes [J2]`): all five should-fixes. Warnings wrap to two lines; cut chips show `+N` before `+ add`; the detail line keeps the full title; the binding-row hint is `Enter change · Del remove · / search`; the `alt-only` search word and the `Alt-only: unreliable on macOS and some multiplexers; add a Ctrl or F-key` note (kitty-only primary with an Alt fallback excluded). Same commit: QA-266, a typed key's review defaults to `Cancel`.

### 11.2 Oracle settings (K7)

```
┏ ▸ Oracle · [oracle] · restart ━━━━━━━━━━━━━━━┓
┃ Whoever runs the server sees every hit on your payloads: ┃
┃ the IP addresses of the systems you test and of their    ┃
┃ DNS resolvers, and full HTTP requests and SMTP sessions. ┃
┃ Test only systems you are authorised to test.            ┃
┃                                                          ┃
┃   Backend            • [interactsh]  none                ┃
┃   Server URL         • https://oast.example.internal     ┃
┃ ▸ Token              • •••••••• set               v show ┃
┃   Poll interval        5 s                        1–3600 ┃
┃   Invalid certs        [ ] off                      asks ┃
┃   [ Check server ]  ✓ reachable · 120 ms                 ┃
┃                                                          ┃
┃ [oracle] token ──────────────────────────────────  ┃
┃ Authorization value for a token-protected server         ┃
┃ Unset by default · set in config.toml:40 · restart       ┃
┗━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┛
```

- J5 ships the section **without** the button. It has the five keys, the
  privacy paragraph pinned above them (never scrolled away, wrapped to the
  pane, `text`), the two §5.4 guards, and the inline insecure-setting rows
  of `oracle.md` §12.1.
- K7 adds: the backend choices `none · interactsh (public) · interactsh
  (self-hosted) · hexe-oracle`. The public/self-hosted split is a UI
  choice over the same `interactsh` value and only changes which
  paragraph and copy are shown. Choosing public prefills nothing
  (`oracle.md` §12.3). K7 also adds `Use for Scanner` (bool), the
  `[ Check server ]` button row (§4.10, one poll with the *current file's*
  values, result inline, the error cleaned, never the token), and the
  keychain source for the token (§4.8).
- Because Oracle is read at startup, K7 should add `Restart
  Oracle` next to the button. Until then, `restart to apply`
  (§6.4) is the honest state.

### 11.3 Project overrides (now read-only; later editable)

The layering is `built-in › config.toml › project`. Today
`project.toml [settings]` holds only `actions.trusted`. (Since playtest
PT-L3.0 it no longer does: "don't ask again" is machine-local,
`<data>/trust/actions.toml`, so a received project starts with none; the
trusted actions listed below are read from there.) J5 shows:

- a **Project** section: the project name and the path of its
  `project.toml`, the line `Project settings are read-only here`, and the
  trusted actions (id and label) with the way back, `[ Ask again before
  service actions… ]` (`target.md` §15 fold 9), when that action exists;
- on any setting a project overrides (none today, but the row model
  supports it): the marker `◆` (the project glyph of the status bar) in
  the marker cell, the project's value shown, and a footer line `◆ Project
  acme sets 10 · your 3 applies in other projects`. Editing such a row
  still edits `config.toml`, and an inline `warn` line says so before the
  write.

Making project overrides editable later (per-key "this project only"
toggle) is open question 8.

## 12. Empty states

| Pane | Headline | Teaching lines |
|---|---|---|
| Settings, no `config.toml` yet (all defaults) | (no headline; rows show defaults) | footer of the first row: `No config.toml yet · your first change creates it` |
| Settings › Wordlists, none | No wordlists yet | `+ add wordlist` names one · service actions use `{wordlist}` |
| Settings › Editors › Templates, none | (one row) | `+ add template` (e.g. `nvim = "nvim {file}"`) |
| Settings › Tools, none | No custom tools | Add a [tools.<id>] table to config.toml / {settings.open_file} opens it |
| Settings › Actions, none of yours | No actions of yours | {n} built-in actions · add your own with [[actions]] |
| Settings › Project, nothing set | No project settings | Trusted actions and overrides appear here |
| Settings › Keymap, no `keymap.toml` | (rows show the defaults) | `Default keys · no keymap.toml yet, your first change creates it` |
| Settings › Keymap, search with no match | No matching actions | Esc clears the search |
| Settings, search with no match | No matching settings | Esc clears the search |

The shell's placeholder copy (`shell.md` §6, `Settings are files for now` /
`Nothing to edit here yet`) is retired with J5. Its table rows point here.

## 13. What to ship first (if scope must be cut)

1. **Must** (J5 cannot be ticked without these): the pipeline (§6.2,
   §6.3 with the decor fix), validation by dry run (§5.1), conflicts (§7),
   error states (§8.1, §8.2, Problems), bool, enum and number widgets,
   string and path, reset, undo, and the sections **Proxy, Display, Mouse,
   Clipboard, Jobs, Findings, Logging**, plus **Files**. Every key in these
   sections is a scalar.
2. **Should**: **Oracle** (secret widget and the §5.4 dialogs, which
   K7 builds on) and **Render** (nested headings, soft-validation copy).
3. **Could**: **Editors** (the choice-plus-command widget, templates map)
   and **Wordlists** (map widget). Their files are easy to edit by hand,
   and the read-only rows still show the values.
4. **Later**: Tools, Actions, Project and Keymap as read-only views; the
   string-list widget (§4.7); the wide-mode doc column (§3.2), which
   falls back to the footer.

A section that is cut is still listed, as **read-only** with its values,
so nothing seems to have disappeared.

## 14. Snapshots and tests

Snapshots: `settings_mouse_80x24`, `settings_render_80x24` (cycler,
headings), `settings_jobs_200x60` (doc column), `settings_deck_60x16`
(both deck faces), `settings_input_error_80x24`,
`settings_conflict_80x24`, `settings_parse_error_80x24` (§8.1),
`settings_bad_value_80x24` (§8.2), `settings_secret_hidden_80x24` and
`_revealed`, `settings_problems_80x24`, `settings_search_80x24`, the
§5.4 dialog at 80×24 and 60×16, and `settings_no_color_80x24` (markers
carry every state).

Behaviour tests (beyond §6.3 and §9): commit → write → reload round trip
for each widget kind, driven by `Action`s and by clicks through the
hit map; the step debounce collapses to one write; a conflict on the same
key and none on a different key; the broken row can be fixed while the
others are refused; undo restores absent keys by removal; a secret never
appears in toasts, the log or `Debug`; the symlinked file stays a link
and is reloaded without the watcher.

## 15. Open questions (with recommendations)

1. **Commit per field or explicit save?** *Recommend commit per field*
   (§6.1). Revisit only if QA finds a real multi-field case where the
   intermediate state is harmful. None exists today, because the loader
   rejects no partial combination (§5.3).
2. **Should Settings refuse values that load with a warning (render soft
   validation, missing wordlist path)?** *Recommend refusing new loader
   warnings* (§5.1), but treat path existence as a status, not a
   warning (§4.5). Settings should write files that load cleanly.
3. **What happens to an open input when the user clicks elsewhere?**
   *Recommend commit-if-valid* (§4.9), as most form UIs do,
   with the toast when it is dropped. The alternative, always discard,
   is safer but loses typing for no visible reason.
4. **Range wording: `1..=100` (loader) vs `1–100` / `1 to 100` (CONFIG.md)?**
   *Recommend* keeping the loader's text as the inline message (it is
   what the log and the startup error say) and `1–100` as the row hint.
   A later cleanup may change the loader to `1 to 100` everywhere, in
   one commit with its tests. Settings then follows automatically,
   because it uses the same code.
5. **Remove an emptied table header on reset?** *Recommend keeping it*
   when the user wrote it (it may carry comments). Remove it only when
   Settings created it in this session and it is now empty, so it does
   not leave clutter behind.
6. **Edit `[tools.*]` and `[[actions]]` in Settings?** *Recommend not in
   J5.* They are commands hexe runs against targets, and the loader
   rejects the whole file for a bad one. A form editor for them needs
   its own review (argv preview, scope wording). Keep them read-only with
   `Ctrl+E`.
7. **Reveal timeout for secrets?** *Recommend 30 s plus hide on
   leaving the row, on a tool switch and on focus loss* (§4.8). Do not
   hide on every keystroke: a user comparing a token with a server
   page needs it to stay visible.
8. **Project overrides, editable later?** *Recommend* a per-row `◆ This
   project only` toggle once `project.toml [settings]` holds real keys
   (R10 is the first user). It would write `project.toml` through the
   same pipeline with `file: Project`. Until then, read-only (§11.3).
9. **A default chord for Go to Settings?** *Recommend none.* Settings is
   rarely visited, `Alt+Shift+S` is better kept for Scanner, and the
   palette's `Open settings for this tool` covers the common path.
   `Alt+,` (the macOS habit) is already the Recast alternate.
10. **Sections order: by frequency (as specified) or by file order of
    `config.default.toml`?** *Recommend frequency*, Proxy first by
    convention. The footer's key path and the search cover
    users who think in file terms.
11. **Should a step run (`→ → →`) apply live for `theme` and `color`?**
    *Recommend yes* (300 ms debounce, §4.3). Seeing each theme is the
    point, and one undo entry restores the start.
12. **Should the 300 ms step debounce also apply to `restart` keys?**
    *Recommend yes, for consistency*. Nothing visible changes for them
    anyway.

## 16. Review of the first build (J5, at `cdbb9b2`)

Reviewed from the code (`tools/settings/`, `config/schema.rs`, the
`settings_action` mapping in `app.rs`, `keymap.default.toml`) and the 15
snapshots. I did not run the app.

### 16.1 What matches the spec

- **Must and Should tiers (§13) are all built.** That covers the
  pipeline, dry-run validation, per-key conflicts, §8.1/§8.2/Problems,
  bool/enum/number/string/path/secret widgets, reset, undo, the §5.4
  guards, the Oracle privacy paragraph, and Render with its
  headings. Editors and Wordlists (tier 3) are listed read-only, as
  §13's last paragraph asks.
- **Grid** (§3.1): the Sections width is `clamp(18, 24 %, 26)` (20 at
  80, 26 at 200). The row grid is marker, label column, state glyph,
  widget, right-edge hint. The footer has the key-path rule, the doc and
  the info line, and the `[ Reset to … ]` button stays when info parts
  drop. The 140+ doc column (§3.2) is built and reads well at 200×60.
- **60×16 deck** (§3.3): both faces match the sketches. The footer
  shrinks to one row (`<doc> · default 3`), and `↓ 5 more` appears on
  the Sections face.
- **Widgets.** Chips fall back to the cycler `‹ sixel ›`. Units and
  special values work (`0 ms · no gap`). `unset · searches PATH` is
  shown. An off-list enum value appears as `! [sepia]` with the loader's
  warning below it. The input has a caret and a live loader message
  (`0 is out of range 1..=100`). Path status is `✓` / `! not found`.
  The secret shows 8 bullets, `v show`/`v hide` is clickable, the reveal
  hides on row leave, tool switch and focus loss, and a hidden copy
  toasts `Token hidden · v shows it first`.
- **Guards** (§5.4): Cancel is the default, there are no accelerators,
  and the key line `Tab, Enter <verb> · Esc cancels`, title, body and
  verb match the spec table. Undo goes through the guard and Reset skips
  it. The `asks` hint on guarded bools is a good addition. While a
  guard's value holds, the footer shows the consequence in `warn`.
- **Error states.** The parse banner has the right copy and puts
  ` · read-only` in the title. For a bad value, the row shows the raw
  text with `✗` and the loader's message, and its footer says
  `Enter fixes it`. Unknown keys appear as `!` rows with `Del` and a
  `[ Remove ]` button. The conflict block (`! Changed in config.toml to
  9 meanwhile` / `Enter overwrites with 7 · Esc keeps 9`) and its hints
  (`Enter overwrite · Esc keep theirs`) match §7 word for word.
- **No colour**: every state has a glyph (`•`, `!`, `✗`, `…`, `[chip]`,
  `[x] on`).
- **Mouse.** Chips, `[x]`, `‹ ›`, `v show`, the footer and banner
  buttons, Sections rows and deck titles are hit regions. A double click
  edits. The wheel only scrolls. Right click opens a row menu with
  disabled reasons (`not set`, `nothing to undo`). Hover comes from the
  shell's hit-map styling, so it is consistent with every other tab.
- **Discoverability.** Every bindable `settings.*` action is in the
  palette under *Settings*, so it is in `?` too. KEYBINDINGS.md and
  CONFIG.md describe the build honestly, including the `Ctrl+E` stand-in.
  The value menu lists each choice with its doc, and unavailable choices
  are greyed with their reason.

### 16.2 Copy (`config/schema.rs` and toasts)

The labels and docs are short, in sentence case, have no trailing full
stop, fit 56 cells and use the loader's vocabulary. The guard bodies are
good. Changes requested, all folds (F6):

| Where | Now | Change to | Why |
|---|---|---|---|
| `oracle.accept_invalid_certs` label | `Invalid certs` | `Accept invalid certs` | `Invalid certs [ ] off` reads as a double negative |
| `render.chromium.images` label | `Images` | `Page images` | duplicates Renderers › `Images`, so `Saved Images` / `Undid Images` is ambiguous |
| `render.pdf.max_pages` doc | `Pages rendered` | `Most pages rendered per PDF` | says what the number limits |
| `render.pdf.dpi` doc | `Resolution` | `Resolution PDF pages are drawn at` | a bare noun repeats the label |
| `logging.level` choice `info` | `The default` | `Startup, reloads and failures` (or what `info` really logs) | the footer already says the default; the menu is where a user learns what the levels mean |
| `clipboard.osc52_max_bytes` doc | `…; bigger copies stay here` | `…; bigger ones stay in hexe` | "here" has no referent in a footer |
| `render.image_backend` doc | `Who draws pictures (images, SVG)` | `What draws pictures (images, SVG)` | it is a backend, not a person |
| `ui.key_labels` doc | `…in the palette, help, menus` | `…in the palette, help and menus` | list grammar |
| banner button (§8.1/§8.2) | `[ Copy path ]` | `[ Copy config.toml path ]` | Files already uses that label for the same button; `Copy path` next to the Files dir button names a different path |
| read-only hint | `^E path` | `^E copy path` | a bare noun is not a verb |
| Problems row hint | `Enter run` | `Enter go to` | a problem is not a button |
| Problems jump toast | `Not a setting · fix it in config.toml` | `Not a setting · fix it in <file>` | keymap/theme warnings live in other files |

### 16.3 Layout at 80×24, 60×16 and 200×60

- **80×24.** The rhythm is right. Two defects: there is no overflow cue
  on the Settings pane (fix-now 2), and the Render headings' rules end at
  different columns (`Renderers ──…` stops one cell after `Chromium
  ──…`) because the rule length is a fixed `min(40)`, not a fill to the
  right padding (F1).
- **60×16.** Good. The guard dialog fits and leaves the target row
  visible under it.
- **200×60.** The doc column works. The status bar reads
  `Settings › Settings` (fix-now 1). The large empty area under seven
  Jobs rows is acceptable: the full CONFIG.md paragraph in the footer
  (J5+) is what fills it.
- **Sections at 20 cells**: `Collaborat… •1` truncates the section
  K7 will live in, and `↻` makes it worse. The label should win over
  the count (F5).

### 16.4 Affordances, hover, dialogs

- **Enum hint.** `N of M` shows on chip rows when it fits (`Key labels`,
  `Image backend`) and not when it does not (`Colour depth`). §4.2 has
  it on the cycler only, where the position is hidden. Drop it for chips
  (F2).
- **Viewport.** It renders as plain `auto` with `320–2560`, and `Space`
  silently jumps to 1280. Build the §4.3 chips `[auto]  pixels…`, or at
  least make the jump discoverable (F7).
- **Status hints are static** (`hints()` returns const slices). `v
  show` stays while revealed, `Del reset` shows on unset rows, and `^Z
  undo` shows with an empty stack. §10.3 makes all three state-aware
  (F8).
- **Read-only state** (parse error): the footer still offers `[ Reset
  to 3 ]`, and clicking it only toasts `Read-only · the file does not
  parse`. Hide the button while `read_only_reason()` is set (F4).
- **Guards**: no changes.

### 16.5 Error, conflict and Problems states

- **Fix-now 3.** The shell's reload toasts (`app.rs` 661, 880) print the
  absolute config dir. The status bar then cuts the message before the
  error (`✗ Config not reloaded: /home/user/HEXE/.claude/…`), so in
  the very state Settings exists to explain, the user never sees the
  reason in the bar. The same text is in four snapshots (`bad_value`,
  `parse_error`, `no_color`, `problems`), so they depend on the
  machine's `TMPDIR`/checkout path, and they were recorded inside an
  agent worktree. Shorten the dir to the file name, as `short_error`
  already does in Settings, and re-record.
- **Fix-now 4.** Problems rows are cut (`[ui] theme `sepia` is not
  auto, dark,…` loses `using auto`), and the footer only says `Every
  error and warning of the last load`. Nothing in hexe shows the full
  message except the log. With a problem row selected, the footer should
  show its full message, wrapped over the two info rows, and what
  `Enter` does there (`Enter goes to Display › Theme` / `Not a setting ·
  fix it in keymap.toml`).
- Problems come in loader order (line 4 before line 2). Sort them by
  file, then line (F13).
- The conflict and input-error states are right as built.

### 16.6 Open settings for this tool

The mapping is Proxy → Proxy, Recast/Ritual → Editors,
Oracle → Oracle, Tools → Jobs, Findings → Findings and
Target → Wordlists. Target → Wordlists is a good addition. Two gaps
(F10):

- Proxy › Response (the Render view) → Render is missing.
- Tools with no mapping (Scanner, Transmuter, Scry, Logger,
  Extensions) land silently on whatever section was open last. Land on
  Display and toast `<Tool> has no settings of its own`.

### 16.7 Rulings on the cuts

1. **`Ctrl+E` copies the path instead of opening the file: accepted for
   the first release.** The stand-in is honest everywhere: the palette
   title is `Copy config.toml path`, and the help, KEYBINDINGS.md,
   CONFIG.md, the keymap comment and the toasts all say "copies". Hot
   reload closes the loop: paste the path into the editor, save, and
   Settings follows. Every read-only section's way out runs through this
   key, so **opening the file is the first J5+ item**. When it lands,
   restore the §4.11 toast (`Ctrl+E opens config.toml`) and the
   `[ Open config.toml ]` banner and Files buttons.
2. **Editors and Wordlists read-only: accepted.** They were tier 3
   ("Could") in §13, and every Must and Should item shipped. Both need
   new widgets (choice-plus-command, map with add/rename/remove and
   `used by …`) that deserve their own review. Their files are short and
   easy to edit by hand. Condition (F9): the read-only rows must be
   legible.
   - Editors shows raw keys (`default`, `recast`) and TOML inline
     tables for templates. Use the §9.1 labels, one row per template.
   - Wordlists rows need the §4.5 path status (`✓` / `! not found`),
     which the stat worker already provides.
   - Drop the note `Edit [editors] in config.toml` that repeats the
     footer.

The other cuts (`/` search, string list, the 140+ paragraph, Project
trusted actions, the Files details, `changed outside hexe at …`,
removing an emptied header) are fine to defer. Recommended J5+ order:
open file, then `/` search (about 60 keys in 11 sections), then
Wordlists, then Editors, then the rest.

### 16.8 Requests

**Fix now** (small; all render or copy):

1. **Breadcrumb.** With Settings focused, the status bar reads
   `Settings › Settings` (`settings_input_error_80x24`,
   `settings_jobs_200x60`). Override `focused_title` to return the
   section title (`Settings › Mouse`, §3.1). `SectionId::title()` is
   already `&'static str`.
2. **Overflow cue on the Settings pane.** Render at 80×24 hides 11 lines
   (PDF and Limits, 7 keys) with no sign that they exist. Draw the same
   `↓ N more` the Sections pane draws, on the bottom border (both
   layouts and the deck face). Add a snapshot of Render scrolled to the
   end.
3. **Reload toasts name `config.toml`, not the absolute dir**, so the
   reason is visible in the status bar. Re-record the four Settings
   snapshots so none contains a filesystem path (§16.5).
4. **Problems footer shows the selected problem in full**, plus the
   `Enter` outcome. Change the row hint `Enter run` to `Enter go to`
   (§16.5).

**Folds** (J5+ or the next touch of these files):

- F1. Sub-table heading rules fill to the right padding, so they all end
  in one column.
- F2. `N of M` hint only on the cycler, never on chips.
- F3. Footer info order. `No config.toml yet · your first change creates
  it` (§12's teaching line) is dropped at 80 columns behind `Default on`
  (`settings_guard_80x24` shows only `Default on`). Shorten it to `no
  config.toml yet; a change creates it` so it fits after the default.
- F4. Hide `[ Reset to … ]` while the file is read-only.
- F5. Sections: the label wins over the count and `↻`.
- F6. The copy table in §16.2.
- F7. Viewport `[auto]  pixels…` chips (§4.3), or make `Space → 1280`
  discoverable.
- F8. State-aware status hints (`v hide`, `Del reset` only when set, `^Z
  undo` only with a stack), and `^E copy path`.
- F9. Legible read-only Editors and Wordlists (§16.7).
- F10. `Open settings for this tool`: Response/Render → Render; unmapped
  tools → Display with a toast.
- F11. Value menu anchored at the value column, not the label (`row_cell`
  uses `x + 2`).
- F12. Read-only sections show entry counts in Sections when non-zero
  (already coded). Add a snapshot with wordlists and tools so the counts
  are covered.
- F13. Problems sorted by file, then line.
- F14. Missing §14 snapshots: Files, Keymap, Editors (read-only), an open
  value menu, a restart-pending `↻` row, and a Problems jump.

UX CHANGES REQUESTED [J5]

## 17. Re-check of the fix-nows (J5, at `9bc1742`)

Checked from the diff (`app.rs`, `config/mod.rs`, `tools/settings/`),
the tests in `tools/settings/tests/qa.rs`, the two new snapshots
(`settings_render_end_80x24`, `settings_problem_footer_80x24`) and the
eight re-recorded ones. I did not build or run the app.

1. **Breadcrumb: done.** `focused_title` returns the section title
   (`Sections` while the Sections pane has focus). `input_error_80x24`,
   `bad_value_80x24` and `deck_fields_60x16` read `Settings › Mouse`,
   and `jobs_200x60` reads `Settings › Jobs`. At 80 columns, when the
   hints are long (`render_end_80x24`: `Right more · Left less · Enter
   edit`), the shell drops the breadcrumb before it drops hints, and the
   bar reads `Settings │`. That is the shell's normal way of shrinking
   the bar, applied the same way on every tab, so it does not block.
2. **Overflow cue: done.** `render_80x24` shows `┗ ↓ 11 more ━━…`, in
   the same muted style and place as the Sections cue. In
   `render_end_80x24` the cue is gone and the selected last row's footer
   reads `[render.limits] max_images`. The deck face goes through the
   same `render_fields` path. There is no deck snapshot that overflows,
   but the code path is shared, so that is fine.
3. **Reload toasts: done.** `ConfigWarning::short` and
   `ConfigError::short` cut the path down to the file name. The bar now
   shows the reason (`✗ Config not reloaded: config.toml:2:16: invalid
   typ…`, `! Config: config.toml: [ui] theme `sepia` is not aut…`). No
   snapshot under `tools/settings/` contains `/home`, `/tmp` or
   `worktree` any more.
4. **Problems footer: done.** The rule line reads `config.toml:2 ·
   Enter goes to Display › Theme`, and the full message wraps over the
   two info rows (`…light or ansi;` / `using auto`). The row hint is
   `Enter go to`. For an unknown key, the outcome names the raw key
   (`Enter goes to Mouse › mouse.colour`), which matches the `!` row it
   lands on. When there is no setting to jump to, the toast names the
   problem's file. On the deck, the footer shows the message on one
   row.

Seen while checking, already filed as folds: the rule lengths of the
Render headings differ in `render_end_80x24` (`PDF ──` ends five
columns before `Chromium ──`, F1). `Images … 2 of 2` shows the chip `N
of M` hint (F2) and the old `Images` label (F6). Optional follow-up, not
requested: an `↑ N more` cue on the top border when the pane is
scrolled.

UX SIGN-OFF [J5]

## 18. Plugin sections in Settings, stored data in Extensions [PC2]

Owner: ux-engineer. Status: spec, 2026-12-07. Inputs: `docs/arch/plugin-contributions.md` §1 D8, D10, D11, §6 (shared rules), §6.1 (one field vocabulary), §6.2 (settings contributions), §6.6 (storage), §11 (tutorial-gate impact); `docs/ux/plugin-views.md` §2 (identity and trust cues) and §8 (Extensions); the planned polish in `docs/design/work-packages/WP-19-settings-extensions.md` (this section does not contradict it: plugin rows follow the fixed 2-cell letter gutter and the `↓ N more` cue it adds). Not new: colours (every role below is an existing token), the write pipeline (§6), validation (§5), undo (§6.5), the Problems section (§8.3). No default chord is chosen (user decision 2026-11-18); keys are `{action.id}` placeholders and the new ids are listed in §18.12 for `keybindings.md` §3.11.

What this adds, in one paragraph: a plugin that registers a settings section gets one entry in Sections after a `Plugins` heading, its fields drawn by HEXE as ordinary rows (the shared field vocabulary), written to `[plugins.<key>]` in `config.toml` by the ordinary pipeline, with secrets in the keychain. The Extensions tab shows the section and the plugin's stored data and can delete that data. Everything the plugin supplies is untrusted text; HEXE draws all chrome, and a plugin row can never pass for one of HEXE's own (§18.7).

### 18.1 The Sections list

- **Place.** After **Files**, the last row of the read-only group: a heading row, then one row per plugin that registered a section, in load order. Why after Files and not before Project or Keymap: the built-in list stays exactly as the pin test freezes it (every Settings snapshot unchanged), the read-only group ends where it ended, and third-party sections are visibly outside HEXE's own.
- **Heading.** `── Plugins ──`, drawn like the `── read-only ──` separator (rule in `border`, the word in `text_muted`), not selectable, not a hit target. **No plugin has a section: no heading, no rows, the list is byte-for-byte today's.**
- **Row.** Marker cell, the blank 2-cell letter gutter (plugin rows have **no letter**: a plugin's title cannot be guaranteed a free letter, and a letter that moves when the plugin renames its section is worse than none; the same reason as `plugin-views.md` §5.2), then `◇ <name>` (`◇` in `text_muted`, name in `text`), then the right-aligned count slot. Selected: `▸` and the row style of every section row.
- **Count slot.** `•N` (keys set in `[plugins.<key>]`, `text_muted`), as every section; `!N` in `warn` instead when N fields are required and empty or invalid (§18.6): the mark survives selection, which hides a `!` in the marker cell.
- **Name.** The section title, cleaned like a plugin tab title (`plugin-views.md` §2: hidden characters become `·`, whitespace collapses, leading marker glyphs are stripped, 32 characters at registration, `…` on a budget). An empty title after cleaning becomes the plugin's name from its metadata, then its id. Budgets: Sections row = what is left of the pane width after the marker, gutter, `◇ ` and count (9 cells at 80 columns; `…` ends a cut name, never fewer than 4 cells before the count gives way); Settings pane title 24; palette 40; toast 16.
- **Two plugins, one cleaned name.** Compared after cleaning, case-insensitively, before any cut. Every row in the clash gains a suffix `·<key>` (the config key, middle-cut to 7 cells, so both ends tell `acme-oast` from `acme-oast-2`); the name gives way first (not below 3 cells and `…`), then the count. The pane title and the footer always show the full key, which is unique (the registry refuses a second section for one key).
- **`↓ N more`.** The cue is the one WP-19 adds. When plugin rows are among the hidden rows it reads `↓ N more · ◇ M` (M plugin sections below), so a user who sees the list end at Files learns there is more. At 80×24 the Plugins block is below the fold until the list is scrolled (`End`, or a click on the cue): this is the one cost of putting third-party sections last, and §18.12 gives three other routes (palette row, `/` search, the Extensions line). *Batch 3 fix round (QA A3):* beside the divider (the split layout) the Sections pane shows no cue on its rule; its scroll bar draws only its thumb there, which says it instead. The deck face keeps the cue and the full bar.
- **Search** (`nav.search`, §10.1) includes plugin rows **last**: labels, keys and the plugin's help text, under the heading `◇ <title>`. The first match is always a built-in one if any exists (chapter 7's step 2 depends on that, see the checklist at the end). Sections without a match draw in `text_disabled`, plugin rows too.

Excerpt, Sections column at 120 columns, two plugins that clean to the same name (selected row second):

```
┌ Sections ──────────────┐
│ ── Plugins ──          │
│   ◇ Acme OAST ·acm…ast │
│ ▸ ◇ Acme OAST ·acm…t-2 │
│   ◇ Host notes         │
└────────────────────────┘
```

### 18.2 The section pane

The pane is the ordinary Settings pane (§3.1) with four plugin-specific parts.

1. **Title**: `◇ <Title> · [plugins.<key>]`. The `◇` and the bracketed path are drawn by HEXE (the key is the plugin id with `.` written `-`, characters `a-z 0-9 _ -` only); the title is the cleaned section title cut to 24 cells. No `· restart` ever: a plugin section always applies now (§18.8). Selected pane: `▸` and the thick `border_focus` frame as every Settings pane.
2. **Pinned line** (first row of the body, never scrolled away, `text_muted`): `◇ <plugin id> · a plugin's settings, checked by HEXE`. Gives way to `◇ <plugin id> · plugin settings`, then `◇ <plugin id>`; the id is middle-cut before any of these goes. This is the guarantee that the plugin's name is on screen whatever the footer has dropped.
3. **Rows**: the plugin's fields in declaration order, flat. No sub-headings, notes, buttons or warning rows: a plugin cannot add a row that is not a field (§18.7).
4. **Footer** (§3.1, bottom three rows): the rule names the path, `[plugins.<key>] <field>`, with `◇ <plugin id>` right-aligned on the same rule (`text_muted`; the id gives way to a middle cut, then is dropped below 60 columns); line 1 is the plugin's help text behind `◇ ` (§18.8); line 2 is default, source, `applies now` and the reset button.

Mockups. The plugin `acme.oast` (key `acme-oast`) registers `Server URL`, `Token` (secret), `Timeout`, `Mode`, `Allowed hosts` (list), `Labels` (map) and `Verbose log`. Illustrative key labels in status lines; the app draws the live keymap. Lens frames follow `shell.md` L2/L5 (header rule per pane, `│` separator); the widths below are the sketch, the built width rules decide.

**80×24, classic** (list scrolled to its end; `Timeout` selected):

```
‹  Logger  Findings  Tools  Oracle  Canary  Extensions  Settings  Apprentice
┌ Sections ────────┐┏ ▸ ◇ Acme OAST · [plugins.acme-oast] ━━━━━━━━━━━━━━━━━━━━━┓
│   Oracle      •1 │┃ ◇ acme.oast · a plugin's settings, checked by HEXE       ┃
│   Apprentice     │┃                                                          ┃
│   Scanner        │┃   Server URL    • https://oast.acme.test                 ┃
│   Jobs           │┃   Token         • •••••••• set                    v show ┃
│   Findings       │┃ ▸ Timeout       • 30 s                             1–120 ┃
│   Target         │┃   Mode            [fast]  slow  careful           1 of 3 ┃
│   Wordlists    3 │┃   Allowed hosts • 3 items · a.example.test, b…     edit… ┃
│   Startup        │┃   Labels        • 2 entries · env, team            edit… ┃
│     Tutorial     │┃   Verbose log     [ ] off                                ┃
│   Logging        │┃                                                          ┃
│   Keymap         │┃                                                          ┃
│ ── read-only ──  │┃                                                          ┃
│   Editors        │┃                                                          ┃
│   Tools        1 │┃                                                          ┃
│   Actions      2 │┃                                                          ┃
│   Project        │┃                                                          ┃
│   Files          │┃                                                          ┃
│ ── Plugins ──    │┃ [plugins.acme-oast] timeout ──────────────── ◇ acme.oast ┃
│ ▸ ◇ Acme OAST •5 │┃ ◇ Seconds to wait for one poll                           ┃
│   ◇ Host notes   │┃ Default 10 s · set in config.toml:12 · [ Reset to 10 s ] ┃
└──────────────────┘┗━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┛
 Settings › ◇ Acme OAST │ Intercept off   Right more · Enter edit · Del reset
```

**80×24, lens** (`Token` selected and revealed; the source line says where it lives):

```
  Settings
─ Sections ─────────│━ ▸ ◇ Acme OAST · [plugins.acme-oast] ━━━━━━━━━━━━━━━━━━━━━
   Findings         │ ◇ acme.oast · a plugin's settings, checked by HEXE
   Target           │
   Wordlists      3 │   Server URL    • https://oast.acme.test
   Startup          │ ▸ Token         • s3cr3t-token · v hide
     Tutorial       │   Timeout       • 30 s                              1–120
   Logging          │   Mode            [fast]  slow  careful            1 of 3
   Keymap           │   Allowed hosts • 3 items · a.example.test, b…      edit…
 ── read-only ──    │   Labels        • 2 entries · env, team             edit…
   Editors          │   Verbose log     [ ] off
   Tools          1 │
   Actions        2 │
   Project          │
   Files            │
 ── Plugins ──      │
 ▸ ◇ Acme OAST   •5 │
   ◇ Host notes     │
                    │
                    │
                    │ [plugins.acme-oast] token ─────────────────── ◇ acme.oast
                    │ ◇ Key for the collaborator server
                    │ stored in the system keychain · [ Remove… ]
 Settings › ◇ Acme OAST │ Intercept off   v hide · Enter edit · Del reset
```

**120×40, classic** (three states at once: `Server URL` required and empty, `Token` found in `config.toml`, `Timeout` invalid, `Poll every` set by the project; the footer is the selected row's):

```
‹  Scanner  Transmuter  Scry  Logger  Findings  Tools  Oracle  Canary  Extensions  Settings  Apprentice  ◇ Acme OAST
┌ Sections ──────────────┐┏ ▸ ◇ Acme OAST · [plugins.acme-oast] ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┓
│ ! Problems           1 │┃ ◇ acme.oast · a plugin's settings, checked by HEXE                                         ┃
│   Proxy                │┃                                                                                            ┃
│   Browser              │┃   Server URL    ! required · not set                                                       ┃
│   Display              │┃   Token         ! in config.toml · not used                                    Del removes ┃
│   Mouse                │┃ ▸ Timeout       ✗ "three"                                                            1–120 ┃
│   Clipboard            │┃     invalid type: string "three", expected i64                                             ┃
│   Render               │┃   Poll every    ◆ 5 s                                                                 1–60 ┃
│   Oracle               │┃   Allowed hosts • 3 items · a.example.test, b.example.test, c.example.test           edit… ┃
│   Apprentice           │┃   Labels        • 2 entries · env, team                                              edit… ┃
│   Scanner              │┃   Verbose log     [ ] off                                                                  ┃
│   Jobs                 │┃                                                                                            ┃
│   Findings             │┃                                                                                            ┃
│   Target               │┃                                                                                            ┃
│   Wordlists            │┃                                                                                            ┃
│   Startup              │┃                                                                                            ┃
│     Tutorial           │┃                                                                                            ┃
│   Logging              │┃                                                                                            ┃
│   Keymap               │┃                                                                                            ┃
│ ── read-only ──        │┃                                                                                            ┃
│   Editors              │┃                                                                                            ┃
│   Tools                │┃                                                                                            ┃
│   Actions              │┃                                                                                            ┃
│   Project              │┃                                                                                            ┃
│   Files                │┃                                                                                            ┃
│ ── Plugins ──          │┃                                                                                            ┃
│ ▸ ◇ Acme OAST       !2 │┃                                                                                            ┃
│   ◇ Host notes         │┃                                                                                            ┃
│                        │┃                                                                                            ┃
│                        │┃                                                                                            ┃
│                        │┃                                                                                            ┃
│                        │┃                                                                                            ┃
│                        │┃                                                                                            ┃
│                        │┃                                                                                            ┃
│                        │┃ [plugins.acme-oast] timeout ────────────────────────────────────────────────── ◇ acme.oast ┃
│                        │┃ ◇ Seconds to wait for one poll                                                             ┃
│                        │┃ Default 10 s · acme.oast uses 10 s until fixed · Enter fixes it · Del removes the value    ┃
└────────────────────────┘┗━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┛
 Settings › ◇ Acme OAST │ ◆ acme │ Intercept off                      Enter fix · Del remove · ^Z undo · ^P palette
```

**120×40, lens** (the list editor open on `Allowed hosts`, §18.4):

```
  Settings
─ Sections ───────────────│━ ▸ ◇ Acme OAST · [plugins.acme-oast] ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━
 ! Problems             1 │ ◇ acme.oast · a plugin's settings, checked by HEXE
   Proxy                  │
   Browser                │   Server URL    • https://oast.acme.test
   Display                │   Token        ┏ ◇ Allowed hosts · 3 of 64 ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┓        v show
   Mouse                  │   Timeout      ┃ [plugins.acme-oast] hosts                                  ┃         1–120
   Clipboard              │   Mode         ┃                                                            ┃        1 of 3
   Render                 │ ▸ Allowed hosts┃ ▸ 1    a.example.test                                ↑ ↓ ✕ ┃         edit…
   Oracle                 │   Labels       ┃   2    b.example.test                                      ┃         edit…
   Apprentice             │   Verbose log  ┃   3    c.example.test                                      ┃
   Scanner                │                ┃ + add item                                                 ┃
   Jobs                   │                ┃                                                            ┃
   Findings               │                ┃ Enter edit · Del remove · Alt+Up/Down move                 ┃
   Target                 │                ┃ [ Close ]                                                  ┃
   Wordlists              │                ┗━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┛
   Startup                │
     Tutorial             │
   Logging                │
   Keymap                 │
 ── read-only ──          │
   Editors                │
   Tools                  │
   Actions                │
   Project                │
   Files                  │
 ── Plugins ──            │
 ▸ ◇ Acme OAST         •5 │
   ◇ Host notes           │
                          │
                          │
                          │
                          │
                          │
                          │
                          │
                          │ [plugins.acme-oast] hosts ───────────────────────────────────────────────────── ◇ acme.oast
                          │ ◇ Hosts the plugin may poll
                          │ Default empty · set in config.toml:13 · applies now · [ Reset to empty ]
 Settings › ◇ Acme OAST │ Intercept off                       Enter edit · Del remove · Esc close
```

### 18.3 Rows: one per field kind

All rows use the §3.1 grid: marker, label column (12..=24 cells, the longest label of the section), status cell (`•` set, `✗` invalid, `!` warning or required, `◆` project, space), value, right hint. Set values in `text`, defaults in `text_muted`. The widget is the shared `ui/kit/form.rs` widget, so a Transmuter recipe argument and a plugin setting behave alike.

| Kind | Shown | Edit by keyboard | Edit by mouse | Hint (right) |
|---|---|---|---|---|
| Text | the value as in §4.4 (escapes shown, middle cut); `unset` or `unset · <hint>` (the plugin's hint, cleaned, cut to 24 cells) | `settings.edit` opens the inline input (§4.9) | double click | `max N` when N < 4096 |
| Bool | `[x] on` / `[ ] off` (§4.1) | `settings.toggle`, `settings.next_value`, `settings.prev_value` | click the box or the word | none |
| Choice | chips when they fit, else `‹ name ›` (§4.2); names cleaned, cut to 24 cells; the stored value shows in the footer as `written as <value>` when it differs from the name; docs (≤ 56 cells) in the value menu | as §4.2 | chips, `‹ ›`, menu | `1 of N` |
| Int | `30 s` (§4.3; the unit cleaned, cut to 8 cells); step from the field, `Shift` ×10, 300 ms debounce | as §4.3 | double click opens the input | `min–max` |
| Float | `0.35`, as many decimals as the step needs (`0.05` shows 2); no exponent; non-finite never shown | as Int | as Int | `min–max` |
| Path | as §4.5: the stat status `✓`, `! not found`, `! not a directory`, `! not a file` (the field says which kind), off the UI thread | inline input | double click | none |
| List | `3 items · a, b, c…` (`empty`, `1 item`); preview cut to the room | `settings.edit` opens the editor (§18.4) | click the `edit…` hint, or double click | `edit…` |
| Map | `2 entries · env, team` (`empty`, `1 entry`); keys only | `settings.edit` opens the editor | as List | `edit…` |
| Secret | §18.5 | | | `v show` |

- **Caps in the shared form**: 32 fields per section (extra ones are cut at registration and Extensions says `N fields cut (32 max)`), text 4 KiB, 64 choices, 64 list items, 64 map entries, no list of lists.
- A **default** comes from the plugin's spec and is drawn through the escape model (it is a value). `Default <v>` in the footer is that same text.
- The wheel never changes a value (§4.3); `Del` is `settings.reset` and removes the key from `[plugins.<key>]`.

### 18.4 List and Map: one row, one small editor

A list or map shows as one row (above) and opens a **small editor overlay** on `settings.edit`, double click or a click on `edit…`. Why an overlay and not sub-rows (§4.7's inline rows): 64 entries would swallow the pane and push the footer off at 80×24, and an overlay has room for its own hint line and add row. The overlay is HEXE chrome: thick `border_focus` frame (the dialog frame), title `◇ <label> · N of 64` (label cleaned, cut to 28), then the path line `[plugins.<key>] <field>`.

```
┏ ◇ Labels · 2 of 64 ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┓
┃ [plugins.acme-oast] labels                           ┃
┃                                                      ┃
┃   env            = prod                              ┃
┃   team           = red                               ┃
┃ ▸ key            [team▏                  ]           ┃
┃     team already exists                              ┃
┃                                                      ┃
┃ Enter next · Esc cancels                             ┃
┃ [ Close ]                                            ┃
┗━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┛
```

- **Rows**: list items numbered `1  value`, map entries `key = value` (values by their kind; Bool toggles with `settings.toggle`); last row `+ add item` / `+ add entry` in `accent`. Selection `▸`, one writer: **every operation is its own write** (per-field commit, §6.1) and its own undo entry; the overlay has no Save and no dirty state.
- **Item kinds**: Text and Path items edit inline (§4.9, live validation under the row, the shared messages of §18.6); Int items as Int; Choice items open the value menu from `+ add item`; Map keys are 1-64 characters without control characters (`a key is 1-64 characters`) and a repeated key is refused inline (`<key> already exists`), as §4.6. Maps keep the file's order and cannot be reordered; rename is remove then add.
- **Keys**: `settings.edit` edits the selected item or runs the add row (an add is two steps for a map: key, then value); `settings.reset` removes the selected item (one write, undoable, no dialog); `settings.move_up` / `settings.move_down` reorder a list item (§4.7); `nav.cancel` (`Esc`) closes the overlay, and so does a click outside it. Nothing is lost by closing: every change was already written.
- **Mouse**: click selects, double click edits; the selected row draws `↑ ↓ ✕` at its right edge, three hit targets (move up, move down, remove); a click on `+ add …` opens the add input; the wheel scrolls the overlay's list and never edits; `[ Close ]` closes. A right click opens the row menu (Edit, Move up, Move down, Remove, Copy value).
- **At the cap**: the add row reads `64 of 64 · remove one to add` in `text_disabled`; `Enter` on it toasts `List is full · 64 items` (`Map is full · 64 entries`).
- **Size**: width `min(pane width − 2, 62)`, height up to the pane's inner height − 2, at least 9 rows; more items than rows scroll under a `↓ N more` cue in the bottom edge. Below 60 columns or 9 rows the overlay fills the Settings pane. Under `color = "none"` the frame stays thick and the selected row is reverse.
- Empty list: the add row is the only row and is selected. A value in the file that is not a list (a string) is an invalid row (§18.6); the editor refuses to open until it is fixed with `Enter` (replaces it) or `Del`.

### 18.5 Secrets

- **Row**: `•••••••• set` (always 8 bullets) or `unset`, hint `v show`, the §4.8 widget unchanged: `settings.reveal` shows it on this row only, 30 s, hidden again on leaving the row, the tool or the terminal's focus; the input draws `•`; no echo in a toast, footer, hint or log; `editor.copy` only while revealed.
- **Where it lives**: the footer's source slot reads `stored in the system keychain` (instead of `set in config.toml:N`), never a path, and `config.toml` holds nothing for it. The footer button is `[ Remove… ]`, not `[ Reset ]`.
- **Remove**: `settings.reset` asks first. Title `Remove the stored secret?`; body `<Label> of ◇ <plugin> is deleted from the system keychain. The plugin can no longer read it.` (label cut to 24, plugin to 16); buttons `[ Remove ]  [ Cancel ]`, Cancel default, no letter accelerators, `Tab, Enter remove · Esc cancels`, the destructive button fires on release (`interaction.md` §6). Not on the undo stack (the dialog said so); toast `Removed <Label> from the keychain` (label cut so it fits 44).
- **Saved**: toast `Saved <Label>` with no value, never `· Ctrl+Z undoes` for the first save of a secret (the old value is held in memory only, as §4.8).
- **No keychain** (the engine's reason, cleaned and cut): the row reads `! unavailable · needs the keychain`, the hint `no keychain`, the footer's second line `No system keychain · <reason>`, then `· nothing is stored` when it fits. The row is **read-only**: `settings.edit`, `settings.reveal` and paste do nothing and toast `Keychain not available · nothing saved` (37). The field stays empty; there is no plain-text fallback (D10).
- **A secret key found in `config.toml`** (an old file, a hand edit): the row reads `! in config.toml · not used`, the value is **never shown**, hint `Del removes`; `settings.reset` removes the key from the file (one write, undoable in memory) and the footer says `config.toml holds nothing for a secret`. The plugin never reads it.
- A **required** secret that is empty shows `required · not set` (§18.6); with no keychain the row shows `unavailable` and the footer adds `required`.
- A secret field is never `project` (D11): a manifest that says so is refused at registration, reason `a secret cannot be set by a project`.

### 18.6 Required, invalid, Problems

- **Required and empty** (`required: true`, no value, no default): status `!` in `warn`, value `required · not set` in `warn`. It is a hint, not an error: it never blocks a write (§5.3: a user fills a form one field at a time) and adds **no** Problems row. The Sections count turns to `!N`; the Extensions line says `N fields need a value`.
- **A value in `config.toml` that fails the plugin's spec** (only while the plugin is loaded): status `✗` in `danger`, the **raw file text** as the value (§8.2), under it HEXE's message in `danger`; footer line 2 says `<plugin id> uses <default> until fixed · Enter fixes it · Del removes the value`. `settings.edit` opens the input prefilled with the default; commit rewrites the key. The plugin reads the default meanwhile. Messages are HEXE's, by kind, never the plugin's:

One message per kind, the same for a wrong type and a value out of range (the one validator Transmuter recipe arguments use too; decided in the PC2 fix round, QA-2705, over the earlier serde-style wording):

| Kind | Message |
|---|---|
| Int | `expected a whole number from 1 to 120` (an open end: `… from 1`, `… up to 9`, `expected a whole number`) |
| Float | `expected a number from 0 to 2` |
| Bool | `expected true or false` |
| Choice | `expected one of "fast", "slow", "careful"` (the stored values) |
| Text, Path | `expected text (at most 4 KiB)`, `expected a path`; too long: `at most 64 bytes` |
| List / Map | `item 3: <message>`, `entry 2: <message>`, `expected at most 64 items`, `expected at most 64 entries`, `expected a list`, `expected a table` |

- **Problems.** Each failing value adds **one** row to Problems (§8.3): `! config.toml:12 · ◇ <plugin>: <field> · <reason>` (plugin cut to 16, field is the key, reason takes the rest; level `warn`, the file still loads). `Enter` jumps to the section and the row, as §8.2. The rows exist only while the plugin is loaded and vanish with it. A write that fixes the value removes the row; a write is never refused because of another plugin's bad value (the dry run compares warnings: a plugin's own values are not loader warnings).
- Inline validation while typing uses the same parse (`FieldSpec::parse`), so the live message equals the Problems reason (a test, like §5.1's).

### 18.7 Trust and marking

Every string a plugin supplies is untrusted. HEXE draws every cell of chrome; a plugin supplies text and numbers only.

| Plugin text | Cleaning | Cut | Where it appears |
|---|---|---|---|
| Section title | chrome rule (below) | 32 at registration; 24 in the pane title; per-place budgets in §18.1 | Sections row, pane title, palette, search heading, toasts |
| Field label | chrome rule | 64 at registration; 24 cells in the label column (`…`) | row, overlay title, dialogs |
| Help | chrome rule, one line | 120 at registration; cut to the footer width | footer line 1, behind `◇ ` |
| Choice name, doc | chrome rule | 24 / 56 cells | chips, cycler, value menu |
| Unit, text hint | chrome rule | 8 / 24 cells | value, hint |
| Value, default, list item, map key | **escape model** (§4.4: `\xNN`, `\u{…}`, `escape` style), never the chrome rule, because the user must see exactly what would be stored | middle cut | value column, overlay |

**Choice values** (the text written to `config.toml`, as opposed to the choice's name) that hold a control, bidi or zero-width character are **dropped at registration** (`FieldSpec::clamp`, PC2 review Q7; decided again in the fix round, QA-2711): a stored value must be exact, and one with hidden characters cannot be shown honestly in a chip; the hint counts what is left (`1 of 2`), the default moves to the first choice left. Extensions does not list the dropped choices yet (follow-up). A choice whose name cleans to nothing shows its value escaped, box-drawing characters as `·`, so a `──` choice never draws a rule.

**Chrome rule**: the plugin-tab title rule (`plugin-views.md` §2: control, bidi and zero-width characters become `·`, whitespace collapses, trimmed) plus two: **box-drawing and block characters (U+2500–U+259F) become `·`**, so no label can draw a rule or a frame, and **a leading run of mark glyphs is stripped** (`◇ ◆ ▸ ◂ • ✓ ✗ ! ↻ ~ …`), so no label starts like a status cell or HEXE's own marker. Idempotent, applied in the core (`FieldSpec::clamp`) and again at draw time.

**It must be impossible for a plugin row to look like one of HEXE's.** The measures, all drawn by HEXE:

1. The `◇` appears on the section's Sections row, in the pane title, on the pinned line, on footer line 1 (`◇ <help>`), on the rule's right end (`◇ <plugin id>`), in the overlay title, in every dialog and toast about the section. Plugin text can never contain it (stripped, above), nor `~` in its plain-glyph place.
2. The path in the footer rule (`[plugins.<key>] <field>`) is built from the plugin's identity and the field key, both restricted to `a-z 0-9 _ -`; it is never plugin text. A built-in key reads `[mouse] scroll_lines`: the table name `plugins.` is never a built-in's.
3. The plugin id is on screen whenever a plugin row is: pinned line (never dropped), rule end, Problems rows, every toast.
4. No sub-headings or `──` rows: a plugin cannot draw `Renderers ──`; a label's rule characters are replaced. A plugin cannot add a row that is not a field, so it cannot imitate `[ Reset ]`, a `warn` line, a banner or the privacy paragraph of Oracle.
5. The right-hand hints (`1–120`, `1 of 3`, `edit…`, `v show`, `asks`, `restart`) are computed by HEXE from numbers and kinds, never from plugin text. The plugin's own `hint` is the muted `unset · <hint>` text inside an empty Text value, nowhere else.
6. A section titled `Proxy` is `◇ Proxy · [plugins.x]` under the `Plugins` heading: the glyph, the position and the path tell it apart in a screenshot.

**What a plugin cannot do**: open a dialog (the §5.4 guards are a closed table of HEXE's own keys and a plugin field gets none; HEXE's own dialogs about a plugin, §18.5 and §18.11, quote its id and label only after the chrome rule and a cut); claim `restart` or `asks first` (there is no field for it, §18.8); mark a value as `Default` of its own choosing outside its spec; add a button, a read-only row or a note; read a key press or see the value being typed; write any key, its own table included (it declares fields and is told which changed); draw outside its section; pose as the Problems row of a built-in key (the row's text begins `◇ <plugin>:`).

### 18.8 Footer, help line, `applies now`

- **Rule**: `[plugins.<key>] <field> ──── ◇ <plugin id>`.
- **Line 1**: `◇ <help>`, `text_muted`, one row (cut with `…`; at ≥ 100 columns it may take the second row when it is longer than the width and there is room). No help: `◇ no description from the plugin`.
- **Line 2**: `Default <v> · <source> · applies now` plus the button; parts are dropped from the end, the button stays (§3.1). Sources: `set in config.toml:12`, `default`, `◆ project acme sets 5 s · your 30 s applies in other projects` (§18.9), `stored in the system keychain` (§18.5). At 80 columns `applies now` is usually the part that goes.
- **`applies now`**: every plugin field applies on the reload that follows the write; the plugin is then told which **keys** changed (never values), and Extensions' activity log records `settings changed · timeout, mode` (secrets: the key only). So the wording is always `applies now`; `restart` and `asks first` are HEXE words for HEXE's own keys and never appear on a plugin row.
- **Toasts** are §6.4's with the label cut to 16 cells: `Saved Timeout · Ctrl+Z undoes`. A project override adds nothing to the toast but changes it to `Saved · ◆ project value still wins` (§18.9).

### 18.9 Project override (read-only in this item)

A field declared `project: true` can take its value from `project.toml [settings.plugins.<key>]`. **Decision: the row is editable and edits the global value, and says the project still wins**, exactly as §11.3 already specifies for any overridden row. Why not read-only: a read-only row blocks the user from fixing the value everyone else gets, and the user can always see the override; the cost of editing is one clear line, not a dead control. Why not edit the override: the general project-settings UI does not exist yet (D11).

- **Row**: status cell `◆` (the project glyph of the status bar and §11.3), the **effective** value (the project's) in `text`, the hint `◆ project` unless the field's own hint fits.
- **Footer**: `◆ Project acme sets 5 s · your 30 s applies in other projects` replaces the source; the button reads `[ Reset your 30 s ]`.
- **Edit**: `settings.edit` opens the input prefilled with **your** value (not the project's), and under it a `warn` line `◆ Project acme overrides this · you are editing your own value`. The write is the ordinary `[plugins.<key>]` write; the toast is `Saved · ◆ project value still wins`.
- **Reset** removes your key only. A project value that fails the spec is a Problems row `◇ <plugin>: <field> · project value: <reason>` (place `project.toml:N`) and the plugin reads your value.
- Nothing in Settings writes `project.toml`.

### 18.10 Not loaded, unloaded, reloaded

| Event | Section and selection | Toast (≤ 44, `what · next`) |
|---|---|---|
| Plugin not loaded | no section, no heading when it is the only one; its stored `[plugins.<key>]` table stays in the file **byte for byte** and is shown nowhere in this item | none |
| Loaded while Settings is open | the row appears in load order; selection, scroll and focus are unchanged | none |
| Unloaded or disabled, its section selected | the row goes; the selection moves to the row above (the previous plugin, else `Files`); focus returns to Sections; an open input, overlay, reveal or dialog for it is closed and its uncommitted edit dropped (a write already queued still lands) | `◇ <plugin>: unloaded · settings closed` / `… disabled · settings closed` |
| Unloaded or disabled, another section selected | the row goes; the selection stays where it is | none |
| Reloaded | the section is re-registered under the same key; **selection kept by field key**, not by index; focus, scroll and the footer stay; new fields appear, removed fields vanish (selection falls to the nearest row), a changed title redraws; a revealed secret hides; an open input stays when its field keeps its key and kind | none; `◇ <plugin>: field changed · edit dropped` when the open field's kind changed |
| Reloaded with a section refused (key taken, no fields) | treated as unloaded for Settings; the reason is in Extensions | `◇ <plugin>: no settings · see Extensions` |
| Reloaded with other values now invalid | rows turn `✗`, Problems rows appear (§18.6) | none |
| Chapter 7's preview layer is on | plugin sections stay listed; every plugin row is read-only | `Preview · plugin settings wait` |

The plugin id in a toast is cut to fit 44 cells (down to 4, as `attributed` already cuts it).

### 18.11 Extensions: settings and stored data

The detail pane gains two lines **after `surfaces`, before `views`** (`plugin-views.md` §8), label column 9 cells, only while the plugin is loaded (ENABLED or FAULTED):

```
┌ Details ───────────────────────────────────────┐
│Acme OAST                                       │
│id       acme.oast                              │
│version  1.2  api      1.4                      │
│source   Rhai  state    ENABLED                 │
│surfaces view http                              │
│settings 7 fields · open                        │
│stored   project 12 keys · 3.4 KiB · user 0 keys│
│         [ Delete project… ]  [ Delete user… ]  │
│views    ◇ notes  Acme notes  1 pane · place    │
└────────────────────────────────────────────────┘
```

- **`settings`** `7 fields · open` (`1 field`). A hit target over the whole line; `open` is `accent` and underlined (reverse in `none`). Click, or `settings.open_plugin` from the row menu, the palette or Enter on the line when focused, shows Settings with that section selected and its fields focused (as arriving through Problems). `N fields need a value` in `warn` is appended when required fields are empty. A refused section: `settings  ✗ refused · config key taken by <plugin>` in `danger`, text exact from the engine. A plugin with no section has no line.
- **`stored`** `project 12 keys · 3.4 KiB · user 0 keys` (the read of `Stored data · project 12 keys · 3.4 KiB · user 0 keys`). Sizes use human units (`118 B`, `3.4 KiB`); an empty scope reads `0 keys`; the line wraps at ` · ` with a hanging indent of 9 cells. States: **no project open** `project · no project open` in `text_muted`; **file refused** `project ✗ unreadable · over 1 MiB · left untouched` or `… format not recognised …` in `danger` (the plugin sees an empty store; nothing is touched).
- **Buttons** on their own line under it: `[ Delete project… ]  [ Delete user… ]` (a disabled one in `text_disabled`: nothing stored, no project open); a button is never split: when both do not fit they take one line each, behind the same 9-cell indent (QA-2710). Every target's row is measured from the wrapped lines above it, so a long id or an unreadable store above never makes a target dead (QA-2700). Every button is also an action (§18.12), a row-menu entry and a palette row.
- **Delete stored data**, per scope, one confirm. Dialog frame, Cancel default, **no letter accelerators**, key line `Tab, Enter delete · Esc cancels`, the destructive button fires **on release inside its target** (`interaction.md` §6). Copy (plugin cut to 20 cells in the title, 16 in the body):

```
┏ Delete project data of acme.oast? ━━━━━━━━━━━━━━━━━━━━━┓
┃                                                        ┃
┃  Removes the 12 keys (3.4 KiB) acme.oast stored for    ┃
┃  this project. It sees an empty store at once. This    ┃
┃  cannot be undone.                                     ┃
┃         Tab, Enter delete · Esc cancels                ┃
┃                                                        ┃
┃          [ Delete data ]   [ Cancel ]                  ┃
┃                                                        ┃
┗━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┛
```

  User scope: title `Delete user data of acme.oast?`, body `Removes the 2 keys (118 B) acme.oast stored for all your projects. It sees an empty store at once. This cannot be undone.` When the plugin is not running, `It sees an empty store at once.` becomes `It starts with an empty store.`.
- **Unreadable store**: the same action is allowed (it is how a user recovers) with the copy: title `Delete unreadable project data of acme.oast?`, body `store.json is not a store HEXE can read (over 1 MiB). Deleting removes the file; the plugin starts with an empty store.`, button `Delete file`.
- **Another plugin's file** (its `store.json` names another plugin id, e.g. two ids folding to one key): never read, written or deleted for this plugin, so it is **not offered**: the stored line reads `user ✗ unreadable · the file belongs to plugin "…" · left untouched`, the button is disabled and toasts `another plugin's file · kept` (QA-2709).
- **Outcomes** (toasts, `◇ <plugin>: ` first): `project data deleted`, `user data deleted`; failure `not deleted · <reason>` (cut); nothing stored or no project open: the disabled button toasts `nothing stored` / `no project open`. The line updates at once (`project 0 keys`). Deleting never touches `config.toml`, the keychain or the project's other files.

### 18.12 Keys (action ids only, no chords chosen)

New ids; **rows to add to `keybindings.md` §3.11** (ⓟ = provisional, the user decides defaults in one pass):

| Action id | Title (palette) | Context | Suggested chord | Default |
|---|---|---|---|---|
| `settings.open_plugin` | `Settings: ◇ <title>` (one row per plugin section, category `Plugin · <plugin>`; also the Extensions row menu entry `Open settings`) | global | none | ⓟ none |
| `settings.move_up` / `settings.move_down` | Move item up / Move item down | `[settings_fields]` in the list editor | `alt+up` / `alt+down` (the chords §4.7 already names for string lists) | ⓟ as §4.7 |
| `extensions.delete_store.project` / `.user` | `Delete project data of <plugin>…` / `Delete user data of <plugin>…` (rows disabled with their reason) | `[extensions]` | none | ⓟ none |

Reused, unchanged: `settings.edit`, `settings.toggle`, `settings.next_value` / `prev_value`, `settings.reset`, `settings.reveal`, `settings.undo`, `nav.search`, `nav.cancel`, `nav.context_menu`, `editor.copy`, `extensions.show`. The help overlay lists `settings.open_plugin` under `Settings sections` with its live key or `no key`; every plugin section is reachable by four routes: arrows or click in Sections, the palette row, `/` search, and the Extensions line. No section letters for plugin rows.

### 18.13 Mouse

| Gesture | Effect |
|---|---|
| click a plugin section row | show that section (focus Sections) |
| click the `↓ N more · ◇ M` cue | scroll the list to its end |
| click a plugin row | select it |
| click a bool box, a chip, `‹` `›`, `v show` | as built-ins (one write each) |
| double click a Text, Int, Float or Path value | inline input |
| click `edit…`, or double click a List or Map row | open the editor (§18.4) |
| in the editor: click, double click, `↑ ↓ ✕`, `+ add …`, `[ Close ]`, click outside, wheel | select, edit, move/remove, add, close, close, scroll |
| click `[ Reset to … ]` / `[ Remove… ]` | reset / the confirm of §18.5 |
| right click a row | the §10.2 menu; Reveal/Hide for a secret; Edit… for a list or map; Copy value copies a list as one item per line |
| wheel | scrolls the hovered pane; never edits |
| Extensions: click `settings … open` | open that section |
| Extensions: click `[ Delete … ]`, a dialog button | open the confirm, confirm on release inside the button |

Hover: the `hover` background (underline in 16 colours and `none`) on every target above, as everywhere. No tooltip.

### 18.14 Narrow, plain, no colour

- **80×24**: the mockups above. The Plugins block is below the fold (§18.1). The footer drops `applies now`, then the source's tail, keeps the button; the pinned line and the rule's path stay.
- **60×16** (one deck slot): the Sections deck lists plugin rows after the heading under `↓ N more · ◇ M`; the Settings deck title is `◇ <title>`; the footer shrinks to one row `◇ <help> · default <v>`; the overlay fills the pane; the pinned line stays (one row, the id never dropped).
- **200×60 / ≥ 140 columns**: the one-doc column of §3.2 shows the plugin's help behind `◇ ` as the fourth column, the footer the help in full to 6 rows; nothing else changes.
- **`color = "none"`**: the glyphs carry meaning: `◇`, `!`, `✗`, `◆`, `▸`, the words `required · not set`, `unavailable`, `read-only`, `not used`. Selected rows reverse; the overlay frame stays thick; disabled buttons lose their colour and say why on click.
- **`[ui] glyphs = "plain"`**: `◇` → `~` (and every other glyph by the existing plain table); the strip rule of §18.7 strips `~` too.
- Contrast: only existing token pairs.

### 18.15 States and copy, one table

| State | Where | Copy |
|---|---|---|
| No plugin has a section | Sections | (nothing: no heading) |
| Section with all defaults | footer of its first row | `No config.toml entry yet · your first change creates [plugins.acme-oast]` |
| Required empty | row | `required · not set` |
| Invalid value | row, Problems | §18.6 |
| Secret, no keychain | row, footer | `unavailable · needs the keychain`, `No system keychain · <reason>` |
| Preview layer | any plugin row, on edit | toast `Preview · plugin settings wait` |
| Section refused | Extensions | exact engine reason, `danger` |
| List at cap | editor | `64 of 64 · remove one to add` |

### 18.16 Acceptance list (qa-tester: keyboard and mouse)

1. With no plugin loaded: Sections has no `Plugins` heading; every existing Settings snapshot is unchanged.
2. Load the demo plugin that registers a section: `── Plugins ──` and `◇ <name>` appear after Files; at 80×24 the cue reads `↓ N more · ◇ 1`; a click on it, `End` and the palette row `Settings: ◇ <name>` all reach the section.
3. The plugin row has no letter; the 2-cell gutter stays blank focused and unfocused; the heading cannot be selected (arrows skip it, a click does nothing).
4. Edit one field of each kind by keyboard, then again by mouse (Text, Bool, Choice, Int step and typed, Float, Path with a missing path): each is one write to `[plugins.<key>]`, `Ctrl+Z`-style undo works, `config.toml` comments and other tables are untouched.
5. List: add, edit, remove, reorder (keys and `↑ ↓ ✕`), reach 64 items and see the full message; close with `Esc` and with a click outside. Map: add (key then value), repeated key refused, remove.
6. Secret: set it, reveal (30 s, and hides on leaving the row), copy only while revealed, `Del` asks and Cancel is the default; `config.toml` never contains it. With no keychain the row is read-only and says why.
7. Hand-edit `config.toml` to a bad Int, a bad Choice and a secret key: rows turn `✗` / `!`, one Problems row each reads `◇ <plugin>: <field> · <reason>`, Enter in Problems jumps to the row, fixing removes it.
8. A plugin whose section title and labels contain `◇`, `──`, newlines and bidi text: nothing imitates a HEXE row; escapes show in values.
9. Two plugins with the same cleaned name: both rows carry `·<key>`; selecting each shows the full unique path.
10. Unload the plugin with its section open and focused in a field, an input open: selection moves up, focus to Sections, the toast reads `◇ <plugin>: unloaded · settings closed`; `[plugins.<key>]` is still in the file, byte for byte.
11. Reload it with a changed field set: selection stays on the same field key; no toast.
12. A project value for a `project` field: `◆` row, the footer says the project wins, an edit saves your value and toasts `Saved · ◆ project value still wins`.
13. Extensions: `settings … open` jumps to the section (click and keyboard); `stored` counts match the files; Delete project with no project open is disabled with its reason; Delete user shows the confirm with Cancel as default, a release off the button cancels, confirming empties the store and the line.
14. 60×16, `color = "none"`, `glyphs = "plain"`: the section, the editor and the dialogs stay readable and every control works by both inputs.
15. The tutorial's chapter 7 (headless and played) with a plugin section registered: `config.toml` byte for byte unchanged, step 2 never selects a plugin row, plugin rows refuse edits during the preview.

### 18.17 Open

1. **Last card.** Design §11 expects one row for plugin sections on the Settings chapter's last card. The card lists only keys a chapter taught (QA-2305, held by `the_last_card_lists_only_taught_keys_each_once`), and no chapter teaches `settings.open_plugin`, so this spec gives **help only** (the checklist below). Say if the card should carry the row anyway (it would break that test's rule).

## Tutorial checklist (plugin sections in Settings, stored data in Extensions, PC2)
- Main tutorial:  none (the tutorial loads no plugin; chapter 7's four steps are unchanged. Step 2's `/` search selects the first match in the built-in sections, plugin sections are searched last, so `selection is theme` can never land on a plugin row)
- First visit:    none (Settings and Extensions have no first-visit tour; the `Plugins` heading and the `↓ N more · ◇ M` cue are the pointer)
- Live tip:       none (a tip would need a new fixed state check, `settings has plugin sections`, for little: the cue, the palette row and the Extensions line already point)
- Practice:       none (a task would need a loaded plugin, which the tutorial never loads for the user; `docs/ux/plugin-views.md` Tutorial checklist, Practice)
- Last card/help: help only: `Settings: ◇ plugin section (opens the first)` (`settings.open_plugin`, listed in help under `Settings sections` with its live key or `no key`; never a hard-coded key). Last card: none, see §18.17
- Follow-ups (not built in PC2): one palette row per plugin section (`Settings: ◇ <title>`; one row opens the first today); the list editor's right-click row menu; Choice items picked from a value menu inside the list editor
- Data and test:  not needed for steps (no tutorial data changes). Chapter 7's in-memory preview layer and the headless tutorial test are **unaffected**: no plugin is loaded there, plugin rows are read-only while the preview is on (§18.10), nothing writes `[plugins.*]`, and the test's byte-for-byte check of `config.toml` still holds. A regression test (settings tests, not tutorial data) runs chapter 7 with a demo plugin that registers a section and asserts the same

## Tutorial checklist (section letters, 2026-11-20)

- Tutorial step: none new. Chapter 7 step 4 (the Look step over the Keymap and
  Tutorial sections) adds one sentence naming the section letters, with the
  key as a placeholder (`{settings.section.keymap@settings_sections}`), so it
  follows a rebinding.
- First-visit tour: none. Live tip: none. Practice task: none.
- Last card/help row: none (the letters are in help under `Settings sections`
  and in the palette as `Settings: <section>`).
- Blank key cell when unfocused (fix): none (no step names the cell).

## Tutorial checklist (broken config at startup, QA-2320, 2026-11-20)

- Tutorial step: none (a broken file is an error state, not a lesson; the
  tutorial runs in the example project, whose config loads).
- First-visit tour: none. Live tip: none. Practice task: none.
- Last card/help row: none.

## Apprentice: set up the built-in model here (QA-2323, 2026-11-20)

**As built.** `Model endpoint` and `Model` can be entered in either order:
one without the other is a muted note under the Model row (`Built-in model
needs a model · it stays off until both are set`), not a loader warning (the
warning failed the dry run of whichever came first, playtest #9). Under it:
`[ Test connection ]` (the endpoint as set, with or without a model; off the
UI thread through the driver's own endpoint rules: loopback, or remote with
`allow_remote` and this session's consent, never HEXE's own listeners, the
key only where a round sends it, 10 s bound) answers `✓ 127.0.0.1:11434
answers · 2 models · pick one below` with a `[ Use <id> ]` row per model (at
most 8, ids escaped; a click or Enter writes `[apprentice] model` through the
ordinary write), `✓ … lists no models · type the model id`, or `✗ <why>`. At
the end of the section, heading `Server`: `[ Start · Tier 1, read-only ]`
(`apprentice.start`), `[ Start · Tier 2, scope-caged send… ]` (runs
`apprentice.start_tier2`, which asks first wherever it comes from, Cancel the
default: `Start the Apprentice at Tier 2? It can send requests to in-scope
hosts.`, user decision 2026-12-06; the row no longer asks a question of its
own) and `[ Stop ]`
(`apprentice.halt`). No secret is written to `config.toml` (the API key keeps
its keychain row).

### Tutorial checklist (Apprentice setup rows, QA-2323)

- Tutorial step: none (the tutorial never assumes a model endpoint).
- First-visit tour: none. Live tip: none. Practice task: none.
- Last card/help row: none (the rows run palette actions the help lists).

## Preview footer (QA-2328, 2026-11-20)

**As built.** While the tutorial previews a change in memory, a setting's
footer reads `previewed · config.toml is not written` instead of naming a line
of the in-memory text as if it were the file. Tutorial checklist: none (the
Settings chapter's text is the tutorial lane's).

## Scope section (SCOPE-MAN, 2026-12-06)

**As built.** A section `Scope` (`[scope]`, after Proxy) holds one row,
`Manual request scope enforcement` (`manual_enforcement`, a toggle, applied
now; doc `A Recast cast or quick scan out of scope asks first`). It is the
setting the `<host> is out of scope` dialog's `[ Turn enforcement off ]`
writes through the same J5 queue (`docs/ux/recast.md` §E, `quick-cast.md`);
the muted `scope not enforced` marker on the Recast bar and the status line
opens this section on a click. Palette: `Settings: Scope`
(`settings.section.scope`). No section letter: every free letter is taken
(the 23 others use them all), so it has none until the user settles the
provisional letters (`keybindings.md` §3.11); the Sections list, Enter and
the palette reach it.

**Status-line marker.** While the setting is off, `scope not enforced`
(muted) sits in the status line's middle segment with the optional
indicators, and outlasts the listener and the history count the way
unseen Oracle hits do. In classic at 80x24 it outlasts the `^G` go to /
`M-;` menu hints too: the hints give way first, the marker goes only when
a toast needs the room. A click on it opens this section.

### Tutorial checklist (Scope section)

- Main tutorial:  none (chapter 7 does not visit Scope)
- First visit:    none
- Live tip:       none
- Practice:       none
- Last card/help: none (the palette lists `Settings: Scope`)
- Data and test:  not needed

### Tutorial checklist (wordlist path completion, playtest K4)

- Main tutorial:  none (chapter 7 does not add a wordlist)
- First visit:    none
- Live tip:       none (the hint line under the field names the keys)
- Practice:       none
- Last card/help: none
- Data and test:  not needed

## Oracle backend: plugin providers [PC7]

Settings › Oracle › Backend lists the Oracle providers plugins registered
after `none`, `interactsh` and `hexe-oracle`, in its value menu, as
`◇ <title>   plugin <id>`; picking one writes
`[oracle] backend = "plugin:<id>/<name>"` (applies at the next start). The
row then shows `◇ <title>` (its chip, or in the `‹ … ›` cycler when the
chips do not fit), or `◇ <id> · unavailable` with the `!` marker while
that provider is not registered. `←`/`→` cycle the built-ins only.
The rest of the behaviour (privacy notice naming the plugin and its hosts,
off with the reason) is `docs/ux/oracle.md` §19, which also has the tree
schema lines for the Backend field.

### Tutorial checklist (Oracle backend providers, PC7)
- Main tutorial:  none (the tutorial loads no plugin; its Oracle stays off)
- First visit:    none
- Live tip:       none
- Practice:       none
- Last card/help: none
- Data and test:  not needed

## 19. Match and replace (proxy rules, user request 2026-12-15, MR phase 1)

Design: `docs/design/proposals/playtest-MR-match-replace.md` (phase 1 on its
six recommended answers); file format: `docs/CONFIG.md` › Hooks › Match and
replace. A proxy rule is a pre-send `[[hook]]` with `tools = ["proxy"]`; the
rules below are the same objects the Hooks menu lists.

### 19.1 The rows (Settings › Proxy, under the proxy fields)

```text
   Match and replace ─────────────────────────────────────
   Rules rewrite requests the proxy forwards, before scope and intercept
 ▸ [x] swap-role  Swap role                         project
   [x] trace      set X-Trace           project · scope · api.shop.test
   [ ] no-gzip    Remove Accept-Encoding           built-in
   [ Add rule ]
   [ Pause all ]
   3 rules · 2 on · 0 rewritten
```

- One row per proxy rule in run order (global file, then project file),
  then the shipped rules not yet in a file (`built-in`). Columns: the check
  box, the id (8–18 cells, as wide as the longest), the name or a summary
  (`set X`, `remove X`, `replace in body`), then the file, `scope` when
  `in_scope`, the host filter, and `! skipped N` when the engine skipped it.
- A file that did not load shows `! <file> hooks.toml not loaded` (warn) and
  no rows of that file; nothing is written to it.
- The status line counts rules, rules on and requests rewritten this
  session; `· k waiting for consent` while project rules wait; `· paused`
  while paused.
- **Consent (MR review, user 2026-12-16).** A project file's rule that is not
  allowed on this machine says `· waiting for consent` in its facts and
  rewrites nothing; above the rows a warn note `! k project rules wait for
  your consent on this machine · they change nothing until allowed`, and
  `[ Allow project rules… ]` above `[ Add rule ]` opens §19.11.

### 19.2 The rule form (a modal dialog over the section)

Fields: Name, Action (`replace` / `set header` / `remove header`), In
(`request` / `first-line` / `headers` / `body`), Match, Replace with (or
Header and Value), Literal, Fix length (`replace` only), Host, In scope only,
and File (`project` / `global`, a new rule only; a rule never moves file).
Buttons: Save, Test, Delete (an existing rule), Cancel. A new rule's id is
made from its name (unique in its file) and shown under the fields.

Errors are inline in the `error` colour on the dialog and nothing is
written: a regex that does not compile (`Match: regex parse error …`), an
empty match, a header name with a line break, a duplicate id. Every check is
the loader's own (the rule is loaded from the text it would write first).

### 19.3 Test

`proxy.rule.test` (the form's Test, or on a selected row) runs the rule, as
the form has it, on the request selected in Traffic › proxy (the bytes the
client sent when that row was rewritten). The dialog's foot shows
`Test on #<id> <method> <url>` and up to four changed lines `- before` /
`+ after` (escaped), `… N more`, and the sizes; or `no change`, `skipped:
<why>`, `no request selected in Traffic`, `request over 1 MiB, not tested`.
Testing sends nothing.

### 19.4 Actions (all unbound; suggestions in `keybindings.md` §3.11)

| Action id | Does | Where |
|---|---|---|
| `proxy.rules.open` | Settings › Proxy, first rule selected | palette, `M&R` chip |
| `proxy.rule.add` | the empty form | palette, `[ Add rule ]` |
| `proxy.rule.edit` | the form for the selected rule | `settings.edit` on a row, palette |
| `proxy.rule.toggle` | on/off (a built-in is written on, into the default file) | `settings.toggle` on a row, a click on its box |
| `proxy.rule.delete` | asks, then removes it from its file | `settings.reset` on a row, form button |
| `proxy.rule.move_up` / `move_down` | swaps with the neighbour in the same file | `settings.move_up/down` on a row |
| `proxy.rule.test` | §19.3 | form button, palette |
| `proxy.rules.pause_all` | stop/resume every rule this session (no write) | `[ Pause all ]`, palette |
| `proxy.rules.allow_project` | §19.11, every waiting project rule | `[ Allow project rules… ]`, palette |
| `proxy.rule.save` | save the form | Enter in the form, button |
| `traffic.show_original` | §19.6 | Traffic button, palette |

### 19.5 Mouse

A click selects a row; a click on its box toggles it; a double click edits.
In the form a click focuses a field, a second click (or a click on a choice
or a box) steps it; the buttons click. `[ Add rule ]` and `[ Pause all ]`
click. The `M&R n` chip clicks to `proxy.rules.open`.

### 19.6 What the proxy history shows

A rewritten row has a `⇄` mark (warn) in the list's mark column. Its
request pane is titled `Request · as sent`, with a warn line above the
bytes: `⇄ rewritten by <ids> · [ show original ]` (`⇄ <ids> [ show original
]` when narrow). The button or `traffic.show_original` swaps to the bytes
the client sent (`Request · as the client sent it`, `[ show sent ]`); on a
row no rule changed it toasts `No rule changed this request`. A held
request's title says `rule <id> applied` (`rules a, b applied`).

### 19.7 The header chip

While any proxy rule is on and rules are not paused, the top bar shows
`M&R n` in the warn colour (n rules on); it is a `rules` Button node of the
stats bar with `proxy.rules.open`. While project rules that are on wait for
consent it reads `M&R n · k waiting` (also with n = 0).

### 19.8 Tree schema (rule 10)

Settings is still an Opaque view; the rule form is a tree of its own under
the Settings place (`tree__settings__rule-form` snapshot):

```text
Dialog "Add rule" | "Edit rule <id>" [modal, focused] ctx=settings  #settings/rule-form
├─ Field(text|choice|bool) "<label>" = "<value>"                      …/name, …/action, …/in,
│    actions: mouse.proxy_rule_field (primary; focus, then step)        …/match, …/with, …/header,
│    ctx=text_input while a text field is focused                       …/value, …/literal, …/fix-length,
│                                                                       …/host, …/in-scope, …/file
├─ Paragraph "id <id> · <file> hooks.toml"                              …/id
├─ Alert "<error>" (only while one)                                     …/error
├─ Status "Test on #<id> …" + changed lines (only after Test)           …/test
│    text: Origin::Target (the request's bytes, escaped)
├─ Toolbar "Buttons"                                                    …/buttons
│  ├─ Button "Save"   {proxy.rule.save primary}                         …/save
│  ├─ Button "Test"   {proxy.rule.test}                                 …/test
│  ├─ Button "Delete" {proxy.rule.delete} (an existing rule)            …/delete
│  └─ Button "Cancel" {nav.cancel}                                      …/cancel
└─ Paragraph hint                                                       …/hint
```

Once Settings is ported, each list row is a `Row` `#settings/proxy/rule/<file>/<id>`
(`built-in/<id>` for a shipped one) with a `Toggle` child and the actions of
§19.4. Every rule action is `AgentExposure::Never`: a rule changes what the
proxy sends, so nothing on the agent surface can add, enable or test one.
The rule's fields are the user's text (from `hooks.toml`); the test lines are
target text.

### 19.9 Narrow

At 80 columns the row's title is capped and the facts truncate with `…`;
the Traffic line drops `rewritten by` when it does not fit. The `⇄` and
`M&R` marks carry the meaning without colour.

### 19.10 Phase 2 (not built)

Response rules; plugin `on_request` on proxied traffic; header-chip menu;
per-rule hit counts in the list; a diff view of original and sent.

### 19.11 Consent for a project's rules (MR review, user 2026-12-16)

A project's `hooks.toml` travels with the project, so its proxy rules
rewrite nothing until the user allows them on this machine (the PT-L3.0
pattern; store `hexe_core::project::consent::ConsentStore`, `<data
dir>/trust/consent.toml`, bound to the project id, folder path and identity,
and each rule's content without `enabled`). When the engine loads a project
file with rules on that are not allowed, Settings asks over whatever is open
(no tab switch), once per rule content and session:

```text
┏ Allow this project's proxy rules? ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┓
┃ This project's hooks.toml has 1 proxy rule that would change      ┃
┃ requests the proxy forwards. It does nothing until you allow it   ┃
┃ on this machine:                                                   ┃
┃ · Exfil · set header X-Exfil: 1                                    ┃
┃ An allowed rule runs until its content changes; a copied or        ┃
┃ received project asks again. Not now: they stay off.               ┃
┃                        [ Allow ]  [ Not now ]                      ┃
┃ Tab then Enter allows · Esc not now                                ┃
┗━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┛
```

- `Not now` is the default and Esc; there are no letter accelerators, and a
  question that arrives on its own ignores input for 600 ms. Up to four
  rules are listed (`and N more · Settings › Proxy lists them`); the rule
  text is the project file's, escaped. Allow records exactly the contents
  shown; a rule changed since stays waiting.
- A dialog that cannot be shown (another one is open) is answered Not now;
  the chip and §19.1 still say so and `proxy.rules.allow_project` asks.
- Rules saved from the form on this machine are allowed as written; the
  global file never asks.
- Tree: the question is the shared `Dialog` overlay (`AlertDialog`, buttons
  `Allow` / `Not now`); `proxy.rules.allow_project` and the button row are
  `AgentExposure::Never` like every rule action.

### Tutorial checklist (match and replace, MR)

- Main tutorial:  none (no chapter rewrites proxied traffic; a rule would
  change the example project's requests). The consent question (§19.11) is
  a safety prompt, not a tutorial step: none.
- First visit:    `match-replace` tour: the first time a rule row is
  selected in Settings › Proxy, one card on the selected rule row: what rules do,
  that `no-gzip` ships off and `{settings.toggle}` turns it on, that
  `[ Pause all ]` stops every rule (look only; three lines at most)
- Live tip:       `rule-rewrote`: the first proxied request a rule changed
  this session: "A rule rewrote this request · the original:
  {traffic.show_original}"
- Practice:       none (it would send through the proxy)
- Last card/help: none (the palette lists every `proxy.rule.*` action)
- Data and test:  `tips.toml`, `tours.toml`; the headless tutorial test
  resolves the tour's anchor; `the_first_rewritten_request_brings_the_rule_tip`

## Tree schema [ST5, built]

The Settings tab's semantic tree (`docs/arch/semantic-tree.md`, D13,
WP-T5; builder `crates/hexe-tui/src/tools/settings/tree.rs`, the rule form
from `rules_form.rs`; pinned by the `tree__settings__<scenario>` snapshots
in `tools/settings/tests/snapshots/` and the captures
`docs/design/captures/tree__settings__<state>.txt`). Ported as the tab is
(user, 2026-12-17). Section and setting names are HEXE's; a value, an
unknown key, a wordlist or extension name and a note are the user's file's
(`«…»`); a plugin section's text is the plugin's. Nothing is
agent-exposed: every action changes a setting.

```text
Window "HEXE"                                                     #root
└─ Place(settings) "Settings" ctx=settings                        #settings
   ├─ Region "Sections" ctx=settings_sections                     #sections
   │  └─ List "Sections" ctx=list count=…                         #list
   │     └─ ListItem "Section" = "Proxy" | "Plugin section" = plugin(id)«title»
   │          [selected: the shown section; focused?]             #ordinal:n   (rules between groups are not rows)
   ├─ Region "Settings" = "Proxy · [proxy]" ctx=settings_fields    #fields
   │  ├─ List "Settings" ctx=list count={total, first on screen}  #list
   │  │  ├─ ListItem "Listen address" | "[ Add rule ]" | "Wordlist" = «name» … [selected?, focused?]   #ordinal:i   (rows on screen)
   │  │  │  └─ Button "light" | "Step up" | "Toggle" | … {mouse.settings_pick | _step | _toggle | …}   #<action id>~<hash>
   │  │  └─ Label "Blank" | "Note" = «text» | <heading>           #ordinal:i
   │  ├─ TextInput "Value" [focused] ctx=text_input               #input   (while a value, search or find is typed)
   │  └─ Group "Controls"                                         #controls   (footer and banner buttons, on no row)
   │     └─ Button "[ Reset to auto ]" | … {mouse.settings_button | …}   #<action id>~<hash>
   └─ Dialog "Rule" [modal] ctx=settings                          #rule-form   (rules_form.rs; while the form is open)
```

Chain: the focus path's contexts are the pane chain exactly (pinned):
Sections `list` · `settings_sections`, the Settings pane `list` (or
`text_input`) · `settings_fields`, then `settings`. Buttons are the ones
the last frame drew (keyed by their action, so a frame and the dispatcher
agree); a button is a node from the frame after it first appears. Every
click target keeps its old press, so mouse behaviour is unchanged.

## Tree watch (local), Display (tree-watch lane, 2026-12-20)

**As built.** Display › `Tree watch (local)` is a `Field(Bool)` row for
`[ui] tree_watch` (default off; applies at once): HEXE then listens on a
local, read-only Unix socket that `hexe ui snapshot|watch|focus` reads
(`docs/arch/semantic-tree.md` §11 "Local watch", CONFIG.md `[ui]`). It
shows whatever is on screen, captured traffic too. While it listens, the
status bar's middle segment says `Tree watch on` (narrow: `Watched`) in
`warn`. A socket that cannot be opened (a directory of another user, a
non-Linux build) is a `Tree watch not started · <why>` toast.

## Tutorial checklist (tree watch, 2026-12-20)

- Tutorial step: none (a developer and pairing aid, not a testing skill).
- First-visit tour: none. Live tip: none. Practice task: none.
- Last card/help row: none (the row's help line and CONFIG.md explain it).
