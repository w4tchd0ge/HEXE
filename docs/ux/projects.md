# Projects spec (V0: pickers, switch dialog, project name)

Owner: ux-engineer. Status: **reviewed at `7c36b37` (implementation
`b727a86`): changes requested, §10**. Shared rules live in `shell.md`
(tab bar §2, status bar §4, toasts §5, palette §7, dialogs §8),
`interaction.md` and `theme.md`. This file records only what is specific
to projects.

Engine facts this spec builds on: a project is a directory
(`project.toml`, `history.sqlite`, `scope.toml`, `oast/`,
`recast.json`) guarded by a `flock` on `project.lock`. Named projects
live under `<data>/projects/<name>/`; any directory can be one. The CA is
shared. What is **not** saved in V0: pending intercepts, running attacks,
scans and tool runs, Ritual tabs, Transmuter and Scry contents.

## 1. What it is

A project concept with a startup prompt (§11): without `--project` or
`--temp`, hexe asks which project to open (`[startup] mode = "prompt"`,
the default; `"last"` keeps the V0 behaviour of opening the last project,
else `default`). Four palette actions reach the pickers: `New project…`,
`Open project…`, `Recent projects`, and `Save project as…` for a
temporary project. On the command line: `--project <name|path>`,
`--temp` and `--list-projects`.

## 2. Restart on switch (decision 1: accepted)

Switching re-executes hexe into the other project after the normal
shutdown and terminal restore. **Accepted for v1.** Comparable tools also need a
restart (a startup wizard) to change project. A process per project
keeps the lock model simple: the kernel drops the lock when the process
dies, so it is never stale. And no subsystem needs a half-tested
"detach and reattach" path. Conditions:

- The user always confirms first (§5), and the dialog says that hexe
  restarts.
- The new instance confirms the switch with a toast (§6), because below
  ~130 columns nothing else shows which project is open.
- If the exec fails, stderr names both ways out (built for the target
  project). It also names the previous project (§8 request 12).
- In-place switching (no restart) is not planned. Revisit it only if
  Coven (the reserved `[coven]` table) needs a live session to survive a
  switch.

## 3. Key bindings (decision 2: none by default)

The three actions **get no default chords.** Switching is rare (once per
engagement), restarts the app and drops unsaved state, so it should not
be one stray keystroke away. Comparable tools have no shortcut for it either. The free
plain chords (`Ctrl+O`, `Ctrl+G`, `Ctrl+B`, `Ctrl+K`) are worth more to
later tools. `Ctrl+O` in particular is the obvious "load file" chord for
Scry and Transmuter. Users can bind `app.project_new`,
`app.project_open` and `app.project_recent` in `keymap.toml`. A bound
chord is then armed as Confirm in the switch dialog (`shell.md` §8, B7
amendment).

Discoverability without a chord:
- **Palette.** All three titles contain "project", so typing `proj` finds
  them. Fold into J1: palette keywords, so that `switch` also finds Open
  project… (request 14).
- **Mouse.** The tab-bar label (§7) opens `Open project…`. That picker
  lists the recent projects first and also takes a path, so it beats
  Recent, which is only a list (request 5).
- **Help overlay (J1).** The header names the open project (§7). The
  Application section lists the three actions as "no key · palette".

## 4. Pickers

A palette-styled overlay: the title, a `› ` text line, rows, and in the
bottom border the open project (`now: acme`, left) and the keys
(`Enter pick · Esc close`, right). The same keyboard and mouse model as
the palette:

| Input | Effect |
|---|---|
| typing, paste | edits the text line; the selection returns to row 0 |
| `↑`/`↓`, `Tab`/`Shift+Tab`, wheel over the box | move the selection |
| `PgUp`/`PgDn`, `Home`/`End` | page, first, last |
| `Backspace`, `Ctrl/Alt+Backspace` | delete a char, clear the line |
| `Enter`, click on a row | pick (a disabled row does nothing) |
| `Esc`, click outside | close |
| `Ctrl+Q` | the quit dialog |

Rows, as built:
- **New project.** One row: `Create project <name>  <path>` or
  `Create project in <path>`, or a disabled row that says why not.
  **Placeholder (playtest B6, 2026-12):** the empty text line shows today's
  local date as `YYYY-MM-DD` in `text_muted` (UTC when the local offset is
  unknown). **`Enter` on the empty line creates the project of that name**
  (the user's answer of 2026-12-13; before it was a hint only). The row
  under the line is the hint and the mouse target: `Create project
  2026-12-13 · Enter creates it · or type a name, or a path`; `Enter` or a
  click on it picks it, and the usual check and restart confirmation
  follow. The date is never typed into the line.
  **A date name already taken** (a known project or the open one) is never
  opened or overwritten from the empty line: the row offers the first free
  `<date>-2` … `<date>-99` and names both, `Create project 2026-12-13-2 ·
  2026-12-13 is taken · Enter creates this one`. (A *typed* name that
  exists keeps its own row, `Open <name> · exists already`.) A folder of
  that name the list does not know is refused by the create check as any
  other (`… exists already · Open project…`). Without a data directory,
  or with all 99 names taken, the row is the disabled `Type a project
  name · letters, digits, - _ . · or a path elsewhere`. The date is
  read when the picker opens (render stays pure) and is the fixed mock day in
  tests and UI captures. `Save project as` keeps its `Type a name, or a path
  for a folder elsewhere` placeholder and creates nothing on an empty line.
- **Open project.** A typed path first (`Open ./engagement`), then the
  recent and known projects (`name  path`), filtered. The open project
  is last and disabled (`· open now`).
- **Recent projects.** The recent list only, with the same row form.

Status bar while a picker is open: `Tool › <Picker title> │ …` on the
left, and on the right the hints `Enter pick · Esc close · ^P palette`
(request 9: as built they read `Enter run`, copied from the palette).

## 5. Switch dialog (decision 4: destructive only when something is held)

The dialog follows `shell.md` §8 to the letter. It is a quit with a
restart, so it uses the quit dialog's rule:

- **Something held** (`AppState::held()` is not empty: pending
  intercepts, a running attack, scan or tool run): **destructive.**
  `danger` frame, **`Cancel` selected**, key line `Y switches · Esc
  stays`. If the user bound a project chord, that chord is armed and
  named first, as in `Ctrl+O or Y switches`. The dialog can also open
  late, over an editor, after the off-thread check. Enter must never
  throw away intercepted traffic.
- **Nothing held: affirmative.** `accent` frame, `Switch` selected, key
  line `Enter switches · Esc stays`. History, scope, Recast and
  Oracle are saved, so a restart loses nothing the user cannot get
  back.

```
┏ Switch project? ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┓
┃                                                         ┃
┃              hexe restarts in engagement               ┃  ← text
┃         2 intercepted messages will be dropped          ┃  ← held, most severe first
┃             1 Ritual attack will stop                 ┃
┃           The proxy on 127.0.0.1:8080 restarts          ┃
┃                Y switches · Esc stays                   ┃  ← text_muted
┃                                                         ┃
┃                [ Switch ]   [ Cancel ]                  ┃
┗━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┛
```

Body: at most 4 lines.
1. `hexe restarts in <label>`. The label is the project name, or the
   path as typed, cut to 36 cells.
2. When something is held, up to 3 held lines. If more are held, the
   third is `and N more`.
3. The proxy line reads **`restarts`**, not `will stop`: the proxy comes
   back on the same listener.
4. When nothing is held, a second line says what is kept:
   `History, scope and Recast are saved` (37 cells). Oracle is
   left out to fit 60 columns. It is saved too, and its payloads keep
   working.

Buttons: **`Switch`** (answers the title) and `Cancel`. As built the
button reads `Restart` under a `Switch project?` title. The body already
explains the restart.

**Open gap (fold into a later persistence item).** Unsaved Ritual tabs
and Transmuter or Scry contents are not in `held()`. That gap also
affects the quit dialog. When those tools are persisted, or when they
report `held()` lines (`3 Ritual tabs will close`), both dialogs pick
the lines up with no further change.

## 6. Feedback after the switch

The new instance shows one Info toast (4 s): `Opened project engagement`.
The name is ellipsized so the toast stays within 44 cells. The toast
appears only after an in-app switch, not at every start. Notes the
opener already toasts (`Project default upgraded · id created`) take
precedence, and they also name the project.

## 7. Where the project name shows (decision 3)

The rule is one name, shown in one place at a time on the grid, and
always reachable within one keystroke.

| Width | Where |
|---|---|
| every tool label fits beside it (≈130+ columns with a short name) | tab bar, right end: ` ◆ acme ` in `text_muted` (built). A click opens Open project… (request 5; built: Recent). |
| otherwise | status bar, middle segment, last item: `│ ◆ acme`, `text_muted`, at most 16 cells (`…` cut). It ranks **after every tool hint and before the listener** (`shell.md` §4 rule 5, V0 decision below): it never costs a tool hint, and `› Pane`, `N in history` and the listener give way to it. `M-M menu` and `^Q quit` only take what is left after it. A click opens Open project… |
| always | **terminal title** (OSC 2): `acme · hexe`, sanitized like the label. The previous title is saved on start and restored on exit and before a restart (`CSI 22;2t` / `CSI 23;2t`). Set by the terminal guard, not by `render`. Opt-out: `[ui] set_title = false`. |
| always | the picker's bottom border (`now: acme`, built), and the J1 help-overlay header: `Project acme · ~/…/projects/acme`. |

This is a spec only. The J1 agent owns the status-bar hint code and
builds the status-bar item there (request 10). At 80×24 the bar is full
in most panes, so the item usually shows from about 100 columns. The
terminal title and the help header are what the user can rely on at
80×24.

Never show the `◆` label in both bars at once: the tab bar draws it, or
the status bar does.

**Priority (V0 decision, after QA-68).** The name is part of the
middle segment, so it is settled with the left and middle segments
against the tool hints only. Give-way order, first to go first:

1. `› Pane`
2. `N in history`
3. the listener (`127.0.0.1:8080 · `)
4. `│ ◆ acme`
5. tool hints, lowest priority first

`M-M menu`, then `^Q quit`, take only the room left after that. The
intercept state, `N pending`, `Proxy stopped` and an Oracle
problem or unseen hits never give way.

Why the name outranks the listener: growing the window must never
remove an item. The listener only exists in the wide form (100+
columns). If it outranked the name, a tool with 50–65 cells of hints
(Transmuter, for example) would show the name at 99 columns, lose it to the
listener at 100 and get it back at about 110. That is the QA-68 bug
again. The listener's information is never lost when it gives way: a
stopped proxy still shows `Proxy stopped`, and the address is in the
HTTP history empty state and in Proxy settings. The name has the
terminal title and the help header, but titles are opt-out and many
setups (tmux without `set-titles`) never show them.

Why the name outranks `M-M menu`: the menu hint shows only when a row
is selected. As built at `a013a95` the name yields to it, so on HTTP
history at 120 columns, selecting the first row swaps the name out and
the listener back in. That breaks the A6 rule that the middle segment
does not change with the selection (`theme.md` §10). With the order
above, only `M-M menu` (and `^Q quit`) depend on the selection (§10,
request 17).

## 8. Copy and empty states (decision 5)

The toast rule is `shell.md` §5: `what · next step`, at most 44 cells.
Paths in toasts are cut **from the left** (`…/eng/acme`), because the tail
is the part the user typed. Hidden characters become `·` (built).

| Situation | Where | Copy |
|---|---|---|
| Recent, no other project yet | disabled first row | `No other projects yet` · detail `New project… creates one` (the open project's row stays below it) |
| Recent, filter matches nothing | disabled row | `No matching projects` · detail `Esc, then Open project… for paths` |
| Open, filter matches nothing, not a path | disabled row | `No matching projects` · detail `a path with / opens a folder` |
| New, empty line | `Create project <date>` (built, playtest B6) | detail `Enter creates it · or type a name, or a path`; date taken: `Create project <date>-N` · `<date> is taken · Enter creates this one`; no data directory: disabled `Type a project name` |
| New, bad name | disabled row (built) | `Not a valid name` · `letters, digits, - _ . (or a path with /)` |
| New, name exists | **enabled** row | `Open acme` · detail `exists already` (Enter opens it instead of dead-ending; request 7) |
| No data directory | disabled row (built) | `No data directory` · `type a path instead` |
| Picked path missing (Open) | toast, Error | `No project at …/x · New project… creates it`; in the startup prompt, where a `Create project …` row is listed below, `No project at …/x · Create project below creates it` and that row is selected (CQ-8) |
| Picked folder not a project | toast, Error | `…/x is not a hexe project` |
| Manifest from a newer hexe | toast, Error | `acme needs a newer hexe` |
| Foreign `project.toml` | toast, Error | `…/x/project.toml is not hexe's` |
| Permission denied | toast, Error | `Cannot open …/x · permission denied` |
| Locked by another hexe | toast, Warn | `acme is open in another hexe · pid 4242` (no pid: `acme is open in another hexe`) |
| Picked the open project by path | toast, Info (built) | `acme is open already` |
| CLI: locked at start | stderr (built) | keep, and add the next step: `close it, or pick another with --project` |

Startup with an unreadable manifest is built: it is set aside as
`project.toml.bad` and a toast says so. Keep that.

**Picker stays open on refusal (fold, request 8).** Today a pick closes
the picker, and the refusal arrives as a toast, so a typo in a path
means reopening the palette and retyping. Wanted: the picker stays open
while the check runs. The row shows `Checking…` in `text_muted`, and
input is ignored apart from Esc. A refusal becomes a disabled row under
the text line, with the toast copy above, and the text is kept for
editing. Success closes the picker and opens the dialog.

## 9. Review checklist (V0 at `7c36b37`)

1. **Obvious what to do?** Mostly. The placeholders teach
   (`Type a name, or a path for a folder elsewhere`). The dead ends are
   the Recent list on a fresh install (only the disabled open project,
   with no explanation) and `exists already`.
2. **Keyboard and mouse parity.** Yes: rows click and wheel, a click
   outside closes, and the tab-bar label opens the picker. There is no
   right-click menu, and none is needed.
3. **Hidden things.** The three actions are reachable only through the
   palette (decided: §3). The project name is invisible below ≈130
   columns (§7).
4. **Consistency.** The picker matches the palette. It differs in the
   `Enter run` hint and in the switch dialog breaking §8 (Enter is the
   default even when traffic would be dropped).
5. **Sizes.** At 80×24 the snapshots are fine. At 60×16 the picker sits
   at body row `h/6` = 2, which is the pane's top border, so it should
   share the palette's J1 anchor (request 13). With a long name the
   bottom-border `now: <32 cells>` collides with `Enter pick · Esc close`
   below about 66 columns (request 11). Below 60×16 the "too small"
   screen stays, and overlays draw on top of it (shell §9).

## 10. Requests (V0 review)

Fix now:
1. Switch dialog per §5: when `held()` is not empty, make it destructive
   with `Cancel` selected and the key line `Y switches · Esc stays`. Arm
   a user-bound project chord as Confirm and name it first. When nothing
   is held, keep the affirmative form. Today the dialog is `destructive`
   but still selects `Restart`, and its line says `Enter restarts` (the
   `Dialog::quit` default). Add a regression test for both cases.
2. Switch dialog body: the proxy line reads `The proxy on <listener>
   restarts`. Cap the held lines at 3 *including* `and N more`. Today
   `take(3)` after `Dialog::quit`'s cap of 4 can drop the summary line.
3. Switch dialog copy: the button reads `Switch`, the key lines read
   `switches`, and when nothing is held the second line is
   `History, scope and Recast are saved`.
4. Picker empty states per §8: Recent gets `No other projects yet ·
   New project… creates one` (today "No recent projects" can never
   show, because the open project is always listed), and the Recent and
   Open no-match rows get their details.
5. A click on the tab-bar `◆ name` opens `Open project…`, not
   `Recent projects`.
6. After an in-app switch, the new instance toasts `Opened project
   <name>` (§6).

Fold (V0 follow-ups unless another item is named):
7. New picker: an existing name gives an enabled `Open acme · exists
   already` row instead of a disabled dead end.
8. The picker stays open during the off-thread check and shows a refusal
   inline, keeping the typed text (§8).
9. Status-bar hints while a picker is open read `Enter pick · Esc close`
   (J1, which owns the hint code).
10. Project name in the status bar below the tab-bar threshold (§7). This
    goes to J1. The help-overlay header names the project (J1).
11. Picker bottom border: when `now: <name>` and the key text don't both
    fit with a 2-cell gap, drop the key text (the status bar repeats it).
12. Exec failure: stderr also prints `hexe --project <previous>` as the
    way back.
13. Anchor the picker at the same body row as the palette (`shell.md`
    §7 J1 fold), so its border never lands on a pane border at 60×16.
14. Palette keywords (J1): `switch` and `workspace` match Open project….
15. Refusal toasts per kind, with left-cut paths, per the §8 table
    (today: `Cannot open: <raw reason>`, cut on the right).
16. Terminal title (OSC 2) with push/pop restore and
    `[ui] set_title` (§7). Owner: the terminal-guard code, not J1.

### J1 review (status of #9, #10, #13, #14)

- #9 done. The picker status reads `Proxy › New project │ Intercept off │
  ◆ default   Enter pick · Esc close`, approved.
- #10 built: `│ ◆ name`, at most 16 cells, leftover room only, before `^Q
  quit`, never shown together with the tab-bar label, and a click opens
  Open project…. The help header line `Project acme · ~/…/projects/acme`
  is built too. There is no snapshot yet of either one with a project
  open outside the picker (fold, J1-7): add a status-bar snapshot at
  100×30 with a project and a free pane (Extensions), one at 80×24 where
  the item must *not* show, and the help header with a project at 80×24.
- #13 done. The picker uses the palette's anchor.
- #14 done. `switch` and `workspace` find Open project… without
  highlighting anything on the row, which is right, because the word is
  not on the row.

### V0 re-check (at `ee36912`: fixes `550d5e7` + `35c0b85`)

Read against the code, the tests and the picker snapshots.

| # | Status |
|---|---|
| 1 | Done. Something held: destructive, `Cancel` selected, `Y switches · Esc stays`. A bound chord is armed and named first (`Ctrl+O or Y switches · Esc stays`). Nothing held: affirmative, `Enter switches · Esc stays`. Both cases have regression tests, and Enter with traffic held no longer switches. |
| 2 | Done. `The proxy on <listener> restarts`. `cap_held` keeps 3 lines with `and N more` counted. The quit dialog keeps `will stop`. |
| 3 | Done. The button is `Switch`, the key lines read `switches`, and the saved line reads `History, scope and Recast are saved`. |
| 4 | Done. `No other projects yet · New project… creates one`, with the open project's row below it. The no-match rows have their details. |
| 5 | Done. A click on `◆ name` opens Open project…. |
| 6 | Done. The toast is `Opened project <name>`, held to 44 cells. It shows only after an in-app switch, and an opener note wins. |
| 7 | Done. The row is `Open acme · exists already` and is enabled. Typing the open project's own name gives a disabled `open now` row. |
| 8 | Done. `Checking…` ignores everything but Esc, Quit and a backdrop click. A refusal shows as the first row, the picked row stays selected, the text is kept, and editing clears the refusal. Closing drops the pending check. |
| 9, 10, 13, 14 | Done in J1 (see above). |
| 11 | Done. The keys are dropped unless there is a 2-cell gap. |
| 12 | Done. stderr also prints `hexe: or go back with: hexe --project <previous>`. |
| 15 | Done. Refusals are worded per kind (`ProjectRefusal`) and paths are cut from the left. The worst case, NotFound, gives `No project at …e/x · New project… creates it` (44 cells). |
| 16 | Done in the V0 fix round (QA-66). `TerminalGuard::set_title` pushes the title (`CSI 22;2t`) and sets `acme · hexe` (OSC 2, hidden characters as `·`); `restore` pops it (Drop, panic hook, external editor, restart). `[ui] set_title = false` turns it off. |

New from QA:
- NotOwned reads `…/x belongs to another user` (Error; up to 20 cells for the path). Accepted: it says why, and there is no next step the app can offer.
- Folders open to group or others are tightened to 0700 on open and logged only. Accepted: nothing for the user to do.
- The set-aside manifest notes are too long (see fold V0-1).

Folds (V0 follow-ups, not blockers):
- **V0-1.** The startup notes `project.toml unreadable · kept as
  project.toml.bad, id kept` / `…, new id` are 59/58 cells. The status bar
  cuts them at 80 columns, and the part that differs (`id kept` / `new id`)
  is the part that gets cut. Use `Unreadable project.toml set aside · id
  kept` (43) and `Unreadable project.toml set aside · new id` (42). The
  `.bad` file name stays in the log line.
- **V0-2.** The inline refusal row uses the disabled-row style, so it
  looks like an empty state. Draw its label in `danger` (`warn` for
  Locked), and add 80×24 snapshots of the `Checking…` and refusal states.
  Neither state has a snapshot today.
- **V0-3.** Inline refusals can use the row width for the path instead
  of the 44-cell toast budget. In the picker, `…e/x` tells the user less
  than the full row would. Toasts (picker closed) keep 44.

### V0 fix-round review (at `806aeb9`: fixes `a013a95`)

QA-68 is fixed in principle: the sweep proves the name is never in both
bars and never lost while the barest row has room. The order (§7) is
accepted, with one correction. The picker snapshots `picker_checking`,
`picker_refusal_locked` and `picker_refusal_not_a_project` are good: the
refusal row is a full-width sentence, the pid is whole, the path is cut
from the left, and `Checking…` reads as a state, not a row.

Fix now (blocks V0):
17. **The name must not yield to `M-M menu`.** `project_item` counts
    `M-M menu` as a hint the name may not cost (`kept` filters only
    `Quit`). Because the listener now gives way to the name, the
    selection flips the middle segment. On HTTP history at 120 columns
    with the listener running: no row selected gives
    `Proxy │ Intercept off │ ◆ acme`; select a row (the row menu becomes
    enabled, so `M-M menu` wants 11 cells) and the row becomes
    `Proxy │ 127.0.0.1:8080 · Intercept off`, with no name. Measure the
    name against the tool hints and pinned `^P palette` only, like
    `choose_layout` does for `› Pane` and the listener. `M-M menu` and
    `^Q quit` fill what is left. Add a test: with the listener running,
    the status row left of the first hint is the same with and without
    a selected row at 100, 120 and 130 columns. Also extend the sweep to
    a state with a selected row.

Folds (not blockers):
18. While the project picker is open, the status bar shows `◆ default`
    and the picker's bottom border shows `now: default`, so the name is
    on screen twice. Leave the status item out while
    `Overlay::Projects` is open. The border already names the project.
19. `picker_refusal_not_a_project`: the refusal text runs into the
    right border (`…acme is not a hexe project┃`). Keep a 1-cell
    gutter on the right as on the left. Cut the path one cell more.

### V0 polish round (requests 17–19)

| # | Status |
|---|---|
| 17 | Done. `project_item` measures the name against the tool hints and `^P palette` only, so `M-M menu` and `^Q quit` take what it leaves. On HTTP history with the listener running, the row left of the first hint is the same with and without a selected row (`a_selection_does_not_change_the_status_row`, 100/120/130 columns), and the QA-68 sweep (60..200, every tool) now also runs with a selected row. Measured with the listener running and all five history hints: at 120 the row is `Proxy │ Intercept off │ ◆ acme` (the listener has given way to the name); the listener comes back next to the name from 127 columns; from 134 the tab bar has the name. Between 101 and 109 columns `c comment` outranks the name, so it is left out there. |
| 18 | Done. No `◆` status item while `Overlay::Projects` is open; the border's `now: <name>` names it. |
| 19 | Done. The inline refusal row keeps a 1-cell gutter on the right (`…acme is not a hexe project ┃`); the path is cut one cell more. |

## 11. Startup prompt and temporary projects (QoL)

**Startup prompt.** The project picker in a `Startup` mode, drawn over an
empty screen before the app starts: `hexe · HTTP EXploitation Engine`
centred on row 1, the authorised-use line on the last row, the picker at
the palette's anchor. Title `Open a project`, placeholder `Type to
filter, a new name, or a path`, bottom border ` hexe ` left and
`Enter open · Esc quit` right.

```
                         hexe · HTTP EXploitation Engine
  ┏ Open a project ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┓
  ┃› Type to filter, a new name, or a path                                   ┃
  ┃▸ Temporary project  deleted on quit unless saved                         ┃
  ┃  engagement  /work/engagement                                            ┃
  ┃  acme  /d/projects/acme                                                  ┃
  ┃  Create project 2026-12-13  Enter creates it · or type a name, or a path ┃
  ┗ hexe ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━ Enter open · Esc quit ┛
```

Rows:
- No text: `Temporary project` first (so `Enter` at once is the
  fastest start, and it never touches a real project), then the recent
  projects (newest first) and the known ones, then New project's own
  empty-line row (§4, playtest B6): `Create project <date> · Enter creates
  it · or type a name, or a path`, or `Create project <date>-N` when the
  date is taken. `Enter` on it, a click or a double click creates that
  project, exactly as in the app's New project… picker (one function
  builds the row for both; QA-2917: it was a disabled `New project · type
  a name, or a path` hint, so `Enter` on it did nothing and said nothing).
  Without a data directory it is the disabled `Type a project name` row.
- A name: the matching projects (fuzzy, best first), `Create project
  <name>` when it is free (an existing name is listed once, as itself),
  or the bad-name row, then `Temporary project`.
- A path: `Open <path>`, `Create project in <path>`, the matching
  projects, then `Temporary project`.

Input is the picker's (§4): typing, `↑`/`↓`, wheel, `Enter` or a click
picks. `Esc` clears typed text, and with none quits hexe (exit 0, nothing
opened); `Ctrl+Q` quits. A click outside the box does nothing (there is
nothing under it to go back to). The pick is opened and locked on the
blocking pool while the row reads `Checking…` and input is ignored; a
refusal is the inline refusal row of §8, text kept. SIGTERM/SIGHUP end
the prompt cleanly. The prompt hands its terminal guard to the app, so
there is no flicker between the two.

Skipped: `--project`, `--temp`, the restart of an in-app switch, `[startup]
mode = "temporary" | "last"`, and no data directory (history in memory,
nothing to choose).

**Temporary projects.** A real project directory under
`<data>/temporary/`, named `temporary`, never in the recent list. The tab
bar and status bar show `◆ temporary`; the picker border reads `now:
temporary (unsaved)`. On start an Info toast says `Temporary · Save
project as… keeps it` (37 cells; an opener note or a switch notice
wins). Quitting or switching deletes it: the quit and
switch dialogs list `The temporary project will be deleted` first, which
makes them destructive (§5). Crash leftovers are kept a day, then swept
at a later start (`docs/CONFIG.md`, clean-up policy).

**Save project as….** Palette, or the project menu (a right click on the
project name: New project…, Open project…, Recent projects, separator,
Save project as…, disabled `only a temporary project` otherwise). On a
saved project the action toasts `acme is saved as it goes`. The picker
has one row: `Save as <name>  <path>` / `Save in <path>`, or a disabled
`acme exists already · pick another name`, `Not a valid name`, `Type a
project name`. The pick is checked off the UI thread like a switch, then:

```
┏ Save project as? ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┓
┃                                                        ┃
┃                 hexe restarts in acme2                 ┃
┃          History, scope and Recast move there          ┃
┃                 Enter saves · Esc stays                ┃
┃                                                        ┃
┃                 [ Save ]   [ Cancel ]                  ┃
┗━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┛
```

With something held it is destructive with `Cancel` selected, as the
switch dialog (the temporary-project line is left out: it is kept). On
confirm hexe shuts down as for a switch (`Saving project…`), moves the
directory after the engine stopped (so no file is written mid-move),
and restarts in it; the new instance toasts `Saved project acme2`
instead of `Opened project`. A failed move restarts in the unchanged
temporary project with the Error toast `Project not saved · see the log`.

Decision (implementation): saving restarts, like a switch, rather than
moving the directory under a running engine. SQLite (history, assets),
Recast, scope, OAST and Findings all hold paths into the project; a
rename under them would leave writers on the old path, and a copy across
file systems would race live writes. The restart reuses the tested
shutdown path.

## 12. The start sign [START-SIGN]

The startup prompt (§11) opens with HEXE's sign: thunder, a strike, the
sign, and the picker sliding out from under it. The user's logo
(`crates/hexe-tui/assets/start-sign.txt`) is the art; the look was chosen
from previews (F1–F12 of the 2026-12-22 feedback). Code:
`crates/hexe-tui/src/startup/sign/`, colours `theme/sign.rs`, the screen
`ui/start.rs`.

### 12.1 A state machine over procedurally animated art

- **States:** `Storm → Ignite → Alive → Rise → Idle`,
  `Idle → Egg(kind) → Return → Idle`, and `Leave` while a picked project
  opens. **Events:** time, skip, a click on the sign, resize, a project
  picked, a pick refused. Every event is valid in every state.
- **Grains.** The letters are grains, one per half cell of the art, each
  with a position, a velocity, a colour and a home. A state never sets a
  position or a colour: it sets a target, a spring and forces, and a
  fixed-step simulation (120 steps a second, whatever the frame rate)
  moves the grains. The easter eggs act on the same grains.
- **Values.** Everything else (how much of the light stripe is drawn,
  its running light, the effect in the sign, the floor grid, how high
  the sign is, how far the picker is out, a moon, a hole, the hexdump's
  panel) is a continuous value with one target per state, followed by a
  critically damped spring. Nothing is switched.
- **A grain at rest is her character** (`█▓▒░▀▄`): at rest the letters
  are exactly the art; in flight a grain is a half cell.
- **Lightning** is the one thing that starts at once: three strikes at
  0.25 s, 0.80 s and 1.45 s (never more than three flashes a second),
  the screen lit softly (at most 42 % towards a dark blue).
- **Limits, held by tests:** no grain moves more than 1.5 cells or
  changes colour more than 0.1 per step, over the start, every egg,
  skips at random moments, random events and resizes (seeded). The
  picture's mean change per frame at a state change stays below the
  largest change inside the states.

### 12.2 The start

About 6 s: Storm 1.45 s, Ignite 1.65 s (the sign blends in with retro
colours, scan lines and a floor grid), Alive 2.1 s (the light stripe
draws itself around the sign, the effect comes on), Rise 1.0 s (the sign
moves to the top, the picker slides out from under it).

- `Esc`, `Enter`, `Space` and a left click **skip** the start and do
  nothing else: no project opens, hexe does not quit. A skip raises the
  speed towards `Idle` and arrives within 250 ms from any point, without
  a cut; a repeat of the key while it arrives is swallowed. `Ctrl+Q` and
  signals always work.
- Other keys do nothing until the picker shows; from then on it takes
  input (typing, arrows). Its rows take the mouse once it is fully out.
- Nothing waits for the sign: the project list and the choice of the
  effect are read off the UI thread before the first frame, and a picked
  project opens at once.

### 12.3 What lives in the sign

One of seven generated effects fills the inside of the sign (37×20 half
cells) behind the letters: **Mirror, Circuit, Glitch, Stardust, Horizon,
Tesla, Oscilloscope**. Each is seeded anew at every start, runs in fixed
steps (30 a second) and never loops; it keeps running during an egg. One
is chosen per start, none twice before all seven were shown: the round
is kept in `<data>/start-sign.state` (one line; a missing or broken file
starts a new round). The choice sits behind one function
(`sign::choose`), where a setting can take over later. Horizon's sun is ice blue or pink (half and half, by the seed), never orange or yellow like the letters, and not turned with the accent; a pink sun never stands over the magenta ground (it gets the violet one); a theme whose accent is within 50° of hue of one sun gets the other (F16, F17). **The letters always win:** every half cell an
effect paints behind a letter or next to one is taken back towards the
background until its lightness is at least 0.25 away from the letters'
(a test holds it for 50 seeds over 60 s per effect; lightning may break
it for a moment). Glitch and Tesla
hold the flash limit over the whole sign (a test counts frames in which
a fifth of the sign changes its lightness by more than 0.2: at most
three a second).

### 12.4 Easter eggs

Five left clicks on the sign within 1.6 s start an egg; each click
chips a few sparks off and speeds the light stripe up. Six eggs, in a
shuffled round (none repeats before all were shown): **Broom** (a witch
sweeps the grains off and conjures them back), **Bats** (they fly as
bats in front of a rising moon), **Black hole** (it pulls them into its
disc and throws them out), **Alchemy** (they become gold, goo, oil and
brew in a small falling-sand world; the picker is solid ground), **Life**
(Conway's Game of Life borrows them, forwards and back), **Hexdump**
(they become hex digits, rain down and are decoded to `tell your
friends!`, two lines of nine bytes, the hex derived from the text in
code). An egg ends by itself after about 8 s; `Return` gives the grains
their homes back. The project list stays usable throughout, and picking
a project ends an egg calmly.

### 12.5 Leaving

`Leave` begins when a pick is accepted: the running light stops, the
effect dims and slows, an egg lets go. The project opens meanwhile and
the app starts the moment it is open; input goes to the project at once.
The startup screen's last frame then fades into the shell over 360 ms
(first its characters sink into the shell's background, then the
shell's rise out of it), as a post-pass over the app's first frames
(`eyecandy/outro.rs`). A refused pick wakes the sign again.

### 12.6 Layout

| Screen | What shows |
|---|---|
| 60×22 and up | the sign (39×12: light stripe, one free row, nine rows of art, light stripe) and the picker directly under it as one block, the authorised-use line on the last row. The block sits a little above the middle of a tall screen: its top row is two fifths of the rows left free by a block of 12 + 11 rows (173×53: row 11; 100×30: row 2; 80×24: row 0), whatever the list's length, so it does not jump while filtering |
| 80×24 | sign rows 0–11, picker rows 12–22 (up to 8 list rows), line row 23 |
| 40×16 up to that | the five rows of letters, still, then the picker |
| smaller | the title line and the picker, as before |

The sign moves only from 60×22; a terminal resized below that ends the
animation for the session (the still sign or the letters stay).

### 12.7 Motion off, colours, cost

- **No motion** (the still sign, the picker at once): `[ui]
  reduced_motion`, `NO_MOTION` / `HEXE_NO_MOTION` / `REDUCED_MOTION`
  set and non-empty, a terminal without colour, a screen under 60×22,
  and **`[ui] eyecandy = false`** [FIRSTRUN D3, user decision
  2026-12-22]: one switch for everything that moves. A user who turns
  eye candy off (in *Your setup*, Settings or the file) gets the still
  sign from the next start on; nothing fades into the shell either.
- **Colours** come from the theme's accent: the palette was designed
  against the default accent and is turned to the theme's hue (greys
  stay); a light theme gets black where a dark one gets white
  (`theme/sign.rs`). Truecolor: as designed. 256 colours: each colour
  mapped to the nearest index. 16 colours: foreground only (no mixed
  backgrounds), colours too close to the background left out.
- **Cost:** 30 frames a second while something moves, 12.5 at rest;
  only changed cells are written. Measured 2026-12-22 (release build,
  100×30, truecolor, in tmux): 1.0 % of a core with the sign at rest,
  2.5 % during the start, 0.1 % with the still sign. A terminal slow to take a frame gets
  fewer frames (the next one waits three times as long as the last one
  took), so input never queues behind drawing.

### 12.8 Tree schema (rule 10)

```text
Window "hexe"                                   #startup
└─ Custom(sign) "HEXE"                          #startup/sign
     (HEXE's own label; no value, no target text, no action;
      the same node in every state of the animation)
```

The animation is visual only: no state of it adds, removes or changes a
node (test `the_tree_is_the_same_whatever_the_sign_shows`). The egg
clicks are a pointer gesture on the sign's node and deliberately no
action: an egg is found, not listed. The picker's own nodes follow when
the pickers are ported to the tree (§4).

### Tutorial checklist (start sign)

- Tutorial step: none (it plays before a project is open). First-visit tour: none. Live tip: none. Practice task: none. Last card/help row: none (the eggs stay hidden on purpose).

## A damaged project database (QA-2327, 2026-11-20)

**As built.** A project database that SQLite reports as damaged or not a
database is never deleted: it is renamed `history.sqlite.corrupt-<unix
seconds>` (its `-wal`/`-shm` go with it), a fresh database opens in its place,
and a dialog `Project database was damaged` names the kept path, says the
earlier traffic, findings and assets are not shown, and how a copy may be
recovered (`sqlite3 … .recover`). A locked, foreign or newer-schema file is
left in place as before (history in memory).

### Tutorial checklist (damaged database)

- Tutorial step: none (an error state). First-visit tour: none. Live tip: none. Practice task: none. Last card/help row: none.
