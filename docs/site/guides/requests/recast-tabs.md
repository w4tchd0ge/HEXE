---
title: Work with Recast tabs and history
description: Step through a tab's attempts, rename, duplicate, close and reopen Recast tabs.
sidebar:
  order: 20
---

You will step back to an earlier attempt of a Recast tab, give the tab a name, copy it to a new tab and bring back a tab you closed.

![Recast with two tabs: "1 cart qty", renamed, and "2 POST /api/v1/cart", a duplicate that is selected and shows the same request with "qty":2 and no response yet.](../../assets/shots/req-recast-tabs.svg)

## Before you start

- A Recast tab that has been cast at least twice, as in [Edit and resend a request](/docs/guides/requests/recast) (cast once, change a value, cast again).

## Steps

1. Look at the right end of the tab row: `attempts 1 201  2 201` lists every cast of this tab with its status. Press <kbd>Alt</kbd>+<kbd>Left</kbd> (or <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>,</kbd>) to show the previous attempt, <kbd>Alt</kbd>+<kbd>Right</kbd> (or <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>.</kbd>) for the next one, or click an attempt. Request and Response show that attempt's bytes.

   ![Recast showing attempt 1 of the cart tab: the request still has "qty":3 and the response body is {"ok": true, "items": 3}. The tab row lists "attempts 1 201  2 201".](../../assets/shots/req-recast-history.svg)

   If you edit an older attempt, HEXE keeps the attempt as it was and starts a new draft from your edit.
2. Press <kbd>F2</kbd> (or double-click the tab). The **Rename tab** dialog opens with the current title. Type a name of up to 40 characters, for example `cart qty`, and press <kbd>Enter</kbd>.

   ![The Rename tab dialog over Recast, showing the current title POST /api/v1/cart ready to be replaced.](../../assets/shots/req-recast-rename.svg)

3. Press <kbd>Ctrl</kbd>+<kbd>R</kbd> inside Recast. It does not send: it copies the shown request to a new tab (`Duplicate Recast tab`) and selects it. Inside Recast, <kbd>Ctrl</kbd>+<kbd>R</kbd> always duplicates; elsewhere it is Send to Recast.
4. Move between tabs with <kbd>Ctrl</kbd>+<kbd>.</kbd> and <kbd>Ctrl</kbd>+<kbd>,</kbd> (or <kbd>Alt</kbd>+<kbd>.</kbd> and <kbd>Alt</kbd>+<kbd>,</kbd>), or click a tab. <kbd>Ctrl</kbd>+<kbd>N</kbd> or `[ + New ]` opens a blank tab.
5. Press <kbd>Shift</kbd>+<kbd>F4</kbd> to open the tab menu by keyboard (also the Space menu row `tab…`). It lists **Rename tab**, **Restore automatic title**, **Duplicate tab**, **Close tab**, **Close other tabs**, **Reopen closed tab** and **New tab**.

   ![The tab menu open over Recast: Rename tab (F2), Restore automatic title (marked "not named by the Apprentice"), Duplicate tab, Close tab (Ctrl+W), Close other tabs, Reopen closed tab (marked "none closed") and New tab (Ctrl+N).](../../assets/shots/req-recast-tabmenu.svg)

6. Press <kbd>Ctrl</kbd>+<kbd>W</kbd> to close the tab (or middle-click it). A tab with unsent edits asks first, and **Cancel** is the default answer.
7. Press <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>T</kbd> (or <kbd>Alt</kbd>+<kbd>Shift</kbd>+<kbd>T</kbd>) to reopen the last closed tab. The last 10 closed tabs are kept, each with its request, target, history and name.

The tab strip marks a tab that is sending with `↻`, a tab whose cast failed with `✗` and a tab with unsent edits with `•`. When the Apprentice gave a tab its title, **Restore automatic title** in the tab menu (or the palette) undoes that.

## Result

You have two named tabs, each with its own request and history, and you know how to get back any of the last ten tabs you close. Tabs and their attempts are saved with the project.

## Next

- [Cast requests as a group](/docs/guides/requests/recast-groups)
- [Change how a request is cast](/docs/guides/requests/cast-settings)

<!-- covers: recast.history, recast.tab.*, recast.title_restore -->
