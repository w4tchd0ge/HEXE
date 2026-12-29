---
title: The lens shell and terminal width
description: How HEXE lays out its screen, and how the layout follows the width of your terminal.
sidebar:
  order: 44
---

You will learn how HEXE's screen is laid out (the lens shell) and how that layout changes with the width of your terminal.

A shell is the screen chrome around the tools: the stats bar and the context line at the top, frameless panes, and the status line at the bottom. HEXE has one shell, the lens shell. There is no tool tab bar and no sub-tab strip: you move between lenses and tools with the [navigation menu, the Space menu and the palette](/docs/guides/workspace/navigation).

| Part | What it is |
|---|---|
| Panes | Frameless: one header rule per pane (`─`, `━` when focused), panes side by side split by a single `│` |
| Top band | The stats bar: intercept, held, throughput, memory, findings, project, clock. One to three rows, by the terminal's height |
| The row below it | The [context line](/docs/guides/workspace/navigation): lens chip, views, filter, chips, count |
| Bottom row | The status line: the pane's quick actions, the listener, intercept state and counts |
| Getting around | Lenses, the rail, the [bench](/docs/guides/workspace/bench), the navigation menu, the Space menu, the palette |

## Steps

1. Make the terminal narrower or wider. The layout changes by itself:

   | Terminal width | Layout |
   |---|---|
   | under 100 columns | one column: the list alone, an exchange opens full width |
   | 100 columns and more | left panel (rail) `│` list `│` exchange, or the view's own panes |

   ![Traffic in the lens shell at 80 columns: one column with the list of 20 requests, wider columns for Type and Time, and no exchange pane.](../../assets/shots/ui-width-80.svg)

   *At 80 columns the lens shell shows one column.*

   Above the exchange column a header names what is shown: the request id, where it came from and the time of day (`#7 · proxy · 07:00:58 UTC`), with its comment at the right. While the left panel is not shown, the view's name comes first on that row.

   HEXE remembers the widths you set by dragging a `│`: the left panel's edge and the one between list and exchange (see [Resize panes](/docs/guides/workspace/panes)). Below 60×16 HEXE shows a "terminal too small" notice until you make it larger.

2. Choose the glyphs the lens shell uses for size bars, the minimap and dashed rules: Settings › Display › Glyphs, or `[ui] glyphs = "auto"`, `"unicode"` or `"plain"` (ASCII).

3. If the screen ever looks garbled, run `Redraw the screen` from the [command palette](/docs/guides/workspace/command-palette) (it also has a key on terminals with the kitty keyboard protocol; the [key bindings reference](/docs/reference/keybindings) lists it).

## Result

HEXE draws the lens shell at every size and re-lays it out as you resize, keeping the selected row and the focused pane.

An older `config.toml` may still say `[ui] shell = "classic"`. HEXE reads it, draws the lens shell anyway and says `classic shell removed · using lens` once at start; you can delete the line.

## Next

- [Move between lenses and tools](/docs/guides/workspace/navigation)
- [Change settings](/docs/guides/workspace/settings)
- [Resize panes](/docs/guides/workspace/panes)

<!-- covers: shell.lens, shell.width_levels, shell.glyphs, shell.redraw, shell.exchange_line, shell.classic_removed -->
