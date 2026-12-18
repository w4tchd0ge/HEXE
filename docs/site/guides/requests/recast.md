---
title: Edit and resend a request in Recast
description: Send a recorded request to Recast, change it, cast it and read the response.
sidebar:
  order: 10
---

You will take a request from Traffic into Recast, change one value, send it again (a "cast") and read the server's answer next to it.

![Recast with the example project's POST /api/v1/cart request. The quantity in the JSON body was changed from 3 to 2 and the line carries a change mark in the gutter. The Response pane on the right shows HTTP/1.1 201 Created with the body {"ok": true, "items": 2}, and the tab row reads "attempts 1 201".](../../assets/shots/req-recast.svg)

## Before you start

- A project with recorded traffic. The steps use the example project (`hexe --example`, see [The example project](/docs/guides/workspace/example-project)), whose demo shop runs on `127.0.0.1`, so every cast stays on your machine.

## Steps

1. In Traffic, select the request `POST /api/v1/cart` (row 11 in the example project) and press <kbd>Ctrl</kbd>+<kbd>R</kbd> (**Send to Recast**). A toast says `Sent to Recast`. Nothing is sent yet: Recast only opens a new tab with a copy of the request. The context menu entry **Send to Recast** and the Space menu row `recast` do the same, from any tool that shows a request.
   A URL that a tool discovered (a row in the Map or in a job's URL table) opens the same way: <kbd>Enter</kbd> or <kbd>Ctrl</kbd>+<kbd>R</kbd> on the row builds a request for it in a new tab.
2. Press <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>R</kbd> (**Go to Recast**), or <kbd>Ctrl</kbd>+<kbd>G</kbd> then <kbd>r</kbd>. The tab strip shows `1 POST /api/v1/cart` and the target the request goes to (`to http://127.0.0.1:9000`). The Response pane says `No response yet`.

   ![Recast right after Send to Recast: the cart request in the Request pane on the left, the target bar "to http://127.0.0.1:9000" at the top, the action bar with Cast, Group, Cast Settings and New buttons, and an empty Response pane that says "No response yet".](../../assets/shots/req-recast-sent.svg)

3. Click in the Request pane and edit the bytes as in any editor. Here, change `"qty":3` to `"qty":2`. A mark appears in the gutter of every line that now differs from the bytes the tab was created with, and the tab name gets a `•` while the edit is not sent.
4. Press <kbd>Ctrl</kbd>+<kbd>Space</kbd> or <kbd>F5</kbd> (**Cast**), or click `[ Cast ]`. HEXE sends exactly one request with the bytes as written. While it is in flight the tab shows `↻`; press <kbd>Esc</kbd> to cancel it.
5. Read the Response pane. Its title gives size and time (`Response · 329 B · 5 ms`), and the tab row lists the attempt with its status (`attempts 1 201`). <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>E</kbd> switches the response between `raw` and `render`.

Other controls of the Recast tab:

| Key or control | What it does |
|---|---|
| <kbd>Ctrl</kbd>+<kbd>L</kbd> or a click on the target bar | Edits the target (scheme, host, port) separately from the request bytes. |
| <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>K</kbd> | Fixes `Content-Length` in the request now, as one undo step. A length that does not match the body is always shown in the pane's header rule. |
| Palette `Fix Content-Length on cast (this tab)` | Per-tab switch: the length is fixed in the editor just before each cast. The pane title then says `auto length`. It is on by default; turn it off for a tab to send a wrong length on purpose. |
| Paste into a blank tab | A raw HTTP request or a `curl` command becomes a request plus its target. Palette: `Paste as new Recast tab`. |
| Context menu `Copy as curl` | Copies the request as a `curl` command. |
| <kbd>Alt</kbd>+<kbd>T</kbd> | For a tab opened from a discovered URL (Map, job results): picks another session template, that is another same-origin request whose headers and cookies are reused, or a plain `GET`. `[target] url_template = "plain"` in `config.toml` skips the automatic pick. |
| <kbd>Ctrl</kbd>+<kbd>F11</kbd> / <kbd>Shift</kbd>+<kbd>F11</kbd> / <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>F11</kbd> | Shrinks or grows the focused pane, or switches the split. Request and Response sit side by side from 80 columns and are stacked below that. |
| Palette `Go to Recast, new item` | Goes to Recast and opens a blank tab in one step. |
| Space menu `v pipe to shell…` (in an editor: <kbd>Alt</kbd>+<kbd>;</kbd> then <kbd>v</kbd>) | Pipes the selection, or the whole message, to a shell command's standard input. The result offers `[ To Transmuter ]`, `[ Copy ]`, `[ Replace selection ]` and `[ Close ]`. |

## Result

The Response pane shows the server's answer to your edited request (`HTTP/1.1 201 Created`, `{"ok": true, "items": 2}`), and the attempt is kept in the tab's history. Some things you may see on the way:

- **Out of scope.** Casting to a host outside your scope asks `<host> is out of scope` first: send once, or turn scope enforcement off (`[scope] manual_enforcement`, default `true`).
- **Redirects.** A `3xx` response is not followed unless you ask: `[ Follow redirect ]` in the action bar (palette `Follow redirect`) follows one hop. A hop to another host or to a loopback, private, link-local or metadata address asks first. To follow automatically, see [Cast Settings](/docs/guides/requests/cast-settings).
- **Hooks and variables.** When a pre-send hook or a `{{name}}` variable changed the bytes that went out, the Request pane's header rule says so (for example `hook <id> + vars applied on cast · sent bytes in Logger`). The pane keeps the request as you wrote it; the bytes really sent are in Traffic. See [Hooks](/docs/guides/tools/hooks) and [Groups and variables](/docs/guides/requests/recast-groups).
- **Saved with the project.** Tabs, groups, per-tab options and attempts are saved in `<project>/recast.json` and come back at the next start.

## Next

- [Work with Recast tabs and history](/docs/guides/requests/recast-tabs)
- [Change how a request is cast](/docs/guides/requests/cast-settings)
- [Cast requests as a group](/docs/guides/requests/recast-groups)

<!-- covers: recast.send_to, recast.send_url_to, recast.switch_to, recast.go_new, recast.cast, recast.cancel, recast.response_summary, recast.change_marks, recast.edit_target, recast.content_length.*, recast.paste, recast.copy_curl, recast.template, recast.layout, recast.render, recast.pipe, recast.scope_prompt, recast.redirect.manual, recast.hook_tags, recast.persist -->
