---
title: Your first ten minutes
description: Open the example project, read recorded traffic, change and resend a request, and find a passive issue.
sidebar:
  order: 20
---

You will open HEXE's example project, find a failed request in the recorded traffic, change a request in Recast and send it, and read an issue that HEXE's passive checks found on their own. Everything happens on your machine: the example project talks only to a demo shop on `127.0.0.1`.

![Recast after the second cast: the request body on the left now reads "qty":-3, the response on the right reads {"ok": true, "items": -3}, and the top line lists attempts 1 and 2, both 201.](../assets/shots/start-first-6.svg)

## Before you start

- HEXE is installed: `hexe --version` prints `hexe 0.3.0` ([Install HEXE](/docs/get-started/install)).
- Your terminal window is at least 100 columns wide. The pictures on this page are 120 columns by 36 rows. In a narrower window the list fills the screen and the request opens with <kbd>Enter</kbd> instead of showing on the right.
- Keys are the defaults. If your terminal does not support the kitty keyboard protocol, some <kbd>Ctrl</kbd>+<kbd>Shift</kbd> keys do not arrive; this page gives the <kbd>Alt</kbd> alternative where one is needed.

The first time you reach some screens, HEXE shows a one-line tip above the bottom line or a small card about the screen. Read it and carry on: the next key you press closes it and still does its job.

## Steps

1. Start HEXE in the example project:

   ```sh
   hexe --example
   ```

   HEXE starts a demo shop (the "Acme demo shop") on `127.0.0.1` and records a browsing session of 20 requests through its own proxy. You land in **Traffic**: the list of recorded requests on the left, the selected one (the newest, `#20`) on the right with its request at the top and its response below. The bottom line reads `Example project · changes are not kept`.

   ![Traffic in the example project: 20 rows from #1 GET / to #20 GET /search?q=shoes, row 20 selected, its request and its HTML response on the right.](../assets/shots/start-first-1.svg)

   *The example project as it opens.*

2. Press <kbd>↑</kbd> and <kbd>↓</kbd> (or <kbd>k</kbd> and <kbd>j</kbd>, or click a row) to move through the list. The right side follows the selection.

3. Find the request that failed. Press <kbd>/</kbd>, type `export` and press <kbd>Enter</kbd>. The top line now reads `/ export` and `1 of 20`, and only row `12 /api/v1/export?fmt=csv&from=2026-01-01` is left. Its response is `HTTP/1.1 500 Internal Server Error` followed by a Python `Traceback`: the server printed its stack trace. That is the first flaw.

   ![Traffic filtered on export: one row, #12, selected; the response on the right starts with HTTP/1.1 500 Internal Server Error and shows a Traceback.](../assets/shots/start-first-2.svg)

   *The filter leaves one request: a 500 with a stack trace.*

4. Press <kbd>Enter</kbd> to open the exchange. The request and the response now share the whole screen, and the top line reads `‹ back`. The whole trace is on screen, down to `ValueError: unsupported range`.

   ![The exchange of #12 opened full width: the request on the left, the 500 response with the full stack trace on the right, ending in ValueError: unsupported range.](../assets/shots/start-first-3.svg)

   *An exchange opened with Enter.*

5. Press <kbd>Esc</kbd> to go back to the list, then <kbd>x</kbd> to clear the filter. The filter is gone, every row is listed again and the newest row, at the top, is selected.

6. Press <kbd>↓</kbd> until row `11 POST /api/v1/cart` is selected (nine times from row 20, at the top). On the right, its body reads `{"sku":"A-1001","qty":3,"coupon":"WELCOME10"}`: the shop takes a quantity from the client.

7. Press <kbd>Ctrl</kbd>+<kbd>R</kbd>. The bottom line confirms `✓ Sent to Recast #1`. Nothing has been sent to the shop: Recast holds a copy for you to change.

8. Press <kbd>Ctrl</kbd>+<kbd>G</kbd>, then <kbd>r</kbd>. <kbd>Ctrl</kbd>+<kbd>G</kbd> opens the navigation menu and <kbd>r</kbd> picks **Recast** in it. Recast shows the cart request on the left, ready to edit, and `No response yet` on the right.

   ![Recast with tab 1 POST /api/v1/cart to http://127.0.0.1, the request on the left with its JSON body on line 10, and No response yet on the right.](../assets/shots/start-first-4.svg)

   *The request in Recast, not sent yet.*

9. Press <kbd>Ctrl</kbd>+<kbd>Space</kbd> (or <kbd>F5</kbd>) to cast the request: Recast sends it as it is. The top line reads `attempts 1 201` and the response is `HTTP/1.1 201 Created` with the body `{"ok": true, "items": 3}`.

   ![Recast after the first cast: attempts 1 201 at the top right, the response 201 Created with body {"ok": true, "items": 3}.](../assets/shots/start-first-5.svg)

   *The first cast: the normal answer.*

10. Ask for a negative quantity. Click just before the `3` after `"qty":` on line 10 (or move the cursor there with the arrow keys) and type `-`, so the body reads `"qty":-3`. Press <kbd>Ctrl</kbd>+<kbd>Space</kbd> again. Recast fixes `Content-Length` for you (the pane title says `auto length`) and sends. The top line now lists two attempts, `1 201  2 201`, and the response body is `{"ok": true, "items": -3}`: the shop accepted minus three items. That is the second flaw. (The picture at the top of this page shows this screen.)

11. Look at what HEXE found without sending anything. Press <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>S</kbd> (or <kbd>Alt</kbd>+<kbd>Shift</kbd>+<kbd>S</kbd>) to go to the Scanner, shown as **Jobs › scans**. `Scan tasks` on the left is empty (`No scans yet`), but `Issues (4)` on the right already lists four issues. The `P` in the `s` column means a passive check found it in the recorded traffic.

12. Press <kbd>Tab</kbd> to move into `Issues`, then <kbd>↑</kbd> until its title reads `Issues (4) · Error text in a response`. `Issue detail` below shows the evidence: the 500 response of step 3, with the cursor on the `Traceback` line.

    ![Jobs › scans: Issues (4) with Error text in a response, Referrer-Policy missing or weak, Software version disclosed and Input reflected: q; the issue detail below shows the 500 response with its traceback.](../assets/shots/start-first-7.svg)

    *A passive issue and its evidence.*

13. Press <kbd>Ctrl</kbd>+<kbd>Q</kbd>, then <kbd>Enter</kbd>, to quit. The example project and everything you did in it are discarded; the next `hexe --example` starts fresh.

## Result

You have read recorded traffic, filtered it, opened an exchange, changed a request and sent it twice from Recast, and read a passive issue with its evidence. You found two of the demo shop's flaws: a stack trace in an error response and a negative quantity accepted by the cart.

## Next

- [Learn with the tutorial](/docs/guides/workspace/tutorial): the built-in tutorial covers the same ground and more (the Map, insertion points, an active check, Settings). In the example project press <kbd>Ctrl</kbd>+<kbd>G</kbd>, then <kbd>k</kbd>.
- [A tour of the interface](/docs/get-started/interface-tour)
- [Set up the proxy](/docs/guides/proxy/proxy-setup), to work on a target of your own.

<!-- covers: example.seed, example.shop -->
