# HEXE tutorial: build brief

This builds on the three briefs I gave you earlier (lens shell, Apprentice rework, lens shell additions). It settles the tutorial, and it replaces §6 "The tour" of the additions brief wherever the two differ. It also adds one process rule for every feature built from now on (§13) and one rule about names (§14).

Keys below are the defaults. Every key in the tutorial's text comes from the live keymap, so a rebinding shows up in the tutorial too.

## Decisions

Decided:
1. **A mission with planted flaws.** The tutorial is a job to do, not a feature list: three things are wrong with a demo shop, and the user finds them.
2. **Everything runs locally.** The demo shop is a small web server that HEXE runs on a local port. It stays there for the user to play with after the tutorial.
3. **The first start offers three choices:** Full tutorial · Live tips only · No tutorial.
4. **Every live tip has `Don't show again`.**
5. **The practice list is part of the first version.**
6. **No association with other proxy software in the product** (§14).
7. **Every new feature gets a tutorial checklist** from the designer agent (§13).

Open. These defaults apply unless I say otherwise in this session:
1. **Settings chapter.** What the user changes there during the tutorial is previewed and put back when the chapter ends. Nothing a tutorial does is written to the user's settings.
2. **How often a tip returns.** A tip shows when its moment comes, at most three times in total, and never again once `Don't show again` is chosen.
3. **The key for `Don't show again`.** `f3`, which is free. Choose per `docs/ux/keybindings.md` and tell me.
4. **Order at first start.** The statement about authorized use comes first, as today. Then the tutorial question. The certificate and proxy steps of today's walkthrough follow as today, and the tutorial's last card offers them again.

## 1. What a new user can do after ten minutes

1. Get around: the top line, the bottom line, the navigation menu, the Space menu, help.
2. Read traffic: filter the list, peek, open a request, go back.
3. Change a request and send it, and compare the answers.
4. See where a payload can go, run a check there, and read the evidence.
5. Write a finding down.
6. Find a setting and know every key can be changed.
7. Trust the safety model: nothing is sent until they say so, and HEXE checks scope first.

Left out on purpose: Ritual, the Map, Signals, Jobs, Held, the Apprentice, Transmuter, Scry, projects, the certificate. Each gets a short tour the first time it is opened (§7).

## 2. The mission and the demo shop

**The mission:** "You are testing the Acme demo shop. Three things are wrong with it. Find them."

**The demo shop**
- A small web server inside HEXE, bound to a local port on loopback only. It starts with the example project and stops with it.
- Its address is on screen while it runs (the rail, or the bottom line).
- The example project already holds about 20 recorded requests of someone browsing the shop, so the list is not empty.
- It stays available after the tutorial. `Open example project` in the navigation menu and the palette starts it again, and the user can browse it with their own browser through HEXE's proxy to make real traffic.
- The example project is temporary. The user's own projects and settings are untouched.
- The planted flaws are deliberate behaviours of this local server. They are safe and need no network.

**The flaws**

| Lead | Where | Found in | With |
|---|---|---|---|
| An error page prints its stack trace | `GET /api/v1/export` answers 500 | Traffic | filter, peek |
| The cart takes negative amounts | `POST /api/v1/cart` with `"qty":-3` | Recast | edit, cast, compare |
| The search page echoes input | `GET /search?q=` | Insertion points, Scan | `F9`, the reflected-input check |
| An account that should not be readable | `GET /api/v1/users/…` | Practice (§9) | unguided |

The callout's corner counts `leads found 1 of 3`. That is the only score.

## 3. The first start

One question, three answers (storyboard A):

| Choice | What happens | Stored as |
|---|---|---|
| **Full tutorial** (10 min) | the tutorial starts in the example project; live tips stay on afterwards | `[tutorial] mode = "full"` |
| **Live tips only** | no tutorial; tips and first-visit tours appear when useful | `"tips"` |
| **No tutorial** | no tutorial, no tips, no first-visit tours; the question never returns | `"off"` |

- `Esc` decides later: the question returns at the next start.
- The choice can be changed in Settings and in `config.toml`. `tutorial.start` in the palette and the menus starts the tutorial at any time, whatever the mode.
- The tutorial needs no browser and no certificate.

## 4. How a step guides

### Kinds of step

| Kind | What the user does | It completes when |
|---|---|---|
| **Look** | reads one or two lines about the lit area | they press `Enter`, or click `[ Next ]` |
| **Press** | presses one key, or clicks the lit thing | that `Action` fires |
| **Do** | does a small task with two or three parts | a named check on the app's state holds (storyboard B) |

A chapter is mostly Press and Do. No more than two Look steps in a row.

### What is on screen

- **The anchor is lit and everything else is dimmed.** A terminal cannot blur. Without colour the anchor is bold between `▶` and `◀`, and the rest is plain.
- **The callout sits right above the anchor**, or below when there is no room, with a tail pointing at it. It never covers the anchor.
- The callout holds: chapter and step count, at most two lines of words, the live key and the mouse way, and `[ Show me ]`, `[ Back ]`, `[ Skip ]`.
- A step can light **two things**: the target, and the place in the bottom line where its key is shown. That teaches where to look for keys later.
- The bottom line reads `example project · nothing leaves this machine` for the whole tutorial.
- Under 16 rows the callout becomes a three-row strip above the bottom line.

### What the user may do

- The step's own action, moving and scrolling, help, and `Esc` always work.
- Any other action is not run. The callout adds one line: `Not yet · Enter opens the request`. No error, no beep, no toast.
- Every step can be done by key and by mouse. The callout names both.

### When someone is stuck

1. After about ten seconds without the right action, the callout adds the plainest form of the instruction.
2. `[ Show me ]` does the step and says what it did. The step counts as done.
3. If the user has wandered off, the callout offers `[ Take me back ]`, which restores the state the step starts from.
4. Three keys in a row that do nothing light the `?` hint in the bottom line. Keep this outside the tutorial as well, as a live tip.

### Leaving and coming back

- `Esc` leaves at once with `Tutorial paused`, naming the live key of `tutorial.start`. Nothing is asked.
- The tutorial remembers the chapter. Coming back opens the tutorial map (storyboard C) with `[ Continue ]`, `[ Start over ]` and each chapter open for a replay.
- Another overlay pauses it. It resumes when the overlay closes.
- A resize keeps the step. The anchor comes from the hit map, so it moves with the layout.

### Rules for the words

- Two lines at most, about 60 characters each.
- One new idea per step. The verb comes first.
- Say why once per chapter, in its first step. After that, only how.
- A name is used after it has been shown, never before.
- The last step of a chapter is one line naming the keys just learned.

## 5. The script

Timings are targets. `→` reads "completes when".

### Chapter 1 · Look around (1 min)

| # | Kind | Lit | Words | → |
|---|---|---|---|---|
| 1 | Look | the whole list | Someone browsed the Acme demo shop for you. These are the 20 requests HEXE saw. | Next |
| 2 | Look | the top line | The top line says where you are and what the list shows. | Next |
| 3 | Look | the bottom line | The bottom line shows the keys that work right now. When in doubt, look here. | Next |
| 4 | Press | the list | Move with the arrows or the wheel. A click selects. | the selection moves |
| 5 | Press | `?` in the bottom line | `?` lists every key for this place. | help opens |
| 6 | Press | the help | `Esc` closes it. `Esc` always goes back one step. | help closes |

Learned: arrows, `?`, `Esc`.

### Chapter 2 · Traffic (2 min) · lead 1

| # | Kind | Lit | Words | → |
|---|---|---|---|---|
| 1 | Do | the filter prompt and the `5xx` chip | One request failed. Find it: press `/` and type `export`, or click `5xx`. | only the failed request is listed |
| 2 | Press | that row | `p` peeks at it without leaving the list. | the peek opens |
| 3 | Look | the response in the peek | 500, and the server printed its stack trace. That is your first lead. | Next · leads 1 of 3 |
| 4 | Look | the `+N` line | This is the brief view. Headers that rarely matter fold into this line. | Next |
| 5 | Press | the row | `Enter` opens it: request on the left, response on the right. | the exchange opens |
| 6 | Press | the view switch | `brief` folds, `raw` shows every byte. Switch to `raw`. | raw is showing |
| 7 | Do | the `clear` chip | `Esc` goes back. Then clear the filter. | the list shows all 20 |

Learned: `/`, `p`, `Enter`, `Esc`, brief and raw.

### Chapter 3 · Getting around (1 min)

| # | Kind | Lit | Words | → |
|---|---|---|---|---|
| 1 | Press | the bottom-line hint | `Ctrl+Shift+G` goes anywhere. | the navigation menu opens |
| 2 | Press | `Map` in the menu | Each name has one bright letter. Press `m`. | the Map opens |
| 3 | Look | the tree | The Map is everything HEXE knows about the target. It has its own short tour. | Next |
| 4 | Do | the bottom-line hint | Go back to Traffic the same way. | Traffic is showing |
| 5 | Press | a request row | `Space` lists what you can do with the selected request. | the Space menu opens, then closes |
| 6 | Press | the bottom-line hint | The palette finds any action by name. | the palette opens, then closes |

Learned: the navigation menu, `Space`, the palette.

### Chapter 4 · Recast (3 min) · lead 2

| # | Kind | Lit | Words | → |
|---|---|---|---|---|
| 1 | Do | `POST /api/v1/cart` | The cart takes an amount. Select this request. | it is selected |
| 2 | Press | the row | `Ctrl+R` makes it yours to change. Nothing is sent yet. | Recast opens |
| 3 | Press | `[ Cast ]` | Cast it once as it is, to see a normal answer. | attempt 1 has an answer |
| 4 | Do | the body line | Ask for a negative amount: change `3` to `-3`. Then cast. | the body holds `-3` and a second answer arrived (storyboard B) |
| 5 | Look | the response body | The shop accepted -3 items. Second lead. | Next · leads 2 of 3 |
| 6 | Press | the attempts | Every cast is kept. Step back to the first one to compare. | attempt 1 is showing |
| 7 | Look | the change marks | These marks show what you changed from the captured request. | Next |
| 8 | Do | the bottom-line hint | Write it down: this makes a finding from what is on screen. | a finding is saved |

Learned: `Ctrl+R`, `Ctrl+Space`, the attempts, making a finding.

### Chapter 5 · Insertion points (1 min)

| # | Kind | Lit | Words | → |
|---|---|---|---|---|
| 1 | Do | `GET /search?q=hexe…` | The search page shows your words back to you. Go to Traffic and open this request. | it is open |
| 2 | Press | the request | `F9` shows every place a payload could go. | the points are showing |
| 3 | Press | the line under the request | `Tab` moves between them. This line names the one you are on. | the point changes |
| 4 | Do | the value of `q` | Move to the value of `q`. | the point is `param.value q` |
| 5 | Press | that point | `Enter` lists what HEXE can try here. | the check menu opens |

Learned: `F9`, `Tab`, and how HEXE names a point.

### Chapter 6 · Scan (2 min) · lead 3

| # | Kind | Lit | Words | → |
|---|---|---|---|---|
| 1 | Press | the reflected-input row | Run the reflected input check. HEXE checks scope before it sends. | the scan starts |
| 2 | Look | the scan on the bench | It runs here while you keep working. | Next, or the scan ends |
| 3 | Press | the task | One issue. Open it. | the issue is open |
| 4 | Look | the highlight in the response | The highlight is the evidence: HEXE's marker came back unescaped. Third lead. | Next · leads 3 of 3 |
| 5 | Do | the bottom-line hint | Write this one down too, then go to Findings. Both are there with their evidence. | Findings shows two findings |
| 6 | Look | the task's actions | A scan can run again from its task, with other settings if you like. | Next |

Learned: running a check, the bench, reading evidence.

### Chapter 7 · Settings (1 min)

| # | Kind | Lit | Words | → |
|---|---|---|---|---|
| 1 | Do | the bottom-line hint | Open Settings from the navigation menu. | Settings is showing |
| 2 | Do | the search field | Find a setting by typing. Type `theme`. | the theme row is selected |
| 3 | Do | the theme row | Change it. The screen follows at once. | the theme changed |
| 4 | Look | the Keymap section | Every key can be changed here. Help and the bottom line follow. | Next |
| 5 | Look | the Tutorial section | Tips and the tutorial can be changed here at any time. | Next |

The theme goes back when the chapter ends (Open 1).

### The last card (storyboard D)

- One line naming what was found.
- The keys that were learned, as a small table.
- The flaw that is left: `Left for you: an account you should not be able to read.`
- The browser offer on a row of its own: `[ Open HEXE's browser ]` first,
  `[ Set up my own browser ]` second (playtest B4, user decision
  2026-12-13; `docs/ux/tour.md` §8).
- `[ Keep exploring ]` (the default), `[ Open a project ]`.
- The demo shop keeps running for as long as the example project is open.

## 6. Storyboard

Exact cell grids, one glyph per cell.

### A. The first question

```
 Traffic  all · 127.0.0.1:9000   / filter…   2xx 3xx 4xx 5xx  static scope   20
    # Method Path                                  Status  Size      Type  Time
    1 GET    /                                        200   481 ▌    html  2 ms
    2 GET    /static/app.js                           200  3784 ████ js    1 ms
    3 GET    /static/site.css                         200  3770 ████ css   0 ms
    4┏ Welcome to HEXE ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┓0 ms
    5┃ How much help do you want? You can change this in Settings.        ┃0 ms
    6┃                                                                    ┃0 ms
    7┃▸ Full tutorial     10 min   find three flaws in a demo shop        ┃0 ms
    8┃  Live tips only             one line, when it is useful            ┃0 ms
    9┃  No tutorial                no tour and no tips                    ┃0 ms
   10┃                                                                    ┃0 ms
▸  11┃ The demo shop runs on this machine. Nothing leaves it.             ┃0 ms
   12┃                                                                    ┃0 ms
   13┃  [ Start ]                                                         ┃0 ms
   14┃                                                                    ┃0 ms
   15┗━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┛0 ms
   16 DELETE /api/v1/users/42                         200   266 ▎    json  0 ms
   17 GET    /favicon.ico                             404   182 ▎    html  0 ms
   18 GET    /api/v1/orders                           200  2299 ██▍  json  0 ms
   19 GET    /account                                 200   441 ▌    html  0 ms
   20 GET    /search?q=shoes&sort=name&page=2         200  2844 ███  html  0 ms

 Welcome │ first start                          Enter choose · Esc decide later
```

### B. A hands-on step

Only the edited body line is lit. The first part of the task is done (`✓`), the second is open (`○`). The tail `▲` sits in the callout's top edge.

```
 Traffic  #11 POST /api/v1/cart to http://127.0.0.1:9000                 1 201
━ ▸ Request · 276 B ━━ brief  raw  hex ━│─ Response · 194 B ─────  raw  render ─
 1  POST /api/v1/cart HTTP/1.1          │ 1  HTTP/1.1 201 Created
 2  Host: 127.0.0.1:9000                │ 2  Server: BaseHTTP/0.6 Python/3.13.18
 3  User-Agent: Mozilla/5.0 (X11; Linux │ 3  Date: Wed, 18 Nov 2026 13:46:10 GMT
    x86_64) Firefox/131.0               │ 4  Content-Type: application/json
 4  Accept: */*                         │ 5  Content-Length: 24
 5  Proxy-Connection: Keep-Alive        │ 6  Server: shopd/2.4
 6  Cookie: sid=c0ffee1234              │ 7
 7  Content-Type: application/json      │ 8  {"ok": true, "items": 3}
 8▎ Content-Length: 46                  │
 9                                      │
10▎ {"sku":"A-1001","qty":-3,"coupon":"W│
    ELCOME10"}                          │
   ┏ Tutorial · Recast ━━━━▲━━━━━━━━━━━━━━━━━━━━━━━━━━━ 4 of 8 ━┓
   ┃ Ask the shop for a negative amount.                        ┃
   ┃ ✓ change 3 to -3 in the body                               ┃
   ┃ ○ cast it · Ctrl+Space, or click [ Cast ]                  ┃
   ┃                                                            ┃
   ┃ [ Show me ]                             [ Back ]  [ Skip ] ┃
   ┗━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┛
                                        │
                                        │
 Tutorial │ example project · nothing leaves this machine             Esc leave
```

### C. The tutorial map

```
 Traffic  all · 127.0.0.1:9000   / filter…   2xx 3xx 4xx 5xx  static scope   20
    # Method Path                                  Status  Size      Type  Time
    1 GET    /                                        200   481 ▌    html  2 ms
    2 GET    /static/app.js                           200  3784 ████ js    1 ms
    3┏ Tutorial ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━ leads found 1 of 3 ━┓0 ms
    4┃                                                                    ┃0 ms
    5┃✓ 1 Look around        1 min   top line, bottom line, help          ┃0 ms
    6┃✓ 2 Traffic            2 min   filter, peek, open, back             ┃0 ms
    7┃▸ 3 Getting around     1 min   navigation menu, Space, palette      ┃0 ms
    8┃  4 Recast             3 min   change a request and send it         ┃0 ms
    9┃  5 Insertion points   1 min   where a payload can go               ┃0 ms
   10┃  6 Scan               2 min   run a check, read the evidence       ┃0 ms
▸  11┃  7 Settings           1 min   make it yours                        ┃0 ms
   12┃                                                                    ┃0 ms
   13┃                                                                    ┃0 ms
   14┃  [ Continue ]  [ Start over ]  [ Close ]                           ┃0 ms
   15┃                                                                    ┃0 ms
   16┗━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┛0 ms
   17 GET    /favicon.ico                             404   182 ▎    html  0 ms
   18 GET    /api/v1/orders                           200  2299 ██▍  json  0 ms
   19 GET    /account                                 200   441 ▌    html  0 ms
   20 GET    /search?q=shoes&sort=name&page=2         200  2844 ███  html  0 ms

 Tutorial │ example project                          Enter continue · Esc close
```

### D. The last card

```
 Traffic  all · 127.0.0.1:9000   / filter…   2xx 3xx 4xx 5xx  static scope   20
    # Method Path                                  Status  Size      Type  Time
    1 GET    /                                        200   481 ▌    html  2 ms
    2 GET    /static/app.js                           200  3784 ████ js    1 ms
    3┏ Tutorial complete ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━ 3 of 3 leads ━┓0 ms
    4┃ An error page, a cart that takes negative amounts, and a search    ┃0 ms
    5┃ that echoes input. Two are written down as findings.               ┃0 ms
    6┃                                                                    ┃0 ms
    7┃  ^G     go anywhere               /       filter the list          ┃0 ms
    8┃  Space  every verb                p       peek                     ┃0 ms
    9┃  ?      keys for this place       Enter   open, and Esc goes back  ┃0 ms
   10┃  ^R     recast a request          ^Space  cast                     ┃0 ms
▸  11┃  F9     insertion points          F8      modes                    ┃0 ms
   12┃                                                                    ┃0 ms
   13┃ Left for you: an account you should not be able to read.           ┃0 ms
   14┃                                                                    ┃0 ms
   15┃  [ Open HEXE's browser ]  [ Set up my own browser ]                ┃0 ms
   16┃                                                                    ┃0 ms
   17┃  [ Keep exploring ]  [ Open a project ]                            ┃0 ms
   18┃                                                                    ┃0 ms
   19┗━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┛0 ms
   18 GET    /api/v1/orders                           200  2299 ██▍  json  0 ms
   19 GET    /account                                 200   441 ▌    html  0 ms
   20 GET    /search?q=shoes&sort=name&page=2         200  2844 ███  html  0 ms

 Tutorial │ example project                    Enter keep exploring · Esc close
```

### E. A live tip

The tip does not dim the screen and does not take the keys. `c0ffee1234` on line 6 is the selection that triggered it.

```
 Traffic  #11 POST /api/v1/cart to http://127.0.0.1:9000  1 201  2 400   3 201
━ ▸ Request · 276 B ━━ brief  raw  hex ━│─ Response · 194 B ─────  raw  render ─
 1  POST /api/v1/cart HTTP/1.1          │ 1  HTTP/1.1 201 Created
 2  Host: 127.0.0.1:9000                │ 2  Server: BaseHTTP/0.6 Python/3.13.18
 3  User-Agent: Mozilla/5.0 (X11; Linux │ 3  Date: Wed, 18 Nov 2026 13:52:07 GMT
    x86_64) Firefox/131.0               │ 4  Content-Type: application/json
 4  Accept: */*                         │ 5  Content-Length: 25
 5  Proxy-Connection: Keep-Alive        │ 6  Server: shopd/2.4
 6  Cookie: sid=c0ffee1234              │ 7
 7  Content-Type: application/json      │ 8  {"ok": true, "items": -3}
 8▎ Content-Length: 46                  │
 9                                      │
10▎ {"sku":"A-1001","qty":-3,"coupon":"W│
    ELCOME10"}                          │
                                        │
                                        │
                                        │
                                        │
                                        │
                                        │
─ Tip ──────────────────────────────────────────────────────────────────────────
 Select bytes and Cast Settings decodes them. Press . to pivot on them.
 [ OK ]  [ Don't show again ]          any key carries on · F3 don't show again
 Recast │ Intercept off        ^Space cast · F9 points · ^I ritual · Space menu
```

## 7. First-visit tours

**Changed after the 2026-11-20 playtest (QA-2304):** right after the Full tutorial the tours came as a wall of three-card popups. Now a tour is **one card** (the lens's two or three facts, `[ OK ]`, `Don't show again`), never modal (any key carries on and counts as OK), never shown for a lens a finished chapter taught (`covered_by`), never in the quiet minutes after the tutorial's last card, at most once per lens. A post-tutorial user meets at most five (Held, Signals, Ritual, Transmuter, Apprentice). `docs/ux/tour.md` §11 has the rule as built. The table below is the original plan.

Two to four steps, shown the first time a lens is opened **and has something in it**. An empty lens keeps its ordinary empty-state text and the tour waits. They follow the mode: on with `full` and `tips`, off with `off`. Each has `[ Skip ]` and `Don't show again`.

| Lens or tool | Shown when | Steps |
|---|---|---|
| Held | the first request is held | what holding means · forward and drop · edit before forwarding |
| Map | the first host exists | the tree: host, service, path · the card and `Enter` · `a` puts it in scope · what `unseen` means |
| Findings | the first finding exists | the list · the evidence · export |
| Signals | first visit | what a payload is · copy one · where hits show |
| Jobs | first visit | run a tool on a target · HEXE shows the command first · output stays here |
| Bench | the second item is pinned | what lands here · groups · casting a group |
| Ritual | first visit with a request | mark a position · choose payloads · start · the bars show the odd ones |
| Recast | first visit, if chapter 4 was skipped | chapter 4, steps 2 to 4 |
| Transmuter | first visit | paste or send a value · smart decode · build a chain |
| Apprentice | first start | the tier · what it may and may not do · cards and the inbox |

## 8. Live tips

One line at the moment it is useful (storyboard E).

- A tip is a strip above the bottom line. It does not dim the screen, does not take focus and does not stop any key.
- It has `[ OK ]` and `[ Don't show again ]`. Carrying on with any key counts as OK. `Don't show again` has its own key (Open 3) and a click.
- A tip returns the next time its moment comes, at most three times, and never after `Don't show again` (Open 2).
- Settings lists every tip with a box, so a dismissed tip can be brought back and all of them can be turned off at once.
- One tip at a time. A tip never appears over a dialog or during the tutorial.

| Moment | Tip |
|---|---|
| the first selection in a request | Select bytes and Cast Settings decodes them. Press `.` to pivot on them. |
| a scan finishes while the user is elsewhere | The scan is done. The navigation menu, then the bench. |
| the first request outside scope | HEXE asks before it sends anything out of scope. |
| the window drops under 100 columns | The rail hides when it is narrow. `Ctrl+Shift+G` still goes anywhere. |
| the first long line that wraps | `brief` folds headers. The wrap key toggles wrapping. |
| the first time intercept is switched on | Requests now wait in Held until you forward them. |
| the first pasted `curl` command | Paste a curl command into Recast to get the request. |
| three keys in a row that do nothing | `?` lists the keys for this place. |

## 9. Practice (first version)

The example project keeps a short list of unguided tasks. Each has `[ Hint ]` and ticks itself off when its check holds.

| Task | Hint | Done when |
|---|---|---|
| Find the request that redirects | A redirect answers with 3xx. | a 3xx request is open |
| Read an account you should not | Try other numbers in `/api/v1/users/`. | a response holds another user's record |
| Cast two requests as a group | Mark both on the bench, then group them. | a group cast recorded two attempts |
| Run the scan again with a recipe | Rerun with changes, from the scan's task. | a second task exists with a recipe |
| Decode a value and edit it | Select it and open Cast Settings. | an edit through Cast Settings changed the request |

The list opens from the last card, the navigation menu and the palette.

## 10. Settings and what is remembered

- `[tutorial] mode = "full" | "tips" | "off"`, set by the first question, editable in Settings and in `config.toml`. Validate it, hot-reload it, and document it in `docs/CONFIG.md`.
- Settings › Tutorial shows: the mode, a list of tips with boxes, `Start the tutorial`, `Open example project`, `Reset tutorial progress`.
- Remembered, the way `walkthrough_seen` is today: whether the question was answered, the chapters done, the lenses toured, each tip's count and whether it was dismissed, the practice tasks done.
- `Reset tutorial progress` forgets all of it.

## 11. Things that must not go wrong

- **It never traps.** `Esc` always leaves. A panic inside the tutorial is contained and ends it with a toast.
- **It never sends anywhere but the demo shop.** The example project has the shop as its only scope. The shop binds to loopback only.
- **It never touches the user's data.** The example project is temporary. Settings changed in the tutorial are put back.
- **It holds at every size.** 60×16 uses the strip form. Below that it pauses with the too-small screen.
- **It reads without colour.** The lit area, the done and open marks and the bright letter each have a form without colour.
- **It follows the keymap.** A rebound key shows in the callout. A chord that needs kitty is replaced by the first one the terminal can deliver.
- **It stays true.** If a step's action or anchor no longer exists, the build fails (§12).

## 12. Building and testing

- **Steps, tours, tips and practice tasks are data.** A step names its chapter, kind, anchor, words, the action or the named state check that completes it, and what else is allowed. Checks are a fixed set (`selection is`, `filter shows`, `body contains`, `attempt count is`, `view is`), never free code.
- **The tutorial is a test.** A headless run plays every step with the test driver and fails when an anchor or an action is missing. It cannot drift from the UI without someone noticing.
- **Snapshots** for one step of each kind, the first question, the map, the last card and a tip, at 80×24 and 160×45, in colour, 16 colours and `none`.
- **The demo shop has its own tests:** it binds to loopback only, each planted flaw answers as the script expects, and it stops when the project closes.

## 13. Process rule: a tutorial checklist with every new feature

> **Process note (2026-12-13):** the agents named below were retired; the template now lives in the `hexe-tui-design` skill §14 and the gate in `CLAUDE.md` "Definition of done". The rule itself is unchanged.

From now on, whenever the designer agent (`ux-engineer`) specifies a new interactive feature, the feature's `docs/ux/<feature>.md` ends with this section, filled in. `none` is a valid answer, an empty section is not.

```
## Tutorial checklist
- Main tutorial:  none | chapter N, after step M: <lit> · <words> · <completes when>
- First visit:    none | <lens or tool>: <step> · <step> · <step>
- Live tip:       none | <moment> → <one line>
- Practice:       none | <task> · hint: <hint> · done when: <check>
- Last card/help: none | <key> <what it does>
- Data and test:  the steps are in the tutorial data and the tutorial test passes | not needed
```

Make it part of the process:
1. Add the section above and one line explaining it to `.claude/agents/ux-engineer.md`, under what the agent owns, and as a sixth point of its review checklist: "Is the tutorial checklist filled in, and does the tutorial test pass?"
2. Add it to `.claude/skills/hexe-tui-design/SKILL.md`: one question in §1 (design thinking) and one line in §13 (review checklist).
3. Add it to the definition of done in `CLAUDE.md` and to the per-item gates in `PROJECT_CHECKLIST.md`: an interactive item is not done until its tutorial checklist is filled in and the tutorial test is green.
4. The implementation-engineer builds what the checklist asks for in the same item. The qa-tester plays the new steps by keyboard and by mouse.
5. Fill the checklist in for the features of the earlier briefs as their items come up: the lens shell, the Map, the Apprentice, quick menus, Recast tools, scan reruns.

## 14. Names: no association with other proxy software

- Nothing that ships names other proxy software or its tools: UI text, help, the tutorial, tips, toasts, config comments, `README.md`, the man page, `docs/CONFIG.md`, `docs/KEYBINDINGS.md`, the wiki.
- Checked on main at 1486448: the code, `README.md`, the man page, `docs/CONFIG.md` and `docs/KEYBINDINGS.md` do not mention it. Four wiki pages do: `docs/wiki/Home.md`, `docs/wiki/sub/scanner.md`, `docs/wiki/sub/graph.md`, `docs/wiki/sub/canary.md`. Reword those four so they say what HEXE does without the comparison.
- Internal notes may keep the name: `docs/hexe-spec.md`, `docs/audit/`, `docs/BUILD_PROMPT.md`, and my briefs.
- My earlier briefs describe one feature by comparison with other proxy software. In the product it is **Cast Settings**, with no comparison.
- Add a check to CI that fails when the name appears in a shipped file.

## Start

1. Reread the earlier briefs and `docs/ux/onboarding.md`.
2. Do §13 first: it is small, and it applies to everything after it.
3. Do §14's rewording and the CI check.
4. Write `docs/ux/tour.md` from this brief, with its own tutorial checklist marked `not needed`, and show it to me.
5. Then build in the order of the additions brief: the tutorial engine (Q6), the example project and demo shop (Q7), the first start, tips and practice (Q8).
