# Capture harness vs real binary (tmux cross-check)

Date 2026-11-27. Build `cargo build -p hexe-tui` (debug) in the design-overhaul worktree, exit 0.
tmux 3.5a, inner `TERM=xterm-256color COLORTERM=truecolor` (isolated server per instance, `HEXE_KEYCHAIN=memory`, `--example` project against its own loopback demo shop; nothing else was contacted).
Driver `hx.sh` is the audit driver with only BIN/ROOT defaults changed (root `~/.cache/hexe-design-overhaul`, removed on `stop`).

## Commands

    docs/design/captures/tmux/cap_all.sh a 80 24      # also: b 200 60, a 120 40
    # colour modes (120x40): HX_ENV="NO_COLOR=1" or HX_ENV="COLORTERM= TERM=xterm" hx.sh start c 120 40 --example
    #   then Down x10, cap, Space, cap, Esc, ctrl+q, cap (quit dialog), Esc
    # settings: hx.sh keys e Space ,   (the Go menu `u` is Transmuter, not Settings)
    docs/design/captures/tmux/diff_all.sh             # line-diff counts vs the harness (times masked)

Key paths: Home + 10x Down selects row 11; `v` peek; `Enter` exchange; `Space`; `C-g`; `F8`; `C-p`; `?`; right-click = `hx.sh click <n> 10 13 2`; `M-m`; `.`; Go menu letters `h m f j s`; Recast = `C-r` on a row, then `C-g 1`; cast `C-Space` and `F5`; `F9` then `Enter`.
Files: 89 `.txt` (views at 3 sizes, 9 colour-mode, 5 `real__*`) plus `.ansi` for 120x40 and colour modes only.

## Table (capture -> harness file -> verdict)

Differing-line counts in `diff_all.sh` output are 10-40 per file for almost every row because the harness uses its own fake flows (sizes, bodies, timestamps, selected row 11 with markers) and the example project has real ones; that alone is verdict (a).

| tmux capture (`__80x24/120x40/200x60`) | harness | verdict | note |
|---|---|---|---|
| traffic__populated, peek-open, exchange-open | same names | a | real shows `20` flows, no row markers, data differs. Real selection is unset until a row key; harness starts with #11 selected |
| overlay__space-menu | same | b | real bottom bar adds `│ ◆ example` project chip; counts differ (Map `1`, Findings `0` vs harness `0`/blank) |
| overlay__go-menu | same | b | real Learn rows are `Close example project`; harness `Open example project` (harness is not an example project); `Bench` lists real recast items |
| overlay__mode-menu, palette-empty, help | same | a | identical structure; help adds `Project example · <temp path>` line |
| overlay__row-menu-click / -altm / -dot | overlay__row-menu | **b** | real menu opens with a `Pivot · request #11` header, a `Related` block (`→ requests to 127.0.0.1 (20)`) and `Enrich` (`this host also has 9000 tcp open`), then the harness rows. Harness has no pivot rows or header. Right-click, `M-m` and `.` open the same menu |
| held__empty | same | a | harness has intercept on; real off (text differs, layout same) |
| map__surface | same | **b** | real (one host, 127.0.0.1) shows the right pane `Facts` / `Services` / `Next` cards at surface; harness shows a different, wider tree. Different data but also different right pane |
| map__first-visit-tour | none | **b** | real first visit shows a `Tour · Map` callout over the list; also `Tip` boxes on Signals, Jobs, Recast, insertion. Harness has no first-visit tip/tour state outside `tutorial__*` |
| findings__list | findings__empty | a | |
| jobs__tools, jobs__scans-try | jobs__tools-empty | a | first-visit callout present in real |
| signals__oracle | signals__oracle-off | a | real text uses the real config path (harness placeholder) |
| settings__sections | same | a | only the status line differs |
| transmuter__empty | none (harness has transmuter__empty) | a | |
| recast__first-visit, recast__request | recast__request | a/b | real bar adds `attempts 1 201  2 201` after casts and `· auto length` on the request rule; first-visit tip callout |
| recast__after-ctrl-space, recast__after-f5 | recast__attempts | a | both casts worked against the demo shop (201 each, strip `attempts 1 201  2 201`) |
| insertion__reveal, insertion__checks-menu | same | a | `INSERTION 1/11 path.segment` status and checks menu (`path.segment · 4 checks match`, `Checks for path.segment · 4`) match |
| dialog__quit-nocolor / 16col | dialog__quit | a | real quit text is `The temporary project will be deleted` + proxy line, matches |
| traffic__populated / space-menu `-nocolor`, `-16col` | traffic__populated, space-menu | a | `.ansi` check: NO_COLOR has only bold/reverse/underline (`1`, `7`, `4`), 16-col uses `90`/`94`/`92`/`93`/`96`, no `38;2`/`38;5` |

No (c) real-binary bugs found. Not bugs: the `127.0.0.1:9000` in the Traffic context line is the demo shop (the proxy listens on 8080, which Held and the quit dialog show).

## Real-only checks

| check | result |
|---|---|
| click a row (120x40, x20 y8) | pass: selects row 6 |
| click the filter box | pass: opens the filter input (`/ url, host or header text`) |
| click a status-bar hint (`^P palette`, x100 y40) | pass: opens the palette |
| wheel over the list/response | no-op (all content fits at 120x40; not a failure, not tested on overflow) |
| drag the list/exchange gutter (x57) | no effect in lens Traffic (press focused the row/pane); resizing works through `F8` then `r` then arrows (`Resize panes · 55/45 %`, status `←→ move · o turn · 0 reset`). Worth a design note: the gutter is visually a rule but not draggable here |
| right-click row | pass: pivot menu (see above) |
| `ctrl+q` + Enter | pass: exit code 0 |
| terminal restore after exit | pass: tmux reports alternate screen off, no mouse flags (any/sgr/button/standard all 0), cursor on, no mouse escape text left in the pane (grep of `.ansi`: 0). The driver prints only `stty -a | head -3`, which cuts off the `echo`/`icanon` flags (they are on line 4); change to `head -6` to verify them |

## Things the harness should add

1. Pivot rows in the row context menu (header `Pivot · request #N`, `Related`, `Enrich`, then the send/copy rows).
2. The `◆ example` project chip in the status bar and the example-project variant of the Go menu Learn rows.
3. First-visit tour/tip callouts (`Tour · Map`, `Tip`) over Map, Signals, Jobs, Recast and insertion mode, each with `[ OK ]` / `[ Don't show again ]`.
4. The Map surface right pane (`Facts`, `Services`, `Next`) for a single-host project.
5. Recast `attempts` strip with real statuses after a cast and the `· auto length` request-rule text.
6. A real selection-less Traffic state (`No request selected`, `Select one in HTTP history`) with the empty preview.
7. Held with intercept off, and the Space menu counts (`Map 1`, `Findings 0`).
8. Gutter behaviour: if drag is wanted in lens, the hit map has no gutter target there (only the `F8 r` mode).
