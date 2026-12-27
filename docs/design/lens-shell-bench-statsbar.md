# Lens shell: one Bench entry per tool, and a top stats bar

Branch `lens-shell-bench-statsbar`, from `09801ff6`. This is the plan the
implementation follows. It records what the code looks like today, what
changes, and every point where the request and the code disagreed and a
choice had to be made.

## What exists today (checked at 09801ff6)

Bench:

- There is no Bench lens. `Lens` has Traffic, Held, Map, Findings, Signals,
  Jobs and Apprentice (`shell/lens.rs`). Bench is a section of the rail
  under the lenses.
- The section is built from `BENCH_TOOLS = [Recast, Ritual, Scanner]`
  (`shell/app_rail.rs`). `AppState::bench()` flat-maps each tool's
  `ToolView::bench_items()`, so the rail shows one row per item: every
  Recast tab (with group headings), every Ritual tab (`1 New attack`),
  every Scanner task (`#n name`), then `+N more`. With no items it shows
  `nothing pinned`. The navigation menu mirrors the same list.
- There is no tab descriptor or tool registry type. A tool is a `ToolId`
  plus a `ToolView` implementation.
- All three tools already start with zero items. Nothing is created at
  startup, on focus, on project open or when the last tab closes.
- Items are created without a create action in these places:
  - Recast `ensure_tab()`: `recast.edit_target` (`ctrl+l`) with no tab, a
    plain-text paste into the empty Request pane, and typing a text key
    with no tab.
  - Ritual: `ritual.edit_target` (`ctrl+l`) with no tab, and typing or
    pasting into the empty template.
- Restoring is separate and stays: Recast tabs from `recast.json`
  (`Recast::on_attach`), Scanner tasks from the project's task book.
  Ritual persists no tabs.
- The example project seeds history rows only. The tutorial's Recast
  chapter fills Recast through `recast.send_to`, an explicit action.
- With zero items Recast and Ritual draw placeholder panes
  (`render_placeholder_pane`): text only, nothing clickable.

Shell and data for the bar:

- `ui::render` splits the screen into row 0 (context line, or the tab bar
  in the classic shell), the body, an optional tip strip and the status
  line. The rail starts at row 0. There is no top chrome slot.
- The minimum size is 60x16; below it the too-small screen is drawn.
- Redraw is on demand. There is no periodic tick; `next_deadline()` is the
  minimum of several optional deadlines and `tick()` sets `dirty`.
- Intercept: `state.proxy.intercept`, toggled by `proxy.intercept_toggle`
  (`ctrl+t`). Held: `state.proxy.pending`; `proxy.show_intercept`
  (`ctrl+shift+i`, `alt+shift+i`) opens the queue.
- No proxied-byte counter exists anywhere in the engine.
- Nothing reads the process's resident memory.
- No sparkline helper exists. Bar glyphs and their plain fallback live in
  `shell/glyphs.rs`.
- The app keeps every clock in UTC; there is no local-time support.
- The theme has no token called `ember`. `accent` is the orange
  (`#ff8c42`) used for focus and the active item.
- Findings: the findings store (`hexe_core::findings`) holds findings a
  user created or promoted. Scanner issues are not in it: they live in the
  Scanner tool's memory, delivered by `EngineNotice::Scan`. Passive-check
  results are plugin findings shown in the Extensions activity log and
  stored nowhere. No query returns both.
- Anchored dropdowns are `Menu` overlays. A `Menu` row is a label plus a
  right-hand note; it has no custom rows, filter switch or detail view.

## Decisions on ambiguous points

1. **"Bench lens" means the rail's Bench section.** It lists exactly three
   rows, in `BENCH_TOOLS` order: Recast, Ritual, Scanner. A row opens its
   tool and does nothing else. Item rows, group headings and `+N more`
   leave the rail; the items stay reachable inside the tool through its
   own switcher, as today.
2. **Each row carries a right-aligned item count**, drawn like the lens
   counts (`0` in `text_disabled`). It is the only cue the rail gives that
   a tool is empty.
3. **`bench.open.1` to `.9` keep their ids and keys.** `1` to `3` open the
   three tools; `4` to `9` answer `No bench item N`, as an out-of-range
   number does today. The navigation menu lists the same three rows.
4. **The descriptor is new.** `BenchDescriptor` (tool, the two empty-state
   lines, up to three hint action ids) replaces the bare `BENCH_TOOLS`
   list. Adding a tool to the table gives it a rail row and the empty
   state.
5. **The empty state is drawn by the shell, in both shells.** When a Bench
   tool reports zero items the shell draws the shared widget in the body
   and does not call the tool's own render. One code path, so the classic
   shell gets it too.
6. **A hint is shown only for an action that is bound and that creates the
   first item when run from the empty tool.** Sending from Traffic cannot
   be run from inside an empty tool, so it is named in the second line and
   is not a hint. With the default keymap this gives Recast and Ritual one
   hint each (`ctrl+n`); Recast shows `recast.paste_as_tab` as a second
   one when the user has bound it.
7. **Typing, plain paste and `ctrl+l` no longer create an item.** In an
   empty Recast or Ritual they do nothing but a short toast naming the
   create key. Pasting a whole request or a curl command into empty Recast
   still opens it: that paste is an import the user asked for.
8. **The bar is lens-shell only.** The classic shell keeps its rows.
9. **`ember` is the `accent` token.** No colour is added.
10. **Throughput counts bytes on the client side of the listener**, both
    directions summed, in megabits per second. For intercepted TLS that is
    ciphertext. One counting wrapper sees plain HTTP, CONNECT tunnels,
    HTTP/2 and WebSockets alike.
11. **Resident memory is read from `/proc/self/statm`** on a background
    task, never on the UI thread. On a platform without it the RAM segment
    is not drawn.
12. **The clock shows local time from the UTC offset read once at
    startup**, before any thread starts. If the offset cannot be read the
    clock shows UTC and says so (`14:07 UTC`). A daylight-saving change
    during a session is not followed.
13. **(Replaced on main, see "Rebased onto main".)** **Scanner findings get a store of their own in the engine.**
    `hexe_core::scanner::feed` collects active-scan issues and
    passive-check results in memory, bounded, with one query (source
    filter; severity then newest) and a count. It is session-scoped, like
    the Scanner's issue list today. The findings store and the Findings
    lens are untouched, so the bar's `findings N` and the Findings lens
    count are different numbers. See "Left open".
14. **The findings menu is a new overlay**, not a `Menu`: it needs custom
    rows, a filter switch and a detail view.
15. **(Replaced on main, see "Rebased onto main".)** **Keys.** Every `ctrl+shift+letter` is spent, and the convention for
    rare actions is a Space-menu letter. Opening the findings menu gets a
    palette entry and a free `[leader]` letter. Inside the menu a
    `[findings_menu]` context holds the filter key; `recast.send_to`
    (`ctrl+r`) sends the evidence request. Intercept and Held use their
    existing global keys.
16. **Glyphs.** With `[ui] glyphs = "plain"` the sparklines are not drawn;
    the numbers stay.

## Rebased onto main (0.3.0)

The plan above was written against `09801ff6`, the HEAD the work started
from. Local `main` (`919dfe3a`, version 0.3.0) was found to contain the
scanner's passive checks and Issues list (SC2), a tool descriptor table and
the `ember` accent preset, which is what this request describes. The branch
was replayed onto `main` after Part 1; the pre-rebase tip is kept as
`refs/backup/lens-shell-bench-statsbar-on-09801ff6`. On `main` the
following points replace the ones above.

- **Descriptor (decision 4).** `TabDescriptor` (`tools/descriptor.rs`) is the
  tab descriptor. Its `bench` field is `Option<BenchEntry>` holding the empty
  state's two lines and hints. `BENCH_TOOLS`, the rail rows, the navigation
  menu rows and the shared widget all read it. A tab whose descriptor has a
  `BenchEntry` gets all of it.
- **Ember (decision 9).** `ember` is the default accent preset
  (`theme/accent.rs`). Attention states use the `accent` token, which is
  ember unless the user chose another accent.
- **Findings source (decision 13, replaced).** The scanner already keeps one
  bounded, per-project store for both kinds: `hexe_core::scanner::IssueBook`
  (`scanner/dedup.rs`, written to `<project>/scanner/issues.jsonl`). Active
  issues and passive-check issues go into the same book;
  `IssueKey::is_passive()` tells them apart. No second store is added. The
  findings bar segment counts the book, not the findings store
  (`hexe_core::findings`), whose model (promote an issue to a finding) does
  not change.
- **Findings query (new, in the store).** `IssueBook` gains:
  - a monotonic `seq` per entry, stamped when the key is first recorded (in
    file order on reload), so "newest" has a meaning (the book has no
    timestamps);
  - `counts() -> IssueCounts { total, active, passive, newest_seq }`, kept up
    to date on insert and eviction;
  - `query(&IssueQuery { source: All | Active | Passive, limit })`, sorted by
    severity, highest first, then by `seq`, newest first, returning owned
    summaries: severity, source, title, host and path, `seq`, key.
- **Engine access.** `EngineHandle` gains a sync `scan_issue_counts()` (one
  short lock, no I/O, the pattern of `intercept()`), and an async
  `scan_issue_list(query)` answered by an `EngineNotice`, which sorts off the
  UI thread. Evidence bytes for the detail come from history through the
  path the Scanner's evidence view already uses.
- **Live count.** The bar reads `scan_issue_counts()` on its one-second
  sample, and again when an `EngineNotice::Scan` issue or
  `EngineNotice::PassiveIssue` arrives. While the menu is open, a change in
  `newest_seq` re-asks for the list.
- **Unseen.** The bar remembers the `newest_seq` it showed when the menu was
  last opened. Entries above it are new: `findings N · M new` in the bar
  (accent, bold) and `•` on their rows. Opening the menu clears it. Kept for
  the session only.
- **Keys (decision 15, replaced).** All 26 Space-menu letters are taken
  (`keymap.default.toml`), and every `ctrl+shift+letter` is spent. Following
  the `shell.view_menu` precedent (`alt+v`, provisional), the findings menu
  gets a palette entry and the unused `alt+o`, marked `# provisional` in the
  keymap and listed in `docs/ux/keybindings.md`. In the menu, a new
  `[findings_menu]` context binds `f` to cycle the filter. Up, Down,
  `enter` and `esc` use the existing navigation actions. `recast.send_to`
  (`ctrl+r`, already global) sends the evidence request. Intercept and held
  keep `ctrl+t` and `ctrl+shift+i` / `alt+shift+i`.
- **Empty menu.** `No findings yet`, then `Passive checks read proxied
  traffic in scope and its Referers; for an active scan press
  {insertion.toggle} on a request, then pick a check.` with the live key.
  When `[scanner] passive` is off, the line says so instead.
- **Clock.** `time`'s `local-offset` feature (the crate is already in the
  tree) reads the offset once in `main()` before the tokio runtime is
  built. Failing that, the clock reads `HH:MM UTC`.
- **Memory.** `/proc/self/statm` is read on a background task once a second
  into an atomic. Page size comes from `rustix::param` (adding the `param`
  feature to the existing `rustix` dependency). Not Linux: no RAM segment.
- **Throughput.** A counting wrapper around the accepted stream in
  `proxy::session::serve_client` adds to two `AtomicU64`s on the listener's
  shared state. Both listeners that `ProxyServer::start` serves (the main
  one and the managed browser's) are summed.

## Part 1: Bench

### Rail

```
  Bench
  Recast        0
  Ritual        0
  Scanner       0
```

The active tool's row gets the existing active treatment (`selection`
background, bold, `▸`). Label, position, width and scrolling of the
section do not change. `nothing pinned` goes away: the section is never
empty.

### Descriptor

```rust
pub struct BenchDescriptor {
    pub tool: ToolId,
    /// "Recast is empty"
    pub empty_title: &'static str,
    /// What goes there; `{action.id}` marks are filled with live keys.
    pub empty_what: &'static str,
    /// Up to three actions that create the first item from the empty tool.
    pub hints: &'static [BenchHint],
}
```

`ToolView::bench_count()` reports the item count. `bench_items()` and the
per-item rail code are removed once nothing reads them.

**As built.** The tab descriptor table (`tools/descriptor.rs`) landed
before this part, so there is no separate table: the data above is
`TabDescriptor::bench: Option<BenchEntry>` (title, second line, hints),
filled in the three tools' own `DESCRIPTOR`. `shell::bench::BENCH` is the
tabs that have an entry, in tab order; the rail, the navigation menu and
`shell::bench::render_empty` read the descriptor. The count is
`Marks::bench_count()`. A tool that shows more than its items says so with
`Marks::bench_has_content()`: Scanner keeps its own panes while it has
passive issues or a sweep and no task; its rail number stays the tasks.

### Empty state

One widget, `shell::bench_empty`, centred in the body:

```
                     Recast is empty

      Requests you send here with ^R, or start from scratch.

                    ^N new request
```

- Line 1 bold `text`; line 2 `text_muted`; hints as `key` plus verb in the
  status-line hint style, separated by ` · `.
- Each hint is a `HitTarget::Button` for its action, so a click runs what
  the key runs.
- A hint whose action has no binding in the tool's key chain is not drawn.
- Copy:

| Tool | Line 1 | Line 2 | Hints |
|---|---|---|---|
| Recast | Recast is empty | Requests you send here with `{recast.send_to}`, or start from scratch. | `recast.tab_new`, `recast.paste_as_tab` |
| Ritual | Ritual is empty | Attacks built from a request you send here with `{ritual.send_to}`. | `ritual.tab_new` |
| Scanner | Scanner is empty | Scans you start from a request: `{insertion.toggle}`, then pick a check. | an in-tool create action if one exists, else none |

### Implicit creation removed

`ensure_tab()` and the Ritual equivalents stop being reached from typing,
plain paste and edit-target. The tutorial's `TourWhen::Bench` trigger
(`bench().len() >= 2`) is restated as "two or more items across the Bench
tools" so it fires when it did before.

## Part 2: stats bar

### Layout

A new row 0 across the full width, on `surface`. The rail, the context
line and the body move down one row. Context-line anchors and the code
that tests `row == 0` move with them.

200 columns:

```
 intercept off │ held 0 │ 0.0 Mb/s ▁▁▁▁▂▃▅▃▂▁▁▁▁▁▁▁▁▁▁▁ │ ram 182 MB ▂▂▂▂▂▂▂▃▃▃▃▃▃▃▃▃▃▃▃▃ │ findings 4 │ ◆ acme-shop │ 14:07
 ◆ acme-shop     │ all · / filter…                                                        20 flows │ #11 POST /api/v1/cart
▸ Traffic     20 │    # Method Path                                                                │─ Request ──────────────
```

120 columns (RAM sparkline dropped):

```
 intercept on │ held 3 │ 1.2 Mb/s ▁▁▂▃▅▇▅▃▂▁▁▁▁▁▁▁▁▁▁▁ │ ram 182 MB │ findings 4 · 2 new │ ◆ acme-shop │ 14:07
```

80 columns (both sparklines and the clock dropped):

```
 intercept on │ held 3 │ 1.2 Mb/s │ ram 182 MB │ findings 4 │ ◆ acme-shop
```

60 columns, the floor (RAM and the project name dropped too):

```
 intercept on │ held 3 │ 1.2 Mb/s │ findings 4 · 2 new
```

Below 60x16 the existing too-small screen is drawn, unchanged.

### Segments

| Segment | Text | Attention style | Click | Key |
|---|---|---|---|---|
| Intercept | `intercept on` / `intercept off` | on: `accent` bold; off: `text_muted` | toggles | `proxy.intercept_toggle` |
| Held | `held N` | N > 0: `accent` bold | opens the queue | `proxy.show_intercept` |
| Traffic | `N.N Mb/s` + sparkline | none | none | none |
| RAM | `ram N MB` + sparkline | none | none | none |
| Findings | `findings N`, `findings N · M new` while unseen | unseen: `accent` bold | opens the menu | new action, Space-menu letter |
| Project | `◆ name` | none | none | none |
| Clock | `HH:MM` | none | none | none |

Every attention state changes the words as well as the colour, so it
survives `[ui] color = "none"`.

Fitting is computed from the real segment widths, not from fixed
breakpoints: while the row does not fit, drop the next of RAM sparkline,
traffic sparkline, clock, RAM, project name. Intercept, held, the traffic
number and findings are never dropped; 60 columns holds them.

A sparkline is 20 cells over a 60-sample ring: each cell is the mean of
three samples, scaled to the ring's maximum, drawn with `▁▂▃▄▅▆▇█` in
`text_muted`.

### Sampling and redraw

- `StatsBar` in `AppState` holds two fixed 60-slot rings, the last byte
  total, and a `due: Option<Instant>` that joins `next_deadline()`.
- Once a second `tick()` reads three atomics (bytes up, bytes down,
  resident bytes) and the wall clock, pushes one sample per ring and
  re-arms.
- It sets `dirty` only when the bar's drawn content changed. An idle app
  whose numbers and minute did not change does not redraw.
- Rendering reads the rings and nothing else. It does no I/O and takes no
  lock.
- The resident-memory atomic is written by a 1 s background task. The byte
  counters are written by the proxy's counting wrapper.

### Engine additions

- `hexe_core::proxy`: `ProxyCounters { up, down: AtomicU64 }` on the
  listener's shared state; a counting `AsyncRead`/`AsyncWrite` wrapper
  around the accepted stream in `serve_client`; a sync accessor through
  `EngineHandle`.
- `hexe_core::sys::resident_bytes() -> Option<u64>`.
- Findings: the query and counts on `hexe_core::scanner::IssueBook`, and
  the two `EngineHandle` calls, described in "Rebased onto main". (On
  `09801ff6` this was a separate `scanner::feed`; main's issue book made
  that unnecessary.)

### Findings menu

Anchored under the `findings N` segment, clamped to the screen, never
covering the status line. Width `min(96, screen - 2)`; height up to 16
rows.

```
 intercept on │ held 3 │ 1.2 Mb/s │ ram 182 MB │ findings 4 · 2 new │ ◆ acme-shop
┌ Findings ──────────────────────────────── all  active  passive ┐
│▸HIGH  active   Reflected XSS in q           shop.test/search    │
│ HIGH  passive  Session cookie without Secure shop.test          │
│ MED   active   SQL error on id              shop.test/item      │
│ INFO  passive  Server version disclosed     shop.test           │
│                                                                │
└ enter open · f filter · ^R to Recast · esc close ──────────────┘
```

- Rows: severity badge (existing severity styles), source, title, host or
  endpoint. Title truncates first; severity and source never do.
- Sort: severity, then newest. Filter: all, active, passive; the switch in
  the top edge is clickable and the filter key cycles it.
- `enter` or a click on a row opens the detail in the same panel:
  description, evidence request, evidence response, insertion point when
  there is one. `esc` returns to the list; `esc` again closes. A click
  outside closes.
- `recast.send_to` in the list or the detail sends the selected finding's
  evidence request to Recast as a new item and closes the menu. It does
  not cast it.
- The count updates as the scanner reports. Findings that arrived since
  the menu was last opened are "new": counted in the bar and marked `•`
  in the list until the menu is opened.
- Empty: `No findings yet` and one line naming how to start a scan with
  the live keys.

## Clutter audit

- Border nesting: 0 in the bar. The findings menu has one border, as
  every overlay does.
- Chrome rows at 80x24 in the lens shell go from 3 to 4 with the peek
  closed. The bar costs one of 24 rows, and one of 16 at the floor.
- Signals per state after this change, with the rail shown (150 columns
  and up):
  - intercept state: 3 places (bar, rail foot, status line);
  - held count: 4 places (bar, rail Held count, rail foot, status line);
  - project name: 2 places (bar, rail row 0).
- The rail and the status line were out of scope, so the duplicates stay.
  Recommended follow-up: under the lens shell drop the intercept state
  and `N pending` from the status line and the proxy block's intercept
  line from the rail foot, leaving the bar as the one place.
- No marker appears on every row. `•` marks only new findings.

## Floor

- 80x24: sparklines and clock are gone; every number and the project name
  remain. The body loses one row.
- 60 columns: intercept, held, traffic number, findings. The findings menu
  is 58 cells wide; its host column drops before the title.
- 60x16: 15 rows remain under the bar. The menu's height is capped at the
  rows between the bar and the status line.
- Under 60x16: the existing too-small screen.

## Tests

- A fresh project gives exactly one rail row per Bench tool, each with
  count 0, in order.
- Moving across the rows and opening each tool creates no item.
- The empty state shows for each tool; its hint is a hit target for the
  create action; the first create replaces it.
- Typing, plain paste and edit-target in an empty tool create nothing; a
  pasted request still opens in Recast.
- Saved Recast tabs still load and replace the empty state.
- Ring buffer: fixed size, wraps, oldest overwritten; throughput from
  byte deltas; one sample per timer firing; no redraw when nothing
  drawn changed.
- Segment dropping at each width, in the stated order.
- Feed: count, source filter, order, bound.
- Findings menu: opens and closes by key and by mouse; filter by key and
  by click; detail and back; send to Recast creates one item; unseen
  cleared on open.
- Snapshots of the bar at 60, 80, 120 and 200 columns, the menu open, and
  each empty state.

## Frame time

`shell/capture_tests.rs` (ignored by default) renders the lens shell
headlessly and reports the median time of one `ui::render` call per view
and size. It was first run on `09801ff6`; after the move to `main` the "before"
numbers were taken again on `main` plus the plan commit (`f065c5c2`), and
those are the baseline. It runs again at the end; both sets go in the
final report.

## Left open

- Two numbers are called findings: the bar counts the scanner's issue book
  (active and passive), the Findings lens counts the findings store.
  Promoting an issue to a finding does not change the bar. A later change
  could rename one of the two.
- When Scanner holds nothing at all, the shared Bench empty state replaces
  Scanner's own empty list, including its note that passive checks read
  nothing while the scope is empty. The findings menu's empty state
  carries that note instead; a later change could add a scope line to the
  Scanner's empty state.
