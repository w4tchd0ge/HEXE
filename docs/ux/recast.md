# Recast spec (D1–D5, E4 UI)

Owner: ux-engineer. Status: **signed off at `3cf3dc4`** (§13). The first
review at `5c7e4f9` (built in `4aedbd4`, `929352d`) requested changes
(§12); all fix-now requests are done. This file records Recast as built
and the review decisions. Shared rules live in `shell.md`,
`interaction.md`, `editor.md` and `theme.md`.

Evidence: the twelve `recast_*` snapshots, plus a pty run of the debug
build at 80×24 and 200×60. The run covered Send to Recast from intercept,
`Alt+Shift+R`, F5 send, an edit that forks, `Alt+←`, smart paste of a curl
command, the close-with-edits dialog, the rename dialog, and `+` by mouse.

## 1. What it is

The Recast. Each tab holds one request with a target, the last
response, and a per-tab send history. Nothing is sent until the user
sends (rule 9). History entries are immutable. Editing one makes a
**draft** based on it, and sending the draft appends a new entry.

## 2. Layout

```
 ← Places                           │ Recast ▾ shop.test                                               ← context line: the target (§4)
 / search tabs                      │       ▶ Cast          ‹  1 200   2 401  ›  POST ▾  redirects off  → Ritual      Group…  Cast Settings  + New
 32 tabs · shop.test                │─ Request ─────────── brief  raw  hex ─│─ Response ──────────── raw  render ─
▸  1 POST   /api/login          200 │   1 POST /api/login HTTP/1.1          │   1 HTTP/1.1 401 Unauthorized
   2 GET    /api/cart        ×3 200 │
```

**Redesigned 2026-12-21** (the user's feedback F1–F9, F14 and her pick of the
prototype's "bar on the left"): the tab list is Recast's page on the left
bar (§H), the action row is weighted by use (§A), and each fact is on
screen once: no tab strip, no `3/3`, no size or time in two places.

- `Cols` 50/50, stacking to `Rows` below 80 columns (R10, verified at
  79×24): the `auto` layout, the default. Playtest E3 adds a choice
  (§2.1). Tab order: Request, Response. The context line and the action
  bar are not panes. They are mouse targets, and every capability they
  offer is also a palette action.
- No tab: both panes show empty states
  (Request: `No request yet` · `{recast.send_to} on any message sends it
  here` · `Or paste a request or curl command` · `{recast.tab_new} opens a
  blank request`; a line whose action is unbound is dropped). Going to
  Recast (the navigation menu's `r`, a tab click, `recast.switch_to`) never
  makes a tab: it keeps the tabs, the active one and its cursor (user
  decision 2026-11-27).
  Typing or pasting into Request opens a tab (as built, good).

### 2.1 Recast layout (playtest E3)

**What it is.** How the request and the response share the Recast area,
the Recast half of E3 (the Traffic half: `proxy-history.md` §14). One
choice, `[ui] recast_layout`:

| Layout | Under 80 cells of Recast area | From 80 cells |
|---|---|---|
| `auto` (default) | request above response; under 24 rows as well: one at a time | request │ response |
| `side` ("side by side") | request │ response | request │ response |
| `stacked` | request above response | request above response |
| `single` ("one at a time", PT042-A P14) | one at a time | one at a time |

- Request │ response stays the default (a recorded user decision); the
  width is the Recast area's (the rail is not counted).
- **One at a time** (PT042-A P14, the user: "on small terminal sizes, there
  could be a switch from request to response to save space"): the switch
  and its rules are the message role's, `message-views.md` §4. `side` and
  `stacked` are explicit choices and never switch to it. A cast that goes
  out shows (and focuses) the response, `Sending…` first. Cast Settings
  stands under the message shown, whichever it is.
- **Cast Settings** follows the panes: under the response when stacked,
  and from 182 cells side by side it is the third column (§C.1); `stacked`
  keeps it under the response at every width.
- Changing the layout keeps the tab, the focus, both views and the
  divider's share.

**Choosing it.**
- Palette and keys: `recast.layout_next` ("Recast layout: next", auto →
  side → stacked → single → auto), `recast.layout_auto`,
  `recast.layout_side`, `recast.layout_stacked`, `recast.layout_single`.
  **All ship unbound** (`keybindings.md` §3.11).
  The change shows at once, toasts `Recast layout: stacked`, and is saved as
  `[ui] recast_layout` (the J5 writer, force; a quiet reload follows). In a
  tutorial chapter, the Settings preview or the example project it holds for
  the session and the toast reads `Recast: <layout> · this session`; a failed
  write says `Recast layout not saved · this session only` (warn).
- **Turning the split** (`{layout.split_toggle}`, or `{resize.turn}` in Resize panes) picks
  the other fixed layout: drawn side by side → `stacked`, drawn stacked →
  `side`; it is saved the same way. So the arrangement lives in one key:
  `[layout.recast] orientation` is no longer read or written.
- Mouse: Settings › Display › **Recast layout** (`auto`/`side`/`stacked`/`single`,
  applies at once like every Display row), and the palette by click.
- Node: the `Split "Request | Response"` node carries the layout actions and
  the turn (tree schema below), so help, the palette and the dispatcher see
  them.

**The divider (boundary 0, every layout).**

| Form | Divider | Drag axis | Default | Minimums |
|---|---|---|---|---|
| side by side | the `│` between request and response | columns | 50 / 50 (the left takes the odd cell) | 6 cells of share each (the `│` takes one of the response's) |
| stacked | the response's rule row (its fill, not its title or view switch) | rows | 50 / 50 | 3 rows each |

- **Mouse:** drag the divider; a click on the response rule's title or
  `raw  render` still lands there.
- **Keyboard:** Resize panes (`{mode.resize}`, the Mode menu): arrows move the
  active divider 2 cells (`Shift`: 8), `Tab` the next one (response │ Cast
  Settings when it is open), `0` resets it, `{resize.turn}` turns (a layout
  change); or
  `{layout.pane_grow}` / `{layout.pane_shrink}` grow or shrink the focused
  pane. At a minimum the mode says `at minimum`.
- **Persisted:** the request's share is the first number of `[layout.recast]
  ratio` in every layout (the same share side by side and stacked); Cast
  Settings' share stays the third. A reset removes it.
- **At 80×24:** auto and side are request 40 │ response 39; stacked is the
  request over the response, 10 and 10 rows (the response's rule included).
  At 70×24 `side` gives 35 │ 34 where `auto` stacks. **At 160×45** (rail 17):
  request 71 │ response 70 side by side, 21 / 20 rows stacked.

## 3. Tabs

From 100 cells the tabs are the **tab list** on the left bar (§H); the
context line then names only the target. Under 100 cells, and while `←
Places` shows the places, the context line's item switcher (`Recast ▾`,
`shell.md` L7) names the shown tab and lists the others, as described
here.

- Label: ` <id> <title><marker> `. The title is the request line, cut at
  24 cells, or the user's name for the tab. Markers, one at a time, by
  precedence:

| Marker | Meaning | Style | Mouse |
|---|---|---|---|
| `↻` | sending | `accent` | click on the active tab's glyph cancels |
| `✗` | last send failed | `danger` | (none) |
| `•` | unsent edits | `warn` | (none) |

  The glyphs are the error-toast glyph (`✗`) and the edited glyph shared
  with intercept Pending (`•`). Each is one cell (neutral East Asian
  width).
- **`↻` is static (decision 5: accepted).** The app redraws on demand, and
  an animation would need a steady timer, which costs CPU while idle.
  The state is carried by the glyph, the response title `↻ Sending · Esc
  cancels` and the `Esc cancel` hint. Fold into D2+: while a send is in
  flight, a 1 Hz tick may update an elapsed counter in the response title
  (`↻ Sending 4 s · Esc cancels`), so a slow server does not look like a
  hang. The tick stops when the send ends.
- Mouse: a press on the switcher lists the tabs; `[ + New ]` on the action
  bar opens a blank tab (A.6). **Double-click on the tab renames** in place
  (§12 #5, convention parity). Close, duplicate and rename by right-click
  go to the E3 tab menu.

## 4. Target

- On the context line after the tab: `to` muted, value bold
  (`https://shop.test:443`; the default port stays explicit). Not set:
  `not set · click here to set it` in `warn`.
  Editing turns it into a `[text_input]` field with
  `Enter sets · Esc cancels`, and the panes render unfocused (good). Send
  with no target opens the field and toasts `Set the target first · Enter
  sets it` (good).
- The target is a mouse target; `Ctrl+L` edits it from the keyboard. When
  unset: `not set · Ctrl+L or click to set it`.

## 5. Request and response panes

- Request title: `Request` + position.
  - On history entry k of n: `· k/n` (built, `3/7`).
  - **Draft based on entry k (change):** `· draft (from k/n)`. As built,
    `forked from #k` collides with tab ids, which are also written `#n`
    (`Sent to Recast #3`), and "forked" is code vocabulary. A plain
    draft after history (built: `new`) reads `· draft`.
- Response title (right): `200 OK · 97 B · 87 ms[ · 2 redirects]`, status
  coloured by class. Failed: `✗ Failed · 12 ms` or `✗ Timed out · …`
  (`danger`), and the body shows `Request failed` / the error /
  `Check the target and send again` (good).
  **Change:** sizes use `B` with a thousands separator (`1,234 B`), not
  `bytes`. The editor's status row below says `0/97 B`, and the history
  panes say `KiB`. Exact counts stay, because testers compare lengths.
  QA-15's `5120K B` is the same family and uses the shared formatter.
- **EditorStatus in the bottom border (change; `editor.md` §9 #8, folded
  into D1).** Both panes set `show_status = false` and draw
  `EditorStatus::line()` in the bottom border, like Intercept. That
  returns one content row per pane at 80×24.
- **Wrap on by default (change)** in both panes. At 80×24 each pane is
  38 cells wide, and the pty run showed most response lines clipped with
  `›` (`Content-Type: text/html;charset=u›`, `<html><title>Hello /a</ti›`).
  Message hosts default to wrap on (as is conventional). `Alt+Z` turns it off
  per editor. The widget default stays off (`editor.md` §5).
- While a draft is shown, the response pane keeps the response of the
  entry it was based on. The title drops the time (as built). Fine.

## 6. Bindings (decision 3)

| Action | Default (new in **bold**) | Deliverability | Notes |
|---|---|---|---|
| Cast request | `Ctrl+Space`, `F5` | as before | |
| Cancel sending | `Esc` (via `nav.cancel` while sending) | universal | `recast.cancel` stays unbound. Esc already does it and the `↻` click does too. |
| Next/previous tab | `Ctrl+.`/`Ctrl+,`, `Alt+.`/`Alt+,` | as before | Go around the ends and never leave Recast, from every focus spot (R6, PT042-A). |
| History | `Ctrl+Shift+.`/`,`, `Alt+Shift+.`/`,`, `Alt+→`/`←` | as before | |
| New Recast tab | **`Ctrl+N`** | 0x0E, every terminal | Ctrl+T (the browser key) is Toggle intercept, now global. |
| Close Recast tab | **`Ctrl+W`**, **`Alt+W`** | 0x17. Alt alternate because IDE terminals (VS Code) and some Windows Terminal setups take Ctrl+W | Readline users press Ctrl+W meaning "delete word". With unsent edits that opens the confirm, which defaults to Cancel (§7). Without edits, Reopen is the undo. |
| **Reopen closed tab** (new action `recast.tab_reopen`) | **`Alt+Shift+T`** | `ESC T`, every terminal | Keeps the last 10 closed tabs in memory (request, target, history, name). This is the safety net that makes a one-chord close acceptable. Toast `Closed Recast #3 · Alt+Shift+T reopens` (38). **The reopened tab gets a new id** (decided at sign-off): toast `Reopened Recast #3 as #5`. Ids are never reused, so an older `Sent to Recast #3` toast or log line can never point at a different tab. The tab returns to its old strip position with its name, history and unsent edits, which is what the user recognises it by. |
| Rename Recast tab | **`F2`** | xterm/VTE/kitty deliver F2. macOS laptops need Fn | Plus double-click on the label. |
| Duplicate Recast tab | (palette, E3 tab menu) | | `Ctrl+R` inside Recast already copies the shown request into a new tab. That covers the common case without a new chord. |
| Edit target | **`Ctrl+L`** | 0x0C, every terminal | The browser "address bar" key. The editor does not bind Ctrl+L. Do not confuse it with `Alt+L` (line numbers, `[editor]`). |
| Paste as new Recast tab | (palette) | | Smart paste into a blank tab covers the keyboard path. |

None of these is a Ctrl+Alt+char chord (AltGr-safe), and none is
kitty-only, so the status bar can show all of them. `interaction.md` §3
gains these rows.

## 7. Dialogs

- **Close tab?** (app `Dialog`, as built): body `Recast #1 has unsent
  edits` / request line. Buttons `[ Close tab ] [ Cancel ]`.
  **Change (shell §8, decision 4): default selection is Cancel**, because
  the dialog is destructive. Key line: `Ctrl+W or Y closes it · Esc keeps
  it` (the trigger chord, when there is one, then `Y`).
- **Rename tab** (Recast's own modal): one-line field, `Rename` and
  `Cancel`.
  - **Copy (change):** key line `Enter renames · Esc cancels`, then a
    second muted line `Leave it empty to use the request line`. As built,
    `empty restores` does not say what it restores.
  - **Status bar (change):** a Recast modal is an overlay for the status
    bar. Left `Recast › Rename tab`, no hints. As built it shows
    `^Q quit · ^P palette`, while the app dialog shows none.
  - Field: `text` on `bg`, underlined (good). In `none` colour the
    underline carries it.
- **Paste as new tab** modal: `Paste a curl command or raw request now` /
  `Esc cancels`. **Copy (change):** second line `Use your terminal's paste
  (Ctrl+Shift+V, Shift+Insert)`, because Ctrl+V does not paste in most
  terminals.

## 8. Status-bar hints (decision 7)

| Pane, state | Hints, highest priority first |
|---|---|
| Request (tab open) | `^Space cast` · `M-Right history` · `M-. next tab` · `^N new tab` (`M-Up expand` first while a selection exists) |
| Response | `^Space cast` · `M-Right history` · `M-. next tab` |
| any pane, no tab | `^N new tab` |
| sending | `Esc cancel` · `M-. next tab` (as built) |
| target editing | `Esc cancel` (decided at sign-off). Enter is a typing key in `[text_input]`, and the field itself prints `Enter sets · Esc cancels` on its right, where the eye already is. |
| Rename / Paste modal | none |

As built, the no-tab state shows `^Space cast · M-. next tab`. Both are
dead there, because there is nothing to send and no tab to go to.

## 9. Toasts (decision 6)

| When | Copy |
|---|---|
| Send to Recast from another tool | `Sent to Recast #3 · Alt+Shift+R shows it` (41; 42 with `Ctrl+Shift+R`). As built, `… to go there` is 47 cells with kitty labels and was cut to `go the…` in the pty run. |
| `Ctrl+R` inside Recast | `Sent to Recast #4` (as built; the new tab is shown) |
| Smart paste | `Pasted curl command · Ctrl+Space casts it` / `Pasted request · set the target` / first parse warning (as built, good) |
| Send failed | `Send failed · <first error line>` (Error), **only when the failing tab is not the one on screen**. The response pane already says it in place. A toast on top of that repeats it and pushes the hints off for 8 s. **As built (accepted for now):** a tool cannot tell whether it is the active tool, so the toast is suppressed whenever the failing tab is Recast's *active* tab, even while another tool is shown. A user who sends and switches to Proxy hears nothing until they come back to `✗` on the tab and the error in the pane. Nothing is lost, so this is folded (§13 #2). |
| Cancelled | `Cancelled · POST /api/login` (as built) |
| Close | `Closed Recast #3 · Alt+Shift+T reopens` |
| Reopen | `Reopened Recast #3 as #5` (Success) |
| History ends | `This is the first request sent` / `This is the newest request` (as built) |

## 10. Parity check

| Capability | Keyboard | Mouse |
|---|---|---|
| New / switch tab | Ctrl+N, Alt+. / Alt+, | `+`, label, `‹ ›` |
| Close / reopen | Ctrl+W / Alt+Shift+T | E3 tab menu (fold) |
| Rename | F2 | double-click label |
| Send / cancel | Ctrl+Space, F5 / Esc | (no send button; fold into E3 menu), `↻` and the response title cancel |
| History | Alt+← / Alt+→ | (none). Fold: make the `k/n` in the Request title two click targets `‹ k/n ›`, later |
| Target | Ctrl+L | click the bar |

## 10a. Session templates (L7)

A tab opened from a discovered URL (`Action::SendUrlToRecast`: an ffuf
hit row, Target's Send example request to Recast) gets one muted row
under the context line saying where its request came from:

```
 Recast ▾ 2 GET /admin  to https://192.0.2.10:443
 Template: #1234 GET /account · proxy 12:03 · Cookie, Authorization carried   M-T change
```

- Precedence (user-approved): the user's pick, then the newest
  same-origin (scheme, host, port), in-scope Proxy or Recast request
  (one with `Cookie`/`Authorization` and a 2xx answer first), then the
  ffuf run's own `-H`/`-b`/`-X`, then a bare `GET`. `[target]
  url_template = "plain"` skips history and ffuf.
- The template keeps the headers, swaps the request line for `GET
  <path?query> HTTP/1.1`, sets `Host`, and drops the body, `Content-*`,
  `If-*`, `Range` and hop-by-hop headers. Fresh bytes; history is never
  touched. The connection is pinned to the scanned address (the name only
  in `Host`/SNI; never resolved).
- Narrow rows keep `carried` and `M-T change`: the `proxy 12:03` part
  goes first, then the list shortens to `Cookie +1 carried`, then the
  path is cut with `…`.
- Rows the history recorded under the pinned address (a Recast send of a
  pinned request) count for the name's URL when their own `Host` names
  it; the name must be in scope as well as the address.
- Other texts: `Template: ffuf job #7 · X-Token carried`, `Template: plain
  GET (no session)` (picked), `Template: plain GET · url_template =
  "plain"`, `History for this origin is out of scope · plain request`,
  `History unavailable · plain request`, and the empty state `No history
  for this origin · plain request · browse it to carry your session`
  (no key: nothing to pick; `M-T` toasts that).
- `M-T` (Alt+T, `recast.template_change`) or a click anywhere on the row asks
  the engine for the origin's current candidates (history may have
  grown) and opens a menu: up to 20 rows `#1234 GET /account · Cookie, Auth ·
  200 · proxy 12:03` (the tag, before the time so a narrow menu keeps it, names the headers it carries:
  `Cookie`, `Auth` or both), newest first, the current one ticked, then
  `Plain GET (no session)`. A pick rebuilds the request and target as
  one undoable edit (`Template changed · Ctrl+Z undoes it`); the tab is
  then edited. Nothing is sent (rule 9).
- The toast on opening is the usual `Sent to Recast #N · … shows it`.
  Before the engine is up: `The engine is still starting · try again`.

### L7 UX review (UX CHANGES REQUESTED)
- Notice row: names carried headers, never values. Safe.
- Alt+T: unique in recast context; websocket alt+t is proxy-only.
- Picker fits 80x24 (modal over the request); one undo step.
- Not persisted across restart: accepted (the tab shows as edited).
Fix now:
1. 80x24 row must keep "carried" and the key hint (drop the time first, then shorten the list to "Cookie +1 carried").
2. Replay confirm must say Cookie/Authorization go to every URL ("Send my session (Cookie/Authorization) with each request" + "Real traffic with your session goes to <origin>"); default tick follows url_template.
Should:
3. One key-hint form (M-T) in row, spec and help.
4. Picker tag names headers: "Cookie", "Auth".
5. Test the empty-history Alt+T toast.

Fixed in 9a48d7fb: 1 (`notice_fit`: time, then `Cookie +1
carried`, then the path; snapshot `recast_template_notice_80x24`), 2
(label and `Real traffic with your session goes to https://…` line; tick
follows `url_template`; snapshot `s5_replay_confirm_80x24`), 3 (row and
this spec say `M-T`; the help overlay keeps its shell-wide full-label form
`Alt+T` like every other chord, changing that is a shell decision), 4
(`· Cookie`, `· Auth`, `· Cookie, Auth`), 5
(`alt_t_with_no_history_toasts_how_to_get_some`). QA minors: (a) history
schema v5 adds `entries_host_nocase`, so `host = ? COLLATE NOCASE` uses an
index; (b) rows recorded under the pinned address are queried too and
count when their `Host` names the URL's host (QA's Host-header rule kept;
a missing `Host` does not pass for them).

## 11. Decisions log

1. New Ctrl+N, close Ctrl+W/Alt+W, reopen Alt+Shift+T, rename F2, edit
   target Ctrl+L. Duplicate and paste-as-tab stay palette-only.
2. `↻` static, accepted. Elapsed counter later.
3. Draft wording `draft (from k/n)`. Sizes in `B`.
4. Message hosts wrap by default. EditorStatus sits in the bottom border.
5. Destructive dialogs default to Cancel (`shell.md` §8).

## 12. Review result

**UX CHANGES REQUESTED [D-UI]**

Fix now:
1. Keymap per §6: `recast.tab_new` Ctrl+N, `recast.tab_close` Ctrl+W
   and Alt+W, `recast.tab_rename` F2, `recast.edit_target` Ctrl+L,
   and a new `recast.tab_reopen` (*Reopen closed tab*) on Alt+Shift+T
   with a 10-deep closed-tab stack. Close toast per §9. Note:
   `keymap::tests::debug_cycler_is_gone` asserts that F2 is unbound in
   every chain. Narrow it to the removed debug id.
2. Both panes: `show_status = false` and `EditorStatus::line()` in the
   bottom border. Wrap on by default (§5).
3. Target bar: right-aligned `^L edit`, and unset copy
   `not set · Ctrl+L or click to set it` (§4).
4. Request title `draft (from k/n)` / `draft`, not `forked from #k` /
   `new`. Response sizes `1,234 B` (§5).
5. Double-click a tab label to rename. Active tab uses `selection_fg` (§3).
6. Rename modal copy and second line. The paste modal's terminal-paste
   line. Recast modals clear the status-bar hints like app dialogs (§7).
7. Hints per §8, including the no-tab state.
8. Toast copy per §9 (`shows it`, ≤ 44 cells with kitty labels). No send
   failure toast for the visible tab.
9. Close-with-edits dialog: default Cancel, key line `Ctrl+W or Y closes
   it · Esc keeps it`. This comes from the shared dialog change in
   `shell.md` §8.

Fold into later items:
10. **D2+**: 1 Hz elapsed counter in the in-flight title (§3).
11. **E3**: tab context menu (Rename, Duplicate, Close, Close others,
    Reopen closed tab) and editor menu with Cast request. *Done at
    `3a7a646`. Label `Rename tab` gets the ellipsis (`Rename tab…`,
    `interaction.md` §8 rule 5); fold into J1 with the other ellipsis labels.*
12. **E1**: adaptive hex rows 16/8/4 (`editor.md` §9 #9, still open; a
    binary response in a 38-cell pane needs horizontal scrolling).
13. **Later**: clickable `‹ k/n ›` history steppers in the Request title.

## 13. Sign-off review (`3cf3dc4`)

Evidence: the thirteen `recast_*` snapshots (79×24 stacked, 80×24,
120×40, 100×30 styled, overflow), `ui` snapshots `recast_200x60` and
`recast_empty_*`, `tools/recast/tests.rs`, and the debug build in a
pty at 200×60 and 80×24 (`Ctrl+R` from history, `Ctrl+L`, `Esc`,
`Ctrl+W`, `Alt+Shift+T`).

Requests 1–9 of §12: all done.
- 1 Keymap: `Ctrl+N`, `Ctrl+W`/`Alt+W`, `F2`, `Ctrl+L`,
  `Alt+Shift+T` with a 10-deep stack; close toast seen live.
- 2 Border status in both panes; wrap on
  (`editors_wrap_and_draw_status_in_the_border`).
- 3 `^L edit` right-aligned on the target bar; unset copy.
- 4 `draft (from k/n)` / `draft`; response sizes `1,234 B`.
- 5 Double-click renames; active tab `selection_fg`.
- 6 Rename and paste modal copy; modals clear the hints
  (`Recast › Rename tab │ Intercept off`, no hints).
- 7 Hints per §8, including `^N new tab` with no tab.
- 8 `Sent to Recast #1 · Ctrl+Shift+R shows it` (43 cells with kitty,
  seen live); no failure toast for the visible tab.
- 9 Close-with-edits dialog: Cancel by default, `Ctrl+W or Y closes it
  · Esc keeps it`.

Implementer deviations, decided:
- `Reopened Recast #1 as #3`: **accepted** (§6).
- Target-bar hint is only `Esc cancel`: **accepted** (§8). The bar shows
  the Enter key in place.
- The failure toast is suppressed whenever the failing tab is
  Recast's active tab: **accepted for now, folded** (§9, #2 below).

**UX SIGN-OFF [D-UI]**

Fold into later items (in addition to §12 #10–#13, which stay open):
1. **A6**: `shell.md` §4 rule 5 as widened. The 79×24 stacked layout
   then shows `^Space cast · M-Right history`, like 80×24 (today it
   loses `M-Right history`). `M-. next tab` still does not fit at 80
   columns; the palette, help and the tab strip cover it.
2. **D2+** (with §12 #10): the tool context learns whether its tool is
   on screen (`ToolCx::is_shown()` or similar), so `Send failed · …`
   toasts whenever the failing tab is not what the user sees, including
   from another tool.
3. **PaneSet splitters** (new follow-up, `proxy-history.md` §12 #5): the
   Request | Response splitter with a grip glyph and a session ratio.

---

# Phase Q additions: action bar, groups, Cast Settings (Q0, 2026-11-18)

Brief: `docs/design/lens-shell-additions.md` (design §2–§4, mock 3). Engine
notes: `docs/design/recast-groups.md` (Q3, awaits the user's go; this spec
assumes each recommendation there). Shell-level rules (quick menus, modes,
the header correction) are `shell.md` L18–L25. **User decisions
(2026-11-18) override the brief here:** (a) the brief's selection pane
is named **Cast Settings** (UI text, action titles, the button
`[ Cast Settings ]`, ids `cast_settings.*`); (b) Cast Settings has a small
**options** panel for the current request (HTTP version, follow
redirects); (c) redirects are **not** followed by default: a `3xx` offers
a `follow redirect` control; (d) `[ + New ]` lives in the action bar only
(the context line has no `+`); (e) groups are Q3. **Built:** §A in Q2,
§C/§D in Q4.
Sections below are lettered so other specs can cite them.

## A. Action row [Q2; redesigned 2026-12-21, built]

### A.1 Where it is

One row directly under the context line, full width of the Recast area, on
`bg`. It is not a pane and takes no focus (exactly one focus cue stays).
The context line keeps the target; the row holds the verbs **and the
attempts**. Chrome at 80×24: context line, row, header rule, status line =
4 rows, so content is 20 rows. Rows are hit regions in the hit map.

The user's feedback (2026-12-20): *"the most important buttons are not the
ones which are the easiest to click"*. The row is weighted by how often a
control is used:

```text
       ▶ Cast          ‹  1 200   2 401  ›  POST ▾  redirects off  → Ritual        Group…  Cast Settings  + New
```

### A.2 Controls

| Control | Action | State and copy |
|---|---|---|
| `▶ Cast` | `recast.cast` | The widest control (20 cells, its label in the middle) and the only filled one (`button(false, true)`), at the left edge. It carries no key label (PT042-A P3, the user: "`→ Cast` Button looks very odd with the `^Space` text"); the status bar, help and the palette name the key. Sending: the same block reads `↻ Cancel` (`recast.cancel`). No tab: disabled (`text_disabled`, reverse), a click toasts as the key does. No target: the click opens the target field |
| `[ Follow redirect ]` | `recast.follow_redirect` | §C.10: only while the shown attempt is a `3xx` with a usable `Location` and Follow redirects is off; right beside Cast |
| `[ Cast group ]` | `recast.cast_group` | only when the shown item is in a group. `[ Cast group · at once · 3 ]` in the `at once` mode; `[ Cancel ]` while a group cast runs |
| group chip | `recast.group_mode_menu` | B.3 |
| `‹` · attempts · `›` | `recast.history_prev` · `recast.history_select` · `recast.history_next` | A.5: after the first cast |
| `POST ▾` | `recast.method_menu` | §F: the request's own method (escaped, cut at 8 cells); a click opens the picker |
| `redirects on` / `redirects off` | `cast_settings.follow_redirects` | the tab's Follow redirects switch (§C.10), said as its state; a click flips it |
| `→ Ritual` | `ritual.send_to` | the shown request to Ritual (never sends, rule 9) |
| `Group…` | `recast.group_dialog` | muted, right. B.4 |
| `Cast Settings` | `cast_settings.toggle` | muted, right; **bold + underlined while the pane is open** |
| `+ New` | `recast.tab_new` | muted, right |
| `Tab list` | `recast.tabs_focus` | muted, right, **only while the page is not drawn** (under 100 cells, or after `← Places`): the visible way to the list and its search (§H.5) |

- **Three weights** (the `Toolbar` role's `Weight`, `ui/roles/toolbar.rs`):
  the filled block; plain `text` without a frame for the loop's controls
  (attempts, method, redirects, Ritual); `text_muted` without a frame for
  the rare three at the right. `[ label ]` stays for the two conditional
  buttons (Follow, Cast group), so they stand out while they are offered.
- **Same `Action` as its key, one hit region each, `hovered()` on hover.**
  Every control is a node action of the `Toolbar "Cast bar"` (rule 11): a
  shell that draws no row still has them, and none has a chord of its own.
- **The cast spot (QA-1843).** Cast becomes Cancel in the same cells on
  press, so its double and middle presses do nothing (`dispatch::gesture`
  with `spot`); a later, separate click on Cancel cancels.
- Tokens: `button(false, true)`, `text`, `text_muted`, `http.status_*`,
  `danger`, `warn`, `accent`. No new colour.

### A.3 Give-way (when the row is short)

Controls give way as wholes, the rare ones first; **Cast never drops**.
Order (`bar::rank`): the chip's mode text, the chip's position, the cast
block's padding, `Group…`, `+ New`, `Cast Settings`, `→ Ritual`, `redirects …`, the method, the
attempts' older cells one by one (down to the shown attempt), the chip's
name, `‹ ›`, `[ Follow redirect ]`, the chip, `scope not enforced`, the
shown attempt, `[ Cast group ]`. A dropped control's action stays in the
palette and on its key. The give-way is a pure function of the width
(`toolbar::layout`).

### A.4 Mouse

Click runs; hover lights; a click on empty row does nothing. Every control
is also a palette row.

### A.5 Attempts (beside Cast)

One cell per cast kept in the tab's history, between `‹` (older) and `›`
(newer): ` 1 200 `, the number `text_muted`, the status in its
`http.status_*` colour, bold. **The shown attempt is filled** (its status
colour reversed; reverse video also in 16 colours and `none`), which is
what the old `3/3` said. `✗` is a failed attempt (`danger`), `↻` the one
in flight (`accent`; a click cancels it), `draft` the unsent draft
(`warn`, last). Scry's anchor is ` 2 200 A `. A click on a cell shows
that attempt (`recast.history_select`); `‹ ›` and the history keys step.
At most the newest eight cells are drawn, the shown one always; when the
row is short the oldest cell that is not the shown one goes first.

Each cell is its `ListItem` under `List "Attempts"`, which is a child of
the toolbar (the `Toolbar` role's strip, `Hint::strips`).

**Change marks** (`▎` in the gutter for lines that differ from the captured
request) **[Q3, built]:** a tab keeps `original`, the bytes it was created
from (Send to Recast from a captured request, or a paste: raw request or
curl, as a new tab or into a blank one); a blank `[ + New ]` tab has none,
and tabs saved before Q3 have none, so they never show marks. Under the
lens shell the request editor draws `▎` in `warn` in the gutter's last
column on each line of the **shown** request that differs from `original`
(changed or inserted; a deleted line marks nothing after it; CRLF → LF is a
change; bytes compared as bytes, non-UTF-8 included). The line diff is the
Scry's budgeted Myers (`hexe_core::recast::marks`), computed after an
edit (cached by the shown buffer), never in `render`; over 4 MiB or 100 000
lines it draws none. **Off the UI thread (QA-1847, fix round):** a request
up to 64 KiB is diffed at once; a larger one on a worker (tokio's blocking
pool), one job per tab, and the old marks stay on screen until the new ones
land (a result for a buffer edited meanwhile starts the job for the buffer
shown now). Display only: the bytes are never touched. `original` is saved with the tab (`recast.json` v2). In
`none` and 16 colours the mark is the `▎` glyph itself, not only its colour.

### A.6 `+ New`

`recast.tab_new`. The row's `+ New` is the only `+` (decision d); it gives
way first, and its key and the palette always reach it.

## B. Groups [Q0; Q3 built]

**As built (Q3), on top of the text below** (user decisions 2026-11-18 in
`docs/design/recast-groups.md` win where they differ):

- **Mixed targets are allowed in every mode** (user decision: a group may
  mix targets). `sequence, one connection` keeps one connection per run of
  consecutive items with the same target and opens a new one where the
  target changes; the chip menu then says `one connection per host: a new
  one where the host changes`. `at once` is one connection per item anyway.
  The B.2 sentence "Mixed targets: allowed in separate connections only" is
  superseded.
- `one request` casts the shown item only (through the group path, so it is
  scope-checked and recorded with the group's lineage).
- Every member's target is scope-checked before anything is sent; out of
  scope → `Cast group?` listing each such member as target and path
  (`1 of 3 items is out of scope:` / `  http://shop.test/account`, at most
  four, then `and N more`), `[ Cancel ]` default, `Cast anyway`.
  **`Cast anyway` allows exactly what the confirm showed (QA-1846):** per
  member, its target and path; another member to the same target, or this
  member with another path, asks again. **The scope is checked again on
  each member's rendered request (QA-1845)**, right before it is sent
  (after `{{name}}` values, the cookie jar and the length fix): a captured
  value placed in the path or query can move a request outside a scope
  that limits paths, and such a member stops the cast there with `not sent
  · out of scope as rendered · GET http://…/abc123/panel`; later members
  show `not sent · <member> is out of scope as rendered`; nothing is sent
  for them. Under `at once` every member is rendered and checked first, so
  one refusal sends none. A single `[ Cast ]` still has no scope check
  (unchanged here; design note §11.1).
- Group members keep their own Cast Settings options; a group cast never
  follows redirects (`follow redirect` does, by hand, per item); `sequence,
  one connection` and `at once` go over HTTP/1.1, `separate connections`
  honours each item's HTTP version.
- History rows: `ToolSource::Recast`, `session_id = recast-group:<uuid>`
  shared by one cast, `origin_ref = recast/group:<gid>/cast:<n>/member:<tab>`.
- Keys: `recast.cast_group` `shift+f5` / `f17` (`f17` is what legacy
  terminals send for `shift+f5`; Q0 wrote F18 by mistake),
  `recast.group_dialog` `ctrl+f5`, both `# provisional`; new ids without a
  chord: `recast.group_mode_menu`, `recast.group_rename`,
  `recast.group_delete`, `recast.group_marked`.
- The dialog: `Tab`/`Shift+Tab` fields, `↑/↓` rows, `Shift+↑/↓`
  (`Shift+K/J`) reorder, `Delete` removes from the working copy, `Space`/`←`/`→`
  cycle Mode, Cookies and Where, `Enter` the default button, `Esc` cancels;
  every row and button is clickable. `[ Remove this item ]` removes the
  selected item at once. Captures show as `name  where expression ✕` (✕
  removes).
- Mark rows: Recast's items take marks (`space` marks the shown item and
  shows the next; a marked item reads `+` before its name in the
  switcher); `Act on N marked` → `Group N items…` opens state 1 for them
  in bench order.
- The status line names the group (`Recast › login flow · 3 of 3`) while
  the shown item is in one (the context line's `position`, read by
  `status_bar::lens_left` for a tool with no lens); a Recast dialog shows
  its own title as before.
- **Built in the fix round:** collapsing a heading (`▼`/`▶`, B.5), the
  bench's right-click menu (B.5), the per-member cookie switch in the dialog
  (B.4), the live keys in the dialog's footer (B.4), `[ Delete group ]` on
  its own row away from `[ Done ]` (B.4), the truth beside `at once, single
  packet` (B.2).
- **Not built** (follow-ups): the `Recast groups need a newer hexe` toast (a
  newer file shows the existing too-new toast).
- **Built (2026-11-20 follow-up):** the request editor's `{{name}}`
  highlighting. Under the lens shell, in a tab that is a group member, every
  placeholder the cast would substitute (the interpolation's own rule:
  one line, at most 128 bytes, valid UTF-8, no nested `{{`; core
  `send::placeholders`) is an editor mark that never changes bytes:
  underlined `info` when an earlier member of a sequence captures it (or it
  is a seeded `target.*` name), bold underlined `warn` when not (core
  `recast::var_state`, the same rule as the cast's check). Underline is the
  non-colour cue of a placeholder, bold of a problem. With the caret on a
  `warn` one the status line says why: `! no item captures csrf`, `! no
  earlier item captures csrf`, `! {{csrf}} not available at once`, `! one
  request · {{csrf}} sent as written` (shortest form `! csrf: no
  capture` / `not yet` / `at once` / `one request`). Names are escaped and
  cut to 24 cells; an unterminated `{{csrf` is no placeholder. Recomputed
  with the change marks once per edit or group change (never in render),
  scanning at most 1 MiB and 1024 placeholders. The marks are kept apart
  from the editor's overlays, so the insertion reveal never erases them.

### B.1 The model in user terms

A **group** is an ordered set of Recast items plus a send mode. An item is in
at most one group (to use a request in two flows, duplicate the item). A
group has a name (`Group 1`, renamed in the dialog; up to 40 cells), up to
16 items, and shares cookies between its items by default. **Nothing is sent
when an item is added to a group, moved, reordered or renamed**; only `[ Cast
group ]` sends. Closing an item removes it from its group; a group that loses
its last item is deleted. Groups are saved in the Recast project file
(Q3's design note).

### B.2 The four send modes (the brief's words, in this order)

| Mode | What it does, in one line (chip menu and dialog) |
|---|---|
| `one request` | casts the shown item only, like `[ Cast ]` |
| `sequence, one connection` | one after another over one connection; a value captured from one reaches the next |
| `sequence, separate connections` | one after another, a new connection for each; captures still pass |
| `at once, single packet` | all together: each request's last byte is held back and released at the same moment (last-byte sync, HTTP/1.1, one connection each); no value and no cookie can pass between items (no cookie jar at all, not even an earlier cast's) |

The default for a new group is `sequence, one connection`. **The mode keeps
the user's name, `at once, single packet`, and the truth stands beside it
everywhere it is shown or chosen** (fix round): the chip menu row is
followed by two muted rows `last byte held, then sent together` and
`HTTP/1.1, one connection each`; the dialog's Mode field (both states) has
the line `last byte held, then sent together · HTTP/1.1, one connection
each` under it (fix round QA-1923: the note gives way in whole parts — the
two parts on two rows when one row is too narrow, a part that fits nowhere
left out, never cut at the frame); the mode toast ends with it (`GroupMode::note`). Nothing
in the UI says "one TCP packet" or "HTTP/2" (design note §8; whether to
rename the mode is the user's call). Mixed targets: see "As built" above.

### B.3 The group chip

`group login flow · 3 of 3 · sequence, one connection ▾` (`group` and
punctuation `text_muted`, values `text`): the group's name, the shown item's
position among its members, the mode. Not in a group: no chip. A click or
`recast.group_mode_menu` opens a menu of the four modes (the current one
ticked), a separator, `Rename group…`, `Group…`. Choosing a mode changes it
for the group (saved). Chip states: normal; `casting 2 of 3 ↻` (accent) while
a cast runs; `✗ /account uses {{csrf}}: not available at once` (`danger`)
when the mode cannot run the members; `1 item has no target` (`warn`).

### B.4 The `[ Group… ]` dialog

A modal form, ` Group `, `surface`, thick `border_focus` frame, centred;
`Tab` / `Shift+Tab` between fields, `Enter` on a button runs it, `Esc`
cancels, mouse as every dialog. Width `min(W − 4, 66)`.

State 1, the shown item is **not** in a group:

```
┏ Group ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┓
┃                                                        ┃
┃▸ Add /search to   login flow ▾                         ┃
┃                   New group…                           ┃
┃                                                        ┃
┃  Nothing is sent. [ Add ]  [ Cancel ]                  ┃
┗━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┛
```

The `Add to` dropdown lists existing groups and `New group…`; choosing New
reveals `Name` (default `Group N`) and `Mode` (default `sequence, one
connection`). `[ Add ]` is the default.

State 2, the shown item **is** in a group:

```
┏ Group ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┓
┃ Name        login flow                                         ┃
┃ Mode        sequence, one connection ▾    Cookies shared  on   ┃
┃                                                                ┃
┃ Items                                      Captures            ┃
┃   1 /login                                 csrf  json $.csrf   ┃
┃   2 /account                       in scope                    ┃
┃▸  3 /search                                                    ┃
┃                                                                ┃
┃ Cookies for /search  on                                        ┃
┃ Sh-Up/Sh-Down reorder · Del removes · [ + Capture ]            ┃
┃                                                                ┃
┃ [ Done ]  [ Cancel ]                                           ┃
┃ [ Remove this item ]  [ Delete group ]                         ┃
┗━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┛
```

- Items list: reorder and remove are keymap actions in their own context
  `[recast_group]` (chain `recast_group > recast`, `text_input > recast`
  while a field is typed in, so `Delete` edits text there):
  `recast.group_member_up` `shift+up`, `recast.group_member_down`
  `shift+down`, `recast.group_member_remove` `delete` (provisional). **The
  footer reads them from the live keymap** (`group::items_hint`; an unbound
  one is left out). Click selects, drag is not offered. Each
  row shows `in scope` / `out of scope` (`warn`, with the reason in the
  status line) and `no target` (`warn`).
- **Captures** are per item (the item that *produces* the value): `name ·
  from header / json / regex · expression`, added with `[ + Capture ]` (a
  small form: Name `[A-Za-z0-9_.-]`, Where `header | json | regex`,
  Expression; errors under the field, e.g. `regex does not compile at 4`).
  A later item reads it as `{{name}}` in its bytes; the request editor
  highlights `{{name}}` that names a group capture and warns `no item
  captures csrf` otherwise. **Added by Q0:** the brief's dialog list omits
  capture editing, but acceptance 6 (a captured value reaches the second item)
  needs a way to define one.
- `Cookies for <item>  on|off` under the list: the selected item's own use
  of the group's cookie jar (the engine's per-step `use_cookie_jar`; `(cookies
  not shared)` when the group's switch is off); `Space`/`Enter`/click flips
  it; `[ Done ]` applies it.
- Buttons: `[ Done ]` default (applies the edits) and `[ Cancel ]`
  (discards) on one row; **on the row under them**, `[ Remove this item ]`
  (from the group, no confirm: nothing is lost) and `[ Delete group ]`
  (confirm, Cancel default: `Delete group login flow? 3 items stay open.`),
  so `[ Delete group ]` is never beside the default. Tab order: `Done`,
  `Cancel`, `Remove this item`, `Delete group`.
- **From Mark rows** (`shell.md` L22): `Group…` with N marked items opens
  state 1 with `Group 3 items` and the items in bench order. Items already in
  another group: `2 of 3 are in other groups; they move here.` and `[ Add ]`
  becomes `[ Move and add ]`.
- Errors and limits: `A group holds up to 16 items`; `Items use different
  hosts · one connection needs one host` (on Mode, not blocking `[ Done ]`
  until a cast); an empty name falls back to `Group N`; a regex that does not
  compile blocks `[ Done ]` with the message on that capture.
- **A read the mode cannot serve** (fix round QA-1920), computed on the
  dialog's working copy (Mode and order as shown, before `[ Done ]`): the
  item's row gets `✗` (`danger`) before its scope word, and the line under
  `[ + Capture ]` reads `✗ /item uses {{tok}}: not available at once` (or
  `…: no earlier item captures it` in a sequence), `danger`, taking that row
  from the mixed-hosts note. `[ Cast group ]` refuses with the same words
  and sends nothing.

### B.5 Groups in the switcher

**As built (`docs/design/lens-shell-bench-statsbar.md` Part 1):** the rail's
Bench is one row per tool, so a group no longer draws as a heading with
member rows there. What the rail tree carried lives in Recast itself:

- `recast.group_collapse` (`ctrl+shift+f5`, provisional; palette `Collapse
  or expand group`) folds the shown item's group in the context line's
  switcher to one item, `▶ (3) <item>` (the count first): the shown member
  when it is one of them, else the first member. State is per session.
- **Right-click** on an item in the switcher shows that item and opens its
  menu; under the lens the tab rows are followed by the group rows: `group
  <name>` (muted), `Cast group`, `Rename group…`, `Change mode…`,
  `Collapse`/`Expand`, `Group…`, `Delete group…`, then `item <title>`
  (muted), `Remove from group` (`recast.group_remove_item`). Every row is
  the key's or the dialog's `Action`. An item in no group offers `Add to
  group…`. (QA-2321: there is no second `Ungroup all…` row; `Delete
  group…` is the one row for it.)
- Marking order (Mark rows, `shell.md` L22) is unchanged: ungrouped items
  in tab order, a group at the place of its first member's tab.
- The group itself shows as the bar's chip, the status line (`Recast ›
  login flow · 3 of 3`) and the dialog, at every width.

### B.6 `[ Cast group ]`

1. **Nothing is sent by selecting, adding or opening a dialog.** The button,
   `Shift+F5` and `recast.cast_group` are explicit.
2. **Scope check first, all or nothing** (design note §7): every item's
   target is checked before anything leaves. All in scope: the cast starts.
   Any out of scope: a confirm `Cast group?` lists `2 of 3 items are out of
   scope:` then each as `http://host/path`, `[ Cancel ]` default, `[ Cast
   anyway ]`; nothing is sent per item. The yes covers exactly those members
   as shown; anything else asks again, and the scope is re-checked on each
   rendered request right before it is sent (see "As built"). (A single
   cast gets the same confirm in a separate small item so the two agree,
   design note §11.1.)
3. **Per-item attempts.** Each item records its own attempt in its own
   history, in order, as it lands (the attempts strip updates live; the bench
   counts go up). The chip shows `casting 2 of 3 ↻`. Values pass between items
   with `{{name}}`; a value that is not found stops the cast there: the
   producer keeps its attempt, later items show in their response pane `not
   sent · {{csrf}} not found in /login's response` (muted, not an attempt).
4. **A failure** (connect, TLS, timeout) stops the sequence at that item: its
   failed attempt is recorded, later items show `not sent · /login failed`.
   `Esc` / `[ Cancel ]` cancel the whole cast: finished items keep their
   attempts, the one in flight ends cancelled, later ones show `not sent ·
   cancelled`. A toast `Group cast failed · …` only when the group is not on
   screen.
5. **No redirects are followed** in a group cast (each item's `3xx` is its
   response); the chip menu says `redirects are not followed in a group`
   when an item follows them. All group traffic is HTTP/1.1.
6. `at once, single packet` has **no extra confirm** (the button already
   reads `Cast group · at once · 3`); this supersedes the per-group
   `Race: N parallel` confirm in `keybindings.md` §3.7.

### B.7 Every state with copy

| State | Where | Copy |
|---|---|---|
| no group | bar | no chip, no `[ Cast group ]`; `[ Group… ]` plain |
| group, idle | chip | `group login flow · 3 of 3 · sequence, one connection ▾` |
| item has no target | chip | `1 item has no target` (`warn`); cast refused with `/login has no target` |
| casting | chip, `[ Cancel ]` | `casting 2 of 3 ↻` |
| member not sent | response pane | `Not sent` over `not sent · /login failed` / `· cancelled` / `· {{csrf}} not found in /login's response`, alone: no older response under it and no status on the rule (QA-1924); picking an attempt in the strip shows it |
| group file refused (newer version) | toast | `Recast groups need a newer hexe · file left alone` |
| a member tab closed | chip | the group shrinks; `Closed /search · removed from login flow` toast |
| out of scope | confirm | as B.6.2 |

## C. Cast Settings [Q4, built]

**As built (Q4, 2026-11-19; where this differs from the Q0 text below,
this paragraph wins):** the pane is named **Cast Settings** (decision a;
ids `cast_settings.*`, context `[cast_settings]`). Its rule carries
**four** views: `selection`, `request`, `response` and **`options`**
(decision b, C.10); at widths under ~60 cells the labels read `sel  req
resp  opts`. Code: `tools/cast_settings/` (state, rows, render),
`tools/recast/settings.rs` (Recast's side), core
`hexe_core::transmuter::selection` (layers, encode-back, the selection
transform N4 reuses). Differences from the Q0 text: the two dialogs use
`[text_input]` over `[cast_settings]` (no `[cast_settings_edit]` /
`[transmute_picker]` contexts); Edit decoded is a one-line field (a value
with control characters or line breaks is refused with `use Transmute…`,
so no `Ctrl+Enter` multi-line mode; `Enter`, `alt+enter`/`ctrl+enter` or
`[ Apply ]` apply); Transmute… lists Transmuter's operations (every
parameter variant is its own row, so there is no argument form) but not
saved recipes yet; `decoding…` shows as soon as the worker job starts
(after the 120 ms debounce) rather than 150 ms later; **the gutter between
the response and the pane is real (fix round):** the pane's rule is
`PaneGutter` boundary 1 of Recast (drag it, Resize panes, `Shift+F11` /
`Ctrl+F11` with the pane focused grow / shrink it), saved in
`[layout.recast]` as a third number after the request | response ratio
(the response's share); the pane never gets under its rule and 8 content
rows, the response never under 4. Not dragged, the response takes 55 %
and the pane grows to fit its content up to 60 % of the slot (so `[ Copy
decoded ]` is on screen at 80×24). Under 13 rows the pane is a deck that
takes the response's slot while it has focus, and its rule says so:
`Cast Settings · response · Tab` (the live key that shows the response
again). Edit decoded and Transmute… remember the tab and attempt they were
opened on: Apply on another tab or attempt is refused with `another tab or
attempt is shown · close and select again`, even when the bytes there are
the same (QA-1848). **Opened exchange (Traffic): not wired yet** (the opened-exchange
layout is being changed by U5); the pane's `Send to Recast to edit` button
for read-only requests is built for it. After the U5 merge (gate,
2026-11-19) it is still owed as its own follow-up: Proxy history and the
Logger each need the pane's state, a third slot in their opened-exchange
and exchange-column layouts, the Tab order and `[cast_settings]` chain,
`CastSettingsCmd` routing and the off-thread decode wiring Recast has, and
the ` Cast Settings ` chip on the exchange line; more than a small change.
Re-assessed in the 2026-11-20 follow-up batch and left again: the pane
(`tools::cast_settings::Pane`) already takes a read-only `Subject`
(`request_editable: false`, `options: None`), but its host glue in Recast
(`tools/recast/settings.rs`, ~940 lines: subject, sync and debounce, the
engine decode request and its notice, row/keyboard routing, focus cycle,
`[cast_settings]` chain, the two dialogs, resize) would be needed twice
(Proxy history and Logger) and the opened-exchange render paths gain a
slot each. Recommended as one item that first lifts that glue into a
shared host trait.

A pane to the side with information about the bytes you are looking at, and a
way to change the highlighted bytes through Transmuter's operations. It is a
pane of the Recast view and of any opened exchange. It **reads spans and
writes only through the editor's own edit path** (raw bytes stay
authoritative); decoded values are a view.

### C.1 Placement and sizes

- **Under the response**, as a third pane of the Recast `PaneSet` (order
  Request, Response, Cast Settings = Tab order); **from 182 cells of Recast
  area a third column** to the right of the response (three 60-cell columns
  and two separators; measured on the area, so the rail is not counted:
  200 cells with the rail is the first width that qualifies, and with the
  rail hidden 182 cells already do; gate after the U5 merge). Its own rule:
  `─ Cast Settings ──────── selection  request  response ─`, the active view
  `active_subtab()`, every item a hit target and a palette row
  (`Cast Settings: selection view`).
- Default split under the response: response 55 % / Cast Settings 45 %, each at
  least 5 / 6 content rows; the gutter between them drags and persists in
  `[layout.recast]`. As a third column the three split `request 33 / response
  33 / cast settings 33` of the Recast area.
- Sizes: **80×24** (request 40 │ response 39; the right column 20 rows):
  response 11, Cast Settings 9 (rule + 8). **120×40**: response column 62 wide,
  Cast Settings ≈ 16 rows. **160×45** (mock 3, rail 17): request 71 │
  response 70 (L4: the left takes the odd cell), Cast Settings 70 × ≈ 19
  rows. **200×60**: rail 18, then request, response and
  Cast Settings at 60 each, full height. **60×16**: the Cast Settings is a deck
  tab with the response (one slot; Tab switches), 8 rows.
- Opens with `[ Cast Settings ]` / `Shift+F7`; focus **stays** where it was (no
  focus theft): the user keeps selecting in the editor and watches the
  Cast Settings follow. `Tab` reaches it; the rule then shows `━ ▸ Cast Settings`.
- **Opened exchange (Traffic).** The same pane opens under the exchange's
  response; there is no action bar, so a muted chip ` Cast Settings ` on the
  exchange column's line toggles it (bold + underlined while open;
  `cast_settings.toggle` is the same action). Its buffers are read-only (C.4).

### C.2 Which view shows

Three views on the rule: `selection`, `request`, `response`. **Automatic
until the user picks one**: `selection` while the focused message pane has a
selection, else `request` (the request pane focused or nothing focused) or
`response` (the response pane focused). A click on a view label (or `1` `2`
`3` / `←` `→` in the pane) pins it until the Cast Settings closes.

### C.3 The `selection` view, every row

Labels `text_muted` in a fixed 11-cell column; names in the `name` role
(`http.query_name`, `http.header_name`, `http.cookie_name`), values in the
`string` role (`http.query_value`, `http.cookie_value`); control, bidi and
zero-width characters in any value are drawn as visible `\xNN` / `\u{…}`
escapes (the editor's display model) and long values are cut with `…`.

1. `Selection  12 B · line 1, col 15 · param.value q`: the length of the
   selection in bytes, the position (the editor's `Ln, Col`), and **what the
   bytes are in the insertion taxonomy** (`Context::taxonomy()` plus the
   name) when the selection lies inside one insertion point. Partly inside:
   `partly param.value q`. Inside none: `not an insertion point`. In a
   response: `response body` or `response header Set-Cookie`.
2. `as sent    %3Cscript%3E`: the selected bytes, escaped for display (cap
   200 cells, `…  (412 B)`).
3. **One line per layer HEXE can decode**, through Transmuter's smart
   decode, outermost first: `url-decode  <script>   8 B`, then more layers
   (`base64-decode  …`) as they exist; the last line ends `· nothing left to
   decode`. The deepest layer is the one `▸` marks (the target of Edit
   decoded and Copy decoded); `↑ ↓` or a click picks another layer.
4. A blank row, then `[ Edit decoded ]  [ Transmute… ]  [ Copy decoded ]`
   (C.4–C.6).
5. A blank row, then the overview rows of C.7 (the same rows as the `request`
   view), so the pane stays useful while something is selected.
6. A muted note at the foot, **only in an editable buffer**: `Edit decoded
   changes the request: HEXE encodes it back the same way.`

Narrow panes (under 50 cells): a label sits above its value; the three
buttons wrap onto two rows. The list scrolls (`nav.up/down`, wheel); the
overview rows go below the fold first.

### C.4 Edit decoded

`[ Edit decoded ]` (`cast_settings.edit_decoded`, `e`): opens a small modal over
the Cast Settings, ` Edit decoded `, with the decoded value of the marked layer
in a text field (caret at the end, the field's usual text-entry rules), the
layers it will be encoded back through (`encodes back through url-decode ↔
url-encode`), a **live preview of the bytes that will replace the
selection** (`%3Cb%3E`, escaped for display), and `[ Apply ]` (default) /
`[ Cancel ]`. `Enter` applies (a decoded value with newlines uses
`Ctrl+Enter`), `Esc` cancels.

- **Apply** encodes the value back **through the same layers** (the inverse
  of each decode, innermost first) and replaces the selected bytes as **one
  undoable edit** through the editor's edit path (`Ctrl+Z` undoes it; the tab
  shows `•`). No other byte changes (acceptance 7: `%3Cscript%3E` →
  `<b>` → `%3Cb%3E`). The selection then covers the new bytes.
- **Read-only buffers.** In a read-only request (an opened exchange, a
  history row) the button reads `[ Send to Recast to edit ]`
  (`recast.send_to`): it opens a Recast tab with that request and the same
  span selected, **sends nothing** (rule 9), and there `Edit decoded` is
  live. On a **response** there is no edit button; a muted line says `a
  response cannot be edited`.
- Refusals (button disabled, reason under it, nothing changes): `nothing to
  decode` (no layers; use the editor), `decoded bytes are not text` (binary
  decoded value; use Transmute…), `decoded value is over 4 KiB · use Transmuter`,
  and at Apply, if a layer cannot be inverted exactly, `can't encode back
  through <layer> · pick Transmute… instead`; the dialog stays open.

### C.5 Transmute…

`[ Transmute… ]` (`cast_settings.transmute`, `t`): a **chain picker** for the
selection with a preview (the Transform-selection surface Cauldron N4
reuses; Q4 builds the selection transform once). Layout: a title ` Transmute
selection `; a chain strip (`url-encode › base64-encode`, empty = `pick an
operation`); a filter field (typing filters, like the palette); the list of
operations and saved recipes below it; the preview (`before → after`, first
200 cells each, escapes visible, size change `12 B → 16 B`); `[ Apply ]`
(replaces the bytes, one undo step), `[ Cancel ]`. Keys: typing filters,
`↑ ↓` pick, `Enter` adds the operation to the chain (an operation with
arguments opens its argument form first), `Backspace` on an empty filter
removes the last step, `Esc` cancels. **Applying is `[ Apply ]` only**
(its click, or `cast_settings.apply` `alt+enter`/`ctrl+enter`): `Enter` on
an empty filter does nothing (fix round). The hint line reads `type to
filter · ↑↓ pick · Enter adds · Backspace removes last` (the `Enter` label
from the live keymap). The preview is computed off the UI
thread, debounced, bounded (C.8), and says `previewing…` while it runs and
the error text (`base64-decode: invalid input at 4`) when a step fails
(Apply disabled). **Read-only buffers:** `[ Apply ]` becomes `[ Copy
result ]` and `[ Open in Transmuter ]`; nothing in the buffer changes.

### C.6 Copy decoded

`[ Copy decoded ]` (`cast_settings.copy_decoded`, `y`) copies the marked layer's
decoded value to the clipboard (OSC 52, with the usual toast fallback) and
toasts `Copied decoded value · 8 B`. Disabled with `nothing to decode` when
there are no layers. It never changes bytes.

### C.7 The `request` and `response` views and the overview rows

The overview rows (also at the foot of `selection`), request side, label
column then content:

- `Query 2   q = <script>   sort = price`: query parameters, decoded for
  display with the same single `url-decode` as the layer line.
- `Body 3    user · pass · csrf`: form/JSON/multipart names, with the same
  expansion (`Body 3` for JSON counts leaf keys).
- `Cookies 1  sid = c0ffee1234`; `Headers 5  Host: 127.0.0.1:9000` (one row
  per header, with its value since P-DE-13); `Points 4   F9 reveals them` (the
  number of insertion points discovery found, the live chord, a click turns
  on insertion points mode).
- A row with items expands on `Enter` / click on `▸` into one row per item
  (`q = <script>`); **`Enter` or a click on an item row selects its span in
  the editor** (scrolls it into view; the Cast Settings keeps focus, `Tab` or
  `Esc` returns). Rows that name no span (`Points`) run their action.

`response` view: `Status 200 OK`, `Type text/html; charset=utf-8`, `Size 2618 B
(2852 B with headers)`, `Time 0 ms`, `Set-Cookie 1  sid · HttpOnly · Secure`
(names and flags, never values), `Redirect → /login` for a `3xx` `Location`,
`Title Results for price` (an HTML `<title>`, capped 80 cells, escaped),
`Headers 7`. Selecting a row selects its span in the response (read-only
pane; the selection style still shows).

**Editing a value in its row** (P-DE-13, 2026-12-22): `Enter` on a query,
body, cookie or header row (`cast_settings.edit_value`), or a click on the row
that is already selected (it says `[ Edit value ]`), turns the value into a
text field in the row, all of it selected. The field shows the value as its
place reads it (query and form values percent-decoded with `+` as a space, a
JSON string unescaped, a cookie and a header as on the wire).

- `Enter` writes it back over the value's own bytes with the encoding its
  place needs, as one undo step. Characters that did not change keep the bytes
  they were written with (`x+y%2c1` → `x+y%2c2`); no other byte of the request
  changes. In a cookie only `;` is escaped (`%3B`). An unchanged value writes
  nothing.
- `Esc` leaves the request alone. A click in the open field, or the command
  again, stays in it. Any other action (a click elsewhere, a cast, a group cast,
  Quick Cast, a save, a tab opened from another tool) writes the value first,
  then runs, so what is cast is what the row says; a row clicked is the row the
  user saw, though its bytes moved.
- A value that runs past the first 1 MiB (what the pane reads) is listed and
  not editable.
- Refused with a toast, nothing changes: a value that is not text, holds
  control characters (a folded header) or is over 4 KiB. A parameter without
  `=` has no value to edit. If the tab, the attempt or the bytes changed
  meanwhile, the field stays and says why under the row.
- Tree: the row's `ListItem` gets a child `Field(Text)` `value`, `FOCUSED`,
  context `text_input`, its text target-controlled; not offered to agents (§12).
- Secrets (credential headers, every cookie, parameters named like a password,
  token or key) are on screen in full and in the tree by length only, `••• (18
  B)`: in the rows, the field, the selection's layers and dialogs, the header
  list and the insertion points.

Tutorial checklist: none (the Recast chapter teaches editing in the message).

### C.8 Bounded, off the UI thread

Layers, previews and the overview are computed on a worker: selection
changes are debounced (120 ms); the pane shows the cheap rows (`Selection`,
`as sent`) at once and `decoding…` (`text_muted`) in place of the layer
lines after 150 ms; a result for an older selection is dropped. Bounds:
decode input ≤ 256 KiB, at most 8 layers, each layer's output ≤ 64 KiB,
previews ≤ 200 cells, the overview parses the first 1 MiB of a message
(then `first 1 MiB only`). Over the input cap the layer area reads `Too
large to decode here · 412 KiB. Select less, or [ Send to Transmuter ]`.
Parsing never panics on hostile bytes (arch. rules 2, no `unwrap`).

### C.9 Empty, error and edge states (copy)

| State | Where | Copy |
|---|---|---|
| nothing selected | `selection` | `Nothing selected · select bytes in the request or response, or open the request view` |
| no item | any view | `No request here yet · Ctrl+N opens an item` |
| no response | `response`; `selection` in the response | `No response yet · cast the request` |
| sending | `response` | `Waiting for the response…` |
| last cast failed | `response` | `The last cast failed · <first error line>` |
| response cut | `response` | `Showing the first N of M B` |
| binary body | `response`, `selection` in a binary view | `Binary body · image/png · 2,118 B` / `selection is binary · 12 B` (hex first 16 B) |
| encoded body | `response` | `Content-Encoding: gzip · open the render view for the decoded body` |
| decoding | layer area | `decoding…` |
| too large | layer area | as C.8 |
| layer decode error | layer area | the failing step is simply not listed; `nothing left to decode` follows the last good layer |
| buffer read-only | Edit decoded | `[ Send to Recast to edit ]` (request) / `a response cannot be edited` |
| Cast Settings too small | pane | under 3 content rows: `Make room · drag the splitter or Shift+F11` |

### C.10 The `options` view: HTTP version and follow redirects (decision b, c)

Per tab, saved with it in `recast.json` (the existing `options` object of a
tab: `protocol` and `follow_redirects`; an older file without them loads
with the defaults, so nothing new is read or written).

- `HTTP version  HTTP/1.1  HTTP/2`: two chips (the one in force bold +
  underlined; a click picks it), `Enter` on the row flips it
  (`cast_settings.http_version`). The default (`as written`) follows the
  request line and shows as `HTTP/1.1` or `HTTP/2` with the note `as the
  request line says`. HTTP/2 needs TLS with ALPN `h2`: on a plain-`http`
  target the note reads `HTTP/2 needs https (ALPN h2) · this target is sent
  HTTP/1.1` (`warn`), on `https` `falls back to HTTP/1.1 when the server does
  not offer h2` (the request rule's existing `sent as HTTP/1.1` caveat then
  says what happened).
- `Follow redirects  on  off`: **off by default** (decision c). Off: a `3xx`
  response with a usable `Location` offers **`[ Follow redirect ]`**
  (`recast.follow_redirect`) in the action bar (after `[ Cast ]`, drop rank
  3) and on the `response` view's `Redirect → /login` row; a click sends the
  next hop as a **new attempt** after the scope check (the app's reading:
  empty scope = everything, excludes apply), one hop per click; an
  out-of-scope hop asks the question of §E first, an excluded one sends
  nothing and toasts `Not followed · excluded by <rule>` (with enforcement
  off both send nothing and toast `Not followed · out of scope: <target>`).
  On: redirects are followed directly with today's hop limit
  (`at most 10 hops`).
- **Hops that need a yes (QA-1849, the orchestrator's safe default; the user
  may still overrule).** A hop to **another host** than the one the shown
  attempt was cast to, or to **loopback, a private range, link-local or a
  cloud-metadata address** (`169.254.169.254`, `fd00:ec2::254`,
  `100.100.100.200`, `metadata.google.internal`, `localhost`, by literal or
  name; `hexe_core::recast::redirect::hop_risk`) is never followed
  silently. The scope check runs first. `[ Follow redirect ]` then asks
  `Follow redirect?` naming the address (`http://169.254.169.254 is
  link-local or cloud metadata` / `http://b.example is another host`),
  `[ Cancel ]` default, `[ Follow ]`; the yes covers that hop's target once.
  A confirmed hop to a **name** is dialled through a guard that refuses any
  resolved address that is not public unless the confirm named that very
  IP: a public name resolving to a private address sends nothing and asks
  again, naming the resolved address (`http://b.example resolves to
  10.0.0.7 (loopback or private network)`). With follow redirects **on**,
  the follow stops at such a hop: the attempt keeps the `3xx`, the
  `response` view says `not followed · <why> · Follow asks first` (`warn`)
  and `[ Follow redirect ]` is offered. A hop to the same host (any port or
  scheme) is followed as before. The answer to the confirm is refused if
  another tab or attempt is shown by then.
- A toast confirms each change (`HTTP/2 · this tab …`, `Redirects are
  followed · this tab`).

## D. Keys, mouse, sizes, cues [Q0; Q4 keys built]

### D.1 Keys (full table with defaults: `keybindings.md` §3.10)

`recast.cast_group` `Shift+F5` / `F17`; `recast.group_dialog` `Ctrl+F5`;
`cast_settings.toggle` `Shift+F7` / `F19`; inside Cast Settings
(`[cast_settings]`, a list-like context, not text entry): `↑ ↓` / `j k`
rows (`cast_settings.row_next/row_prev`), `Enter` activates a row
(`cast_settings.activate`; on a value row it edits the value, C.7), `← → h l` and `1 2 3 4` views
(`cast_settings.view_*`), `e` Edit decoded, `t` Transmute…, `y` Copy
decoded, `Esc` back to the pane you came from (`cast_settings.back`); in a
dialog `alt+enter` / `ctrl+enter` apply (`cast_settings.apply`).
`cast_settings.http_version`, `cast_settings.follow_redirects` and
`recast.follow_redirect` have no chord (palette, the rows and chips). All
provisional (`keybindings.md` §3.11). The editor selection
shortcuts (`Alt+↑/↓` expand/shrink) work as today and Cast Settings
follows. Bare letters in Cast Settings never reach the editor: the pane is
not a text-entry pane.

### D.2 Parity (keyboard vs mouse)

| Capability | Keyboard | Mouse |
|---|---|---|
| Cast / cancel | `Ctrl+Space` `F5` / `Esc` | `[ Cast ]` / `[ Cancel ]` |
| Cast group | `Shift+F5` | `[ Cast group ]` |
| Change mode | palette `Recast: group mode…` | chip → menu |
| Group dialog | `Ctrl+F5` | `[ Group… ]` |
| Make a group of several | `F8 m`, `space`, `Enter` | the bench with Mark rows by click |
| Open / close the Cast Settings | `Shift+F7` | `[ Cast Settings ]` |
| Switch Cast Settings view | `1 2 3`, `← →` | the labels on the rule |
| Edit decoded / Transmute / Copy | `e` `t` `y` in the Cast Settings; palette; editor menu | the three buttons; right-click menu on a selection |
| Select a parameter's span | `Enter` on its row | click the row |
| Edit a parameter, cookie or header value | `Enter` on its row | click the selected row |
| Choose an attempt | `Alt+←/→` | click it in the strip |
| New item | `Ctrl+N` | `[ + New ]`, `+` |

The editor's right-click menu on a selection gains `Edit decoded…`,
`Transmute selection…`, `Copy decoded` (disabled with reasons as C.4–C.6).

### D.3 Non-colour cues

`color = "none"` and 16 colours: the default button is filled (reverse) as
`button(false, true)`; an open `[ Cast Settings ]` is bold + underlined; the
active Cast Settings view and attempt are bold + underlined; the focused pane
rule is `━ ▸`; a group heading is `▼`/`▶` plus the word `group` in the
chip; `in scope` / `out of scope` are words; `not sent ·` is words; marked
rows use `+`; a change mark is the `▎` glyph (snapshot
`recast_change_marks_120x40_none`). No state is colour-only.

### D.4 Review checklist (Q0 answers)

1. Obvious what it is and what next? The bar names the verbs; empty states
   (C.9) teach the next key; the chip names the group and mode.
2. Keyboard = mouse? D.2.
3. Anything hidden? Every button is a palette row and a key; the dropped
   buttons live in the palette and status hints.
4. Consistent? Quick-menu letters, `Shift+F`-family chords, the dialog and
   menu components are the shell's own; terminology as the brief.
5. 80×24 / 200×60 / below minimum: C.1 sizes; below 60×16 the shared
   too-small state; the Cast Settings is a deck tab at 60×16.


## H. Tab list and history search [F6, F7, F9, F14; built 2026-12-21]

### H.1 What it is

Recast's **page on the left bar** (`docs/arch/semantic-tree.md` §8.2): while
Recast is shown, the left bar lists the Recast tabs instead of the places.
One readable row per tab, a search over everything Recast ever sent and
received, and the way back to the places.

```text
 ← Places                            back to the lenses and the bench
 / hunter2                           the search: every tab, every attempt
 2 of 32 · 5 hits                    what is listed
   1 POST   /api/login      ×3 200   a tab: number, method, path, casts, last status
▸ 28 POST   /api/session       401   the shown tab
      req #1 …"pass":"hunter2"…      where the search found its text
```

- **Width**: 36 cells, clamped by the shell to a third of the frame; shown
  from 100 cells (decision with the bar-slot lane, 2026-12-21).
- **Under 100 cells, or with the left bar hidden** (`shell.rail_toggle`)
  the page is not beside the panes: the context line keeps the item
  switcher (§3), and while the list or its search has the keys the page
  stands **in place of the panes** (the one-column form, `shell.md` L3);
  `Enter` or `Esc` returns to the panes. The row's `Tab list` button and
  `recast.tabs_focus` / `recast.search` open it. The shell tells the view
  whether its page is drawn (`RenderCx::side_page`).
- With the page beside the panes at 100 to 149 cells the two panes share
  what is left (41 cells each at 120); a pane's rule then says less (its
  title shrinks in steps, §3). Hiding the left bar gives the panes the
  whole width.
- **`← Places`** (`recast.places`) puts the places back until Recast is
  shown again or `recast.tabs_show` / `recast.tabs_focus` / the row's `Tab
  list` button brings the list back. While the places show, the context
  line has the switcher, so the tabs are never unreachable (the prototype
  lost the way back below 150 cells; here the list has its own page from
  100 and the switcher below).
  Picking Recast again on the rail (it is still the active view) brings
  the list back too (`Lifecycle::on_reselect`).
- **Menus beside the list.** While the page is drawn the context line has
  no switcher; a menu that anchored there (the method picker, the group
  menu) opens under the view's chip, beside the list, never over it.
- **The list fills its rows.** A search that shortens the list shows its
  results from the top; a snippet cut out of a longer line carries `…` at
  the cut end(s). The status line's position reads `Recast › Tab list` /
  `Recast › Search` while the list or its box has the keys.

### H.2 A row

`<mark><number> <method> <path> <casts> <status>`, one line:

- `▸` the shown tab (accent while the list has the keys, `text_muted`
  otherwise; the row is on `selection`, reverse + bold in 16 colours and
  `none`); `+` a marked tab (Mark rows); `•` unsent edits.
- `▶ (3)` before the path: the row stands for its folded group of three
  (`recast.group_collapse`, §B); `·A` before the casts: the tab holds
  Scry's anchor A while another is shown.
- the tab's **number** (its id, right-aligned), the **method** (6 cells,
  `text_muted`), the **path** of the request shown (or the tab's name, when
  the user or the Apprentice named it), cut with `…`;
- `×3` the casts kept, from the second on (`text_muted`);
- the **last status** in its `http.status_*` colour, right-aligned; `✗` a
  failed cast (`danger`), `↻` one in flight (`accent`), nothing before the
  first cast.
- When the tabs go to **different hosts** each row leads its path with the
  host (`text_muted`); when they all go to one, the count line says it
  once (`32 tabs · shop.test:8443`).
- Target text (paths, names, hosts) is escaped like every other target
  text: a control or invisible character is `·`, an invalid byte `\xNN`.

Only the rows in view are read from the tabs (a frame costs the same with
30 or 3 000 tabs).

### H.3 Mouse and keys

| Input | Does |
|---|---|
| click a row | shows that tab (`mouse.recast_tab`); in a search, opens the result (H.4) |
| double click / middle click a row | rename / close that tab, as on every tab label; right click: the tab's menu (§B.6 with a group) |
| wheel over the list | steps to the next / previous tab and stops at the ends (`mouse.recast_tabs_down` / `_up`; the `TabList` role's wheel, rule 12: every tab list drawn from the tree) |
| click `/ …` | the search box takes the keys (`recast.search`) |
| click `← Places` | `recast.places` |
| `{focus.next}` / `{focus.prev}` | list → request → response (→ Cast Settings) → list |
| `{recast.tabs_focus}` | the list takes the keys |
| `{shell.rail_focus}` (on Recast's node while the page is on the left bar: `Tab` at the view's edge stays in the view) | the list takes the keys |
| `{nav.search}` (on the list node; the find chord `find.open` arrives through it) | the search box takes the keys |
| list keys (`[list]`: `{nav.up}` `{nav.down}` `{nav.page_up}` `{nav.page_down}` `{nav.top}` `{nav.bottom}`) | walk the tabs; the shown tab follows (the shared `ListNav`, `tools/list_nav.rs`) |
| `{nav.search}` in the list | the search box |
| `{nav.confirm}` / `{nav.cancel}` in the list | on to the request shown |

No default chord is new: `recast.tabs_focus`, `recast.search`,
`recast.places`, `recast.tabs_show`, `recast.hit_next` and
`recast.hit_prev` are unbound (suggestions in `keybindings.md` §3.11).

### H.4 Search

Typing in the box searches **every tab and every attempt**: request and
response bytes (head and body), the path, the host, the status and the
tab's name. ASCII case-insensitive, literal (no regex), at most 512 bytes
of needle.

- **Off the UI thread** (rule 5): the tool hands the engine a snapshot of
  the set (reference-counted buffers, no copy) and the text
  (`EngineHandle::search_recast`); the scan runs on the blocking pool,
  reads a response kept by reference from the history store, and streams
  its hits back in batches (`EngineNotice::RecastSearch`). A newer query
  cancels the older one. The old rows stay until the first hits of the new
  query land; the count line says `searching…` meanwhile.
- **The list narrows** to the tabs that hold the text, in tab order, and
  the count line reads `2 of 32 · 5 hits` (`no tab of 32 holds it`).
- **Where it hit is highlighted in the row (F14)**: in the path, the host
  or the tab's name the matched text is drawn as a search hit; a status
  match marks the status; a match inside a request or a response adds a
  second line under the row: `req #1 …"pass":"hunter2"…`, the match
  highlighted in its line of context, `+4` when the tab holds more.
- `{nav.down}` / `{nav.up}` in the box walk the results (each opens as it
  is reached); `{nav.confirm}` opens the result and moves the keys to its
  match; `{nav.cancel}` clears the text first, then leaves the box.
- **Opening a result** shows its tab and the attempt of its first hit;
  every match is highlighted in the request and the response pane, the
  first one scrolled into view and drawn as the current hit.
  `{recast.hit_next}` / `{recast.hit_prev}` step through the hits of the
  pane (wrapping; the other pane when the focused one has none). While a
  search is on, whichever tab and attempt is shown has its matches marked.
- A cast that lands, or a tab opened or closed, runs the search again.
- Nothing here sends anything (rule 9).

**One highlight (F14.3).** The marks in a pane are the editor's find
hits: `Editor::set_hits(&[Span], current)`, drawn with `Theme::find_hit`
(the search-hit colours; the current one bold and underlined, reversed
without colour). It is the layer the message role's find bar sets, so
there is one highlight: while a pane's find bar is open the layer is that
find's, and the tab search leaves it alone. The row uses the same token
(`Theme::search_hit`). Read-time only: no byte changes (rule 2), and the
hits follow edits. `find.open` with the keys in the tab list opens the
list's search box (the list node offers `nav.search`); in a pane it opens
that pane's find bar.

### H.5 States

| State | Looks like |
|---|---|
| no tab | no page: the places stay on the left bar, the body is the empty state (§3) |
| the rail has the keys | no page yet (walking the places never swaps them away under the selection); it comes when the keys leave the rail |
| the left bar is hidden | no page beside the panes: the switcher and `Tab list` (H.1) |
| searching, nothing yet | `searching 32 tabs …` |
| no match | `no tab of 32 holds it`, the list reads `No tab holds that text` |
| a response kept by reference | searched in the history store; when the row is gone its body is skipped |
| the shown tab is not a result | no row is selected; `{nav.down}` enters the list at its first row |

### H.6 Eye candy

Opt-in (`[ui] eyecandy`), nothing when idle: the row the selection moved
to fades from the accent to its colours in 240 ms (`Kind::TabShift`),
never on arriving in Recast (the view switch has its own effect).

### H.7 Tutorial checklist (tab list and search)
- Main tutorial:  chapter 4 step 6 changes its anchor and copy: the attempts are beside Cast, not on the context line (`button:recast.history_select`; "Click 1 in the attempts beside Cast"). No new step: the chapter works on one tab.
- First visit:    Recast's tour gains nothing (it stays about casting); the list explains itself (`← Places`, the search prompt).
- Live tip:       none (the search box names itself: `/ search tabs`).
- Practice:       none.
- Last card/help: none (`recast.search` and `recast.tabs_focus` are on the list's nodes, so help and the palette list them under *Recast*).
- Data and test:  chapter 4 step 6 is changed in `assets/tutorial/chapters.toml`; the tutorial test passes.

## I. Tags [TAGS]

`tag.edit` tags the attempt shown: the rows its cast left in Traffic, redirects
included (`proxy-history.md` §20). Ways in: `Tag this attempt…` in both panes'
menus, `tag…` in the Space menu (`{leader.open}`, also while editing), the
palette. `#` types a `#` in the request. A draft that was never cast says
`Cast it first · a sent request takes tags`. A tab opened from a tagged request
keeps those tags (saved in `recast.json`, a copy of the tab has them too) and each
of its casts gets them. Tree schema: no new node; the two menu rows. Tutorial: none.

## Tree schema [ST2, built]

Recast's semantic tree (`docs/arch/semantic-tree.md` §17, D13; builder
`crates/hexe-tui/src/tools/recast/tree.rs`, pinned by the
`tree__recast__<scenario>` snapshots in `tools/recast/snapshots/`). Keys after
`#`, actions in `{}` (keymap ids; `agent=read` marks the only agent-exposed
ones), `«…»` is target-written text (`Origin::Target`). Size-independent: a
layout may hide a node (`HIDDEN`), never remove it.

```text
Window "HEXE"                                                    #root
└─ Place(recast) "Recast"                                ctx=recast  #recast
   ├─ Region "Tab list"                                              #side   (§H: the view's page on the left bar)
   │  ├─ Button "Places" {recast.places (agent=read)}                    #recast-back    (while the page is drawn)
   │  ├─ TextInput "Search tabs" = "<the user's text>" [focusable, focused?, busy while a scan runs] ctx=text_input
   │  │    {recast.search (agent=read), recast.search_clear (agent=read)}   #recast-search   (while the page is drawn)
   │  ├─ Status "Tabs listed" = «32 tabs · shop.test»                    #recast-count   (while the page is drawn)
   │  └─ TabList "Recast tabs" count=n [focusable, focused?] ctx=list
   │     │    {recast.tab_next, recast.tab_prev (agent=read), recast.tab_new, recast.tabs_focus (agent=read)}   #recast-tabs
   │     └─ Tab "#3" = «GET /login» — «group login flow» | "edited" | "5 hits"
   │          [focusable, selected, hidden? (folded into its group; in a search: no hit), busy?, invalid?]
   │          {nav.confirm "Select" (agent=read) → RecastSelectTab, recast.tab_rename, mouse.recast_tab_close}   #recast-tab:3
   ├─ TabPanel "#3"                                                  #recast-tab:3
   │  ├─ Label "Template" = «Template: #12 GET /a …» {recast.template_change}   #template   (L7 tabs only)
   │  ├─ EntityRef(host:<host>) "Target" = «https://host» {graph.pivot_open (agent=read), recast.edit_target}   #target
   │  │    (Button "Set target" = "not set" while unset; TextInput "Target" [focused] ctx=text_input {recast.edit_target} while edited)
   │  ├─ Toolbar "Cast bar"                                           #bar   (§A: the action row)
   │  │  ├─ Button "Cast" | "Cancel" {recast.cast primary | recast.cancel primary}   #cast
   │  │  ├─ Button "Follow redirect" {recast.follow_redirect}           #follow
   │  │  ├─ Button "Cast group" | "Cancel" {recast.cast_group | recast.cancel}       #cast-group   (group member)
   │  │  ├─ ComboBox "Group" = «group login flow · 3 of 3 · …» {recast.group_mode_menu}   #group-chip
   │  │  ├─ Button "Older attempt" {recast.history_prev}                #older   (after the first cast)
   │  │  ├─ List "Attempts" count=n {recast.history_prev, recast.history_next}   #attempts   (after the first cast)
   │  │  │  ├─ ListItem "#1" = «200» [selected?] {recast.history_select}   #ordinal:0
   │  │  │  ├─ ListItem "Sending" [busy] {recast.cancel}                  #sending
   │  │  │  └─ ListItem "Draft" [selected?] {recast.history_select}       #draft
   │  │  ├─ Button "Newer attempt" {recast.history_next}                #newer
   │  │  ├─ Button "POST ▾" {recast.method_menu}                        #method   (K1: the method picker)
   │  │  ├─ Button "Follow redirects" = "on" | "off" {cast_settings.follow_redirects}   #redirects
   │  │  ├─ Button "Send to Ritual" {ritual.send_to}                    #ritual
   │  │  ├─ Label "scope not enforced" {settings.section…}              #scope-note
   │  │  ├─ Button "Group…" [disabled?] {recast.group_dialog}           #group
   │  │  ├─ Button "Cast Settings" [expanded?] {cast_settings.toggle (agent=read)}   #settings
   │  │  ├─ Button "+ New" {recast.tab_new}                             #new
   │  │  └─ Button "Tab list" {recast.tabs_focus (agent=read)}          #tabs   (while the page is not drawn)
   │  ├─ Split "Request | Response" = "auto (by width)" | "side by side" | "stacked"
   │  │    {recast.layout_next, recast.layout_auto, recast.layout_side, recast.layout_stacked, layout.split_toggle}   #split
   │  │  ├─ RequestView(editable) "Request" = «POST /login HTTP/1.1 · 312 B» [focusable, focused?, read-only in brief]
   │  │  │    ctx=editor {insertion.toggle, ritual.send_to, recast.auto_content_length | editor.fix_content_length}   #request
   │  │  │  ├─ TabList "View" → Tab "brief" | "raw" | "hex" {view.* (agent=read)}   #view
   │  │  │  ├─ Status "Note" = cue (withheld `{{name}}`, hook, h2 downgrade, length) {vars.show?}   #note
   │  │  │  ├─ Status "Came with the request" = «{{password}} came with the request · sent as text» {recast.make_variable}   #text-names   (only with such names; variables.md)
   │  │  │  └─ InsertionPoint "Insertion point" | "Candidate point" = «alice» {ritual.send_to}   #insertion:118-123
   │  │  ├─ Splitter "Divider" = "50%" {mode.resize, layout.pane_grow, layout.pane_shrink}   #divider
   │  │  └─ ResponseView "Response" = «HTTP/1.1 200 OK · 97 B · 87 ms» [read-only, busy?, invalid?] ctx=editor   #response
   │  │     ├─ TabList "View" → Tab "raw" | "render" {render.raw, render.show (agent=read)}   #view   (renderer on)
   │  │     ├─ DescriptionList "Headers" count=n → Term «name» / Definition «value»   #ordinal:2i / 2i+1
   │  │     ├─ Status "Body not kept" = "body in Traffic #12"   #not-kept   (QA-2324, until read back)
   │  │     ├─ Document "Body" = «first line» count=lines   #body
   │  │     └─ Alert "Error" = «reason»   #error   (failed send; replaces headers/body)
   │  └─ Region "Cast Settings" [hidden unless open, expanded, focused?] ctx=cast_settings {cast_settings.toggle (agent=read)}   #settings
   │     ├─ TabList "View" → Tab "selection" | "request" | "response" | "options" {cast_settings.view_selection … view_options (agent=read)}   #view
   │     └─ List "Rows" count=n@scroll → ListItem "Row" = «label: cells» [focusable if it acts, selected if marked]   #ordinal:i
   ├─ (no item) Toolbar "Cast bar" #bar, Paragraph "No Recast item" [focused] ctx=<the focused pane's> #empty
   └─ Dialog "Rename tab" | "Paste as new tab" [modal, focused]                  #dialog
   │    ├─ TextInput "Name" = «title» [focused] ctx=text_input                     #name   (rename)
   │    ├─ Paragraph "Enter renames · Esc cancels" | "Paste a curl command …"     #prompt
   │    ├─ Paragraph "Leave it empty …" | "Use your terminal's paste …"           #hint, #hint-2
   │    └─ Button "Rename" {nav.confirm primary} · Button "Cancel" {nav.cancel}    #rename, #cancel
   └─ Dialog "Group" [modal, focused] ctx=recast_group (unless a field is typed in)   #group-dialog   (QA-2777)
   │    ├─ (add) Field(choice) "Add to" = «group» — «what» [focused?]                 #add-to
   │    │    └─ ListBoxOption "Group" = «name» | "New group…" [selected?] {press row}   #ordinal:i, #new
   │    ├─ (add, new group; edit) Field(text) "Name" = «name» [focused?, ctx=text_input while typed] {press: edit}   #name
   │    ├─ Field(choice) "Mode" = "sequence, one connection" {press: next mode}          #mode
   │    ├─ (edit) Field(bool) "Cookies shared" = on|off {press: switch}                    #cookies
   │    ├─ Group "Mode note" → Paragraph per ` · ` part (the layout joins a row's parts on its first)   #note/ordinal:i
   │    ├─ (add) Status «moves here» · Alert «why Add did nothing»                         #moving, #error
   │    ├─ (edit) Paragraph "Items · Captures" · List "Items" count=n
   │    │    └─ ListItem "Item" = «title» — "in scope|out of scope|no target" [selected?, focused?, invalid?] {press: select}   #recast-tab:t
   │    ├─ (edit) Paragraph "no items · Done deletes the group"                         #empty
   │    ├─ (edit) List "Captures" → ListItem "Capture" = «name  where expr» {press: remove}   #captures/ordinal:i
   │    ├─ (edit) Field(bool) "Cookies for this item" = on|off — "no cookie jar at once"|"cookies not shared"   #item-cookies
   │    ├─ (edit, capture form) Group "Capture": Field(text) "Name" · Field(choice) "Where" · Field(text) "Expr" [invalid — «regex error»] · Toolbar "Buttons" (Add capture, Cancel)   #capture
   │    ├─ (edit) Toolbar "Captures" → Button "+ Capture"                                  #capture-bar
   │    ├─ (edit) Alert «why the mode cannot cast these items» | Status «mixed hosts»      #problem, #hosts
   │    └─ Toolbar "Buttons" — "Nothing is sent." (add) → Button "Add"|"Move and add" (primary) · "Cancel"; (edit) "Done" (primary) · "Cancel", Toolbar "Take out" → "Remove this item" · "Delete group" (destructive)   #buttons, #remove
   └─ Dialog "Edit decoded" | "Transmute selection" [modal, focused] ctx=cast_settings   #settings-dialog   (QA-2777)
        ├─ (edit) Field(text) "Decoded value" = «value» [focused] ctx=text_input          #value
        ├─ (edit) Paragraph «encodes back through …» · Paragraph "Replaces with" = «bytes» | Status «refusal» · Alert «why Apply refused»   #through, #preview, #error
        ├─ (transmute) List "Chain" → ListItem "<op id>" {press: remove step}           #chain/ordinal:i
        ├─ (transmute) Field(text) "Filter" [focused] ctx=text_input                     #filter
        ├─ (transmute) ListBox "Operations" count=n → ListBoxOption "<op id>" = "<title>" [selected?] {press: add}   #operations/<op id>
        ├─ (transmute) Paragraph "no operation matches" · Status "Preview" = «before → after»   #no-match, #preview
        ├─ Toolbar "Buttons" → Button "Apply"|"Copy result" (primary, disabled until there is a result) · "Open in Transmuter" (read-only) · "Cancel"   #buttons
        └─ Paragraph «the dialog's keys»                                                 #hint
```

Every press in these two dialogs is a node action (`mouse.recast_group_dialog`,
`mouse.transmute_*`, `cast_settings.apply`, `nav.cancel`,
`transmuter.send_to`) and **`Never`** agent-exposed (§12): they change what a
cast sends. Texts a target or the user wrote (group names, item titles,
capture expressions, decoded values, previews) are values, never labels.

**Dispatched from the tree (ST3 part 1).** The keymap chain is the contexts on
the focus path (the last `FOCUSED` node, inside the dialog when one is open),
deepest first; a chord runs on the deepest node of that path offering its
action. Clicks on the bar's buttons and the message panes hit their nodes
(`HitTarget::Node`) and run the node's gesture. Behaviour is unchanged: a test
over every tree scenario pins chain-from-tree = Recast's own chain and every
chord's dispatched action = the keymap's.

Settled in ST2 (spec left open, `docs/design/decisions.md`): the shown item's
parts hang under a `TabPanel` keyed by its tab id (`#recast-tab:3/bar`, §17's
`RT(3)/bar`), so a part's id names its item; with no item the bar hangs under
`Place(recast)`. The target is a panel child; the attempts are the toolbar's
`List` child since the 2026-12-21 redesign (the row draws them as cells).
**The tab list (§H)** hangs under `Region "Tab list"` (`#side`), Recast's own
child: the left bar's interim host draws the view's page from the view's tree
(`ToolView::side_page` / `side_draw`). When the bar-slot lane lands (§8.2 of
the tree spec) the four entries (`recast-back`, `recast-search`,
`recast-count`, `recast-tabs`: `tabs::entry(id, at, …)`) move under the left
bar's slots through `side_entry` / `side_item`; their keys stay. Agent
exposure: showing a tab, the places, the list or the search box is `Read`
(navigation); the search text is the user's own (`Origin::Hexe`), row values
are target text. Header lines, attempts and Cast
Settings rows have no domain id and use `Ordinal`. `nav.confirm` on a tab
resolves to `RecastSelectTab(i)`; every other action uses its keymap id and
resolves through the builder's table (`RecastTree::resolve`). Agent-exposed
(`Read`): select a tab, next/previous tab, the view switches, Cast Settings and
its views, pivot on the target. Never: cast, cast group, follow, cancel, send to
Ritual, close, rename, edit target, history, insertion, and (E3) the layout
choice, the turn and the divider's moves (each is saved to `config.toml`).

**Drawn from the tree (ST2).** A frame is two halves: `tools/recast/model.rs`
is the one place that reads Recast's state — it builds the tree, lays it out
(rects by node: bar row, notice row, the panes, Cast Settings' place, the
gutters) and derives the side tables keyed by node: layout hints (title forms
widest first, cues, the key labels they name, the strip's fitted item texts)
and paint payloads (the editors, the Render view, a line input).
`tools/recast/render.rs` draws from that model alone (`draw(&Model, …)`; no
`&Recast`, tab or tab UI there). Role renderers (`ui/roles/`): the cast bar
(`toolbar`), the panes' rules with their view `TabList` as the switch (`rule`),
the template, not-kept and error rows and the response's empty states
(`notice`), Recast's rename / paste dialog (`dialog`: paragraphs, a field,
buttons) and the context line's item `TabList`, target and attempts `List`
(`context`, which hands the shell its `ContextLine`); custom widgets: the
editors (`message`), the brief view and the Render view. Cast Settings draws
its rows from a `PaneView` the model derives (the `List "Rows"` items). What a
click runs comes from the resolve table (`Actions`); the panes', bar's, notice's
and dialog buttons' rects are recorded in the layout map and bridged to today's
hit regions until ST3. **Form dialogs (QA-2777):** the group dialog and Cast
Settings' Edit decoded / Transmute… dialogs are drawn by `ui/roles/form`
(the box; button rows, toned rows, a strip) and `ui/roles/field` (the `Field`
role) from a `Form` layout the model derives (`tools/recast/group/form.rs`,
`tools/cast_settings/form.rs`: a rect and a look per node, fitted texts in
`Piece`s); their line inputs are paint payloads.

## Tutorial checklist
Keys are action ids, never chords (`tour.md` §6.3). Covers §A–§D: the action bar, attempts strip, groups, the Cast Settings and Recast's tools.
- Main tutorial:  chapter 4 (Recast), steps 2 to 8 (`tour.md` §7): `row(selected)` · makes it yours to change, nothing is sent yet · `recast.send_to`; `button(recast.cast)` · cast it once as it is · `recast.cast` then `attempt count is 1`; `region(request body line)` · change `3` to `-3`, then cast · `body contains "qty":-3` and `attempt count is 2`; `context(attempts › 1)` · step back to the first attempt · `recast.history_select.1`; `region(change marks)` · what you changed from the captured request · `tutorial.next`. **Needs from this spec:** `[ Cast ]` (§A.2, Q2), the attempts strip (§A.5) and the change marks. The attempts strip is assigned to Q2 by `shell.md` L18 but not named in Q2's checklist line; **change marks have no item** (recommend Q2, `tour.md` §20.2).
- First visit:    Recast (if chapter 4 was skipped): `[ Cast ]` sends only when you press it (look) · where attempts appear · `{recast.tab_new}` opens a new item. Look-only: never asks for a cast in the user's own project.
- Live tip:       the first selection in a request → Select bytes and Cast Settings decodes them. Press `{pivot.open}` to pivot on them. (Q4); a `curl` command pasted outside a Recast request → Paste a curl command into Recast to get the request.
- Practice:       Cast two requests as a group · hint: mark both in Recast, then group them · done when: a group cast recorded two attempts (Q3; state check: the shown item is in a group and at least two of its members gained an attempt from one cast, i.e. two `ToolSource::Recast` rows with one `session_id` `recast-group:*`). Decode a value and edit it · hint: select it and open the Cast Settings · done when: an edit through Cast Settings changed the request (Q4, state check `edit applied cast_settings`).
- Last card/help: `recast.send_to` — recast a request; `recast.cast` — cast; `cast_settings.toggle` — Cast Settings; `recast.group_dialog` — group requests
- Data and test:  the steps are in the tutorial data and the tutorial test passes (Q6 builds the tutorial engine; Q2/Q4 add no tutorial data).
- `{{name}}` highlighting (2026-11-20): none (no step casts a group with a capture; the practice "Cast two requests as a group" needs no placeholder).
- Anchors owed to Q6 (built in Q2/Q4): `button(recast.cast)` = the bar's cast spot, a `HitTarget::Label` whose press is `recast.cast` (row 1 under the lens context line; QA-1843); `context(attempts › N)` = `HitTarget::Button(Action::RecastHistorySelect(Some(N-1)))` on row 0 (completes chapter 4 step 6 on that action or `recast.history_prev`); `button(cast_settings.toggle)` = the bar's `[ Cast Settings ]`; the pane = `HitTarget::Pane { pane: 2 }` of Recast; its buttons `cast_settings.edit_decoded` / `.transmute` / `.copy_decoded`; the layer rows `mouse.cast_settings_row`. Practice "Decode a value and edit it": select a value → `cast_settings.toggle` → `cast_settings.edit_decoded` → `cast_settings.apply` (state check: the request differs from before only inside the selection). **Change marks are built (Q3, §A.5):** chapter 4 step 7's `region(change marks)` is the request editor's gutter (Recast's `LayoutNote::Editor`, slot 0, `EditorView::gutter`), shown when the request differs from the tab's `original`. Q3 anchors: `button(recast.cast_group)` = the bar's `HitTarget::Label` whose press is `Action::RecastGroup(GroupCmd::Cast)`; the group chip = `HitTarget::Button(Action::RecastGroup(GroupCmd::ModeMenu))`; `button(recast.group_dialog)` = the bar's `[ Group… ]`; the group heading = the switcher's folded item `▶ (N) <item>` (`recast.group_collapse`; the rail's Bench is one row per tool since `docs/design/lens-shell-bench-statsbar.md` Part 1, so it has no group rows). Q3 adds no tutorial data (the tutorial engine is built in parallel).

### Tutorial checklist (Recast layout, playtest E3)
- Main tutorial:  none (chapter 4 works in every layout; it asks for no layout).
- First visit:    none (the Recast tour stays about casting).
- Live tip:       `recast-stacked` (Recast first draws the request above the response this session: auto under 80 cells, or `stacked`) → Drag the response's rule to resize · layouts: `{recast.layout_next}` (unbound: it reads as its palette route). Look only, nothing is sent.
- Practice:       none.
- Last card/help: none (`recast.layout_next` is on the split node, so help and the palette list it under *Recast · Request | Response*).
- Data and test:  the tip is in `assets/tutorial/tips.toml`; `the_first_stacked_recast_brings_the_layout_tip` (`tutorial/live_tests.rs`) and the tutorial test pass.

## Responses kept by reference (QA-2324, 2026-11-20)

**As built.** `recast.json` keeps a response whole only up to 64 KiB (and
4 MiB of responses per file, newest attempts first). A larger one keeps its
head and a `NotKept { len, row }` marker; each attempt records its history
rows (`HistoryItem::history_rows`, one per exchange), so the body lives once
in the transaction store's content-addressed blobs. Showing such an attempt
reads the row back off the UI thread (`load_history`) and puts the whole
response (cut to the UI's 8 MiB, as any response) back in its slot. Until
then a muted line above the response says where it is: `⋯ body in Traffic
#12` (no engine yet), `⋯ reading Traffic #12…`, `⋯ body not kept · Traffic
#12` (the row is gone) or `⋯ body not kept` (no row was recorded). The size
on the response rule is the whole response's. `recast.json` stays version
2; an older v2 file with whole bodies loads and is written compact on its
next save.

### Tutorial checklist (responses kept by reference)

- Tutorial step: none (the tutorial's responses are small and kept whole).
- First-visit tour: none. Live tip: none. Practice task: none.
- Last card/help row: none.

## E. Manual scope enforcement [SCOPE-MAN, built]

User decision 2026-12-06 (`docs/design/decisions.md`). Setting `[scope]
manual_enforcement` (Settings › Scope, "Manual request scope enforcement",
default on; `docs/CONFIG.md`).

- **What asks.** The single `[ Cast ]` and its key (`recast.cast`) when the
  shown tab's target is out of scope, read as the app reads the scope (no
  include rule means everything not excluded), on the request the engine
  checks. The engine checks the bytes that go out again (after variables
  and hooks): one that left the scope asks too.
- **Excluded hosts** (orchestrator decision 2026-12-07, UX review): while
  enforcement is on, a cast to a request an exclude rule matches is
  refused like a scan, with no question and no Send once: toast `Not sent ·
  excluded by <rule>` (the rule as Scope lists it; the host is the
  context line's target). The engine
  refuses it too (`CastExcluded`), also when the bytes that go out are
  what an exclude matches. While enforcement is off casts are not checked
  at all (unchanged); scans always honour excludes.
- **The dialog** (`crate::scope_gate`): title `<host> is out of scope`
  (escaped, at most 48 characters), body `Nothing is sent unless you
  choose.` / `Send once casts this request; the next cast asks again.` /
  `Turn enforcement off sends this too and stops asking (Settings ›
  Scope).`, buttons `[ Send
  once ]` `[ Turn enforcement off ]` `[ Cancel ]` (affirmative first, Cancel
  last, as every dialog). Cancel is selected (Enter keeps, Esc keeps); the
  selected button is bold as well as filled (reverse + bold without colour).
  Keys: Tab / Shift+Tab / ←→ move, Enter presses the focused button (it
  starts on Cancel), `Y` sends once, `T` turns enforcement off (drawn as a
  key letter in the button: accent, bold, underlined); every button is a
  release target. The cast key pressed again does **nothing** while the
  question is open (UX review: a repeated cast never gets past the
  default). Key line `Y sends once · Esc sends nothing`.
- **Send once** casts this tab once with its target accepted; the next cast
  asks again. **Turn enforcement off** sets the setting off at once (written
  through the J5 writer), toasts `Scope enforcement off · Settings › Scope`,
  then casts. With no config folder, or when the write fails, the toast is
  `Scope enforcement is off this session only · not saved`.
- **While off** nothing asks; the bar shows a muted `scope not enforced`
  after the cast buttons (gives way after the chip, before `[ Cast group ]`;
  a click opens Settings › Scope), and the status line shows it too. It outlasts the listener and the history count, as unseen Oracle
  hits do, and goes only when the row is too short or a toast needs the
  room.
- **Redirects** (coordinator's order 2026-12-23): with follow redirects on,
  an enforced cast does not follow a hop whose URL is excluded or out of
  scope. It is held as in §C.10 (`not followed · the URL on <target> is out
  of scope · Follow asks first`, or `… is excluded from the scope`). A cast
  whose out-of-scope target was accepted still follows on its own origin,
  except to an excluded URL. `[ Follow redirect ]` asks the question above;
  its body says `Send once follows this one redirect; the next one asks
  again.`
- **Unchanged:** `[ Cast group ]` still asks `Cast group?` (§B.6), whatever
  the setting says. Ritual and the Apprentice never read it.

### Tutorial checklist (manual scope enforcement)

- Main tutorial:  none (the example project's shop is in scope; no step
  casts out of scope, so chapter 4 never meets the question).
- First visit:    none.
- Live tip:       none (the dialog explains itself; the marker is a
  click target to its setting).
- Practice:       none.
- Last card/help: none (no new action: the setting is Settings › Scope).
- Data and test:  not needed; the tutorial test runs unchanged.

## F. Method picker [playtest K1, built]

"A quick way to change the request method."

**Where.** Three ways to one picker, all the same `Action`
(`recast.method_menu`, title `Change method…`, no default key, §3.11 of
`keybindings.md`):

- the action bar's method button, `[ POST ▾ ]` (§A.2), by mouse;
- the request pane's menu: a row `Change method ▸` with the current method
  beside it, the picker's rows as its submenu (keyboard: the menu key);
- the palette (`Change method…`; typing `get`, `post`, `verb` finds it).

**The picker** is an ordinary menu, the request's own method ticked:

```text
  Form parameters move between query and body      (muted, not a row)
  GET
✓ POST
  PUT
  PATCH
  DELETE
  HEAD
  OPTIONS
  ──────────
  Custom…
```

It opens with the highlight on the request's current method (Enter keeps
it; batch 3 fix round), the muted line over the rows says what else a
change does.

`Custom…` opens a one-line field (the shared `LineInput`, the current
method selected so typing replaces it): `Enter sets the method · Esc
cancels`, `[ Set method ]  [ Cancel ]`. A method is 1 to 64 bytes with no
space and no control character; a refusal keeps the field open with what
was typed.

**What changes** (`hexe_core::recast::method::change_method`). The method
token is replaced. Between a query method (`GET`, `HEAD`, `OPTIONS`,
`DELETE`) and a body method (`POST`, `PUT`, `PATCH`) a form payload moves
with it:

| From → to | Condition | Effect |
|---|---|---|
| query → body | the body is empty, the target has a query, and `Content-Type` is absent or the form type | the query becomes the body; `Content-Type: application/x-www-form-urlencoded` is added if absent |
| body → query | the body is form-encoded and holds only bytes a target may hold (no space, control byte or `#`), and the target has no fragment | the body is appended to the query (`?` or `&`), the body is emptied, `Content-Type` is removed |
| body → query | the body is empty | a form `Content-Type` is removed |
| body → query | any other body (JSON, multipart, binary) | the body stays; the toast says so |
| any other pair, a custom method, a `Transfer-Encoding` request | | the token only |

`Content-Length` follows the tab's **Auto length**: on (the default), it is
written with the new body and removed with the body; off, it is left as
written (the pane's length cue then says what is wrong, as for any edit).
Every other byte is untouched (rule 2). The whole change is **one undo
step** in the request editor; it also works while the pane shows `brief`
or `hex` (a named action on the request, like `Fix Content-Length now`).
Nothing is sent (rule 9).

**Copy** (toasts, at most 44 cells): `Method GET · form body is now the
query`, `Method POST · query is now a form body`, `Method DELETE · the
body is kept`, `Method PATCH`, `The request already uses POST`, `Method
not changed · no spaces or controls` (`it is empty`, `at most 64 bytes`,
`no request line`). No tab: the `No request yet · …` toast of the bar.

**Sizes.** 80×24: the button fits beside `[ Cast ]` unless the item is in
a group with a long chip; then the menu row and the palette remain. The
picker is nine rows and fits 24 rows; the custom field is the Rename
dialog's box.

### F.1 Tree schema (rule 10)

Format of `docs/arch/semantic-tree.md` §17.

```text
Toolbar "Recast actions"                                   #recast/bar
   Button "Cast" …                                         (§A)
   MenuButton "Method" value=«POST» [haspopup]             #recast/bar/method
      {recast.method_menu}
Menu "Change method"                                       #recast/method-menu
   MenuItemRadio "GET" [checked?]                          #recast/method-menu/GET
      {mouse.recast_method(GET)}
   … POST, PUT, PATCH, DELETE, HEAD, OPTIONS
   MenuItem "Custom…"                                      #recast/method-menu/custom
      {mouse.recast_method(custom)}
Dialog "Custom method"                                     #recast/method-custom
   Field(Text) "Method" value=«…»                          #recast/method-custom/method
      {SetValue, nav.confirm, nav.cancel}
   Button "Set method" {nav.confirm} · Button "Cancel" {nav.cancel}
```

- **Keys**: fixed names under the tool; the menu rows are keyed by the
  method name. No domain id (the picker acts on the shown item).
- **Target-controlled text**: the button's value is the method as the
  request holds it (it may come from a proxied request): `Origin::Target`,
  escaped, cut at 8 cells. The preset rows and the dialog copy are ours.
- **Actions and exposure**: `recast.method_menu` and the rows edit the
  draft only; nothing is sent and scope is not touched, so they are
  `Write` for agents (as any request edit), never `Send`.
- **Layout**: the button is one give-way unit of the bar (rank before
  `[ + New ]`); hidden by a narrow bar it stays in the tree (`HIDDEN`),
  and the request pane's menu carries the same rows.
- Today's code records `HitTarget::Button(recast.method_menu)` for the
  button and the menu's own rows; no new hit-target kind.

### Tutorial checklist (method picker)

- Main tutorial:  none (chapter 4 edits a parameter and casts; no step
  changes a method).
- First visit:    none.
- Live tip:       none (the button names the method and carries `▾`).
- Practice:       none.
- Last card/help: none (`recast.method_menu` is in the palette and the
  help overlay, unbound; the bar and the request menu show it).
- Data and test:  not needed; the tutorial test runs unchanged.

## G. Convert the request: body format and method [D6 UI] — **build after ST5**

Status: spec, 2026-12-19; engine built (D6, §G.8), UI not. The engine is on
`feat/recast-conversions-core` as **D6** (`hexe_core::recast::convert`:
`BodyFormat`, `convert_body`, `change_method_to`, `ConvertError`,
`ConvertNote`); its doc comments point here for the mapping table (§G.1)
and the method/body matrix (§G.2). The UI is **built after ST5** (user,
2026-12-19), as tree nodes drawn by the existing role renderers (rule 10:
no new `HitTarget` kind, no private focus enum); lens shell only. Keys are
`{action.id}` placeholders; suggestions in `keybindings.md` §3.11 ("Post-ST
UI specs"). Checklist: **D6 UI** (`depends: D6, ST5`).

"Turn this form into JSON", "make this a file upload", "send this GET as a
POST": edits of the shown draft only. **Nothing is sent** (rule 9), every
conversion is **one undo step** in the request editor, every byte outside
the body, the `Content-Type` header and (with Auto length) `Content-Length`
stays as written (rule 2), and a refused conversion leaves the request
exactly as it was and says why.

### G.1 Body formats and what converts

Four formats, in this order everywhere (menus, palette, the bar's chip):
`URL-encoded form`, `multipart form`, `JSON`, `XML` (`BodyFormat::ALL`,
labels from `BodyFormat::label`). All four go through one model, an ordered
list of named fields (a value or a file); JSON is one object of scalars or
arrays of scalars, XML one root element of leaf elements.

| From → to | What happens | Refused when (reason as the core words it) |
|---|---|---|
| any → the same format | nothing; toast `The body is already JSON` | — |
| form → multipart | one text part per field, in order; random boundary (`----HexeFormBoundary…`, never in the content) | a name that cannot be a part name (`"…" cannot be a multipart name …`) |
| form → JSON | one member per field, values as strings; repeated names become one array (`DuplicatesGrouped`) | a name or value that is not UTF-8 |
| form → XML | `<root>` with one child per field | a name that is no XML element name; text XML 1.0 cannot carry |
| multipart → form / JSON / XML | text parts become fields | a **file part** (`"avatar" is a file; only multipart holds files`); a part with extra headers (`part "x" has headers only multipart keeps`); a part with no name; too many parts |
| JSON → form / multipart / XML | members become fields; numbers, booleans and `null` become text (`TypesFlattened`); an array becomes repeated fields | a nested object or array (`"user" holds a nested object or array`); an empty array (the field would vanish) |
| XML → form / multipart / JSON | leaf children become fields | attributes, mixed content, comments, processing instructions, a DOCTYPE (`the XML has attributes, which the other formats cannot hold`) |
| any source | — | an empty body (`the body is empty`); a `Transfer-Encoding` body (`framed`); a `Content-Encoding` body (`encoded (gzip)`); several different `Content-Type` headers; a charset other than UTF-8; a body that is none of the four; a malformed body (`the JSON body is malformed: …`) |

Normalisations that lose no value are named in the toast, not refused:
`TypesFlattened` → `numbers and true/false are text now`,
`DuplicatesGrouped` → `repeated names became one array`, `BareKey` → `a
field without = reads as empty`, `EmptySegments` → `empty & segments
dropped`.

### G.2 Method changes that move parameters

The K1 method picker (§F) keeps its rows and copy; `change_method_to`
replaces `change_method` under it. What is new is **which format a query
becomes** when it moves into a body:

| From → to | Effect |
|---|---|
| query method → body method (`GET HEAD OPTIONS DELETE` → `POST PUT PATCH`), empty body, non-empty query | the query becomes a body **in the chosen format** (default `URL-encoded form`, which takes the query bytes verbatim); the query is removed; one `Content-Type` |
| body method → query method, non-empty body in one of the four formats | the body's fields are appended to the query; body and `Content-Type` removed. Refused for a file part, a nested JSON value, or a target with a `#fragment` |
| body method → query method, empty body | every `Content-Type` removed |
| anything else (a body already there on the way to a body method, nothing in the query, same class, a custom method, a `Transfer-Encoding` request) | the token only |

The picker gains **one row above the methods**, shown only when the change
would move a non-empty query into an empty body (a query method with a
query): `Query becomes  ‹ URL-encoded form ›`, a choice field cycled by
`{recast.method_body_format}`, `←`/`→` on the row, or a click on `‹ ›`. It is
remembered per tab for the session. The muted line over the rows becomes
`Parameters move between query and body`.

```text
  Parameters move between query and body       (muted, not a row)
  Query becomes  ‹ JSON ›                      (choice row)
✓ GET
  POST
  …
  Custom…
```

### G.3 Where: the bar, the request menu, the palette

- **The bar**: after `[ POST ▾ ]` a body chip **`[ JSON ▾ ]`** (the body's
  format as `source_format` reads it: `form`, `multipart`, `JSON`, `XML`;
  `no body` muted when empty; `other` muted for a body none of the four
  formats). A click opens the **Convert body** menu (`recast.body_menu`). Give-way
  rank: right after the method button (the second whole button to go);
  hidden by a narrow bar it stays in the tree (`HIDDEN`) and the request
  menu carries the same rows.
- **The request pane's menu**: after `Change method ▸`, a row `Convert
  body ▸` with the current format beside it; its submenu is the Convert
  body menu (one submenu level, `interaction.md` §8 rule 2).
- **The palette**: `Convert body to URL-encoded form`, `… to multipart form`,
  `… to JSON`, `… to XML` (`recast.body_to_form`, `.body_to_multipart`,
  `.body_to_json`, `.body_to_xml`), `Add a file part…`
  (`recast.body_add_file`), `Convert body…` (`recast.body_menu`). Typing
  `json`, `xml`, `multipart`, `upload`, `file` finds them. No default keys.

**The Convert body menu:**

```text
  Body is JSON · 3 fields                       (muted, not a row)
  URL-encoded form
  multipart form
✓ JSON
  XML                  "user" holds a nested object or array
  ─────────────
  Add a file part…
```

- The current format is ticked; Enter on it toasts `The body is already
  JSON`.
- **Rows are checked when the menu opens.** The menu opens at once with
  every row enabled and a muted `checking…` in the key column; a dry run
  of `convert_body` per format runs on the blocking pool (rule 5: a body
  can be megabytes) and each row then shows either nothing (it converts),
  its notes muted (`numbers become text`), or, **disabled**, the core's
  reason (a run-time reason, so the list may grow to 96 cells,
  `interaction.md` §8, QA-TX9-T6; the status line shows the whole reason
  while the row is highlighted). A stale answer (the request changed) is
  dropped. Choosing a row before its check returned runs the conversion:
  the real call decides and refuses with the same words.
- Reasons are target text (field names): escaped, cut at 40 cells by the
  core and in the middle by the menu, never a label.
- `Add a file part…` is disabled with a reason on a query method (`no body
  on GET · change the method first`) and on a `Transfer-Encoding` or
  `Content-Encoding` body (the core's reason).

### G.4 The file-upload example: `Add a file part…`

The entry point for "make this request upload a file" (the example the
user asked for). From the Convert body menu, the request menu's submenu or
the palette (`recast.body_add_file`). A form dialog (the `form` and
`field` role renderers, as Recast's group dialog):

```text
┏ Add a file part ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┓
┃  Field name    file▏                                               ┃
┃  Content       ‹ a file › · typed text                             ┃
┃  File          ~/work/probe.png                  Tab completes     ┃
┃  Filename      probe.png                                           ┃
┃  Content-Type  image/png ▾                                         ┃
┃  The body becomes a multipart form · 3 fields kept · nothing sent  ┃
┃                                    [ Add part ]   [ Cancel ]       ┃
┗━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┛
```

- **Field name** (text, default `file`, or the name of the request's only
  existing file part). **Content**: `a file` (default) or `typed text` (a
  multi-line field for small hand-made content, at most 64 KiB).
- **File**: a path field with the save prompt's path completion
  (`message-views.md` §2.3: Tab completes, off the UI thread, `~` kept,
  names listed on the note row). The file is read on the blocking pool
  when `[ Add part ]` is pressed, at most **8 MiB** (`Not added · the file is
  over 8 MiB`); `Not added · no such file`, `not permitted`, `is a folder`
  keep the dialog open with the reason on the note row.
- **Filename**: defaults to the path's last part and follows it until the
  user edits it; it is **sent to the target as written** (that is the
  point of the test: `../x.php`, `a.png.php` are allowed), so it is the
  user's text, not cleaned; only what no header can hold is refused by the
  core (`"…" cannot be a multipart name (quote, backslash or control
  byte)`), shown under the field in `danger` (`Field` `INVALID`).
- **Content-Type**: a choice guessed from the file name
  (`application/octet-stream` when unknown) with an editable `Other…`
  (control bytes refused by the core: `part "file" has a content type with
  control bytes`).
- **The note row** says what happens before it happens: `The body becomes
  a multipart form · 3 fields kept · nothing sent` (form, JSON or XML body:
  converted first by §G.1, refusals shown here and `[ Add part ]`
  disabled); `Adds a part to the multipart body · nothing sent`; `The
  empty body becomes a multipart form · nothing sent` (body method, empty
  body).
- `[ Add part ]` (primary) writes the conversion and the new part as **one
  undo step**; toast `File part probe.png added · 12.4 KiB`. `[ Cancel ]`,
  `Esc` or a click outside change nothing. The new part is appended last.
- **Engine need (D6):** an `add_file_part(request, Field::file(…),
  ConvertOptions)` entry next to `convert_body` (convert to multipart by
  §G.1 if needed, append the part, one result); `Field::file` and
  `build_multipart` exist on the lane already.

### G.5 Results and errors (copy)

Toasts (≤ 44 cells; the level glyph first):

| Case | Toast |
|---|---|
| converted | `✓ Body is JSON now · 3 fields` |
| converted with a note | `✓ Body is JSON now · numbers became text` (first note; all notes in the toast's detail and the status line) |
| already that format | `✓ The body is already JSON` |
| refused | `✗ Not converted · <short reason>`: `nested object in "user"`, `"avatar" is a file`, `the body is empty`, `body is gzip-encoded`, `body is chunked`, `not UTF-8 text`, `XML has attributes`, `malformed JSON` (the full core reason in the status line while the toast shows and in the Convert body menu row) |
| method moved a query into JSON | `✓ Method POST · query is now a JSON body` (§F's toasts gain the format word) |
| method refused for a fragment | `✗ Method not changed · the target has a #fragment` |
| file part added | `✓ File part probe.png added · 12.4 KiB` |
| no tab | the bar's `No request yet · …` toast |

Nothing is ever converted partially: a refusal changes no byte, so there is
nothing to undo. `Content-Length` follows the tab's Auto length (on by
default); off, the pane's length cue says what is wrong, as after any edit.

### G.6 Tree schema (rule 10)

Format of `docs/arch/semantic-tree.md` §17; under `#recast/recast-tab:<t>`.

```text
Toolbar "Cast bar"                                            #bar
   MenuButton "Method" = «POST» {recast.method_menu}           #bar/method     (§F.1)
   MenuButton "Body" = "JSON" | "no body" | "other" {recast.body_menu}   #bar/body
Menu "Change method"                                          #method-menu    (§F.1, plus:)
   Field(Choice) "Query becomes" = "URL-encoded form" | "multipart form" | "JSON" | "XML"
      [hidden unless a query would move] {recast.method_body_format}     #method-menu/body-format
Menu "Convert body" description="Body is JSON · 3 fields"     #body-menu
   MenuItemRadio "URL-encoded form" [checked?, busy (checking)?, disabled?]
      description=«reason» {recast.body_to_form}               #body-menu/form
   MenuItemRadio "multipart form" … {recast.body_to_multipart} · "JSON" … {recast.body_to_json} · "XML" … {recast.body_to_xml}
   MenuItem "Add a file part…" [disabled?] description=«reason» {recast.body_add_file}   #body-menu/add-file
Dialog "Add a file part" [modal] ctx=recast_file_part          #file-part
   Field(Text) "Field name" = «file»                           #file-part/name
   Field(Choice) "Content" = "a file" | "typed text"           #file-part/content
   Field(Path) "File" = «~/work/probe.png» {SetValue, nav.focus_next (complete)}   #file-part/path
   MultilineTextInput "Text" [hidden unless typed text]       #file-part/text
   Field(Text) "Filename" = «probe.png» [invalid?] description=«reason»   #file-part/filename
   Field(Choice) "Content-Type" = «image/png»                  #file-part/type
   Status "Note" = "The body becomes a multipart form · …" | «Not added · …»   #file-part/note
   Toolbar "Buttons" → Button "Add part" (Primary, disabled?) {nav.confirm} · Button "Cancel" {nav.cancel}
```

- **Keys**: fixed slot names; menu rows keyed by the format's id (`form`,
  `multipart`, `json`, `xml`). No domain id (they act on the shown item).
- **Target-controlled text**: the method and body-format values on the bar
  (`Origin::Target`, the format word is HEXE's but derived from the
  target's `Content-Type`), every refusal reason that quotes a field name,
  the default field name taken from an existing part. The path, file name,
  typed text and content type are the user's.
- **Actions and exposure**: every action here edits the draft only and
  sends nothing; `recast.body_add_file` also **reads a local file**. Per
  `semantic-tree.md` §12 they are **`Never`** for agents through the tree
  (a draft edit through `ui.act` is not on the reviewed `Act` table; the
  Apprentice changes a request only through its domain tools). Opening the
  menus is `Read`.
- **Layout**: the body chip is one give-way unit of the bar; the dialog is
  `min(72, W−4)` wide, its note row the first to go at 16 rows; every field
  stays in the tree.
- **No new hit-target kind**: the chip is a `Toolbar` button, the menus are
  `Menu` nodes in the menu role renderer, the dialog the `form`/`field`
  roles (QA-2777).

### G.7 Tutorial checklist (D6 UI)

- Main tutorial:  none (chapter 4 edits one value and casts; no step converts a body, and adding steps to the Recast chapter is not wanted for an advanced edit).
- First visit:    none (the Recast tour stays about casting; the body chip names itself).
- Live tip:       `recast-body-convert`: the first time the user pastes or types a JSON object over a form body in Recast (the request's `Content-Type` and its body's sniffed format disagree after an edit) → "The body chip converts between form, multipart, JSON and XML · `{recast.body_menu}`". Look only, nothing is sent. Once a session, three showings in all.
- Practice:       none (the tutorial never asks for a file to be read from the user's disk).
- Last card/help: none on the last card (QA-2305: no chapter teaches it); help lists `recast.body_menu`, `recast.body_to_*`, `recast.body_add_file`, `recast.method_body_format` with their live keys or `no key`.
- Data and test:  the tip's moment and words are tutorial data; the headless tutorial test resolves `{recast.body_menu}` and plays the moment. Built in D6 UI.

### G.8 Engine semantics (D6, built; UI waits for ST5)

`hexe_core::recast::convert`. Pure functions on an `HttpMessage`, no I/O,
linear in the body; the UI calls them off the UI thread for large bodies
(§G.3 dry runs).

| Function | Does |
|---|---|
| `source_format(msg)` | the body's `BodyFormat`: `Content-Type` first (several must agree; `+json`/`+xml` suffixes and `text/json`/`text/xml` count), else sniffed JSON, XML or form; refuses framed, encoded and non-UTF-8 bodies |
| `read_fields(msg)` | the format, the fields and the notes (what the chip's `3 fields` counts) |
| `convert_body(msg, to, &ConvertOptions)` | §G.1; `ConvertOptions { fix_length, boundary, xml_root }` (defaults: on, random, `root`) |
| `change_method_to(msg, method, body_format, fix_length)` | §G.2; returns the new request, the `MethodChange` and the notes of the move (`TypesFlattened` when JSON numbers went into the query, for §G.5's toast). A body none of the four formats hold (plain text, encoded, another charset), and an `OPTIONS *` target, give `BodyKept`: token only, the body stays, as in §F |
| `add_file_part(msg, Field::file(…), &ConvertOptions)` | §G.4; returns `PartAdded { before, notes }` (`before: None` = the body was empty) |
| `build_multipart(fields, boundary)`, `new_boundary()`, `valid_boundary()`, `form_encode()`, `form_decode()` | the building blocks, public for Ritual and plugins later |

Details the tables above leave open:

- **Encodings.** Form: WHATWG urlencoded (letters, digits and `*-._` as
  they are, space as `+`, the rest `%XX`; reading, `+` is a space and a
  broken `%` stays). JSON: `"`, `\` and controls escaped (`\n`-style or
  `\u00XX`), everything else raw UTF-8; numbers keep their literal text
  (`-1.50e+3`), `null` becomes empty. XML: `&`, `<`, `>` escaped, CR as
  `&#13;`, other C0 controls and U+FFFE/U+FFFF refused; element names are a
  letter or `_` then letters, digits, `-_.`, not `xml…`, no `:`; reading
  normalises CRLF and lone CR to LF before resolving references, as an XML
  processor does.
- **Multipart.** CRLF everywhere; each part `Content-Disposition:
  form-data; name="…"` (plus `; filename="…"` and `Content-Type`,
  `application/octet-stream` when none is given, for a file), a blank line,
  the value bytes as they are (binary, NUL, CRLF and `--…` lines included).
  A name or filename with `"`, `\`, CR, LF or NUL is refused rather than
  escaped (servers disagree on escapes). The boundary is
  `----HexeFormBoundary` + 24 random letters/digits and is checked never to
  occur in the content; a boundary given in the options must be 1–70 token
  characters and is refused if it occurs. Reading refuses a body without a
  close delimiter, a part without a header block or a name, `filename*`,
  other parameters or headers, and a text part with a `Content-Type`; the
  preamble and epilogue are not read (servers ignore them).
- **Headers.** Exactly one `Content-Type` after a conversion: the first one
  keeps its place and spelling, later ones are removed. A request left
  without a body (a body method turned query method) loses **every**
  `Content-Type`. `Content-Length` is set (duplicates removed) when
  `fix_length` is on, removed with the body, and otherwise left as written.
  Every other byte is untouched; the parsed view is recomputed from the new
  bytes, so every span is valid.
- **Refused, not converted:** see `ConvertError` (one variant per reason
  in §G.1/§G.5; field names in reasons are cut at 40 characters and are
  target text).

**The file-upload example** (`crates/hexe-core/src/recast/convert/testdata/upload.http`,
used by the tests). "`$_FILE`" in the request is PHP's `$_FILES`: for
this request PHP fills `$_POST['user']` with `alïce` and
`$_FILES['avatar']` with `name` `me.png`, `type` `image/png` and the
uploaded bytes:

```http
POST /profile/upload.php HTTP/1.1
Host: shop.example
Content-Type: multipart/form-data; boundary=----hexeFixtureBoundary7MA4YWxkTrZu0gW
Content-Length: 335

------hexeFixtureBoundary7MA4YWxkTrZu0gW
Content-Disposition: form-data; name="user"

alïce
------hexeFixtureBoundary7MA4YWxkTrZu0gW
Content-Disposition: form-data; name="avatar"; filename="me.png"
Content-Type: image/png

‹PNG header bytes, a NUL, CRLF, a "--not-the-boundary" line, 0xFF 0xFE›
------hexeFixtureBoundary7MA4YWxkTrZu0gW--
```

(every line break is CRLF). `add_file_part` with
`Field::file("avatar2", "../x.png.php", Some(b"image/png".to_vec()), bytes)`
appends a third part before the close delimiter, leaving the first two and
the boundary byte for byte; converting this body to a form, JSON or XML is
refused with `"avatar" is a file; only multipart holds files`.
