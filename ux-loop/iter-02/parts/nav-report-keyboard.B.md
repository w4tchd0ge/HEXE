# Navigation report: keyboard, group B (session kbB2), iter-02

Sections: Map lens, Findings lens, Signals lens, Jobs lens, Dashboard, Extensions and plugin tabs.
Default start 120x40 (`--example`) unless noted. "Way back" = to the Traffic list as shown after start.
Totals (82 ids): **yes 55 · partial 1 · no 1 · n/a 25**.

Discovery key: **hint** = visible on screen (status line, empty state, menu row, highlighted menu letter), **help** = `?` overlay,
**palette** = found by searching `Ctrl+P`, **guess** = guessed, **trial** = trial and error.
Universal way back: `Esc` (once per open overlay) then `Ctrl+G` `t` (2 actions). It worked from every surface reached.
Action counts are from a fresh launch; `text:…` counts as 1 action.

## 1. Summary table

| id | reached | actions | discovery | way back | 80x24 ok |
|---|---|---|---|---|---|
| map-lens | yes | 2 | hint (`^G go to`, Go to menu letter `M` underlined) | yes, 2 | yes |
| map-surface-tree | yes | 2 | hint | yes, 2 | yes (stray `▀` column with peek, F-KB-18) |
| map-surface-empty | yes (filter-empty) | 4 | hint (`/ filter…` in context line) | yes, 3 (`x`, Ctrl+G t) | not rechecked |
| map-card-host | yes | 2 | hint (card shown on arrival) | yes, 2 | yes (via peek) |
| map-card-service | yes | 3 | trial | yes, 2 | yes (peek) |
| map-card-path | yes | 9 | trial | yes, 2 | yes (peek, Enter opens full card) |
| map-card-param | yes | 13 | trial (Tab into card, ↓↓, Enter) | yes, 3 (Esc, Ctrl+G t) | yes (header cramped, F-KB-20) |
| map-peek | yes (80x24) | 4 | hint (`v close peek` after; help `v Peek the Map card`) | yes, 3 | n/a (only <100) |
| map-urls | yes | 8 | trial (node menu row `Show discovered URLs`) | yes, 3 | yes |
| map-node-menu | yes | 4 | palette/help (`Shift+F10`); no status-line hint | yes, 3 | yes (`▾ 4 more`) |
| map-run-submenu | yes | 11 | trial (node menu `Run ▸`, →) | yes, 4 | not rechecked |
| map-run-confirm | n/a | – | no tool installed | – | – |
| map-run-info | yes | 12 | trial (Enter on `not installed` row) | yes, 4 | not rechecked |
| map-wordlist-picker | n/a | – | ffuf not installed | – | – |
| map-edit-command | n/a | – | no tool installed | – | – |
| map-scan-nmap | yes | 3 | help (`n Scan with nmap…`); Space menu row has no letter | yes, 3 | yes |
| map-rescan-menu | n/a | – | no host scanned (nmap missing) | – | – |
| map-run-on-shown | n/a | – | needs installed tool | – | – |
| map-origins-dialog | n/a | – | example has a single origin | – | – |
| map-import-scan | yes | 3 | palette (`Import scan… i`) / help | yes, 3 | yes |
| map-also-scope | n/a | – | needs installed tool | – | – |
| map-out-of-scope-confirm | n/a | – | needs installed tool | – | – |
| map-cred-picker | n/a | – | needs nxc + stored credential | – | – |
| map-session-ffuf | n/a | – | ffuf not installed | – | – |
| map-scope | yes | 5 | palette/help (`Open view menu Alt+V`), then view menu row | yes, 2 | yes (Include heading missing, F-KB-03) |
| map-scope-rule-form | yes | 6 | hint (`a include`) | yes, 3 | yes |
| map-scope-import | yes | 3 | palette (`Target: Import scope rules`, no key) | yes, 3 | yes |
| map-scope-remove-confirm | yes | 6 | hint (`Del remove`) | yes, 3 | yes |
| map-scope-start-confirm | yes | 10 | trial (remove all rules, back to surface, `a`) | yes, 3 | not rechecked |
| map-creds | yes | 6 | palette/help (Alt+V), view menu row | yes, 2 | yes |
| map-cred-form | n/a | – | keychain unavailable (no D-Bus); `a` and palette `Add credential…` now refuse with an explanation instead of opening the form | – | – |
| map-cred-delete | n/a | – | keychain unavailable, no credential can exist | – | – |
| findings-lens | yes | 2 | hint (Go to menu letter `F`) | yes, 2 | yes |
| findings-list | yes | 3 | hint (empty state `n starts a blank one`) | yes, 2 | yes |
| findings-detail | yes | 3 | hint | yes, 2 | yes (choices cut, F-KB-19) |
| findings-viewer | yes | 5 | trial (Enter on Evidence row; status `Enter open`) | yes, 2 | yes |
| findings-cvss-edit | yes | 7 | hint (`Enter sets one`) | yes, 3 | not rechecked |
| findings-status-menu | yes | 6 | hint (`Enter menu`) | yes, 3 | not rechecked |
| findings-duplicates-menu | partial | 9 | hint (`m merge` on a Notice row) | yes, 3 | – |
| findings-list-menu | yes | 6 | palette/help (Shift+F10) | yes, 3 | not rechecked |
| findings-header-menu | yes | 6 | hint (list menu row `Columns and sort… Shift+F6`) | yes, 3 | yes |
| findings-export | yes | 9 | trial (list menu row) | yes, 3 | not rechecked |
| findings-import | yes | 8 | trial (list menu row) | yes, 3 | not rechecked |
| findings-merge-confirm | yes | 5 | hint (`m merge`) | yes, 3 | not rechecked |
| findings-delete-confirm | yes | 6 | palette/menu (`Delete finding… Del`) | yes, 3 | not rechecked |
| findings-evidence-remove | yes | 7 | hint (`Del remove` on Evidence row) | yes, 3 | not rechecked |
| signals-lens | yes | 2 | hint (Go to letter `S`) | yes, 2 | yes |
| oracle-off | yes | 2 | hint | yes, 2 | yes |
| oracle-consent | n/a | – | turning Oracle on needs Settings + restart and a server | – | – |
| oracle-new-client-confirm | n/a | – | Oracle not running | – | – |
| oracle-interactions | n/a | – | Oracle not running | – | – |
| oracle-interaction-detail | n/a | – | Oracle not running | – | – |
| oracle-payloads-field | n/a | – | Oracle not running | – | – |
| oracle-row-menu | n/a | – | Oracle not running | – | – |
| canary-workbench | yes | 5 (or 1 with `Alt+Shift+M`) | palette/help (Alt+V), view menu row | yes, 2 | yes |
| canary-new | yes | 6 | hint (`n makes one`, `n new`) | yes, 3 | yes |
| canary-rename | yes | 8 | menu row (`Rename canary F2`); not in status hints | yes, 3 | not rechecked |
| canary-delete | yes | 8 | menu row (`Del`) | yes, 3 | not rechecked |
| canary-hit-detail | yes | ~33 | trial (type token into Recast request, cast, `Alt+Shift+M`, Tab Tab ↓) | yes, 2 | not rechecked |
| canary-menu | yes | 8 | palette/help (Shift+F10) | yes, 3 | not rechecked |
| jobs-lens | yes | 2 | hint (Go to letter `J`) | yes, 2 | yes |
| jobs-tools | yes | 2 | hint | yes, 2 | yes |
| jobs-results | n/a | – | no finished job (no tool installed) | – | – |
| jobs-run-form | yes (non-example project) | 6 (`start --no-example`, Enter, Esc lens note, Ctrl+G, j, n) | hint (empty state says `In your own project n runs one`) | yes, 3 | not rechecked |
| jobs-run-confirm | n/a | – | no tool installed | – | – |
| jobs-cancel-confirm | n/a | – | no job can run | – | – |
| browser-confirm | n/a | – | `HEXE's browser cannot start` | – | – |
| browser-strip | n/a | – | browser cannot start | – | – |
| browser-refused-hosts | n/a | – | browser not open | – | – |
| browser-reset-confirm | yes | 6 | palette | yes, 3 | not rechecked |
| scans-tasks | yes | 5 (or 1 with `Alt+Shift+S`) | palette/help (Alt+V), view menu row | yes, 2 | yes |
| scans-issue-detail | yes | ~26 | trial (run a reflecting check, `Alt+Shift+S`, Tab, ↓) | yes, 2 | yes |
| scans-task-menu | yes | ~25 | palette/help (Shift+F10) | yes, 3 | not rechecked |
| scans-rerun-form | yes | ~25 | menu row (`Shift+R`) | yes, 3 | yes |
| scans-cancel-confirm | n/a | – | loopback scans finish in under a second | – | – |
| dashboard | yes | 2 | palette (`Go to Dashboard (tool 1) · l in Space menu`) | yes, 2 | yes |
| extensions | yes | 2 | hint (Go to letter `x` underlined) | yes, 2 | yes |
| extensions-row-menu | yes | 4 | palette/help (Shift+F10) | yes, 3 | not rechecked |
| extensions-operations | yes | 3 | hint (`l loads plugins`; `ops` row in Details) | yes, 2 | yes |
| plugin-tab | yes | 13 | trial (Go to menu › Plugins › `◇ Hosts seen`, no letter) | yes, 2 | yes |
| plugin-actions-menu | yes | 14 | palette/help (Shift+F10) | yes, 3 | not rechecked |
| plugin-row-menu | no | 3 strategies | demo view stays `0 rows`; proxied curl returned 403 and added no row | – | – |

## 2. Path per surface (from `harness log`)

Map (fresh `start --cols 120 --rows 40`):
- map-lens / tree / card-host: `key ctrl+g` · `key m`. The Go to menu letters are now underlined, so `m` was visible.
- map-card-service: + `key down`. map-card-path: + `key down`×7 (on `export GET ?fmt ?from`).
- map-card-param: … · `key tab` · `key down down` · `key enter`. Esc goes back to the path card.
- map-node-menu: on a tree row `key shift+f10` (the Map status line shows no menu key).
- map-run-submenu / run-info: on `9001 http`: `key shift+f10` · `key down`×6 · `key right` · `key enter`. The submenu now lists only `ffuf: common paths` and `ffuf: raft-small directories`.
- map-urls: on the service `key shift+f10` · `key end up up` · `key enter`.
- map-surface-empty: `key /` · `key 'text:zzzz'` → `1 host hidden by the filter / edit · x clear filters` appears while typing.
- map-scan-nmap: `key n` (from help, section "Services"); map-import-scan: palette `text:import scan` showed `i`, then `key i`.
- map-scope: first tried the `▾` chip with Tab/→ (no effect, same as iter-01). Palette `text:view menu` → `Navigation: Open view menu Alt+V`. Then `key alt+v` · `key down` · `key enter`. Help also lists it (`Global · Navigation · Open view menu Alt+V`).
- map-scope-rule-form `key a`; remove-confirm `key del`; scope-import: `i` and Tab did nothing; the Space menu (Alt+;) has no row for it; palette `text:import scope` · `key enter`.
- map-scope-start-confirm: `key del` `key y` · `key alt+v enter` · `key a`.
- map-creds: `key alt+v down down enter`. `a` → status toast `! Can't add a credential: no D-Bus session bus`; palette `Add credential… a` does the same.
- map-peek (80x24): `key ctrl+g m down v`.

Findings: `key ctrl+g f` (empty state) · `key n` (detail, title in edit) · `key 'text:XSS' enter` · `key down` · `key enter` (status menu) · `key esc down down enter` (CVSS pickers, no value set) · `key esc shift+tab shift+f10` (list menu) · `key esc shift+f6` (header menu) · `key esc shift+f10 end up enter` (export) · `key esc shift+f10 end enter` (import) · `key esc del` (`Delete F-1?`). Evidence: from Traffic `key alt+f alt+f alt+F` · `key tab` · `key m` (`Merge evidence into F-2?`). Third finding: `key esc ctrl+g t alt+f alt+F m` → still `Merge … into F-2?`; `key shift+f10` in detail offers only `Merge evidence into F-2… m`; `key esc home down m` → `Merge evidence into F-1?`. Viewer: `key esc end enter`. Evidence remove: `key shift+tab del`.

Signals: `key ctrl+g s` (Oracle off; text explains Settings + restart). Canary: `key alt+v down enter` · `key n` · `key 'text:tok1' enter` · `key f2` (rename line) · `key esc del` (delete) · `key esc shift+f10` (menu). Hit: `key esc ctrl+g t ctrl+r alt+R` · `key home right×14 'text:cnry_…'` · `key ctrl+space` · `key alt+M` · `key tab tab down`.

Jobs: `key ctrl+g j` (empty state explains tools are unavailable in the example). Run form: `start --no-example` · `key enter` (Temporary project) · `key esc` (lens default note) · `key ctrl+g j` · `key n`. Scans: `key alt+v down enter`. Scan: `key ctrl+g t ctrl+r alt+R f9` · `key tab enter` · `key down×8 right` · `key end up up up enter` (Reflected input: unencoded syntax…) · `key esc` (still in INSERTION) · `key alt+S` · `key shift+f10` (task menu) · `key esc R` (rerun form) · `key esc tab down` (issue detail). Browser: palette `text:browser` · `key down down down enter` (reset confirm); `Open HEXE's browser…` → `! HEXE's browser cannot start`.

Dashboard: Go to menu has no Dashboard row. Palette `dashboard` showed `l in Space menu`. `key space` · `key l`.

Extensions: `key ctrl+g x` · `key l` (3 plugins) · `key shift+f10` (row menu). Plugin tab: `key ctrl+g` · `key right` · `key down`×6 · `key enter` (`◇ Hosts seen`) · `key shift+f10` (actions menu, rows disabled `select a host`). Row menu: `curl -x <proxy> http://127.0.0.1:<demo>/` → 403, still `0 hosts, 0 requests`.

80x24 pass: replayed Map (tree, peek, node menu, URLs, scope, rule form, remove confirm, creds, scope import, nmap, import scan, path card, param card), Findings (list, detail, viewer, header menu), Signals (oracle off, canary new), Jobs (tools, scans, a scan run, rerun form, issue detail), Dashboard (Space `l`), Extensions (load), plugin tab. All reachable with the same keys.

## 3. Friction log

**F-KB-01** `hidden-affordance`: the new view menu (`Alt+V`) is not hinted where it is first needed. The Map surface status line lists `a include · e exclude · r run` but not `M-V views`; it appears only in other views (Credentials, Canaries, Scan tasks). `▾` cannot be reached with Tab/→. Found via palette.
```
 0 | Map ▾ surface  scope 1  creds   / filter…   in scope  1 │ 127.0.0.1
39 | 127.0.0.1 │ Intercept off    Enter open · ^G go to · F8 mode · a include · e exclude · r run · ^P palette · Space menu
```

**F-KB-02** `hidden-affordance`: in the Space menu the context section rows have no highlighted letter (`scan with nmap…`, `import scan…`, and `views…`, `modes…`, `variables…`, `hooks…`); the Go to menu row `◇ Hosts seen` has no letter either (→ then ↓×6).
```
36 |                                                                             Map
37 |                                                                             scan with nmap…
38 |                                                                             import scan…
```

**F-KB-03** `layout-break`: the Scope view's first render has no `Include (1)` heading (blank row, then the rule); it appears once a dialog opens. Seen at 120x40 and 80x24.
```
 2 | + Include  + Exclude  Edit  Remove  Import…  Export…
 3 |
 4 | ▸ [x] http 127.0.0.1 port 9003
 6 | Exclude (0)
```

**F-KB-04** `dead-end`: after removing the only scope rule (`0 rules`), the Map context line still says `in scope 1` and the host card `host · in scope`.
```
 0 | Map ▾ surface  scope  creds   / filter…     in scope  1 │ 127.0.0.1                                    host · in scope
```

**F-KB-05** `dead-end`: the Scope view with 0 rules is empty below the button row, no hint (unchanged).

**F-KB-06** `focus-unclear`: the Findings status menu opens at rows 10–16 on the list/detail border, seven rows below the Status row it belongs to.
```
 3 | … │ Status      [Draft] Confirmed  False positive  Fixed
10 |                                                 ┏━━━━━━━━━━━━━━━━━━━┓    empty · Enter writes it
11 |                                                 ┃▸ ✓ Draft          ┃ion empty · Enter writes it
```

**F-KB-07** `focus-unclear`: a new finding's Title is in edit mode with the placeholder not selected, so typing appends (`New findingXSS`, unchanged).

**F-KB-08** `focus-unclear`: `Alt+Shift+F` after creating a finding landed with the list focused the first time and the Detail focused the second time, so the next key goes to different panes.

**F-KB-09** `hidden-affordance`: with two `Possible duplicate` notices there is no duplicates list; `m` and the detail menu (`Merge evidence into F-2… m`) only offer the first. F-1 is reachable only by moving to the second Notice row and pressing `m`.
```
 2 | … │ Notice      Possible duplicate of F-2 (similar title, 100…
 3 | … │ Notice      Possible duplicate of F-1 (similar title, 100…
```

**F-KB-10** `hidden-affordance`: the Findings list menu starts with `No pivots here` followed by seven empty rows before the first action.
```
 8 |   ┃  No pivots here                                   ┃
 9 |   ┃                                                   ┃
…
16 |   ┃▸ New finding                                    n ┃
```

**F-KB-11** `hidden-affordance`: canary new/rename is still a bare bottom line with no Enter/Esc hint; the status line is empty of hints while it is open. `F2` rename is not in the Canaries status hints (only in the menu).
```
38 | New canary label: _
39 | Canaries │ Intercept off │ ◆ example
```

**F-KB-12** `focus-unclear` (colour-only): canary rows, Hits rows and scan Issues rows show the selected row only by a grey background (`bg=#444444`), no `▸`.

**F-KB-13** `inconsistent-binding`: the Scan tasks context menu is titled `request #21` and starts with `→ Send to Comparer` / `Related` pivots, though the selected thing is task #1.
```
 5 | ┏ request #21 ━━━━━━━━━━━━━━━━━━━━━━━━━━┓
 7 | ┃▸ → Send to Comparer                   ┃
14 | ┃  Open scan detail               Enter ┃
```

**F-KB-14** `focus-unclear`: after picking a check in the insertion dropdown (Enter starts it), the app stays in INSERTION mode; the scan runs but the next keys still drive insertion points until Esc.
```
39 | INSERTION  2/9 param.value                                     Tab next · Enter checks · s repeat · m mark · Esc leave
```

**F-KB-15** `dead-end`: toasts outlive their event and hide status hints: `Scanning… · Alt+Shift+S watches results` stays after the scan is done; `! Can't add a credential…` follows into Traffic; `Recording the example session…` replaces the Map/Findings hints on arrival.

**F-KB-16** `inconsistent-binding`: Dashboard has a lens chip (`Dashboard ▾`) like the other lenses but no row in the Go to menu; it is reachable only as `event log` (`Space` `l`) or from the palette.

**F-KB-17** `inconsistent-binding`: help still uses classic names (`Here: global > target > services > sitemap > list > map_tree`, sections `Site map`, `Services`); the palette shows `Settings: Settings: Browser`.

**F-KB-18** `layout-break`: at 80x24 with the peek open, a stray `▀` column sits at the right edge of the Map tree (unchanged).
```
 2 | ● ▼ 127.0.0.1                                                 20 ▄▄▄▄▄▄       ▀
```

**F-KB-19** `layout-break`: at 80x24 the finding detail cuts Status/Severity choices with no ellipsis (`[Draft] Confirmed`, `None [Info] Low  Medium`); at 120x40 the browser reset dialog cuts `…for this project are de…` (both unchanged).

**F-KB-20** `layout-break`: at 80x24 the param card rule has no gap before the line (`‹ GET /api/v1/export › from────`), and the context line shows a stray dash `creds –` while a card is open.

**F-KB-21** `dead-end`: the plugin `Hosts seen` view stays `0 rows` in the example project; a request through the proxy returned 403 and added nothing, so the plugin row menu can't be reached.

**F-KB-22** `focus-unclear` (colour-only): disabled menu rows are told apart by grey text only; `Edit` in the node menu is bold grey and looks almost like an enabled row.

## 4. Regressions (compared with `ux-loop/iter-01/parts/nav-report-keyboard.B.md`)

Worse:
- map-cred-form: yes (5) → n/a. Without a keychain the form no longer opens; the view and a toast explain why. This is a loss of reach but removes the old dead end.
- map-node-menu: 3 → 4 actions (same path; counted from the host row then a service row). No real change.
- canary-hit-detail: ~22 → ~33 actions, because this run counted each cursor move; the path is the same.
- New friction not seen in iter-01: Scope view missing `Include (1)` heading on first render (F-KB-03), stale `in scope 1` after the last rule is removed (F-KB-04), status menu placed away from its row (F-KB-06), task menu titled `request #N` (F-KB-13), INSERTION mode staying on after a scan starts (F-KB-14), empty block in the Findings list menu (F-KB-10).

Better:
- findings-header-menu: no → yes (list menu row `Columns and sort… Shift+F6`).
- findings-duplicates / merge: `m` now opens `Merge evidence into F-N?` instead of `Delete F-N now?`; the right duplicate is chosen by the Notice row (was partial with a misleading dialog, now partial but correct).
- Go to menu: every lens/tool row shows an underlined letter (F-KB-01 iter-01 fixed); `x` Extensions and `e` Settings no longer guessed.
- Space menu: most rows now show an underlined letter (`n` include, `w` in Traffic, `l` event log, …); context rows still don't (F-KB-02).
- View switching: `Alt+V` view menu exists (palette, help, some status lines); scope/creds/canary/scans no longer need a palette search by name (iter-01 F-KB-03 fixed).
- Map filter: `1 host hidden by the filter / edit · x clear filters` shows while typing (iter-01 F-KB-09 fixed).
- CVSS: Enter on the CVSS row opens the pickers without setting a score (iter-01 F-KB-14 fixed).
- Map card focus: after Tab the tree's `▸` turns grey and the card's `▸` is bold accent (iter-01 F-KB-05 improved).
- Credentials: `+ Add stays off until a keychain answers` is stated before any typing (iter-01 F-KB-10 fixed).
- Export dialog: the focused field label is bold accent (iter-01 F-KB-13 improved for Export).
- Traffic starts with row 20 selected, so `Ctrl+R` works without moving first (iter-01 F-KB-28 fixed).
- Node menu title is now the node (`127.0.0.1:9001`), not `Pivot · …` (iter-01 F-KB-04 partly fixed; still no status hint).
