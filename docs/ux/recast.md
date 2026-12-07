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
 1 POST /api/login •   2 GET /a ↻   3 GET /b ✗  +           ← tab strip (§3)
 Target https://shop.test:443                       ^L edit  ← target bar (§4)
┏ ▸ Request · 3/7 ━━━━━━━━━━━━━━┓┌ Response ── 200 OK · 97 B · 87 ms ┐
┃  1 POST /api/login HTTP/1.1   ┃│  1 HTTP/1.1 200 OK                │
┗━ Ln 1, Col 1 · 0/124 B ━ JSON ┛└─ 1:1 · 0/97 B ━━ read-only · JSON ┘ ← EditorStatus in border
```

- `Cols` 50/50, stacking to `Rows` below 80 columns (R10, verified at
  79×24). Tab order: Request, Response. The strip and target bar are not
  panes. They are mouse targets, and every capability they offer is also
  a palette action.
- No tab: the strip shows `+ New tab` and both panes show empty states
  (Request: `No request yet` · `{recast.send_to} on any message sends it
  here` · `Or paste a request or curl command` · `{recast.tab_new} opens a
  blank request`; a line whose action is unbound is dropped). Going to
  Recast (the navigation menu's `r`, a tab click, `recast.switch_to`) never
  makes a tab: it keeps the tabs, the active one and its cursor (user
  decision 2026-11-27).
  Typing or pasting into Request opens a tab (as built, good).

## 3. Tab strip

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
- **Active tab:** `selection_fg` on `selection`, bold (16 colours and
  `none`: bold + underline). This is the shared sub-tab style
  (`theme.md` §5). As built it uses `text` on `selection`. Switch to
  `selection_fg`.
- Overflow: `‹ ` / ` ›` slots in `accent`, the same window algorithm as
  the tool bar, and `+` pinned right. Verified at 80 and 120 columns.
- **`↻` is static (decision 5: accepted).** The app redraws on demand, and
  an animation would need a steady timer, which costs CPU while idle.
  The state is carried by the glyph, the response title `↻ Sending · Esc
  cancels` and the `Esc cancel` hint. Fold into D2+: while a send is in
  flight, a 1 Hz tick may update an elapsed counter in the response title
  (`↻ Sending 4 s · Esc cancels`), so a slow server does not look like a
  hang. The tick stops when the send ends.
- Mouse: press on a label activates it, `+` opens a blank tab, `‹ ›` step.
  **Change (§12 #5): double-click on a label renames** (convention parity). Close,
  duplicate and rename by right-click go to the E3 tab menu.

## 4. Target bar

- ` Target ` muted, value bold (`https://shop.test:443`; the default port
  stays explicit). Not set: `not set · click here to set it` in `warn`.
  Editing turns it into a `[text_input]` field with
  `Enter sets · Esc cancels`, and the panes render unfocused (good). Send
  with no target opens the field and toasts `Set the target first · Enter
  sets it` (good).
- **Change (§12 #3):** the bar shows how to edit it. Right-aligned muted
  `^L edit` (a mouse target like the whole bar). When unset:
  `not set · Ctrl+L or click to set it`.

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
| Next/previous tab | `Ctrl+.`/`Ctrl+,`, `Alt+.`/`Alt+,` | as before | Past the ends, carries on as next/previous tool (R6). |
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
| target bar editing | `Esc cancel` (decided at sign-off). Enter is a typing key in `[text_input]`, and the bar itself prints `Enter sets · Esc cancels` on its right, where the eye already is. |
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
under the target bar saying where its request came from:

```
 Target https://192.0.2.10:443                                  ^L edit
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
(2026-11-18) override the brief here:** (a) the pane the brief calls the
Inspector is named **Cast Settings** (UI text, action titles, the button
`[ Cast Settings ]`, ids `cast_settings.*`); (b) Cast Settings has a small
**options** panel for the current request (HTTP version, follow
redirects); (c) redirects are **not** followed by default: a `3xx` offers
a `follow redirect` control; (d) `[ + New ]` lives in the action bar only
(the context line's `+` is gone under the lens shell; the classic tab strip
keeps its `+`); (e) groups are Q3. **Built:** §A in Q2 (lens shell only),
§C/§D in Q4. **Lens shell only** for the bar and the attempts strip (they
need the context line); the classic Recast keeps its tab strip and target
bar unchanged and reaches the same actions by key, palette and menu.
Sections below are lettered so other specs can cite them.

## A. Action bar and attempts strip [Q2, built]

### A.1 Where it is

One row directly under the context line, full width of the Recast area, on
`bg`. It is not a pane and takes no focus (exactly one focus cue stays). The
context line keeps the item switcher, the target and the attempts strip
(A.5); the bar holds the verbs. Chrome at 80×24: context line, bar, header
rule, status line = 4 rows, so **content is 20 rows (was 21)**. At 60×16:
12. Rows are hit regions in the existing hit map; none of this is drawn in
the classic shell (it would change the classic target bar; Q2 builds it for
the lens shell only).

### A.2 Buttons

Q2: `[ Cast ]` on the left; `[ Cast Settings ]  [ + New ]` right-aligned.
Q3 adds `[ Cast group ]`, the group chip and `[ Group… ]` in the places of
mock 3 (`bar.rs` gives every button a drop rank, so they slot in).

| Button | Action | Key | State and copy |
|---|---|---|---|
| `[ Cast ]` | `recast.cast` | `Ctrl+Space`, `F5` | default button: `button(false, true)`. Sending: it reads `[ Cancel ]` (`recast.cancel`, as the `↻` click). No tab: disabled (`text_disabled`), a click toasts `No request yet · … sends one here` (as the key does). No target: the click opens the target field and toasts `Set the target first · Enter sets it` (as the key does) |
| `[ Follow redirect ]` | `recast.follow_redirect` | none (palette) | Q4, §C.10: only while the shown attempt is a `3xx` with a usable `Location` and Follow redirects is off |
| `[ Cast group ]` | `recast.cast_group` | `Shift+F5` (`F18`) | Q3 (not built). **drawn only when the shown item is in a group**. Reads `[ Cast group · at once · 3 ]` in the `at once` mode; `[ Cancel ]` while a group cast runs |
| group chip | `recast.group_mode_menu` | none (palette) | Q3 (not built), B.3 |
| `[ Group… ]` | `recast.group_dialog` | `Ctrl+F5` | Q3 (not built), B.4 |
| `[ Cast Settings ]` | `cast_settings.toggle` | `Shift+F7` (`F19`), provisional | plain; **bold + underlined while the pane is open** (`none`: also bold + underlined; the bold is the cue) |
| `[ + New ]` | `recast.tab_new` | `Ctrl+N` | the only `+` under the lens shell (decision d) |

- **Same `Action` as its key, one hit region each, `hovered()` on hover**
  (underline in 16 colours and `none`). A click runs on press, as buttons
  do (`hit.rs`); a destructive confirm is never behind a bar button.
- **The cast spot (QA-1843, fix round).** `[ Cast ]` becomes `[ Cancel ]`
  in the same cells on press (and `[ Cast group ]` too), so a double click
  used to cast and cancel at once. Both are a `HitTarget::Label` whose
  press is the key's action and whose double and middle presses do nothing
  (`bar::spot_hit`); the pointer counts the flipped label as the same
  control (`hit::same_spot`), so the second press of a double click is
  swallowed. A later, separate click on `[ Cancel ]` cancels as usual; the
  keys are unchanged.
- `Esc` while sending cancels; the bar's `[ Cancel ]` is the same.
- Tokens: `button(false, true)` for the default, `button(false, false)` for
  the rest, `text_muted` labels in the chip, values `text`, `▾` `text_muted`
  (brief §7). No new colour.

### A.3 Give-way (when the row is short)

Buttons give way **from the right**, each as a whole; `[ Cast ]` never
drops. Q2 order: (1) `[ + New ]`, (2) `[ Cast Settings ]`; with Q3: (1) the
chip's mode text (`· sequence, one connection`), (2) the chip's `· 3 of 3`,
(3) `[ + New ]`, (4) `[ Cast Settings ]`, (5) `[ Group… ]`, (6) the chip's
name (`group login flow` → `group …`, not below 8 cells), (7) the chip, then
`[ Cast group ]`. A dropped button's action stays in the palette and its
key. The give-way is a pure function of the width (`bar::layout`, no stored
state); at Q2 every button fits from 32 cells.

### A.4 Mouse

Click runs; hover lights; a click on empty bar does nothing. Every button
is also a palette row (`Cast request`, `Toggle Cast Settings`, `New Recast
tab`). Keyboard-only users reach the verbs by their keys (A.2 column) and
the palette; the bar is a pointer affordance and a legend.

### A.5 Attempts strip (right edge of the context line)

Replaces the `3/3` history position of U2 (shell.md L7): `attempts 1 200  2
200  3 201`, one item per cast kept in the tab's history (each cast is
kept). `attempts` `text_muted`; each item `n status` with the status in its
`http.status_*` colour, bold; the shown one bold + underlined. `✗` replaces
a failed attempt's status (`danger`), `↻` the one in flight (a click
cancels it), `draft` the unsent draft (`warn`, drawn last, underlined when
the draft is shown). A click selects that attempt
(`Action::RecastHistorySelect`, id `recast.history_select`, a runtime
mouse action like `RecastSelectTab`, palette-exempt); `Alt+←/→` and the
history keys step as today. **Give-way** (after the active tab title is
cut): older attempts first (`‹ 4 more`, a click steps back), then the word
`attempts`, then everything but the shown attempt (`3 201`), then the old
`3/3`. The target never drops (L7).

**Change marks** (`▎` in the gutter for lines that differ from the captured
request) **[Q3, built]:** a tab keeps `original`, the bytes it was created
from (Send to Recast from a captured request, or a paste: raw request or
curl, as a new tab or into a blank one); a blank `[ + New ]` tab has none,
and tabs saved before Q3 have none, so they never show marks. Under the
lens shell the request editor draws `▎` in `warn` in the gutter's last
column on each line of the **shown** request that differs from `original`
(changed or inserted; a deleted line marks nothing after it; CRLF → LF is a
change; bytes compared as bytes, non-UTF-8 included). The line diff is the
Comparer's budgeted Myers (`hexe_core::recast::marks`), computed after an
edit (cached by the shown buffer), never in `render`; over 4 MiB or 100 000
lines it draws none. **Off the UI thread (QA-1847, fix round):** a request
up to 64 KiB is diffed at once; a larger one on a worker (tokio's blocking
pool), one job per tab, and the old marks stay on screen until the new ones
land (a result for a buffer edited meanwhile starts the job for the buffer
shown now). Display only: the bytes are never touched. The classic shell
draws no marks. `original` is saved with the tab (`recast.json` v2). In
`none` and 16 colours the mark is the `▎` glyph itself, not only its colour.

### A.6 `[ + New ]`

`recast.tab_new` (`Ctrl+N`). Under the lens shell the bar's `[ + New ]` is
the only `+` (decision d: the context line's tab switcher has no `+`); it
gives way first, and `Ctrl+N` and the palette always reach it. The classic
tab strip keeps its `+` unchanged.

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
- Mark rows: Recast's bench takes marks (`space` marks the shown item and
  shows the next; a click on a rail bench row marks it); `Act on N marked`
  → `Group N items…` opens state 1 for them in bench order.
- The status line names the group (`Recast › login flow · 3 of 3`) while
  the shown item is in one (the context line's `position`, read by
  `status_bar::lens_left` for a tool with no lens); a Recast dialog shows
  its own title as before. Mark rows over the bench is lens-only (the
  classic shell has no bench).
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

### B.5 The bench shows a group

Under the rail (L10) a group is a heading with its members indented in
order (mock 3): `▼ login flow` (collapsed `▶`), each member `title  attempts`,
the shown item `▸` (exactly one `▸` in the rail; a heading never carries it
unless the cursor is on it). Groups sit at the place of their first member's
tab, ungrouped items keep tab order. **As built (fix round):** a click on
the heading shows its item and collapses or expands the group
(`ShellCmd::BenchHeading`); `recast.group_collapse` (`ctrl+shift+f5`,
provisional; palette `Collapse or expand group`) does it for the shown
item's group. State is per session. A collapsed group is its heading
`▶ (3) login flow` (the count first, so a narrow rail never cuts it) over
one row: the shown member when it is one of them (with its `▸` and state
marker), else the first member. **Right-click** on a member row or a
heading (Recast in front) shows that item and opens the group menu: `group
<name>` (muted), `Cast group`, `Rename group…`, `Change mode…`,
`Collapse`/`Expand`, `Group…`, `Delete group…`, then `item <title>`
(muted), `Remove from group` (`recast.group_remove_item`). Every row is the
key's or the dialog's `Action`. **As built (QA-2321, 2026-11-20):** the item
section's `Ungroup all…` ran `recast.group_delete` again under a second name
(one menu, one command, one name), so it is gone; `Delete group…` (the delete
confirm; items stay open) is the one row for it. An item in no group offers `Add to group…`. Heading text
`text_muted`, members `text`. Under 150 columns the group shows only as the
chip and the dialog (there is no rail). Mark rows applies to bench items
(`shell.md` L22).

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
`[text_input]` over `[cast_settings]` (no `[inspector_edit]` /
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
  33 / inspector 33` of the Recast area.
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
- `Cookies 1  sid = c0ffee1234`; `Headers 5  Host · User-Agent · …` (names
  only; values stay in the editor); `Points 4   F9 reveals them` (the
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
  out-of-scope hop sends nothing and toasts `Not followed · out of scope:
  <target>`. On: redirects are followed directly with today's hop limit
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
(`cast_settings.activate`), `← → h l` and `1 2 3 4` views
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


## Tutorial checklist
Keys are action ids, never chords (`tour.md` §6.3). Covers §A–§D: the action bar, attempts strip, groups, the Cast Settings and Recast's tools.
- Main tutorial:  chapter 4 (Recast), steps 2 to 8 (`tour.md` §7): `row(selected)` · makes it yours to change, nothing is sent yet · `recast.send_to`; `button(recast.cast)` · cast it once as it is · `recast.cast` then `attempt count is 1`; `region(request body line)` · change `3` to `-3`, then cast · `body contains "qty":-3` and `attempt count is 2`; `context(attempts › 1)` · step back to the first attempt · `recast.history_select.1`; `region(change marks)` · what you changed from the captured request · `tutorial.next`. **Needs from this spec:** `[ Cast ]` (§A.2, Q2), the attempts strip (§A.5) and the change marks. The attempts strip is assigned to Q2 by `shell.md` L18 but not named in Q2's checklist line; **change marks have no item** (recommend Q2, `tour.md` §20.2).
- First visit:    Recast (if chapter 4 was skipped): `[ Cast ]` sends only when you press it (look) · where attempts appear · `{recast.tab_new}` opens a new item. Look-only: never asks for a cast in the user's own project.
- Live tip:       the first selection in a request → Select bytes and Cast Settings decodes them. Press `{pivot.open}` to pivot on them. (Q4); a `curl` command pasted outside a Recast request → Paste a curl command into Recast to get the request.
- Practice:       Cast two requests as a group · hint: mark both on the bench, then group them · done when: a group cast recorded two attempts (Q3; state check: the shown item is in a group and at least two of its members gained an attempt from one cast, i.e. two `ToolSource::Recast` rows with one `session_id` `recast-group:*`). Decode a value and edit it · hint: select it and open the Cast Settings · done when: an edit through Cast Settings changed the request (Q4, state check `edit applied cast_settings`).
- Last card/help: `recast.send_to` — recast a request; `recast.cast` — cast; `cast_settings.toggle` — Cast Settings; `recast.group_dialog` — group requests
- Data and test:  the steps are in the tutorial data and the tutorial test passes (Q6 builds the tutorial engine; Q2/Q4 add no tutorial data).
- `{{name}}` highlighting (2026-11-20): none (no step casts a group with a capture; the practice "Cast two requests as a group" needs no placeholder).
- Anchors owed to Q6 (built in Q2/Q4): `button(recast.cast)` = the bar's cast spot, a `HitTarget::Label` whose press is `recast.cast` (row 1 under the lens context line; QA-1843); `context(attempts › N)` = `HitTarget::Button(Action::RecastHistorySelect(Some(N-1)))` on row 0 (completes chapter 4 step 6 on that action or `recast.history_prev`); `button(cast_settings.toggle)` = the bar's `[ Cast Settings ]`; the pane = `HitTarget::Pane { pane: 2 }` of Recast; its buttons `cast_settings.edit_decoded` / `.transmute` / `.copy_decoded`; the layer rows `mouse.cast_settings_row`. Practice "Decode a value and edit it": select a value → `cast_settings.toggle` → `cast_settings.edit_decoded` → `cast_settings.apply` (state check: the request differs from before only inside the selection). **Change marks are built (Q3, §A.5):** chapter 4 step 7's `region(change marks)` is the request editor's gutter (Recast's `LayoutNote::Editor`, slot 0, `EditorView::gutter`), shown when the request differs from the tab's `original`. Q3 anchors: `button(recast.cast_group)` = the bar's `HitTarget::Label` whose press is `Action::RecastGroup(GroupCmd::Cast)`; the group chip = `HitTarget::Button(Action::RecastGroup(GroupCmd::ModeMenu))`; `button(recast.group_dialog)` = the bar's `[ Group… ]`; the bench group heading = the rail row `  ▼ <name>` (`  ▶ (N) <name>` collapsed; its hit is `ShellCmd::BenchHeading(N)` of the item under it) and the navigation menu's disabled row `▼ <name>`. Q3 adds no tutorial data (the tutorial engine is built in parallel).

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
  excluded by <rule>` (the rule as Scope lists it; the host is on the
  target bar). The engine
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
  a click opens Settings › Scope), and the status line shows it in both
  shells. It outlasts the listener and the history count, as unseen Oracle
  hits do, and goes only when the row is too short or a toast needs the
  room. **Classic Recast has no bar marker** (classic has no action bar;
  its status line carries it).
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
