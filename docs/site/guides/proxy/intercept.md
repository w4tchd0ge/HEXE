---
title: Hold and edit a request
description: Stop requests in the proxy, change them in Held, then forward or drop them.
sidebar:
  order: 70
---

You will make the proxy hold the browser's requests in Held, change a request before the server sees it, and then forward it or drop it.

![The Held lens with intercept on and nothing held yet: the title shows the proxy address and "0 pending", the toolbar has Forward, Drop, Forward all, "Intercept is on" and "Responses off", and the Intercept pane says "Intercept is on · Waiting for requests to 127.0.0.1" with its port, and "Ctrl+T turns it off". The Pending pane below says "Nothing pending".](../../assets/shots/proxy-held-3.svg)

*Held with intercept on, waiting for the browser's next request.*

## Before you start

- A browser that uses the proxy: [Point a browser at the proxy](/docs/guides/proxy/proxy-setup). The example project's recorded requests are history only; to hold one, send a new request through the proxy.

## Steps

1. Press <kbd>Ctrl</kbd>+<kbd>T</kbd>, from any tool, to turn intercept on. The status bar says `Intercept on`. To start every session with intercept on, tick **Intercept on start** in Settings › Proxy (`[proxy] intercept_on_start`).
2. Press <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>I</kbd> (or <kbd>Ctrl</kbd>+<kbd>G</kbd>, then <kbd>h</kbd>) to open Held.
3. Load a page in the browser. The request stops in the proxy and appears in the `Pending` list: direction arrow, method, URL and time. The count in the title and in the status bar goes up. If you are in another tool, a toast says `Request intercepted` with the key to go to Held; HEXE never switches tool by itself.
4. Pick the item to work on in `Pending` with <kbd>↑</kbd> and <kbd>↓</kbd> (or <kbd>j</kbd> and <kbd>k</kbd>), or click it. Items wait in arrival order, but you can take any one first.
5. Edit the message in the `Intercept` pane: focus it and type, or press <kbd>Ctrl</kbd>+<kbd>E</kbd> to edit it in your external editor. The title shows which item it is and that it changed, for example `Intercept · request 1 of 2 · edited`. Each item keeps its own edits while you switch between items.
6. If your edit changed the body length, the pane's header rule warns, for example `Content-Length 12 ≠ body 15 · connection will close`. Press <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>K</kbd> or <kbd>Alt</kbd>+<kbd>K</kbd> (or **Fix Content-Length** in the context menu) to rewrite the header. It is one undo step and never happens by itself.
7. Press <kbd>Ctrl</kbd>+<kbd>F</kbd> (or click **[ Forward ]**) to send it: the server gets your exact bytes, or the original if you changed nothing. A toast says `Forwarded …` or `Forwarded edited …`. Or press <kbd>Ctrl</kbd>+<kbd>D</kbd> (**[ Drop ]**) to drop it: nothing is sent and the browser's connection is closed.
8. To release everything at once, click **[ Forward all ]** (or run **Forward all intercepted messages** from the palette). Edited items go with their edits.
9. To hold the answers too, click **[ Responses off ]** so it reads `[ Responses on ]` (palette: **Toggle intercepting responses**). A response is held only when its request was held.

   ![Held with responses on: the toolbar button reads "Responses on" and the empty Intercept pane says "Waiting for requests and responses".](../../assets/shots/proxy-held-4.svg)

   *With responses on, Held also waits for the answers to held requests.*
10. Press <kbd>Ctrl</kbd>+<kbd>T</kbd> again to turn intercept off. Everything still held is forwarded, with its edits.

    ![Held with intercept off: the toolbar button reads "Intercept is off" and the pane says "Intercept is off · Ctrl+T turns it on · Requests then wait here to be edited".](../../assets/shots/proxy-held-5.svg)

    *Intercept off: requests pass through and are only recorded.*

## Result

The server received the request as you edited it, or nothing at all if you dropped it, and Traffic records what was sent. <kbd>Ctrl</kbd>+<kbd>F</kbd> and <kbd>Ctrl</kbd>+<kbd>D</kbd> act only in Held: anywhere else they show a toast and change nothing (with nothing held, `Nothing intercepted`).

What else to know:

- From a held request, the usual send keys work: <kbd>Ctrl</kbd>+<kbd>R</kbd> sends it to Recast, <kbd>Ctrl</kbd>+<kbd>I</kbd> to Ritual (selected text becomes a payload position). The context menu (right click, <kbd>Shift</kbd>+<kbd>F10</kbd> or <kbd>Alt</kbd>+<kbd>M</kbd>) adds Send to Scry, Copy URL, Copy as curl command and Copy as HTTP request. A held response only offers Copy URL.
- A message over 1 MiB is shown cut (its first 256 KiB), cannot be edited and is forwarded unchanged (`Too large to edit · it is sent unmodified`). A message you emptied is not sent (`The message is empty · nothing was sent`).
- Nothing waits forever, but there is no timeout either: a held message waits until you act, turn intercept off or the browser disconnects. When the browser disconnects, the item goes away (`Edits discarded · the client disconnected`). Quitting or switching project drops what is held.
- Which messages are held is fixed: every request except static files (paths ending in `.gif`, `.jpg`, `.png`, `.css`, `.js`, `.ico`, `.svg`, `.woff`, `.woff2`), and, with responses on, the responses to held requests. There is no rule editor.
- Intercept does not look at the scope: out-of-scope HTTP requests are held too. Only WebSocket messages are limited to in-scope connections: see [Read WebSocket messages](/docs/guides/proxy/websockets).

## Next

- [Read WebSocket messages](/docs/guides/proxy/websockets)
- [Resend a request with Recast](/docs/guides/requests/recast)
- [Define the scope](/docs/guides/proxy/scope)

<!-- covers: held.open, held.toggle, held.queue, held.forward, held.drop, held.forward_all, held.edit, held.edit_limit, held.responses, held.scope_only, held.fix_content_length, held.toasts, held.send_copy, held.empty_states -->
