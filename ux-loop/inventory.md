# HEXE UI surface inventory

Default shell: **lens** (`[ui] shell` defaults to `lens`; `classic` is opt-in — see appendix).
Width levels under the lens shell: <100 cols one column (list, peek below it); 100–149 list │ exchange;
≥150 rail │ list │ exchange. So at 120x40 there is no rail; at 80x24 there is one column.
Lens chrome conventions used in signatures: the **context line** is row 1 (`Lens  view view  / filter… … count`);
a focused pane's header rule reads `━ ▸ Title ━━`, an unfocused one `─ Title ──`; the **status line** is the last row
(`<where> │ Intercept off …`). Overlays are framed `┏ Title ━┓`.

## Global chrome

| id | kind | parent | screen signature | preconditions |
|---|---|---|---|---|
| context-line | pane | app | Row 1: lens name then view words, `/ filter…`, chips, count at right | none |
| status-line | pane | app | Last row: `<location> │ Intercept off/on` then muted hints | none |
| rail | pane | app | Left column 17 wide: `Traffic`, `Held`, `Map`, `Findings`, `Signals`, `Jobs` with counts; `Bench`; `Apprentice`; `Proxy ○ 127.0.0.1`; `Intercept off` | ≥150 cols |
| rail-bench | pane | rail | `Bench` heading, `nothing pinned` or pinned Recast items/group tree | ≥150 cols |
| toast | popup | app | Transient one-line notice over the bottom-right (e.g. `Copied`, `Variables reloaded`) | an event that toasts |
| too-small | overlay | app | `Terminal too small` · `NN×NN · hexe needs at least 60×16` | window <60×16 |
| lens-default-note | modal | app | `┏ The lens shell is now the default` | first start after the shell default changed (first run only) |

## First run / startup

| id | kind | parent | screen signature | preconditions |
|---|---|---|---|---|
| startup-open-project | modal | app | `┏ Open a project` with project list | started without a project argument (not with `--example`) |
| walkthrough-authorized | modal | app | `┏ First-run walkthrough · 1 of 4` authorized-use statement | first run only |
| terminal-choice | modal | app | `┏ Your terminal` list, one marked `(detected)` | first run only (also reopenable later) |
| colours-choice | modal | app | `┏ Your colours` theme choices with preview | first run only (also reopenable later) |
| tutorial-question | modal | app | `┏ Welcome to HEXE` · Full tutorial / Live tips only / No tutorial | first run only |
| walkthrough-certificate | modal | app | `┏ First-run walkthrough · 2 of 4` CA install steps (per browser/OS) | first run only |
| walkthrough-proxy | modal | app | `┏ First-run walkthrough · 3 of 4` proxy setup | first run only |
| walkthrough-check | modal | app | `┏ First-run walkthrough · 4 of 4` traffic check (waiting / seen / rejected) | first run only |

## Global overlays and menus

| id | kind | parent | screen signature | preconditions |
|---|---|---|---|---|
| command-palette | modal | app | `┏ Command palette` filter field + action list with categories | none |
| help-overlay | modal | app | `┏ Keyboard shortcuts`; section `Elsewhere · not active in this pane` | none |
| go-menu | menu | app | `┏ Go to`; columns `Lenses`, `Tools and pages`, `Bench`, `Learn` | none |
| mode-menu | menu | app | `┏ Mode`: `Insertion points`, `Mark rows`, `Resize panes`, `Intercept` | none |
| space-menu | menu | app | `━ Space ━` band above status; groups `Go`, `Act on #N`, `Find`, `App` | none |
| space-menu-act-marked | menu | space-menu | Group heading `Act on N marked` | Mark rows mode with rows marked |
| go-to-id-prompt | popup | app | `━ Go to id` field above the status line | Traffic list focused |
| quit-dialog | modal | app | `┏ Quit hexe?` | none |
| context-menu-editor | menu | message-editor | Rows `Send to Recast`, `Send to Ritual`, `Copy URL`, `Copy as curl command`, `Convert` | an editor focused |
| context-menu-convert-sub | menu | context-menu-editor | Submenu of encode/decode conversions beside the parent menu | text selected in an editor |
| pivot-menu-section | menu | context menus | Muted group headers `Send`/`Scan`/`Related`/`Evidence`/`Enrich`/`Orchestrate`; `loading…` row at first | a row/node with a graph entity selected |
| pivot-popup | menu | app | `┏ Pivot · <node>` grouped pivot rows | a node/row selected |
| copy-as-menu | menu | app | Submenu titled by `Copy as` with export formats | a message or selection |
| recipe-apply-menu | menu | app | Menu headed `Transmute N B with` listing saved recipes | text selected in a message |
| recipe-preview | modal | recipe-apply-menu | `┏ Recipe <name> · N B → N B` | a recipe chosen from that menu |
| pipe-to-shell-prompt | modal | app | Command field `type a command`; result titled `Pipe · <cmd> · N ms` | a message or selection |
| variables-view | modal | app | `Variables` message: `A request uses a variable as {{name}}…`, list of `name = value (project · …)` | none (empty: `No variables yet.`) |
| set-variable-prompt | modal | app | `Set variable…` name field | text selected |
| hooks-menu | menu | app | `┏ Hooks` (or `Hooks flags N`) list of hooks with on/off; empty: `No hooks yet` | none |
| entity-tags-dialog | modal | app | `┏ Tags · <entity>` | a host/row/node selected |
| entity-note-dialog | modal | app | `┏ Note · <entity>` | a host/row/node selected |
| scry-side-by-side | overlay | app | `Scry · A: … ↔ B: …`; panes `A · …` / `B · …` | response marked as A, then a B chosen |
| scry-unified | overlay | scry-side-by-side | `Unified · Response · - A  + B` | as above, unified layout |
| scry-identical | overlay | scry-side-by-side | `Identical · the same bytes on both sides` | A and B equal |
| project-picker-open | modal | app | `┏ Open project` list of recent projects | none |
| project-picker-new | modal | app | `┏ New project` name/path fields | none |
| project-save-as | modal | app | `┏ Save project as?` | example/temporary project open |
| project-menu | menu | space-menu | `Open project…` / `New project…` / `Save project as…` / `Recent projects…` (Space `projects…`) | none |
| project-switch-confirm | modal | app | `Switch project?` / `Close the example project?` | another project chosen |
| close-example-confirm | modal | app | `Close the example project?` | example project open |

## Traffic lens

| id | kind | parent | screen signature | preconditions |
|---|---|---|---|---|
| traffic-lens | lens | app | Context line ` Traffic  all  proxy  sockets   / filter…` | none |
| traffic-proxy-list | view | traffic-lens | Context `Traffic … proxy`; columns `# Method Host Path Status Size`; `▸` on selected row; `N flows` | traffic (example has some) |
| traffic-all-list | view | traffic-lens | Context `Traffic  all`; column `Tool`; chips `from proxy recast ritual ffuf` | none |
| traffic-sockets-list | view | traffic-lens | `▸ WebSockets history · N`; chips `both ways all types edited hex` | WebSocket traffic for rows |
| traffic-socket-message | pane | traffic-sockets-list | `Message #N → server · text · N B` | a WebSocket row selected |
| traffic-filter-field | popup | traffic-lens | Context-line `/ filter…` becomes an editable field; list header `· N of M` | none |
| traffic-chip-filters | view | traffic-lens | Status chips `2xx 3xx 4xx 5xx`, `static`, `scope` toggled on the context line | none |
| traffic-body-search | popup | traffic-lens | Search field for bodies  | traffic |
| traffic-peek | pane | traffic-lens | Rule `─ #N · proxy · HH:MM:SS UTC ──── N B · N ms  brief  raw ─` under the list; request, `┄┄` divider, response | <100 cols, a row selected |
| traffic-exchange-preview | pane | traffic-lens | Right column: `#N · proxy · <time>`, `─ Request · N B ── brief raw hex ─`, `─ Response · N B · N ms ── raw hex render ─` | ≥100 cols, a row selected |
| traffic-exchange-open | view | traffic-lens | Context `‹ back │ #N · proxy · <time>` (no list column) or `Traffic ▾ #N · proxy · <time>`; `━ ▸ Request · N B ━━ brief raw hex` │ `─ Response · NNN ── raw hex render ─` | a row opened |
| traffic-row-menu | menu | traffic-proxy-list | Row menu: send/copy/delete/comment/highlight entries | a row selected |
| traffic-header-menu | menu | traffic-proxy-list | Column menu titled with the sorted column: sort / show-hide columns; also reached from the row menu's `Columns and sort…` | list header |
| traffic-crumb-menu | menu | traffic-lens | Menu of folded constant columns from the context-line crumbs | a column folded (constant values) |
| traffic-delete-confirm | modal | traffic-proxy-list | `Delete history item?` / `Delete N requests?` | a row selected |
| traffic-comment-edit | popup | traffic-proxy-list | Comment line on the row; request rule shows the comment | a row selected |
| traffic-mark-rows | view | traffic-lens | Status `Mark rows · N marked`; `+` marker in row gutter | Mark rows mode |
| logger-clear-confirm | modal | traffic-all-list | `Clear the log?` | Traffic all |
| logger-paused | view | traffic-all-list | Header `· paused · N left out`; `resume  clear…` | log paused |

## Held lens (intercept)

| id | kind | parent | screen signature | preconditions |
|---|---|---|---|---|
| held-lens | lens | app | Context ` Held  proxy 127.0.0.1:NNNN  … N pending` | none |
| held-off | view | held-lens | `Intercept is off` · `Requests then wait here to be edited`; `[ Intercept is off ]` | intercept off |
| held-waiting | view | held-lens | `Intercept is on` · `Waiting for requests to …` | intercept on, nothing queued |
| held-request | view | held-lens | `▸ Intercept · request 1 of N`; `Pending · N`; `[ Forward ] [ Drop ] [ Forward all ]` | intercept on + a browser request |
| held-response | view | held-lens | `Intercept · response …` with `[ Responses on ]` | response interception on |
| held-ws-message | view | held-lens | `▸ Intercept · WebSocket message to server 1 of N` | intercepted WebSocket frame |
| held-editor-menu | menu | held-request | `Forward`, `Drop`, `Forward all`, `Send to Recast`, `Copy as curl command` | request held |
| held-leave-confirm | modal | held-lens | `Leaving denies 1 pending request` | pending item, leaving |

## Map lens (Target)

| id | kind | parent | screen signature | preconditions |
|---|---|---|---|---|
| map-lens | lens | app | Context ` Map  surface  scope N  creds   / filter…   in scope` | none |
| map-surface-tree | view | map-lens | `Host, service, path   Req Status Sev.`; `● ▼ host`, `443 https`, path rows with method | traffic or imports |
| map-surface-empty | view | map-lens | Empty / loading / unavailable / filter-empty states of the tree | no data |
| map-card-host | pane | map-surface-tree | Right column `<host>  host · in scope`; sections `Facts`, `Services N`, `Findings N`, `Credentials N`, `Next`, `Imports N` | ≥100 cols, host row |
| map-card-service | pane | map-surface-tree | Card `<port> <svc> on <host>  service · …` | service row |
| map-card-path | pane | map-surface-tree | Card `<METHOD> <path>  endpoint · <host>:<port>` with requests/params | path row |
| map-card-param | pane | map-surface-tree | Card for a `?param` with where it appeared | param row |
| map-peek | pane | map-surface-tree | Rule `─ <node> ─── service · in scope ─` under tree | <100 cols |
| map-urls | view | map-lens | `▸ Map › <ip>:<port> › URLs`; column `URL`; grouped / no-match variants | service with discovered URLs |
| map-node-menu | menu | map-surface-tree | Node menu with pivots and run/scan/scope rows | node selected |
| map-run-submenu | menu | map-node-menu | Run rows per tool action (`ffuf: common paths`, `sslscan…`, `nmap…`, `nxc…`) with `needs <tool>` | service node |
| map-run-confirm | modal | map-run-submenu | `┏ Run <tool>: <action>?` with command preview | tool installed |
| map-run-info | modal | map-run-submenu | `Can't run …` / `<label> needs a wordlist` | missing tool/wordlist |
| map-wordlist-picker | modal | map-run-submenu | `┏ Choose a wordlist` | ffuf action, wordlist needed |
| map-edit-command | modal | map-run-confirm | `┏ Edit command · <tool>: <action>` | tool installed |
| map-scan-nmap | modal | map-node-menu | `┏ Scan with nmap` form | nmap installed |
| map-rescan-menu | menu | map-node-menu | Rescan rows for a host | host scanned before |
| map-run-on-shown | modal | map-lens | `┏ Run on N shown · filter …` | filter active, tool installed |
| map-origins-dialog | modal | map-lens | Add which origins as services checklist | several origins in traffic |
| map-import-scan | modal | map-lens | `┏ Import scan…` path field with completion | none |
| map-also-scope | modal | map-run-confirm | `Also put <name> in scope?` | name not in scope |
| map-out-of-scope-confirm | modal | map-run-confirm | Scope override confirmation | target out of scope |
| map-cred-picker | menu | map-run-submenu | Run submenu with credential rows / `needs credentials` | nxc action, credentials stored |
| map-session-ffuf | modal | map-run-submenu | `┏ Run ffuf: common paths?` with session template note | ffuf + Recast template |
| map-scope | view | map-lens | `Scope · N include · N exclude`; `+ Include  + Exclude  Edit  Remove  Import…  Export…` | none |
| map-scope-rule-form | modal | map-scope | `┏ Edit include rule` / exclude rule form | none |
| map-scope-import | modal | map-scope | `┏ Import scope rules` path field | none |
| map-scope-remove-confirm | modal | map-scope | `Remove scope rule?` / `Remove N scope rules?` | a rule selected |
| map-scope-start-confirm | modal | map-scope | `Start the target scope?` | no include rule yet |
| map-creds | view | map-lens | `Credentials · N` list (or empty / unavailable reason) | none |
| map-cred-form | modal | map-creds | `┏ Edit credential` / new credential form | keychain available |
| map-cred-delete | modal | map-creds | `Delete credential?` | a credential |

## Findings lens

| id | kind | parent | screen signature | preconditions |
|---|---|---|---|---|
| findings-lens | lens | app | Context ` Findings   … N findings` | none |
| findings-list | pane | findings-lens | `Findings · N`; `/ filter`; chips `crit high med low info none`; `draft conf fp fixed retest` | findings exist (empty state otherwise) |
| findings-detail | pane | findings-lens | `Detail · F-N · vN`; rows `Severity`, `CVSS 4.0`, `Title`, `Status`, `Description` | a finding selected |
| findings-viewer | pane | findings-lens | `Viewer` / `▸ Evidence N · Request` editor | finding with evidence |
| findings-cvss-edit | popup | findings-detail | CVSS vector row in edit, score `N.N Critical`; on a finding with no vector the pickers open over an unsaved preview | detail focused |
| findings-status-menu | menu | findings-detail | Status rows `Draft Confirmed False positive Fixed …` | detail focused |
| findings-duplicates-menu | menu | findings-detail | Duplicates list | likely duplicate exists |
| findings-list-menu | menu | findings-list | Row menu | a finding selected |
| findings-header-menu | menu | findings-list | Column/sort menu titled with the sorted column; also from the list menu's `Columns and sort…` | list header |
| findings-export | modal | findings-lens | `┏ Export findings` | findings exist |
| findings-import | modal | findings-lens | `┏ Import findings` (error variants) | none |
| findings-merge-confirm | modal | findings-detail | `Merge evidence into F-N?` `[ Merge ]` `[ Cancel ]` | likely duplicate exists |
| findings-delete-confirm | modal | findings-lens | `Delete F-N now?` | a finding |
| findings-evidence-remove | modal | findings-viewer | `Remove this evidence?` | evidence |

## Signals lens (Oracle, Canary)

| id | kind | parent | screen signature | preconditions |
|---|---|---|---|---|
| signals-lens | lens | app | Context ` Signals  oracle  canary` | none |
| oracle-off | view | signals-lens | `▸ Oracle` pane with off explanation | Oracle not turned on |
| oracle-consent | modal | oracle-off | `┏ Turn on Oracle?` (public or own server) | Oracle off |
| oracle-new-client-confirm | modal | signals-lens | `Start a new Oracle client?` | Oracle running |
| oracle-interactions | view | signals-lens | `▸ Interactions · N` table; starting / unreachable / no interactions states | Oracle on (network to backend) |
| oracle-interaction-detail | pane | oracle-interactions | `Interaction #N · DNS/HTTP/SMTP` read-only editor | an interaction |
| oracle-payloads-field | pane | oracle-interactions | `▸ Payloads · N` | Oracle on |
| oracle-row-menu | menu | oracle-interactions | Row menu (send to Recast, copy, …) | an interaction |
| canary-workbench | view | signals-lens | `Canaries · N new`, `Forms`, `Hits (N) · src all`, `Hit detail` | none |
| canary-new | modal | canary-workbench | `┏ New canary` framed dialog: `Label:` field, `[ Create ]` `[ Cancel ]` | none |
| canary-rename | modal | canary-workbench | `┏ Rename canary` framed dialog: `New label:` field, `[ Rename ]` `[ Cancel ]` | a canary |
| canary-delete | modal | canary-workbench | `Delete canary <id>?` | a canary |
| canary-hit-detail | pane | canary-workbench | `Hit detail · request/response` with exchange | hits exist |
| canary-menu | menu | canary-workbench | Context menu of canaries/forms/hits | none |

## Jobs lens (tools + scans)

| id | kind | parent | screen signature | preconditions |
|---|---|---|---|---|
| jobs-lens | lens | app | Context ` Jobs  tools  scans` | none |
| jobs-tools | view | jobs-lens | `▸ Jobs · N running · N queued`; `Output` pane; empty `No jobs yet` | none |
| jobs-results | pane | jobs-tools | `Results` table (imported hosts/ports/paths) | a finished job |
| jobs-run-form | modal | jobs-tools | `┏ Run a tool`; `Tool nmap ffuf subfinder`; `Target`; `[ Review ] [ Cancel ]` | none |
| jobs-run-confirm | modal | jobs-run-form | `┏ Run ffuf?` / `Run nmap?` with command | tool installed |
| jobs-cancel-confirm | modal | jobs-tools | `Cancel job N?` | job running |
| browser-confirm | modal | jobs-tools | `┏ Open HEXE's browser` | Chromium installed |
| browser-strip | pane | jobs-tools | `● Browser · 127.0.0.1:N · N requests · N refused  [ Close ]` | HEXE's browser running |
| browser-refused-hosts | popup | browser-strip | `Refused hosts · most refused first` | browser running |
| browser-reset-confirm | modal | jobs-tools | `Reset HEXE's browser profile?` | none |
| scans-tasks | view | jobs-lens | `▸ Scan tasks · N running`; `Issues (N)`; `Issue detail`; empty `No scans yet` | none |
| scans-issue-detail | pane | scans-tasks | `Issue detail` with evidence | an issue |
| scans-task-menu | menu | scans-tasks | Rerun / rerun with changes / open in Traffic / cancel rows | a task |
| scans-rerun-form | modal | scans-tasks | `┏ Rerun scan`; fields Check/Point/Recipe/Max requests/…; `was …` marks | a finished task |
| scans-cancel-confirm | modal | scans-tasks | `Cancel scan “<name>”?` | running scan |

## Apprentice

| id | kind | parent | screen signature | preconditions |
|---|---|---|---|---|
| apprentice-window | overlay | app | `┏ Apprentice` bottom-right box; `about  no selection attached`; prompt line `> …` | ≥100 cols |
| apprentice-sheet | overlay | app | Same content as a sheet above the status line | <100 cols |
| apprentice-window-off | view | apprentice-window | `Apprentice is off`; `[ Start ]`; `Read-only and local by default` | Apprentice off |
| apprentice-window-connected | view | apprentice-window | Rule `Tier 1 read-only · local`; `prompts come from your MCP client · N connected` | Apprentice started |
| apprentice-window-halted | view | apprentice-window | rule `off · local`, halted text | Apprentice halted |
| apprentice-window-tier2 | view | apprentice-window | rule `Tier 2 scope-caged send · local`; pending send card | Tier 2 started |
| apprentice-card-recipe | popup | apprentice-window | Handoff card `Recipe` with import/copy/open buttons | agent handed a recipe |
| apprentice-card-note | popup | apprentice-window | Handoff card `Note` (quarantined) | agent wrote a note |
| apprentice-card-send | popup | apprentice-window | Handoff card `Send` with approve/deny | Tier 2 mutation pending |
| apprentice-card-refusal | popup | apprentice-window | Handoff card `Refusal` | agent request refused |
| apprentice-about-menu | menu | apprentice-window | Rows: selection / request / no selection | none |
| apprentice-thread-switcher | menu | apprentice-window | Title `Apprentice · main` / `Apprentice · task #N` | local model driver configured |
| apprentice-prompt-states | view | apprentice-window | typing / answering / done / stopped / refused prompt lines | local model configured |
| apprentice-remote-consent | modal | apprentice-window | `┏ Remote model endpoint`; also `Observe through a remote model` | remote model configured |
| apprentice-tier2-confirm | modal | app | `Start the Apprentice at Tier 2?` | none |
| apprentice-import-recipe | modal | apprentice-card-recipe | `┏ Import recipe` | recipe card |
| tier3-run-panel | overlay | app | `┏ Apprentice · Tier 3 run`; tabs `Run Plan Activity Facts Coverage Approvals`; `[ Pause ] [ Stop ] [ Message ] [ Goal ]` | local model + Tier 3 run started |
| tier3-approvals | view | tier3-run-panel | `Approvals N` list with detail | parked sends/tool runs |
| apprentice-lens | lens | app | Context ` Apprentice  inbox  thread  activity  cage  memory`; line `temporary project · handoffs are not kept` | none |
| apprentice-inbox | view | apprentice-lens | Columns `Kind What State Age`; rows `Recipe`/`Note` | none (empty state otherwise) |
| apprentice-thread | view | apprentice-lens | `No conversation yet` or message thread | none |
| apprentice-activity | view | apprentice-lens | `No tool calls yet` or tool-call log | none |
| apprentice-cage | view | apprentice-lens | `Tier  Tier 1 read-only`; `Tools …`; `Scope` | none |
| apprentice-memory | view | apprentice-lens | `memory off · the Apprentice neither reads nor writes it` or files list | none |
| apprentice-memory-proposal | view | apprentice-memory | `MEMORY.md · proposal · read-only` | memory on + proposal |
| apprentice-memory-confirms | modal | apprentice-memory | `Delete the memory file` / `Revert the memory file` / `Wipe Apprentice memory` | memory files exist |
| apprentice-delete-handoffs | modal | apprentice-inbox | `Delete finished handoffs` | finished handoffs |

## Recast

| id | kind | parent | screen signature | preconditions |
|---|---|---|---|---|
| recast | view | app | Context ` Recast  N <METHOD> <path>  to <origin>  attempts …`; bar `[ Cast ]  [ Group… ]  [ Cast Settings ]  [ + New ]` | none |
| recast-empty | view | recast | `▸ Request` empty; `No response yet · Appears after you send the request` | no item |
| recast-request | pane | recast | `━ ▸ Request · N B ━━ brief raw hex` | an item |
| recast-response | pane | recast | `─ Response · N B · N ms ── raw render ─` | after a cast |
| recast-stacked | view | recast | Request above response | <80 cols |
| recast-in-flight | view | recast | Response shows sending state | cast running |
| recast-error | view | recast | Response pane error text | cast failed |
| recast-attempts | view | recast | Context-line attempts strip with statuses; `N/M` history position | ≥2 casts |
| recast-change-marks | view | recast-request | `▎` marks in gutter on edited lines | edited after Send to Recast |
| recast-length-warning | view | recast-request | Content-Length auto/mismatch/missing notice | body edited |
| recast-withheld-vars | view | recast | Withheld/undefined `{{var}}` notice | request uses variables |
| recast-hook-note | view | recast | `hook <name> + vars applied on cast` | hooks enabled |
| recast-rename | modal | recast | `Rename tab` | an item |
| recast-close-confirm | modal | recast | `┏ Close tab?` / `Close N other tabs?` | edited item |
| recast-tab-menu | menu | recast | Item menu: rename, duplicate, close, close others | an item |
| recast-template-picker | menu | recast | `Target https://…`; `Template: #N GET … · Cookie, Authorization carried`; picker list incl. `Plain GET (no session)` | opened from a service with history |
| recast-follow-redirect | modal | recast | `┏ Follow redirect?` | 3xx response |
| cast-settings | pane | recast | `Cast Settings` pane; tabs `sel  req  resp  opts` | an item; 3rd column ≥200 cols |
| cast-settings-options | view | cast-settings | `opts` tab: follow redirects, HTTP/2, timeouts | none |
| cast-settings-selection | view | cast-settings | `sel` tab: decoded layers of the selection | selection in request |
| cast-edit-decoded | modal | cast-settings | `┏ Edit decoded` (or refused for read-only) | selection decoded |
| cast-transmute-selection | modal | cast-settings | `Transmute selection` | selection |
| recast-group-dialog | modal | recast | `┏ Group` members, send mode, captures | ≥1 item |
| recast-group-bar | view | recast | `[ Cast group ]` + group chip in bar; status `Recast › <group> · k of n` | item in a group |
| recast-cast-group-confirm | modal | recast | `┏ Cast group?` | group with members |
| recast-group-delete | modal | recast-group-dialog | `Delete group?` | a group |
| recast-not-sent | view | recast-response | `not sent · <reason>` | group cast stopped early |
| recast-bench-menu | menu | rail-bench | Bench tree menu (group headings, members) | items on bench |
| recast-marked-menu | menu | recast | Menu acting on marked bench items (make group) | Mark rows on bench |

## Ritual

| id | kind | parent | screen signature | preconditions |
|---|---|---|---|---|
| ritual | view | app | Panes `▸ Template · N §`, `Positions · Sniper/Cluster bomb/…` | none |
| ritual-template | pane | ritual | `Template · N §` editor with `§` markers | a request sent to Ritual |
| ritual-positions | pane | ritual | `Positions · <attack type>` list | template |
| ritual-payloads | pane | ritual | `▸ Payloads · N requests`; `Payload set` fields | template |
| ritual-oracle-payloads | view | ritual-payloads | Oracle payloads type: off / unreachable notes | Oracle payload type chosen |
| ritual-options | pane | ritual | `▸ Options` engine options, grep rules | none |
| ritual-out-of-scope | modal | ritual | `┏ Attack a host out of scope?` | target out of scope |
| ritual-results | view | ritual | `▸ Results · N of M`, `Request`, `Response` panes | attack run |
| ritual-results-menu | menu | ritual-results | Row menu: send to Recast/Comparer, mark A (Scry), outliers… | results |
| ritual-results-marked | view | ritual-results | `▸ Results · N marked` | rows marked |
| ritual-quick-cast-results | view | ritual-results | Results with `Δ ≠ differs N%` diff column | Quick Cast run |

## Insertion points and Quick Cast

| id | kind | parent | screen signature | preconditions |
|---|---|---|---|---|
| insertion-mode | view | recast/traffic editor | Candidate highlights in the request; legend `param.value  q=abc  1/2`; status names the mode | request editor with params |
| insertion-dropdown | menu | insertion-mode | `┏ <context> · N checks match`; `Saved Casts`; checks list | a point chosen |
| insertion-no-checks | menu | insertion-mode | Header `no checks for <label>` | point with no check |
| quick-cast-menu | menu | app | `┏ Quick Cast · N bytes: <text> → <host>` | text selected in a request |
| quick-cast-new | modal | quick-cast-menu | `┏ New Cast → <host>`; fields Name/Payloads/From/To/Step/Insert/Encoding/Save | selection |
| quick-cast-from-file | modal | quick-cast-menu | `┏ Quick Cast from file → <host>` | selection |
| quick-cast-proposed | modal | quick-cast-menu | `┏ Proposed Cast → <host>` | Apprentice proposal |
| quick-cast-overwrite | modal | quick-cast-new | `Overwrite the saved Cast?` | same name saved |

## Transmuter

| id | kind | parent | screen signature | preconditions |
|---|---|---|---|---|
| transmuter | view | app | `▸ Input` then `Output 1 · <op> · N B`, `Output 2 …` chain | none |
| transmuter-jwt | view | transmuter | `▸ Input · N B · JWT` with decoded parts | JWT input |
| transmuter-decode-picker | menu | transmuter | Operation picker over `Input · N B` | input |
| transmuter-panel-menu | menu | transmuter | Panel menu over a chain step | input |
| recipe-view | view | transmuter | `▸ Recipe · N steps`, `Operations · 146`, `Input · N B`, `Output · N B  text hex` | recipe view selected |
| recipe-add-operation | menu | recipe-view | `Add operation · 146` searchable list | none |
| recipe-step-menu | menu | recipe-view | `Edit arguments` etc. | a step |
| recipe-suggest | modal | recipe-view | `┏ Suggest recipe · for the input`; `Crib`, `[ ] Intensive`, `score`; `[ Insert ] [ Close ]` | input present |
| recipe-open | modal | recipe-view | `Open recipe` library list | none |
| recipe-save-as | modal | recipe-view | `Save recipe as` | steps |
| recipe-details | modal | recipe-view | `Recipe details` (Name, Description) | none |
| recipe-share | modal | recipe-view | `┏ Share <name>` share string | steps |
| recipe-export | modal | recipe-view | `Export recipe` | steps |
| recipe-import | modal | recipe-view | `Import recipe` | none |
| recipe-hmac-key | modal | recipe-view | `HMAC key` field | HMAC step |
| recipe-failed | view | recipe-view | `Output · stopped at step N · N B in` | failing step |

## Comparer

| id | kind | parent | screen signature | preconditions |
|---|---|---|---|---|
| comparer | view | app | `▸ Item 1 · #N`, `Item 2 · #N`, `Item 1 diff · …`, `Item 2 diff · …` | none (empty without items) |
| comparer-list-menu | menu | comparer | `┏ #N · <label>` item menu | items |
| comparer-diff-menu | menu | comparer | Diff menu: words/bytes, first/last difference | two items |
| comparer-stacked | view | comparer | Lists above diffs stacked | narrow |

## Message views (shared by every editor)

| id | kind | parent | screen signature | preconditions |
|---|---|---|---|---|
| message-editor | pane | any | `Ln N, Col N · N/N B` status; `read-only · JSON · ascii · CRLF` | a message |
| message-brief | view | message-editor | `brief` selected: `+N Host · User-Agent …` folded headers | a message |
| message-raw | view | message-editor | `raw` selected: numbered raw lines | a message |
| message-hex | view | message-editor | `hex` selected: offset/hex/ascii | a message |
| message-render | view | message-editor | `render` selected: rendered body (`html.text`, `html.source`, picture, pdf) | a response |
| render-states | view | message-render | `pending` / `no engine` / `failed` / `Chromium unavailable` / timeout text | Render chosen |
| message-truncated | view | message-editor | `Showing first 256 KiB of N MiB` | big body |

## Settings

| id | kind | parent | screen signature | preconditions |
|---|---|---|---|---|
| settings | view | app | `Sections` list + `▸ <Section> · [<table>]` pane | none |
| settings-section | pane | settings | e.g. `▸ Mouse · [mouse]`, `Proxy · [proxy] · restart`; sections Proxy, Browser, Display, Mouse, Clipboard, Render, Oracle, Apprentice, Scanner, Jobs, Findings, Target, Wordlists, Startup, Tutorial, Logging, Project | none |
| settings-readonly-sections | pane | settings | `── read-only ──` then Editors, Tools, Actions, Keymap, Files | none |
| settings-problems | pane | settings | `▸ Problems` | config problems exist |
| settings-keymap | pane | settings | `▸ Keymap · keymap.toml` (conflicts listed) | none |
| settings-wordlists | pane | settings | `▸ Wordlists · [wordlists]`; add-name field | none |
| settings-apprentice | pane | settings | `▸ Apprentice · [apprentice]` API key, memory, tasks | none |
| settings-guard | modal | settings | `Stop verifying upstream certificates?` / `Skip Oracle certificate checks?` | toggling a guarded value |
| settings-api-key-remove | modal | settings-apprentice | `Remove the API key?` | key stored |
| settings-secret | view | settings-section | secret value hidden/revealed | secret field |
| tutorial-forget-confirm | modal | settings | `Forget tutorial progress?` | none |

## Extensions and plugin tabs

| id | kind | parent | screen signature | preconditions |
|---|---|---|---|---|
| extensions | view | app | `▸ Extensions (N)` + `Details` | none |
| extensions-row-menu | menu | extensions | Enable/disable/unload/reload rows | a plugin row |
| extensions-operations | view | extensions | Details list plugin operations | plugin with operations |
| plugin-tab | view | app | Plugin-declared pane, e.g. `━ ▸ Hosts · N rows`; loading / waiting / error / unsupported states | a plugin with a tab loaded |
| plugin-actions-menu | menu | plugin-tab | Plugin actions menu | plugin declares actions |
| plugin-row-menu | menu | plugin-tab | Row menu of plugin table | plugin table rows |

## Dashboard

| id | kind | parent | screen signature | preconditions |
|---|---|---|---|---|
| dashboard | view | app | Context ` Dashboard`; `▸ Tasks` + `Event log` | none |

## Tutorial and tips

| id | kind | parent | screen signature | preconditions |
|---|---|---|---|---|
| tutorial-map | modal | app | `┏ Tutorial`; chapters; `leads found N of 3` | tutorial started |
| tutorial-callout | popup | app | `Tutorial · <chapter>` callout with tail; Look/Press/Do step text; `[ Back ]` `[ Skip tour ]` | tutorial running |
| tutorial-strip | pane | app | Strip `Tutorial · <chapter>` with `leads found N of 3` | tutorial running, small window |
| tutorial-not-yet | popup | tutorial-callout | step says it is not done yet | step not met |
| tutorial-last | modal | app | `┏ Tutorial complete` | tutorial finished |
| practice-tasks | modal | app | `┏ Practice` task list | none |
| first-visit-tour | popup | app | `┏ Tour · <tool>` | first visit to a tool, mode Full/tips |
| live-tip | popup | app | `┏ Tip` with `Don't show again` | tips mode, not during tutorial |
| example-restart-confirm | modal | app | Restart into a fresh example project | none |

## Appendix: classic shell (`[ui] shell = "classic"`)

Not default. Differences: a **tab bar** (`Dashboard Proxy Recast Ritual Target Scanner Transmuter Comparer Logger Findings Tools Oracle Canary Extensions Settings Apprentice`, `‹ ›` overflow) instead of lenses/context line/rail; every pane boxed `┌ Title ┐`/`┏ ▸ Title ┓`. Extra classic-only surfaces: Proxy sub-tabs `Intercept · HTTP history · WebSockets history`; Target views `Site map` (`▸ Site map · N hosts` + `Contents`), `Services` (`Services · N hosts`, `Service · 443/tcp`, `Host · <ip>`), `Graph` (`▸ Graph · <node>`, 3-column ≥120); Logger as its own tab (`▸ Log · N`, `pause  clear…`); Scanner, Tools, Oracle, Canary as their own tabs; Apprentice as a tab; Recast item tab strip; Go menu lists tools instead of lenses; Space menu has no lens group. Recast action bar, change marks and Cast Settings pane are lens-only.

Total surfaces: 274
