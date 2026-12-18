---
title: Track input with Canary
description: Place a Canary token in a request and see every place it comes back, in any encoding.
sidebar:
  order: 50
---

You will create a Canary token, send it in a request, and see each request and response that carries it, with the encoding it wore.

![The Canary view after one send: the canary search box with its token, the Forms pane counting 2 raw matches, the Hits table with a request hit and a response hit from Recast, and Hit detail showing the response line where the token comes back.](../../assets/shots/an-canary-4.svg)

A canary is a unique token, `cnry_` followed by ten letters and digits, with a label you choose. HEXE looks for it in every row any tool writes to history (Proxy, Recast, Ritual, Scanner, Apprentice) as the row is stored: in the raw request and response bytes, in each of its match forms. You use it to find out where a value you planted travels: a profile field that turns up on another page, a header that comes back in a later response.

Canary is a view of the Signals lens.

## Steps

1. Press <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>M</kbd> (or <kbd>Alt</kbd>+<kbd>Shift</kbd>+<kbd>M</kbd>) to go to Canary. Inside Ritual, use <kbd>Alt</kbd>+<kbd>Shift</kbd>+<kbd>M</kbd>.
2. Press <kbd>n</kbd>. The `New canary` dialog asks for a label (up to 80 characters). Type one, for example `search box`.

   ![The New canary dialog with the label search box typed in, and the Create and Cancel buttons.](../../assets/shots/an-canary-1.svg)
   *Name the canary after where you will place it.*

3. Press <kbd>Enter</kbd>. HEXE mints the token, arms it with the eight default forms and copies it (`Copied canary token`). <kbd>y</kbd> copies it again later.

   ![The Canaries list with one active canary, cnry_ followed by its ten characters, labelled search box; the Forms pane lists the eight default forms, each with 0 matches.](../../assets/shots/an-canary-2.svg)
   *A new canary: armed, no hits yet.*

4. Paste the token into a request in any tool and send it. In the example project: send row 6 (`GET /search?q=hexe…`) to Recast with <kbd>Ctrl</kbd>+<kbd>R</kbd>, select `hexe` in the request, paste, and cast with <kbd>Ctrl</kbd>+<kbd>Space</kbd>. The demo shop echoes the search term.

   ![Recast with the token in the q parameter of GET /search; the response shows Results for followed by the same token.](../../assets/shots/an-canary-3.svg)
   *The token goes out in the query and comes back in the page.*

5. Press <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>M</kbd> again. The `Hits` table lists one row per place the token was found.
6. Select a hit and press <kbd>Enter</kbd>. `Hit detail` shows that side of the exchange, scrolled to the token, with the matched bytes highlighted. <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>.</kbd> (or <kbd>Alt</kbd>+<kbd>→</kbd>) and <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>,</kbd> (or <kbd>Alt</kbd>+<kbd>←</kbd>) switch between request and response.

## Read the hits

| Column | Meaning |
|---|---|
| `#` | The history row (transaction number) |
| `Source` | The tool that wrote the row: proxy, recast, ritual, scanner, apprentice |
| `Side` | `req` or `resp` |
| `Form` | The encoding the token wore, for example `raw` in the request and `html-entity` in a response |
| `Request` | Method, host and path |
| `Time` | When the row was stored |

The table refreshes twice a second. Its title reads `Hits (N) · src <source>`; the Canaries list title says `Canaries · N new` while there are hits you have not seen. Hit detail shows the first 256 KiB of a message.

In the Hits table:

| Key | Action |
|---|---|
| <kbd>t</kbd> | Cycle the source filter: all, proxy, recast, ritual, scanner, apprentice |
| <kbd>1</kbd> to <kbd>9</kbd> | Hide or show a form (also in the Forms pane, or click the form) |
| <kbd>0</kbd> | Show all forms again |
| <kbd>x</kbd> | Clear the form and source filters |
| <kbd>Ctrl</kbd>+<kbd>R</kbd>, <kbd>Ctrl</kbd>+<kbd>I</kbd> | Send the hit's request to Recast or Ritual (nothing is sent) |
| <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>B</kbd> | Create a finding from the hit |
| <kbd>.</kbd> | Open the pivot menu |

The hit's row menu also has `Show in Traffic` (the exchange in Traffic › all, opened on the hit's side with the token marked) and `Send to Scry`.

## Match forms

The eight default forms are `raw`, `url-encode`, `url-encode-all`, `double-url`, `base64`, `hex`, `html-entity` and `unicode-escape`. The Forms pane shows them for the selected canary, each with its match count.

To match another encoding, focus the Forms pane and press <kbd>a</kbd>. Type a chain such as `base64 -> hex`. Steps are `raw`, `url`, `url-all`, `double-url`, `base64`, `base32`, `hex`, `html`, `unicode` or any Transmuter transform id, so `base64` means the same in both tools. HEXE then sweeps the stored history for the new form without sending anything (`Form added · sweeping history`). A chain it cannot read is refused with `Unrecognised form chain`.

![The Add form dialog over the Canary view with the chain base64 -> hex typed in.](../../assets/shots/an-canary-form.svg)

The digit keys and form toggles only filter the Hits table: matching goes on. A tenth form or later has no digit key; click it. All active canaries together can have at most 10,000 form variants.

## Manage canaries

In the Canaries list:

| Key | Action |
|---|---|
| <kbd>n</kbd> | New canary |
| <kbd>y</kbd> | Copy the token |
| <kbd>F2</kbd> | Rename (relabel) |
| <kbd>Space</kbd> | Activate or deactivate. An inactive canary stops matching new traffic but keeps its hits. |
| <kbd>Delete</kbd> | Delete, after `Delete canary cnry_…?`. Its hits are forgotten. |

Canary definitions live in the project's `canary.toml` (one `[[canary]]` table each, with `id`, `label`, `active` and `match = ["defaults", "base64 -> url-encode"]`), which you can edit by hand. There is no `[canary]` section in `config.toml`. Hits are not stored: HEXE derives them from history.

Canary tokens are not Oracle payloads, and the scanner's `reflect` matcher does not use them.

## Result

The Hits table lists every stored request and response that carries your token, with the tool that sent it and the form it took, and Hit detail shows the exact bytes.

## Next

- [Signals](/docs/guides/analysis/signals): the lens Canary lives in.
- [Record a finding](/docs/guides/analysis/findings) from a hit.

<!-- covers: canary.* -->
