---
title: Respond to what HEXE tells you
description: How HEXE asks before consequential actions, and how toasts and the status bar report what happened.
sidebar:
  order: 60
---

You will answer HEXE's confirmation dialogs safely, read the short messages (toasts) it shows after an action, and read the status bar along the bottom of the screen.

![The Quit hexe? dialog over Traffic: it says the example project and its traffic are discarded and the example's own proxy will stop, the key line Enter or Ctrl+Q quits · Esc stays, and the buttons Quit and Cancel.](../../assets/shots/ui-quit.svg)

## Answer a dialog

1. Press <kbd>Ctrl</kbd>+<kbd>Q</kbd> (or <kbd>Space</kbd> then <kbd>q</kbd>). HEXE asks `Quit hexe?`. There is no bare <kbd>q</kbd> to quit.
2. Read the body. It lists what will happen, the most serious consequence first, then one muted line with the keys. For a temporary project it says the project will be deleted.
3. Answer:
   - <kbd>Enter</kbd> activates the selected button; the button that does the thing comes first, `Cancel` last;
   - <kbd>Esc</kbd> cancels;
   - <kbd>Tab</kbd>, <kbd>Shift</kbd>+<kbd>Tab</kbd>, <kbd>Left</kbd> and <kbd>Right</kbd> move between buttons;
   - some dialogs take letters, such as <kbd>y</kbd> and <kbd>n</kbd>; the quit dialog also quits on a second <kbd>Ctrl</kbd>+<kbd>Q</kbd> or <kbd>y</kbd>;
   - with the mouse, a button fires when you release inside it, so dragging off it cancels the press.

While a dialog is open, nothing else runs. The confirming button is drawn in the danger colour only when something will be lost. A dialog that appears on its own, not as the answer to your key, ignores keys for a short moment so that a key you were already typing cannot answer it; <kbd>Esc</kbd> always works.

## Read toasts

After most actions a toast appears on the right of the status bar, in place of the key hints, for example `✓ Sent to Recast #1 · Ctrl+Shift+R shows it ↗`. Only the newest toast shows.

![Traffic with the toast Sent to Recast #1 · Ctrl+Shift+R shows it on the right of the status bar, after request 7 was sent to Recast.](../../assets/shots/ui-toast.svg)

*A success toast after <kbd>Ctrl</kbd>+<kbd>R</kbd>.*

| Level | Shown for |
|---|---|
| Info | 4 seconds |
| Success | 4 seconds |
| Warn | 6 seconds |
| Error | 8 seconds |

Each level has its own glyph (such as `✓`), so you can tell them apart without colour. A toast caused by something in the background waits 1.5 seconds rather than replace a fresh toast caused by you. The durations cannot be changed. Errors and warnings are kept for the session: while some are unread, the status line shows how many, and a click there (or <kbd>Space</kbd> then <kbd>l</kbd>) opens them.

## Read the status bar

The bottom row is the status bar:

- **Left**: where you are: the lens and position (`Traffic › 7/20`, or `7/20` when the context line already names the lens), a tool and its pane (`Settings › Proxy`), or the title of the open overlay. While a toast shows, this shrinks to the tool name.
- **Middle**: the intercept state with the number of held messages (`Intercept on · N pending`, which is never hidden; click it to go to the held messages). `OAST ✓` and the unseen hit count appear when an Oracle server is configured; click it to open Oracle. `scope not enforced` appears when `[scope] manual_enforcement = false`.
- **Right**: key hints for the focused pane, described in [keyboard shortcuts and the status bar](/docs/guides/workspace/help).

On a narrow terminal the parts give way, least important first: the pane name, then the hints from the lowest up; the intercept state and the pinned `palette` and `Space menu` hints stay. Throughput, findings and the project are on the stats bar at the top, and the proxy's address on the rail from 150 columns (see [The lens shell](/docs/guides/workspace/shells)).

## Result

You know what each dialog will do before you confirm it, and the status bar tells you where you are, whether anything is held, and what your last action did.

## Next

- [Keyboard shortcuts and the status bar](/docs/guides/workspace/help)
- [Hold and edit requests](/docs/guides/proxy/intercept)
- [Projects](/docs/guides/workspace/projects)

<!-- covers: dialog.*, toast.*, status.location, status.proxy, status.oast, status.project, status.scope_note -->
