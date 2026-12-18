---
title: Read the Traffic list
description: Open Traffic, read its columns and views, peek at a request and open an exchange.
sidebar:
  order: 30
---

You will find your way around Traffic, the list of every request that went through the proxy: which view you are in, what the columns say, and how to look at one exchange without leaving the list.

![Traffic in the proxy view at 120 columns: the list of the 20 recorded requests with the columns #, Method, Path, Status and Size, row 7 GET /api/v1/users/42 selected, and its request and response beside the list.](../../assets/shots/proxy-traffic.svg)

## Before you start

- Some recorded traffic: browse through the proxy ([Point a browser at the proxy](/docs/guides/proxy/proxy-setup)), or start the [example project](/docs/guides/workspace/example-project) with its 20 recorded requests.

## Steps

1. Press <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>H</kbd> (or <kbd>Ctrl</kbd>+<kbd>G</kbd>, then <kbd>t</kbd>). Traffic opens on the view `proxy`: the requests the proxy recorded, newest first (the newest row on top). The `assets` chip on the context line hides images, styles and fonts; click it to show them.
2. Move with <kbd>↑</kbd> / <kbd>k</kbd> and <kbd>↓</kbd> / <kbd>j</kbd>, <kbd>Home</kbd> / <kbd>g</kbd> and <kbd>End</kbd> / <kbd>G</kbd>, <kbd>PageUp</kbd> and <kbd>PageDown</kbd>. To jump to a request by its number, press <kbd>Space</kbd>, then <kbd>g</kbd> (**Go to request id…**); from another tool this switches to Traffic first.
3. Read the columns. The first column holds markers: `▸` the selected row, `●` a highlight colour, `*` a comment. Then `#`, Method, Host, Path, Status and Size. When there is room, a size bar, Type and Time (how long the exchange took) follow; on a narrow terminal they are dropped from the right first.

   A column whose value is the same on every row shown is folded: it leaves the table and shows as a crumb on the context line. With one host recorded, Host is a crumb such as `127.0.0.1:9000`. Click a crumb to show the column again or copy its value.
4. Press <kbd>Shift</kbd>+<kbd>F6</kbd> (or right-click a header) for **Columns and sort…**. Tick or untick Type, Time, Title, TLS, UTC, Tool and Comment; the last five are off by default.

   ![The column menu over the Traffic list: Sort by #, Reverse sort order Shift+S, Sort by next column s, then the column toggles Type and Time ticked, and Title, TLS, UTC, Tool and Comment unticked.](../../assets/shots/proxy-columns.svg)

   *The column menu sorts and shows or hides columns.*
5. Sort: press <kbd>s</kbd> for the next sortable column, <kbd>Shift</kbd>+<kbd>S</kbd> to reverse, or click a header (again on the same header reverses). `#`, Host, Method, URL, Status, Length, MIME, Title, Time (UTC), Took and Tool can be sorted; TLS and Comment cannot.
6. Press <kbd>Alt</kbd>+<kbd>V</kbd> to switch the view: `all` is the [Logger](/docs/guides/proxy/logger) (requests from every tool), `proxy` the proxy's own requests, `sockets` the [WebSocket messages](/docs/guides/proxy/websockets). You can also click a view name on the context line.

   ![The view menu open over Traffic: all, proxy (ticked, Ctrl+Shift+H) and sockets (Ctrl+Shift+W).](../../assets/shots/proxy-views.svg)

   *The three views of Traffic.*
7. Press <kbd>v</kbd> to peek at the selected request: a pane under the list shows the request above its response (side by side from 110 columns), while the list keeps the focus. Move through the list and the peek follows. Its header gives `#id · source · time`, the response size and time, and the switch `brief  raw`. Press <kbd>v</kbd> again to close it.

   ![Traffic at 96 columns with the peek open under the list. Row 7 is selected; the peek header reads "#7 · proxy", 418 B, 0 ms and "brief raw"; it shows the request line, the Cookie header, a fold line "+4 Host · User-Agent · Accept · Proxy-Connection" and the response headers.](../../assets/shots/proxy-peek.svg)

   *The peek shows one exchange in short form under the list.*
8. Press <kbd>Enter</kbd> on a row (or double-click it) to open the exchange: see [Read one exchange](/docs/guides/proxy/exchange).

## Result

You can tell which requests were recorded, sort and trim the columns, and look at any of them. How much shows at once depends on the terminal width: under 100 columns one column (the list, or the open exchange); from 100 to 149 columns the list and the exchange side by side; from 150 columns also the rail on the left. Drag the line between the list and the exchange to change the split; it is saved.

New rows never move your selection. While the newest row is selected, the list follows new rows; select another row and it stays put, and an `N new` badge appears: click it, or run **Select newest history item** from the palette, to jump to the newest row. With a long list, a one-cell strip shows the status classes along the whole list; click it to scroll there. The size bar compares each response with the largest one shown.

Traffic is saved with the project in `history.sqlite`, with the raw bytes exactly as they went through. If that file cannot be opened, history is kept in memory for the session and a warning says so.

## Next

- [Filter and search traffic](/docs/guides/proxy/filter-and-search)
- [Act on Traffic rows](/docs/guides/proxy/row-actions)
- [Read one exchange](/docs/guides/proxy/exchange)

<!-- covers: traffic.open, traffic.views, traffic.columns.core, traffic.columns.toggle, traffic.columns.fold, traffic.sizebar_minimap, traffic.sort, traffic.goto_id, traffic.follow, traffic.peek, traffic.levels, traffic.persistence, traffic.navigation -->
