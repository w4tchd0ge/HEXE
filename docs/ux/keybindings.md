# Keymap audit and proposal (Phase 3 audit, UX)

Owner: ux-engineer. Status: **proposal, 2026-11-14**. Read-only on code.
Source of truth for "shipped": `crates/hexe-tui/assets/keymap.default.toml`
(617 lines) and `docs/ux/keymap-no-alt.md`. Chord syntax follows the file
(`ctrl+shift+r`, punctuation as the produced character). `(k)` = needs the
kitty keyboard protocol (hexe requests only `DISAMBIGUATE_ESCAPE_CODES |
REPORT_ALTERNATE_KEYS`, `terminal.rs:121-124`).

Conventions held (no change):

- No leader key, no sequences (user decision 2026-11-08). Every binding is one chord.
  **Superseded for the Space menu only** by the lens-shell brief (user,
  2026-11-18, default decision 2) **[U0]**: one visible modal overlay in a
  `[leader]` context, see §3.9. Still banned: invisible multi-key sequences,
  prefix chords with no UI, any second leader.
- **Ctrl+Shift primary (k) + Alt fallback** for actions that had only an Alt chord.
- `Ctrl+Shift+P` palette and `Ctrl+Shift+R` Go to Recast are reserved everywhere
  (a regression test enforces the palette one, `keymap-no-alt.md` section "Decided").
- A kitty-only chord must not **collapse** (legacy terminals deliver
  `Ctrl+Shift+x` as `Ctrl+x`) onto Forward, Drop, Forward all, Cast request,
  Start attack or a delete (guard `no_default_chord_collapses_into_a_consequential_action`).
- Text-entry contexts (`editor`, `text_input`, `palette`) keep unmodified typing
  keys; chords still fall through to outer contexts (`keymap/mod.rs:261-266`).
- Every action is an `Action` and appears in the palette with its live binding.

---

## 1. Shipped keymap, by context (for reference; ids are the real ones)

### 1.1 `[global]` (applies everywhere; innermost context wins)

| id | primary | fallback / alt | note |
|---|---|---|---|
| `app.quit` | `ctrl+q` | | confirms |
| `app.palette` | `ctrl+shift+p` (k) | `ctrl+p` | reserved |
| `app.help` | `?` | `f1` | not in text entry |
| `app.redraw` | `ctrl+shift+l` (k) | none (user decision 2026-11-30) | clears the terminal and repaints everything (CQ-9). The one default without a legacy-safe key: a legacy terminal sends `ctrl+l` (Edit target in Recast/Ritual, nothing elsewhere), so there it is the palette's `Redraw the screen` |
| `focus.next` / `focus.prev` | `tab` / `backtab` | | |
| `tab.next` / `tab.prev` | `ctrl+.` / `ctrl+,` (k) | `alt+.` / `alt+,`, `ctrl+pagedown/up` | |
| `tab.select.1..9` | unbound | | decided 2026-11-08 |
| `nav.confirm` / `nav.cancel` | `enter` / `esc` | | |
| `nav.context_menu` | `shift+f10`, `menu` | `alt+m` | |
| `recast.send_to` | `ctrl+r` | | |
| `recast.switch_to` | `ctrl+shift+r` (k) | `alt+shift+r` | reserved |
| `ritual.send_to` | `ctrl+i` (= Tab legacy) | `alt+i` | |
| `replay.as` | `alt+y` | | user decision 2026-12-30 |
| `proxy.show_intercept` | `ctrl+shift+i` (k) | `alt+shift+i` | |
| `proxy.show_history` | `ctrl+shift+h` (k) | `alt+shift+h` | |
| `proxy.show_websockets` | `ctrl+shift+w` (k) | `alt+shift+w` | |
| `proxy.intercept_toggle` | `ctrl+t` | | |
| `proxy.drop` | `ctrl+d` | | acts only in Proxy > Intercept |
| `find.open` Find (user decision 2026-12-21) | `ctrl+f` | | starts the search of whatever has the focus, through the tree (rule 12): a message pane's bottom bar, a list's or table's filter (`nav.search`), else the first search box in view, else a toast; `message-views.md` §3. `find.next` / `prev` / `close` / `mode` / `case` / `selection` / `replace_field` / `replace` / `replace_all` / `recipe`: keys of the open bar (`Enter`, `Shift+Enter`, `Esc`, `Tab`), its buttons, palette; no chords of their own (§3.11) |
| `transmuter.send_to` | `ctrl+shift+t` (k) | `alt+shift+d` | |
| `scry.send_to`, `scry.send_response_to` | unbound | | menu/palette |
| `exchange.show_in_traffic` (the shown exchange's row in Traffic, from any message viewer; `canary.hit.show_in_traffic` and `findings.show_in_traffic` stay as aliases) | unbound | | viewer menu, Space › Act, palette (roles-message; chord: the user's call, §3.11) |
| `scan.quick_cast` Quick Cast… (QC1 + P0.1 verb) | none | | Space menu `z`, editor menu, palette (§3.11); menu rows `cast.run` / `cast.scan` not bindable; `cast.from_file` / `cast.new` / `cast.ask_apprentice` (QC4) palette and menu; `cast.ask_cancel` (QC4) palette only, no chord (Esc in the Apprentice window also stops the ask's task) |
| `editor.external` / `editor.copy` | `ctrl+e` / `ctrl+c` | | copy, never quit |
| `oast.copy_payload` | `ctrl+shift+y` (k) | `alt+c` | |
| `oast.show` | `ctrl+shift+o` (k) | `alt+shift+c` | |
| `findings.create_from` | `ctrl+shift+b` (k) | `alt+f` | |
| `findings.show` | ~~`ctrl+shift+g` (k)~~ **none [Q1]** (the navigation menu's letter `f`) | `alt+shift+f` until U7, then none | `ctrl+shift+g` / `ctrl+g` are `shell.go_menu` (§3.10) |
| `jobs.show` | `ctrl+shift+j` (k) | `alt+shift+j` | |
| `render.toggle` | `ctrl+shift+e` (k) | `alt+r` | |
| `render.cycle` | `f6` | `alt+n` | |
| `settings.show`, `settings.show_for_tool` | unbound | | |

### 1.2 Tool and pane contexts

| context | ids (primary / fallback) |
|---|---|
| `[proxy]` | `proxy.forward` `ctrl+space` (user decision 2026-12-21: the cast chord, in Proxy; acts only in Proxy > Intercept; no alternate shipped, §3.11); `editor.fix_content_length` `ctrl+shift+k` / `alt+k` |
| `[recast]` | `recast.cast` `ctrl+space` / `f5`; `recast.history_next/prev` `ctrl+shift+.` `,` / `alt+shift+.`, `alt+right` etc.; `recast.tab_next/prev` `ctrl+.` `,` / `alt+.` `,`; `recast.tab_new` `ctrl+n`; `recast.tab_close` `ctrl+w` / `alt+w`; `recast.tab_reopen` `ctrl+shift+t` / `alt+shift+t`; `recast.tab_rename` `f2`; `recast.edit_target` `ctrl+l`; `recast.template_change` `alt+t` (**only Alt-only default left**); `editor.fix_content_length` `ctrl+shift+k` / `alt+k` |
| `[replay]` (Replay as) | `replay.send` `ctrl+space` (user decision 2026-12-31: the cast chord; it opens the question and never answers it; no alternate shipped) |
| `[ritual]` | `ritual.start` `ctrl+enter` / `f4`; `ritual.pause` `ctrl+shift+m` / `alt+p`; `ritual.cancel` `ctrl+shift+k` / `alt+k`; `ritual.add_point` `ctrl+shift+a` / `alt+a`; `ritual.clear_points` `ctrl+shift+x` / `alt+x`; `ritual.auto_points` `ctrl+shift+u` / `alt+u`; tabs as Recast; `ritual.view_next/prev` `ctrl+shift+.` `,` / `alt+right` `left` |
| `[editor]` | `editor.cut/paste/undo` `ctrl+x/v/z`; `editor.redo` `ctrl+y`, `ctrl+shift+z` (k); `editor.expand/shrink_selection` `ctrl+shift+up/down` / `alt+up/down`; `editor.select_all` `ctrl+a`; `editor.toggle_wrap` `ctrl+shift+n` / `alt+z`; `editor.toggle_line_numbers` `alt+l` (`ctrl+shift+l` is `app.redraw` since 2026-11-30); `oast.insert_payload` `ctrl+shift+y` / `alt+c` |
| `[editor_vim]` (closed; vim mode, `editor-vim.md` §6) | `editor.vim_normal` `esc`; the switch `editor.mode_toggle` `f7` is in `[editor]` and answers in both |
| `[text_input]` | `editor.paste` `ctrl+v` |
| `[list]` | `nav.up/down` `up`,`k` / `down`,`j`; `nav.top` `home`,`g`; `nav.bottom` `end`,`shift+g`; page `pageup/down`; `nav.search` `/` |
| `[history]` (Proxy, Logger) | `history.highlight_next/prev` `h` / `shift+h`; `history.comment` `c`; `history.delete` `delete`; sort `s` / `shift+s`; `history.filter.clear` `x` |
| `[websockets]` | `t` direction, `m` kind, `e` edited, `b`/`alt+t` hex, `x` clear |
| `[websocket_message]` | `websockets.hex` `ctrl+shift+t` / `alt+t` |
| `[menu]`, `[palette]` | `up/down/home/end/pageup/pagedown`; palette `enter` |
| `[oracle]` | `oast.poll_now` `f5`; `oast.view_prev/next` `ctrl+shift+,` `.` / `alt+left` `right` |
| `[interactions]` / `[payloads]` | `oast.show_payloads` `shift+p`, `oast.filter.payload` `p`/`enter`, `x`, `n`, `c`, `esc` |
| `[results]` (Ritual) | `s`, `shift+s`, `x`, `ritual.show_interactions` `i` |
| `[sitemap]` | `target.expand/collapse` `right`,`l` / `left`,`h`; `*`; `a` include, `e` exclude, `u` undo, `x` |
| `[scope]` | `a` `e` `f2` `space` `delete` `u` |
| `[services]` | `r` run menu, `a` `e` `u`, `n` scan, `i` import, `s` show in site map, `*`, `x`, `shift+s` stop batch |
| `[service_urls]` | `g` group, `s` sort, `n`/`p` next/prev new, `space` mark, `r` |
| `[credentials]` | `a` `f2` `t` `delete` `r` |
| `[transmuter]` | `decode_as` `ctrl+shift+k` / `alt+d`; `encode_as` `ctrl+shift+e` / `alt+e`; `hash` `ctrl+shift+h` / `alt+h`; `smart_decode` `ctrl+shift+s` / `alt+s`; `view_cycle` `ctrl+shift+t` / `alt+t` |
| `[scry]` | `words` `ctrl+shift+w` / `alt+w`; `bytes` `ctrl+shift+b` / `alt+b`; `next/prev_diff` `ctrl+shift+.` `,` / `alt+right` `left`; `view_cycle` `ctrl+shift+t` / `alt+t` |
| `[logger]` | `logger.pause_toggle` `p`, `alt+p`; source chips unbound (`logger.filter.proxy/recast/ritual/scanner/extension`) |
| `[findings]` / `[finding_list]` / `[finding_detail]` | `findings.new` `ctrl+n`/`n`; `save` `ctrl+s`; `view_next/prev` `ctrl+shift+.` `,` / `alt+right` `left`; `set_status` `s`; `delete`; `x`; `shift+s`; `m` merge; `left/right` step |
| `[jobs]` | `n` `delete` `r` `c` `s`; `jobs.toggle_wrap` `ctrl+shift+n` / `alt+z` |
| `[extensions]` | `l` `e` `d` `r` `x` |
| `[settings]`, `[settings_sections]`, `[settings_fields]` | `ctrl+z` undo, `ctrl+e`; `enter` `space` `right/left` `l/h` `shift+right/left` `delete` `v` |

---

## 2. Ledger: `Ctrl+Shift+<letter>` is exhausted

Every letter is already a primary (global or contextual) or is banned. Any new
`Ctrl+Shift+letter` **must shadow** something. This table is the decision input.

| letter | shipped use | status for new globals |
|---|---|---|
| a | `ritual.add_point` (Ritual) | free globally; shadowed in Ritual -> **Apprentice toggle** |
| b | `findings.create_from` (global), `scry.bytes` | taken |
| c | terminal's own Copy | **unusable** (decision in `keymap.default.toml:55-60`) |
| d | would collapse to `ctrl+d` Drop | **banned** |
| e | `render.toggle` (global), `transmuter.encode_as` | taken |
| f | would collapse to `ctrl+f` Find (was Forward until 2026-12-21) | **banned** |
| g | `findings.show` (global) | taken |
| h | `proxy.show_history` (global), `transmuter.hash` | taken |
| i | `proxy.show_intercept` (global) | taken |
| j | `jobs.show` (global) | taken |
| k | `fix_content_length` (Proxy/Recast), `ritual.cancel`, `transmuter.decode_as` | taken, three contexts |
| l | `app.redraw` (global; 2026-11-30, was `editor.toggle_line_numbers`) | taken everywhere |
| m | `ritual.pause` (Ritual) | free globally; shadowed in Ritual -> **Canary** |
| n | `editor.toggle_wrap`, `jobs.toggle_wrap` | taken in editors |
| o | `oast.show` (global) | taken |
| p | `app.palette` | **reserved** |
| q | collapses to `ctrl+q` Quit | **banned** |
| r | `recast.switch_to` (global) | **reserved** |
| s | `transmuter.smart_decode` (Transmuter) | free globally; shadowed in Transmuter -> **Scanner** |
| t | `transmuter.send_to` (global), 4 contextual | taken |
| u | `ritual.auto_points` | free globally; shadowed in Ritual |
| v | terminal's own Paste | **unusable** |
| w | `proxy.show_websockets` (global), `scry.words` | taken |
| x | `ritual.clear_points` (Ritual; destructive) | free globally; **do not** use (shadowing a destructive Ritual action) |
| y | `oast.copy_payload` (global), `oast.insert_payload` | taken |
| z | `editor.redo` (k) in editors | free outside editors only |

Resolution: new global go-to chords take the letters whose only other use is a
**single non-destructive contextual action with an Alt fallback that still
works** (s Transmuter smart-decode, m Ritual pause, a Ritual add-point). Same
pattern as `transmuter.send_to` shadowing today (`keymap.default.toml:98-104`).
Every shadowed case below names the way out.

---

## 3. Proposed additions

> **BUILT (M6, 2026-11-14):** `scanner.show` (`ctrl+shift+s`/`alt+shift+s`), `insertion.toggle`
> (`f9`/`alt+g`), the `[insertion]` modal context (`next`/`prev`/`line_next`/`line_prev`/`open`/
> `quick_scan`/`mark`/`clear_marks` + runtime `insertion.scan`/`mouse.insertion_point`) and the
> `[scanner]` context (`open`/`cancel` (asks first)/`clear_finished`/`view_next`/`view_prev`).
> `line_next`/`line_prev` added in the M6 UX+QA fix round. `apprentice.*`, `canary.insert`,
> `graph`, Recast binding, `mark_class`/`canary` and the mark→scan-all / `scan_all` rows are
> **not** built (later milestones); `m`/`x` mark/clear but the multi-point scan runner is deferred.

### 3.1 Global (work from every tool; chords pass the text-entry stop)

| id | primary | fallback | shadowed by (inner wins) | way out when shadowed |
|---|---|---|---|---|
| `scanner.show` Go to Scanner | `ctrl+shift+s` (k) | `alt+shift+s` | `transmuter.smart_decode` in Transmuter | `alt+shift+s` works there (smart decode's fallback is `alt+s`, a different chord); tab bar; status chip. `keymap.default.toml:137` already says "alt+shift+s is kept for Scanner" but **nothing binds it**: this closes that stale reservation. |
| `canary.show` Go to Canary | `ctrl+shift+m` (k) | `alt+shift+m` | `ritual.pause` in Ritual | `alt+shift+m`, tab bar, status chip. Mnemonic: *m*arker. Legacy `ctrl+shift+m` arrives as Enter (already true for `ritual.pause`), unreachable without kitty, so the Alt fallback is the legacy path. |
| `apprentice.toggle` Open/hide the Apprentice window (built in AP2) | `ctrl+shift+a` (k) | `alt+shift+a` | `ritual.add_point` in Ritual | `alt+shift+a`, status chip, rail block. Legacy collapse = `ctrl+a` (select all in editors): harmless. |
| `apprentice.halt` Halt Apprentice | `shift+f9` | `f21` (**AP2 adds it**; the keymap binds only `shift+f9` today) | none | **Always reachable**: a regression test must resolve `apprentice.halt` through **every** context chain (incl. palette, menu, dialogs). Some terminals (rxvt, Linux console) report Shift+F9 as F21, so both are bound. Mouse: Halt button, status chip. Halt is idempotent and never asks. |
| `insertion.toggle` Reveal / leave insertion points | `f9` | `alt+g` | none | Legacy-safe (F-keys arrive everywhere). Mouse: hold Ctrl over a request pane, `Points` chip. See section 4 for why not a Ctrl chord. |

Palette-only (no default chord, like `oast.new_client`, `scry.swap`):
`target.show_graph` Show graph, `scanner.new` is `n` in-pane, `canary.insert`
Insert Canary (see gap in 5.2), `apprentice.zoom`, `apprentice.tier` (never
chorded: widening privileges must not be a keystroke away; Settings only).

### 3.2 `[insertion]` (new context; **modal**, active only while insertion mode is on)

Chain while active: `insertion > <tool> > global` (`Editor` is swapped out).
**Not** a text-entry context, so `?`, `esc`, bare letters fall through
normally; typing does nothing (buffer read-only meanwhile).

| id | key(s) | note |
|---|---|---|
| `insertion.next` / `insertion.prev` | `tab`, `right`, `l` / `backtab`, `left`, `h` | document order |
| `insertion.line_next` / `line_prev` | `down`,`j` / `up`,`k` | nearest point on the next/previous line |
| `insertion.open` | `enter`, `space` | opens the dropdown at the point (menu rules) |
| `insertion.quick_scan` | `s` | repeat the last scan row on the hot point (or all marked) |
| `insertion.scan_all` | `shift+s` | every point, default checks; confirm dialog, scope-checked |
| `insertion.mark` | `m` | toggle mark; `shift+click` by mouse |
| `insertion.mark_class` | `a` | mark all points sharing the hot point's context label |
| `insertion.clear_marks` | `x` | |
| `insertion.canary` | `c` | replace hot value with the armed Canary (editable hosts only; one undo step) |
| `pivot.open` | `.` | pivot popup on the hot point |
| leave | `esc` (`nav.cancel`) and `f9` | `esc` is global Cancel routed to leave-mode first |
| dropdown rows | `1`-`9` pick, letter jumps (menu behaviour) | menu context |

### 3.3 `[scanner]` (Scanner tab; lists, so bare keys are safe like `[history]`)

| id | key | note |
|---|---|---|
| `scanner.open` | `enter` | issue/task detail |
| `scanner.new` | `n` | scan the selected/pasted request (form, confirm, scope check) |
| `scanner.pause_toggle` | `p` | same key as `logger.pause_toggle` |
| `scanner.cancel` | `delete` | asks (Cancel default; Del again or `y`) |
| `scanner.rerun` | `r` | scope re-checked |
| `scanner.false_positive` | `f` | toggles status; not a destructive key |
| `scanner.view_next` / `view_prev` | `ctrl+shift+.` / `ctrl+shift+,` (k) | fallback `alt+right` / `alt+left`; steps Request / Response / Evidence / Calibration (the tool's main sequence, `interaction.md` section 3) |
| `scanner.filter.clear`, sort | `x`, `s` / `shift+s` | as `[history]` |
| existing globals apply | `findings.create_from`, `recast.send_to`, `ritual.send_to`, `pivot.open` (`.`) | |

### 3.4 `[canary]` (Canary tab)

`[canary]` = tool; `[canary_list]` (tokens) and `[canary_hits]` (hit table)
inherit `list`; `[canary_forms]` = the toggle strip.

| id | context | key | note |
|---|---|---|---|
| `canary.new` | list | `n` | creates, copies token, arms it |
| `canary.copy` | list | `y` | yank token (bare `y` is safe in lists; global yank is `ctrl+shift+y` for Oracle) |
| `canary.toggle_active` | list | `space` | |
| `canary.rename` | list | `f2` | as tab/rule rename |
| `canary.delete` | list | `delete` | asks |
| `canary.form.toggle.1`..`.9`, `canary.form.all` | forms, hits | `1`-`9`, `0` | live re-filter of the hit table |
| `canary.form.add_chain` | forms | `a` | chain picker; kicks the retroactive sweep |
| `canary.hits.source` | hits | `t` | cycle source filter (all, proxy, recast, ritual, scanner, apprentice, browser DOM: the sightings, BX7), same letter as `websockets.direction` |
| `canary.hit.open` | hits | `enter` | show the hit in the detail pane, on its side, scrolled to the token (UA2) |
| `canary.hit.show_in_traffic` | hits, detail | — (menu row) | show the hit's exchange in Traffic › all, selected, on the hit's side with the token marked (UA2, CANARY-03) |
| `canary.view_next` / `prev` | tool | `ctrl+shift+.` / `,` | request / response of the hit; fallback `alt+right` / `left` |
| `canary.filter.clear` | hits | `x` | |
| `canary.pair` | list | — (menu row; §3.11 suggests `o`) | pair the selected canary with an Oracle payload (BX7, `hexglass.md` §10.7) |
| `pivot.open` | all | `.` | |

Not bound on purpose: `g` (it is `nav.top` in `[list]`), `d` (reads as Drop).

### 3.5 `[apprentice]` (window and lens; AP0, 2026-11-18)

> Replaces the drawer table (the proposal below was only partly built: M10/M11
> shipped `note_accept/discard/delete`, `zoom`, `send_approve/deny`, `toggle`,
> `halt`, `start`, `start_tier2`). Full behaviour: `docs/ux/apprentice.md` section 8.

**The window must not inherit the active tool's context** (unchanged, C11): its
chain is `text_input > apprentice_prompt > apprentice > global` (prompt focus) or
`apprentice > global` (card focus). A drawer that inherited `[ritual]` would let
`ctrl+enter` start an attack from the prompt. Every existing chord stays; the new
ones are additions. Contexts: `[apprentice]` (window card + lens detail; holds
every existing bare key), `[apprentice_prompt]` (the text field), `[apprentice_inbox]`
(lens list, inherits `[list]`).

| id | context | key | note |
|---|---|---|---|
| `apprentice.send` | prompt | `enter` | newline `shift+enter` / `alt+enter`; AP6 |
| `apprentice.stop` | window | `esc` while an answer runs | otherwise `esc` hides; AP6 |
| `apprentice.zoom` ("Open the Apprentice lens") | `[apprentice]` | `z`; **`alt+z`** | `z` is text in the prompt, so `alt+z` is the prompt's way in; hint `M-z open` |
| `apprentice.recipe_import` | `[apprentice]` | `i` | opens the Import confirm |
| `apprentice.recipe_copy` | `[apprentice]` | `c` | the whole share string (mock C's `y copy` reads `c copy`: `y` stays approve) |
| `apprentice.recipe_transmuter` | `[apprentice]` | `o` | |
| `apprentice.note_accept` / `note_discard` / `note_delete` | `[apprentice]` | `a` / `d` / `x` | `d` / `x` now act on any finished handoff; `enter` runs the filled button (Accept on a note) |
| `apprentice.send_approve` / `send_deny` | `[apprentice]` | `y` / `n` | only on the **focused** pending card; never a chord, never on the prompt |
| `apprentice.button_next` / `prev` | `[apprentice]` | `right`,`l` / `left`,`h` | |
| `apprentice.open` | `[apprentice_inbox]` | `enter` | shell ladder |
| `apprentice.peek` | `[apprentice_inbox]` | `v` | under 100 cells |
| `apprentice.view_next` / `prev` | lens | `ctrl+shift+.` `,` ; `alt+right` `left` | the tool's one sequence |
| `apprentice.show` | none | palette, `Space a`, rail | Go to the lens |
| `apprentice.clear_finished` | none | palette | asks first |
| `nav.cancel` | window | `esc` | stops an answer, else hides (hide denies pending sends); **does not halt** |
| `apprentice.halt` | global | `shift+f9`, `f21` | see 3.1 |

Dropped from the old proposal: `apprentice.focus_prompt` (`i`: now Import; `Tab`
moves focus), `apprentice.approve/reject/inspect` (shipped as `send_approve/deny`),
`apprentice.pause_toggle` (no pause exists). `Tab`/`Shift+Tab` are `focus.next/prev`.

### 3.6 `[graph]` (Target > Graph)

| id | key | note |
|---|---|---|
| `target.graph.stand` | `enter` | re-centre on the selected node |
| `target.graph.back` / `forward` | `ctrl+shift+,` / `ctrl+shift+.` (k); fallback `alt+left` / `alt+right` | breadcrumb trail |
| `target.graph.open` | `o` | open the object in its own tab |
| `target.graph.filter.clear`, `nav.search` | `x`, `/` | |
| `pivot.open` | `.` | |

Facet focus uses `tab`/`backtab` (focus chain), no new chord.

### 3.7 `[recast]` additions (binding and send modes; gated on the send-plan primitive)

| id | key | note |
|---|---|---|
| `recast.cast_group` | `shift+f5` (also `f18`) | casts the bound group in its send mode; `ctrl+space`/`f5` stay **single cast**. Not `ctrl+shift+space`: it collapses to `ctrl+space` = Cast request, a banned collapse. |
| `recast.bind_toggle`, `recast.send_mode` | none | **[Q0] superseded** by the group chip and `[ Group… ]` dialog (`recast.md` §B); not built under these ids |
| race confirmation | n/a | **[Q0] superseded:** no extra confirm (the button reads `Cast group · at once · N`); the scope confirm of a group cast applies to every mode (`recast.md` §B.6) |

### 3.8 Pivot

`pivot.open` = **`.`** in list and read-only contexts (`list`, `history`,
`sitemap`, `services`, `finding_list`, `canary_*`, `scanner`, `graph`,
`insertion`) and the first section of `nav.context_menu` everywhere. Not bound
in `editor`/`text_input` (where `.` is text); there the context-menu key
(`shift+f10` / `menu` / `alt+m`) or insertion mode is the path.

### 3.9 Lens shell: Space menu, peek (U0, 2026-11-18)

> **[Q0, 2026-11-18] Read every `F8` below as `Alt+;`.** The Phase Q brief
> puts the mode menu on `f8` (acceptance 4), `Ctrl+G` now opens the
> navigation menu from every context (§3.10), and `Alt+;` stays the Space
> menu's way in from text entry. The pinned hint in an editor, a text field
> and where a local `Space` wins reads `M-; menu`, not `F8 menu`. This
> contradicts the U0 decision the user confirmed; see the Q0 report.

**What the Space menu is, and is not.** The 2026-11-08 "no leader, no
sequences" rule stays for everything else. The Space menu is a *visible modal
overlay*, not a key sequence: pressing its chord opens a menu drawn above the
status line (`shell.md` L11) that lists every letter; one letter runs one
visible row; `Esc` closes it. It lives in a new `[leader]` context (an overlay
`Overlay::Space`, chain `[leader]` plus `[global]`: it follows the
`Context::Insertion` idea of swapping the chain in `AppState::chain()`, but
like `[menu]` it drops the tool contexts altogether, so an unmapped key is
ignored and never reaches the pane underneath). Letters are rebindable,
every row is an `Action` and appears in the palette and help as `Space t`.
There is no timeout and no hidden state: a chord that opens nothing visible is
not allowed.

| id | default | context | note |
|---|---|---|---|
| `leader.open` (Open Space menu) | `space` | `[list]` (so every list-like context) | opens it; bare `space` is blocked by the text-entry stop in `editor`, `text_input`, `palette` |
| `leader.open` | `alt+;` (**`f8` moved to `shell.mode_menu`, §3.10**) | `[global]` | **works in every context, text entry included** |
| `leader.<row>` | letters of mock 7 | `[leader]` | Go `t h m f o j`, Act `r i s d x y`, Find `/ ; . g`, App `b , ? q` (defaults) |
| `shell.rail_toggle` | none | palette, Space ▸ App, the button on the panel's edge | collapse / restore the left panel |
| `shell.rail_wider`, `shell.rail_narrower`, `shell.rail_width_reset` (LEFTBAR) | none | palette, a drag of the panel's edge; `layout.pane_grow` / `layout.pane_shrink` while the panel has the keys | the left panel's width, the same in every view |
| `traffic.peek` (Peek / close peek) | `v` | `[history]`, `[websockets]`, Logger's context | same chord in `proxy`, `all`, `sockets` |

**Chord for text-entry contexts: ~~`F8`, fallback `Alt+;`~~ [U0]; `Alt+;` alone since Q0 (`F8` is the mode menu, §3.10).** Constraints
and how they resolve: every `Ctrl+Shift+letter` is spent (§2); a kitty-only
chord cannot be the only way (legacy terminals collapse it); an `Alt` chord
alone is fragile (Caps Lock pairs, macOS Option, window managers). `F8`
arrives on every terminal, collapses onto nothing, and is free in the shipped
map (`f1` help, `f2` rename, `f3` find reserved, `f4` Ritual start, `f5` cast,
`f6` render cycle, `f9` insertion points, `shift+f9` halt, modified `f11`
pane resize, `shift+f10` context menu; `f10`/`f12` are terminal-owned, C18).
`Alt+;` is the fallback for keyboards where F-keys need `Fn` or are media
keys, as the Alt fallbacks elsewhere (no kitty needed, unused today). `Space`
is the same action in non-text contexts. Not chosen: `Ctrl+Space` (Cast
request in Recast, and taken by input methods), `Ctrl+Shift+Space` (collapses
to Cast request, C15), `Alt+Space` (window-manager menu), `F7` (also
proposed by `cauldron.md`, see C23).

**Where bare `Space` does *not* open the menu (a local binding wins; `F8`
works there).** Innermost context wins, so: `[scope]` (`target.rule.toggle`),
`[service_urls]` (`target.urls.mark`), `[settings_fields]`
(`settings.toggle`), `[canary_list]` (`canary.toggle_active`), `[insertion]`
(`insertion.open`; the modal mode also refuses `F8`: one modal at a time), the
dialog checkbox (a dialog is an overlay: no Space menu while any overlay is
open), and every text-entry context (a focused editor, read-only ones
included, text fields, the palette, help). Contexts that do not inherit
`[list]` (the Messages panel, the Apprentice drawer) do not bind bare `Space`.
**The pinned hint** is `<first deliverable, unshadowed chord> menu`: `Space
menu` in a plain list, `F8 menu` in all the contexts above (hint rule 2 of
`shell.md` §4: the first chord of the chain that is deliverable and not
shadowed). Help shows the shadowed `Space` as a `↳` aside. Tests: the chord
resolves to `leader.open` in every chain listed; `F8` is not bound elsewhere;
`[leader]` letters do not collide with each other.

**Peek key: `v`, not `p` [U0].** The mocks say `p peek`, but `p` is
`logger.pause_toggle` (and `alt+p`) in Logger, which is the Traffic lens's
`all` view, plus `oast.filter.payload` and `target.urls.prev_new`. All stay.
`v` is free in `[history]`, `[websockets]`, `[logger]` and `[list]` and means
"view", so one chord opens the peek in all three Traffic views; the status
hint reads `v peek` / `v close peek` and the mocks' `p peek` reads `v peek`.
It is bound once per Traffic context (or inherited from a shared parent) and a
test asserts it resolves to `traffic.peek` in `proxy`, `all` and `sockets`.
The user confirmed `v` on 2026-11-18; `logger.pause_toggle` keeps `p`
(`shell.md` L17).

### 3.10 Phase Q: quick menus, modes, Recast, scanner (Q0, 2026-11-18)

Brief: `docs/design/lens-shell-additions.md`. Specs: `shell.md` L18–L25,
`recast.md` §A–§D, `menu-layout.md` §5.1, `tour.md`, `onboarding.md` §6.

**3.10.1 The remap.**

| id | default | context | note |
|---|---|---|---|
| `shell.go_menu` (Open navigation menu) | **`ctrl+g`**, `ctrl+shift+g` | `[global]` | opens in every context, text entry included. `ctrl+g` first so the hint reads `^G go to` everywhere. Without kitty `ctrl+shift+g` arrives as `ctrl+g`: the **same action** (C3 holds, C34) |
| `findings.show` | ~~`ctrl+shift+g`~~ **none**, `alt+shift+f` until U7 | `[global]` | Findings is the letter `f` in the menu; the palette keeps `Go to Findings` |
| `shell.mode_menu` (Open mode menu) | `f8` | `[global]` | `f8` then `i` = insertion points; `f9` still direct (C35) |
| `leader.open` | `space` (`[list]`), `alt+;` (`[global]`) | | `f8` removed from it (§3.9 note) |

**3.10.2 What U7 frees.** The brief's default 2: the other go-to chords keep
working until U7 flips the default shell, then are unbound by default and stay
as palette actions and menu rows. In the order of the brief's table (primary /
fallback):

| action | primary | fallback | what unbinding it also settles |
|---|---|---|---|
| `recast.switch_to` | `ctrl+shift+r` | `alt+shift+r` | **recommended to keep** (Needs the user's decision): reserved 2026-11-08, and the menu's `r` is "Recast, **new** item" |
| `proxy.show_intercept` | `ctrl+shift+i` | `alt+shift+i` | legacy collapse onto `Tab` (C4) stops being a trap |
| `proxy.show_history` | `ctrl+shift+h` | `alt+shift+h` | `transmuter.hash` keeps its own `ctrl+shift+h` unshadowed |
| `proxy.show_websockets` | `ctrl+shift+w` | `alt+shift+w` | `scry.words` unshadowed |
| `oast.show` | `ctrl+shift+o` | `alt+shift+c` | `alt+shift+c` was a Caps-Lock pair of `oast.copy_payload`'s `alt+c` |
| `canary.show` | `ctrl+shift+m` | `alt+shift+m` | retires C6 and the `ritual.pause` shadow; C8's `alt+m` pair |
| `scanner.show` | `ctrl+shift+s` | `alt+shift+s` | retires C5 and the `smart_decode` shadow; C8's `alt+s` pair |
| `jobs.show` | `ctrl+shift+j` | `alt+shift+j` | none |
| (`findings.show`) | (`ctrl+shift+g` at Q1) | `alt+shift+f` | the ninth; leaves with the eight at U7 |

That is eight chords freed at U7 (seven if `ctrl+shift+r` stays), plus
`ctrl+shift+g`'s old meaning at Q1. **Nothing new is bound to the freed
chords in Q**; they stay reserved (a regression test lists them) so a user's
own `keymap.toml` can take them and nothing collides. Until U7 the actions
keep working and the menu rows carry the same actions.

**[U7, 2026-11-20; ST0] Not unbound yet, waiting for the user.** These nine
chords are still bound; toasts and empty states name them live (e.g.
`Alt+Shift+C shows it`, `Alt+Shift+H Traffic › proxy`). With one shell
since ST0 the options are (a) unbind them (those texts re-record) or (c)
keep them. `recast.switch_to` stays either way. See `shell.md` L26.

**3.10.3 New contexts** (each one a `Context` variant; `Context::ALL`
grows by ten, `name()`, the TOML parser and the help generator follow the
C21 pattern; `legacy.rs` needs no row): `[go_menu]`, `[mode_menu]`
(quick menus: the row action ids bound to letters), `[mark_rows]`,
`[resize]` (modes: not text entry, innermost, `AppState::chain()` swaps text
entry out as for `[insertion]`), `[rail]` (U5/U6 merge, built: `list > rail` while the rail has focus; it binds only `leader.open` = `space`; lens only, so the classic help leaves it out), `[cast_settings]` (Q4, built; list-like, not text entry; its two dialogs
use `[text_input]` over it instead of the planned `[cast_settings_edit]` and
`[transmute_picker]`),
`[group_dialog]`, `[rerun_form]` (forms: Tab order, text fields inside),
`[tutorial]` and `[tip]` (bound only while a tutorial Look step, a card, a tip or a first-visit tour is on screen). `[leader]` exists
(U6).

**3.10.4 New keys.**

| id | default | context | note |
|---|---|---|---|
| `lens.traffic` `t` · `lens.held` `h` · `lens.map` `m` · `findings.show` `f` · `lens.signals` `s` · `lens.jobs` `j` · `apprentice.show` `a` · `recast.switch_to` `r` · Ritual (`tab.select.4`) `i` · Transmuter `u` · Scry `c` · `settings.show` `e` · Extensions `x` · `bench.open.1`…`.9` `1`…`9` | letters | `[go_menu]` | the same ids as the palette; letters rebindable; help section `Go to menu`. Classic letters (tools): Dashboard `d`, Proxy `p`, Logger `g`, Target `t`, Scanner `s`, Findings `f`, Oracle `o`, Canary `n`, Tools `l` |
| `insertion.toggle` `i` · `mode.mark_rows` `m` · `mode.resize` `r` · `proxy.intercept_toggle` `t` | letters | `[mode_menu]` | `insertion.toggle` still `f9`, `alt+g` in `[global]`; `ctrl+t` for intercept |
| `mark.toggle` `space` · `mark.all` `a` · `mark.clear` `c` · `mark.act` `enter`, `.` · leave `esc` | | `[mark_rows]` | modal; movement falls through to the list |
| `resize.left/right/up/down` `left/right/up/down`, `h/l/k/j` (`shift+`: 8 cells) · `resize.next` `tab`, `backtab` · `resize.turn` `o` · `resize.reset` `0` · leave `esc` | | `[resize]` | the F11 family stays (C41) |
| `recast.cast_group` | `shift+f5`, `f18` | `[recast]` | reserved in §3.7; unchanged |
| `recast.group_dialog` | `ctrl+f5` | `[recast]` | `[ Group… ]`; terminals send it everywhere; palette |
| `recast.group_mode_menu` | none | palette, the chip | |
| `recast.history_select.N` | none | runtime, the attempts strip | palette-exempt like `RecastSelectTab` |
| `cast_settings.toggle` | `shift+f7`, `f19` | `[global]` | works from the editor (modified F-keys are ignored by it); `f19` is what rxvt-style terminals send for `shift+f7` (C14 pattern) |
| `cast_settings.edit_decoded` `e` · `cast_settings.transmute` `t` · `cast_settings.copy_decoded` `y` · `cast_settings.row_next/row_prev` `down/up`, `j/k` · `cast_settings.activate` `enter` · `cast_settings.view_next/view_prev` `right/left`, `l/h` · `cast_settings.view_selection/request/response/options` `1` `2` `3` `4` · `cast_settings.back` `esc` · `cast_settings.apply` `ctrl+enter`, `alt+enter` · `cast_settings.http_version`, `cast_settings.follow_redirects`, `recast.follow_redirect`, `cast_settings.edit_value` (what `enter` does on a value row) none | | `[cast_settings]` (built Q4) | bare letters are safe: the pane is not text entry; **the editor has no chord for these** (palette, buttons, right-click menu, or focus Cast Settings with `Tab`) |
| `scanner.rerun` | `r` | `[scanner]` | scope re-checked; reserved in §3.3 |
| `scanner.rerun_edit` (Rerun with changes…) | `shift+r` | `[scanner]` | the form; `r` / `R` pair as `s` / `S` sort |
| `scanner.open_traffic` | `t` | `[scanner]` | the task's requests in Traffic (`scan:<id>` filter) |
| `scanner.cancel` · `scanner.clear_finished` · `scanner.open` · `pivot.open` | `delete` · `x` · `enter` · `.` | `[scanner]` | unchanged (§3.3) |
| `tutorial.start` (renamed from `tour.start`, 2026-11-18) | none | palette, help, Settings, menus | `tour.md`; chords: §3.11 |
| `scanner.open_late`, `scanner.open_oracle` (SC3, `scanner-oast.md` §8) | **not chosen** | toast / status chip click, evidence row click, palette, row menu | no chord suggested |
| `tutorial.next` / `back` / `skip` / `show_me` / `take_back` / `map` / `practice` / `reset`, `project.example`, `tip.ok`, `tip.dismiss_forever`, `terminal.choose` | **not chosen** | `[tutorial]`, `[tip]`, palette, menus | provisional, §3.11 |

**3.10.5 Hints.** `^G go to` and `F8 mode` follow the pane's two highest tool
hints and are dropped only before `^P palette` and `Space menu` (which stay
pinned) and ahead of `^Q quit`. `F9 points` appears where it applies. Mock 3's
line (`^Space cast · ^G go to · F8 mode · F9 points · Esc back · Space menu`)
is the Recast request pane when focus is a non-text pane; in the editor the
last item reads `M-; menu`.


### 3.11 Provisional defaults awaiting the user's keymap layout decision (2026-11-18)

**Rule (user decision 2026-11-18):** "just use placeholders for the actions and
let me decide later on default keymap layout." No spec invents a chord any more:
every doc names the **action** (`{action.id}` in user-facing text); the user
settles the whole default layout in **one pass**. This table is that pass's
worklist: every new action id from Phases U, AP, Q and the tutorial, the chord
the brief or an earlier spec *suggested* (if any), the known conflicts, and the
default, which for every row is **to be decided by the user**. Chords already in
`keymap.default.toml` (shipped) are not listed; they keep working until the user
changes them. Nothing here is built under a final key.

| Action id(s) | Suggested chord (source) | Known conflicts and notes | Default |
|---|---|---|---|
| `replay.identity_from`, `replay.show`, `replay.send`, `replay.stop`, `replay.toggle`, `replay.reveal`, `replay.open`, `replay.mark`, `replay.compare`, `replay.identity_new`, `replay.identity_delete` (BK 1.1, `replay-as.md`; `mouse.replay_field`, `mouse.replay_save`, `mouse.table_sort`, `mouse.table_column` are clicks, not bindable) | `replay.send`: `ctrl+space`, the chord that casts in Recast (its question stays); the rest none (Enter, Tab, Down, the buttons and the palette reach them) | `replay.as` has `alt+y` (section 1); `ctrl+space` is in `[replay]`, the view's own context | **decided by the user**: `alt+y` for `replay.as`, no letter in the go-to menu (2026-12-30); `ctrl+space` for `replay.send` (2026-12-31) |
| `nav.jump` (JUMP, `jump.md`: a label on every place on screen; `mouse.jump_letter`, `mouse.jump_land`, `mouse.jump_press`, `mouse.jump_end` are the mode's own, not bindable) | suggested: `f3`, `alt+j` | Bound in no other context. A legacy terminal with Caps Lock on sends `alt+shift+j` (Go to Jobs); kitty tells them apart. macOS needs "Use Option as Meta key"; some window managers take `alt`. Does not pass a message editor in vim mode, by design. Also in the palette, and `jump to…` in the Space menu (no letter: `[leader]` has used all 26; `'` is free there) | **`alt+j`: decided by the user 2026-12-30** |
| `tag.edit` (TAGS, `proxy-history.md` §20: tag the selected request, marked rows, attempt or Map entity); `tag.list`, `tag.rename`, `tag.delete` (menus and palette, no chord needed; `tag.pick` and `tag.show` are not bindable) | `#` in lists (`[list]`) | was bound nowhere; it is what a tag is written with. In editors and fields it stays text: there the menus, Space and the palette tag. A user's own `#` binding wins over it, in the same table and further out | **decided by the user 2026-12-30** |
| `jobs.host_next`, `jobs.host_prev`, `jobs.next_running`, `jobs.places` (JB, `jobs.md` §12: the next and previous host's jobs, the next running job on any host, the places back on the left bar; `mouse.jobs_host`, `mouse.jobs_hosts_down` / `_up`, `mouse.jobs_go_job`, `mouse.jobs_go_scan`, `mouse.jobs_go_result` are clicks, not bindable) | `]` / `[` for the hosts, `.` for next running, in the Jobs view only | **Not bound.** All four are in the palette and have a button; `shell.rail_focus` reaches the hosts page. Check `.` against the pivot menu before taking it | user |
| `traffic.page`, `traffic.places`, `history.all_hosts`, `history.host_menu`, `history.filter.marked`, `history.filter.noted`, `history.column.size_bar`, `history.derived` (TRAFFIC-A, `proxy-history.md` §19: Traffic's page on the left bar; `history.host` and `traffic.page_scroll_down`, `traffic.page_scroll_up` are a click and the wheel, not bindable) | none suggested for the switches; `history.host_menu`: one plain letter in `[history]` | **Not bound.** Reached by the page's rows and buttons, the header menu, `Tab` or `shell.rail_focus` into the page, and the palette. Context `[history]` | to be decided by the user |
| `messages.show` (`no-dashboard.md`: this session's errors and warnings), `waiting.show`, `waiting.findings`, `waiting.signals`, `waiting.jobs`, `waiting.back` (what waits in a project opened again); `messages.show_log`, `messages.copy`, `messages.close`, `waiting.close` | none suggested; the menus' letters for `messages.show`: `d` in the navigation menu, `l` in the Space menu (the Dashboard's) | **Not bound** outside the menus. The status line's button, the words of the line, the palette. `tab.select.1`, the Dashboard's id, reads as `messages.show` | letters shipped as provisional; to be decided by the user |
| `shares.open`, `shares.close`, `shares.up`, `shares.relist`, `shares.download`, `shares.copy_path`, `shares.show.all` / `.changed` / `.interesting` / `.not_opened` (MAP-SRC, `map.md` §32: the file browser of a listed share; `mouse.shares_select`, `mouse.shares_crumb`, `mouse.shares_parent`, `mouse.shares_find` are clicks, not bindable) | the prototype drew `r` for Re-list and `s` for Download… in the browser; `c` or the `message.copy_url` chord for Copy path | **Not bound.** In the browser `nav.confirm` / `target.expand` open, `target.collapse` / `nav.cancel` go up and back, `find.open` / `nav.search` find (all shipped chords). `r` is `target.run_action` in `[services]`, which the browser's chain inherits, so `r` for Re-list needs its own context or a different letter; `s` is free there. Shipped unbound: the verbs' buttons, the chips, the palette | to be decided by the user |
| `map.places`, `map.hosts`, `map.kind.http` / `.smb` / `.ssh` / `.database` / `.mail` / `.remote` / `.other`, `map.seen.all` / `.visited` / `.found`, `map.insertion_points` (MAP-E2, `map.md` §31: the Map's hosts page on the left bar, the kind checklist, the visited/found chips, the insertion points of a path's newest request; `mouse.map_select_row` and `mouse.map_hosts_scroll_down`, `mouse.map_hosts_scroll_up` are not bindable) | none suggested for the page and the chips (their buttons, the palette; `shell.rail_focus` reaches the page). `map.insertion_points`: a letter in `[map_tree]` if it is used often (`p` is free there) | **Not bound.** No new default chord ships | to be decided by the user |
| `edit_command.apply`, `edit_command.once`, `edit_command.reset_field`, `edit_command.reset_all`, `edit_command.next_group`, `edit_command.prev_group`, `edit_command.fold_group`, `edit_command.focus_raw`, `edit_command.cancel` (playtest G2: the typed Edit command dialog, `map.md` §26; the `mouse.edit_command_*` click targets are not bindable) | none suggested | **Not bound.** In the dialog `Tab`/`Shift+Tab`/`↑`/`↓` move, `Space` ticks or opens a choice, `←`/`→` cycle a choice, `Esc` cancels, `Enter` in Raw arguments saves, and on a button or checkbox the buttons' letters `r` `s` `o` `c` press them (built in, like every dialog's). Request: chords for save, once and the group walk. Context `[target]` | to be decided by the user |
| `proxy.forward` alternate; `find.next`, `find.prev`, `find.replace`, `find.replace_all`, `find.mode`, `find.case`, `find.selection`, `find.recipe` (F5, `message-views.md` §3) | `f5` as the alternate of `ctrl+space` for Forward (the alternate `recast.cast` has; input methods often take `ctrl+space`); `f3` / `shift+f3` for next / previous match outside the field (Kate's pair) | **Not bound.** `f5` is `oast.poll_now` in `[oracle]` (another chain) and Cast in `[recast]`; `f3` is free in `[global]`. In the open bar `Enter` / `Shift+Enter` walk the matches and `Enter` in the replace field replaces (built in). Contexts `[proxy]`, `[global]` | to be decided by the user |
| `editor.delete_line` (playtest K3: delete the caret's line with its line end; with a selection every line it touches; one undo step) | `ctrl+k` (the user's request, playtest 2026-12) | **BOUND to `ctrl+k`** (user's explicit decision 2026-12, `feat/editor-vim-mode`). `ctrl+k` has no live binding in `[editor]` or `[global]` (the collision check passed). Two accepted caveats: (1) `cauldron.md` reserves `ctrl+k` for `cauldron.selection`, but Cauldron is **Phase N, not yet built** — when it lands it must pick another chord (e.g. `f6` only, or `shift+f7`; see C1). (2) Without the kitty protocol `ctrl+shift+k` arrives as `ctrl+k`, and that chord is `editor.fix_content_length` in Recast/Intercept and `ritual.cancel` in Ritual; inside those editors a legacy terminal reads the collapsed chord as Delete line, so those actions ship `alt+k` fallbacks. One-line fields read `ctrl+k` as kill-to-end before the keymap (unaffected). Also the editor's context menu (`Delete line`) and the palette. Context `[editor]` | **`ctrl+k`** (user decision 2026-12; reversible) |
| `editor.mode_toggle` — the in-app editor **mode switch** (the user's design 2026-12-24, `editor-vim.md` §4/§6): one chord flips the editor HEXE ⇄ Vim and **works from both modes**; throwing it is the opt-in. `editor.vim_normal` (`Esc` → Normal, inside Vim), `editor.vim_insert` (`i a A I o O`) are sub-mode verbs | **`f7` (chosen by the user 2026-12-24).** Free in `[editor]`, `[global]`, `[recast]`, `[proxy]`, `[ritual]` (`keymap.default.toml` keeps plain `f7`–`f12` free; `config/keymap.rs` tests assert `f7` unbound); not a vim key; not text in any mode; universal. Alternates the user may add instead: `ctrl+\` (vim's own to-Normal prefix; control byte, raw mode clears `ISIG`), `f12`, or `alt+\` (Alt needs Option-as-Meta on macOS) | Because the switch is a real `[editor]` binding, the dispatcher resolves it **before** any key reaches the editor, so it fires in HEXE mode and every vim sub-mode (Insert included) — no per-key arbitration. In Vim mode the active mode **owns all** the editor's keys (vim's Ctrl-chords mean the vim thing, e.g. `Ctrl+R` = redo); HEXE verbs are reached only by palette / Space menu / menu / mouse / the switch (no allow-list, decision F). The per-keystroke vim grammar (`dd`, `dw`, `v`, `/`…) is interpreter-internal, not individual bindings (static help group). `vim_normal` is bound to `Esc` only in `[editor_vim]`, a closed context: below it only the switch, the palette, the Space menu, the context menu, help, `focus.next` / `focus.prev` and the Apprentice halt resolve (`editor-vim.md` §6). Contexts `[editor]` / `[editor_vim]` | **Built, bound to `f7`** (2026-12-28, VIM); `esc` → `editor.vim_normal` in `[editor_vim]` |
| `editor.open_line` / `editor.open_line_above` (vim `o`/`O`: insert an empty line below/above + caret, one undo step), `editor.join_line` (vim `J`: join the next line onto this one), `editor.delete_to_eol` (vim `D`: delete from the caret to the line end) — plain editor conveniences, useful with or without vim | none shipped (the user's call) | **Built, not bound** (VIM). `Category::Editor`, in the editor menu (Edit line) and the palette (`editor-vim.md` §5). Free `[editor]` chord candidates are scarce (every `ctrl`+letter and `ctrl+shift`+letter the editor chain touches is taken or a legacy collapse; `alt+enter` is a candidate for `open_line`). Context `[editor]` | to be decided by the user |
| `jobs.find_next`, `jobs.find_prev`, `jobs.find_close` (playtest F2: walk and close the find field of Jobs › Output / Results); `nav.search` in `[jobs]` | the three: none (in the field `Enter`, `↓` / `↑`, `Esc`; the `‹` `›` `×` buttons; the pane's menu; palette). `nav.search`: `/`, the chord it has in `[list]`, so the lower pane answers it too | request: a pair of chords for next / previous match outside the field (the editor's find pair if it gets one) | to be decided by the user |
| `jobs.run_from_here` (playtest F3: run an ffuf job again from the folder of the found URL under the Results cursor) | none (the Results row menu; palette) | request: none needed (a menu row); a chord if it is used often | to be decided by the user |
| `recast.tabs_focus`, `recast.search`, `recast.search_clear`, `recast.places`, `recast.tabs_show`, `recast.hit_next`, `recast.hit_prev` (2026-12-21 redesign, feedback F6/F7/F9/F14: the Recast tab list on the left bar, its history search and the walk through highlighted hits; `mouse.recast_result`, `mouse.recast_tabs_up` / `_down` are the click and the wheel, not bindable) | none shipped. Suggestions: `recast.search` `ctrl+shift+f` (kitty) with `alt+/` as the fallback; `recast.hit_next` / `recast.hit_prev` `f3` / `shift+f3` (the find pair, shared with the message panes' find bar when it lands); `recast.tabs_focus` none | **Not bound.** The list is in the Tab order (`focus.next` / `focus.prev`), inside it the `[list]` keys walk the tabs and `nav.search` (`/`) goes to the search box; in the box `↓` / `↑` walk the results, `Enter` opens, `Esc` clears then leaves. `ctrl+shift+f` needs the kitty protocol; `f3` is free in `[recast]` and `[editor]`. `recast.md` §H; contexts `[recast]`, palette | to be decided by the user |
| `recast.method_menu` (playtest K1: open the method picker of the shown request; `mouse.recast_method` rows are not bindable) | none suggested | **Not bound.** Shipped unbound: the bar's method button, the request menu's `Change method` row and the palette. Request: one chord in `[recast]` for the picker. Context `[recast]` | to be decided by the user |
| `recast.make_variable` (QA-CAP-3: a `{{name}}` that came with the request becomes the user's variable) | none suggested | **Not bound.** Shipped unbound: the note on the request's rule, the request menu and the palette; it is rare. Context `[recast]` | to be decided by the user |
| `view.pretty` (P-DE-8: JSON and XML bodies indented, a view; again: raw) and `cast_settings.edit_value` (P-DE-13: edit the value of the row under the cursor) | none suggested | **Not bound.** `view.pretty`: the rule's `pretty` switch item, the pane menu and the palette; one chord for the view switch family would cover it. `cast_settings.edit_value`: `enter` on the row does it | to be decided by the user |
| `view.decoded` (playtest E6: the response's decoded view, content coding undone; again: raw. `mouse.response_decoded` is the switch item, not bindable) | none suggested | **Not bound.** Shipped unbound like `view.raw` and `view.hex`: the response rule's `decoded` switch item and the palette. Request: one chord for the view switch family. Context `[proxy]`, `[logger]`, `[recast]` | to be decided by the user |
| `oast.edit_response`, `oast.save_response`, `oast.reset_response`, `oast.reload_response` (K10, `signals.md` §12: what an Oracle link answers; the last three act in its form) | none suggested for the first, the button and the token's menu are enough; `ctrl+s` for `oast.save_response`, as `findings.save` has it in its fields | **Not bound.** Context `[oracle]`. In the form `Enter` types a line break in Headers and Body, so a chord that saves from there is the one that would help; `Tab` to `Save` works without it. `ctrl+s` is free in `[oracle]`, `[editor]` and `[text_input]` | to be decided by the user |
| `save.response`, `save.response_headers`, `save.response_body`, `save.response_body_decoded` and the four `save.request…` (playtest E7: save a part of the shown exchange to a file; opens the path prompt) | none suggested | **Not bound.** Shipped unbound: the message panes' `Save to file ▸` menu and the palette. Request: at most one chord, for `save.response_body_decoded` or for a save menu. Context `[proxy]`, `[logger]`, `[recast]` | to be decided by the user |
| `editor.select_all` in `[jobs]` (playtest A5: select all of Jobs › Output / Results); `message.copy_url` on a Jobs result row (F1) | `ctrl+a` (the chord the action has in `[editor]`); `message.copy_url` none | no new action id; `ctrl+a` is free in `[jobs]`, `[list]` and `[global]`. Shift+arrows extend the selection as in the editor (built in, not rebindable). `recast.send_to` / `ritual.send_to` / `editor.copy` keep their global chords; `jobs.md` "Selectable output and result rows" | `ctrl+a` shipped as provisional; to be decided by the user |
| `traffic.layout_next`, `traffic.layout_auto`, `traffic.layout_side`, `traffic.layout_bottom` (playtest E3: the Traffic layout; next walks auto → side → bottom; saved as `[ui] traffic_layout`) | none suggested (a chord for `traffic.layout_next` only, if any) | **Not bound.** Shipped unbound: the palette, Settings › Display › Traffic layout, and the `Split "Traffic layout"` node's actions. `proxy-history.md` §14; contexts `[global]`, palette | to be decided by the user |
| `recast.layout_next`, `recast.layout_auto`, `recast.layout_side`, `recast.layout_stacked` (playtest E3: the Recast layout; next walks auto → side → stacked; saved as `[ui] recast_layout`) | none suggested (`layout.split_toggle` already turns Recast to the other fixed layout) | **Not bound.** Shipped unbound: the palette, Settings › Display › Recast layout, and the `Split "Request \| Response"` node's actions. `recast.md` §2.1; contexts `[global]`, palette | to be decided by the user |
| `message.switch`, `message.request`, `message.response` and `recast.layout_single` (PT042-A P14: which of a request and its response is shown where only one fits) | `message.switch`: `f7` (free) | **Not bound.** Shipped unbound: the switch in the pane's rule, `Tab`, the palette. `message-views.md` §4; contexts `[recast]`, `[proxy]`, `[logger]` | to be decided by the user |
| `field.expand` (PT042-A P12/P13: the focused one-line text field in a larger editor) | `f3` in `[text_input]` (free everywhere since find moved to `ctrl+f`) | **Not bound.** Shipped unbound: a double click on the field, the palette. `line-input.md` §9; context `[text_input]` | to be decided by the user |
| `proxy.intercept_update_content_length` (user request 2026-12-15: turn the `Content-Length` update of an edited held message on forward on or off; saved as `[proxy] intercept_update_content_length`) | none suggested | **Not bound.** Shipped unbound: Settings › Proxy › Update length on forward (keyboard and mouse) and the palette. `intercept.md` §15; contexts `[global]`, palette | to be decided by the user |
| `proxy.discard_edit` (throw away an edit the browser no longer waits for); `proxy.forward_kind` (forward the held messages of the shown kind); `proxy.drop_kind` (drop them); `proxy.let_pass` (let the shown kind pass, or stop it again); `proxy.let_pass_wider` (menu: its folder, host or method); `proxy.passes` (menu: what passes by itself); `proxy.stop_response` (hold the response to the shown request); `proxy.undo_edit` (put the shown message back as it came); `proxy.show_before` (show it as it came); `proxy.stop_new` (stop kinds not chosen yet, or let them pass); `proxy.stop_static` (stop static files, or let them pass); `proxy.intercept_ws` (stop socket messages both ways); `proxy.held_places` (the places on the left bar); `proxy.held_kinds` (the held kinds on the left bar) (Held, layout Kinds, 2026-12-22) | `proxy.forward_kind`: `ctrl+shift+space` beside Forward; `proxy.let_pass`: `p` in the lists; the rest none | **Not bound.** Shipped unbound: the buttons, `This kind ▸` in the message menu, the palette. `intercept.md` §4; contexts `[global]`, `[proxy]` | to be decided by the user |
| `history.filter.hide_list` (playtest B8) | none | turns Proxy history's hide list (`[proxy] history_hide`) off and on for the session; the `assets` chip by mouse, the palette row by key, `history.filter.clear` (shipped: `x`) turns it off with the rest. Like the other `history.filter.*` toggles it ships without a chord. `proxy-history.md` §13; contexts `[history]`, palette | to be decided by the user |
| `history.filter.reset` (playtest B8 review) | none | *Reset history filters (as the view opens)*: clears the user's own filters and applies Proxy history's hide list again (the tutorial's chapters restore with it); over the Logger the same as `history.filter.clear`. Contexts `[history]`, palette | to be decided by the user |
| `history.filter.since`, `history.filter.last`, `history.filter.complete` (playtest E2 / E9 phase 1; the proposal's `filter.last_toggle` and `filter.complete` under the existing `history.filter.*` names); `history.filter.complete_with` is the completion row's click, not bindable | none (the proposal suggests `Tab` for completion: built as the filter field's own `focus.next`, like the save prompt's path completion) | `since` / `last` toggle `since:5m` / `last:500` in the filter text: Space menu Find rows `last 5 minutes` / `newest 500` (no free `[leader]` letter), palette, chips while set. `complete` completes the half-typed field name at the filter's caret (palette; `Tab` in the field). `proxy-history.md` §15; contexts `[history]`, palette | to be decided by the user |
| `canary.pair` (BX7: pair the selected canary with an Oracle payload, `canary.toml` `oast`; the field takes an id or a host) | `o` in `[canary_list]` (BX7, `hexglass.md` §10.7: o for Oracle) | **Not bound.** `o` is free in `[canary_list]` and `[list]`. Shipped unbound: the token row's menu `Pair with Oracle payload…` and the palette. The `browser DOM` view of sightings is one more step of `canary.hits.source` (`t`), no new id. Context `[canary_list]` | to be decided by the user |
| `insertion.structural` (SC4) | none | jumps between value points and the Structural strip (`insertion-structural.md`); `insertion.next`/`prev` also reach it. Context `[insertion]` | to be decided |
| `insertion.inside`, `insertion.inside_points`, `insertion.send_to_ritual`, `insertion.add_to_ritual` (SC7) | none | `inside` jumps between the other points and the Inside strip (`insertion-layered.md` §2); `insertion.next`/`prev` also reach it; `inside_points` is the strip label's menu; the Ritual pair are the layered point's dropdown rows. Context `[insertion]` | to be decided |
| `scanner.evidence_diff`, `scanner.params_forget` (SC5) | none | diff of a pair's b response against a (Issue detail viewer); forget this project's remembered scan parameters (palette row, confirm). `scanner-params.md`; contexts `[scanner]`, palette | to be decided |
| `leader.open` (Space menu) | `space` (`[list]`), `alt+;` (`[global]`) (U0/Q0) | bare `space` already local in `[scope]`, `[service_urls]`, `[settings_fields]`, `[canary_list]`, `[insertion]` (C24); Option-as-Meta caveat for `alt+;` (C36) | to be decided by the user |
| `leader.<row>` letters (Go `t h m f o j`, Act `r i s d x y`, Find `/ ; . g`, App `b , ? q`) | mock 7 (U0) | differ from the navigation menu's letters on purpose (`shell.md` L24) | to be decided by the user |
| `traffic.peek` | **`v`** (user-confirmed 2026-11-18, `shell.md` L17) | the brief's `p` is `logger.pause_toggle`, `oast.filter.payload`, `target.urls.prev_new`; `v` is free in `[history]`, `[websockets]`, `[logger]`, `[list]`. **Built [U4]:** bound in `[history]` (Proxy history and the Logger both inherit it) and `[websockets]`, marked `# provisional` in `keymap.default.toml` | `v` (user-confirmed; still listed so the layout pass sees it) |
| `view.brief`, `view.raw`, `view.hex` (view switches, U4) | none (palette `View: brief` …, the rule's switch items by mouse) | the focused message pane: a request's `brief  raw  hex`, a response's `raw  hex` (UA2; its `render` is the existing `render.show`) | to be decided by the user |
| `shell.rail_toggle`, `shell.rail_focus` (U5: Tab reaches the rail too), `lens.traffic/held/map/signals/jobs`, `apprentice.show`, `recast.go_new`, `ritual.go_new` | none, or menu letters `t h m f s j a u c e x` (Q0); `r`/`i` now go to Recast/Ritual without a new item, `*.go_new` are palette-only (user decision 2026-11-27) | menu letters are in `[go_menu]`; `findings.show` gave up `ctrl+shift+g` | to be decided by the user |
| `shell.go_menu` (navigation menu) | `ctrl+g`, `ctrl+shift+g` (Q brief) | `ctrl+g` is the legacy collapse of `ctrl+shift+g` (same action, C34); Zellij's lock key; the old `[keymap] leader = "ctrl+g"` option | to be decided by the user |
| `shell.mode_menu` | `f8` (Q brief, acceptance 4) | **double-booked**: U0 gave `f8` to the Space menu in text entry (now `alt+;`); `cauldron.md` proposes `f8` for `cauldron.view_cycle` (C23, C35) | to be decided by the user |
| `insertion.toggle` and the `[insertion]` keys | `f9`, `alt+g` (M6) | `ctrl+g` was never free (C34 history) | `f9`, `alt+g` as shipped |
| `mode.mark_rows`, `mode.resize`, `mark.*` (`space`, `a`, `c`, `enter`), `resize.*` | menu letters `m`/`r`; `space` marks (Q0) | `space` vs `target.rule.toggle`, `canary.toggle_active`, `leader.open` (C37) | to be decided by the user |
| `scanner.issue_expand` / `scanner.issue_collapse` (SC2) | none (tree convention: `right` / `left`; `scanner-issues.md` §8) | `right`/`left` in `[scanner]` are free in lists but `left` is `scanner.go_parent` for a child row only; Space menu row; palette | to be decided by the user |
| `scanner.source_next`, `scanner.source_all` / `_active` / `_passive`, `scanner.clear_passive`, `scanner.passive_sweep_cancel` (SC2) | none | `a`/`p` in `[scanner]` would shadow `scanner.mark` neighbours and `logger.pause_toggle` habits; palette and the title click are the paths until chosen | to be decided by the user |
| `scanner.open_late`, `scanner.open_oracle` (SC3, `scanner-oast.md` §8) | none | none suggested: the late toast, the issue row menu and the palette reach them | to be decided by the user |
| `layout.pane_grow/pane_shrink/split_toggle` | `shift+f11` / `ctrl+f11` / `ctrl+shift+f11` (shipped) | `f11` is terminal full-screen on some (C18) | as shipped |
| `mode.layout` (the Resize panes mode grown; `mode.resize` kept as a palette alias), `layout.focus_next/focus_prev`, `layout.size`, `layout.move`, `layout.step_left/right/up/down`, `layout.even`, `layout.reset_split`, `layout.undo`, `layout.columns` (PL0, `panels.md` section 5) | none; the shipped `[resize]` keys (arrows/`hjkl`, `Tab`, `o`, `0`, `Esc`) carry over to Size; Mode menu letter open | `[layout_mode]` context in front of `[resize]`; `0`/`o`/`Tab` already `[resize]`'s | to be decided by the user |
| `layout.swap_next/swap_prev`, `layout.deck_join`, `layout.deck_leave`, `layout.deck_next/deck_prev`, `layout.reset_pane`, `layout.reset_view`, `layout.reset_all` (PL0, `panels.md` section 5) | none (palette, rule/gutter context menus, Settings rows) | `deck_next/prev` name the existing deck switch; `reset_view`/`reset_all` ask first, Cancel default | to be decided by the user |
| `settings.section.<id>` (23: Settings › Sections letters, 2026-11-20; `settings.section.scope`, SCOPE-MAN 2026-12-06, has **no** letter: none is free) | `q p b d m c e r l a s o f t w u h n v x z y i` in section order (Problems … Files; `q h v x z` are no letter of their names and draw before them) | `j k g G / .` are `[list]`'s and win; `h`/`l`/`v` are values/reveal only in `[settings_fields]` (a different pane); `# provisional` in `keymap.default.toml` | to be decided by the user |
| `bench.open.1`…`.9` | `1`…`9` in `[go_menu]` (Q0) | a user's `tab.select.N` (C19, C46) | to be decided by the user |
| `recast.cast_group`, `recast.group_dialog`, `recast.group_mode_menu`, `recast.group_rename`, `recast.group_delete`, `recast.group_marked`, `recast.history_select.N` | `shift+f5`/`f17`, `ctrl+f5`, none ×4, none (Q0; **shipped by Q3 as these provisional defaults**, `# provisional` in `keymap.default.toml`; Q0's `f18` was a slip: legacy terminals send `f17` for `shift+f5`) | `ctrl+shift+space` collapses to Cast (C15, C39) | to be decided by the user |
| `cast_settings.toggle`, `cast_settings.edit_decoded`, `.transmute`, `.copy_decoded`, `.row_*`, `.view_*`, `.activate`, `.back`, `.apply`; `.http_version`, `.follow_redirects`, `recast.follow_redirect` | `shift+f7`/`f19`; `e` `t` `y`, arrows/`hjkl`, `1`–`4`, `enter`, `esc`, `ctrl+enter`/`alt+enter` in `[cast_settings]`; the last three unbound (Q4, built) | `cauldron.md` proposed `shift+f7` for selection (C38); plain `f7` proposed there for `cauldron.show` | to be decided by the user |
| `scanner.rerun`, `scanner.rerun_edit`, `scanner.open_traffic` | `r`, `shift+r`, `t` in `[scanner]` (Q0; **shipped by Q5 as these provisional defaults**, marked `# provisional` in `keymap.default.toml`) | `t` vs `canary.hits.source` (other context only); `scanner.go_parent` has no key (palette, menu) | to be decided by the user |
| `scan.quick_cast` (Quick Cast: the one fuzz menu for the selected span, or the caret, of a request: saved Casts, then the checks for its context, then New Cast from file… / New Cast…; P0.1 selection verb, merged with QC1/QC2 — QC1's provisional `ctrl+f9` / `alt+q` for the never-shipped `cast.quick` were dropped) | none; Space menu letter `z` in `[leader]` (**shipped by P0.1 as this provisional default**, `# provisional` in `keymap.default.toml`) | no letter of the Space row `cast a check…` (was `quick cast…`) is free in the Space menu, so `z` draws before the name (`w` is `map.show_in_traffic`); also in every request editor's menu except Intercept's (24-row fit, as Send to Scry) and the palette; the menu's rows `cast.run` (a saved Cast) / `cast.scan` (a check) / `cast.form` (form clicks) are runtime, never bound; `cast.from_file` / `cast.new` have no chord (palette, the menu's last rows) | to be decided by the user |
| `scry.anchor`, `scry.compare`, `scry.clear_anchor`, `scanner.mark` (Scry, SCRY1/SCRY2; §3.9) | `shift+f12`, `ctrl+f12`, none, `m` | the F12 pair is free in every chain on the lens line (keymap tests); `scanner.mark` lost QC's provisional `space` because `space` is the Space menu in `[scanner]` (U6); **QC3 gives it `m`** in `[scanner]` (as `ritual.mark` in `[results]` and `insertion.mark` in `[insertion]`; `# provisional`), plus the row menu and palette; the Recast response menu and the status chip reach anchor / compare by mouse | to be decided by the user |
| `ritual.mark`, `ritual.compare_baseline`, `ritual.outlier_next`, `ritual.outlier_prev` (QC3 results view, `ritual.md` §8.2) | `m`, `b`, `o`, `shift+o` in `[results]` (**shipped by QC3 as these provisional defaults**, `# provisional`) | bare letters are safe in `[results]` (`[list]` binds `j k g G / .`, `[results]` `s S x i space`); not `space` (the Space menu); `b` is `scry_overlay.mode` only inside the Scry overlay (`[scry_overlay]`, another context); the sort / filter additions (`ritual.sort.words` / `.lines` / `.diff` / `.signal`, `ritual.filter.differs` / `.reflected` / `.outliers`) have no chord (palette, header, chips, `Filter ▸`) | to be decided by the user |
| `ritual.outline` (keys to the attack's outline), `ritual.places` (the left bar back to the places), `ritual.tab_menu` (the attacks as a menu), `ritual.filter.menu` (P10, `ritual.md` §4, §8) | suggestions only, nothing bound: none for the outline (`Tab` reaches it; `ctrl+shift+o` is Oracle, `alt+o` never reaches the app) and the places; `shift+f4` for the menu, as `recast.tab_menu`; `f` in `[results]` | mouse, palette and Space menu reach all four |
| `pipe.to_shell` (Pipe to shell command…: the selection, else the whole message, to a command's stdin; P0.4 selection verb) | none; Space menu letter `v` in `[leader]` (**shipped by P0.4 as this provisional default**, `# provisional` in `keymap.default.toml`) | `p` is `graph.pivot_open` in the Space menu, so `v` draws before the name; the prompt reads `enter` (run) and `esc` (cancel, also while the command runs); the result dialog's buttons are `t` To Transmuter, `c` Copy, `r` Replace (the selection) | to be decided by the user |
| `vars.set_from_selection` (Set variable from selection…: the selected text becomes a project variable; P0.2 selection verb), `vars.show` (Variables…: the variables that apply to the focused request, by scope; `r` reloads the files) | none (**shipped by P0.2 unbound**: the palette; `Set variable…` is also in every editor menu's `Selection ▸` submenu, beside `Pipe to shell…`; `vars.show` is the Space menu App group's `variables…` row since the P0.2 fix round, **with no letter**: all 26 letters are taken in `[leader]` in both shells, so it runs by click or arrows + `enter` until the user assigns one) | every Space-menu letter is taken; the name prompt reads `enter` (set) and `esc` (cancel); the Variables view's `[ Close ]` is the default (`enter`), `r` reloads and re-opens it | to be decided by the user |
| `hooks.show` (Hooks…: the loaded pre-send and post-receive hooks in run order, each a toggle row; P0.3), `hooks.reload` (Reload hooks: re-reads both `hooks.toml` files; also the menu's last row) | none (**shipped by P0.3 unbound**: the palette; `hooks.show` is the Space menu App group's `hooks…` row, **with no letter**, like `variables…`) | every Space-menu letter is taken; in the menu `enter` or a click toggles the highlighted hook and the menu re-opens on that row, `esc` closes; `hooks.toggle` is the menu's row action (a runtime payload, never bound, not in the palette). **P0.5 script hooks add no action:** a script hook is a row of the same menu, and `hooks.reload` recompiles scripts | to be decided by the user |
| `apprentice.toggle`, `apprentice.halt` | `ctrl+shift+a` / `alt+shift+a`; `shift+f9` / `f21` (AP) | halt must resolve in every chain (guard test) | as shipped |
| `apprentice.*` window and lens keys (`send_approve` `y`, `send_deny` `n`, `note_accept/discard/delete` `a` `d` `x`, `open` `enter`, `peek` `v`, `view_next/prev`, `recipe_transmuter` `o`, `clear_finished`, `start_tier2`) | §3.5 (AP0) | C31–C33. **Built [AP3]** under these suggestions, marked `# provisional`: `[apprentice_inbox]` (`apprentice_inbox > list > apprentice`; the detail's card `apprentice_inbox > apprentice`) binds `apprentice.open` `enter` (shadows `nav.confirm` there, intended; in the detail it runs the filled button), `apprentice.peek` `v`, `apprentice.view_next/prev` `ctrl+shift+.`/`,` + `alt+right`/`left`; the card keys come from `[apprentice]`; `apprentice.show` (Go to Apprentice) and `apprentice.view.inbox/thread/activity/cage` have no chord (navigation menu `a`, rail, palette, context line) | to be decided by the user |
| `apprentice.thread_next` / `thread_prev`, `new_task`, `task_close`, `thread_delete`, `new_main_thread`, `view.memory`, `memory_revert`, `memory_delete`, `memory_wipe` (AP6 threads and memory) | `docs/ux/apprentice.md` §7.2 | **Built [AP6]**, marked `# provisional`: `[apprentice]` binds `thread_next`/`thread_prev` `ctrl+shift+pagedown`/`ctrl+shift+pageup` (`ctrl+pagedown` is `tab.next`); the rest palette only; in the lens `memory` view up/down pick a file, `apprentice.button_next/prev` (right/left) a version, `apprentice.note_delete` (`x`) deletes and `enter` reverts a kept version (both ask first); the status line names them from the live keymap (`older` / `newer` / `revert` / `delete`, AP6 fix round); on a shown memory proposal (the card's `[ View whole ]`, `mouse.apprentice_memory_proposal`) `enter` opens its card and `esc` goes back to the files; no new chord | to be decided by the user |
| `apprentice.observe_toggle` (pause / resume the observer, or ask the remote observation consent), `recast.title_restore` (undo an Apprentice tab title) (AP6 §15, §17) | none | **Built [AP6]**, marked `# provisional`: palette rows; the observer's badge on the lens context line runs `apprentice.observe_toggle` by click, the Recast tab menu has `Restore automatic title`; no chord | to be decided by the user |
| `apprentice.send`, `apprentice.newline`, `apprentice.history_prev` / `history_next` (the prompt line, AP6) | `enter`, `shift+enter` / `alt+enter`, `up` / `down` in `[apprentice_prompt]` (**shipped by AP6 as these provisional defaults**; the context now sits in front of `text_input`: `apprentice_prompt > text_input > apprentice > global`) | `shift+enter` is plain `enter` on terminals without the kitty protocol (`alt+enter` is the fallback); `up`/`down` walk the session's prompts, not the rows of a wrapped prompt | to be decided by the user |
| `apprentice.stop`, `apprentice.about_menu`, `apprentice.attach_selection` / `attach_request` / `attach_nothing` (AP6) | none: `esc` stops a running answer (then hides), `[ Stop ]` and the `about` line by mouse, the palette | `esc` stays `nav.cancel`; the window decides stop-or-hide | to be decided by the user |
| RT1 send throttle (the `Delay` / `Jitter` rows in Ritual's Options form and the Scanner's Rerun form) | **none — no new action id or chord.** The two rows are edited with each form's existing field keys: digits type the value, `Backspace` / `Delete` clear, `←` / `→` and `↑` / `↓` step by 50 ms, `Tab` / `Shift+Tab` move between rows (all built in, not rebindable). Ritual's Delay cycles its number like the other Options rows. | behaviour of the field role, not a feature chord (rule 12); nothing to bind | n/a |
| The Tier-3 run panel, context `[apprentice_run]` (AT9 fix round, 2026-11-26; chain `apprentice_run > global`, never `[apprentice]`; a typed `message>` / `goal>` line is `text_input > global`): `apprentice.tier3_approve` / `tier3_deny`, `tier3_deny_all`, `tier3_allow_always`, `tier3_start`, `tier3_pause` / `tier3_resume`, `tier3_stop`, `tier3_message`, `tier3_inject_goal`, `tier3_clear_goals`, `tier3_cancel_item`, `tier3_sel_next` / `tier3_sel_prev`, `tier3_tab_next` / `tier3_tab_prev`, `apprentice.zoom` | **shipped as placeholders so every control has a keyboard path:** `y` / `n` (what the rows' `[y]` `[n]` show), `shift+n`, `shift+a`, `s`, `p` / `r`, `shift+s`, `m`, `g`, `shift+g`, `x`, `down`,`j` / `up`,`k`, `right`,`l` / `left`,`h` (and `tab` / `shift+tab` through `focus.next` / `focus.prev`), `z`,`alt+z` | one-letter keys are safe only because the panel is modal and has its own context; `s` starts a run in one key (Start still refuses without a queued goal, a configured endpoint, `allow_remote` for a remote one and this session's consent); `shift+a` is deliberately apart from `y`; `shift+<letter>` needs no kitty protocol. `apprentice.tier3_show` (open the panel), `tier3_approve_all`, `tier3_detail` (read the selected parked request in full; `enter` reaches it through `nav.confirm`, added 2026-11-27), `tier3_clear_rules` (drop allow always, added 2026-11-27), `tier3_submit`, `tier3_compose_cancel` and the six `apprentice.tier3.<view>` rows have **no chord** (palette, mouse; `enter` / `esc` in the typed line are `nav.confirm` / `nav.cancel`) | to be decided by the user |
| Transmuter recipe view (TX-T8, `transmuter-recipe.md` §7.2): `transmuter.show_recipe` / `show_panels`, `transmuter.recipe.*` (`add_op`, `edit_arg`, `arg_done`, `arg_revert`, `arg_format`, `arg_reveal`, `arg_random`, `move_up`/`move_down`, `toggle_step`, `delete_step`, `duplicate_step`, `next_error`, `next_refused`, `preview_step`, `branch_next`/`branch_prev`, `bake`, `auto_bake`, `cancel`, `undo`/`redo`, `new`, `open`, `save`, `save_as`, `details`, `share`, `import`, `export`, `reload_library`, `from_panels`, `output_view`, `copy_output`, `use_output`, `clear_input`, `op_help`, `on_selection`; TX-SHELF: `favourite`, `places`) | suggested, all **unshipped**: in `[transmuter_steps]` (a list, bare keys safe) `enter` edit_arg, `space` toggle_step, `delete` delete_step, `shift+up`/`shift+down` + `shift+k`/`shift+j` move, `a` add_op, `p` preview_step, `[`/`]` branch_prev/next, `e` next_error, `i` op_help, `f` favourite; in `[transmuter_recipe]` `ctrl+z`/`ctrl+y` undo/redo, `ctrl+s` save, `ctrl+o` open, `ctrl+n` new, `ctrl+enter` bake; in `[transmuter_args]` `enter` arg_done, `esc` arg_revert, `ctrl+f` arg_format; the rest palette, menus and mouse | `space` vs `leader.open` (the Space menu is bare `space` in list contexts; `[transmuter_steps]` would shadow it there, C37 pattern); `ctrl+f` is Find in `[global]` since 2026-12-21 (`[transmuter_args]` would shadow it in the form); `ctrl+enter` collapses to `enter` without kitty (bake would read as arg_done in the form: give an alternate); `p` vs nothing in `[list]`; `e` vs nothing; `[transmuter]` is not on the recipe chain, so its `ctrl+shift+*` panel chords do not reach the recipe view; never `ctrl+shift+l` (redraw) or `alt+l` (line numbers) | to be decided by the user |
| `tutorial.start`, `tutorial.map`, `tutorial.practice`, `tutorial.reset`, `example.open` / `example.close` (the spec's `project.example`; built by Q7 as `example.*`, the approved note's names) | none (palette, menus); **Q7 ships provisional `[go_menu]` letters** `k` (Start the tutorial) and `w` (Open example project) and `y` (Close example project), drawn as a key cell before the name since no letter of either name is free in both shells' menu rows | the nav menu's `Learn` rows need letters | to be decided by the user |
| `tutorial.next`, `tutorial.back`, `tutorial.skip`, `tutorial.show_me`, `tutorial.take_back` | the brief gives `Enter` for Look steps | `[tutorial]` is on the chain only during a step; C44 | to be decided by the user |
| `tip.ok`, `tip.dismiss_forever` | the brief suggests **`f3`** for the latter | **`f3`/`shift+f3` are reserved for editor find** (C17, `CLAUDE.md` resize bullet); bound only in `[tip]` while a tip is up; `shift+f7`/`f19` are `cast_settings.toggle` | to be decided by the user |
| `browser.launch`, `browser.close`, `browser.reset_profile`, `browser.show` (HEXE's browser, Q10) | none proposed for a chord. **Built [playtest B4, 2026-12-13]:** `browser.launch` is a lettered row of the navigation menu, `[go_menu]` **`v`** (`# provisional`; drawn as a key cell before the name, like the `Learn` rows, since every letter of `HEXE's browser` is another row's in one of the two shells' menus), and a button of the tutorial's last card and of the walkthrough's certificate and proxy steps (there also the bare key `b`, like `c` copy). The others stay palette and help only | category Proxy; the Tools strip's `[ Close ]` is mouse-reachable. **Open: a chord for `browser.launch` outside the menu** (the user said it gets a key; none was proposed here and none is free without a decision: every `ctrl+shift` letter is taken or collapses to a bound `ctrl` key) | to be decided by the user |
| `dialog.expand_group` (BX3, `browser.md` "Hexglass flags as one group") | **`x`**, the dialog's own key (not a keymap chord): only a dialog with a group of flags takes it, and its key line says `x flags`; a click on the token does the same | palette (anywhere else it says what it does) | to be decided by the user: whether `x` becomes a `[dialog]` chord |
| `glass.menu`, `glass.intercept`, `glass.recast`, `glass.scope` (`[browser]`), `glass.row.*` (`[browser_menu]`) (BX3, `hexglass.md` §3) | the design's own: `alt+g/t/r/a` and the menu letters `t h m f s j a r i n d p w e` (user-confirmed, design §13.2) | remote contexts: keys of HEXE's browser, listed in help ("HEXE's browser") and the palette with `(in the browser)`, not runnable in the TUI | decided (design §13.2) |
| `glass.row.replay`, `glass.row.login`, `glass.row.tag` (BX9, `hexglass.md` §11) | `y` (as `alt+y` is `replay.as`), `l`, `g`; free in the menu besides: `b c k o q u v x z` and the digits | remote context, as above. No Chrome shortcut: Chrome suggests at most four and all four are taken; one can be set by hand in `chrome://extensions/shortcuts` only for commands the manifest declares, and BX9 declares none | **decided by the user 2026-12-31** |
| (no new id) BX4 `hexglass.md` §5: `Alt+T` now flips intercept and `Alt+A` opens Add to scope's choice (same `glass.intercept` / `glass.scope`); the D9 choice is picked with digits `1`–`9`, arrows, Enter, Esc back | none in the TUI: the digits are the popup's own keys (like its letters), not a keymap context; the scope question in HEXE is a `Dialog` with Enter / Esc and the buttons, no accelerators | no conflict (popup only) | not a keymap decision |
| (no new id) BX5 `hexglass.md` §8: `Alt+R` (`glass.recast`) now sends the page's request to Recast at once; the popup's Recast `r` / Ritual `i` rows and the context menu's Send items are live | none in the TUI (the letters and Chrome key were chosen in BX3) | no conflict | not a keymap decision |
| `terminal.choose` (Your terminal, Q9) | none | reopened from Settings, the palette and help | to be decided by the user |
| `theme.choose` (Your colours, `onboarding.md` §7, 2026-11-28) | none | reopened from Settings › Display, the palette and help's Getting started row | to be decided by the user |
| `setup.open` (Your setup, FIRSTRUN, `first-run.md`; `setup.change`, `setup.use`, `setup.cancel`, `setup.row`, `setup.toggle`, `setup.filter`, `setup.check`, `setup.preview`, `setup.flip` are the card's own controls and clicks, not bindable) | none | **Not bound.** Reopened from the palette (*Your setup: look and scanner*), Settings › Startup's `[ Your setup… ]` and help's Getting started row. In the card the shipped keys do everything: `nav.up` / `nav.down` move, Space changes the focused row (the form's Space, as every checkbox), `focus.next` goes to the checks and the buttons, `nav.search` filters, `nav.confirm` uses, `nav.cancel` goes back or closes | to be decided by the user |
| `findings.create_from` (tutorial ch. 4 uses it) | none (`ctrl+b` is the collapse of `ctrl+shift+b`, deliberately unbound) | the tutorial lights the palette route until a key exists | to be decided by the user |
| `recast.switch_to` and the seven other go-to chords at U7 | `ctrl+shift+r`… (§3.10.2) | recommended to keep `ctrl+shift+r` | to be decided by the user |
| `map.peek` (peek the card of the selected Map row; under 100 cells a peek, at 100+ moves focus tree ⇄ card) | **`v`** (user-confirmed peek key, 2026-11-18; `docs/ux/map.md` §4) | the brief's `p` is `logger.pause_toggle`, `oast.filter.payload`, `target.urls.prev_new`; `v` is free in `[sitemap]`, `[services]`. **Built [U8]:** `v` in `[map_tree]` and `[map_card]`, `# provisional` | `v` (confirmed; listed so the layout pass sees it) |
| `map.show_in_traffic` (these requests in Traffic, for a host, service or endpoint) | `t` (brief mock 9) | `t` is `target.creds.test` in `[credentials]` and `scanner.open_traffic` in `[scanner]` (other contexts only); `t` is Space-menu Go Traffic (`[leader]`, another context). **Built [U8]:** `t` in `[map_tree]` and `[map_card]`, `# provisional` | to be decided by the user |
| `map.back`, `map.forward`, `map.focus_card` (card drill-in trail, focus the card; `Esc` and `Enter` do the first and last today) | none (palette; `nav.cancel` / `nav.confirm` in `[map_card]`) | the Graph view's back/forward had no chord. **Built [U8]:** `map.focus_card` (palette only). **Built [U9]:** `map.back`, `map.forward` (palette only; `Esc` in `[map_card]` goes back one node), the crumbs are hit targets (`mouse.map_crumb`) | to be decided by the user |
| `graph.tag_add`, `graph.tag_remove`, `graph.note_edit` (P5b, `entity-graph.md` §5; **built [EG5b]**, unbound) | none (menu `Edit` group rows, palette, click on the `Tags`/`Note` rows; EG5) | not in the Space menu's Act group (full, L11); the dialogs' own keys (`Esc` cancels, the button letters) are in the dialog context, not global; as built the dialogs read `[text_input]` (letters type) and move with `Tab`/`Shift+Tab`, `↑`/`↓`, `Enter`, `Delete`; `graph.updates_apply` (§5's second row) was not built: question 4 is `live` | to be decided by the user |
| `map.reveal_value` (U9 fix round, QA-2253: show the selected card row's masked values for the session, or mask them again) | none (palette; a click on the row's `click reveals` note does it, `mouse.map_reveal`) | the status line's `reveal` hint and the row's note show the chord once one is bound (`<chord> reveal`); the error state's click is `mouse.map_card_retry` (`nav.confirm` by key) | to be decided by the user |
| `map.copy_cert_name` (playtest I3: copy the selected certificate name of the Map card; with `target.services.copy_hosts_line` and `target.services.copy_hosts_command` it is a row of the name's menu) | none (palette; the name row's menu, `nav.confirm` or a right click on the row) | all three are menu rows and palette actions | to be decided by the user |
| `map.find_subdomains` (playtest I4: open the Run a tool form for subfinder on the selected certificate name's domain; never runs it) | none (palette; the certificate name's menu `Find subdomains of <domain>…`) | request: none; a menu row on a card row is enough | to be decided by the user |
| `map.remove`, `map.restore` (playtest J1: remove the selected host, service or path from the Map, asking first; put the last removal back) | none (palette; the row's menu `Remove from the Map ▸` › `This row…` / `Restore last removal`) | request: one chord for `map.remove` in `[map_tree]`; the dialog's `Y` confirms either way | to be decided by the user |
| `map.remove_matching` (playtest J2: the Remove… form: everything, the filter's entries, by status code, by text or regex over the path, with a live count) | none (palette; the row's menu `Remove from the Map ▸` › `Entries by rule…`) | request: none needed unless `map.remove` gets a chord; then its shifted twin in `[map_tree]` | to be decided by the user |
| `target.import_api`, `target.import_api_response` (OPENAPI: read an API description from a file, or from the selected response) | none (palette; Space menu; the Traffic row's and the issue's menu) | request: none needed; if one is wanted, `shift+i` for `target.import_api` in `[services]` and `[map_tree]`, beside `i` import scan | to be decided by the user |
| `map.restore_removed` (batch 3 fix round: Restore removed entries…, the stored removals listed to lift one or all) | none (palette; the row's menu `Remove from the Map ▸` › `Restore removed entries…`) | none needed | to be decided by the user |
| `target.run_action` in `[map_card]` (Run ▸ from the card; the Next rule's `run ▸` hint) | `r` (the tree's own chord, copied from the live keymap) | none in `[map_card]`/`[list]`. **Built [U9]:** `r` in `[map_card]`, `# provisional` | to be decided by the user |
| Space-menu Act rows for a Map selection (Include, Exclude, Run ▸, Requests in Traffic, Pivot) | none: letters are for the `[leader]` layout | the Act group's `r i c d x y k` are taken by the request verbs; Find `.` is already `graph.pivot_open`. **Built [U8]** with free letters, `# provisional` in `[leader]`: `target.scope.include` `n`, `target.scope.exclude` `u`, `target.run_action` `o`, `map.show_in_traffic` `w` (Pivot stays Find `.`) | to be decided by the user |
| the contexts `[map_tree]`, `[map_card]` (Map under the lens; inherit `[sitemap]`, `[services]`, `[list]`) | n/a | `Enter` is `nav.confirm` (open) there, not the expand toggle it is in classic `[sitemap]`/`[services]`; `docs/ux/map.md` open question 1 (decided 2026-11-20: open). **Built [U8]:** `[map_tree]` binds `leader.open` `space`, `map.peek`, `map.show_in_traffic`; `[map_card]` the same three | `Enter` open (decided) |

| `shell.view_menu` (the shown lens's view menu; UX-01-02, ux-loop iter 1) | the roadmap suggested `f7` with `alt+v` as fallback; **shipped `alt+v` in `[global]`**, `# provisional`; the Space row `views…` has no letter yet (like `variables…`) | plain `f7` **not taken**: plain f7–f12 stay user-free (CLAUDE.md resize bullet; plugin suggestions and keymap tests use `f7` as a free key; `cauldron.md` proposes it for `cauldron.show`, C2); `alt+v` was unbound (the Transmuter note reserves `ctrl+shift+v`, not `alt+v`); Option-as-Meta caveat as every `alt+` chord (C36) | to be decided by the user |
| `shell.findings_menu` (the stats bar's findings menu, lens shell; `lens-shell-bench-statsbar.md` Part 2) | the plan asked for a Space-menu letter; **shipped `alt+o` in `[global]`**, `# provisional`; also the bar's `findings N` (click) and the palette (`Open the findings menu`). In the menu, the new `[findings_menu]` context binds `findings_menu.filter` `f` (provisional) and the `nav.*` keys as `[scry_overlay]` does; `recast.send_to` (`ctrl+r`, global) sends the evidence request | all 26 `[leader]` letters and every `ctrl+shift+letter` are taken; `alt+o` was unbound in every context (`alt+shift+o` stays unused: ESC O is the SS3 prefix, and plain `alt+o` sends ESC o, which is not); Option-as-Meta caveat as every `alt+` chord (C36) | to be decided by the user |
| `list.column_menu` (Columns and sort…: the focused list's header menu by keyboard; UX-01-02) | `shift+f6` (roadmap), **shipped in `[global]`**, `# provisional`; also a row of the Traffic and Findings list menus and the palette | `f6` is `render.cycle` (unmodified; no clash); legacy rxvt terminals send `f16` for `shift+f6` (C14 pattern: add `f16` if the user keeps it); a view with no header toasts `No columns here` | to be decided by the user |
| `signals.return_next` / `signals.return_prev` (step through what came back) | `]` / `[` in the list | Signals (`signals.md` §8). Unbound; the user decides. |
| `signals.request_next` / `signals.request_prev` (step through the requests with this token) | `}` / `{` in the list | As above. Unbound. |
| `oast.copy_payload_custom` (new payload with custom data) | `shift+n` in the list | It lost `n` to `canary.new` in the merged list. Unbound there; the user decides. |
| `signals.focus`, `signals.search`, `signals.places`, `signals.page` | none | `nav.search` and Tab already reach the first two; palette and mouse. |
| `shell.mode_menu` in `[leader]` (Space `modes…`; UX-01-05) | none: the row waits for a free letter (click, or arrows + Enter) | every `[leader]` letter is taken; a digit made help list the mode menu twice | to be decided by the user |
| `findings.note` · `findings.copy_markdown` · `findings.details` · `findings.whole_message` · `findings.show_on_map` · `findings.show_rejected` · `findings.set_severity` · `findings.places` · `findings.list` · `findings.note_keep` · `findings.note_take` (the finding's page, 2026-12-22; `docs/ux/findings.md` §5, §6) | in `[finding_detail]`: `n` note, `y` copy as Markdown, `d` details; in `[finding_list]`: `y` copy; the others none. **All unbound**: buttons, menus and the palette | `n` in `[finding_list]` is New finding, so the note's letter differs between the two; nothing else is taken in these contexts | to be decided by the user |
| `shell.back` (Back to the list: closes an opened exchange; the `‹ back` label; UX-01-03) | none (palette, the label, `Esc` as before) | — | to be decided by the user |
| `recast.tab_menu` (the active Recast tab's menu: rename, duplicate, close, close others, reopen; UX-03-08 #5, ux-loop iter 3) | `shift+f4` (`ux-loop/iter-03/roadmap.md`), **shipped in `[recast]`**, `# provisional`; also the Space menu's `tab…` (letter-less) and the palette | `f4` is `ritual.start` in `[ritual]` only (unmodified; no clash in `[recast]`); legacy rxvt terminals send `f14` for `shift+f4` (C14 pattern: add `f14` if the user keeps it); free in `keymap.default.toml` and in this table | to be decided by the user |
| `settings.open_plugin` (PC2: Settings on a plugin section; one palette row, opens the first section; the Extensions `settings … open` line opens the selected plugin's) | none (`settings.md` §18.12) | none | to be decided by the user |
| `settings.move_up` / `settings.move_down` (PC2: move the selected item in the list editor) | `alt+up` / `alt+down` in `[settings_fields]` (`settings.md` §4.7, §18.12); **bound** as suggested | `[editor]` uses the same chords for expand/shrink selection; never in one chain with `[settings_fields]` | to be decided by the user |
| `extensions.delete_store.project` / `extensions.delete_store.user` (PC2: delete a plugin's stored data, asks first) | none (`settings.md` §18.12) | none | to be decided by the user |
| `plugin.command` (PC3: run a plugin's global command; one runtime palette row per command, the Space menu's `◇ Plugins` group, Extensions rows; never in the static palette list) | none, **ever by default**: bound only by the user, per command, in `[plugincmd-<key>]` (`<key>` = plugin id with `.` as `-`); a plugin's `key` is shown as `suggests F5`, never bound (`plugin-views.md` §12.6) | a chord a built-in `[global]` action has stays the built-in's; the keymap warns at load | the user binds per command |
| `extensions.copy_command_key` (PC3: copy the `[plugincmd-<key>]` lines for the selected command; Extensions menu row and the bind line's click) | none | none | to be decided by the user |
| `extensions.review_access` (PC6: the consent dialog for the ungranted capabilities; `[ Grant… ]`, row menu `Review access…`) | none (`plugin-views.md` §13.13) | none | to be decided by the user |
| `extensions.revoke` (PC6: withdraw the granted capability under the detail cursor; `[ Revoke ]`, row menu `Revoke <capability>`) | none (`plugin-views.md` §13.13) | none | to be decided by the user |
| `extensions.autoload` (PC6: autoload on/off, pinned to the plugin's hash; `[ Turn on ]` / `[ Turn off ]`) | none (`plugin-views.md` §13.13) | none | to be decided by the user |
| `extensions.rescan` (PC6: scan the plugins folder again, no plugin code runs) | none (`plugin-views.md` §13.13) | none | to be decided by the user |

Specs that previously fixed a default (shell, recast, tour) keep their
suggestions as the sources named above; none of them is final.

**Built in Q1 under the suggested chords** (marked `# provisional` in
`keymap.default.toml`, nothing else bound to them): `shell.go_menu`
`ctrl+g`/`ctrl+shift+g`, `shell.mode_menu` `f8`, the `[go_menu]` and
`[mode_menu]` letters, `[mark_rows]` (`space`, `a`, `c`, `enter`/`.`) and
`[resize]` (arrows and `h j k l`, `shift`+arrow as `resize.*_far`, `tab`/`backtab`,
`o`, `0`); `findings.show` keeps only `alt+shift+f`. Palette-only (no chord):
`recast.go_new`, `ritual.go_new`, `extensions.show`, `bench.open.1`…`9` outside
the menu, `mode.mark_rows`, `mode.resize`, `quick_menu.column_next/prev`
(`←`/`→` inside the navigation menu only).

**Built in U6 under provisional chords** (marked `# provisional`):
`leader.open` `alt+;` in `[global]` and bare `space` in the list-like
contexts without a local space (`[history]`, `[websockets]`, `[sitemap]`,
`[services]`, `[credentials]`, `[interactions]`, `[payloads]`, `[results]`,
`[finding_list]`, `[finding_detail]`, `[jobs]`, `[extensions]`,
`[canary_hits]`, `[scanner]`, `[scry]`, `[cast_settings]`; not
`[list]`, which is innermost in the scope / settings-fields / canary chains
and would shadow their space); `[leader]` letters Go `t h m f s j a` (the
navigation menu's), Act `r i c d x y k` (`c` scan points, `k` make a
finding), Find `/ ; . g p`, App `b l e , ? q`; new ids `find.go_to_id`,
`find.search_bodies`, `act.copy_as`, `shell.bench` (palette and `[leader]`
only). `shell.md` L25 "As built (U6)".

#### Match and replace (MR, 2026-12-15, **unbound**: suggestions only)

All shipped unbound (palette, Settings rows and buttons, the `M&R` chip, the
Traffic `[ show original ]` button). Suggestions for the keymap pass:

| Context | Action id | Suggested chord | Note |
|---|---|---|---|
| `[proxy]` (Traffic) | `traffic.show_original` | `o` | Sent ⇄ what the client sent; check `[proxy]` and its children for a clash first. |
| `[global]` | `proxy.rules.open` | — | Palette and the chip are enough. |
| `[global]` | `proxy.rules.pause_all` | `ctrl+alt+m` | A panic switch for rules; check the kitty-protocol table first. |
| `[global]` | `proxy.rules.allow_project` | (none) | Asks to allow the project's waiting proxy rules (MR review); rare, palette only. |
| `[global]` | `settings.section.upstream_proxy` | — | UPSTREAM-PROXY: palette and the `via proxy` chip are enough. |
| `[global]` | `browser.extensions.open` | — | BX-E: palette and the `ext n` chip are enough. |
| `[settings]` | `browser.extension.toggle` | (none) | Space (`settings.toggle`) already does it on the row. |
| `[settings]` | `browser.extension.add` / `.approve` / `.remove` | (none) | Rare; the rows' buttons, Del and the palette reach them. |
| `[settings]` (rule row) | `proxy.rule.add` / `proxy.rule.test` | `a` / `t` | Only on a rule row; the generic `settings.*` keys already edit, toggle, delete and move a row. |

#### Post-ST UI specs (2026-12-19, build after ST5, **unbound**: suggestions only)

New action ids from `apprentice.md` §17 (AP7), `recast.md` §G (D6 UI) and
`plugin-views.md` §14 (PC11 UI). `interaction.md` §8.2 (UA7) and
`transmuter-recipe.md` §17 add no action. Every row ships unbound (palette,
buttons, menu rows); the default is the user's.

| Context | Action id | Suggested chord | Note |
|---|---|---|---|
| lens (`[apprentice]`) | `apprentice.view.conversation` | — | Replaces `apprentice.view.thread` (kept as an alias); reached by `apprentice.view_next/prev`, which already have chords. |
| lens | `apprentice.view.context`, `apprentice.view.run` | — | As above. |
| `[apprentice]` | `apprentice.activity_scope`, `apprentice.context_scope` | — | `this thread` / `all` chips; click or palette. |
| `[map_tree]` under the context view | `apprentice.attach_entity` | `a` | Only on a Touched row; `a` is `note_accept` on cards, never on a tree row, so no clash in the chain (check `[map_tree]` for `a` first). |
| `[apprentice]` (Attached row) | `apprentice.detach` | `Del` | Same chord as removing a row elsewhere. |
| `[map_tree]` under the context view | `apprentice.open_in_map` | — | Touched row menu and palette; leaves the lens (denies pending, §17.3). |
| global | `apprentice.toggle` | (kept: `ctrl+shift+a` / `alt+shift+a`) | Meaning changes: opens the lens, pressed in it goes back (§17.3). No new chord. |
| `[recast]` | `recast.body_menu` | — | Pairs with `recast.method_menu` (also unbound); one chord pair for both pickers if the user wants one. |
| `[recast]` | `recast.body_to_form`, `.body_to_multipart`, `.body_to_json`, `.body_to_xml`, `recast.body_add_file` | — | Palette and menu rows; rare enough to stay unbound. |
| method picker (`[menu]`) | `recast.method_body_format` | `←` / `→` on its row | Built in like any choice row; no chord to choose. |
| `[extensions]` | `extensions.install_zip` | — | Button, row menu, palette; the empty state names it. |

---

### 3.9 Scry (SCRY1/SCRY2, **provisional** — the user decides the final defaults)

| Context | Action id | Chord(s) | Note |
|---|---|---|---|
| `[global]` | `scry.anchor` | `shift+f12` | Mark the shown response as anchor A (again: clear). Modified F12: free in every chain; plain f7–f12 stay free for the user. |
| `[global]` | `scry.compare` | `ctrl+f12` | Open the Scry overlay, A vs the shown response. |
| `[global]` | `scry.clear_anchor` | — | Palette only. |
| `[scry_overlay]` | `scry_overlay.next_diff` / `scry_overlay.prev_diff` | `n`, `]`, `ctrl+shift+.`, `alt+right` / `shift+n`, `[`, `ctrl+shift+,`, `alt+left` | The Scry's chords plus bare keys (the overlay is not text entry). |
| `[scry_overlay]` | `scry_overlay.layout` | `u` | Side by side ⇄ unified. |
| `[scry_overlay]` | `scry_overlay.mode` | `b` | Words ⇄ bytes. |
| `[scry_overlay]` | `scry_overlay.decoded` | `d` (provisional) | Decoded ⇄ raw response bodies (QA-2420); a no-op toast when neither body has a coding. |
| `[scry_overlay]` | `scry_overlay.part` | `tab`, `backtab` | Request ⇄ response; **shadows** `focus.next` / `focus.prev` (the overlay has one pane). |
| `[scry_overlay]` | `scry_overlay.to_tab` | `c` | Both messages to the Scry tab. |
| `[scry_overlay]` | `nav.up/down/page_up/page_down/top/bottom` | arrows, `j`/`k`, pageup/pagedown, home/end, `g`/`shift+g` | Scroll. `esc` (`nav.cancel`) closes. |
| `[scry]` | `scry.layout` | — | Palette and diff menu. |
| `[scanner]` | `scanner.mark` | `m` | SCRY2: mark the selected scan or issue as A, then B (again: unmark), and move down; `scry.compare` then opens Scry on the two. Not `space` (the Space menu in `[scanner]`, U6); `m` since QC3 (provisional, §3.11), and the row menu and the palette. |
| `[results]` | `ritual.mark` / `ritual.compare_baseline` / `ritual.outlier_next` / `ritual.outlier_prev` | `m` / `b` / `o` / `shift+o` | QC3: mark a Ritual result A / B for Scry; compare it with the baseline row in one step; step through outliers (provisional, §3.11). |

## 4. Why the new chords are what they are (decisions)

1. **Insertion = `F9`, not `Ctrl+G`.** *(Q0: `ctrl+g` is now claimed, for the navigation menu: it is the collapse of `ctrl+shift+g`, the **same action**, so the trap below does not apply to it; C34. Every other free `Ctrl+letter` argument stands.)* Every free `Ctrl+letter` is the legacy
   collapse of a shipped `Ctrl+Shift+letter` primary: `ctrl+g` <- `findings.show`,
   `ctrl+b` <- `findings.create_from` (deliberately left unbound, `keymap.default.toml:126-133`),
   `ctrl+o` <- `oast.show`, `ctrl+u` <- `ritual.auto_points`, `ctrl+k` <-
   `fix_content_length`/`decode_as`. Claiming one makes a legacy terminal run
   the wrong action when the user presses the kitty chord. Also `ctrl+b` is the
   default tmux prefix (QA runs in tmux), `ctrl+g` is Zellij's lock.
   F-keys arrive in every terminal and collapse onto nothing.
2. **No bare-Ctrl press.** The literal "press Ctrl" gesture is not deliverable
   (`terminal.rs:118-124`, modifier-only keys need `REPORT_ALL_KEYS`, left off on
   purpose). We take **Ctrl-held pointer motion** (`MouseAt.mods`, `action.rs:39`)
   plus the key; documented as best effort (xterm eats Ctrl+click for its menu).
3. **Halt is `Shift+F9`, not a Ctrl chord**, so it cannot be hit by the
   `Ctrl+Shift+A`->`Ctrl+A` collapse, never shadows, and is not next to a
   destructive action. `F9`/`Shift+F9` form a visible pair in the help overlay.
4. **Approve is a bare `y` on a focused list**, never a global, so a stray
   chord, a paste or a collapsed legacy key can never approve a request.

---

## 5. Collision register (found or at risk) and resolutions

| # | Collision / risk | Evidence | Resolution |
|---|---|---|---|
| C1 | **`f6`**: shipped `render.cycle` (global) vs `cauldron.selection` proposed on `f6` | `keymap.default.toml:152`; `docs/ux/cauldron.md:476-479,535` ("F6 / F7 ... Unbound" is now stale) | Keep shipped `render.cycle`. Cauldron selection should be `ctrl+k` only + palette/menu (ctrl+k is unbound globally; `cauldron.md:534`), or `shift+f7`. Update `cauldron.md` before N-items build. |
| C2 | **`f7`/`f8`** proposed (`cauldron.show`/`view_cycle`, `cauldron.md:480,492`) | proposal only | Still free; do not use them for Scanner/Canary/Apprentice/insertion (we use `f9`). |
| C3 | **`ctrl+g` and every free `ctrl+letter`** vs legacy collapse of a `ctrl+shift` primary | section 4.1 | Do not claim. Added to the guard test list: a new default `ctrl+letter` must not equal the collapse of any shipped `ctrl+shift+letter`. **[Q0] One deliberate exception: `ctrl+g` (C34).** |
| C4 | **`ctrl+i` == `Tab`** in legacy terminals; in insertion mode `Tab` is "next point" but `ritual.send_to` is `ctrl+i` | `keymap.default.toml:97`, `:34` | On legacy terminals `Ctrl+I` *is* `Tab`, so inside insertion mode it moves to the next point. Send to Ritual from insertion mode uses `alt+i`, the dropdown row, or the pivot. With kitty, `ctrl+i` works (adds the hot point as a position; the rule-9 exception). Status hint names the right one for the live terminal. |
| C5 | **`ctrl+shift+s`** Go to Scanner vs `transmuter.smart_decode`; legacy collapse -> `ctrl+s` = `findings.save` | `keymap.default.toml:479,529` | Shadowed only in Transmuter (inner wins); `alt+shift+s` reaches Scanner there. Collapse lands on a save, not a consequential action; add to the guard's allow list explicitly. |
| C6 | **`ctrl+shift+m`** Go to Canary vs `ritual.pause`; legacy -> Enter | `keymap.default.toml:224` | Shadowed only in Ritual; `alt+shift+m` / tab bar / chip there. |
| C7 | **`ctrl+shift+a`** Apprentice vs `ritual.add_point`; legacy -> `ctrl+a` select all | `keymap.default.toml:226,268` | Shadowed only in Ritual; `alt+shift+a` / chip there. |
| C8 | **Caps Lock pairs**: `alt+s`/`alt+shift+s` (smart decode vs Scanner), `alt+m`/`alt+shift+m` (menu vs Canary), `alt+a`/`alt+shift+a` (add point vs Apprentice) | `keymap-no-alt.md:26-28` (Caps Lock turns `alt+R` into `alt+shift+R`) | Same accepted risk class as shipped `alt+r`/`alt+shift+r`. All three effects are non-destructive (navigation/drawer). Document in help. |
| C9 | **`alt+left/right`**: "main sequence" pair; editors must leave them unbound; Scanner/Canary/Graph take them as fallbacks | `interaction.md` section 3 | Each tool has one sequence (Scanner: issue views; Canary: hit view; Graph: trail). No tool binds two sequences. |
| C10 | **`.` bare** vs `ctrl+.`/`alt+.` tab chords and text entry | `keymap.default.toml:68` | Different chords; `.` is only bound in non-text contexts and stops at `text_input`/`editor`. |
| C11 | **Drawer inherits tool context** (`ctrl+enter` Start attack, `f5` Cast from the agent prompt) | chains built from tool focus path, `keymap/mod.rs:269+` | Drawer gets its own root path; test: `lookup([TextInput, Apprentice], "ctrl+enter")` is not `RitualStart`. |
| C12 | **`ctrl+t`/`ctrl+f`/`ctrl+d` globals reach the prompt** (chords pass text-entry stop) | `keymap.default.toml:121-123` | Already guarded to act only in Proxy > Intercept; verify the guard also holds when focus is in the drawer. |
| C13 | **`tab` / `enter` / `esc`** meanings in insertion mode | `focus.next`, `nav.confirm`, `nav.cancel` globals | `insertion` is innermost so its `tab`/`enter` win; `esc` falls through to Cancel which leaves the mode first. Focus can still leave by mouse or `ctrl+.`. |
| C14 | **`shift+f9`** reported as `F21` (rxvt, Linux console) / as `f18` for `shift+f5` | terminfo | Bind both spellings (`f21`, `f18`). |
| C15 | **`ctrl+shift+space`** would be the natural "group cast" but collapses to Cast request | guard test | Use `shift+f5`. |
| C16 | **`ctrl+o` / `ctrl+g` / `ctrl+b` / `ctrl+k` "worth more to later tools"** (`projects.md:50`) | `docs/ux/projects.md:50-51` | We spend none of them; this register is the evidence. |
| C17 | **`f3`** is editor find-next | `editor.md:295`, `interaction.md:142` | Not used. `alt+/` find stays. |
| C18 | **`f10`/`f11`/`f12`** terminal-owned (menu, fullscreen, Guake/Yakuake) | terminal behaviour | Not used. |
| C19 | **Digits in Canary forms** vs a user's own `tab.select.N = "3"` | `keymap.default.toml:70-81` | Context wins inside `canary_forms`; user bindings are alt chords by convention. |
| C20 | **Stale comment**: `keymap.default.toml:137` reserves `alt+shift+s` for Scanner but no `scanner.*` action exists | file | Resolved by `scanner.show`. |
| C21 | **No `Context::Scanner/Insertion/Canary/Apprentice/Graph`**; `Context::ALL` is `[Context; 33]` | `keymap/mod.rs:43-140` | Add contexts; `Insertion` and `Apprentice` must set text-entry behaviour deliberately (Insertion: false; drawer prompt: via `TextInput`). `legacy.rs` needs no row (new names). |
| C22 | **`y` approve vs `y` in dialogs** ("Del again or y") | `keymap.default.toml:553,586` | Dialogs are modal and own focus; the proposals list is not reachable while one is open. |
| C23 | **`f8`** Space menu vs `cauldron.view_cycle` / `cauldron.show` (`f7`/`f8`) proposed in `cauldron.md` | `cauldron.md` §keys (proposal; no `cauldron.*` in `keymap.default.toml`) | **[Q0] `f8` is now the mode menu (C35)**; it was the Space menu in text-entry contexts. `cauldron.md` must move its `F8` proposal (to `shift+f8`) (Cauldron selection already uses `ctrl+k`, see C1) before the N-items build; `f7` stays proposed. Keymap tests that use `f8` as a free user key must use another (`f12`). |
| C24 | **Bare `space`** already bound in `[scope]`, `[service_urls]`, `[settings_fields]`, `[canary_list]`, `[insertion]`, dialog checkbox | `keymap.default.toml` lines 448, 490, 650, 671, 734 | Local binding wins; `F8`/`Alt+;` open the menu there; the hint shows `F8 menu` (§3.9). |
| C25 | **`p`** is `logger.pause_toggle`, `oast.filter.payload`, `target.urls.prev_new`; the mocks use it for peek | `keymap.default.toml` lines 396, 489, 551 | Peek is `v`; nothing moves (§3.9). |
| C26 | **`alt+;`** fallback | not bound today | New; Option-as-Meta caveat as other Alt chords. |
| C27 | **`z` typed in the window's prompt** (`apprentice.zoom` is bare `z`) | text-entry stop, `keymap/mod.rs:748` | The prompt is a `TextInput`; bare `z` types. Prompt focus gets `alt+z`; card and list focus keep `z`. Hints name the live one (`M-z open` / `z open`). |
| C28 | **`alt+z`** is `editor.toggle_wrap` / `jobs.toggle_wrap` (fallback) | `keymap.default.toml:304,603` | Different chain: the window's chain drops tool and editor contexts (C11), so nothing is shadowed; with the window hidden `alt+z` is unchanged. |
| C29 | **Mock C `y copy` / `i import` / `d discard`** vs `y` = `apprentice.send_approve`, `d` = `note_discard` | `keymap.default.toml:747-752` | `y` stays approve. Copy is `c`; import `i`; `d` keeps discard and now also dismisses a recipe. Mock hint reads `c copy`. |
| C30 | **`i`** import vs `ritual.show_interactions` `i`, the dropped `apprentice.focus_prompt` | `keymap.default.toml:408` | Separate contexts. |
| C31 | **`esc`** hides the window vs stops a running answer vs the lens ladder | brief section 2, `shell.md` L4 | Window: stop first, then hide. Lens: back / un-peek, never hide. |
| C32 | **`enter`** `note_accept` vs `apprentice.open` (inbox) vs the filled button | `keymap.default.toml:746` | `[apprentice_inbox]` is innermost and opens; `[apprentice]` `enter` runs the filled button (Accept on a note, so notes behave as before). |
| C33 | **`v`** peek in `[apprentice_inbox]` | §3.9 | Same chord as `traffic.peek`; different context. |
| C34 | **`ctrl+g`** is the legacy collapse of `ctrl+shift+g` (C3, C16, §4.1 said never claim it); the user now asks for it (Phase Q, 2026-11-18). Also Zellij's lock key; also the old `[keymap] leader = "ctrl+g"` option | `config/keymap.rs:482` asserts `ctrl+g` is unbound; `keymap/mod.rs` guard 3 | **Allowed, because the collapse lands on the same action** (`shell.go_menu`). Guard 3 gains the exception "a `ctrl+letter` equal to the collapse of a `ctrl+shift+letter` bound to the **same action**"; the `config/keymap.rs` test moves to `ctrl+k`. The old leader option is still parsed and ignored. Under Zellij use `ctrl+shift+g`, the palette or rebind. `alt+g` stays `insertion.toggle`'s fallback. |
| C35 | **`f8`** mode menu vs the Space menu (U0 `F8`/`Alt+;`), `cauldron.view_cycle` (`f8`) | C23, `shell.md` L25 item 1 | `f8` = `shell.mode_menu` in `[global]`; the Space menu keeps `space` and `alt+;`; `cauldron.md` moves its `view_cycle` to `shift+f8` (and `[transform_preview]` likewise) before N-items. Keymap tests keep using `f12` as the free user key. |
| C36 | **`alt+;`** is now the only text-entry route to the Space menu | C26 | Option-as-Meta caveat as other Alt chords; the status hint is clickable and shows `M-; menu`; mouse and `ctrl+g` cover navigation. |
| C37 | **`space`** marks in `[mark_rows]` vs `target.rule.toggle`, `target.urls.mark`, `settings.toggle`, `canary.toggle_active`, `leader.open` | `shell.md` L22 | The mode only exists on lists that take marks (Traffic, Recast bench, scan tasks); none binds `space` locally; the Space menu inside the mode is `alt+;`. `[mark_rows]` is innermost. |
| C38 | **`shift+f7`** `cast_settings.toggle` vs C1's suggestion of `shift+f7` for `cauldron.selection` | C1 | Cast Settings takes `shift+f7`/`f19` (its own toggle); Cauldron selection stays `ctrl+k` only (C1's first option). Cast Settings' `[ Transmute… ]` is the same selection transform (Q4 builds it once; N4 reuses it). |
| C39 | **`ctrl+f5`** `recast.group_dialog`, **`shift+f5`** `recast.cast_group` | §3.7, C15 | The F5 family is "casting"; a modified F-key is deliverable everywhere and the editor ignores it. `f18` is `shift+f5` on rxvt-style terminals (C14); `ctrl+f5` has no alias (the palette and the button cover it). |
| C40 | **Bare letters** `e` `t` `y` in `[cast_settings]`; `r` `shift+r` `t` in `[scanner]`; `a` `c` `space` in `[mark_rows]`; `o` `0` `h j k l` in `[resize]` | | Each context is innermost and not text entry; `y` (approve) exists only in `[apprentice]`; `[scanner]`'s `t` is not `canary.hits.source`'s (other context). |
| C41 | **Resize mode vs `shift+f11` / `ctrl+f11` / `ctrl+shift+f11`** | design audit open decision | Both stay; the mode and the chords call the same hooks. |
| C42 | **Letters in quick menus vs vim movement** (`h`, `j`, `k`, `l` are Held, Jobs…) | `shell.md` L19 | Quick menus move with arrows, Tab, Home/End only; letters are row keys. |
| C43 | **`esc`** with a mode, a menu above it, a Cast Settings dialog or the tutorial | `shell.md` L21, `tour.md` | Order: the innermost overlay or dialog; then the mode; then (Recast/Cast Settings) back to the pane; the tutorial leaves only when nothing else would take it. `Esc` never quits. |
| C44 | **the key of `tutorial.next`** on a Look step or a card vs the list/editor under it | `tour.md` | `[tutorial]` binds it only while a Look step or card is shown (the gate already stops every other action then); a Press/Do step leaves the list's own key alone. |
| C49 | **`tip.dismiss_forever`**: the brief suggests plain `f3` | `CLAUDE.md` (resize bullet), C17 | `f3`/`shift+f3` are editor find; **no default chosen**; bound only in `[tip]` while a tip is up. See §3.11. |
| C45 | **`ctrl+g`** typed inside the Apprentice prompt or a text field | `[text_input]` has no `ctrl+g` | Chords pass the text-entry stop (as `ctrl+t`); the menu opens; nothing is typed. |
| C46 | **`1`–`9`** bench digits in `[go_menu]` vs `canary.form.toggle.N` and a user's `tab.select.N` | C19 | `[go_menu]` is innermost while the menu is open. |
| C47 | **`f19` / `f18`** terminfo aliases | C14 | Bound beside `shift+f7` / `shift+f5`. |
| C48 | **`ctrl+shift+r`** at U7 | §3.10.2, 2026-11-08 reserved | Recommendation: stays bound; the user decides. A guard test names the chords U7 unbinds so none is lost by accident. |

---

## 6. Modal vs global summary

| Binding class | Scope | Examples |
|---|---|---|
| Global chord (any tool, passes text entry) | `[global]` | `scanner.show`, `canary.show`, `apprentice.toggle`, `apprentice.halt`, `insertion.toggle` |
| Pane-bare keys (list/read-only only) | contexts inheriting `list` | `.` pivot, `n` `p` `r` `x` in Scanner/Canary/Graph |
| Modal mode (swaps `Editor` for itself) | `[insertion]` | `tab`, `enter`, `s`, `m`, `a`, `c`, `x`, `.` |
| Modal overlay (owns focus) | `menu`, `palette`, dialogs, drawer-as-overlay at 80 cols, **`leader` (Space menu)** | confirm dialogs for scan-all, approve, race |
| Mouse-only affordance (has key equivalent) | hit regions | `Points` chip, Halt button, breadcrumb, bind icon |

As built (QA-2407, third playtest): an inline field a list opens (Canary's
new label, rename and form chain) swaps the pane's chain for
`[text_input]`, so pane-bare keys (`y` copy, `k` up) are text there;
`mymark` no longer arrives as `mmar`.

---

## 7. Code-shape problems that the keymap work will hit

| Problem | Cite | Impact |
|---|---|---|
| Hard-coded `Context` enum and fixed `ALL: [Context; 33]`; text-entry is a `matches!` on three variants. | `keymap/mod.rs:43-140,261-266` | New contexts touch the enum, `ALL`, `name()`, the `[context]` TOML parser, the help generator and the docs header (`keymap.default.toml:3-8`). |
| `Action` is a closed enum with ids/titles/categories hard-coded per variant (`("mouse.pointer_moved", "Pointer moved", C::Mouse)`). | `action.rs:695-830` | Each new action = enum variant + id/title/category arm + `Category::{Insertion,Scanner,Canary,Apprentice,Graph}`; palette and help stay generated. |
| Per-tool `*Cmd` payload pattern; no generic "node" payload for pivot. | `action.rs:18-29` | `pivot.open` needs a node handle `(kind, store, id)` (four DBs, `storage.md`) rather than a row index. |
| Keyboard flags lack `REPORT_ALL_KEYS`, so no modifier-only events and no key-release; Ctrl-reveal cannot be a real hold. | `terminal.rs:118-124` | Latching reveal (UX decision 4.3 of `menu-layout.md`). |
| Hit-testing has no byte-level region; `hoverable()` is control-only. | `hit.rs:119` | Needs `HitTarget::Point`; until then insertion hover cannot exist even though `MouseAt.mods` is there. |
| `EngineHandle` replies through one bounded, coalescing `EngineNotice` channel; no `Command` enum (CLAUDE.md rule 1). | `engine/mod.rs:463-476`, `engine/notice.rs:150` | `apprentice.halt` must act **outside** that queue (an atomic flag on the cage), or a coalesced/blocked channel could delay the panic key. |
| `ToolId::ALL` is `[ToolId; 14]`. | `tools/mod.rs:110` | Adding Canary: array length, `title()`, every `match ToolId`, and the tab-position logic (`:168`). |

### Guard tests to add with the implementation

1. `Ctrl+Shift+P` -> palette in every chain, including `Insertion`, `Apprentice`
   and the drawer prompt (extends the existing regression).
2. `apprentice.halt` resolves in every chain (incl. `Palette`, `Menu`, dialogs).
3. No default `Ctrl+<letter>` equals the legacy collapse of a shipped
   `Ctrl+Shift+<letter>` primary (would have caught the `ctrl+g` trap).
   **[Q0]** Exception: when the collapse and the shipped chord are bound to the
   same action (`ctrl+g` / `ctrl+shift+g` = `shell.go_menu`).
4. `no_default_chord_collapses_into_a_consequential_action` covers the new
   chords (`ctrl+shift+s`->`ctrl+s` allowed explicitly; `shift+f5` not a collapse).
5. `apprentice.approve` is bound only in the proposals context and to a bare key.
6. `[Insertion, Recast]` swallows typing keys but passes `?`, `esc`, chords.
7. No two actions share a chord in the same context chain level (a lint over the
   merged default keymap; today only convention enforces it).
8. **[Q0]** Quick-menu letters are unique inside each of `[go_menu]`,
   `[mode_menu]`, `[leader]`; every menu row's action id resolves; every letter
   in a default menu is a letter of its row's name or is drawn as a leading key
   cell (L19); `f8` resolves to `shell.mode_menu` in every chain incl.
   `[Insertion, Recast]` and the Apprentice prompt; `alt+;` resolves to
   `leader.open` in text entry; the freed U7 chords are listed in one place
   and none is bound to anything else by default.
