# WP-01 — Theme tokens, palettes, colour depth, glyph table

**Size:** M · **Depends on:** — · **Wave:** 1 (parallel with WP-04)

## Goal

Give the whole app (and later plugins) the colour roles, palettes, 16-colour / `none` mappings
and glyph table of the redesign, **in the theme layer only**. No view changes layout in this
package; views adopt the new helpers in their own packages. After WP-01 a user can pick
`graphite`, `graphite-light`, `nightshade`, `high-contrast` or `high-contrast-light`, the 16-colour
accent no longer collides with warn/info, disabled text passes 3:1 on surfaces, and every glyph has
a plain fallback reachable through one function.

## REDESIGN sections

§2.2 Colour roles (tokens, palettes, 16-colour mapping, `none` mapping) · §2.4 Typography (no DIM)
· §2.5 Glyphs · §1 P5, P8.

## Files likely touched

- `crates/hexe-tui/src/theme/palette.rs` (tokens, swatches, palette ids)
- `crates/hexe-tui/src/theme/mod.rs` (Theme fields, helpers, contrast checks, build)
- `crates/hexe-tui/src/theme/styles.rs` (severity critical, new style helpers)
- `crates/hexe-tui/src/theme/detect.rs` (theme names: `graphite`, `graphite-light`, `nightshade`, `high-contrast`, `high-contrast-light`; `dark`/`light` stay as aliases)
- `crates/hexe-tui/src/theme/file.rs` (`inherits` accepts the new names; new token keys overridable)
- `crates/hexe-tui/src/theme/color.rs` (only if a new `Ansi` value is needed)
- `crates/hexe-tui/src/theme/tests.rs` (+ new test modules under `theme/`)
- `crates/hexe-tui/src/shell/glyphs.rs` (`Glyph` enum + `glyph()` with plain pairs)
- `crates/hexe-tui/src/config/settings.rs`, `config/schema.rs` (accepted `[ui] theme` values, Settings choices)
- `crates/hexe-tui/src/ui/tutorial.rs` — **only** the backdrop at `:656-680` (remove `Color::DarkGray` and DIM)
- `crates/hexe-tui/src/testkit/capture/wp_01.rs` (new) + one line in `testkit/capture/mod.rs`
- `docs/ux/theme.md` (§3 tokens, §4 contrast table, §5 16/none rows, §6 palettes), `docs/CONFIG.md` (`[ui] theme` values), `assets/config.default.toml` comment for `theme`

## Must NOT touch

`crates/hexe-tui/src/tools/**`, `shell/context_line.rs`, `shell/rail.rs`, `ui/status_bar.rs`,
`ui/menu.rs`, `ui/quick_menu.rs`, `keymap/**`, `assets/keymap.default.toml`, `action.rs`,
`app.rs`, `hit.rs`, `crates/hexe-core/**` (WP-04 and later packages own these).

## Tasks

1. **Palette ids.** Introduce a `PaletteId` (`Graphite`, `GraphiteLight`, `Nightshade`,
   `HighContrast`, `HighContrastLight`) with a base `Variant` (dark/light) that picks the
   16-colour column. `dark`/`light` resolve to `Graphite`/`GraphiteLight`; `auto` resolves to
   graphite or graphite-light by background as today; `ansi` stays the 16-colour cap.
2. **Tokens.** Add colour tokens `surface_raised`, `severity_critical` (style token
   `severity.critical`), `diff_add`, `diff_remove`, `diff_change` with dark/light c16 values and
   palette names, overridable in `theme.toml`. Add **role helpers** on `Theme`
   (pure, no allocation per call):
   - `http_status(code: Option<u16>) -> Style` — 1xx muted, 2xx ok, 3xx info, 4xx warn, 5xx danger,
     `None` muted; bold always.
   - `http_method(m: &[u8]) -> Style` — safe methods (`GET HEAD OPTIONS TRACE`) `text`, others
     `role.keyword` bold.
   - `severity(level)` including Critical (bold + underline in 16/none, `severity.critical` colour).
   - `scope(ScopeMark)` — in → ok, partly → warn, out → warn, excluded → text_disabled.
   - `diff(kind) -> Style` — background roles; 16-colour fg + reverse; none: reverse/underline.
   - `chip(on: bool) -> Style` — the "chip on" style (today hand-built `BOLD|REVERSED`), in all depths.
3. **Values.** Fill the swatches from REDESIGN §2.2 (truecolor hex + 256 index for all five
   palettes). Change `disabled` (dark `#636a76`→`#737a86`/244, light `#868d98`→`#737a86`/244);
   `control` keeps its old values. High-contrast palettes lift `role.*`, `highlight.*` and `escape`
   to ≥ 7:1 on `bg` (document the chosen hex in `theme.md` §6).
4. **16-colour mapping** (REDESIGN §2.2 table): accent/border_focus dark → BrightCyan, light →
   Magenta; warn light → Red; insertion c16 → reverse in both; role.literal dark → Cyan;
   severity and diff c16 values as specified. Keep "no colour carries meaning alone": the pairing
   column is the views' job, but the theme's state helpers already add reverse/underline/bold.
5. **`none` depth:** no SGR 2 (DIM) and no colour anywhere in theme output. Replace the tutorial
   backdrop's `Color::DarkGray` + DIM (`ui/tutorial.rs:656-680`) with the shared backdrop style
   (border token in truecolor/256/16, nothing in none).
6. **Contrast tests.** Run `contrast_checks` on **every built-in palette** (truecolor and 256 with
   the 0.5 tolerance), not only user themes. Add the pairs: `text_disabled` on `surface` ≥ 3.0;
   `text`/`text_muted` on `surface_raised` ≥ 7.0/4.5; `text` on `diff_*` ≥ 4.5; `severity_critical`
   on `bg` ≥ 4.5; `insertion` is **never** an fg (test: `candidate_mark` fg ≠ insertion). For the
   high-contrast palettes: text ≥ 13, muted ≥ 7, disabled ≥ 4.5, border ≥ 3 on `bg`.
   Add a **16-colour distinctness** test: for dark and light, `accent` ≠ `warn`, `accent` ≠ `info`,
   `accent` ≠ `danger`, `warn` ≠ `danger` (fg colour or modifiers differ).
7. **Glyph table.** In `shell/glyphs.rs` add `enum Glyph` for every row of REDESIGN §2.5 and
   `Glyphs::glyph(Glyph) -> &'static str` returning the Unicode or plain form; existing
   `Glyphs` functions stay and delegate. No view adopts it yet (later packages do), but a unit
   test asserts every variant has a single-width Unicode form and an ASCII plain form.
8. **Config and Settings.** `[ui] theme` accepts the new names (unknown → warning, keep default);
   Settings › Display lists them; `docs/CONFIG.md` and the default config comment name them.
   Default stays `auto` → graphite (Q-01).
9. **Captures.** New `testkit/capture/wp_01.rs`: render `traffic__populated`, `overlay__space-menu`,
   `dialog__quit`, `insertion__reveal`, `findings__list`, `map__surface` at 120×40 with each new
   palette (`__nightshade`, `__hc`, `__hc-light`) and at depth 16 (dark and light background) and
   `none` (`__c16`, `__c16-light`, `__none`). Write `.txt` and `.ansi` like the harness does.

## Acceptance criteria

- `scripts/capture-ui.sh --check`: every **existing** `.txt` capture unchanged (theme work must
  not move a cell); the new `wp_01` captures exist and pass `--check`.
- In `traffic__populated__120x40__c16.ansi` the focused rule and the accent chip use SGR 96
  (BrightCyan), 4xx statuses SGR 33 (Yellow); in `__c16-light` accent is SGR 35 and warn SGR 31.
- In every `__none` capture: no `38;`/`48;`/`3x`/`9x` colour codes and no SGR 2.
- `insertion__reveal__120x40.ansi` (graphite): candidate points are not drawn with fg `#4d2e12`.
- Unit tests: contrast for all five palettes; 16-colour distinctness; `Glyph` plain coverage;
  `http_status`/`http_method`/`severity`/`scope`/`diff`/`chip` per depth (truecolor, 256, 16, none).
- A `theme.toml` override of `surface_raised`, `severity.critical` and `diff.add` reaches the
  `Theme` (test through `theme/file.rs`).
- `[ui] theme = "nightshade"` hot-reloads; `[ui] theme = "bogus"` warns and keeps the previous theme.
- `cargo fmt`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace` green.
- `docs/ux/theme.md` updated with the new tokens, palettes, contrast rows and the 16/none tables.

## Closes

A-529 (disabled contrast, palette part), A-531, A-532, A-534 (theme part), A-535, A-536, A-539
(table part), A-541 (16-colour escape collision via role.literal/accent change); GLOBAL-02/03/09
partly (the views finish them).

**Also closes / keeps:** A-620 (role helpers), A-533 (documented, Q-07). Keep: A-540 (glyph + colour pairing).

## Deviations

1. **Bogus theme keeps the previous one: not met.** `[ui] theme = "bogus"` warns (tested) but
   falls back to `auto`, because the fallback is in `app.rs` (`apply_config_with`), off-limits
   here. Q-14, **owner WP-03**.
2. **Capture file names.** The harness stem is `<view>__<state>__<W>x<H>`; a `__c16` suffix after
   the size would need a change to `stem()`/`Scenario` beyond the registration lines. The looks are
   in the state slug instead: `traffic__populated-c16__120x40`, `-c16-light`, `-none`,
   `-nightshade`, `-hc`, `-hc-light` (36 scenarios × `.txt` + `.ansi`). `capture/mod.rs` got two
   lines (`mod wp_01;` and the `extend`).
3. **Existing `.ansi` that changed** (no `.txt` changed; 170 files, SGR only, text identical):
   `text_disabled` `38;2;99;106;118` → `38;2;115;122;134` (1 493 runs on `bg`/`surface`/`selection`,
   A-529) and insertion candidates `4;38;2;77;46;18` → `4;38;2;216;220;227` (54 runs, `text`
   underlined, A-534; all `insertion__*` and the views that reveal points). `MANIFEST.tsv` gains
   the 36 rows.
4. **Values off the REDESIGN table** (contrast tests and the review): high-contrast `selection`
   `#143366` · 18 (was `#1e4b8f` · 24: `text_muted` 5.7:1 on it; danger keeps 203); high-contrast
   `role.name` = `info` `#80c8ff` and `highlight.yellow` = `warn` `#ffd24d` (graphite status hexes
   no longer survive in HC); high-contrast-light `warn`/`escape`/`highlight.yellow` olive
   `#575700` · 58 (was `#6b4200`, a third red-brown beside accent and danger); high-contrast-light
   `info` `#0042a8` · **19** (not 25: 6.4:1 on white, under the new 7:1 highlight target). Chosen high-contrast-light
   role/highlight hexes are in `theme.md` §6.5; high-contrast keeps the graphite ones (≥ 7:1 already).
5. **"`text` on `diff.*` ≥ 9.0" (REDESIGN §2.2) is ≥ 8.7**: graphite `diff.change` 8.87, nightshade
   8.74; the tested 4.5 target holds.
6. **16-colour extras the table did not name:** `role.literal` dark → **Green** (review fix; the
   table's Cyan reads like the BrightCyan accent on many terminals); `http_status` 5xx and codes
   outside 100–599 (now danger, the spec's `ERR`) are underlined in 16/none; `diff` change is
   underlined in 16 colours; `highlight.cyan` dark → Cyan (BrightCyan is the
   accent now); light `escape` → Red (follows `warn`); `insertion_fg` → reverse with `insertion`.
   `severity.low`/`.info` keep their `info`/`text_muted` tokens (BrightBlue / BrightBlack on dark)
   rather than the table's "Blue / default". Light `role.keyword` stays Magenta = accent (Q-16).
7. **`severity.critical` colour token** is named `critical` (palette `crimson`), overridable in
   `[ui]`; the style token is `[severity] critical`. Diff tokens are a new `[diff]` section
   (`add`/`remove`/`change`, or `"diff.add"`). New palette names: `raised`, `crimson`, `diff_add`,
   `diff_remove`, `diff_change`.
8. **Role helpers take** `hexe_core::findings::Severity`, `compare::ChangeKind` and a TUI-side
   `theme::ScopeRole` (core `ScopeMark` has no "excluded"; `From<ScopeMark>` provided). Added
   `Theme::status(Status)` (danger bold on light 16, for the warn ≠ danger test) and
   `Theme::backdrop(Style)`. Helpers carry `#[allow(dead_code)]` until views adopt them.
9. **Backdrop in `none`** strips bold/underline/reverse (so the lit anchor stands out) but adds
   no SGR 2 and no colour. 16 colours: `border` = bright black, as the old literal.
10. **Warning wording** (fix round): the unknown-`[ui] theme` warning now lists every name (`detect::THEME_NAMES`, a two-line form of `THEME_VALUES` so the Settings problems footer still shows `using auto`);
    Settings snapshots under `tools/settings/` re-recorded (snapshot files only, no `tools/` code).
12. **Settings › Display does not list the new names yet (task 8, part).** The loader, hot reload,
    `CONFIG.md` and the default-config comment accept and name them, but adding five rows to the
    `[ui] theme` choice list turns its inline choice into a `‹ ›` cycler, which breaks
    `tools/settings/tests.rs` (off-limits) and the tutorial's Settings chapter (`MenuRow("light")`).
    The list stays auto/dark/light/ansi; **owner WP-19** adds the rows with those tests (Q-17).
15. **Not in the fix round:** the UX finding "two reverse bars in Findings" (list row + unfocused
    detail field) is view code, **owner WP-14** (Q-18). The UX's "hc muted 6.3 / 5.1" readings are
    text drawn in `border`/`control` (6.3 / 5.1:1), a view choice; `text_muted` itself is
    13.9 / 13.2 on `bg` and now ≥ 7 on `surface` and `selection` (tested).
13. **Tutorial snapshots re-recorded** (15 files under `tutorial/snapshots/`, `*_c16`/`*_none`):
    the backdrop's `DarkGray` literal now reads as the `border` token in the tracer, and the `d`
    (DIM) modifier is gone in `none` (A-535). No text changed.
14. **Files touched outside the list:** `config/tests.rs` (one `ThemeChoice` literal),
    `testkit/style.rs` (the tracing theme must name every new field; appended so old indices stay),
    `config/mod.rs` untouched.
11. **No tmux light-terminal capture** (Q-08 assumed one); the `-c16-light` harness captures are the
    review material.
