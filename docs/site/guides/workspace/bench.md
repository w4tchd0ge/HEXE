---
title: Get back to work in progress
description: The bench lists Recast, Ritual and the Scanner with how many items each holds, so you can jump back to them.
sidebar:
  order: 46
---

You will use the bench, the lens shell's list of the tools that hold your work in progress, to jump back to Recast, Ritual or the Scanner in one or two keys.

![The lens shell at 160 columns with the rail's Bench block listing Recast 2, Ritual 1 and Scanner 0. Request 11, POST /api/v1/cart, is selected in Traffic.](../../assets/shots/ui-bench.svg)

## Before you start

- Something to come back to helps: send a request to Recast (<kbd>Ctrl</kbd>+<kbd>R</kbd> on a Traffic row) or to Ritual (<kbd>Ctrl</kbd>+<kbd>I</kbd> or <kbd>Alt</kbd>+<kbd>I</kbd>).

## Steps

1. Look at the bench. It is not a pane: it is a block on the rail (terminals 100 columns wide or more; `← Places` where the view has its own page there) and a block in the navigation menu. It always has the same three rows, Recast, Ritual and Scanner, each with how many items it holds: Recast tabs, Ritual attacks and Scanner tasks. The tool you are in is highlighted.
2. Press <kbd>Ctrl</kbd>+<kbd>G</kbd>. The navigation menu shows the Bench block with numbers.

   ![The navigation menu with the Bench block listing 1 Recast 2, 2 Ritual 1 and 3 Scanner 0.](../../assets/shots/ui-bench-menu.svg)

   *The Bench block of the navigation menu, numbered 1 to 3.*

3. Press the number, <kbd>1</kbd> to <kbd>3</kbd>. HEXE opens that tool where you left it (the Scanner row opens Jobs › `scans`) and creates nothing. <kbd>4</kbd> to <kbd>9</kbd> show `No bench item N`. From the palette the same actions are `Go to bench item 1` to `Go to bench item 9`.
4. On the rail, click a row to open the tool.
5. A tool with no items shows what goes there and how to start, for example `Recast is empty` with the key that sends a request to it.
6. To get to the bench from anywhere, press <kbd>Space</kbd> then <kbd>b</kbd> (`Show the bench` in the palette). It focuses the rail when the rail is shown, otherwise it opens the navigation menu.

## Result

You are back in the tool you picked, with its tabs and state as you left them. Inside the tool, its own tab strip moves between its items.

## Next

- [Send and edit requests in Recast](/docs/guides/requests/recast)
- [Run an attack with Ritual](/docs/guides/requests/ritual)
- [Move between lenses and tools](/docs/guides/workspace/navigation)

<!-- covers: bench.*, rail.bench -->
