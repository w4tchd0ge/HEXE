---
title: Use the mouse
description: What a click, a double click, the wheel, a right click and a drag do in HEXE.
sidebar:
  order: 52
---

You will use the mouse in HEXE: click to focus and select, double click to pick a token, scroll, drag to select text or resize panes, and right click for a context menu.

![A context menu open over request 7 in Traffic, titled request #7: a Related section (requests to 127.0.0.1) and an Enrich section, Peek, then Send to Recast with Ctrl+R, Send to Ritual with Ctrl+I, Send to Transmuter, Send to Scry (request) and Send to Scry (response), Create finding from this, Add as evidence to…, the copy rows Copy URL, Copy as curl command and Copy as HTTP request, Highlight, Comment…, Delete… and Columns and sort….](../../assets/shots/ui-context-menu.svg)

HEXE always captures the mouse. Everything you can click also has a key and a [command palette](/docs/guides/workspace/command-palette) action, so the mouse is never the only way.

## What each action does

| You do | What happens |
|---|---|
| Click | Focuses a pane, selects a list row, presses a button, tab, chip or menu row |
| Double click | In an editor, selects the token under the pointer (a cookie value, a parameter name or value, a header value); on a list row, opens it |
| Triple click | In an editor, selects the whole line |
| Wheel | Scrolls the pane under the pointer |
| Drag with the left button | Selects text in editors and response panes, scrolling when you hold the pointer outside the view; on a pane divider, resizes the panes |
| Right click | Opens the context menu for what is under the pointer |
| Middle click on a Recast tab label | Closes that tab; double click on the label renames it |
| Hover | Highlights buttons, tabs, labels, list rows, palette and menu rows; it never selects, except inside a context menu |

Buttons that destroy something, and dialog buttons, fire when you release the button inside them: if you pressed by mistake, drag off the button before releasing and nothing happens.

To select text with your terminal's own selection instead (to copy it outside HEXE), hold <kbd>Shift</kbd> while you drag. Mouse capture cannot be turned off.

## Steps

1. Right click the thing you want to act on, for example a Traffic row. Without a mouse, press <kbd>Shift</kbd>+<kbd>F10</kbd>, the <kbd>Menu</kbd> key or <kbd>Alt</kbd>+<kbd>M</kbd>: the menu opens for what has the caret or selection.
2. Pick a row:
   - with the mouse: hover highlights a row; press and release on the same row to run it; press outside to close, or right press outside to open a new menu there;
   - with the keyboard: <kbd>Up</kbd> / <kbd>Down</kbd> (or <kbd>Tab</kbd> / <kbd>Shift</kbd>+<kbd>Tab</kbd>) move over enabled rows, <kbd>Home</kbd> / <kbd>End</kbd> and <kbd>PageUp</kbd> / <kbd>PageDown</kbd> jump, <kbd>Enter</kbd> runs, <kbd>Esc</kbd> closes. A letter jumps to the next row starting with it, and runs it when it is the only one.
3. Open a submenu (rows ending in `▸`, such as Highlight or Selection) with <kbd>Right</kbd>, close it with <kbd>Left</kbd>. There is one submenu level.
4. Read the right side of each row. It shows the row's key (`Ctrl+R`), or for a disabled row the reason (`read-only`, `nothing selected`). Running a disabled row shows the reason. `▸` marks the highlighted row and `✓` a toggle that is on.
5. For the shortest route to what you can do next with a list row, press <kbd>.</kbd> on it (or <kbd>Space</kbd> then <kbd>.</kbd>). The pivot popup lists every sensible next action for that row: the context menu's first section, related requests and facts first.

   ![The pivot popup for request 7: Related, requests to 127.0.0.1 (20), Enrich, then Peek, the send rows, the copy rows, Highlight, Comment…, Delete… and Columns and sort….](../../assets/shots/ui-pivot.svg)

   *The pivot popup (`.`) on request #7.*

6. Drag the `│` between the Traffic list and the exchange to the right to give the list more room. HEXE remembers the width.

   ![Traffic after dragging the separator to the right: the list is wider and shows the Type and Time columns, the exchange on the right is narrower.](../../assets/shots/ui-drag-split.svg)

   *The list widened by dragging its separator.*

## Settings

| Setting | Default | What it does |
|---|---|---|
| `[mouse] double_click_ms` | `400` | Time between two clicks that makes a double click (50 to 2000); Settings › Mouse |
| `[mouse] scroll_lines` | `3` | Lines per wheel notch (1 to 100); Settings › Mouse |
| `[mouse] hover` | `true` | Hover highlight; `false` asks the terminal for no pointer-motion reports at all. Settings › Mouse › Hover highlight |

## Next

- [Resize panes](/docs/guides/workspace/panes)
- [Copy and paste](/docs/guides/workspace/clipboard)
- [Change settings](/docs/guides/workspace/settings)

<!-- covers: mouse.*, menu.* -->
