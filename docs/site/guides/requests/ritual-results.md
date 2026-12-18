---
title: Read Ritual results
description: Sort and filter a Ritual's results, find outliers and send a row on to other tools.
sidebar:
  order: 90
---

You will read the results table of a finished Ritual, sort it, narrow it to the rows that matter, and take an interesting row into Recast or Scry.

![The Results view of a finished Ritual of 10 requests, sorted by Length (the header shows Length▲). The baseline row (length 890) stays pinned first; the rows test-1 to test-10 follow with status 200, length 785 or 786, words, lines, a ≠ mark in Δ and an r mark in the signal column. The filter chips differs, refl, outliers, 2xx, 3xx, 4xx, 5xx, error and match sit above the table.](../../assets/shots/req-ritual-results.svg)

## Before you start

- A Ritual that has run, as in [Set up and run a Ritual](/docs/guides/requests/ritual) or [Quick Cast a selection](/docs/guides/requests/quick-cast).

## Steps

1. Read the columns. The progress bar above the table shows how many requests are done (`10/10 · finished`).

   | Column | Meaning |
   |---|---|
   | `#` | Request number; `0` is the baseline, the request sent unchanged. |
   | `Payload` | The value or values sent (shown up to 4,096 bytes). |
   | `Status`, `Length`, `Time`, `Error` | Response status, size in bytes, time taken, and a network error if there was one. |
   | `W`, `L` | Words and lines in the response. |
   | `Δ` | Difference from the baseline: `=` same, `~` close (within 16 bytes or 2 %), `≠` differs, `?` no baseline. |
   | `◆` | Signals: `r` when the value came back in the response, and a mark when a Canary token was hit. |
   | Grep match, extract, Oracle interactions | Shown when you set grep rules or use Oracle payloads ([Choose Ritual payloads](/docs/guides/requests/ritual-payloads)). |

2. Select a row with <kbd>Up</kbd> / <kbd>Down</kbd>. Its request and response appear in read-only editors under the table.
3. Press <kbd>s</kbd> to sort by the next column and <kbd>Shift</kbd>+<kbd>S</kbd> to reverse the order, or click a column header. The palette has one entry per column (`Sort results by length`, …). The baseline row stays first whatever the sort.
4. Click a filter chip to show only some rows: `differs` (from the baseline), `refl` (value reflected or Canary hit), `outliers`, `2xx`, `3xx`, `4xx`, `5xx`, `error`, `match` (grep match), and `hits` (Oracle interactions) when Oracle payloads are used. The palette has them as `Toggle results filter: …`. Press <kbd>x</kbd> to clear every filter. The baseline row passes every filter.
5. Press <kbd>o</kbd> for the next outlier and <kbd>Shift</kbd>+<kbd>O</kbd> for the previous one. An outlier is a row whose status, length or time stands out from the rest of the run; HEXE needs at least 5 rows to tell.
6. Send the selected row on: <kbd>Ctrl</kbd>+<kbd>R</kbd> opens it in Recast, <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>B</kbd> creates a finding from it, and the context menu (<kbd>Shift</kbd>+<kbd>F10</kbd>) also offers **Send to Scry** (request or response) and **Send to Transmuter**.

:::caution[Experimental]
This is not finished. What works today: <kbd>b</kbd> compares the selected row with the baseline row in the Scry comparison overlay, and <kbd>m</kbd> marks a row as A, then another as B, so <kbd>Ctrl</kbd>+<kbd>F12</kbd> compares the two in Scry.
:::

With Oracle payloads and an Oracle backend configured, <kbd>i</kbd> (or a click on a row's interactions cell) opens the Oracle view filtered to that row's payload.

## Result

You see only the rows that differ from the baseline in a way that matters, and you have the interesting ones in Recast, Scry or Findings. The table keeps 200,000 rows; later results are counted and stay in Traffic.

## Next

- [Compare two messages](/docs/guides/requests/scry)
- [Edit and resend a request](/docs/guides/requests/recast)
- [Findings](/docs/guides/analysis/findings)

<!-- covers: ritual.results.* -->
