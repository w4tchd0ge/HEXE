---
title: Copy and paste
description: Copy a selection or a request as a URL, curl command or raw HTTP, and paste text into HEXE.
sidebar:
  order: 58
---

You will copy text and requests out of HEXE, paste text into it, and choose where copies go so they reach your system clipboard, also over SSH.

![The Copy as menu open over Traffic for request 7, with Copy URL selected, Copy as curl command and Copy as HTTP request.](../../assets/shots/ui-copy-as.svg)

## Steps

1. Select text in an editor or a response pane (drag, double click or <kbd>Shift</kbd> with the arrows; see [the editor](/docs/guides/workspace/editor)) and press <kbd>Ctrl</kbd>+<kbd>C</kbd>. <kbd>Ctrl</kbd>+<kbd>C</kbd> copies and never quits HEXE; with nothing selected the status bar says so and names the quit key.
2. To copy a whole request, select its row and press <kbd>Space</kbd> then <kbd>y</kbd> (`copy as…`). Pick one of:
   - Copy URL;
   - Copy as curl command;
   - Copy as HTTP request (the raw request).

   The same rows are in the row's context menu and in the [command palette](/docs/guides/workspace/command-palette).
3. Press <kbd>Enter</kbd>. A toast confirms the copy and says where it went.

   ![Traffic with request 7 selected and the toast Copied URL · hexe clipboard only in the status bar.](../../assets/shots/ui-copied.svg)

   *The toast names the clipboard the copy reached; here only HEXE's own.*

4. In an editor or a text field, <kbd>Ctrl</kbd>+<kbd>X</kbd> cuts and <kbd>Ctrl</kbd>+<kbd>V</kbd> pastes. <kbd>Ctrl</kbd>+<kbd>V</kbd> reads the native clipboard when HEXE uses it, otherwise HEXE's own last copy.
5. To paste text from another program, use your terminal's own paste: <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>V</kbd>, <kbd>Cmd</kbd>+<kbd>V</kbd> or a middle click, depending on the terminal. HEXE receives it as a bracketed paste. HEXE never reads your clipboard through the terminal, on purpose: that would let any program in the terminal read it.

## Choose where copies go

Set the backend in Settings › Clipboard, or in `config.toml`:

```toml
[clipboard]
backend = "auto"           # auto, osc52, native or internal
osc52_max_bytes = 100000   # 1024 to 10485760
```

| Backend | Where a copy goes |
|---|---|
| `auto` (default) | OSC 52, so the terminal sets your clipboard (this works over SSH), plus the native clipboard on a local desktop |
| `osc52` | OSC 52 only |
| `native` | The native clipboard only: X11 (XWayland on Wayland), macOS, Windows |
| `internal` | HEXE's own clipboard only: nothing leaves HEXE |

HEXE always keeps its own copy for <kbd>Ctrl</kbd>+<kbd>V</kbd>. A copy larger than `osc52_max_bytes` (the OSC 52 sequence is about 4/3 of the text) stays inside HEXE with a warning toast, because many terminals drop long sequences. Inside tmux, OSC 52 needs `set -g set-clipboard on`; terminals without OSC 52 ignore it silently. The native clipboard runs in the background and needs a build with the `native-clipboard` feature (on by default); if it fails, HEXE turns it off for the session and tells you. <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>C</kbd> is left to your terminal's own copy.

## Result

What you copied is on your clipboard, or in HEXE's own clipboard if your terminal cannot receive it, and the toast tells you which.

## Next

- [Edit a request](/docs/guides/workspace/editor)
- [Use the mouse](/docs/guides/workspace/mouse)
- [Change settings](/docs/guides/workspace/settings)

<!-- covers: clipboard.* -->
