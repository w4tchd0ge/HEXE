---
title: Compare two messages in Scry
description: Send two requests or responses to Scry and step through their differences.
sidebar:
  order: 120
---

You will send two responses to Scry, HEXE's compare tool, compare them word by word, and step through what differs.

![Scry with two responses: item #1, 418 B, 200 OK from Proxy #7, and item #2, 339 B, 403 Forbidden from Proxy #8. The bar reads "Compare: Words Bytes ◂ 2/7 ▸ Modified", and the two diff panes below show the responses side by side, the status lines, Content-Length headers and JSON bodies differing.](../../assets/shots/req-scry.svg)

## Before you start

- Two messages to compare. The steps use two responses of the example project: row 7 (`GET /api/v1/users/42`, 200) and row 8 (`GET /api/v1/users/1`, 403).

## Steps

1. In Traffic, select row 7. Open the palette (<kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>P</kbd>), type `Send response to Scry` and press <kbd>Enter</kbd>. A toast says `Sent to Scry #1`. Send to Scry has no default key: you can also use the row's context menu (**Send to Scry (request)** or **Send to Scry (response)**, in Traffic and in Ritual results), or the Space menu row `d compare with…`. From an editor it sends the selection, or the whole message with no selection; from a focused Render view, the rendered selection as shown.
2. Select row 8 (<kbd>j</kbd>) and send its response the same way (`Sent to Scry #2`).
3. Press <kbd>Ctrl</kbd>+<kbd>G</kbd> then <kbd>c</kbd> (palette `Go to Scry (tool 8)`). The lists **Item 1** and **Item 2** show every item with its number, size and source (`Proxy #7 · response`); `▸` marks the pick on each side. The two newest items are already picked. Pick others with <kbd>Up</kbd> / <kbd>Down</kbd> in each list. You can also paste text into a list: it becomes an item labelled `Pasted`.

   ![Scry before comparing: both lists show #1 (418 B, 200 OK, Proxy #7 · response) and #2 (339 B, 403 Forbidden, Proxy #8 · response), #1 picked on the left and #2 on the right, and the diff panes saying "No comparison yet" with the hint "Ctrl+Shift+W words · Ctrl+Shift+B bytes".](../../assets/shots/req-scry-items.svg)

4. Press <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>W</kbd> (or <kbd>Enter</kbd> in a list) to compare words, or <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>B</kbd> to compare bytes. In a word comparison, a changed word is highlighted whole, and changes in whitespace still show.
5. Press <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>.</kbd> (or <kbd>Alt</kbd>+<kbd>Right</kbd>) for the next difference and <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>,</kbd> (or <kbd>Alt</kbd>+<kbd>Left</kbd>) for the previous one. Both sides select and scroll to it; the bar shows its number and kind (`2/7 Modified`, `Removed` or `Added`), or `Identical` when the items are equal. Scrolling either diff pane scrolls both.

More controls:

| Key or action | What it does |
|---|---|
| <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>T</kbd>, chips ` Text ` / ` Hex ` | Shows the compared items as text or hex. |
| Palette `Switch side-by-side and unified diff` (also the diff menu) | One line-oriented pane with 3 lines of context, titled `Unified diff · #a ↔ #b`. |
| Palette `Swap item 1 and item 2` / `Remove Scry item` (list menu `Remove item`) / `Clear Scry` | Swaps item 1 and item 2, removes the focused list's item, or removes every item. |
| List menu `Show in Traffic` (palette `Show Scry item in Traffic`) | Selects the Traffic row an item came from (not for pasted or selection items). |
| Diff pane menu (<kbd>Shift</kbd>+<kbd>F10</kbd> or right click) | `Send to Transmuter`, `Send to Scry`, `Copy`, `Line wrap`, `Line numbers`. |
| <kbd>Space</kbd> in a list | The Space menu. |

## Result

The two diff panes show the responses side by side with every difference marked, and you can walk through them one by one. Scry always compares the raw bytes; it does not decode compressed bodies. It holds 50 items (one more drops the oldest), up to 8 MiB per side; very large comparisons show the rest as `coarse` changed regions.

## Next

- [Read Ritual results](/docs/guides/requests/ritual-results)
- [Convert a value with Transmuter](/docs/guides/requests/transmuter)

<!-- covers: scry.* -->
