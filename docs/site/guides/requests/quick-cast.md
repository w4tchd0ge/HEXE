---
title: Quick Cast a selection
description: Run a saved Cast against selected bytes in one step and read the results.
sidebar:
  order: 50
---

You will select one value in a request, open the Quick Cast menu, run a saved Cast against that value and read the results, without setting up a Ritual by hand.

![The Ritual Results view of a finished Quick Cast named "Quick Cast: Numbers 0–9…": 1,000 of 1,000 requests finished, a pinned baseline row followed by rows for the payloads 0, 1, 2 and so on, each 200 with length, words, lines, a Δ mark against the baseline and the time.](../../assets/shots/req-qc-3.svg)

## Before you start

- A request in an editor: a Recast tab, an opened Traffic exchange or any other request pane. The steps use the example project's `GET /search?q=hexe&sort=name&page=1` (row 6) in Recast.
- Permission to send many requests to the target. A Quick Cast **starts sending at once**; the target must be in scope (an out-of-scope target asks first, an excluded host is refused).

## Steps

1. Select the bytes to vary, or leave the caret where values should go. Here, double-click `hexe` in the request line.
2. Press <kbd>Alt</kbd>+<kbd>;</kbd> for the Space menu. The **Act on q=hexe** column lists `z cast a check…`.

   ![The Space menu over Recast with "Act on q=hexe" in its second column: recast, ritual, pick scan points, "z cast a check…", compare with, transmute, pipe to shell, copy as, make a finding.](../../assets/shots/req-qc-1.svg)

   *The Space menu acts on the selected value.*

3. Press <kbd>z</kbd>. The **Quick Cast** menu opens, titled with the selection and the target (`Quick Cast · 4 bytes: hexe → 127.0.0.1:9000`). The editor's context menu and the palette entry `Quick Cast… (fuzz or scan the selection)` open the same menu.

   ![The Quick Cast menu: under Saved Casts the built-in Casts with their request counts, then New Cast from file…, New Cast…, Ask Apprentice… (off), Checks for param.value · 12, and Transmute with recipe…. The footer says "Enter starts at once · scope checked".](../../assets/shots/req-qc-2.svg)

   *Saved Casts come first; Numbers 0–999 is selected.*

4. Choose a Cast and press <kbd>Enter</kbd>. A new Ritual tab opens on **Results** and starts immediately. Its first row is the **baseline**, the request as it was, so you can compare every other row against it. The run continues in the background if you switch tools.
5. Read the results: <kbd>o</kbd> and <kbd>Shift</kbd>+<kbd>O</kbd> jump to the next and previous outlier, <kbd>Ctrl</kbd>+<kbd>R</kbd> sends the selected row to Recast. Everything else about the table is in [Read Ritual results](/docs/guides/requests/ritual-results).

<video src="/docs/clips/quick-cast.webm" aria-label="In Traffic, row 6 is opened, insertion mode shows the points, Tab moves to the q parameter and Enter opens the Saved Casts menu. The fourth Cast starts a Ritual of 28 requests, which finishes with 2 outliers marked." autoplay loop muted playsinline></video>

### The menu rows

| Row | What it does |
|---|---|
| `Byte range %00–%ff` | Every byte value, URL-encoded (256 requests). |
| `Byte range 0x00–0xff (raw)` | Every byte value, inserted raw (256 requests). |
| `Printable ASCII (0x20–0x7e)` | Each printable ASCII character (95 requests). |
| `Special characters` | A built-in set of punctuation characters (28 requests). |
| `Numbers 0–999` | The decimal numbers 0 to 999 (1,000 requests). |
| `New Cast from file…` | Asks for a file with one value per line and an optional `Save as` name, then runs it. |
| `New Cast…` | Opens the configurator (below). |
| `Ask Apprentice…` | Experimental, needs the Apprentice set up and running: asks it to propose a Cast for the selection. The proposal opens the configurator filled in; nothing runs by itself. |
| `Checks for <context> · N ▸` | Runs one of the Scanner checks that fit the selection's context (for example `param.value`). Palette: `Quick scan the selection`. |

Your own saved Casts appear under `Saved Casts` too.

### Make your own Cast

`New Cast…` (palette `New Cast… (fuzz selection)`) opens the configurator. A preview line shows how many requests it makes and the first and last value.

![The New Cast configurator: Name "Test values", Payloads list, Items value-1,value-2,value-3, Insert replace, Encoding context, Encode none, Save don't save, and the preview "3 requests · first: value-1 · last: value-3", with Run and Cancel buttons.](../../assets/shots/req-qc-new.svg)

| Field | Choices |
|---|---|
| **Payloads** | `bytes` (from, to, step), `numbers` (from, to, step, base `dec` / `hex` / `HEX`, minimum digits), `chars` (one payload per character you type), `list` (comma-separated items), `file` (a file, one payload per line). |
| **Insert** | `replace` the selection, `append` after it, `prepend` before it, or `wrap` it (the same value on both sides). |
| **Encoding** | `context` encodes each value for the spot it goes into (URL form, URL path, JSON string, cookie); `none` inserts it as is. |
| **Encode** | A chain of up to 16 Transmuter transforms applied to every value. |
| **Save** | `don't save` runs it once; `config` saves it to your own library (`<config>/casts/`), `project` to the project (`<project>/casts/`). An existing file is not overwritten unless you confirm. |

A Cast is a small TOML file. HEXE loads the built-in Casts, then `<config>/casts/`, then `<project>/casts/`; a later file with the same `id` replaces an earlier one, and a file it refuses is reported. Unknown keys are refused.

```toml
[cast]
id = "test-values"
name = "Test values"
insert = "replace"
encoding = "context"

[cast.payloads]
kind = "list"
items = ["value-1", "value-2", "value-3"]

[cast.options]
concurrency = 4
delay_ms = 100
```

`[cast.options]` sets the requests in flight and a fixed delay between them (up to 60,000 ms). In a project's `casts/` folder a `file` payload path must be relative and stay inside the folder. A Cast runs as a Ritual with the Single attack type (Mirror for `wrap`).

## Result

A Ritual tab holds one row per value plus the baseline, with outliers marked, and every request is recorded in Traffic with source Ritual.

## Next

- [Read Ritual results](/docs/guides/requests/ritual-results)
- [Reveal insertion points](/docs/guides/requests/insertion-points)
- [Set up and run a Ritual](/docs/guides/requests/ritual)

<!-- covers: quick_cast.* -->
