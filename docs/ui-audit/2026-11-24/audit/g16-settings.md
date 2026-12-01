# Group 16: Settings, Extensions, Dashboard (`g16-settings`)

Screens: `settings`, `settings-keymap`, `settings-menu`, `dlg-settings-guard`, `settings-apprentice-setup`, `extensions`, `dashboard`.
Binary `hexe-before`, lens shell. Live instance `a16-ex` (`--example`, 120x40 and 80x24), stopped. Paths are relative to `crates/hexe-tui/src/`.

## Summary

1. Settings is a sound sidebar + form: stable panes, a doc footer per field, working find (`/`), a row menu with reasons, a real undo. Its weak point is that a value is written to `config.toml` on one bare key press (`Left`/`Right`/`h`/`l`), which the screen never says before the press, and two bare section letters in a row (`m` then `l`) change and save a setting.
2. Undo is the only safety net and it fails exactly when it is needed: `Ctrl+Z` pressed straight after a change is refused (`Not saved · config.toml changed meanwhile`) or dropped.
3. Keymap page: search, capture panel, conflict lines and kitty warnings all work, and Quit and the palette cannot be stranded. Only the footer during capture and the 80-column truncation are wrong.
4. Extensions does **not** hang. `Loading plugins…` is a 4 s toast with no "done" message; the reported dead `e` was `e` on an already enabled plugin, which is silent.
5. Dashboard is a static placeholder. Space ▸ `event log` opens it with the Tasks pane focused; nothing is ever logged there. There is no mouse-capture off switch anywhere (GLOBAL-06 stands).

Counts: 20 findings: major 3, minor 13, polish 4; fix now 16, needs owner decision 4.

## Works well, leave alone

- Section letters drawn as the bold underlined accent letter inside the word, only while the Sections list has focus (`settings/120x40__sec-proxy.ansi` vs `…__focus-fields.ansi`); they survive NO_COLOR as bold underline.
- The doc footer: `[proxy] listen` / what it does / `Default … · set in config.toml:4 · [ Reset to 400 ]`, and the right-hand column of format hints (`ip:port`, `50–2000`, `asks`, `1 of 3`).
- `/` find: `/ scroll` jumps to `Mouse › Scroll lines` (checked live); printable keys (`q ? / j` and Space) typed into a field stay text.
- Row menu with reasons in the right column (`Reset to default  not set`, `Undo last settings change  nothing to undo`).
- Keymap capture panel: `Got Ctrl+G · the terminal sent 'g' + Ctrl`, `✗ Ctrl+G is Open navigation menu here: only one can have it`, `! Without the kitty protocol Ctrl+Shift+G arrives as Ctrl+G too`, buttons `[ Bind, unbind it ] [ Other key ] [ Cancel ]`; it wraps and stays whole at 80x24 (`settings-keymap/80x24__capture-conflict`).
- Lock-out guard: `Del` on Quit gives `! Not saved · needs any key · Quit hexe`; Quit and the palette must keep a Global key every terminal sends (`tools/settings/keys.rs:577-608`).
- Problems page: `! config.toml:3  unknown key …`, `Enter goes to Proxy › proxy.bogus_key`, the `•1` badge on the section, `Del` on the unknown-key row; the parse-error state (`The file does not parse, so hexe will not rewrite it`, `[ Copy path ]`).
- The save toast `✓ Saved Double-click · ^Z undoes` and `Undid Double-click`.
- Extensions row menu (`Enable plugin  already enabled`, `Reload plugin  not faulted`) and its help group.
- Guard dialogs state the consequence in plain words and default to Cancel.

## Answers to the points raised in the brief

- **Mouse-capture off switch**: there is none. Settings › Mouse has `Double-click`, `Scroll lines`, `Hover highlight` only (`settings/120x40__sec-mouse.txt`); `terminal.rs:314` always enables capture; hover off only drops any-motion tracking. The only way to select terminal text is `Hold Shift…`, written on the Dashboard and in help, not in Settings › Mouse. This is GLOBAL-06, not re-reported.
- **Extensions hang**: not real (EXT-01, EXT-02).
- **Validation under a valid value**: not reproduced. The error shows for an invalid or incomplete value only (SETTINGS-07); capH's captures used invalid text.
- **Rebind lock-out**: guarded for Quit and the palette (above). Other actions (help, Esc, Enter) can be unbound; the palette stays reachable, so this is acceptable.
- **Dashboard today**: `No tasks yet / Scans, attacks and tool runs report here` and six fixed welcome lines (proxy address, CA URL, CA file path, two key hints, the Shift tip). Static text from `tools/dashboard.rs:7-27`. Space ▸ App ▸ `event log` (`shell/quick_menu.rs:673`) selects this tool: it leads to the placeholder (DASH-01, DASH-02). CA path: DASH-03.

## Findings

### SETTINGS-01  Two section letters in a row change and save a setting
- Severity: major
- Screen: settings   Sizes: all
- Evidence: `captures/before/settings/120x40__section-letters-m-then-l.txt`: after `m` then `l` from the Sections list:
  `─ Sections ───│━ ▸ Mouse · [mouse] ━━` / `▸ Double-click    • 500 ms` / status `✓ Saved Double-click · ^Z undoes`; `config.toml` line 4 `double_click_ms = 500` (was 450). A section letter moves focus into the fields pane (`tools/settings/mod.rs:2710`), where `l`/`h` are `settings.next_value`/`prev_value` (`assets/keymap.default.toml:761` block) and `l`, `h` are also the letters of Oracle and Tutorial. `p` then `m` leaves the user in Proxy: the second letter is dead.
- Skill: Input, Focus, and Editing › Text fields ("mnemonic actions must not fire globally"); Anti-Patterns › Global mnemonic shortcuts; CONV-08.
- Change: pressing a section letter shows that section and the next letter still means a section; no value changes from typing section letters.
- Acceptance: Space `,`, then `m`, `l`: the Oracle section is shown, `config.toml` unchanged, no `Saved` toast. `p`, `m`: Mouse is shown.
- Bucket: needs owner decision. Options: (a) a section letter selects the section and focus stays on Sections (`Enter`/`Tab` goes in); (b) keep the jump, and drop bare `h`/`l` as value steppers in `settings_fields` (arrows stay); (c) keep both, and steppers only preview until `Enter`. Recommend (a).
- Files: `tools/settings/mod.rs`, possibly `assets/keymap.default.toml`
- Verified by: live run

### SETTINGS-02  `Left`/`Right` writes the file at once and the screen does not say so
- Severity: major
- Screen: settings   Sizes: all
- Evidence: `captures/before/settings/120x40__arrow-right-saved.txt`: one `Right` on `Double-click`: `▸ Double-click    … 450 ms`, toast `✓ Created config.toml · see Files`; the file now holds `double_click_ms = 450`. Before the press the footer reads `Right more · ^G go to · F8 mode · Left less · Enter edit · Del reset · ^P palette · M-; menu`: no word that it saves, no undo hint (`HINTS_NUMBER`, `HINTS_ENUM`, `tools/settings/mod.rs:102-113`; only `HINTS_BOOL` lists undo, and it is dropped by width). The first save's toast names no undo. `Left` is also the reflex for "back to the list on the left".
- Skill: Input, Focus, and Editing ("Show a short footer for currently available actions"); Destructive action › consequence shown.
- Change: the fields pane says that changes save at once and that `Ctrl+Z` undoes (pane title or doc footer line), the footer of number, choice and text rows carries `^Z undo` once something can be undone, and the first-save toast reads like the others (`✓ Saved Double-click · ^Z undoes`).
- Acceptance: Settings › Mouse, focus fields: the words `saved at once` (or the owner's wording) and `Ctrl+Z` are on screen at 80x24 before any key; after `Right`, the status row shows `^Z undo`.
- Bucket: fix now (copy and hints). Whether a bare arrow should step and save at all is the owner's call; if asked, recommend arrows preview and `Enter` saves for numbers.
- Files: `tools/settings/mod.rs`, `tools/settings/render.rs`
- Verified by: live run

### SETTINGS-03  `Ctrl+Z` right after a change is refused or lost
- Severity: major
- Screen: settings   Sizes: all
- Evidence: live, twice. (1) `Shift+Right` (450 → 950) then `Ctrl+Z` 0.5 s later: value stays `• 950 ms`, toast `! Not saved · config.toml changed meanwhile`; hexe's own write is the "change" (`tools/settings/mod.rs:1380`, `config/edit.rs:387`). A second `Ctrl+Z` then worked. (2) `Left` then `Ctrl+Z` 0.15 s later: nothing happened, toast still `✓ Saved Double-click · ^Z undoes`; the same key 7 s later undid it.
- Skill: State and Async Work › "Repeated action would start duplicate writes: track pending operation identity"; Input, Focus, and Editing.
- Change: an undo pressed while the save is still being written is carried out when the write finishes; it is never refused because of hexe's own write and never dropped.
- Acceptance: on a number field send `Right` and `Ctrl+Z` 100 ms apart: the old value is back, toast `Undid <label>`, file unchanged from before.
- Bucket: fix now
- Files: `tools/settings/mod.rs`, `config/edit.rs`
- Verified by: live run

### SETTINGS-04  Guard dialogs: `Enter` cancels without a word and `Y` does nothing (CONV-02)
- Severity: minor
- Screen: dlg-settings-guard   Sizes: all
- Evidence: `captures/before/dlg-settings-guard/80x24__verify-tls-toggle.txt`: `┃         Tab, Enter stop verifying · Esc cancels        ┃` / `┃            [ Stop verifying ]   [ Cancel ]             ┃`. Live: `Enter` closed it, value still `[x] on`, no toast; `y` left the dialog open; `Tab`, `Enter` saved (`! [ ] off … restart to apply`). `tools/settings/mod.rs:3112-3119` ("no letter confirms it"). The key line also sits directly under the body with no blank line.
- Skill: Input, Focus, and Editing › Destructive action; CONV-02 (local fix).
- Change: the guard dialogs use the majority form: `Y <verb> · Esc keeps it`, `Y` confirms, `Enter` and `Esc` keep; a blank line separates body and key line.
- Acceptance: Proxy › Verify upstream TLS, `Space`: key line names `Y`; `y` saves, `Enter` leaves `[x] on`.
- Bucket: fix now (CONV-02 ruling; the code comment shows "no letter" was deliberate, so the owner may want to look)
- Files: `tools/settings/mod.rs`, `tools/settings/api_key.rs:141`, `tools/settings/model_setup.rs:165`
- Verified by: live run

### SETTINGS-05  Footer hints are false while a key is being captured
- Severity: minor
- Screen: settings-keymap   Sizes: all
- Evidence: `captures/before/settings-keymap/120x40__rebind-prompt.txt`: panel `Every key counts, even Ctrl+Q and Ctrl+C · a click cancels`, status row `Esc cancel · ^G go to · F8 mode · ^Q quit · ^P palette · M-; menu`. Live: `Ctrl+G` was captured (`Got Ctrl+G`), it did not open the Go menu. `HINTS_CAPTURE` (`tools/settings/mod.rs:179`) is right; the global hints are appended.
- Skill: Input, Focus, and Editing › footer for currently available actions.
- Change: while waiting for a key the status row shows only `Esc cancel`.
- Acceptance: Keymap, `Enter` on a binding: last row holds no `^G`, `F8`, `^Q`, `^P`, `M-;`.
- Bucket: fix now
- Files: `tools/settings/mod.rs`, `ui/status_bar.rs`
- Verified by: live run

### SETTINGS-06  The selected section can be off screen; scroll offset is not re-clamped
- Severity: minor
- Screen: settings   Sizes: 80x24, and 120x40 after a resize
- Evidence: `captures/before/settings/80x24__files-selected-offscreen.txt`: pane title `━ ▸ Files · read-only ━`, Sections list ends at `     Actions`, no `▸` row and no "more" cue (`Project`, `Files` hidden). `captures/before/settings/120x40__section-letters-m-then-l.txt`: back at 120x40 the list still starts at `Browser` (Proxy hidden) with 15 empty rows below. `sec_scroll` is only adjusted in the Up/Down step (`tools/settings/mod.rs:1636-1646`), not on a letter jump, find or resize; `render.rs:566` computes `more` but nothing is drawn in these captures.
- Skill: Responsive Behavior ("Keep the selected item visible", "Clamp scrolling after … a smaller viewport").
- Change: the selected section is always in view however it was chosen; when rows are hidden a `↓ N more` / `↑ N above` cue shows; a taller window shows the list from the top.
- Acceptance: 80x24, Sections, `i`: `▸ Files` is on screen. Resize to 120x40: first row is `Proxy`.
- Bucket: fix now
- Files: `tools/settings/mod.rs`, `tools/settings/render.rs`
- Verified by: live run

### SETTINGS-07  The error line appears mid-typing and pushes the rows down
- Severity: minor
- Screen: settings   Sizes: all
- Evidence: live: `Enter` on Listen address, typed `127.`: `▸ Listen address        [127.▏ …]  ip:port` / `                     invalid socket address syntax` (danger colour, `38;2;244;112;103`), the two rows below move down one line; with `127.0.0.1:9` and `127.0.0.1:9090` no error. `captures/before/settings/120x40__edit-error-while-typing.txt`, `…__hostile-long-edit.txt`. The text starts left of the value column. `Enter` on an invalid value keeps the field open with the error (good).
- Skill: Visual Hierarchy and Accessibility (stable spacing); CONV-24 ("an error clears when its cause does": it does).
- Change: while typing, an incomplete value shows the muted format hint (`ip:port`); the red reason appears when `Enter` is refused or typing pauses, aligned under the value, and the rows below do not move.
- Acceptance: type `127.`: rows `Intercept on start` and `Verify upstream TLS` stay on the same screen lines as before; no red text until `Enter`.
- Bucket: fix now
- Files: `tools/settings/render.rs`, `tools/settings/mod.rs`
- Verified by: live run

### SETTINGS-08  Read-only sections cannot be edited and "open file" only copies a path
- Severity: minor
- Screen: settings   Sizes: all
- Evidence: `captures/before/settings/80x24__files-selected-offscreen.txt`: `config.toml   present   read-only`, `[ Copy config.toml path ]`, footer `^E path`; live `Ctrl+E` → `Copied path · via terminal (OSC 52)`. Editors, Tools, Actions, Project are under `── read-only ──`. `tools/settings/mod.rs:2760` (`OpenFile => copy_path`). Everywhere else `Ctrl+E` hands the focused text to `$EDITOR` (`editor.external`).
- Skill: Input, Focus, and Editing (restore terminal before handing control to an editor); owner's rule of few steps and no copy-paste.
- Change: from Settings the user can get into the file without leaving hexe and pasting a path into another terminal.
- Acceptance: Settings › Files, the open action: `$EDITOR` opens `config.toml`; on exit hexe redraws and reloads.
- Bucket: needs owner decision. Options: (a) `Ctrl+E` opens the file in the configured editor through the existing hand-over, copy stays in the row menu; (b) keep copy only, but name it so on the button and in the read-only toast (already true in the palette: `Copy config.toml path`); (c) make the read-only sections editable in place. Recommend (a).
- Files: `tools/settings/mod.rs`, `tools/settings/actions.rs`, `external_editor.rs`
- Verified by: live run

### SETTINGS-09  Listen address shows 127.0.0.1:8080 while the proxy listens elsewhere
- Severity: minor
- Screen: settings   Sizes: all
- Evidence: `captures/before/settings/200x60__sec-proxy.txt`: field `▸ Listen address        127.0.0.1:8080`, rail on the same screen `Proxy / ● 127.0.0.1 / :35719`. The example project picks its own port. CONV-10 (live address).
- Skill: State and Async Work (show real state); CONV-10.
- Change: when the running listener differs from the configured value, the row or the doc footer says so (`listening on 127.0.0.1:35719 in the example project`).
- Acceptance: `--example`, Settings › Proxy: the live port is on screen next to the field.
- Bucket: fix now
- Files: `tools/settings/render.rs`
- Verified by: capture

### SETTINGS-10  Keymap rows cut action names to 18 cells at 80 columns
- Severity: minor
- Screen: settings-keymap   Sizes: 80x24
- Evidence: `captures/before/settings-keymap/80x24__global-default.txt`: `Go to Dashboard (t…    unbound here  + add`, `Go to Proxy (tool …    unbound here  + add`, `Open command palet…    Ctrl+Shift+P (kitty)  +1 + add`, with 15 to 20 blank cells at the right of the same rows. `tools/settings/keys_render.rs`.
- Skill: Responsive Behavior (constraints and content priorities).
- Change: at 80 columns the name column takes the free width before anything is cut; a chord list folds to `+N` first.
- Acceptance: 80x24 Keymap: `Go to Dashboard (tool 1)` and `Open command palette` are whole.
- Bucket: fix now
- Files: `tools/settings/keys_render.rs`
- Verified by: capture

### EXT-01  Loading plugins gives no result, which reads as a hang
- Severity: minor
- Screen: extensions   Sizes: all
- Evidence: `captures/before/extensions/120x40__demo-enabled.txt`: three rows listed and status `Loading plugins…`. Live: the rows are there 0.5 s after `l`; the toast stays its 4 s and is replaced by the hints; no `Loaded` message follows; `l` again shows the same toast. `tools/extensions/mod.rs:229-232`.
- Skill: State and Async Work (show an operation's result); conventions 1.7 loading.
- Change: when loading ends the status row says what happened (`✓ 3 plugins loaded`, or `No plugins found · <dir>`).
- Acceptance: Extensions, `l`: within a second the toast reads `✓ 3 plugins loaded`.
- Bucket: fix now
- Files: `tools/extensions/mod.rs`
- Verified by: live run (settles capH's "never finishes": it finishes)

### EXT-02  `e` and `r` are silent when they cannot act; the footer never offers `d`
- Severity: minor
- Screen: extensions   Sizes: all
- Evidence: live: `e` on `● ENABLED  Demo` and `r` on a healthy plugin change nothing and say nothing; footer on that row `l load · ^G go to · F8 mode · e enable · x unload` (`captures/before/extensions/120x40__demo-disabled.txt`, which is in fact an enabled row). `d` works (`○ DISABLED Demo`) and is in no footer. `tools/extensions/mod.rs:443-447` (fixed hints), `:233` (Reload runs the same call as Enable). The menu already knows the reasons (`already enabled`, `not faulted`).
- Skill: Input, Focus, and Editing › footer; CONV-17 (never silent).
- Change: the footer shows `d disable` on an enabled row and `e enable` on a disabled one; a key that cannot act toasts the menu's reason.
- Acceptance: on an enabled row the last line contains `d disable`, not `e enable`; `e` toasts `Already enabled`.
- Bucket: fix now
- Files: `tools/extensions/mod.rs`
- Verified by: live run

### EXT-03  Help lists `/` here, the key answers "not available yet"
- Severity: minor
- Screen: extensions   Sizes: all
- Evidence: live: help under `Here: global > extensions > list` lists `Search or filter ····· /` and `Pivot (next actions) ····· .`; `/` toasts `Search or filter: not available yet` (`app.rs:3961`).
- Skill: Input, Focus, and Editing › contextual help; CONV-17.
- Change: help for this screen does not list a filter it does not have (or the three-row list filters by name).
- Acceptance: Extensions, `?`: no `Search or filter` row; or `/` opens a filter.
- Bucket: fix now
- Files: `help/`, `tools/extensions/mod.rs`
- Verified by: live run

### EXT-04  `x` unloads at once; elsewhere `x` clears filters
- Severity: minor
- Screen: extensions   Sizes: all
- Evidence: live: `x` on a row: `Extensions (3)` → `(2)`, no dialog, no toast. `l` brings all three back. CONV-08 lists the clash.
- Skill: Input, Focus, and Editing › Destructive action (confirmation proportional to reversibility).
- Change: an unload is acknowledged and can be taken back.
- Acceptance: `x`: toast `Unloaded Demo · l loads it again`.
- Bucket: needs owner decision (binding). Options: (a) keep `x`, add the toast naming the way back; (b) move unload to `Del` behind the standard confirm; (c) leave. Recommend (a); the toast alone is a fix-now part.
- Files: `tools/extensions/mod.rs`, `assets/keymap.default.toml`
- Verified by: live run

### DASH-01  The Dashboard promises tasks and an event log and shows neither
- Severity: minor
- Screen: dashboard   Sizes: all
- Evidence: `captures/before/dashboard/120x40__stub.txt`: `No tasks yet` / `Scans, attacks and tool runs report here`, pane `Event log` with the welcome lines. Both are fixed `empty:` texts (`tools/dashboard.rs:7-27`); nothing feeds them. The Space menu row is called `event log` (`shell/quick_menu.rs:673`).
- Skill: app-patterns › Live Data ("distinction between unavailable and zero"); Input, Focus, and Editing › durable errors (GLOBAL-05, not repeated).
- Change: the screen either lists real tasks and events, or does not claim to.
- Acceptance: depends on the option.
- Bucket: needs owner decision. Options: (a) feed it: running and finished scans, attacks and jobs as rows that open in Jobs, and toasts with their time (this is GLOBAL-05 option a); (b) until then rename the pane and the Space row to what it is (`welcome`) and drop the Tasks sentence; (c) remove the Space row. Recommend (a), with (b) as the stopgap.
- Files: `tools/dashboard.rs`, `shell/quick_menu.rs`, `app.rs`
- Verified by: live run + code

### DASH-02  Space ▸ `event log` lands on the Tasks pane
- Severity: minor
- Screen: dashboard   Sizes: all
- Evidence: live: Space, `l` from Extensions: status row `Dashboard › Tasks │ …`, title `━ ▸ Tasks ━`, `─ Event log ─` unfocused.
- Skill: Input, Focus, and Editing › discoverable focus movement.
- Change: the row focuses the pane it names.
- Acceptance: Space, `l`: status row `Dashboard › Event log`.
- Bucket: fix now
- Files: `shell/quick_menu.rs`, `shell/app_quick.rs`
- Verified by: live run

### SETTINGS-11  `restart to apply` and `↻` stay after the change is undone
- Severity: polish
- Screen: settings   Sizes: all
- Evidence: live: Verify upstream TLS off (`Tab`, `Enter`), then `Ctrl+Z` → `▸ Verify upstream TLS   [x] on      restart to apply`, section `▸ Proxy ↻`, toast `Undid Verify upstream TLS`. The file again equals the running state.
- Skill: State and Async Work (state shown matches state held).
- Change: the restart mark shows only while the saved value differs from the running one.
- Acceptance: toggle and undo: no `restart to apply`, no `↻`.
- Bucket: fix now
- Files: `tools/settings/mod.rs`, `tools/settings/render.rs`
- Verified by: live run

### SETTINGS-12  Byte sizes as raw numbers (CONV-13)
- Severity: polish
- Screen: settings-apprentice-setup   Sizes: all
- Evidence: `captures/before/settings-apprentice-setup/120x40__default.txt`: `Answer size   16384 B   4096–262144`, `Context size   32768 B   8192–2097152`.
- Skill: Visual Hierarchy and Accessibility (labels, units); CONV-13.
- Change: `16 KiB`, range `4 KiB–256 KiB`; the edit field still takes bytes.
- Acceptance: the row reads `16 KiB`.
- Bucket: fix now
- Files: `tools/settings/render.rs`
- Verified by: capture

### EXT-05  Extensions pane title, details grid, empty state
- Severity: polish
- Screen: extensions   Sizes: all
- Evidence: `captures/before/extensions/120x40__demo-enabled.txt`: title `Extensions (3)` (CONV-12; `tools/extensions/render.rs:82`); `version  1.0  api      1.0` / `source   native  state    ENABLED` (two ragged pairs per line, text flush against the divider); status row `Extensions │` with no `1/3`. `…__empty.txt`: `scripts live in the plugins dir` names no path (`tools/extensions/mod.rs:50-54`).
- Skill: Visual Hierarchy and Accessibility (stable spacing and labels); CONV-12.
- Change: `Extensions · 3`; one label per line with a one-cell margin; position `1/3` in the status row; the empty state gives the directory.
- Acceptance: capture shows `━ ▸ Extensions · 3 ━` and `<config dir>/plugins` in the empty state.
- Bucket: fix now
- Files: `tools/extensions/render.rs`, `tools/extensions/mod.rs`
- Verified by: capture

### DASH-03  The CA file line is an absolute path that cannot be copied
- Severity: polish
- Screen: dashboard   Sizes: 80x24 most
- Evidence: `captures/before/dashboard/80x24__stub.txt`: `    CA file: /home/user/.cache/hexe-ui-audit/capH-ex/data/ca/hexe-ca-cert.pem` (72 of 80 cells; a slightly longer home path is cut). The pane is a placeholder with no selection and no key; the footer is `? help` only.
- Skill: Responsive Behavior; owner's rule of no copy-paste friction.
- Change: the path belongs where it can be acted on (the walkthrough's CA step already has `[ Copy … ]`). On the Dashboard show the home directory as `~`, cut in the middle with `…`, and name the action that copies it; or drop the line and keep the `/cert` URL.
- Acceptance: 80x24 with a 120-character data dir: the line ends in `…/ca/hexe-ca-cert.pem` and a copy action is named.
- Bucket: fix now
- Files: `tools/dashboard.rs`, `tools/mod.rs` (placeholder substitution)
- Verified by: capture

## Noticed, left alone

- GLOBAL-13 (cue and hints interleaved, `↓ 633 mRight next`): also at 80x24 as `Intercept off 9 more Right next` (`settings-keymap/80x24__global-default`) and `Intercept off  more   Enter open` (`settings-apprentice-setup/80x24__default`); the cue is written into the status row by the Settings render and then overwritten by the hints.
- GLOBAL-06: Settings › Mouse does not mention `Hold Shift` at all; the tip lives on the Dashboard and in help only.
- `dlg-config-broken/80x24__syntax-error`: the dialog body starts with the full absolute config path, and the status row shows `✗ Proxy not started: port in use` at the same moment (group 1).
- `settings/120x40__proxy-section-with-unknown-key`: the rail tip strip takes three rows of the Settings panes and ends in `^P palette › Don't show again` (CONV-01, CONV-18).
- Palette has no `Go to Settings` (capH); Settings is reached by Space `,` or Go menu (group 2).
- Help overlay shows the instance's absolute project path on its second line (`Project example · /home/user/.cache/…`), seen from Extensions (group 2).
- Extensions: `.` opened a menu (`Extensions › Menu` in the status row) that did not appear in the top ten rows of my capture; a right click sent without a prior move showed nothing (GLOBAL-07 trap, not pursued).
- `tools/extensions/mod.rs:233`: Reload and Enable are the same engine call (code only).

## Could not verify

- "Unknown keys are reported only in Settings, no startup notice" and "a type or range error blocks the whole file with the dialog": from capH's index; the captures show only the syntax-error dialog and the Problems page, and I did not start a broken-config instance.
- Value menu (`Enter` on a choice row), keymap row menu, the other guard dialogs (Oracle, remote model, tmux), API key and Test connection states: not captured, not run (would need endpoints).
- Extensions fault state (`✖ fault: …`) and the Activity pane.
- NO_COLOR and 16-colour rendering of these three tools specifically (relied on conventions 1.2).
- Mouse: clicking a checkbox or stepping a number with the wheel (whether a stray click saves) was not tried.
- Kitty-only chord capture (no kitty protocol under tmux).
- One dropped `x` when two were sent in the same burst in Extensions (seen once, not reproduced).

## Extra captures taken

- `captures/before/settings/120x40__arrow-right-saved`
- `captures/before/settings/120x40__edit-error-while-typing`
- `captures/before/settings/120x40__section-letters-m-then-l`
- `captures/before/settings/80x24__files-selected-offscreen`
- `captures/before/settings/80x24__sections-project-selected`
- `captures/before/settings-keymap/120x40__capture-conflict`
- `captures/before/settings-keymap/80x24__capture-waiting`
- `captures/before/settings-keymap/80x24__capture-conflict`
