---
title: Choose Ritual payloads
description: Pick an attack type, a payload source, processing rules and run options for a Ritual.
sidebar:
  order: 80
---

You will choose how a Ritual places values into its positions, where the values come from, how each value is changed before it is sent, and how fast and how carefully the requests go out.

![The Payloads view of a Ritual: Type Numbers from 1 to 10, step 1, base decimal, minimum digits 0; under "Processing, in order" one rule, Add prefix "test-"; and the count "10 requests".](../../assets/shots/req-ritual-numbers.svg)

## Before you start

- A Ritual tab with at least one position, as in [Set up and run a Ritual](/docs/guides/requests/ritual).

## Steps

1. In **Positions**, choose the attack type on the `Attack ‹ … ›` row: click the arrows, or use the palette's `Change attack type`.

   | Attack type | How values are placed |
   |---|---|
   | `Single` | One payload set. Each value goes into one position at a time; the other positions keep their original bytes. |
   | `Mirror` | One payload set. Each value goes into every position at once. |
   | `Paired` | One set per position, used in lock-step: the first value of each set together, then the second, and so on. |
   | `Combinations` | One set per position, every combination of their values. |

2. Go to **Payloads** (<kbd>Alt</kbd>+<kbd>Right</kbd>). With several sets, `Set ‹ 1 of N ›` picks which set you are editing and names its position. On the `Type` row, <kbd>Left</kbd> / <kbd>Right</kbd> (or <kbd>Enter</kbd> / <kbd>Space</kbd>) change the payload type:

   | Type | Values it produces |
   |---|---|
   | `Simple list` | The items you type or paste, one per line. |
   | `Wordlist file` | A file read one line per value (lines up to 1 MiB). Named lists can be set up in Settings › Wordlists. |
   | `Numbers` | From, to, step, base (`decimal`, `hex`, `HEX`) and minimum digits. |
   | `Case modification` | Each item you add, in the cases you tick: as is, lowercase, UPPERCASE, Capitalized, First letter up. |
   | `Character blocks` | A base string repeated to growing lengths (min length, max length, step). |
   | `Null payloads` | The unchanged request, sent the number of times you set (`Count`). |
   | `Oracle payloads` | A fresh out-of-band payload for each request, linked back to its result row. Works only with an Oracle backend configured; otherwise the view says `Oracle is off · not configured or not agreed to`. See [Oracle](/docs/guides/tools/oracle). |
   | `Byte range` | Shown read-only. Only a [Quick Cast](/docs/guides/requests/quick-cast) sets it up; it is not in the type list. |

   In lists, <kbd>Del</kbd> removes an item and a paste adds one item per line.
3. Under **Processing, in order**, add rules that change each value before it is placed. Choose the rule kind on the `+ ‹ … ›` row and press <kbd>Enter</kbd>. Rules run top to bottom; <kbd>Shift</kbd>+<kbd>Up</kbd> / <kbd>Shift</kbd>+<kbd>Down</kbd> move a rule and <kbd>Del</kbd> removes it.

   | Rule | What it does to each value |
   |---|---|
   | `Add prefix` / `Add suffix` | Adds text before or after it. |
   | `Match/replace` | Replaces matches of a regular expression. |
   | `Skip if matches` | Drops values that match a regular expression. |
   | `URL-encode all` / `URL-decode` | URL-encodes every byte that is not unreserved, or decodes. |
   | `Base64-encode` / `Base64-decode` | Base64 in either direction. |
   | `HTML-encode` | Encodes HTML special characters. |
   | `Hex-encode` | Lowercase hex. |
   | `MD5 hash` / `SHA-1 hash` / `SHA-256 hash` | Replaces the value with its hash. |
   | `Saved recipe` | Runs a saved Transmuter recipe on the value (output capped at 1 MiB). The menu entry `Add a saved recipe rule` adds one. See [Transmuter recipes](/docs/guides/requests/transmuter-recipes). |

4. Check the `Requests` line. It counts the planned requests before you start (`10 requests`); for a wordlist it says `counted at start`. A Ritual plans 100,000,000 requests at most.
5. Go to **Options** (<kbd>Alt</kbd>+<kbd>Right</kbd>) and adjust what you need.

   ![The Options view: Concurrency 8 at once, Delay none, Timeout 30 s, Retries 3, Retry delay 1 s, an unticked "Also retry POST, PATCH, …", Redirects never, ticked "Fix Content-Length per payload", ticked "Keep connections alive" and "Send the unmodified request first (baseline)", then the Grep match and Grep extract sections.](../../assets/shots/req-ritual-options.svg)

   | Option | Default | Meaning |
   |---|---|---|
   | `Concurrency` | 8 | Requests in flight at once, 1 to 1024. |
   | `Delay` | none | Pause between request starts: `none`, a fixed delay, or random between a minimum and a maximum. |
   | `Timeout` | 30 s | Per attempt. |
   | `Retries`, `Retry delay` | 3, 1 s | Retries after network failures. Only requests safe to repeat (GET, HEAD, PUT, DELETE, …) are resent unless you tick `Also retry POST, PATCH, …`. |
   | `Redirects` | never | Redirect policy; at most 10 redirects per request when followed. |
   | `Fix Content-Length per payload` | on | Rewrites `Content-Length` after inserting each value. |
   | `Keep connections alive` | on | Reuses connections between requests. |
   | `Send the unmodified request first (baseline)` | on | Adds the baseline row that every result is compared with. |
   | `Grep · match` | none | Flags responses that contain a text or match a `/regex/`; `Body only` limits it to the body. |
   | `Grep · extract` | none | Pulls a value into the result row, by `/regex/` group or between a start and an end text (`start|end`); 100 bytes by default, 64 KiB at most. |

6. Start with <kbd>Ctrl</kbd>+<kbd>Enter</kbd> or <kbd>F4</kbd>.

## Result

The Ritual sends one request per planned value combination, with each value processed by your rules, at the pace your options allow. The results arrive in the **Results** view.

## Next

- [Read Ritual results](/docs/guides/requests/ritual-results)
- [Set up and run a Ritual](/docs/guides/requests/ritual)

<!-- covers: ritual.attack.*, ritual.payload.wordlist, ritual.payload.numbers, ritual.payload.case, ritual.payload.char_blocks, ritual.payload.null, ritual.payload.oracle, ritual.payload.bytes, ritual.process.rules, ritual.process.recipe, ritual.options.*, ritual.grep.*, ritual.estimate, recipe.use.ritual -->
