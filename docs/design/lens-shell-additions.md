# HEXE lens shell additions: build brief

This builds on the two briefs I gave you earlier: "HEXE shell v2 (lens shell): build brief" (Phase U) and "HEXE Apprentice rework: build brief" (Phase AP). Everything in them still holds: read both again first. This brief adds five things as their own phase, Q.

## A correction to the shell brief

In the shell brief's mocks the response header showed the status (`Response · 200 OK · …`) directly above the response's own first line (`HTTP/1.1 200 OK`). That is wrong. The rule is:

- **A header never repeats the bytes under it.**
- A message pane's rule carries its name, the message size and, for a response, the time: `Request · 276 B`, `Response · 194 B · 2 ms`. It shows the status only while the status line is not on screen: in the `render` view, or when the pane is scrolled past line 1.
- The header of an exchange shown beside or under the list (the exchange column's context line, the peek's rule, the Map card's preview rule) reads `#id · source · time of day`, for example `#11 · proxy · 13:46:10`. Size and time sit on the right of the peek's rule, or on the response rule.
- Recast's context line keeps the item, the target and the attempts with their statuses. The attempts strip compares attempts, so it stays.

The mocks below follow this. Apply it to the shell brief's mocks 1, 2, 4, 5, 6 and 9, and write it into `docs/ux/shell.md` in U0.

## What I want

1. **Quick menus on a chord.** `Ctrl+Shift+G` opens a navigation menu. A window appears, and one highlighted letter of each name goes there. The mouse works too.
2. **Recast tools.** Buttons to cast the request and to group requests. A form of Burp's Inspector: a small pane to the side with information, and a way to transmute the highlighted bytes.
3. **A shortcut for entering modes**, for example insertion mode.
4. **More scan options.** Today I can only clear finished scans. I want to rerun a scan, with adjusted settings if I like.
5. **A tutorial.** A guided tour in an example project that teaches the shortcuts and the UI. It highlights where to press, puts a description above that area and darkens the rest. On first use HEXE asks whether I want it. Each tab can show its own short tour the first time I visit it. A setting turns it on or off.

## What exists today (checked on main at 1486448; do not re-derive)

**Keys** (`crates/hexe-tui/assets/keymap.default.toml`)
- `ctrl+shift+g` is `findings.show` today. It is one of nine global chords that each go to one place: `recast.switch_to` (`ctrl+shift+r`), `proxy.show_intercept` (`i`), `proxy.show_history` (`h`), `proxy.show_websockets` (`w`), `oast.show` (`o`), `canary.show` (`m`), `scanner.show` (`s`), `findings.show` (`g`), `jobs.show` (`j`).
- `ctrl+g` is bound nowhere. A terminal without the kitty protocol delivers `ctrl+shift+g` as `ctrl+g`.
- F-keys in use: `f1` help, `f2` rename, `f4` Ritual start, `f5` cast and poll, `f6` render cycle, `f9` insertion toggle, `shift+f9` Apprentice halt, `shift+f10` menu. `f3`, `f7` and `f8` are free.
- `ctrl+shift+m` is `canary.show` globally and `ritual.pause` in Ritual, and without kitty it arrives as Enter. Do not use it for anything new.

**Recast**
- Actions: `recast.cast` (`ctrl+space`, `f5`), `history_next` / `history_prev`, `tab_next` / `tab_prev` / `tab_new` / `tab_close` / `tab_reopen` / `tab_rename` / `tab_duplicate`, `edit_target` (`ctrl+l`), `cancel`, `paste_as_tab`, `auto_content_length`, `template_change`. There is no grouping.
- Spec §8 defines bound groups with four send modes. `hexe_core::send` implements all four (`single`, `sequence.shared_conn`, `sequence.multi_conn`, `parallel.single_packet`) with capture, rewrite and the cookie jar. Recast consumes only `SendEngine::single_exchange`.

**Inspector precedents**
- Transmuter has smart decode and chains. `graph::node_for_selection` resolves an editor selection to a param, cookie or value. Proxy draws a `derived · …` line from `graph().enrich(id)`.
- Transform selection (Cauldron N4) is not built. There is no way to transform a selection in place.

**Modes**
- Insertion mode is the one modal state: `Context::Insertion`, toggled by `insertion.toggle` (`f9`, `alt+g`), wired in `AppState::chain()`.

**Scanner** (`crates/hexe-tui/src/tools/scanner/`, `crates/hexe-tui/src/engine/scanner.rs`)
- Keys: `scanner.open` (`enter`), `scanner.cancel` (`delete`), `scanner.clear_finished` (`x`).
- A task row keeps only `id`, `name`, `severity`, `context`, `state`. It does not keep what it ran.
- `ScanRequest { target, template, point, check }` starts a scan. Run options (`calibrate`, `control_samples`, `max_requests`, `shared_cookies`) live in the check's own `[check.run]`. There is no per-run override.

**Onboarding** (`docs/ux/onboarding.md`, `crates/hexe-tui/src/onboarding.rs`, `ui/onboarding.rs`)
- The first-run walkthrough (J3) is four steps about authorized use, the CA and the proxy. It shows while `[startup] walkthrough_seen` is false and reopens through `app.walkthrough`. It uses `Overlay::Walkthrough`. It is setup help, not a tour of the UI.

## Decisions

Decided:
- `Ctrl+Shift+G` is remapped to the navigation menu. Findings becomes a letter inside it.
- A terminal cannot blur. The tour dims.

Open. These defaults apply unless I say otherwise in this session:
1. **Second binding.** The navigation menu is also on `ctrl+g`, so it works without kitty.
2. **The other go-to chords.** The remaining eight keep working until U7 flips the default shell. Then they are unbound by default and stay as actions in the palette and in the menu. That frees eight chords.
3. **Mode key.** The mode menu is on `f8`. `f9` keeps going straight to insertion mode.
4. **Space menu.** It stays as the full map and draws its rows the same way, with the letter highlighted inside the name.
5. **Engine work.** Q3, Q5 and Q7 need engine changes. For each, write a short design note in Q0 and show it to me before coding it.

## The design

### 1. Quick menus

- A quick menu is an overlay: `surface` ground, `border_focus` frame, its title in the top edge. It opens on a chord and gives one more key.
- Each row is a name with **one highlighted letter**. Pressing that letter runs the row at once. A click runs it too. `Tab` and the arrows move the selection and `Enter` runs it. `Esc` closes.
- The letter is drawn in `accent` with underline, so it still shows without colour. Letters are unique within a menu and live in the keymap (a context per menu), so they can be rebound and appear in help.
- It opens in every context, including while typing in an editor. That is what the bare `space` of the Space menu cannot do.
- The screen underneath dims, as under any modal overlay.
- Every row is an `Action`. The command palette stays the place to search everything.

**The navigation menu** (title ` Go to `, `ctrl+shift+g`, `ctrl+g`; mock 1). Letters:

| Row | Letter | Row | Letter |
|---|---|---|---|
| Traffic | `t` | Recast, new item | `r` |
| Held | `h` | Transmuter | `u` |
| Map | `m` | Comparer | `c` |
| Findings | `f` | Settings | `e` |
| Signals | `s` | Extensions | `x` |
| Jobs | `j` | bench items | `1` to `9` |
| Apprentice | `a` | | |

Lenses show their live counts. Under the classic shell the same menu lists the tools.

**The mode menu** (title ` Mode `, `f8`; mock 2). Rows: Insertion points `i` (also `f9`), Mark rows `m`, Resize panes `r`, Intercept `t` (also `ctrl+t`, shown with its current state). Each row has a few words saying what the mode does. `Esc` leaves any mode. A mode names itself in the status line while it is active.
- **Mark rows** is new: a list mode where `space` marks rows and an action then applies to all marked rows. Recast grouping uses it.
- **Resize panes** is the transient mode the audit proposed: arrows move the focused split, `Esc` leaves.

### 2. Recast action bar

- One row under the context line: `[ Cast ]`, `[ Cast group ]`, the group chip, then right-aligned `[ Group… ]`, `[ Inspector ]`, `[ + New ]` (mock 3).
- `[ Cast ]` is the default button. `[ Inspector ]` is drawn bold and underlined while the Inspector is open.
- Each button is the same `Action` as its key, records a hit region and lights up on hover.
- When the row is short, buttons give way from the right. `[ Cast ]` never drops.
- The target stays in the context line (`#14 GET /search to http://127.0.0.1:9000`).

### 3. Recast groups

- A group is the spec's bound group: an ordered set of Recast items plus a send mode.
- Send modes, in these words: `one request` · `sequence, one connection` · `sequence, separate connections` · `at once, single packet`.
- The group chip in the action bar reads `group login flow · 3 of 3 · sequence, one connection ▾`. Clicking it changes the mode.
- `[ Group… ]` opens a small dialog: add this item to a group, make a new group, remove it, reorder the members, rename the group. Mark rows in the bench does the same for several items.
- The bench shows a group as a heading with its members indented in order (mock 3).
- `[ Cast group ]` sends the whole group with its mode after the usual scope check. Each member records its own attempt. Values pass between members with the existing `{{var}}` capture and rewrite.
- A group cast is explicit. Nothing is sent because an item was added to a group.

### 4. The Inspector

- A pane of the Recast view and of any opened exchange. It opens under the response. From 200 cells it is a third column. `[ Inspector ]` and one key toggle it.
- Views on its rule: `selection`, `request`, `response`.
- **`selection`** (shown when something is selected):
  - the length, the position, and what the bytes are in the insertion taxonomy (`param.value q`);
  - the bytes as sent;
  - one line per layer HEXE can decode, through Transmuter's smart decode, ending in `nothing left to decode`;
  - `[ Edit decoded ]`, `[ Transmute… ]`, `[ Copy decoded ]`.
- **Edit decoded** opens the decoded value in a field. Applying it encodes the value back through the same layers and replaces the selected bytes. It exists only in an editable buffer. In a read-only one the button reads `Send to Recast to edit`.
- **Transmute…** opens a chain picker for the selection with a preview, and replaces the bytes on apply.
- Below that, and in the `request` view: query params, body params, cookies, header names, and the number of insertion points. Selecting a row selects its span in the editor.
- **`response`**: status, type, size, time, Set-Cookie, title.
- Raw bytes stay authoritative. The Inspector reads spans and writes only through the editor's own edit path.
- Decoding a large selection is bounded and runs off the UI thread.

### 5. Scan tasks

- A task keeps what it ran: the base request (by history id), the point, the check, the recipe if any, and the run options.
- Actions on a task: Open, **Rerun**, **Rerun with changes…**, Cancel (running), Clear finished, Open its requests in Traffic, Pivot.
- **Rerun** starts the same scan again after the usual scope check.
- **Rerun with changes…** opens a form filled from the task (mock 4): Check, Point, Recipe, Max requests, Calibrate with its control samples, Shared cookies, Target with its scope state. Changed fields are marked. Buttons: `[ Run ]`, `[ Run as it was ]`, `[ Cancel ]`.
- The first run stays in the list. The rerun is a new task that names the task it came from.
- Per-run options override the check's `[check.run]` for that run only. The check file is not edited.

### 6. The tour

- **First use.** After the existing walkthrough, HEXE asks once: `Take the tour?` with `[ Start ]`, `[ Not now ]`, `[ Never ]`.
- **Where it runs.** In an example project that ships with HEXE, against a small demo site that HEXE serves on loopback. Casting and scanning work, and nothing leaves the machine. The status line says so during the tour. The example project is opened as a temporary project and the user's own data is untouched.
- **A step** (mock 5) has an anchor, a few words, and the action that completes it.
  - Everything dims except the anchor.
  - A callout sits right above the anchor (below it when there is no room), with a tail pointing at it. It holds the chapter and the step count, the words, and the live key.
  - The step completes when the user does the thing, by key or by mouse. `[ Back ]` and `[ Skip tour ]` are always there. `Esc` leaves.
- **Anchors come from the hit map.** A step names a hit target or a region that rendering already records, so the tour needs no pixel positions and survives a resize. Completion listens for an `Action`, which every input already becomes.
- **Chapters:** Navigation, Traffic, Recast, Insertion points, Scan, Settings. Leave room for Map and Apprentice.
- **First visit.** Each lens can show a short tour of two to four steps the first time it is opened.
- **Settings.** `[tutorial] enabled` turns everything off or on. `[tutorial] first_visit` controls the per-lens tours. Both are in `config.toml` and in the Settings tab. What has been seen is remembered the way `walkthrough_seen` is. `tour.start` restarts it from the palette and the menus.
- The existing first-run walkthrough stays as it is.

### 7. Tokens

No new colour.

| Element | Token / style |
|---|---|
| quick menu, form, callout | `surface` ground, `border_focus` frame, title in bold accent, as every overlay |
| the letter that runs a row | `accent`, bold, underlined |
| row names, counts | `text`; a zero count in `text_disabled`; descriptions in `text_muted` |
| default button | `button(false, true)`; other buttons plain; an open toggle is bold and underlined |
| group chip | label `text_muted`, values `text`, `▾` in `text_muted` |
| editor selection | `selection`, as today |
| Inspector | labels `text_muted`; names in the `name` role, values in `string`; notes `text_muted` |
| scan form | field labels `text_muted`, values `text`, the selected field as a selected row |
| tour dimming | as under a modal overlay: foreground to `border` or `text_disabled`, no bold |
| tour callout tail | `▼` or `▲` in `border_focus`, set into the callout's edge |

## Mocks

Exact cell grids, one glyph per cell. The grids cannot show the highlighted letters; the tables above name them.

### Mock 1: the navigation menu, 80×24

```
 Traffic  all · 127.0.0.1:9000   / filter…   2xx 3xx 4xx 5xx  static scope   20
    # Method Path                                  Status  Size      Type  Time
    1 GET    /                                        200   481 ▌    html  2 ms
    2 GET    /static/app.js                           200  3784 ████ js    1 ms
    3 GET    /┏ Go to ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┓██ css   0 ms
    4 POST   /┃  Lenses                  Tools and pages         ┃   -     0 ms
    5 GET    /┃▸ Traffic          23     Recast, new item        ┃   html  0 ms
    6 GET    /┃  Held              0     Transmuter              ┃█  html  0 ms
    7 GET    /┃  Map               1     Comparer                ┃   json  0 ms
    8 GET    /┃  Findings          0     Settings                ┃   json  0 ms
    9 GET    /┃  Signals           0     Extensions              ┃   json  0 ms
   10 GET    /┃  Jobs              0                             ┃▍  json  0 ms
▸  11 POST   /┃  Apprentice        2     Bench                   ┃   json  0 ms
   12 GET    /┃                          1 /api/v1/cart          ┃   text  0 ms
   13 GET    /┃                                                  ┃   html  0 ms
   14 GET    /┗━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┛█  html  0 ms
   15 PUT    /api/v1/users/42                         200   266 ▎    json  0 ms
   16 DELETE /api/v1/users/42                         200   266 ▎    json  0 ms
   17 GET    /favicon.ico                             404   182 ▎    html  0 ms
   18 GET    /api/v1/orders                           200  2299 ██▍  json  0 ms
   19 GET    /account                                 200   441 ▌    html  0 ms
   20 GET    /search?q=shoes&sort=name&page=2         200  2844 ███  html  0 ms

 Go to │ Intercept off                         letter go · Enter go · Esc close
```

### Mock 2: the mode menu, 80×24

```
 Traffic  #11 POST /api/v1/cart to http://127.0.0.1:9000  1 201  2 400   3 201
━ ▸ Request · 276 B ━━ brief  raw  hex ━│─ Response · 194 B ─────  raw  render ─
 1  POST /api/v1/cart HTTP/1.1          │ 1  HTTP/1.1 201 Created
 2  Host: 127.0.0.1:9000                │ 2  Server: BaseHTTP/0.6 Python/3.13.18
 3  User-Agent: Mozilla/5.0 (X11; Linux │ 3  Date: Wed, 18 Nov 2026 13:52:07 GMT
    x86_64) Firefox/131.0               │ 4  Content-Type: application/json
 4  Accept:┏ Mode ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┓
 5  Proxy-C┃                                                        ┃
 6  Cookie:┃▸ Insertion points   show where a payload can go     F9 ┃
 7  Content┃  Mark rows          pick several, act on all           ┃}
 8▎ Content┃  Resize panes       arrows move the split              ┃
 9         ┃  Intercept          hold requests · now off         ^T ┃
10▎ {"sku":┃                                                        ┃
    ELCOME1┃  Esc leaves any mode                                   ┃
           ┗━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┛
                                        │
                                        │
                                        │
                                        │
                                        │
                                        │
                                        │
                                        │
 Mode │ Intercept off                                  letter enter · Esc close
```

### Mock 3: Recast with the action bar, a group and the Inspector, 160×45

`%3Cscript%3E` on line 1 of the request is selected. `[ Inspector ]` is on. The group, the attempts and the Inspector's contents are illustrative; the request is from the captured session.

```
 ◆ temporary     │ #14 GET /search to http://127.0.0.1:9000                                                                             attempts 1 200   2 200
                 │ [ Cast ]  [ Cast group ]   group login flow · 3 of 3 · sequence, one connection ▾                       [ Group… ]  [ Inspector ]  [ + New ]
  Traffic     25 │━ ▸ Request · 143 B ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━ brief  raw  hex ━│─ Response · 2852 B · 0 ms ────────────────────────────  raw  render ─
  Held         0 │ 1  GET /search?q=%3Cscript%3E&sort=price HTTP/1.1                     │ 1  HTTP/1.1 200 OK
  Map          1 │ 2  Host: 127.0.0.1:9000                                               │ 2  Server: BaseHTTP/0.6 Python/3.13.18
  Findings     0 │ 3  User-Agent: Mozilla/5.0 (X11; Linux x86_64) Firefox/131.0          │ 3  Date: Wed, 18 Nov 2026 13:46:10 GMT
  Signals      0 │ 4  Accept: */*                                                        │ 4  Content-Type: text/html; charset=utf-8
  Jobs         0 │ 5  Proxy-Connection: Keep-Alive                                       │ 5  Content-Length: 2618
                 │ 6  Cookie: sid=c0ffee1234                                             │ 6  Server: shopd/2.4
                 │                                                                       │ 7
  Bench          │                                                                       │ 8  <!doctype html><html><head><title>Results for price</title></head>
  ▼ login flow   │                                                                       │    <body><h1>Results for price</h1><form action=/login method=post><i
    /login       │                                                                       │    nput name=user><input name=pass type=password><input type=hidden n
    /account     │                                                                       │    ame=csrf value=9f2c1e7a></form><a href='/search?q=hexe'>search</a>
▸   /search    2 │                                                                       │    </body></html>
  /api/v1/cart 3 │                                                                       │
                 │                                                                       │
                 │                                                                       │
                 │                                                                       │
                 │                                                                       │
                 │                                                                       │
                 │                                                                       │
                 │                                                                       │
                 │                                                                       │
                 │                                                                       │
                 │                                                                       │─ Inspector ───────────────────────────  selection  request response ─
                 │                                                                       │  Selection  12 B · line 1, col 15 · param.value q
                 │                                                                       │  as sent    %3Cscript%3E
                 │                                                                       │  url-decode <script>   8 B · nothing left to decode
                 │                                                                       │
                 │                                                                       │  [ Edit decoded ]  [ Transmute… ]  [ Copy decoded ]
                 │                                                                       │
                 │                                                                       │  Query 2    q = <script>    sort = price
                 │                                                                       │  Cookies 1  sid = c0ffee1234
                 │                                                                       │  Headers 5  Host · User-Agent · Accept · Proxy-Connection · Cookie
                 │                                                                       │  Points 4   F9 reveals them
                 │                                                                       │
                 │                                                                       │  Edit decoded changes the request: HEXE encodes it back the same way.
                 │                                                                       │
                 │                                                                       │
  Proxy          │                                                                       │
  ● 127.0.0.1    │                                                                       │
    :8080        │                                                                       │
  Intercept off  │                                                                       │
 Recast › login flow · 3 of 3                                                              ^Space cast · ^G go to · F8 mode · F9 points · Esc back · Space menu
```

### Mock 4: rerun with changes, 80×24

The task list underneath is dimmed. The Check field is selected. Task data is illustrative.

```
 Bench  scans · 3 tasks                                               1 running
    Check              Point                   Requests   Issues   State
▸   reflected-probe    param.value q           14/60      1 MED    done
    time-blind-probe   body.json.value qty     22/40      0        done
    host-injection     header:Host             9/30       0        running

         ┏ Rerun scan ━━━━━━━━━━━━━━ was 14 of 60 requests · 1 issue ━┓
         ┃                                                            ┃
         ┃▸ Check            reflected-probe ▾                        ┃
         ┃  Point            param.value q = <script> ▾               ┃
         ┃  Recipe           none ▾                                   ┃
         ┃  Max requests     60                                       ┃
         ┃  Calibrate        on  2 control samples                    ┃
         ┃  Shared cookies   on                                       ┃
         ┃  Target           http://127.0.0.1:9000  in scope          ┃
         ┃                                                            ┃
         ┃  Changed fields are marked. The first run stays listed.    ┃
         ┃                                                            ┃
         ┃  [ Run ]  [ Run as it was ]  [ Cancel ]                    ┃
         ┃                                                            ┃
         ┗━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┛


 Rerun scan │ Intercept off             Tab next field · Enter run · Esc cancel
```

### Mock 5: a tour step, 80×24

Every row is dimmed except request #11. The callout's tail `▼` sits in its bottom edge.

```
 Traffic  all · 127.0.0.1:9000   / filter…   2xx 3xx 4xx 5xx  static scope   20
    # Method Path                                  Status  Size      Type  Time
    1 GET    /                                        200   481 ▌    html  2 ms
    2 GET    /static/app.js                           200  3784 ████ js    1 ms
    3 GET    /static/site.css                         200  3770 ████ css   0 ms
    4 POST   /login                                   302   217 ▎    -     0 ms
    5 G┏ Tour · Traffic ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━ 2 of 6 ━┓  0 ms
    6 G┃ Every request HEXE sees lands in this list, whichever tool sent┃  0 ms
    7 G┃ it. Open the highlighted one.                                  ┃  0 ms
    8 G┃                                                                ┃  0 ms
    9 G┃ Enter opens it · or click the row      [ Back ]  [ Skip tour ] ┃  0 ms
   10 G┗━━━▼━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┛  0 ms
▸  11 POST   /api/v1/cart                             201   193 ▎    json  0 ms
   12 GET    /api/v1/export?fmt=csv&from=2026-01-01   500   264 ▎    text  0 ms
   13 GET    /admin                                   401   216 ▎    html  0 ms
   14 GET    /search?q=%3Cscript%3E&sort=price        200  2852 ███  html  0 ms
   15 PUT    /api/v1/users/42                         200   266 ▎    json  0 ms
   16 DELETE /api/v1/users/42                         200   266 ▎    json  0 ms
   17 GET    /favicon.ico                             404   182 ▎    html  0 ms
   18 GET    /api/v1/orders                           200  2299 ██▍  json  0 ms
   19 GET    /account                                 200   441 ▌    html  0 ms
   20 GET    /search?q=shoes&sort=name&page=2         200  2844 ███  html  0 ms

 Tour │ example project · nothing leaves this machine    Enter open · Esc leave
```

## Phase Q

Add this phase to `PROJECT_CHECKLIST.md` and work it item by item with the definition of done in `CLAUDE.md`.

- **Q0 Spec and notes.** The ux-engineer updates `docs/ux/shell.md` (quick menus, modes), `docs/ux/recast.md` (action bar, groups, Inspector), `docs/ux/keybindings.md` (the remap and what it frees) and the scanner section, and writes `docs/ux/tour.md`. Write the three design notes of Open 5. Append the decisions to `CLAUDE.md`. No code.
- **Q1 Quick menus.** The overlay component, the navigation menu, the mode menu, the Space menu drawn the same way, and the keymap change: `findings.show` gives up `ctrl+shift+g`.
- **Q2 Recast action bar.** Without groups first: `[ Cast ]`, `[ Inspector ]`, `[ + New ]`.
- **Q3 Recast groups.** The group model, the dialog, the bench, persistence in the Recast project file, and Recast consuming the send plan for a group. Engine work: design note first.
- **Q4 The Inspector.** Its three views, Edit decoded, Transmute…, Copy decoded. Build the selection transform so that Cauldron N4 can reuse it.
- **Q5 Scan tasks.** The task keeps what it ran, Rerun, Rerun with changes, per-run options. Engine work: design note first.
- **Q6 Tour engine.** Steps, anchors from the hit map, dimming, the callout, completion on an `Action`, Back, Skip, Esc. Mark rows and Resize panes as modes belong to Q1; do not build them here.
- **Q7 Example project and demo site.** The bundled project, the loopback demo site, the six chapters. Engine work: design note first.
- **Q8 First run and first visit.** The first-use question, the per-lens tours, `[tutorial]` in config and Settings, `tour.start`.

Order: Q0, Q1, Q2, Q4, Q5, then Q3, then Q6 to Q8. Q1 works in both shells. Q2 to Q4 need frameless panes and the context line (U1, U2). Q6 to Q8 are best done after U7, since the tour teaches the new shell.

Acceptance, checked in the real app by keyboard and by mouse:
1. `ctrl+shift+g` opens the navigation menu from a list and from inside a request editor. `f` goes to Findings. On a terminal without kitty, `ctrl+g` does the same.
2. Every letter in a quick menu can be rebound in `keymap.toml`, and help shows the new letter.
3. With `color = "none"` the letter of each row is still told apart.
4. `f8` then `i` enters insertion mode, and `f9` still does it directly.
5. In Recast, clicking `[ Cast ]` sends the request exactly as `ctrl+space` does.
6. A group of three requests cast as `sequence, one connection` records three attempts in order, and a value captured from the first reaches the second.
7. Selecting `%3Cscript%3E` shows `<script>` in the Inspector. Edit decoded to `<b>` and apply: the request holds `%3Cb%3E`, and no other byte changed.
8. A finished scan can be rerun as it was, and rerun with another max-requests value. The check file is unchanged and both tasks are in the list.
9. A fresh config asks about the tour once. The tour runs with the network unplugged. Each step completes by key and by mouse. `Esc` always leaves.
10. With `[tutorial] enabled = false` nothing of the tour appears.

## Rules of engagement

- `CLAUDE.md` governs, as in the earlier briefs.
- Send-to-tool never auto-sends. A group cast and a rerun are explicit, pass the scope check and confirm where a single cast or scan would.
- Raw bytes stay authoritative. The Inspector and the tour never change a byte on their own.
- The tour must never trap the user or break the terminal. A panic inside it is contained like a plugin hook.
- The demo site binds to loopback only and stops with the tour.
- If something here conflicts with what you find in the code, or an open point blocks you, ask me. Do not guess.

## Start

1. Reread both earlier briefs, then `docs/ux/onboarding.md`, `docs/ux/recast.md`, `docs/ux/keybindings.md`, `docs/hexe-spec.md` §5, §6 and §8, and the code named above.
2. Add Phase Q to the checklist and show me the item list.
3. Do Q0 and show me the spec changes and the three design notes. Then Q1.
