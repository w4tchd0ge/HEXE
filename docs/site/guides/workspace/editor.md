---
title: Edit a request
description: Edit raw HTTP messages in HEXE's editor, select by token, undo, and use an external editor.
sidebar:
  order: 56
---

You will edit a request in HEXE's built-in message editor: move and select, change bytes, undo, convert a selection, and open the message in your own editor when you prefer.

![Recast with request 7 in the request editor: the line-numbered request GET /api/v1/users/42 with its headers, the Cookie value selected, and the status bar reading 6:54 · 45 B sel.](../../assets/shots/ui-editor-2.svg)

The same editor is used everywhere a tool shows a request or a response: Recast, Ritual, Held, Traffic and the rest. You type, as in any text editor; [vim mode](#use-vim-mode) is one key away. It edits the raw bytes exactly: only the bytes you change change, and HEXE never fixes anything up behind your back.

## Before you start

- Open a request in an editable editor, for example Recast: select a Traffic row, press <kbd>Ctrl</kbd>+<kbd>R</kbd>, then <kbd>Ctrl</kbd>+<kbd>G</kbd> <kbd>r</kbd> ([Recast](/docs/guides/requests/recast)). Responses and recorded traffic are read-only.

## Steps

1. Click in the request, or press <kbd>Tab</kbd> until its header rule is bold. Type to insert text. Typed line breaks follow the message head's line endings (CRLF unless the head uses LF).
2. Move the caret with the arrows, <kbd>Home</kbd> / <kbd>End</kbd>, <kbd>PageUp</kbd> / <kbd>PageDown</kbd>, <kbd>Ctrl</kbd>+<kbd>Left</kbd> / <kbd>Ctrl</kbd>+<kbd>Right</kbd> (by word) and <kbd>Ctrl</kbd>+<kbd>Home</kbd> / <kbd>Ctrl</kbd>+<kbd>End</kbd>. Add <kbd>Shift</kbd> to any of them to select. These motion keys are built in and cannot be rebound.
3. Double click a value to select it as one token: a cookie value, a parameter name or value, a header value. The status bar shows the caret and the selection size.

   ![The request editor in Recast after a double click on the cookie value demo-0001; the status bar reads 6:22 · 9 B sel.](../../assets/shots/ui-editor-1.svg)

   *A double click selects the token `demo-0001` (9 bytes).*

4. Press <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>Up</kbd> (or <kbd>Alt</kbd>+<kbd>Up</kbd>) to expand the selection to the enclosing token; here it grows to the whole Cookie value, 45 bytes (the picture at the top). <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>Down</kbd> (or <kbd>Alt</kbd>+<kbd>Down</kbd>) shrinks it back. <kbd>Ctrl</kbd>+<kbd>A</kbd> selects everything.
5. Edit, and undo if needed: <kbd>Ctrl</kbd>+<kbd>Z</kbd> undoes, <kbd>Ctrl</kbd>+<kbd>Y</kbd> or <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>Z</kbd> redoes. Typing is undone a word at a time. The history keeps up to 1000 steps or 32 MiB.
6. To decode or encode the selection in place, right click it and open Convert selection: URL-decode, URL-encode, Base64-decode, Base64-encode. The same actions are in the palette (`URL-decode selection`, ...).
7. After changing a body, run Fix Content-Length to set the `Content-Length` header to the body's real length. It is an explicit edit you can see and undo. Its key is <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>K</kbd> (or <kbd>Alt</kbd>+<kbd>K</kbd>) in Recast and in Held; it is also in the context menu and the palette.
8. Change the view if a line is hard to read: <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>N</kbd> (or <kbd>Alt</kbd>+<kbd>Z</kbd>) toggles soft line wrap, <kbd>Alt</kbd>+<kbd>L</kbd> toggles the line numbers.

## Use vim mode

1. Press <kbd>F7</kbd> in an editable message (or pick Vim mode in its menu). The status bar says `VIM · NORMAL`. Every editable message is now in vim mode, and HEXE starts in it the next time (`[editor] mode` in `config.toml`, Settings › Message editor).
2. Edit with vim's keys: moves (`h j k l w b e 0 $ gg G f t`), `d` `c` `y` with a move or a text object (`daw`, `ci"`), `dd` `yy` `p`, `v` and `V`, counts, `u` and <kbd>Ctrl</kbd>+<kbd>R</kbd>, `.`. `i` inserts, <kbd>Esc</kbd> goes back to Normal. Help lists them all.
3. Search with `/`: type, press <kbd>Enter</kbd>, then `n` and `N`.
4. Cast, send to a tool or quit from the palette (<kbd>Ctrl</kbd>+<kbd>P</kbd>), the context menu or with the mouse: in vim mode the editor owns the other keys, so <kbd>Ctrl</kbd>+<kbd>R</kbd> is redo.
5. Press <kbd>F7</kbd> again for HEXE's keys.

Deleted text (`d`, `c`, `x`) can be put back with `p` or `P`, in any message editor: `ddp` swaps two lines. Only `y` writes to the clipboard. `p` pastes whatever HEXE stored last, the deleted text or its own newest copy. If you deleted something and then copied in another program, paste that with Paste in the context menu, or with your terminal's paste. There is no `:` command line, no macros and no named registers.

## Use an external editor

1. Choose your editor in `config.toml` (Settings › Editors lists the values read-only; edit the file by hand):

   ```toml
   [editors]
   default = "$EDITOR"      # or "builtin" (the default), a template name, or a command
   # recast = "nvim"        # optional: per tool, also ritual and body
   nvim = "nvim {file}"     # a named template; {file} is the message file
   ```

   A command without `{file}` gets the file path appended. Commands run directly, never through a shell.

2. Focus an editable message and press <kbd>Ctrl</kbd>+<kbd>E</kbd> (`Open in external editor`). HEXE hands the terminal to your editor with the message in a private temporary `.http` file.
3. Edit, save and quit. HEXE reads the file back as one undoable edit, removes the file, and says what happened in a toast (`Applied edit from nvim`, `No changes`).

With `default = "builtin"`, <kbd>Ctrl</kbd>+<kbd>E</kbd> launches nothing and HEXE says that no external editor is configured. When your editor cannot be started, HEXE tries `$EDITOR`, then keeps the built-in editor. A final newline the external editor added is dropped (it would break `Content-Length`); a head whose CRLF line endings came back as LF is applied with a warning. A file over 32 MiB, a non-zero exit or a deleted file discards the edit and keeps the buffer as it was.

## Result

The request holds exactly the bytes you typed. Highlighting (start line, header names and values, the body by its type) is applied as you read and never changes the bytes; very large bodies are highlighted in the background. Binary and compressed bodies show as a read-only hex view, and invalid UTF-8 and control bytes are drawn as `\xNN` or `\u{…}` escapes. When the editor is tall enough, its status row shows the caret (`Ln 7, Col 12`), the size (`52/168 B`) and the body type, encoding and line endings (`JSON · utf-8 · CRLF`, with `LF` or `mixed` in the warning colour).

:::caution[Experimental]
This is not finished. What works today: the Logger (Traffic's `all` view), Canary and evidence views mark their search matches in the editor. A find command inside the editor and a prompt to insert raw bytes are not available yet. <kbd>Ctrl</kbd>+<kbd>F</kbd> is Forward (intercept), not find.
:::

## Next

- [Copy and paste](/docs/guides/workspace/clipboard)
- [Send a request again with Recast](/docs/guides/requests/recast)
- [Configuration files](/docs/guides/workspace/config-files)

<!-- covers: editor.* -->
