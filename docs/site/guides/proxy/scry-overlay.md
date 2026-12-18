---
title: Compare two responses with the Scry overlay
description: Mark one response as A, show another, and see their differences in an overlay without leaving the tool.
sidebar:
  order: 110
---

You will compare two responses on the spot with the Scry overlay, which opens over the tool you are in, for example the 200 of one user ID against the 403 of another.

![The Scry overlay over Traffic: "Scry · A: Traffic #7 · 200 ↔ B: Traffic #8 · 403", the switches Request, Response, Words, Bytes, Side by side, Unified and "1/7", the summary "7 differences · 6 modified · 1 removed", and the two responses side by side, HTTP/1.1 200 OK with a JSON user record against HTTP/1.1 403 Forbidden with an error body.](../../assets/shots/proxy-scry.svg)

:::caution[Experimental]
This is not finished. What works today: marking a response as A in Traffic or Recast, comparing it with the response shown now or with two marked rows, and every key below. All of its default keys are provisional and may change.
:::

## Before you start

- At least two responses, in Traffic or Recast.

## Steps

1. Show a response: select its row in Traffic (or show it in Recast).
2. Press <kbd>Shift</kbd>+<kbd>F12</kbd> to mark it as A. A toast confirms (`A: <label> · …`). A stays marked while you move around and switch tools. The same key on the same response clears it.
3. Show another response, for example the next row.
4. Press <kbd>Ctrl</kbd>+<kbd>F12</kbd>. The Scry overlay opens with A against the response shown now. Without an A, a toast says `Mark a response as A first`.
5. Read the summary line (how many differences, of which kind, the two sizes) and move between differences with <kbd>n</kbd> and <kbd>Shift</kbd>+<kbd>N</kbd> (also <kbd>]</kbd> and <kbd>[</kbd>).
6. Change what is compared:

   | Key | Does |
   |---|---|
   | <kbd>Tab</kbd> / <kbd>Shift</kbd>+<kbd>Tab</kbd> | Request or Response. |
   | <kbd>b</kbd> | Words or bytes. |
   | <kbd>u</kbd> | Side by side or unified (3 lines of context). |
   | <kbd>d</kbd> | Decoded bodies (de-chunked and decompressed; the summary says `decoded body`) or raw bytes. If a side cannot be decoded or is too large, Scry compares raw bytes and says why. |
   | <kbd>c</kbd> | Adds both messages to the Scry tool (its two item lists). |

7. Scroll with <kbd>↑</kbd> / <kbd>k</kbd>, <kbd>↓</kbd> / <kbd>j</kbd>, <kbd>PageUp</kbd>, <kbd>PageDown</kbd>, <kbd>Home</kbd> / <kbd>g</kbd>, <kbd>End</kbd> / <kbd>G</kbd> or the wheel. Press <kbd>Esc</kbd> to close; A stays marked.

## Result

You see what differs between the two responses, step by step. To forget A, run **Clear Scry anchor A** from the palette.

Scry also compares marked rows of other lists: in Ritual results, mark rows A and B with <kbd>m</kbd>, or press <kbd>b</kbd> to compare the selected result with the baseline; in the Scanner lists, mark two scans or issues with <kbd>m</kbd>. Then press <kbd>Ctrl</kbd>+<kbd>F12</kbd>.

Limits: a side over 8 MiB is refused (`too large to compare`); decoded comparison needs raw sides up to 128 KiB and decoded bodies up to 2 MiB; the unified view shows at most 20 000 rows; side by side needs 100 columns, a narrower terminal stacks the two sides.

## Next

- [Compare two messages in Scry](/docs/guides/requests/scry)
- [Read one exchange](/docs/guides/proxy/exchange)

<!-- covers: scry.* -->
