# Group 14, Signals (Oracle, Canary): screen audit

Screen ids: `signals-oracle`, `signals-oracle-payloads`, `dlg-oracle`, `signals-canary`. Auditor tag `a14`. Binary `hexe-before`, lens shell.
Paths are relative to `crates/hexe-tui/src/` unless they start with `captures/` (= `docs/ui-audit/2026-11-24/captures/before/`).

## Summary

1. Canary's Hits and Canaries lists do not scroll: with more hits than rows the selection leaves the pane and the older hits cannot be seen (9 of 20 visible at 80x24). This is the one blocker.
2. The Hit detail pane often shows the wrong message: the request under the title `response`, a response-side hit showing the request, no highlight. `Alt+Left/Right` only change the title.
3. A hit has no way out: `Enter` toasts, `.` opens a three-row menu with no pivot, the detail pane has no menu and `Ctrl+R` says `Nothing to send`. Hit rows show only `#N Proxy req raw`, so the user must remember a number and find it in Traffic by hand.
4. Oracle was audited in its Off state only. The Off screen explains what Oracle is, but offers no key or click towards Settings, the palette's `Show Oracle payloads` does nothing and says nothing, and help lists three actions that cannot run.
5. Counts: 21 findings (1 blocker, 4 major, 13 minor, 3 polish); 20 fix now, 1 owner decision. Nothing in my evidence contradicts `conventions.md`.

## Works well, leave alone

- The Oracle Off text: one sentence that says what Oracle is (`Payloads that report DNS, HTTP and SMTP callbacks from targets`), a config snippet kept whole or dropped, and the third-party warning before anything is turned on (`signals-oracle/120x40__off.txt`).
- Oracle stays off by itself: consent default is `Keep it off`, no letter confirms, input in the first second is discarded (`tools/oracle/mod.rs:898-909`, code only).
- `Delete canary cnry_…?`: exact target, label, consequence, Cancel default, `Del or Y deletes · Esc keeps it`; fits 80x24 (`signals-canary/80x24__a14-delete-dialog.txt`).
- While a Canary prompt is open, letters are text (`y`, `k`, Space typed into the label; `pane_chain`, `tools/canary/mod.rs:677`).
- Focus: heavy rule and `▸` on the focused pane title in all four Canary panes; footer shows `Space active · M-; menu` on the list and `Space menu` on Hits, as the baseline says.
- The canary dot `●`/`○` carries active/paused by shape, not only colour.
- Form chips are clickable and carry a per-form hit count (`[x]base64·1`).
- No OSC reached the terminal in any Canary capture (`grep` = 0 on all `.ansi`); the detail viewer is the shared editor with the escape model.
- The matched token is highlighted in the `match` colour when the right message is loaded (`signals-canary/120x40__a14-req-hit-highlight.ansi`, `48;2;92;75;0` on `cnry_1L3zoztYyp`).

## Findings

### CANARY-01  Hits and Canaries lists do not scroll; the selection leaves the pane
- Severity: blocker
- Screen: signals-canary   Sizes: all (worst at 80x24)
- Evidence: `captures/signals-canary/80x24__a14-hits-selection-below-fold.txt`: title `Hits (20) · src all`, nine rows `#12 … #8`, the selected row (`#1 req`, loaded in the detail as `GET /search?q=cnry_…`) is not on screen. `120x40__a14-hits-selection-below-fold.txt`: 19 of 20 rows, same. The mouse wheel over the list changed nothing. `tools/canary/render.rs:244-248` and `:140-144` draw row `i` at `inner.y + i` and stop at the pane's end; there is no offset.
- Skill: Responsive Behavior ("Keep the selected item visible"; "Clamp scrolling"); Choose the Layout from the Work › Read logs or events
- Change: both lists scroll so the selected row is always visible, the wheel scrolls them, and a cue shows rows above or below (CONV-14 form).
- Acceptance: 80x24, 20 hits, focus Hits, `Down` x19: the row `#1 … req` is drawn selected inside the pane and a `↑ N above` cue is shown.
- Bucket: fix now
- Files: `tools/canary/render.rs`, `tools/canary/mod.rs`
- Verified by: live run (120x40 and 80x24) + captures

### CANARY-02  Hit detail shows the wrong message under the wrong title, without the highlight
- Severity: major
- Screen: signals-canary   Sizes: all
- Evidence: `captures/signals-canary/120x40__a14-detail-title-vs-content.txt`: selected hit `#1 Proxy resp raw`, pane reads `─ Hit detail · request ──` / `1 GET /search?q=cnry_1L3zoztYyp HTTP/1.1`; after `Alt+Right` the title becomes `response` over the same request (`…__a14-resp-hit-shows-request-wrong-highlight.ansi`, no `48;2;92;75;0` cell). `…__a14-hit-in-hostile-wide-response.txt`: title `Hit detail · request` over `HTTP/1.1 200 OK`. capH's `120x40__hit-selected.txt` shows the same (`Hit detail · response` over `GET /wide/…`). Cause: the loaded side follows the hit (`tools/canary/mod.rs:720-723`), the title follows `view` (`render.rs:286-290`), and a second hit in the same exchange reuses the loaded message (`mod.rs:448-451`); `set_view` never swaps the message (`mod.rs:408-411`).
- Skill: State and Async Work ("Correlate result identity with current view"); Visual Hierarchy and Accessibility (meaningful labels)
- Change: selecting a hit shows the side the hit is in, with the token highlighted and the title naming that side; `Alt+Left/Right` really switch request and response of that exchange.
- Acceptance: select `#1 … req` then `Up` to `#1 … resp`: the pane shows `HTTP/1.1 200 OK`, title `· response`, the token on the `match` background. `Alt+Left`: the request, title `· request`.
- Bucket: fix now
- Files: `tools/canary/mod.rs`, `tools/canary/render.rs`
- Verified by: live run + captures

### CANARY-03  A hit cannot be opened or sent anywhere: `Enter` toasts, `.` has no pivot, the detail has no menu
- Severity: major
- Screen: signals-canary   Sizes: all
- Evidence: footer `t source · … · Enter open · x clear`; `Enter` gives only the toast `Hit in Proxy transaction #8` (`captures/signals-canary/120x40__a14-pgup-stale-detail.txt`, capH `…__hit-open-toast-only.txt`; `tools/canary/mod.rs:425-432`, "The cross-tool pivot is a follow-up"). `.` on a hit opens `Open hit in its surface  Enter / Cycle hit source filter  t / Clear canary filters  x` with no pivot section (`…__a14-hit-pivot-key.txt`; no `graph_node` in `tools/canary/mod.rs`, menu at `:776-780`). In the detail pane `Alt+M` toasts `No menu here · Ctrl+P lists actio…` and `Ctrl+R` toasts `Nothing to send · Alt+Shift+R goes to Reca…` (`…__a14-detail-menu.txt`).
- Pivot path today, hit → ready-to-send request: read `#N` from the row and keep it in mind, `Ctrl+G`, `t`, find row `#N` by eye in Traffic, `Ctrl+R`, then find the token again in the Recast editor. Five steps, one remembered number, two manual searches. For a Recast, Ritual or Scanner hit the user must also know which source view holds `#N`. Missing: a destination for `Enter`, the pivot rows (`Show in Traffic`, `Send to Recast`, `Send to Ritual`), and the token position carried over.
- Skill: Input, Focus, and Editing › Basic navigation (CONV-05); owner's rule 2 (pivot in few steps, no copy-paste)
- Change: `Enter` on a hit opens that exchange in Traffic on the hit's side with the token highlighted; `.` and the right-click menu on a hit lead with the usual pivot rows; `Ctrl+R` works from the hit row and the detail pane. Until then the footer and menu say `show` rather than `open`.
- Acceptance: focus Hits, `Enter`: Traffic shows exchange `#N` opened, token highlighted; `Esc` returns to Signals with the same hit selected. `.` on a hit lists `Send to Recast`; choosing it opens a Recast tab with that request (never sent).
- Bucket: fix now (CONV-05 local-fix ruling; adds menu rows and a destination, no new chord)
- Files: `tools/canary/mod.rs` (`open_hit`, `context_menu`, `graph_node`), `tools/canary/actions.rs`
- Verified by: live run + captures

### CANARY-04  Hit rows say only `#N Proxy req raw`: no method, host, path or time
- Severity: major
- Screen: signals-canary   Sizes: all (at 200x60 the row uses about 35 of 170 columns)
- Evidence: `captures/signals-canary/120x40__hits.txt`: ` #3     Proxy     resp raw` / ` #3     Proxy     req  raw` / ` #2     Proxy     req  raw`; `tools/canary/render.rs:259-270` (four fixed fields). Order is insertion order reversed (`mod.rs:271`), so the response of an exchange is listed above its request and there is no column header. To learn where a token surfaced the user must step through every row and read the detail.
- Skill: Choose the Layout from the Work › Browse related lists and details; app-patterns "Live Data" (selected item identity)
- Change: each row also shows method, host and path of the exchange (cut with `…`) and, from 120 columns, the time; a muted header row names the columns; the request of an exchange is listed before its response.
- Acceptance: 120x40 with the hits above: a row reads like `#3  Proxy  req   raw     GET 127.0.0.1:23651/wide/cnry_…`, with `#3 req` above `#3 resp`.
- Bucket: fix now
- Files: `tools/canary/render.rs`, `tools/canary/mod.rs` (hit snapshot needs the summary)
- Verified by: live run + captures

### ORACLE-01  `Show Oracle payloads` does nothing and says nothing while Oracle is off
- Severity: major
- Screen: signals-oracle-payloads   Sizes: all
- Evidence: palette row `Oracle: Show Oracle payloads   Shift+P in Interactions`, `Enter`: the Off screen is unchanged and the status row shows the normal hints (live, 120x40; capH `captures/signals-oracle-payloads/120x40__off-palette-no-view.txt`). `Shift+P`: same, nothing. `tools/oracle/mod.rs:685` calls `show_view` with no Off check, while its neighbours toast (`:663-664`, `:816`, `:840`).
- Skill: Input, Focus, and Editing ("short footer for currently available actions") (CONV-17)
- Change: the action answers with the same line the other Oracle actions give, naming where to turn Oracle on.
- Acceptance: Oracle off, `Ctrl+P`, `Show Oracle payloads`, `Enter`: a toast such as `! Oracle is off · Settings › Oracle turns it on`.
- Bucket: fix now
- Files: `tools/oracle/mod.rs`
- Verified by: live run

### CANARY-05  A source filter with no hits reads `No hits yet` and hides that a filter is on
- Severity: minor
- Screen: signals-canary   Sizes: all
- Evidence: `captures/signals-canary/120x40__a14-source-filter-recast-empty.txt` after `t` `t`: pane title `━ ▸ Hits ━━` (no `src recast`), body `No hits yet` / `Send a token, watch it surface here`, although 20 hits exist. `render.rs:116` treats "filtered to nothing" as empty and draws the placeholder (`mod.rs:132`).
- Skill: Visual Hierarchy and Accessibility (meaningful labels) (CONV-09)
- Change: the title keeps `src recast`; the body reads `No matching hits` / `20 hidden · t source · x clear filters`.
- Acceptance: 20 Proxy hits, focus Hits, `t` `t`: the two lines above; `x` brings the 20 rows back.
- Bucket: fix now
- Files: `tools/canary/render.rs`, `tools/canary/mod.rs`
- Verified by: live run + capture

### CANARY-06  Hits navigation: `Home/End/g/G` dead, `PgUp/PgDn` leave a stale detail, first focus says `No hit selected`
- Severity: minor
- Screen: signals-canary   Sizes: all
- Evidence: live: with `#1 req` selected, `Home` and `g` left the selection where it was; `PgUp` moved it to `#7` while the detail still read `GET /search?q=…` of `#1` (`captures/signals-canary/120x40__a14-pgup-stale-detail.txt` is the state after the following `Enter`). `…__a14-hits-focus-no-detail.txt`: Hits focused, first row drawn selected, detail `No hit selected / Select a row in Hits`. `tools/canary/mod.rs:822-829` (no `load_detail`), no `ScrollTop/ScrollBottom` arm; the status row shows `Hits │` with no `n/N` position.
- Skill: Input, Focus, and Editing › Basic navigation; State and Async Work (stale view)
- Change: every selection move (arrows, paging, top, bottom, click, focus entering the pane) shows that hit; top and bottom keys work as in other lists; the status row shows `3/20`.
- Acceptance: focus Hits: the detail shows the first hit at once. `G`: last row selected and shown. `PgUp`: detail matches the selected row.
- Bucket: fix now
- Files: `tools/canary/mod.rs`
- Verified by: live run

### CANARY-07  The forms strip does not explain itself: no digits, no legend, clipped chips, a filter that follows you to other canaries
- Severity: minor
- Screen: signals-canary   Sizes: all; clipping at 80x24
- Evidence: chips read `[x]raw·19 [x]url-encode·0 …` with no number on them; the Forms footer is `0 all · ^G go to · F8 mode · a add chain` (`captures/signals-canary/120x40__focus-forms.txt`), so `1`–`9` are shown nowhere on screen. Nothing says that a chip is a display filter (the count `raw·19` stays when `raw` is off and the list shows 1 row, `…__a14-form-1-off.txt`) or what `·19` counts. With two added chains, 80x24 shows eight chips and drops `base64 -> hex` and `hex -> base64` with no cue (`80x24__a14-forms-10-chips-clipped.txt`; `render.rs:46` fixed 4 rows, `:203-205`). The hidden set is by index for all canaries (`mod.rs:186`): `[ ]url-encode` is still off on a different canary in capH `120x40__hostile-wide-label.txt`. `Space` in Forms does nothing.
- Skill: Input, Focus, and Editing ("short footer for currently available actions"); Responsive Behavior
- Change: each chip shows its digit (`1 [x] raw · 19`), the footer names `1-9 toggle`, the pane title says what the strip is (`Forms · show hits by encoding`), hidden chips at small sizes are announced (`+2`), and the filter resets or is kept per canary.
- Acceptance: 80x24 with 10 forms: the strip ends in `+2`; Forms footer contains `1-9 toggle · 0 all`.
- Bucket: fix now
- Files: `tools/canary/render.rs`, `tools/canary/mod.rs`
- Verified by: live run + captures

### CANARY-08  Empty state reads `(unbound) makes one` while the label prompt is open
- Severity: minor
- Screen: signals-canary   Sizes: all
- Evidence: `captures/signals-canary/120x40__new-prompt-empty-label.txt`: `No canaries yet` / `(unbound) makes one` / `paste its token anywhere` above ` New canary label: _`. The placeholder resolves `{canary.new}` against the live chain, which is `[text_input, canary]` while the field is open (`tools/canary/render.rs:87-88`, `mod.rs:677-679`, `:118`).
- Skill: Input, Focus, and Editing (footer and hints true in this state) (CONV-10)
- Change: the empty state keeps `n makes one`, or is replaced by a line about the prompt while it is open.
- Acceptance: no canaries, `n`: the text `(unbound)` is not on screen.
- Bucket: fix now
- Files: `tools/canary/render.rs`
- Verified by: capture

### CANARY-09  Creating a canary writes the clipboard without saying so first, and the toast does not say a canary was made
- Severity: minor
- Screen: signals-canary   Sizes: all
- Evidence: `captures/signals-canary/120x40__created-no-hits.txt` status row: `Copied canary token · via terminal (OSC 52)`; prompt was ` New canary label: login-probe_` with no mention of copying. `tools/canary/mod.rs:519-524`. The user's clipboard is replaced as a side effect of naming something.
- Skill: Input, Focus, and Editing › Destructive action ("Show the exact target and consequence"); Terminal Capability Policy › clipboard
- Change / options: (a) keep the copy, announce it: prompt line `Enter creates it and copies the token · Esc cancels`, toast `✓ Canary created · token copied · y copies again`; (b) no copy on create, toast `✓ Canary created · y copies the token`; (c) a setting. Recommend (a): the next step is always a paste, and the empty state already says `paste its token anywhere`.
- Acceptance (a): `n`, type, the prompt row names the copy; after `Enter` the toast starts with `✓ Canary created`.
- Bucket: needs owner decision
- Files: `tools/canary/mod.rs`, `tools/canary/render.rs`
- Verified by: live run + capture

### CANARY-10  Inline prompts: no key line, hard-coded keys, typed text lost without notice
- Severity: minor
- Screen: signals-canary   Sizes: all
- Evidence: `captures/signals-canary/120x40__new-prompt-typed.txt`: ` New canary label: login-probe_`, status row `Canaries │ Intercept off │ ◆ temporary` with no hints; nothing names `Enter` or `Esc`. `tools/canary/mod.rs:470-508`: only `Enter`, `Backspace`, `Esc` and typing; no caret movement or word delete; `Tab` or a click closes the field and drops the text (live: `F2`, typed `XYZ`, `Tab` → label unchanged, focus on Forms, no message). An empty label silently becomes `probe` (`:517`); text stops at 80 characters with no cue (`:76`); a bad chain gives only the toast `! Unrecognised form chain` and the typed text is gone (`…__a14-forms-10-chips-clipped.txt` status row). At 120 columns the prompt shares its row with the editor's `read-only · No body · CRLF` (`…__add-chain-prompt.txt`).
- Skill: Input, Focus, and Editing › Text fields, Modal dialog; "Durable errors need a retrievable location"
- Change: the prompt row ends with `Enter saves · Esc cancels`; `Tab` and clicks do not throw the text away; a bad chain keeps the prompt open with the reason in place of the hint (as form errors do, conventions 1.7) and names two valid examples; the row is cleared to its end.
- Acceptance: `a`, `nonsense`, `Enter`: the prompt is still open with `nonsense` in it and a `danger` line. `F2`, type, `Tab`: the field is still open.
- Bucket: fix now
- Files: `tools/canary/mod.rs`, `tools/canary/render.rs`
- Verified by: live run + captures

### CANARY-11  `N new` never clears while you look at the hits and is not tied to the selected canary
- Severity: minor
- Screen: signals-canary   Sizes: all
- Evidence: `captures/signals-canary/120x40__hit-selected.txt`: `─ Canaries · 5 new ──` while all five hits are on screen and one is open; live it read `20 new` for the whole session. capH `120x40__hostile-wide-label.txt`: second canary selected, `Hits` empty, title still `Canaries · 5 new`. `tools/canary/mod.rs:289-291`, `:701-705` (reset only when the tab is shown again).
- Skill: app-patterns › Live Data ("update freshness"); Visual Hierarchy (labels)
- Change: the badge counts hits that arrived since the user last looked at that canary's hits, sits on the canary's row (`● cnry_… login · 5 new`) and clears when its hits are shown.
- Acceptance: one canary with 5 seen hits: no `new` on screen; a sixth hit while on another lens, come back: `1 new` on that row, gone after selecting it.
- Bucket: fix now
- Files: `tools/canary/mod.rs`, `tools/canary/render.rs`
- Verified by: live run + captures

### CANARY-12  Labels are cut by character count with no `…`; a hidden character in a label is drawn raw
- Severity: minor
- Screen: signals-canary   Sizes: all
- Evidence: `captures/signals-canary/120x40__created-no-hits.txt`: `● cnry_HfQx30PCEn  login-prob│` (cut, no mark). `…__hostile-long-label.txt`: `界界界界界│`; `…__hostile-wide-label.txt`: `世界🧙‍♀️é́Ｗ │`, and the `.txt` holds a raw U+200D (grep count 1). `tools/canary/render.rs:333-340` (`fit` takes `width` chars, "ASCII-ish"), `:161`; the label path does not use `is_hidden_char`. The layout held: `│` stays in its column at all three sizes. U+202E did not appear in the capture (0 hits); I could not tell whether hexe or tmux dropped it. A 300-character label is stored as its first 80 characters with no notice. The label is the operator's own text, so the risk is layout, not injection. The delete dialog repeats the label (`mod.rs:391`).
- Skill: Terminal Capability Policy › Unicode layout ("measure terminal cell width"); CONV-04
- Change: labels are cut by cell width and end in `…`; hidden characters show as `·` like every other one-line label; at 200 columns the list is wider or the label is shown in full somewhere (the Forms title or a detail line).
- Acceptance: label `login-probe-for-checkout`: the row ends in `…`. Label with a ZWJ emoji: no U+200D in the `.txt` capture.
- Bucket: fix now
- Files: `tools/canary/render.rs`
- Verified by: capture + code

### ORACLE-02  The Off screen gives no key or click towards turning Oracle on
- Severity: minor
- Screen: signals-oracle   Sizes: all
- Evidence: `captures/signals-oracle/120x40__off.txt`: `Turn it on in Settings › Oracle, or in /home/user/.cache/…/config/config.toml, then restart hexe:`; status row `^G go to · F8 mode · ^Q quit · ^P palette · M-; menu` (no Oracle hint; `OFF_PANES` has `hints: &[]`, `tools/oracle/mod.rs:178-186`). The pane has one hit target, the pane itself (`render.rs:1454-1460`). Path to on: `Space` `,`, find Oracle in 23 sections, set Backend, set Server URL, quit, start again, answer the consent dialog. The screen names none of those keys. The text block is left-aligned at a centred offset, unlike other empty states.
- Skill: Input, Focus, and Editing ("Show a short footer for currently available actions"); empty states say what to press next (conventions 1.7)
- Change: the Off screen has a `[ Open Settings › Oracle ]` control with a footer hint for the existing Settings action, and says in one line that hexe asks before it contacts the server.
- Acceptance: Oracle off: the footer shows a hint that opens Settings on the Oracle section; clicking the control does the same; `Esc` there returns to Signals.
- Bucket: fix now (uses the existing `settings.section.oracle` action; no new chord)
- Files: `tools/oracle/render.rs`, `tools/oracle/mod.rs`
- Verified by: capture + code

### ORACLE-03  In the example project the Off screen says "turn it on" while every action says it is unavailable there
- Severity: minor
- Screen: signals-oracle   Sizes: all
- Evidence: `captures/signals-oracle/120x40__off-copy-payload-toast.txt`: body `Turn it on in Settings › Oracle …`, status row `Oracle is unavailable in the example project`. `…__off-poll-toast.txt`: `! Oracle off · see [oracle] config` (a third wording, naming a config table instead of Settings; `engine/mod.rs:2147`, `tutorial/app_example.rs:277`). The example project is where a newcomer first meets this screen.
- Skill: Visual Hierarchy and Accessibility (meaningful labels); Input, Focus, and Editing (errors with a next step)
- Change: in the example project the Off screen reads `Oracle is not available in the example project` with one line on how to open a real project; outside it, the refusal toast names Settings › Oracle like the screen does.
- Acceptance: `--example`, Signals: the body contains `example project` and no `Turn it on`. Temp project, `F5`: toast names `Settings › Oracle`.
- Bucket: fix now
- Files: `tools/oracle/render.rs`, `engine/mod.rs` (`OAST_OFF`)
- Verified by: capture (not tried: enabling Oracle in the example project, it must stay off)

### ORACLE-04  The Signals tour describes a running Oracle, covers `Oracle is off` at 80x24 and says nothing about Canary
- Severity: minor
- Screen: signals-oracle, signals-canary   Sizes: 80x24 for the overlap
- Evidence: `captures/signals-oracle/80x24__off-with-tour.txt`: the box spans rows 2–8, the headline is cut to ` Oracle ┃ [ OK ]`; text `A payload here is an address that tells HEXE when something calls it. Copy one with palette › Copy new Oracle payload; hits arrive here, newest first.` While Off that action only toasts. Live, first visit landing on Canary showed the same box over the Canaries pane. `assets/tutorial/tours.toml:44-49` (one step, anchored to the context line).
- Skill: Input, Focus, and Editing ("Keep essential instructions visible"); first-time legibility (owner's rule 3)
- Change: the tour says what Signals is for in one line (things that come back: callbacks to Oracle, your own tokens seen again in Canary), has a Canary sentence, does not tell the user to copy a payload while Oracle is off, and does not sit on the pane's headline.
- Acceptance: 80x24 first visit: `Oracle is off` is readable with the box open; the box text contains `Canary`.
- Bucket: fix now
- Files: `assets/tutorial/tours.toml`
- Verified by: capture + live run

### ORACLE-05  Help lists three Oracle actions under "Here" that cannot run while Off
- Severity: minor
- Screen: signals-oracle   Sizes: all
- Evidence: `captures/signals-oracle/120x40__a14-off-help.txt`: `Here: global > oracle` / `Oracle` / `Poll Oracle now` / `Show interaction response` / `Show interaction request`. `F5` only toasts (`…__off-poll-toast.txt`), the other two do nothing visible. Nothing in help, footer or menu leads to Settings › Oracle from here.
- Skill: Input, Focus, and Editing ("contextual help view")
- Change: while Off, the "Here" group shows those rows as unavailable with the reason `Oracle is off`, and lists the Settings › Oracle action.
- Acceptance: Oracle off, `F1`: the Oracle group has a row that opens Settings › Oracle; the three rows carry `Oracle is off`.
- Bucket: fix now
- Files: `help/` (group builder), `tools/oracle/mod.rs`
- Verified by: live run + capture

### ORACLE-06  Consent and new-client dialogs use the `Tab, Enter …` key line
- Severity: minor
- Screen: dlg-oracle   Sizes: not captured
- Evidence: `tools/oracle/mod.rs:902` `"Tab, Enter turns it on · Esc keeps it off"`, `:867` `"Tab, Enter starts it · Esc keeps the current one"`; both Cancel-default, letters off on purpose (`:906-908`, `:871-873`).
- Skill: Input, Focus, and Editing › Destructive action (CONV-02)
- Change: the key line follows the Cancel-default form the other dialogs use. The "no letter confirms" safety rule for the privacy notice is deliberate; if it stays, the line should say that `Enter` keeps Oracle off.
- Acceptance: the line names only keys that do what it says, and says what `Enter` does on the default button.
- Bucket: fix now (wording; whether `Y` confirms here is the owner's safety rule and stays)
- Files: `tools/oracle/mod.rs`
- Verified by: code only

### CANARY-13  Three words for one state, and `Space` means three things on one screen
- Severity: polish
- Screen: signals-canary   Sizes: all
- Evidence: footer `Space active`, palette `Toggle canary active`, toasts `Canary paused` / `Canary armed` (`captures/signals-canary/120x40__a14-space-paused.txt`; `tools/canary/mod.rs:380`). `Space` toggles in Canaries, does nothing in Forms (where the focused thing is a row of checkboxes), opens the Space menu in Hits. The toast does not name the canary.
- Skill: Visual Hierarchy and Accessibility (meaningful labels)
- Change: one pair of words everywhere (`active` / `paused`), the toast names the label, and the Forms footer shows how to reach the menu there.
- Acceptance: `Space` on a canary: toast `Canary login-probe paused`; footer verb matches.
- Bucket: fix now
- Files: `tools/canary/mod.rs`, `tools/canary/actions.rs`
- Verified by: live run

### CANARY-14  Pane titles and the detail hint do not follow the shared formats
- Severity: polish
- Screen: signals-canary   Sizes: all
- Evidence: `Hits (20) · src all` (`tools/canary/render.rs:240`; CONV-12 asks `Hits · 20`); the detail footer shows only `M-Right response` and never the request direction, with a hard-coded key label in the hint table (`mod.rs:106-110`; `captures/signals-canary/120x40__a14-focus-detail.txt`); menu and palette label `Open hit in its surface` (see CANARY-03).
- Skill: Visual Hierarchy and Accessibility (CONV-12)
- Change: `Hits · 20 · src all`; the detail hint shows the direction that is not on screen, from the live keymap.
- Acceptance: detail on a response: footer `M-Left request`; on a request: `M-Right response`.
- Bucket: fix now
- Files: `tools/canary/render.rs`, `tools/canary/mod.rs`
- Verified by: live run + capture

### ORACLE-07  The Off text shows a long absolute path and never says what "Signals" is
- Severity: polish
- Screen: signals-oracle   Sizes: 80x24 (wrap), all
- Evidence: `captures/signals-oracle/80x24__off.txt`: `Turn it on in Settings › Oracle, or in` / `/home/user/.cache/hexe-ui-audit/capH-ex/config/config.toml, then restart hexe:`; context line ` Signals  oracle  canary` with nothing that explains the lens name. `tools/oracle/render.rs:1482-1488`.
- Skill: Visual Hierarchy and Accessibility (labels before decoration)
- Change: the path is shortened with `~` and kept on its own line; a muted first line says what Signals collects.
- Acceptance: 80x24: no line of the Off text is wrapped in the middle of the sentence; the word `Signals` is explained once.
- Bucket: fix now
- Files: `tools/oracle/render.rs`
- Verified by: capture

## Checked, no finding

- Layout fit: selector (canaries) │ filter strip + hits, detail below is the right shape for "which token surfaced where"; the top/detail split resizes. The problems are inside the panes (CANARY-01, 02, 04).
- Sizes: no broken frame at 80x24, 120x40, 200x60 beyond CANARY-01 and CANARY-07. At 200x60 the rail shows `Signals 0` with 20 hits present (noticed, shell group).
- Focus survives without hue by the shared title rule; the hit and canary rows use `theme.selected()` (reverse in NO_COLOR) whether or not their pane is focused. Not captured in NO_COLOR.
- Mouse/keyboard parity in Canary: rows and chips click; `New`, `Copy`, `Rename`, `Delete` are in the right-click menu and on keys; there is no click target for `new` or `add chain` outside the menu, and the 10th and later chips have no key and no click target (`render.rs:213-220`).
- Hostile response: the detail is the shared read-only editor; a long HTML line is cut with `›` (`120x40__a14-hit-in-hostile-wide-response.txt`), 0 OSC.

## Noticed, left alone

- Rail count `Signals 0` while Canary has hits (`signals-oracle/200x60__off.txt`; shell group).
- Toasts cut at the screen edge at 120 columns: `No menu here · Ctrl+P lists actio`, `Nothing to send · Alt+Shift+R goes to Reca` (CONV-04, shared).
- `Ctrl+R` in a read-only viewer that holds a full request answers `Nothing to send` (shared editor/app path).
- The Tip strip `The rail hides when it is narrow…` takes three rows of the Canary screen at 80x24 (`signals-canary/80x24__hits.txt`; tip group).
- Settings › Oracle pane title `Oracle · [oracle] · restart` and the cut right column (`settings/120x40__sec-oracle.txt`; group 16).
- Delete dialog body line touches both borders (`Its hits are forgotten; the token definition is removed.`; shared dialog width).
- CONV-11 vocabulary inside my screens: `Hit in Proxy transaction #3`, `Proxy` in hit rows while the lens is called Traffic.

## Could not verify

- **Oracle in any state but Off.** It was never enabled and never contacted a server. The interactions table, payloads view, `Custom data:` / `Note:` fields, status line buttons, `N new ↓` badge, hit toasts, Send to Recast from an interaction, the `Turn on Oracle?` and `Start a new Oracle client?` dialogs as rendered, and the unreachable/stopped states were read in `tools/oracle/*` only. ORACLE-06 is code only. No layout, colour or footer claim is made about those states.
- Whether Settings › Oracle can be changed in the example project (not tried).
- A token inside real escape-sequence bytes of a response: the audit origin's `/ansi` and `/wide` bodies do not reflect the path, so the response hits were in a plain HTML page.
- NO_COLOR and 16-colour rendering of the Canary panes; kitty-only chords (`Ctrl+Shift+.`); real pointer hover.
- Who removed U+202E from the hostile label (hexe or tmux).

## Extra captures taken

`captures/before/signals-canary/` (each `.txt` + `.ansi`): `120x40__a14-hits-focus-no-detail`, `120x40__a14-hits-selection-below-fold`, `80x24__a14-hits-selection-below-fold`, `120x40__a14-detail-title-vs-content`, `120x40__a14-resp-hit-shows-request-wrong-highlight`, `120x40__a14-req-hit-highlight`, `120x40__a14-pgup-stale-detail`, `120x40__a14-source-filter-recast-empty`, `120x40__a14-hit-pivot-key`, `120x40__a14-focus-detail`, `120x40__a14-detail-menu`, `120x40__a14-form-1-off`, `80x24__a14-forms-10-chips-clipped`, `120x40__a14-hit-in-hostile-wide-response`, `120x40__a14-space-paused`, `120x40__a14-delete-dialog`, `80x24__a14-delete-dialog`.
`captures/before/signals-oracle/`: `120x40__a14-off-help`.
Instances `a14-t` (temp, proxy 23650, origin 23651) and `a14-e` (example) are stopped; the origin process is killed.
