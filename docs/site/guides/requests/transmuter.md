---
title: Convert a value with Transmuter
description: Decode, encode or hash bytes in Transmuter's chained panels.
sidebar:
  order: 100
---

You will send an encoded value from a request to Transmuter, decode it, encode the result another way, and read each step in its own panel.

![Transmuter's panels view with a three-panel chain: Input holds eyJ0aGVtZSI6ImxpZ2h0In0=, Output 1 · Base64 decode shows {"theme":"light"}, and Output 2 · Hex encode shows 7b227468656d65223a226c69676874227d. Each panel has the bar Text, Hex, Decode as, Encode as, Hash with, Smart decode.](../../assets/shots/req-transmuter.svg)

## Before you start

- A request with an encoded value. The steps use the `prefs` cookie of the example project's `POST /api/v1/cart` (row 11), which holds `eyJ0aGVtZSI6ImxpZ2h0In0=`. You can also type or paste into Transmuter directly.

## Steps

1. In a request editor, select the value: double-click `eyJ0aGVtZSI6ImxpZ2h0In0=`.
2. Send it to Transmuter: press <kbd>Alt</kbd>+<kbd>;</kbd> then <kbd>x</kbd> (`transmute…` in the Space menu), use the context menu's **Send to Transmuter**, or press <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>T</kbd> (fallback <kbd>Alt</kbd>+<kbd>Shift</kbd>+<kbd>D</kbd>). Inside Recast, Scry and Transmuter, <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>T</kbd> does something else, so use the menu there. With no selection the whole message is sent. Nothing changes in the request.
3. Press <kbd>Ctrl</kbd>+<kbd>G</kbd> then <kbd>u</kbd> to go to Transmuter (palette `Go to Transmuter (tool 7)`). The value is in **Input**. The view chips at the top switch between `panels` and `recipe`; this page uses `panels`.
4. Press <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>S</kbd> (**Smart decode**). HEXE guesses the encoding layers (URL, HTML, Unicode, hex, Base64, gzip; at most 8 steps, stopping at JSON or a JWT) and decodes them. Here `Output 1 · Base64 decode` shows `{"theme":"light"}`. When nothing fits, a toast says `Nothing to decode · no known encoding`.

   ![Transmuter after Smart decode: Input eyJ0aGVtZSI6ImxpZ2h0In0= and Output 1 · Base64 decode, 17 B, showing {"theme":"light"}.](../../assets/shots/req-transmuter-smart.svg)

5. With Output 1 focused, press <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>E</kbd> (**Encode as**) and pick **Hex encode**. The result appears in `Output 2`. <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>K</kbd> opens **Decode as** and <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>H</kbd> **Hash with**; the same pickers are buttons on each panel's bar.

   ![The Encode as picker open over Output 1, listing URL encode variants, Base64 and Base64url encode with and without padding, Base32 encode, Hex encode, three HTML encode variants, two Unicode escape variants and Hex dump.](../../assets/shots/req-transmuter-picker.svg)

6. Edit any panel and every panel below it is recomputed. Picking a new transform on a panel replaces the panels below it. Press <kbd>Tab</kbd> to move between panels.

### Transforms

Every transform is also a palette entry, `Transmuter: Apply <name>` (for example `Transmuter: Apply Base64 decode`), applied to the focused panel.

| Family | Transforms |
|---|---|
| URL | URL encode (key characters, all non-unreserved, all characters); URL decode, decode form (`+` as space), strict and form strict |
| Base64 | Base64 encode (with or without padding), Base64url encode (with or without padding), Base64 decode (either alphabet, whitespace and missing padding accepted) |
| Base32 | Base32 encode, Base32 decode |
| Hex | Hex encode (lowercase), Hex decode (tolerates whitespace, `:` `,` `-`, `0x` and `\x`), Hex dump (offset, hex and ASCII; display only) |
| HTML | HTML encode (key characters, key plus non-ASCII, all characters), HTML decode (named and numeric, one level) |
| Unicode | Unicode escape (non-ASCII, all characters), Unicode unescape (`\uXXXX`, surrogate pairs, `\u{…}`) |
| Decompress | Gzip decompress, Deflate decompress (zlib, falling back to raw deflate) |
| Hashes | MD5, SHA-1, SHA-256, SHA-512 (lowercase hex) |

More operations (compression, crypto, formats and many more) are in the recipe view: [Build a Transmuter recipe](/docs/guides/requests/transmuter-recipes).

### Panel controls

| Control | What it does |
|---|---|
| Chips `Text` / `Hex` / `JWT`, or <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>T</kbd> inside Transmuter | Shows the panel as editable text (non-UTF-8 bytes as `\xNN`), as a read-only hex dump, or, when the panel holds a JWT, as a JWT view. The JWT view lists the header (`alg`, `typ`, `kid`), the payload, the time claims `iat`, `nbf`, `exp` in UTC (with `expired`), and the signature as hex marked `not verified`, with notes for `alg` `none`, an empty signature and similar. Nothing is verified. |
| `✕` in an output's title, or `Remove transform` | Removes the transform that made this panel and every panel below. |
| Panel menu (<kbd>Shift</kbd>+<kbd>F10</kbd> or right click) | The three pickers, `Smart decode`, `View`, `Remove transform`, `Send to the input` (puts an output's bytes back into Input), cut, copy, paste, select all, `Line wrap` and `Clear Transmuter`. |
| Palette `Transmuter: Clear Transmuter` | Empties Input and removes every transform. |

The Apprentice's recipe cards can also load an input plus a chain into Transmuter (`Loaded N steps into Transmuter · nothing sent`).

## Result

Each step of the conversion is visible in its own panel: `Input`, then `Output 1` to `Output 9` at most (10 panels in all). Copy the panel you need, or send it back to Input to continue from there.

## Next

- [Build a Transmuter recipe](/docs/guides/requests/transmuter-recipes)
- [Compare two messages](/docs/guides/requests/scry)

<!-- covers: transmuter.* -->
