# Captures — index

Faithful text captures of the HEXE UI **before** the overhaul (`main` `1140e381`; re-recorded on `main` `d600a4a9` after EG5 changed 8 Map captures by one row each), keyed to
the view IDs of `../01-inventory.md` §2.

## How to run (one command)

```sh
scripts/capture-ui.sh            # render every scenario → docs/design/captures/*.txt|*.ansi + MANIFEST.tsv
scripts/capture-ui.sh --check    # snapshot test: fail if any .txt differs from the committed capture
scripts/capture-ui.sh traffic    # only stems containing "traffic" (writes MANIFEST.partial.tsv)
```

Runtime: ~2 min including the test build, ~40 s of rendering. Env set by the script:
`CARGO_INCREMENTAL=0 CARGO_BUILD_JOBS=2 RUST_TEST_THREADS=4`, no debug info, `DISPLAY` unset.

**Harness.** `crates/hexe-tui/src/testkit/capture/` — a `#[cfg(test)]` module (hexe-tui is a
bin-only crate and `testkit` is test-only, so it can never ship). It drives the real input
path through `testkit::App` (keymap → `Action`, hit-test, `process_event`) on a ratatui
`TestBackend` and renders each scenario at **80×24, 120×40, 200×60** (some add 50×14 or 60×20).
- `mod.rs` scenario table + `capture_all` / `capture_check` (both `#[ignore]`d), manifest.
- `ansi.rs` writes `.txt` (plain cells, trailing spaces trimmed) and `.ansi` (SGR from the real
  buffer styles at truecolor depth).
- `fake.rs` in-memory demo-shop history on `127.0.0.1:9000` (no network); scenarios in
  `shell.rs`, `overlays.rs`, `bench.rs`, `lenses.rs`, `start.rs`.
- A full run deletes old captures first; `--check` also reports captures no scenario makes any more (`gone`).
- A panicking scenario is caught and marked `failed` in `MANIFEST.tsv`.

**For work packages ("after"):** a WP that changes a view re-runs `scripts/capture-ui.sh`
(or with its filter), reviews the diff against the REDESIGN mockup, commits the new captures,
and `--check` becomes green again. `--check` is the snapshot test.

**Data.** Fake in-memory rows and existing test fixtures only. Fixture text names
`shop.test`, `acme.test`, documentation IP ranges and `oast.fun` (Oracle fixture); none is
contacted.

## Coverage

- 102 scenarios captured (305 files at the three sizes + extras), 0 failed, 11 skipped.
- 56 of the 70 inventory view IDs have at least one capture.
- Real-binary cross-check in tmux: `tmux/` (89 captures + colour modes, `tmux/CROSSCHECK.md`).
- PNG screenshots: **skipped** — `vhs`, `asciinema` and `freeze` are not installed and installing needs the network.

## Capture table

Every row links the three sizes (`txt` plain, `ansi` with colour codes).

| capture | view IDs | 80×24 | 120×40 | 200×60 | other |
|---|---|---|---|---|---|
| `apprentice__lens-activity` | V-APPR-LENS | [txt](apprentice__lens-activity__80x24.txt) · [ansi](apprentice__lens-activity__80x24.ansi) | [txt](apprentice__lens-activity__120x40.txt) · [ansi](apprentice__lens-activity__120x40.ansi) | [txt](apprentice__lens-activity__200x60.txt) · [ansi](apprentice__lens-activity__200x60.ansi) |  |
| `apprentice__lens-cage` | V-APPR-LENS | [txt](apprentice__lens-cage__80x24.txt) · [ansi](apprentice__lens-cage__80x24.ansi) | [txt](apprentice__lens-cage__120x40.txt) · [ansi](apprentice__lens-cage__120x40.ansi) | [txt](apprentice__lens-cage__200x60.txt) · [ansi](apprentice__lens-cage__200x60.ansi) |  |
| `apprentice__lens-inbox` | V-APPR-LENS | [txt](apprentice__lens-inbox__80x24.txt) · [ansi](apprentice__lens-inbox__80x24.ansi) | [txt](apprentice__lens-inbox__120x40.txt) · [ansi](apprentice__lens-inbox__120x40.ansi) | [txt](apprentice__lens-inbox__200x60.txt) · [ansi](apprentice__lens-inbox__200x60.ansi) |  |
| `apprentice__window` | O-APPR | [txt](apprentice__window__80x24.txt) · [ansi](apprentice__window__80x24.ansi) | [txt](apprentice__window__120x40.txt) · [ansi](apprentice__window__120x40.ansi) | [txt](apprentice__window__200x60.txt) · [ansi](apprentice__window__200x60.ansi) |  |
| `apprentice__window-running` | O-APPR | [txt](apprentice__window-running__80x24.txt) · [ansi](apprentice__window-running__80x24.ansi) | [txt](apprentice__window-running__120x40.txt) · [ansi](apprentice__window-running__120x40.ansi) | [txt](apprentice__window-running__200x60.txt) · [ansi](apprentice__window-running__200x60.ansi) |  |
| `comparer__empty` | V-COMPARER | [txt](comparer__empty__80x24.txt) · [ansi](comparer__empty__80x24.ansi) | [txt](comparer__empty__120x40.txt) · [ansi](comparer__empty__120x40.ansi) | [txt](comparer__empty__200x60.txt) · [ansi](comparer__empty__200x60.ansi) |  |
| `comparer__two-items` | V-COMPARER | [txt](comparer__two-items__80x24.txt) · [ansi](comparer__two-items__80x24.ansi) | [txt](comparer__two-items__120x40.txt) · [ansi](comparer__two-items__120x40.ansi) | [txt](comparer__two-items__200x60.txt) · [ansi](comparer__two-items__200x60.ansi) |  |
| `dashboard__stub` | V-DASH | [txt](dashboard__stub__80x24.txt) · [ansi](dashboard__stub__80x24.ansi) | [txt](dashboard__stub__120x40.txt) · [ansi](dashboard__stub__120x40.ansi) | [txt](dashboard__stub__200x60.txt) · [ansi](dashboard__stub__200x60.ansi) |  |
| `dialog__history-delete` | O-DIALOG | [txt](dialog__history-delete__80x24.txt) · [ansi](dialog__history-delete__80x24.ansi) | [txt](dialog__history-delete__120x40.txt) · [ansi](dialog__history-delete__120x40.ansi) | [txt](dialog__history-delete__200x60.txt) · [ansi](dialog__history-delete__200x60.ansi) |  |
| `dialog__quit` | O-DIALOG | [txt](dialog__quit__80x24.txt) · [ansi](dialog__quit__80x24.ansi) | [txt](dialog__quit__120x40.txt) · [ansi](dialog__quit__120x40.ansi) | [txt](dialog__quit__200x60.txt) · [ansi](dialog__quit__200x60.ansi) |  |
| `extensions__list` | V-EXT | [txt](extensions__list__80x24.txt) · [ansi](extensions__list__80x24.ansi) | [txt](extensions__list__120x40.txt) · [ansi](extensions__list__120x40.ansi) | [txt](extensions__list__200x60.txt) · [ansi](extensions__list__200x60.ansi) |  |
| `findings__detail-evidence` | V-FINDINGS | [txt](findings__detail-evidence__80x24.txt) · [ansi](findings__detail-evidence__80x24.ansi) | [txt](findings__detail-evidence__120x40.txt) · [ansi](findings__detail-evidence__120x40.ansi) | [txt](findings__detail-evidence__200x60.txt) · [ansi](findings__detail-evidence__200x60.ansi) |  |
| `findings__empty` | V-FINDINGS | [txt](findings__empty__80x24.txt) · [ansi](findings__empty__80x24.ansi) | [txt](findings__empty__120x40.txt) · [ansi](findings__empty__120x40.ansi) | [txt](findings__empty__200x60.txt) · [ansi](findings__empty__200x60.ansi) |  |
| `findings__list` | V-FINDINGS | [txt](findings__list__80x24.txt) · [ansi](findings__list__80x24.ansi) | [txt](findings__list__120x40.txt) · [ansi](findings__list__120x40.ansi) | [txt](findings__list__200x60.txt) · [ansi](findings__list__200x60.ansi) |  |
| `held__empty` | V-HELD | [txt](held__empty__80x24.txt) · [ansi](held__empty__80x24.ansi) | [txt](held__empty__120x40.txt) · [ansi](held__empty__120x40.ansi) | [txt](held__empty__200x60.txt) · [ansi](held__empty__200x60.ansi) |  |
| `held__parked-response` | V-HELD | [txt](held__parked-response__80x24.txt) · [ansi](held__parked-response__80x24.ansi) | [txt](held__parked-response__120x40.txt) · [ansi](held__parked-response__120x40.ansi) | [txt](held__parked-response__200x60.txt) · [ansi](held__parked-response__200x60.ansi) |  |
| `insertion__checks-menu` | O-QCAST, M-INS | [txt](insertion__checks-menu__80x24.txt) · [ansi](insertion__checks-menu__80x24.ansi) | [txt](insertion__checks-menu__120x40.txt) · [ansi](insertion__checks-menu__120x40.ansi) | [txt](insertion__checks-menu__200x60.txt) · [ansi](insertion__checks-menu__200x60.ansi) |  |
| `insertion__reveal` | M-INS | [txt](insertion__reveal__80x24.txt) · [ansi](insertion__reveal__80x24.ansi) | [txt](insertion__reveal__120x40.txt) · [ansi](insertion__reveal__120x40.ansi) | [txt](insertion__reveal__200x60.txt) · [ansi](insertion__reveal__200x60.ansi) |  |
| `jobs__scans-empty` | V-SCANS | [txt](jobs__scans-empty__80x24.txt) · [ansi](jobs__scans-empty__80x24.ansi) | [txt](jobs__scans-empty__120x40.txt) · [ansi](jobs__scans-empty__120x40.ansi) | [txt](jobs__scans-empty__200x60.txt) · [ansi](jobs__scans-empty__200x60.ansi) |  |
| `jobs__scans-issues` | V-SCANS | [txt](jobs__scans-issues__80x24.txt) · [ansi](jobs__scans-issues__80x24.ansi) | [txt](jobs__scans-issues__120x40.txt) · [ansi](jobs__scans-issues__120x40.ansi) | [txt](jobs__scans-issues__200x60.txt) · [ansi](jobs__scans-issues__200x60.ansi) |  |
| `jobs__scans-tasks` | V-SCANS | [txt](jobs__scans-tasks__80x24.txt) · [ansi](jobs__scans-tasks__80x24.ansi) | [txt](jobs__scans-tasks__120x40.txt) · [ansi](jobs__scans-tasks__120x40.ansi) | [txt](jobs__scans-tasks__200x60.txt) · [ansi](jobs__scans-tasks__200x60.ansi) |  |
| `jobs__tools-empty` | V-JOBS | [txt](jobs__tools-empty__80x24.txt) · [ansi](jobs__tools-empty__80x24.ansi) | [txt](jobs__tools-empty__120x40.txt) · [ansi](jobs__tools-empty__120x40.ansi) | [txt](jobs__tools-empty__200x60.txt) · [ansi](jobs__tools-empty__200x60.ansi) |  |
| `map__creds` | V-MAP-CREDS | [txt](map__creds__80x24.txt) · [ansi](map__creds__80x24.ansi) | [txt](map__creds__120x40.txt) · [ansi](map__creds__120x40.ansi) | [txt](map__creds__200x60.txt) · [ansi](map__creds__200x60.ansi) |  |
| `map__empty` | V-MAP-TREE | [txt](map__empty__80x24.txt) · [ansi](map__empty__80x24.ansi) | [txt](map__empty__120x40.txt) · [ansi](map__empty__120x40.ansi) | [txt](map__empty__200x60.txt) · [ansi](map__empty__200x60.ansi) |  |
| `map__node-card` | V-MAP-CARD | [txt](map__node-card__80x24.txt) · [ansi](map__node-card__80x24.ansi) | [txt](map__node-card__120x40.txt) · [ansi](map__node-card__120x40.ansi) | [txt](map__node-card__200x60.txt) · [ansi](map__node-card__200x60.ansi) |  |
| `map__row-menu` | O-MENU, V-MAP-TREE | [txt](map__row-menu__80x24.txt) · [ansi](map__row-menu__80x24.ansi) | [txt](map__row-menu__120x40.txt) · [ansi](map__row-menu__120x40.ansi) | [txt](map__row-menu__200x60.txt) · [ansi](map__row-menu__200x60.ansi) |  |
| `map__scope` | V-MAP-SCOPE | [txt](map__scope__80x24.txt) · [ansi](map__scope__80x24.ansi) | [txt](map__scope__120x40.txt) · [ansi](map__scope__120x40.ansi) | [txt](map__scope__200x60.txt) · [ansi](map__scope__200x60.ansi) |  |
| `map__surface` | V-MAP-TREE, V-MAP-CARD | [txt](map__surface__80x24.txt) · [ansi](map__surface__80x24.ansi) | [txt](map__surface__120x40.txt) · [ansi](map__surface__120x40.ansi) | [txt](map__surface__200x60.txt) · [ansi](map__surface__200x60.ansi) |  |
| `mode__mark-rows` | M-MARK, S-STATUS | [txt](mode__mark-rows__80x24.txt) · [ansi](mode__mark-rows__80x24.ansi) | [txt](mode__mark-rows__120x40.txt) · [ansi](mode__mark-rows__120x40.ansi) | [txt](mode__mark-rows__200x60.txt) · [ansi](mode__mark-rows__200x60.ansi) |  |
| `mode__resize-panes` | M-RESIZE, S-STATUS | [txt](mode__resize-panes__80x24.txt) · [ansi](mode__resize-panes__80x24.ansi) | [txt](mode__resize-panes__120x40.txt) · [ansi](mode__resize-panes__120x40.ansi) | [txt](mode__resize-panes__200x60.txt) · [ansi](mode__resize-panes__200x60.ansi) |  |
| `onboarding__terminal` | O-TERM | [txt](onboarding__terminal__80x24.txt) · [ansi](onboarding__terminal__80x24.ansi) | [txt](onboarding__terminal__120x40.txt) · [ansi](onboarding__terminal__120x40.ansi) | [txt](onboarding__terminal__200x60.txt) · [ansi](onboarding__terminal__200x60.ansi) |  |
| `onboarding__terminal-first-start` | O-TERM | [txt](onboarding__terminal-first-start__80x24.txt) · [ansi](onboarding__terminal-first-start__80x24.ansi) | [txt](onboarding__terminal-first-start__120x40.txt) · [ansi](onboarding__terminal-first-start__120x40.ansi) | [txt](onboarding__terminal-first-start__200x60.txt) · [ansi](onboarding__terminal-first-start__200x60.ansi) |  |
| `onboarding__walkthrough-authorized` | O-WALK | [txt](onboarding__walkthrough-authorized__80x24.txt) · [ansi](onboarding__walkthrough-authorized__80x24.ansi) | [txt](onboarding__walkthrough-authorized__120x40.txt) · [ansi](onboarding__walkthrough-authorized__120x40.ansi) | [txt](onboarding__walkthrough-authorized__200x60.txt) · [ansi](onboarding__walkthrough-authorized__200x60.ansi) |  |
| `onboarding__walkthrough-ca` | O-WALK | [txt](onboarding__walkthrough-ca__80x24.txt) · [ansi](onboarding__walkthrough-ca__80x24.ansi) | [txt](onboarding__walkthrough-ca__120x40.txt) · [ansi](onboarding__walkthrough-ca__120x40.ansi) | [txt](onboarding__walkthrough-ca__200x60.txt) · [ansi](onboarding__walkthrough-ca__200x60.ansi) |  |
| `onboarding__walkthrough-check` | O-WALK | [txt](onboarding__walkthrough-check__80x24.txt) · [ansi](onboarding__walkthrough-check__80x24.ansi) | [txt](onboarding__walkthrough-check__120x40.txt) · [ansi](onboarding__walkthrough-check__120x40.ansi) | [txt](onboarding__walkthrough-check__200x60.txt) · [ansi](onboarding__walkthrough-check__200x60.ansi) |  |
| `onboarding__walkthrough-proxy` | O-WALK | [txt](onboarding__walkthrough-proxy__80x24.txt) · [ansi](onboarding__walkthrough-proxy__80x24.ansi) | [txt](onboarding__walkthrough-proxy__120x40.txt) · [ansi](onboarding__walkthrough-proxy__120x40.ansi) | [txt](onboarding__walkthrough-proxy__200x60.txt) · [ansi](onboarding__walkthrough-proxy__200x60.ansi) |  |
| `overlay__copy-as` | O-MENU | [txt](overlay__copy-as__80x24.txt) · [ansi](overlay__copy-as__80x24.ansi) | [txt](overlay__copy-as__120x40.txt) · [ansi](overlay__copy-as__120x40.ansi) | [txt](overlay__copy-as__200x60.txt) · [ansi](overlay__copy-as__200x60.ansi) |  |
| `overlay__go-menu` | O-GO | [txt](overlay__go-menu__80x24.txt) · [ansi](overlay__go-menu__80x24.ansi) | [txt](overlay__go-menu__120x40.txt) · [ansi](overlay__go-menu__120x40.ansi) | [txt](overlay__go-menu__200x60.txt) · [ansi](overlay__go-menu__200x60.ansi) |  |
| `overlay__go-to-id` | O-PROMPT | [txt](overlay__go-to-id__80x24.txt) · [ansi](overlay__go-to-id__80x24.ansi) | [txt](overlay__go-to-id__120x40.txt) · [ansi](overlay__go-to-id__120x40.ansi) | [txt](overlay__go-to-id__200x60.txt) · [ansi](overlay__go-to-id__200x60.ansi) |  |
| `overlay__help` | O-HELP | [txt](overlay__help__80x24.txt) · [ansi](overlay__help__80x24.ansi) | [txt](overlay__help__120x40.txt) · [ansi](overlay__help__120x40.ansi) | [txt](overlay__help__200x60.txt) · [ansi](overlay__help__200x60.ansi) |  |
| `overlay__help-filtered` | O-HELP | [txt](overlay__help-filtered__80x24.txt) · [ansi](overlay__help-filtered__80x24.ansi) | [txt](overlay__help-filtered__120x40.txt) · [ansi](overlay__help-filtered__120x40.ansi) | [txt](overlay__help-filtered__200x60.txt) · [ansi](overlay__help-filtered__200x60.ansi) |  |
| `overlay__lens-menu` | O-MENU | [txt](overlay__lens-menu__80x24.txt) · [ansi](overlay__lens-menu__80x24.ansi) | [txt](overlay__lens-menu__120x40.txt) · [ansi](overlay__lens-menu__120x40.ansi) | [txt](overlay__lens-menu__200x60.txt) · [ansi](overlay__lens-menu__200x60.ansi) |  |
| `overlay__mode-menu` | O-MODE | [txt](overlay__mode-menu__80x24.txt) · [ansi](overlay__mode-menu__80x24.ansi) | [txt](overlay__mode-menu__120x40.txt) · [ansi](overlay__mode-menu__120x40.ansi) | [txt](overlay__mode-menu__200x60.txt) · [ansi](overlay__mode-menu__200x60.ansi) |  |
| `overlay__palette-empty` | O-PALETTE | [txt](overlay__palette-empty__80x24.txt) · [ansi](overlay__palette-empty__80x24.ansi) | [txt](overlay__palette-empty__120x40.txt) · [ansi](overlay__palette-empty__120x40.ansi) | [txt](overlay__palette-empty__200x60.txt) · [ansi](overlay__palette-empty__200x60.ansi) |  |
| `overlay__palette-nomatch` | O-PALETTE | [txt](overlay__palette-nomatch__80x24.txt) · [ansi](overlay__palette-nomatch__80x24.ansi) | [txt](overlay__palette-nomatch__120x40.txt) · [ansi](overlay__palette-nomatch__120x40.ansi) | [txt](overlay__palette-nomatch__200x60.txt) · [ansi](overlay__palette-nomatch__200x60.ansi) |  |
| `overlay__palette-query` | O-PALETTE | [txt](overlay__palette-query__80x24.txt) · [ansi](overlay__palette-query__80x24.ansi) | [txt](overlay__palette-query__120x40.txt) · [ansi](overlay__palette-query__120x40.ansi) | [txt](overlay__palette-query__200x60.txt) · [ansi](overlay__palette-query__200x60.ansi) |  |
| `overlay__projects-new` | O-PROJECTS | [txt](overlay__projects-new__80x24.txt) · [ansi](overlay__projects-new__80x24.ansi) | [txt](overlay__projects-new__120x40.txt) · [ansi](overlay__projects-new__120x40.ansi) | [txt](overlay__projects-new__200x60.txt) · [ansi](overlay__projects-new__200x60.ansi) |  |
| `overlay__projects-open` | O-PROJECTS | [txt](overlay__projects-open__80x24.txt) · [ansi](overlay__projects-open__80x24.ansi) | [txt](overlay__projects-open__120x40.txt) · [ansi](overlay__projects-open__120x40.ansi) | [txt](overlay__projects-open__200x60.txt) · [ansi](overlay__projects-open__200x60.ansi) |  |
| `overlay__row-menu` | O-MENU | [txt](overlay__row-menu__80x24.txt) · [ansi](overlay__row-menu__80x24.ansi) | [txt](overlay__row-menu__120x40.txt) · [ansi](overlay__row-menu__120x40.ansi) | [txt](overlay__row-menu__200x60.txt) · [ansi](overlay__row-menu__200x60.ansi) |  |
| `overlay__space-menu` | O-SPACE | [txt](overlay__space-menu__80x24.txt) · [ansi](overlay__space-menu__80x24.ansi) | [txt](overlay__space-menu__120x40.txt) · [ansi](overlay__space-menu__120x40.ansi) | [txt](overlay__space-menu__200x60.txt) · [ansi](overlay__space-menu__200x60.ansi) |  |
| `recast__attempts` | V-RECAST, S-CTX | [txt](recast__attempts__80x24.txt) · [ansi](recast__attempts__80x24.ansi) | [txt](recast__attempts__120x40.txt) · [ansi](recast__attempts__120x40.ansi) | [txt](recast__attempts__200x60.txt) · [ansi](recast__attempts__200x60.ansi) |  |
| `recast__classic` | V-RECAST, S-TABBAR | [txt](recast__classic__80x24.txt) · [ansi](recast__classic__80x24.ansi) | [txt](recast__classic__120x40.txt) · [ansi](recast__classic__120x40.ansi) | [txt](recast__classic__200x60.txt) · [ansi](recast__classic__200x60.ansi) |  |
| `recast__empty` | V-RECAST, S-CTX | [txt](recast__empty__80x24.txt) · [ansi](recast__empty__80x24.ansi) | [txt](recast__empty__120x40.txt) · [ansi](recast__empty__120x40.ansi) | [txt](recast__empty__200x60.txt) · [ansi](recast__empty__200x60.ansi) |  |
| `recast__group-dialog` | V-GROUP | [txt](recast__group-dialog__80x24.txt) · [ansi](recast__group-dialog__80x24.ansi) | [txt](recast__group-dialog__120x40.txt) · [ansi](recast__group-dialog__120x40.ansi) | [txt](recast__group-dialog__200x60.txt) · [ansi](recast__group-dialog__200x60.ansi) |  |
| `recast__inspector` | V-CASTSET | [txt](recast__inspector__80x24.txt) · [ansi](recast__inspector__80x24.ansi) | [txt](recast__inspector__120x40.txt) · [ansi](recast__inspector__120x40.ansi) | [txt](recast__inspector__200x60.txt) · [ansi](recast__inspector__200x60.ansi) |  |
| `recast__inspector-options` | V-CASTSET | [txt](recast__inspector-options__80x24.txt) · [ansi](recast__inspector-options__80x24.ansi) | [txt](recast__inspector-options__120x40.txt) · [ansi](recast__inspector-options__120x40.ansi) | [txt](recast__inspector-options__200x60.txt) · [ansi](recast__inspector-options__200x60.ansi) |  |
| `recast__menu` | O-MENU, V-RECAST | [txt](recast__menu__80x24.txt) · [ansi](recast__menu__80x24.ansi) | [txt](recast__menu__120x40.txt) · [ansi](recast__menu__120x40.ansi) | [txt](recast__menu__200x60.txt) · [ansi](recast__menu__200x60.ansi) |  |
| `recast__request` | V-RECAST, S-CTX | [txt](recast__request__80x24.txt) · [ansi](recast__request__80x24.ansi) | [txt](recast__request__120x40.txt) · [ansi](recast__request__120x40.ansi) | [txt](recast__request__200x60.txt) · [ansi](recast__request__200x60.ansi) |  |
| `recast__response` | V-RECAST, S-CTX | [txt](recast__response__80x24.txt) · [ansi](recast__response__80x24.ansi) | [txt](recast__response__120x40.txt) · [ansi](recast__response__120x40.ansi) | [txt](recast__response__200x60.txt) · [ansi](recast__response__200x60.ansi) |  |
| `recast__target-edit` | V-RECAST, S-CTX | [txt](recast__target-edit__80x24.txt) · [ansi](recast__target-edit__80x24.ansi) | [txt](recast__target-edit__120x40.txt) · [ansi](recast__target-edit__120x40.ansi) | [txt](recast__target-edit__200x60.txt) · [ansi](recast__target-edit__200x60.ansi) |  |
| `ritual__empty` | V-RITUAL | [txt](ritual__empty__80x24.txt) · [ansi](ritual__empty__80x24.ansi) | [txt](ritual__empty__120x40.txt) · [ansi](ritual__empty__120x40.ansi) | [txt](ritual__empty__200x60.txt) · [ansi](ritual__empty__200x60.ansi) |  |
| `ritual__options` | V-RITUAL | [txt](ritual__options__80x24.txt) · [ansi](ritual__options__80x24.ansi) | [txt](ritual__options__120x40.txt) · [ansi](ritual__options__120x40.ansi) | [txt](ritual__options__200x60.txt) · [ansi](ritual__options__200x60.ansi) |  |
| `ritual__payloads` | V-RITUAL | [txt](ritual__payloads__80x24.txt) · [ansi](ritual__payloads__80x24.ansi) | [txt](ritual__payloads__120x40.txt) · [ansi](ritual__payloads__120x40.ansi) | [txt](ritual__payloads__200x60.txt) · [ansi](ritual__payloads__200x60.ansi) |  |
| `ritual__positions` | V-RITUAL | [txt](ritual__positions__80x24.txt) · [ansi](ritual__positions__80x24.ansi) | [txt](ritual__positions__120x40.txt) · [ansi](ritual__positions__120x40.ansi) | [txt](ritual__positions__200x60.txt) · [ansi](ritual__positions__200x60.ansi) |  |
| `ritual__results` | V-RITUAL | [txt](ritual__results__80x24.txt) · [ansi](ritual__results__80x24.ansi) | [txt](ritual__results__120x40.txt) · [ansi](ritual__results__120x40.ansi) | [txt](ritual__results__200x60.txt) · [ansi](ritual__results__200x60.ansi) |  |
| `settings__section-focused` | V-SETTINGS | [txt](settings__section-focused__80x24.txt) · [ansi](settings__section-focused__80x24.ansi) | [txt](settings__section-focused__120x40.txt) · [ansi](settings__section-focused__120x40.ansi) | [txt](settings__section-focused__200x60.txt) · [ansi](settings__section-focused__200x60.ansi) |  |
| `settings__sections` | V-SETTINGS | [txt](settings__sections__80x24.txt) · [ansi](settings__sections__80x24.ansi) | [txt](settings__sections__120x40.txt) · [ansi](settings__sections__120x40.ansi) | [txt](settings__sections__200x60.txt) · [ansi](settings__sections__200x60.ansi) |  |
| `signals__canary-empty` | V-CANARY | [txt](signals__canary-empty__80x24.txt) · [ansi](signals__canary-empty__80x24.ansi) | [txt](signals__canary-empty__120x40.txt) · [ansi](signals__canary-empty__120x40.ansi) | [txt](signals__canary-empty__200x60.txt) · [ansi](signals__canary-empty__200x60.ansi) |  |
| `signals__oracle-interaction` | V-ORACLE | [txt](signals__oracle-interaction__80x24.txt) · [ansi](signals__oracle-interaction__80x24.ansi) | [txt](signals__oracle-interaction__120x40.txt) · [ansi](signals__oracle-interaction__120x40.ansi) | [txt](signals__oracle-interaction__200x60.txt) · [ansi](signals__oracle-interaction__200x60.ansi) |  |
| `signals__oracle-off` | V-ORACLE | [txt](signals__oracle-off__80x24.txt) · [ansi](signals__oracle-off__80x24.ansi) | [txt](signals__oracle-off__120x40.txt) · [ansi](signals__oracle-off__120x40.ansi) | [txt](signals__oracle-off__200x60.txt) · [ansi](signals__oracle-off__200x60.ansi) |  |
| `target__services-classic` | V-CL-SERVICES | [txt](target__services-classic__80x24.txt) · [ansi](target__services-classic__80x24.ansi) | [txt](target__services-classic__120x40.txt) · [ansi](target__services-classic__120x40.ansi) | [txt](target__services-classic__200x60.txt) · [ansi](target__services-classic__200x60.ansi) |  |
| `toast__error` | S-TOAST, S-STATUS | [txt](toast__error__80x24.txt) · [ansi](toast__error__80x24.ansi) | [txt](toast__error__120x40.txt) · [ansi](toast__error__120x40.ansi) | [txt](toast__error__200x60.txt) · [ansi](toast__error__200x60.ansi) |  |
| `toast__success` | S-TOAST, S-STATUS | [txt](toast__success__80x24.txt) · [ansi](toast__success__80x24.ansi) | [txt](toast__success__120x40.txt) · [ansi](toast__success__120x40.ansi) | [txt](toast__success__200x60.txt) · [ansi](toast__success__200x60.ansi) |  |
| `traffic__all-logger` | V-LOG | [txt](traffic__all-logger__80x24.txt) · [ansi](traffic__all-logger__80x24.ansi) | [txt](traffic__all-logger__120x40.txt) · [ansi](traffic__all-logger__120x40.ansi) | [txt](traffic__all-logger__200x60.txt) · [ansi](traffic__all-logger__200x60.ansi) |  |
| `traffic__classic` | V-TRAFFIC, S-TABBAR, S-PANE | [txt](traffic__classic__80x24.txt) · [ansi](traffic__classic__80x24.ansi) | [txt](traffic__classic__120x40.txt) · [ansi](traffic__classic__120x40.ansi) | [txt](traffic__classic__200x60.txt) · [ansi](traffic__classic__200x60.ansi) |  |
| `traffic__empty` | V-TRAFFIC, V-EDITOR | [txt](traffic__empty__80x24.txt) · [ansi](traffic__empty__80x24.ansi) | [txt](traffic__empty__120x40.txt) · [ansi](traffic__empty__120x40.ansi) | [txt](traffic__empty__200x60.txt) · [ansi](traffic__empty__200x60.ansi) |  |
| `traffic__exchange-open` | V-EXCH, S-EXL | [txt](traffic__exchange-open__80x24.txt) · [ansi](traffic__exchange-open__80x24.ansi) | [txt](traffic__exchange-open__120x40.txt) · [ansi](traffic__exchange-open__120x40.ansi) | [txt](traffic__exchange-open__200x60.txt) · [ansi](traffic__exchange-open__200x60.ansi) |  |
| `traffic__failed-row` | V-TRAFFIC, V-EDITOR | [txt](traffic__failed-row__80x24.txt) · [ansi](traffic__failed-row__80x24.ansi) | [txt](traffic__failed-row__120x40.txt) · [ansi](traffic__failed-row__120x40.ansi) | [txt](traffic__failed-row__200x60.txt) · [ansi](traffic__failed-row__200x60.ansi) |  |
| `traffic__filter-applied` | V-TRAFFIC, S-CTX | [txt](traffic__filter-applied__80x24.txt) · [ansi](traffic__filter-applied__80x24.ansi) | [txt](traffic__filter-applied__120x40.txt) · [ansi](traffic__filter-applied__120x40.ansi) | [txt](traffic__filter-applied__200x60.txt) · [ansi](traffic__filter-applied__200x60.ansi) |  |
| `traffic__filter-nomatch` | V-TRAFFIC, S-CTX | [txt](traffic__filter-nomatch__80x24.txt) · [ansi](traffic__filter-nomatch__80x24.ansi) | [txt](traffic__filter-nomatch__120x40.txt) · [ansi](traffic__filter-nomatch__120x40.ansi) | [txt](traffic__filter-nomatch__200x60.txt) · [ansi](traffic__filter-nomatch__200x60.ansi) |  |
| `traffic__filter-typing` | V-TRAFFIC, S-CTX | [txt](traffic__filter-typing__80x24.txt) · [ansi](traffic__filter-typing__80x24.ansi) | [txt](traffic__filter-typing__120x40.txt) · [ansi](traffic__filter-typing__120x40.ansi) | [txt](traffic__filter-typing__200x60.txt) · [ansi](traffic__filter-typing__200x60.ansi) |  |
| `traffic__intercept-on` | M-ICPT, S-STATUS, S-RAIL | [txt](traffic__intercept-on__80x24.txt) · [ansi](traffic__intercept-on__80x24.ansi) | [txt](traffic__intercept-on__120x40.txt) · [ansi](traffic__intercept-on__120x40.ansi) | [txt](traffic__intercept-on__200x60.txt) · [ansi](traffic__intercept-on__200x60.ansi) |  |
| `traffic__long-url` | V-TRAFFIC, V-EDITOR | [txt](traffic__long-url__80x24.txt) · [ansi](traffic__long-url__80x24.ansi) | [txt](traffic__long-url__120x40.txt) · [ansi](traffic__long-url__120x40.ansi) | [txt](traffic__long-url__200x60.txt) · [ansi](traffic__long-url__200x60.ansi) |  |
| `traffic__many-rows` | V-TRAFFIC, V-EDITOR | [txt](traffic__many-rows__80x24.txt) · [ansi](traffic__many-rows__80x24.ansi) | [txt](traffic__many-rows__120x40.txt) · [ansi](traffic__many-rows__120x40.ansi) | [txt](traffic__many-rows__200x60.txt) · [ansi](traffic__many-rows__200x60.ansi) |  |
| `traffic__non-utf8` | V-TRAFFIC, V-EDITOR | [txt](traffic__non-utf8__80x24.txt) · [ansi](traffic__non-utf8__80x24.ansi) | [txt](traffic__non-utf8__120x40.txt) · [ansi](traffic__non-utf8__120x40.ansi) | [txt](traffic__non-utf8__200x60.txt) · [ansi](traffic__non-utf8__200x60.ansi) |  |
| `traffic__peek-brief` | V-EXCH | [txt](traffic__peek-brief__80x24.txt) · [ansi](traffic__peek-brief__80x24.ansi) | [txt](traffic__peek-brief__120x40.txt) · [ansi](traffic__peek-brief__120x40.ansi) | [txt](traffic__peek-brief__200x60.txt) · [ansi](traffic__peek-brief__200x60.ansi) |  |
| `traffic__peek-open` | V-EXCH | [txt](traffic__peek-open__80x24.txt) · [ansi](traffic__peek-open__80x24.ansi) | [txt](traffic__peek-open__120x40.txt) · [ansi](traffic__peek-open__120x40.ansi) | [txt](traffic__peek-open__200x60.txt) · [ansi](traffic__peek-open__200x60.ansi) |  |
| `traffic__populated` | V-TRAFFIC, V-EXCH, S-CTX, S-EXL, S-RAIL, S-STATUS, S-PANE | [txt](traffic__populated__80x24.txt) · [ansi](traffic__populated__80x24.ansi) | [txt](traffic__populated__120x40.txt) · [ansi](traffic__populated__120x40.ansi) | [txt](traffic__populated__200x60.txt) · [ansi](traffic__populated__200x60.ansi) |  |
| `traffic__proxy-stopped` | V-TRAFFIC, S-STATUS | [txt](traffic__proxy-stopped__80x24.txt) · [ansi](traffic__proxy-stopped__80x24.ansi) | [txt](traffic__proxy-stopped__120x40.txt) · [ansi](traffic__proxy-stopped__120x40.ansi) | [txt](traffic__proxy-stopped__200x60.txt) · [ansi](traffic__proxy-stopped__200x60.ansi) |  |
| `traffic__sockets` | V-WS | [txt](traffic__sockets__80x24.txt) · [ansi](traffic__sockets__80x24.ansi) | [txt](traffic__sockets__120x40.txt) · [ansi](traffic__sockets__120x40.ansi) | [txt](traffic__sockets__200x60.txt) · [ansi](traffic__sockets__200x60.ansi) |  |
| `traffic__sockets-empty` | V-WS | [txt](traffic__sockets-empty__80x24.txt) · [ansi](traffic__sockets-empty__80x24.ansi) | [txt](traffic__sockets-empty__120x40.txt) · [ansi](traffic__sockets-empty__120x40.ansi) | [txt](traffic__sockets-empty__200x60.txt) · [ansi](traffic__sockets-empty__200x60.ansi) |  |
| `traffic__too-small` | S-SMALL | — | — | — | [50x14](traffic__too-small__50x14.txt), [60x16](traffic__too-small__60x16.txt) |
| `transmuter__empty` | V-TRANSMUTER | [txt](transmuter__empty__80x24.txt) · [ansi](transmuter__empty__80x24.ansi) | [txt](transmuter__empty__120x40.txt) · [ansi](transmuter__empty__120x40.ansi) | [txt](transmuter__empty__200x60.txt) · [ansi](transmuter__empty__200x60.ansi) |  |
| `transmuter__input` | V-TRANSMUTER | [txt](transmuter__input__80x24.txt) · [ansi](transmuter__input__80x24.ansi) | [txt](transmuter__input__120x40.txt) · [ansi](transmuter__input__120x40.ansi) | [txt](transmuter__input__200x60.txt) · [ansi](transmuter__input__200x60.ansi) |  |
| `transmuter__smart-decode` | V-TRANSMUTER | [txt](transmuter__smart-decode__80x24.txt) · [ansi](transmuter__smart-decode__80x24.ansi) | [txt](transmuter__smart-decode__120x40.txt) · [ansi](transmuter__smart-decode__120x40.ansi) | [txt](transmuter__smart-decode__200x60.txt) · [ansi](transmuter__smart-decode__200x60.ansi) |  |
| `tutorial__chapter-two` | O-TUT-STEP | [txt](tutorial__chapter-two__80x24.txt) · [ansi](tutorial__chapter-two__80x24.ansi) | [txt](tutorial__chapter-two__120x40.txt) · [ansi](tutorial__chapter-two__120x40.ansi) | [txt](tutorial__chapter-two__200x60.txt) · [ansi](tutorial__chapter-two__200x60.ansi) |  |
| `tutorial__last-card` | O-TUT-LAST | [txt](tutorial__last-card__80x24.txt) · [ansi](tutorial__last-card__80x24.ansi) | [txt](tutorial__last-card__120x40.txt) · [ansi](tutorial__last-card__120x40.ansi) | [txt](tutorial__last-card__200x60.txt) · [ansi](tutorial__last-card__200x60.ansi) |  |
| `tutorial__map` | O-TUT-MAP | [txt](tutorial__map__80x24.txt) · [ansi](tutorial__map__80x24.ansi) | [txt](tutorial__map__120x40.txt) · [ansi](tutorial__map__120x40.ansi) | [txt](tutorial__map__200x60.txt) · [ansi](tutorial__map__200x60.ansi) |  |
| `tutorial__practice` | O-PRACTICE | [txt](tutorial__practice__80x24.txt) · [ansi](tutorial__practice__80x24.ansi) | [txt](tutorial__practice__120x40.txt) · [ansi](tutorial__practice__120x40.ansi) | [txt](tutorial__practice__200x60.txt) · [ansi](tutorial__practice__200x60.ansi) |  |
| `tutorial__question` | O-TUT-Q | [txt](tutorial__question__80x24.txt) · [ansi](tutorial__question__80x24.ansi) | [txt](tutorial__question__120x40.txt) · [ansi](tutorial__question__120x40.ansi) | [txt](tutorial__question__200x60.txt) · [ansi](tutorial__question__200x60.ansi) |  |
| `tutorial__step-look` | O-TUT-STEP | [txt](tutorial__step-look__80x24.txt) · [ansi](tutorial__step-look__80x24.ansi) | [txt](tutorial__step-look__120x40.txt) · [ansi](tutorial__step-look__120x40.ansi) | [txt](tutorial__step-look__200x60.txt) · [ansi](tutorial__step-look__200x60.ansi) |  |
| `tutorial__step-press` | O-TUT-STEP | [txt](tutorial__step-press__80x24.txt) · [ansi](tutorial__step-press__80x24.ansi) | [txt](tutorial__step-press__120x40.txt) · [ansi](tutorial__step-press__120x40.ansi) | [txt](tutorial__step-press__200x60.txt) · [ansi](tutorial__step-press__200x60.ansi) |  |


## Real binary in tmux (`tmux/`)

`tmux/hx.sh` (isolated tmux server per instance, own config/data/HOME, `HEXE_KEYCHAIN=memory`)
drives `target/debug/hexe --example` against its own loopback demo shop. `tmux/cap_all.sh`
captures, `tmux/diff_all.sh` compares with the harness. Verdicts are in `tmux/CROSSCHECK.md`:
layout identical for every compared view; **no real-binary bugs**; the harness misses these real
states (now captured only in `tmux/`):

| Real state | tmux capture | Harness gap |
|---|---|---|
| Row context menu **with pivot section** (`Pivot · request #11`, Related, Enrich) | `tmux/overlay__row-menu-click__*`, `-altm`, `-dot` | no engine → no pivot rows |
| Status line `◆ example` project chip; Go menu `Close example project` | `tmux/overlay__space-menu__*`, `tmux/overlay__go-menu__*` | harness is not an example project |
| First-visit tour / tip callouts (Map, Recast, Jobs, Signals, insertion) | `tmux/map__first-visit-tour__*`, `tmux/recast__first-visit__*` | no progress file in memory |
| Map with one host: Facts / Services / Next card sections | `tmux/map__surface__*` | different fake data |
| Recast after real casts: `attempts 1 201 2 201`, `· auto length` | `tmux/recast__after-f5__*`, `tmux/recast__after-ctrl-space__*` | fake attempts |
| NO_COLOR and 16-colour renders | `tmux/traffic__populated-nocolor__120x40`, `-16col`, `tmux/overlay__space-menu-*`, `tmux/dialog__quit-*` | harness renders truecolor only |
| Quit restores the terminal (alt screen off, no mouse flags, cursor on) | `tmux/real__after-quit__120x40` | real-only |
| Gutter drag in the lens shell did nothing; Resize mode works | `tmux/real__drag-gutter__120x40`, `tmux/real__resize-mode-right__120x40` | real-only (audit A-650) |

## Views and states not captured

| View ID / state | Reason |
|---|---|
| O-MENU pivot section (harness) | rows are the engine graph's reply; captured in tmux instead |
| V-HELD parked **request** | needs the intercept view's private `park()`; `held__parked-response` uses the public fixture |
| V-RECAST failed send | needs Recast's private send state or a live engine; `traffic__failed-row` shows a failed exchange |
| V-CANARY populated | engine `CanaryEngine` snapshot; populated fixture is private to canary tests |
| O-APPR with handoff cards | handoff time reads the wall clock; would not be stable between runs (window off/running captured) |
| O-APPR-T3 Tier-3 run panel | needs a run; not scripted (its own snapshot tests exist under `apprentice/snapshots`) |
| O-SCRY | needs two loaded exchanges from history; not scripted |
| O-CASTFORM | not scripted (menu row → form needs a target); follow-up |
| O-TIP, O-TOUR | need the tutorial progress file and a first visit; tmux has the real ones |
| O-STARTUP | drawn by `startup.rs` before `AppState` exists |
| O-EXTED | hexe draws nothing while `$EDITOR` runs |
| V-RENDER pictures | need a graphics protocol and the render worker; text cannot show them |
| V-EVIDENCE, V-MAP-URLS, V-RUN dialogs, V-CL-SITEMAP, V-CL-GRAPH, V-PLUGIN | not scripted in this pass (need scan issue / URL import / service actions / plugin fixtures); listed as harness follow-ups (WP-01 adds them first) |
| V-JOBS managed browser | needs a Chromium process |
| S-HOVER | hover paint is in every `.ansi` with a pointer; no dedicated state |
| CLI errors, crash line | printed to stderr outside the TUI |

## Harness follow-ups (for WP-01)

1. Attach a `FakeEngine` graph reply so the pivot section renders (row menu, Map card).
2. Colour-depth variants: render a scenario at 16 colours and `none` (`App::styled_at`) and write `__c16`/`__none` captures.
3. Scenarios for O-SCRY, O-CASTFORM, O-APPR-T3, V-EVIDENCE, V-MAP-URLS, V-RUN, V-PLUGIN, V-CANARY populated, V-HELD parked request, V-RECAST failed send.
4. A 60×20 size for the main views (the floor the redesign keeps).
5. `tmux/hx.sh` `stty -a | head -3` hides `echo`/`icanon`; use `head -6`.
