# Journeys (audit pass 3), before the fixes

Walked by the coordinator in the running app (`hexe-before`, example
project, 120x40, tmux; isolated instance). Counts are key presses on the
shortest path a user who knows the keys can take; a chord counts as one.
Typing the edit itself is not counted. "Place" = a lens or tool the user has
to move to.

Under tmux `Alt+;` must be sent as `M-;` (found later by the conventions pass); in this walk the
status-bar hint `M-; menu` was clicked instead; either way it is counted as one key.

## J1. Traffic entry → Recast → edit → resend → compare the two responses

Start: Traffic, row 6 (`GET /search?q=hexe…`) selected.

| # | Keys | What happens | Count |
|---|---|---|---|
| 1 | `Ctrl+R` | toast `✓ Sent to Recast #1 · Alt+Shift+R show`; stays in Traffic (by design: send-to never switches) | 1 |
| 2 | `Alt+Shift+R` | Recast, request focused, caret 1:1 | 1 |
| 3 | (first visit only) `Esc` | closes the `Tour · Recast` box | (1) |
| 4 | edit | e.g. `Ctrl+→` ×4, type | n |
| 5 | `Ctrl+Space` | cast; response fills; `attempts 1 200` | 1 |
| 6 | `Tab`, `Alt+;`, `d` | response focused → Space ▸ Act ▸ compare with… → `✓ Sent to Comparer #1` | 3 |
| 7 | `Ctrl+G`, `t` | back to Traffic (row 6 still selected: context kept) | 2 |
| 8 | `Tab`, `Tab`, `Alt+;`, `d` | original response → `✓ Sent to Comparer #2` | 4 |
| 9 | `Ctrl+G`, `c` | Comparer; the two newest items are preselected left/right | 2 |
| 10 | `Alt+W` | word diff, `✓ N differences · Alt+→ steps through` | 1 |

**15 keys + the edit, 4 place changes** (Traffic → Recast → Traffic →
Comparer). Nothing has to be copied by hand.

Where context is lost or the screen misleads:

- **J1-a** `compare with…` sends only the focused pane, so comparing "what I
  got now" with "what the proxy saw" is two separate sends from two places
  plus a trip to the Comparer. There is no one-step "compare this attempt
  with the original / the previous attempt" from Recast, although Recast
  keeps every attempt. (Layout/feature question → owner decision.)
- **J1-b** With the request pane focused, `compare with…` silently sends the
  *request*; the menu header says `Act on selection`, not which message.
  First try produced a request-vs-response diff.
- **J1-c** The Space menu and Go menu rows show their run letter only as a
  brighter letter inside the word (`recast`, `ritual`, `compare`,
  `Comparer`): in the plain-text capture, and so without colour, most rows
  have no visible key (only `z`, `d`, `x`, `v`, `,`, `?`, `/`, `;`, `.`
  rows print one).
- **J1-d** While a toast is up (4–8 s) the status bar's right segment has no
  hints, so the clickable `M-; menu` hint is gone exactly after each action.
  A click on its place does nothing and the next letter is typed into the
  editor (`Read-only message`).
- **J1-e** Recast's action bar clips its last button at 120 columns:
  `[ + New ` (capture `recast/120x40__*`).
- **J1-f** The first-visit tour box title renders as `To▲r · Recast` (a
  marker glyph overwrites a title cell).

## J2. Scan result or finding → a request that is ready to send

Start: Jobs › scans, one finished task with one issue (from J3).

Direct path, as the screen offers it:

| # | Keys | What happens |
|---|---|---|
| 1 | `Tab` | Issues pane focused; hint `Enter detail · … · M-F finding` |
| 2 | `Ctrl+R` | toast **`Nothing to send · Alt+Shift+R goes to Recast`** |
| 2' | `.` → last row `Send to Recast  Ctrl+R` (shown enabled) → `Enter` | the same toast; nothing is sent |

The pivot section of that menu offers `→ Send to Ritual` and
`→ Send to Comparer` but no Recast row.

Working detour: `t` (open the scan's requests in Traffic; the list is
filtered to the scan's 4 rows but **no row is selected**, `0/4`), then pick
the evidence row yourself (`End`; nothing marks which of the four is the
issue's evidence), `Ctrl+R`, `Alt+Shift+R` → **4 keys and a guess, 2 place
changes**, against the 2 keys the screen promises.

From a finding (created with `Alt+F` on the issue, then `Ctrl+G` `f`):

- `Ctrl+R` on the finding row: `Nothing to send`.
- `.` pivot: title `Pivot · finding 01a20bba-1a8e-7198-…` (a raw UUID, not
  `F-1`), one row `→ open the finding`, which does nothing useful on the
  Findings list.
- Detail → Evidence row → `Enter` opens the evidence viewer with the exact
  request; `Ctrl+R` there: `Nothing to send`. Its context menu has
  `Show evidence request / response`, `Copy`, `Select all`, nothing that
  sends or opens the exchange in Traffic. The menu is also clipped at the
  right edge (title and chords cut).

**There is no path from a finding to a ready-to-send request** short of
selecting the request text and pasting it into a new Recast tab. This is
the path the owner says matters most.

Other notes on this path:

- **J2-d** A finding created from a scan issue has empty Description, Risk
  and Remediation although the check carries description and remediation
  text.
- **J2-e** The Jobs lens opens on `tools` (empty in the example project)
  after a scan; the scan toast says `Alt+Shift+S watches results`, which
  works, but `Ctrl+G` `j` lands on the wrong view and the Go menu shows
  `Jobs 0` while a scan task exists.
- **J2-f** On a finished scan task the footer still leads with
  `Del cancel`.
- **J2-g** No toast when the scan finishes or finds an issue (watched 7 s
  after `Scanning…`).

## J3. Selected text → Quick Cast

Start: Recast, request focused, caret after `q=hexex`.

| # | Keys | What happens | Count |
|---|---|---|---|
| 1 | `Ctrl+Shift+←` | selects `hexex`; status `1:15 · 5 B sel` | 1 |
| 2 | `Alt+;`, `z` | Space menu header `Act on q=hexex` → `Quick Cast · param.value`, 11 checks, severity on the right | 2 |
| 3 | arrows, `Enter` | runs; toast `Scanning… · Alt+Shift+S watches results` | 1–10 |
| 4 | `Alt+Shift+S` | Jobs › scans: task `✓ … 4/40  1 INFO` and the issue | 1 |

**5 keys to a result with the first check, up to 14 for the last one**
(the menu has no type-to-filter; a letter jumps to the first row starting
with it). Context is kept: the selection is still there when you come back.
Friction: the selection is shown by colour only; the check names are cut
with `…` at 56 columns while the screen has room.

## J4. First launch → tutorial → example project → first request

From `captures/before/capI-keycount.txt` (capture agent, fresh state dir,
no flags): picker `Enter` (Temporary project) → statement `Enter` → Your
terminal `Enter` → Full tutorial `Enter` → `[ Restart ]` `Enter` (5), then
chapters 1–4 (7 + 40 + 10 + 13 keys) and `Ctrl+Space` in chapter 5:
**79 keys to the first sent request.** Chapter 2 alone is 40. The CA and
proxy steps never appear on the Full-tutorial path. Points where the screen
does not name the next key are listed in `captures/before/capI-index.md`.

## Counts to compare after the fixes

| Journey | Before |
|---|---|
| J1 Traffic → Recast → edit → cast → compare | 15 keys + edit, 4 place changes |
| J2 scan issue → ready request (promised path) | fails (`Nothing to send`) |
| J2 scan issue → ready request (detour) | 4 keys + a guess, 2 place changes |
| J2 finding → ready request | not possible |
| J3 selection → Quick Cast result | 5 keys (first check) |
| J4 first launch → first request | 79 keys |
