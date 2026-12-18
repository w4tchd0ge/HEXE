---
title: Use Oracle payloads in requests
description: Insert fresh Oracle payloads into Recast, Ritual and intercepted requests, label them, and turn a callback into a finding.
sidebar:
  order: 32
---

You will put a fresh Oracle payload into a request you are editing, give payloads custom data and notes, send one payload per request from Ritual, and turn a callback into a finding.

![Recast in the example project with the request editor's menu open on GET /api/v1/users/42. The row "Insert Oracle payload" is selected and its submenu offers "Payload" (Ctrl+Shift+Y) and "Payload as URL".](../../assets/shots/tools-oracle-insert.svg)

## Before you start

- Oracle turned on in your own project. See [Catch out-of-band callbacks with Oracle](/docs/guides/tools/oracle). (In the example project the menu is there, but making a payload is refused.)

## Steps

1. Open a request in an editor: Recast, a held request in Intercept, or a Ritual template.
2. Put the caret where the payload goes, or select the text it should replace.
3. Press <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>Y</kbd> (or <kbd>Alt</kbd>+<kbd>c</kbd>). A fresh payload host name is inserted. In an editor this key inserts; everywhere else the same key copies a payload. You can also right-click and choose **Insert Oracle payload ▸ Payload** or **Payload as URL**. In a read-only editor HEXE copies the payload instead and says so.
4. To mark a payload with your own label, open Oracle (<kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>O</kbd>), press <kbd>Shift</kbd>+<kbd>P</kbd> for **Payloads**, then <kbd>n</kbd>. Type up to 16 letters or digits (they are lower-cased); the payload carrying them is copied.
5. In **Payloads**, press <kbd>c</kbd> to add or edit a note on the selected payload, so you remember where you planted it. There is no delete key here on purpose: payloads are evidence.
6. To send a different payload with every request of an attack, open Ritual, go to **Payloads** and set **Type** to `‹ Oracle payloads ›`. Each request gets its own fresh payload, linked to its result row. In the results, press <kbd>i</kbd> on a row to open Oracle filtered to that row's payload. See [Ritual](/docs/guides/requests/ritual).
7. When a callback arrives, select it in the Interactions view and use the context menu or the command palette: **Create finding from this** or **Add as evidence to…**. See [Findings](/docs/guides/analysis/findings).

## Result

Each payload you made is listed in **Payloads** with its note and hit count, and every callback to it shows in Interactions under that payload. A callback you kept is a finding or evidence on one.

:::caution[Experimental]
Scanner checks can make payloads through `{{oast.host}}`, `{{oast.url}}`, `{{oast.payload}}` and `{{oast.id}}` and judge a late callback (the built-in check `oob-interaction` does this when Oracle is on). This works but is not signed off yet. See [Scanner](/docs/guides/analysis/scanner).
:::

## Next

- [Catch out-of-band callbacks with Oracle](/docs/guides/tools/oracle)
- [Ritual](/docs/guides/requests/ritual)

<!-- covers: oracle.insert-payload, oracle.copy-payload-custom, oracle.payload-note, oracle.ritual-payloads, oracle.findings, oracle.scanner-oast -->
