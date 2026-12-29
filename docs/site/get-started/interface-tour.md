---
title: A tour of the interface
description: How the HEXE screen is divided, and the menus that get you anywhere.
sidebar:
  order: 30
---

You will learn how the HEXE screen is divided and which menu takes you where: the lenses, the context line at the top, the status bar at the bottom, the navigation menu, the Space menu, the command palette and the help overlay. Every picture comes from the example project (`hexe --example`), so you can follow along.

![HEXE in a 160-column terminal: the rail on the left with the project, the lenses and their counts, the bench, the Apprentice and the proxy; the Traffic list in the middle with row 7 selected; the request and response of row 7 on the right.](../assets/shots/start-tour-rail.svg)

## Lenses and how the screen is divided

A **lens** is a way of looking at your work: **Traffic** (recorded requests), **Held** (requests stopped by intercept), **Map** (hosts, services and paths), **Findings** (what you wrote down), **Signals** (Oracle and Canary hits), **Jobs** (external tools and scans) and **Apprentice** (the assistant). The screen around them is the **lens shell**, HEXE's default.

The lens shell adapts to the width of your terminal:

- **Under 100 columns**: one column. The list fills the screen; <kbd>Enter</kbd> opens the selected exchange and <kbd>Esc</kbd> comes back.
- **From 100 columns**: the **left panel** (the rail) stands beside the view. Its first row is the view's name (`Traffic ▾`); click it to go anywhere. Under it is the view's own page (Traffic's filters, Recast's tabs) or, after `← Places`, the project (`◆ example`), every lens with a live count, the **bench** (work in progress, such as Recast tabs and scans), the Apprentice's state and the proxy's address and intercept state. Click a row to go there. Drag the panel's edge to resize it; the `‹` in its middle collapses it.
- **From 150 columns**: the list, the selected exchange and the panel all have room side by side.

![HEXE at 120 columns: the Traffic list on the left, the request and response of row 7, GET /api/v1/users/42, on the right.](../assets/shots/start-tour-two.svg)

*Two columns: list and exchange.*

![HEXE at 90 columns: the Traffic list alone, with extra Type and Time columns.](../assets/shots/start-tour-narrow.svg)

*One column: the list alone.*

Drag the `│` between list and exchange with the mouse to change the list's width; HEXE remembers it. Recast, Ritual, Transmuter, Scry, Settings and Extensions are tools, not lenses: they take the whole screen when you go to them. [Move around HEXE](/docs/guides/workspace/navigation) has the details.

## The stats bar

The lighter band at the very top is the stats bar (three rows on a terminal of 40 rows or more, two from 30 rows, else one underlined row): `intercept off` (click to toggle), `held 0` (click for the held requests), the proxy's throughput with a sparkline, HEXE's memory use (`ram 131 MB`), `findings 4 · 4 new` (click for a findings menu), the project (`◆ example`, with the demo shop's port in the example project) and the clock. On a narrow terminal the sparklines, the clock, the memory and the project name give way, in that order; intercept, held, throughput and findings always stay.

## The context line

The row under the stats bar says what the list shows. From the left: the view's name (`Traffic ▾`, only while the left panel is not shown; click it for the navigation menu), the view (`proxy ▾`: Traffic also has `all` and `sockets`), the filter (`/` starts one, `clear` removes it), quick filters (`2xx 3xx 4xx 5xx static scope`, and `● assets` while images, styles and fonts are hidden; click to toggle) and the row count (`5 of 20`). Over the exchange column, the same row names the exchange: `#16 · proxy · <time> UTC`.

![The context line with the filter users applied: Traffic, proxy, / users, clear, 5 of 20; the list shows rows 7, 8, 9, 15 and 16, all under /api/v1/users.](../assets/shots/start-tour-context.svg)

*The context line with a filter.*

## The status bar

The bottom row has three parts. On the left: where the focus is (the row position `7/20`, or the open menu's name) and a project note such as `Example project · changes are not kept`. In the middle: the proxy state (`Intercept off`). On the right: the keys that work here, read from your keymap (`Enter open · ^G go to · ^Sh-P palette · Space menu`). After an action, the right side answers for a few seconds, for example `✓ Sent to Recast #1 · Ctrl+Shift+R shows it`. Hints are clickable.

![The status bar after Ctrl+R on row 7: 7/20, Intercept off, and the message Sent to Recast #1, Ctrl+Shift+R shows it.](../assets/shots/start-tour-status.svg)

*The status bar answering Ctrl+R.*

## The navigation menu

Press <kbd>Ctrl</kbd>+<kbd>G</kbd> anywhere, even while typing. **Go to** lists the lenses with their counts on the left and the tools on the right (**Tools and pages**). Below are **Learn** (start the tutorial, practice tasks, open or close the example project) and **Bench**. Each name has one bright letter: press it to go there (<kbd>t</kbd> Traffic, <kbd>m</kbd> Map, <kbd>r</kbd> Recast, <kbd>e</kbd> Settings). <kbd>Esc</kbd> closes the menu. See [Move around HEXE](/docs/guides/workspace/navigation).

![The navigation menu titled Go to: Lenses with Traffic 20, Held 0, Map 1, Findings 0, Signals 0, Jobs 0, Apprentice 0; Tools and pages with Recast, Ritual, Transmuter, Scry, HEXE's browser, Settings, Extensions; the Learn block and the Bench block with Recast 0, Ritual 0 and Scanner 0.](../assets/shots/start-tour-nav.svg)

*The navigation menu (Ctrl+G).*

## The Space menu

Press <kbd>Space</kbd> on a list row (<kbd>Alt</kbd>+<kbd>;</kbd> works everywhere) for every verb that fits the selection, in four columns: **Go**, **Act on** the selection (`recast`, `ritual`, `compare with…`, `make a finding` …), **Find** (`filter`, `search bodies`, `palette` …) and **App** (`settings`, `projects…`, `keys`, `quit` …). Rows that do not apply are dimmed with a short reason, such as `on text`. See [Move around HEXE](/docs/guides/workspace/navigation).

![The Space menu on row 7, with the columns Go, Act on #7, Find and App, and recast selected.](../assets/shots/start-tour-space.svg)

*The Space menu on row 7.*

## The command palette

Press <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>P</kbd> (or <kbd>Ctrl</kbd>+<kbd>P</kbd>) and type a few letters of what you want. Every action of HEXE is here, also the ones without a key, each with its keys on the right; a key that works only in another place says so (`Ctrl+Space in Recast`). <kbd>Enter</kbd> runs the selected row. See [The command palette](/docs/guides/workspace/command-palette).

![The command palette with recast typed: rows such as Navigation: Go to Recast with Ctrl+Shift+R, Message: Send to Recast with Ctrl+R and Recast: Cast request with Ctrl+Space in Recast.](../assets/shots/start-tour-palette.svg)

*The command palette, filtered on recast.*

## The help overlay

Press <kbd>?</kbd> (or <kbd>F1</kbd>, where <kbd>?</kbd> would type text) for every key that works where you are, generated from your keymap: first the keys of the focused pane, then the global ones, then every other place. Type to filter it. <kbd>Esc</kbd> closes it.

![The Keyboard shortcuts overlay filtered on recast: Go to Recast with Ctrl+Shift+R or Alt+Shift+R, Send to Recast with Ctrl+R.](../assets/shots/start-tour-help.svg)

*The help overlay, filtered on recast.*

## Next

- [Move around HEXE](/docs/guides/workspace/navigation)
- [The command palette](/docs/guides/workspace/command-palette)
- [Reference: keybindings](/docs/reference/keybindings)

<!-- covers: shell.width_levels, context.chip, context.views, context.filter, context.chips, context.count, status.location, status.proxy, status.hints -->
