---
title: Move between lenses and tools
description: Reach any lens or tool with the navigation menu, the Space menu, the rail or the context line.
sidebar:
  order: 40
---

You will move around HEXE by keyboard and mouse: open a lens or a tool from the navigation menu, act on a row from the Space menu, and use the rail and the context line on a wide terminal.

![The lens shell at 160 columns. The rail on the left lists the project, the lenses Traffic, Held, Map, Findings, Signals and Jobs with live counts, the Bench block (Recast, Ritual and Scanner, each 0), the Apprentice and the proxy block. Traffic is the active lens, its list in the middle and request 7 shown on the right.](../../assets/shots/ui-rail.svg)

## Before you start

- HEXE is running, for example on the example project (`hexe --example`, see [the example project](/docs/guides/workspace/example-project)).

## Steps

1. Press <kbd>Ctrl</kbd>+<kbd>G</kbd> from anywhere, even while you type in an editor. The navigation menu ` Go to ` opens.

   ![The navigation menu over Traffic: a Lenses column with Traffic selected and a count per lens, a Tools and pages column with Recast, Ritual, Transmuter, Scry, Settings and Extensions, a Bench block with Recast, Ritual and Scanner, and a Learn block.](../../assets/shots/ui-nav-menu.svg)

   *The navigation menu: lenses on the left, tools and pages on the right.*

2. Press the letter drawn highlighted in a row name to go there at once. The default letters are:

   | Column | Rows and letters |
   |---|---|
   | Lenses | Traffic <kbd>t</kbd>, Held <kbd>h</kbd>, Map <kbd>m</kbd>, Findings <kbd>f</kbd>, Signals <kbd>s</kbd>, Jobs <kbd>j</kbd>, Apprentice <kbd>a</kbd> |
   | Tools and pages | Recast <kbd>r</kbd>, Ritual <kbd>i</kbd>, Transmuter <kbd>u</kbd>, Scry <kbd>c</kbd>, HEXE's browser <kbd>v</kbd> (drawn as a key cell before the name), Settings <kbd>e</kbd>, Extensions <kbd>x</kbd> |
   | Bench | Recast <kbd>1</kbd>, Ritual <kbd>2</kbd>, Scanner <kbd>3</kbd> (see [the bench](/docs/guides/workspace/bench)) |
   | Learn | Start or Continue the tutorial <kbd>k</kbd>, Practice tasks <kbd>b</kbd>, Open example project <kbd>w</kbd>, Close example project <kbd>y</kbd> |
   | Plugins | up to four plugin tabs after Extensions, without letters (hidden on very short screens) |

   The Learn rows show their key in a cell before the name. Every count next to a lens is live: Traffic rows of the view in use, Held messages waiting, Map hosts, Findings, unseen Signals hits, running Jobs and Apprentice items that need you (`–` while unknown). You can also move with <kbd>Up</kbd>, <kbd>Down</kbd>, <kbd>Home</kbd>, <kbd>End</kbd>, <kbd>Tab</kbd> and <kbd>Shift</kbd>+<kbd>Tab</kbd>, jump columns with <kbd>Left</kbd> and <kbd>Right</kbd>, run a row with <kbd>Enter</kbd> and close with <kbd>Esc</kbd>. A disabled row shows a short reason; its letter or <kbd>Enter</kbd> shows the full reason. Rebind a letter in the `[go_menu]` table of your keymap and the highlight moves with it ([keymap](/docs/guides/workspace/keymap)).

3. In a list, select a row and press <kbd>Space</kbd>. The Space menu opens with four columns: Go, Act on the selection, Find and App. Where <kbd>Space</kbd> already does something (a text field, Scope, Mark rows), press <kbd>Alt</kbd>+<kbd>;</kbd> instead: it opens the Space menu from every context. <kbd>Esc</kbd> or <kbd>Space</kbd> closes it.

   ![The Space menu across the bottom of the screen, request 7 selected. Go lists the lenses with counts and views…; Act on #7 lists recast, ritual, pick scan points…, cast check, compare with…, transmute…, pipe…, copy as… and make a finding; Find lists filter, search bodies, pivot, go to id… and palette; App lists modes…, bench, event log, extensions, settings, variables…, hooks…, projects…, keys and quit.](../../assets/shots/ui-space-menu.svg)

   *The Space menu on request #7.*

   | Group | Rows (default letters) |
   |---|---|
   | Go | the lenses with the navigation menu's letters (<kbd>t</kbd> <kbd>h</kbd> <kbd>m</kbd> <kbd>f</kbd> <kbd>s</kbd> <kbd>j</kbd> <kbd>a</kbd>), and `views…` |
   | Act on the selection | `recast` <kbd>r</kbd>, `ritual` <kbd>i</kbd>, `pick scan points…` <kbd>c</kbd>, `cast a check…` <kbd>z</kbd>, `compare with…` <kbd>d</kbd>, `transmute…` <kbd>x</kbd>, `pipe to shell…` <kbd>v</kbd>, `copy as…` <kbd>y</kbd>, `make a finding` <kbd>k</kbd> |
   | Act on a Map row | `include in scope` <kbd>n</kbd>, `exclude from scope` <kbd>u</kbd>, `run action` <kbd>o</kbd>, `show in Traffic` <kbd>w</kbd> |
   | Find | `filter` <kbd>/</kbd>, `search bodies` <kbd>;</kbd>, `pivot` <kbd>.</kbd>, `go to id…` <kbd>g</kbd>, `jump to…`, `palette` <kbd>p</kbd> |
   | App | `modes…`, `bench` <kbd>b</kbd>, `event log` <kbd>l</kbd>, `extensions` <kbd>e</kbd>, `settings` <kbd>,</kbd>, `variables…`, `hooks…`, `projects…`, `keys` <kbd>?</kbd>, `quit` <kbd>q</kbd> |

   The Act column is titled after what is selected (`Act on #7`, `Act on 3 marked`, or `Act · nothing selected`). Each Act row is the same command as in the selection's context menu and is disabled with the same reason. Rows without a letter (`views…`, `jump to…`, `modes…`, `variables…`, `hooks…`, `projects…`) run with the arrows and <kbd>Enter</kbd> or a click. `projects…` opens Open project…, New project…, Save project as… and Recent projects… ([projects](/docs/guides/workspace/projects)). Under the App column the shown tool can add rows of its own under its name. On a narrow terminal long names are shortened (`cast a check…` becomes `cast check`).

4. To jump to a request by number, press <kbd>Space</kbd> then <kbd>g</kbd> in Traffic, type the id (`11` or `#11`) and press <kbd>Enter</kbd>. `go to id…` and `search bodies` work in Traffic only; elsewhere they are disabled with the reason `in Traffic`.

   ![The Go to id prompt at the bottom of Traffic with 11 typed after the hash sign; the status line reads Enter go, Esc cancel.](../../assets/shots/ui-go-to-id.svg)

   *Space, g: type the request id and press Enter.*

   To go anywhere on screen without the arrows, press <kbd>Alt</kbd>+<kbd>J</kbd>, or run `jump to…` from the Space menu. Every pane, tab, field, button and row gets a label of one or two letters. Type it to go there. A button is only marked: <kbd>Enter</kbd> presses it. <kbd>Esc</kbd> takes the labels away. On macOS the key needs "Use Option as Meta key" in the terminal; in vim mode use the Space menu.

5. Press <kbd>F8</kbd> for the mode menu ` Mode `: Insertion points <kbd>i</kbd>, Mark rows <kbd>m</kbd>, Resize panes <kbd>r</kbd>, Intercept <kbd>t</kbd>. <kbd>Esc</kbd> leaves any mode. The Space menu's `modes…` row opens the same menu.

   ![The Mode menu: Insertion points with F9, Mark rows, Resize panes, and Intercept with Ctrl+T and its state off; the footer reads Esc leaves any mode.](../../assets/shots/ui-mode-menu.svg)

   *The mode menu (F8).*

   In Mark rows mode you mark several list rows and act on all of them (at most 500): <kbd>Space</kbd> marks the row and moves down, <kbd>a</kbd> marks every row shown, <kbd>c</kbd> clears the marks, <kbd>Enter</kbd> or <kbd>.</kbd> opens `Act on N marked`, <kbd>Esc</kbd> leaves and drops the marks. In a list without marks the row is disabled with `this list has no marks`. Resize panes is described in [Resize panes](/docs/guides/workspace/panes).

6. Make the terminal 100 columns wide or more. The left panel (the rail) appears, as wide in every view. Its first row is the name of the view you are in (`Traffic ▾`); click it for the navigation menu. Under it a view may show its own page (Traffic's filters, Recast's tabs); `← Places` there brings the places:

   - the project row `◆ name` at the top; click it to open Open project…;
   - one row per lens with its live count, the active one marked `▸`; click a row to open it;
   - the Bench block (see [the bench](/docs/guides/workspace/bench));
   - the Apprentice block at the bottom: how many handoffs need you, a state dot, the tier (`T1`, `T2`) and `local` or `remote`; a click opens the Apprentice lens;
   - the Proxy block: the listener address and `Intercept off` or `Intercept on · N`; a click goes to Held and never switches intercept.

   To drive the rail by keyboard, press <kbd>Tab</kbd> until it has focus (focus order is rail, list, exchange) or run `Focus the left panel` from the [command palette](/docs/guides/workspace/command-palette). With the rail focused, the arrows move the active row and open its lens at once, and <kbd>Space</kbd> opens the Space menu. On a short terminal the rail drops spacer rows, bench rows, the Apprentice state row and the proxy label first; lens rows never drop. Below 100 columns there is no panel: the view's name stands first on the context line and opens the same menu.

   Drag the panel's right edge to change its width (22 to 60 columns, at most a third of the terminal), or run `Widen the left panel` / `Narrow the left panel` from the palette. Click the `‹` button in the middle of the edge to collapse the panel; the `›` that stays at the left of the screen brings it back as wide as it was. HEXE remembers the width and whether the panel is collapsed.

7. Look at the context line, the row under the stats bar. From left to right it holds the view's name (`Traffic ▾`; on the left panel instead while that is shown), the view switcher (`proxy ▾`), the filter slot (`/ filter…`), the quick-filter chips `2xx 3xx 4xx 5xx static scope` on Traffic (and `● assets` while images, styles and fonts are hidden), and the row count (`19 of 20 flows`, shorter on a narrow line) at the right. Click the name for the navigation menu, a view name to show that view, the filter slot (or press <kbd>/</kbd>) to filter, and a chip to filter by it. In Recast the context line shows Recast's tab strip, the target URL and the attempts strip instead. When the terminal narrows, whole elements give way in a fixed order; the name and the count stay to the end.

8. To step through tools in order, press <kbd>Ctrl</kbd>+<kbd>.</kbd> (next) or <kbd>Ctrl</kbd>+<kbd>,</kbd> (previous). They need a terminal with the kitty keyboard protocol; <kbd>Alt</kbd>+<kbd>.</kbd> / <kbd>Alt</kbd>+<kbd>,</kbd> and <kbd>Ctrl</kbd>+<kbd>PageDown</kbd> / <kbd>Ctrl</kbd>+<kbd>PageUp</kbd> work everywhere. They also work in the lens shell, where they switch the tool behind the lens.

## Result

You can reach every lens and tool in two keys (<kbd>Ctrl</kbd>+<kbd>G</kbd> and a letter), act on the selected row from the Space menu, and on a wide terminal see and click every lens on the rail. Every rail row, chip and menu row runs an action that the command palette also lists, so nothing depends on the mouse or on one menu.

## Next

- [What each lens shows](/docs/guides/workspace/lenses)
- [Find and run any action](/docs/guides/workspace/command-palette)
- [The bench](/docs/guides/workspace/bench)

<!-- covers: nav_menu.*, space.*, rail.show, rail.focus, rail.project, rail.lenses, rail.apprentice, rail.proxy, rail.toggle, context.*, lens.counts, tabbar.next_prev -->
