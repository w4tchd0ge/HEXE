# REDESIGN — HEXE UI/UX overhaul specification

Status: **design spec**, 2026-11-28, branch `design/ui-overhaul` (base `main` `1140e381`).
Inputs: `00-skills.md`, `01-inventory.md` (view IDs), `captures/` (before), `02-audit.md`
(finding IDs `A-nnn`, themes `T1`–`T15`). Work is split into `work-packages/` (WP-01…).

**What this is.** A consolidation of the lens shell into one design system and one interaction
grammar that every built-in tool and every plugin tab follows. It is not a new look: graphite
surfaces, one orange accent, witch names, frameless lens panes, the rail and the Space menu
stay (hexe-tui-design §0; 00-skills C8). What changes is that the same thing now looks and works
the same everywhere, nothing leaves the machine without its target on screen, and every entity
on screen is one key from its neighbours in the graph.

**Keys in this document.** Actions are named by id (`recast.send_to`). Where a chord is shown it
is today's default; a **new or moved default is marked ⓟ (provisional)** and goes to the one
provisional table in `docs/ux/keybindings.md` §3.11 for the user's keymap pass (user decision
2026-11-18). The rules in §3.1 are binding; the chords are not.

**Notation in mockups.** Mockups are drawn with the glyphs ratatui will render, at the stated
width. `⋮` marks rows left out where a list simply continues. `«…»` marks a token that is
data, not chrome. Colour roles are named under a mockup when they matter.

## 0. Decision summary: polish or redesign

Verdicts from `02-audit.md` §4; the justification is the audit finding that forces the
structural change. Everything not listed as redesign is **polish within the current structure**.

| Area | Decision | Why (audit IDs) |
|---|---|---|
| Design system (tokens, layout tiers, components) | **redesign as a system** | no layout primitives, 6 status mappers, 4 severity spellings, hand-built chips/frames, breakpoint zoo (A-620, A-621, A-520, A-521, A-600, A-510) |
| Outbound actions (Cast, Cast group, Ritual, Quick Cast, scans, tool runs, Apprentice tiers) | **redesign: one outbound recipe** | four disagreeing gates, single Cast unchecked, 1 000 requests on Enter (T1: A-251, A-250, A-254, A-252, A-610, A-612) |
| Pivot flow | **redesign** | send-to costs +1 chord, hidden hint, slow/useless pivot rows, graph edges without UI (T2: A-590–A-598) |
| Navigation menus (Go / Space / lens menu) | **Go keeps its look** (in-word letters, user decision 2026-11-28); Go = navigation, Space = verbs, letters agree everywhere; context menus get the same letters; new **Quick jump** mode (§3.6) | four menus, clashing letters (T3: A-030, A-031, A-561) |
| Keymap rules | **redesign of rules, provisional chords** | legacy collapses, verb clashes (T5, T6: A-563, A-566) |
| Context line, status line, toasts | **redesign** | wrong info, inverted give-way, no record (T7: A-001, A-003, A-007, A-015) |
| Help | **redesign** | wrong "Here", 670-row dump (T12: A-046, A-045) |
| Colour (16-colour, high contrast, colour-alone) | **redesign of 16-colour mapping + new palettes** | T9: A-531, A-532, A-530, A-536 |
| Held, sockets, Ritual header, Comparer layout, Cast Settings, Map card order, Findings list header, Oracle context line, Scans task table, Run dialogs, Apprentice window, insertion mode, tutorial step at 80×24, evidence viewer, Dashboard | **redesign (view)** | T14 + per-view verdicts in 02-audit §4 |
| Plugin tabs | **redesign: contract** | T13: A-640–A-645, A-393–A-398 |
| Traffic list, exchange, Logger, editor, render view, Recast, groups, Transmuter, Map tree/URLs/scope/creds, Canary, Jobs, Extensions, Settings, Apprentice lens, every other overlay | **polish** | structure sound; findings are local |
| Classic shell | **freeze** | kept working and tested, receives tokens and safety fixes only, no new features (A-408, A-025) |

## 1. Design principles

Every later decision cites one of these as **P1–P8**.

| # | Principle | What it means in practice |
|---|---|---|
| **P1** | **Pivot first.** | Every row, card line and selection that is an entity (host, service, endpoint, param, cookie, cred, finding, request, scan issue, canary hit, OAST interaction, job line, plugin row) resolves to a graph node, offers the pivot menu on `.`, and shows its two most useful next steps in the hint line. Send-to lands you on the result. No pivot costs more than 2 keys from a selected row. |
| **P2** | **Keyboard and mouse are equal.** | Every action has a keyboard path and a pointer path, both dispatching the same `Action`. Every visible control is a hit target; every hit target is in the palette with its live key. Pointer never steals focus on hover or wheel. |
| **P3** | **Nothing leaves without its target on screen.** | Any action that sends traffic, runs a tool, or lets an agent act shows *target · scope verdict · volume* in the same frame as the control that fires it; confirmation grows with volume, scope and reversibility; Cancel is the default when something leaves or is destroyed. |
| **P4** | **One grammar, everywhere.** | Context line → list │ detail → status line. A pane is a header rule plus content. The same components (chips, cards, tables, dialogs, menus) and the same verbs on the same keys in every lens, every bench tool and every plugin tab. |
| **P5** | **The screen tells the truth.** | No state carried by colour alone; no label that reads as something else; caps and cuts are visible (`N+`, `…`, `↓ N more`); unavailable says why; every warning and error is also written to the event log. |
| **P6** | **Dense where data lives, calm where decisions are made.** | Lists and tables are one row per item with aligned columns; decision surfaces (confirms, scope, argv review, onboarding) are short with one default. A wider terminal earns more columns and less truncation, never more padding. |
| **P7** | **Witch names, plain hints.** | Recast, Ritual, Transmuter, Oracle, Canary, Apprentice, Coven, Quick Cast, Scry, Cauldron keep their names; every one carries a plain one-phrase hint (`Recast · resend and edit one request`) wherever it is offered for the first time (Go menu, lens chip, empty state, tour). |
| **P8** | **The user owns the look and the keys.** | Colours via tokens only, keys via the keymap only, layout preferences as config keys; everything restylable through `theme.toml`, rebindable through `keymap.toml`, hot-reloaded; correctness (escaping, scope, never auto-send) is not a preference. |

## 2. Design system

Written so a plugin author can follow it without reading HEXE's source. Every value here
becomes a token or a helper in `crates/hexe-tui/src/theme/` and `crates/hexe-tui/src/ui/kit/`
(new module, WP-02), and the plugin view API exposes the same names (§5).

### 2.1 Spacing, grid and layout tiers

**Unit.** One terminal cell horizontally, one row vertically. The scale has three steps:

| Token | Cells | Use |
|---|---|---|
| `space.0` | 0 | between a glyph and its label (`▸Title` is never used; see `space.1`), inside chips |
| `space.1` | 1 | pane content padding (left and right), column gutter, gap between a key and its verb, between context-line items |
| `space.2` | 2 | dialog and card horizontal padding, gap between column groups, gap between buttons |

Vertical: data lists never have blank rows. Decision surfaces (dialogs, cards, empty states)
use exactly one blank row between blocks. A section rule (`─ Section ─`) replaces a blank row
inside cards.

**Rules** (P4, P6; fixes A-500, A-501, A-502, A-503, A-621):

| Rule | Value |
|---|---|
| Pane content area | `ui::kit::content(pane)` = the pane minus its header rule, minus `space.1` left and right. **Nothing draws into `Block::inner()` directly.** Lens and classic alike. |
| List row height | 1 row; a group header is a muted row with `space.1` indent |
| Column gutter | `space.1` between columns; `space.2` between groups (identity │ primary │ metrics) |
| Label column (key/value rows: cards, forms, detail panes) | 12 cells; grows to the longest label up to 16; values start at one shared column inside a pane |
| Prose width | max 72 cells (empty states, dialog bodies, help paragraphs, Off screens); block centred in the pane, lines left-aligned |
| Dialog padding | `space.2` left/right, 1 row top/bottom, 1 blank row above the button row |
| Menu padding | `space.1` left/right; key column right-aligned with `space.2` before it |
| Toast | max 44 cells (one constant `ui::kit::TOAST_MAX`) |
| Minimum pane | 6 cols × 3 rows (unchanged clamp); a pane below that folds into a deck |

**Layout tiers** replace the 19 ad-hoc width comparisons (A-600). Every tool reads
`cx.tier` and the height class; no raw width literal outside `shell/levels.rs` (lint in WP-02).

| Tier | Width | Lens columns | Splits | Tables |
|---|---|---|---|---|
| `narrow` | 60–79 | one: list, **or** the opened item (Enter / Esc) | every split stacks; request and response are **one pane at a time** with `Tab` and a one-line header for the other | primary column + id + status only |
| `compact` | 80–99 | one; peek `v` under the list | request above response (stacked); Cast Settings as a deck over the response | add size, method |
| `two` | 100–149 | list │ detail (list = max(56, 46 %)) | request │ response side by side when each half ≥ 50 cells, else stacked | add type, time |
| `three` | 150–199 | rail 17 │ list 62 │ detail | detail: request │ response side by side | all default columns |
| `wide` | ≥ 200 | rail 17 │ list max(62, 36 %) │ detail | request │ response │ Cast Settings (Recast), side-by-side preview (Traffic) | optional extras (TLS, Tool, Comment) shown |

Height classes: `short` < 20 rows (decks instead of stacks, tutorial strip form), `normal`
20–39, `tall` ≥ 40. Below 60×16 the too-small state (unchanged, S-SMALL).

**Column fit.** `ui::kit::fit_columns(cols, width)`: every table has exactly **one flex column**
(the primary: Path, URL, Title, Check, Payload, Detail); all others are fixed to their content
maximum within `[min, max]`; columns drop whole in a declared give-way order; the flex column
never shrinks below 32 cells while an optional column remains. Acceptance: no `…` in the primary
column at 200×60 when the value is shorter than 80 cells (fixes A-510, A-507, A-508, A-171).

**Truncation.** Paths and URLs cut in the **middle**, keeping the last segment and the last query
parameter (`/search?q=AAAA…&redirect=…evil.example`) (A-163). Hosts, titles and prose cut at the
end with `…`. Ids, status codes, counts, keys and chord labels are never cut; they give way whole.
A cut line in an editor ends in `›`; a pane with content below the fold shows `↓ N more` on its
rule (A-164, A-355, A-399).

### 2.2 Colour roles

Draw code asks for a **role**, never a colour. Roles marked **new** are added by WP-01; the rest
exist today under the same name (`theme.md` §3).

| Role | Use | Never use for |
|---|---|---|
| `bg` | screen background | — |
| `surface` | context line, status line, overlays, menus | content panes |
| `surface_raised` **new** | the selected card in a list of cards, a dialog's command-review block, the event-log row under the pointer | anything that is not "lifted" |
| `border` | unfocused rules, `│` separators, decoration | text that must be read |
| `border_focus` | the focused pane's rule, every overlay frame | anything else |
| `text` | body text, values, titles | — |
| `text_muted` | secondary facts, labels, units, crumbs | the only difference between two states |
| `text_disabled` | controls that cannot act now (with a reason) | prose, anything to read |
| `accent` | **pointer only**: focus marker, focused title, palette match characters, menu letters, accent chips (`N new ↓`) | status, decoration, a second orange thing |
| `accent_fg` | text on `accent` (active lens chip) | — |
| `key` | key labels in hints, menus, help | — |
| `selection` / `selection_fg` | selected row / text | hover |
| `hover` | control under the pointer (underline in 16/none) | selection |
| `status.ok` / `status.warn` / `status.danger` / `status.info` | outcome and health states, always with a glyph or word | decoration, severity |
| `http.status(code)` **new helper** | `1xx` muted · `2xx` ok · `3xx` info · `4xx` warn · `5xx` danger · `none` (no response) muted `—` · error `ERR` danger; **bold** everywhere; replaces the six mappers (A-520) | — |
| `http.method(m)` **new helper** | safe methods (`GET HEAD OPTIONS TRACE`) in `text`; state-changing methods in `role.keyword` **bold** — the eye finds the requests that change state (P3) | — |
| `severity.critical` **new** · `.high` · `.medium` · `.low` · `.info` | the 4–8-cell severity badge only (§2.6 Severity badge) | row backgrounds, menus' generic tags |
| `confidence.certain/firm/tentative` | confidence words | — |
| `scope.in` / `scope.out` / `scope.excluded` **new roles** (map to `ok` / `warn` / `text_disabled`) | the scope chip and tree scope marks, always with `●`/`○`/`×` and a word | — |
| `diff.add` / `diff.remove` / `diff.change` **new** (backgrounds) | Comparer, Scry, Recast change marks | status |
| `match` / `match_fg` | search hits | — |
| `insertion` / `insertion_fg` | insertion-point **background** only (hot point, marked points). Never as a foreground (A-534) | text colour |
| `control`, `escape`, `role.*`, `syntax.*`, `highlight.*` | as today (theme.md §3.2–3.4) | — |

**Palettes.** Five built-ins (`[ui] theme = "graphite" | "graphite-light" | "nightshade" |
"high-contrast" | "high-contrast-light"`, plus `auto` and `ansi`). `dark`/`light` stay as aliases
of `graphite`/`graphite-light`. Default stays `graphite` until the user decides (Q-01).
`nightshade` is the witch-themed palette: a violet-cast graphite (the night), the same ember
orange as the only accent (the fire under the cauldron), status colours unchanged so meaning
does not move between themes. All values were checked with the WCAG formula against
`theme.md` §4 (graphite/nightshade/light: all pass; high-contrast: text ≥ 13:1, disabled ≥ 6:1,
borders ≥ 5:1 by design, outside the recessive 1.8–3.0 band).

Truecolor hex · xterm-256 index (`→` = changed from today):

| Role | graphite | graphite-light | nightshade | high-contrast | high-contrast-light |
|---|---|---|---|---|---|
| `bg` | #16181d · 234 | #fbfbfc · 231 | #141219 · 233 | #000000 · 16 | #ffffff · 231 |
| `surface` | #22252c · 235 | #e8ebf0 · 255 | #1e1b25 · 234 | #101010 · 233 | #f0f0f0 · 255 |
| `surface_raised` | #2b2f38 · 236 | #dde1e8 · 254 | #282432 · 235 | #1c1c1c · 234 | #e2e2e2 · 254 |
| `border` | #4a505c · 239 | #a9b0bb · 249 | #4c4659 · 239 | #8c8c8c · 245 | #6e6e6e · 242 |
| `border_focus`, `accent` (default; the user may choose another, below) | #ff8c42 · 209 (ember) | → **#7d2a9a · 90 (plum)** (was #b03a0a) | #ff8c42 · 209 (ember) | #ffa14a · 215 (ember) | → **#5e1a78 · 54 (plum)** (was #9c3300) |
| `accent_fg` | #16181d · 234 | #ffffff · 231 | #141219 · 233 | #000000 · 16 | #ffffff · 231 |
| `text`, `key` | #d8dce3 · 253 | #1f2328 · 235 | #ddd8e6 · 253 | #ffffff · 231 | #000000 · 16 |
| `text_muted` | #8f96a3 · 246 | #59616e · 241 | #9a92aa · 247 | #d2d2d2 · 252 | #303030 · 236 |
| `text_disabled` | → #737a86 · 244 (was #636a76) | → #737a86 · 244 (was #868d98) | #7a7289 · 244 | #a6a6a6 · 248 | #5a5a5a · 240 |
| `control` | #636a76 · 242 | #868d98 · 246 | #6a6378 · 242 | #8c8c8c · 245 | #6e6e6e · 242 |
| `status.danger` | #f47067 · 203 | #c4291c · 160 | #f47067 · 203 | #ff7070 · 203 | #a80000 · 124 |
| `status.warn` | #e8b339 · 179 | #8a5a00 · 94 | #e8b339 · 179 | #ffd24d · 221 | #6b4200 · 58 |
| `status.ok` | #5fb86c · 71 | #17702f · 22 | #5fb86c · 71 | #63e67f · 78 | #005a1e · 22 |
| `status.info` | #6cb6ff · 75 | #0b62c4 · 26 | #7fb8ff · 111 | #80c8ff · 117 | #0042a8 · 25 |
| `severity.critical` (new) | #ff5f87 · 204 | → #7a0019 · 88 (oxblood; clear of the plum accent and the berry keyword) | #ff5f87 · 204 | #ff7aa8 · 211 | → #6e0014 · 52 |
| `selection` | #33415a · 238 | #c8daf4 · 189 | #3a3152 · 237 | #1e4b8f · 24 | #bcd6ff · 153 |
| `selection_fg` | #d8dce3 · 253 | #1f2328 · 235 | #ddd8e6 · 253 | #ffffff · 231 | #000000 · 16 |
| `hover` | #2a2e37 · 236 | #dde1e8 · 254 | #282432 · 235 | #262626 · 235 | #e6e6e6 · 254 |
| `match` | #5c4b00 · 58 | #ffe17a · 222 | #5c4b00 · 58 | #5c4b00 · 58 | #ffe066 · 221 |
| `insertion` (bg only) | #4d2e12 · 52 | #ffd6ad · 223 | #4d2e12 · 52 | #5a3300 · 58 | #ffcf99 · 222 |
| `diff.add` (new, bg) | #1f3a28 · 22 | #d9f2df · 194 | #1f3a28 · 22 | #0f3d1c · 22 | #cdeed6 · 194 |
| `diff.remove` (new, bg) | #46232a · 52 | #f8dade · 224 | #46232a · 52 | #4d1418 · 52 | #f6cfd3 · 224 |
| `diff.change` (new, bg) | #3d3518 · 58 | #f6ecc8 · 230 | #3d3518 · 58 | #423400 · 58 | #f2e4b0 · 223 |
| `role.name/keyword/string/literal`, `highlight.*`, `escape` | unchanged (theme.md §6.1) | unchanged (§6.2) except `role.keyword` → #a3175f · 125 (berry), so methods never share the plum accent | as graphite | as graphite, lifted to ≥ 7:1 in WP-01 | as light, darkened to ≥ 7:1 in WP-01 |

(256 indices for `diff.*` are pinned to hue cells 22/52/58 because the nearest-colour mapping
collapses them to grey.)

**Accent: the user's choice** (user decision 2026-11-28). Dark palettes default to **ember**
orange, light palettes to **plum** (the earlier burnt orange read like another proxy tool's
brand). `[ui] accent = "default" | "ember" | "plum" | "berry" | "indigo" | "teal" | "moss" |
"#rrggbb"`: presets carry a dark- and a light-palette value; a custom hex keeps its hue and chroma
and HEXE adjusts its lightness per palette until accent ≥ 4.5:1 on `bg` and `surface` and ≥ 3:1 on
`selection` (the adjusted hex is shown). `accent` and `border_focus` both take it; 16 colours and
`none` keep the palette's own mapping. An accent close to a status hue gets a warning, not a
refusal. Precedence: an explicit accent in `theme.toml` > `[ui] accent` > the palette default.
Chosen on first start in **Your colours** (O-COLOURS, §4.11) and later in Settings › Display.

Measured (WCAG): `text_disabled` on `surface` 3.55 (graphite, was 2.81 — A-529), 3.62 (light),
3.71 (nightshade); `text` on `diff.*` ≥ 9.0; `accent` on `selection` ≥ 4.25 in every palette.

**16-colour mapping** (`[ui] color = 16` or detected; the terminal owns the hues, so legibility
comes from the pairing column). Changes fix A-531, A-532, A-534:

| Role | dark terminal | light terminal | pairing that carries meaning without hue |
|---|---|---|---|
| `accent`, `border_focus` | → **BrightCyan** (was BrightYellow, ≈ warn) | → **Magenta** (was Blue = info) | `▸` marker, heavy `━` rule, bold title |
| `status.warn` | Yellow | → **Red** (was Yellow: invisible on white) | `!` glyph or the word (`4xx` digits, `Intercept on`) |
| `status.danger` | BrightRed | Red **bold** | `✗` glyph or `ERR`/`5xx` digits, bold |
| `status.ok` | BrightGreen | Green | `✓` glyph or `2xx` digits |
| `status.info` | BrightBlue | Blue | `i`/`→` glyph or `3xx` digits |
| `text_muted`, `text_disabled`, `border`, `control` | BrightBlack (unchanged; Q-07) | BrightBlack | disabled rows always carry their reason text |
| `selection`, active chip, filled button | reverse | reverse | reverse + bold, `▸` |
| `insertion` | → **reverse** (was Magenta) | → **reverse** | hot point reverse + underline; marked `+` |
| `role.literal` | → Cyan (was BrightCyan = accent) | Cyan | — |
| `severity.*` | critical BrightMagenta bold · high BrightRed bold · medium Yellow (dark) / Red (light) · low Blue · info default | same | the badge word (`CRIT HIGH MED LOW INFO`) |
| `diff.*` | add Green fg · remove Red fg · change Yellow/Red fg | same | `+ − ~` gutter |

**`none` (NO_COLOR, `[ui] color = "none"`).** No colour at all; every role maps to `Reset`.
What carries meaning instead:

| Meaning | `none` form |
|---|---|
| focused pane | heavy `━` rule + `▸ Title` bold |
| selected row (focused list) | reverse + bold + `▸`; unfocused list: `▸` only |
| active chip / tab / view | reverse + bold |
| hover | underline |
| status / severity / scope | the glyph or word only (`✓ ! ✗`, `4xx`, `HIGH`, `● in scope`) |
| search hit | underline + bold |
| insertion point | reverse + underline (hot), `[ ]` brackets (candidate) |
| diff | `+ − ~` gutter |
| minimap, size bar | not drawn (they are colour-only encodings) |
| backdrop under a modal | nothing (no dim, no SGR 2; A-535) |

`NO_COLOR` precedence stays: explicit `[ui] color` wins, then `NO_COLOR`, then detection.
Settings › Display shows the resolved depth and its source (`16 colours · from NO_COLOR`) (A-538).

### 2.3 Borders and focus

| Element | Lens shell | Classic shell (frozen) |
|---|---|---|
| Pane | header rule only: `─ Title · meta ──── switch ─`; focused `━ ▸ Title · meta ━━━` in `border_focus`, title bold `accent` | framed (`┌─┐` / focused `┏━┓`), unchanged |
| Column separator | one `│` in `border`; it is the drag gutter with a ±1-cell grab margin (A-586, A-650) | the border |
| Stacked panes in one column | the lower pane's header rule is the separator; `┄` only between a stacked request and response inside one pane | border |
| Overlay | `border_focus` heavy frame `┏━┓`, title bold `accent` on the top edge, `surface` fill | same |
| Section inside a card | `─ Section · n ─` in `border`, muted title | same |
| Double, rounded, dashed frames | never | never |

**Focus: exactly one cue on screen** (unchanged rule, now enforced per component):
- Pane focus = the heavy rule + `▸ Title`. The selected row of the focused list = `selection`
  band + `▸`; of an unfocused list = `▸` in `text_muted` only, **no band** (fixes A-356).
- A list that has no rule (the lens list column) shows focus as `▸` bold `accent` on its
  context-line chip **and** the band (A-524).
- Overlays own focus; every pane under a modal draws unfocused. Context menus don't dim.
- Rule cue budget: heavy rule + accent title. `▸` belongs to rows and the focused title only;
  it no longer marks submenus or "next" buttons (A-022, A-023).

### 2.4 Typography (modifiers) and key labels

| Modifier | Means | Never |
|---|---|---|
| **bold** | titles, counts, status digits, the selected/active item, state-changing methods, key labels | body text, whole rows |
| underline | hover (16/none), links, escapes (`\xNN`), the chosen value in a two-state control in `none` | the only cue for selection or a mnemonic in a menu |
| reverse | selection and active chips in 16/none, the text caret | decoration |
| italic | comments in markup, tentative confidence, info lines in tool output | anything to act on |
| dim (SGR 2), blink, crossed-out | **never** (A-535). The struck Apprentice tool-call tone becomes `text_disabled` + `✗` | — |

**Key labels: one notation everywhere** (fixes T4: A-008, A-157, A-082). The long form
`Ctrl+R`, `Alt+Shift+A`, `Shift+F9`, `Space`, `Enter`, `Esc`, `←`/`→` is used in prose, menus,
the palette, help, dialogs, empty states, toasts, the tutorial **and** the status line.
Under width pressure the status line (only) may switch to the compact form `^R`, `M-⇧A`, `⇧F9`,
and when it does, help's first group explains it (one line). Every key in copy comes from a
`{action.id}` placeholder resolved from the live keymap; a lint in WP-04 rejects literal chord
strings in render code and copy tables (A-268, A-364, A-390).

### 2.5 Glyphs (with ASCII fallbacks)

`[ui] glyphs = "plain"` now covers **every** glyph below (A-539); `ui::kit::glyph(Glyph::X)`
is the only way to draw one (WP-01). `none` colour depth keeps Unicode unless glyphs are plain.

| Glyph | Meaning (one only) | Plain |
|---|---|---|
| `━` / `─` | focused / unfocused rule | `=` / `-` |
| `│` | column separator, status segment separator | `|` |
| `▸` | focus marker, selected row | `>` |
| `›` | submenu, breadcrumb separator, clipped line end | `>` (submenu), `/` (crumb), `>` |
| `‹ ›` | more items off-screen (clickable) | `< >` |
| `·` | separator inside a segment | `-` |
| `…` | cut text | `...` |
| `▾` | opens a menu (dropdown, chip menu) | `v` |
| `↓ N more` / `↑ N above` | content beyond the fold | `v N more` / `^ N above` |
| `●` / `○` / `×` | in scope / partly / excluded; also proxy dot | `*` / `o` / `x` |
| `✓` / `!` / `✗` | ok / caveat or warn / error or failed | `ok` / `!` / `x` |
| `↻` | running / in flight (only) | `~` |
| `←N` | "rerun of / from #N" (replaces the second `↻` meaning, A-369) | `<-N` |
| `■` | cancelled / stop | `#` |
| `+` | marked (Mark rows, insertion) | `+` |
| `•` | unsent edits | `*` |
| `◆` / `◇` | the open project / plugin-provided | `@` / `<>` |
| `▎` | change mark | `*` |
| `+ − ~` | diff add / remove / change gutter | `+ - ~` |
| `▏▎▍▌▋▊▉█` | size bar (optional column, off below `two`) | `#` |
| `▀` | minimap (only when the list is longer than 2 screens, A-506) | not drawn |
| `⠋⠙⠹⠸⠼⠴⠦⠧` | spinner (only with a label) | `-\|/` |
| `N+` | capped count | `N+` |
| `»` | tab in editor text | `>` |

Retired: `⚠` (use `!`), `◂`/`▶`/`◀` on buttons (use words), `⏎ ⚑ ◷` one-offs (A-023).

### 2.6 Components

Each component lives once in `ui::kit` (WP-02/WP-03) and is used by every tool and by the plugin
host. "Keys" names actions; chords are today's defaults unless marked ⓟ.

#### Context line (S-CTX) — row 0 of every lens column

```
 Traffic ▾  proxy  sockets  all   / filter…   host 127.0.0.1:9000   2xx 3xx [4xx] 5xx  ✕   12 of 20 flows
 └ lens chip └ view switcher      └ filter    └ crumbs (named)      └ chips (active = [ ])└clear └ count
```
- **Anatomy:** lens chip (`active_tab()`, `▾` = opens the navigation menu O-GO) · view switcher
  (every view name always visible from `compact` up; collapses to `proxy ▾` only in `narrow`,
  A-002) · filter slot · **crumbs are named by their column** (`host 127.0.0.1:9000`, never glued
  to the view word; A-001) · chips · count `N flows` / `n of N flows` (one noun per lens, A-159).
- **Give-way** (right to left, whole items): inactive chips → crumbs → view names (to `▾`) →
  filter placeholder text. **An active chip, `✕ clear`, the count and the lens chip never drop**
  (A-003, A-197, A-352). From `two` the line spans the list **and** detail columns until the
  exchange line needs its space, so a wider terminal never shows fewer chips (A-601).
- **States:** idle · filter editing (caret, `Enter apply · Esc restore` in the status line) ·
  filter active (text, `✕`) · filter error (`! unknown term status:` in `warn`, list unchanged;
  A-198) · unfocused (no caret) · owned by a tool (Recast: item, target chip, attempts).
- **Keys:** `nav.search` `/`, `lens.view_next/prev` ⓟ (one action for every switcher, A-405),
  chip toggles `history.filter.*` ⓟ, `history.filter.clear` `x`. **Mouse:** every item is a
  `Button`; right-click on a chip = no-op (A-581); wheel over the switcher = next/prev view.

#### Target chip — wherever something can be sent (P3)

```
 → shop.acme.test:443  ● in scope             → 10.0.0.5:8080  ○ out of scope ▾        → not set · Ctrl+L
```
- Shows target host:port and the scope verdict (`●` `scope.in` / `○` `scope.out` / `×`
  `scope.excluded` + the word), recomputed when scope changes. Non-default send options follow
  muted: `· h2 · follows 3xx` (A-276). Click = edit target (`recast.edit_target`); right-click /
  `▾` = `Show host in Map` / `Add to scope…` / `Copy`. Used by Recast, Ritual, groups, Quick Cast,
  the insertion menu, the Scans Ran card and tool-run confirms (fixes A-250, A-252, A-254, A-367).

#### Action bar — bench tools only (Recast, Ritual; plugins may declare one)

```
 [ Cast ] → shop.acme.test:443 ● in scope · h2      [ Cast group · 3 → 2 hosts · sequence ▾ ]   Group…  Settings  + New
```
- Primary button first and never dropped; the target chip sits **right after it** (Proximity,
  A-261, A-504); secondary actions as plain words, left-packed with `space.2`, give-way from the
  right. A button that cannot act is `text_disabled` with its reason on hover / in the status
  line (A-262, A-283). Long runs show state in place: `[ ■ Cancel ] ↻ 6 s` (A-266, A-253).
- Ritual's views become this bar's view switch; Start lives on the bar on every view (A-252, A-279).

#### Pane header rule (S-PANE)

`━ ▸ Request · 245 B · read-only ━━━━━━━━━━━━━ brief raw hex ━` / unfocused `─ Response · 156 B · 56 ms ─ … ─`.
Anatomy: title · meta (`·`-joined, give way from the right: caveat stays last to drop, A-166,
A-167) · right-aligned view switch · `↓ N more` when content continues (A-164). Count format
`Title · n` everywhere (A-527). A pane with an unfocused caveat shows `!` and the caveat text on
hover/focus. One function `pane_rule(title, meta, switch, focused)`; the two copies go (A-024).

#### List / table

```
 ▸ 11  POST    /api/v1/cart                        201   193 B  json  56 ms   F1
   12  GET     /api/v1/export?fmt=csv&…&from=2026  500   264 B  text  69 ms
```
- Columns: identity (id, marks) │ primary (flex) │ metrics (status, size with unit, type, time)
  │ links (`F1` finding, `C` canary hit, `S` scan issue — clickable, opens the pivot menu; A-201).
- Marker cells: 3 (focus `▸`, highlight `●`, comment `*`) — never sharing a cell (A-195, A-093).
- Selection lands on the nearest surviving row after filter/delete; never `0/N` with N>0 (A-153).
- **States:** empty (§ empty state) · loading (`Loading …` row, muted) · error · filtered to zero
  (`No matching flows · n hidden · x clears`) · overflow (windowed; minimap only when > 2 screens;
  the minimap thumb is drawn **over** status marks, A-151) · in flight rows (`…` status, ticking
  time; A-199).
- **Keys:** `nav.*`, `nav.confirm` open, `graph.pivot_open` `.`, `history.sort_next_column`
  `s`/`S`, `traffic.peek` `v`, `history.delete` `Delete`, `history.filter.clear` `x`.
  **Mouse:** click selects, double-click = Enter in **every** list (A-585), triple-click = double,
  header click sorts by that column, right-click = row menu, wheel scrolls without focus.

#### Request / response editor (V-EDITOR)

Unchanged widget; changes: hex rows sized to the pane (16/8/4 bytes) so offset, hex and ASCII
always fit (A-165); `read-only` is the last status part to drop (A-167); `↓ N more` on the rule;
copy of a cut body names the cut (A-204); **find** (`editor.find`, `editor.find_next/prev` ⓟ —
the keymap comment's `alt+f` is not used, it is Create finding) with `k of n` in the status line
and `match` overlays (A-169); horizontal wheel/Shift+wheel scrolls no-wrap text (A-582).

#### Diff view (Comparer, Scry)

Side-by-side with **filler rows** so both sides stay aligned; a `+ − ~` gutter carries the kind
without colour; one legend line `− 3 removed · + 5 added · ~ 2 changed`; `◂ 1/4 ▸` stepper
(`comparer.diff_next/prev`). Unified form `− A  + B` at `narrow`. (A-300, A-296, A-537.)

#### Status line (S-STATUS) — the last row

```
 Traffic › list · 11/20 flows │ 127.0.0.1:8080 · Intercept off │ !2     Enter open · . pivot · Ctrl+R recast · / filter · Space more
 └ left: where you are         └ middle: proxy state (no rail)   └ log  └ right: hints, the pane's verbs first, ≤ 5 + "Space more"
```
- **Left:** `Lens › pane · position noun`; the focused editor shows `Ln 4, Col 12 · JSON · read-only`.
- **Middle:** listener + Intercept only when the rail is not on screen (A-009); `Proxy stopped ·
  port in use · Restart` (warn, clickable, at every width; A-152); `◆ no project · in memory`
  when no project is open (A-016); unread event-log badge `!N` / `✗N` (A-015); Apprentice / Run /
  Scry chips unchanged.
- **Right:** hints from the live keymap: **the focused pane's own verbs first** (rank: open,
  pivot, primary send, filter), globals collapse into `Space more` (Space menu) and `Ctrl+P` only
  at `three` and up; max 5 hints (Miller; A-007, A-156, A-351). A toast takes the right segment
  only below `two`; from `two` it sits left of the hints (A-013).
- **Modes and overlays** name themselves on the left (`Insertion points · 3/10`, `Mark rows · 2
  marked`, `Quit hexe?`) and show **their** keys on the right (A-055, A-058, A-092).

#### Toast and event log

- Toast: `glyph what happened · next step`, ≤ 44 cells, one at a time, bursts coalesced; Info /
  Success 4 s, Warn 6 s, Error 8 s. Every Warn and Error toast is **also appended to the event
  log** (A-015, A-617). A toast that offers an action carries it as a key (`Sent to Recast #3 ·
  Enter opens` — valid for its lifetime, §3.5).
- **Event log** (new overlay O-LOG, replaces the Dashboard stub V-DASH; `app.event_log` ⓟ, Space
  ▸ App `l`): newest first, `time · level · source · text`, filter by level, `Enter` jumps to the
  thing it is about (job, scan, request), `c` copies, survives the session in the project.

#### Modal (dialog) and confirm

```
┏━ Delete #11 POST /api/v1/cart? ━━━━━━━━━━━━━━━━━━━━━┓
┃                                                      ┃
┃  The request and its response are removed from the  ┃
┃  project. Findings that cite it keep their evidence. ┃
┃                                                      ┃
┃                        [ Cancel ]  [ Delete ]        ┃
┗━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┛
 Delete? │ Tab move · Enter choose · Esc cancel
```
- Title = the verb + the exact target. Body = consequence, ≤ 4 lines + `and N more`. **Keys live
  in the status line**, not in the body (A-058). Width 58, fits content up to 100.
- **Default button by class** (00-skills C5): *reversible local* → the verb; *destructive or
  data loss* → Cancel (quit with unsaved in-memory history: Cancel + a loss line, A-059, A-611);
  *outbound* → the outbound confirm below. Destructive buttons fire on **release**.
- **Undo instead of confirm** for single-item local deletes that can be restored (handoff
  delete, clear finished scans, unload plugin): the action runs and a toast `Cleared 3 scans ·
  u undo` stays 6 s (A-371, A-391, A-083).

#### Outbound confirm (new; one component for every send — P3, T1)

```
┏━ Cast to an out-of-scope host? ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┓
┃                                                                ┃
┃  → 10.0.0.5:8080        ○ out of scope (no include rule)       ┃
┃  1 request · POST /api/v1/cart · Recast #3                     ┃
┃                                                                ┃
┃  [ ] Don't ask again for 10.0.0.5:8080 this session            ┃
┃                                    [ Cancel ]  [ Cast anyway ] ┃
┗━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┛
```
- **Lines:** target(s) with scope verdict · volume (requests, hosts, mode: `sequence`, `at once
  (race)`, `1 000 requests · ~2 min at 8/s`) · source item · the scope rule that matched when in scope.
- **When it appears** (`[outbound]` config keys, defaults shown): out of scope → always (excluded
  never sends); in scope and volume > `confirm_over = 100` requests → yes; `at once` (race) group
  → yes; more than one host → yes; Apprentice Tier-2 start and Tier-3 allow-always → yes, naming
  the rule (A-079, A-086). Otherwise nothing asks, but the target chip is on screen at fire time.
- Cancel default; grace period on unrequested dialogs (existing `grace`); same keys everywhere.
- The **tool-run confirm** (argv review) keeps its own body but uses this header and adds the
  scope line when in scope (A-365); a remembered ("don't ask again") run's toast names the target
  (A-366).

#### Context menu (O-MENU) and pivot section

```
                 ┏━ #11 POST /api/v1/cart ━━━━━━━━━━━━━━━━━┓
                 ┃ Go to                                   ┃
                 ┃ 1 → its finding F-2                     ┃
                 ┃ 2 → 3 resends of this request           ┃
                 ┃ 3 → requests with param coupon (4)      ┃
                 ┃ 4 → host shop.acme.test in Map          ┃
                 ┃ ─────────────────────────────────────── ┃
                 ┃ Send to R̲ecast                 Ctrl+R   ┃
                 ┃ Send to Ri̲tual                 Alt+I    ┃
                 ┃ Comp̲are with…                ›          ┃
                 ┃ Copy̲ as                      ›          ┃
                 ┃ H̲ighlight                    ›          ┃
                 ┃ C̲omment…                           c     ┃
                 ┃ D̲elete…                       Delete   ┃
                 ┗━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┛
 #11 · Send to Recast · opens a preloaded tab, nothing is sent      letter runs · 1–9 pivots · Esc
```
(Underlined letter = the row's quick key, drawn in `accent`, bold, underline.)
- Title = the subject (A-049). **Pivot rows first, numbered `1`–`9`**: `.` then a digit = 2 keys
  (A-592). Pivots are ranked specific-first; a pivot whose result equals the current view is
  dropped (`requests to 127.0.0.1 (20)` when the list shows those 20). Cached per node for the
  session: the section is drawn **immediately** from cache, refreshed in place without moving the
  selected row; uncached rows stream in below a `loading…` row (A-052, A-598).
- **Every other row has a quick letter inside its label**, exactly like the Go menu (user
  decision 2026-11-28; replaces the old "no letter-jump" rule MENU-06). Letters are stable per
  action across every menu (Send to Recast is always `r`, Send to Ritual `i`, Compare `p`, Copy as
  `y`, Highlight `h`, Comment `c`, Delete `d`); a destructive row still opens its confirm.
- **Ways to open it:** right-click; `nav.context_menu` (`Shift+F10`, the Menu key, `Alt+M`); `.`
  in lists (opens it with the pivots highlighted); and from **Quick jump** (§3.6), which moves the
  cursor to any visible thing first — so every visible thing is reachable as *jump label → menu
  key → letter* without the mouse.
- Submenus use `›`; every bound row shows its chord (primary; the fallback is in help; A-053).
  Disabled rows show their reason in the key column; their letter shows the reason as a toast.
- Mouse: rows act on release; right-click on a row reopens at the pointer; the first click on a
  row that appeared < 300 ms ago is ignored once (time-based settle, A-587).

#### Quick menus — Go (navigation), Mode, Space (verbs)

One component (`ui::kit::quick_menu`) that **keeps today's game-like look** (user decision
2026-11-28): a centred framed box where every row's quick key is **one highlighted letter inside
its name** (`accent`, bold, underline; a key that is not in the name is drawn before it). The menu
is a little word puzzle you learn by sight. What changes underneath:
- one letter means one destination or one verb in **every** menu (K6, A-030), and letters are
  assigned from the shared table, so they never move between sessions or shells;
- the highlighted row's one-phrase description appears in the **status line**, not in the menu,
  so the menu stays compact (P7, A-033);
- disabled rows show their reason; the Space menu uses the same centred box (A-034).
Layout per menu in §4 (O-GO, O-SPACE, O-MODE). Keys: letter runs, `↑↓`/`Tab` move, `Enter` runs
the highlighted row, `Esc` closes; mouse: click runs on release, wheel scrolls.

#### Command palette (O-PALETTE) and pickers

- Empty query: **Recent** (last 5 run) · **Here** (focused pane's actions) · then by lens.
  Categories are lens/place names with old tool names as search keywords (`Proxy` finds Traffic;
  A-040). Footer `324 actions · ↓` (A-039). Score floor drops weak matches (A-041). No match:
  `No matching actions · ? shows keys · Esc clears`, `Enter run` hidden (A-042).
- **Picker** (project picker, wordlist, check, recipe, transmute op): same component — query line,
  rows with a muted second column, a preview line, `Enter pick · Esc close` in the status line.
- Mouse: hover **selects** (as menus; A-579), click runs on release.

#### Form field

`Label        value▏                    ` — label column (§2.1), value with caret, hover band
across the field, inline error under the field in `danger` with `✗` until the value changes
(A-260, RITUAL-13); `‹ value ›` cyclers are clickable as a whole field, wheel cycles (A-057);
a two-state choice shows `● on  ○ off` (A-275). Required fields are named in the help line.

#### Card (Map node card, Ran card, finding detail, plugin key-value)

Sections `─ Facts ─`, label/value rows, `Next` section **pinned** at the bottom of the visible
card when the card is taller than the pane, with `↓ N more` above it (A-355). The selected card
row uses `selection` only when the card has focus.

#### Severity badge

Fixed width: `CRIT` `HIGH` `MED ` `LOW ` `INFO` (4 cells) in tables and menus; long form
`Critical High Medium Low Info` in detail rows; colour `severity.*` + the word; one helper
`ui::kit::severity(level, width)` used by Findings, Scanner, Map, menus and plugins (A-521, A-370).

#### Empty, loading, error, unavailable states

| State | Form |
|---|---|
| Empty | bold headline naming the state (`No traffic yet`) + ≤ 2 muted teaching lines with live `{action.id}` keys; **one** empty state per lens: sibling panes stay blank with their muted title (A-374, A-381, A-389) |
| Loading | muted `Loading <thing>…`; spinner only with a label and only after 300 ms |
| Error | `✗ <what failed>` bold danger + plain cause + next step (`{render.cycle} tries another renderer`); raw error chains go to the event log (A-155, A-190) |
| Unavailable | `<Thing> is unavailable · <why>` + the fixing action as a button (`[ Open Settings › Oracle ]`; A-387) |
| Proxy stopped / no project / engine starting | reflected in every empty state that would otherwise give false instructions (A-152, A-180) |

## 3. Interaction model

### 3.1 Keymap

#### Layers

Lookup stays innermost-first (`keymap/mod.rs`); the layers below name what each level may bind.

| Layer | Contexts | May bind | Examples |
|---|---|---|---|
| **L0 universal** | every context, including overlays and modes | only these, with these meanings: `Esc` back/close/leave · `Enter` confirm/open · `Tab`/`Shift+Tab` next/prev pane or field · arrows, `PgUp/PgDn`, `Home/End` move · `F1` help (`?` outside text entry) · `Ctrl+Q` quit · `Ctrl+C` copy selection | an inner context may *refine* (Enter = "edit" in Settings) but never contradict (fixes payloads `Esc` = show interactions) |
| **L1 global** | `[global]` (all non-modal chains) | navigation and the cross-tool verbs | palette, Go, Mode, Space, context menu, send to Recast/Ritual, intercept, insertion points, Scry, Apprentice toggle/halt |
| **L2 tool** | `[recast]`, `[ritual]`, `[target]`, … | the tool's own commands, as chords | cast, start, tabs, target edit |
| **L3 pane** | `[list]`, `[history]`, `[editor]`, `[finding_list]`, … | bare keys from the **verb table** only (lists), editing keys (editors) | `/ . t s x v Delete` |
| **L4 mode / overlay** | `[insertion]`, `[mark_rows]`, `[resize]`, `[menu]`, `[go_menu]`, `[leader]`, `[scry]`, `[tutorial]`, dialogs | owns its keys while active and shows them in the status line | `Space` mark, arrows resize, letters run rows |

#### Rules (binding; tested in WP-04)

| # | Rule | Fixes |
|---|---|---|
| **K1** | L0 keys keep their meaning in every context. | payloads `Esc`, A-046 |
| **K2** | A bare letter in a list or pane context means the **verb in the verb table** below, or nothing. | A-566, A-594 |
| **K3** | **Legacy safety.** No default chord may arrive, on a terminal without the kitty protocol, as a chord that is bound to an action with a consequence (`Sends`, `Destroys`, `Toggles`, `Types`) in any chain where the original is reachable. `Action::consequence()` declares it; the guard test reads it (replaces the hand list in `keymap/mod.rs:2141`). | T5: A-563, A-564, A-565, A-097 |
| **K4** | An action whose consequence is `Destroys` or `Sends` is never on a bare letter unless it confirms (outbound confirm, §2.6) or offers undo. | A-567, A-371, A-391, A-609 |
| **K5** | A context chained in front of a text-entry level binds no unmodified printable key. | A-573 |
| **K6** | Quick menus share one letter table: a letter names one tool or place in every menu (Go, Space, Mode, lens chip). | T3: A-030 |
| **K7** | Every action with a consequence is in the palette with its live chord; every `Button` action has a keyboard path (a chord or a Space-menu row). | A-569, CONV-22 |
| **K8** | New defaults are provisional (ⓟ) and follow the house style: `Ctrl+Shift+…` primary with an `Alt+…` fallback; a fallback is shown in help and the palette. The user settles chords in one pass (§3.11 of `keybindings.md`). | user decision 2026-11-18 |

#### Verb table (L3 bare keys in lists and panes)

| Verb | Key | Applies to | Today's clashes resolved |
|---|---|---|---|
| open / activate | `Enter` (double-click) | every row | Canary double-click (A-585) |
| back | `Esc` | everywhere | — |
| pivot menu | `.` | every row with a graph node | Mark rows `.` act → `Enter` in the mode |
| **show in Traffic** | `t` | every row that resolves to a request (Findings evidence, Canary hits, Scans, Comparer items, Oracle, Ritual results, Jobs output, Map) | `t` test credential → ⓟ, websockets direction filter → ⓟ, Cast Settings transmute → `u` ⓟ |
| filter | `/` | lists | Oracle `p` filter by payload → `/` with `payload:` ⓟ |
| clear filter | `x` | lists | Scanner `x` clear finished → `Shift+X` ⓟ + undo; Extensions `x` unload → menu + undo; insertion `x` clear marks → `Shift+M` ⓟ |
| sort column / direction | `s` / `S` | tables | Findings `s` set status → menu / `Enter` on Status ⓟ; services `Shift+S` stop batch → ⓟ |
| peek | `v` | lists with a detail | — |
| copy (row value) | `y` | lists | Apprentice `y` approve → ⓟ (`Ctrl+Enter` suggested) |
| new | `n` (lists), `Ctrl+N` (tools with tabs) | — | Apprentice `n` deny → ⓟ; services `n` nmap scan → Run ▸ menu |
| rename | `F2` | items | — |
| remove / delete | `Delete` (confirm or undo) | rows | Jobs/Scanner `Delete` = cancel → `*.cancel` ⓟ; Settings `Delete` = reset → `settings.reset` ⓟ |
| cancel a running item | button `■` + `*.cancel` ⓟ; `Esc` while a cast is in flight | jobs, scans, casts, attacks | A-568 |
| run / rerun | `r` | services (run tool), scans (rerun, now confirms with target), jobs | — |
| mark for compare (Scry) | `m` | results, scans, history | WS `m` kind filter → ⓟ |
| mark row (Mark rows mode) | `Space` (in the mode) | marked lists | — |

#### Navigation letters (K6) — one table for Go, Space and classic

| Letter | Destination / tool | Go menu row | Space menu verb with the same letter |
|---|---|---|---|
| `t` | Traffic | Traffic lens | show selection in Traffic |
| `h` | Held | Held lens | — |
| `m` | Map | Map lens | show host in Map |
| `f` | Findings | Findings lens | make a finding |
| `s` | Signals | Signals lens | — |
| `j` | Jobs | Jobs lens | — |
| `a` | Apprentice | Apprentice lens | ask the Apprentice about the selection |
| `r` | Recast | Recast (keeps its tabs; navigation only, user decision 2026-11-27) | send to Recast |
| `i` | Ritual | Ritual (keeps its tabs) | send to Ritual |
| `u` | Transmuter | Transmuter | transmute selection… |
| `c` | Comparer | Comparer | compare with… |
| `x` | Extensions | Extensions | — |
| `e` | Settings | Settings (in-word: S**e**ttings) | — |
| `l` | Event log | Event log (new) | — |
| `k` / `b` / `w` | Learn: tutorial / practice / example project | Learn rows | — |
| `1`–`9` | bench items | bench rows | — |
| `p` / `z` / `v` / `y` / `g` / `q` | — | — | insertion points / cast a check / pipe to shell / copy as / go to id / **quick jump** |
| `+` / `-` / `o` | — | — | include in scope / exclude / run tool (Map) |

Under the classic shell the Go menu maps the same letters to the classic tabs that hold the
lens (`t` Proxy, `m` Target, `s` Oracle, `j` Tools) — no second letter set (A-561). `Dashboard`
retires into the event log (`l`); `q` quit leaves the Space menu (A-575) and the letter goes to
**Quick jump**. Each letter is drawn **inside** its word where the word has it (the game-like look
of today's menus is kept); the table only makes the letters agree between menus.

#### Proposed matrix (provisional) — the keys that change

The full current matrix is `inventory/keymap-matrix.csv`; this is the **delta** the rules force.
Everything else stays as bound today. All entries go to `keybindings.md` §3.11 for the user.

| Action | Context | Today | Proposed | Rule |
|---|---|---|---|---|
| `transmuter.send_to` | global | `ctrl+shift+t` (→ `ctrl+t` intercept), `alt+shift+d` | primary `alt+shift+d` until the user picks a kitty-safe primary ⓟ | K3 |
| `recast.tab_reopen` | recast | `ctrl+shift+t` | ⓟ (not a chord that collapses to `ctrl+t`) | K3 |
| `proxy.show_websockets` | global | `ctrl+shift+w` (→ `ctrl+w` close tab) | `alt+shift+w` primary; Go `t` then view `sockets` | K3 |
| `canary.show`, `ritual.pause` | global, ritual | `ctrl+shift+m` (→ `enter`) | `alt+shift+m` / `alt+p` primary ⓟ | K3 |
| `apprentice.newline` | apprentice_prompt | `shift+enter` (→ `enter` = send) | `alt+enter` primary; send stays `enter` | K3, A-565 |
| `ritual.start`, `cast_settings.apply` | ritual, cast_settings | `ctrl+enter` (→ `enter`) | `f4` / `alt+enter` primary | K3 |
| `editor.redo` | editor | `ctrl+shift+z` (→ undo) | `ctrl+y` primary | K3 |
| `*.tab_next/prev`, view/history/diff steps | many | `ctrl+.` `ctrl+,` (→ typed `.` `,`) | `alt+.`/`alt+,` and `alt+→/←` primary; kitty chord second | K3 |
| `scanner.clear_finished` | scanner | `x` | `shift+x` ⓟ + undo toast | K2, K4 |
| `extensions.unload` | extensions | `x` | menu row + undo; no letter | K4 |
| `scanner.cancel`, `jobs.cancel` | scanner, jobs | `delete` | ⓟ; `Delete` removes a finished row | K2 |
| `settings.reset` | settings_fields | `delete` | ⓟ | K2 |
| `findings.set_status` | finding_list | `s` | menu / Detail row; `s` = sort | K2 |
| `apprentice.send_approve` / `send_deny` | apprentice, apprentice_run | `y` / `n` | ⓟ (suggest `ctrl+enter` / `ctrl+backspace`); buttons stay | K2, K4 |
| `apprentice.allow_always` (Tier 3) | apprentice_run | `shift+a` | opens the outbound confirm naming the rule; no direct key | K4, A-086 |
| `target.credentials.test` | credentials | `t` | ⓟ | K2 |
| `websockets.filter.direction` / `.kind` | websockets | `t` / `m` | ⓟ | K2 |
| `findings.show_in_traffic`, `canary.hit.show_in_traffic`, `comparer.show_in_traffic`, `oast.show_in_traffic` (new), `ritual.show_in_traffic` (new), `jobs.show_in_traffic` (new) | their lists | none | `t` | K2, P1 |
| `recast.send_and_open`, `ritual.send_and_open` (new) | global | — | ⓟ (suggest `ctrl+shift+r`-family is taken; user's pass) | P1 |
| `recast.cancel` | recast | none | `Esc` while in flight (already shown) + ⓟ | A-568 |
| `editor.find`, `find_next`, `find_prev` (new) | editor | none | ⓟ (suggest `ctrl+f` is forward-in-Held; see next row) | A-169 |
| `proxy.forward` / `proxy.drop` | global | `ctrl+f` / `ctrl+d` | move to `[proxy]`/Held only; `ctrl+f` then free for `editor.find` ⓟ | A-574 |
| `mouse.capture_toggle` (new) | global | — | ⓟ; also Settings › Mouse and Space ▸ App | A-028 |
| `lens.view_next/prev` (one action for every switcher) | lens contexts | per tool | `alt+→/←` ⓟ | A-405 |
| Space menu letters | leader | see A4 | navigation letters table above | K6 |
| `nav.jump` (new, Quick jump) | global, list contexts | — | ⓟ (one bare key in non-text contexts + one chord that works in text entry; Space ▸ Find `q`; Mode menu row) | §3.6 |
| context-menu row letters | menu | none (MENU-06) | in-word letters from the shared table | §2.6 |

#### Migration (muscle memory)

Old chords keep working for one release where they do not violate K3/K4: the keymap loader
keeps the old binding **as a fallback** behind the new primary and the palette shows it as
`(old)`. Removed outright (they cause harm): `x` = unload plugin, `x` = clear finished scans,
`shift+a` = allow always, `ctrl+shift+t` primary for Send to Transmuter. Users with an existing
`keymap.toml` are untouched (their file wins). The first start after the upgrade shows one tip
listing the five changes that affect muscle memory (`tip.keymap_changed`).

### 3.2 Focus model

- **Reading order = Tab order:** rail → context line (only when it holds a field) → list →
  detail panes (request → response → Cast Settings) → back to the rail. `Shift+Tab` reverses.
- **Esc ladder** (each press does the first that applies): leave a text field (restoring its
  value) → close an overlay/menu → leave a mode → close an opened item back to its list → clear a
  filter → nothing (Esc never quits, never switches lens).
- Each lens remembers its focused pane, scroll and selection **by identity** (row id, node id),
  so a pivot back lands where you were (P1).
- Overlays trap focus and restore the previous focus on close; a pane under an overlay draws
  unfocused (unchanged).
- Pointer never moves focus on hover or wheel; a click focuses and acts on the same press.

### 3.3 Mouse model and parity rules

| # | Rule | Fixes |
|---|---|---|
| **M1** | Every `Button` action has a keyboard path; every keyboard action used more than rarely has a control or a menu row (the palette alone counts only for rare actions). | K7, A-569, A-589 |
| **M2** | Press acts for ordinary controls; **release** acts for any control whose action `consequence()` is `Sends` or `Destroys` (drag off cancels). | A-584, A-029 |
| **M3** | Double-click = `Enter` on every row; triple = double; multi-click tolerance 1 cell (configurable `[mouse] click_slop`). | A-585 |
| **M4** | Right-click opens the menu **of the thing under the pointer**; on chrome without its own menu it does nothing. | A-581 |
| **M5** | Wheel scrolls what is under the pointer without focusing it; Shift+wheel and horizontal wheel scroll sideways; over a view switcher it cycles views; it never switches tools. | A-582, A-583, A-021 |
| **M6** | Drag on a gutter resizes (grab margin ±1 cell, every split including Held, sockets, Transmuter, Settings, Apprentice lens); drag in an editor, render view or detail text selects; drag never starts on a control. | A-588, A-650 |
| **M7** | Hover lights only things that act; hovering a disabled control shows its reason in the status line. | A-579 |
| **M8** | Mouse capture can be released: `[mouse] capture = true` and `mouse.capture_toggle`; while off the status line shows `mouse off · <key> on`; help's Mouse group names the terminal's selection bypass (Shift, Option on macOS). | A-028, A-580 |
| **M9** | Hit targets are ≥ 2 cells: tree arrows include the label's first cell, gutters the grab margin, steppers the whole field. | A-586 |
| **M10** | Modifier clicks are read: Shift+click marks (insertion point, Mark rows), Ctrl+click on a request pane toggles insertion points (latched reveal stays a follow-up). | A-589, A-091 |

### 3.4 Help system (four tiers)

1. **Status line hints** — the focused pane's ≤ 5 verbs, then `Space more`; mode and overlay keys
   when one is active (§2.6 Status line).
2. **Space menu** — the verbs for the selection and the app (`Act on #11`, Find, App); one letter
   per row, letter table §3.1.
3. **Keys overlay** (`?` / `F1`, renamed "Keys" everywhere, A-047) — opens on **This screen**
   built from the live chain (mode or overlay first, A-046): the pane's top verbs (≤ 12, from the
   per-tool list in inventory A4 §10), then *This lens*, *Everywhere*, *Mouse*, *Terminal notes*
   (including the compact key notation and the selection bypass), the rest collapsed. Type to
   filter; `↓ N more · PgDn` footer (A-044, A-045, A-048).
4. **Palette** (`Ctrl+Shift+P` / `Ctrl+P`) — every action, fuzzy, Recent and Here first (§2.6).

Plus **Quick jump** (§3.6) for reaching any visible thing by keyboard, first-visit **tours** and the **tutorial** (unchanged model; Look-step strip replaced by the
box form at 80×24, A-068), and one-line **hints under Go menu rows** for what each place is (P7).

### 3.5 Pivot flows

Mechanisms (P1):

- **P-a Numbered pivots.** `.` opens the menu with pivots `1`–`9` first; `.` + digit = 2 keys.
- **P-b Send and open.** `recast.send_and_open` / `ritual.send_and_open` (ⓟ) and the pivot menu
  rows `Open in Recast` / `Open in Ritual` preload **and** switch. Plain `Ctrl+R` keeps you in
  place (batch sending) and its toast says `Sent to Recast #3 · <recast.switch_to> opens`.
- **P-c `t` = show in Traffic** in every list whose row resolves to a request.
- **P-d `graph_node` everywhere:** Oracle interaction (via the payload's `origin_ref` → the
  planting request, new edge `PlantedBy`), Ritual result row (Request), Jobs output line (Endpoint),
  Credentials row (Cred), plugin rows (`entity`, §5).
- **P-e New pivots for known edges:** finding → its host/service in Map; host → its credentials;
  same session (Traffic filter `session:` — the dead toast goes, A-593); "params of this request";
  resent-as (children).
- **P-f Landing in the mode:** "insertion points on #N" opens Recast **in insertion mode** on the
  named point (A-090).

New counts (from a selected row; k = keys, c = clicks; old from inventory §5):

| # | Path | Old k / c | New k / c | How |
|---|---|---|---|---|
| 1 | Traffic row → Recast (and view it) | 2 / 3 | **1 / 2** | P-b |
| 2 | Traffic row → Ritual (and view it) | 2 / 3 | **1 / 2** | P-b |
| 3 | Traffic row → Comparer | 2 / 2 | 2 / 2 | Space `c` (letter aligned) |
| 4 | selection → Transmuter | 1 / 2 (unsafe chord) | 1 / 2 (safe chord) | K3 |
| 5 | row → same-host requests | ≈ 6 / 2 | **2 / 2** | P-a |
| 6 | resend → original | ≈ 4 / 2 | **2 / 2** | P-a |
| 7 | row → same session | dead | **2 / 2** | P-e |
| 8 | request → its finding | ≈ 5 / 2 | **2 / 2** | P-a |
| 9 | request → host's other ports | ≈ 5 / 2 | **2 / 2** | P-a |
| 10 | cookie → JWT → Transmuter | ≈ 7 / 4 | **4 / 3** | P-a twice |
| 11 | param selection → requests with it | ≈ 5+ / 3 | **3+ / 3** (typed filter) | P-a, A-597 |
| 12 | cookie selection → requests with it | ≈ 5+ / 3 | **3+ / 3** | P-a |
| 13 | finding → Recast | 1 / 2 (+1 to view) | **1 / 2** | P-b |
| 14 | finding → its request in Traffic | 3 / 2 | **1 / 1** | P-c |
| 15 | finding → host on Map | miss | **2 / 2** | P-e |
| 16 | finding → Ritual | 1 / 2 | 1 / 2 | — |
| 17 | scan issue → Recast / Ritual | 1 / 2 | 1 / 2 | P-b to view |
| 18 | scan task/issue → Traffic | 1 / 2 | 1 / 1 | P-c, clickable `#N` |
| 19 | scan issue → finding, view it | 3 / 2 | **2 / 2** | toast `Created F-6 · Enter opens` (A-596) |
| 20 | canary hit → Recast / Ritual | 1 / 2 | 1 / 2 | — |
| 21 | canary hit → Traffic | ≈ 3 / 2 | **1 / 1** | P-c |
| 22 | OAST interaction → Recast | 1 / 2 | 1 / 2 | — |
| 23 | OAST interaction → planting request | miss | **1 / 1** (`t`) | P-d |
| 24 | OAST interaction → pivot menu | miss | **1 / 1** | P-d |
| 25 | Map host → services | 1 / 1 | 1 / 1 | — |
| 26 | Map service → run a tool | ≈ 4 / 2 | 3 / 2 | Run ▸ numbered rows |
| 27 | Map host → "run a tool" pivot | 4 / 2 | **2 / 2** | P-a |
| 28 | Map path → Traffic | 1 / 1 | 1 / 1 | — |
| 29 | Map path → Recast | 1 / 1 | 1 / 1 | — |
| 30 | unseen path → Recast | 1 / 1 | 1 / 1 | — |
| 31 | Map path → insertion points | 1 / 1 (does not land) | 1 / 1 (lands in mode) | P-f |
| 32 | insertion point → quick scan | ≈ 5 / 2 | ≈ 5 / 2 + outbound confirm above threshold | P3 adds safety, not keys |
| 33 | selection → Quick Cast | 3+ / 2 | 3+ / 2 | — |
| 34 | insertion-point node → request | 2 / 2 | 2 / 2 | — |
| 35 | cred → hosts | Graph view only | **2 / 2** | P-d |
| 36 | host → credentials | miss | **2 / 2** | P-e |
| 37 | Comparer item → Traffic / Recast | 2 / 1 | **1 / 1** | P-c |
| 38 | Ritual result → Recast | 1 / 2 | 1 / 2 (+ pivot menu exists) | P-d |
| 39 | Jobs output URL → Recast | miss | **2 / 2** | P-d |
| 40 | Graph node → neighbour (classic) | 1 / 1 | 1 / 1 | frozen |

Result: **40 of 40 reachable** (was 34), 0 dead (was 1), median 2 keys (was 3), no pivot over
4 keys; every Send-to path can land on its result in 1 key.

### 3.6 Quick jump (new mode, user decision 2026-11-28)

**What it is.** A visible "jump to anything on screen" mode, in the spirit of the Go menu's
letters: one key puts a short **label** (1–2 letters) on every thing you can act on; typing a
label moves the cursor there. Nothing is invisible — the labels are on screen while you type
(consistent with the "visible menus only" rule; it is the screen-wide sibling of the Go menu).

**Mockup, 120×40** (Traffic, after pressing the jump key; labels are drawn in `accent_fg` on
`accent`, reverse + bold in 16 colours and `none`):
```
 Traffic ▾  [a]proxy  [s]sockets  [d]all   [f]/ filter…   host 127.0.0.1:9000   [g]2xx [h]3xx [j]4xx [k]5xx       20 flows
 ▸ #  Method Path                         Status  Size   F │#11 · 13:41:17 UTC · coupon applied twice?
 [l]1  GET    /                              200   481 B   │━ ▸ Request · 245 B · read-only ━━━━━━━━━━━━━ [qa]brief [qs]raw [qd]hex ━
 [;]2  GET    /static/app.js                 200  3.7 KiB  │  [qf]POST [qg]/api/v1/cart HTTP/1.1
 [wa]4 POST   /login                         302   217 B   │  [qh]Host: 127.0.0.1:9000
 [ws]8 GET    /api/v1/users/1                403   219 B   │  [qj]Cookie: [qk]sid=[ql]c0ffee1234
 [wd]11 POST  /api/v1/cart                   201   193 B F1│  [ea]{"[es]sku":"A-1001","[ed]qty":3,"[ef]coupon":"[eg]WELCOME10"}
 [wf]12 GET   /api/v1/export?fmt=csv&…=2026  500   264 B   │─ Response · 156 B · 56 ms ──────────────── [eh]raw [ej]hex [ek]render ─
   ⋮                                                       │  [el]HTTP/1.1 201 Created
 Quick jump · type a label · w…                                        Backspace edits · Shift+last letter opens the menu · Esc
```
(`[xy]` stands for the label chip drawn over the first cells of its target; nothing underneath
moves. After typing `w` the `w…` labels stay lit and the rest dim.)

**Rules.**
- **Targets** = everything the last frame recorded in the hit map (rows, panes, chips, view
  switches, buttons, tabs, rail rows, status hints, dialog buttons) plus **editor anchors** from the
  span parser: request-line parts, header names and values, cookie and param names and values,
  JSON keys and values. Off-screen things get no label.
- **Labels**: home-row alphabet first (`[jump] alphabet = "asdfghjkl;qwertyuiopzxcvbnm"`); the
  focused pane's targets get the shortest labels, then reading order; one letter while ≤ 26
  targets, else two. Labels are drawn over the start of the target, never shift text, never cover
  the selected row's status/size digits.
- **Typing** narrows: matching labels stay lit, others dim; when a label completes the cursor jumps:
  a row is selected and its pane focused · a pane is focused · an editor anchor puts the caret
  there and **selects the token** · a field gets focus for typing · a button, chip or tab gets focus
  (hover look) but is **not activated** — `Enter` activates (P3: jumping never sends anything).
- **Then act:** the context-menu key or `Space` opens the menu for what you jumped to, and those
  menus have quick letters too. `Shift` on the last label letter jumps **and** opens the context
  menu in one go. Typical: *jump key · `wd` · `Alt+M` · `r`* = send row #11 to Recast; *jump key ·
  `ef` · `Space` · `u`* = transmute the `coupon` value.
- `Esc` leaves (cursor where it was); `Backspace` removes a typed letter; a letter that matches
  no label shows `no label w…z` in the status line and keeps the mode; a mouse click leaves the
  mode and clicks; dialog buttons and fields are jump targets too; menu rows are not (their own
  letters already are the jump; Q-21).
- **Entry:** `nav.jump` (ⓟ: one bare key in non-text contexts and one chord that also works in
  text entry — the user's keymap pass), Space ▸ Find `q`, Mode menu row `Quick jump`, a clickable
  status hint. Keymap context `[jump]`; alphabet and `editor_anchors = true` are config keys.
- **Render:** labels are computed from the previous frame's hit map and the editor's spans into
  the mode's state; the overlay is drawn last, pure, no extra I/O (arch rules 3, 4).
- **Tutorial:** a practice task ("send the cart request to Recast without the mouse") and a live
  tip the first time a user opens the context menu with the mouse.

Pivot counts with Quick jump: any visible row, token or control is reachable in 2–3 keys and its
menu verb in 2 more (jump · label · menu · letter), mouse-free, without moving the list cursor
first.

## 4. Per-view redesign

Format per view: **Before** (capture stems in `captures/`; `__80x24|120x40|200x60` exist for each)
· **After** mockups at 120×40 and 80×24 (rows elided with `⋮`) · **Changes** with audit IDs ·
**States** (copy for each state) · **Keys / mouse**. Views marked *polish* change only what is
listed; everything else stays as captured.

**Coverage index** — every inventory view ID, where it is specified, which mockups it has
(`120`/`80` = own mockups at 120×40 / 80×24; `comp` = the component mockup in §2.6 is the
after-state at both sizes, sized by its width rule; `prose` = a text-only change to the
captured layout), and its verdict.

| ID | § | Mockups | Verdict | | ID | § | Mockups | Verdict |
|---|---|---|---|---|---|---|---|---|
| S-CTX | 2.6, 4.1 | 120, 80 | redesign | | V-TRAFFIC | 4.1 | 120, 80 | polish |
| S-EXL | 4.1 | 120, 80 | polish | | V-EXCH | 4.1 | 120, 80 (opened) | polish |
| S-RAIL | 4.1 | prose (200×60) | polish | | V-WS | 4.2 | 120, 80 | redesign |
| S-TABBAR | 4.29 | prose (frozen) | polish | | V-LOG | 4.3 | = 4.1 + Tool column | polish |
| S-PANE | 2.3, 2.6 | comp | polish | | V-HELD | 4.4 | 120, 80 | redesign |
| S-STATUS | 2.6 | comp (every mockup's last row) | redesign | | V-RECAST | 4.15 | 120, 80 | polish + bar |
| S-TOAST | 2.6, 4.10 | comp | redesign | | V-GROUP | 4.16 | comp (dialog) | polish |
| S-SMALL | 4.13 | prose | polish | | V-CASTSET | 4.17 | 120 (two views); 80 = deck | redesign |
| S-HOVER | 3.3 M7, 2.2 | prose | polish | | V-RITUAL | 4.18 | 120, 80 | redesign |
| O-GO | 4.5 | 120; 80 = same box | polish (look kept) | | V-TRANSMUTER | 4.19 | 120; 80 prose | polish |
| O-MODE | 4.6 | prose | polish | | V-COMPARER | 4.20 | 120; 80 prose | redesign |
| O-SPACE | 4.6 | 120; 80 prose | redesign | | V-EDITOR | 2.6, 4.29 | comp | polish |
| O-PROMPT | 4.7 | prose | polish | | V-RENDER | 4.29 | prose | polish |
| O-PALETTE | 2.6, 4.7 | 120 (80 = same box 76 wide) | polish | | V-EVIDENCE | 4.29 | = V-EXCH | redesign (retire) |
| O-HELP | 3.4, 4.7 | 120; 80 prose | redesign | | V-DASH | 4.10, 4.29 | = O-LOG | redesign (retire) |
| O-MENU | 2.6, 4.8 | comp | polish + pivots + quick letters | | V-MAP-TREE | 4.22 | 120, 80 | polish |
| O-QCAST | 4.21 | comp (one box, both sizes) | polish | | V-MAP-CARD | 4.22 | 120; 80 = full-body card | redesign |
| O-CASTFORM | 4.13 | prose | polish | | V-MAP-URLS | 4.23 | prose (table component) | polish |
| O-DIALOG | 2.6, 4.9 | comp | polish | | V-MAP-SCOPE | 4.23 | 80-wide mockup (same at 120) | polish |
| O-LOG (new) | 4.10 | 120; 80 prose | new | | V-MAP-CREDS | 4.23 | prose | polish |
| O-PROJECTS | 4.11 | prose | polish | | V-RUN | 4.24 | comp (dialog, both sizes) | redesign |
| O-STARTUP | 4.11 | prose (unchanged) | polish | | V-CL-SITEMAP | 4.29 | frozen | polish |
| O-WALK | 4.11 | prose | polish | | V-CL-SERVICES | 4.29 | frozen | polish |
| O-TERM | 4.11 | prose | polish | | V-CL-GRAPH | 4.29 | frozen | polish |
| O-TUT-Q / O-TUT-MAP / O-TUT-LAST / O-PRACTICE | 4.11 | prose | polish | | V-FINDINGS | 4.25 | 120; 80 prose | redesign |
| O-TUT-STEP | 4.11 | 80 (box form; 120 = same box) | redesign | | V-ORACLE | 4.26 | 120; 80 prose | redesign |
| O-TIP / O-TOUR | 4.11 | prose | polish | | V-CANARY | 4.26 | prose | polish |
| O-APPR | 4.12 | 120; 80 prose (sheet) | redesign | | V-JOBS | 4.27 | prose | polish |
| O-APPR-T3 | 4.12 | prose | polish (safety) | | V-SCANS | 4.27 | 120; 80 prose | redesign |
| O-SCRY | 4.13 | prose (diff component) | polish | | V-EXT | 4.28 | prose | polish |
| O-EXTED | 4.13 | none (draws nothing) | polish | | V-PLUGIN | 5.4 | 120, 80 | redesign (contract) |
| M-INS | 4.14 | 120; 80 prose | redesign | | V-SETTINGS | 4.28 | prose | polish |
| M-MARK / M-RESIZE / M-ICPT | 4.14 | prose | polish |
| M-JUMP (new) | 3.6 | 120 | new | | V-APPR-LENS | 4.28 | prose | polish |

**Scope note.** Views marked `prose` or with one own size keep their captured layout and change
only as listed; their exact after-frames at both sizes are produced by the owning work package as
its **first task** (it renders the change through the capture harness and commits the frames as
the snapshot the reviewer compares against). This keeps the spec reviewable; the rule is that no
WP ships a view without after-captures at 80×24, 120×40 and 200×60.

States: each view's state list is in its section; the shared state forms (empty, loading, error,
unavailable, proxy stopped, no project) are the component in §2.6 and apply to every view.

### 4.1 Shell and Traffic (S-CTX, S-EXL, S-RAIL, S-STATUS, S-PANE, S-TOAST, V-TRAFFIC, V-EXCH) — redesign (shell), polish (Traffic)

**Before:** `traffic__populated`, `traffic__peek-open`, `traffic__exchange-open`, `traffic__empty`,
`traffic__filter-applied`, `traffic__filter-nomatch`, `traffic__many-rows`, `traffic__proxy-stopped`,
`traffic__failed-row`, `traffic__long-url`, `traffic__non-utf8`, `toast__error`, `toast__success`.

**After, 120×40** (tier `two`: list │ detail; the context line spans both columns):

```
 Traffic ▾  proxy  sockets  all   / filter…   host 127.0.0.1:9000   2xx 3xx 4xx 5xx  static  scope         20 flows
 ▸ #  Method Path                         Status  Size   F │#11 · 13:41:17 UTC · coupon applied twice?
   1  GET    /                               200   481 B   │━ ▸ Request · 245 B · read-only ━━━━━━━━━━━━━━━ brief raw hex ━
   2  GET    /static/app.js                  200  3.7 KiB  │  POST /api/v1/cart HTTP/1.1
   4  POST   /login                          302   217 B   │  Host: 127.0.0.1:9000
   ⋮                                                       │  Cookie: sid=c0ffee1234
   8  GET    /api/v1/users/1                 403   219 B   │  Content-Type: application/json
▸● 11 POST   /api/v1/cart                    201   193 B F1│  {"sku":"A-1001","qty":3,"coupon":"WELCOME10"}
 ● 12 GET    /api/v1/export?fmt=csv&…=2026   500   264 B   │─ Response · 156 B · 56 ms ───────────────────── raw hex render ─
   13 GET    /admin                          401   216 B   │  HTTP/1.1 201 Created
   ⋮                                                       │  Content-Type: application/json
   20 GET    /search?q=shoes&sort=name&p…=2  200  2.8 KiB  │  {"ok": true, "items": 3}
                                                           │
 Traffic › list · 11/20 flows │ 127.0.0.1:8080 · Intercept off      Enter open · . pivot · Ctrl+R recast · / filter · Space more
```
Roles: method `POST` bold `role.keyword` (state-changing), `GET` `text`; status via
`http.status()`; `F1` link chip `text_muted` (clickable → pivot menu); focused list = band + `▸`
on the selected row and accent `Traffic` chip.

**After, 80×24** (tier `compact`: one column; Enter opens the exchange; `v` peeks):

```
 Traffic ▾ proxy sockets all  / filter…  host 127.0.0.1:9000  4xx 5xx …  20 flows
 ▸ #  Method Path                                     Status   Size  Type  Time
   1  GET    /                                           200  481 B  html 16 ms
   ⋮
▸● 11 POST   /api/v1/cart                                201  193 B  json 56 ms F1
 ● 12 GET    /api/v1/export?fmt=csv&from=2026-01-01      500  264 B  text 69 ms
   ⋮
   20 GET    /search?q=shoes&sort=name&page=2            200  2.8 KiB html 83 ms

 11/20 flows │ :8080 · Intercept off        Enter open · . pivot · ^R recast · Space
```
At 80 the status line uses the compact notation (explained in Keys); `2xx 3xx static scope`
give way behind `…` (click = chip menu) — an **active** chip never gives way.

**Opened exchange, 80×24** (one message at a time, A-168):

```
 Traffic › #11 · 13:41:17 UTC · coupon applied twice?          Request │ response
━ ▸ Request · 245 B · read-only ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━ brief raw hex ━
  POST /api/v1/cart HTTP/1.1
  Host: 127.0.0.1:9000
  User-Agent: Mozilla/5.0 (X11; Linux x86_64) Firefox/131.0
  Cookie: sid=c0ffee1234
  Content-Type: application/json
  {"sku":"A-1001","qty":3,"coupon":"WELCOME10"}
⋮
─ Response · 201 Created · 156 B · 56 ms ───────────────────── Tab shows it ──
 Ln 1, Col 1 · read-only            Tab response · . pivot · ^R recast · Esc back
```

**Changes:** named crumb `host …` (A-001/A-150/A-525); switcher never collapses above `narrow`
(A-002); chips give way behind `…`, active ones stay, line spans both columns (A-003/A-197/A-601);
size column with units, size bar optional (off below `two`) (A-160, A-162); links column `F1 C S`
(A-201); highlight/comment/marker cells separate (A-195); minimap thumb over status marks and only
when > 2 screens (A-151, A-506); failed rows show `ERR refused` (A-154); in-flight rows `… 3 s`
(A-199); middle-cut paths (A-163); selection lands on a surviving row (A-153); status line verbs
first, ≤ 5 (A-156, A-007); one key notation (A-008); exchange one pane at a time below 100 (A-168);
adaptive hex (A-165); `read-only` and caveats keep their place (A-166, A-167); Show in Traffic lands
in the row's own view (A-203); identity columns fold, metric columns never (A-200); filter grammar
shared with Logger (`status:404` works everywhere; A-198).

**States:**

| State | Copy / form |
|---|---|
| empty | `No traffic yet` · `Point your browser at {proxy.listener} · the CA is at {proxy.cert_url}` · `{proxy.intercept_toggle} holds requests before they go` |
| empty, proxy stopped | `The proxy is not running` · `{proxy.listener} is in use · {proxy.restart} tries again` (A-152) |
| loading | `Loading history…` |
| unavailable | `✗ History is unavailable` · reason · `the event log has the details` |
| filtered to zero | `No matching flows · 20 hidden by the filter · x clears` |
| filter error | context line `! unknown term status:4o4` (warn), list unchanged |
| 50k rows | windowed; `50 000 flows`; minimap thumb visible; `go to id…` |
| exchange: no selection | `No request selected · ↑↓ selects one` (lens names, A-158) |
| exchange: failed | `✗ Request failed` · `Connection refused by 127.0.0.1:9000` · `Only the request was recorded · ^R Recast` (A-155) |
| exchange: cut | rule `· first 256 KiB of 3.1 MiB`; last row `… 2.9 MiB more not shown` (A-204) |

**Keys / mouse:** verb table (§3.1); `.` pivot (numbered), `t` n/a (already Traffic), `Tab` cycles
list → request → response. Mouse: row click selects, double = open, header click sorts, chip
click toggles, `…` opens the chip menu, link chip → pivot menu, `│` drag resizes list │ detail
(A-650), wheel over the list scrolls without focus.

**Rail and wide (200×60, tier `three`/`wide`):** unchanged anatomy; the list widens to
max(62, 36 %) at `wide` and restores Type/Time (A-196, A-602); the preview shows request │ response
side by side at `wide` (A-505); the rail shows `● 127.0.0.1:8080` on one row and fills spare
rows with **Recent** pivot targets (A-019); full-height separators stop at the last content row
(A-020); `◆ no project · in memory` in warn when no project (A-016).

### 4.2 Traffic › sockets (V-WS) — redesign

**Before:** `traffic__sockets`, `traffic__sockets-empty`.

**After, 120×40** (same grammar as proxy: list │ message from `two`):

```
 Traffic ▾  proxy  sockets  all   / filter…   conn #3 wss://chat.example.com/socket   → ← text binary  edited    12 messages
 ▸ #   Dir  Type    Size   Time       Flags      │#7 · → to server · 13:42:03 UTC
   1   →    text    21 B   13:42:01              │━ ▸ Message · 21 B · text ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━ text hex ━
   2   ←    text    58 B   13:42:01   deflate    │  {"op":"join","room":"lobby"}
 ▸ 7   →    text    21 B   13:42:03   edited     │
   9   ←    close    2 B   13:42:09   1000 ok    │
   ⋮                                             │
 Traffic › sockets · 7/12 messages                       Enter open · . pivot · t handshake · / filter · Space more
```

**After, 80×24:**
```
 Traffic ▾ sockets  conn #3 wss://chat.example.com/socket  → ← text  12 messages
 ▸ #  Dir Type   Size  Time      Flags
   1  →   text   21 B  13:42:01
 ▸ 7  →   text   21 B  13:42:03  edited
   ⋮
 7/12 messages                           Enter open · v peek · t handshake · Space
```

**Changes:** list │ message from `two` (A-177); constant connection URL folds to a named crumb
(A-179); flags are words (`deflate`, `edited`, `dropped`) not letters, `!` reserved for caveats
(A-178); `t` = the handshake request in Traffic (P-c); intercept toggles for WebSockets get
actions and Held menu rows (HELD-08).
**States:** empty `No WebSocket messages yet · open a page that uses WebSockets through
{proxy.listener}`; loading; no match; deleted `This message was deleted`; close frame
`close · 1000 normal`; binary → hex.

### 4.3 Traffic › all (V-LOG) — polish

**Before:** `traffic__all-logger`. **After:** identical grammar to 4.1 with a `Tool` column
that folds when one source is filtered; **Path outranks Host and Tool** (A-171); response
switch `raw hex render` on every exchange (A-172); source chips include `apprentice` and never
drop while active (A-173); one time format and lower-case tool names (A-174); cleared state
names the key: `Log cleared · {logger.show_cleared} shows cleared and paused requests` (A-176).
Mockup = 4.1 with chips `proxy recast ritual ffuf scanner apprentice` and column `Tool` after `#`.

### 4.4 Held (V-HELD) — redesign

**Before:** `held__empty`, `held__parked-response`.

**After, 120×40** (tier `two`: pending list │ message, the Traffic grammar):

```
 Held ▾   Intercept ● on · requests + responses     proxy 127.0.0.1:8080        2 held · oldest 12 s          [ Turn off ]
 ▸ #  Kind      Method Path                  Age │━ ▸ Request · 245 B · edited ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━
 ▸ 1  request   POST   /api/v1/cart          12 s│  POST /api/v1/cart HTTP/1.1
   2  response  201    /api/v1/cart           3 s│  Host: 127.0.0.1:9000
                                                 │  {"sku":"A-1001","qty":3,"coupon":"WELCOME10"}
                                                 │ ! Content-Length 45 ≠ body 47 · Ctrl+Shift+K fixes
                                                 │
                                                 │  [ Forward ]  [ Drop ]  [ Forward all 2 ]
 Held › #1 request · 12 s waiting                          Ctrl+F forward · Ctrl+D drop · Tab message · Space more
```

**After, 80×24** (one column: queue; Enter opens the message):
```
 Held ▾  Intercept ● on  :8080  2 held · oldest 12 s                [ Turn off ]
 ▸ #  Kind      Method Path                                               Age
 ▸ 1  request   POST   /api/v1/cart                                       12 s
   2  response  201    /api/v1/cart                                        3 s
 ⋮
 Held · 2 held              Enter open · Ctrl+F forward · Ctrl+D drop · Space
```

**Changes:** one state signal per fact (intercept state once, queue once; A-181); listener shown
once and correct (A-150); queue │ message from `two` (A-185); age column turns `warn` near the
client time-out (A-184); action buttons only while something is held, drawn on the message
(A-182); footer always `forward · drop` (A-183); `Turn off` with N held asks: `Turn intercept
off? · 2 held requests will be forwarded unchanged` (Cancel default, A-186) — or forwards and
toasts if the user ticked "don't ask"; Held's request editor is an insertion host (A-187).
**States:** off `Intercept is off · {proxy.intercept_toggle} turns it on · requests then wait
here`; on, idle `Waiting for requests to {proxy.listener}`; proxy stopped `The proxy is not
running · {proxy.restart}` (A-180); framing warning on the rule; too large `Too large to edit ·
it is sent unmodified`.
**Keys / mouse:** `ctrl+f` / `ctrl+d` scoped to Held (A-574); buttons on release; queue rows
click = select, double = open message.

### 4.5 Navigation menu ` Go to ` (O-GO) — polish (look kept)

**Before:** `overlay__go-menu`, `overlay__lens-menu`, `overlay__space-menu` (its Go column).
**Decision (user, 2026-11-28):** the Go menu keeps its current, game-like look — names with one
highlighted letter inside them, no extra columns. The earlier proposal (a letter column and a hint
per row) is withdrawn.

**After, 120×40** (same box as today; underlined letter = quick key):
```
                                ┏━ Go to ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┓
                                ┃  Lenses                     Tools and pages         ┃
                                ┃▸ T̲raffic             20     R̲ecast                  ┃
                                ┃  H̲eld                 0     Ri̲tual                  ┃
                                ┃  M̲ap                  1     Transmu̲ter              ┃
                                ┃  F̲indings             2     C̲omparer                ┃
                                ┃  S̲ignals              4     Se̲ttings                ┃
                                ┃  J̲obs                 1     Ex̲tensions              ┃
                                ┃  A̲pprentice         off    Event l̲og               ┃
                                ┃                             Bench                   ┃
                                ┃  Learn                      1 Recast #3  •          ┃
                                ┃  k Start the tutorial       2 Ritual #1  ⏸          ┃
                                ┃  b Practice tasks                                   ┃
                                ┃  w Open example project                             ┃
                                ┗━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┛
 Go to · Traffic · every request through the proxy          letter goes · ↑↓ move · Enter go · Esc close
```
**After, 80×24:** the same box (it already fits 56 cells), description in the status line.

**Changes (small):** the lens chip `▾` opens this menu (the separate lens menu and the Space Go
column go, A-031, A-035); letters agree with every other menu (K6, A-030) — today's Go letters
are kept as the reference and the Space menu follows them; the highlighted row's one-phrase
description shows in the status line (P7, A-033); counts `–` = not loaded, `0` = none (A-017);
an Event log row (`l`) joins Tools and pages; plugin tabs keep their `Plugins` block.
**Keys / mouse:** `shell.go_menu` (`Ctrl+G`, `Ctrl+Shift+G`); letters; click a row on release;
wheel scrolls; Esc closes.

### 4.6 Space menu (O-SPACE) — redesign; Mode menu (O-MODE) — polish

**After, 120×40** (bottom sheet replaced by the same centred component, A-034):
```
                    ┏━ Act on #11 POST /api/v1/cart ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┓
                    ┃  Send and compare               Find                App              ┃
                    ┃  send to R̲ecast                /  filter           event l̲og  !2      ┃
                    ┃  send to Ri̲tual                ;  search bodies    se̲ttings         ┃
                    ┃  comp̲are with…                .  pivots           ex̲tensions       ┃
                    ┃  transmu̲te…                   g̲o to id…          ?  keys          ┃
                    ┃  Scan                           Q̲uick jump                        ┃
                    ┃  insertion p̲oints                Other                                ┃
                    ┃  cast a check… (z)  → 127.0.0.1:9000 ● in scope                      ┃
                    ┃  make a f̲inding                   copy̲ as…                          ┃
                    ┃  ask the A̲pprentice   needs the Apprentice on               ┃
                    ┗━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┛
 Act on #11 · Send to Recast · opens a preloaded tab               letter runs · ↑↓ move · Enter run · Esc close
```
In-word letters as in the Go menu (a letter not in the word, like `z`, is drawn before or after it). At 80×24 the same box is 64 wide with two columns (Send and compare + Scan │ Find + App + Other).
Disabled rows show their reason muted (A-529); the Scan rows show the target chip (P3).
**Mode menu:** unchanged rows; every row shows its chord (Resize `Shift+F11`) (A-036); Resize
with one pane is drawn disabled `one pane here · open the exchange` (A-037).

### 4.7 Command palette (O-PALETTE), Keys overlay (O-HELP), prompt (O-PROMPT) — polish / redesign / polish

**Palette, 120×40:**
```
                         ┏━ Command palette ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┓
                         ┃ › send to rec▏                                                           ┃
                         ┃ Recent                                                                    ┃
                         ┃ ▸ Traffic: Send to Recast                                     Ctrl+R     ┃
                         ┃   Traffic: Send to Recast and open                            ⓟ          ┃
                         ┃ Here                                                                      ┃
                         ┃   Traffic: Send response to Comparer                                      ┃
                         ┃ 3 of 324 actions                                                          ┃
                         ┗━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┛
 Command palette                                                              Enter run · ↑↓ move · Esc close
```
(80×24: 76 wide, same rows.) Categories are lens names (A-040); score floor (A-041); count line (A-039).

**Keys overlay (renamed from "Keyboard shortcuts"), 120×40:**
```
              ┏━ Keys · Traffic list ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┓
              ┃ › type to filter keys and actions                                                         ┃
              ┃ This screen                                                                               ┃
              ┃   Enter        open the exchange          .            pivots for this request            ┃
              ┃   Ctrl+R       send to Recast             Alt+I        send to Ritual                     ┃
              ┃   /            filter                     x            clear the filter                   ┃
              ┃   v            peek                       s / S        sort column / direction            ┃
              ┃ This lens · Everywhere · Mouse · Terminal notes                         (Tab opens a group)  ┃
              ┃ Notation: ^ = Ctrl, M- = Alt, ⇧ = Shift (status line only, when it is short of room)       ┃
              ┃                                                                          ↓ 640 more · PgDn ┃
              ┗━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┛
```
Built from the live chain: in a mode, over a menu or the Apprentice window, *This screen* lists
**its** keys (A-046); no internal context chain (A-044); two-column key grid with a fixed key
column (A-072); 80×24 = one column, same groups.

**Prompt line:** placeholder names the valid range (`# 1–20`), errors carry `✗` (A-038).

### 4.8 Context menu and pivot section (O-MENU) — polish (+ pivot section redesign)

**After:** as the component mockup in §2.6 (title = subject, numbered pivots, cached, chords on
every row, `›` submenus). At 80×24 the menu is ≤ 56 wide and anchors **below** the context line
so a target chip it acts on stays visible (A-263). Row menu of a Map node, a finding, a scan
issue, an OAST interaction, a plugin row: same section order — pivots · send · copy · item verbs
· destructive last.

### 4.9 Dialogs (O-DIALOG) and the outbound confirm — polish / new

Component mockups in §2.6. Per-dialog changes: quit with in-memory history → loss line + Cancel
default (A-059, A-611); keys in the status line (A-058); delete dialogs name the item; Ritual
`Replace N results?` says `They stay in Traffic › all` (A-287); group dialog shows its keys and
the status line describes the dialog (A-270); Run confirms use the outbound header and live keys
(A-364, A-365).

### 4.10 Event log (O-LOG, new; replaces V-DASH)

**120×40** (opens as a lens-width overlay pane over the body, keeps the status line):
```
 Event log ▾  all  warnings  errors     / filter…                                                     2 unread · 37 events
 ▸ 13:52:10  ✗  Project      Project not saved · disk full (os error 28)                    Enter retries · c copies
   13:51:44  !  Proxy        Client refused our certificate · 3 times · 127.0.0.1:51234     Enter shows the CA steps
   13:50:02  ✓  Jobs         nmap · 192.0.2.10 finished · 4 services imported               Enter opens job #2
   13:49:31  ·  Recast       Cast #3 → shop.acme.test:443 · 201 · 88 ms                     Enter opens Recast #3
   ⋮
 Event log · 1/37                                          Enter open · c copy · / filter · Esc close · Space more
```
**80×24:** same rows without the right-hand "next step" column (shown in the status line for the
selected row). States: empty `Nothing has happened yet · warnings and errors appear here`.

### 4.11 Project picker, startup, walkthrough, terminal step, tutorial, tips, tours — polish (step: redesign)

- **Project picker:** instruction is a placeholder, `Enter create` only with a name (A-060);
  empty Open offers `New project…` and `Open example project` rows with keys (A-061).
- **Walkthrough:** lens names (`Traffic`, `Map`; A-062); box sized to content (A-063); keys in the
  status line; waiting rows use the spinner (A-064).
- **Terminal step:** after applying, toast `Set to Linux console · 16 colours, plain glyphs ·
  u undo · Settings › Display changes it` (A-065).
- **First-run status line:** `First start › Terminal · 2 of 4` on every card (A-066); question
  button follows the choice (A-067).
- **Tutorial step at 80×24 — box form, never the one-line strip** (strip only below 20 rows):
```
 Traffic ▾ proxy sockets all  / filter…  host 127.0.0.1:9000              20 flows
 ▸ #  Method Path                                     Status   Size  Type  Time
   ⋮
 ┏━ 2 of 7 · Look ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┓
 ┃ Someone browsed the Acme demo shop through HEXE. Every row is one request. ┃
 ┃ The one at the top is the newest.                                          ┃
 ┃                                       [ Back ]  [ Skip tour ]  [ Next ]    ┃
 ┗━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┛
 Tutorial › Look                                       Enter next · Esc leave
```
  The box anchors on the side away from the rows it describes (A-068, A-069, A-070).
- **Tips/tours:** pointer never over the title; box away from the anchor; a tour takes no edit
  key; `tip.ok` / `tip.dismiss_forever` get provisional chords (A-075, A-076).

### 4.12 Apprentice window (O-APPR) — redesign; Tier-3 panel (O-APPR-T3) — polish (safety)

**After, 120×40** (window 68×20 bottom-right, unchanged placement):
```
                                                    ┏━ Apprentice · Tier 1 · local · read-only ━━━━━━━━━━━━━━━┓
                                                    ┃ Off. It can read this project for an MCP client or the   ┃
                                                    ┃ built-in model. Tier 1 never sends to a target.          ┃
                                                    ┃                                                           ┃
                                                    ┃ Tier 2 sends inside your scope and asks before any        ┃
                                                    ┃ state-changing request. Tier 3 runs on its own (Run panel).┃
                                                    ┃                                                           ┃
                                                    ┃                                     [ Start Tier 1 ]      ┃
                                                    ┃ ───────────────────────────────────────────────────────── ┃
                                                    ┃ ask the Apprentice… (off)                                 ┃
                                                    ┗━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┛
 Apprentice · off                                                          Enter start · Esc hide · Ctrl+P more
```
**80×24:** a sheet above the status line (unchanged rule), same text in 2 lines + button.
**Changes:** the trust line states what is true per connection: local model →
`Prompts stay on this machine`; external MCP client → `Connected: <client> · it sees what it asks
for` (A-077, A-403, A-613); "Start" offered once (A-078); **Tier 2 start goes through the outbound
confirm** naming the scope summary (A-079, A-612); `Esc hide · denies 2` while sends are pending
(A-080); no `about` row while off (A-081); long-form keys in prose (A-082); deleting a handoff
gives an undo toast (A-083).
**Tier-3 panel:** `Allow always` opens the outbound confirm that names the rule (methods,
hosts), Cancel default, and an `allow always ON · revoke` chip stays on the panel title while
active (A-086, A-610).

### 4.13 Scry (O-SCRY), Cast form (O-CASTFORM), external editor, too small — polish

- **Scry:** title `Scry · quick compare · A: #11 ↔ B: #14`; filler-aligned diff with `+ − ~`
  gutter (same diff component as Comparer); `c` opens the pair in Comparer (A-087).
- **Cast form:** whole-field `‹ value ›` targets, wheel cycles (A-057); the title keeps
  `→ host` and gains the scope verdict; Run with > threshold requests opens the outbound confirm.
- **Too small:** unchanged layout; copy `HEXE needs at least 60×16 · this window is 50×14`
  (one brand spelling: `HEXE` in UI, `hexe` only for the command; A-026).

### 4.14 Modes: insertion points (M-INS) — redesign; mark rows, resize, intercept — polish

**Insertion points, 120×40** (Recast request host):
```
 Recast ▾  #3 POST /api/v1/cart   → 127.0.0.1:9000 ● in scope                                  attempts  1 201  2 201
━ ▸ Request · 245 B · insertion points 3 of 10 ━━━━━━━━━━━━━━━━━━━━━━━━│─ Response · 156 B · 88 ms ────────────────────────
  POST /api/v1/[cart] HTTP/1.1                                         │  HTTP/1.1 201 Created
  Host: 127.0.0.1:9000                                                 │
  Cookie: sid=[c0ffee1234]                                             │
  {"sku":"[A-1001]","qty":[3],"coupon":"[WELCOME10]"}                  │
  path.segment  path[2] = cart                       3/10 · 1 marked   │
 Insertion points · 3/10 path.segment                 Tab next · Enter checks · Shift+click mark · Esc leave
```
In this mockup `[ ]` stands for the candidate mark: candidates are **underlined in `text`**
(never extra glyphs — one byte stays one glyph, so nothing shifts), the hot point is reversed on
`insertion`, marked points add bold. Visible without colour (P5). The legend row owns the label,
the status line owns the keys (A-088, A-089).
**80×24:** request pane alone (compact tier), same legend row, status
`Insertion · 3/10 · path.segment          Tab · Enter checks · Esc`.
**Changes:** candidates readable (A-534), label never cut (A-089), the Map pivot lands in the mode
(A-090), Held and Ritual templates are hosts (A-187), Shift+click marks (A-091), mode name one form
`Insertion points` (A-012).
**Mark rows:** separate mark column (`+`), highlight kept (A-093); hints `Space mark · Enter act ·
Esc leave` first (A-092); click toggles a row in the mode (A-094); available in Findings, Map URLs,
Scanner issues too.
**Resize:** hint names the real axis `↑↓ move` / `←→ move`, `Tab next split · o turn · 0 reset`
(A-095); with one pane the Mode row is disabled, never half-entered (A-096).
**Intercept:** unchanged; the legacy collapse that toggled it is removed (K3, A-097).

### 4.15 Recast (V-RECAST) — polish + action-bar redesign

**Before:** `recast__empty`, `recast__request`, `recast__response`, `recast__attempts`,
`recast__target-edit`, `recast__menu`, `recast__classic`; real casts `tmux/recast__after-f5`.

**After, 120×40** (tier `two`; request │ response):
```
 Recast ▾  1 POST /api/v1/cart •  2 GET /admin   ‹ 1 more                           attempts  1 201  2 403  [3 draft]
 [ Cast ] → shop.acme.test:443 ● in scope · h2         [ Cast group · 3 → 2 hosts · sequence ▾ ]   Group…  Settings  + New
━ ▸ Request · 245 B · draft (from 2/3) ━━━━━━━━━━━━━━━━━━━━━━━━━━━━│─ Response · attempt 2 of 3 · 403 · 64 B · 41 ms ───────
 ▎POST /api/v1/cart HTTP/1.1                                        │  HTTP/1.1 403 Forbidden
  Host: shop.acme.test                                              │  Content-Type: application/json
  Cookie: sid=c0ffee1234                                            │
 ▎{"sku":"A-1001","qty":30,"coupon":"WELCOME10"}                    │  {"error":"coupon already used"}
  ⋮                                                                 │
 Recast › Request · Ln 4, Col 18 · JSON           Ctrl+Space cast · Alt+←/→ attempts · . pivot · Ctrl+L target · Space more
```
**After, 80×24** (tier `compact`: request above response, A-257):
```
 Recast ▾ 1 POST /api/v1/cart •  2 GET /admin ›1        attempts 1 201 2 403 [3]
 [ Cast ] → shop.acme.test:443 ● in scope            Cast group ▾  Group…  + New
━ ▸ Request · 245 B · draft ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━
 ▎POST /api/v1/cart HTTP/1.1
  Host: shop.acme.test
 ▎{"sku":"A-1001","qty":30,"coupon":"WELCOME10"}
  ⋮
─ Response · attempt 2 · 403 · 64 B · 41 ms ─────────────────────────────────────
  HTTP/1.1 403 Forbidden
  {"error":"coupon already used"}
 Ln 4, Col 18                         ^Space cast · M-←/→ attempts · . · Space
```
**Changes:** target chip with scope after `[ Cast ]`, single Cast checks scope and asks through
the outbound confirm when out of scope (A-250, A-261, A-276); shown attempt = selection band +
named on the response rule (A-256, RECAST-13); hidden tabs `‹ 1 more` / `›1` (A-258); history
hint pair `Alt+←/→ attempts` only with > 1 attempt (A-259); target field labelled, inline error
until the text changes (A-260); `[ Cast ]` disabled while the target is unset (A-262); menu titled
`Request · → host`, anchored under the context line, editor rows in a `Edit ›` submenu, no "Send
to Recast" inside Recast (A-263); empty state with keys (A-264); cancelled cast keeps an attempt
`■ cancelled after 6 s · it may have reached the server` (A-265); pending shows `↻ Sending · 6 s
· Esc cancels` (A-266, A-568); typing into an old attempt forks a draft `draft (from 2/3)` and the
replaced draft stays on the undo stack (A-267); keys in copy are placeholders (A-268); pivot hint
and the `derived ·` enrichment line over the request; the target host is a pivot (click = Map
host) (A-301).
**States:** no item `No request yet · {recast.send_to} on any message opens it here ·
{recast.paste_as_tab} pastes a request or curl command`; target unset `→ not set · Ctrl+L`;
in flight; cancelled; failed `✗ Request failed · Connection refused by shop.acme.test:443 ·
check the target and cast again`; settled; body not kept `⋯ body in Traffic #12`; h2 fallback
caveat; vars not filled caveat; Scry A badge; change marks `▎`.
**Keys / mouse:** unchanged chords (cast `Ctrl+Space`/`F5`, attempts `Alt+←/→`, tabs `Ctrl+N/W`,
`F2`, `Ctrl+L`); `Esc` cancels while in flight; attempts strip items clickable; target chip click
= edit, right-click = target menu; tab labels double = rename, middle = close.

### 4.16 Recast groups (V-GROUP) — polish

**After:** the bar chip carries count, hosts and mode: `[ Cast group · 3 → 2 hosts · sequence ▾ ]`;
the mode is the **last** thing to give way (A-272, A-269); casting a group with > 1 host or mode
`at once` opens the outbound confirm listing members and hosts; the group dialog:
```
┏━ Group · checkout flow ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┓
┃ Cast several items in order, sharing cookies and captures.        ┃
┃                                                                   ┃
┃ Name         checkout flow                                        ┃
┃ Mode         sequence, one connection ▾                           ┃
┃ Cookies      shared between items ● on                            ┃
┃ Items        1 POST /login        shop.acme.test  ● in scope      ┃
┃              2 POST /api/v1/cart  shop.acme.test  ● in scope      ┃
┃              3 GET /admin         10.0.0.5        ○ out of scope  ┃
┃ Captures     sid from 1 · Set-Cookie                              ┃
┃                                                                   ┃
┃ Nothing is sent until you cast the group.                         ┃
┃                                       [ Cancel ]  [ Done ]        ┃
┗━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┛
 Group │ Tab next · ←/→ change · Enter on ▾ opens · Esc cancel
```
`Enter` on a `▾` field opens it, never commits the dialog (A-270); purpose line (A-271); the status
line shows the dialog, not the editor behind it; classic shell toasts `Groups need the lens shell`
on the group keys (A-273).

### 4.17 Cast Settings (V-CASTSET) — redesign (name kept, Q-03)

**After, 120×40** (pane under the response; `wide` = third column):
```
─ Response · attempt 2 of 3 · 403 · 64 B ───────────────────────────────────────────
  ⋮
━ ▸ Cast Settings · request ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━ selection  request  response  options ━
  Request      POST /api/v1/cart · 4 headers · 1 cookie · JSON body 45 B · 6 points
  Cookies      sid = c0ffee1234
  Body         sku = A-1001 · qty = 30 · coupon = WELCOME10
```
Options view:
```
━ ▸ Cast Settings · options ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━ selection  request  response  options ━
 ▸ HTTP version      ● HTTP/1.1   ○ HTTP/2
   Redirects         ● do not follow   ○ follow (up to 5)
                     A 3xx then offers [ Follow redirect ] on the bar, one hop per click.
```
**Changes:** view names in full from `compact`, abbreviations only in `narrow` (A-274); the
active value is `●` + selection band, the inactive `○` muted — the accent is not used for a value
(A-275); a row cursor; help on its own row (A-275); non-default options appear on the target chip
(A-276); the picker's apply key in its key line (A-278); at 80×24 it covers the shorter of request
and response as a deck (A-277).

### 4.18 Ritual (V-RITUAL) — redesign (header and bar)

**After, 120×40** (Results view):
```
 Ritual ▾  1 POST /login ↻  2 GET /search                                                          37 / 300 · 1 error
 [ ■ Cancel ] [ ⏸ Pause ] → shop.acme.test:443 ● in scope · 300 requests · sniper   Positions  Payloads  Options  [Results]
━ ▸ Results · 37 of 300 ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━
 Filter: 2xx 3xx [4xx] 5xx error match outliers                                                       ✕ clear filters
 ▸ #   §1 username   Status   Size    Time   Diff  Signal
   12  admin            200   4.1 KiB  88 ms  ~3    ●
   13  root             401     312 B  41 ms
   ⋮
─ Request · #12 ──────────────────────────────────────│─ Response · 200 · 4.1 KiB ─────────────────────────────────────
  POST /login HTTP/1.1                                │  HTTP/1.1 200 OK
 Ritual › Results · 12/37                              Enter open · t traffic · m mark · o outlier · ^R recast · Space more
```
**After, 80×24:**
```
 Ritual ▾ 1 POST /login ↻  2 GET /search                       37/300 · 1 error
 [ ■ ] [ ⏸ ] → shop.acme.test:443 ● · 300 req      Pos Pay Opt [Res]
━ ▸ Results · 37 of 300 ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━
 Filter: 2xx 3xx [4xx] 5xx err match out                              ✕
 ▸ #   §1 username   Status   Size   Time
   12  admin            200  4.1 KiB  88 ms
   ⋮
 Results · 12/37                       Enter open · t traffic · m · ^R · Space
```
**Changes:** the shared bench header — item, target chip with scope and volume, Start/Pause/Cancel
on the bar on **every** view; Cancel never drops (shrinks to `■`) (A-252, A-253, A-279); progress
once (A-280); `§1 username` headers name the set and position; empty metric columns hidden; words
for headers from `two` (A-281); `Filter:` label, active chips bracketed, rows in the results menu
(A-282); Start disabled at 0 requests or no target (A-283); row cursor on focus (A-284); positions
underlined + numbered `¹ ²` in the gutter (A-285); start above `confirm_over` or out of scope →
outbound confirm (A-251); `Replace N results?` copy fixed (A-287); zero-width § visible as `│§`
caret marker (A-288); empty tab names `{ritual.send_to}` and paste (A-289); "Sent to Ritual #N"
toast names `Go to i` (A-290); result rows have a graph node and `t` (P-c, P-d).
**States:** no tab; no positions `No positions yet · select text in the template and press
{ritual.add_point} · or {ritual.auto_points}`; not started (reason on the bar); running; paused;
table full `Ritual #1 keeps the first 10 000 rows · the rest are in Traffic › all`; ended
`Finished · 300 requests · 4 outliers`.

### 4.19 Transmuter (V-TRANSMUTER) — polish

**After, 120×40:**
```
 Transmuter ▾  from Traffic #7 · response body                                                          3 steps
 Text  Hex  JWT     Decode as ▾  Encode as ▾  Hash with ▾  Smart decode              (acts on the focused panel)
━ ▸ Input · 36 B · from Traffic #7 ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━
  eyJ1c2VyIjoiYWxpY2UiLCJyb2xlIjoidXNlciJ9
─ 1 · Base64 decode · 28 B ─────────────────────────────────────────────────────────────────────────────── ✕ remove ─
  {"user":"alice","role":"user"}
─ 2 · pick a transform above, or Smart decode (Alt+S) ─────────────────────────────────────────────────────────────────
 Transmuter › Input                                       Alt+D decode · Alt+E encode · Alt+S smart · t source · Space
```
**Changes:** one transform bar for the focused panel (A-291); a ghost next-step row (A-291); an
edited output is marked `edited · not the transform's output` (A-292); removing a middle step
toasts `Removed 2 steps · u undo` (A-293); the source is named and `t` jumps back (A-294).
80×24: same, bar shortened to `Text Hex JWT · Decode ▾ Encode ▾ Hash ▾ Smart`.

### 4.20 Comparer (V-COMPARER) — redesign (one list, aligned diff)

**After, 120×40:**
```
 Comparer ▾  2 items                                                       words │ bytes   text │ hex   side by side │ unified
 ▸ A  B  #   Item                                    Size
   ●     1   Traffic #7 · response · GET /api/v1/users/42    266 B
      ●  2   Traffic #8 · response · GET /api/v1/users/1     219 B
─ A · Traffic #7 ───────────────────────────────────────────│─ B · Traffic #8 ──────────────────────────────────── 1/4 ▸ ─
  HTTP/1.1 200 OK                                           │  HTTP/1.1 403 Forbidden                          ~
  Content-Type: application/json                            │  Content-Type: application/json
  {"id":42,"name":"alice"}                                  │                                                  −
                                                            │  {"error":"forbidden"}                           +
 − 1 removed · + 1 added · ~ 1 changed                       Enter compare · t traffic · ◂ ▸ difference · Space more
```
**80×24:** list (3 rows) above a unified diff with the `+ − ~` gutter.
**Changes:** one list with A/B mark columns (A-297); filler rows keep sides aligned (A-300); kind
in the gutter + one legend line (A-296); lens names in origins (A-295); even split, odd cell to the
gutter (A-298); empty state names `Space c` (compare with…) and `Enter compare` (A-299); `t` on an
item = show in Traffic.

### 4.21 Quick Cast menu and form (O-QCAST, O-CASTFORM) — polish (safety)

**After (menu, 80×24 and 120×40 same box, 58 wide):**
```
┏━ Quick Cast · path.segment ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┓
┃ Saved Casts                                              ┃
┃ ▸ Numbers 0–999                          1 000 requests ┃
┃   Common paths                             256 requests ┃
┃ New Cast from file…                                      ┃
┃ New Cast…                                                ┃
┃ Checks for path.segment                       4 checks › ┃
┃ ──────────────────────────────────────────────────────── ┃
┃ → shop.acme.test:443 ● in scope · Enter asks above 100    ┃
┗━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┛
 Quick Cast                                ↑↓ move · Enter run · Esc close
```
**Changes:** title names Quick Cast and the point (A-255, A-054); the footer is the target chip
plus the confirm rule (A-254, A-056, A-368, A-606); above the threshold Enter opens the outbound
confirm; the started toast names host and how to reach the run (`Quick Cast · 1 000 → shop.acme.test
· Go i shows it`); "no checks match" is one muted row, never cut; the status line shows the menu's
keys (A-055).

### 4.22 Map — tree (V-MAP-TREE) polish, card (V-MAP-CARD) redesign

**Before:** `map__surface`, `map__node-card`, `map__empty`, `map__row-menu`; real
`tmux/map__surface__*` (card with Facts / Services / Next).

**After, 120×40:**
```
 Map ▾  surface  scope 3  creds 0   / filter…   [in scope]  hide 404  hide static  ✕                          1 host · 23 requests
 ▸ Host, service, path                        Req  Status          Sev.│━ ▸ shop.acme.test · 192.0.2.10 ━━━━━━━━━━━━━━━━━━━━━━━━━━━━
 ▸● ▼ shop.acme.test  192.0.2.10               23  19 2xx · 4 4xx  HIGH │ ─ Facts ─
        22 ssh   OpenSSH 9.7p1                                          │ Scope        ● in scope · rule *.acme.test
        80 http  nginx · not browsed                                    │ Seen         13:40 → 13:52 · 23 requests
      ▼ 443 https  nginx 1.24.0                23  19 2xx · 4 4xx       │ ─ Services · 3 ─
          /account  GET                         2  2 2xx                │ 22 ssh · 80 http · 443 https
        ▼ /api/v1                              12  10 2xx · 2 4xx       │ ─ Findings · 2 ─
            cart  POST                          4  4 2xx           HIGH │ HIGH  Coupon applied twice  F-2
            debug  unseen · ffuf 403                                    │ ─ Credentials · 0 ─
          ⋮                                                             │ none for this host · + add
                                                                        │ ↓ 6 more
                                                                        │ ─ Next ─
                                                                        │ 1 → 23 requests in Traffic       t
                                                                        │ 2 → run a tool on 443 https      r
                                                                        │ 3 → findings on this host (2)
 Map › tree · shop.acme.test                                 Enter open · t traffic · . pivot · r run · Space more
```
**After, 80×24** (tree only; Enter opens the card full-body; `v` peeks):
```
 Map ▾ surface scope 3 creds 0  / filter…  [in scope] hide 404 …    1 host
 ▸ Host, service, path                     Req  Status         Sev.
 ▸● ▼ shop.acme.test  192.0.2.10            23  19 2xx·4 4xx   HIGH
        22 ssh  OpenSSH 9.7p1
      ▼ 443 https  nginx 1.24.0             23  19 2xx·4 4xx
          ⋮
 shop.acme.test                          Enter open · t traffic · . · r run · Space
```
**Changes:** the status column is **text** (`19 2xx · 4 4xx`), not a hue bar (A-350, A-530);
host and service rows get `t traffic · . pivot` hints (A-351); active chips never give way to the
card title (A-352); empty tree shows only `i import · / filter` hints and no card empty state
(A-353); minimap only when > 2 screens (A-354); **`Next` is pinned** at the card's bottom with
`↓ N more` above it (A-355); the unfocused tree keeps `▸` without band (A-356); the Job row selects
the job (A-357); row menu titled with the node, `Run ›` submenu, service rows get Send to Recast /
Traffic pivots (A-358); scope / creds counts in one format (A-359); status left names the node in
both forms (A-411); **new card sections**: Credentials (host → creds, P-e).
**States:** error `✗ Map unavailable · <e> · {target.rebuild} tries again`; loading; empty
`No hosts yet · browse through {proxy.listener} or import an nmap scan with
{target.services.import}`; nothing in scope `Nothing is in scope · {target.scope.include} adds a
rule`; filter hides all; `… 2 000 more · filter to narrow`; map full; `updating…` badge.

### 4.23 Map › URLs, scope, creds (V-MAP-URLS, V-MAP-SCOPE, V-MAP-CREDS) — polish

- **Scope:** groups `Include · 2` / `Exclude · 1`, each rule with a muted match count (`3 hosts`);
  a closing line `Everything else is out of scope`; footer pairs stay adjacent (`a include ·
  e exclude · Enter edit · Delete remove`) (A-360, A-361).
  ```
   Map ▾ surface [scope 3] creds 0   / filter…                                        3 rules
   Include · 2
   ▸ [x] https://*.acme.test            3 hosts
     [x] http://192.0.2.10:80           1 host
   Exclude · 1
     [x] *.cdn.acme.test/static         0 hosts
   Everything else is out of scope.
   Map › scope · 1/3                         Enter edit · a include · e exclude · Delete remove
  ```
- **Creds:** `+ Add` disabled while the keychain check runs; one verb `Remove` (A-362); rows get a
  graph node (cred → hosts, P-d).
- **URLs:** capture states added (A-363); same table component (§2.6), middle-cut URLs.

### 4.24 Run flow (V-RUN) — redesign (one dialog family)

```
┏━ Run nmap · default scripts on 192.0.2.10? ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┓
┃  → 192.0.2.10   ● in scope · rule *.acme.test                                    ┃
┃  active · sends probes to 1 host · about 1 000 packets                           ┃
┃                                                                                  ┃
┃  ┌ command ───────────────────────────────────────────────────────────────────┐  ┃
┃  │ nmap -sV -sC -oX {out} 192.0.2.10                                           │  ┃
┃  └─────────────────────────────────────────────────────────────────────────────┘  ┃
┃  [ ] Don't ask again for nmap in this project                                    ┃
┃                                   [ Cancel ]  [ Edit command… ]  [ Run ]         ┃
┗━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┛
 Run nmap? │ Tab move · Enter choose · e edit command · Space ticks · Esc cancel
```
The outbound header (target + scope + volume) over the existing argv review; key line from the
live keymap (A-364); in-scope runs name the matching rule (A-365); remembered runs toast `Queued
nmap · 192.0.2.10 · Go j shows it` (A-366); blocked / not installed / needs a wordlist share the
same frame with one action button (`[ Choose a wordlist… ]`). 80×24: the command block scrolls,
buttons stay visible.

### 4.25 Findings (V-FINDINGS) — redesign (list header, evidence row)

**After, 120×40:**
```
 Findings ▾   / filter…   sev: any ▾   status: any ▾                                                         5 findings
 ▸ ID   Sev   Status          Title                                          Host                CVSS
 ▸ F-2  HIGH  Confirmed       Coupon applied twice                           shop.acme.test       7.1
   F-5  MED   False positive  Reflected input in search                      shop.acme.test       —
   ⋮
━ ▸ Detail · F-2 · v3 ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━│─ Viewer · Evidence 1 · request ─────────────────────────
  Title        Coupon applied twice                                │  POST /api/v1/cart HTTP/1.1
  Status       Confirmed ▾                                         │  Host: shop.acme.test
  Severity     High ▾      CVSS 4.0  7.1 ▾                          │  {"sku":"A-1001","qty":3,"coupon":"WELCOME10"}
  Asset        shop.acme.test · /api/v1/cart                       │
  Evidence 1   #11 POST shop.acme.test/api/v1/cart · request │ resp│
 Findings › Detail · Evidence 1                         Enter open · t traffic · ^R recast · m map · . pivot · Space more
```
**After, 80×24:** list (status column kept as `Conf`/`FP`/`Draft` 5 cells; A-378) above a deck
`Detail │ Viewer` with clickable titles.
**Changes:** severity/status chips fold into the filter row (`sev: any ▾`) (A-379); status always
visible (A-378); evidence row names `#11` and host, `t` shows it in Traffic, `m` shows the host in
Map (A-380, P-e); one empty state (A-381); count once (A-382); one "on" style (A-383); severity
badge component (A-521).
**States:** empty `No findings yet · {findings.create_from} on any request · {findings.new} starts
a blank one`; filtered; loading; no selection; validation errors inline (`✗ Not a URL or host ·
e.g. https://shop.test/a`); export/import forms with live keys.

### 4.26 Signals › Oracle (V-ORACLE) — redesign (context line); Canary (V-CANARY) — polish

**Oracle, 120×40:**
```
 Signals ▾  oracle  canary   ● polling oast.fun · 13:52:01   interactions 4 │ payloads 2       [ Poll now ]   4 interactions
 Payload  c8k2…a5g00001.oast.fun   note: Recast #3                                                     [ Copy new payload ]
 ▸ Time      Type  Payload       Client IP          Planted by          Detail
 ▸ 13:51:58  http  …a5g00001     203.0.113.7        Recast #3 · #42     GET /?x=1  ua=curl/8.5
   13:51:58  dns   …a5g00001     2001:db8::7334     Recast #3 · #42     A query
 ─ Interaction #4 · http ──────────────────────────────────────────────────────────────────────────────────────────────
  GET /?x=1 HTTP/1.1
 Signals › oracle · 1/4                                     Enter open · t planting request · ^R recast · Space more
```
**80×24:** health glyph and both switcher items never drop (`Signals ▾ oracle canary ● polling`),
payload bar folds into the context line, table keeps Time / Type / Planted by (A-384, A-386).
**Changes:** health always visible (A-384); **Planted by** column and `t` pivot to the request
that carried the payload (new `PlantedBy` edge from the payload's `origin_ref`; A-385, P-d);
interactions/payloads as a switcher pair, not a second line (A-388); Off screen with
`[ Open Settings › Oracle ]` and copy for both backends (A-387).
**Canary:** with no canaries one full-width empty state (A-389); populated fixture captured; hits
title `Hits · N`; live keys (A-390); hit rows have `t` and a graph node.

### 4.27 Jobs (V-JOBS) — polish; Scans (V-SCANS) — redesign (task table)

**Scans, 120×40:**
```
 Jobs ▾  tools  [scans]   / filter…                                                                  4 tasks · 1 running
 ▸ #  State      Check                            Point            Host                Requests  Issues
 ▸ 3  ↻ running  Host header injection            header:Host      shop.acme.test         12/40       —
   2  ✓ done     Reflected input                  param.value q    shop.acme.test          8          1
   4  ✗ refused  Reflected input  ←2              param.value q    10.0.0.5                0          —
─ Issues · 1 ────────────────────────────────────────────│─ Ran · #2 ───────────────────────────────────────────────
 ▸ HIGH  Reflected input in q          #31  t traffic     │ Target       → shop.acme.test:443 ● in scope
                                                          │ Check        Reflected input · declared Info
 Jobs › scans · 3/4                             Enter open · r rerun · t traffic · ■ cancel ⓟ · Space more
```
**80×24:** columns `# State Check Host Issues` (Point and Requests give way first; Issues stays;
A-372); Ran card puts `Target` first (A-367).
**Changes:** Host column (A-367); `↻` = running only, `←2` = rerun of #2 (A-369); severity badge
(A-370); hints from task state, `x` = clear filter, clear finished = `Shift+X` with undo (A-371);
`declared Info` (A-373); one empty state naming insertion points and Quick Cast (A-374); counts
once (A-375); rerun shows the target and request count before firing, confirms above the threshold
(A-609).
**Jobs › tools:** populated / failed captures added (A-376); `s` → `m map` (lens name, A-377);
output lines with a URL have a graph node and `t` / `Ctrl+R` (P-d, path 39).

### 4.28 Extensions (V-EXT), Settings (V-SETTINGS), Apprentice lens (V-APPR-LENS) — polish

- **Extensions:** hints only for a selected plugin; unload from the menu with undo; `Plugins folder
  ~/.config/hexe/plugins · c copies` (A-391, A-392).
- **Settings:** `↓ N more` on the section list; a fixed 2-cell letter gutter kept when unfocused;
  human units (`100 KB`, `1 KB–10 MB`); `asks first`; Settings › Display shows depth and its source
  (A-399, A-400, A-401, A-538); drag-resizable sections │ fields (A-588).
- **Apprentice lens:** pane rules and the shared empty-state component (A-402); the trust line per
  connection (A-403); long-form keys and a `[ Open the run panel ]` button (A-404); one view-switch
  action (A-405); tool names in words (A-406).

### 4.29 Editor, render view, evidence, Dashboard, classic views

- **Editor (V-EDITOR):** find, adaptive hex, `↓ N more`, cut-copy honesty (§2.6 editor).
- **Render (V-RENDER):** escaped text instead of a hex dump for one control byte, a fitting dump
  with `›` (A-189); one-sentence errors (A-190); scroll keys in the keymap + `↓ N more` (A-191);
  header gives way whole, category `Text` (A-192).
- **Evidence (V-EVIDENCE) — redesign:** retired as a separate model; Scanner issue detail embeds
  the **exchange view with marks** (the same component Show in Traffic uses), so evidence looks and
  pivots the same everywhere (A-193, A-194).
- **Dashboard (V-DASH) — redesign:** retired; its "Event log" becomes O-LOG (§4.10); the CA path
  moves to the walkthrough and Settings › Proxy (A-188).
- **Classic views (V-CL-*, S-TABBAR):** frozen. They receive tokens, the outbound recipe, the
  verb table and the safety fixes; no new layout work (A-408, A-409, A-025).

## 5. Plugin tab contract

A plugin declares **data and intent**; HEXE draws **all chrome**. A plugin that follows this
section looks and works like a built-in lens without reading HEXE's source (P4, T13).
Today's API is `crates/hexe-core/src/plugin/view.rs` (`VIEW_API_VERSION = 1`); the additions
below are **view API v2** (WP-14), backward compatible (v1 plugins keep working, without the new
features).

### 5.1 What a plugin tab gets

| Gets | How it is drawn / reached |
|---|---|
| A place in navigation | Go menu `Plugins` block (`◇ Title`, ≤ 4 + `+N more`), the palette (`Go to <title>`), and the lens switcher of its `lens_hint` (`◇ Title` last) |
| The shared **context line** | title chip `◇ Title`, the view's own switcher (if it declares several views), an optional filter field (v2: `ViewEvent::Input` finally wired to it), count (`n of N <noun>`), up to 2 status cells (role-coloured text) |
| **Header rules** per pane | `─ <pane title> · <meta> ─`, focus cue, `↓ N more`, drawn by the host |
| **Status line** | left `◇ <plugin> › <pane> · position`; right: the first 3 bound plugin key hints, then `Space more` |
| **Space menu** | an `App › ◇ <plugin>` group with its declared actions (letters assigned by the host) |
| **Pane kinds** | `List`, `Table` (fit_columns rules, one flex column the plugin names), `Text` (escape model, wrap/no-wrap, selection), `KeyValue` (card: sections, label column, pinned `Next`) |
| **Tokens** | style roles (§5.3) mapped by the active theme, at every depth incl. `none` |
| **Keymap layer** | `[plugin-<plugin>-<view>]` table: plugin *suggestions* < HEXE host keys < user `keymap.toml`; conflicts reported in Extensions › keys |
| **Pivots and verbs for free** | a row with an `entity` (v2) gets the pivot menu (`.`), `t` show in Traffic, `Ctrl+R`/`Alt+I` send-to, Mark rows and Scry marks, exactly like built-in rows |
| **Layout tiers** | the host stacks the plugin's panes below `two` and decks them below 20 rows; resize gutters and persisted ratios (`[layout.plugin-<p>-<v>]`) |
| **States** | fault (`✗ <plugin> stopped · [ Reload plugin ] [ Open Extensions ]`), loading (`Loading <title>…`, after 30 s `· <key> opens Extensions`), empty per pane (v2) |

### 5.2 Rules a plugin tab must follow

| # | Rule |
|---|---|
| PL-1 | **No chrome of its own.** No borders, title rows, button rows or footers in pane content; declare actions instead (the old top button row becomes context-line buttons only for ≤ 2 primary actions). |
| PL-2 | **Roles, not colours.** Only `StyleRole` values; never colour names or hex. Severity, HTTP status, scope and methods use their roles so a plugin's findings look like HEXE's. |
| PL-3 | **Bind rows to entities** when the row is about a host, service, endpoint, request, param, cookie, credential or finding (`entity: NodeRef`), so the user can pivot. |
| PL-4 | **Every pane declares its empty state** (headline + ≤ 2 hint lines naming an action id); never ship a blank pane. |
| PL-5 | **Declare consequences.** Every action states `consequence: None | Toggles | Sends | Destroys`. `Sends` must name its `target` (host or entity) — the host shows the target chip and runs the outbound confirm (§2.6); `Destroys` gets a release-fired control and a confirm or an undo; the plugin never draws its own confirm. |
| PL-6 | **Keys are suggestions.** Never suggest L0 keys, `Space`, `.`, `t`, `/`, `x`, or a bare letter for a `Sends`/`Destroys` action (K2, K4). |
| PL-7 | **Text is untrusted.** All model text goes through the escape model (control, bidi, zero-width → visible escapes); limits per `docs/PLUGIN_VIEWS.md` stay. |
| PL-8 | **Copy follows HEXE copy rules:** sentence case, no emoji, notifications ≤ 44 cells `what · next`, units on numbers, `N+` for capped counts. |
| PL-9 | **Witch names optional, hints mandatory:** a view title of ≤ 24 cells plus a one-phrase `hint` (shown in the Go menu and on first visit; P7). |

### 5.3 View API v2 additions

| Item | v1 | v2 |
|---|---|---|
| `StyleRole` | Plain, Muted, Accent, Ok, Warn, Error, Heading, Code | + `Key`, `Disabled`, `Severity(Critical\|High\|Medium\|Low\|Info)`, `HttpStatus(u16)`, `HttpMethod(String)`, `Scope(In\|Out\|Excluded)`, `Count` (A-640, A-395) |
| Row | `StyledLine` | + `entity: Option<NodeRef>` (`Host`, `Service{host,port}`, `Request(HistoryId)`, `Endpoint{host,method,path}`, `Param{…}`, `Cookie{…}`, `Finding(FindingId)`, `Cred(CredId)`) (A-641, A-396) |
| `PaneDecl` | title, kind | + `empty: { headline, hints[≤2] }`, `flex_column` (tables), `noun` (count) (A-642, A-394) |
| `ActionDecl` | id, label, enabled, reason | + `consequence`, `target: Option<NodeRef or host>`, `primary: bool` (≤ 2 on the context line) (A-643) |
| `ViewSpec` | id, title, panes, split, lens_hint, keys | + `hint` (one phrase), `views` (switcher), `filter: bool` |
| `ViewEvent::Input` | declared, never sent | sent by the host filter field (debounced 150 ms) |
| `EmitFinding` | draft in Extensions log | draft appears in Findings with a `◇ plugin` origin chip and a promote action (A-398) |

### 5.4 Reference mockup — a plugin tab ("Hosts seen", the built-in demo), 120×40 and 80×24

```
 ◇ Hosts seen ▾   / filter…                                                     ● live          7 hosts
 ▸ Host                         First seen   Requests  Status          Scope
 ▸ shop.acme.test               13:40:02           23  19 2xx · 4 4xx  ● in scope
   cdn.acme.test                13:40:05           11  11 2xx          × excluded
   tracker.example              13:41:30            2  2 2xx           ○ out of scope
   ⋮
━ ▸ Details · shop.acme.test ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━
  First seen   13:40:02 · via the proxy
  Tech         nginx 1.24.0 · express
 ◇ hosts-seen › Hosts · 1/7                           Enter open · . pivot · t traffic · r refresh · Space more
```
```
 ◇ Hosts seen ▾  / filter…                          ● live   7 hosts
 ▸ Host                     Requests  Status       Scope
 ▸ shop.acme.test                 23  19 2xx·4 4xx ● in
   cdn.acme.test                  11  11 2xx       × excl
   ⋮
 ◇ Hosts · 1/7                  Enter open · . pivot · t traffic · Space
```
Everything above the content rows and the status line is drawn by HEXE; `.`, `t` and the scope
column's look come from the rows' `entity` and `Scope` roles.

### 5.5 Plugin author checklist (goes into `docs/PLUGIN_VIEWS.md` "Look like HEXE", A-645)

1. Title ≤ 24 cells + a one-phrase hint. 2. One flex column per table. 3. Roles only. 4. An
`entity` on every row that names a thing. 5. An empty state per pane. 6. Every action declares its
consequence; outbound actions name a target. 7. Suggest keys only from the allowed set. 8. Test
your view at 80×24 and 120×40 with `color = "none"`.

## 6. Traceability

| Audit theme | Resolved in | Work packages |
|---|---|---|
| T1 outbound | §2.6 Target chip, Outbound confirm; §4.15–4.18, 4.21, 4.24, 4.27, 4.12 | WP-06, WP-12, WP-13, WP-14, WP-15, WP-16 |
| T2 pivots | §3.5; §2.6 Context menu; §4.22, 4.25–4.27 | WP-08, WP-09, WP-14, WP-15, WP-18 |
| T3 navigation | §3.1 letters; §3.6 Quick jump; §4.5, 4.6 | WP-05, WP-20 |
| T4 notation and literal keys | §2.4 | WP-03, WP-04 |
| T5 legacy collapse | §3.1 K3 | WP-04 |
| T6 verbs | §3.1 verb table | WP-04 (+ each view WP) |
| T7 wrong or lost state | §2.6 Context line, Status line, Event log; §4.1, 4.4, 4.10 | WP-03, WP-09, WP-11, WP-14 |
| T8 one system | §2.1–2.6 | WP-01, WP-02, WP-03 |
| T9 colour | §2.2 | WP-01 (+ WP-14 Map status text) |
| T10 responsiveness | §2.1 tiers, fit_columns | WP-02 and every view WP |
| T11 mouse | §3.3 | WP-07 |
| T12 help | §3.4; §4.7 | WP-05 |
| T13 plugins | §5 | WP-18 |
| T14 views off the grammar | §4.2, 4.4, 4.18, 4.20, 4.17, 4.29 | WP-09, WP-11, WP-12, WP-13, WP-15 |
| T15 trust copy | §4.12, 4.28 | WP-16 |

### 6.1 Changes that break muscle memory

1. Space menu: no Go column; letters `n u o` (scope/run) become `+ - o`; `q` quit removed (`q` is now
   Quick jump); transmute moves from `x` to `u` so `x` means Extensions everywhere.
2. Go menu letters stay as they are; the Space menu follows them (Extensions `x`, Settings `e`); Event log `l` is new, the Dashboard goes.
3. `x` no longer clears finished scans (now `Shift+X` ⓟ + undo) or unloads plugins (menu + undo).
4. `Delete` no longer cancels jobs/scans or resets settings (new actions ⓟ).
5. `ctrl+shift+t` / `ctrl+shift+w` / `ctrl+shift+m` / `shift+enter` lose their primary role
   (their legacy arrivals were harmful); `alt+` fallbacks become primary until the user's pass.
6. `y`/`n` approve/deny in the Apprentice move off bare letters ⓟ; Tier-3 allow-always asks.
7. `Ctrl+F`/`Ctrl+D` forward/drop work only in Held.
8. Recast stacks request above response below 100 columns (was side by side down to 80).
9. Lens menu (click on the lens chip) now opens the Go menu.
10. `s` in Findings sorts (set status moves to the menu / Detail row).
