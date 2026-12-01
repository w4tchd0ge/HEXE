# Work packages — HEXE UI overhaul

Built from `../REDESIGN.md`. Each package is one implementation-engineer session (repo process:
`CLAUDE.md` "Definition of done" — build, one review pass, one fix round, real-app test, gate).
A package lists the REDESIGN sections it implements, the files it may touch, the files it must
not touch (so parallel packages do not collide), tasks, acceptance criteria and a size.

**Before starting a package:** every dependency below is marked **done**; read `REDESIGN.md`
(the cited sections), `00-skills.md`, and the package file; load the skills listed in
`00-skills.md` §1 (`hexe-tui-design`, `tui-design`, `hyperskills-tui-design`).
**Verifying:** `scripts/capture-ui.sh [filter]` at 80×24, 120×40, 200×60 (command and rules in
`../captures/INDEX.md`); re-recorded captures are committed as the snapshot; `scripts/capture-ui.sh
--check` green; `cargo fmt`, `cargo clippy --workspace --all-targets -- -D warnings`,
`cargo test --workspace` green (build env: `CARGO_BUILD_JOBS=2 CARGO_INCREMENTAL=0`, no debug info,
`RUST_TEST_THREADS=4`, `env -u DISPLAY`, one cargo command at a time).
**Finishing:** mark the package **done** in the table with the commit hash, write deviations into
the package file's "Deviations" section, add new questions to `../OPEN-QUESTIONS.md`.

**Shared-file rules.** `app.rs`, `action.rs`, `assets/keymap.default.toml` and
`crates/hexe-tui/src/testkit/capture/mod.rs` are touched by several packages: keep edits small and
local, never reformat, and rebase before merging. New capture scenarios go in a **new file per
package** (`testkit/capture/wp_NN.rs`) registered with one line in `capture/mod.rs`.
Every new or moved default chord is provisional (ⓟ) and is added to `docs/ux/keybindings.md` §3.11.
UA3–UA6 (checklist) are superseded: each package lists the UA findings it closes (Q-05).

## Order and status

**External dependency TV6 — done (merged into main by 46c16886, 2026-11-28)** (user decision 2026-11-28): the slim-`ToolView` refactor on
`feat/tabs-and-views` (`PROJECT_CHECKLIST.md` TV6, steps TV6a–TV6g; design `docs/arch/tabs-and-views.md` §6.8)
splits `ToolView` into capability traits and touches nearly every `tools/*` file, `tools/mod.rs` and
`app.rs`. Every package marked `TV6` starts only after TV6 is merged into `main`; it then builds on the
capability traits (`Sources::graph_node`, `LensData::context_line`, `Resizable`, …) instead of the old
methods. WP-04 (keymap rules) and the colour work in WP-01 do not overlap TV6 and may run now.

| # | Package | Size | Depends on | Wave | Status |
|---|---|---|---|---|---|
| WP-01 | [Theme tokens, palettes, colour depth, glyph table](WP-01-theme-tokens.md) | M | — | 1 | done d5c53305, fix b11909d7 |
| WP-02 | [Layout kit: tiers, content area, fit_columns, truncation, pane rule](WP-02-layout-kit.md) | M | TV6, WP-01 | 2 | todo |
| WP-03 | [Status line, context line, toasts, event log](WP-03-status-context-log.md) | L | TV6, WP-02 | 3 | todo |
| WP-04 | [Keymap rules: consequence, legacy safety, verb table, one notation](WP-04-keymap-rules.md) | M | — | 1 | todo |
| WP-05 | [Navigation and help: Go menu, Space menu, Keys overlay, palette](WP-05-navigation-help.md) | L | TV6, WP-03, WP-04 | 4 | todo |
| WP-06 | [Outbound confirm and target chip](WP-06-outbound-target.md) | M | TV6, WP-02, WP-04 | 3 | todo |
| WP-07 | [Mouse model and parity](WP-07-mouse-model.md) | M | TV6, WP-02, WP-04 | 3 | todo |
| WP-08 | [Pivot engine: numbered, cached, send-and-open, new edges](WP-08-pivot-engine.md) | L | TV6, WP-02, WP-04 | 3 | todo |
| WP-09 | [Traffic, Logger, sockets, exchange](WP-09-traffic.md) | L | TV6, WP-03, WP-06, WP-08 | 5 | todo |
| WP-10 | [Editor find, adaptive hex, render view](WP-10-editor-render.md) | M | TV6, WP-02, WP-04 | 4 | todo |
| WP-11 | [Held](WP-11-held.md) | M | TV6, WP-09 | 6 | todo |
| WP-12 | [Recast, groups, Cast Settings, Quick Cast, insertion mode](WP-12-recast-bench.md) | L | TV6, WP-03, WP-06, WP-08 | 5 | todo |
| WP-13 | [Ritual, Transmuter, Comparer, Scry](WP-13-ritual-compare.md) | L | TV6, WP-03, WP-06, WP-08 | 5 | todo |
| WP-14 | [Map, Run flow, Findings](WP-14-map-findings.md) | L | TV6, WP-03, WP-06, WP-08 | 5 | todo |
| WP-15 | [Signals, Jobs, Scans, evidence](WP-15-signals-jobs.md) | L | TV6, WP-03, WP-06, WP-08 | 5 | todo |
| WP-16 | [Apprentice window, lens, Tier-3 safety](WP-16-apprentice.md) | M | TV6, WP-03, WP-06 | 5 | todo |
| WP-17 | [Onboarding, tutorial, tips, dialogs, project picker](WP-17-onboarding-tutorial.md) | M | TV6, WP-03, WP-05 | 5 | todo |
| WP-18 | [Plugin tab contract (view API v2)](WP-18-plugin-contract.md) | L | TV6, WP-03, WP-08 | 5 | todo |
| WP-19 | [Settings and Extensions](WP-19-settings-extensions.md) | S | TV6, WP-03, WP-07 | 5 | todo |
| WP-20 | [Quick jump mode](WP-20-quick-jump.md) | M | TV6, WP-04, WP-05 | 5 | todo |

## Dependency graph

```mermaid
graph TD
  TV6[TV6 slim ToolView, feat/tabs-and-views] --> WP02
  TV6 --> WP05
  TV6 --> WP06
  TV6 --> WP07
  TV6 --> WP08
  TV6 --> WP09
  TV6 --> WP12
  TV6 --> WP13
  TV6 --> WP14
  TV6 --> WP15
  TV6 --> WP16
  TV6 --> WP17
  TV6 --> WP18
  TV6 --> WP19
  WP04 --> WP20[WP-20 quick jump]
  WP05 --> WP20
  TV6 --> WP20
  WP01[WP-01 theme tokens] --> WP02[WP-02 layout kit]
  WP02 --> WP03[WP-03 status/context/log]
  WP02 --> WP06[WP-06 outbound + target chip]
  WP02 --> WP07[WP-07 mouse model]
  WP02 --> WP08[WP-08 pivot engine]
  WP02 --> WP10[WP-10 editor + render]
  WP04[WP-04 keymap rules] --> WP05[WP-05 navigation + help]
  WP04 --> WP06
  WP04 --> WP07
  WP04 --> WP08
  WP04 --> WP10
  WP03 --> WP05
  WP03 --> WP09[WP-09 traffic]
  WP06 --> WP09
  WP08 --> WP09
  WP09 --> WP11[WP-11 held]
  WP03 --> WP12[WP-12 recast bench]
  WP06 --> WP12
  WP08 --> WP12
  WP03 --> WP13[WP-13 ritual/compare]
  WP06 --> WP13
  WP08 --> WP13
  WP03 --> WP14[WP-14 map/findings]
  WP06 --> WP14
  WP08 --> WP14
  WP03 --> WP15[WP-15 signals/jobs]
  WP06 --> WP15
  WP08 --> WP15
  WP03 --> WP16[WP-16 apprentice]
  WP06 --> WP16
  WP03 --> WP17[WP-17 onboarding/tutorial]
  WP05 --> WP17
  WP03 --> WP18[WP-18 plugin contract]
  WP08 --> WP18
  WP03 --> WP19[WP-19 settings/extensions]
  WP07 --> WP19
```

## What can run in parallel

| Wave | Packages | Why they do not collide |
|---|---|---|
| 0 | TV6 (external, `feat/tabs-and-views`) — **done**, in main | packages marked TV6 may start |
| 1 | WP-01 ∥ WP-04 | `theme/`, `shell/glyphs.rs` vs `keymap/`, `action.rs`, `assets/keymap.default.toml` |
| 2 | WP-02 | introduces `ui/kit/`, used by everything after |
| 3 | WP-03 ∥ WP-06 ∥ WP-07 ∥ WP-08 | status/context/toast/log vs `ui/kit/outbound.rs` + target chip vs `hit.rs`/`terminal.rs`/mouse routing vs `hexe-core/src/graph/` + `menu.rs` pivots. `app.rs`: 07 (mouse routing region) and 08 (pivot region) only |
| 4 | WP-05 ∥ WP-10 | quick menus/help/palette vs `editor/`, `render_view/` |
| 5 | WP-09 ∥ WP-12 ∥ WP-13 ∥ WP-14 ∥ WP-15 ∥ WP-16 ∥ WP-17 ∥ WP-18 ∥ WP-19 ∥ WP-20 | one `tools/<area>/` each (see each file's "must not touch") |
| 6 | WP-11 | shares `tools/proxy/mod.rs` with WP-09 |

## Acceptance shared by every package

1. The package's after-captures at 80×24, 120×40, 200×60 match its REDESIGN mockup (layout,
   copy, order of give-way); differences are listed under Deviations.
2. `scripts/capture-ui.sh --check` green after re-recording; no unrelated capture changed.
3. Keyboard **and** mouse tests for every changed control (testkit `keys`, `click`, `wheel`,
   `right_click`); a theme override and a keymap rebinding reach the changed surface.
4. `color = "none"` and 16-colour captures for every changed state that uses colour.
5. Tutorial checklist (`docs/ux/<feature>.md`) updated; tutorial headless test green.
6. Every closed audit ID is named in the commit message.
