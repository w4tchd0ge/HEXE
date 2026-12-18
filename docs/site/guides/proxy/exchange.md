---
title: Read one exchange
description: Open a request and its response from Traffic and switch between the brief, raw and hex views.
sidebar:
  order: 50
---

You will open one recorded exchange, its request and its response, and read it in the form that suits you: brief, raw or hex.

![The exchange of row 7 opened full width: the Request pane on the left with GET /api/v1/users/42 and its headers, the Response pane on the right with HTTP/1.1 200 OK, its headers and a JSON body. Each pane title has the switches brief raw hex or raw hex render; "‹ back" is on the context line.](../../assets/shots/proxy-exchange.svg)

## Before you start

- Requests in Traffic: [Read the Traffic list](/docs/guides/proxy/traffic).

## Steps

1. In Traffic, select a row and press <kbd>Enter</kbd> (or double-click it). The exchange opens with two panes, `Request` and `Response`. The title line shows `#id · source · time`; each pane title shows the size, and the response pane also how long the answer took.
2. Press <kbd>Tab</kbd> to move between the panes. Both are read-only editors: you can select and copy text, but not change it. To change and resend the request, send it to Recast with <kbd>Ctrl</kbd>+<kbd>R</kbd>.
3. Click `raw` in a pane title to see the message exactly as it went through, byte for byte as text.
4. Click `hex` to see the bytes as a hex dump with offsets.

   ![The same exchange with the Response pane in hex: each line has an offset such as 00000000, 16 bytes in hex, and the response pane title is highlighted.](../../assets/shots/proxy-hex.svg)

   *The response in the hex view.*
5. Click `brief` in the request title for the short form: the start line, the headers that matter, one fold line such as `+4 Host · User-Agent · Accept · Proxy-Connection` for the headers left out, then the body. Brief is for requests only. Which headers are folded is set by `[ui] brief_fold_headers` in the config.
6. Click `render` in the response title to see the page or image rather than its bytes: see [See a rendered response](/docs/guides/proxy/render).
7. Press <kbd>Esc</kbd> (or click `‹ back`) to return to the list.

The views are also palette commands: **View: brief**, **View: raw**, **View: hex**, **Response view: raw** and **Response view: hex**.

## Result

You see the whole exchange in the view you picked. The peek under the list (<kbd>v</kbd>) offers only `brief` and `raw`; for hex, open the exchange with <kbd>Enter</kbd>. A message over 256 KiB is shown cut in the panes; the stored bytes stay whole.

## Next

- [See a rendered response](/docs/guides/proxy/render)
- [Compare two responses with the Scry overlay](/docs/guides/proxy/scry-overlay)
- [Resend a request with Recast](/docs/guides/requests/recast)

<!-- covers: traffic.open_exchange, traffic.view.brief, traffic.view.raw_hex, traffic.view_limit -->
