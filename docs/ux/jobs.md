# Jobs panel spec (the Tools tab, S4)

Owner: ux-engineer. Status: **built (S4); UX review at `a91cff5`: changes
requested (section 8).** Follows
`interaction.md` (keys, mouse, menus, dialogs) and `shell.md` (panes,
status bar, empty states); this file records the Tools tab's own layout
and copy. Subsumes G4-UI. Design: `docs/design/target-overhaul.md` §5, §7.
Code: `crates/hexe-tui/src/tools/jobs/` (UI),
`crates/hexe-core/src/jobs/` (manager), `crates/hexe-tui/src/engine/jobs.rs`
(engine bridge and output forwarder).

Domain model: a **job** is one run of an external tool (nmap, ffuf,
subfinder today; the Target tab's service actions from S3/S5) against a
target the user named, vetted by the scope guard and confirmed with its
exact command. Jobs queue, run in the background within limits
(`[jobs]` in CONFIG.md) and are stored in the project, so the table
survives a restart.

> **The layout is by host since [JB] (2026-12-22): section 12.** It replaces
> the jobs table and the rows split of section 1, the `Enter` toggle and the
> hints of section 3. What section 1 says about the Output and Results pane,
> untrusted text and terminal-style output still holds.

## 1. Layout (before [JB])

```
┏ ▸ Jobs · 1 running · 2 queued ━━━━━━━━━━━━━━━━━━━━━━━━━━ + Run a tool ━━┓
┃   Status        #  Action       Target           UTC      Duration Exit ┃
┃ ▸ ● running     #6 nmap         10.0.0.7         13:40:02 1m 03s   —    ┃
┃   ◷ queued      #5 nmap         192.0.2.7        —        —        —    ┃
┃   ✓ done        #1 nmap         10.0.0.1         13:34:22 1m 03s   0    ┃
┗━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┛
┌ Output ─────────────────────────────────────────────────────────────────┐
│  Output   Results   #6 nmap · running · 214 lines                       │
│ $ nmap -sV -T4 --top-ports 1000 -v --stats-every 2s -oX … 10.0.0.7      │
│ Starting Nmap 7.94                                                      │
│ banner: \x1b]52;c;ZXZpbA==\x07 copied?                                  │
└─────────────────────────────────────────────────────────────────────────┘
```

- **Jobs table** (top, 45 %): newest first. A 2-cell `▸` marker column
  shows the selected row (as in Logger and Findings); its status glyph
  keeps its state colour. Columns: *Status* (glyph and
  word: `◷ queued`, `● running`, `✓ done`, `✗ failed`, `✗ timed out`,
  `■ cancelled`, `! interrupted`), *#*, *Action*, *Target*, *UTC*
  (start time, UTC clock), *Duration* (`12s`, `1m 03s`, `2h 05m`; live
  while running), *Exit* (code, `sig 15`, or `—`). Below 72 columns *UTC*
  goes, below 60 *Duration* too. The title counts running and queued
  jobs. `+ Run a tool` sits on the top border.
- **Progress (L2).** A running job whose tool reports progress the way
  ffuf does (`:: Progress: [412/4614] :: … 38 req/sec :: Duration:
  [0:00:12] :: Errors: 0 ::`) shows its count in *Status* (`● 412/4614`,
  or `● 9%` when `total/total` (`4614/4614`) is wider than the column:
  decided on the total, so one run keeps one form from start to end)
  and, when the Target cell keeps at least 12 cells for the target, the
  rest right-aligned in it, muted: `38 req/s · ETA 1:51`, then `ETA
  1:51`, then `38 req/s` (ETA = what is left at the reported rate). The
  row never shows the tool's own run time (`0:12`): *Duration* says it.
  The Output bar says it all when it fits
  (`#7 ffuf: common paths · running · 412/4614 · 38 req/s · 0:12 · ETA
  1:51 · 3 lines`), shorter forms otherwise, down to the count.
- **Lower pane** (55 %): a bar with the **Output** and **Results** tabs
  and what the job is (`#6 nmap · running · 214 lines`), the exact
  command (`$ …`, secrets as `«cred:<label>»` or `«redacted»`; wrapped to at most 3
  rows), then the text. Output and results **wrap** by default (by
  cells, every character kept; continuation rows have no prefix and keep
  the stream colour); `alt+z` (*Wrap job output*) cuts lines at the edge
  instead. Following the tail and `… N earlier lines` count wrapped rows.
  - *Output* follows new lines while scrolled to the end; scrolling up
    stops following, `End` (or scrolling back down) resumes. Lines older
    than the pane's scrollback say `… N earlier lines are stored with the
    job`. stderr is drawn in the warn colour, hexe's own notes (`Exited
    with code 1`, `Timed out after 3600 s · stopped`) muted italic.
  - *Results* lists the parsed results (`host`, `port`, `url`, `domain`,
    `note`, and `drop   14 ffuf hits · …` for dropped hits, not counted),
    with the parse error, if any, in the danger colour. Under the count,
    an nmap job says what became of its output in Target › Services (L1,
    kept with the job so it reads the same after a restart): `Imported
    into Target › Services as job #4 nmap · 2 new hosts · 9 services` (ok
    colour), `Same output as an earlier import · nothing changed` (muted)
    or `Not imported · <the full reason>` (warn, wrapped; the row then
    reads `! done`). The first two have a `[ Show in Map ]` button
    (click, `Enter` on Results, or `s`): the Map with the
    import's hosts expanded and the first selected (filters that hid them
    cleared).
  - **Any other finished job (playtest F4)** says what its results became
    in the Map, wherever it was started: `In the Map · 3 URLs · 1 new host
    · 1 new service · 1 kept in this job only: evil.example:80 (1)` (ok
    colour; `Nothing went into the Map` muted). ffuf URLs go under the
    service whose host owns the URL's address or name on its port (the
    ffuf report import's match); the run's own target origin becomes a
    host and a service (source `ffuf job`) when the Map has none; other
    origins stay in the job. subfinder names at or under the domain it ran
    on become hosts (name source `job`). sslscan and nxc results go under
    the Map's service on their host:port, if there is one. Every record
    keeps the job. The same `[ Show in Map ]` button (and `s`, `Enter` on
    Results, the row menu's *Show job's results in the Map*) selects the
    first service or host filed. A Map card's job row opens **that** job
    here: selected, its Output shown (`Job #N is not in the Jobs list`
    when the list does not hold it).

**Untrusted text.** Everything a tool prints, every result and every
target or label is drawn through the escape model: control bytes as
`\xNN`, invisible and reordering characters as `\u{…}`, in the escape
colour. An OSC 52 sequence in a banner is shown, never executed.

**Terminal-style output (L2).** Tools written for a terminal redraw a
line in place (`\r`, then `\x1b[2K`) and colour their text. In Output a
`\r` starts the line over (only the last redraw is kept as a line) and
CSI sequences (colours, clear-line, cursor moves) are removed; every
other control byte is still shown escaped. The line a tool is redrawing
right now (ffuf's progress, which never ends in a newline) is the last
row of Output, cut at the edge, in its stream's colour, only while
Output follows the end: scrolled back, every row is a kept line, and the
first step up from the end moves one line. It updates at
most four times a second. Any format is shown as it is; only ffuf's is
also read as progress. The stored raw output (what the parser reads) is
kept byte for byte.

## 2. Empty states

- Table: `No jobs yet` / `{jobs.new} runs nmap, ffuf, subfinder or sslscan on a
  target` / `You see the exact command before it runs` / `Out-of-scope
  targets ask first · excluded never run`.
- Lower pane with no job: `No job selected` / `A job's live output and
  results show here`. A queued job says `Waiting for a free slot…`; a
  finished job with nothing printed, `No output`; results of a running
  job, `Results arrive when the job ends`.

## 3. Keys and mouse

| Do | Keys | Mouse |
|---|---|---|
| Select a job | `↑`/`↓`, `j`/`k`, PgUp/PgDn, Home/End | click a row |
| Show results | `Enter` (toggles) | double-click a row, the **Results** tab |
| Show output | `Enter` (toggles) | the **Output** tab |
| Wrap job output | `alt+z` | row menu |
| Run a tool… | `n` | `+ Run a tool` |
| Cancel job | `Del` (asks while running) | row menu |
| Run job again… | `r` | row menu |
| Copy job command | `c` | row menu |
| Show job's results in the Map (L1, playtest F4) | `s`, `Enter` on Results | `[ Show in Map ]`, row menu |
| Scroll the output | `↑`/`↓`, PgUp/PgDn, Home/End in the lower pane | wheel |
| Select and copy text, result rows, Send to Recast | see "Selectable output and result rows" below | drag, click, menu |
| Run again from here… (playtest F3) | palette, `Menu` on a found URL row | right click a found URL row |
| Edit command… on the Run a tool confirm (PT-G2.3) | `e` in the confirm | the `Edit command…` button |
| Row menu | `Alt+M`, `Menu`, `Shift+F10` | right click |

The row menu: *Run a tool…*, —, *Cancel job* (disabled: `job ended`),
*Run job again…* (disabled: `command not kept` for jobs with secrets;
`r` on such a job opens *Run a tool* with its tool and target filled in
and a note quoting the stored, masked command to retype from),
—, *Show job results* / *Show job output* (checked: the one shown),
*Copy job command*, *Wrap job output* (checked while on). Status-bar
hints: no job → `n run`; a queued or running job → `Del cancel`,
`n run`, `Enter results`; a finished job → `r again`, `Enter results`,
`n run`. While Results show, `Enter results` reads `Enter output`. A
finished job whose output went into Services adds `s Services` first.

## 4. Run a tool form

```
┏ Run a tool ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┓
┃                                                                      ┃
┃  Tool       nmap   ffuf   subfinder   sslscan                        ┃
┃  Target     10.0.0.5_                                                ┃
┃                                                                      ┃
┃  Host, IP or CIDR · top 1000 ports, service versions                 ┃
┃  Enter shows the command · Tab next field · Esc cancels              ┃
┃                                                                      ┃
┃                      [ Review ]   [ Cancel ]                         ┃
┗━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┛
```

The built-in subfinder run is `subfinder -d <domains> -all -oJ -silent`
(playtest B5, 2026-12: `-all`, one dash, asks every source subfinder knows
instead of its default subset; slower, more names). The flag is part of the
argv the review dialog and the job row show, like every other argument.

- **subfinder's `All sources (slower)` (PT-G2.2, user decision B5).** With
  subfinder picked (from the chips, or from the Map's `Find subdomains of
  …`, I4) the form has a third row, a visible checkbox, **ticked by
  default** every time the form opens:

  ```
  ┃  Tool       nmap   ffuf   subfinder   sslscan                        ┃
  ┃  Target     example.com                                              ┃
  ┃  Sources    [x] All sources (slower)                                 ┃
  ```

  Ticked, the run has `-all`; cleared, it is `subfinder -d <domains> -oJ
  -silent`, and the review dialog shows exactly that. `Tab` reaches it after
  Target; `Space` ticks or clears it (typing does nothing there; `Enter`
  still reviews); a click on it ticks or clears it and focuses it
  (`JobsCmd::FormCheck`, a mouse-only command like the chips). While it has
  focus the help line reads `-all asks every passive source: more names,
  slower · Space ticks`. Other tools never show it. The typed Edit
  command dialog for subfinder (more of its options) is the confirm's
  `Edit command…` (PT-G2.3, §4.1).

- **sslscan (playtest I1).** The fourth chip. Its target is one TLS
  endpoint, `host[:port]` (the placeholder says so; port 443 when left out),
  help line `host[:port] · TLS protocols, ciphers and the certificate`. A URL,
  a path or a CIDR block is refused in the form (`sslscan takes host[:port],
  not a URL`). The run is `sslscan --no-colour --xml=- <target>`: the review
  shows it, the scope check and the confirmation are the ones every tool
  gets, a missing binary is marked on the chip with its install hint, and the
  report is read by the same parser as the service action's (Results: one
  `tls` row per endpoint, section "TLS results" below).
- **nmap and subfinder targets (QA-2980).** What the confirmation shows is
  what runs. An nmap target that names a port (`127.0.0.1:18881`,
  `[::1]:22`) scans that port: the run is `nmap -sV -T4 -p 18881 -v
  --stats-every 2s -oX <file> 127.0.0.1` instead of the top 1000 ports (several targets: every one names
  its port, or none does; a `[tools.nmap] args` that chooses ports itself is
  refused with a port in the target). A URL is refused for nmap (`nmap takes
  host[:port], an IP or a CIDR, not a URL`); subfinder
  refuses a URL, a range or a `host:port` (it takes a domain).
- *Tool* chips: `←`/`→` (or `Space`) while focused, or click. ffuf adds a
  *Wordlist* field (`~` is your home). Placeholders show an example
  target per tool. The last target and wordlist are kept for the next form.
- `Tab` / `Shift+Tab` move between fields; `Enter` (or **Review**)
  builds the command with the tool's adapter and checks every host it
  connects to against the scope:
  - **excluded** (or ffuf's `FUZZ` in the host, which could retarget the
    run): the form says `<target> is excluded from scope · will not run`
    and nothing is asked;
  - an invalid target (`-oX…`, control characters, an nmap mix of IPv4
    and IPv6) or a missing wordlist: the reason replaces the help line;
  - otherwise the confirmation opens over the form.
- The confirmation (`Run nmap?`) shows the **exact command** (POSIX
  quoted; ffuf's `-o '{output_file}'` becomes a file in the job's private
  directory) and the scope verdict:
  - in scope: `In scope: 10.0.0.5`, **Run** is the default, `Enter runs
    it · Esc cancels`;
  - not in scope (including an empty scope): `Not in scope: … · runs only
    if you confirm (recorded)`, drawn as a destructive dialog with
    **Cancel** the default and no letter accelerator (`Tab then Enter
    runs it · Esc cancels`). Confirming stores an override (who, when,
    `confirmed in the run dialog`) with the job.
  - extra arguments that send the run somewhere else (ffuf `-x`,
    `-H Host:`, nmap `-iL`, …): a line `Also points the run elsewhere: -x
    http://127.0.0.1:8080 · -H Host: evil.test` (exact, escaped) under the
    command, and the dialog is always the destructive kind. The scope line
    tells the truth about the target: `In scope: a.test · hexe cannot
    check where those arguments go · runs only if you confirm (recorded)`
    when the target is in scope, `Not in scope: …` only when it is not
    (section 9, request 1).
- If the scope got stricter between the dialog and the submit, nothing
  runs: `Not run · scope changed: a.test is no longer in scope · review
  it again` (or `… is now excluded from scope`), never the internal
  verdict names (section 9, request 2).
- **Run** closes the form and queues the job (`Job #7 queued`); the new
  row is selected and its output follows. Cancel goes back to the form.

**Run job again…** takes the stored command (jobs with secrets keep none:
the item is disabled), checks scope **now** (an excluded target is
refused with a toast) and shows the same confirmation.

### 4.1 Edit command on the Run a tool confirm (PT-G2.3, 2026-12-15)

The Run a tool confirmation (`Run nmap?`) has an `Edit command…` button
(`e`, first of its extras; `Edit…` beside `Add to scope`, so the four
buttons fit at 60 columns) for every tool with a built-in field set: nmap,
ffuf, subfinder and sslscan (`forms.default.toml` in hexe-core; nxc is not
a Run a tool chip). It opens the typed dialog of the Map's service actions
(`docs/ux/map.md` §26) over the Jobs panel, with the tool's fields:

- **nmap**: `Detection` (`Service versions (-sV)` ticked, `Version
  intensity`, `OS detection (-O)`, `Scripts` none / `Default set (-sC)`),
  `Speed` (`Timing` T0–T5, `T4 aggressive` picked, `Min rate`, `Retries`,
  `Host timeout`), `Ports` (`nmap default`, `Top 100`, `Top 1000` picked,
  `All TCP (-p-)`, `UDP top 100 (root)`; `Port list` `-p`), `Discovery and
  output` (`Assume up (-Pn)`, `Reasons`, `Open only`). A target that names
  its port starts from `-sV -T4` (the run scans that port).
- **ffuf**: the service action's fields (filters, matchers, threads, rate,
  calibration, redirects), all off: the form's run is `ffuf -u <URL> -w
  <list> -noninteractive -of json -o …` and the fields add to it.
- **subfinder**: `All sources (slower)` (`-all`, ticked, as the form's
  checkbox says), `Recursive`, `Sources`, `Exclude sources`, `Rate limit`,
  `Timeout`, `Max time`.
- **sslscan**: the service action's `Protocols`, `Certificate`, `Skip
  checks` and `Connection` fields without `SNI name` (a name the form's
  scope check would not see; `--sni-name` in Raw arguments is refused with
  `set an SNI name from the Map's service`).

The preview is the adapter's command for the target as typed, word for
word what the confirm then shows and the job runs. Buttons: `Reset` (the
tool's own arguments), `Once` (the run with these arguments), `Cancel`;
there is no `Save for project` (a form run belongs to no service). `Once`
or `Enter` in Raw arguments builds the run again through the same adapter
and the same scope check as **Review**, and the confirm comes back with
`Edited for this run only`, a confirm that always asks. `Esc` goes back to
the confirm unchanged. Raw arguments pass the tool's edit rules (`-oN`,
`-iL`, `--script` and the like refused for nmap; `-x`, `-request`, `-H
Host:` for ffuf; files and `-up` for subfinder). Keys and mouse are §26's
(Tab, Space, click a field, click a flag in the preview, wheel, the
buttons); the help overlay and palette list the same `edit_command.*`
actions.

### 4.2 Run again from here (playtest F3, 2026-12-15)

On a found URL in an ffuf job's Results, the row menu (right click, or
`Shift+F10` / the menu key on the pane) and the palette have `Run again
from here…` (`jobs.run_from_here`, no default chord). It runs the job
again from the URL's folder: `https://a.test/admin` and
`https://a.test/admin/login.php` both start in `/admin/`
(a last segment with a `.` is a file, so its folder is the one above; any
other is a folder, as ffuf's hits mostly are); query and fragment are
dropped.

- A job of a Map service action (`Run ▸ ffuf…`) goes to Target: the
  service's own action is prepared with `{path}` set and its typed Edit
  command opens first, with a `Target` row, `Start in [/admin/]`, focused,
  the one editable part of the target (the origin is the service's). The
  folder is checked as you type (`Start in: a path starts and ends with /`,
  no `..`, no `?` or `#`); the preview shows `-u
  https://a.test/admin/FUZZ`. `Once` / `Save` go to the run confirm (a run
  from a folder always asks); `Esc` shows the confirm of the run as
  prepared.
- A Run a tool job opens the Run a tool form again with ffuf picked and
  `https://a.test/admin/FUZZ` as its target (the wordlist the last form
  used): **Review** and the confirm as always.

Disabled with its reason on any other row: `not on a found URL`, `ffuf jobs
only`, `no usable folder in this URL`. Nothing runs before the confirm
(rule 9) and the scope check is the run's own.

### 4.3 Tree schema (rule 10)

Planned before the port; as built see "Tree schema: the Tools view [ST5,
built]" below (keys `root/jobs/tools/…`). The nodes it planned:

```text
Dialog "Edit command · <tool> · <target>"                      #jobs/edit
├─ (the fields, Raw arguments, preview and buttons of map.md §26.1;
│   no "Save" button)
Pane "Results"                                                  #jobs/lower
└─ Row <result> (Origin::Target text)
   └─ action {jobs.run_from_here}  enabled on an ffuf job's URL row
Dialog "Edit command · <action> · <service>"                   #map/edit
└─ Group "Target"                                               #map/edit/target
   └─ TextInput "Start in" (the user's text; validated)         #map/edit/target/path
```

`jobs.run_from_here` opens a dialog and sends nothing; agent exposure:
Free (it only prepares). Every button that leads to a run ends in the run
confirm, which stays outside the agent surface.

## 5. Cancel, finish, quit

- `Del` on a **queued** job cancels it at once (`Cancelled job #5`); on a
  **running** job it asks: `Cancel job #6?` / `nmap on 10.0.0.7 is
  running` / `Its processes are stopped; output so far is kept`, Cancel
  default, `Del or Y cancels · Esc keeps it running`. The process group
  gets `SIGTERM`, then `SIGKILL` after `[jobs] kill_grace_ms`.
- **Every job toasts when it ends, on any tab** (L2, QA-188), whoever
  started it (this panel, Target's `Run ▸`, a re-run). The toast names
  the action and ends with the key to go there, within the 44-cell
  budget:
  - `ffuf: common paths done · 37 URLs` (success; `URLs` for ffuf,
    `domains` for subfinder, `results` otherwise);
  - `… failed (exit 2)`, `… failed (sig 9)`, `… failed · not installed`,
    `… timed out` (warn; an error longer than 24 characters reads `see
    Output`);
  - `… done · no output file` / `… done · output not readable` (warn: it
    exited 0 but nothing could be read). The word is `done` in both
    places: the row reads `! done` in the warning colour (not `✓ done`);
  - `… cancelled`.
  - ` · M-Sh-J shows it` follows when it fits; if it does not with the
    label, the tool's name stands in (`ffuf done · 37 URLs · M-Sh-J shows
    it`); if neither fits, the label alone. On the Tools tab there is no
    key part.
  - Jobs that end within 2 s of each other share one toast that is
    replaced as they come: `5 jobs done`, `Jobs: 5 done · 1 failed`
    (warn when any failed).
  - An nmap job whose output went into Target › Services gets the
    import's toast instead of the generic `done` (L1); it is a job end
    toast in every other way (names, key, waiting, `jobs.show`).
  - These are **background toasts**: one never replaces a toast of a
    higher level, nor any other toast shown for less than 1.5 s. It
    waits and shows when that one expires or has had its 1.5 s; the
    newest waiting one replaces an older one (a burst stays one
    summary). A background toast replaces an earlier background toast
    of the same or a lower level at once.
- **`jobs.show` (`M-Sh-J`) goes to the job the last end, import or
  queued toast named**, from any tab: Tools is shown, that job is
  selected (scrolled into view) and the lower pane switches to Output.
  For a summary toast it is the burst's first failed job, else its
  latest. With no such job it only switches to Tools.
- The queued toast from Target keeps the run's name the same way:
  `Queued nxc: info · M-Sh-J shows it`, else `Queued ffuf · M-Sh-J shows
  it`, else `Job queued · …`.
- Quitting with jobs queued or running lists `N jobs will stop` in the
  quit dialog; they are cancelled and stored. Jobs that were still
  running when hexe stopped (a crash) show as `! interrupted`.

## 6. Palette

Category **Tools**: Run a tool…, Cancel job, Run job again…, Show job
results, Show job output, Copy job command, Run again from here… (ids
`jobs.*`).

## 7. Not yet

- *Create finding from this* on a job (design §5) waits for a job
  evidence kind in Findings; S5 adds it for sslscan results.
- Service actions (S3) submit jobs through the same manager; until then
  the form is the only way in.
- The Output pane does not scroll sideways (wrapping is the way to read
  long lines; with wrap off they end in `…`, and the stored output keeps
  them whole).

## 8. UX review (S4, `a91cff5`, implementation `c089321`)

Reviewed from the snapshots (`jobs_panel` 80x24 and 200x60, `jobs_empty`,
`jobs_form`), `tests.rs`, `render.rs`, `mod.rs`, the `[jobs]` keymap and the
dialog renderer, against `interaction.md`, `shell.md`, `logger.md`,
`findings.md` and `proxy-history.md`. Nothing was built or run.

### 8.1 Checklist

1. **What it is and what to do next.** Yes. The empty table names the key,
   the three tools and both safety promises (exact command first; scope).
   The lower pane says what will appear there. The breadcrumb is
   `Tools › Jobs`, the title counts running and queued jobs, and
   `+ Run a tool` is on the border. Exactly one pane is focused (thick border
   and `▸`). When the form opens, the table drops to a rounded border.
2. **Keyboard and mouse parity.** Almost.
   - Rows, the tabs, `+ Run a tool`, the chips, the fields, the buttons and
     the row menu all work by mouse, and `the_mouse_reaches_every_control`
     covers them.
   - Gap: **Output** can be reached by mouse but has no key. `Enter` only
     goes *to* Results, and the only way back from the keyboard is the
     palette (request 2).
3. **Hidden things.**
   - Long output lines are cut with `…`, and you cannot get the rest back
     in the app: there is no wrap, no sideways scroll and no export.
   - This matters most for nmap. Its adapter runs `-oX -`, so the Output
     tab is mostly long XML lines and is nearly unreadable at 80 columns
     (request 1).
   - Everything else can be found through the status bar, the palette or
     the row menu.
4. **Consistency.**
   - `n` new and `Del` match Findings. `r` and `c` are new letters; no
     other list binds bare `r`.
   - `c` is *comment* in `[history]`/Logger, and here it is *copy command*.
     That is acceptable, because a job has no comment, but the global copy
     chord should work too (request 8).
   - The table differs from Logger and Findings in two ways:
     - the selected row has no `▸` marker column;
     - the time header says `Started`, where Proxy history and Logger say
       `UTC` (requests 3 and 4).
5. **Sizes.**
   - 80x24 is good: every column fits and only the ffuf URL is cut.
   - At 200x60 the Target column takes all the spare width, which is fine
     and the same as Logger.
   - There is no 60x16 snapshot. By the code, below 60 columns *Started*
     and *Duration* drop out, leaving about 3 table rows and 4 output lines.
     That is acceptable, but it has not been checked on screen. Neither the
     form at that width nor the confirm dialog at any size has a snapshot
     (request 6).

### 8.2 Decisions

- **Empty state:** keep it as built.
- **Tool availability in the form: S3.** `presence::detect` and install
  hints belong to the action registry. The form should not guess. Until
  then, the *failure* has to teach: today a missing binary prints
  `failed to start "nmap": No such file or directory (os error 2)`
  (request 5; the rest is request 7).
- **Output wrapping: wrap by default, no sideways scroll.**
  - The Output pane is a read-only viewer. Proxy history already set read-only
    viewers to wrap on.
  - Use `alt+z`, the editors' `editor.toggle_wrap` chord, as a
    `jobs.toggle_wrap` action that turns wrapping off when you want one
    line per output line.
  - Following the tail and the scrollback count wrapped rows.
  - Horizontal scrolling is not planned: it fights following the tail, and
    shift+wheel is unreliable in terminals.
  - Wrapped continuation rows get no prefix. The stderr colour carries over
    onto them.
- **Times: UTC, labelled.** This follows the proxy-history decision (it
  matches `Date:` headers and has no timezone dependency). The header
  becomes `UTC`, as in Proxy history and Logger. A local clock
  (`[ui] clock`) and a date for older rows are the existing shared
  deferral (proxy-history section 11 #20). Jobs survive restarts, so the
  date matters more here (request 9).
- **Keys:** keep `n`, `r`, `c` and `Del`.
  - `Del` means *cancel* on a live job. Elsewhere `Del` deletes a row, so
    Del on an ended job should later *remove* it, with a confirm. Until
    then it shows a toast saying why nothing happened (request 11).
- **Target › Services:** discoverability waits for S3's `Run ▸`, which
  goes through this manager and the same confirmation (request 10).

### 8.3 Requests

Fix now (before S4 is ticked):

1. **Wrap the output.**
   - Wrap is on by default in both Output and Results, and that includes
     the `$ command` line.
   - `alt+z` toggles wrapping (`jobs.toggle_wrap`, palette *Wrap job
     output*).
   - Following the tail and `… N earlier lines` work in wrapped rows.
   - Add a snapshot of a 200-character nmap XML line at 80x24 in both
     modes.
2. **`Enter` toggles Output and Results** in the table. The status hint
   follows the current view: `Enter results` while Output is shown,
   `Enter output` while Results is shown. A double-click keeps opening
   Results.
3. **Selection marker.**
   - Add the 2-cell `▸` marker column that Logger and Findings use.
   - On the selected row, keep the status glyph in its state colour
     instead of `base`: today a failed row loses its red `✗` when it is
     selected.
   - Then `row_cell` really is "below the marker".
4. **Rename the header** from `Started` to `UTC`, and update this spec's
   section 1 to match.
5. **Teach the missing-tool failure.**
   - On spawn `NotFound`, the job's info line reads `nmap is not installed
     (not found on PATH) · install it, then r runs the job again`.
   - The end toast reads `Job #6 nmap failed · not installed`.
   - Other spawn errors keep their text, without the Rust `os error`
     wording if that is cheap.
   - Add a regression test.
6. **Snapshot the safety surfaces, and keep the exact command exact.**
   - Add snapshots of:
     - the panel at 60x16;
     - the ffuf form (with the Wordlist field) at 60x16;
     - the out-of-scope `Run ffuf?` confirmation at 80x24 and 60x16, with
       the long ffuf command.
   - The scope verdict and the key line must be fully visible at 60x16.
   - The command paragraph must not go through `word_wrap` as it is
     today, because that collapses runs of spaces: a quoted wordlist path
     `'/x/my  lists/a.txt'` would be shown as `'/x/my lists/a.txt'`. Wrap
     it by cells, keeping every byte.
   - Draw the command through the escape model, because the wordlist path
     is free text.

Fold (later items, or tracked in section 7):

7. **S3:** the form's tool chips show availability, for example
   `nmap 7.94` or `ffuf · not installed` (muted, with the install hint
   under the field). **Review** is disabled with the reason, and the same
   `presence::detect` runs as for Services' `Run ▸`.
8. `ctrl+c` in the table copies the job command when nothing is selected
   (the global copy convention); `c` stays. Being able to select text in
   the output pane and copy it with `ctrl+c` is a follow-up.
9. A date for jobs from an earlier day (`11-01 22:14`) and `[ui] clock`,
   together with proxy-history section 11 #20.
10. **S3:**
    - `Run ▸` in Target › Services queues through this manager and
      toasts `Job #7 queued`, with a go-to-Tools key.
    - Until then, the disabled reason on `Run ▸` names the Tools tab
      (`Tools tab · n runs nmap, ffuf or subfinder`).
    - *Run a tool…* from the palette in any tab switches to Tools and
      opens the form.
11. `Del` on an ended job: for now, a toast `Job #1 already ended`. Later,
    *Remove job* (it asks), so that `Del` means delete as it does in every
    other table.
12. At widths of 160 or more, cap Target at about 80 cells and let Action
    grow, so S3's action labels (`nmap · top 1000`) have room.

UX CHANGES REQUESTED [S4] (`a91cff5`)

## 9. Re-review (S4 QA fixes, `47a1d89`)

Checked from the snapshots (`jobs_panel` 60x16/80x24/200x60,
`jobs_xml_wrapped`/`jobs_xml_cut` 80x24, `jobs_form_ffuf` 60x16,
`jobs_confirm_ffuf` 80x24/60x16), the new tests in `tools/jobs/tests.rs`,
`tools/jobs/mod.rs` and `jobs/manager.rs`. Nothing was built or run.

### 9.1 Section 8 fix-now items

1. **Wrap: done.** The 200-character nmap line wraps over three rows by
   cells at 80x24, and with wrapping off it is cut with `…`. `alt+z`
   toasts `Output wraps` / `Output lines are cut at the edge`; the palette
   lists *Wrap job output* (`jobs.toggle_wrap`). The scroll test counts
   wrapped rows and goes back to following at the last screenful.
2. **Enter toggles: done.** The hint changes between `Enter results` and
   `Enter output` (tested). At 60 columns the hint drops out by priority,
   leaving `r again · ^P palette`, which is fine.
3. **Marker: done.** There is a `▸` column, and the selected failed row
   keeps `✗` in `danger` (tested on the buffer cell).
4. **UTC: done**, in the table and in section 1.
5. **Missing tool: done.** The copy matches the request word for word,
   and `(os error N)` is stripped from other spawn errors. Toast reasons
   are capped at 24 characters, so long errors stay in the output.
6. **Safety snapshots: done.**
   - At 60x16 the confirmation shows the whole command, the scope verdict,
     the key line and both buttons.
   - The `my  lists` double space survives the cell wrap.
   - Hostile bytes are drawn as `\u{202e}\x1b[2J` (tested).

### 9.2 New copy

- **The retarget line.** `Also points the run elsewhere: -x … · -H Host:
  evil.test` is good. It is exact, redacted, and the dialog defaults to
  Cancel.
  - The scope line under it is wrong when the target *is* in scope. The
    test (`AlwaysAllow`, `a.test`) shows `Not in scope:
    https://a.test/FUZZ`.
  - The dialog then claims something false on the one surface whose job
    is to be trusted. It teaches users that the scope line lies, or that
    their scope is broken (request 1).
- **Scope changed at submit.** This is not a re-prompt, as reported. It is
  an error toast built from `JobError`'s `Display`:
  - `Not run · scope changed since you confirmed (Allowed is now
    NeedsConfirmation) · review it again` shows Rust variant names to the
    user;
  - a now-excluded target reads `Not run · run not permitted: target
    decision is Denied`, which says "not" twice and uses jargon.
  - The behaviour is right: nothing runs. Only the words are wrong
    (request 2).
- **Override logging** writes `scope override: running a job against an
  out-of-scope target` at warn, with tool, target, hosts, who and why.
  That is fine for a log.

### 9.3 Requests

Fix now:

1. **Truthful scope line when only the arguments retarget.**
   - If the target's own hosts are `Allowed` and the downgrade comes only
     from `retargeting_args`, the line reads `In scope: <target> · hexe
     cannot check where those arguments go · runs only if you confirm
     (recorded)`.
   - Keep `Not in scope: …` when the target itself is not in scope.
   - Keep the destructive dialog and Cancel as the default in both cases.
   - Update the `retargeting_extra_args_are_named…` assertion to match.
2. **Plain words when the submit is refused.**
   - `ScopeChanged` reads `Not run · scope changed: <target> is no longer
     in scope · review it again`.
   - A target that is now `Denied` reads `Not run · <target> is now
     excluded from scope`.
   - No `{:?}` of `Decision` reaches the screen. Map the words in the TUI,
     or give `Decision` a user-facing `Display`.
   - Add a test on the toast text.

Fold (polish, no re-review needed):

3. Re-open the confirmation with the new verdict instead of only
   toasting. That would be the re-prompt QA described; until then, a
   *Run job again…* path is fine for a failed submit.
4. The cut-mode toast teaches the way back: `Output lines are cut at the
   edge · alt+z wraps`.
5. The ffuf form at 60x16 cuts its key line (`Esc canc…`). Drop `Tab next
   field` below 60 columns, which is the same priority rule the status
   bar uses.
6. Hostile tool names in toasts come out as `nmap· failed`, with the
   cleaned character running into the next word. Use the escape model
   (`nmap\u{202e} failed`), the same as the confirmation.

UX CHANGES REQUESTED [S4]

## 10. L2 UX review (2026-11-08, `7f173dde`)

UX CHANGES REQUESTED [L2] — one must-fix; the rest may follow in Wave 3.

Decisions:
- Progress lives in *Status* (`● 412/4614`, `● 9%`) and right-aligned,
  muted, in *Target*; no own column (empty for every non-ffuf row, no
  room at 80 columns) and no gauge (shading fails at 16 colours).
- End toasts carry no `#N`: `jobs.show` selects the job the toast named
  (the first failed, else the latest, for a summary), so the key is the
  way to the job.
- CSI is removed from all job output; tool colours are never mapped onto
  theme colours (tool or target text must not borrow `danger`/`ok`).
  The raw capture stays reachable, escaped.
- A job whose results an importer reports (L1 nmap-xml → Target) gets
  no generic success toast; the importer's toast is the one (same name
  fallback, same `jobs.show` key, quiet on Tools). Failures, timeouts
  and cancels stay L2's. It still counts toward a burst summary.

Requests:
1. (must) `jobs.show` selects the job the last end/queued toast named
   and shows its Output; test from another tab.
2. Row tail without the tool's run time (`38 req/s · ETA 1:51`, then
   `ETA 1:51`, then `38 req/s`); `0:12` only in the Output bar (it
   duplicates *Duration*).
3. Count vs percent decided on `total/total` width: one form per run.
4. The live line shows only while Output follows; scrolling uses the
   same row count as rendering (no 2-line first step).
5. A background toast never replaces a higher-level or <1.5 s old
   toast; it waits (still coalesced).
6. A discoverable raw view of a job's output (palette/help), or
   `· N escapes hidden` in the Output bar.
7. One word for "exited 0 but nothing readable" in row and toast.

Fixed in `0c79d07e` (L2 review fixes): 1 `jobs.show` selects the named job
with Output shown (import toasts too); 2 row tail without the run time;
3 count or percent decided on `total/total`; 4 live line only while
following, one-line first step up; 5 background toasts wait
(`toast::background_may_show`, shared with L1/L4 import toasts); 7 one
word, `done` (`! done` in the row, `… done · no output file` in the
toast). Request 6 (raw escape view) is an L12 follow-up.

## As built: second playtest fixes (2026-11-20)

- **Run a tool offers `[tools.<id>]`** (QA-2357): after nmap, ffuf and subfinder, every valid `[tools.<id>]` of the config in effect is a chip (`{target}` is what is typed, S3); it goes through the same review, scope confirm and exact-argv dialog. A tool the startup probe did not find reads `nmap ✗` on its chip and `nmap is not installed (not found on PATH) · <hint>` in the help line; Review refuses it before any confirm.
- **One target, no spaces** (QA-2361): a target with whitespace is refused in the form.
- **Re-running a job that used a credential** (QA-2355) is refused with `job N used credential «cred:x», whose secret is not kept after a run · run its action again from the Map or Services`: a finished job never re-runs with its wiped (empty) secret; the action reads the keychain again.
- Tutorial checklist: none (no tutorial step runs a tool or a custom tool).

## TLS results (playtest I2, 2026-12-13)

A TLS result is one row, like every result: `tls    <host>[:port]
<enabled protocols>  <N issues | no issues>`, then, when the report has a
certificate, `subject <name>` and `alt names (<count>) <first six>, +N
more`, then after `·` every issue as `<Severity> <kind> (<detail>)`,
separated by `;`. The severity word of each issue is drawn in the theme's
`severity.*` colour and says the severity without colour. The row wraps with
`alt+z` like any other; a severity word a wrap splits stays plain. All of it
is the scanned server's or the tool's text and is drawn escaped.

- Tutorial checklist: none (no tutorial step runs sslscan).

## Example project empty state (QA-2326, 2026-11-20)

**As built.** In the example project the empty Jobs table says `No jobs in the
example project · External tools (nmap, ffuf, subfinder) are unavailable here:
nothing leaves this machine · In your own project {jobs.new} runs one; you see
the exact command first` instead of advertising a key that is refused.

### Tutorial checklist (example empty state)

- Tutorial step: none. First-visit tour: none (the Jobs tour's text is the tutorial lane's). Live tip: none. Practice task: none. Last card/help row: none.

## Chaos findings: wide CIDR, missing tools, Add to scope (2026-11-29)

As built for CQ-2, CQ-6 and CQ-4 (`docs/chaotic-qa/ISSUES.md`).

- **CIDR targets in the review** (Run a tool and Run job again). A block
  says what it covers, just before the scope line: `10.0.0.0/24 covers 256
  addresses`. Typed with host bits set it first says what the prefix
  means: `10.1.2.3/24 has host bits set · it means 10.1.2.0/24`.
- **Wide blocks** (more than 65,536 addresses, IPv4 or IPv6 by count) get
  a warn paragraph, `! Wide range: 0.0.0.0/0 covers 4 294 967 296 addresses
  (every IPv4 address)`, and on the next line, only when host bits are
  set, `127.0.0.1/0 has host bits set · it means 0.0.0.0/0`. Cancel is the
  default and no letter runs it, in scope or not (`Tab then Enter runs it
  · Esc cancels`). The Map's `Scan with nmap…` confirm keeps its own `Large
  scan` line and gets the same Cancel default (`jobs::guard_wide_range`).
  The scope line and the tool-scope rules are unchanged.
- **Counts** are grouped with spaces, as the Map's scan confirm already
  does (QA-312); the groups are joined by no-break spaces, so the dialog
  never wraps inside a number. Above 2^64 a count reads `2^96 addresses`.
- **Missing tools.** Jobs asks for the form's tools to be looked for (off
  the UI thread) when the engine attaches, when the tab is shown and when
  the form opens, and reads the answer on every action and on a short tick
  until each tool the registry lists has one. The start-up probe never
  covered them: it ran before the config's registry was installed. Chips
  of missing tools read `nmap ✗`; reviewing one says `nmap is not
  installed (not found on PATH) · <hint>` in the form and asks nothing.
  Run job again on a job whose tool is missing toasts the same words and
  asks nothing.
- **Empty state with some tools installed** (QA-CQ1-T4): `No jobs yet` /
  `{jobs.new} runs nmap on a target` (the installed ones) / `Not
  installed: ffuf, subfinder` / the two usual lines. One-line places (the
  form's help line and error, the re-run toast) show the install hint's
  first way only (`sudo apt install nmap`), so it is not cut at 80
  columns; the re-run toast reads `nmap is not installed · <hint>`.
- **Empty state with no tool installed:** `No jobs yet` / `No tool is
  installed yet (nmap, ffuf, subfinder)` / `{jobs.new} shows how to install
  each one` / `Once one is installed, {jobs.new} runs it on a target`.
- **Add to scope.** The out-of-scope review of one plain host (not a
  block, not a run its arguments point elsewhere) has `[ Add to scope ]`
  (letter `A`) and, as its last body line, `Add to scope adds the host ·
  nothing runs`. Key line: `Tab, Enter runs it · A adds to scope · Esc
  cancels` (50 cells, fits at 60 columns).
  The host goes through Target's scope path, which says `In scope ·
  <host>`; nothing runs and the form stays open, and reviewing again finds
  the host in scope.

## Selectable output and result rows (playtest A5 + F1, 2026-12-12)

**As built.** The lower pane is no longer a plain paragraph.

- **Text selection (Output and Results).** The Render view's selection
  model (`render_view/select.rs`, now over a small `Lines` trait) runs over
  this pane's lines: press places the caret, drag selects (past the top or
  bottom edge the pane scrolls a row per event and keeps scrolling while
  held), double press selects the word, triple press the line.
  `Shift`+arrows / `Home` / `End` extend it from the keyboard, `ctrl+a`
  (`editor.select_all`, bound in `[jobs]`) selects every line, `Esc` drops
  the selection. Copy (`editor.copy`, the global `ctrl+c`) copies **what
  is shown** (control bytes as their `\xNN` escapes, lines joined with a
  line break; a wrapped line is one line) and says `Copied N ch (as
  shown)`. The selection is drawn with the theme's selection style. Only
  the lines on screen are laid out for a gesture or a frame; a running
  job's scrollback dropping its oldest lines moves the selection with the
  text. In Results the selectable text is the result rows; the head lines
  above them (the import summary, the count, a parser error) are not.
- **Result rows (Results).** Every result is a row: click moves the cursor
  to it, `↑`/`↓`, `j`/`k`, PgUp/PgDn, Home/End walk it (the wheel scrolls
  without moving it). The cursor row takes the list selection style. With
  nothing selected, Copy copies the cursor row's text.
- **Rows that name a URL** (an ffuf hit; a TLS result as
  `https://host[:port]/`): `Enter`, a double click and Send to Recast
  (`recast.send_to`) open a preloaded Recast tab; Send to Ritual
  (`ritual.send_to`) a Ritual one; **nothing is sent** (rule 9). The
  request is built by the same builder as Target's discovered URLs
  (`tools::target::plain_request`: `UrlSpot` + plain `GET`); a Jobs row has
  no asset host, so the connection goes to the URL's own host and the L7
  session-template picker (which is keyed by an asset host) is not offered.
  Copy URL (`message.copy_url`) copies the URL. On a job imported into
  the Map (or whose results were filed there, F4), `Enter` on a row with no
  URL is still `[ Show in Map ]`.
- **Menu** (right click in the lower pane, or the menu key with it
  focused): Results: *Send to Recast*, *Send to Ritual* (disabled: `this
  row has no URL`), —, *Copy row* / *Copy selection*, *Copy URL*, *Select
  all*, —, then the job's rows as before. Output: *Copy selection*
  (disabled: `select text first`), *Select all*, —, the job's rows. A
  right click on a result row moves the cursor there first.
- **Status hints** with the cursor on a URL row and the lower pane
  focused: `recast`, `ritual`, `copy row`, `again`.

| Do | Keys | Mouse |
|---|---|---|
| Select text | `Shift`+arrows, `Home`/`End`; `ctrl+a` all | drag; double / triple click |
| Copy the selection (else the cursor row) | `ctrl+c` | menu |
| Move the result cursor | `↑`/`↓`, `j`/`k`, PgUp/PgDn, Home/End | click a row |
| Open a URL row in Recast (never sends) | `Enter`, `ctrl+r` | double click, menu |
| Open a URL row in Ritual | `ctrl+i` / `alt+i` | menu |
| Copy URL | palette, menu | menu |

No new action: every row above is an existing `Action` with its existing
default, except `editor.select_all` gaining a `[jobs]` binding with the
chord it has in `[editor]` (listed in `keybindings.md` §3.11).

Not done here: the session-template picker for Jobs rows, Send to Recast
for SMB rows (they name no URL). Search in the output is the next section.

## Find in the output and the results (playtest F2, 2026-12-13)

**As built.** "Job results are searchable." `nav.search` (`/`) opens a
one-row field at the foot of the lower pane; it searches whichever view is
up, Output or Results, and stays open when the view or the job changes.

```
─ Output ─────────────────────────────────── Output | Results ─
 ffuf · https://app.test/FUZZ · done 12s
 $ ffuf -u https://app.test/FUZZ -w /lists/common.txt
 admin [Status: 200, Size: 1234]
 login [Status: 302, Size: 0]
 Find › status▏                                   1 of 2  ‹  ›  ×
```

- **Matching** is incremental (every keystroke), without regard to case,
  plain text (no pattern syntax), over the lines **as shown** (control
  bytes as their `\xNN` escapes), so what matches is what Copy copies.
- **Highlight.** Every match on screen takes the theme's search-hit style
  (`match` colours; underline and bold without colour). The current match
  is the text selection, so `ctrl+c` copies it and it reads as selected.
- **Count** at the right of the field: `3 of 17`, `17 matches` before a
  first step, `no match` in the warning colour, `10,000+` when the scan
  stopped at its bound.
- **Next / previous** (`jobs.find_next`, `jobs.find_prev`): in the field
  `Enter` and `↓` go on, `↑` goes back; the `›` `‹` buttons; the pane's
  menu; the palette. The walk wraps. In Output the pane scrolls so the
  match is near the top (and stops following); in Results the row cursor
  goes to the match's row. With the field closed either action opens it.
- **Leaving.** `Esc` in the field (or `×`, `jobs.find_close`) closes it and
  drops the highlights. `Tab` or a click in the text gives the keys back to
  the pane and keeps the field and its matches; `/` or a click on the field
  takes them again (the text selected, so typing replaces it). `Esc` in the
  pane first drops a selection, then closes the field.
- **Bounded.** The pane keeps at most 5,000 lines. A scan runs when the
  text or the lines change (a running job's new lines are counted as they
  arrive), never per frame, reads at most 4,000,000 characters and keeps at
  most 10,000 matches; a frame looks for matches only in the rows it draws.
  Nothing is read from disk and nothing blocks: 5,000 lines of 200
  characters are searched per keystroke within the test's CPU budget.
- Under 3 text rows the field is not drawn (the pane is too small).
- The search covers the lines the pane keeps; the note `earlier lines` above
  them says when a long job has more in its stored transcript.

| Do | Keys | Mouse |
|---|---|---|
| Open find / take the field again | `/` | menu `Find…`, click the field |
| Next / previous match | `Enter`, `↓` / `↑` (in the field) | `›` / `‹`, menu |
| Close | `Esc` | `×` |

### Tree schema (rule 10)

```text
Pane "Output" | "Results"                                    #jobs/lower
├─ … lines / result rows (as before; Origin::Target text)
└─ Search "Find"                                             #jobs/lower/find
   ├─ TextInput (the user's text)        {nav.search focuses} #jobs/lower/find/text
   ├─ Status "3 of 17" | "no match" (live)                   #jobs/lower/find/count
   ├─ Button "‹" {jobs.find_prev}                            …/prev
   ├─ Button "›" {jobs.find_next}                            …/next
   └─ Button "×" {jobs.find_close}                           …/close
Match ranges are state on the lines (search-hit), the current one is the
pane's selection. All four actions: sends nothing, writes nothing; agent
exposure: Free (read-only navigation).
```

The field holds the user's own text. The lines it searches are tool
output (untrusted, drawn escaped as before); a match changes their style
only.

## 12. By host [JB]

Design round: `docs/design/jobs-layouts.md`, layout B. Code:
`tools/jobs/hosts.rs` (grouping), `sections.rs`, `page.rs`, `requests.rs`;
the Scanner's side is `tools/scanner/feed.rs`. No key is new: every action
below is an id in `keybindings.md` §3.11.

```
 Jobs · by host        │ ● Running now  nmap 10.0.0.7 48% · Reflected XSS a.example   +1
 ← Places              │━ ▸ 10.0.0.7 · 3 jobs · 1 running ━━━━━━━━│─ Output · nmap ────────
 + Run a tool          │ ▸ ● nmap 10.0.0.7            running     │ Output  Results
                       │     48% service versions · ETA 0:48      │ $ nmap -sV …
 ▸ 10.0.0.7      ● 3   │     [ Stop ]                             │ …
   a.example       2   │                                          │
   Several hosts   1   │   ✓ ffuf: common paths       done 13:34  │
   No host         1   │     new   200 /admin                     │
                       │     known 200 /login                     │
 Passive checks 4 ›    │     [ Run again… ] [ Show in Map ]       │
```

### 12.1 The hosts page

The left bar's page while Jobs › tools shows (`side_page`, as in Recast and
the Map): `← Places`, `+ Run a tool`, the hosts, and one line for the
passive checks' issues, which opens the Scans view. Each host shows its count
and `●` while something runs there. Newest activity first; **Several hosts**
(a job whose targets name more than one host, or a range) and **No host** (a
job with no target) come last and only exist when they hold something. A host
name is target-controlled text: escaped, clipped, never a key of a node.

The page is chrome, so nothing depends on it (rule 11): without it the
pane's rule carries `‹`, `›` and `+ Run a tool`, and `{jobs.host_next}` /
`{jobs.host_prev}` step the host either way.

### 12.2 Running now

One line above both panes while anything runs and the view has at least 8
rows: every running job and scan on every host, one entry each. An entry goes
to its job and picks its host. What does not fit is `+N`, which is
`{jobs.next_running}`: it steps to the next running one.

### 12.3 Sections

A job or a scan is a section: a title (state glyph, name, what of the host it
ran on, state and time), then what it has to say:

- **running**: percent, phase and ETA. nmap gives them because the run now
  has `-v --stats-every 2s -oX <file>`; ffuf as before.
- **failed**: the last line of stderr, and the signal when one ended the tool;
  `not installed` and the time limit are said as such.
- output or results cut at a cap say so, with how many were left out.
- **done**: up to 8 results in the selected section, 3 in the others, each marked `new` or `known`. `known` means an
  earlier job or import already had it. No mark means HEXE cannot tell. A
  link opens the rest.
- **a scan**: its issues (at most 50 kept) and the requests it sent. One held
  up by a refused upstream proxy login says `paused` and why.
- the selected one: its buttons (Stop, Run again…, Copy command, Show in Map or
  Traffic).

Running ones come first, then the chosen sort (`jobs.sort.*`, palette only:
there are no headings to click). A job that cannot run again because its
command held a secret opens the form with its tool and target, as before.

From 110 cells the output stands beside the sections. Below that the pane
with the focus has the view: `Enter` opens the selected section (results when
a finished job has some, else its output), `Esc` or `‹ Jobs` goes back.
`Tab` goes hosts page, sections, output.

### 12.4 Run again asks

*Run again* on a scan asks first: the check, the target, at most how many
requests it sends, that the target is not in scope when that is so, and that it becomes a new
scan. The scope is checked after
the yes, by the same code as before; an excluded target is refused without
the question. A tool's *Run again* already asked; it now also says that the
old job and its output stay. While an upstream proxy is set, that question
says that the tool does not use it (`upstream-proxy.md` §6); a scan's does not,
because HEXE sends a scan itself, through the proxy.

The line *Waiting for you* (`no-dashboard.md`) opens the newest job the last
end stopped, on its host. The hosts page marks every host with a stopped job
(`■N`, cancelled ones too: a clean close stores a running job as cancelled).

### 12.5 A scan's requests

With a scan selected the second pane lists the requests it sent, read from
Traffic by the scan's session (at most 500, off the UI thread). `Enter` or a
double click shows one in Traffic. Evidence, the diff and *Create finding*
stay in the Scans view, one button away.

### 12.6 Not here

- After a restart an earlier scan is still listed with its issue count and its
  requests, but not its issues' names: `<project>/scanner/issues.jsonl` holds
  them, the Scans list does not read them back yet (item E4 of the design).
- The six nmap **service actions** still write XML to stdout: no phase line,
  raw XML as output.

### Tutorial checklist: by host [JB]
- Main tutorial:  none (no tutorial step runs an external tool: the example project refuses them)
- First visit:    the `jobs` tour card says that jobs and scans are grouped by host
- Live tip:       none
- Practice:       none
- Last card/help: none (help and the palette list the new actions; no new chord)
- Data and test:  not needed; tests in `tools/jobs/{hosts,sections}.rs` and `tools/jobs/tests/`

## Tree schema: the Tools view [ST5, built]

The Jobs lens's Tools view as a semantic tree (`docs/arch/semantic-tree.md`,
D13, WP-T5; builder `crates/hexe-tui/src/tools/jobs/tree.rs`, pinned by the
`tree__jobs__<scenario>` snapshots in `tools/jobs/tests/snapshots/` and the
captures `docs/design/captures/tree__jobs__tools-<state>.txt`). Ported as
the view is (user, 2026-12-17). The Scans view (the Scanner) is not
ported yet and keeps the `Opaque` shim. Keys after `#`, actions in `{}`
(`agent=read` marks the only agent-exposed ones), `«…»` is text a tool, a
target or the browser's traffic wrote (`Origin::Target`). Size-independent:
the columns a narrow table drops and the strip segments it sheds are
layout.

```text
Window "HEXE"                                                       #root
└─ Lens(jobs) "Jobs"                                                #jobs
   └─ TabPanel "Tools" ctx=jobs {jobs.new}                          #tools
      ├─ Region "Jobs" = "2 running"                                #table   [JB]
      │  ├─ List "Running now"                                      #running   (while something runs)
      │  │  ├─ ListItem "Running" = «nmap 10.0.0.7 48%» [busy] {mouse.jobs_go_job | mouse.jobs_go_scan (agent=read)}   #job:6, #scan:<id>
      │  │  └─ Button "Next running" {jobs.next_running (agent=read)}   #more
      │  ├─ Group "Host" = «10.0.0.7» — "3 jobs · 1 running"        #host
      │  │  └─ Button "Previous host" {jobs.host_prev} · "Next host" {jobs.host_next} (agent=read)   #prev, #next   (two hosts or more)
      │  ├─ Button "Run a tool" {jobs.new}                          #run
      │  ├─ Status "Browser" = «● segments» → Button "Refused hosts" {browser.refused_hosts}, Button "Close" {browser.close}   #browser
      │  │    (Alert "Browser" = why it cannot run, when it cannot)
      │  └─ List "Jobs" ctx=list count={n, first on screen} [focusable, focused?]   #rows   (at most 60 described)
      │     ├─ ListItem "Job #5" | "Scan #2" = «nmap 10.0.0.7» — "running · 13:40" [selected?, busy?]   #job:5, #scan:<id>
      │     │  ├─ Status "Progress" = "48% service versions · ETA 0:48"
      │     │  ├─ Paragraph "Note" = «why it failed, what it sent»
      │     │  ├─ Paragraph "Issue" = «issue name» — severity
      │     │  ├─ List "Results" → ListItem "Result" = «result line» — "new" | "known"? {mouse.jobs_go_result (agent=read)}   #result-list/ordinal:i
      │     │  ├─ Button "Open" = "all 37 results" {…(agent=read)}   #results, #output
      │     │  └─ Button "Stop" | "Run again…" | "Copy command" | "Show in Map" | "Show in Traffic" | …   #stop, #again, #copy, #map, #traffic, …
      │     └─ Paragraph "Empty" = "No jobs yet"                    #empty
      ├─ Region "Requests" [focusable, focused?]                    #lower   (a scan is selected)
      │  ├─ Button "Jobs" {nav.cancel}                              #back
      │  └─ List "Requests" count={n, first drawn} → ListItem "#812" = «GET /search?q=…» — "200" [selected: the cursor] {pivot: show in Traffic}   #requests/history:812
      ├─ Region "Output" | "Results" [focusable, focused?]          #lower
      │  ├─ TabList "View" → Tab "Output" {jobs.output (agent=read)} | Tab "Results" {jobs.results (agent=read)} [selected]   #view/output, #view/results
      │  ├─ Label "Job" = «#5 nmap · running · target»              #about
      │  ├─ Code "Command" = «the exact command»                     #command
      │  ├─ Log "Output" = «last line» count=lines                  #output     (Output)
      │  ├─ List "Results" count={results, first drawn} → ListItem "Result" = «result line» [selected: the cursor]   #results/ordinal:i   (Results; at most 256 described)
      │  ├─ Button "Show in Map" {jobs.show_in_services}            #show-in-map   (Results, a job filed in the Map)
      │  ├─ Group "Find"                                            #find   (playtest F2, while open)
      │  │  ├─ Button "Find" = «text» {nav.search (agent=read)}     #field
      │  │  │    (TextInput "Find" [focused] ctx=text_input while typed)
      │  │  ├─ Status "Matches" = "3 of 17" | "no match"            #count
      │  │  └─ Button "Previous match" {jobs.find_prev} · "Next match" {jobs.find_next} · "Close find" {jobs.find_close} (agent=read)   #prev, #next, #close
      │  └─ Paragraph "Empty" = "No job selected"                   #empty
      ├─ Dialog "Run a tool" [modal, focused] ctx=text_input        #form
      │  ├─ Paragraph "Note" = «the job being retyped»              #note
      │  ├─ Field(choice) "Tool" = «nmap» → ListBoxOption "Tool" = «id» — "not installed"? [selected] {mouse.jobs_tool}   #tool/<id>
      │  ├─ Field(text) "Target" = «typed» {mouse.jobs_field}         #target
      │  ├─ Field(path) "Wordlist" = «typed» — «last Tab's names»? {mouse.jobs_field, field.complete}   #wordlist   (ffuf; rule 12)
      │  ├─ Field(bool) "All sources" = on|off {mouse.jobs_check}   #sources   (subfinder)
      │  ├─ Alert "Error" = «why Review refused»                    #error
      │  └─ Toolbar "Buttons" → Button "Review" {nav.confirm (primary)} · Button "Cancel" {nav.cancel}   #buttons/review, #buttons/cancel
      └─ Dialog "Edit command" [modal, focused] ctx=text_input      #edit   (PT-G2.3; its fields are map.md §26.1's, drawn by the Map's module)
```

The focused pane's node (the table's `List`, the lower `Region`), the find
field while typed in, or an open dialog is the focus, so the chain is the
view's own: `list · jobs` (table), `jobs` (Output / Results), `text_input ·
jobs` (find typed in, the form, Edit command). A test over every tree
scenario pins chain-from-tree = the view's own chain and every chord's
dispatched action = the keymap's.

**Keys.** Jobs are keyed by their id (`NodeKey::Job`), so a row keeps its
id as jobs arrive above it; results have no id and are `Ordinal`s of the
shown job's results; a form's tool chip is its tool id.

**The hosts page** hangs under the left bar, not under this view: List "Hosts"
of ListItems = «host» — "3 jobs · 1 running" {mouse.jobs_host}, keyed by a
hash of the name; `← Places` {jobs.places}, `Run a tool` {jobs.new}, and
"Passive checks" when they found something.

**Agent exposure** (`Read`): Output | Results, focusing the find field
and find next / previous / close, going to a job, a host or a result.
**Never**: every button of a section (Stop, Run again, Copy command, Show
in …), Run a tool, the browser's
buttons, Show in Map, the form's controls and its buttons (a run always
ends in the run confirm, which is outside the agent surface).

**Mouse (ST5).** Every click region the view draws is placed as its node
(`HitMap::place_node`, rule 10): Run a tool, the strip's buttons, the view
tabs, Show in Map, the find row and the form's controls press their
node's action as the tree resolves it; result rows and panes keep the
press they had (the result cursor, focus) as their node's gesture. The
jobs table and its `Table` role went with [JB]; sections keep
`HitTarget::Row` beside their node. The Output log and the result rows are still drawn by the view
(no log role yet).

**Wordlist completion (rule 12, 2026-12-20).** The wordlist is a
`Field(Path)`: `Tab` on it completes the path (the role's
`field.complete`, asked off the UI thread; the longest common prefix is
typed, several names show on the help line until the next edit); a Tab
that would change nothing (empty, no match, nothing more to add) moves to
the next field as before. While it has focus the keys line reads `Enter
shows the command · Tab completes · Esc cancels`. The focused field is
`FOCUSED` in the tree (beside `SELECTED`) so the dispatcher reaches its
role's key. The target stays `Field(text)` (a host, URL or CIDR).

### Tutorial checklist: wordlist Tab completion (rule 12, 2026-12-20)
- Main tutorial:  none (no tutorial step runs an external tool: the example project refuses them)
- First visit:    none
- Live tip:       none (the keys line says `Tab completes` while the wordlist has focus)
- Practice:       none
- Last card/help: none (help lists `Complete path` on `Tab` for the focused path field; no new chord)
- Data and test:  not needed; tests `tools/jobs/tests.rs` (`tab_completes_the_wordlist_path`), `testkit/capture/vocabulary.rs`

### Tutorial checklist: the Tools view's tree (ST5, 2026-12-19)
- Main tutorial:  none (no new behaviour; the view is the same on screen and under the keys)
- First visit:    none
- Live tip:       none
- Practice:       none
- Last card/help: none (help and the palette group the Tools keys by node: `Jobs · Tools`, from the same bindings)
- Data and test:  not needed; tests `tools/jobs/tests/tree_tests.rs` (tree snapshots per scenario, chain and key parity, every click region a node, a tab click through its node)

## Tutorial checklist
- Main tutorial:  none (no tutorial step runs an external tool: the example
  project refuses them, so there is no output or result to select)
- First visit:    none
- Live tip:       none
- Practice:       none
- Last card/help: none (the keys are in the help overlay through `[jobs]`)
- Data and test:  not needed

### Tutorial checklist: find in the output (playtest F2, 2026-12-13)
- Main tutorial:  none (no tutorial step runs an external tool, so there is no output to search)
- First visit:    none
- Live tip:       none
- Practice:       none
- Last card/help: none (`/` is `nav.search`, already listed; the help overlay shows it for `[jobs]`)
- Data and test:  not needed


### Tutorial checklist: job results into the Map (playtest F4, 2026-12-14)
- Main tutorial:  none (no tutorial step runs an external tool: the example project refuses them)
- First visit:    none
- Live tip:       none
- Practice:       none
- Last card/help: none (`jobs.show_in_services` is in the palette, the row menu and the help overlay's `[jobs]`; no new action)
- Data and test:  not needed

### Tutorial checklist: subfinder's All sources checkbox (PT-G2.2, 2026-12-15)
- Main tutorial:  none (no tutorial step runs an external tool: the example project refuses them)
- First visit:    none
- Live tip:       none (the row's own label says `slower`; the help line explains `-all` while it has focus)
- Practice:       none
- Last card/help: none (no new bindable action; `Space` ticks as every checkbox does)
- Data and test:  not needed; regression `tools/jobs/form.rs` (`subfinder_all_sources_is_a_checkbox_ticked_by_default`), `tools/jobs/tests.rs` (`g22_*`, snapshots at 80×24 and 160×45), core `tools/subfinder.rs`

### Tutorial checklist: Edit command on Run a tool, run from here (PT-G2.3, F3, 2026-12-15)
- Main tutorial:  none (no tutorial step runs an external tool: the example project refuses them)
- First visit:    none (the `edit-command` tour of `map.md` §26 shows over the Jobs dialog too: the Jobs panel hosts the card over its modal)
- Live tip:       none (the `edit-command` tip of §26 is the same dialog's)
- Practice:       none
- Last card/help: none (`jobs.run_from_here` is in the palette, the Results row menu and the help overlay's `[jobs]`; the dialog's actions are §26's)
- Data and test:  not needed; regression core `actions/forms/tests.rs` (forms preview the adapters' commands, proptests), `actions/tests/f3.rs` (`{path}`, proptests), `tools/jobs/tests/g23.rs` (preview = confirm, F3 menu, snapshots at 80×24 and 160×45), `tools/target/tests/g2.rs` (H2 and F3 dialogs)
