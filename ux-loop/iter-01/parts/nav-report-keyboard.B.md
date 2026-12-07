# Navigation report: keyboard, group B (session kbB)

Sections: Map lens, Findings lens, Signals lens, Jobs lens, Dashboard, Extensions and plugin tabs.
Default start 120x40 (`--example`) unless noted. "Way back" = to the Traffic list as shown after start.
Totals (81 ids): **yes 54 · partial 1 · no 2 · n/a 24**.

Discovery key: **hint** = visible on screen (status line, empty state, menu row), **help** = `?` overlay,
**palette** = found by searching `Ctrl+P`, **guess** = guessed, **trial** = trial and error.
Universal way back: `Esc` (close any overlay) then `Ctrl+G t` (2 actions, plus 1 `Esc` per open overlay). It worked from every surface reached.

## 1. Summary table

| id | reached | actions | discovery | way back | 80x24 ok |
|---|---|---|---|---|---|
| map-lens | yes | 2 | palette (`m in Go to menu`), then Ctrl+G from palette `Open navigation menu` | yes, 2 | yes |
| map-surface-tree | yes | 2 | hint | yes, 2 | yes (stray `▀` column with peek, F-KB-25) |
| map-surface-empty | yes (filter-empty) | 5 | help (`/`) | yes, 3 (`x`, Ctrl+G t) | not rechecked |
| map-card-host | yes | 2 | hint (card shown on arrival) | yes, 2 | yes (via peek `v`) |
| map-card-service | yes | 3 | trial | yes, 2 | yes |
| map-card-path | yes | 9 | trial | yes, 2 | yes (peek, then Enter opens full card) |
| map-card-param | yes | 13 | trial (Tab into card, Enter on param row) | yes, 4 | yes |
| map-peek | yes (80x24) | 3 | hint (`v peek`) | yes, 3 | n/a (only <100) |
| map-urls | yes | 8 | trial (node menu row `Show discovered URLs`) | yes, 3 | yes (stays 2 columns, cramped) |
| map-node-menu | yes | 3 | palette (`Open context menu Shift+F10`) | yes, 3 | yes (scrolls, `▾ 1 more`) |
| map-run-submenu | yes | 11 | trial | yes, 4 | not rechecked |
| map-run-confirm | n/a | – | tools not installed | – | – |
| map-run-info | yes | 12 | trial (Enter on `not installed` row) | yes, 4 | not rechecked |
| map-wordlist-picker | n/a | – | ffuf not installed | – | – |
| map-edit-command | n/a | – | no tool installed | – | – |
| map-scan-nmap | yes | 3 | help (`n Scan with nmap…`) | yes, 3 | yes |
| map-rescan-menu | n/a | – | no host scanned before (nmap missing) | – | – |
| map-run-on-shown | n/a | – | needs installed tool | – | – |
| map-origins-dialog | n/a | – | example has a single origin | – | – |
| map-import-scan | yes | 5 | palette (`Import scan… i in Services`) | yes, 3 | yes |
| map-also-scope | n/a | – | needs installed tool | – | – |
| map-out-of-scope-confirm | n/a | – | needs installed tool | – | – |
| map-cred-picker | n/a | – | needs nxc + stored credential (keychain unavailable) | – | – |
| map-session-ffuf | n/a | – | ffuf not installed | – | – |
| map-scope | yes | 5 | palette (`Navigation: Show scope rules`, no key) | yes, 2 | yes |
| map-scope-rule-form | yes | 6 | hint (`a include`) | yes, 3 | yes |
| map-scope-import | yes | 5 | palette (`Import scope rules`) | yes, 3 | yes |
| map-scope-remove-confirm | yes | 6 | hint (`Del remove`) | yes, 3 | not rechecked |
| map-scope-start-confirm | yes | 11 | trial (remove all rules, `a` in the tree) | yes, 3 | not rechecked |
| map-creds | yes | 5 | palette (`Show credentials`) | yes, 2 | yes |
| map-cred-form | yes | 5 | palette (`Add credential…`) | yes, 3 | yes |
| map-cred-delete | n/a | – | keychain unavailable (no D-Bus), no credential can exist | – | – |
| findings-lens | yes | 2 | Go to menu (letter guessed `f`) | yes, 2 | yes |
| findings-list | yes | 3 | hint (empty state `n starts a blank one`) | yes, 2 | yes |
| findings-detail | yes | 3 | hint | yes, 2 | yes (choices truncated, F-KB-26) |
| findings-viewer | yes | 13 | trial (Enter on Evidence row) | yes, 2 | yes |
| findings-cvss-edit | yes | 7 | hint (`Enter sets one`) | yes, 3 | not rechecked |
| findings-status-menu | yes | 6 | hint (`Enter menu`) | yes, 3 | not rechecked |
| findings-duplicates-menu | partial | 13 | hint (`m merge`) | yes, 3 | – |
| findings-list-menu | yes | 5 | palette (Shift+F10) | yes, 3 | yes (detail variant) |
| findings-header-menu | no | 3 strategies | – | – | – |
| findings-export | yes | 8 | trial (list menu row) | yes, 3 | not rechecked |
| findings-import | yes | 7 | trial (list menu row) | yes, 3 | not rechecked |
| findings-delete-confirm | yes | 5 | palette (`Delete finding… Del`) | yes, 3 | not rechecked |
| findings-evidence-remove | yes | 15 | trial (Del on Evidence row) | yes, 3 | not rechecked |
| signals-lens | yes | 2 | Go to menu (letter guessed `s`) | yes, 2 | yes |
| oracle-off | yes | 2 | hint | yes, 2 | yes |
| oracle-consent | n/a | – | turning Oracle on needs Settings + restart; a harness restart drops config; would also need a server | – | – |
| oracle-new-client-confirm | n/a | – | Oracle not running | – | – |
| oracle-interactions | n/a | – | Oracle not running | – | – |
| oracle-interaction-detail | n/a | – | Oracle not running | – | – |
| oracle-payloads-field | n/a | – | Oracle not running | – | – |
| oracle-row-menu | n/a | – | Oracle not running | – | – |
| canary-workbench | yes | 1 | palette (`Open view menu` row shows `Alt+Shift+M`) | yes, 2 | yes |
| canary-new | yes | 2 | hint (`n makes one`) | yes, 3 | yes |
| canary-rename | yes | 5 | help (`F2`) | yes, 3 | not rechecked |
| canary-delete | yes | 5 | help (`Del`) | yes, 3 | not rechecked |
| canary-hit-detail | yes | ~22 | trial (send token via Recast, Tab to Hits) | yes, 2 | not rechecked |
| canary-menu | yes | 2 | palette (Shift+F10) | yes, 3 | not rechecked |
| jobs-lens | yes | 2 | Go to menu (letter guessed `j`) | yes, 2 | yes |
| jobs-tools | yes | 2 | hint | yes, 2 | yes |
| jobs-results | n/a | – | no finished job (no tool installed) | – | – |
| jobs-run-form | yes (non-example project) | 4 (`start --no-example`, Enter, Ctrl+G j, n) | hint | yes, 3 | not rechecked |
| jobs-run-confirm | n/a | – | no tool installed | – | – |
| jobs-cancel-confirm | n/a | – | no job can run | – | – |
| browser-confirm | n/a | – | no DISPLAY (app says so) | – | – |
| browser-strip | n/a | – | browser cannot start | – | – |
| browser-refused-hosts | n/a | – | browser not open (`HEXE's browser is not open`) | – | – |
| browser-reset-confirm | yes | 3 | palette | yes, 3 | not rechecked |
| scans-tasks | yes | 1 | palette/help (`Go to Scanner Alt+Shift+S`) | yes, 2 | yes |
| scans-issue-detail | yes | ~28 | trial (run a reflecting check, Tab to Issues, ↓) | yes, 2 | not rechecked |
| scans-task-menu | yes | ~27 | palette (Shift+F10) | yes, 3 | not rechecked |
| scans-rerun-form | yes | ~27 | hint in task menu (`Shift+R`) | yes, 3 | yes |
| scans-cancel-confirm | n/a | – | every scan finished in under a second against the loopback demo; no running scan to cancel | – | – |
| dashboard | yes | 2 | palette (`Go to Dashboard (tool 1) · l in Space menu`) | yes, 2 | yes |
| extensions | yes | 2 | guess (`Ctrl+G x`; letter not visible) | yes, 2 | yes |
| extensions-row-menu | yes | 4 | palette (Shift+F10) | yes, 3 | not rechecked |
| extensions-operations | yes | 3 | hint (`l loads plugins`; `ops` row in Details) | yes, 2 | yes |
| plugin-tab | yes | 12 | trial (Go to menu › Plugins › `◇ Hosts seen`) | yes, 2 | yes |
| plugin-actions-menu | yes | 13 | palette (Shift+F10) | yes, 3 | yes |
| plugin-row-menu | no | – | the demo view stayed at `0 rows` (Recast casts are not counted, only proxy traffic) | – | – |

## 2. Path per surface (from `harness log`)

Map (fresh `start --cols 120 --rows 40`):
- First tried `?` and searched "go to" / "menu" in the help overlay: help lists the Go to menu letters but not how to open the menu. `Ctrl+U` did not clear the help filter (Backspace needed). Found `Open navigation menu Ctrl+G` by searching "menu" in the palette.
- map-lens / tree / card-host: `key ctrl+g` · `key m`
- map-card-service: + `key down`
- map-card-path: `key ctrl+g` · `key m` · `key down`×7 (on `export GET ?fmt ?from`)
- map-card-param: … · `key right` (no effect, params are not tree rows) · `key tab` · `key down down` · `key enter`
- map-node-menu: on a tree row `key shift+f10` (found in the palette under "menu"; help also lists `.` Pivot)
- map-run-submenu / run-info: on `9001 http`: `key shift+f10` · `key down`×6 · `key right` · `key enter`. The first attempt with 7 downs overshot (disabled rows are skipped).
- map-urls: on service `key shift+f10` · `key end` · `key up up` · `key enter`. The first attempt `up up up` ran `Collapse the whole map` (the `Edit` row looks enabled but is skipped).
- map-scan-nmap: `key ctrl+g` · `key m` · `key n` (from `?` help, section "Services")
- map-import-scan: `key ctrl+p 'text:import'` · `key enter`
- map-scope: tried `tab`, `right`, `alt+right` to reach the context line words (`surface scope creds`); none worked. Palette `Open view menu` exists but has no key. Used `key ctrl+p 'text:show scope rules'` · `key enter`.
- map-scope-rule-form `key a`; remove-confirm `key del`; scope-import palette `Import scope rules`.
- map-scope-start-confirm: `key del` `key y` (0 rules; `a` in the Scope view opened the form, not the confirm) · palette `Show site map` · `key a`.
- map-creds / cred-form: palette `text:credential` · `key enter` (ran `Add credential…`, which also switches to the creds view).
- map-surface-empty: `key /` · `key 'text:zzzz'` · `key enter`.
- map-peek (80x24): `key ctrl+g` · `key m` · `key down`×7 · `key v`.

Findings: `key ctrl+g` · `key f` (empty state) · `key n` (detail, title in edit) · `key 'text:XSS' enter` · `key down` · `key enter` (status menu) · `key esc down down enter` (CVSS) · `key shift+tab` · `key shift+f10` (list menu) · `key end up enter` (export) · `key esc shift+f10 end enter` (import) · `key esc del` (delete). Evidence: `key ctrl+g t down×6 alt+f` · `key alt+f` · `key alt+F` · `key tab` · `key end enter` (viewer) · `key shift+tab` · `key del` (remove evidence). Duplicates: `key tab m` went straight to `Delete F-3 now?`; with two notices (F-4 duplicate of F-3 and of F-2), `m` again went straight to `Delete F-4 now?`, with no list. Header menu: searched the palette for "column", "sort" and "duplicate"; it only lists `Reverse finding sort order Shift+S`, and no key opens a column menu.

Signals: `key ctrl+g` · `key s` (Oracle off). `key enter` did nothing. Palette `Start a new Oracle client` only showed the toast `Oracle off · turn it on in Settings › Oracle`. In Settings › Oracle I set Backend to interactsh and Server URL to a loopback address, which gave `Saved · applies on next start`. The harness cannot restart with the same config, so I stopped there. Canary: `tab`/`right`/`alt+right` don't switch views; palette `Open view menu` showed `canary Alt+Shift+M`; `key alt+M` · `key n` · `key 'text:tok1' enter` · `key f2` (rename) · `key esc del` (delete) · `key esc shift+f10` (menu). Hit: `key ctrl+g t` `key ctrl+r` (nothing: no row selected) · `key down ctrl+r` · `key alt+R` · `key home right×5 'text:?x=cnry_…' ctrl+space` · `key alt+M` · `key tab tab down`.

Jobs: `key ctrl+g` · `key j` · `key n` gave the toast `External tools are unavailable in the example project`. Run form: `start --no-example` · `key enter` (Temporary project) · `key ctrl+g` · `key j` · `key n`. Browser: palette `Open HEXE's browser…` gave `No display`; palette `Reset HEXE's browser profile…` opened the confirm. Scans: `key alt+S` (empty). Scan: `key ctrl+g t down×6 ctrl+r alt+R f9` · `key tab enter` · `key down×8 right` · `key end enter` · `key esc alt+S` · `key shift+f10` (task menu) · `key esc R` (rerun form). Issues: same path with the `Reflected input: unencoded syntax…` check, then `key tab down`.

Dashboard: the Go to menu has no Dashboard row. Palette "dashboard" showed `l in Space menu`. `key space` · `key l`.

Extensions: help listed the Go to menu letters `u c e x`; `key ctrl+g e` opened Settings, `key ctrl+g x` opened Extensions. `key l` (loads 3 plugins) · `key shift+f10` (row menu). Plugin tab: `key ctrl+g` · `key right` · `key down`×6 · `key enter` (`◇ Hosts seen`) · `key shift+f10` (actions menu). To get rows I tried a Recast cast and a curl through the proxy (403); neither added a row.

80x24 pass: replayed Map (tree, peek, card, param card, node menu, nmap, scope, rule form, scope import, creds form, import scan, URLs), Findings (list, detail, viewer, detail menu), Signals (oracle off, canary), Jobs (tools, scans, rerun form), Dashboard (Space `l`), Extensions, and the plugin tab + actions menu. All were reachable with the same keys.

## 3. Friction log

**F-KB-01** `hidden-affordance`: the Go to menu letters are invisible in plain text; only the Learn rows print their letter.
```
┃▸ Traffic              20     Recast                  ┃
┃  Map                   1     Transmuter              ┃
┃  Learn                       nothing pinned          ┃
┃  k Start the tutorial                                ┃
```
Expected a visible letter on each row; `x` for Extensions and `e` for Settings had to be guessed.

**F-KB-02** `hidden-affordance` `inconsistent-binding`: in the Space menu most letters are invisible; some rows print a letter prefix, others don't. The Dashboard is only reachable as `event log` (`l`), a name that doesn't say Dashboard, and the Go to menu has no Dashboard row.
```
  Traffic       25  ▸ recast              / filter            bench          2
  Held           0    ritual              ; search bodies     event log
  Findings       2    z cast…  on text    go to id…           , settings
```

**F-KB-03** `hidden-affordance`: no key switches views inside a lens (Map `surface scope creds`, Signals `oracle canary`, Jobs `tools scans`). Tab/→/Alt+→ do nothing, and the palette entry `Open view menu` has no binding. Scope and creds were reachable only through palette entries with no keys.
```
 Map  surface  scope 1  creds   / filter…    in scope  1 │
```

**F-KB-04** `hidden-affordance`: no status-line hint mentions the node/row menu (Shift+F10); I found it only by searching the palette. Its title is `Pivot · …` even when it is the general menu.

**F-KB-05** `focus-unclear`: in the Map card, after Tab both the tree row and a card row show `▸`. The status line changes, but nothing clearly shows which pane takes ↑↓.
```
 9 |▸          export  GET  ?fmt ?from  │▸ #12  GET  500    641 B  proxy
```

**F-KB-06** `no-keyboard-path`: card cookie rows say `click reveals`; no key to reveal them is shown.
```
  sid    ••• (9)  in 16 requests on this host  click reveals
```

**F-KB-07** `focus-unclear`: disabled menu rows (`Edit` in the node menu) look the same as enabled ones but ↑↓ skips them, so counted moves land on the wrong row (ran `Collapse the whole map` by accident).

**F-KB-08** `inconsistent-binding`: help in the Map lens uses classic names (`Site map`, `Services`); the palette says `i in Services`. Help's Go to menu list shows both `Go to Target (tool 5) … t` and `Go to Traffic … t`.

**F-KB-09** `dead-end`: with a no-match Map filter, the tree is blank with no message while typing; `No matching rows` appears only after Enter.

**F-KB-10** `dead-end`: the credentials form opens although the view says `Keychain unavailable`. The user fills every field and gets an error only on Enter, and the error is cut off.
```
┃ keychain unavailable: no D-Bus session bus (headless, SSH o… ┃
```

**F-KB-11** `dead-end`: the Scope view with 0 rules shows an empty area under the button row, with no hint.

**F-KB-12** `focus-unclear`: on a new finding the Title field is in edit mode but the placeholder is not selected, so typing appends: `New findingXSS`.

**F-KB-13** `focus-unclear`: finding detail rows, Export dialog fields and scope rule form fields have no cursor glyph; the row Enter will act on is shown by colour only.
```
 Title       New findingXSS
 Status      [Draft] Confirmed  False positive  Fixed
 Severity     None [Info] Low  Medium  High  Critical
```

**F-KB-14** `dead-end`: pressing Enter on the CVSS row just to look changes the finding: Severity becomes `follows CVSS (None)`, the version goes from v2 to v3, and the list shows `None 0.0`.

**F-KB-15** `focus-unclear`: Tab order in Findings varies. Once it went list → Detail; another time it went list → Description editor, and my next key (`m`) was typed into the description.
```
━ ▸ Description • ━━━
 m
```

**F-KB-16** `hidden-affordance`: `m merge` goes straight to `Delete F-4 now?` even with two `Possible duplicate` notices; there is no menu to choose the duplicate. A "Merge" key leading to a dialog titled "Delete" is surprising.

**F-KB-17** `no-keyboard-path`: no key or palette entry opens the Findings column/sort (header) menu; `Shift+S` only reverses the order.

**F-KB-18** `dead-end`: with Oracle off, Enter does nothing; palette `Start a new Oracle client` only shows the toast `turn it on in Settings › Oracle`; Settings saves but says `applies on next start`. There is no path to the consent dialog without a restart.

**F-KB-19** `focus-unclear`: the Canary list and the Hits list have no row cursor glyph. After Esc from `Delete canary`, no pane header shows focus (`─ Canaries`; every pane rule is `─`).

**F-KB-20** `hidden-affordance`: canary new/rename are a bare bottom line `New canary label: _`, not a framed dialog; at row 38 it is easy to miss.

**F-KB-21** `focus-unclear`: in Scan tasks, the Issues pane shows task #3's 6 issues while `▸` is on task #1 and the detail reads `Ran · #1`. Issue rows have no cursor glyph.
```
▸   1 ✓ Unhandled boun… param.value q  8/12  0  │━ ▸ Issues (6) · Reflected input: unencoded syntax…
```

**F-KB-22** `dead-end`: toasts outlive the event. `Scanning… · Alt+Shift+S watches results` stays after the scan finished; `Copied canary token` follows into Jobs.

**F-KB-23** `dead-end`: in the example project, `n` in Jobs only shows a toast that tools are unavailable; the run form exists only in a real project (needs a restart without `--example`).

**F-KB-24** `dead-end`: the Dashboard says `No tasks yet · Scans, attacks and tool runs report here` right after a scan ran.

**F-KB-25** `layout-break`: at 80x24 with the peek open, a stray `▀` column appears at the right edge of every Map tree row.
```
 ● ▼ 127.0.0.1                                                 20 ▄▄▄▄▄▄       ▀
     ▼ 9002 http                                               20 ▄▄▄▄▄▄       ▀
```

**F-KB-26** `layout-break`: at 80x24 the finding detail cuts the Status/Severity choices with no ellipsis (`[Draft] Confirmed`, `None [Info] Low  Medium`). At 120x40 the browser reset dialog cuts its text: `Its cookies, logins and history for this project are de…`.

**F-KB-27** `dead-end`: the plugin `Hosts seen` view stays at `0 rows` in the example project. Recast casts are not counted, so its row menu can't be reached.

**F-KB-28** `inconsistent-binding`: the Traffic list starts with no row selected (`0/20`), so `Ctrl+R` gives `Nothing to send` until ↓ is pressed.

**F-KB-29** `hidden-affordance`: on a Map service node, the Space menu's `Act on` column shows `o run ▸  not here`, while the node menu does offer Run.
