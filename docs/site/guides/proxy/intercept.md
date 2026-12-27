---
title: Hold and edit a request
description: Stop requests in the proxy, change them in Held, then forward or drop them.
sidebar:
  order: 70
---

You will make the proxy hold the browser's requests in Held, change a request before the server sees it, and then forward it or drop it.

![Held with intercept on and nothing held yet.](../../assets/shots/proxy-held-3.svg)

*Held with intercept on, waiting for the browser's next request.*

## Before you start

- A browser that uses the proxy: [Point a browser at the proxy](/docs/guides/proxy/proxy-setup). The example project's recorded requests are history only; to hold one, send a new request through the proxy.

## Steps

1. Press <kbd>Ctrl</kbd>+<kbd>T</kbd>, from any tool, to turn intercept on. The status bar says `Intercept on`. To start every session with intercept on, tick **Intercept on start** in Settings › Proxy (`[proxy] intercept_on_start`).
2. Press <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>I</kbd> (or <kbd>Ctrl</kbd>+<kbd>G</kbd>, then <kbd>h</kbd>) to open Held.
3. Load a page in the browser. The request stops in the proxy and appears under **Stopped**, with how long it has waited. Requests of the same kind (method, host and path; numbers, ids and the query do not count) share one row with their number. If you are in another tool, a toast says `Request intercepted` with the key to go to Held; HEXE never switches tool by itself.
4. Pick a kind with <kbd>↑</kbd> and <kbd>↓</kbd>, or click it. When a kind has several messages, they are listed too; click the one to work on.
5. Edit the message: focus it and type, or press <kbd>Ctrl</kbd>+<kbd>E</kbd> to edit it in your external editor. The title says `Request · edited`, and the last row says what changed, with **Show before** and **Undo**. Each message keeps its own edits while you switch between them.
6. If your edit changed the body length, the pane's header rule warns, for example `Content-Length 12 ≠ body 15 · connection will close`. Press <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>K</kbd> or <kbd>Alt</kbd>+<kbd>K</kbd> (or **Fix Content-Length** in the context menu) to rewrite the header. It is one undo step and never happens by itself.
7. Press <kbd>Ctrl</kbd>+<kbd>Space</kbd> (or click **▶ Forward**) to send it: the server gets your exact bytes, or the original if you changed nothing. A toast says `Forwarded …` or `Forwarded edited …`. Or press <kbd>Ctrl</kbd>+<kbd>D</kbd> (**[ Drop ]**) to drop it: nothing is sent and the browser's connection is closed.
8. To act on all of a kind, click **[ Forward these N ]** or **[ Drop N ]**. **Let this kind pass** stops holding it from now on, for this session; **wider** lets its folder, host or method pass. What passes is listed under **Passes by itself**: untick a row to hold it again. **[ Forward all N ]** releases everything, edited messages with their edits. Messages that arrive after the button was drawn stay held. When another message takes the place of the one you were looking at, the buttons are dim for a moment, and if it happened by itself the keys wait too, so a double click never sends something you have not read.
9. To hold the answer to one request, tick **stop its response** before you forward it. To hold every answer, untick **responses** under **Passes by itself** (palette: **Toggle intercepting responses**). A held response is shown with the request it answers.

   ![Held with every response held too.](../../assets/shots/proxy-held-4.svg)

   *With responses on, Held also waits for the answers to held requests.*
10. Press <kbd>Ctrl</kbd>+<kbd>T</kbd> again to turn intercept off. Everything still held is forwarded, with its edits.

    ![Held with intercept off: the kinds the browser asked for, with ticks for what stops.](../../assets/shots/proxy-held-5.svg)

    *Intercept off: requests pass through and are only recorded. Tick here what should stop next time.*

## Result

The server received the request as you edited it, or nothing at all if you dropped it, and Traffic records what was sent. <kbd>Ctrl</kbd>+<kbd>Space</kbd> and <kbd>Ctrl</kbd>+<kbd>D</kbd> act only in Held: anywhere else they show a toast and change nothing (with nothing held, `Nothing intercepted`).

What else to know:

- From a held request, the usual send keys work: <kbd>Ctrl</kbd>+<kbd>R</kbd> sends it to Recast, <kbd>Ctrl</kbd>+<kbd>I</kbd> to Ritual (selected text becomes a payload position). The context menu (right click, <kbd>Shift</kbd>+<kbd>F10</kbd> or <kbd>Alt</kbd>+<kbd>M</kbd>) adds Send to Scry, Copy URL, Copy as curl command and Copy as HTTP request. A held response only offers Copy URL.
- A message over 1 MiB is shown cut (its first 256 KiB), cannot be edited and is forwarded unchanged (`Too large to edit · it is sent unmodified`). A message you emptied is not sent (`The message is empty · nothing was sent`).
- A held message waits until you act, turn intercept off or the browser disconnects. When the browser disconnects, the message goes away; if you had edited it, the edit stays as a row, so you can send it to Recast or discard it. Quitting or switching project drops what is held.
- Static files (paths ending in `.gif`, `.jpg`, `.png`, `.css`, `.js`, `.ico`, `.svg`, `.woff`, `.woff2`) pass unless you untick **static files**. Pass rules are forgotten when HEXE quits.
- Intercept does not look at the scope: out-of-scope HTTP requests are held too. Only WebSocket messages are limited to in-scope connections: see [Read WebSocket messages](/docs/guides/proxy/websockets).

## Next

- [Read WebSocket messages](/docs/guides/proxy/websockets)
- [Resend a request with Recast](/docs/guides/requests/recast)
- [Define the scope](/docs/guides/proxy/scope)

<!-- covers: held.open, held.toggle, held.queue, held.forward, held.drop, held.forward_all, held.edit, held.edit_limit, held.responses, held.scope_only, held.fix_content_length, held.toasts, held.send_copy, held.empty_states -->
