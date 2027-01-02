# Theme spec (A6)

Owner: ux-engineer. Status: **A6 signed off at `bd98f8d`** (§10; first
review at `3a7a646`, §9). Written in the A4 review; amended in the C3 review, marked **[C3]**,
see `editor.md`, in the B7 review, marked **[B7]**, see
`proxy-history.md`, in the A6 sign-off review, marked **[A6]**, and by the
UI-overhaul theme package (REDESIGN §2.2, §2.4, §2.5), marked **[WP-01]**.
Render code names semantic tokens only, never a colour literal (already the
rule in `theme.rs`). This file defines the token set, the five built-in
palettes (§6), the colour-depth fallbacks, contrast targets, and how
selection, focus and severity look.

## 1. Principles

- **Restraint.** The `accent` (ember orange on the dark palettes, plum on
  the light ones, or the user's own, §6.7) is reserved for *where you are and what you
  can press*: the focus border, the active tool, the palette prompt and
  match highlights, and the `‹ ›` controls. Everything else is neutral.
  Key labels in hints use the `key` token, which is bright text and bold,
  not orange. An orange status bar would compete with the focus border.
- **Colour is never the only signal.** Each state has a non-colour cue:
  focus has a thick border and `▸`; the selected row has `▸` and reverse in
  low-colour modes; the active tool has reverse and bold; severity has a
  text badge; a toast level has a glyph; intercept state has words. Test:
  every snapshot must stay readable with `NO_COLOR=1`.
- **Two layers.** A theme file has a `[palette]` of named colours and
  `[ui]` / `[syntax]` / `[severity]` tables that map tokens to palette names
  or hex. Users retheme by changing the palette. Power users remap tokens.
- **The background is painted** by default (`theme.base()` fills the frame),
  so contrast is known. `bg = "terminal"` leaves the terminal's own
  background (and transparency) in place. It is allowed only with the
  `ansi` theme, where contrast is the terminal palette's job.

## 2. Theme selection and colour depth

`config.toml`:

```toml
[ui]
theme = "auto"        # auto | graphite | graphite-light | nightshade
                      # | high-contrast | high-contrast-light | ansi
                      # (dark / light: aliases of graphite / graphite-light)
color = "auto"        # auto | truecolor | 256 | 16 | none
```

- **[WP-01]** Five built-in palettes (§6): `graphite` (the default,
  dark), `graphite-light`, `nightshade` (a violet-cast graphite with the
  same ember accent and unchanged status colours, so meaning never moves
  between themes), `high-contrast` and `high-contrast-light`. `dark` and
  `light` are kept as aliases of the graphite pair. Each palette has a base
  variant (dark or light) that picks the 16-colour column. `auto` resolves
  to `graphite` or `graphite-light` by background; `ansi` stays the
  16-colour cap. The default stays `auto` → graphite (Q-01).
- `theme = "auto"`: query the terminal background with OSC 11, in the
  same non-blocking startup probe as the kitty keyboard query (see R14).
  **[A6]** The first frame is painted before the query; a reply re-themes
  the moment it arrives (a few ms on a local terminal). The probe ends at
  the DA1 sentinel or a **1 s cap** (was "150 ms": an SSH round trip can
  exceed that). **As built (A6 follow-up, QA-6):** the UI is live during
  the probe, not only drawn: keys, pastes, clicks and wheel turns typed
  while it runs are handled as they arrive (legacy encoding; the kitty
  flags are pushed when the probe ends), so the cap delays nothing the
  user does. A lone `Esc` waits for the next byte or 100 ms of silence,
  because it may be the start of a reply; a paste's text is never read as
  a reply. Opening the external editor
  waits for the end of the probe (at most the cap), so the two never
  share stdin. A reply that misses the cap reaches crossterm as `Alt+]` /
  `Alt+_` plus characters; for 30 s after an unanswered probe such a run
  of keys is held back (at most 200 ms) and dropped when it is a reply.
  A late background colour still re-themes; a late kitty answer is lost
  (legacy keys stay). `Alt+]` stays unbound (`interaction.md` §3): it is
  held back in that window. If there is no reply, use `COLORFGBG`, then
  `dark`. Luminance above 0.5 means `light`.
- **[A6]** `theme = "<file stem in themes/>"` is not in v1. Any value other
  than the names above warns and means `auto`. A custom theme is the one
  `theme.toml`, with `inherits`. Named theme files may come with the
  Settings UI (J2).
- `color = "auto"`: `NO_COLOR` set **and non-empty** → `none`
  (**[A6]** no-color.org: "present and not an empty string", so
  `NO_COLOR=` switches it off without `unset`). An explicit
  `[ui] color` wins over `NO_COLOR`.
  `COLORTERM=truecolor|24bit` → `truecolor`. `TERM` containing `256color`
  → `256`. `TERM=linux` or anything else → `16`.
- Each token resolves to `{ hex, c256, c16 }`. The built-in themes ship all
  three explicitly (tables below). For user hex values without a `c256`, the
  index is computed as the nearest xterm-256 entry (cube plus grey ramp,
  weighted RGB distance). User themes may override with
  `{ hex = "#…", c256 = 208, c16 = "yellow" }`.
- `16` uses the terminal's own palette, so the `c16` column is per variant
  (dark or light background). In 16 colours, `selection` and the active tab
  become reverse video, not a background colour. **[A6]** Sub-tab strips
  (Proxy views, Recast tabs, Oracle views) keep the sub-tab style
  of §5 (bold, underline), never reverse, so they never compete with the
  active tool tab one row above.
- `none` emits no colours at all, only modifiers (§5).
- **[A6 fix round]** On the wire, indexed colours 0–15 go out as the
  classic SGR codes (fg `30–37` / `90–97`, bg `40–47` / `100–107`), not
  `38;5;n`, which the Linux console and old xterms ignore (QA-32,
  `terminal/sgr.rs`). Both spellings mean the same colour wherever both
  are known, so this applies at every depth.
- **[A6 fix round]** The theme alone decides colour: crossterm's own
  `NO_COLOR` handling is forced off, because it would also override an
  explicit `[ui] color` (QA-36). `NO_COLOR` reaches the screen only
  through `color = "auto"` above.
- A6 adds a `Theme::validate()` warning, shown as a toast on load or
  reload, when a user theme breaks a contrast target in §4.

## 3. Tokens

### 3.1 UI tokens (`[ui]`)

Existing `Theme` fields are kept. New tokens are marked +.

| Token | Use |
|---|---|
| `bg` | screen background |
| `surface` | tab bar, status bar, overlays |
| + `surface_raised` | **[WP-01]** a lifted surface: the top bar's panel [TOPBAR], the selected card in a list of cards, a dialog's command-review block, the event-log row under the pointer. Nothing that is not "lifted". `reset` in 16 colours and `none` |
| `border` | unfocused pane borders, splitter grips, separators in the status bar |
| `border_focus` | the focused pane's border (thick) and overlay borders |
| `text` | body text, unfocused pane titles |
| `text_muted` | secondary text: empty-state teaching lines, inactive tabs, `Intercept off` |
| + `text_disabled` | unavailable items, `(kitty)` chords (replaces `text_muted` + `DIM`, which many terminals ignore) |
| `accent` | active tool background, focus marker and title, palette prompt and matched characters, `‹ ›` |
| + `accent_fg` | text on `accent` (the active tab) |
| + `key` | key labels in hints, empty states, toasts and the palette chord column |
| `danger` | errors, destructive buttons, `json.invalid` |
| `warn` | warnings, `Intercept on`, too-small headline |
| `ok` | success |
| + `info` | informational accents, 3xx status, low severity |
| `selection` | selected row and selected text background |
| + `selection_fg` | text on `selection` (defaults to `text`) |
| + `hover` | **[E5]** background of the control under the pointer (button, tab, row, palette or menu row), one step weaker than `selection`. Painted only on cells that sit on `bg` or `surface`, so a selected row, the active tab or a filled button keeps its stronger state. 16 colours and `none`: underline instead (the `c16` value is unused) |
| + `match` | search and filter hit background (fg forced to `match_fg`) |
| + `match_fg` | text on `match` |
| + `insertion` | Ritual/Scanner insertion-point background (F1). **[WP-01]** A background only, **never a foreground** (A-534): a candidate point is `text` underlined, the hot and marked points fill `insertion`. Reverse video in 16 colours |
| + `insertion_fg` | text on `insertion` |
| + `control` | **[C3]** decoration only, never content the user must read: hex-view offsets and `\|` rails, the tab marker `»`, the wrap-off clip markers `‹ ›`, future CR/LF markers |
| + `critical` | **[WP-01]** the `CRIT` severity badge colour (`severity.critical`, §3.3) |
| + `escape` | **[C3]** escaped content: `\xNN` (invalid UTF-8, C0 controls) and `\u{…}` (invisible, bidi, combining) in the text view. `warn` fg + underline, so it differs from literal `\x41` text without colour |

### 3.2 Syntax tokens (`[syntax]`, for C3)

Names are the `hexe-core` token kinds in `snake.case`. The first word
becomes the namespace: `BodyTokenKind::JsonKey` → `json.key`,
`PartHeaderSeparator` → `part.header_separator`. HTTP start-line and header
tokens come from `http::token::TokenKind`, plus region tokens. Every token
has a default **role**, and the palette defines the colour of each role.
That keeps ~35 tokens to 7 colours.

| Role | Dark | Light | Meaning |
|---|---|---|---|
| `name` | `#6cb6ff` | `#0b5cad` | things that name: header and parameter names, keys, attributes |
| `keyword` | `#dcbdfb` | `#a3175f` | the verb or structure: method, tag name |
| `string` | `#8ddb8c` | `#17702f` | quoted or free values |
| `literal` | `#56d4dd` | `#0a6f78` | numbers, true/false/null |
| `punct` | = `text_muted` | = `text_muted` | delimiters and separators |
| `plain` | = `text` | = `text` | unremarkable values |
| `comment` | = `text_muted`, italic | = `text_muted`, italic | comments and declarations |

| Token | Source | Role / style |
|---|---|---|
| `http.method` | TokenKind::Method | keyword, bold |
| `http.path` | TokenKind::PathSegment | plain |
| `http.query_name` | QueryParamName | name |
| `http.query_value` | QueryParamValue | string |
| `http.delimiter` | **[C3]** `?`, `&`, `=` in the request target | punct |
| `http.version` | Version | punct |
| `http.status_1xx` … `http.status_5xx` | **[C3]** StatusCode, one token per class so each can be remapped | 1xx `text_muted`, 2xx `ok`, 3xx `info`, 4xx `warn`, 5xx `danger`; all bold. A code outside 100–599 or non-numeric uses `http.status_4xx` |
| `http.reason` | (E1) | plain |
| `http.header_name` | HeaderName | name |
| `http.header_separator` | region `:` | punct |
| `http.header_value` | HeaderValue | plain |
| `http.cookie_name` | CookieName | name |
| `http.cookie_value` | CookieValue | string |
| `http.body_param_name` / `http.body_param_value` | BodyParam* | name / string |
| `http.multipart_filename` | MultipartFilename | string, underline |
| `http.blank_line` | region (head/body separator) | `control` |
| (Recast `{{name}}`, 2026-11-20) | a group member's placeholder, an editor mark (no new token) | captured: `info`, underline; not captured: `warn`, bold, underline |
| `json.key` | BodyTokenKind::JsonKey | name |
| `json.string` | JsonString | string |
| `json.number` | JsonNumber | literal |
| `json.literal` | JsonLiteral | literal, bold |
| `json.punctuation` | JsonPunctuation | punct |
| `json.invalid` | JsonInvalid | `danger`, underline |
| `markup.punctuation` | MarkupPunctuation | punct |
| `markup.tag_name` | MarkupTagName | keyword |
| `markup.attr_name` | MarkupAttrName | name |
| `markup.attr_value` | MarkupAttrValue | string |
| `markup.text` | MarkupText | plain |
| `markup.comment` | MarkupComment | comment |
| `markup.cdata` | MarkupCData | plain, italic |
| `markup.declaration` | MarkupDeclaration | comment |
| `form.name` | FormName | name |
| `form.value` | FormValue | string |
| `form.delimiter` | FormDelimiter | punct |
| `multipart.boundary` | MultipartBoundary | punct, bold |
| `part.header_name` | PartHeaderName | name |
| `part.header_separator` | PartHeaderSeparator | punct |
| `part.header_value` | PartHeaderValue | plain |
| `part.param_value` | PartParamValue | string |
| `part.body` | PartBody | plain |

Overlays are applied in this order, last wins: syntax, then `insertion`,
then `match`, then `selection`. An overlay sets bg and fg together and keeps
the syntax modifiers (bold/italic/underline), so contrast inside an overlay
is fixed and predictable.

### 3.3 Severity tokens (`[severity]`, for H1)

| Token | Colour | Badge (4 cells, always shown) |
|---|---|---|
| **[WP-01]** `severity.critical` | `critical` | `CRIT` bold; also underlined in 16 colours and `none`, so it differs from `HIGH` by shape |
| `severity.high` | `danger` | `HIGH` bold |
| `severity.medium` | `warn` | `MED ` bold |
| `severity.low` | `info` | `LOW ` |
| `severity.info` | `text_muted` | `INFO` |
| `confidence.certain` | `text`, bold | `Certain` |
| `confidence.firm` | `text` | `Firm` |
| `confidence.tentative` | `text_muted`, italic | `Tentative` |

Severity colours the badge text only, never a row background. A list
full of red rows reads as an error state. Medium uses amber `warn`,
not the orange `accent`, so a Medium issue never looks like focus.

### 3.4 Highlight tokens (`[highlight]`, B7)

The user-chosen row highlight in Proxy history (later also in Logger,
Target and Ritual results). It is drawn as a `●` glyph in the row prefix
and is **never a row background** (`proxy-history.md` §3.4). The tokens are
`highlight.red`, `.orange`, `.yellow`, `.green`, `.cyan`, `.blue`,
`.pink`, `.magenta` and `.gray`, in the conventional menu order. Values are in §6.
The dot is non-text UI, so the target is ≥ 3.0 on `bg` **and** on
`selection` (§4). In `none` colour mode every highlight is the same `●`.
`Theme::highlight` stops using colour literals (A6).

### 3.5 Diff tokens (`[diff]`) and role helpers [WP-01]

`diff.add`, `diff.remove`, `diff.change` are **backgrounds** (Scry,
Scry, Recast change marks), set in `theme.toml` under `[diff]` (`add`,
`remove`, `change`). Never a status colour. The `+ − ~` gutter carries
the meaning without colour.

Draw code asks for a role, not a colour. The role helpers on `Theme`
(pure, no allocation):

| Helper | truecolor / 256 | 16 colours | `none` |
|---|---|---|---|
| `http_status(Option<u16>)` | `http.status_1xx…5xx` (1xx muted, 2xx ok, 3xx info, 4xx warn, 5xx danger; outside 100–599 is an error = 5xx; `None` muted), always bold | same, named colours; 5xx also underlined | bold digits; 5xx also underlined |
| `http_method(&[u8])` | `GET HEAD OPTIONS TRACE` in `text`; every other method `http.method` (role.keyword) bold | same | bold for state-changing |
| `severity(Severity)` | the `severity.*` token (`None` reads as `info`) | Critical bold + underline | Critical bold + underline |
| `scope(ScopeRole)` | in `ok`, partly / out `warn`, excluded `text_disabled` (always with `●`/`○`/`×` and a word) | same | the glyph and word only |
| `diff(ChangeKind)` | `text` on `diff.*` | `diff.*` colour as fg, reverse; changed also underlined | added/removed reverse, changed underline |
| `chip(on)` | on: `key` bold reverse; off: `text_muted` | same | reverse + bold / plain |
| `status(Status)` | `ok` / `warn` / `danger` / `info` | danger also bold on a light background (warn is red there too) | plain (the glyph carries it) |
| `backdrop(Style)` | fg `border`, no bold/underline/reverse | `border` (bright black) | modifiers removed, **no SGR 2** (A-535) |

## 4. Contrast targets (WCAG 2.x ratio, truecolor)

| Pair | Target |
|---|---|
| `text` on `bg` / `surface` | ≥ 7.0 |
| `text_muted`, every syntax role, `danger` `warn` `ok` `info` `accent` on `bg` and `surface` | ≥ 4.5 |
| `text_disabled` on `bg` | ≥ 3.0 |
| **[WP-01]** `text_disabled` on `surface` | ≥ 3.0 (A-529) |
| **[WP-01]** `text` / `text_muted` on `surface_raised` | ≥ 7.0 / ≥ 4.5 |
| **[WP-01]** `text` on `diff.add` / `diff.remove` / `diff.change` | ≥ 4.5 |
| **[WP-01]** `critical` on `bg` | ≥ 4.5 |
| **[C3]** `control` on `bg` (decoration, not read) | ≥ 3.0 |
| **[C3]** `escape` on `bg` / `selection` | ≥ 4.5 / ≥ 3.0 |
| `border_focus` on `bg` (non-text UI) | ≥ 3.0 |
| `border` on `bg` | 1.8–3.0 (visible but recessive) |
| `selection_fg` / `match_fg` / `insertion_fg` on their bg; `accent_fg` on `accent` | ≥ 4.5 |
| syntax roles, `text` and `text_muted` on `selection` | ≥ 3.0 (they keep their fg inside a selection; `text_muted` is also the selected row's text in a pane K5 dims). Hex-view data bytes use `plain` (printable) and `text_muted` (non-printable), never `control`, because `control` on `selection` is below 2.2 |
| `selection` vs `bg` | ≥ 1.3 (a selected row must read as a band) |
| **[E5]** `text` / `text_muted` on `hover`; `hover` vs `bg` | ≥ 7.0 / ≥ 4.5; ≥ 1.2 |
| **[B7]** `highlight.*` on `bg` and on `selection` (glyph) | ≥ 3.0 |

**[WP-01] High-contrast palettes** replace the recessive `border` band with
their own targets, on `bg`: `text` ≥ 13.0, `text_muted` ≥ 7.0 (also on
`surface` and `selection`),
`text_disabled` ≥ 4.5, `border` ≥ 3.0, every syntax role, `escape` and every
`highlight.*` ≥ 7.0. A user theme with `inherits = "high-contrast"` is held
to the same table.

**[WP-01]** The table runs as a unit test on **every built-in palette**
(truecolor exactly, 256 within 0.5), not only on user themes.

256-colour fallbacks: same targets, with a tolerance of 0.5 (quantisation).
16-colour and `ansi`: no target, because the palette belongs to the
terminal; legibility comes from the modifiers in §5.

**[WP-01]** Measured: `text_disabled` on `surface` 3.55 (graphite, was
2.81), 3.62 (graphite-light), 3.71 (nightshade); `text` on `diff.*` ≥ 8.7
(REDESIGN §2.2 said ≥ 9.0: `diff.change` is 8.87 in graphite, 8.74 in
nightshade; the 4.5 target holds with room); high-contrast `text` on `bg`
21.0 (both), `text_disabled` 8.6 / 6.9, `border` 6.3 / 5.1.

Measured for the built-in palettes below (truecolor, WCAG formula):
- dark: `text`/`bg` 12.9; `text_muted`/`bg` 6.0; the lowest status or
  syntax colour on `surface` is `text_muted` at 5.2 (`danger` 5.4);
  `selection`/`bg` 1.73. **[E5]** `hover`/`bg` 1.31, `hover`/`surface`
  1.13; `text`/`hover` 9.9, `text_muted`/`hover` 4.6, `accent`/`hover` 5.9.
- light: `text`/`bg` 15.3; `text_muted`/`bg` 6.0; the lowest on `surface`
  is `danger` at 4.8; `accent_fg`/`accent` 7.9 (plum; ember was 6.1);
  `selection`/`bg` 1.37.
  **[E5]** `hover`/`bg` 1.27, `hover`/`surface` 1.10; `text`/`hover` 12.0,
  `text_muted`/`hover` 4.8, `accent`/`hover` 4.6.

In 256 colours the light plum `accent` (90) on `surface` (255) is 7.6 (the
old ember 130 was 4.06, inside the 0.5 tolerance).

## 5. Selection, focus and state styles

The table below is the **classic shell**. The lens shell's rows are §5.1.

| State | truecolor / 256 | 16 colours | `none` |
|---|---|---|---|
| Focused pane | thick border `border_focus`, `▸ ` and title in `accent` bold | thick border `c16(accent)`, `▸`, bold title | thick border, `▸`, bold title |
| Unfocused pane | plain border `border`, title `text` | plain border DarkGray | plain border |
| Under an overlay | all panes unfocused, fg dimmed to `border` | same | plain |
| **[WP-01]** Tutorial backdrop (`Theme::backdrop`) | fg `border`, no bold/underline/reverse | `border` | modifiers removed only; never SGR 2 (A-535) |
| **[A6]** Under a context menu | all panes unfocused (thin borders), **not** dimmed: the menu is small, anchored and transient, and the selection it acts on must stay readable | same | plain |
| Active tool tab | `accent_fg` on `accent`, bold | **[A6]** `c16(accent)` reverse video, bold (an accent block, like truecolor) | reverse, bold |
| **[A6]** Accent chip (`N new ↓` badge in Proxy history and Oracle) | as the active tool tab | as the active tool tab | as the active tool tab |
| **[B3-UI/D-UI]** Active sub-tab (Proxy views, Recast tabs, Ritual attacks) | `selection_fg` on `selection`, bold | bold, underline | bold, underline |
| Selected list row | `selection` bg, `▸` in col 0 | reverse, `▸` | reverse, `▸` |
| **[E5]** Control under the pointer | `hover` bg on its plain cells | underline | underline |
| **[E5]** Disabled menu row under the pointer | unchanged (it cannot run) | same | same |
| **[A6/E3]** Highlighted menu row | `selection_fg` on `selection`, bold, `▸` in `accent` | reverse, bold, `▸` | reverse, bold, `▸` |
| **[E3]** Disabled menu row | label and reason in `text_disabled`; the reason replaces the key label | same | reason text only (colour-free cue) |
| Selected text | `selection` bg | reverse | reverse |
| Search hit | `match_fg` on `match` | black on yellow | underline, bold |
| Insertion point | `insertion_fg` on `insertion` | **[WP-01]** reverse, underline (was black on magenta) | reverse, underline |
| **[WP-01]** Candidate insertion point (reveal) | `text`, underline (never `insertion` as fg) | underline | underline |
| Destructive button (selected) | `bg` on `danger`, bold | reverse red, bold | reverse, bold |
| Toast | level colour, bold, glyph `✓ ! ✗` | same, named colours | glyph only |

### 5.1 Lens shell state rows [U0]

For `[ui] shell = "lens"` (`shell.md` Part 1). **No new colour token**: every
row below uses tokens and helpers that exist in `crates/hexe-tui/src/theme/`
(verified 2026-11-18): `bg`, `surface`, `border`, `border_focus`, `text`,
`text_muted`, `text_disabled`, `accent`, `accent_fg`, `key` (and
`key_label()`), `danger`, `warn`, `ok`, `info`, `selection`, `selection_fg`,
`hover`; helpers `selected()`, `hovered()`, `active_tab()`,
`active_subtab()`, `accented()`, `muted()`; `theme.syntax.http_status_1xx…5xx`
and `theme.severity`. Draw code (size bar, minimap cell, rule builder) is not
a token. **Not present, and not needed:** a dedicated "rail" or "rule" token
or helper; the rule is composed from `border` / `border_focus` / `accented()`.

In **16 colours (dark)** `border`, `text_muted` and `text_disabled` all map
to bright black, so none of them may carry a meaning alone in that mode; every
row below has a glyph, a modifier or a different token as the second signal.
`surface` is `reset` in 16 colours and `none`, so the context line and status
line have **no band** there: the chip (reverse) and the `│` separators
anchor them.

| State | truecolor / 256 | 16 colours | `none` |
|---|---|---|---|
| Focused pane rule | `━` in `border_focus`, `▸ Title` bold `accent` | `━`, `▸`, bold title (`c16(accent)`) | `━`, `▸`, bold title |
| Unfocused pane rule | `─` in `border`, title `text`, meta `text_muted` | `─` bright black, title default | `─`, plain |
| Focused list: selected row | `selection_fg` on `selection`, `▸` bold `accent`, id `text` | reverse + bold, `▸` | reverse + bold, `▸` |
| Unfocused list: selected row | `selection` stays, `▸` in `text_muted` | **no reverse**, `▸` only | **no reverse**, `▸` only |
| Rail: active lens or bench item | `selection` bg, bold, `▸` (`accent` only while the rail is focused, else `text_muted`) | focused: reverse + bold + `▸`; else bold + `▸` | same as 16 |
| Rail: label, `◆`, section | `text_muted`; counts `text`, a `0` in `text_disabled`; empty state `text_disabled` | bright black / default | plain |
| Rail: proxy dot `●` | `ok` | green | `●` plain (the words `Intercept off` carry state) |
| Lens chip ` Traffic ` | `active_tab()` | reverse + bold in `c16(accent)` | reverse + bold |
| View-switch active item | `active_subtab()` (`selection_fg` on `selection`, bold) | bold + underline | bold + underline |
| View-switch inactive item | `text_muted` | default | plain |
| Context-line crumb / separator / prompt | `text` / `border` / `/` in `key` + `filter…` in `text_disabled` | same, no band | same |
| Count | `text` bold | bold | bold |
| Space menu | `surface`, top edge `━` `border_focus`, ` Space ` bold `accent`; titles `text_muted`, letters `key`, labels `text`; disabled `text_disabled` + reason | same without band; disabled shows its reason text | `━`, bold ` Space `, reason text only |
| Space menu row under the pointer | `hovered()` | underline | underline |
| Size bar | `text_disabled`; `text_muted` on the selected row | bright black; in the selected reverse row it reverses with it | plain `█▏…` (shape carries it) |
| Minimap `▀` | slice: `danger` 5xx, `warn` 4xx, else `text_muted` inside the viewport, `border` outside | `danger` / `warn` keep colour; inside the viewport `text` (default fg), outside `border` | **not drawn** (colour is its only encoding) |
| Brief fold line `+N a · b` | `+N` `text_muted` bold, names `text_disabled` | bold `+N`, names bright black | bold `+N`, names plain |
| Dashed rule `┄` (inside one pane) | `border` | bright black | plain `┄` |
| Exchange / pane `!` caveat marker (unfocused) | `warn` | yellow | `!` |
| Status code in context line / list | `http.status_Nxx` bold | named colour, bold | bold digits |

Contrast: the new pairs are all existing pairs (`text_muted` and
`text_disabled` on `bg` and `surface`, `border` on `bg`, `accent` on
`selection` for the `▸` marker, which is non-text UI at ≥ 3.0); no entry is
added to the contrast table. `accent` on `selection` is 4.4 in the dark
palette (computed from the §6.1 hex values with the §4 formula; the marker
is a pointer, not read text).

### 5.2 16 colours and `none` [WP-01]

From REDESIGN §2.2. The terminal owns the 16 hues, so legibility comes
from the pairing column; the theme's state helpers already add the
reverse, underline or bold, the views add the glyph or word.

| Role | dark terminal | light terminal | pairing that carries meaning without hue |
|---|---|---|---|
| `accent`, `border_focus` | bright cyan (was bright yellow ≈ warn) | magenta (was blue = info) | `▸` marker, heavy `━` rule, bold title |
| `warn` | yellow | red (was yellow: invisible on white) | `!` glyph or the word (`4xx` digits, `Intercept on`) |
| `danger` | bright red | red **bold** (`Theme::status`) | `✗` glyph or `ERR`/`5xx` digits, bold |
| | | **On a light 16-colour terminal `warn` (31) and `danger` (1;31) differ only by bold**, so the mandatory pairing carries them: `!` vs `✗`/`ERR`, `4xx` vs `5xx` digits (5xx also underlined by `http_status`), the word. A view that draws warn or danger without its glyph or word breaks this rule. | |
| `ok` | bright green | green | `✓` glyph or `2xx` digits |
| `info` | bright blue | blue | `i`/`→` glyph or `3xx` digits |
| `text_muted`, `text_disabled`, `border`, `control` | bright black (unchanged; Q-07) | bright black | disabled rows always carry their reason text |
| `selection`, active chip, filled button | reverse | reverse | reverse + bold, `▸` |
| `insertion` | reverse (was magenta) | reverse | hot point reverse + underline; marked `+` |
| `role.literal` | **green** (review fix; was bright cyan = accent, then cyan, which many terminals draw like bright cyan beside the accent) | cyan | numbers sit among values: green echoes `role.string` (bright green), another value, which is the least harmful near-collision; blue would echo `info`/3xx and `role.name` (keys) |
| `severity.*` | critical bright magenta bold + underline · high bright red bold · medium yellow / red (= `warn`) · low = `info` · info = `text_muted` | same | the badge word (`CRIT HIGH MED LOW INFO`) |
| `diff.*` | add green · remove red · change yellow / red, fg + reverse | same | `+ − ~` gutter |

**`none`** (`NO_COLOR`, `[ui] color = "none"`): no colour at all, every
role is `reset`, and **no SGR 2 (DIM) anywhere** (A-535; unit-tested over
every helper, and the `__none` captures carry no colour code).

| Meaning | `none` form |
|---|---|
| focused pane | heavy `━` rule + `▸ Title` bold |
| selected row (focused list) | reverse + bold + `▸`; unfocused list: `▸` only |
| active chip / tab / view | reverse + bold |
| hover | underline |
| status / severity / scope | the glyph or word only (`✓ ! ✗`, `4xx`, `HIGH`, `● in scope`) |
| search hit | underline + bold |
| insertion point | reverse + underline (hot), underline (candidate) |
| diff | `+ − ~` gutter (and reverse / underline from `Theme::diff`) |
| minimap, size bar | not drawn (they are colour-only encodings) |
| backdrop under a modal | nothing (no dim, no SGR 2) |

## 6. Built-in palettes

`c16` values are named ANSI colours. "bright" is the 8–15 range.

**[WP-01]** Changes in the 16-colour column (REDESIGN §2.2, A-531, A-532,
A-534, A-541): `accent`/`border_focus` bright cyan on dark (was bright
yellow, ≈ `warn`) and magenta on light (was blue = `info`); light `warn`
and `escape` red (yellow on white vanishes); `insertion`/`insertion_fg`
reverse in both; `role.literal` and `highlight.cyan` cyan on dark (bright
cyan is the accent now). New tokens: `surface_raised` reset, `critical`
bright magenta, `diff.add` green, `diff.remove` red, `diff.change` yellow
(dark) / red (light).

### 6.1 `graphite` (default; alias `dark`)

| Token | hex | c256 | c16 |
|---|---|---|---|
| `bg` | `#16181d` | 234 | reset |
| `surface` | `#22252c` | 235 | reset |
| `border` | `#4a505c` | 239 | bright black |
| `border_focus` | `#ff8c42` | 209 | bright cyan **[WP-01]** |
| `text` | `#d8dce3` | 253 | reset |
| `text_muted` | `#8f96a3` | 246 | bright black |
| `text_disabled` | `#737a86` **[WP-01]** (was `#636a76` · 242, 2.81 on `surface`) | 244 | bright black |
| `accent` | `#ff8c42` | 209 | bright cyan **[WP-01]** |
| `accent_fg` | `#16181d` | 234 | (reverse) |
| `key` | `#d8dce3` bold | 253 bold | reset, bold |
| `danger` | `#f47067` | 203 | bright red |
| `warn` | `#e8b339` | 179 | yellow |
| `ok` | `#5fb86c` | 71 | bright green |
| `info` | `#6cb6ff` | 75 | bright blue |
| `selection` | `#33415a` | 238 | (reverse) |
| `selection_fg` | `#d8dce3` | 253 | (reverse) |
| **[E5]** `hover` | `#2a2e37` | 236 | (underline) |
| `match` / `match_fg` | `#5c4b00` / `#d8dce3` | 58 / 253 | yellow / black |
| `insertion` / `insertion_fg` | `#4d2e12` / `#d8dce3` | 52 / 253 | (reverse) **[WP-01]** |
| `control` | `#636a76` | 242 | bright black |
| `escape` | = `warn`, underline | 179 | yellow, underline |
| role `name` | `#6cb6ff` | 75 | bright blue |
| role `keyword` | `#dcbdfb` | 183 | bright magenta |
| role `string` | `#8ddb8c` | 114 | bright green |
| role `literal` | `#56d4dd` | 80 | cyan **[WP-01]** |
| **[WP-01]** `surface_raised` | `#2b2f38` | 236 | reset |
| **[WP-01]** `critical` | `#ff5f87` | 204 | bright magenta |
| **[WP-01]** `diff.add` / `.remove` / `.change` (bg) | `#1f3a28` / `#46232a` / `#3d3518` | 22 / 52 / 58 (pinned hue cells) | green / red / yellow |

**[B7]** Highlights, dark (contrast on `bg` / on `selection`):

| Token | hex | c256 | c16 | on bg / sel |
|---|---|---|---|---|
| `highlight.red` | = `danger` `#f47067` | 203 | bright red | 6.2 / 3.6 |
| `highlight.orange` | `#f0883e` | 208 | yellow | 7.0 / 4.1 |
| `highlight.yellow` | = `warn` `#e8b339` | 179 | bright yellow | 9.3 / 5.4 |
| `highlight.green` | = `ok` `#5fb86c` | 71 | bright green | 7.2 / 4.2 |
| `highlight.cyan` | `#56d4dd` | 80 | cyan **[WP-01]** | 10.0 / 5.8 |
| `highlight.blue` | = `info` `#6cb6ff` | 75 | bright blue | 8.3 / 4.8 |
| `highlight.pink` | `#f69dc8` | 218 | bright magenta | 8.9 / 5.2 |
| `highlight.magenta` | `#d787d7` (was the lavender `#dcbdfb`, too close to pink) | 176 | magenta | 7.1 / 4.1 |
| `highlight.gray` | = `text_muted` `#8f96a3` | 246 | bright black | 6.0 / 3.5 |

Note: `text_muted` moves from `#8a919e` to `#8f96a3`, so it stays ≥ 4.5 on
`surface` (5.2). `danger` moves from `#e5534b` (4.1 on `surface`) to
`#f47067`.

### 6.2 `graphite-light` (alias `light`)

**[2026-11-28, user decision]** The light palettes' accent is **plum**
(`#7d2a9a` · 90: 7.6 on `bg`, 6.6 on `surface`, 5.5 on `selection`; white
on it 7.9). Ember (`#b03a0a`) sat on top of `danger` on white (ΔE 0.045 in
OKLab); plum stands ≥ 0.10 from `danger`, `warn`, `info`, `ok`, `critical`
and `role.keyword` (unit-tested). The keyword role moves to berry
(`#a3175f` · 125) and `critical` to `#7a0019` · 88 so neither sits next
to plum. The dark palettes keep ember; 16 colours keep magenta. The user
can choose another accent (§6.7).

| Token | hex | c256 | c16 |
|---|---|---|---|
| `bg` | `#fbfbfc` | 231 | reset |
| `surface` | `#e8ebf0` | 255 | reset |
| `border` | `#a9b0bb` | 249 | bright black |
| `border_focus` | `#7d2a9a` plum **[2026-11-28]** (was ember `#b03a0a` · 130) | 90 | magenta **[WP-01]** |
| `text` | `#1f2328` | 235 | reset |
| `text_muted` | `#59616e` | 241 | bright black |
| `text_disabled` | `#737a86` **[WP-01]** (was `#868d98` · 246) | 244 | bright black |
| `accent` | `#7d2a9a` plum **[2026-11-28]** (was ember `#b03a0a` · 130) | 90 | magenta **[WP-01]** |
| `accent_fg` | `#ffffff` | 231 | (reverse) |
| `key` | `#1f2328` bold | 235 bold | reset, bold |
| `danger` | `#c4291c` | 160 | red |
| `warn` | `#8a5a00` | 94 | red **[WP-01]** |
| `ok` | `#17702f` | 22 | green |
| `info` | `#0b62c4` | 26 | blue |
| `selection` | `#c8daf4` | 189 | (reverse) |
| `selection_fg` | `#1f2328` | 235 | (reverse) |
| **[E5]** `hover` | `#dde1e8` | 254 | (underline) |
| `match` / `match_fg` | `#ffe17a` / `#1f2328` | 222 / 235 | yellow / black |
| `insertion` / `insertion_fg` | `#ffd6ad` / `#1f2328` | 223 / 235 | (reverse) **[WP-01]** |
| `control` | `#868d98` **[C3]** | 246 | bright black |
| `escape` | = `warn`, underline | 94 | red, underline **[WP-01]** |
| role `name` | `#0b5cad` | 25 | blue |
| role `keyword` | `#a3175f` berry **[2026-11-28]** (was the purple `#7a3fc2` · 97, beside plum) | 125 | magenta |
| role `string` | `#17702f` | 22 | green |
| role `literal` | `#0a6f78` | 24 | cyan |
| **[WP-01]** `surface_raised` | `#dde1e8` | 254 | reset |
| **[WP-01]** `critical` | `#7a0019` **[2026-11-28]** (was `#a3124a`, ≈ the berry keyword) | 88 | bright magenta |
| **[WP-01]** `diff.add` / `.remove` / `.change` (bg) | `#d9f2df` / `#f8dade` / `#f6ecc8` | 194 / 224 / 230 | green / red / red |

**[C3]** light `control` moves from `#8c939e` (2.99 on `bg`) to `#868d98`
(3.24).

**[A6]** light `text_disabled` makes the same move, from `#8c939e` (2.99 on
`bg`, below its 3.0 target; caught by the A6 contrast test) to `#868d98`.

**[B7]** Highlights, light (contrast on `bg` / on `selection`):

| Token | hex | c256 | c16 | on bg / sel |
|---|---|---|---|---|
| `highlight.red` | = `danger` `#c4291c` | 160 | red | 5.5 / 4.0 |
| `highlight.orange` | `#b35200` | 166 | yellow | 4.9 / 3.6 |
| `highlight.yellow` | `#8a6700` | 94 | yellow | 5.1 / 3.7 |
| `highlight.green` | = `ok` `#17702f` | 22 | green | 6.0 / 4.4 |
| `highlight.cyan` | `#0a6f78` | 24 | cyan | 5.7 / 4.2 |
| `highlight.blue` | = `info` `#0b62c4` | 26 | blue | 5.7 / 4.2 |
| `highlight.pink` | `#c2407f` | 162 | magenta | 4.7 / 3.4 |
| `highlight.magenta` | `#9a3fb5` | 133 | magenta | 5.4 / 3.9 |
| `highlight.gray` | = `text_muted` `#59616e` | 241 | bright black | 6.0 / 4.4 |

In 16 colours some highlights share a colour (orange and yellow, pink and
magenta). The terminal has only 6 hues, so this is accepted.

On a light background in 16 colours, the accent is magenta (**[WP-01]**,
was blue, which `info` already uses), not yellow, because yellow on white
is unreadable in most palettes; for the same reason light `warn` is red.

### 6.3 `nightshade` [WP-01]

The witch-themed palette: a violet-cast graphite (the night), the same
ember-orange accent as the only accent (the fire under the cauldron),
status colours unchanged so meaning never moves between themes. Dark base
(the dark 16-colour column). Tokens not listed are as `graphite`
(accent, `danger`, `warn`, `ok`, `critical`, `match`, `insertion`, `diff.*`,
every syntax role, highlight and `escape`).

| Token | hex | c256 |
|---|---|---|
| `bg`, `accent_fg` | `#141219` | 233 |
| `surface` | `#1e1b25` | 234 |
| `surface_raised`, `hover` | `#282432` | 235 |
| `border` | `#4c4659` | 239 |
| `text`, `key`, `selection_fg` | `#ddd8e6` | 253 |
| `text_muted` | `#9a92aa` | 247 |
| `text_disabled` | `#7a7289` | 244 |
| `control` | `#6a6378` | 242 |
| `info` (and `highlight.blue`) | `#7fb8ff` | 111 |
| `selection` | `#3a3152` | 237 |

### 6.4 `high-contrast` [WP-01]

On black, dark base. Text 21:1, disabled 8.6:1, borders 6.3:1 by design
(outside the recessive band; §4 high-contrast table). `text_muted` is
≥ 7:1 on `bg`, `surface` and `selection` (13.9 / 12.6 / 8.2). Syntax roles and
highlights keep the graphite values, which are already ≥ 7:1 on black
(lowest: `highlight.orange` 8.3), except where graphite shares a status
colour: `role.name` follows `info`, `highlight.yellow` and `escape` follow
`warn`, so no graphite status hex survives (unit-tested). Text drawn in
`border`/`control` (decoration, hex offsets) is 6.3:1 here: that is a view
using decoration for text, not `text_muted`.

| Token | hex | c256 |
|---|---|---|
| `bg`, `accent_fg` | `#000000` | 16 |
| `surface` | `#101010` | 233 |
| `surface_raised` | `#1c1c1c` | 234 |
| `border`, `control` | `#8c8c8c` | 245 |
| `border_focus`, `accent` | `#ffa14a` | 215 |
| `text`, `key`, `selection_fg` | `#ffffff` | 231 |
| `text_muted` | `#d2d2d2` | 252 |
| `text_disabled` | `#a6a6a6` | 248 |
| `danger` (and `highlight.red`) | `#ff7070` | 203 |
| `warn`, `escape`, `highlight.yellow` | `#ffd24d` | 221 (review fix: `highlight.yellow` was graphite's `#e8b339`) |
| `ok` | `#63e67f` | 78 |
| `info`, role `name` | `#80c8ff` | 117 (review fix: role `name` was graphite's `#6cb6ff` = graphite `info`) |
| `critical` | `#ff7aa8` | 211 |
| `selection` | `#143366` | **18** (review fix; REDESIGN `#1e4b8f` · 24 put `text_muted` at 5.7:1 on it; now 8.2) |
| `hover` | `#262626` | 235 |
| `match` | `#5c4b00` | 58 |
| `insertion` | `#5a3300` | 58 |
| `diff.add` / `.remove` / `.change` | `#0f3d1c` / `#4d1418` / `#423400` | 22 / 52 / 58 |

### 6.5 `high-contrast-light` [WP-01]

On white, light base. The light syntax roles and highlights are darkened
to ≥ 7:1 on white (and ≥ 3:1 on `selection`), chosen here:

| Token | hex | c256 | on white |
|---|---|---|---|
| `bg`, `accent_fg` | `#ffffff` | 231 | |
| `surface` | `#f0f0f0` | 255 | |
| `surface_raised` | `#e2e2e2` | 254 | |
| `border`, `control` | `#6e6e6e` | 242 | 5.1 (decoration; not for text) |
| `border_focus`, `accent` | `#5e1a78` plum **[2026-11-28]** (was `#9c3300` · 130) | 54 | 11.1 (7.5 on `selection`) |
| `text`, `key`, `selection_fg` | `#000000` | 16 | 21.0 |
| `text_muted` | `#303030` | 236 | |
| `text_disabled` | `#5a5a5a` | 240 | 6.9 |
| `danger` (and `highlight.red`) | `#a80000` | 124 | 7.9 |
| `warn`, `escape`, `highlight.yellow` | `#575700` (review fix: olive; REDESIGN `#6b4200` was a third red-brown beside `accent` and `danger`) | 58 | 7.6 |
| `ok` (and `highlight.green`) | `#005a1e` | 22 | 8.5 |
| `info` (and `highlight.blue`) | `#0042a8` | **19** (REDESIGN said 25, which is 6.4:1) | 9.0 |
| `critical` | `#6e0014` **[2026-11-28]** (was `#8a0036`) | 52 | 12.6 |
| `selection` | `#bcd6ff` | 153 | |
| `hover` | `#e6e6e6` | 254 | |
| `match` | `#ffe066` | 221 | |
| `insertion` | `#ffcf99` | 222 | |
| `diff.add` / `.remove` / `.change` | `#cdeed6` / `#f6cfd3` / `#f2e4b0` | 194 / 224 / 223 | |
| role `name` (`azure`) | `#09529b` | 24 | 7.8 |
| role `keyword` (`purple`) | `#8a1050` darker berry **[2026-11-28]** (was `#6a35a8`, beside plum) | 89 | 9.3 (6.3 on `selection`) |
| role `string` (`mint`) | `#146329` | 22 | 7.4 |
| role `literal` / `highlight.cyan` (`cyan`) | `#085f67` | 23 | 7.4 |
| `highlight.orange` (`tangerine`) | `#7a3400` | 52 | 9.1 |
| `highlight.pink` (`pink`) | `#8f2f5d` | 89 | 7.7 |
| `highlight.magenta` (`magenta`) | `#752f89` | 90 | 8.3 |

### 6.6 `ansi`

The `c16` column of `dark` or `light` (chosen by the background probe),
with `bg = "terminal"` allowed. Use it for `TERM=linux`, serial consoles
and users who want the terminal's own scheme.

### 6.7 The user's accent (`[ui] accent`) [2026-11-28]

```toml
[ui]
accent = "default"   # default | ember | plum | berry | indigo | teal | moss | "#rrggbb"
```

`default` is the palette's own (ember on the dark palettes, plum on the
light ones). A preset has a dark and a light value, each meeting the
accent targets in every built-in palette as it is (`accent` on `bg` and
`surface` ≥ 4.5, on `selection` ≥ 3.0; `accent_fg` on it ≥ 4.5;
unit-tested, 256 within 0.5):

| Preset | dark palettes | c256 | light palettes | c256 |
|---|---|---|---|---|
| `ember` | `#ff8c42` | 209 | `#b03a0a` | 130 |
| `plum` | `#c792ea` | 176 | `#7d2a9a` | 90 |
| `berry` | `#f07aae` | 211 | `#b01d63` | 125 |
| `indigo` | `#a89bff` | 141 | `#4b3cc4` | 62 |
| `teal` | `#3cc7b4` | 79 | `#006b63` | 23 |
| `moss` | `#b5c454` | 149 | `#5c6c00` | 58 |

- **A custom `#rrggbb`** keeps its hue and chroma; its OKLab lightness is
  stepped (0.01 a step: lighter on a dark palette, darker on a light one,
  chroma reduced only to stay in sRGB) until the targets pass. Already
  passing, it is used as it is. The colours card says `adjusted to #… for
  this palette`. Deterministic; any input is safe (a bad value is a
  config warning and means `default`).
- **256 colours:** the nearest index that still meets the targets within
  the 0.5 tolerance. **16 colours and `none`:** the palette's own `c16`
  mapping is kept: the terminal's own colours are used.
- `accent` and `border_focus` both take it; `accent_fg` stays the
  palette's unless it no longer reads (≥ 4.5), then black or white.
- **Near a status colour** (ΔE < 0.06 to `danger`, `warn`, `ok` or `info`
  of the palette, e.g. ember on graphite-light): allowed, with a theme
  warning (`[ui] accent `…` is close to `danger` …`) and a muted line on
  the colours card.
- **Precedence:** an explicit `accent` / `border_focus` in `theme.toml`
  wins for that token (a `[palette] orange` override, the accent swatch,
  wins for both), then `[ui] accent`, then the palette default.
- Hot-reloaded like every `[ui]` key; Settings › Display row `Accent`; the
  first start's **Your colours** card (`onboarding.md` §7) and
  `theme.choose` set palette and accent together.

## 7. `theme.toml` shape

```toml
inherits = "graphite"        # auto | graphite | graphite-light | nightshade
                             # | high-contrast | high-contrast-light | ansi
                             # (dark / light are aliases)

[palette]
orange = "#ff8c42"
ink    = "#16181d"

[ui]
accent       = "orange"
border_focus = "orange"
bg           = { hex = "#101216", c256 = 233, c16 = "reset" }

[syntax]
"json.key" = "#79c0ff"
"http.method" = { hex = "#dcbdfb", bold = true }

[severity]
high = "danger"              # may name another token
critical = { hex = "#ff5f87", bold = true }   # [WP-01]

[diff]                       # [WP-01] add, remove, change (backgrounds)
add = "#1f3a28"
```

Unknown tokens produce a warning toast and are ignored. A bad value keeps
the inherited one (same policy as A5 config). The theme hot-reloads like
the other config files.

## 8. Tests A6 must add

- Every built-in theme × {truecolor, 256}: assert the §4 targets for every
  listed pair (a table-driven unit test over the tokens).
- Snapshot the Proxy and Recast screens with `color = "none"`, and assert
  that focus, the active tab and the selected palette row can be told apart
  in the cell symbols and modifiers.
- Round trip: a user theme with only `inherits` equals the built-in theme.

## 9. A6 sign-off review (at `3a7a646`)

Checked: `theme/` (tokens, palettes, detect, file, contrast table test),
the probe (`terminal/probe.rs`), the styled, 16-colour and no-colour
snapshots (testkit shell, Proxy history 100×30, Recast response 100×30,
Oracle table 80×24, quit dialog), and the status bar against
`shell.md` §4.

Decisions:
1. Probe cap 1 s with replayed type-ahead: **accepted** (§2). First paint
   never waits, so 1 s is an input delay only on a terminal that answers
   nothing, and a shorter cap would leak late OSC 11 replies as keys.
2. `theme = "<file stem>"`: **dropped from v1** (§2).
3. `NO_COLOR` when empty: **rejected**. Follow no-color.org: set and
   non-empty (§2). Request 2.
4. Light `text_disabled` `#868d98`: **accepted** (§6.2, 3.24 on `bg`).
5. 16 colours: the active tool tab is `c16(accent)` in reverse video,
   bold: **accepted** (§5). The Proxy view strip, as built, uses the
   sub-tab style (bold, underline; c16 snapshot row 2 `13-25 text bu`),
   which is right. Only the `N new` badges use the active-tab style, as
   accent chips (§5).

Verified: tokens are semantic only; contrast targets are a table test;
`none` keeps focus (thick border, `▸`), active tab (reverse, bold),
selected row (reverse, `▸`) and sub-tab (bold, underline) apart; toast
glyphs `✓ ! ✗`; Error 8 s; the `key` token in hints and empty states.

Requests:
1. **Fix now.** `shell.md` §4 hint rule 5 (widened at the B7/B3-UI/D-UI
   sign-off and folded into A6) is not built: the left segment shrinks
   only before the *first* hint drops. Give way in this order: `› Pane`,
   then `N in history`, then the listener, then tool hints from the lowest
   priority up. Evidence: Proxy › Intercept at 80×24 drops `^D drop`
   while `› Intercept` shows; HTTP history at 100×30 drops `^R Recast`
   and at 120×40 drops `^T intercept` while `› HTTP history`, the
   listener and `20 in history` show; Proxy › Request at 100×30 drops
   `M-I Ritual`; Recast › Request at 100×30 drops `M-. next tab`.
   Update those snapshots and add one test per give-way step.
2. **Fix now.** `TermEnv::from_env`: `NO_COLOR` counts only when
   non-empty (`var_os(..).is_some_and(|v| !v.is_empty())`), with a test,
   and the CONFIG.md wording.
3. **Fold into J1.** Help overlay: note that `NO_COLOR` or
   `[ui] color = "none"` is in effect, so a user wondering where the
   colours went has an answer.

## 10. A6 fix-round re-check (at `bd98f8d`)

Fix commit `8cef100`. Checked: `ui/status_bar.rs`, the give-way tests in
`ui/tests.rs` (one per step, plus unseen Oracle hits and "pane
stays when dropping it gains nothing"), every changed status row in the
Proxy, Intercept, Recast, Oracle, Ritual and `ui` snapshots at
80×24, 100×30 and 120×40, `theme/detect.rs`, `terminal/sgr.rs` and
`tests/pty_color.rs`.

1. Request 1 (give-way order): **done.** The evidence rows from §9 now
   hold every tool hint: Intercept 80×24 `^Space forward · ^D drop`, HTTP
   history 120×40 keeps `^T intercept` (count and `› HTTP history` gave
   way, the listener stays), Recast 100×30 keeps `M-. next tab` and
   `^N new tab`.
   **Refinement accepted:** the row gives way only as far as that shows
   more hints. When even the barest row cannot hold them all, the
   richest row showing as many hints wins (`› Pane` stays at 80×24 in
   Ritual Results when dropping it gains nothing). Recorded in
   `shell.md` §4 rule 5.
   **Decided: the listener outranks `M-M menu`.** As built `M-M menu`
   counts as a tool hint, so HTTP history at 120×40 drops the listener
   and the count to fit it as soon as a row is selected
   (`history_message_120x40`), and shows the listener again when no row
   is (`history_table_120x40`, no menu row enabled). The listener
   blinks with the selection. The middle segment is state and must not
   change with what is selected or focused. `M-M menu` is the
   same generic affordance in every pane, and right-click, `?` and the
   palette all reach it; the listener is the one fact a user needs to
   point a browser at hexe. So `M-M menu`, like `^Q quit`, is not a
   tool hint for rule 5: it takes only the room left once the left and
   middle segments are settled. Folded (request 4 below), not blocking.
2. Request 2 (`NO_COLOR` non-empty): **done**, with a test and the
   CONFIG.md wording. Also built: an explicit `[ui] color` beats
   `NO_COLOR` (QA-36) and 16-colour SGR rewriting (QA-32), both in §2.
3. Request 3 (help notes `NO_COLOR`): still **J1**.
4. **Fold into J1** (status-bar touch): `is_tool_hint` excludes
   `M-M menu`; `M-M menu` stays before `^Q quit` in the leftover room.
   Snapshot: `history_message_120x40` shows `127.0.0.1:8080` and no
   `M-M menu`.

**UX SIGN-OFF [A6]**

## 11. Eye candy (`[ui] eyecandy`) [eyecandy]

On by default since 0.4.1 (user decision 2026-12-22); `eyecandy = false`
turns it off. A few short effects play over the finished frame. They are the one exception to "no decorative motion"
(`hexe-tui-design` §6), so they follow the restraint principle hard:

- **Visual only.** A post-pass after the pure render (rule 4) changes
  the drawn buffer; never bytes, state, the hit map or the semantic tree.
  The effects change cell styles; only things that open and close (§11.3)
  move symbols too. Every effect ends on exactly the plain frame.
- **Short and rare.** At most 400 ms. One effect per change per frame; new Traffic rows fade at most
  one per 120 ms (the newest), at most 8 effects alive.
- **One colour.** Effects use `accent` (fades and pulses start from it,
  or from `accent` mixed 35 % into `bg`) and the surface they sit on
  (`bg`, `surface`) for sweeps and fades: no new tokens, and a theme
  override reaches them.
- **Never in the way.** A flood of traffic fades nothing: after 4 new
  rows without a pause of 1 s no row fades until traffic pauses, so a
  flood draws as often as with eye candy off. A terminal that is slow to
  take frames (two frames in a row with an effect in them over 45 ms: a
  thin SSH line) drops the effects and gets none for 20 s; input goes
  first. Measured 2026-12-22 (release build, 100×30, a local
  origin through the proxy as fast as curl sends, about 145 requests a
  second for 15 s): 1.18 ms of CPU per request with eye candy on and
  with it off; idle 0.1 % of a core either way.
- **Cheap.** The loop wakes at 30 fps (60 for §11.3) only while an effect runs; off, or
  with nothing alive, it is exactly as without eye candy. The post-pass
  is budgeted at < 1 ms at 200×60 (measured by a test).
- **Degrade.** Truecolor: full. 256 colours: full, the in-between colours
  mapped to the nearest xterm-256 index. 16 colours: one step,
  bold for the first half of the effect, then plain. `none`: nothing. Under 60×16: none.
  `[ui] reduced_motion = true` or `NO_MOTION` / `HEXE_NO_MOTION` /
  `REDUCED_MOTION` set and non-empty: off.

| Effect | Trigger | Where | Look |
|---|---|---|---|
| New row | the proxy history grows | the newest Traffic row | text and band fade from `accent` (400 ms) |
| Oracle hit | an unseen interaction | its row, the rail's Signals tab | pulse to `accent` and back (400 ms) |
| Held | intercept holds one more | top bar Held, rail Held tab | pulse (400 ms) |
| Glint [F15] | a new scanner finding (active or passive) | the top bar's lower edge | one light with a short tail runs once from the far side to the findings entry and fades there (400 ms) |
| Toast | a new toast | the toast | sweeps in from the right (250 ms); fades into `surface` in its last 300 ms |
| Focus | focus moves to another pane or comes back from an overlay (not from an entry window, §11.3: the user never left) | its rule (header) row | sweeps in left to right (300 ms) |
| Lens switch | another lens or tool | the body | sweeps in left to right (250 ms) |
| Open and close | the left panel or a quick menu opens or closes | the panel and the view beside it; the menu | it slides or rolls (320 ms, 220 ms), §11.3 |
| Tab shift | the selection of a view's tab list moved (Recast's tab list, `recast.md` §H.6) | the newly selected row | fades from the accent (240 ms); never on arriving in the view |
| Tag added [TAGS] | the tags window saves a tag on one request | the tag on its row and on the exchange's line | stamped on: the text comes up left to right on the curve of the panels and menus (210 ms of the 300), each cell lit in the accent as it lands, then it settles (300 ms) |
| | several requests at once | their tags | one glow of the ground, all together (300 ms) |
| | either | its entry in the left panel's `Tags` group | one pulse (300 ms), as soon as the panel lists it |
| Tag picked [TAGS] | a click or `Enter` on a tag in the left panel, once the list has narrowed | the rows it found | the ground glows and settles, the text stays as it is (300 ms) |

**Tags.** The effect belongs to the user's own act: traffic that comes in, a
tag taken off, a rename or a tag typed into the filter play nothing. A tag that
does not show within a second (its row is filtered out, the panel is shut) is
dropped, not played later.

**The glint [TOPBAR, F15].** Decided by the user: "the panel with the glint for new
findings". It tells nothing on its own; the count and the notification do.
- Trigger: the newest finding's number moved on and the user has not seen it. A
  project opened with old findings plays nothing. Several at once are one
  glint; at most one every 2 seconds, and one that falls into the gap is
  dropped, not queued, so nothing wakes the app later.
- Path: the panel's last row, from the side farther from the findings entry
  to that entry (`[ui.bars]` may have moved it; hidden, there is no glint).
  300 ms of run, easing out, then 100 ms of fading in place.
- Look: the band's half row takes `accent` (up to 90 %). On a one-row bar the
  background takes at most 28 % and the underline the full accent, so the
  entries stay readable. Only cells of the bare panel are lit: hover, menus
  and dialogs over it are left alone.
- 16 colours and `none`: no run; the 12 cells at the entry are bold for 200 ms.

Settings › Display has "Eye candy" and "Reduced motion" (`Field(Bool)`);
the palette has *Toggle eye candy* (`{ui.eyecandy.toggle}`, no default
chord, session only). GIFs of each effect: `scripts/eyecandy-gif.py`.

Tests and captures draw plain frames: in a test `[ui] eyecandy` takes
effect only inside `eyecandy::with_config_effects` (a snapshot must not
hold the middle of a fade); the docs' screenshots turn it off.

### 11.1 The start sign and its way out [START-SIGN]

The startup prompt's sign (`docs/ux/projects.md` §12) is its own thing:
it does not depend on `[ui] eyecandy`, only on reduced motion, colour
and the screen's size. Its palette (`theme/sign.rs`) is derived from
`accent` and `bg`, so a theme override reaches it. When a project opens,
the prompt's last frame fades into the shell over 360 ms
(`eyecandy/outro.rs`): a post-pass like the effects above, with
truecolor or 256 colours, not with reduced motion, and dropped on a slow
terminal like them.

Tutorial checklist: none (a look; no step, tour, tip or practice task
teaches it).

### 11.3 Things that open and close [PANEL-MOTION]

Asked for by the user (2026-12-30: "smooth animations … when for example
opening the side panel"). One motion (`eyecandy/motion.rs`) for every
surface that opens and closes; a surface joins by being a `Thing`, saying
where it is drawn (`HitMap::opens`) and when it is open.

| Thing | Way | Time |
|---|---|---|
| Left panel | slides in from the left edge; the view beside it gives way | 320 ms |
| Go menu, Mode menu | rolls down from its top edge | 220 ms |
| Space menu | rolls up from the status line | 220 ms |
| Entry windows: tags, note, rename a tag | roll down from their top edge, as the Go menu | 220 ms |

- **It moves characters.** Until it is over a cell may show another cell's
  symbol. The state, the tree and the hit map are the new ones from the
  first frame: keys and clicks act on the new layout and never wait.
- **The panel.** Its cells travel with its edge, and so does the view, in
  both layouts at once: text both have (the list's left columns) stays
  readable all the way; other text sinks into its ground before the new
  text rises, so two texts never mix. What is alike at the right end stands
  still. The edge turns part of the way to `accent` while it moves.
- **A menu.** Its rows stand still and its far edge moves over them; the
  screen under it is dimmed at once, as without the motion.
- **The curve** (user, 2026-12-30: "make the sliding smoother by not being
  linear"): `cubic-bezier(0.3, 0, 0.1, 1)`: a short soft start, a quick
  middle, a long landing; no overshoot.
- **60 frames a second** while a thing moves (the other effects stay at 30):
  at 30 a panel crosses 5 to 9 columns a frame and no curve shows. Two frames
  in a row that take over 12 ms: 30 for the next 20 s.
- **Whole cells.** The edge steps from cell to cell; text near it comes up
  from its ground. Steps of a third of a cell (`▏│▕`, `▔━▁`) were tried and
  left out: they are thinner than the lines, so the edge flickered in kitty.
- **Turning round.** A frame depends only on how far the thing is open and
  the two plain frames. Toggled half way, it goes back from where it is,
  without the soft start (that would look like a stop), and in less time.
- **At once, without a motion:** 16 colours and `none`; eye candy off;
  reduced motion; under 60×16; a slow terminal (as above); a drag of the
  panel's edge; a panel toggled as a tip goes; the panel under an overlay,
  a view's own dialog, Scry or the tutorial; a menu that gives way to one of
  those; every menu in the tutorial; everything while jump mode's labels are
  up; a resize.
  A window that confirms, sends traffic, changes scope or deletes never
  moves; nor does the delete step of a tag or the two questions of a note (clear, discard).
- **Entry windows** (user decision 2026-12-30; before, no dialog moved). A
  small window in which the user only types or picks something opens like a
  menu, and takes the keys from the first frame. A window opts in with
  `Overlay::is_entry` and by recording its place (`HitMap::opens`).
- **Pictures** stand in their new place from the first frame. Their cells are
  neither moved nor drawn over, so no protocol leaves pieces behind.
- **Cost.** 0.6 ms a frame at 200×60, copy of the last frame included
  (release build, 2026-12-30); the limit is 1 ms, and the test
  `a_frame_of_a_motion_is_cheap` holds it there.

Tutorial checklist: none.
