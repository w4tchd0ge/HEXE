# Implementation log, iteration 2

Implements `ux-loop/iter-02/roadmap.md` in priority order, extending
iteration 1's work. Branch `ux-loop/2026-12-02`, uncommitted (the
orchestrator commits). No new default chords: every new action is
mouse-only (`mouse.*` ids, palette-exempt), so `docs/ux/keybindings.md`
§3.11 gets no rows this pass.

## P0

| ID | status | what changed | files | tests | deviations |
|---|---|---|---|---|---|
| UX-02-02 #1 (F-KC-09) | done | Cast Settings `EditDecoded`/`Transmute`/`CopyDecoded` run through `refusable`: a refusal (toast only) closes the pane again if the command opened it, restores the pane focus and the settings focus; a dialog that opens or a decode in flight keeps it open. | `tools/recast/settings.rs` | `a_refused_edit_decoded_keeps_focus_and_bytes`, `a_refused_edit_decoded_from_the_palette_opens_nothing` | none |
| UX-02-02 #2 (F-KC-14/15) | done | Root cause of the doubled results: Start committed the open, empty `+ Add item` field as an empty payload (6 requests became 12). An empty add field is now dropped, not committed. An idle tab that keeps rows says `not started · N results kept`, never `0/0 · idle`. | `tools/ritual/mod.rs`, `tools/ritual/render.rs` | `start_with_the_empty_add_field_open_adds_no_item`, `an_idle_tab_with_kept_results_says_so` | The doubling was in the TUI, not the engine: no core change, no `ritual.md` note. |
| UX-02-02 #3 (F-KA-08) | done | `DriverConfig::key_account` comes from the saved endpoint even while the driver is off for want of a model; `account()` falls back to it; `set_api_key` with no endpoint says `save the model endpoint first` (`NO_KEY_ENDPOINT`). | `engine/apprentice_driver.rs`, `engine/apprentice.rs`, `app.rs` | `a_key_saves_for_the_endpoint_before_the_model_is_set`, `no_endpoint_names_the_next_step` | none |
| UX-02-02 #4 (F-KA-11, security) | done | Defect: a secret revealed with `v` before an entry stayed revealed after the new value was committed, and the status hint still said `show`. `open_input`/`reopen_input`/`commit_input` clear the reveal; the status line reads `hide` while a secret is shown (`HINTS_SECRET_SHOWN`), so row and status agree. | `tools/settings/mod.rs` | `an_entered_secret_stays_masked_and_the_reveal_word_agrees` (regression), `secrets_are_masked` | none |
| UX-02-02 #5 (F-KC-12) | done | `RecastTab::shown_title()` (core) = custom title or the auto title of the **shown** request; the TUI context line uses it, so a followed redirect reads `GET /next`. | `hexe-core/src/recast/tab.rs`, `tools/recast.rs` | `off_a_3xx_offers_follow_redirect_one_hop_per_click` (extended) | none |
| UX-02-02 #6 (F-KB-04) | done | Under the lens a `ScopeChanged` notice marks the Map surface stale (re-derived at once); a host card in a scope with no rules says `not in scope`; the `in scope` chip is hidden while no rule exists. | `tools/target/mod.rs`, `tools/target/surface_render.rs` | `removing_the_last_rule_drops_in_scope_from_the_map`; snapshots `map_state_empty_80x24`, `map_methods_capped_80x24` | `not in scope` is muted text, not `warn`. |
| UX-02-03 | done | Fixed anchor cluster `^G go to · ^P palette · Space menu` right-aligned in every non-modal lens state (toast, progress, `A set`, opened exchange, Apprentice window where the slot reads `M-; menu` padded to the same width); tool hints and a window's keys give way to its left; below 64 columns only `^G go to`. `F8 mode` ranks with the pane's highest hints from 80 columns. `Recording the example session…` is a muted indicator after the left segment (`AppState::progress`), not a toast. `Scanning…` clears when the scan ends; a lens change drops a stale non-error toast. A toast naming `{action} goes there/shows it/watches results` is underlined and clickable (`Toast::link`). The Apprentice window has a `[ Halt ]` button on its top edge; the status-line `halt` is text only. Spec note in `shell.md` Part 3. | `ui/status_bar.rs`, `toast.rs`, `app.rs`, `tutorial/app_example.rs`, `apprentice/render.rs`, `docs/ux/shell.md` | `the_anchor_cluster_never_moves_and_never_halts` (80/100/120/160 × initial, toast, progress, window; palette click never halts), `a_toast_that_names_a_place_is_a_link`, `stale_toasts_go_when_their_event_ends`, `progress_is_an_indicator_not_a_toast`, `the_status_line_gives_way_in_one_order` (updated) | Tool modals (Import scope rules, Rerun scan), quick menus (Go to, Mode, Space), the Go to id prompt and the Insertion/mode bars keep their own layout, no cluster; under 64 columns the Apprentice window keeps the whole row, under 160 a window with a send waiting for approval does (the decision keys outrank the anchors). Other pinned hints (`Sh-F9 halt`) become kept hints, so the primary action outlasts them; under 100 columns the lens's `halt` hint gives way. A toast that would be cut beside the cluster makes `Space menu`, then `^P palette` give way while it shows (UX-01-06's whole-text rule wins over fixed cells for those seconds; `^G go to` stays). At 80–99 columns the kept `Esc back` and `v close peek` give way to the cluster (Esc and `v` still work; `‹ back` is clickable): the roadmap's "anchors identical in an opened exchange at 80" and "kept hints" conflict there, anchors won. `Loading plugins…` (an explicit Extensions command) stays a toast. Below 64 columns the cluster is `^G go to` only, not `M-; menu`. Below 100 columns `Esc back` gives way to the cluster in an opened exchange (the exchange line's `‹ back` stays). |
| UX-02-04 | done | Context-line give-way reordered for every lens: suffix, switcher collapse, gaps, folded crumbs, idle prompt down to its key (`/`), idle lasting chips (`static`, then `scope`), the prompt, idle status chips, then chips that are on, then `clear`. An on chip carries `● ` in every colour mode. Spec note in `shell.md` L7. | `shell/context_line.rs`, `docs/ux/shell.md` | `the_status_chips_outlast_crumbs_and_the_idle_prompt` (56/62/72 cells = the list column at 100–149), `give_way_runs_in_order_with_whole_units`, `each_step_is_one_plan_change`, `eighty_columns_match_mock_3` (updated) | Applies to every lens line, not only Traffic. No separate 120x40 tutorial chip test: the existing tutorial mouse/headless runs cover the chip anchor. |
| UX-02-01 | partial | `docs/ux/interaction.md` §6.1 "What a click does". Ritual: `‹`/`›` on every `‹ value ›` form row and the Attack row are click targets that step back/forward and wrap (`RitualCmd::FormStep`, `AttackStep`, mouse-only); a click on the selected row runs Enter. Transmuter Operations: a second click on the row the last click selected adds it. Settings: a box flips on one click anywhere on its row; a click on the selected row runs Enter. A double click acts once (a first click that acted suppresses the second); a menu opened by the first click of a double click is not closed by its second (backdrop). | `tools/ritual/{actions,mod,render}.rs`, `tools/transmuter/recipe/mod.rs`, `tools/settings/mod.rs`, `docs/ux/interaction.md` | `a_click_on_an_arrow_steps_the_value_both_ways`, `a_second_click_on_the_selected_operation_adds_it`, `a_click_anywhere_on_a_box_row_flips_it_once` | Not done: label-click value menu anchored under the row, Map Params/URLs and peek rows, Scan Issues, Findings Evidence, Settings › Oracle choice buttons + link. Findings Status/Severity values were already per-value buttons (F-MB2-02 is the 80x24 cut, UX-02-12). |

## P1

| ID | status | what changed | files | tests | deviations |
|---|---|---|---|---|---|
| UX-02-07 | partial | #1: a loaded pivot section with no pivots is one `No pivots here` row, not seven (spec note `menu-layout.md` §7.2; pivot order unchanged). #2: the scan task menu is titled `#N · <check>`; a tool's own menu title wins over the pivot entity's. #4: the wheel over a menu's frame or `▾ N more` cue scrolls it (it worked only over rows); PgUp/PgDn/Home/End already worked. | `menu.rs`, `menu/tests.rs`, `app.rs`, `tools/scanner/mod.rs`, `docs/ux/menu-layout.md` | `reserved_pivot_rows_never_move_the_rows_below` (updated) | #3 keyboard anchoring, #5 letter jump, #6 header rect, Comparer/column titles not done. |
| UX-02-08 #6 | done | `Left` on a Settings row it does not step goes back to the section list, as Esc does. | `tools/settings/mod.rs` | none dedicated | Status-line wording unchanged. |
| UX-02-10 #2 (F-KB-03) | done | Scope view draws `Include (n)` from the first frame (`rules_into_view` waits for the page size). | `tools/target/mod.rs` | snapshot `lens_target_import_80x24` | none |
| UX-02-05, -06, -08 (rest), -09, -10 (rest), -11 | not started | Out of time this pass. | | | |

## P2

UX-02-12, UX-02-13, UX-02-14: not started.

## Notes

- `docs/ux/keybindings.md` §3.11: no rows added (no new bindable action;
  `RitualCmd::FormStep`/`AttackStep` are mouse-only, `mouse.*` ids).
- `ux-loop/inventory.md`: unchanged (no surface added, removed or renamed;
  the Apprentice window's `[ Halt ]` is a control on an existing surface).
- Spec notes citing `ux-loop/iter-02/roadmap.md`: `docs/ux/shell.md` L7
  (UX-02-04) and Part 3 (UX-02-03), `docs/ux/menu-layout.md` §7.2
  (UX-02-07), `docs/ux/interaction.md` §6.1 (UX-02-01). Not written (items
  not reached): `tour.md` 80x24 strip, the Space menu projects block.
- Snapshots: ~250 accepted after review. Every change is one of: the fixed
  anchor cluster in the status line, the context-line give-way (crumb
  before chips, `/` short prompt, `static` before `scope`), the `● ` on-chip
  glyph, the window's `[ Halt ]` button, `in scope` hidden with no rules,
  `Include (n)` from the first frame, a toast's whole text. The UI captures
  (`docs/design/captures/`) were re-recorded for the same changes.
- `app::tests::built_in_toasts_fit_in_48_cells` takes several minutes in a
  debug build under load (it applies every action in three tools); it is
  slow, not hung.

## Gate (final, real exit codes)

| step | exit | result |
|---|---|---|
| `cargo fmt --all -- --check` | 0 | clean (after `cargo fmt --all` on appended tests) |
| `cargo clippy --workspace --all-targets -- -D warnings` | 0 | clean (rerun after fmt) |
| `cargo test --workspace` | 0 | 8437 passed, 0 failed, 26 ignored (66 test-result lines) |
| `scripts/capture-ui.sh` then `--check` | 0 / 0 | re-recorded for the intended changes, check clean |
| `cargo build --release -p hexe-tui` | 0 | built |
