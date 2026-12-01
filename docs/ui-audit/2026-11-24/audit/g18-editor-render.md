# Group 18: editor widget, render view, external editor (tag `a18`)

Binary `hexe-before` 0.2.0, lens shell. Live instances `a18-h` (`--temp`, proxy 23851, hostile origin 23852, image origin 23853) and `a18-n` (`--example`, `NO_COLOR=1`, `[editors] default = "sed -i s/Accept/Xccept/ {file}"`); both stopped. Paths are relative to `crates/hexe-tui/src/` unless they start with `hexe-core/`. Captures are under `captures/before/`.

## Summary

1. Hostile bytes are handled well: every escape, C1 byte, bidi override, zero-width character and invalid UTF-8 byte is visible text in raw, hex and render views; 0 OSC in all 107 `.ansi` files of the group; the app stays at about 20 ms per key on a 20 000-character line and a 3 MiB body.
2. The largest gap is functional: there is no way to search inside a message. `Alt+/`, `F3` do nothing, `/` toasts `Read-only message`, `Ctrl+F` toasts `Nothing intercepted`.
3. The hex view is half hidden at 80x24 and its ASCII column is never reachable while wrap is on, because the horizontal scroll is forced to 0. The render view's hex dump has the same clipping with no marker at all.
4. `View: hex/brief/raw` always acts on the request pane, the response has no hex switch, and the editor's context menu lacks undo, redo, view switch and external editor.
5. The external-editor hand-off works and restores the terminal. 16 findings: 4 major, 9 minor, 3 polish; 14 fix now, 2 need an owner decision.

## Works well, leave alone

- The escape model in the editor: `\x1b[31;1mRED BOLD\x1b[0m normal`, `\x1b]0;HEXE-AUDIT-TITLE-PWNED\x07`, `\x9b31m`, `\x0d`, `\x08`, `\u{202e}`, `\u{200b}`, `\u{feff}`, `\u{ad}`, tab as `»`, bad UTF-8 as `\xff\xfe` (`editor-widget/120x40__hostile-ansi-raw.txt`, `…wide-raw.txt`, `…badutf-raw.txt`; reproduced live).
- Speed: on `/long` and `/huge`, `Down`, `PageDown`, `End`, `Ctrl+End`, `Ctrl+Home`, `Alt+Z`, `Ctrl+A`, `Ctrl+C` each repainted within 19–22 ms (10 ms polling), RSS 64 MB.
- Selection without colour: `NO_COLOR` draws the selection in reverse video (`editor-widget/120x40__a18-nocolor-selection.ansi`: `^[[7mHost^[[0m`), and the status row says `2:5 · 4 B sel`. The caret is the real terminal cursor.
- Copy toasts: `Copied selection · via terminal (OSC 52)`, `! Copied · non-UTF-8 bytes became U+FFFD`, `✓ Copied 928 ch (as shown)` in the render view. The OSC 52 cap (`osc52_max_bytes = 100000`, `clipboard.rs:331`) is enforced and announced.
- External editor: `Ctrl+E` in Recast ran `sed`, the screen came back complete, alt screen and SGR mouse were still on, a click placed the caret, the changed line carries a `▎` gutter mark, the tab shows `•`, toast `✓ Applied edit from sed`, and `Ctrl+Z` undoes it as one step (`external-editor/120x40__a18-after-sed-edit.txt`). On a read-only message `Ctrl+E` toasts `Read-only message`.
- Context-menu rows that give their reason (`Cut  read-only`, `Copy  nothing selected`, `Fix Content-Length  length matches`), and `✓ Line wrap` / `✓ Line numbers` rows that give the mouse both toggles.
- The render view's `── Links (shown, never followed) ──` block and the `truncated · 256 KiB of 3.0 MiB` header.

## GLOBAL-01 pin-down (not a new finding)

Measured by stepping the caret over line 9 of `/wide` (status column after each `Right`) and by asking tmux 3.5a for the cursor column after printing each sequence.

| Sequence | hexe editor cells | tmux 3.5a draws | Note |
|---|---|---|---|
| `👍` U+1F44D | 2 | 2 | agree |
| `🏽` U+1F3FD alone | 2 | 2 | agree |
| `👍🏽` | 2 + 2 = **4** | **2** | hexe is 2 cells ahead for the rest of the row |
| `🇩` one regional indicator | **1** | **2** | hexe is 1 cell behind |
| `🇩🇪` | 1 + 1 = 2 | 2 | agree |
| `🇩🇪🇯🇵` | 4 | **2** (tmux fuses all four) | hexe is 2 ahead in tmux; terminals that segment graphemes draw 4 |
| `🏳` U+1F3F3, `❤`, `✈` (VS escaped) | 1 | 1 | agree |
| ZWJ family, VS16, combining marks | escaped as `\u{…}` | n/a | never drawn raw |

- Code path: every code point is its own glyph with the width of the single `char` (`hexe-core/src/http/display.rs:273`, `c.width()` from unicode-width 0.2.3; `is_hidden_char` at `:152-160` lets both classes through because their width is 1 or 2). The editor then writes each glyph separately at its computed column (`editor/render.rs:46-67`, `set_stringn` per glyph), so the terminal receives `👍` and `🏽` as two adjacent cells and fuses them.
- The render view measures whole strings (ratatui `Span`), so the same body is laid out differently there: `👍🏽 ❤` with one space in `render-view/120x40__hostile-wide-render.txt`, `👍🏽   ❤` with three in `editor-widget/120x40__hostile-wide-raw.txt` live. Tabs also differ: `»` in the editor, plain spaces in the render view.
- A fix that escapes U+1F3FB–1F3FF after a base and every regional indicator in `is_hidden_char` covers both views and the one-line labels. Escaping only "the second flag letter" still leaves the lone-indicator disagreement in the table.

## Findings

### EDITOR-01  No search inside a message
- Severity: major
- Screen: editor-widget, render-view   Sizes: all
- Evidence: live, response of `/ansi` focused: `Alt+/` and `F3` leave the screen unchanged; `/` gives `Read-only message`; `Ctrl+F` gives `Nothing intercepted` (it is `proxy.forward`). No find action, handler or binding exists: `editor/handle.rs:171-200` has none, `editor/mod.rs:161` only defines the overlay kind `A search hit`, `assets/keymap.default.toml:1144` and `docs/ux/keybindings.md:570` reserve `f3` and `alt+/` for it. What exists instead: the Traffic list filter (which finds rows, not the place in a body), canary hits, and `Selection ▸ Pipe to shell…` with `grep`.
- Skill: Choose the Layout from the Work ("Read logs or events": searchable retained data); Input, Focus, and Editing (contextual help shows no way to do a basic action)
- Change: a find bar on the focused message pane (editor and rendered text): type a term, matches are highlighted with the existing `match` style, the status row shows `3 of 17`, next and previous step through them, `Esc` closes it and keeps the caret on the last match.
- Acceptance: response of `/ansi` focused, open find, type `MARKER`, confirm: status row shows `1 of 5`, the caret is on line 8, next moves to line 9. Works in a read-only editor and in the render view.
- Bucket: needs owner decision. Options: (a) build it on the reserved `alt+/` and `f3`/`shift+f3`; (b) build it with a context-menu row and a palette action only, chord chosen later; (c) leave. Recommend (b) now, since the chord is the owner's, and also decide what `Ctrl+F` should say inside an editor.
- Files: `editor/mod.rs`, `editor/handle.rs`, `render_view/mod.rs`, `action.rs`, `assets/keymap.default.toml`
- Verified by: live run

### EDITOR-02  Hex view shows half of each row at 80x24 and the caret leaves the screen
- Severity: major
- Screen: editor-widget   Sizes: 80x24, 120x40 (200x60 not checked for the ASCII column)
- Evidence: `editor-widget/80x24__a18-hex-end-caret-offscreen.txt`:
  ```
    1 00000000  47 45 54 20 2f 77 69 64  ›│  1 HTTP/1.1 200 OK
    2 00000010  2e 31 0d 0a 48 6f 73 74  ›│  2 Content-Type: text/plain; charset=u
   3/12 │ Intercept off  1:16        ^R recast · Esc back · ^P palette · M-; menu
  ```
  After `End` the caret is at byte 16 and the view has not moved. Only toggling wrap off (`Alt+Z`) scrolls: `…__a18-hex-after-wrap-toggle.txt` shows `‹45 54 20 2f 77 69 64  65 20 48 54 ›`; at 120x40 that is also the only way to see the ASCII column (`‹54 20 2f … |GET /wide ›`). Cause: `editor/mod.rs:1270-1271` sets `hcol = 0` whenever `opts.wrap` is on, although hex rows never wrap. Same for binary response bodies (`editor-widget/80x24__hostile-binary-hex.txt`).
- Skill: Responsive Behavior ("Keep the selected item visible"; "Clamp scrolling")
- Change: in a hex row the view follows the caret sideways regardless of the wrap setting; under about 78 text columns the dump uses 8 bytes per row so offset, hex and ASCII all fit.
- Acceptance: 80x24, request focused, `View: hex`, `End`: the caret cell is on screen and the row shows bytes 9–16; at 120x40 the `|GET /wide …|` column is visible without touching `Alt+Z`.
- Bucket: fix now
- Files: `editor/mod.rs`, `editor/layout.rs`
- Verified by: live run

### EDITOR-03  `View: hex/brief/raw` changes the request while the response is focused; the response has no hex switch
- Severity: major
- Screen: editor-widget   Sizes: all
- Evidence: live at 120x40, `▸ Response` focused, palette `View: hex`: the left pane became `1 00000000  47 45 54 20 2f 77 69 64 …›` and the response stayed text with chips `raw  render` only. `tools/proxy/mod.rs:1246,1551` routes the action without looking at the focused pane. A text response can be seen as hex only through the render view when it happens to contain control bytes (RENDER-01).
- Skill: Input, Focus, and Editing (actions follow focus); CONV-22 (response hex reachable by no input)
- Change: the three view actions apply to the focused message pane; the response rule gets a `hex` chip next to `raw  render`.
- Acceptance: response of `/wide` focused, palette `View: hex`: the response shows `00000000  48 54 54 50 …` and the request is unchanged.
- Bucket: fix now
- Files: `tools/proxy/mod.rs`, `tools/proxy/peek.rs`, `render_view/draw.rs` (chips)
- Verified by: live run

### RENDER-01  A text body with one control byte renders as a hex dump cut at the pane edge with no marker
- Severity: major
- Screen: render-view   Sizes: 80x24, 120x40
- Evidence: `render-view/80x24__hostile-ansi-render.txt`:
  ```
  │Other · Decoded body
  │00000000  70 6c 61 69 6e 20 6c 69  6e 6
  │00000010  65 0d 0a 1b 5b 33 31 3b  31 6
  ```
  The row ends inside a byte, there is no `›`, no ASCII column and no sideways scroll (`render_view/mod.rs:317-323` scrolls rows only; `render_view/draw.rs:188-190` keeps a tabular line as one clipped row). `/badutf` is the same at 120x40 (`…120x40__hostile-badutf-render.txt`: `… f0 28 8c 2`). Clean text (`/wide`, `/long`, `/json`, `/huge`) is shown as text under the same `Other · Decoded body` label.
- Skill: Responsive Behavior; Terminal Capability Policy (untrusted strings: the escaped text form already exists and is more useful here)
- Change: a `text/*` body is shown as escaped text (`\x1b[31;1mRED BOLD…`) like the raw view. A real hex dump fits the pane (8 bytes per row when narrow) or ends in `›`.
- Acceptance: `/ansi`, response, `Alt+R` at 80x24: the pane shows `\x1b[31;1mRED BOLD\x1b[0m normal`; `/binary` rows end in a whole byte or `›`.
- Bucket: fix now
- Files: `render_view/draw.rs`, `hexe-core/src/render/` (decoded-body renderer)
- Verified by: capture, and live run for the scroll keys

### EDITOR-04  `Space` and every printable key in a read-only message only toast `Read-only message`
- Severity: minor
- Screen: editor-widget, render-view   Sizes: all
- Evidence: live, response focused: `Space` → `Read-only message`; in the render view `j`, `Right` and `Space` give the same toast although nothing there is a message editor. The Space menu needs `Alt+;` (`M-; menu` in the footer). `editor/mod.rs:215`.
- Skill: Input, Focus, and Editing › Text fields (printable keys belong to text fields; a read-only pane is not one)
- Change: in a pane that cannot take text, the keys that are free do what they do on lists (Space menu, `/` find once EDITOR-01 exists, `j/k` scroll).
- Acceptance: response focused, `Space`: the Space menu opens; the footer reads `Space menu`.
- Bucket: needs owner decision. Options: (a) read-only editors and the render view take the list bindings for Space, `/`, `j k g G`; (b) only Space; (c) keep, and make the toast name the way out (`Read-only · Ctrl+R edits it in Recast`). Recommend (a); (c) is the fix-now fallback.
- Files: `keymap/mod.rs` (text-entry stop), `editor/handle.rs`, `render_view/mod.rs`
- Verified by: live run

### EDITOR-05  The editor menu has no undo, redo, view switch or external editor
- Severity: minor
- Screen: editor-widget   Sizes: all
- Evidence: `editor-widget/80x24__a18-recast-editor-menu.txt` and the scrolled second page (live): rows are Cast, Send to…, Quick Cast, Selection ▸, Cut, Copy, Paste, Select all, Expand selection, Convert, Insert Oracle payload, Copy URL/curl/HTTP, Line wrap, Line numbers. `editor.undo`, `editor.redo`, `editor.external`, `view.*` are absent, so the mouse cannot undo (keymap.md §8 lists it as a candidate gap).
- Skill: Input, Focus, and Editing › Mouse support; CONV-22
- Change: the menu of an editable message has `Undo`, `Redo` (with `nothing to undo` as the reason when empty) and `Open in external editor…`; every message menu has a `View ▸` row.
- Acceptance: Recast request, type `x`, `Alt+M`: a row `Undo  Ctrl+Z` is present and removes the `x`.
- Bucket: fix now
- Files: `editor/mod.rs` (menu rows), `tools/recast.rs`, `tools/proxy/mod.rs`
- Verified by: live run

### EDITOR-06  The message menu is titled `Pivot · request #N` and pages at 80x24
- Severity: minor
- Screen: editor-widget   Sizes: 80x24 (paging), all (title)
- Evidence: `editor-widget/120x40__a18-response-menu.txt`: `┏ Pivot · request #8 ━━━` over a menu opened in the response editor; `editor-widget/80x24__a18-recast-editor-menu.txt`: `┗━━━ ▾ 7 more ┛` hides `Copy URL`, `Copy as curl command`, `Copy as HTTP request`, `Line wrap`, `Line numbers`. In Recast the menu also offers `Send to Recast  Ctrl+R`.
- Skill: Visual Hierarchy and Accessibility (meaningful labels); CONV-20 (local-fix ruling: title names the thing acted on, own rows visible without scrolling)
- Change: title `request #8 · response`; at 24 rows the editing rows come first and the Send group folds into one `Send to ▸` row so nothing pages.
- Acceptance: 80x24, Recast request, `Alt+M`: no `▾ N more`; `Line wrap` is visible.
- Bucket: fix now
- Files: `menu.rs`, `editor/mod.rs`, `tools/proxy/mod.rs`
- Verified by: live run

### EDITOR-07  A 3 MiB body: `Select all` and copy take the first 256 KiB without saying so
- Severity: minor
- Screen: editor-widget   Sizes: all
- Evidence: live on `/huge`: `Ctrl+A` → `261:666 · 262144 B sel   Showing first 256 KiB of…`, `Ctrl+C` → `! Copied to hexe only · too big for OSC 52`. The truncation note is in the status row only while the pane is focused and is cut as soon as a selection exists; the body ends at `…45678` with nothing after it; unfocused, the only cue is `Response !`. The toast does not say the copy is partial or how to get the bytes out of hexe (`clipboard.rs:165-168`).
- Skill: State and Async Work (do not drop data silently); CONV-04
- Change: the last row of a truncated body reads `… 2.7 MiB more not shown`; the copy toast says `Copied first 256 KiB to hexe only`.
- Acceptance: `/huge`, response, `Ctrl+End`: the last visible row is that note. `Ctrl+A`, `Ctrl+C`: the toast contains `first 256 KiB`.
- Bucket: fix now
- Files: `editor/render.rs`, `clipboard.rs`, `tools/proxy/mod.rs`
- Verified by: live run

### EDITOR-08  The caveat is a bare `!`, and its text is cut before the fact it reports
- Severity: minor
- Screen: editor-widget   Sizes: 80x24, 120x40
- Evidence: live `/ansi`: unfocused title `─ Response ! · 537 B · 0 ms ─`; focused, the mark is gone and the status row reads `1:1   Content-Type says Text, body looks like…`. `tools/mod.rs:2179-2185`, `editor/status.rs:452-457`. With a selection it shrinks to `Content-Type says Text, body l…`.
- Skill: Visual Hierarchy and Accessibility (status paired with text); CONV-19 (local-fix ruling: give `Response !` a text)
- Change: the status text leads with the finding (`Looks binary · Content-Type says text`) and gives way after the caret, not before its last word; hovering or focusing the `!` shows the same text.
- Acceptance: 120x40, `/ansi` response focused: the status row shows the whole caveat.
- Bucket: fix now
- Files: `editor/status.rs`, `tools/border.rs`
- Verified by: live run

### EDITOR-09  Brief view: `Select all: not available yet`, and no caret
- Severity: minor
- Screen: editor-widget   Sizes: all
- Evidence: live, `View: brief`, `Ctrl+A` → `Select all: not available yet` (`app.rs:3961`); the status row shows no caret; `Shift+Right` selects nothing. Copy works and takes the folded text (`tools/proxy/mod.rs:1250-1258`).
- Skill: Input, Focus, and Editing (an offered action that does nothing); CONV-17
- Change: the toast says what to do (`Brief view has no selection · raw view selects text`), or `Ctrl+A` selects the shown text.
- Acceptance: brief view, `Ctrl+A`: no `not available yet`.
- Bucket: fix now
- Files: `tools/proxy/brief.rs`, `app.rs`
- Verified by: live run

### RENDER-02  Render view scrolling is fixed keys that help does not list, and there is no position cue
- Severity: minor
- Screen: render-view   Sizes: all
- Evidence: `render_view/mod.rs:317-323` (Up, Down, PgUp, PgDn, Home, End, unmodified only). Footer in render mode: `^R recast · ^G go to · F8 mode · M-R raw · M-N/F6 renderer · ^P palette · M-; menu` (`render-view/120x40__hostile-long-render.txt`), no scroll hint. After `PageDown` on `/wide` nothing shows how far down the view is; the status row has no caret or `N of M`.
- Skill: Input, Focus, and Editing (footer and contextual help); CONV-14
- Change: help's "Here" group lists the scroll keys; the header or rule shows `↓ N more` / `↑ N above`.
- Acceptance: `/long` in render view, `PageDown`: a `↑ N above` cue is on screen; `?` lists `Scroll` rows for the render view.
- Bucket: fix now
- Files: `render_view/mod.rs`, `render_view/draw.rs`, `help/`
- Verified by: live run and capture

### RENDER-03  A failed render prints a Rust debug value cut at `critical…`
- Severity: minor
- Screen: render-view   Sizes: 80x24, 120x40
- Evidence: `render-view/120x40__hostile-binary-render.txt`:
  ```
  │⚠ Image failed: image is corrupt or cut short: Format e
  │decoding Png: ChunkType { type: \u{4}\u{5}\u{6}\u{7},
  │critical…
  ```
- Skill: Visual Hierarchy and Accessibility (meaningful labels); CONV-04, CONV-19 (`!` instead of `⚠`)
- Change: one sentence in user terms (`! Image failed · not a valid PNG`), then the next step (`Alt+N shows the bytes`); decoder detail goes to the log.
- Acceptance: `/binary`, `Alt+R`: no `{`, no `ChunkType`, no line ending in `…` inside a word.
- Bucket: fix now
- Files: `render_view/draw.rs`, `render_view/mod.rs` (`note_lines`), `hexe-core/src/render/`
- Verified by: capture

### RENDER-04  The render header is clipped without a mark and names its category `Other`
- Severity: minor
- Screen: render-view   Sizes: 80x24
- Evidence: `render-view/80x24__html-text.txt`: `│HTML · HTML text ▸ · Alt+N / F6 s` (the word `source` is cut); `Other · Decoded body` for `text/plain`, JS and JSON (`render-view/120x40__js-or-text.txt`); toast `Only Decoded body can show other here` (`render_view/mod.rs:722`). The chips `raw  render` do not say which renderer is on.
- Skill: Responsive Behavior; Visual Hierarchy and Accessibility (labels); CONV-04
- Change: the header gives way in whole parts (`HTML · HTML text ▸`), the category for text is `Text`, the toast reads `Text has one renderer here`.
- Acceptance: 80x24 `/` response, `Alt+R`: header row ends at a word boundary or in `…`.
- Bucket: fix now
- Files: `render_view/draw.rs`, `render_view/mod.rs`
- Verified by: capture

### EDITOR-10  A very long wrapped line gives no cue of where you are in it
- Severity: polish
- Screen: editor-widget   Sizes: all
- Evidence: `editor-widget/80x24__hostile-long-raw.txt` (21 rows of `h`, one line number); live, `End` on that line gives `3:5009` and `Home` `3:1`, both in about 20 ms, so the caret and cost are fine. Only the column number tells the position.
- Skill: Responsive Behavior; CONV-14 (local-fix ruling)
- Change: when one logical line fills the pane, the rule shows `↑ N above · ↓ N more` in rows.
- Acceptance: `/long` response, `PageDown`: the cue is on the pane.
- Bucket: fix now
- Files: `editor/render.rs`, `tools/border.rs`
- Verified by: live run

### EDITOR-11  Read-only is announced only from 200 columns
- Severity: polish
- Screen: editor-widget   Sizes: 80x24, 120x40
- Evidence: `editor-widget/200x60__focus-response-raw.txt` status `Ln 1, Col 1 · 0/914 B   read-only · HTML · utf-8 · CRLF`; at 120x40 and 80x24 the status is `1:1` and the first sign is the toast after a key.
- Skill: Visual Hierarchy and Accessibility (state shown before the action)
- Change: `read-only` is the last status part to give way, or the caret is drawn differently in a read-only pane.
- Acceptance: 120x40, response focused: the status row contains `read-only`.
- Bucket: fix now
- Files: `editor/status.rs`
- Verified by: capture

### RENDER-05  Wrapping splits an escape in two
- Severity: polish
- Screen: render-view   Sizes: 120x40 (any width where an escape meets the edge)
- Evidence: `render-view/120x40__hostile-wide-render.txt` rows 9–10: `…\u{33d}\u{34f}\u` then `{334}\u{319}\u{324} n\u{303}`. `render_view/draw.rs:191-229` breaks per character. The editor keeps escapes whole.
- Skill: Terminal Capability Policy ("Truncate only at grapheme boundaries")
- Change: an escape is one unit for wrapping.
- Acceptance: the capture above has no row ending in `\u` or `\x`.
- Bucket: fix now
- Files: `render_view/draw.rs`
- Verified by: capture and live run

## Noticed, left alone

- `Ctrl+F` inside an opened exchange is `proxy.forward` and toasts `Nothing intercepted` (group 3; relevant to EDITOR-01's chord decision).
- The first-use tip strip swallows `Esc`, and the same `Esc` also leaves the exchange (CONV-18; cost me a mis-navigation).
- Hex view status `1:16` counts bytes in the row while text rows count display columns (`9:93` on the emoji line); undocumented but harmless.
- Response title changes between `Response · 3 MiB · 5 ms` and `Response · 200 OK · 3 MiB · 5 ms` depending on mode and focus (group 3).
- `Expand selection  Ctrl+Shift+↑` is the chord shown in the menu while `Alt+↑` is the one tmux delivers (group 2 / keymap labels).

## Could not verify

- 16-colour selection live (relied on `conventions.md` §1.2: same `reverse_states` path as `NO_COLOR`, which I did check).
- Width behaviour on kitty, WezTerm, foot or a real xterm; only tmux 3.5a was measured.
- External editor that fails, is missing, exits non-zero, writes over 32 MiB or leaves the screen dirty; `No external editor configured · see CONFIG.md` with the default `builtin`.
- Chromium and PDF renderers, the `Rendering with …` state, real graphics protocols.
- `ctrl+shift` chords; redraw cost over SSH.
- Whether `Alt+L` toggles line numbers on the 3 MiB response (my check was inconclusive; it works on small messages per `editor-widget/120x40__request-no-linenumbers.txt`).

## Extra captures taken

- `editor-widget/80x24__a18-hex-end-caret-offscreen`
- `editor-widget/80x24__a18-hex-after-wrap-toggle`
- `editor-widget/80x24__a18-recast-editor-menu`
- `editor-widget/120x40__a18-response-menu`
- `editor-widget/120x40__a18-nocolor-selection`
- `external-editor/120x40__a18-after-sed-edit`
