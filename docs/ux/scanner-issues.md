# Scanner Issues: one row per flaw, active and passive [SC2]

Spec for the SC2 change to the Scanner Issues list (`docs/design/scanner-checks-plan.md` §3 SC2,
§5, §14 R3). Extends `menu-layout.md` §5 / §5.1 (Scanner results surface, scan tasks); it
replaces nothing there except the Issues pane's row model. Chords: **none chosen**; every key
below is an `{action.id}` placeholder, the suggestions are in `keybindings.md` §3.11.
Under the lens shell the tool is **Jobs › `scans`** (`shell.md` L25); classic keeps the
`Scanner` tab. Everything here applies to both; only widths differ.

## 1. Model the user sees

- **One row per `IssueBook` key** (check × scheme/host/port × method × path template × point
  label [× variant]). A repeat of the same flaw from a rerun, another task or the passive
  runner is another **occurrence** of the row, never another row.
- A row shows: severity, **highest confidence** over its occurrences, the check name, the
  target (`host[:port]` + path template), the point (`param.value q`; passive rows show the
  header/cookie name instead, or `–`), the **source chip** and the **count** `×N`.
- Severity is the highest seen (the book already keeps the higher on a repeat). Order: severity
  desc, confidence desc, last seen desc (stable; a new occurrence re-sorts only when a key
  changes rank, and the selection follows the key, not the index).
- Issue rows are now **kept** (`IssueBook` persists with the scan tasks, R3), so the
  "reloaded task: its rows are in Traffic" notice of §5.1 goes away for issues raised after
  this change; tasks stored earlier keep that notice.

## 2. The list

Columns (muted header row as today), shed right to left: `sev` (4), `conf` (4), source chip
(3), `×N` (4), check (flex, ≥ 14), target (flex), point (flex, sheds first).

```
 Issues (7 of 9) · source: all ────────────────────────────────────────────
   sev  conf src  ×   check               target                point
 ▸ HIGH  90  act  3   Reflected input     shop.test /search     param.value q
   MED   75  act  1   Path traversal      shop.test /api/file   param.value name
   MED   80  pas  1   CORS reflects orig… shop.test /api/*      –
   LOW  100  pas  1   HSTS missing        shop.test             –
   LOW   95  pas  4   Cookie flags        shop.test             cookie sid
```

- **Source chip** is a word, not only a colour: `act` / `pas` (plain set and `color = "none"`
  identical; wide layouts spell `active` / `passive`). `pas` is `text_muted`, `act` is `text`;
  severity colour is unchanged and never carried by the chip. Mixed rows (a key raised both
  ways cannot happen: the check id differs) do not exist.
- `×N` is `text_muted`, `×1` shows as `·` so a lone occurrence is quiet; `99+` caps it.
- A marked row (Mark rows, `shell.md` L22) keeps `+`; Scry marks apply to the row's latest
  occurrence.
- Title: `Issues (7 of 9) · source: all`; the `of 9` appears only while a filter hides rows. The
  selected row's check name still follows the title when there is room (as UA2).

### 2.1 Expanding: the occurrences

`Enter` (`scanner.open`) is unchanged: it opens the detail of the **best occurrence** (highest
confidence, latest on a tie). The occurrences are a **child list in the same pane**, the
existing tree pattern (as the bench groups and Target tree: `▸`/`▾`, indent 2):

```
 ▾ HIGH  90  act  3   Reflected input     shop.test /search     param.value q
     #14  task #3  0.90  <script>…          2 min ago
     #11  task #2  0.85  "><svg…            9 min ago
     #6   task #1  0.60  <x>                1 h ago
```

- Actions `scanner.issue_expand` / `scanner.issue_collapse` (right/left in a tree, click on
  the `▸`/`▾`, palette, row menu). Expanding does not move the selection; `Enter` on a child
  opens **that** occurrence's detail (evidence, request, response as today), on a parent the
  best one.
- A child row reads `#txn · task #N (or passive) · conf · payload (active) or the matched
  header/value (passive) · time ago`. A passive occurrence has no task: it reads `passive ·
  seen #txn` and `t` (open in Traffic) lands on that row selected.
- One expanded key at a time keeps 80×24 usable (opening another collapses the first); at
  ≥ 40 rows tall several may stay open (state is per key, session-only).
- `scanner.open_traffic` on a parent opens Traffic filtered to all its occurrences' rows
  (`scan:` ids joined, or the passive row ids); on a child, that one row.
- `scanner.go_parent` (existing) on a child selects its parent; on an occurrence from a
  task, a second press selects the task in the tasks list.

## 3. Active / passive filter

- Action `scanner.source_next` cycles `all → active → passive → all`; the palette also
  lists `scanner.source_all`, `scanner.source_active`, `scanner.source_passive`. A click on
  the `source: all` word in the pane title cycles it (hit target `issues.source`), and a
  right-click on it opens the three choices as a menu.
- The filter is a **view**: it hides rows, never deletes, never changes counts shown in the
  tasks list; the title says `N of M`. The state is per session, and `Clear finished`
  (`scanner.clear_finished`) clears only the active issues of finished tasks; passive rows are
  cleared by a separate `scanner.clear_passive` (asks `Clear 5 passive issues? They return
  when matching traffic is seen again.`, Cancel default).
- Under the lens shell the filter is a **chip** on the context line (` source: all `) that
  gives way after the filter text and before the count, never the count.

## 4. Passive: what is on screen

- **The passive runner is on by default** (the `passive-baseline` profile) and reads
  **in-scope traffic**. One exception (SR8.a, user decision 2026-12-23): `referer-leakage`
  also reads a recorded request to a host out of scope whose `Referer` is a page in scope.
  Both must be stated where the user looks, not only in docs: the empty state (§5.2), the
  first sweep notice (§6) and the Seen card.
- **A leak to a third party** (SR8.a) is listed under the page, and its title names the
  receiver first: `Referer leaked to cdn.other.test: api_key`. Nothing sends its request:
  - every menu lists Send to Recast and Send to Ritual **disabled** with `went to a host out
    of scope`. They are never left out: the app adds the request's graph pivots to
    the menu and drops only a pivot that is already a row, so a missing row would come back
    as an enabled `→ Send to Recast`;
  - the keys and the palette answer `that request went to a host out of scope`, in the
    findings menu too;
  - the `recast` hint goes, every other hint stays; the message node has no target, so it
    offers no send verb;
  - the Seen card says `Seen in #31 · page https://shop.test · request` and `An in-scope page
    caused this request to a host out of scope.`;
  - a finding made from it names the Traffic row in a note instead of copying the exchange.
- A passive issue's detail is the same message viewer as an active one: it opens on the
  side the evidence is in, the matched bytes marked (`match` overlay), secrets masked in the
  issue text (`secret-in-response`, `basic-auth-over-http`; the bytes in the viewer follow
  the existing redaction setting). The **Ran card** is replaced by a **Seen card**:
  `Seen in #31 · https://shop.test · response`, the check, `passive · no request was sent`,
  and `It was in scope when it was read. Open it to see the bytes.` (a leak to a third party:
  above). A passive row has no Rerun (the actions are disabled with `passive · seen, not
  sent`); `Create finding`, Send to Recast/Ritual, Pivot, Mark work as for any issue.
- `findings.create_from` on a passive row sets the finding's origin to the scan-issue kind with
  the passive check id; no new origin kind is asked of the UI.
- Settings gets one row group `Passive checks` (on/off, the profile, in-scope only shown
  as a fixed `yes`), per `settings.md`'s existing pattern; turning it off does not delete
  rows, it stops new ones, and the title shows `passive off` (`warn`, plain `!`).

## 5. Empty states (each teaches the next step)

| Where | Copy |
|---|---|
| no issues, passive on, scope has no includes | `Nothing seen yet. Passive checks read in-scope traffic only, and the scope is empty.` / `Add a target: <scope.add key> · or <go to Map › scope>` |
| no issues, passive on, scope set | `No issues yet. Passive checks run on in-scope traffic as you browse (127.0.0.1:8080), and on its Referers to other hosts. Active checks: <insertion.open key> on a request.` |
| no issues, passive off | `Passive checks are off (Settings › Passive checks). Active checks: <insertion.open key> on a request.` |
| filter hides everything | `No <active|passive> issues. <scanner.source_all key> shows all N.` (a click target) |
| reloaded old task, no kept rows | unchanged §5.1 notice |
| passive-only, tasks list empty | tasks pane keeps its own empty state; the Issues pane is not blocked by it |

The tab's old copy "Passive checks run on proxied traffic" is now true and is replaced by
the first two rows; it never shows while the engine has passive off.

## 6. The retroactive sweep (a passive check added or edited)

The sweep reads existing history (no request is sent) off the UI thread.
- **Progress** appears as a status-line chip `passive sweep 4,210/10,000` (`text_muted`,
  updates at most 4 times a second) and one line at the top of the Issues pane while it
  runs: `Checking existing traffic with <check> · 42 %   [ Stop ]` (`scanner.passive_sweep_cancel`,
  also palette; stop keeps what was found). It never blocks scrolling or opening rows.
- **First time ever** (profile just switched on, or first launch with traffic in scope), one
  toast, once: `Passive checks read in-scope traffic and its Referers · nothing is sent`. No
  dialog; it is not a destructive or sending action.
- **Result** toast on completion: `Passive sweep done · 5 new, 12 already known · <scanner.source_passive key> shows them`. Zero new reads `Passive sweep done · nothing new`. Re-running is
  idempotent, so the numbers show it (`already known`).
- A stalled or over-cap case is stated, not hidden: `1 row skipped (over 10 MiB, first 10 MiB read)` as a muted line on the Seen card.
- New rows arriving during the sweep appear live without moving the selection.

## 7. Task results: Inconclusive reads

A task that ends `inconclusive` is **never** drawn like `done`/clean (existing rule). The reason
is shown in three places, in plain words, from the engine's `reason`:

| Reason (engine) | List state | Ran card verdict line |
|---|---|---|
| baseline too noisy | `? inconclusive` | `Inconclusive · the baseline changed too much between samples to compare. Nothing was ruled out. Try again, or lower Calibrate samples… (<scanner.rerun_edit key>)` |
| budget exhausted | `? inconclusive` | `Inconclusive · stopped at 60 of 60 requests with payloads left. Nothing was ruled out. Raise Max requests… (<scanner.rerun_edit key>)` |
| required capture missing | `? inconclusive` | existing copy |

- The glyph `?` and the word `inconclusive` carry it in `color = "none"`; the colour is
  `warn`, never `ok`. A task with a hit **and** an exhausted budget stays `done` with issues,
  and the card adds `Budget exhausted: more payloads were left` as a muted second line.
- `Rerun with changes…` opens with the relevant field **focused** (Max requests for budget, Calibrate
  for noise) and the `was …` mark absent until changed.
- `Delay` and `Jitter` (RT1, user decision 2026-12-26) are the run's send pace, in milliseconds: the
  scan spaces its probes by `delay + uniform(−jitter, +jitter)` (clamped ≥ 0), shared across the whole
  run so the effective rate holds as checks follow one another, and Cancel interrupts a pending delay.
  They are typed ms fields like Max requests (digits; `←`/`→` and `↑`/`↓` step by 50 ms), carried as a
  run-level `RunOverrides::throttle` and enforced by the shared `hexe_core::send::Throttle`/`Pace` —
  the identical mechanism and formula Ritual's Delay/Jitter use (behaviour of the engine, rule 12).
  `0`/`0` is off. A value that does not parse or exceeds the 600 000 ms cap blocks `Run` with the reason.
- No Issues row is created for an inconclusive task. The tasks list's Issues column reads `–`.

## 8. Actions and input (every one an `Action`, palette-listed, none mouse-only)

| Action id | Does | Keyboard | Mouse |
|---|---|---|---|
| `scanner.issue_expand` / `scanner.issue_collapse` | show or hide a row's occurrences | `{scanner.issue_expand}` / `{scanner.issue_collapse}` | click `▸`/`▾`; menu |
| `scanner.source_next`, `scanner.source_all` / `_active` / `_passive` | the source filter | `{scanner.source_next}` | click `source:` word; right-click choices |
| `scanner.clear_passive` | clear passive issues (confirm) | palette, menu | menu |
| `scanner.passive_sweep_cancel` | stop the retroactive sweep | palette, status chip | click `[ Stop ]` |
| `scanner.open`, `open_traffic`, `go_parent`, `mark` | as before, now key- and occurrence-aware | as before | row click; double-click opens |

The row context menu (right-click, `shift+f10`) lists in order: Open, Expand/Collapse, Open in
Traffic, Rerun and Rerun with changes… (disabled on passive: `passive · seen, not sent`),
Create finding, Send to Recast, Send to Ritual, Pivot, Mark. Scroll wheel scrolls the list.
Mark rows (`shell.md` L22) apply to parent rows; Scry marks use the latest occurrence.

## 9. Layout

- **Issues columns:** `sev conf src ×N check target`, point shed;
  the chip is the one-letter `A`/`P` below 70 inner columns (still with a legend word
  in the pane title: `source: all`), never absent.
- **Lens (< 100 / 100–149 / ≥ 150):** the Issues list is the list column of `Jobs › scans`
  beside the tasks view switcher; **≥ 150** the rail adds a `passive` count line to its
  Jobs block (`passive 5 · active 2`). The detail (Seen/Ran card, viewer) sits in the exchange
  column as today.
- **200×60:** all columns, spelled-out `active`/`passive`, the expanded occurrences at
  full width with the payload column.
- **Below minimum:** the existing terminal-too-small state; nothing new.

## 10. Honest limits (copy, not hidden)

- Passive checks see only what went through the proxy and is in scope; the empty state and
  the Seen card say so. Out-of-scope traffic is ignored, not listed.
- A passive issue is a lead, not proof; confidence shows the check's own, and `tentative`
  checks read `conf` below 60.

## 11. Tree schema (ST5, as built)

The Jobs lens's Scans view (the Scanner, `ToolId::Scanner`) as nodes, built
by `crates/hexe-tui/src/tools/scanner/tree.rs`, pinned by
`tree__scanner__{empty,issues,tasks,rerun_form}` and the captures
`tree__jobs__scans-*.txt`. Keys after `#`, actions in `{}`; `«…»` is the
target's text (`Origin::Target`). Ported as it is (no visual change).

```text
Lens(jobs) "Jobs" = "scans"                                        #jobs
└─ TabPanel "Scans"                                                #scans
   ├─ Region "Scan tasks" = <drawn title> ctx=scanner               #tasks
   │  └─ Table "Task list" ctx=list count=N@first                    #table
   │     ├─ Row "Columns" → ColumnHeader # | Check | Point | Requests | Issues | State   #header
   │     └─ Row "<check>" [selected, focused?] → Cell … (one per column)   #task-<n> | #scan-<request id>
   ├─ Region "Issues" = <drawn title>, «…» while it names a passive issue; ctx=scanner   #issues
   │  ├─ Button "Stop" {scanner.passive_sweep_cancel} [while the sweep runs]   #sweep-stop
   │  ├─ Button "Show all sources" {scanner.source_all} [the filter hides every row]   #show-all
   │  ├─ List "Issue list" ctx=list count=lines@first                #list
   │  │  └─ ListItem "<check>" | «<passive title>» = "HIGH · 90 · active · ×2" — «host path» [selected, expanded | collapsed]   #issue-<hash>
   │  │     ├─ Button "Expand" | "Collapse" {scanner.issue_expand | scanner.issue_collapse} [selected row]   #toggle
   │  │     └─ (occurrences of the expanded row follow as ListItems)  #issue-<hash>-<occurrence id>
   │  └─ Button "Open them in Traffic" {scanner.open_traffic} [a reloaded task's rows]   #open-traffic
   ├─ Region "Issue detail" = <drawn title> ctx=scanner             #detail
   │  ├─ Document "Exchange" | "Ran" | "Seen" | "<reason kind>" | "No issue selected" [read-only] ctx=editor   #viewer | #ran | #seen | #reason | #empty
   │  └─ TabList "Stops" [a pair or step strip]                      #strip
   │     ├─ Tab "a" | "b" | "baseline" | "<step>" = "#<txn>" [selected?] {mouse.scanner_strip_stop}   #stop-<n>
   │     └─ Button "diff" | "response" {scanner.evidence_diff} [a pair]   #diff
   └─ Dialog "Rerun scan" = "was N of M requests · K issues" [modal, focused] ctx=text_input   #form
      ├─ ComboBox "Check" | "Point" | "Recipe" | "Calibrate" | "Parameters" = value — "was …" {mouse.scanner_form_open | mouse.scanner_form_field}
      ├─ TextInput "Max requests" | "Delay" | "Jitter" | «Target»;  CheckBox "Shared cookies"   #max-requests, #delay, #jitter, #target
      ├─ Button "Run" [disabled while blocked] | "Run as it was" | "Cancel" {mouse.scanner_form_button}   #run | #run-as-was | #cancel
      └─ ListBox "Choices" → ListBoxOption "<row>" {mouse.scanner_form_pick} [an open dropdown]   #choices/<i>
```

- **Chain.** `scanner` sits on each pane's region, so the focus path's
  chain is the pane chain: the lists `list` → `scanner`, the viewer
  `editor` → `scanner`, the open form `text_input` alone (pinned).
- **Drawing.** Each pane's title is its region's value (else label); every
  pane, row, button, strip stop, form field, form button and dropdown row
  is placed as its node with the press it always had. The form keeps its
  raw `Overlay`/`Backdrop` regions (the app finds an open overlay from
  them); the scan parameters form over it (`ui/scan_params.rs`, shared)
  still records raw regions, and the scroll bars stay raw (as elsewhere).
- **Deleted.** The pane-top `source:` word search (`find_in_row`) and its
  click: the title never carries the word under the lens shell (the
  filter is the context line's chip), so the path was dead.
- **Target text (§12).** A passive issue's title may hold a parameter's
  name or a host that a page or a link chose, so it is the target's text:
  in its list item, and in the Issues region's value while it names that
  issue. An active issue's title is its check's name, HEXE's own.
- **Agents (§12).** Nothing is offered: every action is `Never` (scans
  send traffic; the rest changes what runs).

**Tutorial checklist (ST5 · Scanner).** `none`: screens unchanged; the
Scan chapter's anchors (`SelectedTask`, `SelectedRow`, `Evidence`) are the
same regions.

**Tutorial checklist (RT1 · Delay/Jitter).** `none`: the two rows join the
rerun form beside Max requests and Calibrate, which have no tutorial step;
their value shows the unit (`250 ms`, `± 40 ms`) and the field's blocker
reason explains a bad value in place, so no step, tour, tip or practice task
is added.

## Review checklist
1. Obvious? Row, chip, count, empty states say what and what next: yes (§2, §5).
2. Keyboard = mouse: every action in §8 has both.
3. Hidden? Filter and expand reachable from title click, palette, menu, help.
4. Consistent? Tree pattern, chip words, Seen card beside Ran card, same actions as §5.1.
5. 80×24 / 200×60 / below minimum: §9.
6. Tutorial checklist filled: below.

## Tutorial checklist
- Main tutorial:  chapter 6 (Scan), after step 4: `row(issue)` · "This row is the flaw, not the scan. Run the same check again and the row's count goes up; `{scanner.issue_expand}` lists where it was seen." · `scanner.issue_expand` (Press; optional, skippable). Data owner: `tour.md` chapter 6, new step 4b, anchored on the issue row's `▸` hit target (`issues.expand`); the step needs the Issues row to record that anchor.
- First visit:    Scanner (Jobs › scans): the source word · the `×N` count · the Seen card (passive: "no request was sent")
- Live tip:       first passive issue appears while the Scanner is not on screen → `Passive checks read your in-scope traffic and sent nothing. <scanner.source_passive> shows them.` (harmless action: filter only; shown at most three times, `tip.dismiss_forever` applies)
- Practice:       Find a passive issue in the demo shop · hint: filter to passive with `{scanner.source_passive}`, open the first row · done when: `scanner.open` on a row whose source is passive (state check `issue source is passive` added to the fixed set in `tour.md` §6.2)
- Last card/help: `scanner.source_next` — cycles the Issues list between all, active and passive issues (never a hard-coded key)
- Data and test:  the steps are in the tutorial data and the tutorial test passes (the build item adds step 4b, the first-visit tour, the tip and the practice task in the same item; the demo shop must serve a response without `Strict-Transport-Security` over loopback HTTPS or a cookie without `HttpOnly`, so a passive issue exists for the practice task)

## UX review (SC2)

Reviewed from code, the two pending `.snap.new` files and the render code (no builds). Verdict:
**UX CHANGES REQUESTED [SC2]**, two must-fixes, the rest is accepted.

### Placement calls (QA-2610)
1. Step 4b folded into the rerun Look: **accept**. Two Looks in a row is worse than one Look with the count and `{scanner.issue_expand}` named. The checklist row's "(Press; optional)" is dropped; say so in `tour.md` ch. 6.
2. First-visit words on the Jobs tour card: **accept** (one card per tour is the rule). The Scanner is reached through Jobs, so the card is where the user is. `assets/tutorial/tours.toml:73` should also name "passive: no request was sent" (the third step in the checklist).
3. Passive rows held back during a chapter: **accept**, but a chapter that ends with passive rows must show them at once, and the held-back state must not read as "nothing seen yet" (the empty state at `render.rs:934` would teach the wrong step). See should-fix 4.
4. Count as a 3-column context-line badge: **accept** (17-cell rail cannot fit it).
5. "on restart" copy: **false now**, see must-fix 1.
6. No Lifecycle hooks, `PassiveSwitched` plus re-sweep: **accept**; behaviour is what the spec asked.

### Must-fix
1. `crates/hexe-tui/src/config/schema.rs:1297-1302` (and `trusted_origins` beside it): `Restart` makes Settings show "restart" (`tools/settings/render.rs:1822`) and a restart-pending mark (`render.rs:1333`) for a key the engine applies at once (`engine/passive.rs:408`). Set `Applies::Immediate` for the two rows and carve the two keys out of `applies_matches_the_docs` (`schema.rs:1572`), or the copy lies.
2. No 200x60 snapshot exists and both SC2 snapshots are `.snap.new` (unaccepted). Add `sc2_issues_200x60` (spelled-out `active`/`passive`, payload column, spec §9) and accept all three only after the QA gate is green.

### Should-fix
1. `render.rs:721-723` and the lens context line both print `source: all` (120x40 snapshot: context line right edge and rule). Keep it once (the context-line chip under the lens; the title in classic).
2. 120x40 snapshot: the Issues rule truncates mid-word (`Reflected inpu`); drop the check-name segment of the title before cutting any word (items drop whole, `shell.md`).
3. 80x24 snapshot: the `s` column header is a bare letter; the legend word is only in the title (`source: all`). Accept, but the title must keep `source:` when the check segment is cut (it does today; pin it in a test).
4. `render.rs:934-945`: add a "held while the tutorial runs" state, or show passive rows once the chapter ends without a second action; do not fall to "Nothing seen yet".
5. The expanded active row shows occurrences but a passive row (`P  ·  HSTS missing`) offers `▸` with no occurrence lines in the snapshot; confirm `▸` on a single-occurrence passive row either expands or is not drawn.

### Nit
1. 80x24: `×` shows `·` for one; fine, but the header `×` has no legend; add it to the help overlay text for `scanner.issue_expand`.
2. Both focus cues hold: focused pane `┏━ ▸ Issues` thick, unfocused tasks list keeps only `▸`. Check the `c16`/`none` variant (reverse bar) exists for the Issues list; none of the SC2 snapshots covers it.

### Checklist
Honoured in data: tip (`tips.toml:119`), practice (`practice.toml:78`, new check `issue source is passive`), Jobs tour words. Last-card row `scanner.source_next` not seen in the data; confirm the help/last card names it (should-fix 6). Re-run the tutorial test after the Settings and tour-copy changes.

### Fix-round verdict (dd979b1b, e08659fc, e973bf3d, 4352cfa1)
Both earlier must-fixes are closed (Settings rows apply at once; the 200x60 snapshots exist). Should-fixes 1, 2, 4 and the last-card and Jobs tour naming are closed. The titles no longer repeat or cut the source.
- `sc2_issues_80x24`: **accept**.
- `sc2_issues_200x60` (classic): **accept** (`active`/`passive` spelled out, target and point columns).
- `sc2_issues_lens_120x40` (colour): **accept**.
- `sc2_issues_lens_200x60`: **accept**. The rail shows `passive 1 · active 1` and the context line carries the source. Nit: the lens list shows `act`/`pas` at 200 columns where the spec says spelled-out; widen the column or accept the short words.
- `sc2_issues_lens_120x40_c16` and `_none`: **change requested.** In both, row 1 of the Scan tasks list is drawn reversed (`0-60 text r`) while the Issues list's selected row is also reversed (`62-120 text r`), and the Issues rule carries the focus mark. That is two reverse bars, against the one-cue rule (U0: an unfocused list keeps only `▸`). Draw the unfocused list's selected row without the reverse bar in c16/none, then re-accept.
- Re-accepted existing snapshots (scanner results/marked, shell jobs_scans/lens_scanner, tutorial_last): the diffs are the title and source text and the last-card wording only. **Accept.**

### Re-judge after de7c933d
- `sc2_issues_lens_120x40_c16`: **accept**. The unfocused Scan tasks row keeps only `▸`; the Issues row is the one reverse bar.
- `sc2_issues_lens_120x40_none`: **change requested.** The `.snap.new` still shows the tasks row reversed (`0-4 text r … 8-52 text r`) next to the Issues row's reverse bar. Either the file is stale (regenerate it) or the `none` theme path still draws the bar; fix, then re-accept.
- `sc2_issues_lens_200x60`: the spelled-out `active`/`passive` nit is closed. No other `.snap.new` is pending.

### Re-judge, fresh files at 467fa6ab
`sc2_issues_lens_120x40_c16` and `_none`: **accept both**. The unfocused Scan tasks row has no reverse bar (`▸` only), the Issues row carries the single reverse bar, and the Issues rule holds the focus mark. No other `.snap.new` pending. **UX SIGN-OFF [SC2]**.
