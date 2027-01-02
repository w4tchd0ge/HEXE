---
title: Act on Traffic rows
description: Highlight, comment, delete, send and copy requests from the Traffic list, one row or many.
sidebar:
  order: 35
---

You will mark the requests that matter in Traffic, with a colour or a comment, and hand them on to other tools, one row at a time or several at once.

![Traffic at 140 columns with rows 8 and 9 highlighted: a coloured dot in the marker column before #8 GET /api/v1/users/1 (403) and #9 GET /api/v1/users/9001 (404), row 9 selected.](../../assets/shots/proxy-mark-1.svg)

## Before you start

- Requests in Traffic: [Read the Traffic list](/docs/guides/proxy/traffic).

## Steps

1. Select a row in Traffic.
2. Press <kbd>h</kbd> to give it the next highlight colour, <kbd>Shift</kbd>+<kbd>H</kbd> for the previous one. The colours are red, orange, yellow, green, cyan, blue, pink, magenta and gray, then none. The marker column shows `●` in that colour. The context menu (right click) has a **Highlight** submenu too.
3. Press <kbd>c</kbd> to write a comment. A small window opens; <kbd>Enter</kbd> starts a new line. Click `[ Save ]` (or press <kbd>Tab</kbd>, then <kbd>Enter</kbd>), or just click outside the window, to save. <kbd>Esc</kbd> closes it and asks first if you changed something. A commented row shows `*` in the marker column, the peek header shows the comment, and the optional Comment column lists it; of a longer comment they show the first line and `+2 lines`.
4. Send the request on. Nothing is sent: the target tool opens with the request loaded.

   | Key | Space menu | Action |
   |---|---|---|
   | <kbd>Ctrl</kbd>+<kbd>R</kbd> | <kbd>r</kbd> | Send to Recast |
   | <kbd>Ctrl</kbd>+<kbd>I</kbd> or <kbd>Alt</kbd>+<kbd>I</kbd> | <kbd>i</kbd> | Send to Ritual |
   | <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>T</kbd> or <kbd>Alt</kbd>+<kbd>Shift</kbd>+<kbd>D</kbd> | <kbd>x</kbd> | Send to Transmuter |
   | <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>B</kbd> or <kbd>Alt</kbd>+<kbd>F</kbd> | <kbd>k</kbd> | Create finding from it |
   | | <kbd>d</kbd> | Send to Scry (request or response) |

   The Space menu opens with <kbd>Space</kbd> in the list. The context menu (right click, <kbd>Shift</kbd>+<kbd>F10</kbd> or <kbd>Alt</kbd>+<kbd>M</kbd>) lists the same entries.
5. Copy it: <kbd>Space</kbd>, then <kbd>y</kbd> (**Copy as…**), and pick **Copy URL**, **Copy as curl command** or **Copy as HTTP request**.
6. Press <kbd>.</kbd> for the pivot popup: every sensible next step for this request, such as related requests, its host or service, and tool runs.
7. To act on several rows, press <kbd>F8</kbd> and choose **Mark rows**. Then <kbd>Space</kbd> marks the row and moves down, <kbd>a</kbd> marks every row shown, <kbd>c</kbd> clears the marks, and <kbd>Enter</kbd> or <kbd>.</kbd> opens `Act on N marked`: the **Highlight** submenu, `Copy N URLs` or `Delete N requests…`. <kbd>Esc</kbd> leaves the mode. At most 500 rows can be marked. Mark rows works in the `proxy` view only.

   ![The Mode menu over Traffic: Insertion points (F9), Mark rows "pick several, act on all", Resize panes, and Intercept "hold requests · now off" (Ctrl+T).](../../assets/shots/proxy-mark-2.svg)

   *F8 opens the Mode menu, where Mark rows starts.*
8. To delete a request, press <kbd>Delete</kbd>. The dialog `Delete history item?` names the request and says it is removed from the project for good. **Cancel** is the default; press <kbd>Delete</kbd> again or <kbd>y</kbd> to delete.

## Result

Highlighted and commented rows stand out in the list and stay with the project. The tools you sent requests to hold them, ready to edit and send. Deleted rows are gone from the project; history is never pruned by itself.

## Next

- [Filter and search traffic](/docs/guides/proxy/filter-and-search)
- [Resend a request with Recast](/docs/guides/requests/recast)

<!-- covers: traffic.highlight, traffic.comment, traffic.delete, traffic.send_to, traffic.copy, traffic.pivot, traffic.mark_rows -->
