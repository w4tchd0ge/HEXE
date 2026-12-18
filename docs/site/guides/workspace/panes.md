---
title: Resize panes
description: Make one pane bigger, turn a split, or reset it, by keyboard or by dragging the divider.
sidebar:
  order: 54
---

You will resize the panes of a tool: grow the one you work in, move a split step by step in Resize panes mode, turn a split between side by side and stacked, and reset it.

![Recast after resizing: the request pane on the left takes about a third of the width, the response pane on the right about two thirds.](../../assets/shots/ui-resize-3.svg)

## Before you start

- Open a tool that has a split, for example Recast with a request in it (<kbd>Ctrl</kbd>+<kbd>R</kbd> on a Traffic row, then <kbd>Ctrl</kbd>+<kbd>G</kbd> <kbd>r</kbd>). Not every view can be resized: where no divider is drawn, the resize actions do nothing and show a "no split" reason.

## Steps

1. Press <kbd>F8</kbd> then <kbd>r</kbd> (Mode menu › Resize panes). The divider between the panes turns bold and the status bar reads `Resize panes · 50/50 %`.

   ![Recast in Resize panes mode: the divider between request and response is drawn bold, and the status bar reads Resize panes, 50/50 %, with the hints arrows move, o turn, 0 reset, Esc done.](../../assets/shots/ui-resize-1.svg)

   *Step 1: Resize panes mode, the split at 50/50.*

2. Move the split with the arrow keys (or <kbd>h</kbd> <kbd>j</kbd> <kbd>k</kbd> <kbd>l</kbd>): 2 cells per press. Hold <kbd>Shift</kbd> to move 8 cells. Here <kbd>Shift</kbd>+<kbd>Left</kbd> twice gives the response more room.

   ![Recast in Resize panes mode after moving the split left: the request pane is narrower, the response pane wider, and the status bar reads 35/65 %.](../../assets/shots/ui-resize-2.svg)

   *Step 2: the split moved left, now 35/65.*

3. If the view has more than one split, press <kbd>Tab</kbd> / <kbd>Shift</kbd>+<kbd>Tab</kbd> to pick the next or previous one.
4. Press <kbd>o</kbd> to turn the active split (side by side becomes stacked and back), or <kbd>0</kbd> to reset it.
5. Press <kbd>Esc</kbd> to leave the mode. The layout is saved.

<video src="/docs/clips/resize-panes.webm" aria-label="Recast: Resize panes mode is opened from the command palette, the split between request and response moves left and right, turns from side by side to stacked with o, is reset with 0, and the mode is left with Esc." autoplay loop muted playsinline></video>

6. Outside the mode, use these keys on the focused pane at any time, in any multi-pane tool, editors included:

   | Key | Action |
   |---|---|
   | <kbd>Shift</kbd>+<kbd>F11</kbd> | Grow the focused pane |
   | <kbd>Ctrl</kbd>+<kbd>F11</kbd> | Shrink the focused pane |
   | <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>F11</kbd> | Toggle split orientation |
   | <kbd>Tab</kbd> / <kbd>Shift</kbd>+<kbd>Tab</kbd> | Focus the next / previous pane (or click a pane) |

7. With the mouse, drag the divider: the `│` between panes or a header rule ([mouse](/docs/guides/workspace/mouse)).

## Result

The panes keep the sizes you gave them, also after a restart. HEXE writes them to `config.toml` (`[layout.<tool>]` with `orientation` and `ratio`, and for some views `[layout.<tool>.<view>]` with a layout tree). Layouts are global, not per project. A stale or broken `[layout.*]` entry is ignored.

:::caution[Experimental]
This is not finished. What works today: resizing, turning and resetting splits, saved per tool. Saving the layout of each view separately is built but not final. Moving, swapping or re-docking panes is not available.
:::

On a narrow terminal some tools put several panes in one slot (a deck) with clickable titles, for example Settings below 80 columns: click a title to show that pane.

## Next

- [Use the mouse](/docs/guides/workspace/mouse)
- [Edit a request](/docs/guides/workspace/editor)
- [The lens shell and terminal width](/docs/guides/workspace/shells)

<!-- covers: layout.*, shell.list_ratio -->
