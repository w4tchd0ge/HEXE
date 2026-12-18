---
title: Read the Logger
description: See every request HEXE sent or recorded, from every tool, in one list and filter it by tool, host or status.
sidebar:
  order: 90
---

You will use the Logger, the `all` view of Traffic, to see every HTTP request in the project in one list, whichever tool sent it, and narrow it down with filter terms.

![The Logger at 140 columns: the context line shows "all" and the source chips proxy, recast, ritual and ffuf; the list has a Tool column, rows 1 to 20 from Proxy and row 21 from Recast, which is selected and shown in the request pane.](../../assets/shots/proxy-logger.svg)

## Before you start

- Requests in the project. In the example project, cast one request from Recast to get a second source: [Resend a request with Recast](/docs/guides/requests/recast).

## Steps

1. Press <kbd>Ctrl</kbd>+<kbd>G</kbd>, then <kbd>t</kbd> for Traffic, then <kbd>Alt</kbd>+<kbd>V</kbd> and choose `all`. The Logger lists the requests of the proxy, Recast, Ritual, Scanner, extensions, the Apprentice and imported tool runs (ffuf), each tagged with its tool, newest first in a pane titled `Logger`. Every request is stored once; the Logger is a view of the project history, not a copy.
2. Read the columns: as in the `proxy` view, plus `Tool`. While only one tool's requests are shown, `Tool` folds into a crumb. The column menu (<kbd>Shift</kbd>+<kbd>F6</kbd>, or right-click a header) shows or hides Title, TLS, UTC and Comment.
3. Click a source chip, `proxy`, `recast`, `ritual`, `ffuf`, `scanner` or `ext`, to show only that tool's requests, or to add them. The palette has them too (**Toggle log filter: Proxy requests** and so on), also for the chips a narrow terminal leaves out.
4. Press <kbd>/</kbd> and type filter terms (placeholder `text, host: method: status: source:`), then press <kbd>Enter</kbd>:

   | Term | Matches |
   |---|---|
   | `host:example.com` or `host:a.example,b.example` | These hosts exactly (up to 33 names). |
   | `port:443` | This port. |
   | `path:/api/v1` | This path and everything below it. |
   | `method:get`, `method:=GeT` | This method; with `=` the case must match. |
   | `status:404`, `status:4xx`, `status:400-499` | This status, class or range. |
   | `source:recast` or `tool:recast` | Requests of one tool: `proxy`, `recast`, `ritual`, `scanner`, `extension` (or `ext`), `apprentice`, or an external tool's name. |
   | `scan:<id>` | Requests of one scan. |

   Words that are not terms are searched as one plain text. A term with an empty or unreadable value, such as `status:x`, is searched as a word too: nothing you type is dropped.

   ![The Logger filtered with "source:recast": "1 of 21" on the context line, only row 21 listed, and its request and response on the right with the title "#21 · recast".](../../assets/shots/proxy-logger-filter.svg)

   *`source:recast` keeps the requests sent from Recast.*
5. The quick filters of Traffic work here too: `2xx` to `5xx`, `static`, `scope`, `params`, `mime:`, and <kbd>x</kbd> to clear. See [Filter and search traffic](/docs/guides/proxy/filter-and-search).
6. Press <kbd>p</kbd> (or <kbd>Alt</kbd>+<kbd>P</kbd> from any Logger pane, or click `pause` on the context line) to pause logging. Requests made while paused are left out of the Logger (they are still stored and still shown in their own tools); the context line says how many were left out. Press it again to resume. After 32 paused spans, HEXE asks you to clear or show all first.
7. To start the list afresh, run **Clear the log…** from the palette or the context menu and confirm `Clear the log?`. Everything logged so far leaves the Logger; the tools keep their requests.
8. To get cleared and paused requests back, run **Show cleared and paused requests**.

## Result

You see the project's requests across tools in one list. Rows act as in Traffic: sort (<kbd>s</kbd>, <kbd>Shift</kbd>+<kbd>S</kbd>), highlight (<kbd>h</kbd>, <kbd>Shift</kbd>+<kbd>H</kbd>), comment (<kbd>c</kbd>), peek (<kbd>v</kbd>), pivot (<kbd>.</kbd>), send to Recast, Ritual, Transmuter or Scry, copy as URL, curl or HTTP. Mark rows is not available here.

Pause and Clear change only what the Logger shows, for this session. <kbd>Delete</kbd> is different: `Delete this request?` removes the request from the project, for every tool.

## Next

- [Filter and search traffic](/docs/guides/proxy/filter-and-search)
- [Act on Traffic rows](/docs/guides/proxy/row-actions)

<!-- covers: logger.*, traffic.filter.terms -->
