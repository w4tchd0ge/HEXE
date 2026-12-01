# UI audit 2026-11-24 — synthesis

Source: the 18 group reports in `audit/` plus the app-wide findings in `conventions.md` §4.6 (GLOBAL-01..14).
368 group findings + 14 global. Severity: **4 blocker, 78 major, 211 minor, 75 polish** (groups). Bucket: 304 fix now, 64 need an owner decision.
The frame itself is sound (context row, status row, give-way order, live-keymap hints, NO_COLOR focus). Most of the damage is in a few repeated patterns.

## 1. Blockers (a task cannot be done)

| id | what |
|---|---|
| MAP-01 | Discovered URLs table takes the keys but is never drawn |
| FINDINGS-01 | A finding made from a scan issue has no way back to its request |
| CANARY-01 | Hits and Canaries lists do not scroll; the selection leaves the pane |
| APPRENTICE-01 | At 80x24 a waiting request's body and all its buttons are cut off |

## 2. Themes (cross-group patterns, worst first)

1. **Pivots and menu rows that do nothing, silently.** MENU-01..04, MAP-02, MAP-03, MAP-05, SCAN-01, SCAN-03, FINDINGS-02, FINDINGS-03, CANARY-03, ORACLE-01, COMPARER-02, GLOBAL-07. Likely shared roots: nav pivots to a service/host, and Send to Recast from evidence rows.
2. **No way back from evidence to the request; evidence views show the wrong thing.** FINDINGS-01, FINDINGS-04, SCAN-02, SCAN-05, CANARY-02, CANARY-04, EDITOR-03.
3. **Outcomes with no feedback.** RECAST-01, RECAST-05, GROUP-02, SCAN-04 (delete all, no confirm), SCAN-06, INSERT-01, JOBS-01, HELD-01, HELD-03, TRANSMUTER-01, RITUAL-01, RITUAL-02, TRAFFIC-02, TRAFFIC-03, TRAFFIC-04, GLOBAL-05 (toasts not retrievable).
4. **Modes, dialogs and help disagree on which keys are live.** QUICK-01 (Resize mode edits the request underneath), QUICK-02, QUICK-03, APPRENTICE-04, GROUP-03, CAST-01, RITUAL-04, RUN-01, RUN-02, SETTINGS-03, TUTORIAL-02.
5. **80x24 cuts.** APPRENTICE-01, TUTORIAL-03, EDITOR-02, FINDINGS-05, RUN-03, RENDER-01, SHELL-06.
6. **Safety and trust wording.** SHELL-01 (target address shown as the proxy listener), SCOPE-01 (scope confirm does not name everything), APPRENTICE-05 (Tier 2 starts from the palette with no question), APPRENTICE-02, ONBOARD-02 (one Enter flips the app to 16 colours/ASCII, saved).
7. **Rendering, app-wide.** GLOBAL-01 (emoji modifiers/flags leave stale cells), GLOBAL-02 (insertion candidates 1.45:1 contrast), GLOBAL-04, GLOBAL-09, GLOBAL-10.

## 3. Proposed fix batches (one checklist item each, normal agent process)

| batch | content | size |
|---|---|---|
| UA1 | the 4 blockers | ~½ day |
| UA2 | theme 1 + 2: dead pivots, evidence → request, evidence views | ~1–2 days |
| UA3 | theme 3: feedback for cast/scan/group/held/ritual/traffic outcomes | ~1 day |
| UA4 | theme 4 + 5: mode/help key truth, 80x24 cuts | ~1 day |
| UA5 | theme 6 + 7: safety wording, GLOBAL-01/02/04 | ~½–1 day |
| UA6 | remaining fix-now minors and polish, per group | ~2–3 days, splits by group |

Each batch carries its majors' acceptance lines from the group report verbatim.

## 4. Owner decisions (major ones; 64 in total incl. minors)

TRAFFIC-01 (show in-flight requests), TRAFFIC-05 (which columns fold), HELD-02, HELD-04, RECAST-02 (old attempts read-only?), RECAST-03 (stack threshold), RECAST-04 (wrap or stop at the end), GROUP-01 (group preview on the bar), RITUAL-03 (target next to the estimate / confirm big attacks), COMPARER-01 (filler rows in diffs), JOBS-02, APPRENTICE-03 (hide = deny), SETTINGS-01, TUTORIAL-04, TUTORIAL-05 (first-run order), START-01, EDITOR-01 (in-editor find), GLOBAL-05 (toasts into the Event log). Each report lists options with a recommendation.
Default-chord questions (EDITOR-01, TUTORIAL-01 `view.raw`/`view.brief`) go to the provisional table in `docs/ux/keybindings.md` §3.11, not here.

## 5. Full index

| group | id | sev | bucket | title |
|---|---|---|---|---|
| g01-shell | SHELL-01 | major | fix now | Row 0 shows the target's address where a reader expects the proxy listener |
| g01-shell | SHELL-02 | minor | fix now | A focused rail leaves the list's hints in the status row, and `Enter open` is false |
| g01-shell | SHELL-03 | minor | fix now | At 120 columns the Traffic line shows fewer chips and a barer count than at 80 |
| g01-shell | SHELL-04 | minor | fix now | A collapsed view switcher does not look like a switcher |
| g01-shell | SHELL-05 | minor | fix now | A toast under an open quick menu hides the menu's key line |
| g01-shell | SHELL-06 | minor | fix now | Mark rows at 80 columns drops `Enter act` and keeps `│ Intercept off` |
| g01-shell | SHELL-07 | minor | owner | A toast replaces every hint even when 100 cells are free |
| g01-shell | SHELL-08 | minor | owner | The two global menus outrank the pane's own keys; `. pivot` and `/ filter` show only from about 150 columns |
| g01-shell | SHELL-09 | minor | owner | Below 150 columns the project name is not on screen in Traffic and Map |
| g01-shell | SHELL-10 | minor | owner | The compact chord notation is explained nowhere |
| g01-shell | SHELL-11 | minor | owner | The same top-left click opens the lens menu at 80/120 and the project picker at 200 |
| g01-shell | SHELL-12 | polish | fix now | Filled controls show no hover |
| g01-shell | SHELL-13 | polish | fix now | The Apprentice chip is glued to the pane name |
| g01-shell | SHELL-14 | polish | fix now | The exchange line is blank when nothing is selected in Traffic |
| g01-shell | SHELL-15 | polish | fix now | Classic shell at 120 columns shows the project name nowhere |
| g02-quick | QUICK-01 | major | fix now | Resize mode passes every unbound key to the pane below; in Recast it edits the request |
| g02-quick | QUICK-02 | major | fix now | Help opened inside Mark rows or Resize lists the list's keys as "Here" and the mode's keys as "not active" |
| g02-quick | QUICK-03 | major | fix now | The palette finds nothing useful for `help` or `event` |
| g02-quick | QUICK-04 | minor | fix now | At 80 columns the Mark rows bar drops `Enter act` and keeps `M-; menu` |
| g02-quick | QUICK-05 | minor | fix now | `Enter` with nothing marked looks dead; its message arrives after the mode is left |
| g02-quick | QUICK-06 | minor | fix now | A refused Space-menu row says only `not here` |
| g02-quick | QUICK-07 | minor | owner | The Go menu does not say what any place is |
| g02-quick | QUICK-08 | minor | owner | The same destination has a different letter in the Go menu and the Space menu |
| g02-quick | QUICK-09 | minor | fix now | Help's "Here" is an internal breadcrumb and does not lead with the screen's main actions |
| g02-quick | QUICK-10 | minor | fix now | The palette shows no count and no "more" cue |
| g02-quick | QUICK-11 | minor | fix now | Resize bar names only `←→` although the active split may need `↑↓`, and never names `Tab` |
| g02-quick | QUICK-12 | polish | fix now | Weak fuzzy matches are listed instead of "No matching actions" |
| g02-quick | QUICK-13 | polish | fix now | Help spends its second line on an absolute path of the user's machine |
| g02-quick | QUICK-14 | polish | fix now | Help's footer does not say how to scroll |
| g02-quick | QUICK-15 | polish | fix now | A prompt-line error has no mark besides colour and weight |
| g02-quick | QUICK-16 | polish | owner | At 200 columns a click where the lens chip sits opens the project dialog; the lens menu rows show two chords out of thirteen |
| g03-dialogs | MENU-01 | major | fix now | Pivot rows that do nothing and say nothing |
| g03-dialogs | MENU-02 | major | fix now | A Map path with a request behind it has no Send to Recast in its menu |
| g03-dialogs | MENU-03 | major | fix now | `→ the request behind this finding` sends to Recast without saying so |
| g03-dialogs | MENU-04 | major | fix now | A menu opened with the mouse hides its pivot rows and stays short |
| g03-dialogs | MENU-05 | minor | fix now | A key printed in the menu does something else inside the menu |
| g03-dialogs | MENU-06 | minor | owner | Typing a letter runs a row, and nothing says so |
| g03-dialogs | MENU-07 | minor | fix now | Menu title names the wrong thing |
| g03-dialogs | MENU-08 | minor | fix now | The paging cue is drawn over the title |
| g03-dialogs | MENU-09 | minor | owner | The request-editor menu pages at 80x24 |
| g03-dialogs | MENU-10 | minor | fix now | Quick Cast cuts check names at 40 characters at every width |
| g03-dialogs | MENU-11 | minor | fix now | Every severity in Quick Cast is red |
| g03-dialogs | MENU-12 | minor | fix now | `Pivot · loading… loading`, and Enrich rows that read as remarks |
| g03-dialogs | MENU-13 | minor | fix now | The same destination twice in one menu |
| g03-dialogs | MENU-14 | minor | fix now | Quick Cast does not say what it will hit or that `Enter` sends |
| g03-dialogs | DLG-01 | minor | fix now | A tall result or review dialog covers the status row and hides how to scroll |
| g03-dialogs | DLG-02 | minor | fix now | After a failed pipe the error text is the last thing shown |
| g03-dialogs | DLG-03 | minor | fix now | A dialog title longer than the box is cut by the corner |
| g03-dialogs | DLG-04 | minor | fix now | Two looks for "this command will run" |
| g03-dialogs | DLG-05 | minor | fix now | After `Continue with defaults` nothing says the config is not loaded |
| g03-dialogs | DLG-06 | polish | fix now | The pipe result's key line names one of its four keys |
| g03-dialogs | DLG-07 | polish | fix now | `Project database was damaged` has two buttons that do the same |
| g03-dialogs | DLG-08 | polish | owner | Body alignment differs between dialogs of the same widget |
| g03-dialogs | MENU-15 | polish | fix now | The Hooks menu is an empty state drawn as menu rows |
| g03-dialogs | MENU-16 | polish | fix now | Row indent changes between menus |
| g04-traffic | TRAFFIC-01 | major | owner | A request in flight has no row; a hung one appears only after the client gives up |
| g04-traffic | TRAFFIC-02 | major | fix now | An active status filter has no chip; at 120 columns the filter slot and `clear` vanish as well |
| g04-traffic | TRAFFIC-03 | major | fix now | `status:404` in Traffic › proxy gives a silent empty list |
| g04-traffic | TRAFFIC-04 | major | fix now | A failed row says only `ERR`; the reason needs the peek or the opened exchange, and is cut there |
| g04-traffic | TRAFFIC-05 | major | owner | Constant columns leave the table: Status, Size and Type become crumbs and the table changes shape with every filter |
| g04-traffic | TRAFFIC-06 | minor | fix now | Nothing is selected on arrival or after a filter; `Enter open` then does nothing and says nothing |
| g04-traffic | TRAFFIC-07 | minor | fix now | Sockets: `Enter open` opens nothing, no message beside the list on wide screens, a stale message under a filter with no hits |
| g04-traffic | TRAFFIC-08 | minor | fix now | The screen's own navigation keys are not in help |
| g04-traffic | TRAFFIC-09 | minor | owner | Wider screens show fewer columns and still cut the path |
| g04-traffic | TRAFFIC-10 | minor | fix now | The header menu is titled `Pivot · request #6` and starts scrolled past seven pivot rows |
| g04-traffic | TRAFFIC-11 | minor | fix now | A comment is invisible in the list, and at 80 columns anywhere |
| g04-traffic | TRAFFIC-12 | minor | fix now | The error text in the response pane is a raw error chain, wrapped mid-phrase, with no next step |
| g04-traffic | TRAFFIC-13 | minor | fix now | Empty states use classic names and one line that cannot apply |
| g04-traffic | TRAFFIC-14 | minor | fix now | At 80x24 the list footer drops the pivot keys and keeps `^G go to`; the exchange footer never names `Tab` |
| g04-traffic | TRAFFIC-15 | minor | fix now | Peek has no click target; the view switches have no key and no footer hint |
| g04-traffic | TRAFFIC-16 | minor | fix now | Marked rows can only be highlighted, copied or deleted |
| g04-traffic | TRAFFIC-17 | minor | owner | At 80x24 the opened exchange is two 39-cell panes with no one-pane form |
| g04-traffic | TRAFFIC-18 | polish | fix now | Sizes are written three ways on one screen |
| g04-traffic | TRAFFIC-19 | polish | fix now | `Response !` has no explanation |
| g04-traffic | TRAFFIC-20 | polish | owner | Highlight colour is hue only |
| g04-traffic | TRAFFIC-21 | polish | owner | Classic history at 80x24 shows 8 rows and the Path column is 18 cells |
| g05-logger-held | HELD-01 | major | fix now | With the proxy stopped, Held says it is waiting for requests on an address nobody is listening on |
| g05-logger-held | HELD-02 | major | owner | The key that dismisses the Held tour box is typed into the held request |
| g05-logger-held | HELD-03 | major | fix now | `Ctrl+T` releases every held request without saying so |
| g05-logger-held | HELD-04 | major | owner | `Enter` on a newly parked request puts a blank line above the request line |
| g05-logger-held | HELD-05 | minor | fix now | At 80 columns the footer of a parked request offers Forward only |
| g05-logger-held | HELD-06 | minor | fix now | Help's "Here" section for Held does not list Forward, Drop or the intercept toggle |
| g05-logger-held | HELD-07 | minor | fix now | Pending list: `/` answers with a cut "not available yet", `Del` does nothing |
| g05-logger-held | HELD-08 | minor | fix now | Responses and WebSocket interception have no key and no menu row |
| g05-logger-held | HELD-09 | minor | fix now | Held menu at 80x24: editor rows push the copy rows off the menu |
| g05-logger-held | HELD-10 | minor | owner | Nothing on the screen says what the browser gets, or how long it has waited |
| g05-logger-held | HELD-11 | polish | owner | Toolbar: a disabled button differs by colour only, and the switch is labelled with a state |
| g05-logger-held | LOGGER-01 | minor | fix now | The cleared log tells the user to right-click; the key and palette route are not named |
| g05-logger-held | LOGGER-02 | minor | fix now | `Clear the log?` does not say how many rows, that it can be undone, or what `Enter` does |
| g05-logger-held | LOGGER-03 | minor | fix now | Source chips disappear with width and with the crumbs; then only the palette can set them |
| g05-logger-held | LOGGER-04 | minor | fix now | An unreadable filter term gives an empty list and no error |
| g05-logger-held | LOGGER-05 | minor | fix now | With rows in the log the footer never offers pause; the resume toast is cut |
| g05-logger-held | LOGGER-06 | minor | fix now | Empty panes name the wrong place and, with the proxy stopped, a dead address |
| g05-logger-held | LOGGER-07 | polish | owner | The view keeps scrolling under a selection in mid-list until that row reaches the top |
| g05-logger-held | LOGGER-08 | polish | fix now | Count on the context line has three forms |
| g06-recast | RECAST-01 | major | fix now | A cancelled cast leaves no trace and looks like a request that was never sent |
| g06-recast | RECAST-02 | major | owner | Typing into an older attempt silently replaces the unsent draft |
| g06-recast | RECAST-03 | major | owner | At 80 columns request and response stay side by side at 38 cells each |
| g06-recast | RECAST-04 | major | owner | `Alt+.` on the last tab and `Alt+,` on the first leave Recast for another tool |
| g06-recast | RECAST-05 | major | fix now | A pending cast shows no elapsed time |
| g06-recast | RECAST-06 | minor | fix now | The attempt being shown is marked only by an underline on its number |
| g06-recast | RECAST-07 | minor | fix now | A failed cast shows raw library and OS error text |
| g06-recast | RECAST-08 | minor | fix now | The tab strip hides most tabs while cells stay empty, and never says how many are hidden |
| g06-recast | RECAST-09 | minor | fix now | Footer hints: history names only the forward key, the target field has no `Enter`, and 80 columns lose history and tabs |
| g06-recast | RECAST-10 | minor | fix now | Target errors are toasts only, and the open field gives no sign of the error |
| g06-recast | RECAST-11 | minor | fix now | The first-visit tour box draws its pointer inside its own title (`To▲r · Recast`) |
| g06-recast | RECAST-12 | minor | fix now | `[ Cast ]` and `[ Group… ]` look available when they cannot act |
| g06-recast | RECAST-13 | minor | fix now | With a draft in the editor the response pane does not say which attempt it belongs to |
| g06-recast | RECAST-14 | minor | fix now | Tab menu: a cut label and a reason that does not fit the tab |
| g06-recast | RECAST-15 | minor | fix now | The template feature is described with a classic name and cannot be found from Recast |
| g06-recast | RECAST-16 | polish | fix now | Sizes and times do not use the app's units |
| g06-recast | RECAST-17 | polish | fix now | `Rename tab` puts its help between the field and the buttons in a different order from every shared dialog |
| g06-recast | RECAST-18 | polish | fix now | The empty state names no key for pasting |
| g06-recast | RECAST-19 | polish | fix now | `Response !` has no explanation |
| g06-recast | RECAST-20 | polish | owner | `Send to Recast` inside Recast, and a 28-row pane menu |
| g07-recast-groups | GROUP-01 | major | owner | A group send states neither its target set nor its consequence before it goes |
| g07-recast-groups | GROUP-02 | major | fix now | After a group send only the shown item tells its result |
| g07-recast-groups | GROUP-03 | major | fix now | Group dialog: keys shown nowhere, and `Enter` on `Mode … ▾` commits the dialog |
| g07-recast-groups | CAST-01 | major | fix now | Transmute picker never names the key that applies |
| g07-recast-groups | GROUP-04 | minor | fix now | The send mode drops off the chip at 120 and 80 columns |
| g07-recast-groups | GROUP-05 | minor | fix now | A group send writes a `Cookie` header into another member's request without saying so |
| g07-recast-groups | GROUP-06 | minor | fix now | Edit dialog: two fields on one row share one cursor mark, and `Tab` starts in the middle |
| g07-recast-groups | GROUP-07 | minor | fix now | `Cast group?` cuts its consequence line |
| g07-recast-groups | GROUP-08 | minor | fix now | Mode menu: notes read as rows, mode names are unexplained |
| g07-recast-groups | GROUP-09 | minor | fix now | Nothing on screen says what a group is for |
| g07-recast-groups | GROUP-10 | minor | fix now | Stacked dialogs and a stale status row (CONV-24 applied here) |
| g07-recast-groups | GROUP-11 | minor | fix now | Group verbs without a chord; under 150 columns no group menu on the keyboard |
| g07-recast-groups | CAST-02 | minor | fix now | Cast Settings footer: hints that only refuse, and the view keys missing |
| g07-recast-groups | CAST-03 | minor | fix now | At 80 columns the focused pane is titled `Settings` |
| g07-recast-groups | CAST-04 | minor | fix now | Text cut at the pane's edge with no cue |
| g07-recast-groups | CAST-05 | minor | fix now | Options view: no row cursor, active value marked by underline only, a button drawn in prose |
| g07-recast-groups | CAST-06 | minor | fix now | `Follow redirect?` asks twice for one hop and cuts the reason |
| g07-recast-groups | CAST-07 | minor | fix now | Cast Settings dialogs do not follow the dialog recipe (CONV-24 applied here) |
| g07-recast-groups | CAST-08 | minor | fix now | What "Cast Settings" is cannot be told from the pane |
| g07-recast-groups | CAST-09 | polish | owner | Cast Settings is a column only from 182 cells |
| g07-recast-groups | CAST-10 | polish | owner | A new selection does not bring the selection view forward |
| g07-recast-groups | GROUP-12 | polish | fix now | Bench group menu has no rule between group rows and item rows |
| g08-ritual | RITUAL-01 | major | fix now | A position added with nothing selected is invisible |
| g08-ritual | RITUAL-02 | major | fix now | After adding a payload, the "add the next one" field is open but not drawn |
| g08-ritual | RITUAL-03 | major | owner | Start fires from any view with the target shown on only one of them |
| g08-ritual | RITUAL-04 | major | fix now | `Replace N results?` uses the `Tab, Enter` key line and names the wrong place |
| g08-ritual | RITUAL-05 | major | fix now | After "Send to Ritual" nothing says how to reach the new tab |
| g08-ritual | RITUAL-06 | minor | fix now | Progress, row count and table disagree while an attack runs |
| g08-ritual | RITUAL-07 | minor | fix now | A paused attack is called "running" |
| g08-ritual | RITUAL-08 | minor | fix now | The results table does not say which position a row tested |
| g08-ritual | RITUAL-09 | minor | fix now | The form's own keys are in no footer, help group or menu |
| g08-ritual | RITUAL-10 | minor | fix now | A form shows no row cursor until the first key |
| g08-ritual | RITUAL-11 | minor | fix now | Result filters have a click target and a palette row but no key or menu row |
| g08-ritual | RITUAL-12 | minor | fix now | `Enter` on a `‹ … ›` row changes the value |
| g08-ritual | RITUAL-13 | minor | fix now | A rejected option value is reported only by a toast |
| g08-ritual | RITUAL-14 | minor | owner | `§` is the screen's word for a position but is never drawn in the template |
| g08-ritual | RITUAL-15 | minor | fix now | An empty new tab does not say how to get a request into it |
| g08-ritual | RITUAL-16 | polish | fix now | Local convention fixes on the strip, target row and table |
| g08-ritual | RITUAL-17 | polish | fix now | At 80 columns the state word is cut before the chord labels are |
| g08-ritual | RITUAL-18 | polish | fix now | The table gives no cue that rows are off screen |
| g08-ritual | RITUAL-19 | polish | fix now | `▶ Start` looks available when there is nothing to send |
| g08-ritual | RITUAL-20 | polish | fix now | `Send to Ritual` inside Ritual does not say it makes another tab |
| g08-ritual | RITUAL-21 | polish | owner | Position list labels repeat themselves |
| g09-transmuter-comparer | TRANSMUTER-01 | major | fix now | A hand-edited output still claims to be the transform's result, and the edit is discarded without a word |
| g09-transmuter-comparer | COMPARER-01 | major | owner | The two sides of a diff are not aligned row for row |
| g09-transmuter-comparer | COMPARER-02 | major | fix now | No way from an item back to the request it came from |
| g09-transmuter-comparer | COMPARER-03 | minor | fix now | The right half is one column narrower, so identical text wraps differently |
| g09-transmuter-comparer | COMPARER-04 | minor | owner | Remove, Clear and Swap have no key; `Del` on an item is silent; Clear cannot be undone |
| g09-transmuter-comparer | COMPARER-05 | minor | fix now | After the pick changes, the old diff stays with nothing saying it is stale |
| g09-transmuter-comparer | COMPARER-06 | minor | fix now | `Enter` compares, but no footer, help row or empty state says so |
| g09-transmuter-comparer | COMPARER-07 | minor | fix now | The empty state names an action but no key for it |
| g09-transmuter-comparer | COMPARER-08 | minor | fix now | List rows of similar items cannot be told apart |
| g09-transmuter-comparer | COMPARER-09 | minor | owner | Two copies of the same list to pick two items |
| g09-transmuter-comparer | COMPARER-10 | minor | owner | Removed and Added differ by hue only in colour, and the legend is dropped at 80 columns |
| g09-transmuter-comparer | COMPARER-11 | minor | fix now | Hex comparison loses the ASCII column below 200 columns |
| g09-transmuter-comparer | TRANSMUTER-02 | minor | owner | `Clear Transmuter` wipes the typed input and the chain at once, with no undo |
| g09-transmuter-comparer | TRANSMUTER-03 | minor | fix now | `✕` and `Remove transform` drop every panel below without saying so |
| g09-transmuter-comparer | TRANSMUTER-04 | minor | owner | A step in the middle cannot be removed or moved |
| g09-transmuter-comparer | TRANSMUTER-05 | minor | fix now | The panel menu does not say which panel it acts on, and the focus mark disappears while it is open |
| g09-transmuter-comparer | TRANSMUTER-06 | polish | owner | With four or more steps at 80x24 the input is off screen and nothing sums up the chain |
| g09-transmuter-comparer | TRANSMUTER-07 | polish | fix now | The decode error quotes a byte value, not the character |
| g09-transmuter-comparer | COMPARER-12 | polish | fix now | A stepped-to difference lands on the last visible row |
| g10-map | MAP-01 | blocker | fix now | Discovered URLs: the table takes the keys but is never drawn |
| g10-map | MAP-02 | major | fix now | Pivot rows that point at a service or host change nothing and say nothing |
| g10-map | MAP-03 | major | fix now | `Enter open` on the `Imports` card row does nothing |
| g10-map | MAP-04 | major | fix now | The card cuts its sections at a fold and hides the `Next` rows with no cue |
| g10-map | MAP-05 | major | fix now | The tree's fastest pivots are not shown on the tree |
| g10-map | MAP-06 | minor | fix now | `s` on a service is listed in help and does nothing under the lens |
| g10-map | MAP-07 | minor | fix now | Masked values say `click reveals`; the key route is the palette only |
| g10-map | MAP-08 | minor | fix now | Card rows are not in columns |
| g10-map | MAP-09 | minor | fix now | Returning from a drilled node restores the row but not the scroll |
| g10-map | MAP-10 | minor | owner | `t` leaves a filter in Traffic and offers no way back |
| g10-map | MAP-11 | minor | fix now | After an import the host row is folded |
| g10-map | MAP-12 | polish | fix now | Footer hints stay while there is no row |
| g10-map | MAP-13 | polish | fix now | `Status` bar and scope dot have no legend on the screen |
| g10-map | MAP-14 | polish | fix now | A cut path row loses its method tag; the cookie count differs between two cards |
| g11-map-scope-run | RUN-01 | major | fix now | The nmap command review is a different dialog from every other run confirm |
| g11-map-scope-run | RUN-02 | major | fix now | `Esc` in the nmap command review also discards the scan form |
| g11-map-scope-run | SCOPE-01 | major | fix now | `Start the target scope?` does not name everything it puts in scope |
| g11-map-scope-run | RUN-03 | major | fix now | Out-of-scope confirm: title cut by the border with no mark and no `?` |
| g11-map-scope-run | RUN-04 | minor | owner | Cancel-default run confirms: three wordings, none says what `Enter` does |
| g11-map-scope-run | RUN-05 | minor | fix now | Run confirm: keys that work are missing from the key line, and `Esc cancels` is the first part dropped |
| g11-map-scope-run | RUN-06 | minor | fix now | Scrolled review: no hint that the body scrolls, and a toggle row can be off screen |
| g11-map-scope-run | RUN-07 | minor | fix now | The review dialog covers the status row at 80x24, and its buttons touch the border |
| g11-map-scope-run | RUN-08 | minor | fix now | Edit command: the focused argument is marked only by the terminal caret |
| g11-map-scope-run | RUN-09 | minor | fix now | `Scan with nmap`: `From scope · N include rules` stays under a hand-typed target |
| g11-map-scope-run | RUN-10 | minor | fix now | Batch: title count and filter disagree with the list behind it; long target lists fold to `+N more` |
| g11-map-scope-run | SCOPE-02 | minor | fix now | Path prompt keeps an error about a path that is no longer in the field |
| g11-map-scope-run | SCOPE-03 | minor | owner | `Also put localhost in scope?`: the body cannot be parsed, and two dialogs chain |
| g11-map-scope-run | SCOPE-04 | minor | fix now | Scope list at 80 columns: footer shows two of six actions; `Enter` (edit) is in no footer |
| g11-map-scope-run | SCOPE-05 | minor | fix now | Scope and credential dialogs: status row has no dialog title; import/export prompts hide Tab completion |
| g11-map-scope-run | CREDS-01 | minor | fix now | Credential form hint is cut at every size |
| g11-map-scope-run | RUN-11 | minor | fix now | Blocked-run and empty-state copy names places the lens does not have |
| g11-map-scope-run | RUN-12 | polish | fix now | Import follow-ups put their keys in the status row with `⏎`, and without verbs at 80 columns |
| g11-map-scope-run | RUN-13 | polish | fix now | Command block wraps with stray leading spaces |
| g11-map-scope-run | SCOPE-06 | polish | fix now | Scope header shows the absolute `scope.toml` path, cut at the right |
| g11-map-scope-run | CREDS-02 | polish | fix now | Form errors in lower case; disabled toolbar words differ between scope and creds |
| g11-map-scope-run | RUN-14 | polish | owner | Form keys live outside the keymap and the help overlay |
| g11-map-scope-run | RUN-15 | polish | owner | The wordlist menu replaces the confirm it belongs to |
| g12-jobs-scanner | SCAN-01 | major | fix now | Send to Recast on a scan issue does nothing, and its dead menu row hides the working pivot |
| g12-jobs-scanner | SCAN-02 | major | fix now | Issue detail cannot be scrolled, never shows the evidence, and its request view shows the response |
| g12-jobs-scanner | SCAN-03 | major | fix now | `t` opens Traffic with no row selected and nothing marks the evidence row |
| g12-jobs-scanner | SCAN-04 | major | fix now | `x` deletes all finished scans and their issues at once, with no confirm, toast or undo |
| g12-jobs-scanner | SCAN-05 | major | fix now | All issues of one scan look the same in the list |
| g12-jobs-scanner | INSERT-01 | major | fix now | A scan fired from insertion mode gives no feedback, then a stale `Scanning…` after it has finished |
| g12-jobs-scanner | SCAN-06 | major | fix now | No toast when a scan finishes or finds an issue |
| g12-jobs-scanner | JOBS-01 | major | fix now | The Jobs lens counts 0 while scan tasks exist |
| g12-jobs-scanner | JOBS-02 | major | owner | After a scan, Go ▸ Jobs lands on the empty `tools` view |
| g12-jobs-scanner | SCAN-07 | minor | fix now | The task footer always leads with `Del cancel` and omits the task's real actions |
| g12-jobs-scanner | SCAN-08 | minor | owner | The Issues pane is not tied to the selected task, and the position counter shows the task while Issues has focus |
| g12-jobs-scanner | SCAN-09 | minor | fix now | `Alt+I` on an issue says `Send to Ritual: not available yet` while the pivot menu offers Send to Ritual |
| g12-jobs-scanner | SCAN-10 | minor | fix now | At 80 columns the task table drops the Issues count |
| g12-jobs-scanner | SCAN-11 | minor | fix now | Scans and Jobs menus: the pivot block is scrolled away and the title names a request |
| g12-jobs-scanner | SCAN-12 | minor | fix now | Rerun form: most of its keys are shown nowhere |
| g12-jobs-scanner | SCAN-13 | minor | fix now | Rerun form at 80x24 covers the task it reruns and the card it compares with |
| g12-jobs-scanner | SCAN-14 | minor | fix now | Cancel-scan dialog: title cut without a mark, body line cut, two buttons that both say Cancel |
| g12-jobs-scanner | SCAN-15 | minor | owner | The issue detail leaves out what the check knows |
| g12-jobs-scanner | INSERT-02 | minor | owner | Marks can be set but nothing uses them; the legend says so and is cut |
| g12-jobs-scanner | INSERT-03 | minor | fix now | At 80 columns `F9` from the list only says `focus one`; inside the exchange the legend floats mid-pane |
| g12-jobs-scanner | INSERT-04 | minor | fix now | A marked point is bold only, and the legend does not say the hot point is marked |
| g12-jobs-scanner | INSERT-05 | minor | fix now | Checks menu: every row starts `Quick scan for`, names are cut although the screen has room, severities are one colour |
| g12-jobs-scanner | JOBS-03 | minor | fix now | New-job form opens on Target, so the arrows never reach the tool chips |
| g12-jobs-scanner | JOBS-04 | minor | fix now | The command review is drawn on top of the still-visible form, and one `Esc` closes both |
| g12-jobs-scanner | JOBS-05 | minor | fix now | The form and the review offer a tool that is not installed |
| g12-jobs-scanner | JOBS-06 | minor | fix now | In the example project the footer and the pane badge offer `n run`, which only refuses |
| g12-jobs-scanner | INSERT-06 | polish | fix now | `s repeat` with nothing to repeat opens the checks menu without saying so |
| g12-jobs-scanner | SCAN-16 | polish | fix now | Severity and title formats differ from the baseline |
| g12-jobs-scanner | SCAN-17 | polish | fix now | The empty state names only `F9` |
| g12-jobs-scanner | JOBS-07 | polish | fix now | Jobs menu ticks `Show job output` with no job selected |
| g12-jobs-scanner | JOBS-08 | polish | fix now | While the new-job form is open the status row says nothing about it |
| g12-jobs-scanner | JOBS-09 | polish | fix now | Browser strip and dialog: a classic name, a cut line, a silent dead end |
| g12-jobs-scanner | INSERT-07 | polish | fix now | The legend is cut at the request pane's edge although the row is free |
| g13-findings | FINDINGS-01 | blocker | fix now | A finding made from a scan issue has no way back to its request |
| g13-findings | FINDINGS-02 | major | fix now | `Ctrl+R` says `Nothing to send` on a finding, its Evidence row and in the evidence viewer |
| g13-findings | FINDINGS-03 | major | fix now | No menu row sends or opens the evidence request; the working pivot row does not say where it goes |
| g13-findings | FINDINGS-04 | major | fix now | A finding from a scan issue loses the check's description, remediation, severity and tags |
| g13-findings | FINDINGS-05 | major | fix now | At 80x24 the selected status or severity can be cut out of its row |
| g13-findings | FINDINGS-06 | minor | fix now | Menu titles and the Space menu name a finding by its raw UUID |
| g13-findings | FINDINGS-07 | minor | fix now | `→ open the finding` is offered inside Findings, where it does nothing |
| g13-findings | FINDINGS-08 | minor | fix now | The inline field does not scroll: text past the row is typed blind, and a long title can be read nowhere |
| g13-findings | FINDINGS-09 | minor | fix now | `Tab` while editing a field drops the typed text without a word |
| g13-findings | FINDINGS-10 | minor | owner | `Enter` on `CVSS 4.0 not set` replaces the chosen severity with None and saves at once |
| g13-findings | FINDINGS-11 | minor | fix now | Sort, the filter chips and Import/Export have no key and only partly a menu |
| g13-findings | FINDINGS-12 | minor | fix now | Export/Import dialog: field movement keys are not shown, the status row loses the title, the result path is cut |
| g13-findings | FINDINGS-13 | polish | fix now | The list footer offers `. pivot`, `n new`, `s status` when the filter matches nothing, and never shows `x clear` |
| g13-findings | FINDINGS-14 | polish | owner | Two ways to mark "on": brackets in Detail and the export form, background only in the filter bar |
| g13-findings | FINDINGS-15 | polish | fix now | The empty state leads with the mouse and ends with a hint that cannot apply |
| g14-signals | CANARY-01 | blocker | fix now | Hits and Canaries lists do not scroll; the selection leaves the pane |
| g14-signals | CANARY-02 | major | fix now | Hit detail shows the wrong message under the wrong title, without the highlight |
| g14-signals | CANARY-03 | major | fix now | A hit cannot be opened or sent anywhere: `Enter` toasts, `.` has no pivot, the detail has no menu |
| g14-signals | CANARY-04 | major | fix now | Hit rows say only `#N Proxy req raw`: no method, host, path or time |
| g14-signals | ORACLE-01 | major | fix now | `Show Oracle payloads` does nothing and says nothing while Oracle is off |
| g14-signals | CANARY-05 | minor | fix now | A source filter with no hits reads `No hits yet` and hides that a filter is on |
| g14-signals | CANARY-06 | minor | fix now | Hits navigation: `Home/End/g/G` dead, `PgUp/PgDn` leave a stale detail, first focus says `No hit selected` |
| g14-signals | CANARY-07 | minor | fix now | The forms strip does not explain itself: no digits, no legend, clipped chips, a filter that follows you to other canaries |
| g14-signals | CANARY-08 | minor | fix now | Empty state reads `(unbound) makes one` while the label prompt is open |
| g14-signals | CANARY-09 | minor | owner | Creating a canary writes the clipboard without saying so first, and the toast does not say a canary was made |
| g14-signals | CANARY-10 | minor | fix now | Inline prompts: no key line, hard-coded keys, typed text lost without notice |
| g14-signals | CANARY-11 | minor | fix now | `N new` never clears while you look at the hits and is not tied to the selected canary |
| g14-signals | CANARY-12 | minor | fix now | Labels are cut by character count with no `…`; a hidden character in a label is drawn raw |
| g14-signals | ORACLE-02 | minor | fix now | The Off screen gives no key or click towards turning Oracle on |
| g14-signals | ORACLE-03 | minor | fix now | In the example project the Off screen says "turn it on" while every action says it is unavailable there |
| g14-signals | ORACLE-04 | minor | fix now | The Signals tour describes a running Oracle, covers `Oracle is off` at 80x24 and says nothing about Canary |
| g14-signals | ORACLE-05 | minor | fix now | Help lists three Oracle actions under "Here" that cannot run while Off |
| g14-signals | ORACLE-06 | minor | fix now | Consent and new-client dialogs use the `Tab, Enter …` key line |
| g14-signals | CANARY-13 | polish | fix now | Three words for one state, and `Space` means three things on one screen |
| g14-signals | CANARY-14 | polish | fix now | Pane titles and the detail hint do not follow the shared formats |
| g14-signals | ORACLE-07 | polish | fix now | The Off text shows a long absolute path and never says what "Signals" is |
| g15-apprentice | APPRENTICE-01 | blocker | fix now | At 80x24 a waiting request's body and all its buttons are cut off and cannot be reached |
| g15-apprentice | APPRENTICE-02 | major | fix now | In the example project `[ Start ]` is offered and can never work |
| g15-apprentice | APPRENTICE-03 | major | owner | `Esc` or a click outside the window denies a waiting request without asking; the lens asks |
| g15-apprentice | APPRENTICE-04 | major | fix now | Help opened from the window shows the tool underneath; the window's own keys are listed as "not active in this pane" |
| g15-apprentice | APPRENTICE-05 | major | fix now | Tier 2 (the tier that can send) starts from the palette with no question; the Off text contradicts Settings |
| g15-apprentice | APPRENTICE-06 | minor | owner | Below 150 columns nothing shows the Apprentice or its state until it has run once |
| g15-apprentice | APPRENTICE-07 | minor | fix now | The Off screen does not say what the tiers mean or that leaving it off is fine |
| g15-apprentice | APPRENTICE-08 | minor | fix now | The `about` line and "What the question is about" do nothing, silently, while there is no prompt |
| g15-apprentice | APPRENTICE-09 | minor | fix now | `x` deletes a note at once: no question, no toast, no way back |
| g15-apprentice | APPRENTICE-10 | minor | fix now | The "View request" dialog: title cut without a mark, two buttons that do the same, wrong place in the status row |
| g15-apprentice | APPRENTICE-11 | minor | fix now | "Leaving denies" dialog uses the `Tab then Enter` key line |
| g15-apprentice | APPRENTICE-12 | minor | fix now | The lens view switcher disappears when the inbox has rows |
| g15-apprentice | APPRENTICE-13 | minor | fix now | Memory view: the footer offers `Right version · x delete` with no file |
| g15-apprentice | APPRENTICE-14 | minor | fix now | Compact chords in body text |
| g15-apprentice | APPRENTICE-15 | minor | fix now | The prompt's newline and editing keys are shown nowhere |
| g15-apprentice | APPRENTICE-16 | minor | fix now | Actions reachable only through the palette; the lens row menu cannot approve or deny |
| g15-apprentice | APPRENTICE-17 | minor | fix now | Start toast is longer than the toast budget and is cut |
| g15-apprentice | APPRENTICE-18 | polish | fix now | Activity log: one drop is two rows, one of them shouting; old rows have no date |
| g15-apprentice | APPRENTICE-19 | polish | fix now | The window's prompt row says `waiting for an MCP client` after a client has come and gone |
| g16-settings | SETTINGS-01 | major | owner | Two section letters in a row change and save a setting |
| g16-settings | SETTINGS-02 | major | fix now | `Left`/`Right` writes the file at once and the screen does not say so |
| g16-settings | SETTINGS-03 | major | fix now | `Ctrl+Z` right after a change is refused or lost |
| g16-settings | SETTINGS-04 | minor | fix now | Guard dialogs: `Enter` cancels without a word and `Y` does nothing (CONV-02) |
| g16-settings | SETTINGS-05 | minor | fix now | Footer hints are false while a key is being captured |
| g16-settings | SETTINGS-06 | minor | fix now | The selected section can be off screen; scroll offset is not re-clamped |
| g16-settings | SETTINGS-07 | minor | fix now | The error line appears mid-typing and pushes the rows down |
| g16-settings | SETTINGS-08 | minor | owner | Read-only sections cannot be edited and "open file" only copies a path |
| g16-settings | SETTINGS-09 | minor | fix now | Listen address shows 127.0.0.1:8080 while the proxy listens elsewhere |
| g16-settings | SETTINGS-10 | minor | fix now | Keymap rows cut action names to 18 cells at 80 columns |
| g16-settings | EXT-01 | minor | fix now | Loading plugins gives no result, which reads as a hang |
| g16-settings | EXT-02 | minor | fix now | `e` and `r` are silent when they cannot act; the footer never offers `d` |
| g16-settings | EXT-03 | minor | fix now | Help lists `/` here, the key answers "not available yet" |
| g16-settings | EXT-04 | minor | owner | `x` unloads at once; elsewhere `x` clears filters |
| g16-settings | DASH-01 | minor | owner | The Dashboard promises tasks and an event log and shows neither |
| g16-settings | DASH-02 | minor | fix now | Space ▸ `event log` lands on the Tasks pane |
| g16-settings | SETTINGS-11 | polish | fix now | `restart to apply` and `↻` stay after the change is undone |
| g16-settings | SETTINGS-12 | polish | fix now | Byte sizes as raw numbers (CONV-13) |
| g16-settings | EXT-05 | polish | fix now | Extensions pane title, details grid, empty state |
| g16-settings | DASH-03 | polish | fix now | The CA file line is an absolute path that cannot be copied |
| g17-onboarding | ONBOARD-01 | major | fix now | `Esc` on the authorized-use statement skips the terminal step and the tutorial question, and nothing points back |
| g17-onboarding | ONBOARD-02 | major | fix now | One `Up` and `Enter` on "Your terminal" turns the whole app to 16 colours and ASCII glyphs, saved, with no way back named |
| g17-onboarding | TUTORIAL-01 | major | fix now | Chapter 2 step 6 sends the user to the palette for an unbound action; the obvious query runs something else and the second part is ticked before it is done |
| g17-onboarding | TUTORIAL-02 | major | fix now | Look steps and Learned cards name no key: the status row shows only `Esc leave` |
| g17-onboarding | TUTORIAL-03 | major | fix now | At 80x24 the callout of the first steps is one line and its words are cut; title and step count are dropped |
| g17-onboarding | TUTORIAL-04 | major | owner | Most witch-themed names are never explained; the tours that explain some are off during the tutorial |
| g17-onboarding | TUTORIAL-05 | major | owner | The CA and proxy steps do not appear on the Full-tutorial path until the last card of chapter 8 |
| g17-onboarding | START-01 | major | owner | Below 150 columns nothing says which project is open, and there is no project menu |
| g17-onboarding | START-02 | minor | fix now | An argument error prints one line and then the whole help |
| g17-onboarding | START-03 | minor | fix now | `--list-projects` on an empty directory says a `default` project is created on first start |
| g17-onboarding | START-04 | minor | fix now | The picker's refusal row sits above the selected row, differs by colour only, and names a row that is not there |
| g17-onboarding | START-05 | minor | fix now | `Enter` on `New project` with nothing typed does nothing while the footer says `Enter open` |
| g17-onboarding | START-06 | minor | fix now | `Start the tutorial?` says the temporary project comes back and that it will be deleted |
| g17-onboarding | START-07 | minor | fix now | `Close the example project?` cuts the restart target |
| g17-onboarding | ONBOARD-03 | minor | fix now | Walkthrough step 4 sends the user to places the lens shell does not have |
| g17-onboarding | TUTORIAL-06 | minor | fix now | Two `Esc` meanings in one status row, and none while a menu is open |
| g17-onboarding | TUTORIAL-07 | minor | fix now | Status hints with a key and no verb |
| g17-onboarding | TUTORIAL-08 | minor | fix now | A resize across 100 columns forgets that the step's key was pressed |
| g17-onboarding | TUTORIAL-09 | minor | fix now | "Select" steps name no key; reaching cart takes six presses |
| g17-onboarding | TUTORIAL-10 | minor | fix now | Tour boxes: the pointer overwrites the title, the box covers the rows it describes, and the dismissing key edits what is under it |
| g17-onboarding | TUTORIAL-11 | minor | fix now | Tip strip: compact chord in prose, a mouse-or-palette-only `Don't show again`, and the dismiss hint dropped at 80 columns |
| g17-onboarding | TUTORIAL-12 | minor | fix now | `Forget tutorial progress?` key line says `Enter` forgets and `Enter` stays |
| g17-onboarding | START-08 | minor | owner | The first-launch picker never mentions the example project or the tutorial |
| g17-onboarding | ONBOARD-04 | minor | fix now | After `Esc` on the question a toast and walkthrough step 2 arrive together |
| g17-onboarding | TUTORIAL-13 | polish | fix now | "Each name has one bright letter" is wrong without colour, and the letter is invisible in a monochrome reading of the screen |
| g17-onboarding | TUTORIAL-14 | polish | fix now | Learned lines list keys the chapter did not teach |
| g17-onboarding | TUTORIAL-15 | polish | fix now | Practice card outside the example project is labelled `example project` |
| g17-onboarding | TUTORIAL-16 | polish | fix now | Completion card after skipped chapters: an orphan sentence and an odd status label |
| g17-onboarding | ONBOARD-05 | polish | owner | The walkthrough box keeps 26 rows for 6–12 lines of text |
| g17-onboarding | START-09 | polish | fix now | Picker rows repeat the name inside a full absolute path |
| g18-editor-render | EDITOR-01 | major | owner | No search inside a message |
| g18-editor-render | EDITOR-02 | major | fix now | Hex view shows half of each row at 80x24 and the caret leaves the screen |
| g18-editor-render | EDITOR-03 | major | fix now | `View: hex/brief/raw` changes the request while the response is focused; the response has no hex switch |
| g18-editor-render | RENDER-01 | major | fix now | A text body with one control byte renders as a hex dump cut at the pane edge with no marker |
| g18-editor-render | EDITOR-04 | minor | owner | `Space` and every printable key in a read-only message only toast `Read-only message` |
| g18-editor-render | EDITOR-05 | minor | fix now | The editor menu has no undo, redo, view switch or external editor |
| g18-editor-render | EDITOR-06 | minor | fix now | The message menu is titled `Pivot · request #N` and pages at 80x24 |
| g18-editor-render | EDITOR-07 | minor | fix now | A 3 MiB body: `Select all` and copy take the first 256 KiB without saying so |
| g18-editor-render | EDITOR-08 | minor | fix now | The caveat is a bare `!`, and its text is cut before the fact it reports |
| g18-editor-render | EDITOR-09 | minor | fix now | Brief view: `Select all: not available yet`, and no caret |
| g18-editor-render | RENDER-02 | minor | fix now | Render view scrolling is fixed keys that help does not list, and there is no position cue |
| g18-editor-render | RENDER-03 | minor | fix now | A failed render prints a Rust debug value cut at `critical…` |
| g18-editor-render | RENDER-04 | minor | fix now | The render header is clipped without a mark and names its category `Other` |
| g18-editor-render | EDITOR-10 | polish | fix now | A very long wrapped line gives no cue of where you are in it |
| g18-editor-render | EDITOR-11 | polish | fix now | Read-only is announced only from 200 columns |
| g18-editor-render | RENDER-05 | polish | fix now | Wrapping splits an escape in two |
