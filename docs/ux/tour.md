# Tutorial spec: the mission, the tips and the first-visit tours (Q6, Q7, Q8)

Owner: ux-engineer. **Status: rewritten in Q6-spec (2026-11-18) from the user's
tutorial brief. Q6 engine built (2026-11-19):** data in
`crates/hexe-tui/assets/tutorial/*.toml`, runner in `src/tutorial/`, the
gate in `AppState::apply`, the layer in `src/ui/tutorial.rs`; the headless
test `src/tutorial/headless_tests.rs` plays every step at 80×24 and
160×45 with its one `PENDING` list (Recast casts and the scan need Q7's
shop and scope, change marks need an `original` in `RecastTab`, the
Settings steps need Q8's preview layer and Tutorial section; chapter 2
steps 5–6 from 100 cells, where the peek key focuses the exchange column).
Engine deviations: action id `tutorial.take_back` (§3.11's spelling);
progress keys `chapters_done`/`current`/`leads` plus reserved `answered`,
`tours_seen`, `tips`, `practice_done`. Brief: `docs/design/tutorial.md` (verbatim,
authoritative; it **replaces §6 "The tour" of `docs/design/lens-shell-additions.md`**
wherever the two differ and adds the process rule §13 and the naming rule §14).
Earlier briefs: `docs/design/lens-shell.md`, `docs/design/apprentice-rework.md`,
`docs/design/lens-shell-additions.md`. Build items: **Q6** the engine, **Q7** the
example project, the demo shop and the chapter data, **Q8** the first start, tips,
first-visit tours, practice and Settings (`PROJECT_CHECKLIST.md`). Engine notes
for the example project and the shop: `docs/design/tour-demo.md` (being revised
by another author; this spec states only what the user sees). Neighbouring
specs: `onboarding.md` (the walkthrough), `shell.md` L18–L25 (quick menus),
`recast.md` §A–§D, `menu-layout.md` §5.1, `keybindings.md` §3.10 and §3.11.

**Keys: placeholders only (user decision 2026-11-18: "just use placeholders for
the actions and let me decide later on default keymap layout").** Every key in
this file's prose, scripts, tips and last card is an `{action.id}` placeholder;
this spec chooses **no default chord**. The text shown to the user comes from the
live keymap (§6.3). The storyboard grids keep the brief's glyphs only so the
frames have a size: **the keys shown in a grid are illustrative; the app draws
what the live keymap says.** The provisional chords and their known conflicts
are in one place: `keybindings.md` §3.11, "Provisional defaults awaiting the
user's keymap layout decision".

## 1. What a new user can do after ten minutes

1. Get around: the top line, the bottom line, the navigation menu, the Space
   menu, help.
2. Read traffic: filter the list, peek, open a request, go back.
3. Change a request and send it, and compare the answers.
4. See where a payload can go, run a check there, and read the evidence.
5. Write a finding down.
6. Find a setting and know every key can be changed.
7. Trust the safety model: nothing is sent until they say so, and HEXE checks
   scope first.

Left out on purpose: Ritual, the Map's own depth, Signals, Jobs, Held, the
Apprentice, Transmuter, Scry, projects, the certificate. Each gets a short
tour the first time it is opened (§11). The seven chapters add up to 11 minutes
at the brief's timings; "ten minutes" is the headline, the timings are targets.

## 2. Rules it keeps (each testable)

1. **It never traps.** `{nav.cancel}` leaves, `[ Skip ]` leaves, `{app.quit}` and the quit
   dialog always work, Halt (`apprentice.halt`) always works, every step has a
   keyboard path and a mouse path, an unreachable anchor has a way out (§6.4),
   the terminal is always restorable.
2. **It never sends anywhere but the demo shop.** The example project's only
   scope is the shop; the shop binds loopback; the bottom line says so (§6.2).
   The tutorial itself dispatches nothing except what a click on `[ Show me ]`
   asks for (§6.5), and that is bounded by the same scope gate.
3. **It never touches the user's data.** The example project is temporary; the
   user's projects are not opened, written or deleted; settings changed during
   the Settings chapter are previewed and put back (§14).
4. **A panic inside it is contained** like a plugin hook: it ends the tutorial
   with a toast `Tutorial stopped · <what>`, never the terminal session.
5. **It holds at every size**: 60×16 uses the strip form (§6.2); below 60×16
   the shared too-small screen shows and the tutorial pauses (§6.4).
6. **It reads without colour** (§17) and **follows the keymap** (§7.3).
7. **It stays true**: if a step's action or anchor no longer exists, the build
   fails (§18).
8. **No new colour**: tokens exist (§17).

## 3. The first start

### 3.1 The question (storyboard A)

One question, three answers:

| Choice | What happens | Stored as |
|---|---|---|
| **Full tutorial** (10 min) | the tutorial starts in the example project; live tips and first-visit tours stay on afterwards | `[tutorial] mode = "full"` |
| **Live tips only** | no tutorial; tips and first-visit tours appear when useful | `"tips"` |
| **No tutorial** | no tutorial, no tips, no first-visit tours; the question never returns | `"off"` |

- It is an ordinary dialog (`shell.md` §8 rules): `{nav.up}`/`{nav.down}` or the row's number choose,
  `{nav.confirm}` or `[ Start ]` confirms, a click on a row selects, a double click
  confirms. The default row is **Full tutorial**. The dialog's status line:
  `Welcome │ first start    Enter choose · Esc decide later`.
- **`{nav.cancel}` decides later**: nothing is written; the question returns at the next
  start. `[ Start ]` writes `[tutorial] mode` through the J5 writer (comments
  kept, atomic, off the UI thread). A failed write toasts `Choice not
  remembered · <reason>` and the question returns at the next start.
- The question is drawn over whatever is under it. Storyboard A draws example
  rows only to show the frame's size; on a real first start the list under it
  is empty.
- The bottom line of the question: `The demo shop runs on this machine. Nothing
  leaves it.` (it is the row's second line, as drawn; it is true because the
  shop is loopback only, §5.1).

### 3.2 Order at first start (brief Open 4, plus the terminal step)

> **[FIRSTRUN, 2026-12-22] Since 0.4.2 step 2 is "Your setup"**
> (`first-run.md`): one card that stands in for *Your terminal* and *Your
> colours* (both are rows of it) and adds eye candy and the scanner's
> switches. It comes before the tutorial question for the reason step 2
> below gives: the terminal it shows decides which chords the tutorial can
> show. `Enter` or `Esc` there, then the question (step 3). The example
> project ignores `[scanner] active_checks`, so chapter 6 (Scan) works
> whatever the card said.

1. **The statement about authorized use** (walkthrough step 1, as today,
   `onboarding.md` §1). Acknowledging it writes `walkthrough_seen = true`.
2. **Your terminal** (Q9, `onboarding.md` §6): HEXE shows the environment it
   thinks is right, preselected and marked `(detected)`; the user can pick
   another. It comes before the tutorial question because it decides which
   chords the tutorial can show and whether pictures and glyphs work.
3. **The tutorial question** (above).
4. **The certificate and proxy steps** (walkthrough steps 2 to 4) follow for
   **Live tips only** and **No tutorial**, exactly as today.
   For **Full tutorial** they are **not shown before the tutorial** (the
   tutorial needs no browser and no certificate); the **last card** offers
   HEXE's own browser first and them second, as `[ Set up my own browser ]`
   (§8, playtest B4), and the palette (`app.walkthrough`)
   and help's *Getting started* row still reach them. Reason: a four-step
   certificate wizard in front of a ten-minute tutorial that needs none of it
   is the wrong first impression; "follow as today" holds for the two answers
   that do not start the tutorial. *(Needs the user's decision, §21 item 2.)*

`--temp` runs and a missing config directory keep today's rule (`onboarding.md`
§1): no walkthrough, no terminal step, no question. They can still start the
tutorial by hand.

### 3.3 Modes and `[tutorial] mode`

| Mode | Tutorial | Live tips | First-visit tours | `tutorial.start`, Practice, Example project |
|---|---|---|---|---|
| `full` | offered at first start, then on request | on | on | listed |
| `tips` | on request only | on | on | listed |
| `off` | on request only | off | off | listed |

- **`tutorial.start` works in every mode**: "off" removes what appears by
  itself, never what the user asks for (this settles the old question of a
  disabled palette row: it is never disabled). Started by hand under `off`, the
  tutorial runs and ends without turning tips on.
- The value is validated and hot-reloaded: a changed mode applies at once
  (switching to `off` while a tip is up removes it; while the tutorial runs it
  pauses it). An unknown value warns (`[tutorial] mode "x" is not full, tips or
  off · using tips`) and behaves as `tips`. Documented in `docs/CONFIG.md`
  (Q8).
- **Existing users** (a config with `walkthrough_seen = true` and no `mode`) are
  **not asked** on upgrade and behave as `tips` (the previous spec's default;
  every tip is dismissible). `Start the tutorial` is in the menus.
- Under `[ui] shell = "classic"` (opt-in since U7 made lens the default) the question,
  tips and tours are hidden: they teach the lens shell. `tutorial.start`
  toasts `The tutorial teaches the lens shell · [ui] shell = "lens"` and does
  nothing else.

## 4. The mission and the demo shop

**The mission:** "You are testing the Acme demo shop. Three things are wrong with
it. Find them."

### 4.1 The demo shop (what the user sees)

- A small web server inside HEXE, bound to a local port on **loopback only**. It
  starts with the example project and stops with it. Its address is on screen
  while it runs (the context line's crumb, `127.0.0.1:<port>`, and the rail's
  project row). The tutorial's words never name the port.
- The example project already holds about 20 recorded requests of someone
  browsing the shop, so the list is not empty. Exactly one of them is a 5xx
  (the stack trace) and exactly one is a 3xx (the practice task); a test pins
  both.
- **It stays after the tutorial.** `Open example project` (navigation menu,
  palette, Settings) starts it again; the user can point their own browser at
  HEXE's proxy and browse it to make real traffic.
- **The example project is temporary.** Quitting discards it. Leaving the
  tutorial (`{nav.cancel}`, finishing) does **not** close it: the user keeps exploring
  there until they open another project (`[ Open a project ]` on the last card,
  `Open project…`, whose recents list names the previous project first). The
  user's own projects and settings are untouched. From a real project, starting
  the tutorial shows the usual `Switch project?` confirm (Cancel default when
  something is held or edited); from an empty temporary project it just opens.
- Failures: the shop cannot bind: `The demo shop could not start · <reason>`
  and the tutorial does not open. The example project cannot be opened: `The
  example project could not be opened · <reason>`.
- The planted flaws are deliberate behaviours of this local server, safe and
  needing no network.

### 4.2 The flaws

| Lead | Where | Found in | With |
|---|---|---|---|
| An error page prints its stack trace | `GET /api/v1/export` answers 500 | Traffic | filter, peek |
| The cart takes negative amounts | `POST /api/v1/cart` with `"qty":-3` | Recast | edit, cast, compare |
| The search page echoes input | `GET /search?q=` | Insertion points, Scan | the insertion-points key, the reflected-input check |
| An account that should not be readable | `GET /api/v1/users/…` | Practice (§12) | unguided |

The callout's corner counts `leads found 1 of 3`. That is the only score. A
lead counts the moment its step's Look completes (ch2 step 3, ch4 step 5, ch6
step 5); a replayed chapter never counts twice (leads are a set).

## 5. How a step guides

### 5.1 Kinds of step

| Kind | What the user does | It completes when |
|---|---|---|
| **Look** | reads one or two lines about the lit area | they press `{tutorial.next}`, or click `[ Next ]` |
| **Press** | presses one key, or clicks the lit thing | that `Action` fires (optionally followed by a state check, `A then C`) |
| **Do** | does a small task with two or three parts | a named check on the app's state holds (storyboard B) |

A chapter is mostly Press and Do. **No more than two Look steps in a row**
(a test counts the chapter's closing line, §5.4, as a Look). Where the brief's
script had three in a row, the steps are merged (§8, chapter 1 and 7).

### 5.2 What is on screen

- **The anchor is lit and everything else is dimmed.** A terminal cannot blur.
  Dimming is the modal backdrop's: foreground to `border` (dark) or
  `text_disabled`, no bold/underline/reverse; backgrounds untouched so the
  layout reads. Without colour the anchor is **bold between `▶` and `◀`** and
  the rest is plain (§17). The marks sit in the cells just outside the anchor,
  or in its own padding cell when it touches the screen edge.
- **The callout never covers what the step teaches** (QA-2300, a rule of the
  engine, not of each step). It keeps clear of **every** rect the step names:
  the lit anchor, the second lit thing, the step's other anchors (a fallback
  that only encloses the lit one adds nothing), the rows its words tell the
  user to read (the step's `keep` anchors: the filtered row, the request a
  Look describes), the selected row, and an open overlay the step asked for
  (the help's rows, a menu). Only **drawn** cells count: a rect is cut to the
  bounding box of its ink (frames and blank space need not stay in sight).
  The callout goes in the free spot nearest to the anchor: right above it
  (tail `▼`), right below it (tail `▲`), beside it, further away; narrower
  boxes (52, 44, 36 cells, words re-wrapped, every button kept) are tried
  when the full width finds no room; then the **one-line form** on a free
  row (title, words, buttons); the three-row strip only when no row is free.
  A tail is drawn only when the box touches the anchor. Row 0 and the bottom
  line stay visible except for the one-line form, which may take row 0 when
  it is the only free row. The tutorial test asserts it for every step of
  every chapter at 80×24 and 160×45, and for every tour card. A thick frame in `border_focus` on `surface`; the title `Tutorial ·
  <Chapter>` in bold accent left, `4 of 8` in `text_muted` right; on the first
  step of a chapter and wherever the corner has room, `leads found 1 of 3`
  replaces the count (storyboard C/D draw it in the frame's top edge).
- The callout holds: chapter and step count, **at most two lines of words**, the
  live key and the mouse way, `[ Show me ]`, `[ Back ]`, `[ Skip ]`. A Look and
  a chapter's closing line have nothing to show, so they have `[ Next ]` in the
  place of `[ Show me ]` (P-DE-1, 2026-12-22). A Do step
  lists its parts with `✓` done and `○` open (storyboard B). `[ Skip ]` leaves
  the chapter (the next chapter's first step is offered; `{nav.cancel}` leaves the
  tutorial). The box is not a focus target: the one focus cue does not move.
- **A step can light two things**: the target, and the place in the bottom line
  where its key is shown. That teaches where to look for keys later. The second
  lit thing is a hit region too and gets the same `▶ ◀` form.
- **The bottom line** reads `example project · nothing leaves this machine`
  for the whole tutorial (left segment `Tutorial`, right the step's key hint or
  `Esc leave`). The text is shown only while the engine's loopback-only policy
  is on, never on the strength of a flag alone.
- **Size.** Width `min(W − 4, 64)`, height 5 to 10 rows; under 70 columns the
  step's `short` words are used (two lines of at most 56 cells). **At 16 rows or
  fewer** (60×16 included: the brief says "under 16" and §11 says 60×16 uses
  the strip, so 16 counts) the callout becomes a **three-row strip** directly
  above the bottom line: row 1 the rule with title and count, row 2 the short
  words and key (the `Not yet ·` line takes this row for a moment), row 3 the
  buttons. No tail; the anchor still lights.

### 5.3 What the user may do

- Always allowed: the step's own action (key and mouse form), moving and
  scrolling (`nav.up/down/page/home/end`, the wheel, a click that only selects a
  row), typing into the lit text field of a Do step, `app.help` and what happens
  inside it, `{app.palette}` (an action with no key here is named by its palette
  route, QA-2010; the row it runs is gated like a key, and its typed text stays
  in the palette), `{nav.cancel}`, `{app.quit}` and its dialog, Halt
  (`{apprentice.halt}`).
- **Any other action is not run.** The callout adds one line: `Not yet ·
  {nav.confirm} opens the request` (the step's own key, not the pressed one).
  Where that key is another one once the place was left (the points hidden),
  the line names the button that brings it back: `Not yet · the Take me back
  button shows the points again` (the step's `nudge_lost`, QA-TUT-1; without
  the button's brackets: a fresh reader clicked on the words).
  No error, no beep, no toast. The gate sits at the one `Action` choke point
  (arch. rule 3), before the tool; a mouse click on a dimmed region is an
  `Action` like any other and is gated the same way (so nothing can be sent or
  changed by a stray click).
- Every step can be done **by key and by mouse**; the callout names both
  (`Enter opens it · or click the row`). The tutorial's bottom line replaces
  the status line's hints, so it offers the keys the step's words name as
  click targets (`v peek`, `Space menu`, `F9 points`; QA-2052); a context-line
  chip a step lights never gives way; a double click on a list row counts as
  the action `Enter` runs there; the callout sits beside an open menu, help or
  palette when there is room (QA-2054). **As built (QA-2054 remainder,
  2026-11-20):** with a menu open (a context menu, a quick menu, the go-to-id
  prompt) the callout never covers the menu's rows or the lit anchor: above
  or below both when one side has the rows, else a narrower box beside them
  (at least 30 cells and every button fits, no tail), else **one line** on
  the row right below or above them (row 0 only when no other row is free):
  the step's words, the title only when both fit, and its buttons. The help
  and the palette keep the box over them (they are read, not picked from).
  The box's tail never lands in its title or count (`Gettin▲ around`).
  Test: `the_callout_never_covers_the_navigation_menu_or_its_lit_row`
  (80×24, 80×20, 80×18, 120×18, 100×30, 160×45).
- **A step that lights a row of a list** works however long the list is
  (2026-12-26: the Scan step's 22 checks filled 80×24 and the callout fell on
  the row to choose; more checks come every week). While a step is on, an open
  context menu leaves the callout its rows above the bottom line: the strip's
  three, or the tallest box's ten when the step lights one of its rows. The
  number is fixed, so a line the callout adds later moves no row. The page
  opens around the lit row and then moves as in every menu (`interaction.md`
  §8 rule 11): a key moves it only when the highlight leaves it, a hover or a
  press never, so no row moves under the pointer. The other rows are behind
  `▴ n above` and `▾ n more`. The list of checks opens with the highlight on
  the lit row, also when it was closed and opened again, and a refused row
  brings it back there: `{nav.confirm}` alone does the step and the words need
  not say where the row is. That list opens at the step's own point (the `point`
  of its `restore`, else of its chapter's), so in the first two steps of the
  Scan chapter always at `q`, whatever point `Tab`, a hover or a click made hot:
  the check the step names is not in every point's list, and at `sort` it finds
  nothing. A request without that point is another one: the step goes back to
  its own instead, and no list opens there (QA-TUT-1). `Not that one …` is
  about the open list and goes when it closes.
  Without the tutorial a menu keeps the whole height (MENU-04). Tests:
  `the_scan_list_shows_its_lit_row_at_every_size_and_length` (18, 22 and 40
  checks at 60×16, 80×18, 80×20, 80×24, 100×30, 120×40, 160×45),
  `one_enter_runs_the_named_check_after_a_refused_key_and_click`,
  `a_click_runs_the_named_check_where_the_arrow_keys_moved_the_page`,
  `the_scan_steps_list_opens_at_q_whatever_point_is_hot` and
  `closing_the_list_ends_the_line_about_the_refused_check` (the real checks).
- An overlay the step asked for (help, the navigation menu, the palette, the
  Space menu) works normally; one it did not ask for (a dialog, the Apprentice
  window and its own `about` menu, the project picker) pauses the tutorial
  (§5.6).

### 5.4 Chapters end with one line

The last step of a chapter is **one line naming the keys just learned**, a Look
card with `[ Next ]` (`Learned · {nav.search} filter · {traffic.peek} peek ·
{nav.confirm} open · {nav.cancel} back`). It is the chapter's closing card, not
counted in `N of M` (so storyboard B's `4 of 8` is true), and counted as a Look
for the two-in-a-row rule. In the script below it is the line `Learned`.

### 5.5 When someone is stuck

1. After about **ten seconds** without the right action the callout adds the
   plainest form of the instruction (the step's `plain` words, e.g. `Press the
   Enter key while the highlighted row is selected`). Timers only change copy,
   never state (tests use a fake clock).
2. **`[ Show me ]` does the step and says what it did** (`Opened #11 · that is
   what Enter does`). The step counts as done. It runs the step's `show_me`
   actions as the user's own click; a `show_me` that casts sends only to the
   demo shop and still passes the scope gate (§2 rule 2). It first closes what
   was opened over the step's place (the help, a menu opened half way), and
   goes back where the user has wandered off, as `[ Take me back ]` does. When
   its moves cannot do the step (the shop is gone), the tutorial goes on after
   its grace, says `That did not work here, going on`, and the chapter's lead
   is not counted. What it opens and
   closes again (the Space menu, the palette, raw and back to brief) stays on
   screen for 2.5 s (`hold` in the step's `show_me`); a user who closes it first
   goes on at once. A test fails for a step whose `[ Show me ]` changes nothing
   on screen (P-DE-1).
3. If the user has wandered off (the anchor is gone or the state the step starts
   from does not hold), the callout offers **`[ Take me back ]`**, which restores
   the state the step starts from: lens, view, selection, filter and the open
   item (navigation state only; an edit the user made stays, because Do checks
   read content, not history). **Every step has its way back** (`restore`; a
   chapter's first leaves it to its chapter): from anywhere, over any filter of
   the list it works in, to the state it starts from; then its `setup` runs. No
   mode is on then and no menu is open but the step's own, and the moves of the
   way are not judged as the step's. A Recast tab the user closed is not made
   again: `[ Back ]` goes to the step that makes one. Tests, over every step left
   in the middle with both lists narrowed to other rows and another tool shown:
   `every_place_comes_back_80x24` / `_160x45` (`[ Continue ]`) and
   `every_step_is_shown_from_another_place` (`[ Show me ]`).
4. **Three keys in a row that do nothing** (gated, unbound or no-op) light the help
   hint (`{app.help}`) in the bottom line (the hint gets the `▶ ◀` form) with the callout line
   `{app.help} lists the keys for this place`. The same counter drives a live tip outside
   the tutorial (§12).

### 5.6 Leaving and coming back

- **`{nav.cancel}` leaves at once**: `Tutorial paused · {tutorial.start} continues`
  (live key or palette route). Nothing is asked. It only leaves when nothing
  else would take it (the ladder of `keybindings.md` C43: an open overlay, menu,
  dialog or mode first; Press step 6 of chapter 1 asks for exactly that). A step
  whose words ask for `{nav.cancel}` (`Esc goes back…`) takes the first `Esc`
  that changed nothing as its own (QA-2011: beside the exchange column there may
  be nothing left to go back from); the next one leaves. Leaving, skipping a
  chapter or opening the tutorial map ends the mode it turned on and closes
  what a step may ask for, a menu, the palette or the help
  (`skip_and_leave_close_the_list_of_checks`,
  `skip_closes_the_palette_and_the_help`), except one over the Apprentice
  window, which waits beneath it.
- The tutorial remembers the chapter. `tutorial.start` after leaving opens the
  **tutorial map** (storyboard C): `[ Continue ]` (the current step in the same
  session, its place brought back as `[ Take me back ]` does; the unfinished
  chapter's first step after a restart, because the
  example project is temporary and what the user did in it is gone), `[ Start
  over ]` and each chapter open for a replay (`{nav.confirm}` or a click starts it at its
  step 1, using the chapter's `restore`). A first start with no progress goes
  straight to chapter 1.
- **Another overlay pauses it** (a dialog the step did not ask for, the
  Apprentice window, the project picker, the quit dialog): the callout hides;
  it returns when the overlay closes. The Apprentice window's own menu (its
  `about` line) pauses it as the window does, so its rows run. A pane's menu
  opened over the window (QA-2173) does not: the step judges its rows as it does
  without the window
  (`the_apprentice_windows_own_menu_pauses_and_a_panes_menu_does_not`).
- **A resize keeps the step.** The anchor comes from the hit map, so it moves
  with the layout and across width levels (100, 150): the anchor list is
  re-resolved on the next frame, the callout re-places (above, below, strip).

### 5.7 Rules for the words

- Two lines at most, about 60 characters each (a test counts cells after
  placeholders resolve with the **widest** chord of each action, and again
  at 80 columns with the default keymap against the callout's inner width,
  60 cells; the `short` words, or the words when there are none, in two
  lines of 56 cells). Words are never cut to fit: the test fails instead.
- One new idea per step. The verb comes first.
- Say why once per chapter, in its first step. After that, only how.
- A name is used after it has been shown, never before. A step lists the UI
  names it shows first in `introduces` (`Space menu`, `navigation menu`,
  `Map`, `palette`, `top line`, `bottom line`, `Settings`, `Keymap`); the
  words test fails when an earlier step, or an earlier chapter's closing
  line, says one of them (whole words, case kept).
- The last step of a chapter is one line naming the keys (§5.4).
- No jargon the user has not met; no names of other proxy software (§14 of
  the brief).

## 6. Anchors, states, keys

### 6.1 Anchors come from the hit map

A step never stores positions. It names something rendering **already records**,
resolved against the last frame's `HitMap`, so it survives a resize and a
different width level. A step may name a **list** of anchors (the first that
resolves wins; the others are fallbacks for another width level or shell). If
a surface does not record a region the step needs, Q6 or the owning item adds
the record to the surface's render; the tutorial never invents a coordinate.

| Anchor | Resolves to | Used for |
|---|---|---|
| `button(action)` | the `Button` / `Label` / menu row whose action is `action` | `[ Cast ]`, the `Map` row of the navigation menu |
| `row(tool, pane, key)` | the `Row` hit region (selected row, or the row whose id is `key`) | `POST /api/v1/cart` in the list |
| `pane(tool, pane)` | the pane's rect (its rule row is the tail target) | the request pane, the peek's response |
| `point(label)` | an insertion `Point` run | `param.value q` |
| `context(slot)` | an item recorded by the context line: the filter prompt, a chip, the view switch, the attempts strip | `/ filter…`, `5xx`, `raw` |
| `hint(action)` | the status line's hint for `action` (or its first palette route when unbound) | `^G go to`, `? help` |
| `region(name)` | a named `LayoutNote`: the context line, the status line, the list, the fold line, the help overlay, the change marks, `scan activity` (the rail's bench row from 150 columns, the status line's running-scan chip below), the Settings search field and sections | the rest |

### 6.2 Completion: an `Action` or a named check

A **Press** names the completing `Action` (key and mouse are the same `Action`,
so both complete the step); an action that failed or was refused (a toast
`Set the target first`) does not complete. A **Do** names one of a **fixed set
of state checks, never free code**. The brief's set:

| Check | Holds when |
|---|---|
| `selection is` | the selected row/point/setting is the named one (`#<id>`, a label), or `moved` (differs from the step's start) |
| `filter shows` | the list shows exactly the named rows (`N rows`, `only status 5xx`, `only #12`), with the filter applied: never while its prompt still has the keyboard (QA-1921) |
| `body contains` | the named message body (the Recast request, a response) contains the bytes |
| `attempt count is` | the Recast item (or group) has N attempts |
| `view is` | the lens/view/overlay is the named one (`traffic`, `traffic › exchange › raw`, `map`, `settings`, `jobs › scans`, `no overlay`) |

**The script needs five more checks** (the fixed set is extended only here, and
each is as closed as the five above):

| Added check | Holds when | Used by |
|---|---|---|
| `finding count is` | the project's findings number N (`+1` = one more than at the step's start) | ch4 step 8, ch6 step 6 |
| `point is` | the active insertion point has the label (`param.value q`), or `not <start>` | ch5 steps 3, 4 |
| `setting changed` | a Settings row's preview value differs from its stored value (`ui.theme`) | ch7 step 3 |
| `task state is` | the newest scan task is `running`, `done`, … | ch6 step 2 |
| `scan started is [not]` | a scan task started during the step and the newest runs (with `not`: does not run) the check with this id (QA-2083) | ch6 step 1 |
| `edit applied` | an edit made through the named tool changed the request (`cast settings`) | practice 5 |
| `a withheld variable fills` | the shown Recast item has an attempt that left a `{{name}}` as typed and a later one that filled its variables and left none (P0.2, `variables.md`) | practice 7 |
| `recipe output is` | the Transmuter recipe view's last completed bake (final output, not a step preview) equals the named bytes [TX-T8, `transmuter-recipe.md`] | practice 8 |
| `row expanded` | a visible row of the named path is open (the Map tree's row expanded into its methods, EG5 §10 item 14) | Map step 3a |

A step may combine: `A then C` (a Press whose action must be followed by a
state, e.g. `leader.open` then `view is no overlay`, the callout adds `Esc
closes it`), and `all of` for the parts of a Do (storyboard B).
A Do step without parts whose check already holds when it comes on (the move
that finished the step before also did it) completes at once (QA-2080).

### 6.3 Live keys

Words contain `{action.id}` resolved against the live keymap and the terminal's
delivery, as toasts do: `{shell.go_menu}` → the key the live keymap gives it (the first deliverable
chord of the current chain, so a rebound key or a non-kitty terminal shows the
right one). `{action.id@context}` reads the key inside a quick menu's context
(`{lens.map@go_menu}` → `m`). An action with no binding resolves to its palette
route (the palette route); never a blank. A rebind shows up in the callout,
the recap lines and the last card; a test rebinds every placeholder's action.

## 7. The script

Timings are targets. `→` is "completes when". The **Lit** column names the
anchor (§6.1; fallbacks after `/`). The completion is an `Action` or a check
(§6.2). **Learned** is the closing line (§5.4).

### Chapter 1 · Look around (1 min)

| # | Kind | Lit | Words | → |
|---|---|---|---|---|
| 1 | Look | `region(list)` | Someone browsed the Acme demo shop for you. These are the {n} requests HEXE saw. | `tutorial.next` |
| 2 | Look | `region(context line)` | The top line says where you are and what the list shows. | `tutorial.next` |
| 3 | Press | `region(list)` | Move with the arrows or the wheel. A click selects. | `selection is moved` (any of `nav.up`, `nav.down`, page, wheel, a row click; the list starts on its newest row, the top one since playtest B3, so the card says down) |
| 4 | Look | `region(status line)` and `hint(app.help)` (two lit) | The bottom line shows the keys that work right now. | `tutorial.next` |
| 5 | Press | `hint(app.help)` | `{app.help}` lists every key for this place. | `app.help` |
| 6 | Press | `region(help overlay)` | `{nav.cancel}` closes it. `{nav.cancel}` always goes back one step. | `nav.cancel` then `view is no overlay` |

Learned · arrows · `{app.help}` · `{nav.cancel}`. *(Brief steps 2 and 3 are
two steps again, one idea each (UX review of Q6); the bottom line comes after
the first Press so no three Look steps run in a row, and it leads straight
into its own help hint.)*

### Chapter 2 · Traffic (2 min) · lead 1

| # | Kind | Lit | Words | → |
|---|---|---|---|---|
| 1 | Do | `context(filter prompt)` and `context(chip 5xx)` / `hint(nav.search)` below 70 columns, where chips give way | One request failed. Find it: press `{nav.search}` and type `export`, or click `5xx`. | `filter shows only status 5xx` or `only #export` (the one failing row) |
| 2 | Press | `row(/api/v1/export)` / `row(selected)` | Select it (`{nav.down}` or a click), then `{traffic.peek}` peeks without leaving the list. *(The filter selects nothing, QA-2084.)* | `traffic.peek` then `selection is path /api/v1/export` (the peek opens on the failed request; a peek at another row waits, QA-1921) |
| 3 | Look | `pane(peek, response)` | 500, and the server printed its stack trace. That is your first lead. | `tutorial.next` · leads 1 of 3 |
| 4 | Look | `region(fold line)` | This is the brief view. Headers that rarely matter fold into this line. | `tutorial.next` |
| 5 | Press | `row(selected)` | `{nav.confirm}` opens it: the request and its response, together. | `nav.confirm` then `view is traffic › exchange` |
| 6 | Press | `context(view switch › raw)` | `brief` folds, `raw` shows every byte. Switch to `raw`. | `view is traffic › exchange › raw` |
| 7 | Do | `button(history.filter.clear)` / `hint(nav.cancel)` | `{nav.cancel}` goes back. Then clear the filter. | `view is traffic` and `filter shows {n} rows` |

Learned · `{nav.search}` filter · `{traffic.peek}` peek · `{nav.confirm}` open · `{nav.cancel}` back · brief and raw.

**The peek key is not written here.** The brief writes `p peek`; the user
confirmed `v` for the peek (`shell.md` L17 item 4) because `p` is
`logger.pause_toggle`. The words say `{traffic.peek}`, so they read whatever the
keymap binds; storyboard D's caption says so (§10).

### Chapter 3 · Getting around (1 min)

| # | Kind | Lit | Words | → |
|---|---|---|---|---|
| 1 | Press | `hint(shell.go_menu)` | `{shell.go_menu}` goes anywhere. | `shell.go_menu` |
| 2 | Press | `button(lens.map)` (the `Map` row) | Each name has one bright letter. Press `{lens.map@go_menu}`. | `lens.map` then `view is map` |
| 3 | Look | `region(map)` | The Map lists every host HEXE has seen. The next chapter walks through it. | `tutorial.next` |
| 4 | Do | `hint(shell.go_menu)` | Go back to Traffic the same way. | `view is traffic` |
| 5 | Press | `row(selected)` | `{leader.open}` opens the Space menu: every verb for the selected request. | `leader.open` then `view is no overlay` |
| 6 | Press | `hint(app.palette)` | `{app.palette}` finds any action by name. | `app.palette` then `view is no overlay` |

Learned · `{shell.go_menu}` go anywhere · `{leader.open}` every verb · `{app.palette}` any action.

**Step 2 and 3 hold in both phases.** Under Phase U the Map lens opens
today's Target views (`shell.md` L13; U8/U9 are gated), and after U8/U9 it
opens the tree. The step therefore lights the **menu row** and the words say
nothing about a tree; step 3 lights `region(map)`, which Target's first pane
records today and U8's tree records later (U8 must add the record), and the
check is `view is map` (the lens), never a tool name. The Map's own first-visit
tour is **held during the tutorial** (§11) and shows the next time the Map is
opened, which is what step 3's words promise.

### Chapter Map (1 min) [U9]

Added with U9 (`map.md` open question 6, decided 2026-11-20): it plays between
chapter 3 and chapter 4 (data id `map`). The other chapters keep the numbers
this spec gives them. In the example project the Map holds one host (the demo
shop on loopback), its service, the session's paths and **one tool-found path
nobody requested**, `/backup` (U9 fix round: the seed files a deterministic
ffuf report through the ordinary ffuf import, never a finding or a job), so
step 3 lights a real dim `unseen` row. It has **no finding and no runnable
service action** (the example project runs no external tool, so its cards
offer none), so step 4 names no badge and step 6 names no grey row.

| # | Kind | Lit | Words | → |
|---|---|---|---|---|
| 1 | Look | `region(map tree)` | Every host HEXE has seen or scanned is here: host, then service, then path. | `tutorial.next` |
| 2 | Press | `row(selected)` (the host, collapsed by the setup `target.show_site_map`, `nav.top`, `target.collapse`; the first gives the tree the focus, QA-EG5-9) | `{target.expand}` opens a row; the ▶ arrow does too. | `target.expand` or the arrow (`mouse.target_toggle`) |
| 3 | Look | `region(unseen row)`, else `region(map tree)` | A dim row was found by a tool and nobody has requested it yet: it says unseen. | `tutorial.next` |
| 3a | Press [EG5] | `row(/api/v1/users/42)` (that path's own tree row), else `region(map tree)`; setup opens `/api/v1` and what is below it, never `/static` | This path was sent with several methods: `{target.expand}` opens one row per method. | `target.expand` or the arrow, then `row expanded /api/v1/users/42` (EG5 §10 item 14: another folder's expand does not complete it) |
| 4 | Do | `region(map tree)` | Select cart: the path where the shop takes an amount. | `selection is path /api/v1/cart` |
| 5 | Press | `row(selected)`, `region(map card)` | `{nav.confirm}` opens the card: everything HEXE knows about this path. | `nav.confirm` (a double click on the leaf opens it too) |
| 5a | Look [EG5] | `region(card facts)`, else `region(map card)` | Facts: when HEXE saw this, which tools reported it and which scope rule covers it. | `tutorial.next` |
| 6 | Look | `region(card next)`, else `region(map card)` | Next lists what you can run from here. Nothing runs until you press. | `tutorial.next` |
| 7 | Press | `button(map.show_in_traffic)` (the card's Traffic row), `hint(map.show_in_traffic)` | `{map.show_in_traffic}` shows these requests in Traffic. | `map.show_in_traffic` then `view is traffic` |

Learned · `{target.expand}` expand · `{nav.confirm}` open the card · `{map.peek}` peek · `{map.show_in_traffic}` requests in Traffic.

### Chapter 4 · Recast (3 min) · lead 2

| # | Kind | Lit | Words | → |
|---|---|---|---|---|
| 1 | Do | `row(POST /api/v1/cart)` | The cart takes an amount. Select this request. | `selection is #<cart>` (in Traffic) |
| 2 | Press | `row(selected)` | `{recast.send_to}` makes it yours to change. Nothing is sent yet. | `recast.send_to` (Recast opens) |
| 3 | Press | `button(recast.cast)` (the row's `▶ Cast`) | Cast it once as it is, to see a normal answer. | `recast.cast` then `attempt count is 1` |
| 4 | Do | `region(request body line)` | Ask for a negative amount: change `3` to `-3`. Then cast. | all of: `body contains "qty":-3` · `attempt count is 2` (storyboard B) |
| 5 | Look | `pane(response, body)` | The shop accepted -3 items. Second lead. | `tutorial.next` · leads 2 of 3 |
| 6 | Press | `button(recast.history_select)` (the attempts beside Cast, `recast.md` §A.5) | Every cast is kept, beside Cast. Step back to the first one to compare. | `recast.history_select.1` (or `recast.history_prev`) |
| 7 | Look | `region(change marks)` | These marks show what you changed from the captured request. | `tutorial.next` |
| 8 | Do | `hint(app.palette)` (`findings.create_from` has no default key) | Write it down: open the palette and choose Create finding from selection. | `finding count is +1` |

Learned · `{recast.send_to}` recast · `{recast.cast}` cast · the attempts · a finding.

Step 8's brief anchor is "the bottom-line hint", but `findings.create_from`
has no default key (it is on the provisional table, `keybindings.md` §3.11); the step lights the palette hint and says so. Recommended:
a Space ▸ Act row `n` (note as finding) so the verb has a visible home
(§21, item 5).

### Chapter 5 · Insertion points (1 min)

| # | Kind | Lit | Words | → |
|---|---|---|---|---|
| 1 | Do | `row(GET /search?q=hexe…)` | The search page shows your words back to you. Go to Traffic and open this request. | `view is traffic › exchange` and `selection is #<search>` |
| 2 | Press | `pane(request)` | `{insertion.toggle}` shows every place a test value could go. | `insertion.toggle` |
| 3 | Press | `region(insertion legend)` | `{insertion.next}` moves between them. This line names the one you are on. | `insertion.next` then `point is not <start>` |
| 4 | Do | `point(param.value q)` | Move to the value of `q`. | `point is param.value q` |

*(QA-2302: step 5, `{insertion.open}` lists the checks, moved to the Scan
chapter's step 1. Here the closing line closed the menu it had just opened,
so `Enter` "showed the recap, no list"; there the list stays up for the step
that runs a check from it.)*

Learned · `{insertion.toggle}` · `{insertion.next}` · how HEXE names a point (`param.value q`).
The mode menu route (`{shell.mode_menu}` then `i`) is on the last card.

### Chapter 6 · Scan (2 min) · lead 3

| # | Kind | Lit | Words | → |
|---|---|---|---|---|
| 1 | Press | `point(param.value q)` | `{insertion.open}` lists what HEXE can try at this point. | `insertion.open` then `view is menu` (QA-2302: the chapter's start state stops at the points; the list opens by the user's key, so no card asks to run a check that is not on screen) |
| 1b | Press | `button(insertion.scan: reflected-probe)` | Run the Reflected input check: `{nav.confirm}`, or click the lit row. HEXE checks scope first. | `insertion.scan` then `scan started is reflected-input`; `scan_checks` names that one check: **any other check is refused before it is sent** (QA-2303, the menu stays open with the highlight back on the lit row, `Not that one, it is another check. Run the lit row.`). CQ-16: three rows contain "Reflected input"; the step lights and takes only the plain check (`button(insertion.scan reflected input$)`, a label ending in `$` matches the row that ends there), which reports the one issue step 4 speaks of; `reflection-context` reports six in the shop and is refused like any other |
| 2 | Look | `region(scan activity)` | It runs here while you keep working. *(variant once done: It ran here while you kept working.)* | `tutorial.next`, or `task state is done` |
| 3 | Press | `region(scan activity)` | The scan is a task. Open it. | `bench.open.*` / `nav.confirm` then `view is jobs › scans` |
| 4 | Press | `row(issue)` | One issue. Open it. | `scanner.open` then `issue source is active` (the issue opens). The step's `setup` selects the newest scan: an older one may be the selected one, and may have found nothing (QA-TUT-1) |
| 5 | Look | `region(evidence highlight)` | The highlight is the evidence: our marker came back exactly as sent. Third lead. | `tutorial.next` · leads 3 of 3 |
| 6 | Do | `hint(app.palette)` | Write this one down too, then go to Findings. *(variant when step 8 of chapter 4 was done: Both are there with their evidence.)* | `finding count is +1` and `view is findings` |
| 7 | Look | `button(scanner.rerun)` | A scan can run again from its task, with other settings if you like. | `tutorial.next` |

Learned · the reflected input check · the scan on the bench · evidence · `{scanner.rerun}` rerun.

*(Step 5 was reworded in the Q6 UX review: "unescaped" said how, not what the
user sees. `chapters.toml` still has the old words.)*

**"The scan on the bench" is true at every width** because a scan task shows
where scans are shown today. From 150 columns the bench row in the rail (`L10`);
below 150 (no rail) the status line's running-scan chip (U5 must record both as
`region(scan activity)`; both run the same `bench.open.N` action as the
navigation menu's Bench rows). The scan itself is a **Jobs view `scans`**
(user-confirmed, `shell.md` L25 item 3), so step 3 lands on `jobs › scans`
with the task selected, and step 4 opens its issue. The brief's step 3 ("One
issue. Open it.") is split in two because it needs two actions. On a loopback
shop the scan ends in well under a second; step 2's variant covers that.
Step 7 ships with Q5 (the rerun); until then the chapter ends at step 6.

### Chapter 7 · Settings (1 min)

| # | Kind | Lit | Words | → |
|---|---|---|---|---|
| 1 | Do | `hint(shell.go_menu)` then `button(settings.show)` | Open Settings: `{shell.go_menu}`, then `{settings.show@go_menu}`. | `view is settings` |
| 2 | Do | `region(settings search field)` | Find a setting by typing. Press `{nav.search}` and type `theme`. | `selection is theme` |
| 3 | Do | `row(theme)` | Change it. The screen follows at once. | `setting changed ui.theme` |
| 4 | Look | `region(keymap section)` and `region(tutorial section)` (two lit) | Keys are under Keymap, this tutorial under Tutorial. In Sections a lit letter opens one: `{settings.section.keymap@settings_sections}` Keymap. | `tutorial.next` |

Learned · `{shell.go_menu}` then `{settings.show@go_menu}` · `{nav.search}` find a setting · your theme goes back when you press Next.
*(Brief steps 4 and 5 merged: two Look steps and the closing line are the limit.)*

**The theme goes back when the chapter ends** (§14): on `[ Next ]` of the
closing line, on `{nav.cancel}`, on `[ Skip ]`, on quit and on a panic.

## 8. The last card (storyboard D)

One dialog over the list (a `[tutorial]` card; `{nav.confirm}` runs the default, `[ Keep exploring ]`):

- One line naming what was found, built from the state, not canned: `An error
  page, a cart that takes negative amounts, and a search that echoes input. Two
  are written down as findings.` (`leads found` and the findings made by the
  tutorial; with fewer leads it names only those, never claims one the user did
  not find.) As built: the leads sentence, then `You wrote down N as
  findings.` (`1 as a finding`) when N > 0 — N is the findings the
  tutorial's own steps made (the project's count when a step completed less
  its count when the step started; unknown counts add nothing, so it reads
  nothing rather than a wrong number).
- The keys learned, as a small table, from the live keymap (every cell is a
  placeholder).
- The flaw that is left: `Left for you: an account you should not be able to
  read.`
- **The browser offer (playtest B4, user decision 2026-12-13).** A row of
  its own above the card's other buttons: `[ Open HEXE's browser ]`
  (the action `browser.launch`: its confirm dialog follows; `browser.md`)
  **first**, `[ Set up my own browser ]` (opens the walkthrough at step 2,
  already acknowledged, `onboarding.md`) **second**. When HEXE finds no
  browser it can start (the engine looks once at start and after a config
  reload, off the UI thread: `EngineHandle::browser_probe`, the file checks
  of `browser::locate`, nothing is run or launched) a line above the row
  reads `HEXE's own browser cannot start here: <why>.` (`no Chromium found on this
  machine`, `no graphical display`, `HEXE runs as root`, …), the first
  button is not drawn and `[ Set up my own browser ]` leads. Before the
  answer arrives the offer is drawn (the launch says more if it fails).
- `[ Keep exploring ]` (the default: `Enter`), `[ Open a project ]` (the
  project picker). `Tab` / `Shift+Tab` walk all the card's buttons (Keep
  exploring, Open a project, the browser offers) and `Enter` runs the
  selected one; the status line names it (`Enter open HEXE's browser · Tab
  next · Esc close`; `Tab next` gives way to the practice hint at 80
  columns). Every button is a click target. A fourth way, `Practice tasks`, is the navigation menu row and the
  palette; the card's status-line hint names it: `Practice tasks: {tutorial.practice}`.
- The demo shop keeps running for as long as the example project is open.

## 9. Storyboard

Exact cell grids, one glyph per cell. **The keys shown in a grid are
illustrative; the app draws what the live keymap says** (no default is chosen,
§13). Two keys differ from the brief only so the frames are not misleading: the
peek reads `v` (the user-confirmed peek key; `p` is the logger pause) and the
tip's dismiss hint reads `F7` (the brief's `F3` is reserved for editor find;
`F7` is an illustration, not a decision).

### A. The first question

```
 Traffic  all · 127.0.0.1:9000   / filter…   2xx 3xx 4xx 5xx  static scope   20
    # Method Path                                  Status  Size      Type  Time
    1 GET    /                                        200   481 ▌    html  2 ms
    2 GET    /static/app.js                           200  3784 ████ js    1 ms
    3 GET    /static/site.css                         200  3770 ████ css   0 ms
    4┏ Welcome to HEXE ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┓0 ms
    5┃ How much help do you want? You can change this in Settings.        ┃0 ms
    6┃                                                                    ┃0 ms
    7┃▸ Full tutorial     10 min   find three flaws in a demo shop        ┃0 ms
    8┃  Live tips only             one line, when it is useful            ┃0 ms
    9┃  No tutorial                no tour and no tips                    ┃0 ms
   10┃                                                                    ┃0 ms
▸  11┃ The demo shop runs on this machine. Nothing leaves it.             ┃0 ms
   12┃                                                                    ┃0 ms
   13┃  [ Start ]                                                         ┃0 ms
   14┃                                                                    ┃0 ms
   15┗━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┛0 ms
   16 DELETE /api/v1/users/42                         200   266 ▎    json  0 ms
   17 GET    /favicon.ico                             404   182 ▎    html  0 ms
   18 GET    /api/v1/orders                           200  2299 ██▍  json  0 ms
   19 GET    /account                                 200   441 ▌    html  0 ms
   20 GET    /search?q=shoes&sort=name&page=2         200  2844 ███  html  0 ms

 Welcome │ first start                          Enter choose · Esc decide later
```

### B. A hands-on step

Only the edited body line is lit. The first part of the task is done (`✓`), the
second is open (`○`). The tail `▲` sits in the callout's top edge. The `▎` marks
in the request are the change marks (§15, a dependency of chapter 4).

```
 Traffic  #11 POST /api/v1/cart to http://127.0.0.1:9000                 1 201
━ ▸ Request · 276 B ━━ brief  raw  hex ━│─ Response · 194 B ─────  raw  render ─
 1  POST /api/v1/cart HTTP/1.1          │ 1  HTTP/1.1 201 Created
 2  Host: 127.0.0.1:9000                │ 2  Server: BaseHTTP/0.6 Python/3.13.18
 3  User-Agent: Mozilla/5.0 (X11; Linux │ 3  Date: Wed, 18 Nov 2026 13:46:10 GMT
    x86_64) Firefox/131.0               │ 4  Content-Type: application/json
 4  Accept: */*                         │ 5  Content-Length: 24
 5  Proxy-Connection: Keep-Alive        │ 6  Server: shopd/2.4
 6  Cookie: sid=c0ffee1234              │ 7
 7  Content-Type: application/json      │ 8  {"ok": true, "items": 3}
 8▎ Content-Length: 46                  │
 9                                      │
10▎ {"sku":"A-1001","qty":-3,"coupon":"W│
    ELCOME10"}                          │
   ┏ Tutorial · Recast ━━━━▲━━━━━━━━━━━━━━━━━━━━━━━━━━━ 4 of 8 ━┓
   ┃ Ask the shop for a negative amount.                        ┃
   ┃ ✓ change 3 to -3 in the body                               ┃
   ┃ ○ cast it · Ctrl+Space, or click Cast                      ┃
   ┃                                                            ┃
   ┃ [ Show me ]                             [ Back ]  [ Skip ] ┃
   ┗━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┛
                                        │
                                        │
 Tutorial │ example project · nothing leaves this machine             Esc leave
```

(The box holds a Do step's parts, so its words are the task and its two parts,
not the usual two lines; the rule of two lines is for the words, §5.7.)

### C. The tutorial map

```
 Traffic  all · 127.0.0.1:9000   / filter…   2xx 3xx 4xx 5xx  static scope   20
    # Method Path                                  Status  Size      Type  Time
    1 GET    /                                        200   481 ▌    html  2 ms
    2 GET    /static/app.js                           200  3784 ████ js    1 ms
    3┏ Tutorial ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━ leads found 1 of 3 ━┓0 ms
    4┃                                                                    ┃0 ms
    5┃✓ 1 Look around        1 min   top line, bottom line, help          ┃0 ms
    6┃✓ 2 Traffic            2 min   filter, peek, open, back             ┃0 ms
    7┃▸ 3 Getting around     1 min   navigation menu, Space, palette      ┃0 ms
    8┃  4 Recast             3 min   change a request and send it         ┃0 ms
    9┃  5 Insertion points   1 min   where a payload can go               ┃0 ms
   10┃  6 Scan               2 min   run a check, read the evidence       ┃0 ms
▸  11┃  7 Settings           1 min   make it yours                        ┃0 ms
   12┃                                                                    ┃0 ms
   13┃                                                                    ┃0 ms
   14┃  [ Continue ]  [ Start over ]  [ Close ]                           ┃0 ms
   15┃                                                                    ┃0 ms
   16┗━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┛0 ms
   17 GET    /favicon.ico                             404   182 ▎    html  0 ms
   18 GET    /api/v1/orders                           200  2299 ██▍  json  0 ms
   19 GET    /account                                 200   441 ▌    html  0 ms
   20 GET    /search?q=shoes&sort=name&page=2         200  2844 ███  html  0 ms

 Tutorial │ example project                          Enter continue · Esc close
```

`✓` is a finished chapter, `▸` the current one; `[x]`/`>` in plain glyphs. The
frame's right caption is `leads found N of 3`.

### D. The last card

```
 Traffic  all · 127.0.0.1:9000   / filter…   2xx 3xx 4xx 5xx  static scope   20
    # Method Path                                  Status  Size      Type  Time
    1 GET    /                                        200   481 ▌    html  2 ms
    2 GET    /static/app.js                           200  3784 ████ js    1 ms
    3┏ Tutorial complete ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━ 3 of 3 leads ━┓0 ms
    4┃ An error page, a cart that takes negative amounts, and a search    ┃0 ms
    5┃ that echoes input. Two are written down as findings.               ┃0 ms
    6┃                                                                    ┃0 ms
    7┃  ^G     go anywhere               /       filter the list          ┃0 ms
    8┃  Space  every verb                v       peek                     ┃0 ms
    9┃  ?      keys for this place       Enter   open, and Esc goes back  ┃0 ms
   10┃  ^R     recast a request          ^Space  cast                     ┃0 ms
▸  11┃  F9     insertion points          F8      modes                    ┃0 ms
   12┃                                                                    ┃0 ms
   13┃ Left for you: an account you should not be able to read.           ┃0 ms
   14┃                                                                    ┃0 ms
   15┃  [ Open HEXE's browser ]  [ Set up my own browser ]                ┃0 ms
   16┃                                                                    ┃0 ms
   17┃  [ Keep exploring ]  [ Open a project ]                            ┃0 ms
   18┃                                                                    ┃0 ms
   19┗━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┛0 ms
   18 GET    /api/v1/orders                           200  2299 ██▍  json  0 ms
   19 GET    /account                                 200   441 ▌    html  0 ms
   20 GET    /search?q=shoes&sort=name&page=2         200  2844 ███  html  0 ms

 Tutorial │ example project                    Enter keep exploring · Esc close
```

*(Every key cell is a placeholder resolved from the live keymap; the grid shows
the glyphs of the provisional defaults.)*

### E. A live tip

The tip does not dim the screen and does not take the keys. `c0ffee1234` on
line 6 is the selection that triggered it. The strip is part of the layout (the
panes above give up its rows), so nothing is covered.

```
 Traffic  #11 POST /api/v1/cart to http://127.0.0.1:9000  1 201  2 400   3 201
━ ▸ Request · 276 B ━━ brief  raw  hex ━│─ Response · 194 B ─────  raw  render ─
 1  POST /api/v1/cart HTTP/1.1          │ 1  HTTP/1.1 201 Created
 2  Host: 127.0.0.1:9000                │ 2  Server: BaseHTTP/0.6 Python/3.13.18
 3  User-Agent: Mozilla/5.0 (X11; Linux │ 3  Date: Wed, 18 Nov 2026 13:52:07 GMT
    x86_64) Firefox/131.0               │ 4  Content-Type: application/json
 4  Accept: */*                         │ 5  Content-Length: 25
 5  Proxy-Connection: Keep-Alive        │ 6  Server: shopd/2.4
 6  Cookie: sid=c0ffee1234              │ 7
 7  Content-Type: application/json      │ 8  {"ok": true, "items": -3}
 8▎ Content-Length: 46                  │
 9                                      │
10▎ {"sku":"A-1001","qty":-3,"coupon":"W│
    ELCOME10"}                          │
                                        │
                                        │
                                        │
                                        │
                                        │
                                        │
─ Tip ──────────────────────────────────────────────────────────────────────────
 Select bytes and Cast Settings decodes them. Press . to pivot on them.
 [ OK ]  [ Don't show again ]          any key carries on · F7 don't show again
 Recast │ Intercept off        ^Space cast · F9 points · ^I ritual · Space menu
```

## 10. Storyboard captions and keys (reading the grids with the live keymap)

| Grid | Default text | Reads from |
|---|---|---|
| B | `Ctrl+Space, or click Cast` | `{recast.cast}` |
| D | `^G` `Space` `?` `^R` `F9`, `/` `v` `Enter` `^Space` `F8` | `{shell.go_menu}` `{leader.open}` `{app.help}` `{recast.send_to}` `{insertion.toggle}` · `{nav.search}` `{traffic.peek}` `{nav.confirm}` `{recast.cast}` `{shell.mode_menu}` |
| E | `F7 don't show again`, `^Space cast · F9 points · ^I ritual · Space menu` | `{tip.dismiss_forever}`; the status line's own hints |

The last card's `Esc goes back` and the question's `Esc decide later` are the
`nav.cancel` key. A chord that needs kitty is replaced by the first one the
terminal can deliver, as everywhere (`keybindings.md` §3).

## 11. First-visit tours

**As built since the playtest (QA-2304), superseding the two-to-four steps
below:** a tour is **one card** — a single callout with the lens's two or
three facts (three lines at most), `[ OK ]` and `[ Don't show again ]`. It is
**never modal**: it takes no key (`[tutorial]` is not on the chain), any key
or `Esc` carries on, counts as `[ OK ]` (the tour is seen) and still does its
own job. A lens the main tutorial already teaches names that chapter
(`covered_by` in `tours.toml`): **a user who finished that chapter never sees
the tour** (Map and Map's Facts ← Map; Recast and Bench ← Recast; Findings and Jobs ← Scan).
**No tour shows in the quiet minutes** after the tutorial's last card or after
leaving it (`TOUR_QUIET`, 3 min), and none during it. A tour shows at most
once per lens (seen is remembered). After the Full tutorial a user can meet
at most five tours — Held, Signals, Ritual, Transmuter, Apprentice — one
card each, each only on that lens's first visit, the withheld-variable
card of `variables.md` (only after a cast that left a `{{name}}` as typed)
and the plugin tab's card of `plugin-views.md` (TV4: the first time a
plugin's tab is shown with its view in it; it lights the tab's own row and
names `{plugin_view.actions}` and `{extensions.show}`).
Under `Live tips only` the
same one-card form applies. Tips stay one line (§12). The card is placed by
the callout's rule (§5.2): it never covers what it lights.

Originally: two to four steps, shown the first time a lens or tool is opened **and has
something in it**. An empty lens keeps its ordinary empty-state text and the tour
waits. They follow the mode (§3.3): on with `full` and `tips`, **off with `off`**.
Each has `[ Skip ]` and `[ Don't show again ]`. They run in the user's **own**
project on real data, so a tour step asks only for **harmless** actions (move,
open a view, open a menu, scroll) and never for a cast, scan, edit, delete,
scope change or intercept toggle; steps about those are **Look** lines that say
"nothing happens until you press". They do not run during the tutorial; a tour
held that way runs the next time its lens is opened.

| Lens or tool | Shown when | Steps |
|---|---|---|
| Held | the first request is held | what holding means · forward and drop (look only) · edit before forwarding |
| Map | the first host exists | the tree: host, service, path · the card and `{nav.confirm}` · `{target.rule.toggle}`-style scope actions are look-only · what `unseen` means |
| Map, the card's Facts [EG5] | a later visit to the Map than the Map tour's (`map-facts`, covered by the Map chapter) | a card's Facts: when HEXE saw a row, which tools reported it, which scope rule covers it · `{nav.confirm}` opens the card |
| Findings | the first finding exists | the list · the evidence · export |
| Signals | first visit | what a payload is · copy one · a hit shows the request that carried it |
| Jobs | first visit | run a tool on a target (look only) · HEXE shows the command first · output stays here, scans are listed under Jobs › scans |
| Bench | the second item is pinned | what lands here · groups · casting a group (look only) |
| Ritual | first visit with a request | mark a position · choose payloads · start is always your decision (look) · the progress bar fills as it runs and the status chips pick out odd answers |
| Recast | first visit, if chapter 4 was skipped | **Cast sends only when you press it (look)** · the attempts beside it · `{recast.tab_new}` new item |
| Transmuter | first visit | paste or send a value · smart decode · build a chain |
| Transmuter, recipe view [TX-T8] | the first time the recipe view is shown (`transmuter-recipe`) | a recipe is steps that bake on every change · `{transmuter.recipe.add_op}` adds one · drag a step to move it, or out of the recipe to remove it (`transmuter-recipe.md`, Tutorial checklist) |
| Apprentice | the first time its lens or window opens (owned by `apprentice.md`) | the tier · what it may and may not do · cards and the inbox |
| Recast, a withheld variable (owned by `variables.md`, P0.2) | Recast shows an attempt that left a `{{name}}` as typed | the note on the request says why (lit) · `{vars.show}` or a click on the note lists the variables that apply |
| Target, the typed Edit command (playtest G2, owned by `map.md` §26) | the first time the dialog is open | the Command line is what runs · group headers fold · Raw arguments. **The one modal a card shows over** (`ToolView::modal_hosts_cards`): every other modal still hides tours and tips |

**Correction to the brief's table:** Recast's tour was "chapter 4, steps 2 to
4", which includes a real cast in the user's own project. That would send, so
the Recast tour is look-only and never asks for a cast. Held's, Bench's and
Ritual's "start/forward/cast" steps are look-only for the same reason; Map's
`a` is look-only because it changes scope.

Titles read ` Tour · <Lens> ` (live tips read ` Tip `), same anatomy as the
tutorial callout without the dimming of a Press step: a tour step that wants the
user to look lights its anchor, otherwise it is a plain callout. The row above
the buttons names the keys that work now from the live keymap (`{tutorial.next}
next · {nav.cancel} skip`; the next key is left out when the tour came up while
the user typed, QA-1933). A tour's `[ Don't show again ]` uses the same action
as a tip (§12, `tip.dismiss_forever`) and ends **that tour only** (brief §7:
each tour has `[ Skip ]` and `Don't show again`); `[ Skip ]` (or `Esc`) closes it
for this session, and it comes back at a later start when its moment holds;
`[ Done ]` on the last step ends it for good. The switch for **every** tour is
`[tutorial] mode` in Settings › Tutorial (`off`).

## 12. Live tips

One line at the moment it is useful (storyboard E).

### 12.1 Anatomy and behaviour

- A tip is a **strip above the bottom line** (3 rows, 4 when the text wraps; at
  16 rows or fewer 3 rows with the step's short text, at most 56 cells). It does
  not dim the screen, does not take focus and does not stop any key. The panes
  give up its rows (a pure function of state), so nothing under it is covered.
- Row 1: the rule `─ Tip ─…`. Row 2: the text. Row 3: `[ OK ]  [ Don't show
  again ]` left, the key line right: the **keyboard route** to `Don't show
  again` from the live keymap, `{tip.dismiss_forever} don't show again` when
  the user bound a key in `[tip]`, else `{app.palette} palette › Don't show
  again` (then `{app.palette} › Don't show again`), with `any key carries on ·`
  in front when it fits; that reminder is the first thing dropped when narrow
  (QA-1934: at 80 columns the route stays). The text is `text`, the key line
  `text_muted`; `[ OK ]` is `button(false, false)` (the only accent), `[ Don't
  show again ]` plain `text`.
- **`[ OK ]`** closes the tip (`tip.ok`, no default key; a click). **Carrying on
  with any key counts as OK**: the key still does its own action and the tip
  closes (it is not swallowed). **`[ Don't show again ]`** has a click and its
  own action, `{tip.dismiss_forever}` (default key open, §13).
- **The return rule (brief Open 2):** a tip shows when its moment comes, **at
  most three times in total**, and **never again once `Don't show again` is
  chosen**. A showing counts when the strip is drawn. Counts and dismissals are
  stored in `tutorial.toml` (§16).
- **One tip at a time; never over a dialog or during the tutorial.** A tip whose
  moment arrives while another is up, a dialog is open or the tutorial is active
  is dropped without counting (a moment that never repeats is simply lost; one
  that recurs will be tried again). A tool's own dialog (Recast's `[ Group… ]`,
  a rename) counts as a dialog; a first-visit tour already up waits under it,
  undrawn and taking no key, and comes back when it closes (QA-2016). **No tip
  before the user's first action** of the session, and none while the example
  project records its session (QA-2013: a startup or seeded rows are no moment).
- **In text entry** a tip still shows; the dismiss action passes the text-entry stop
  if its binding is a chord or function key (nothing is typed).
- **Settings lists every tip** with a box (§16): a dismissed tip can be brought
  back and all of them turned off at once.
- Tips follow the mode: on with `full` and `tips`, off with `off`.

### 12.2 The tips

| Moment | Tip | Shown when `short` (under 70 columns) |
|---|---|---|
| the first selection in a request | Select bytes and Cast Settings decodes them. Press `{graph.pivot_open}` to pivot on them. | Select bytes: Cast Settings decodes them. |
| a scan finishes while the user is elsewhere | The scan is done. The navigation menu, then the bench. | Scan done · `{shell.go_menu}`, then the bench. |
| the first request outside scope | HEXE asks before it sends anything out of scope. | HEXE asks before an out-of-scope send. |
| the rail hides because the window narrowed below 150 columns | The rail hides when it is narrow. `{shell.go_menu}` still goes anywhere. | The rail is hidden. `{shell.go_menu}` goes anywhere. |
| the first long line that wraps | `brief` folds headers. `{editor.wrap_toggle}` toggles wrapping. | `{editor.wrap_toggle}` toggles wrapping. |
| the first time intercept is switched on | Requests now wait in Held until you forward them. | Requests wait in Held until you forward them. |
| a `curl` command is pasted somewhere other than a Recast request (filter, Transmuter, a field) | Paste a curl command into Recast to get the request. | Paste a curl command into Recast. |
| three keys in a row that do nothing | `{app.help}` lists the keys for this place. | `{app.help}` lists the keys here. |
| the Map card shows a Next row marked `!` for the first time [U9] | `!` marks a tool that actively probes. HEXE shows the command and asks first. | `!` probes the target · HEXE asks first. |
| the first hook flag of a session [P0.5, `hooks.md`] | A flag is a lead, not a finding · Extensions: `{extensions.show}` | Flags are leads · Extensions: `{extensions.show}` |
| the first cast of a session that leaves a `{{name}}` as typed [P0.2, `variables.md`]; the first time the first-visit card shows instead | Variables fill only in-scope hosts. Add a scope rule or use a [target] table. | Variables fill in-scope hosts only, or a [target] table. |

| Traffic › proxy shows rows hidden by its hide list alone, a rising edge [playtest B8, `proxy-history.md` §13] | assets hides images, CSS, fonts and media here · click the chip to show them | assets hides page assets · click it to show them |
| a plugin tab shows its error pane for the first time in a session [TV4, `plugin-views.md`] | `{plugin_view.reload}` reloads it · why: `{extensions.show}` | `{plugin_view.reload}` reloads the plugin |
| a key a plugin suggested is taken, for the first time in a session [TV4, `plugin-views.md`] | A key suggested by a plugin is taken · `{extensions.show}` lists it | Plugin key taken · `{extensions.show}` lists it |
| the Transmuter panels view reaches three transforms for the first time [TX-T8, `transmuter-recipe.md`] | A chain you use again can be a recipe: `{transmuter.recipe.from_panels}`. | Make it a recipe: `{transmuter.recipe.from_panels}`. |
| the Transmuter recipe view shows an empty recipe over some input [TX-T17, `transmuter-recipe.md` §16] | Unknown encoding? `{transmuter.recipe.suggest}` guesses the layers. | Guess the layers: `{transmuter.recipe.suggest}`. |

Two triggers are changed from the brief's text, because the words would be false
or silly as written: the rail hides below **150** columns (`shell.md` L10), not
100, so the moment is "the rail hides because the window narrowed"; and a tip
that says "paste a curl command into Recast" cannot fire *after* the user pasted
one into Recast, so it fires on a curl command pasted anywhere else (HEXE
never reads the clipboard to decide).

## 13. The `Don't show again` action [Q6]

The action is **`tip.dismiss_forever`** (palette `Don't show this tip again`),
with `tip.ok` (`OK`) beside it; both are also buttons on the strip. Both are
bound only in a `[tip]` context that is on the key chain **while a tip or a
first-visit tour is on screen** (like `[tutorial]` binds its next action only on
a Look step, C44), so a key bound there has no effect at any other time. The
action acts on the tip or tour **on screen** (or under the palette that ran
it), never on one shown and closed earlier; with none up it says `No tip on
screen`. Opening the palette does not carry on past a tip, so the palette
route finds it.

**No default key is chosen here.** The brief suggested `f3`; plain `F3` /
`Shift+F3` are reserved for editor find (`CLAUDE.md`, "Resizable split panes";
`keybindings.md` C17), so that suggestion is recorded as a conflict on the
provisional table (`keybindings.md` §3.11) and the user decides the whole keymap
layout in one pass (decision 2026-11-18). Until then the click and the palette
reach both actions, and the strip's key line shows whatever the live keymap says
(`any key carries on · {tip.dismiss_forever} don't show again`) or, when
unbound, the palette route.

## 14. The Settings chapter: preview, put back [Q6]

Brief Open 1: what the user changes in the Settings chapter is previewed and put
back when the chapter ends; nothing a tutorial does is written to the user's
settings. In user terms:

- While chapter 7 runs, Settings shows `Preview · nothing is saved · reverts
  when this chapter ends` (a muted line in its context line, in the tutorial's
  voice, and the status line segment `Tutorial │ preview`).
- A change made in the lit row **takes effect on screen at once** (the theme
  swaps, as in `settings.md` §4.2) but is held in an **in-memory preview layer**
  over the live config. **`config.toml` is not written** and the J5 write queue
  is not used for those edits; no hot-reload cycle starts from them.
- The layer is **dropped** when the chapter ends (`[ Next ]` of the closing
  line), on `Esc`, `[ Skip ]`, quit, a panic or any other way out of the chapter;
  the screen returns to the user's theme at once and the chapter's closing line
  says so.
- A Do step that checks a setting (`setting changed ui.theme`) compares the
  preview value with the stored one. Only the lit row is editable during the
  chapter; every other Settings write is gated like any other action.
- What the tutorial *does* write is its own memory (§16) and, at the first
  question, `[tutorial] mode`: both are the user's explicit answers, not things
  a step did.

## 15. Practice (first version) [Q8]

The example project keeps a short list of unguided tasks, each with `[ Hint ]`,
each ticking itself off when its check holds (the check set of §6.2).

| Task | Hint | Done when |
|---|---|---|
| Find the request that redirects | A redirect answers with 3xx. | `view is traffic › exchange` of a 3xx row (`selection is` the redirecting row) |
| Read an account you should not | Try other numbers in `/api/v1/users/`. | `body contains` another user's record in a response of `/api/v1/users/…` |
| Cast two requests as a group | Mark both in Recast, then group them. | `attempt count is 2` for a group cast (Q3) |
| Run the scan again with a recipe | Rerun with changes, from the scan's task. | `task state is` a second task exists with a recipe (Q5) |
| Decode a value and edit it | Select it and open Cast Settings. | `edit applied cast settings` (Q4) |
| Find a path nobody has requested yet | Dim rows in the Map say unseen. | `selection is path /backup` (the example project's tool-found path, U9) |
| Make a withheld variable fill | Add a scope include rule. | `a withheld variable fills` (P0.2, `variables.md`) |
| Turn the prefs cookie dark with a recipe | Send the prefs cookie to a recipe: decode, light → dark, encode. | `recipe output is` `eyJ0aGVtZSI6ImRhcmsifQ==` (TX-T8, `transmuter-recipe.md`; listed once the recipe view is built) |

The list opens from the last card, the navigation menu and the palette
(`tutorial.practice`), as a card like the tutorial map: ` Practice `, rows with
`[x]` / `[ ]` (`☑ ☐` where the glyphs allow), `[ Hint ]` on the row (`{practice.hint}` or a
click shows the hint inline, never the answer), `[ Close ]`. A task that
completes toasts `Practice · done: <task>` and ticks in the list. **A task whose
feature is not built yet is not listed** (the list is data, §18): Q3, Q4, Q5
each add their row with their item.

## 16. Settings and what is remembered [Q8]

- **`[tutorial] mode = "full" | "tips" | "off"`** in `config.toml`: set by the
  first question, editable in Settings and by hand, validated, hot-reloaded and
  documented in `docs/CONFIG.md`. Only this key lives in the config.
- **Settings › Tutorial** shows: the mode (an enum row), a **list of tips with
  boxes** (`[x]` may show, `[ ]` dismissed; plus an `All tips` row that turns all
  of them off or on, and `shown 2 of 3` on each), `Start the tutorial`, `Open
  example project`, `Practice tasks`, `Reset tutorial progress`. `Reset tutorial
  progress` asks (`Forget tutorial progress? Chapters, tours, tips and practice
  start over.`, Cancel default, key line `Y or Tab, Enter forgets · Enter or
  Esc stays` read from the live keymap) and forgets everything below.
- **Remembered:** whether the question was answered, the chapters done and the
  current chapter, the leads found, the lenses toured, each tip's count and
  whether it was dismissed, the practice tasks done.
- **Where.** In a machine-local `tutorial.toml` in HEXE's **state directory**
  (beside the CA files; `--data-dir` moves it with them, QA-2563, so a run
  with its own data directory never changes the user's own progress), **not**
  in `config.toml`: counts change on every tip
  and every chapter, and writing them to the user's hand-edited config would
  churn the file and its hot-reload for a bookkeeping value (and "nothing a
  tutorial does is written to the user's settings"). It is written atomically
  off the UI thread (the engine write queue, coalesced), read tolerantly (a bad
  file is kept as `tutorial.toml.bad` and treated as empty, with one toast),
  never holds anything secret. The brief said "the way `walkthrough_seen` is
  today"; `walkthrough_seen` stays where it is. *(Needs the user's decision, §21
  item 1.)*
- A dismissed tip never shows again, even after `Reset`? **No**: `Reset` forgets
  dismissals too (that is its point); unticking and re-ticking a tip's box in
  Settings brings only that tip back.

## 17. Look: tokens, dimming, 16 colours and `none`

No new colour. Callout, question, map, last card and practice card: `surface`
ground, `border_focus` thick frame, title bold accent; words `text`; live keys
`key` bold; counts and captions `text_muted`; `✓` `ok`, `○` `text_muted`; buttons
`button(false, false)`, the card default `button(false, true)`; tail `▼`/`▲` in
`border_focus`. Dimming as under a modal.

| | truecolor / 256 | 16 colours | `none` |
|---|---|---|---|
| dim | fg `border`/`text_disabled`, bold/underline/reverse removed | fg bright black; bold/underline/reverse removed | `DIM` where honoured **and** the cue below |
| lit anchor | normal colours | normal colours, **bold** | plain **bold between `▶` and `◀`** |
| callout | framed `surface` box | framed, no band (`surface` is `reset`) | framed |
| tail | `border_focus` | accent | `▼` / `▲` glyph (the pointer in every mode) |
| done / open | `✓` `ok`, `○` muted | `✓` bold, `○` | `[x]` / `[ ]` words |
| current chapter | `▸` accent | `▸` bold | `▸` and the word `current` |
| tip strip | `─ Tip ─` rule in `border` | same | same (the word `Tip` is the cue) |
| bright menu letter | `accent`, bold, underline | bold underline | underline + bold (L19) |

Because `DIM` is not honoured everywhere, in `none` the tail, the `▶ ◀` marks and
the callout text carry the lit area; nothing depends on colour.

## 18. Building and testing

- **Steps, tours, tips and practice tasks are data.** A step names its chapter,
  kind, anchors (a list), optional second lit thing, words, `short` words, `plain`
  words, an optional state variant of the words, the completing `Action` or check
  (§6.2), what else is allowed, its `restore` (the navigation `[ Take me back ]`
  runs) and `show_me` (what `[ Show me ]` does; none for a Look), and the names it introduces.
  Checks are a fixed set (§6.2), never free code. **An item that builds a feature
  adds its steps** (this is the tutorial-checklist gate, `CLAUDE.md`).
- **The tutorial is a test.** A headless run (`crates/hexe-tui/src/tutorial/headless_tests.rs`)
  loads the example project and the loopback shop, renders every step at
  **80×24 and 160×45** (and 60×16 for the strip form) into a `TestBackend`,
  asserts the anchor resolves in the hit map, dispatches the **key path** and then
  the **mouse path** (a click on the anchor's centre) through the real keymap/hit
  test, and asserts the step completes; plays `[ Show me ]` and `[ Take me back ]`
  per step; drives the stuck ladder with a fake clock; checks that no gated
  action runs and no `Not yet` line toasts; checks every placeholder resolves
  under the default keymap, a rebound keymap and a non-kitty chain; lints the
  words (cells, two lines, no hard-coded chord, no unresolved `{…}`). It fails
  when an anchor or an action no longer exists, so it cannot drift from the UI
  without someone noticing. First-visit tours and tips are played the same way;
  practice checks are asserted by performing the task headlessly.
- **Snapshots** (`insta`): one step of each kind (Look, Press, Do), the first
  question, the tutorial map, the last card, a tip, each at **80×24 and 160×45**
  in **colour, 16 colours and `none`**, plus the strip at 60×16.
- **The demo shop has its own tests:** it binds loopback only, each planted flaw
  answers as the script expects (500 with a trace, `-3` accepted, `/search?q=`
  echoes, `/api/v1/users/…` readable), exactly one seeded 5xx and one 3xx, the
  seed holds about 20 rows, and it stops when the project closes. The egress
  test of `docs/design/tour-demo.md` (no socket but loopback) stays.
- **No naming of other proxy software in shipped files**: the CI check named in the brief §14 also
  scans the tutorial data and every string this spec introduces.

## 19. Things that must not go wrong

- **It never traps.** `{nav.cancel}` always leaves (when nothing else would take it); a
  panic inside it is contained and ends it with a toast.
- **It never sends anywhere but the demo shop.** Scope is the shop only; the shop
  binds loopback; the gate at the choke point refuses everything else.
- **It never touches the user's data.** The example project is temporary;
  settings changed in the tutorial are put back.
- **It holds at every size.** 60×16 uses the strip form; below it the too-small
  screen shows and the tutorial pauses (state kept, nothing counted).
- **It reads without colour.** The lit area, the done and open marks and the
  bright letter each have a form without colour.
- **It follows the keymap.** A rebound key shows in the callout; a chord that
  needs kitty is replaced by the first one the terminal can deliver.
- **It stays true.** If a step's action or anchor no longer exists, the build
  fails.
- **No timers change state**; a tip never steals a key; a tour never sends.

## 20. Dependencies, and what is not scheduled yet

### 20.1 Dependency table (which item each chapter, tip and task needs)

`Q6`, `Q7` and `Q8` are the tutorial's own items; every chapter needs **Q6**
(which itself depends on Q1 and U7) and **Q7** (example project, shop, chapter
data). The table names what each chapter needs **besides** that, so the build
order is clear (a chapter's data ships with the last item it needs).

| Chapter / piece | Needs besides Q6, Q7 | Can ship after |
|---|---|---|
| 1 Look around | U2 (context line), the lens status line (U1/U2) | Q7 |
| 2 Traffic | U3 (list, chips), U4 (peek `traffic.peek`, brief/raw switch, fold line, exchange header) | U4 |
| 3 Getting around | Q1 (navigation menu), U6 (Space menu), U5 (lens mapping so `Map` opens). **Not** U8/U9 | U6 |
| 4 Recast | **Q2** (`[ Cast ]`, **attempts strip**, **change marks**), `findings.create_from` (exists). **Not** Q3/Q4 | Q2 |
| 5 Insertion points | M6 (built), U5 (the opened exchange hosts the points), Q1 (mode menu, optional) | U5 |
| 6 Scan | M6 (built), U5 (**bench**, Jobs view `scans`, `region(scan activity)` incl. the status chip below 150), **Q5** for step 7 only | U5 (step 7 with Q5) |
| 7 Settings | **Q8** (preview layer, Tutorial section); Settings tab and `{nav.search}` search exist | Q8 |
| Last card | Q8 (`Set up my own browser`; playtest B4: `Open HEXE's browser` first), Practice list | Q8 |
| First-visit tours | each lens or tool exists: Held/Signals/Jobs/Bench/Map (U5, U8/U9), Findings, Ritual, Recast, Transmuter, Apprentice (AP items) | per lens |
| Tips | #1 Cast Settings → **Q4**; #2 the bench → U5 + Q1; #3 out-of-scope (exists); #4 rail → U5; #5 wrap/brief → U4; #6 Held → U5; #7 curl (exists); #8 dead keys → Q6 | per tip |
| Practice | #1 redirect → U4; #2 account → Q2; #3 group → **Q1 Mark rows + Q3 groups**; #4 rerun with a recipe → **Q5**; #5 Cast Settings edit → **Q4** | per task |

### 20.2 What chapter 4 needs and which item delivers it

| Needed by chapter 4 | Delivered by | Status |
|---|---|---|
| `[ Cast ]` (a hit target, `recast.cast`) | **Q2** (action bar) | **built** (Q2): `HitTarget::Button(recast.cast)` in the bar row |
| The **attempts strip** (`attempts 1 200  2 201`, click an attempt, `recast.history_select`) | `recast.md` §A.5 | **built** (Q2): each attempt is a `HitTarget::Button(Action::RecastHistorySelect(Some(n)))` on the context line (row 0); step 6 completes on that action or `recast.history_prev` |
| **Change marks** (`▎` on request lines that differ from the captured request) | **Q3** (`recast.md` §A.5) | **built** (Q3): a tab keeps `original` (the captured or pasted bytes, persisted in `recast.json` v2); under the lens the request editor draws `▎` in `warn` in the gutter's last column on every changed or inserted line. Anchor for step 7: the request editor's gutter (`LayoutNote::Editor` → `EditorView::gutter`, slot 0 of Recast); state check `request differs from original` = `RecastTab::original` ≠ the shown request. Tabs saved before Q3 have no original and show no marks |
| Making a finding from what is on screen | `findings.create_from` (exists) | exists |

(2026-12-21 redesign, `recast.md` §A: the attempts moved from the context
line to the action row beside Cast; step 6's anchor is
`button:recast.history_select`, the copy says `beside Cast`.)

Q2 delivered the attempts strip and Q3 the change marks, so chapter 4's steps 6
and 7 can go into the data (the tutorial engine adds them); the build never
lists a step whose anchor is missing (§18).

## 21. Decisions [Q6]

- **No chord is chosen in this spec** (user decision 2026-11-18): every key is an
  `{action.id}` placeholder; `Don't show again` is the action
  `tip.dismiss_forever` with its default **open** (§13); the provisional chords
  and conflicts live in one table, `keybindings.md` §3.11. The peek text reads
  whatever `{traffic.peek}` is bound to (the user-confirmed `v` is the default
  on that table).
- **A "Your terminal" first-start step** (`onboarding.md` §6, Q9) sits between the
  authorized-use statement and the tutorial question (§3.2).
- **Names**: `tutorial.start`, `[tutorial] mode`, `[context] tutorial`/`tip`,
  `project.example` (Open example project), `tutorial.practice`; the additions
  brief's `tour.start`, `[tutorial] enabled`/`first_visit`, `[startup]
  tour_offered`/`tours_seen` are not used (`keybindings.md` §3.10/§3.11).
- **Chapter step counts differ from the brief where the brief breaks its own
  rule** (ch1: steps 2 and 3 merged; ch7: 4 and 5 merged; ch6: step 3 split in
  two; the closing line is its own card).
- **`Esc` pauses, never closes the example project**; the way back is `Open
  project…` (the previous project first).
- **Tutorial progress lives in `tutorial.toml` (state dir)**, only `mode` in
  `config.toml` (§16).
- **Under Full tutorial the certificate/proxy steps wait for the last card** (§3.2).
- **First-visit tours and tips never run during the tutorial** and never ask for
  a send, scope change, edit or intercept toggle (§11).
- **Existing users behave as `tips`** and are not asked (§3.3).
- **The strip form applies at 16 rows or fewer.**
- **The rail tip fires on "the rail hides"**, and the curl tip on a paste outside
  Recast (§12.2).

### Needs the user's decision (the spec assumes each recommendation)

1. **Progress in `tutorial.toml`**, not "the way `walkthrough_seen` is" (§16).
2. **Certificate steps deferred under Full tutorial** (§3.2), against "follow as today".
3. **Attempts strip and change marks into Q2** (§20.2): a scheduling change.
4. **Existing users behave as `tips`**, unasked.
5. **`findings.create_from` has no default key**, so chapter 4 step 8 uses the
   palette route; recommend a Space ▸ Act row for it (the letter is a keymap
   decision).
6. **Navigation menu `Learn` block** (Start the tutorial, Practice tasks, Open
   example project; their menu letters are part of the keymap layout the user
   will decide, `keybindings.md` §3.11) (`shell.md` L20).
7. **The check's title**: the brief says "the reflected input check"; the shipped
   check is titled `reflected-probe`. Recommend the **title** `Reflected input`
   (the id stays), set by Q7.

## 21a. As built: the example project [Q7]

- **Entering.** `example.open` (*Open example project*; navigation menu
  `Learn` block, palette) asks `Open the example project?` and restarts HEXE
  into a fresh example project (`--example` plus `HEXE_EXAMPLE`); the open
  project is closed normally and kept, a temporary one included (it is the
  way back). `tutorial.start` outside the example project asks `Start the
  tutorial?` with `[ Restart ]` (the tutorial then starts by itself once the
  session is recorded), `[ Without sending ]` (the tutorial runs here, the
  sending chapters Recast and Scan skipped, Q6's guard) and `Cancel`. Off
  unix there is no restart: `This needs a restart · start hexe with
  --example`. A missing loopback is caught before the restart (`The example
  project cannot start · <reason>`).
- **Two of them (DEMO2).** *Open example project* and `--example` open the full
  engagement (hosts, shares, scans, findings; `docs/design/tour-demo.md` §15);
  the tutorial keeps the small project of twenty requests that its steps name.
  Each offers to restart into the other, and the way back stays the user's own
  project.
- **Leaving.** `example.close` (*Close example project*, same places) asks
  and restarts into the way back; **quitting the example project does the
  same** (approved note §1), and `hexe --example` with no way back simply
  exits. The example project is discarded on the way out; a project picked
  with `Open project…` is opened instead (the example project is discarded
  too). The way back failing prints the existing `hexe --project <dir>` line.
- **On screen.** The rail's project row reads `example :<port>` (the shop's
  bound port); the context line names the shop as `127.0.0.1:<port>`; the
  tutorial's status line reads `example project · nothing leaves this
  machine` only while the engine reports the shop running and every client
  loopback-only (never from a flag alone).
- **The session** is sent through HEXE's own proxy listener at start, one
  request at a time, so rows `#1 … #20` are ordinary `proxy` rows in the
  script's order (`#11 POST /api/v1/cart`); a reopened example project is not
  seeded again; when the proxy cannot listen the rows are sent straight to
  the shop and labelled `recast` (never faked as proxy rows).
- **What is off, and says so** (`<feature> unavailable in the example
  project`): the Apprentice (MCP server and the model driver), Oracle
  payloads, external tools and Jobs, ffuf-hit replays, Save project as.
  Casts, scans, Ritual, replays and the managed browser's listener go through
  a client guarded to the shop's address: a name is never resolved, any other
  address is refused before a socket opens.
- **Data changes made for the shop:** chapter 2 step 5 has a wide variant
  (the exchange column from 100 cells is a Look) and step 6 is a Do with two
  parts (`show raw`, `back to brief`, starting from brief); chapter 4 step 2
  is a Do (`{recast.send_to}`, then `{recast.switch_to}` shows Recast),
  step 4's `[ Show me ]` makes the edit (`replace`) and fixes the length,
  step 7 goes back to the edited attempt first (`setup`); chapter 6 steps 2
  and 3 fall back to the status line / the navigation hint below 150 cells,
  step 3 also completes on `scanner.show`, step 7 is lit on the selected
  scan task. The engine gained a step `setup` (scripts run when the step comes
  on), a `wide` variant per step, latched Do parts, the `replace` script and
  the checks `message view is`, `response status is`, `response holds a
  foreign account`, `group attempts is`, `task count is`, `recipe tasks is`
  (`at least N` counts). The check `reflected-input` is titled `Reflected
  input`. The last card counts the findings written down during the
  tutorial.
- **Third real-app pass (QA-2050..2057).** The example project's Recast tabs
  start with Cast Settings' `Content-Length` fix on (the tab's own option,
  shown there; since the 2026-12 playtest, B7, that is the default in every
  project, so the example project no longer sets it itself); chapter 4 step 4's cast part holds only on `2xx` with the
  shop's `"items": -3`, and a step may name a `wrong` check with its
  `wrong_says` line (a `4xx` cast: `The shop refused it (4xx). Make it
  "qty":-3, cast again.`), which never completes it. Chapter 6 has a
  `restore` that opens the search request, its points and `param.value q`'s
  check list from any state (the same for its step 1's `[ Take me back ]` and
  `[ Show me ]`); a closing line closes a menu the last step opened, so its
  `Enter` is the tutorial's. New script `wait` (the rest runs after a frame
  with the shown request loaded, at most the `[ Show me ]` grace, or up to 10 s
  more while the moves up to the next `wait` have no row for a `select` or no
  request to show the points of); `point`
  reveals the points first. Chapter 1 step 6 completes on `view is no
  overlay` (a click outside the help closes it). Layout changes are not
  written while the tutorial runs or the example project is open. A headless
  **mouse-only run** of every chapter (`tutorial/mouse_tests.rs`, clicks at
  recorded hit targets and typed text only, never `[ Show me ]`) runs at
  80×24 and 160×45.
- **The tutorial test** plays every step green at 80×24 and 160×45 except
  chapter 7 steps 2–4 (Q8: Settings search, the preview layer, the Tutorial
  section).

## 21b. As built: first start, tips, tours, practice, Settings [Q8]

- **The question** (`tutorial/app_live.rs`, drawn by `ui/live.rs`) is a
  tutorial card (`CardKind::Question`). It opens after the statement is
  acknowledged for the first time in the session, and after "Your
  terminal" when that step is due (`walkthrough_acknowledged` and
  `terminal_action`'s resume); the walkthrough at step 2 waits under it.
  `Up`/`Down`, the row's number or a click select, `Enter` / `[ Start ]` /
  a double click choose, `Esc` decides later. `progress.question_pending`
  marks a question asked and not answered: it returns at the next start
  (an existing user never has it, so is never asked and reads as `tips`).
  The answer applies at once and is written as `[tutorial] mode` through
  the J5 queue (held until the engine is up; a failed write toasts `Choice
  not remembered · …` and the question returns). **Full** opens Q7's
  `Start the tutorial?` restart question; the walkthrough waits under it:
  confirmed (or `Without sending`), its steps wait for the last card's `[ Set
  up my browser ]`; cancelled, or when no restart can be offered (no
  re-exec, no loopback), it goes on as for `tips` and the mode stays `full`
  (QA-1935). Without colour the selected row is the `>` marker and a
  full-width reverse bar (the trailing `(selected)` was cut at 80 columns).
- **Live tips**: `assets/tutorial/tips.toml`, a closed `Moment` per tip
  (the brief's eight). Detected around each action (`live_before` /
  `live_after` in `AppState::apply`: intercept off→on, the rail shown→hidden
  on a resize, a curl paste outside Recast, the dead-key counter reaching
  three, the focused editor's selection none→some), on notices (a proxy row
  outside a scope that has a rule; a scan `Ended` while neither the Scanner
  nor Jobs is shown), and after a frame for the wrap tip (the focused
  editor wraps a line: rising edge only). The strip takes three rows of the
  layout above the status line (rail shortened too). Any action but pointer
  motion, the wheel and terminal events closes it as OK **and still runs**.
  A showing counts when it is shown; a moment while an overlay, another tip,
  a tour or the tutorial is up is dropped uncounted. Tips and tours need a
  loaded config (unit tests' bare state shows none). `[tip]` (`keymap.toml`,
  `tip.ok` / `tip.dismiss_forever` declared with no chord) is innermost
  while a tip or tour is up; `tip.dismiss_forever` acts on the tip on screen
  only (opening the palette keeps it, so the strip's palette route works;
  QA-1934). The strip's key line names that route at 80 columns. `[ OK ]` is
  the only accent on the strip.
- **First-visit tours**: `assets/tutorial/tours.toml`, ten tours (the
  brief's table; every step a Look with anchors, `region:tool` the active
  tool's area recorded by `ui::render`). Shown when its `when` holds
  (`TourWhen`: Held with a held request, Map with a host, Findings with a
  finding, Signals/Jobs/Transmuter/Apprentice on view, the bench with two
  items, Ritual with a request, Recast with an item when chapter 4 is not
  done). `[tutorial]` is on the key chain while one is up (`tutorial.next`
  goes on), `Esc` skips; the box's spare row names those keys. `[ Skip ]`
  closes it for the session (`TutorialState::skipped`, not written: back at a
  later start); `[ Done ]` and `[ Don't show again ]` mark **that** tour seen
  (fix round: no longer every tour). The tutorial starting removes a tip or
  tour (a tour removed so shows next time). Every anchor a tour step or a
  practice hint lists must resolve in the headless test at 80×24 or
  160×45 (QA-1937; two dead fallbacks, Held's `button:proxy.forward` and the
  bench's `region:scan activity`, were removed). The Apprentice **lens** tour
  is `apprentice.md` §16.1's three Look steps. Owed (not built): the
  Apprentice **window** tour and its tip (`apprentice.md` §16, needs AP6's
  prompt line), the managed browser's tour, tip and practice task
  (`browser.md`, needs a "browser running" moment; QA-1938). Cast Settings
  and scan reruns ask for no tour of their own: their tip (`selection`) and
  practice tasks (`decode`, `recipe`) are built, the Jobs tour names
  `Jobs › scans`.
- **Practice**: `CardKind::Practice`, five tasks with `[ Hint ]` (inline,
  muted), `[x]`/`[ ]`, `tutorial.practice` (renamed from `practice.open` in
  the fix round; never shipped, no alias) (palette, navigation menu Learn row
  `q` provisional, the last card's status line, Settings). Outside the
  example project it says so with `[ Open example project ]`. Checks run
  after each action and notice in the example project; a task done toasts
  `Practice · done: …` once and is remembered.
- **Settings › Tutorial**: `[tutorial] mode` (enum row; unset reads `not
  asked yet · tips`), `Live tips` with `All tips` and a box per tip (`shown
  N of 3` / `hidden`; snapshots at 80×24 and 200×60 in colour, 16 and `none`), then `[ Start the tutorial ]`, `[ Open example
  project ]`, `[ Practice tasks ]`, `[ Reset tutorial progress ]` (asks,
  Cancel default). **Settings search**: `{nav.search}` outside the keymap
  editor opens a field on the context line (`/ filter…` prompt, a click
  opens it); typing selects the first editable setting whose label or key
  holds the text in any section; `Enter` keeps it, `Esc` goes back.
- **Chapter 7's preview layer**: entering the chapter keeps the config in
  effect and switches Settings to preview; every Settings write then
  builds a config from the edited text in memory and hands it to the app
  (`AppRequest::PreviewConfig`) instead of the J5 queue: nothing is written.
  Any way out of the chapter (closing line, `Esc`, `[ Skip ]`, leaving, a
  contained panic via `tutorial_stop`) puts the stored config back. A
  reload from disk meanwhile becomes the config put back. Step 2 lights the
  context line's search prompt (`context:nav.search`); step 3 completes on
  `setting changed ui.theme` (preview vs stored), `{settings.toggle}`.
- The tutorial test's `PENDING` list is **empty**; it also resolves every
  tour step's and practice hint's anchor at 80×24 and 160×45 and checks
  `config.toml` byte for byte after playing chapter 7.

## 21c. As built: third playtest fixes (2026-11-21)

- **One key notation in the tutorial** (QA-2405): the card's prose said
  `Alt+Shift+R` while the tutorial's status line said `M-Sh-R` (and
  `Ctrl+R` beside `^R`). The tutorial's status line, its card status line
  and the last card's key list now use the full style the prose uses
  (`Ctrl+Space cast · Esc leave`, `Ctrl+G go anywhere`); the step
  playthrough (`every_step_plays_at_*`) fails on any compact form
  (`^R`, `M-…`, `Sh-`) in the tutorial line or the callout. The main
  status bar and toasts keep the compact style (UX §5 of keybindings);
  unifying those is left for the user (QA-2405).
- **Toasts during the tutorial** (QA-2404): a live toast takes the
  tutorial line's label place.
- **`[ Without sending ]` explained** (QA-2406): the "Start the tutorial?"
  dialog ends `Without sending: no restart, the tutorial runs here / and
  skips the chapters that send requests.`
- **The Scan step names its row** (QA-2409): the checks menu is
  severity-sorted, so the cursor starts on another check and "the lit row"
  did not read as Reflected input; the step now says `move to Reflected
  input, then Enter` (words, short form, long form, nudge and the
  wrong-check line). Since 2026-12-26 the highlight starts on that row
  (§5.3), so the words say `the lit row` again and still name the check.
- **Click targets stay in sight** (QA-2406): the step playthrough also
  fails when the callout covers a control the step's words say to click
  (`click clear`, `click raw`) while a clickable copy of it is drawn
  nowhere else; the Traffic "clear the filter" step's long form names the
  key too (`… click clear in the top line or press x`). The Settings theme
  step already names `Space`.
- **The Scan step takes one check** (CQ-16): three rows contain "Reflected
  input"; the step lights and takes only the row that ends in those words
  (`reflected-input`, one issue), so step 4's `One issue. Open it.` is true
  and the callout has no other issue rows to sit on.
- **The dialogs say what confirming does** (CQ-15): `Start the tutorial?`
  says only that the open project `is closed and comes back after` (a
  temporary one is not deleted by this restart). Quitting the example
  project entered from a project asks `Leave the example project?` ·
  `Enter or Ctrl+Q goes back to <project>` · `[ Go back ]`; started with
  `hexe --example` it stays `Quit hexe?`. Both say `The example project and
  its traffic are discarded`.
- **The example's proxy address is its own** (CQ-14, `tour-demo.md` §2):
  when `[proxy] listen` names another address, `{proxy.status}` and the
  quit dialog say so (`The example's own proxy on 127.0.0.1:8080 will
  stop`).

## 22. Review checklist

1. Obvious what it is and what next? The question says what it is; every step
   says what to do, shows the key and the click.
2. Keyboard = mouse? Every step completes on an `Action` or a check; the callout
   names both; the test plays both paths.
3. Hidden? `tutorial.start`, Practice and Example project are in the navigation
   menu, the palette, Settings and help; the leave key is on the bottom line.
4. Consistent? Quick-menu and dialog vocabulary, the same tokens and glyphs.
5. 80×24 / 200×60 / below minimum? §5.2 strip at 16 rows, §5.6 pauses below 60×16.
6. Tutorial checklist filled in, tutorial test passes? This file is the tutorial.

## Tutorial checklist
- Main tutorial:  none
- First visit:    none
- Live tip:       none
- Practice:       none
- Last card/help: none
- Data and test:  not needed
- Callout placement over a menu (QA-2054 remainder, 2026-11-20): none (no new step; chapter 3 step 2 is the test's case).
