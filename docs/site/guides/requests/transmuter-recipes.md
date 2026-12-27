---
title: Build a Transmuter recipe
description: Chain operations in Transmuter's recipe view, edit their arguments, save and share the recipe.
sidebar:
  order: 110
---

You will build a three-step recipe in Transmuter's recipe view that decodes a value, changes it and encodes it again, then save it so you can reuse it in Ritual, Casts and checks.

![The recipe view with three panes: Operations on the left (a search for "base64 encode"), the Recipe in the middle with three steps, 1 Base64 decode, 2 Find & replace (expanded, Find light, Replace dark, with checkboxes Regex, Match case, Whole word, Global, Multiline, Dot matches all, Extended) and 3 Base64 encode, and on the right Input eyJ0aGVtZSI6ImxpZ2h0In0= and Output eyJ0aGVtZSI6ImRhcmsifQ==. The top bar reads "recipe · Untitled •" and "payload-safe".](../../assets/shots/req-recipe.svg)

## Before you start

- Nothing beyond HEXE. The steps use the example project's `prefs` cookie value, `eyJ0aGVtZSI6ImxpZ2h0In0=`, which is Base64 for `{"theme":"light"}`.

## Steps

1. Open the palette (<kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>P</kbd>) and run `Transmuter: Recipe view`, or click the `recipe` chip in Transmuter. **Operations** is on the left bar (from 100 columns), your favourites first; **Recipe** is beside **Input** over **Output**. On narrower terminals `+ add step…` opens Operations as an overlay. `← Places` puts the places back on the bar, `Add step…` brings Operations again.
2. Put the value in **Input**: click it and paste `eyJ0aGVtZSI6ImxpZ2h0In0=`. Send to Transmuter while this view is shown fills Input too.

   ![The empty recipe view: the Operations catalog on the left bar with 146 operations, 12 favourites first and then groups Text, Encoding and more, an empty Recipe pane saying "No steps yet · Drag or double-click an operation", and Input holding eyJ0aGVtZSI6ImxpZ2h0In0=.](../../assets/shots/req-recipe-view.svg)

3. Drag an operation from **Operations** into the recipe: a row says which step it becomes. Or add it by keyboard: run `Add step…`, type to search (titles, other names, ids and help lines), here `base64 decode`, and press <kbd>Enter</kbd>. The step is added after the selected step and Output updates at once. Press <kbd>Esc</kbd> to clear the search, then add `find & replace` and `base64 encode` the same way. A double click adds an operation too, and the palette's `Transmuter: Add step: <name>` does the same; `Describe operation` shows the highlighted operation's help.
4. Click the title of step 2, `Find & replace` (or press <kbd>Enter</kbd> on it), to open its arguments. Type `light` in **Find**, press <kbd>Tab</kbd>, type `dark` in **Replace**. Output now reads `eyJ0aGVtZSI6ImRhcmsifQ==`. In the argument form, <kbd>Enter</kbd> is done, <kbd>Esc</kbd> reverts, <kbd>Tab</kbd> / <kbd>Shift</kbd>+<kbd>Tab</kbd> move between fields, <kbd>Space</kbd> toggles a checkbox, <kbd>Left</kbd> / <kbd>Right</kbd> cycle a choice, <kbd>Up</kbd> / <kbd>Down</kbd> step a number.
5. Click the `save` chip. In **Save recipe as**, give a **Name** and an optional **Description** and press <kbd>Enter</kbd>. The recipe is written to `recipes/<slug>.toml` next to your `config.toml`, here `prefs-theme-dark.toml`.

   ![The Save recipe as dialog: Name "Prefs theme dark", an empty Description, the note "Saved to the library as prefs-theme-dark.toml" and Save and Cancel buttons.](../../assets/shots/req-recipe-save.svg)

### Working with steps

Each step row reads `≡ N [x] ✓ <title> <summary> <size> ✕`, and the line under it (`→ …`) shows the start of what the step made. Click that line to read the whole value in Output; click it again to go back to the final output. The recipe actions have no default keys; run them from the palette (search `Transmuter: …`), the Space menu of the step list, the hint bar or the mouse, or bind your own keys in [the keymap](/docs/guides/workspace/keymap).

| Action | What it does |
|---|---|
| Drag a step up or down, `Move step up` / `Move step down` | Reorders steps. A row shows where it lands; <kbd>Esc</kbd> cancels. |
| Drag a step out of the recipe | Removes it (undo brings it back). |
| `★` on an operation, `Add or remove favourite operation` | Lists the operation first, or no longer. Saved as `[transmutations] favourites` in `config.toml`. |
| `[x]`, `Turn step on or off` | Skips a step without deleting it. |
| `✕`, `Delete step` | Deletes the step (undo brings it back). `Duplicate step` copies it. |
| `Preview step output` | Shows Output after the selected step (as a click on its `→` line does); `final` returns to the end result. In a previewed Fork or Subsection, `Next branch` / `Previous branch` step through its pieces. |
| `Go to next problem step (error or fill in)` | Jumps to a step with an error or an argument still to fill in. |
| `Go to next step refused in payloads` | Jumps to a step marked `⊘` (see below). |
| `Bake now`, `Turn auto-bake on or off`, `Cancel bake` | Runs the recipe now, switches baking on every change (on by default; `auto-bake off` is suggested when a bake takes over 1 s), or stops a running bake (<kbd>Esc</kbd>). |
| `Undo recipe change`, `Redo recipe change` | Undo and redo, 100 levels. |
| `Change byte format or option` | For a byte argument (a key, an IV), switches its format: hex, Base64, UTF-8, Latin-1, escaped, decimal, binary (the `hex ▾` chip). |
| `reveal` / `hide` (`Reveal or hide secret`), `random` (`Fill with random bytes`) | Shows a masked secret argument; fills a field with random bytes once. |
| Output `text` / `hex` (`Switch output text and hex`), `copy` (`Copy output`), `Use output as input`, `Clear input` | Switches Output's view, copies it (non-UTF-8 bytes become U+FFFD), moves it to Input (undo in Input restores), or empties Input. |

### Operation families

The catalog holds 146 operations in these groups:

| Group | What the operations do |
|---|---|
| `Text` (15) | Find and replace, upper and lower case, filter, sort, unique, reverse, head and tail, split, remove whitespace or null bytes, pad lines, count occurrences, diff. |
| `Encoding` (35) | Base64, Base32, Base58, Base85, URL, hex, charcode, decimal, binary, octal, HTML, Unicode escapes, hex dump, quoted-printable and punycode in both directions; change IP format; defang and fang IPs and URLs. |
| `Formats` (6) | Beautify and minify JSON, XML and SQL. |
| `Compression` (11) | Gzip, raw deflate, zlib, LZ4 and LZMA in both directions; Bzip2 decompress only. |
| `Hashing` (16) | MD5, SHA-1, the SHA-2 family, SHA-3, Keccak, RIPEMD, CRC-32, HMAC, bcrypt, scrypt, Argon2. |
| `Extract` (8) | Regular expression, strings, and extracting IPs, emails, domains, URLs and hashes; Magic (guess the layers). |
| `Crypto` (28) | AES, DES, Triple DES and Blowfish encrypt and decrypt, RC4, XOR and XOR brute force, ROT13, ROT47, Atbash, affine, Vigenère, Bacon, rail fence and A1Z26 ciphers, PBKDF2 key derivation, and JWT decode, sign and verify. |
| `Date and time` (5) | From and to UNIX timestamps, translate date formats, Windows FILETIME to and from UNIX. |
| `Public key` (4) | Parse an X.509 certificate or an ASN.1 hex string, PEM to hex, hex to PEM. |
| `Logic` (9) | ADD, SUB, AND, OR, NOT, rotate left and right, bit shift left and right. |
| `Flow` (9) | Fork (run the next steps per piece), Merge, Subsection, Register (regex groups into `$R0`, `$R1`, … for later arguments; `\$R0` is literal), Label, Jump, Conditional Jump, Return, Comment. |
| `Plugins` | Operations added by a loaded extension (`plugin.<id>.<name>`). They run in the recipe view only, unless `[transmutations] plugin_ops_outside_workbench = true`. |

### Library, sharing and other uses

| Action | What it does |
|---|---|
| `open` chip, `Open recipe from library` | Opens a saved recipe (dialog `Open recipe` with a `Filter` field; each row shows the step count and arguments still to fill in). |
| `New recipe` | Starts an empty recipe named `Untitled`. The working recipe is kept for the session only until you save it; `•` after the name marks unsaved changes. |
| `save` chip (`Save recipe`), `Save recipe as`, `Edit recipe name and description` | Saves; saves under a new name; edits the name and description (also a click on the name, or Space menu `recipe details…`). |
| `share` chip (`Copy recipe share string`) | Copies a share string `hexe:transmutation:v1:…` to the clipboard (`Copy` or `Copy with secrets`). |
| `Import recipe (share string or file)` | Takes a share string or a recipe file (`Share string or file`; `~` is your home folder). |
| `Export recipe to file` | Writes the recipe to a file (`Export` or `Export with secrets`). |
| `Reload recipe library` | Rereads `recipes/` after you edited files outside HEXE. |
| `Suggest recipe (Magic)…` | Lists candidate decode chains for Input with a score, a `Crib` field for known plaintext and an `Intensive` checkbox; `[ Insert ]` adds the chosen chain. |
| `Recipe from panels` | Turns the panels view's chain into a new recipe. |
| `Transmute with recipe…` | In any editor, runs the working recipe or a saved one over the selection (or the whole message) and offers to replace the selection, copy, send `To Recast` or `To Transmuter`, or `Open in the recipe view`. Nothing is sent. |

A recipe file is TOML with an `id` (its display name; `name` is accepted too), an optional `description`, and one `[[steps]]` table per step. Arguments are keys next to `op`; `enabled = false` turns a step off:

```toml
id = "Prefs theme dark"

[[steps]]
op = "base64-decode"

[[steps]]
op = "find-replace"
find = "light"
replace = "dark"

[[steps]]
op = "base64-encode"
```

The library is only your own `recipes/` folder; HEXE ships no recipes. Secret arguments (keys, passphrases) are stored in your library file but left out of share strings and exports unless you tick `secrets`, which warns how many secrets go out in clear text. A recipe imported without its secrets loads but does not run until you fill them in.

Saved recipes are used outside this view too: as a `Saved recipe` processing rule in [Ritual payloads](/docs/guides/requests/ritual-payloads), named in a Cast file (`recipe`) to run on each payload, as `Checks with recipe` in the [insertion point menu](/docs/guides/requests/insertion-points), and by name or inline in Scanner check files. In those places a recipe runs with tighter limits (1 MiB output per value, no plugin operations, no slow operations such as PBKDF2, bcrypt, scrypt, Argon2 or XOR brute force). A step that would be refused there is marked `⊘`; a recipe with none shows `payload-safe`. In the recipe view a step may produce up to 64 MiB.

## Result

Output shows the recipe's end result, `eyJ0aGVtZSI6ImRhcmsifQ==`, and the recipe is in your library, ready to open again, share, or use as a processing rule.

## Next

- [Choose Ritual payloads](/docs/guides/requests/ritual-payloads)
- [Convert a value with Transmuter](/docs/guides/requests/transmuter)

<!-- covers: recipe.* -->
