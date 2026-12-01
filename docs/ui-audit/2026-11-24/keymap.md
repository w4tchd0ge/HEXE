# hexe keymap as shipped (UI audit 2026-11-24)

Extracted from code on branch `ui-audit/2026-11-24` by the inventory agent
(`inv`). Read-only research: nothing here was checked in the running app.
All paths are relative to `crates/hexe-tui/` unless they start with `docs/`.

Sources:

- `assets/keymap.default.toml` (1172 lines): the authoritative defaults.
  The binding tables in section 2 are generated from it by script, so the
  chords and ids are exact. Labels come from the `meta()` tables
  (`src/action.rs:869-1132` and the per-tool `actions.rs` files).
- `src/keymap/mod.rs` (contexts, chains, lookup), `src/keymap/chord.rs`
  (canonical form, kitty rule), `src/keymap/legacy.rs` (old names),
  `src/keymap/label.rs` (how chords are shown), `src/config/keymap.rs`
  (layering the user's `keymap.toml`).
- `src/input.rs` (the one place a key event becomes an `Action`),
  `src/hit.rs` (mouse), `src/app.rs:1447-1520` (which chain is live).
- `docs/ux/keybindings.md` (the project's own keymap audit: provisional
  table in its section 3.11, collision register C1 to C49 in its section 5).

Counts: 54 contexts (`Context::ALL`, `src/keymap/mod.rs:208`), every one has
a table in the default file; 461 bound action entries, 574 chords; about
310 bindable actions have no default chord (section 6).

A machine-readable version of the cross-context matrix (one row per key,
one column per context) is in `keymap-matrix.csv` beside this file.

---

## 1. How contexts work

- Every key event goes through `input::key_action` (`src/input.rs:48`):
  the chord is looked up along the **focus chain** (a list of contexts,
  innermost first, `global` always last). The first level that binds the
  chord wins (`Keymap::lookup`, `src/keymap/mod.rs:930`). An unbound chord
  becomes `Action::Key(chord)` and goes to the focused widget.
- **Text-entry stop.** `editor`, `text_input` and `palette` are text-entry
  contexts (`Context::is_text_entry`, `src/keymap/mod.rs:401`). At such a
  level an unmodified typing key (a character, Enter, Backspace, Delete,
  Insert, arrows, Home/End, PgUp/PgDn; `KeyChord::is_text_input`,
  `src/keymap/chord.rs:313`) is checked against that level's own table and
  then stops: it never reaches outer levels. `esc`, `tab`, `shift+tab`,
  function keys and every ctrl/alt chord still fall through. So `?`, `j`,
  `space`, `/` are text in an editor, while `ctrl+space`, `f5`, `ctrl+t`
  still act.
- **The chain is built in `AppState::chain`** (`src/app.rs:1447`,
  `chain_inner` at `:1470`). In order of precedence:
  - a live tip or first-visit tour on screen puts `tip` in front; a
    tutorial Look step or closing line puts `tutorial` in front (never on a
    Press/Do step);
  - an open overlay replaces the tool's chain entirely: palette and help →
    `[palette]`; project picker → `[palette]`; dialog and walkthrough →
    `[]` (bare `global`); "Your terminal" → `[list]`; context menu →
    `[menu]`; quick menus → `[go_menu]` / `[mode_menu]` / `[leader]`; the
    one-line prompt (go to id, pipe, variable name) → `[text_input]`;
    tutorial card → `[tutorial]`; Apprentice window → `[apprentice]`, or
    `[apprentice_prompt, text_input, apprentice]` with the prompt focused;
  - no overlay, a shell mode on: Mark rows → `mark_rows` in front of the
    list's chain with text entry removed; Resize panes → `[resize]`;
  - no overlay, insertion mode on: the tool's chain with its text-entry
    levels removed and `insertion` in front;
  - the rail focused (lens shell, width ≥ 150) → `[list, rail]`;
  - otherwise the active tool's chain for its focused pane
    (`ToolView` → `tool_chain`, `src/app.rs:1433`).
- **Modal contexts** (they own the bare keys while on): `menu`, `palette`,
  `go_menu`, `mode_menu`, `leader`, `insertion`, `mark_rows`, `resize`,
  `tutorial` (card), `apprentice*` (the window never inherits the tool's
  context), and dialogs (bare `global` plus the hard-coded keys of
  section 7).
- Every chain the UI can produce is listed in `KNOWN_CHAINS`
  (`src/keymap/mod.rs:415`); `Keymap::check` runs over them at startup and
  reports same-context conflicts.
- **Canonical chords**: letters lowercase plus `shift`; shifted punctuation
  is stored as the produced character (`ctrl+shift+.` ≡ `ctrl+>`)
  (`src/keymap/chord.rs` module docs).
- **Kitty-only chords** (`KeyChord::needs_enhanced_keyboard`,
  `src/keymap/chord.rs:289`): ctrl+punctuation, ctrl+shift+letter,
  `ctrl+i`, `ctrl+m`, shift/ctrl+enter, any `super` chord, the `menu` key.
  Without the protocol they collapse (`legacy_collapse`, `:375`):
  `ctrl+shift+r` → `ctrl+r`, `ctrl+i` → `tab`, `ctrl+enter` → `enter`,
  `ctrl+.` → `.`. Labels put deliverable chords first and the status bar
  hides chords the terminal cannot send (`src/keymap/label.rs`).
- **User file**: `keymap.toml` in the config dir is layered per entry
  (`src/config/keymap.rs`); unknown ids or chords drop that entry with a
  warning; `= []` unbinds; key sequences are not supported.
- **Legacy names** read as aliases with a warning
  (`src/keymap/legacy.rs:41-63`): tables `[decoder]`→`[transmuter]`,
  `[repeater]`→`[recast]`, `[intruder]`→`[ritual]`,
  `[collaborator]`→`[oracle]`; ids `repeater.send`→`recast.cast`,
  `logger.filter.repeater|intruder`→`…recast|ritual`, plus the prefix swaps
  `decoder.`/`repeater.`/`intruder.`.
- In Settings › Keymap a key capture (`capture` in `input::key_action`,
  `src/input.rs:57`) bypasses the keymap: the next key arrives as
  `Action::CapturedKey`.

### Chains per surface (from `KNOWN_CHAINS`, innermost first)

| Surface | Chain |
|---|---|
| Proxy HTTP history table | `list > history > proxy` (`text_input >` in front while the filter or comment field is open) |
| Proxy request/response/intercept editor | `editor > proxy` |
| Proxy WebSockets table / message viewer | `list > websockets > proxy` / `editor > websocket_message > proxy` |
| Logger table / message panes | `list > history > logger` / `editor > logger` |
| Recast editors / target bar, rename | `editor > recast` / `text_input > recast` |
| Cast Settings pane / its dialog field | `cast_settings > recast` / `text_input > cast_settings > recast` |
| Recast group dialog off its fields | `recast_group > recast` |
| Ritual template / forms / results | `editor > ritual` / `list > ritual`, `text_input > ritual` / `list > results > ritual` |
| Map tree / its filter / card | `map_tree > list > sitemap > services > target` / `text_input >` the same / `map_card > list > target` |
| Target site map (classic) | `list > sitemap > target` |
| Target scope rules / services / credentials | `list > scope > target` / `list > services > target` / `list > credentials > target` |
| Service discovered URLs | `service_urls > list > services > target` |
| Target forms and fields | `text_input > target`, `text_input > list > services > target` |
| Transmuter panels | `editor > transmuter` |
| Comparer lists / compared items | `list > comparer` / `editor > comparer` |
| Findings list / detail rows / viewer | `list > finding_list > findings` / `list > finding_detail > findings` / `editor > findings` |
| Jobs table / output pane / form | `list > jobs` / `jobs` / `text_input > jobs` |
| Extensions list / detail | `list > extensions` / `extensions` |
| Settings sections / fields / value being typed | `list > settings_sections > settings` / `list > settings_fields > settings` / `text_input > settings_fields > settings` |
| Oracle interactions / payloads / detail | `list > interactions > oracle` / `list > payloads > oracle` / `editor > oracle` |
| Canary tokens / forms strip / hits / hit viewer | `list > canary_list > canary` / `canary_forms > canary` / `list > canary_hits > canary` / `editor > canary` |
| Scanner lists / issue viewer | `list > scanner` / `editor > scanner` |
| Apprentice lens inbox and views / detail card / activity filter | `apprentice_inbox > list > apprentice` / `apprentice_inbox > apprentice` / `text_input > apprentice_inbox > list > apprentice` |
| Rail (focused) | `list > rail` |

---

## 2. Bindings per context

Generated from `assets/keymap.default.toml`. **K** marks a chord that needs
the kitty keyboard protocol; "fallback" lists the chords of the same
binding that every terminal delivers. "provisional" is the file's own
comment (the owner settles default chords later;
`docs/ux/keybindings.md` section 3.11). Categories are the palette/help
groups (`Category`, `src/action.rs:77`); for the per-tool command enums the
category shown is the wrapper's (`src/action.rs:869-1132`) and a handful of
`…show`/mouse ids may differ.

Reminder: every context also inherits what its chain's outer levels and
`[global]` bind, unless it is a text-entry level and the key is a typing
key.


### `[global]` (keymap.default.toml:62)

| Chord(s) | Action id | Label | Category | Notes |
|---|---|---|---|---|
| `ctrl+q` | `app.quit` | Quit hexe | App |  |
| `ctrl+shift+p` **K**, `ctrl+p` | `app.palette` | Open command palette | App | fallback: `ctrl+p` |
| `?`, `f1` | `app.help` | Show keyboard shortcuts | App |  |
| `alt+;` | `leader.open` | Open Space menu | Navigation |  |
| `tab` | `focus.next` | Focus next pane | Navigation |  |
| `backtab` | `focus.prev` | Focus previous pane | Navigation |  |
| `ctrl+f11` | `layout.pane_shrink` | Shrink focused pane | Navigation |  |
| `shift+f11` | `layout.pane_grow` | Grow focused pane | Navigation |  |
| `ctrl+shift+f11` | `layout.split_toggle` | Toggle split orientation | Navigation |  |
| `ctrl+.` **K**, `alt+.`, `ctrl+pagedown` | `tab.next` | Next tool | Navigation | fallback: `alt+.`, `ctrl+pagedown` |
| `ctrl+,` **K**, `alt+,`, `ctrl+pageup` | `tab.prev` | Previous tool | Navigation | fallback: `alt+,`, `ctrl+pageup` |
| `enter` | `nav.confirm` | Confirm | Navigation |  |
| `esc` | `nav.cancel` | Cancel or close | Navigation |  |
| `shift+f10`, `menu` **K**, `alt+m` | `nav.context_menu` | Open context menu | Navigation | fallback: `shift+f10`, `alt+m` |
| `ctrl+r` | `recast.send_to` | Send to Recast | Message |  |
| `ctrl+shift+r` **K**, `alt+shift+r` | `recast.switch_to` | Go to Recast | Navigation | fallback: `alt+shift+r` |
| `ctrl+shift+i` **K**, `alt+shift+i` | `proxy.show_intercept` | Go to Proxy intercept | Navigation | fallback: `alt+shift+i` |
| `ctrl+shift+h` **K**, `alt+shift+h` | `proxy.show_history` | Go to Proxy HTTP history | Navigation | fallback: `alt+shift+h` |
| `ctrl+shift+w` **K**, `alt+shift+w` | `proxy.show_websockets` | Go to Proxy WebSockets history | Navigation | fallback: `alt+shift+w` |
| `ctrl+i` **K**, `alt+i` | `ritual.send_to` | Send to Ritual (selection becomes a payload position) | Message | fallback: `alt+i` |
| `ctrl+shift+t` **K**, `alt+shift+d` | `transmuter.send_to` | Send to Transmuter | Message | fallback: `alt+shift+d` |
| `ctrl+e` | `editor.external` | Open in external editor | Editor |  |
| `ctrl+c` | `editor.copy` | Copy selection | Editor |  |
| `ctrl+shift+y` **K**, `alt+c` | `oast.copy_payload` | Copy new Oracle payload | Oracle | fallback: `alt+c` |
| `ctrl+shift+o` **K**, `alt+shift+c` | `oast.show` | Go to Oracle | Navigation | fallback: `alt+shift+c` |
| `ctrl+shift+m` **K**, `alt+shift+m` | `canary.show` | Go to Canary | Navigation | fallback: `alt+shift+m` |
| `ctrl+shift+s` **K**, `alt+shift+s` | `scanner.show` | Go to Scanner | Navigation | fallback: `alt+shift+s` |
| `f9`, `alt+g` | `insertion.toggle` | Reveal insertion points | Scanner |  |
| `shift+f7`, `f19` | `cast_settings.toggle` | Toggle Cast Settings | Recast |  |
| `ctrl+t` | `proxy.intercept_toggle` | Toggle intercept | Proxy |  |
| `ctrl+f` | `proxy.forward` | Forward intercepted message | Proxy |  |
| `ctrl+d` | `proxy.drop` | Drop intercepted message | Proxy |  |
| `ctrl+shift+b` **K**, `alt+f` | `findings.create_from` | Create finding from this | Message | fallback: `alt+f` |
| `alt+shift+f` | `findings.show` | Go to Findings | Navigation |  |
| `ctrl+g`, `ctrl+shift+g` **K** | `shell.go_menu` | Open navigation menu | Navigation | fallback: `ctrl+g`; provisional |
| `f8` | `shell.mode_menu` | Open mode menu | Navigation | provisional |
| `ctrl+shift+j` **K**, `alt+shift+j` | `jobs.show` | Go to Tools | Navigation | fallback: `alt+shift+j` |
| `ctrl+shift+e` **K**, `alt+r` | `render.toggle` | Toggle Raw | Render | Message | fallback: `alt+r` |
| `alt+n`, `f6` | `render.cycle` | Cycle renderer (this response) | Message |  |
| `ctrl+shift+a` **K**, `alt+shift+a` | `apprentice.toggle` | Apprentice window | Apprentice | fallback: `alt+shift+a` |
| `shift+f9`, `f21` | `apprentice.halt` | Halt the Apprentice server | Apprentice |  |

Explicitly unbound here (`= []`): `tab.select.1`, `tab.select.2`, `tab.select.3`, `tab.select.4`, `tab.select.5`, `tab.select.6`, `tab.select.7`, `tab.select.8`, `tab.select.9`, `proxy.intercept_ws_to_server`, `proxy.intercept_ws_to_client`, `comparer.send_to`, `comparer.send_response_to`, `oast.copy_payload_url`, `oast.new_client`, `oast.status`, `findings.add_evidence`, `recast.go_new`, `ritual.go_new`, `extensions.show`, `mode.mark_rows`, `mode.resize`, `settings.show`, `settings.show_for_tool`, `render.raw`, `render.show`, `render.image_backend`, `render.image_protocol`, `render.save_image_defaults`, `apprentice.start`, `apprentice.start_tier2`, `apprentice.clear_finished`, `apprentice.show`, `apprentice.view.inbox`, `apprentice.view.thread`, `apprentice.view.activity`, `apprentice.view.cage`, `apprentice.view.memory`, `apprentice.new_task`, `apprentice.task_close`, `apprentice.thread_delete`, `apprentice.new_main_thread`, `apprentice.memory_revert`, `apprentice.memory_delete`, `apprentice.memory_wipe`, `apprentice.observe_toggle`

### `[proxy]` (keymap.default.toml:247)

| Chord(s) | Action id | Label | Category | Notes |
|---|---|---|---|---|
| `ctrl+shift+k` **K**, `alt+k` | `editor.fix_content_length` | Fix Content-Length | Editor | fallback: `alt+k` |

### `[recast]` (keymap.default.toml:256)

| Chord(s) | Action id | Label | Category | Notes |
|---|---|---|---|---|
| `ctrl+space`, `f5` | `recast.cast` | Cast request | Recast |  |
| `ctrl+shift+.` **K**, `alt+shift+.`, `alt+right` | `recast.history_next` | Next request in history | Recast | fallback: `alt+shift+.`, `alt+right` |
| `ctrl+shift+,` **K**, `alt+shift+,`, `alt+left` | `recast.history_prev` | Previous request in history | Recast | fallback: `alt+shift+,`, `alt+left` |
| `ctrl+.` **K**, `alt+.` | `recast.tab_next` | Next Recast tab | Recast | fallback: `alt+.` |
| `ctrl+,` **K**, `alt+,` | `recast.tab_prev` | Previous Recast tab | Recast | fallback: `alt+,` |
| `ctrl+n` | `recast.tab_new` | New Recast tab | Recast |  |
| `ctrl+w`, `alt+w` | `recast.tab_close` | Close Recast tab | Recast |  |
| `ctrl+shift+t` **K**, `alt+shift+t` | `recast.tab_reopen` | Reopen closed tab | Recast | fallback: `alt+shift+t` |
| `f2` | `recast.tab_rename` | Rename Recast tab | Recast |  |
| `ctrl+l` | `recast.edit_target` | Edit target | Recast |  |
| `ctrl+shift+k` **K**, `alt+k` | `editor.fix_content_length` | Fix Content-Length | Editor | fallback: `alt+k` |
| `alt+t` | `recast.template_change` | Change request template | Recast |  |
| `shift+f5`, `f17` | `recast.cast_group` | Cast group | Recast | provisional |
| `ctrl+f5` | `recast.group_dialog` | Group… | Recast | provisional |
| `ctrl+shift+f5` | `recast.group_collapse` | Collapse or expand group | Recast | provisional |

Explicitly unbound here (`= []`): `recast.tab_duplicate`, `recast.title_restore`, `recast.cancel`, `recast.paste_as_tab`, `recast.auto_content_length`, `recast.follow_redirect`, `recast.group_mode_menu`, `recast.group_rename`, `recast.group_delete`, `recast.group_marked`, `recast.group_remove_item`

### `[ritual]` (keymap.default.toml:311)

| Chord(s) | Action id | Label | Category | Notes |
|---|---|---|---|---|
| `ctrl+enter` **K**, `f4` | `ritual.start` | Start attack | Ritual | fallback: `f4` |
| `ctrl+shift+m` **K**, `alt+p` | `ritual.pause` | Pause or resume attack | Ritual | fallback: `alt+p` |
| `ctrl+shift+k` **K**, `alt+k` | `ritual.cancel` | Cancel attack | Ritual | fallback: `alt+k` |
| `ctrl+shift+a` **K**, `alt+a` | `ritual.add_point` | Add § (selection becomes a position) | Ritual | fallback: `alt+a` |
| `ctrl+shift+x` **K**, `alt+x` | `ritual.clear_points` | Clear § (remove every position) | Ritual | fallback: `alt+x` |
| `ctrl+shift+u` **K**, `alt+u` | `ritual.auto_points` | Auto § (mark every parameter) | Ritual | fallback: `alt+u` |
| `ctrl+n` | `ritual.tab_new` | New Ritual tab | Ritual |  |
| `ctrl+w`, `alt+w` | `ritual.tab_close` | Close Ritual tab | Ritual |  |
| `f2` | `ritual.tab_rename` | Rename Ritual tab | Ritual |  |
| `ctrl+.` **K**, `alt+.` | `ritual.tab_next` | Next Ritual tab | Ritual | fallback: `alt+.` |
| `ctrl+,` **K**, `alt+,` | `ritual.tab_prev` | Previous Ritual tab | Ritual | fallback: `alt+,` |
| `ctrl+l` | `ritual.edit_target` | Edit Ritual target | Ritual |  |
| `ctrl+shift+.` **K**, `alt+right` | `ritual.view_next` | Next Ritual view | Ritual | fallback: `alt+right` |
| `ctrl+shift+,` **K**, `alt+left` | `ritual.view_prev` | Previous Ritual view | Ritual | fallback: `alt+left` |

Explicitly unbound here (`= []`): `ritual.auto_points_headers`, `ritual.attack_type`, `ritual.show_positions`, `ritual.show_payloads`, `ritual.show_options`, `ritual.show_results`

### `[editor]` (keymap.default.toml:351)

| Chord(s) | Action id | Label | Category | Notes |
|---|---|---|---|---|
| `ctrl+x` | `editor.cut` | Cut selection | Editor |  |
| `ctrl+v` | `editor.paste` | Paste from clipboard | Editor |  |
| `ctrl+z` | `editor.undo` | Undo edit | Editor |  |
| `ctrl+y`, `ctrl+shift+z` **K** | `editor.redo` | Redo edit | Editor | fallback: `ctrl+y` |
| `ctrl+shift+up`, `alt+up` | `editor.expand_selection` | Expand selection | Editor |  |
| `ctrl+shift+down`, `alt+down` | `editor.shrink_selection` | Shrink selection | Editor |  |
| `ctrl+a` | `editor.select_all` | Select all | Editor |  |
| `ctrl+shift+n` **K**, `alt+z` | `editor.toggle_wrap` | Toggle line wrap | Editor | fallback: `alt+z` |
| `ctrl+shift+l` **K**, `alt+l` | `editor.toggle_line_numbers` | Toggle line numbers | Editor | fallback: `alt+l` |
| `ctrl+shift+y` **K**, `alt+c` | `oast.insert_payload` | Insert Oracle payload | Oracle | fallback: `alt+c` |

Explicitly unbound here (`= []`): `oast.insert_payload_url`

### `[text_input]` (keymap.default.toml:381)

| Chord(s) | Action id | Label | Category | Notes |
|---|---|---|---|---|
| `ctrl+v` | `editor.paste` | Paste from clipboard | Editor |  |

### `[list]` (keymap.default.toml:384)

| Chord(s) | Action id | Label | Category | Notes |
|---|---|---|---|---|
| `up`, `k` | `nav.up` | Move up | Navigation |  |
| `down`, `j` | `nav.down` | Move down | Navigation |  |
| `home`, `g` | `nav.top` | Move to top | Navigation |  |
| `end`, `shift+g` | `nav.bottom` | Move to bottom | Navigation |  |
| `pageup` | `nav.page_up` | Page up | Navigation |  |
| `pagedown` | `nav.page_down` | Page down | Navigation |  |
| `/` | `nav.search` | Search or filter | Navigation |  |
| `.` | `graph.pivot_open` | Pivot (next actions) | Navigation |  |

### `[history]` (keymap.default.toml:399)

| Chord(s) | Action id | Label | Category | Notes |
|---|---|---|---|---|
| `space` | `leader.open` | Open Space menu | Navigation | provisional |
| `h` | `history.highlight_next` | Highlight history item (next colour) | Proxy |  |
| `shift+h` | `history.highlight_prev` | Highlight history item (previous colour) | Proxy |  |
| `c` | `history.comment` | Comment on history item | Proxy |  |
| `delete` | `history.delete` | Delete history item | Proxy |  |
| `s` | `history.sort_next_column` | Sort history by next column | Proxy |  |
| `shift+s` | `history.toggle_sort_dir` | Reverse history sort order | Proxy |  |
| `x` | `history.filter.clear` | Clear history filters | Proxy |  |
| `v` | `traffic.peek` | Peek / close peek | Navigation | provisional |

### `[websockets]` (keymap.default.toml:419)

| Chord(s) | Action id | Label | Category | Notes |
|---|---|---|---|---|
| `space` | `leader.open` | Open Space menu | Navigation | provisional |
| `t` | `websockets.direction` | Cycle WebSockets direction filter | Proxy |  |
| `m` | `websockets.kind` | Cycle WebSockets message type filter | Proxy |  |
| `e` | `websockets.edited` | Only edited or dropped WebSocket messages | Proxy |  |
| `b`, `alt+t` | `websockets.hex` | Toggle WebSocket message hex view | Proxy |  |
| `x` | `websockets.clear` | Clear WebSockets filters | Proxy |  |
| `v` | `traffic.peek` | Peek / close peek | Navigation | provisional |

### `[websocket_message]` (keymap.default.toml:434)

| Chord(s) | Action id | Label | Category | Notes |
|---|---|---|---|---|
| `ctrl+shift+t` **K**, `alt+t` | `websockets.hex` | Toggle WebSocket message hex view | Proxy | fallback: `alt+t` |

### `[menu]` (keymap.default.toml:440)

| Chord(s) | Action id | Label | Category | Notes |
|---|---|---|---|---|
| `up` | `nav.up` | Move up | Navigation |  |
| `down` | `nav.down` | Move down | Navigation |  |
| `home` | `nav.top` | Move to top | Navigation |  |
| `end` | `nav.bottom` | Move to bottom | Navigation |  |
| `pageup` | `nav.page_up` | Page up | Navigation |  |
| `pagedown` | `nav.page_down` | Page down | Navigation |  |

### `[palette]` (keymap.default.toml:453)

| Chord(s) | Action id | Label | Category | Notes |
|---|---|---|---|---|
| `enter` | `nav.confirm` | Confirm | Navigation |  |
| `up` | `nav.up` | Move up | Navigation |  |
| `down` | `nav.down` | Move down | Navigation |  |
| `pageup` | `nav.page_up` | Page up | Navigation |  |
| `pagedown` | `nav.page_down` | Page down | Navigation |  |

### `[oracle]` (keymap.default.toml:460)

| Chord(s) | Action id | Label | Category | Notes |
|---|---|---|---|---|
| `f5` | `oast.poll_now` | Poll Oracle now | Oracle |  |
| `ctrl+shift+,` **K**, `alt+left` | `oast.view_prev` | Show interaction request | Oracle | fallback: `alt+left` |
| `ctrl+shift+.` **K**, `alt+right` | `oast.view_next` | Show interaction response | Oracle | fallback: `alt+right` |

### `[interactions]` (keymap.default.toml:469)

| Chord(s) | Action id | Label | Category | Notes |
|---|---|---|---|---|
| `space` | `leader.open` | Open Space menu | Navigation | provisional |
| `shift+p` | `oast.show_payloads` | Show Oracle payloads | Oracle |  |
| `p` | `oast.filter.payload` | Show interactions for this payload | Oracle |  |
| `x` | `oast.filter.clear` | Clear Oracle filters | Oracle |  |

### `[results]` (keymap.default.toml:477)

| Chord(s) | Action id | Label | Category | Notes |
|---|---|---|---|---|
| `space` | `leader.open` | Open Space menu | Navigation | provisional |
| `s` | `ritual.sort_next_column` | Sort results by next column | Ritual |  |
| `shift+s` | `ritual.toggle_sort_dir` | Reverse results sort | Ritual |  |
| `x` | `ritual.filter.clear` | Clear results filters | Ritual |  |
| `i` | `ritual.show_interactions` | Show the result's Oracle interactions | Ritual |  |

### `[payloads]` (keymap.default.toml:489)

| Chord(s) | Action id | Label | Category | Notes |
|---|---|---|---|---|
| `space` | `leader.open` | Open Space menu | Navigation | provisional |
| `enter` | `oast.filter.payload` | Show interactions for this payload | Oracle |  |
| `esc` | `oast.show_interactions` | Show Oracle interactions | Oracle |  |
| `n` | `oast.copy_payload_custom` | Copy new payload with custom data | Oracle |  |
| `c` | `oast.payload_note` | Edit payload note | Oracle |  |

### `[target]` (keymap.default.toml:499)

_No default bindings (table present, empty)._

| Chord(s) | Action id | Label | Category | Notes |
|---|---|---|---|---|

### `[sitemap]` (keymap.default.toml:505)

| Chord(s) | Action id | Label | Category | Notes |
|---|---|---|---|---|
| `space` | `leader.open` | Open Space menu | Navigation | provisional |
| `right`, `l` | `target.expand` | Expand site map item | Target |  |
| `left`, `h` | `target.collapse` | Collapse site map item | Target |  |
| `*` | `target.expand_all` | Expand everything below site map item | Target |  |
| `a` | `target.scope.include` | Add to scope | Target |  |
| `e` | `target.scope.exclude` | Exclude from scope | Target |  |
| `u` | `target.scope.undo` | Undo scope change | Target |  |
| `x` | `target.filter.clear` | Clear site map filters | Target |  |

### `[scope]` (keymap.default.toml:522)

| Chord(s) | Action id | Label | Category | Notes |
|---|---|---|---|---|
| `a` | `target.rule.add_include` | Add include rule | Target |  |
| `e` | `target.rule.add_exclude` | Add exclude rule | Target |  |
| `f2` | `target.rule.edit` | Edit scope rule | Target |  |
| `space` | `target.rule.toggle` | Enable or disable scope rule | Target |  |
| `delete` | `target.rule.remove` | Remove scope rule | Target |  |
| `u` | `target.scope.undo` | Undo scope change | Target |  |

### `[services]` (keymap.default.toml:533)

| Chord(s) | Action id | Label | Category | Notes |
|---|---|---|---|---|
| `space` | `leader.open` | Open Space menu | Navigation | provisional |
| `r` | `target.run_action` | Run action on service… | Target |  |
| `a` | `target.scope.include_host` | Add host to scope | Target |  |
| `e` | `target.scope.exclude_host` | Exclude host from scope | Target |  |
| `u` | `target.scope.undo` | Undo scope change | Target |  |
| `right`, `l` | `target.services.expand` | Expand host or service | Target |  |
| `left`, `h` | `target.services.collapse` | Collapse host or service | Target |  |
| `*` | `target.services.expand_all` | Expand every host | Target |  |
| `n` | `target.services.scan` | Scan with nmap… | Target |  |
| `i` | `target.services.import` | Import scan… | Target |  |
| `s` | `target.services.show_in_site_map` | Show service in site map | Target |  |
| `x` | `target.services.filter.clear` | Clear services filters | Target |  |
| `shift+s` | `target.services.stop_batch` | Stop action on matching services | Target |  |

### `[service_urls]` (keymap.default.toml:560)

| Chord(s) | Action id | Label | Category | Notes |
|---|---|---|---|---|
| `g` | `target.urls.group` | Group URLs by status and size | Target |  |
| `s` | `target.urls.sort` | Sort URLs: next order | Target |  |
| `n` | `target.urls.next_new` | Next new URL | Target |  |
| `p` | `target.urls.prev_new` | Previous new URL | Target |  |
| `space` | `target.urls.mark` | Mark URL for Replay selected | Target |  |
| `r` | `target.run_action` | Run action on service… | Target |  |

### `[credentials]` (keymap.default.toml:575)

| Chord(s) | Action id | Label | Category | Notes |
|---|---|---|---|---|
| `space` | `leader.open` | Open Space menu | Navigation | provisional |
| `a` | `target.creds.add` | Add credential… | Target |  |
| `f2` | `target.creds.edit` | Edit credential… | Target |  |
| `t` | `target.creds.test` | Test credential unlock | Target |  |
| `delete` | `target.creds.delete` | Delete credential… | Target |  |
| `r` | `target.creds.recheck` | Check the keychain again | Target |  |

### `[transmuter]` (keymap.default.toml:588)

| Chord(s) | Action id | Label | Category | Notes |
|---|---|---|---|---|
| `ctrl+shift+k` **K**, `alt+d` | `transmuter.decode_as` | Decode as | Transmuter | fallback: `alt+d` |
| `ctrl+shift+e` **K**, `alt+e` | `transmuter.encode_as` | Encode as | Transmuter | fallback: `alt+e` |
| `ctrl+shift+h` **K**, `alt+h` | `transmuter.hash` | Hash with | Transmuter | fallback: `alt+h` |
| `ctrl+shift+s` **K**, `alt+s` | `transmuter.smart_decode` | Smart decode | Transmuter | fallback: `alt+s` |
| `ctrl+shift+t` **K**, `alt+t` | `transmuter.view_cycle` | Switch text, hex and JWT view | Transmuter | fallback: `alt+t` |

Explicitly unbound here (`= []`): `transmuter.view_text`, `transmuter.view_hex`, `transmuter.view_jwt`, `transmuter.remove_step`, `transmuter.clear`

### `[comparer]` (keymap.default.toml:609)

| Chord(s) | Action id | Label | Category | Notes |
|---|---|---|---|---|
| `space` | `leader.open` | Open Space menu | Navigation | provisional |
| `ctrl+shift+w` **K**, `alt+w` | `comparer.words` | Compare words | Comparer | fallback: `alt+w` |
| `ctrl+shift+b` **K**, `alt+b` | `comparer.bytes` | Compare bytes | Comparer | fallback: `alt+b` |
| `ctrl+shift+.` **K**, `alt+right` | `comparer.next_diff` | Next difference | Comparer | fallback: `alt+right` |
| `ctrl+shift+,` **K**, `alt+left` | `comparer.prev_diff` | Previous difference | Comparer | fallback: `alt+left` |
| `ctrl+shift+t` **K**, `alt+t` | `comparer.view_cycle` | Switch text and hex view | Comparer | fallback: `alt+t` |

Explicitly unbound here (`= []`): `comparer.swap`, `comparer.remove`, `comparer.clear`

### `[logger]` (keymap.default.toml:627)

| Chord(s) | Action id | Label | Category | Notes |
|---|---|---|---|---|
| `p`, `alt+p` | `logger.pause_toggle` | Pause or resume logging | Logger |  |

Explicitly unbound here (`= []`): `logger.clear`, `logger.show_all`, `logger.filter.proxy`, `logger.filter.recast`, `logger.filter.ritual`, `logger.filter.scanner`, `logger.filter.extension`

### `[findings]` (keymap.default.toml:644)

| Chord(s) | Action id | Label | Category | Notes |
|---|---|---|---|---|
| `ctrl+n` | `findings.new` | New finding | Findings |  |
| `ctrl+s` | `findings.save` | Save finding text | Findings |  |
| `ctrl+shift+.` **K**, `alt+right` | `findings.view_next` | Show evidence response | Findings | fallback: `alt+right` |
| `ctrl+shift+,` **K**, `alt+left` | `findings.view_prev` | Show evidence request | Findings | fallback: `alt+left` |

Explicitly unbound here (`= []`): `findings.dismiss_hint`, `findings.export`, `findings.import`

### `[finding_list]` (keymap.default.toml:661)

| Chord(s) | Action id | Label | Category | Notes |
|---|---|---|---|---|
| `space` | `leader.open` | Open Space menu | Navigation | provisional |
| `n` | `findings.new` | New finding | Findings |  |
| `s` | `findings.set_status` | Set finding status… | Findings |  |
| `delete` | `findings.delete` | Delete finding… | Findings |  |
| `x` | `findings.filter.clear` | Clear finding filters | Findings |  |
| `shift+s` | `findings.toggle_sort_dir` | Reverse finding sort order | Findings |  |

### `[jobs]` (keymap.default.toml:672)

| Chord(s) | Action id | Label | Category | Notes |
|---|---|---|---|---|
| `space` | `leader.open` | Open Space menu | Navigation | provisional |
| `n` | `jobs.new` | Run a tool… | Tools |  |
| `delete` | `jobs.cancel` | Cancel job | Tools |  |
| `r` | `jobs.rerun` | Run job again… | Tools |  |
| `c` | `jobs.copy_command` | Copy job command | Tools |  |
| `s` | `jobs.show_in_services` | Show job's hosts in Services | Tools |  |
| `ctrl+shift+n` **K**, `alt+z` | `jobs.toggle_wrap` | Wrap job output | Tools | fallback: `alt+z` |

Explicitly unbound here (`= []`): `jobs.results`, `jobs.output`

### `[extensions]` (keymap.default.toml:691)

| Chord(s) | Action id | Label | Category | Notes |
|---|---|---|---|---|
| `space` | `leader.open` | Open Space menu | Navigation | provisional |
| `l` | `extensions.load` | Load plugins | Extensions |  |
| `e` | `extensions.enable` | Enable plugin | Extensions |  |
| `d` | `extensions.disable` | Disable plugin | Extensions |  |
| `r` | `extensions.reload` | Reload plugin | Extensions |  |
| `x` | `extensions.unload` | Unload plugin | Extensions |  |

### `[finding_detail]` (keymap.default.toml:704)

| Chord(s) | Action id | Label | Category | Notes |
|---|---|---|---|---|
| `space` | `leader.open` | Open Space menu | Navigation | provisional |
| `s` | `findings.set_status` | Set finding status… | Findings |  |
| `delete` | `findings.remove` | Remove selected item | Findings |  |
| `m` | `findings.merge_duplicate` | Merge evidence into duplicate… | Findings |  |
| `right` | `findings.step_next` | Next value of the detail row | Findings |  |
| `left` | `findings.step_prev` | Previous value of the detail row | Findings |  |

### `[settings]` (keymap.default.toml:718)

| Chord(s) | Action id | Label | Category | Notes |
|---|---|---|---|---|
| `ctrl+z` | `settings.undo` | Undo last settings change | Settings |  |
| `ctrl+e` | `settings.open_file` | Copy config.toml path | Settings |  |

Explicitly unbound here (`= []`): `settings.copy_key`

### `[settings_sections]` (keymap.default.toml:727)

| Chord(s) | Action id | Label | Category | Notes |
|---|---|---|---|---|
| `q` | `settings.section.problems` | Settings: Problems | Settings | provisional |
| `p` | `settings.section.proxy` | Settings: Proxy | Settings | provisional |
| `b` | `settings.section.browser` | Settings: Browser | Settings | provisional |
| `d` | `settings.section.display` | Settings: Display | Settings | provisional |
| `m` | `settings.section.mouse` | Settings: Mouse | Settings | provisional |
| `c` | `settings.section.clipboard` | Settings: Clipboard | Settings | provisional |
| `e` | `settings.section.editors` | Settings: Editors | Settings | provisional |
| `r` | `settings.section.render` | Settings: Render | Settings | provisional |
| `l` | `settings.section.oracle` | Settings: Oracle | Settings | provisional |
| `a` | `settings.section.apprentice` | Settings: Apprentice | Settings | provisional |
| `s` | `settings.section.scanner` | Settings: Scanner | Settings | provisional |
| `o` | `settings.section.jobs` | Settings: Jobs | Settings | provisional |
| `f` | `settings.section.findings` | Settings: Findings | Settings | provisional |
| `t` | `settings.section.target` | Settings: Target | Settings | provisional |
| `w` | `settings.section.wordlists` | Settings: Wordlists | Settings | provisional |
| `u` | `settings.section.startup` | Settings: Startup | Settings | provisional |
| `h` | `settings.section.tutorial` | Settings: Tutorial | Settings | provisional |
| `n` | `settings.section.logging` | Settings: Logging | Settings | provisional |
| `v` | `settings.section.tools` | Settings: Tools | Settings | provisional |
| `x` | `settings.section.actions` | Settings: Actions | Settings | provisional |
| `z` | `settings.section.project` | Settings: Project | Settings | provisional |
| `y` | `settings.section.keymap` | Settings: Keymap | Settings | provisional |
| `i` | `settings.section.files` | Settings: Files | Settings | provisional |

### `[settings_fields]` (keymap.default.toml:761)

| Chord(s) | Action id | Label | Category | Notes |
|---|---|---|---|---|
| `enter` | `settings.edit` | Edit setting | Settings |  |
| `space` | `settings.toggle` | Toggle or next value | Settings |  |
| `right`, `l` | `settings.next_value` | Next value | Settings |  |
| `left`, `h` | `settings.prev_value` | Previous value | Settings |  |
| `shift+right` | `settings.next_value_big` | Step ×10 up | Settings |  |
| `shift+left` | `settings.prev_value_big` | Step ×10 down | Settings |  |
| `delete` | `settings.reset` | Reset to default | Settings |  |
| `v` | `settings.reveal` | Show or hide secret | Settings |  |

### `[canary]` (keymap.default.toml:777)

| Chord(s) | Action id | Label | Category | Notes |
|---|---|---|---|---|
| `ctrl+shift+.` **K**, `alt+right` | `canary.view_next` | Show hit response | Canary | fallback: `alt+right` |
| `ctrl+shift+,` **K**, `alt+left` | `canary.view_prev` | Show hit request | Canary | fallback: `alt+left` |

### `[canary_list]` (keymap.default.toml:785)

| Chord(s) | Action id | Label | Category | Notes |
|---|---|---|---|---|
| `n` | `canary.new` | New canary | Canary |  |
| `y` | `canary.copy` | Copy canary token | Canary |  |
| `space` | `canary.toggle_active` | Toggle canary active | Canary |  |
| `f2` | `canary.rename` | Rename canary | Canary |  |
| `delete` | `canary.delete` | Delete canary | Canary |  |

### `[canary_forms]` (keymap.default.toml:794)

| Chord(s) | Action id | Label | Category | Notes |
|---|---|---|---|---|
| `1` | `canary.form.toggle.1` | Toggle form 1 | Canary |  |
| `2` | `canary.form.toggle.2` | Toggle form 2 | Canary |  |
| `3` | `canary.form.toggle.3` | Toggle form 3 | Canary |  |
| `4` | `canary.form.toggle.4` | Toggle form 4 | Canary |  |
| `5` | `canary.form.toggle.5` | Toggle form 5 | Canary |  |
| `6` | `canary.form.toggle.6` | Toggle form 6 | Canary |  |
| `7` | `canary.form.toggle.7` | Toggle form 7 | Canary |  |
| `8` | `canary.form.toggle.8` | Toggle form 8 | Canary |  |
| `9` | `canary.form.toggle.9` | Toggle form 9 | Canary |  |
| `0` | `canary.form.all` | Toggle all forms | Canary |  |
| `a` | `canary.form.add_chain` | Add a custom form chain | Canary |  |

### `[canary_hits]` (keymap.default.toml:809)

| Chord(s) | Action id | Label | Category | Notes |
|---|---|---|---|---|
| `space` | `leader.open` | Open Space menu | Navigation | provisional |
| `1` | `canary.form.toggle.1` | Toggle form 1 | Canary |  |
| `2` | `canary.form.toggle.2` | Toggle form 2 | Canary |  |
| `3` | `canary.form.toggle.3` | Toggle form 3 | Canary |  |
| `4` | `canary.form.toggle.4` | Toggle form 4 | Canary |  |
| `5` | `canary.form.toggle.5` | Toggle form 5 | Canary |  |
| `6` | `canary.form.toggle.6` | Toggle form 6 | Canary |  |
| `7` | `canary.form.toggle.7` | Toggle form 7 | Canary |  |
| `8` | `canary.form.toggle.8` | Toggle form 8 | Canary |  |
| `9` | `canary.form.toggle.9` | Toggle form 9 | Canary |  |
| `0` | `canary.form.all` | Toggle all forms | Canary |  |
| `t` | `canary.hits.source` | Cycle hit source filter | Canary |  |
| `enter` | `canary.hit.open` | Open hit in its surface | Canary |  |
| `x` | `canary.filter.clear` | Clear canary filters | Canary |  |

### `[scanner]` (keymap.default.toml:828)

| Chord(s) | Action id | Label | Category | Notes |
|---|---|---|---|---|
| `space` | `leader.open` | Open Space menu | Navigation | provisional |
| `enter` | `scanner.open` | Open scan detail | Scanner |  |
| `delete` | `scanner.cancel` | Cancel scan | Scanner |  |
| `x` | `scanner.clear_finished` | Clear finished scans | Scanner |  |
| `ctrl+shift+.` **K**, `alt+right` | `scanner.view_next` | Next detail view | Scanner | fallback: `alt+right` |
| `ctrl+shift+,` **K**, `alt+left` | `scanner.view_prev` | Previous detail view | Scanner | fallback: `alt+left` |
| `r` | `scanner.rerun` | Rerun scan | Scanner | provisional |
| `shift+r` | `scanner.rerun_edit` | Rerun scan with changes… | Scanner | provisional |
| `t` | `scanner.open_traffic` | Open scan's requests in Traffic | Scanner | provisional |

### `[insertion]` (keymap.default.toml:847)

| Chord(s) | Action id | Label | Category | Notes |
|---|---|---|---|---|
| `tab`, `right`, `l` | `insertion.next` | Next insertion point | Scanner |  |
| `backtab`, `left`, `h` | `insertion.prev` | Previous insertion point | Scanner |  |
| `down`, `j` | `insertion.line_next` | Point on the next line | Scanner |  |
| `up`, `k` | `insertion.line_prev` | Point on the previous line | Scanner |  |
| `enter`, `space` | `insertion.open` | Open checks for this point | Scanner |  |
| `s` | `insertion.quick_scan` | Scan this point (repeat last) | Scanner |  |
| `m` | `insertion.mark` | Mark insertion point | Scanner |  |
| `x` | `insertion.clear_marks` | Clear marked points | Scanner |  |

### `[apprentice]` (keymap.default.toml:866)

| Chord(s) | Action id | Label | Category | Notes |
|---|---|---|---|---|
| `down`, `j` | `nav.down` | Move down | Navigation |  |
| `up`, `k` | `nav.up` | Move up | Navigation |  |
| `pageup` | `nav.page_up` | Page up | Navigation |  |
| `pagedown` | `nav.page_down` | Page down | Navigation |  |
| `a` | `apprentice.note_accept` | Accept agent note | Apprentice |  |
| `d` | `apprentice.note_discard` | Discard agent note or dismiss handoff | Apprentice |  |
| `x` | `apprentice.note_delete` | Delete handoff | Apprentice |  |
| `z`, `alt+z` | `apprentice.zoom` | Open the Apprentice lens | Apprentice |  |
| `y` | `apprentice.send_approve` | Approve pending agent send | Apprentice |  |
| `n` | `apprentice.send_deny` | Deny pending agent send | Apprentice |  |
| `i` | `apprentice.recipe_import` | Import the Apprentice's recipe | Apprentice |  |
| `c` | `apprentice.recipe_copy` | Copy the recipe's share string | Apprentice |  |
| `o` | `apprentice.recipe_transmuter` | Open the recipe in Transmuter | Apprentice |  |
| `right`, `l` | `apprentice.button_next` | Next card button | Apprentice |  |
| `left`, `h` | `apprentice.button_prev` | Previous card button | Apprentice |  |
| `ctrl+shift+pagedown` | `apprentice.thread_next` | Next Apprentice thread | Apprentice |  |
| `ctrl+shift+pageup` | `apprentice.thread_prev` | Previous Apprentice thread | Apprentice |  |

### `[apprentice_prompt]` (keymap.default.toml:898)

| Chord(s) | Action id | Label | Category | Notes |
|---|---|---|---|---|
| `enter` | `apprentice.send` | Send the prompt to the Apprentice | Apprentice |  |
| `shift+enter` **K**, `alt+enter` | `apprentice.newline` | New line in the prompt | Apprentice | fallback: `alt+enter` |
| `up` | `apprentice.history_prev` | Previous prompt | Apprentice |  |
| `down` | `apprentice.history_next` | Next prompt | Apprentice |  |

### `[apprentice_inbox]` (keymap.default.toml:915)

| Chord(s) | Action id | Label | Category | Notes |
|---|---|---|---|---|
| `enter` | `apprentice.open` | Open the handoff | Apprentice |  |
| `v` | `apprentice.peek` | Peek the handoff | Apprentice |  |
| `ctrl+shift+.` **K**, `alt+right` | `apprentice.view_next` | Next Apprentice view | Apprentice | fallback: `alt+right` |
| `ctrl+shift+,` **K**, `alt+left` | `apprentice.view_prev` | Previous Apprentice view | Apprentice | fallback: `alt+left` |
| `space` | `leader.open` | Open Space menu | Navigation | provisional |

### `[go_menu]` (keymap.default.toml:934)

| Chord(s) | Action id | Label | Category | Notes |
|---|---|---|---|---|
| `up` | `nav.up` | Move up | Navigation |  |
| `down` | `nav.down` | Move down | Navigation |  |
| `home` | `nav.top` | Move to top | Navigation |  |
| `end` | `nav.bottom` | Move to bottom | Navigation |  |
| `right` | `quick_menu.column_next` | Menu: next column | Navigation |  |
| `left` | `quick_menu.column_prev` | Menu: previous column | Navigation |  |
| `t` | `lens.traffic` | Go to Traffic | Navigation |  |
| `h` | `lens.held` | Go to Held | Navigation |  |
| `m` | `lens.map` | Go to Map | Navigation |  |
| `f` | `findings.show` | Go to Findings | Navigation |  |
| `s` | `lens.signals` | Go to Signals | Navigation |  |
| `j` | `lens.jobs` | Go to Jobs | Navigation |  |
| `a` | `apprentice.show` | Go to Apprentice | Apprentice |  |
| `r` | `recast.go_new` | Go to Recast, new item | Navigation |  |
| `i` | `ritual.go_new` | Go to Ritual, new item | Navigation |  |
| `u` | `tab.select.7` | Go to Transmuter (tool 7) | Navigation |  |
| `c` | `tab.select.8` | Go to Comparer (tool 8) | Navigation |  |
| `e` | `settings.show` | Go to Settings | Navigation |  |
| `x` | `extensions.show` | Go to Extensions | Navigation |  |
| `k` | `tutorial.start` | Start the tutorial | App |  |
| `b` | `tutorial.practice` | Practice tasks | App | provisional |
| `w` | `example.open` | Open example project | App |  |
| `y` | `example.close` | Close example project | App |  |
| `1` | `bench.open.1` | Go to bench item 1 | Navigation |  |
| `2` | `bench.open.2` | Go to bench item 2 | Navigation |  |
| `3` | `bench.open.3` | Go to bench item 3 | Navigation |  |
| `4` | `bench.open.4` | Go to bench item 4 | Navigation |  |
| `5` | `bench.open.5` | Go to bench item 5 | Navigation |  |
| `6` | `bench.open.6` | Go to bench item 6 | Navigation |  |
| `7` | `bench.open.7` | Go to bench item 7 | Navigation |  |
| `8` | `bench.open.8` | Go to bench item 8 | Navigation |  |
| `9` | `bench.open.9` | Go to bench item 9 | Navigation |  |
| `d` | `tab.select.1` | Go to Dashboard (tool 1) | Navigation |  |
| `p` | `tab.select.2` | Go to Proxy (tool 2) | Navigation |  |
| `g` | `tab.select.9` | Go to Logger (tool 9) | Navigation |  |
| `t` | `tab.select.5` | Go to Target (tool 5) | Navigation |  |
| `s` | `scanner.show` | Go to Scanner | Navigation |  |
| `o` | `oast.show` | Go to Oracle | Navigation |  |
| `n` | `canary.show` | Go to Canary | Navigation |  |
| `l` | `jobs.show` | Go to Tools | Navigation |  |

### `[mode_menu]` (keymap.default.toml:987)

| Chord(s) | Action id | Label | Category | Notes |
|---|---|---|---|---|
| `up` | `nav.up` | Move up | Navigation |  |
| `down` | `nav.down` | Move down | Navigation |  |
| `home` | `nav.top` | Move to top | Navigation |  |
| `end` | `nav.bottom` | Move to bottom | Navigation |  |
| `i` | `insertion.toggle` | Reveal insertion points | Scanner |  |
| `m` | `mode.mark_rows` | Mode: mark rows | Navigation |  |
| `r` | `mode.resize` | Mode: resize panes | Navigation |  |
| `t` | `proxy.intercept_toggle` | Toggle intercept | Proxy |  |

### `[leader]` (keymap.default.toml:999)

| Chord(s) | Action id | Label | Category | Notes |
|---|---|---|---|---|
| `up` | `nav.up` | Move up | Navigation |  |
| `down` | `nav.down` | Move down | Navigation |  |
| `home` | `nav.top` | Move to top | Navigation |  |
| `end` | `nav.bottom` | Move to bottom | Navigation |  |
| `right` | `quick_menu.column_next` | Menu: next column | Navigation |  |
| `left` | `quick_menu.column_prev` | Menu: previous column | Navigation |  |
| `space` | `leader.open` | Open Space menu | Navigation |  |
| `t` | `lens.traffic` | Go to Traffic | Navigation |  |
| `h` | `lens.held` | Go to Held | Navigation |  |
| `m` | `lens.map` | Go to Map | Navigation |  |
| `f` | `findings.show` | Go to Findings | Navigation |  |
| `s` | `lens.signals` | Go to Signals | Navigation |  |
| `j` | `lens.jobs` | Go to Jobs | Navigation |  |
| `a` | `apprentice.show` | Go to Apprentice | Apprentice |  |
| `r` | `recast.send_to` | Send to Recast | Message |  |
| `i` | `ritual.send_to` | Send to Ritual (selection becomes a payload position) | Message |  |
| `c` | `insertion.toggle` | Reveal insertion points | Scanner |  |
| `z` | `scan.quick_cast` | Scan the selection with a check (Quick Cast) | Scanner | provisional |
| `d` | `comparer.send_to` | Send to Comparer | Message |  |
| `x` | `transmuter.send_to` | Send to Transmuter | Message |  |
| `v` | `pipe.to_shell` | Pipe to shell command… | Message | provisional |
| `y` | `act.copy_as` | Copy as… | Navigation |  |
| `k` | `findings.create_from` | Create finding from this | Message |  |
| `n` | `target.scope.include` | Add to scope | Target | provisional |
| `u` | `target.scope.exclude` | Exclude from scope | Target | provisional |
| `o` | `target.run_action` | Run action on service… | Target | provisional |
| `w` | `map.show_in_traffic` | Show these requests in Traffic | Target | provisional |
| `/` | `nav.search` | Search or filter | Navigation |  |
| `;` | `find.search_bodies` | Search bodies | Navigation |  |
| `.` | `graph.pivot_open` | Pivot (next actions) | Navigation |  |
| `g` | `find.go_to_id` | Go to request id… | Navigation |  |
| `p` | `app.palette` | Open command palette | App |  |
| `b` | `shell.bench` | Show the bench | Navigation |  |
| `l` | `tab.select.1` | Go to Dashboard (tool 1) | Navigation |  |
| `e` | `extensions.show` | Go to Extensions | Navigation |  |
| `,` | `settings.show` | Go to Settings | Navigation |  |
| `?` | `app.help` | Show keyboard shortcuts | App |  |
| `q` | `app.quit` | Quit hexe | App |  |
| `o` | `tab.select.2` | Go to Proxy (tool 2) | Navigation |  |
| `u` | `tab.select.9` | Go to Logger (tool 9) | Navigation |  |
| `t` | `tab.select.5` | Go to Target (tool 5) | Navigation |  |
| `s` | `scanner.show` | Go to Scanner | Navigation |  |
| `a` | `oast.show` | Go to Oracle | Navigation |  |
| `n` | `canary.show` | Go to Canary | Navigation |  |
| `j` | `jobs.show` | Go to Tools | Navigation |  |

### `[mark_rows]` (keymap.default.toml:1058)

| Chord(s) | Action id | Label | Category | Notes |
|---|---|---|---|---|
| `space` | `mark.toggle` | Mark or unmark row | Navigation |  |
| `a` | `mark.all` | Mark every row shown | Navigation |  |
| `c` | `mark.clear` | Clear marks | Navigation |  |
| `enter`, `.` | `mark.act` | Act on marked rows | Navigation |  |

### `[resize]` (keymap.default.toml:1068)

| Chord(s) | Action id | Label | Category | Notes |
|---|---|---|---|---|
| `left`, `h` | `resize.left` | Resize: move split left | Navigation |  |
| `right`, `l` | `resize.right` | Resize: move split right | Navigation |  |
| `up`, `k` | `resize.up` | Resize: move split up | Navigation |  |
| `down`, `j` | `resize.down` | Resize: move split down | Navigation |  |
| `shift+left` | `resize.left_far` | Resize: move split far left | Navigation |  |
| `shift+right` | `resize.right_far` | Resize: move split far right | Navigation |  |
| `shift+up` | `resize.up_far` | Resize: move split far up | Navigation |  |
| `shift+down` | `resize.down_far` | Resize: move split far down | Navigation |  |
| `tab` | `resize.next` | Resize: next split | Navigation |  |
| `backtab` | `resize.prev` | Resize: previous split | Navigation |  |
| `o` | `resize.turn` | Resize: turn the split | Navigation |  |
| `0` | `resize.reset` | Resize: reset the split | Navigation |  |

### `[recast_group]` (keymap.default.toml:1087)

| Chord(s) | Action id | Label | Category | Notes |
|---|---|---|---|---|
| `shift+up` | `recast.group_member_up` | Move item up in group | Recast |  |
| `shift+down` | `recast.group_member_down` | Move item down in group | Recast |  |
| `delete` | `recast.group_member_remove` | Remove item (group dialog) | Recast |  |

### `[cast_settings]` (keymap.default.toml:1095)

| Chord(s) | Action id | Label | Category | Notes |
|---|---|---|---|---|
| `space` | `leader.open` | Open Space menu | Navigation | provisional |
| `down`, `j` | `cast_settings.row_next` | Cast Settings: next row | Recast |  |
| `up`, `k` | `cast_settings.row_prev` | Cast Settings: previous row | Recast |  |
| `enter` | `cast_settings.activate` | Cast Settings: run row | Recast |  |
| `right`, `l` | `cast_settings.view_next` | Cast Settings: next view | Recast |  |
| `left`, `h` | `cast_settings.view_prev` | Cast Settings: previous view | Recast |  |
| `1` | `cast_settings.view_selection` | Cast Settings: selection view | Recast |  |
| `2` | `cast_settings.view_request` | Cast Settings: request view | Recast |  |
| `3` | `cast_settings.view_response` | Cast Settings: response view | Recast |  |
| `4` | `cast_settings.view_options` | Cast Settings: options view | Recast |  |
| `e` | `cast_settings.edit_decoded` | Edit decoded value | Recast |  |
| `t` | `cast_settings.transmute` | Transmute selection | Recast |  |
| `y` | `cast_settings.copy_decoded` | Copy decoded value | Recast |  |
| `esc` | `cast_settings.back` | Cast Settings: back to the message | Recast |  |
| `ctrl+enter` **K**, `alt+enter` | `cast_settings.apply` | Apply the edit | Recast | fallback: `alt+enter` |

Explicitly unbound here (`= []`): `cast_settings.http_version`, `cast_settings.follow_redirects`

### `[rail]` (keymap.default.toml:1121)

| Chord(s) | Action id | Label | Category | Notes |
|---|---|---|---|---|
| `space` | `leader.open` | Open Space menu | Navigation | provisional |

### `[tutorial]` (keymap.default.toml:1126)

| Chord(s) | Action id | Label | Category | Notes |
|---|---|---|---|---|
| `enter` | `tutorial.next` | Tutorial: next | App | provisional |
| `up` | `nav.up` | Move up | Navigation |  |
| `down` | `nav.down` | Move down | Navigation |  |

### `[tip]` (keymap.default.toml:1140)

_No default bindings (table present, empty)._

| Chord(s) | Action id | Label | Category | Notes |
|---|---|---|---|---|

Explicitly unbound here (`= []`): `tip.ok`, `tip.dismiss_forever`

### `[map_tree]` (keymap.default.toml:1149)

| Chord(s) | Action id | Label | Category | Notes |
|---|---|---|---|---|
| `space` | `leader.open` | Open Space menu | Navigation | provisional |
| `v` | `map.peek` | Peek the Map card | Target | provisional |
| `t` | `map.show_in_traffic` | Show these requests in Traffic | Target | provisional |

### `[map_card]` (keymap.default.toml:1162)

| Chord(s) | Action id | Label | Category | Notes |
|---|---|---|---|---|
| `space` | `leader.open` | Open Space menu | Navigation | provisional |
| `v` | `map.peek` | Peek the Map card | Target | provisional |
| `t` | `map.show_in_traffic` | Show these requests in Traffic | Target | provisional |
| `r` | `target.run_action` | Run action on service… | Target | provisional |

---

## 3. Cross-context key matrix

One row per key; the cell lists every context whose **own table** binds
that exact chord (inheritance not expanded: a key bound in `[list]` also
works in every list pane, a key bound in `[global]` everywhere it is not
shadowed or stopped by text entry). Two ids joined by `/` in one context
are both declared on that chord in that table (in `[go_menu]` and
`[leader]` this is deliberate: one row is lens-shell only, the other
classic-shell only, `quick_menu::share_a_menu`, `src/shell/quick_menu.rs:727`).
The full grid is `keymap-matrix.csv`.

| Key | Bound in (context = action id) |
|---|---|
| `q` | settings_sections = `settings.section.problems`; leader = `app.quit` |
| `esc` | global = `nav.cancel`; payloads = `oast.show_interactions`; cast_settings = `cast_settings.back` |
| `enter` | global = `nav.confirm`; palette = `nav.confirm`; payloads = `oast.filter.payload`; settings_fields = `settings.edit`; canary_hits = `canary.hit.open`; scanner = `scanner.open`; insertion = `insertion.open`; apprentice_prompt = `apprentice.send`; apprentice_inbox = `apprentice.open`; mark_rows = `mark.act`; cast_settings = `cast_settings.activate`; tutorial = `tutorial.next` |
| `tab` | global = `focus.next`; insertion = `insertion.next`; resize = `resize.next` |
| `backtab` | global = `focus.prev`; insertion = `insertion.prev`; resize = `resize.prev` |
| `space` | history = `leader.open`; websockets = `leader.open`; interactions = `leader.open`; results = `leader.open`; payloads = `leader.open`; sitemap = `leader.open`; scope = `target.rule.toggle`; services = `leader.open`; service_urls = `target.urls.mark`; credentials = `leader.open`; comparer = `leader.open`; finding_list = `leader.open`; jobs = `leader.open`; extensions = `leader.open`; finding_detail = `leader.open`; settings_fields = `settings.toggle`; canary_list = `canary.toggle_active`; canary_hits = `leader.open`; scanner = `leader.open`; insertion = `insertion.open`; apprentice_inbox = `leader.open`; leader = `leader.open`; mark_rows = `mark.toggle`; cast_settings = `leader.open`; rail = `leader.open`; map_tree = `leader.open`; map_card = `leader.open` |
| `/` | list = `nav.search`; leader = `nav.search` |
| `?` | global = `app.help`; leader = `app.help` |
| `:` | — (unbound in every context) |
| `up` | list = `nav.up`; menu = `nav.up`; palette = `nav.up`; insertion = `insertion.line_prev`; apprentice = `nav.up`; apprentice_prompt = `apprentice.history_prev`; go_menu = `nav.up`; mode_menu = `nav.up`; leader = `nav.up`; resize = `resize.up`; cast_settings = `cast_settings.row_prev`; tutorial = `nav.up` |
| `down` | list = `nav.down`; menu = `nav.down`; palette = `nav.down`; insertion = `insertion.line_next`; apprentice = `nav.down`; apprentice_prompt = `apprentice.history_next`; go_menu = `nav.down`; mode_menu = `nav.down`; leader = `nav.down`; resize = `resize.down`; cast_settings = `cast_settings.row_next`; tutorial = `nav.down` |
| `left` | sitemap = `target.collapse`; services = `target.services.collapse`; finding_detail = `findings.step_prev`; settings_fields = `settings.prev_value`; insertion = `insertion.prev`; apprentice = `apprentice.button_prev`; go_menu = `quick_menu.column_prev`; leader = `quick_menu.column_prev`; resize = `resize.left`; cast_settings = `cast_settings.view_prev` |
| `right` | sitemap = `target.expand`; services = `target.services.expand`; finding_detail = `findings.step_next`; settings_fields = `settings.next_value`; insertion = `insertion.next`; apprentice = `apprentice.button_next`; go_menu = `quick_menu.column_next`; leader = `quick_menu.column_next`; resize = `resize.right`; cast_settings = `cast_settings.view_next` |
| `h` | history = `history.highlight_next`; sitemap = `target.collapse`; services = `target.services.collapse`; settings_sections = `settings.section.tutorial`; settings_fields = `settings.prev_value`; insertion = `insertion.prev`; apprentice = `apprentice.button_prev`; go_menu = `lens.held`; leader = `lens.held`; resize = `resize.left`; cast_settings = `cast_settings.view_prev` |
| `j` | list = `nav.down`; insertion = `insertion.line_next`; apprentice = `nav.down`; go_menu = `lens.jobs`; leader = `lens.jobs` / `jobs.show`; resize = `resize.down`; cast_settings = `cast_settings.row_next` |
| `k` | list = `nav.up`; insertion = `insertion.line_prev`; apprentice = `nav.up`; go_menu = `tutorial.start`; leader = `findings.create_from`; resize = `resize.up`; cast_settings = `cast_settings.row_prev` |
| `l` | sitemap = `target.expand`; services = `target.services.expand`; extensions = `extensions.load`; settings_sections = `settings.section.oracle`; settings_fields = `settings.next_value`; insertion = `insertion.next`; apprentice = `apprentice.button_next`; go_menu = `jobs.show`; leader = `tab.select.1`; resize = `resize.right`; cast_settings = `cast_settings.view_next` |
| `g` | list = `nav.top`; service_urls = `target.urls.group`; go_menu = `tab.select.9`; leader = `find.go_to_id` |
| `shift+g` | list = `nav.bottom` |
| `n` | payloads = `oast.copy_payload_custom`; services = `target.services.scan`; service_urls = `target.urls.next_new`; finding_list = `findings.new`; jobs = `jobs.new`; settings_sections = `settings.section.logging`; canary_list = `canary.new`; apprentice = `apprentice.send_deny`; go_menu = `canary.show`; leader = `target.scope.include` / `canary.show` |
| `shift+n` | — (unbound in every context) |
| `d` | extensions = `extensions.disable`; settings_sections = `settings.section.display`; apprentice = `apprentice.note_discard`; go_menu = `tab.select.1`; leader = `comparer.send_to` |
| `x` | history = `history.filter.clear`; websockets = `websockets.clear`; interactions = `oast.filter.clear`; results = `ritual.filter.clear`; sitemap = `target.filter.clear`; services = `target.services.filter.clear`; finding_list = `findings.filter.clear`; extensions = `extensions.unload`; settings_sections = `settings.section.actions`; canary_hits = `canary.filter.clear`; scanner = `scanner.clear_finished`; insertion = `insertion.clear_marks`; apprentice = `apprentice.note_delete`; go_menu = `extensions.show`; leader = `transmuter.send_to` |
| `y` | settings_sections = `settings.section.keymap`; canary_list = `canary.copy`; apprentice = `apprentice.send_approve`; go_menu = `example.close`; leader = `act.copy_as`; cast_settings = `cast_settings.copy_decoded` |
| `c` | history = `history.comment`; payloads = `oast.payload_note`; jobs = `jobs.copy_command`; settings_sections = `settings.section.clipboard`; apprentice = `apprentice.recipe_copy`; go_menu = `tab.select.8`; leader = `insertion.toggle`; mark_rows = `mark.clear` |
| `e` | websockets = `websockets.edited`; sitemap = `target.scope.exclude`; scope = `target.rule.add_exclude`; services = `target.scope.exclude_host`; extensions = `extensions.enable`; settings_sections = `settings.section.editors`; go_menu = `settings.show`; leader = `extensions.show`; cast_settings = `cast_settings.edit_decoded` |
| `r` | services = `target.run_action`; service_urls = `target.run_action`; credentials = `target.creds.recheck`; jobs = `jobs.rerun`; extensions = `extensions.reload`; settings_sections = `settings.section.render`; scanner = `scanner.rerun`; go_menu = `recast.go_new`; mode_menu = `mode.resize`; leader = `recast.send_to`; map_card = `target.run_action` |
| `s` | history = `history.sort_next_column`; results = `ritual.sort_next_column`; services = `target.services.show_in_site_map`; service_urls = `target.urls.sort`; finding_list = `findings.set_status`; jobs = `jobs.show_in_services`; finding_detail = `findings.set_status`; settings_sections = `settings.section.scanner`; insertion = `insertion.quick_scan`; go_menu = `lens.signals` / `scanner.show`; leader = `lens.signals` / `scanner.show` |
| `a` | sitemap = `target.scope.include`; scope = `target.rule.add_include`; services = `target.scope.include_host`; credentials = `target.creds.add`; settings_sections = `settings.section.apprentice`; canary_forms = `canary.form.add_chain`; apprentice = `apprentice.note_accept`; go_menu = `apprentice.show`; leader = `apprentice.show` / `oast.show`; mark_rows = `mark.all` |
| `v` | history = `traffic.peek`; websockets = `traffic.peek`; settings_sections = `settings.section.tools`; settings_fields = `settings.reveal`; apprentice_inbox = `apprentice.peek`; leader = `pipe.to_shell`; map_tree = `map.peek`; map_card = `map.peek` |
| `p` | interactions = `oast.filter.payload`; service_urls = `target.urls.prev_new`; logger = `logger.pause_toggle`; settings_sections = `settings.section.proxy`; go_menu = `tab.select.2`; leader = `app.palette` |
| `f` | settings_sections = `settings.section.findings`; go_menu = `findings.show`; leader = `findings.show` |
| `.` | list = `graph.pivot_open`; leader = `graph.pivot_open`; mark_rows = `mark.act` |
| `ctrl+c` | global = `editor.copy` |
| `ctrl+q` | global = `app.quit` |
| `ctrl+f` | global = `proxy.forward` |
| `ctrl+d` | global = `proxy.drop` |
| `ctrl+r` | global = `recast.send_to` |
| `ctrl+i` | global = `ritual.send_to` |
| `ctrl+t` | global = `proxy.intercept_toggle` |
| `ctrl+space` | recast = `recast.cast` |
| `f1` | global = `app.help` |
| `f2` | recast = `recast.tab_rename`; ritual = `ritual.tab_rename`; scope = `target.rule.edit`; credentials = `target.creds.edit`; canary_list = `canary.rename` |
| `f3` | — (unbound in every context) |
| `f4` | ritual = `ritual.start` |
| `f5` | recast = `recast.cast`; oracle = `oast.poll_now` |
| `f6` | global = `render.cycle` |
| `f7` | — (unbound in every context) |
| `f8` | global = `shell.mode_menu` |
| `f9` | global = `insertion.toggle` |
| `f10` | — (unbound in every context) |
| `f11` | — (unbound in every context) |
| `f12` | — (unbound in every context) |
| `*` | sitemap = `target.expand_all`; services = `target.services.expand_all` |
| `,` | leader = `settings.show` |
| `0` | canary_forms = `canary.form.all`; canary_hits = `canary.form.all`; resize = `resize.reset` |
| `1` | canary_forms = `canary.form.toggle.1`; canary_hits = `canary.form.toggle.1`; go_menu = `bench.open.1`; cast_settings = `cast_settings.view_selection` |
| `;` | leader = `find.search_bodies` |
| `alt+;` | global = `leader.open` |
| `b` | websockets = `websockets.hex`; settings_sections = `settings.section.browser`; go_menu = `tutorial.practice`; leader = `shell.bench` |
| `ctrl+a` | editor = `editor.select_all` |
| `ctrl+e` | global = `editor.external`; settings = `settings.open_file` |
| `ctrl+f11` | global = `layout.pane_shrink` |
| `ctrl+f5` | recast = `recast.group_dialog` |
| `ctrl+g` | global = `shell.go_menu` |
| `ctrl+l` | recast = `recast.edit_target`; ritual = `ritual.edit_target` |
| `ctrl+n` | recast = `recast.tab_new`; ritual = `ritual.tab_new`; findings = `findings.new` |
| `ctrl+p` | global = `app.palette` |
| `ctrl+s` | findings = `findings.save` |
| `ctrl+shift+f11` | global = `layout.split_toggle` |
| `ctrl+shift+f5` | recast = `recast.group_collapse` |
| `ctrl+v` | editor = `editor.paste`; text_input = `editor.paste` |
| `ctrl+w` | recast = `recast.tab_close`; ritual = `ritual.tab_close` |
| `ctrl+x` | editor = `editor.cut` |
| `ctrl+y` | editor = `editor.redo` |
| `ctrl+z` | editor = `editor.undo`; settings = `settings.undo` |
| `delete` | history = `history.delete`; scope = `target.rule.remove`; credentials = `target.creds.delete`; finding_list = `findings.delete`; jobs = `jobs.cancel`; finding_detail = `findings.remove`; settings_fields = `settings.reset`; canary_list = `canary.delete`; scanner = `scanner.cancel`; recast_group = `recast.group_member_remove` |
| `end` | list = `nav.bottom`; menu = `nav.bottom`; go_menu = `nav.bottom`; mode_menu = `nav.bottom`; leader = `nav.bottom` |
| `home` | list = `nav.top`; menu = `nav.top`; go_menu = `nav.top`; mode_menu = `nav.top`; leader = `nav.top` |
| `i` | results = `ritual.show_interactions`; services = `target.services.import`; settings_sections = `settings.section.files`; apprentice = `apprentice.recipe_import`; go_menu = `ritual.go_new`; mode_menu = `insertion.toggle`; leader = `ritual.send_to` |
| `m` | websockets = `websockets.kind`; finding_detail = `findings.merge_duplicate`; settings_sections = `settings.section.mouse`; insertion = `insertion.mark`; go_menu = `lens.map`; mode_menu = `mode.mark_rows`; leader = `lens.map` |
| `o` | settings_sections = `settings.section.jobs`; apprentice = `apprentice.recipe_transmuter`; go_menu = `oast.show`; leader = `target.run_action` / `tab.select.2`; resize = `resize.turn` |
| `pagedown` | list = `nav.page_down`; menu = `nav.page_down`; palette = `nav.page_down`; apprentice = `nav.page_down` |
| `pageup` | list = `nav.page_up`; menu = `nav.page_up`; palette = `nav.page_up`; apprentice = `nav.page_up` |
| `shift+f10` | global = `nav.context_menu` |
| `shift+f11` | global = `layout.pane_grow` |
| `shift+f5` | recast = `recast.cast_group` |
| `shift+f7` | global = `cast_settings.toggle` |
| `shift+f9` | global = `apprentice.halt` |
| `shift+h` | history = `history.highlight_prev` |
| `shift+p` | interactions = `oast.show_payloads` |
| `shift+r` | scanner = `scanner.rerun_edit` |
| `shift+s` | history = `history.toggle_sort_dir`; results = `ritual.toggle_sort_dir`; services = `target.services.stop_batch`; finding_list = `findings.toggle_sort_dir` |
| `t` | websockets = `websockets.direction`; credentials = `target.creds.test`; settings_sections = `settings.section.target`; canary_hits = `canary.hits.source`; scanner = `scanner.open_traffic`; go_menu = `lens.traffic` / `tab.select.5`; mode_menu = `proxy.intercept_toggle`; leader = `lens.traffic` / `tab.select.5`; cast_settings = `cast_settings.transmute`; map_tree = `map.show_in_traffic`; map_card = `map.show_in_traffic` |
| `u` | sitemap = `target.scope.undo`; scope = `target.scope.undo`; services = `target.scope.undo`; settings_sections = `settings.section.startup`; go_menu = `tab.select.7`; leader = `target.scope.exclude` / `tab.select.9` |
| `w` | settings_sections = `settings.section.wordlists`; go_menu = `example.open`; leader = `map.show_in_traffic` |
| `z` | settings_sections = `settings.section.project`; apprentice = `apprentice.zoom`; leader = `scan.quick_cast` |

Keys in the requested list that no table binds: `q` is bound only inside
the Space menu and Settings sections (there is deliberately no bare `q`
quit, `keymap.default.toml:43`); `:` is unbound everywhere; `shift+n`,
`d` outside menus/Apprentice/Extensions, `f`, `f3`, `f7`, `f10`, `f11`
(plain), `f12` have no default (plain `f3` is reserved for editor find,
`f7`–`f12` kept free for the user, `keymap.default.toml:73-82`).

### 3.1 Same key, different meaning

Every row of the matrix where the same chord runs more than one action
across contexts (hard-coded keys of section 7 not included):

| Key | Meanings |
|---|---|
| `q` | `settings.section.problems` (settings_sections) · `app.quit` (leader) |
| `esc` | `nav.cancel` (global) · `oast.show_interactions` (payloads) · `cast_settings.back` (cast_settings) |
| `enter` | `nav.confirm` (global, palette) · `oast.filter.payload` (payloads) · `settings.edit` (settings_fields) · `canary.hit.open` (canary_hits) · `scanner.open` (scanner) · `insertion.open` (insertion) · `apprentice.send` (apprentice_prompt) · `apprentice.open` (apprentice_inbox) · `mark.act` (mark_rows) · `cast_settings.activate` (cast_settings) · `tutorial.next` (tutorial) |
| `tab` | `focus.next` (global) · `insertion.next` (insertion) · `resize.next` (resize) |
| `backtab` | `focus.prev` (global) · `insertion.prev` (insertion) · `resize.prev` (resize) |
| `space` | `leader.open` (history, websockets, interactions, results, payloads, sitemap, services, credentials, comparer, finding_list, jobs, extensions, finding_detail, canary_hits, scanner, apprentice_inbox, leader, cast_settings, rail, map_tree, map_card) · `target.rule.toggle` (scope) · `target.urls.mark` (service_urls) · `settings.toggle` (settings_fields) · `canary.toggle_active` (canary_list) · `insertion.open` (insertion) · `mark.toggle` (mark_rows) |
| `up` | `nav.up` (list, menu, palette, apprentice, go_menu, mode_menu, leader, tutorial) · `insertion.line_prev` (insertion) · `apprentice.history_prev` (apprentice_prompt) · `resize.up` (resize) · `cast_settings.row_prev` (cast_settings) |
| `down` | `nav.down` (list, menu, palette, apprentice, go_menu, mode_menu, leader, tutorial) · `insertion.line_next` (insertion) · `apprentice.history_next` (apprentice_prompt) · `resize.down` (resize) · `cast_settings.row_next` (cast_settings) |
| `left` | `target.collapse` (sitemap) · `target.services.collapse` (services) · `findings.step_prev` (finding_detail) · `settings.prev_value` (settings_fields) · `insertion.prev` (insertion) · `apprentice.button_prev` (apprentice) · `quick_menu.column_prev` (go_menu, leader) · `resize.left` (resize) · `cast_settings.view_prev` (cast_settings) |
| `right` | `target.expand` (sitemap) · `target.services.expand` (services) · `findings.step_next` (finding_detail) · `settings.next_value` (settings_fields) · `insertion.next` (insertion) · `apprentice.button_next` (apprentice) · `quick_menu.column_next` (go_menu, leader) · `resize.right` (resize) · `cast_settings.view_next` (cast_settings) |
| `h` | `history.highlight_next` (history) · `target.collapse` (sitemap) · `target.services.collapse` (services) · `settings.section.tutorial` (settings_sections) · `settings.prev_value` (settings_fields) · `insertion.prev` (insertion) · `apprentice.button_prev` (apprentice) · `lens.held` (go_menu, leader) · `resize.left` (resize) · `cast_settings.view_prev` (cast_settings) |
| `j` | `nav.down` (list, apprentice) · `insertion.line_next` (insertion) · `lens.jobs` (go_menu, leader) · `jobs.show` (leader) · `resize.down` (resize) · `cast_settings.row_next` (cast_settings) |
| `k` | `nav.up` (list, apprentice) · `insertion.line_prev` (insertion) · `tutorial.start` (go_menu) · `findings.create_from` (leader) · `resize.up` (resize) · `cast_settings.row_prev` (cast_settings) |
| `l` | `target.expand` (sitemap) · `target.services.expand` (services) · `extensions.load` (extensions) · `settings.section.oracle` (settings_sections) · `settings.next_value` (settings_fields) · `insertion.next` (insertion) · `apprentice.button_next` (apprentice) · `jobs.show` (go_menu) · `tab.select.1` (leader) · `resize.right` (resize) · `cast_settings.view_next` (cast_settings) |
| `g` | `nav.top` (list) · `target.urls.group` (service_urls) · `tab.select.9` (go_menu) · `find.go_to_id` (leader) |
| `n` | `oast.copy_payload_custom` (payloads) · `target.services.scan` (services) · `target.urls.next_new` (service_urls) · `findings.new` (finding_list) · `jobs.new` (jobs) · `settings.section.logging` (settings_sections) · `canary.new` (canary_list) · `apprentice.send_deny` (apprentice) · `canary.show` (go_menu, leader) · `target.scope.include` (leader) |
| `d` | `extensions.disable` (extensions) · `settings.section.display` (settings_sections) · `apprentice.note_discard` (apprentice) · `tab.select.1` (go_menu) · `comparer.send_to` (leader) |
| `x` | `history.filter.clear` (history) · `websockets.clear` (websockets) · `oast.filter.clear` (interactions) · `ritual.filter.clear` (results) · `target.filter.clear` (sitemap) · `target.services.filter.clear` (services) · `findings.filter.clear` (finding_list) · `extensions.unload` (extensions) · `settings.section.actions` (settings_sections) · `canary.filter.clear` (canary_hits) · `scanner.clear_finished` (scanner) · `insertion.clear_marks` (insertion) · `apprentice.note_delete` (apprentice) · `extensions.show` (go_menu) · `transmuter.send_to` (leader) |
| `y` | `settings.section.keymap` (settings_sections) · `canary.copy` (canary_list) · `apprentice.send_approve` (apprentice) · `example.close` (go_menu) · `act.copy_as` (leader) · `cast_settings.copy_decoded` (cast_settings) |
| `c` | `history.comment` (history) · `oast.payload_note` (payloads) · `jobs.copy_command` (jobs) · `settings.section.clipboard` (settings_sections) · `apprentice.recipe_copy` (apprentice) · `tab.select.8` (go_menu) · `insertion.toggle` (leader) · `mark.clear` (mark_rows) |
| `e` | `websockets.edited` (websockets) · `target.scope.exclude` (sitemap) · `target.rule.add_exclude` (scope) · `target.scope.exclude_host` (services) · `extensions.enable` (extensions) · `settings.section.editors` (settings_sections) · `settings.show` (go_menu) · `extensions.show` (leader) · `cast_settings.edit_decoded` (cast_settings) |
| `r` | `target.run_action` (services, service_urls, map_card) · `target.creds.recheck` (credentials) · `jobs.rerun` (jobs) · `extensions.reload` (extensions) · `settings.section.render` (settings_sections) · `scanner.rerun` (scanner) · `recast.go_new` (go_menu) · `mode.resize` (mode_menu) · `recast.send_to` (leader) |
| `s` | `history.sort_next_column` (history) · `ritual.sort_next_column` (results) · `target.services.show_in_site_map` (services) · `target.urls.sort` (service_urls) · `findings.set_status` (finding_list, finding_detail) · `jobs.show_in_services` (jobs) · `settings.section.scanner` (settings_sections) · `insertion.quick_scan` (insertion) · `lens.signals` (go_menu, leader) · `scanner.show` (go_menu, leader) |
| `a` | `target.scope.include` (sitemap) · `target.rule.add_include` (scope) · `target.scope.include_host` (services) · `target.creds.add` (credentials) · `settings.section.apprentice` (settings_sections) · `canary.form.add_chain` (canary_forms) · `apprentice.note_accept` (apprentice) · `apprentice.show` (go_menu, leader) · `oast.show` (leader) · `mark.all` (mark_rows) |
| `v` | `traffic.peek` (history, websockets) · `settings.section.tools` (settings_sections) · `settings.reveal` (settings_fields) · `apprentice.peek` (apprentice_inbox) · `pipe.to_shell` (leader) · `map.peek` (map_tree, map_card) |
| `p` | `oast.filter.payload` (interactions) · `target.urls.prev_new` (service_urls) · `logger.pause_toggle` (logger) · `settings.section.proxy` (settings_sections) · `tab.select.2` (go_menu) · `app.palette` (leader) |
| `f` | `settings.section.findings` (settings_sections) · `findings.show` (go_menu, leader) |
| `.` | `graph.pivot_open` (list, leader) · `mark.act` (mark_rows) |
| `f2` | `recast.tab_rename` (recast) · `ritual.tab_rename` (ritual) · `target.rule.edit` (scope) · `target.creds.edit` (credentials) · `canary.rename` (canary_list) |
| `f5` | `recast.cast` (recast) · `oast.poll_now` (oracle) |
| `*` | `target.expand_all` (sitemap) · `target.services.expand_all` (services) |
| `0` | `canary.form.all` (canary_forms, canary_hits) · `resize.reset` (resize) |
| `1` | `canary.form.toggle.1` (canary_forms, canary_hits) · `bench.open.1` (go_menu) · `cast_settings.view_selection` (cast_settings) |
| `b` | `websockets.hex` (websockets) · `settings.section.browser` (settings_sections) · `tutorial.practice` (go_menu) · `shell.bench` (leader) |
| `ctrl+e` | `editor.external` (global) · `settings.open_file` (settings) |
| `ctrl+l` | `recast.edit_target` (recast) · `ritual.edit_target` (ritual) |
| `ctrl+n` | `recast.tab_new` (recast) · `ritual.tab_new` (ritual) · `findings.new` (findings) |
| `ctrl+w` | `recast.tab_close` (recast) · `ritual.tab_close` (ritual) |
| `ctrl+z` | `editor.undo` (editor) · `settings.undo` (settings) |
| `delete` | `history.delete` (history) · `target.rule.remove` (scope) · `target.creds.delete` (credentials) · `findings.delete` (finding_list) · `jobs.cancel` (jobs) · `findings.remove` (finding_detail) · `settings.reset` (settings_fields) · `canary.delete` (canary_list) · `scanner.cancel` (scanner) · `recast.group_member_remove` (recast_group) |
| `i` | `ritual.show_interactions` (results) · `target.services.import` (services) · `settings.section.files` (settings_sections) · `apprentice.recipe_import` (apprentice) · `ritual.go_new` (go_menu) · `insertion.toggle` (mode_menu) · `ritual.send_to` (leader) |
| `m` | `websockets.kind` (websockets) · `findings.merge_duplicate` (finding_detail) · `settings.section.mouse` (settings_sections) · `insertion.mark` (insertion) · `lens.map` (go_menu, leader) · `mode.mark_rows` (mode_menu) |
| `o` | `settings.section.jobs` (settings_sections) · `apprentice.recipe_transmuter` (apprentice) · `oast.show` (go_menu) · `target.run_action` (leader) · `tab.select.2` (leader) · `resize.turn` (resize) |
| `shift+s` | `history.toggle_sort_dir` (history) · `ritual.toggle_sort_dir` (results) · `target.services.stop_batch` (services) · `findings.toggle_sort_dir` (finding_list) |
| `t` | `websockets.direction` (websockets) · `target.creds.test` (credentials) · `settings.section.target` (settings_sections) · `canary.hits.source` (canary_hits) · `scanner.open_traffic` (scanner) · `lens.traffic` (go_menu, leader) · `tab.select.5` (go_menu, leader) · `proxy.intercept_toggle` (mode_menu) · `cast_settings.transmute` (cast_settings) · `map.show_in_traffic` (map_tree, map_card) |
| `u` | `target.scope.undo` (sitemap, scope, services) · `settings.section.startup` (settings_sections) · `tab.select.7` (go_menu) · `target.scope.exclude` (leader) · `tab.select.9` (leader) |
| `w` | `settings.section.wordlists` (settings_sections) · `example.open` (go_menu) · `map.show_in_traffic` (leader) |
| `z` | `settings.section.project` (settings_sections) · `apprentice.zoom` (apprentice) · `scan.quick_cast` (leader) |

Other chords with more than one meaning (modified chords, digits):
`2`–`9` (Canary form toggles vs bench items vs Cast Settings views),
`alt+,`/`alt+.` and `ctrl+,`/`ctrl+.` (tool switch in `[global]`, tab
switch in `[recast]`/`[ritual]`), `alt+left`/`alt+right` and
`ctrl+shift+,`/`ctrl+shift+.` (the per-tool "main sequence": Recast
history, Ritual views, Oracle views, Comparer diffs, Findings views,
Canary views, Scanner views, Apprentice lens views), `alt+c` /
`ctrl+shift+y` (copy Oracle payload in `[global]`, insert it in
`[editor]`), `alt+k` / `ctrl+shift+k` (fix Content-Length in
`[proxy]`/`[recast]`, cancel attack in `[ritual]`, decode-as in
`[transmuter]`), `alt+p` (pause attack in `[ritual]`, pause logging in
`[logger]`), `alt+t` (`recast.template_change`, `websockets.hex`,
`transmuter.view_cycle`, `comparer.view_cycle`), `alt+w` (close tab in
`[recast]`/`[ritual]`, compare words in `[comparer]`), `alt+z` (line wrap
in `[editor]`/`[jobs]`, open lens in `[apprentice]`), `alt+enter`
(`apprentice.newline`, `cast_settings.apply`), `ctrl+enter`
(`ritual.start`, `cast_settings.apply`), `ctrl+shift+a` (Apprentice
window vs `ritual.add_point`), `ctrl+shift+b` (create finding vs compare
bytes), `ctrl+shift+e` (render toggle vs encode-as), `ctrl+shift+h` (go to
history vs hash), `ctrl+shift+m` (go to Canary vs pause attack),
`ctrl+shift+n` (line wrap in `[editor]` and `[jobs]`), `ctrl+shift+s` (go
to Scanner vs smart decode), `ctrl+shift+t` (send to Transmuter vs reopen
Recast tab vs hex/view cycle), `ctrl+shift+w` (go to WebSockets vs compare
words), `shift+up`/`shift+down`/`shift+left`/`shift+right` (resize far,
group member up/down, Settings ×10 step). Each is an inner context
shadowing an outer one; `docs/ux/keybindings.md` section 5 (C5–C8, C28)
records them as accepted.

### 3.2 Same action, different key by context

| Action id | Chords by context |
|---|---|
| `app.help` | global: `?`, `f1` · leader: `?` |
| `app.palette` | global: `ctrl+shift+p`, `ctrl+p` · leader: `p` |
| `app.quit` | global: `ctrl+q` · leader: `q` |
| `canary.show` | global: `ctrl+shift+m`, `alt+shift+m` · go_menu: `n` · leader: `n` |
| `extensions.show` | go_menu: `x` · leader: `e` |
| `findings.create_from` | global: `ctrl+shift+b`, `alt+f` · leader: `k` |
| `findings.new` | findings: `ctrl+n` · finding_list: `n` |
| `findings.show` | global: `alt+shift+f` · go_menu: `f` · leader: `f` |
| `insertion.toggle` | global: `f9`, `alt+g` · mode_menu: `i` · leader: `c` |
| `jobs.show` | global: `ctrl+shift+j`, `alt+shift+j` · go_menu: `l` · leader: `j` |
| `leader.open` | global: `alt+;` · history: `space` · websockets: `space` · interactions: `space` · results: `space` · payloads: `space` · sitemap: `space` · services: `space` · credentials: `space` · comparer: `space` · finding_list: `space` · jobs: `space` · extensions: `space` · finding_detail: `space` · canary_hits: `space` · scanner: `space` · apprentice_inbox: `space` · leader: `space` · cast_settings: `space` · rail: `space` · map_tree: `space` · map_card: `space` |
| `map.show_in_traffic` | leader: `w` · map_tree: `t` · map_card: `t` |
| `nav.bottom` | list: `end`, `shift+g` · menu: `end` · go_menu: `end` · mode_menu: `end` · leader: `end` |
| `nav.down` | list: `down`, `j` · menu: `down` · palette: `down` · apprentice: `down`, `j` · go_menu: `down` · mode_menu: `down` · leader: `down` · tutorial: `down` |
| `nav.top` | list: `home`, `g` · menu: `home` · go_menu: `home` · mode_menu: `home` · leader: `home` |
| `nav.up` | list: `up`, `k` · menu: `up` · palette: `up` · apprentice: `up`, `k` · go_menu: `up` · mode_menu: `up` · leader: `up` · tutorial: `up` |
| `oast.filter.payload` | interactions: `p` · payloads: `enter` |
| `oast.show` | global: `ctrl+shift+o`, `alt+shift+c` · go_menu: `o` · leader: `a` |
| `proxy.intercept_toggle` | global: `ctrl+t` · mode_menu: `t` |
| `recast.send_to` | global: `ctrl+r` · leader: `r` |
| `ritual.send_to` | global: `ctrl+i`, `alt+i` · leader: `i` |
| `scanner.show` | global: `ctrl+shift+s`, `alt+shift+s` · go_menu: `s` · leader: `s` |
| `settings.show` | go_menu: `e` · leader: `,` |
| `tab.select.1` | go_menu: `d` · leader: `l` |
| `tab.select.2` | go_menu: `p` · leader: `o` |
| `tab.select.9` | go_menu: `g` · leader: `u` |
| `target.run_action` | services: `r` · service_urls: `r` · leader: `o` · map_card: `r` |
| `target.scope.exclude` | sitemap: `e` · leader: `u` |
| `target.scope.include` | sitemap: `a` · leader: `n` |
| `transmuter.send_to` | global: `ctrl+shift+t`, `alt+shift+d` · leader: `x` |
| `websockets.hex` | websockets: `b`, `alt+t` · websocket_message: `ctrl+shift+t`, `alt+t` |

---

## 4. Chords that need the kitty protocol

`needs_enhanced_keyboard` (`src/keymap/chord.rs:289`). Every default
binding that contains a kitty-only chord also carries at least one chord
that every terminal delivers (the generator found **no** binding whose
only chords are kitty-only; `keymap/mod.rs:2209`
`defaults_have_no_kitty_only_actions` asserts the same). Caveats for the
audit:

- Under tmux (how the audit runs hexe) the protocol is off, so every **K**
  chord below collapses: use the fallback column.
- Several fallbacks are `alt+shift+letter` chords, which need "Option as
  Meta" on macOS and are shifted by Caps Lock
  (`docs/ux/keybindings.md` C8).
- `ritual.start`: `ctrl+enter` arrives as plain `enter` without kitty;
  the fallback is `f4`. `cast_settings.apply`: fallback `alt+enter`.
  `apprentice.newline`: `shift+enter` collapses to `enter` (= send);
  fallback `alt+enter`.
- `ctrl+i` is `tab` on legacy terminals: `ritual.send_to` needs `alt+i`
  there, and in insertion mode the same physical chord moves to the next
  point (`docs/ux/keybindings.md` C4).
- `nav.context_menu`: `menu` is kitty-only and `shift+f10` is taken by VTE
  terminals; the dependable chord is `alt+m`.

| Context | Action id | Kitty-only chord(s) | Legacy fallback in same binding |
|---|---|---|---|
| global | `app.palette` | `ctrl+shift+p` | `ctrl+p` |
| global | `tab.next` | `ctrl+.` | `alt+.`, `ctrl+pagedown` |
| global | `tab.prev` | `ctrl+,` | `alt+,`, `ctrl+pageup` |
| global | `nav.context_menu` | `menu` | `shift+f10`, `alt+m` |
| global | `recast.switch_to` | `ctrl+shift+r` | `alt+shift+r` |
| global | `proxy.show_intercept` | `ctrl+shift+i` | `alt+shift+i` |
| global | `proxy.show_history` | `ctrl+shift+h` | `alt+shift+h` |
| global | `proxy.show_websockets` | `ctrl+shift+w` | `alt+shift+w` |
| global | `ritual.send_to` | `ctrl+i` | `alt+i` |
| global | `transmuter.send_to` | `ctrl+shift+t` | `alt+shift+d` |
| global | `oast.copy_payload` | `ctrl+shift+y` | `alt+c` |
| global | `oast.show` | `ctrl+shift+o` | `alt+shift+c` |
| global | `canary.show` | `ctrl+shift+m` | `alt+shift+m` |
| global | `scanner.show` | `ctrl+shift+s` | `alt+shift+s` |
| global | `findings.create_from` | `ctrl+shift+b` | `alt+f` |
| global | `shell.go_menu` | `ctrl+shift+g` | `ctrl+g` |
| global | `jobs.show` | `ctrl+shift+j` | `alt+shift+j` |
| global | `render.toggle` | `ctrl+shift+e` | `alt+r` |
| global | `apprentice.toggle` | `ctrl+shift+a` | `alt+shift+a` |
| proxy | `editor.fix_content_length` | `ctrl+shift+k` | `alt+k` |
| recast | `recast.history_next` | `ctrl+shift+.` | `alt+shift+.`, `alt+right` |
| recast | `recast.history_prev` | `ctrl+shift+,` | `alt+shift+,`, `alt+left` |
| recast | `recast.tab_next` | `ctrl+.` | `alt+.` |
| recast | `recast.tab_prev` | `ctrl+,` | `alt+,` |
| recast | `recast.tab_reopen` | `ctrl+shift+t` | `alt+shift+t` |
| recast | `editor.fix_content_length` | `ctrl+shift+k` | `alt+k` |
| ritual | `ritual.start` | `ctrl+enter` | `f4` |
| ritual | `ritual.pause` | `ctrl+shift+m` | `alt+p` |
| ritual | `ritual.cancel` | `ctrl+shift+k` | `alt+k` |
| ritual | `ritual.add_point` | `ctrl+shift+a` | `alt+a` |
| ritual | `ritual.clear_points` | `ctrl+shift+x` | `alt+x` |
| ritual | `ritual.auto_points` | `ctrl+shift+u` | `alt+u` |
| ritual | `ritual.tab_next` | `ctrl+.` | `alt+.` |
| ritual | `ritual.tab_prev` | `ctrl+,` | `alt+,` |
| ritual | `ritual.view_next` | `ctrl+shift+.` | `alt+right` |
| ritual | `ritual.view_prev` | `ctrl+shift+,` | `alt+left` |
| editor | `editor.redo` | `ctrl+shift+z` | `ctrl+y` |
| editor | `editor.toggle_wrap` | `ctrl+shift+n` | `alt+z` |
| editor | `editor.toggle_line_numbers` | `ctrl+shift+l` | `alt+l` |
| editor | `oast.insert_payload` | `ctrl+shift+y` | `alt+c` |
| websocket_message | `websockets.hex` | `ctrl+shift+t` | `alt+t` |
| oracle | `oast.view_prev` | `ctrl+shift+,` | `alt+left` |
| oracle | `oast.view_next` | `ctrl+shift+.` | `alt+right` |
| transmuter | `transmuter.decode_as` | `ctrl+shift+k` | `alt+d` |
| transmuter | `transmuter.encode_as` | `ctrl+shift+e` | `alt+e` |
| transmuter | `transmuter.hash` | `ctrl+shift+h` | `alt+h` |
| transmuter | `transmuter.smart_decode` | `ctrl+shift+s` | `alt+s` |
| transmuter | `transmuter.view_cycle` | `ctrl+shift+t` | `alt+t` |
| comparer | `comparer.words` | `ctrl+shift+w` | `alt+w` |
| comparer | `comparer.bytes` | `ctrl+shift+b` | `alt+b` |
| comparer | `comparer.next_diff` | `ctrl+shift+.` | `alt+right` |
| comparer | `comparer.prev_diff` | `ctrl+shift+,` | `alt+left` |
| comparer | `comparer.view_cycle` | `ctrl+shift+t` | `alt+t` |
| findings | `findings.view_next` | `ctrl+shift+.` | `alt+right` |
| findings | `findings.view_prev` | `ctrl+shift+,` | `alt+left` |
| jobs | `jobs.toggle_wrap` | `ctrl+shift+n` | `alt+z` |
| canary | `canary.view_next` | `ctrl+shift+.` | `alt+right` |
| canary | `canary.view_prev` | `ctrl+shift+,` | `alt+left` |
| scanner | `scanner.view_next` | `ctrl+shift+.` | `alt+right` |
| scanner | `scanner.view_prev` | `ctrl+shift+,` | `alt+left` |
| apprentice_prompt | `apprentice.newline` | `shift+enter` | `alt+enter` |
| apprentice_inbox | `apprentice.view_next` | `ctrl+shift+.` | `alt+right` |
| apprentice_inbox | `apprentice.view_prev` | `ctrl+shift+,` | `alt+left` |
| cast_settings | `cast_settings.apply` | `ctrl+enter` | `alt+enter` |

---

## 5. Help and palette coverage

- **Palette** (`src/palette.rs:312`): lists `Action::all()`
  (`src/action.rs:680`), that is every bindable action, bound or not,
  including every id in section 6. Pure navigation primitives rank last.
  Not listed: the Mouse/Input/Terminal plumbing actions and the runtime
  rows (`graph.pivot`, `plugin.menu_item`, `insertion.scan`,
  `scan.quick_cast_run`, `hooks.toggle`, `recast.send_url_to`,
  `recast.history_select`).
- **Help** (`src/help.rs:549`): lists every *declared* binding, grouped
  Here (the focused chain's contexts) → Global by category → Getting
  started / Mouse / Terminal notes → Elsewhere (every other context). It
  hides only Mouse/Input/Terminal actions (`help.rs:209`). So no default
  binding is missing from help by construction.
- **What help does not show**: the hard-coded keys of section 7, except
  three hand-written groups: "Editor (built-in)" (`help.rs:366`),
  "History table (mouse)" (`help.rs:397`), "Site map legend"
  (`help.rs:437`) and "Logger filter terms" (`help.rs:419`). Dialog keys
  (`y`/`n`, `←`/`→`, extras), form keys (Tab/arrows/Space in the scope,
  credential, nmap, job, export and rerun forms), the menu's letter jump,
  the walkthrough's `1`–`4`/`c` keys and the single-line field's readline
  keys are visible only in each surface's own footer, if it has one. The
  coordinator should check each of those footers in the running app.
- The status bar's hints are built from the live keymap
  (`src/ui/status_bar.rs:197`) and drop chords the terminal cannot send.

---

## 6. Actions with no default binding

Extracted statically from the `meta()` tables: ids that appear in no
default table with a chord. Reachable from the palette, and usually from a
menu, chip or button. A few ids below carry a runtime payload and are not
palette rows either (`graph.pivot`, `plugin.menu_item`, `insertion.scan`,
`scan.quick_cast_run`, `hooks.toggle`, `recast.send_url_to`,
`recast.history_select`, `tutorial.card`, `tutorial.chapter`,
`tutorial.question_row`, `terminal.select`, `terminal.use_row`,
`terminal.toggle`, `tip.box`, `walkthrough.go`, `walkthrough.platform`).
`tip.ok` and `tip.dismiss_forever` have a table (`[tip]`) but no chord on
purpose. `tab.select.3`, `.4`, `.6` have no chord anywhere
(`tab.select.1/2/5/7/8/9` only as letters inside the quick menus).

- **app** (5): `app.project_new` (New project…), `app.project_open` (Open project…), `app.project_recent` (Recent projects), `app.project_save_as` (Save project as…), `app.walkthrough` (First-run walkthrough: trust the CA, set up the proxy)
- **apprentice** (21): `apprentice.about_menu` (What the question is about), `apprentice.attach_nothing` (Attach nothing), `apprentice.attach_request` (Attach the request only), `apprentice.attach_selection` (Attach the selection), `apprentice.clear_finished` (Delete finished handoffs), `apprentice.memory_delete` (Delete the memory file), `apprentice.memory_revert` (Revert the memory file to this version), `apprentice.memory_wipe` (Wipe Apprentice memory), `apprentice.new_main_thread` (Start a new main thread), `apprentice.new_task` (Start an Apprentice task with the prompt), `apprentice.observe_toggle` (Pause or resume the Apprentice observer), `apprentice.start` (Start the Apprentice (Tier 1, read-only)), `apprentice.start_tier2` (Start the Apprentice (Tier 2, scope-caged send)), `apprentice.stop` (Stop the Apprentice's answer), `apprentice.task_close` (Close the Apprentice task), `apprentice.thread_delete` (Delete the Apprentice task), `apprentice.view.activity` (Apprentice activity), `apprentice.view.cage` (Apprentice cage), `apprentice.view.inbox` (Apprentice inbox), `apprentice.view.memory` (Apprentice memory), `apprentice.view.thread` (Apprentice thread)
- **bench** (1): `bench.open` (Go to bench item)
- **browser** (7): `browser.close` (Close HEXE's browser), `browser.launch` (Open HEXE's browser…), `browser.refused_add_to_scope` (Add refused host to scope), `browser.refused_hosts` (Show hosts HEXE's browser refused…), `browser.refused_sort` (Sort refused hosts), `browser.reset_profile` (Reset HEXE's browser profile…), `browser.show` (Go to HEXE's browser status)
- **cast_settings** (2): `cast_settings.follow_redirects` (Follow redirects on or off (this request)), `cast_settings.http_version` (Switch HTTP version (this request))
- **comparer** (4): `comparer.clear` (Clear Comparer), `comparer.remove` (Remove Comparer item), `comparer.send_response_to` (Send response to Comparer), `comparer.swap` (Swap item 1 and item 2)
- **editor** (4): `editor.base64_decode` (Base64-decode selection), `editor.base64_encode` (Base64-encode selection), `editor.url_decode` (URL-decode selection), `editor.url_encode` (URL-encode selection)
- **findings** (33): `findings.add_evidence` (Add as evidence to finding), `findings.dismiss_hint` (Dismiss notice or duplicate hint), `findings.export` (Export findings…), `findings.filter.confirmed` (Filter findings: Confirmed), `findings.filter.critical` (Filter findings: Critical), `findings.filter.draft` (Filter findings: Draft), `findings.filter.false_positive` (Filter findings: False positive), `findings.filter.fixed` (Filter findings: Fixed), `findings.filter.high` (Filter findings: High), `findings.filter.info` (Filter findings: Info), `findings.filter.low` (Filter findings: Low), `findings.filter.medium` (Filter findings: Medium), `findings.filter.retest` (Filter findings: Retest), `findings.filter.severity_none` (Filter findings: severity None), `findings.import` (Import findings…), `findings.severity.critical` (Set severity: Critical), `findings.severity.high` (Set severity: High), `findings.severity.info` (Set severity: Info), `findings.severity.low` (Set severity: Low), `findings.severity.medium` (Set severity: Medium), `findings.severity.none` (Set severity: None), `findings.sort.cvss` (Sort findings by CVSS score), `findings.sort.host` (Sort findings by host), `findings.sort.seq` (Sort findings by number), `findings.sort.severity` (Sort findings by severity), `findings.sort.status` (Sort findings by status), `findings.sort.title` (Sort findings by title), `findings.sort.updated` (Sort findings by last change), `findings.status.confirmed` (Set status: Confirmed), `findings.status.draft` (Set status: Draft), `findings.status.false_positive` (Set status: False positive), `findings.status.fixed` (Set status: Fixed), `findings.status.retest` (Set status: Retest)
- **graph** (1): `graph.pivot` (Pivot)
- **history** (58): `history.column` (Show or hide history column), `history.column.comment` (Show or hide history column: Comment), `history.column.duration` (Show or hide history column: Took), `history.column.length` (Show or hide history column: Length), `history.column.mime` (Show or hide history column: MIME), `history.column.time` (Show or hide history column: Time (UTC)), `history.column.title` (Show or hide history column: Title), `history.column.tls` (Show or hide history column: TLS), `history.column.tool` (Show or hide history column: Tool), `history.copy_folded` (Copy folded value), `history.copy_folded.host` (Copy folded value: Host), `history.copy_folded.method` (Copy folded value: Method), `history.copy_folded.size` (Copy folded value: Size), `history.copy_folded.status` (Copy folded value: Status), `history.copy_folded.tls` (Copy folded value: TLS), `history.copy_folded.tool` (Copy folded value: Tool), `history.copy_folded.type` (Copy folded value: Type), `history.crumb_menu` (Open folded columns menu), `history.filter.2xx` (Toggle history filter: 2xx responses), `history.filter.3xx` (Toggle history filter: 3xx responses), `history.filter.4xx` (Toggle history filter: 4xx responses), `history.filter.5xx` (Toggle history filter: 5xx responses), `history.filter.has_params` (Toggle history filter: only with parameters), `history.filter.hide_static` (Toggle history filter: hide static assets), `history.filter.in_scope` (Toggle history filter: only in scope), `history.filter.mime_next` (Cycle history MIME filter), `history.highlight.blue` (Highlight history item blue), `history.highlight.cyan` (Highlight history item cyan), `history.highlight.gray` (Highlight history item gray), `history.highlight.green` (Highlight history item green), `history.highlight.magenta` (Highlight history item magenta), `history.highlight.none` (Remove history item highlight), `history.highlight.orange` (Highlight history item orange), `history.highlight.pink` (Highlight history item pink), `history.highlight.red` (Highlight history item red), `history.highlight.yellow` (Highlight history item yellow), `history.newest` (Select newest history item), `history.scroll_to` (Scroll history to a row), `history.sort.duration` (Sort history by Took), `history.sort.host` (Sort history by Host), `history.sort.id` (Sort history by #), `history.sort.length` (Sort history by Length), `history.sort.method` (Sort history by Method), `history.sort.mime` (Sort history by MIME), `history.sort.status` (Sort history by Status), `history.sort.time` (Sort history by Time (UTC)), `history.sort.title` (Sort history by Title), `history.sort.tool` (Sort history by Tool), `history.sort.url` (Sort history by URL), `history.sort_by` (Sort history by column), `history.unfold` (Show or fold history column), `history.unfold.host` (Show or fold history column: Host), `history.unfold.method` (Show or fold history column: Method), `history.unfold.size` (Show or fold history column: Size), `history.unfold.status` (Show or fold history column: Status), `history.unfold.tls` (Show or fold history column: TLS), `history.unfold.tool` (Show or fold history column: Tool), `history.unfold.type` (Show or fold history column: Type)
- **hooks** (3): `hooks.reload` (Reload hooks), `hooks.show` (Hooks…), `hooks.toggle` (Turn a hook on or off)
- **insertion** (2): `insertion.leave` (Leave insertion mode), `insertion.scan` (Scan for selected check)
- **jobs** (2): `jobs.output` (Show job output), `jobs.results` (Show job results)
- **logger** (8): `logger.clear` (Clear the log…), `logger.filter.extension` (Toggle log filter: Extension requests), `logger.filter.ffuf` (Toggle log filter: ffuf replays), `logger.filter.proxy` (Toggle log filter: Proxy requests), `logger.filter.recast` (Toggle log filter: Recast requests), `logger.filter.ritual` (Toggle log filter: Ritual requests), `logger.filter.scanner` (Toggle log filter: Scanner requests), `logger.show_all` (Show cleared and paused requests)
- **map** (4): `map.back` (Back one node in the Map card), `map.focus_card` (Focus the Map card), `map.forward` (Forward one node in the Map card), `map.reveal_value` (Reveal a masked value on the Map card)
- **menu** (1): `menu.ritual_interactions_set` (Show a set's Oracle interactions)
- **message** (3): `message.copy_curl` (Copy as curl command), `message.copy_http` (Copy as HTTP request), `message.copy_url` (Copy URL)
- **oast** (9): `oast.copy_instead` (Copy new Oracle payload), `oast.copy_payload_url` (Copy new Oracle payload as URL), `oast.filter.dns` (Toggle Oracle filter: DNS), `oast.filter.http` (Toggle Oracle filter: HTTP), `oast.filter.smtp` (Toggle Oracle filter: SMTP), `oast.insert_payload_url` (Insert Oracle payload as URL), `oast.new_client` (Start a new Oracle client), `oast.select_newest` (Select newest interaction), `oast.status` (Show Oracle status)
- **plugin** (1): `plugin.menu_item` (Plugin action)
- **proxy** (9): `proxy.drop_item` (Drop intercepted message), `proxy.forward_all` (Forward all intercepted messages), `proxy.forward_all_at` (Forward all intercepted messages), `proxy.forward_item` (Forward intercepted message), `proxy.intercept_responses` (Toggle intercepting responses), `proxy.intercept_set` (Turn intercept on or off), `proxy.intercept_ws_to_client` (Toggle intercepting WebSocket messages to the client), `proxy.intercept_ws_to_server` (Toggle intercepting WebSocket messages to the server), `proxy.restart` (Restart proxy)
- **recast** (13): `recast.auto_content_length` (Fix Content-Length on cast (this tab)), `recast.cancel` (Cancel sending), `recast.follow_redirect` (Follow redirect), `recast.group_delete` (Delete group…), `recast.group_marked` (Group marked items…), `recast.group_mode_menu` (Group send mode…), `recast.group_remove_item` (Remove from group), `recast.group_rename` (Rename group…), `recast.paste_as_tab` (Paste as new Recast tab), `recast.send_url_to` (Send URL to Recast), `recast.tab_close_others` (Close other Recast tabs), `recast.tab_duplicate` (Duplicate Recast tab), `recast.title_restore` (Restore automatic title)
- **render** (12): `render.copy_link` (Copy link target), `render.go_to_link` (Go to link target), `render.image_backend` (Next render image backend (this session)), `render.image_protocol` (Next render image protocol (this session)), `render.raw` (Show raw response), `render.save_default` (Save renderer as default), `render.save_default.html` (Save renderer as default for HTML), `render.save_default.image` (Save renderer as default for images), `render.save_default.pdf` (Save renderer as default for PDF), `render.save_default.svg` (Save renderer as default for SVG), `render.save_image_defaults` (Save render image backend and protocol as default), `render.show` (Show rendered response)
- **resize** (1): `resize.move` (Resize: move split)
- **ritual** (22): `ritual.attack_type` (Change attack type), `ritual.auto_points_headers` (Auto § including headers), `ritual.filter.2xx` (Toggle results filter: 2xx), `ritual.filter.3xx` (Toggle results filter: 3xx), `ritual.filter.4xx` (Toggle results filter: 4xx), `ritual.filter.5xx` (Toggle results filter: 5xx), `ritual.filter.error` (Toggle results filter: errors), `ritual.filter.hits` (Toggle results filter: hits (Oracle interactions)), `ritual.filter.match` (Toggle results filter: grep match), `ritual.show_options` (Show Ritual options), `ritual.show_payloads` (Show Ritual payloads), `ritual.show_positions` (Show Ritual positions), `ritual.show_results` (Show Ritual results), `ritual.sort.error` (Sort results by error), `ritual.sort.extract` (Sort results by extract), `ritual.sort.grep` (Sort results by grep match), `ritual.sort.index` (Sort results by request number), `ritual.sort.interactions` (Sort results by Oracle interactions), `ritual.sort.length` (Sort results by length), `ritual.sort.payload` (Sort results by payload), `ritual.sort.status` (Sort results by status), `ritual.sort.time` (Sort results by time)
- **scan** (1): `scan.quick_cast_run` (Quick Cast: run the selected check)
- **scanner** (1): `scanner.go_parent` (Go to the scan it reran)
- **settings** (5): `settings.copy_key` (Copy setting key), `settings.key_add` (Add key to action), `settings.key_remove` (Remove key from action), `settings.key_reset` (Reset action's keys to default), `settings.show_for_tool` (Open settings for this tool)
- **shell** (4): `shell.lens_menu` (Open lens menu), `shell.rail_focus` (Focus the rail), `shell.rail_toggle` (Show / hide rail), `shell.view_menu` (Open view menu)
- **shop** (2): `shop.example` (/a?id=1), `shop.test` (/api/v1/users)
- **tab** (4): `tab.select` (Go to tool), `tab.select.3` (Go to Recast (tool 3)), `tab.select.4` (Go to Ritual (tool 4)), `tab.select.6` (Go to Scanner (tool 6))
- **target** (52): `target.batch_host` (Run action on host's HTTP services), `target.batch_pick` (Run action on these services), `target.collapse_all` (Collapse the whole site map), `target.filter.hide_404` (Toggle site map filter: hide not found), `target.filter.hide_static` (Toggle site map filter: hide static), `target.filter.in_scope` (Toggle site map filter: only in scope), `target.rebuild` (Rebuild site map), `target.run_entry` (Run service action), `target.run_entry_with` (Run service action with credential), `target.run_resume` (Back to the run confirmation), `target.run_wordlist` (Run with wordlist), `target.scope.export` (Export scope rules), `target.scope.import` (Import scope rules), `target.scope.remove` (Remove from scope), `target.services.collapse_all` (Collapse every host and service), `target.services.copy_host` (Copy address), `target.services.copy_host_port` (Copy address:port), `target.services.copy_name` (Copy name), `target.services.example_request` (Send example request to Recast), `target.services.filter.closed` (Toggle services filter: closed), `target.services.filter.filtered` (Toggle services filter: filtered), `target.services.filter.in_scope` (Toggle services filter: only in scope), `target.services.filter.open` (Toggle services filter: open), `target.services.only_name` (Show only services with this name), `target.services.reload` (Reload services), `target.services.replay_hits` (Replay ffuf hits through hexe…), `target.services.rescan_host` (Rescan host with nmap), `target.services.run_on_matching` (Run action on matching services…), `target.services.smb_finding` (Create finding from SMB result), `target.services.stop_replay` (Stop replaying ffuf hits), `target.services.tls_finding` (Create finding from TLS result), `target.show_credentials` (Show credentials), `target.show_graph` (Show entity graph), `target.show_scope` (Show scope rules), `target.show_services` (Show services), `target.show_site_map` (Show site map), `target.urls.back` (Back from URLs to services), `target.urls.filter.2xx` (Toggle URL filter: 2xx), `target.urls.filter.3xx` (Toggle URL filter: 3xx), `target.urls.filter.5xx` (Toggle URL filter: 5xx), `target.urls.filter.denied` (Toggle URL filter: 401/403), `target.urls.filter.new` (Toggle URL filter: new), `target.urls.open` (Show discovered URLs), `target.urls.replay` (Replay selected URLs…), `target.urls.show_in_site_map` (Show URL in site map), `target.urls.sort_by.lines` (Sort URLs by lines), `target.urls.sort_by.newest` (Sort URLs by newest), `target.urls.sort_by.path` (Sort URLs by path), `target.urls.sort_by.size` (Sort URLs by size), `target.urls.sort_by.status` (Sort URLs by status), `target.urls.sort_by.type` (Sort URLs by type), `target.urls.sort_by.words` (Sort URLs by words)
- **tip** (2): `tip.dismiss_forever` (Don't show this tip again), `tip.ok` (Tip: OK)
- **transmuter** (6): `transmuter.apply` (Apply transform), `transmuter.clear` (Clear Transmuter), `transmuter.remove_step` (Remove transform), `transmuter.view_hex` (Show panel as hex), `transmuter.view_jwt` (Show panel as JWT), `transmuter.view_text` (Show panel as text)
- **tutorial** (6): `tutorial.back` (Tutorial: previous step), `tutorial.leave` (Leave the tutorial), `tutorial.reset` (Reset tutorial progress), `tutorial.show_me` (Tutorial: show me), `tutorial.skip` (Tutorial: skip this chapter), `tutorial.take_back` (Tutorial: take me back)
- **vars** (2): `vars.set_from_selection` (Set variable from selection…), `vars.show` (Variables…)
- **view** (3): `view.brief` (View: brief), `view.hex` (View: hex), `view.raw` (View: raw)

---

## 7. Hard-coded keys that bypass the keymap

No feature code matches crossterm `KeyCode` (only `src/input.rs`,
`src/keymap/chord.rs` and `src/terminal/*` do). The bypass is different:
an unbound chord arrives as `Action::Key(KeyChord)` and widgets match on
`Key::…` directly. These keys cannot be rebound in `keymap.toml` and do
not appear in the palette. Places (non-test code):

| Where | Keys and what they do |
|---|---|
| `src/editor/handle.rs:171-190` | Message editor: arrows, `ctrl+←/→` word, `ctrl+↑/↓` scroll, Home/End, `ctrl+Home/End`, PgUp/PgDn, Shift+move selects, Backspace/Delete (`ctrl+` = word), Enter newline, characters type. Listed in help as "Editor (built-in)". |
| `src/tools/recast/input.rs:267-309` | `LineInput` single-line field (Recast target bar and rename, reused by other fields): Enter commit, Esc cancel, `ctrl+a` select all, `ctrl+u` clear, `ctrl+k` kill to end, `ctrl+w` / `alt+backspace` / `ctrl+backspace` delete word, `ctrl+←/→` word, Shift+move selects. |
| `src/tools/proxy/filter.rs:409-463` | Proxy/Logger filter and comment line field: `ctrl+u`, `ctrl+a`, `ctrl+e`, Backspace, Delete, ←/→, Home/End, characters. |
| `src/tools/proxy/mod.rs:736-742`, `src/tools/logger/mod.rs:728-733`, `src/tools/proxy/websockets.rs:700-705` | While the filter field is open: Enter applies, ↑/↓ move the table selection under the field. |
| `src/apprentice/prompt.rs:194-220` | Apprentice prompt: `ctrl+a/e/u/k/w`, word moves, Backspace/Delete, Home/End. |
| `src/dialog.rs:804-856` | Every confirm dialog: the trigger chord again confirms (`Del` again, `ctrl+q` again), `←`/`→` move the filled button, the confirm letter and cancel letter (default `y`/`n`, per-dialog), each extra button's letter, Space toggles the dialog's checkbox (`dialog.rs:216`). Tab/Shift+Tab come through `focus.next/prev`. |
| `src/dialog.rs:260-267` | Command-review dialog (argv review): ↑/↓/PgUp/PgDn/Home/End scroll the command. |
| `src/menu.rs:872-898` | Context menu: ↑/↓/Home/End/Enter, `→` opens a submenu, `←` closes it, **any letter jumps to the next row starting with it and runs it when unique**. |
| `src/palette.rs:435-455`, `src/help.rs:810-834`, `src/project_picker.rs:629-649` | Palette, help and project picker: characters filter, Backspace (`ctrl`/`alt` = clear word), Home/End; in help `?` closes and ↑/↓ scroll. |
| `src/onboarding.rs:954-965` | Walkthrough: `→` next, `←`/Backspace back, ↑/↓/PgUp/PgDn/Home/End scroll, `c`/`C`/`y` copy the command, `1`–`4` pick the platform. |
| `src/shell/quick_menu.rs:775`, `src/shell/app_quick.rs:726` | Quick menus: a letter/digit is matched to the row bound to it in `[go_menu]`/`[mode_menu]`/`[leader]` (rebinding works; the dispatch is by character). The one-line prompt: Enter submits. |
| `src/tools/peek.rs:253-260` | Brief view with focus (lens exchange/peek): ↑/↓ scroll, PgUp/PgDn scroll 10, Enter switches to raw, Esc goes back. |
| `src/tools/mod.rs:1977-1981` | Default pane behaviour (plain panes, e.g. Dashboard): ↑/↓/PgUp/PgDn scroll. |
| `src/render_view/mod.rs:317-323` | Render view: ↑/↓/PgUp/PgDn/Home/End scroll. |
| `src/tools/target/scope.rs:426-456` | Scope rule form: ↑/↓/Tab/Shift+Tab move fields, ←/→/Space cycle Protocol, Enter saves, Esc cancels. |
| `src/tools/target/creds.rs:305-395` | Credential form: ↑/↓/Tab/Shift+Tab fields, ←/→/Space cycle Kind, Enter saves, Esc cancels; `shift+delete` and `ctrl+insert` are refused in the Secret field. |
| `src/tools/target/scan.rs:190-237` | nmap scan form: Tab/Shift+Tab fields, ↑/↓ profile, Enter reviews, Esc cancels. |
| `src/tools/target/args.rs:220-237` | Edit-command (argv) form: ↑/↓/Tab/Shift+Tab move, Enter on reset, Esc cancels. |
| `src/tools/target/origins.rs:157-166` | "Add origins to scope" list: Enter adds, Esc skips all, ↑/↓/`j`/`k`/Tab move, Home/End, Space toggles, `a` toggles all. |
| `src/tools/target/graph.rs:352-366` | Target › Graph view: ↑/↓ move, Enter drills in, `←`/Esc back, `→` forward. |
| `src/tools/target/mod.rs:3374-3383`, `:3973-3982`, `src/tools/target/surface_ops.rs:604-619` | With a Target filter field open: Enter applies, ↑/↓ move the tree under it. |
| `src/tools/jobs/form.rs:201-219` | New-job form: Enter reviews, Esc cancels, ←/↑ and →/↓/Space pick the tool. |
| `src/tools/jobs/mod.rs:1150-1151`, `:1253-1262` | Jobs: ↑/↓ move the table while the form is up; output pane ↑/↓/`j`/`k`/PgUp/PgDn/Home/`g`/End (End = follow). |
| `src/tools/findings/transfer.rs:382-400` | Findings export/import dialog: Enter submits, Esc cancels, ↑/↓ fields, ←/→/Space options. |
| `src/tools/findings/mod.rs:2185`, `:2537-2538` | Findings: Enter in an inline field; ←/→ step a chip row. |
| `src/tools/scanner/form.rs:681-831` | "Rerun with changes…" form: Tab/Shift+Tab, ↑/↓ (Shift = ×10), ←/→ cycle or adjust, Space opens a picker or presses, digits type the request cap, Backspace/Delete, Enter, Esc; picker ↑/↓/Home/End/Enter/Space/Esc. |
| `src/tools/ritual/mod.rs:1671-1684`, `:1748-1754`, `:1794-1795` | Ritual forms: Space/Enter activate, ←/→ cycle (attack type, encoding), Delete/Backspace remove a point or payload, `shift+↑/↓` reorder; results ↑/↓. |
| `src/tools/recast/group.rs:1263-1461` | Group dialog: Space/←/→ on choices, ↑/↓ in the item list. |
| `src/tools/recast/settings.rs:877-888` | Cast Settings dialog field: ↑/↓, Backspace. |
| `src/tools/comparer/mod.rs:765-772` | Comparer: PgUp/PgDn scroll both sides, `ctrl+↑/↓` scroll both by a line. |
| `src/tools/settings/mod.rs:2541-2544` | Settings: `→` from the sections list enters the fields; a digit, `-` or `.` on a number field starts typing. |
| `src/tools/extensions/mod.rs:286-290` | Extensions detail pane: ↑/↓ scroll. |
| `src/tools/canary/mod.rs:477-486`, `src/tools/oracle/mod.rs:1046-1051` | Canary and Oracle inline prompts (name, chain, note): Enter commits, Backspace deletes. |
| `src/tutorial/app_live.rs:605`, `src/tutorial/app_tutorial.rs:1442` | Tutorial/tip plumbing that inspects typed characters (first typed byte starts Ritual's tour; a card's question rows). |

Consequences worth auditing: `y`/`n` in dialogs vs `y` approve in
`[apprentice]`; the menu's "letter runs the unique row" behaviour; `j`/`k`
work in some hard-coded lists (origins, jobs output) and not in others
(forms, graph view, menus, quick menus); `Esc` meaning in forms vs the
`nav.cancel` ladder.

---

## 8. Mouse

Translation: `ClickTracker::translate` (`src/hit.rs:681`). Rendering
records regions in the `HitMap`; later pushes sit on top. Holding Shift
gives the click to the terminal's own selection (help's Mouse group,
`src/help.rs:470`); mouse capture can be turned off in Settings › Mouse
(coordinator: confirm the setting's name in the app).

Raw gestures → actions:

| Gesture | Action | Keyboard equivalent |
|---|---|---|
| Left press | the target's press action, else `mouse.click` (2nd/3rd press: `mouse.double_click` / `mouse.triple_click`) | see the targets below |
| Left drag / release after drag | `mouse.drag` / `mouse.drag_end`: text selection in editors and Render; on a gutter it resizes the split (`AppState::drag_gutter`, `src/app.rs:3531`) | Shift+move keys select; `layout.pane_grow` `shift+f11`, `layout.pane_shrink` `ctrl+f11`, `mode.resize` |
| Left release on the press target | `ReleaseButton` action, palette row, menu row | Enter |
| Right press | `mouse.context_menu` (on a backdrop: reopens the menu for what lies beneath) | `nav.context_menu` `shift+f10` / `menu` / `alt+m` |
| Middle press | a `Label`'s middle action (close a Recast/Ritual tab) | `recast.tab_close` / `ritual.tab_close` `ctrl+w` |
| Wheel | `mouse.scroll`: scrolls the pane under the pointer; over the classic tab bar it switches tool (`src/app.rs:3364`); over the rail's bench it scrolls the bench | `nav.up/down`, `nav.page_up/down`; `tab.next/prev` |
| Move | `mouse.pointer_moved`: hover highlight; in a menu the hovered enabled row becomes selected; in insertion mode the hovered point becomes hot | arrow keys |

`HitTarget` variants (`src/hit.rs:45-127`):

| Variant | What it is, what a click does | Hoverable | Keyboard equivalent |
|---|---|---|---|
| `Button(Action)` | Fires its action on press. Used for chips, the context line's items, status-bar segments, rail rows, callout buttons, form fields (`mouse.*_field`), pane view switches. | yes | The action's own chord if it has one; many chip actions are palette-only (section 6). |
| `ReleaseButton(Action)` | Destructive or confirming control: fires on release inside it (dialog buttons, Forward/Drop style buttons). | yes | Enter on the filled button; `y`/`n`; the action's chord. |
| `Tab(usize)` | Classic shell tool tab: selects the tool. | yes | `tab.next/prev`; `tab.select.N` (no default chord); Go to menu `ctrl+g`. |
| `TabBar` | The classic tab bar row: clicks do nothing, the wheel switches tool, right click opens nothing (project label has its own menu). | no | `tab.next/prev`. |
| `Label{press,double,middle}` | A sub-tab label (Recast/Ritual tabs, context-line tabs): press selects, double press renames, middle press closes. | yes | `recast.tab_next/prev`, `recast.tab_rename` `f2`, `recast.tab_close` `ctrl+w` (same for `ritual.*`). |
| `Pane{tool,pane}` | A pane body: click focuses it (and places the caret in an editor), wheel scrolls it. | no | `focus.next/prev` `tab` / `shift+tab`. |
| `PaneGutter{tool,boundary}` | The divider between two panes: drag moves the split. Under the lens shell a stacked splitter is the lower pane's rule row, minus its controls. | yes | `layout.pane_grow/shrink`, `layout.split_toggle`, Resize panes mode (`f8` then `r`). |
| `Row{tool,pane,row}` | A list/table row: click focuses the pane and selects the row; double click activates where the tool defines it (expand, edit, open). | yes | `nav.up/down`…, `nav.confirm`. |
| `Point{tool,pane,index}` | An insertion point over request bytes (only in insertion mode): click selects it and opens the checks menu (`mouse.insertion_point`); hover marks it hot. | yes | `insertion.next/prev`, `insertion.open` `enter`/`space`. |
| `PaletteRow(i)` | Palette (and picker) result row: press selects, release runs. | yes | ↑/↓, Enter. |
| `MenuRow{level,row}` | Context menu row: press highlights, release runs or opens the submenu; hover selects. | yes | ↑/↓, Enter, →/←, letter. |
| `Backdrop` | Area behind a modal overlay: swallows clicks ("click outside" closes; the Apprentice window lets the wheel through). | no | `nav.cancel` `esc`. |
| `Overlay` | The body of a modal overlay outside its controls: swallows clicks, takes the wheel. | no | n/a |

Mouse-only action ids (category Mouse; not bindable, no palette row). Each
needs a keyboard path that the auditors should confirm on screen:

- Recast/Ritual: `mouse.recast_tab`, `mouse.recast_tab_close`,
  `mouse.recast_template_pick`, `mouse.ritual_tab`,
  `mouse.ritual_tab_close`, `mouse.ritual_interactions` (key: `i` in
  `[results]`), `mouse.recast_group_mode`, `mouse.recast_group_dialog`,
  `mouse.cast_settings_row`, `mouse.cast_settings_http`,
  `mouse.cast_settings_follow`, `mouse.transmute_pick`,
  `mouse.transmute_drop`, `recast.history_select` (attempt strip; keys
  `recast.history_prev/next`).
- Transmuter: `mouse.transmuter_panel`.
- Target/Map: `mouse.target_services_toggle`,
  `mouse.target_services_show_import`, `mouse.map_scroll_to` (minimap),
  `mouse.map_crumb`, `mouse.map_reveal`, `mouse.map_card_retry`,
  `mouse.target_sort`, `mouse.target_toggle`, `mouse.target_field`,
  `mouse.target_scan_profile`, `mouse.target_args_reset`,
  `mouse.target_pane`, `mouse.target_rule_toggle` (key: `space` in
  `[scope]`).
- Findings: `mouse.findings_add_to`, `mouse.findings_cvss`,
  `mouse.findings_open`, `mouse.findings_duplicates`,
  `mouse.findings_pane`, `mouse.findings_transfer`,
  `mouse.findings_merge` (key `m`), `mouse.findings_dismiss` (key `Del`).
- Jobs: `mouse.jobs_field`, `mouse.jobs_tool`.
- Settings: `mouse.settings_section`, `mouse.settings_pick`,
  `mouse.settings_toggle`, `mouse.settings_step`, `mouse.settings_reveal`,
  `mouse.settings_button`, `mouse.settings_pane`,
  `mouse.settings_menu_pick`, `mouse.settings_key_chip`,
  `mouse.settings_key_capture`, `mouse.settings_key_context`,
  `mouse.settings_key_context_step`, `mouse.settings_capture_button`.
- Scanner: `mouse.scanner_form_field`, `mouse.scanner_form_open`,
  `mouse.scanner_form_pick`, `mouse.scanner_form_button`,
  `mouse.scanner_select_task`, `mouse.scanner_select_task_number`.
- Apprentice: `mouse.apprentice_thread`, `mouse.apprentice_memory_file`,
  `mouse.apprentice_memory_version`, `mouse.apprentice_memory_proposal`,
  `mouse.apprentice_row`, `mouse.apprentice_open`,
  `mouse.apprentice_card`, `mouse.apprentice_button`.
- Shell: `mouse.bench_heading` (collapse a bench group; key
  `recast.group_collapse` `ctrl+shift+f5` only for the shown item's
  group), `mouse.insertion_point`, `mouse.menu_page`,
  `mouse.activate_row`, `mouse.activate_menu_row`.

Where the mouse has **no** obvious keyboard twin (candidates; confirm in
the app): `mouse.map_scroll_to` (minimap jump), `mouse.map_reveal`
(reveal a masked card value), `mouse.target_sort` and the history column
header sort for a *specific* column (keys only cycle: `s` / `S`),
`mouse.findings_cvss` (direct pick of a CVSS metric value; keys step with
←/→), the "N new" badge (jump to newest; key End), Settings key chips.

Reverse direction: frequently used actions with no hit target found in
code (candidates; confirm in the app): `graph.pivot_open` (`.`; the mouse
gets the pivots only as the first section of the right-click menu),
`traffic.peek` / `map.peek` / `apprentice.peek` (`v`; no click target was
found for opening the peek), `history.comment` (`c`), `history.highlight_*`
(`h`/`H`), `editor.undo/redo`, `editor.toggle_wrap`,
`recast.history_prev/next` when the attempts strip has given way,
`findings.create_from`, `insertion.mark` (`m`) and `insertion.quick_scan`
(`s`), `mode.mark_rows` marking (`space`; is a click-to-mark available?),
`leader.open` from a text field (the status hint `M-; menu` is said to be
clickable, `docs/ux/keybindings.md` C36), `app.help` (is there a `?`
target on the status line?), `app.quit`.

---

## 9. Known open points from `docs/ux/keybindings.md`

- Section 3.11 of that file is the project's own provisional table: every
  binding tagged "provisional" above (quick-menu letters, `space` Space
  menu, `v` peek, `f8`, `ctrl+g`, `shift+f7`, `shift+f5`/`ctrl+f5`, the
  Cast Settings, Scanner `r`/`R`/`t`, Map `v`/`t`, mark/resize mode keys,
  Settings section letters, Apprentice thread chords) awaits the owner's
  layout decision. Auditors should report friction, not propose final
  chords (owner's standing instruction).
- Its collision register (C1–C49) records as accepted: C5–C8 (inner
  context shadows a global go-to chord; Caps Lock pairs), C24/C37 (bare
  `space` already taken in six contexts, so the Space menu needs `alt+;`
  there), C25 (`p` has three meanings; peek is `v`), C34 (`ctrl+g` is the
  legacy collapse of `ctrl+shift+g`), C42 (letters in quick menus are row
  keys, so `h j k l` do not move there), C43 (`esc` ladder), C44
  (`tutorial.next` only on Look steps and cards).
- Rows with no free letter: Space ▸ App `variables…` and `hooks…` have no
  letter (`src/shell/quick_menu.rs:681-685`); `tip.ok` /
  `tip.dismiss_forever` have no key.
