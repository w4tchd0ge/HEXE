# L6 — HEXE design system, BEFORE (raw values + locations)

Source: worktree `design-overhaul` (= main @ 1140e381). Paths relative to `crates/hexe-tui/src/` unless noted.
Scripts: `inv/scripts/l6_contrast.py` (palette → table + WCAG), `l6_scan.py` (color|mods|borders|constraints|widths|glyphs; skips `theme/`, `*tests.rs`, `tests/`, `snapshots/`, and brace-matched `#[cfg(test)]` items), `l6_helpers.py` (helper vs hand-rolled counts). Raw outputs: `inv/scripts/*.out`.

## 0. Architecture of the theme (where things live)

| Piece | Location | Notes |
|---|---|---|
| Colour tokens (37) + c16 per variant | `theme/palette.rs:100-175` (`color_tokens!`) | each token → palette name + c16 dark + c16 light |
| Palette names (25) | `theme/palette.rs:198-224` | same names in both palettes |
| `DARK` swatches (hex, c256) | `theme/palette.rs:227-253` | theme.md §6.1 |
| `LIGHT` swatches | `theme/palette.rs:256-283` | `disabled`/`decoration` moved #8c939e→#868d98 (comment :262) |
| Syntax style tokens (44) | `theme/styles.rs:140-239` | colour token + modifiers |
| Severity/confidence tokens (7) | `theme/styles.rs:241-259` | |
| `Theme` struct (resolved `Color`s) | `theme/mod.rs:42-107` | also carries `shell`, `glyphs` |
| Highlight order (9) | `theme/mod.rs:110-120` | |
| State-style helpers | `theme/mod.rs:180-400` | see §1.4 |
| Depth → `Color` | `theme/mod.rs:612-619` `color_at` | |
| Contrast table (validator) | `theme/mod.rs:645-705` | only run for user themes (`build`, :774) |
| Depth / variant detection | `theme/detect.rs:164-232` | |
| `Ansi` → ratatui `Color` | `theme/color.rs:149-168` | `Reverse`/`Reset` both → `Color::Reset` |
| nearest-256 for user hex | `theme/color.rs:92` | |
| `theme.toml` parser | `theme/file.rs` (schema doc :1-31) | |
| Glyph modes | `shell/glyphs.rs` | |
| Rule/separator glyphs | `shell/mod.rs:41-45` | `│` `─` `━` |
| SGR emission 0-15 as 30-37/90-97 | `terminal/sgr.rs` (theme.md §2) | |

Built-in palettes: **`dark`** (default), **`light`**. **`ansi`** is not a palette: it is the `c16` column of dark or light (chosen by background), depth capped ≤16 (`theme/mod.rs:763-771`), and permits `bg = "terminal"` (`theme/file.rs:193`). No high-contrast palette exists.

## 1. Tokens

### 1.1 Colour tokens × palette (truecolor hex / xterm-256 / 16-colour), with WCAG ratio vs that palette's `bg`

| token | palette name | dark hex | c256 | c16 dark | light hex | c256 | c16 light | CR dark | CR light | used for (doc comment, palette.rs) |
|---|---|---|---|---|---|---|---|---|---|---|
| `bg` | background | #16181d | 234 | Reset | #fbfbfc | 231 | Reset | 1.00 | 1.00 | screen background |
| `surface` | surface | #22252c | 235 | Reset | #e8ebf0 | 255 | Reset | 1.16 | 1.16 | tab bar, status bar, overlays, context line |
| `border` | border | #4a505c | 239 | BrightBlack | #a9b0bb | 249 | BrightBlack | 2.19 | 2.11 | unfocused borders, grips, separators; **also overlay backdrop text** (`ui/overlay.rs:162`) |
| `border_focus` | orange | #ff8c42 | 209 | BrightYellow | #b03a0a | 130 | Blue | 7.68 | 5.88 | focused border/rule, every overlay frame |
| `text` | foreground | #d8dce3 | 253 | Reset | #1f2328 | 235 | Reset | 12.91 | 15.28 | body, unfocused titles |
| `text_muted` | muted | #8f96a3 | 246 | BrightBlack | #59616e | 241 | BrightBlack | 5.97 | 6.04 | secondary text |
| `text_disabled` | disabled | #636a76 | 242 | BrightBlack | #868d98 | 246 | BrightBlack | 3.26 | 3.24 | unavailable, `(kitty)` chords |
| `accent` | orange | #ff8c42 | 209 | BrightYellow | #b03a0a | 130 | Blue | 7.68 | 5.88 | active tool, focus marker/title, palette matches |
| `accent_fg` | on_accent | #16181d | 234 | Reverse | #ffffff | 231 | Reverse | — | — | text on accent (6.08 light / 7.68 dark) |
| `key` | foreground | #d8dce3 | 253 | Reset | #1f2328 | 235 | Reset | 12.91 | 15.28 | key labels (bold) |
| `danger` | red | #f47067 | 203 | BrightRed | #c4291c | 160 | Red | 6.22 | 5.52 | errors, destructive, 5xx |
| `warn` | amber | #e8b339 | 179 | Yellow | #8a5a00 | 94 | Yellow | 9.25 | 5.73 | warnings, Intercept on, 4xx |
| `ok` | green | #5fb86c | 71 | BrightGreen | #17702f | 22 | Green | 7.24 | 5.98 | success, 2xx |
| `info` | blue | #6cb6ff | 75 | BrightBlue | #0b62c4 | 26 | Blue | 8.26 | 5.71 | info, 3xx, low sev |
| `selection` | selection | #33415a | 238 | Reverse | #c8daf4 | 189 | Reverse | 1.73 | 1.37 | selected row/text bg |
| `selection_fg` | foreground | #d8dce3 | 253 | Reverse | #1f2328 | 235 | Reverse | — | — | text on selection (7.47 / 11.13) |
| `hover` | hover | #2a2e37 | 236 | Reset (unused; underline) | #dde1e8 | 254 | Reset | 1.31 | 1.27 | pointer-hover bg (E5) |
| `match` | match | #5c4b00 | 58 | Yellow | #ffe17a | 222 | Yellow | 2.08 | 1.25 | search/filter hit bg |
| `match_fg` | foreground | #d8dce3 | 253 | Black | #1f2328 | 235 | Black | — | — | on match (6.20 / 12.26) |
| `insertion` | insertion | #4d2e12 | 52 | Magenta | #ffd6ad | 223 | Magenta | **1.45** | **1.31** | insertion bg; **also used as fg** for candidates (`theme/mod.rs:296`) |
| `insertion_fg` | foreground | #d8dce3 | 253 | Black | #1f2328 | 235 | Black | — | — | on insertion (8.90 / 11.64) |
| `control` | decoration | #636a76 | 242 | BrightBlack | #868d98 | 246 | BrightBlack | 3.26 | 3.24 | hex offsets, `»`, `‹ ›` (0 direct uses outside theme; via `syntax.control`) |
| `escape` | amber | #e8b339 | 179 | Yellow | #8a5a00 | 94 | Yellow | 9.25 | 5.73 | `\xNN` `\u{…}`, underlined |
| `role.name` | azure | #6cb6ff | 75 | BrightBlue | #0b5cad | 25 | Blue | 8.26 | 6.45 | names (headers, keys, params) |
| `role.keyword` | purple | #dcbdfb | 183 | BrightMagenta | #7a3fc2 | 97 | Magenta | 10.75 | 6.12 | method, tags |
| `role.string` | mint | #8ddb8c | 114 | BrightGreen | #17702f | 22 | Green | 10.69 | 5.98 | values |
| `role.literal` | cyan | #56d4dd | 80 | BrightCyan | #0a6f78 | 24 | Cyan | 10.03 | 5.71 | numbers, true/false/null |
| `highlight.red` | red | #f47067 | 203 | BrightRed | #c4291c | 160 | Red | 6.22 | 5.52 | row highlight `●` |
| `highlight.orange` | tangerine | #f0883e | 208 | Yellow | #b35200 | 166 | Yellow | 7.02 | 4.92 | 〃 |
| `highlight.yellow` | yellow | #e8b339 | 179 | BrightYellow | #8a6700 | 94 | Yellow | 9.25 | 5.05 | 〃 |
| `highlight.green` | green | #5fb86c | 71 | BrightGreen | #17702f | 22 | Green | 7.24 | 5.98 | 〃 |
| `highlight.cyan` | cyan | #56d4dd | 80 | BrightCyan | #0a6f78 | 24 | Cyan | 10.03 | 5.71 | 〃 |
| `highlight.blue` | blue | #6cb6ff | 75 | BrightBlue | #0b62c4 | 26 | Blue | 8.26 | 5.71 | 〃 |
| `highlight.pink` | pink | #f69dc8 | 218 | BrightMagenta | #c2407f | 162 | Magenta | 8.94 | 4.69 | 〃 |
| `highlight.magenta` | magenta | #d787d7 | 176 | Magenta | #9a3fb5 | 133 | Magenta | 7.05 | 5.41 | 〃 |
| `highlight.gray` | muted | #8f96a3 | 246 | BrightBlack | #59616e | 241 | BrightBlack | 5.97 | 6.04 | 〃 |

**Identical values (one swatch, several meanings):**
- dark `warn` = `escape` = `highlight.yellow` = #e8b339/179 (palettes `amber` and `yellow` are the same hex in dark; differ in light #8a5a00 vs #8a6700, both c256 94).
- dark `info` = `role.name` = `highlight.blue` = #6cb6ff/75.
- light `ok` = `role.string` = `highlight.green` = #17702f/22.
- `text_disabled` = `control` (both palettes); `accent` = `border_focus`; `key` = `text`.
- c16 collisions: dark `accent`/`border_focus`/`highlight.yellow` all BrightYellow; dark `warn`/`escape`/`match`/`highlight.orange` all Yellow. **Light c16: `accent` = `info` = `role.name` = `highlight.blue` = Blue** — accent cannot be told from 3xx/info/names at 16 colours on light. `border`/`text_muted`/`text_disabled`/`control`/`highlight.gray` all BrightBlack in both (spec acknowledges, theme.md §5.1).

### 1.2 Syntax style tokens (`theme/styles.rs:140-239`; role shorthands :59-65)

| Token(s) | colour token | mods |
|---|---|---|
| `plain`, `http.path`, `http.reason`, `http.header_value`, `markup.text`, `part.header_value`, `part.body` | text | — |
| `control`, `http.blank_line` | control | — |
| `escape` | escape | underline |
| `http.method` | role.keyword | **bold** |
| `http.delimiter`, `http.version`, `http.header_separator`, `json.punctuation`, `markup.punctuation`, `form.delimiter`, `part.header_separator` | text_muted | — |
| `http.query_name`, `http.header_name`, `http.cookie_name`, `json.key`, `markup.attr_name`, `form.name`, `part.header_name` | role.name | — |
| `http.query_value`, `http.cookie_value`, `json.string`, `markup.attr_value`, `form.value`, `part.param_value` | role.string | — |
| `http.multipart_filename` | role.string | underline |
| `http.status_1xx` | text_muted | bold |
| `http.status_2xx` / `3xx` / `4xx` / `5xx` | ok / info / warn / danger | bold |
| `json.number` | role.literal | — |
| `json.literal` | role.literal | bold |
| `json.invalid` | danger | underline |
| `markup.tag_name` | role.keyword | — |
| `markup.comment`, `markup.declaration` | text_muted | italic |
| `markup.cdata` | text | italic |
| `multipart.boundary` | text_muted | bold |

Status tokens are only consumed by the editor tokenizer (`editor/highlight.rs:29-33`); **0 render sites use `theme.syntax.http_status_*`** (list/peek/context-line colour status by hand, see §3.2).

### 1.3 Severity / confidence (`theme/styles.rs:241-259`)

| token | colour | mods | | token | colour | mods |
|---|---|---|---|---|---|---|
| `severity.high` | danger | bold | | `confidence.certain` | text | bold |
| `severity.medium` | warn | bold | | `confidence.firm` | text | — |
| `severity.low` | info | — | | `confidence.tentative` | text_muted | italic |
| `severity.info` | text_muted | — | | Critical (no token) | high + underline, hand-added `tools/findings/render.rs:164-167`, `tools/scanner/render.rs:22-28` (duplicate fns) |

`theme.severity.*` used in 2 files only (8 refs). Menu tag column is always `danger` bold regardless of level: `ui/menu.rs:44,453-455` (CONV-15).

### 1.4 State-style helpers (`theme/mod.rs`) and adoption (non-theme, non-test code)

| Helper | line | truecolor/256 | 16 / none | uses (files) | hand-rolled equivalents |
|---|---|---|---|---|---|
| `base()` | 194 | text on bg | — | many | — |
| `muted()` | 199 | fg text_muted | — | 480 (50) | `fg(theme.text_muted)` 65 (27) |
| `accented()` | 204 | accent bold | — | 81 (33) | `fg(accent).add_modifier(BOLD)` 10 (6) |
| `key_label()` | 211 | key bold | — | 13 (10) | `fg(key).add_modifier(BOLD)` **27 (12)** |
| `selected()` | 216 | selection_fg on selection | REVERSED | 61 (35) | `bg(selection)` 2 |
| `hovered(st)` | 229 | hover bg on plain cells | UNDERLINED | 1 (1) | — |
| `tint` / `on_selection` | 243/252 | | | | |
| `search_hit` | 262 | match_fg on match | none: UNDERLINED+BOLD | | |
| `insertion_mark` | 273 | insertion_fg on insertion | none: REVERSED+UNDERLINED | | |
| `candidate_mark` | 288 | **fg insertion** + underline; hot = insertion_mark; marked + bold | none: underline | | |
| `diff_mark` | 309 | bg-on-warn/danger/ok, modified underlined | 16: fg+REVERSED / fg+UNDERLINED+BOLD; none: REVERSED/UNDERLINED; current +BOLD+UNDERLINED | | |
| `active_tab()` | 337 | accent_fg on accent bold | fg accent REVERSED+BOLD | 8 (7) | `BOLD \| REVERSED` built by hand **14 (10 files)** |
| `active_subtab()` | 352 | selection_fg on selection bold | text BOLD+UNDERLINED | 15 (12) | BOLD+UNDERLINED by hand ~10 sites |
| `button(destructive, selected)` | 368 | fg accent/danger; selected = filled + bold | REVERSED+BOLD | 32 (16) | — |
| `reverse_states()` | 180 | C16 \| None | | 20 calls (11 files) outside theme; plus 12 `depth() ==/!=` checks (7 files) |

Other direct token use outside theme: `fg(theme.warn)` 143 (41 files), `fg(theme.accent)` 68 (20), `fg(theme.danger)` 65 (27), `fg(theme.text_disabled)` 50 (21), `fg(theme.border)` 40 (25), `fg(theme.ok)` 33 (15), `fg(theme.border_focus)` 27 (18), `fg(theme.info)` 12 (7), `bg(theme.surface)` 81 (24), `theme.highlight()` 2.

### 1.5 Contrast observations (computed, `l6_contrast.py`)

| Pair | dark | light | Checked by `contrast_checks`? |
|---|---|---|---|
| text on bg / surface / selection / hover | 12.91 / 11.15 / 7.47 / 9.88 | 15.28 / 13.22 / 11.13 / 12.04 | yes |
| text_muted on bg / surface / selection / hover | 5.97 / 5.16 / **3.45** / 4.57 | 6.04 / 5.23 / 4.40 / 4.77 | yes (selection target 3.0) |
| text_disabled on bg / **surface** / **selection** | 3.26 / **2.81** / **1.88** | 3.24 / **2.80** / **2.36** | bg only (`mod.rs:672`) — surface (overlays, Space menu disabled rows, context-line `filter…`) unchecked |
| border on bg / surface | 2.19 / 1.89 | 2.11 / 1.83 | bg only (1.8–3.0); border is also the backdrop **text** colour behind modals |
| **insertion as fg** on bg | **1.45** | **1.31** | no — `candidate_mark` uses it as fg (`mod.rs:296`) |
| accent on bg / surface | 7.68 / 6.63 | 5.88 / 5.09 | yes |
| accent on selection (▸ marker) | 4.4 (theme.md §5.1) | — | no |
| amber(warn/escape) on selection | 5.35 | 4.17 | escape yes (3.0) |
| selection vs bg (band) | 1.73 | 1.37 | ≥1.3 |
| hover vs bg (band) | 1.31 | 1.27 | ≥1.2 |
| surface vs bg (band) | 1.16 | 1.16 | no; surface band is barely visible, and **absent in 16/none** (c16 Reset) |
| match bg vs bg | 2.08 | 1.25 | no |
| light highlights: pink / tangerine / yellow | — | 4.69 / 4.92 / 5.05 | ≥3.0 |

All status/role colours ≥ 4.5 on bg in both palettes.

## 2. Depth and glyph handling

### 2.1 Depth (`theme/detect.rs`)

| Depth | `color_at` (`theme/mod.rs:612`) | state styles |
|---|---|---|
| TrueColor | `Color::Rgb(hex)` | colour backgrounds |
| C256 | `Color::Indexed(c256)` | colour backgrounds |
| C16 | `Ansi::color()` (`color.rs:149`); `Reverse`→`Color::Reset` | `reverse_states()` true → REVERSED/UNDERLINED |
| None | `Color::Reset` everywhere | modifiers only (BOLD/UNDERLINED/REVERSED) |

Order (`detect.rs:185-207` `depth_hinted`):
1. `[ui] color` explicit (`truecolor`/`24bit`/`256`/`16`/`none`, also integers; `detect.rs:51-58`) — **wins even over `NO_COLOR`**.
2. `NO_COLOR` set and non-empty → none (`detect.rs:157`).
3. user-chosen terminal profile depth (`[ui] terminal`, Q9; `terminal/profile.rs:716-732`).
4. `COLORTERM` = truecolor|24bit → truecolor.
5. `TERM` contains `256color` → 256.
6. detected profile depth only if 3–5 said nothing and no multiplexer (`depth_if_unknown`).
7. else 16.
- `[ui] theme = "ansi"` caps at 16 (`mod.rs:763-771`). crossterm's own NO_COLOR is forced off (theme.md §2).
- Profiles (`terminal/profile.rs:254-282`): kitty/wezterm/ghostty/alacritty/foot/iTerm2/WT/GNOME/Konsole truecolor; Terminal.app, xterm 256; Linux console 16 + plain glyphs.

Variant (`detect.rs:223-232`): `[ui] theme` dark/light fixed; auto/ansi → OSC 11 luminance >0.5 → light (`palette.rs:27`), else `COLORFGBG` last field (0-6,8 dark; 7,9-15 light; `detect.rs:212`), else dark. OSC 11 probe ≤1 s, re-themes on late answer.

Settings: `config/settings.rs:232-246` — `[ui] theme`, `color`, `shell`, `glyphs`, `terminal`. Theme overrides `<config>/theme.toml` (`config/mod.rs:90`): `inherits`, `[palette]`, `[ui]`, `[syntax]`, `[severity]`, `[highlight]`; values = palette name | hex | token ref | `{hex,c256,c16,bold,italic,underline}`; bad colour = error (file not applied), unknown key = warning.

### 2.2 Glyph mode (`shell/glyphs.rs`)

`[ui] glyphs = auto|unicode|plain`. Auto → plain when `TERM=linux` or non-UTF-8 locale (`:57-66`); a chosen profile's glyphs win under auto except non-UTF-8 locale (`:71-83`). Plain covers **only** the size bar, minimap and dashed rule in `Glyphs` (`:111-150`). ~25 call sites branch on `Glyphs::Plain` ad hoc (e.g. `tools/plugin_tab/render.rs:177,569`, `tools/ritual/render.rs:241,1252,1502,1617`, `ui/tutorial.rs:702,723,1015,1156`, `ui/live.rs:76,322,543`, `tools/apprentice/render.rs:1021`, `tools/extensions/render.rs:158`, `tools/scanner/render.rs:393`, `tools/scanner/form_render.rs:86`, `onboarding/terminal.rs:356,374`). **Not switched by plain**: `─ ━ │` rules (`shell/mod.rs:41-45`), `▸` focus marker (`tools/mod.rs:95`), `·` `…` `›` `→` `●` `✓ ✗` etc. — a "plain" screen still draws them.

## 3. Raw colour literals outside `theme/` (non-test code)

Total **19** across 4 files (no `Color::Rgb`/named colour literal in any tool render code).

| File | count | lines | what |
|---|---|---|---|
| `render_view/image/halfblocks.rs` | 7 | 58-60, 89-90, 103-104 | picture pixels → depth (Indexed nearest_256/16, Reset); legitimate (image data) |
| `testkit/style.rs` | 7 | 84,101,144-160 | test kit tracer (non-cfg(test) module) — legit |
| `render_view/image/mod.rs` | 4 | 463-469 | Color → RGB for encoding — legit |
| `ui/tutorial.rs` | 1 | **658** | `Depth::C16 => Color::DarkGray` for the tutorial backdrop instead of `theme.border` — **real violation** (bypasses user `[ui] border` c16 override) |

### 3.2 Hand-rolled colour logic that duplicates a token (more significant than literals)

| Duplicate | Locations | Divergence |
|---|---|---|
| HTTP status → colour (`theme.syntax.http_status_*` unused) | `tools/proxy/render.rs:919-928` (shared by peek/card/lens_list), `tools/ritual/render.rs:1205-1214` (copy), `tools/target/services/url_render.rs:110-118`, `shell/context_line.rs:1365-1372`, `tools/recast/render.rs:1654-1658`, `tools/cast_settings/render.rs:325-330` | 1xx = muted (proxy/ritual) vs **danger** (context_line, recast, cast_settings `_ =>`); URLs: 3xx = text, 401/403 warn **bold**, other 4xx muted, `None` muted; proxy `None` = danger; bold only in peek/context-line, not in lists (spec §5.1 says bold) |
| Severity style | `tools/findings/render.rs:162`, `tools/scanner/render.rs:22` (identical copies); `ui/menu.rs:453` all `danger`; `tools/target/surface_render.rs:770-774,808` own severity→colour | |
| Overlay backdrop dim | `ui/overlay.rs:162` (fg border), `ui/tutorial.rs:656-680` (border / DarkGray / **DIM in none**) | two implementations; tutorial emits SGR 2 in none mode |
| Pane chrome (Thick/Plain + border_focus/border) | `tools/mod.rs:2307-2340` (pane_block), `tools/mod.rs:2360-2420` (lens_block), **copies** `tools/deck.rs:190-222`, `tools/findings/render.rs:1145-1175` (viewer_block) | |
| Low-colour active chip `BOLD\|REVERSED` instead of `active_tab()` | `ui/status_bar.rs:1501,1575,1629`, `tools/ritual/render.rs:1735`, `tools/target/render.rs:805`, `shell/rail.rs:577,599`, `shell/context_line.rs:1227`, `tools/target/services/url_render.rs:430`, `tools/logger/render.rs:462,1018`, `tools/target/services/render.rs:812`, `tools/proxy/render.rs:790`, `tools/proxy/websockets.rs:1439` | mostly `fg(key)` + REVERSED (filter chips) — a "chip on" style with no helper |

## 4. Borders, padding, layout

### 4.1 Borders / Blocks (non-test; total 86 matches)

| Pattern | count | where |
|---|---|---|
| Pane chrome via `pane_block` / `pane_block_marked` | — | `tools/mod.rs:2182,2307`; classic: `Borders::ALL`, Thick+`border_focus` (focused, title ` ▸ Title ` accented) / Plain+`border` (title text); lens: `Borders::TOP` rule `━`/`─`, title `─ ▸Name · meta ` (`tools/mod.rs:2355-2420`) |
| Pane-chrome copies | 2 | `tools/deck.rs:190-222`, `tools/findings/render.rs:1145-1175` |
| Overlay frames: `Borders::ALL` + `BorderType::Thick` + `fg(border_focus)` + accented ` Title ` + `bg(surface)` | 15 | `ui/overlay.rs:212` (dialog/palette), `ui/menu.rs:357` (context menu), `ui/live.rs:207,463` (tips/tour), `ui/tutorial.rs:967,1320`, `tools/scanner/form_render.rs:62`, `apprentice/render.rs:174`, `apprentice/tier3.rs:577`, `tools/target/render.rs:1855`, `tools/cast_settings/render.rs:373`, `tools/recast/group.rs:1593`, `tools/jobs/render.rs:1191`, `scry/render.rs:632`, `tools/recast/render.rs:1986` |
| Overlay with **Plain** border + border_focus | 1 | `tools/scanner/form_render.rs:452` (picker dropdown) — only non-thick overlay |
| `Block::default().style(..)` background fills | 22 | `ui/mod.rs:68,360,445`, `ui/status_bar.rs:1090,1218,1980`, `tools/recast/render.rs:640,750,841`, `tools/ritual/render.rs:338,536,693`, `apprentice/*:169,570`, `tools/plugin_tab/render.rs:282,380`, `tools/recast/bar.rs:352`, `tools/proxy/render.rs:501`, `ui/tab_bar.rs:154` |
| Hand-drawn box/rule glyphs (no Block) | — | Space/quick menus top edge `━` (`ui/quick_menu.rs`, 2 `━`), apprentice window `┏━┓` (`apprentice/render.rs:379`), resize-mode heavy gutter `┃`/`━` (`ui/mod.rs:420-422`), menu rule `─` in border (`ui/menu.rs:422`), dashed `┄` (`tools/peek.rs:1132`), status-bar `│` (5), lens `│` column separator (`shell/mod.rs:143`) |
| `BorderType::Rounded/Double` | 0 | — |

### 4.2 Padding / margins

`Padding::` 0, `.margin()` 0, `Margin` 0. Padding is manual: `tools/proxy/render.rs:469 padded()` (classic 1 left + 1 right, lens 1 left only), reused by `tools/ritual/render.rs:754`; 27 `padded(` calls in 12 files (target/render 4, comparer 4, ritual 5, findings 3, …). Other panes draw text flush to `block.inner()` (~45 `.inner(` sites with no padding: `tools/oracle/render.rs`, `tools/extensions/render.rs`, `tools/jobs/render.rs`, `ui/onboarding.rs:330`, …) → inconsistent left gutter between tools.

### 4.3 Layout constraints (non-test; 77 total)

| File | count | constraints |
|---|---|---|
| `tools/target/render.rs` | 14 | Percentage 50×4, 45×2, 55×2, 40, 60, Length(1), Fill(1) |
| `tools/ritual/render.rs` | 12 | Fill(1)×6, Length(1)×3, Percentage(rr)×2, (top) |
| `tools/recast/render.rs` | 10 | Fill(1)×3, **Ratio(1,3)×3**, Length(1), Length(lens/notice) |
| `tools/findings/mod.rs` | 6 | Percentage(list_pct / detail_pct) |
| `tools/proxy/mod.rs` | 6 | Length(1), Fill(1), Percentage(top_pct/req_pct) |
| `tools/target/graph.rs` | 5 | Percentage(27), (43), Fill(1), Length(1)×2 |
| `tools/logger/mod.rs` | 4 | Percentage(top_pct/req_pct) |
| `tools/canary/render.rs` | 4 | Min(0)×2, Length(first), Length(4) |
| `tools/proxy/intercept_render.rs` | 4 | Fill(1)×2, Length(1), Length(want.min(cap)) |
| `ui/mod.rs` | 4 | Length(1)×2 (tab/status rows), Fill(1), Length(strip_rows) |
| `tools/layout/mod.rs` | 3 | Percentage(p), Fill(1) |
| `tools/proxy/websockets.rs` | 2 | Percentage 55/45 |
| `tools/scanner/render.rs` | 2 | Percentage(p) |
| `tools/transmuter/render.rs` | 1 | Fill(1) |
Most layout is manual `Rect` arithmetic (lens columns `shell/levels.rs:136`).

Default split ratios: `PaneSet` `Split::Cols/Rows` — Recast 50/50 (`tools/recast.rs:543`), Target map 40/60, services 55/45, surface 50/50 (`tools/target/mod.rs:861-866`), Ritual positions 60/40, results 50/25/25 (`tools/ritual/mod.rs:692-697`), Comparer 25×4 (`tools/comparer/mod.rs:259`), Extensions 45/55, Intercept 75/25, WS 55/45, Oracle 55/45, dashboard 45/55, apprentice 50/50. `SplitPct` defaults: detail 55 (proxy/logger/findings), rr 50, list 50, Comparer lists 35, Recast response 55 (`tools/recast/render.rs:301`). Split clamp `MIN_PANE_COLS 6` / `MIN_PANE_ROWS 3` (`tools/mod.rs:687-690`).

### 4.4 Notable fixed widths

| Const | value | location |
|---|---|---|
| `RAIL` / `RAIL_COLS` | 17 / 18 | `shell/levels.rs:26-28` |
| `LIST_THREE` / `LIST_TWO_MIN` / `LIST_MIN` / `EXCHANGE_MIN` | 62 / 56 / 44 / 36 | `shell/levels.rs:30-36` |
| `MIN_WIDTH`×`MIN_HEIGHT` (too-small screen) | 60×16 | `ui/mod.rs:56-58` |
| Dialog max / fit max | 58 / 100 | `ui/overlay.rs:102-104` |
| Palette max w × rows | 88 × 16 | `ui/overlay.rs:26-28` |
| Context menu max | 56 | `ui/menu.rs:33` |
| Quick menus min / left / right col | 40 / 19 / 24 | `ui/quick_menu.rs:29-33` |
| Space menu max / narrow col | 100 / 18 | `ui/quick_menu.rs:481-485` |
| Help max | 100 | `ui/help.rs:38` |
| Onboarding / terminal step | 84×26 / 80×22 | `ui/onboarding.rs:35-38`, `ui/onboarding/terminal.rs:43-45` |
| Cast form | 76 | `ui/cast_form.rs:22` |
| Tutorial callout / card | 64 / 70 | `ui/tutorial.rs:41-47`; live tips card/tour 70/64 `ui/live.rs:42-44` |
| Apprentice window | 68×20 (min 100 cols, 10 rows) | `apprentice/render.rs:19-27`; tier3 panel 110×32 `apprentice/tier3.rs:955-957` |
| Target modals | 64 / scan 96 / args 100 / origins 84 / path err 100 | `tools/target/render.rs:56,2058,2203,2279,1868` |
| Recast dialog / group dialog | 64 / 66 | `tools/recast/render.rs:44`, `tools/recast/group.rs:42` |
| Jobs form | 72 | `tools/jobs/render.rs:44` |
| Scanner rerun form | 62×15 | `tools/scanner/form_render.rs:25-27` |
| Canary list | 30 | `tools/canary/render.rs:23` |
| Toast max | 44 (`clipboard.rs:44`; copies 44 in recast.rs:141, ritual/mod.rs:125, proxy/intercept.rs:89, plugin_tab/mod.rs:95; **48** `hooks/app.rs:36`; **42** `tools/target/run.rs:882`) |
| Peek max rows | 10 | `tools/peek.rs:58` |
| Label columns | 10/11/12/14/17 | jobs 10, cast_settings & findings/transfer 11, onboarding/cast_form/findings 12, ritual 14, scanner form 17 |

### 4.5 Width breakpoints (comparisons against width)

| Width | Const | Location(s) | Effect |
|---|---|---|---|
| 60 | `MIN_WIDTH` | `ui/mod.rs:69,255` | too-small screen |
| 60 | `HIT_NARROW` | `tools/canary/render.rs:307` | narrower form col |
| 70 | `SHORT_BELOW` | `ui/tutorial.rs:92`, `ui/live.rs:337` | short text |
| 70 | `NARROW` | `tools/apprentice/mod.rs:1196` (`render.rs:280`) | |
| 72 | `HIT_TIME_FROM` | `tools/canary/render.rs:281` | |
| 80 | `STACK_BELOW` | `tools/mod.rs:92`; `tools/layout/mod.rs:155`, `tools/proxy/mod.rs:581`, `tools/logger/mod.rs:425`, `tools/target/render.rs:78,93,117`, `tools/comparer/render.rs:49`, `tools/settings/render.rs:434`, `tools/settings/mod.rs:3269`, `tools/ritual/render.rs:107`, `tools/findings/mod.rs:636,692,3864-3895` | side-by-side ⇄ stacked |
| 80 | literal | `tools/target/card_render.rs:950` | two-column card (literal, not STACK_BELOW) |
| 100 | `TWO_COLUMNS` | `shell/levels.rs:22,64`; `tutorial/app_tutorial.rs:865` | lens list│exchange |
| 100 | `WIDE` | `ui/status_bar.rs:53,844,1055` | proxy listener / wide hints |
| 100 | `WINDOW_MIN_COLS` | `apprentice/render.rs:25,72` | window vs sheet |
| 100 | `WIDE` | `scry/mod.rs:73,426`; `scry/render.rs:164` | |
| 100 | `DIFF_LEGEND_COLS` | `tools/ritual/render.rs:1507,1253` | |
| 110 | `SIDE_BY_SIDE` | `tools/peek.rs:65,624` | peek req│resp |
| 120 | `WIDE` | `tools/target/graph.rs:539,571` | 3-col graph |
| 120 | `WIDE_TASKS` | `tools/scanner/render.rs:246,42` | |
| 140 | `DOC_COLUMN_FROM` | `tools/settings/render.rs:25,830` | doc column |
| 150 | `THREE_COLUMNS` | `shell/levels.rs:24,62`; `shell/app_rail.rs:175,193` | rail shown |
| 160 | `URLS_WIDE` | `tools/target/services/mod.rs:358,365` | |
| 182 | `SETTINGS_COLUMN_MIN` | `tools/recast/render.rs:290,358` | Recast cast-settings 3rd column (spec said Inspector at 200; no 200 breakpoint exists) |

## 5. Glyphs

### 5.1 `shell/glyphs.rs` (only glyphs with a plain fallback)

| Glyph | Unicode | Plain | Meaning |
|---|---|---|---|
| `▏▎▍▌▋▊▉` / `█` | size bar eighths/full (`:19-21`) | `#` per started cell | size bar |
| `▀` | minimap (`:25`) | not drawn | |
| `┄` | dashed rule (`:27`) | `-` | stacked req/resp in peek |
| `▄` | Map status (reserved) | worst class text | `tools/target/surface_render.rs:776` |
| `▎` | change mark | `*` | `editor/render.rs`, `tools/scanner/form_render.rs:256` |

Shell constants (no fallback): `│` SEPARATOR, `─` RULE, `━` RULE_FOCUS (`shell/mod.rs:41-45`), `▸ ` FOCUS_MARKER (`tools/mod.rs:95`), `–` UNKNOWN_COUNT (`shell/rail.rs:512`). Toast glyphs `✓ ! ✗` (`toast.rs:36-45`).

### 5.2 Literal glyphs in render code (non-test, non-comment; count / files)

| Glyph | n | files | top files | role |
|---|---|---|---|---|
| `·` | 2078 | 174 | app.rs 78, apprentice/app_window 75 | separator |
| `…` | 367 | 111 | quick_menu 17 | cut / pending |
| `›` | 106 | 53 | onboarding 13 | breadcrumb / submenu |
| `→` | 65 | 29 | quick_cast_form 10 | flow, direction |
| `▸` | 59 | 38 | | focus/cursor/submenu/cycle (4 meanings, CONV-19) |
| `✗` 45, `✓` 20 | | 20 / 15 | | toast/status |
| `•` | 40 | 12 | settings/render 14, target/creds 9 | dirty / bullet |
| `─` 32, `━` 15, `│` 20, `┃` 2 | | | | rules drawn by hand |
| `←` 27, `↓` 25, `↑` 21, `↔` 6, `↳` 3, `↻` 9, `↺` 1 | | | | direction, scroll cues, rerun |
| `●` 24, `○` 12, `◆` 15, `◇` 8, `◌` 2 | | | rail, status_bar, settings, plugin_tab | dots / sections |
| `‹` 22, `»` 5, `«` 4 | | | ritual/form 7 | value cyclers, placeholders |
| `▾` 18, `▼` 16, `▲` 10, `▴` 1, `◂` 3, `▶` 11, `◀` 1, `■` 3 | | | recast/group 8 | dropdown / sort / play-stop |
| `⚠` | 6 | 4 | ritual/form 3, render_view/draw.rs:604 | warning (vs `!` elsewhere) |
| `⏎` 3 (`tools/target/origins.rs:21`), `⚑` 1 (`services/render.rs:58`), `◷` 1 (`jobs/render.rs:228`) | | | | one-offs |
| `░▒▓` | 4 | 2 | image halfblocks, ritual/render | |

Plain-mode coverage: of ~70 distinct glyphs, plain alternatives exist for bar/minimap/dashed/`▎` plus ~25 ad-hoc sites; everything else (incl. `▸`, `●`, `✓`, `✗`, `⚠`, `→`, box rules) has no fallback.

## 6. Typography (modifiers outside `theme/`, non-test: 355 sites, 55 files)

| Modifier | count | used for |
|---|---|---|
| BOLD | 284 | titles via `accented()`, key labels, counts (`text` bold), active chips, status codes in peek/context line, severity High/Medium, buttons, "N new", tier cue (`ui/status_bar.rs:1497-1503`); top: `ui/status_bar.rs` 23, `tools/ritual/render.rs` 20, `tools/target/render.rs` 16, `apprentice/tier3.rs` 13 |
| UNDERLINED | 35 | low-colour stand-in for active sub-tab/chip (`recast/group.rs:1670,1694,2021,2036,2184`, `cast_settings/render.rs:322,438`, `recast/bar.rs:368`, `scanner/form_render.rs:409`, `context_line.rs:1066,1385`); quick-menu mnemonic letter (`ui/quick_menu.rs:347-349`); Critical severity (`findings/render.rs:167`, `scanner/render.rs:28`); links/field focus (`findings/render.rs:922,959,982`, `ui/cast_form.rs:150`); editor overlays info/warn (`editor/render.rs:143-145`); render-view links (`render_view/draw.rs:116`); + theme: escape, hover (16/none), diff modified, candidate |
| REVERSED | 25 | hand-built active chips (14 × `BOLD\|REVERSED`), text carets (`apprentice/render.rs:760,789`, `ui/quick_menu.rs:755`), selected card (`tools/apprentice/render.rs:1813`, `apprentice/tier3.rs:1066`), rail dot (`shell/rail.rs:548`), oracle toggle (`tools/oracle/render.rs:795`); + theme: selection/tab/button in 16/none |
| ITALIC | 6 | Jobs info stream lines (`tools/jobs/render.rs:795,842,847`), render-view form/italic text (`render_view/draw.rs:120,123`); + theme: comments, cdata, tentative |
| DIM | 3 | tutorial backdrop in none mode (`ui/tutorial.rs:676`), removed on resize gutter (`ui/mod.rs:429`), testkit — spec/audit say no SGR 2 is ever emitted; tutorial is the exception |
| CROSSED_OUT | 2 | discarded/struck tool-call tone (`tools/apprentice/render.rs:1271`, `apprentice/render.rs:2020`; duplicated `Tone::Struck`) |
| BLINK/HIDDEN | 0 | |

No italic/dim token exists for "secondary emphasis"; `text_disabled` colour is the only de-emphasis below `text_muted`.

## Worst inconsistencies (summary)

1. HTTP status colouring: 6 hand-written mappers, 1xx = muted vs danger, URLs map 3xx→text and 4xx→muted; `theme.syntax.http_status_*` unused outside the editor.
2. Low-colour "chip on" built by hand (`BOLD|REVERSED` ×14, BOLD+UNDERLINED ×~10) instead of `active_tab()`/`active_subtab()`; `key_label()` hand-rolled 27× vs 13 uses.
3. Plain glyph mode covers only bar/minimap/dashed rule; rules, `▸`, `●`, `✓✗`, `⚠` have no fallback; ~25 ad-hoc `Glyphs::Plain` branches.
4. Contrast: `text_disabled` on surface 2.8 / on selection 1.9–2.4, `insertion` as fg 1.45/1.31 — none in the validator; light 16-colour `accent` = `info` = Blue.
5. Duplicated chrome/backdrop: pane block copied in `deck.rs` and `findings/render.rs`; two backdrop dimmers (tutorial uses `Color::DarkGray` + DIM); toast widths 42/44/48; padding helper used by 12 of ~40 bordered panes.
