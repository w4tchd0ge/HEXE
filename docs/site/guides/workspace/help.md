---
title: See the keys for where you are
description: Open the keyboard shortcuts overlay and read the key hints in the status bar.
sidebar:
  order: 50
---

You will open the keyboard shortcuts overlay to see every key that works in the pane you are in, filter it, and read the quick-action hints the status bar shows at all times.

![The Keyboard shortcuts overlay over Traffic: a filter line, the project and its folder, Here: global > proxy > history > list, then the History table group with Open Space menu, Peek, sort, highlight, comment, delete and clear filter keys, followed by the Proxy group.](../../assets/shots/ui-help.svg)

## Steps

1. Press <kbd>?</kbd> or <kbd>F1</kbd>, or press <kbd>Space</kbd> then <kbd>?</kbd> (`keys`). In an editor <kbd>?</kbd> types a question mark, so use <kbd>F1</kbd> there (some terminals take <kbd>F1</kbd> for themselves, which is why <kbd>?</kbd> is the main key).
2. Read the overlay from the top. It is built from your live keymap (the defaults plus your `keymap.toml`) for the focused pane:
   - `Here`: the contexts in effect, innermost first, then their keys;
   - `Global`, by category;
   - `Notes`, such as holding <kbd>Shift</kbd> while dragging to use the terminal's own text selection;
   - `Elsewhere`: every other context, so the overlay doubles as a complete key list.
3. Type to filter. Every word you type must match a group, a title, a key or a note. Scroll with the arrows, <kbd>PageUp</kbd> / <kbd>PageDown</kbd>, <kbd>Home</kbd> / <kbd>End</kbd> or the mouse wheel.

   ![The overlay filtered by copy: Copy new Oracle payload with Ctrl+Shift+Y and Alt+C, Copy selection with Ctrl+C, and under Elsewhere Copy decoded value with y.](../../assets/shots/ui-help-filter.svg)

   *Filtered by `copy`.*

4. Watch for two marks. A chord that needs the kitty keyboard protocol, on a terminal where HEXE could not turn it on, is dimmed and marked `(kitty)`: use its alternate. A chord taken by an inner context is explained, for example `Alt+. (in Recast: Next Recast tab)`.
5. Close the overlay with <kbd>Esc</kbd>, <kbd>?</kbd>, <kbd>F1</kbd> or a click outside it.
6. Look at the right of the status bar, the bottom row. It shows quick-action hints for the focused pane, built from the live keymap with compact labels such as `^R recast` (`^` is <kbd>Ctrl</kbd>, `M-` is <kbd>Alt</kbd>, `Sh-` is <kbd>Shift</kbd>), and `^Sh-P palette` pinned at the far right. Chords your terminal cannot deliver are left out. Click a hint to run it. When you rebind an action, its hint changes with it. While a menu or overlay is open the hints show its own keys (`Enter run · Esc close`), and while a modal overlay is open they are muted and not clickable.

   ![Traffic with the status bar showing 7/20, Intercept off and the hints Enter open, ^G go to, ^Sh-P palette and Space menu, next to a toast that reads Sent to Recast #1.](../../assets/shots/ui-toast.svg)

   *The status bar: location and proxy state on the left, hints on the right.*

   How keys are labelled (the key you press or the character it produces) is set by `[ui] key_labels = "physical"` or `"produced"`, in Settings › Display › Key labels.

## Result

You can find the key for any action without leaving the screen you are on, and the status bar always shows the next few keys that matter there.

## Next

- [Find and run any action](/docs/guides/workspace/command-palette)
- [Change key bindings](/docs/guides/workspace/keymap)
- [Every default key](/docs/reference/keybindings)

<!-- covers: help.*, status.hints -->
