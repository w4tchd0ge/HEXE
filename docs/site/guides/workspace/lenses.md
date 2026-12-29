---
title: What each lens shows
description: The seven lenses of the lens shell, their views, and when to use each one.
sidebar:
  order: 42
---

You will learn what each lens shows, how to switch between its views, and which lens to open for a given job.

![The Map lens at 160 columns. The rail marks Map as the active lens; the context line shows the views surface, scope and creds; the middle column is a tree of the host 127.0.0.1, its service 9000 http and the paths seen; the right column shows facts about the host.](../../assets/shots/ui-lens-map.svg)

A lens is a route to one of HEXE's tools and one of its views. Lenses are listed in the same order everywhere (rail, navigation menu, Space menu): Traffic, Held, Map, Findings, Signals, Jobs, then the Apprentice in the rail's bottom block.

## The lenses

| Lens | What it shows | Views | Use it to | Go there |
|---|---|---|---|---|
| Traffic | Recorded traffic | `all` (every tool's rows), `proxy` (the proxy's HTTP history), `sockets` (WebSocket history) | read what went through the proxy, pick a request to work on | <kbd>Ctrl</kbd>+<kbd>G</kbd> <kbd>t</kbd> |
| Held | The intercept queue | none | forward, edit or drop messages held by intercept ([intercept](/docs/guides/proxy/intercept)) | <kbd>Ctrl</kbd>+<kbd>G</kbd> <kbd>h</kbd>, or <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>I</kbd> / <kbd>Alt</kbd>+<kbd>Shift</kbd>+<kbd>I</kbd> |
| Map | Hosts, services and paths | `surface` (tree and card), `scope`, `creds` | see the attack surface and set scope ([Map](/docs/guides/analysis/map)) | <kbd>Ctrl</kbd>+<kbd>G</kbd> <kbd>m</kbd> |
| Findings | Your findings | none | write up and track issues ([Findings](/docs/guides/analysis/findings)) | <kbd>Ctrl</kbd>+<kbd>G</kbd> <kbd>f</kbd>, or <kbd>Alt</kbd>+<kbd>Shift</kbd>+<kbd>F</kbd> |
| Signals | Out-of-band hits | `oracle` (Oracle), `canary` (Canary) | watch for callbacks and reflected markers ([Oracle](/docs/guides/tools/oracle), [Canary](/docs/guides/analysis/canary)) | <kbd>Ctrl</kbd>+<kbd>G</kbd> <kbd>s</kbd> |
| Jobs | Background work | `tools` (external tool jobs), `scans` (Scanner tasks and issues) | follow tool runs and scans ([run tools](/docs/guides/tools/run-tools), [Scanner](/docs/guides/analysis/scanner)) | <kbd>Ctrl</kbd>+<kbd>G</kbd> <kbd>j</kbd> |
| Apprentice | The Apprentice | `inbox`, `thread`, `activity`, `cage`, `memory` | hand work to the assistant and review it ([Apprentice](/docs/guides/tools/apprentice)) | <kbd>Ctrl</kbd>+<kbd>G</kbd> <kbd>a</kbd> |

The same letters work in the Space menu, and every lens has a `Go to …` row in the [command palette](/docs/guides/workspace/command-palette). The Apprentice views have palette actions of their own and no default keys. Tools that are not lenses (Recast, Ritual, Transmuter, Scry, Extensions, Settings) are in the navigation menu's right column; this session's errors and warnings are the Space menu's `messages` row.

## Steps

1. Click the view's name (`Traffic ▾`), first on the left panel, or press <kbd>Ctrl</kbd>+<kbd>G</kbd>: the [navigation menu](/docs/guides/workspace/navigation) goes to every lens and tool. `Open lens menu` in the palette shows the same places as a plain menu. It lists every lens and every tool; pick one with the arrows and <kbd>Enter</kbd>.

   ![The lens menu open under the name Traffic: Go to Traffic is checked, followed by Go to Held, Map, Findings, Signals, Jobs and Apprentice, then Go to Recast, Ritual, Transmuter, Scry, Extensions and Settings.](../../assets/shots/ui-lens-menu.svg)

   *The lens menu, opened from the palette.*

2. Press <kbd>Alt</kbd>+<kbd>V</kbd> to open the shown lens's view menu. You can also use the Space menu's `views…` row, or click a view name on the context line. There is no key that cycles views.

   ![The Traffic view menu: all, proxy (checked, Ctrl+Shift+H) and sockets (Ctrl+Shift+W).](../../assets/shots/ui-view-menu.svg)

   *The view menu of Traffic (Alt+V).*

3. Pick a view with the arrows and <kbd>Enter</kbd>. The context line names the view in use, and Traffic's count shows the rows of that view.

4. To change how a message is drawn, click `brief`, `raw` or `hex` on the right of the Request header, or run `View: brief`, `View: raw` or `View: hex` from the palette. `brief` folds noisy headers into one `+N name · name` line; `raw` shows the bytes as text; `hex` shows them as hex. Which headers `brief` folds is set by `[ui] brief_fold_headers`, or Settings › Display › Brief folds.

5. To leave an exchange you opened full width and return to the lens list, press <kbd>Esc</kbd> or run `Back to the list` from the palette.

## Result

You know which lens holds what, and you can switch lenses and views by key, by menu or by mouse.

## Next

- [Move between lenses and tools](/docs/guides/workspace/navigation)
- [The lens shell and terminal width](/docs/guides/workspace/shells)
- [Traffic](/docs/guides/proxy/traffic)

<!-- covers: lens.traffic, lens.held, lens.map, lens.findings, lens.signals, lens.jobs, lens.apprentice, lens.view_menu, lens.lens_menu, lens.message_views, shell.back -->
