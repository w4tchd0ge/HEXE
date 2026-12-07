# Implementation log, iteration 1

Implements `ux-loop/iter-01/roadmap.md` in priority order. Branch
`ux-loop/2026-12-02`, uncommitted (the orchestrator commits).

## UX-01-01 · P0 · lens chip and collapsed view words look like controls

| ID | status | what changed | files | tests | deviations |
|---|---|---|---|---|---|
| UX-01-01 | done | The lens chip ends in `▾` (`text_muted`, drawn just outside the accent block so the existing hover cue lands on it); a collapsed view word (switcher or inner group in `Active` mode, i.e. a click opens the view menu) ends in `▾`; inline words have none. Applied to every chip that opens the lens menu: the context line chip, the opened exchange line's chip. Lens and view menus already mark the shown row checked. | `shell/context_line.rs` (`MENU_MARK`), `shell/exchange_line.rs`, `docs/ux/shell.md` L7 | `exchange_line` tests updated (`Traffic ▾`); context-line / lens snapshots re-recorded | Item 4 (a click on a view word in `sockets` / `all` opens the menu instead of switching) is implemented as the rule says: only the collapsed word opens the menu; an inline word still switches. The plugin tab's own chip (`plugin_tab/render.rs`) is not marked. Hover cue already existed (`theme.hovered`), nothing added. |

## UX-01-02 · P0 · keyboard path to the view menu and column menus

| ID | status | what changed | files | tests | deviations |
|---|---|---|---|---|---|
| UX-01-02 | done | `shell.view_menu` bound (provisional) to `alt+v` in `[global]`; Space menu Go column ends with `views…` (disabled `one view here` without views); status line hint `<key> views` on a tool that shows a lens with several views and has no view key of its own in its hints (after the pane's own hints, so it gives way before them). New action `list.column_menu` ("Columns and sort…", provisional `shift+f6` in `[global]`): `ToolView::column_menu` implemented for Proxy history, Logger and the Findings list; opened titled with the column (`Status`), also a row of the Traffic and Findings list menus; palette lists it. | `action.rs`, `app.rs` (`open_column_menu`), `tools/mod.rs`, `tools/proxy/mod.rs`, `tools/logger/mod.rs`, `tools/findings/mod.rs`, `shell/app_quick.rs`, `shell/lens.rs` (`tool_has_views`), `ui/status_bar.rs` (`VIEW_HINT`), `assets/keymap.default.toml`, `docs/ux/keybindings.md` §3.11 | status/space snapshots re-recorded | Plain `f7` not taken: plain f7–f12 are reserved user-free keys (CLAUDE.md) and plugin/keymap tests use `f7` as a free key; only the `alt+v` fallback ships. The Space `views…` row has no letter yet, like `variables…` (all 26 `[leader]` letters are taken). Map Space `o run ▸` availability (item 4) not changed. Tutorial Press step for `{shell.view_menu}` not added. |

## UX-01-03 · P0 · an opened exchange can always be left

| ID | status | what changed | files | tests | deviations |
|---|---|---|---|---|---|
| UX-01-03 | done | New `shell.back` (`ShellCmd::Back`) and `LensData::pop_top` / `drilled_in` (Proxy history, Logger). Re-selecting the lens shown (rail, Go menu, lens menu, palette `Go to …`: all run `Action::GoLens`) pops it to its top when it is drilled in. The opened exchange's line starts with a clickable `‹ back │` (runs `shell.back`). A rendering response in an opened exchange keeps `Esc back` in its hints. Tutorial `Start` and `Start over` close any opened exchange first. | `shell/quick_menu.rs`, `shell/app_quick.rs` (`pop_lens_top`, `pop_traffic_tops`), `shell/exchange_line.rs`, `ui/mod.rs`, `tools/mod.rs`, `tools/proxy/mod.rs`, `tools/logger/mod.rs`, `tools/peek.rs` (`RENDERING_EXCHANGE_HINTS`), `tutorial/app_tutorial.rs`, `docs/ux/shell.md` | `an_opened_exchange_has_a_clickable_back` | When the lens shown is not drilled in, re-selecting it still runs the lens's opening action (as before), so nothing else changes. Findings (`findings.show`) has no `pop_top`. |

## UX-01-04 · P0 · real defects

| ID | status | what changed | files | tests | deviations |
|---|---|---|---|---|---|
| UX-01-04 | done | (a) CVSS: Enter on a not-set CVSS row opens the pickers over a **preview** vector (`Findings::cvss_preview`) and writes nothing; the vector, severity and version change only when a metric is picked (keys or click); `Esc` / Enter again / Del close the preview, the finding as it was. (b) Ritual: Start no longer clears the old results; they are cleared when the engine reports `Started` (every confirm answered yes); a declined scope confirm, `Add to scope` or a refusal keep them. (c) Merge: `m` / the link ask `Merge evidence into F-N?` (`[ Merge ]`, Cancel default) before anything is copied; with no duplicate row selected the candidates menu opens; `Delete F-N now?` stays a separate question after the merge. (d) A `{{name}}` no variable defines is recorded on the attempt (`WithheldWhy::Undefined`, core `vars::undefined_in`) and shown with the existing `! {{name}} not filled · not defined` border note and toast; bytes unchanged. | `tools/findings/{mod,detail,render,tests}.rs`, `tools/ritual/{mod,tests}.rs`, `hexe-core/src/vars.rs`, `hexe-core/src/recast/engine.rs`, `tools/recast/render.rs`, `verbs/app.rs` | `opening_and_cancelling_the_cvss_editor_changes_nothing`, `cvss_is_picked_never_typed_and_severity_follows` (updated), `old_results_survive_a_declined_scope_confirm`, `merge_evidence_then_offers_to_delete_this_one` (updated), `undefined_names_are_listed_once_in_order`, `an_undefined_placeholder_is_sent_as_typed_and_named` (core integration) | (d) the note shows on the attempt after the cast, not on the draft before it: a pre-cast warning needs the variable store in the TUI. Group casts (captures) do not report undefined names. |

## UX-01-05 · P0 · no action is palette-only

| ID | status | what changed | files | tests | deviations |
|---|---|---|---|---|---|
| UX-01-05 | partial | Space menu App column starts with `modes…` (`shell.mode_menu`, no letter: all are taken), so the Mode menu is two actions away at every width. New `LensData::space_tool_rows`: the App column ends, under the shown lens's name, with the tool's palette-only rows (no letters): Scry `mark response as A` / `compare with A` (Traffic, Recast), `scan with nmap…` / `import scan…` (Map / Target), `recipe details…` / `share string…` / `import recipe…` / `export recipe…` (Transmuter recipe view). Spec note in `shell.md` L11. | `shell/app_quick.rs`, `tools/mod.rs` (`SCRY_SPACE_ROWS`), `tools/{proxy,logger,recast,target,transmuter}` | Space snapshots re-recorded | Not done: Apprentice window / HEXE's browser rows (the window's `window` status hint is already a clickable button); the `Share string` dialog (the string is still copied with a toast); the action-coverage walk test with an allow-list; node/row context-menu copies of these rows. |

## UX-01-06 · P1 · toasts keep the anchor hints

| ID | status | what changed | files | tests | deviations |
|---|---|---|---|---|---|
| UX-01-06 | partial | Under the lens shell a toast no longer replaces `^G go to · ^P palette · Space menu`: they are drawn right-aligned and clickable in the room the toast leaves (the toast keeps its whole text up to 48 cells, the width every built-in toast fits in), `Space menu` drops first. Hint drawing factored into `draw_hint_row`. Spec note in `shell.md` L12. | `ui/status_bar.rs`, `docs/ux/shell.md` | status-line snapshots re-recorded | Not done: startup progress as a left indicator, clickable "goes there" toasts, clearing stale toasts on lens change, copy toasts. |

## UX-01-07 · P1 · one cursor, one focus

| ID | status | what changed | files | tests | deviations |
|---|---|---|---|---|---|
| UX-01-07 | partial | #1 only: the Traffic list (Proxy history, Logger) selects its newest row when rows show and nobody has moved (`HistoryTable::select_newest_if_untouched`, id sort only) and stays on the newest while rows arrive until the user first moves (the first pages land one by one; a fixed pick made the tutorial snapshot racy). Spec note in `shell.md` L6. | `tools/proxy/table.rs`, `tools/proxy/mod.rs`, `tools/logger/mod.rs`, `assets/tutorial/chapters.toml` (Look around step 3 now says the up arrow: the list starts on the last row), `tutorial/app_tests.rs` (`mask_clock`: the selected exchange's header carries the wall clock), `docs/ux/shell.md` | `the_lens_list_selects_the_newest_row_until_the_user_moves`; tutorial headless run green; Traffic snapshots re-recorded | #2–#9 not done. Following until the first move is a deviation from "first time only". |

## UX-01-08 · P1 · menus say what they are

| ID | status | what changed | files | tests | deviations |
|---|---|---|---|---|---|
| UX-01-08 | partial | The pivot section keeps a fixed height (`menu::PIVOT_ROWS` = 7, `reserve_pivots`) from the first frame: `loading…` plus blank rows, filled in place; fewer pivots leave blank rows, more go under `More pivots ▸`, none says `No pivots here`; a pivot-only menu reserves nothing. Menus are titled with the thing they act on (`request #204`, no `Pivot ·`); a right press on a control (column header, chip, button) opens the control's menu without the selected row's pivots (fixes the column menu titled `Pivot · request #11`). Spec note in `menu-layout.md` §7.2. | `app.rs`, `menu.rs`, `tools/recast/pivot_tests.rs`, `tools/target/tests/graph_view.rs`, `docs/ux/menu-layout.md` | `reserved_pivot_rows_never_move_the_rows_below`, pivot title tests updated | Blank reserved rows are a cost at small heights (7 rows even for 1 pivot); letter jump, PgDn/Home/End and keyboard anchoring not done. |

## UX-01-09 … UX-01-16

| ID | status | what changed | files | tests | deviations |
|---|---|---|---|---|---|
| UX-01-09 | skipped | — | — | — | out of time |
| UX-01-10 | skipped | — | — | — | out of time |
| UX-01-11 | partial | The palette runs a row on the first click: a press on a row no longer selects it (selecting scrolled the list under the pointer, so the release missed and the next click hit another row); the release runs the pressed row as before, keyboard selection unchanged. | `palette.rs` | `one_click_runs_a_row_of_a_scrolled_palette` (regression), `palette_rows_click_and_scroll_but_never_hover` and `mouse_selects_scrolls_and_backdrop_closes` updated | Not done: `n/N` position and scroll hint on the border, clickable category chips, no wrap on the wheel. Quick-menu rows are already `Button`s that run on the press (one click); not changed. |
| UX-01-12 | skipped | — | — | — | out of time |
| UX-01-13 … 16 (P2) | skipped | — | — | — | out of time |

## Gate

Env: `CARGO_BUILD_JOBS=8 CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_TEST_DEBUG=0`, this worktree's `target/`.

| step | exit | result |
|---|---|---|
| `cargo fmt --all` | 0 | clean |
| `cargo clippy --workspace --all-targets -- -D warnings` | 0 | no warnings |
| `cargo test --workspace` | 0 | 8420 passed, 0 failed, 26 ignored (46 test binaries; hexe-tui bin 4370 incl. the tutorial headless run) |
| `scripts/capture-ui.sh` then `--check` | 0 / 0 | 356 captures re-recorded, then 356 unchanged |
| `cargo build --release -p hexe-tui` | 0 | `target/release/hexe` rebuilt |

Snapshots: ~450 insta snapshots re-recorded and reviewed by diff; the changes are the `▾` marks and the space they take on the context line (give-way drops a chip or a gap earlier), `‹ back │` on opened exchanges, `modes…`/`views…`/tool rows in the Space menu, the `views` status hint, anchors beside toasts, the newest Traffic row selected under the lens, the reserved pivot rows and the `Pivot ·`-less menu titles.

Flaky, not caused here (passed in the final run): `engine::graph::entity_tests::entity_calls_answer_off_thread_from_the_world` failed twice under parallel load from another worktree.
