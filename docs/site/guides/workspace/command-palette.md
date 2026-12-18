---
title: Find and run any action
description: Use the command palette to search every HEXE action by name and run it, with or without a key.
sidebar:
  order: 48
---

You will open the command palette, find an action by typing part of its name, and run it. Every action in HEXE is listed there, also those without a key.

![The command palette filtered by resize: Navigation: Mode: resize panes is selected, followed by the Resize: move split rows, each dimmed with its key and the words in Resize.](../../assets/shots/ui-palette.svg)

## Steps

1. Press <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>P</kbd>. On a terminal without the kitty keyboard protocol it arrives as <kbd>Ctrl</kbd>+<kbd>P</kbd>, which opens the palette too. From a list you can also press <kbd>Space</kbd> then <kbd>p</kbd>. The palette opens over text fields and editors as well.
2. Read the list before you type. Rows read `Category: Title` with the action's live key on the right. With an empty query they are grouped: the active tool's actions first, then Message, Navigation, the other tools, Application (with `Quit hexe` last), then movement rows such as `Move up` and `Confirm`. The first row is never `Quit hexe`.
3. Type a few letters of what you want, for example `resize`. The filter matches letters in order, not only whole words (`rdrw` finds `Redraw the screen`). The query takes up to 120 characters.
4. Look at the keys. An action bound only in another context is dimmed and says where its key works, for example `Ctrl+Space in Recast` or `← in Resize`. Duplicate `Go to <Tool>` rows are merged into one.
5. Move to the row with <kbd>Up</kbd> and <kbd>Down</kbd>, or a page of 8 with <kbd>PageUp</kbd> and <kbd>PageDown</kbd>.
6. Press <kbd>Enter</kbd> to run it, or click it: the press selects the row and releasing on the same row runs it. <kbd>Esc</kbd> closes the palette without running anything.

## Result

The action runs as if you had pressed its key. When a key does not reach HEXE (your terminal or desktop takes it), the palette is the way to run that action. If you use an action often, give it a key in your [keymap](/docs/guides/workspace/keymap); the palette then shows the new key.

## Next

- [Keyboard shortcuts and the status bar](/docs/guides/workspace/help)
- [Every default key](/docs/reference/keybindings)
- [Change key bindings](/docs/guides/workspace/keymap)

<!-- covers: palette.* -->
