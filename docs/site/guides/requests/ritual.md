---
title: Set up and run a Ritual
description: Mark a position in a request, give it a list of values, run the Ritual and read the results.
sidebar:
  order: 60
---

You will send a request to Ritual, mark one value as a position, give it three test values, run the Ritual and compare the responses with the original request.

![Ritual Results after a run of three requests: a baseline row (200, length 890) and the rows value-1, value-2 and value-3, each 200 with length 786, a ≠ mark in the Δ column and an r mark showing the value came back in the response. Below the table, the selected row's request and response.](../../assets/shots/req-ritual.svg)

## Before you start

- Permission to send the requests to the target, and the target in scope. The steps use the example project's `GET /search?q=hexe&sort=name&page=1` (row 6), which goes to the demo shop on `127.0.0.1`.

## Steps

1. In Traffic, select the request and press <kbd>Ctrl</kbd>+<kbd>I</kbd> (or <kbd>Alt</kbd>+<kbd>I</kbd>, **Send to Ritual**). A toast says `Sent to Ritual`. Nothing is sent. If you had bytes selected in an editor, the selection becomes the first position.
2. Press <kbd>Ctrl</kbd>+<kbd>G</kbd> then <kbd>i</kbd> to go to Ritual. The tab opens on **Positions**: the template (the request) on the left, the position list on the right with `Attack ‹ Single ›` and the buttons `[Add point] [Clear points] [Auto points]`. The target is above the template; <kbd>Ctrl</kbd>+<kbd>L</kbd> edits it.
3. Mark the position. Double-click `hexe` in the template and press <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>A</kbd> (**Add point**). The template's title counts the points (`Template · 1 ¤`) and the list shows `1 q URL param · encode ‹ URL (form) ›`: the position's name, its kind and how values are encoded there (click the arrows to change it).

   ![The Positions view: the template GET /search?q=hexe&sort=name&page=1 with one position, and the list on the right showing Attack Single, the Add point, Clear points and Auto points buttons, and "1 q URL param · encode ‹ URL (form) ›".](../../assets/shots/req-ritual-positions.svg)

   | Key | Button | What it does |
   |---|---|---|
   | <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>A</kbd> | `Add point` | The selection becomes a position. |
   | <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>X</kbd> | `Clear points` | Removes every position. |
   | <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>U</kbd> | `Auto points` | Marks every parameter, cookie and path segment. |
   | palette `Auto points including headers` | | Also marks header values, never framing, routing or hop-by-hop headers. |

   Positions follow your edits of the template; a position whose bytes you delete is dropped with a toast.
4. Press <kbd>Alt</kbd>+<kbd>Right</kbd> (or <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>.</kbd>) to go to **Payloads**. The type is `Simple list`. Move to `+ Add item · or paste lines here` and paste three lines, `value-1`, `value-2` and `value-3`: each line becomes an item. The count line says `3 requests`.

   ![The Payloads view: Set 1 of 1, Type Simple list, items 1 value-1, 2 value-2, 3 value-3, the rows Add item and Clear 3 items, an empty Processing list and "3 requests".](../../assets/shots/req-ritual-payloads.svg)

   Other payload types, processing rules and attack types are in [Choose Ritual payloads](/docs/guides/requests/ritual-payloads).
5. Optionally press <kbd>Alt</kbd>+<kbd>Right</kbd> again for **Options**: concurrency, delays, timeouts, retries, redirects and grep rules. The defaults suit a first run.
6. Press <kbd>Ctrl</kbd>+<kbd>Enter</kbd> or <kbd>F4</kbd> (**Start attack**, or `▶ Start` on the view strip). <kbd>F5</kbd> does not start a Ritual on purpose: it is Recast's cast key. If the target is out of scope, a confirmation names `scheme://host:port` with **Cancel** selected; an excluded host is refused. Starting a tab that already has results asks before replacing them.
7. Ritual switches to **Results** and fills the table. While it runs, <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>M</kbd> (or <kbd>Alt</kbd>+<kbd>P</kbd>, `⏸ Pause`) pauses and resumes, and <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>K</kbd> (or <kbd>Alt</kbd>+<kbd>K</kbd>, `■ Cancel`) cancels. <kbd>Esc</kbd> never cancels a Ritual. It keeps running while you use other tools; quitting HEXE asks first.

Tabs work as in Recast: <kbd>Ctrl</kbd>+<kbd>N</kbd> new, <kbd>Ctrl</kbd>+<kbd>W</kbd> close, <kbd>F2</kbd> rename, <kbd>Ctrl</kbd>+<kbd>.</kbd> / <kbd>Ctrl</kbd>+<kbd>,</kbd> next and previous. Palette `Go to Ritual, new item` opens a blank tab. The four views also have palette entries (`Show Ritual positions`, `Show Ritual payloads`, `Show Ritual options`, `Show Ritual results`).

## Result

The Results table shows the baseline row (the request unchanged) and one row per value, with status, length, words, lines, a mark for how far each response differs from the baseline, and whether the value came back in the response. Select a row to read its request and response below the table. Every request is also recorded in Traffic › `all` with source Ritual.

Ritual tabs, their setup and their results last for the session only; they are not saved with the project. The requests stay in history.

## Next

- [Read Ritual results](/docs/guides/requests/ritual-results)
- [Choose Ritual payloads](/docs/guides/requests/ritual-payloads)
- [Reveal insertion points](/docs/guides/requests/insertion-points)

<!-- covers: ritual.send_to, ritual.go_new, ritual.tabs, ritual.edit_target, ritual.views, ritual.points.*, ritual.payload.simple_list, ritual.start, ritual.scope_confirm, ritual.replace_confirm, ritual.pause, ritual.cancel, ritual.background, ritual.history -->
