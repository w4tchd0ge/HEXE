# Message editor spec (C3)

Owner: ux-engineer. Status: **C3 signed off at `5c7e4f9`** after the
rework in `1139e78` (first review at `fef300b`; requests 1–7 verified in
§10, 8–14 stay folded). This file records the editor as built plus the review
decisions. Shared rules live in `interaction.md`, `shell.md` and
`theme.md`. Hosts are Proxy (B3 intercept, B7 history), Recast (D1) and
Ritual (F1).

## 1. What it is

A byte-exact editor for one HTTP message. Raw bytes are authoritative.
The screen is a view: CRLF shows as one line break, and nothing is fixed up
behind the user's back (Content-Length is C5). The widget draws no border or
title. The host pane owns focus, border and title (`shell.md` §3).

```
  1 POST /api/login HTTP/1.1                 ← gutter: line numbers, text_muted;
  2 Host: shop.example                          the caret line is `text` when focused
  3 Content-Type: application/json
  4
  5 {"user":"alice","pass":"x\u{202e}y"}     ← escape token (warn, underline)
Ln 5, Col 12 · 89/131 B   <hint>        JSON · utf-8 · CRLF
└ position (muted)        └ caveat (warn)    detection (muted) ┘
```

## 2. Bindings (decision 2)

`[editor]` is a text-entry context: typing keys stop here, chords fall
through to `[recast]`/`[proxy]` and `[global]`.

| Action id | Title (palette, help) | Default | Notes |
|---|---|---|---|
| `editor.undo` | Undo edit | `Ctrl+Z` | Typing is grouped. Raw mode clears ISIG, so it never suspends. |
| `editor.redo` | Redo edit | `Ctrl+Y`, `Ctrl+Shift+Z` (kitty) | Legacy terminals deliver Ctrl+Shift+Z as Ctrl+Z, which **undoes**. Help says so (§9 #11). |
| `editor.expand_selection` | **Expand selection** | `Alt+↑` | Token → region → line → message (E1 ladder). |
| `editor.shrink_selection` | Shrink selection | `Alt+↓` | Steps back down the same ladder. |
| `editor.select_all` | Select all | `Ctrl+A` | Under GNU screen or a tmux `C-a` prefix it never arrives. Use the palette or `Ctrl+Home`, `Ctrl+Shift+End`. |
| `editor.toggle_wrap` | **Toggle line wrap** | `Alt+Z` | Same key as VS Code. |
| `editor.toggle_line_numbers` | Toggle line numbers | `Alt+L` | |
| `editor.copy` | Copy selection | `Ctrl+C` | `interaction.md` §3.6. |
| `editor.external` | Open in external editor | (C4) | |

Built-in caret keys are not rebindable and not Actions: arrows, Home/End,
PgUp/PgDn, `Ctrl+←/→` (word), `Ctrl+Home/End`, `Ctrl+↑/↓` (scroll without
moving the caret), and `Shift+` any of these to select. Help lists them in a
static "Editor (built-in)" group (§9 #11). macOS takes `Ctrl+↑/↓` for
Mission Control. The wheel and PgUp/PgDn cover scrolling there.

**Decision.** The bindings stand.
- The axes are consistent: `Alt+←/→` is Recast history and `Alt+↑/↓`
  is selection level, so the arrows never collide.
- All of them are legacy-deliverable except Ctrl+Shift+Z, which has
  Ctrl+Y listed first.
- Alt+letter as a *primary* binding (Z, L) is a documented deviation from
  `interaction.md` §3.3 ("alt is the alternate namespace"). Editor toggles
  have no conventional or Ctrl precedent to mirror, and Alt+Z is the established
  editor chord. The macOS Option-as-Meta note applies.

**Titles (decision 1).** Use `Expand selection` (it matches the action id,
VS Code and the E1 wording) and `Toggle line wrap`. Wrap breaks at cell
boundaries, not words, so "word wrap" would be wrong. It also pairs with
`Toggle line numbers`. Update the fuzzy-match snapshot.

## 3. Mouse

As built, per `interaction.md` §6: click places the caret, drag selects,
double-click selects a token (E1 widens it), triple-click selects a line,
wheel scrolls the hovered editor 3 lines, Shift+wheel or a horizontal wheel
scrolls sideways when wrap is off. Right-click is E3. Expand, shrink and
the two toggles reach the mouse through the context menu (§9 #12) and the
palette.

## 4. Display of bytes (decision 3)

| Bytes | Shown as | Token |
|---|---|---|
| printable char (incl. CJK and emoji, 2 cells) | itself | syntax |
| tab | `»` in the first cell, then blanks to the tab stop | `control` (marker) |
| C0 controls, DEL, lone CR, invalid UTF-8 (per byte) | `\xNN` | `escape` |
| C1, zero-width, bidi, BOM, LS/PS, tag chars, combining marks, ZWJ, anything not 1 or 2 cells wide | `\u{XXXX}` | `escape` |

**Decision: escape stays the default. Grapheme clusters are not drawn
raw.** ZWJ emoji sequences (`👨\u{200d}👩`) and combining accents
(`e\u{301}`) remain escaped, for three reasons:
1. **Safety.** A combining mark or ZWJ can hide or merge characters, and
   bidi controls can reorder what the eye sees. Keeping `é` (U+00E9) and
   `e`+U+0301 apart is exactly the difference a tester has to see.
2. **Correctness.** Terminals disagree on cluster widths (a ZWJ family is
   2, 4 or 6 cells depending on the emulator). Drawing raw clusters would
   desync the caret, hit-testing and selection from the bytes.
3. **One byte, one glyph.** Escapes keep the core's 1:1 byte ↔ glyph map.

Precomposed characters render normally, so ordinary accented text and
plain emoji read fine. There is no "render graphemes" setting in v1.
Revisit if users ask.

**Readability changes (fix now).**
- Escapes were drawn in `control` (3.3:1, and 1.9:1 inside a selection),
  and a literal `\x41` in a JSON string differed from a real escape only
  by colour. The new `escape` token is `warn` fg plus underline. It reads
  at ≥ 4.5, and the underline is the colour-free cue (`theme.md` §3.1).
- Tabs were invisible: `X-Tab:\ta` looked like spaces. Header whitespace
  is attack surface (`Transfer-Encoding:\tchunked`), so the first cell of a
  tab shows `»` (`control`). `»` has neutral East Asian width, so it is one
  cell everywhere.

Caret readout (fold into E1): with the caret on an escape, the status
position segment appends `· U+202E` or `· 0xFF`.

## 5. Wrap and clipping (part of decision 4)

- **Wrap on** (character wrap at the text width): continuation rows have a
  blank gutter. That is the cue when line numbers are on. With line
  numbers off there is no cue, and that is accepted (the user chose the
  minimal view).
- **Wrap off** (default): a line that continues past the right edge shows
  `›` in its last visible cell. When scrolled right, the first cell shows
  `‹`. Both use `control`, are not buttons (no accent, `theme.md` §1), and
  the cell still maps to its byte for clicks. Today a truncated header is
  silently cut (see the wrap snapshot), which hides the tail of a long
  Cookie or URL.

## 6. Status row (decision 4)

Three segments on the widget's last row, gap ≥ 3 cells (once vim mode has
been on in the session, a mode chip leads the left one: `editor-vim.md` §7):

| Segment | Content | Style |
|---|---|---|
| Left: position | `Ln 7, Col 12 · 52/168 B` then `· 20 B selected`. Ln/Col are 1-based; the byte offset is 0-based, to match hex-view offsets. | `text_muted` |
| Middle: caveat (0 or 1) | Why the view differs from a plain read (§7). | `warn` |
| Right: detection | `[read-only ·] Kind[ (coding)][ (chunked)] · charset · line endings` | `text_muted`. `LF` and `mixed CRLF/LF` in `warn` (an HTTP head should be CRLF) |

Charset labels are lower-cased. Invalid UTF-8 reads `non-UTF-8`, not
`bytes`.

**Narrowing order** (as built the caveat drops first, which is backwards):
1. Drop `CRLF` (an `LF` or `mixed` ending is never dropped).
2. Shorten the position to `7:12 · 52/168 B · 20 B sel`.
3. Drop the charset, then the kind.
4. Drop `read-only` (the refusal toast still explains a blocked edit;
   *E6 review, interaction §12 request 3: whole parts go, never cut
   mid-word*).
5. Truncate the caveat with `…`, keeping at least 12 cells. Drop it only
   when even that does not fit.
6. With a selection, shorten the position to `7:12 · 20 B sel`.
7. The position is never dropped.

The row is shown only when the widget is ≥ 6 rows tall. In a 5-row pane at
80×24 every row is content. **Host rule (D1, B3):** a bordered host sets
`show_status = false` and draws `EditorStatus` in its pane's bottom border:
position on the left, then the caveat, detection on the right, in the same
tokens. That returns the row at every size and matches the title in the
top border.

## 7. Body views and caveat copy (decision 5)

Copy rule: `What · consequence`, ≤ 40 cells, sentence case, and only paths
that exist today. "Decode it in Transmuter" fails that rule twice: Transmuter has
no UI yet, and G2 has no gzip, deflate, br or zstd transform.

| Body | View | Caveat |
|---|---|---|
| Binary kind | hex, read-only | `Binary body · read-only hex view` |
| Content-Encoding not identity (gzip, br, …) | **hex, read-only** (was: text full of escapes) | `gzip body · hex view, not decompressed` (`gzip+br body · …`) |
| Chunked, not encoded | text, not highlighted | `Chunked body · framing shown as-is` |
| Larger than the tokenizer limit | text, not highlighted | `Body over 1 MiB · not highlighted` (KiB below 1 MiB) |
| UTF-16/32 | text, not highlighted | `UTF-16/32 body · not highlighted` |
| Content-Type disagrees with the sniffed kind | text, highlighted as sniffed | `Content-Type says JSON, body looks like HTML` |

This settles the C2+ follow-up "text/plain-serving-JSON mismatch
prominence": the mismatch caveat in `warn` is enough. It needs no badge or
toast.

A "decompressed view" (read-only, opt-in) is a later item. When it lands,
the encoded caveat gains a key: `gzip body · M-D decompressed view`.
**Decided at the G2 review (`transmuter.md` §8.1):** bind that key in the
tool contexts that show HTTP bodies, never in `[editor]` (innermost), or
it would shadow Transmuter's `Alt+D` *Decode as*. Hex editing, when it
comes, is an editor item too (Transmuter's hex view is the editor's).

**Hex layout** (`hexdump -C` style, as built):

```
00000000  89 50 4e 47 0d 0a 1a 0a  00 00 00 0d 49 48 44 52 |.PNG........IHDR|
```

- Offsets are relative to the body start, in 8 hex digits (`control`).
- Two 8-byte groups. The ASCII rail is between `|` marks in `control`.
- Printable bytes are `plain` and non-printables `text_muted` (was
  `control`, which disappears inside a selection). The ASCII column shows
  `.` for non-printables.
- Both columns map clicks to the byte.

This needs 77 cells plus the gutter. At 80×24 a side-by-side Recast pane
is about 38 wide. Fold into D1: bytes per row adapt to the text width
(16 → 8 → 4, one group per 8), and the offset column shrinks to 4 digits
when the body is under 64 KiB.

## 8. Tab key (decision 7)

Tab stays the focus key (`interaction.md` §7). One exception for a single
widget would break the universal focus model, and users press Tab
to move between panes. Pasting a tab works today through bracketed paste.

Typing a tab is only part of the need. A lone CR, a NUL or any raw byte
cannot be typed either, and those matter more for smuggling and injection
tests. **Decision: one action covers all of them.**
`editor.insert_bytes`, *Insert raw bytes*, `Alt+V` ("verbatim"),
in the palette. It opens a one-line `[text_input]` prompt that accepts
`\t \r \n \0 \xNN` and hex pairs (`0d 0a`), and inserts the bytes at the
caret as one undo group. We did not use `Ctrl+V` + key (vim's quoted
insert), because E2 will want `Ctrl+V` for paste. Fold into C5.

## 9. Review result

**UX CHANGES REQUESTED [C3]**

Fix in C3 now (all seven done in `1139e78`, verified in §10):
1. Palette titles: `Expand selection`, `Toggle line wrap` (§2). Update the
   palette snapshot.
2. New `escape` syntax token (`warn` fg + underline) for `\xNN` and
   `\u{…}` in the text view. `control` becomes decoration only (§4,
   `theme.md` §3.1).
3. Hex view: data bytes are `plain` (printable) or `text_muted`
   (non-printable). Offsets and `|` stay `control` (§7).
4. Visible tabs: `»` in `control` in the first cell of a tab (§4).
5. Wrap-off clip markers `›` and `‹` in `control` (§5). Add a snapshot.
6. Status row: the narrowing order of §6 (caveat outranks detection),
   `non-UTF-8` instead of `bytes`, lower-case charset, `LF` and `mixed`
   in `warn`, `read-only` once and never dropped, row only at ≥ 6 rows.
   Add a snapshot at 38 columns.
7. Content-encoded bodies use the read-only hex view. Use the caveat copy
   in §7 (no Transmuter reference, no `Binary` repeated, `MiB` above 1024 KiB).

Fold into later items:
8. **D1** (and B3 intercept): bordered hosts draw `EditorStatus` in the
   bottom border with `show_status = false` (§6). When a selection exists,
   the pane's status-bar hints lead with `M-Up expand`. *Status at
   `5c7e4f9`: `EditorStatus::line()` exists. Intercept hand-rolls its
   border and drops the position. Recast still draws the row inside
   the panes. Both are re-requested in `intercept.md` §12 #3 and
   `recast.md` §12 #2.*
9. **D1** → now **E1**: adaptive hex row width 16/8/4 and a 4-digit
   offset under 64 KiB (§7). Not built in D1, so it moves to E1.
   *E1–E3 review (`3a7a646`): not built (`layout.rs` is fixed at 16).
   Moves to **C5**.*
10. **E1**: caret-on-escape readout `· U+202E` or `· 0xFF` in the
    position segment (§4). *Not built at `3a7a646`; moves to **C5**.*
11. **J1**: a help group "Editor (built-in)" listing the non-rebindable
    caret keys. Notes: legacy Ctrl+Shift+Z arrives as Ctrl+Z (undo); a
    `C-a` tmux or screen prefix eats Ctrl+A; macOS takes Ctrl+↑/↓.
12. **E3**: the editor context menu includes Expand selection, Select all,
    Toggle line wrap and Toggle line numbers. *Done at `3a7a646`
    (`menu::editor_entries`; toggles carry `✓`).*
13. **C5**: `editor.insert_bytes` *Insert raw bytes* on `Alt+V` (§8).
14. **A6**: light `control` `#868d98`. The `role::*` constants in
    `theme.rs` still carry pre-A6 values (e.g. `danger #e5534b`) and must
    come from the palette. *Done at `3a7a646` (palette-driven; no
    literal left).*

## 10. Re-review of the C3 rework (`1139e78`, at `5c7e4f9`)

Checked against the snapshots (`snapshot_wrap_off_clip_markers`,
`snapshot_status_row_narrow`, `snapshot_binary_hex_view`,
`snapshot_line_numbers_off_and_escapes`), `status.rs`, `action.rs`, and the
live editor in Recast and Intercept (pty, 80×24).

| # | Request | Result |
|---|---|---|
| 1 | Titles `Expand selection`, `Toggle line wrap` | done (`action.rs`) |
| 2 | `escape` token (warn + underline) for `\xNN`, `\u{…}` | done (`escape u` spans) |
| 3 | Hex data bytes `plain`/`text_muted`; offsets and rails `control` | done |
| 4 | `»` tab marker in `control` | done (`X-Tab:» a»  b`) |
| 5 | Wrap-off clip markers `›` / `‹` + snapshot | done. A wide char that does not fit leaves one blank before `›`, which is correct. |
| 6 | Status narrowing order, `non-UTF-8`, lower-case charset, `LF`/`mixed` in warn, `read-only` once and never dropped, row only at ≥ 6 rows, 38/40-column snapshot | done (`Chunked body…` kept at 12+ cells, detection dropped first) |
| 7 | Content-encoded bodies: read-only hex view, caveat copy | done (`gzip+br body · hex view, not decompressed`, `Body over 1 MiB`) |

Not a blocker: a binary body reads `Binary body · read-only hex view` in
the caveat and `Binary (image)` in the detection. The word appears twice,
but the two segments say different things (view vs kind). Accepted.

**Host defaults decided in this round** (they are host options, not widget
defaults):
- **Line numbers:** on in editable message panes (Recast request,
  Intercept, Ritual positions), off in read-only viewers (Proxy
  history panes). With numbers off, the host keeps 1 cell of left padding
  (`shell.md` §1). As built, Intercept and the history panes draw text
  against the border. Intercept turns numbers on (`intercept.md` §12 #2).
  **Fold into the B7 fix round:** the history panes pad 1 cell.
- **Wrap:** on in every HTTP-message host (Intercept as built, Recast
  both panes, `recast.md` §12 #2). The widget default (§5) stays off,
  for non-message uses.
- **Find:** Ctrl+F opens the message's bottom bar (find and replace,
  `message-views.md` §3; user decision 2026-12-21, Forward moved to
  `Ctrl+Space` in Proxy). `Alt+F` is Create finding from this
  (`findings.md` §8).
  Read-only lists keep `/`.

**UX SIGN-OFF [C3]**: requests 1–7 are done. Items 8–14 remain folded as
listed in §9.

## 11. C5 review (opt-in Content-Length fix, at `95e88adf`)

> **Changed by the user, 2026-12-12 (playtest B7):** the fix on cast is now
> **on by default** for every new Recast tab and every new Ritual attack
> (`[x] Fix Content-Length per payload`). It is still applied in the editor,
> visibly, as one undo step before the cast, and still switched off per tab
> (request menu, palette `recast.auto_content_length`, Cast Settings) or per
> attack (the checkbox; keyboard and mouse). A saved Recast tab keeps the
> value it was saved with (`recast.json` always writes the field; a tab
> from a file written before the switch existed loads with it off, so loading
> a project never changes what a stored tab sends). A request with no body and no
> `Content-Length`, or with a `Transfer-Encoding`, or HTTP/2, is not changed.
> The title badge follows the default: `Request · auto length` is gone, and
> a tab with the fix switched off reads `Request · length as written`.
>
> **Review, 2026-12-12.** A hand-set length and repeated `Content-Length`
> headers are rewritten by the default (repeated ones collapse into one),
> so the pre-cast cue names the switch: `Content-Length 3 → 17 on cast ·
> <key> keeps it as written`, with the live binding of
> `recast.auto_content_length`, or, while it has none (it ships unbound),
> the request menu's row by the row's own label, `Auto length` (one name
> in both places, B7 UX review 2026-12-13; the row was `Fix Content-Length
> on cast`, which no status line at 120 columns had room for, then `Fix
> length`, which sat next to the one-off edit `Fix Content-Length` under
> a near-identical name, QA-2918): `… on cast · menu: Auto length keeps
> it as written`; narrower `Length 3 → 17 on cast · menu: Auto length`,
> then the bare forms. On the lens status line the held forms are `Length
> 3→17 · menu: Auto length` (120 columns) and `3→17 · menu: Auto length`;
> at 80×24 there is no room for the cue and the row is in the menu under
> the same name.
>
> **The two menu rows (QA-2918).** The request menu has the one-off edit
> and the switch on adjacent rows, so their names say which is which:
> `Fix Content-Length now` (`editor.fix_content_length`, `Alt+K`: one
> edit, one undo step, greyed `length matches` when there is nothing to
> fix) and `Auto length` (`recast.auto_content_length`, the per-tab
> switch), drawn with its tick and its state in words in the right
> column: `✓ Auto length  on` / `Auto length  off`. The palette rows are
> `Fix Content-Length now` and `Auto length: fix Content-Length on cast
> (this tab)`; help in `[proxy]` reads `Fix Content-Length now
> (intercept)`. The intercept menu's row carries the same `now` name. Repeated lengths read
> `Content-Length → one, 17 on cast`. **`Transfer-Encoding` in any
> spelling leaves every length alone**: the parsed header and the
> spellings servers disagree about (leading space or tab, a space or
> control byte before the colon, `_` for `-`, a line with no colon, a
> folded line). The rule is `HttpMessage::names_transfer_encoding`: on a
> head line, the ASCII letters before the first `:` contain
> `transferencoding`. A name split over two lines is not recognised.
> The review below describes the opt-in state it was written against.

Evidence: `recast_length_auto_120x30`, `recast_length_mismatch_140x24`,
`recast_response_80x24` / `_stacked_79x24` / `_100x30_styled` / `_c16`,
`intercept_framing_warning_80x24`, help overlay snapshots; the C5 diff.

Built and accepted:
- **Nothing behind the user's back.** `Fix Content-Length`
  (`editor.fix_content_length`, `Alt+K` in `[recast]` and `[proxy]`) is one
  undo step over only the changed bytes; caret and selection stay put.
  Refusals toast (`Content-Length already matches the body`,
  `Transfer-Encoding frames the body · unchanged`).
- **Per-tab switch**, off by default, saved with the project; when on, the
  fix is applied in the editor just before the cast, so the pane shows what
  goes out. Title `Request · auto length`.
- **Border caveat** (one slot, wins over the editor's own caveat):
  `! Content-Length 3 ≠ body 17 · M-K fixes` in `warn` bold (switch off);
  `Content-Length 3 → 17 on cast` in `text_muted` (switch on). Intercept:
  `! … · M-K fixes · connection will close`, key before the consequence.
- **Status bar** leads with `M-K fix length` on a mismatch (switch off);
  menu entries only for requests with a body or a Content-Length.
- Copy decisions: `M-K fixes` in the border (replaces `· M-K fix length`
  of `intercept.md` §5); `· auto length` as the title indicator; the verb
  is **cast** wherever the copy names the Cast request action.

**UX CHANGES REQUESTED [C5]**

Fix now:
1. Intercept message menu: `Fix Content-Length` after Forward / Drop /
   Forward all, listed only when the message is fixable (mouse parity with
   Recast's request menu). Test present/absent.
2. "send" → "cast" in C5 copy: `Fix Content-Length on cast (this tab)`,
   `… → 17 on cast`, `Content-Length: 17 added on cast`, toasts
   `Content-Length is fixed on cast · this tab` / `… is cast as written ·
   this tab`, KEYBINDINGS.md. Ids unchanged.

Should fix (this round if cheap, else follow-up):
3. Narrow copy: candidates longest first, key last to go —
   `! Length 3 ≠ 17 · M-K fixes` → `! Length 3≠17 · M-K`;
   `! No length · M-K fixes` → `! No length · M-K`; shorten the position
   before truncating a keyed caveat. Snapshot the Missing case at 80×24
   side by side (today the key is cut at 80 and at 100 columns).
4. `one_tab` fixture gets `Content-Length: 27`, so the baseline snapshots
   show the normal state; the warning keeps its own `recast_length_*` snapshots.
5. Help in Proxy › HTTP history shows `Fix Content-Length` with no effect
   there; label it `(intercept)` or scope it to an intercept context.
6. `Alt+K` is Fix Content-Length in Recast/Intercept but Cancel attack in
   Ritual; decide before J1.

Moved out of C5 (not built, not blocking): §9 #9 adaptive hex rows, #10
caret-on-escape readout, #13 `Alt+V` Insert raw bytes, and
`interaction.md` §9 request 3 (`M-Up expand` hints in Proxy and
Oracle panes) go to the editor-polish follow-up item; #13 first.

Follow-ups: click target on the border's `M-K fixes`; palette alias
"send" for the "on cast" entries; align Ritual's `Update Content-Length`
wording in the Ritual rename; note that the length caveat outranks the
hex-view caveat; Recast "send" → "cast" copy sweep with the renames.

**Fixed in `ea2cd354`** (implementation-engineer):
1. Intercept message menu: `Fix Content-Length` right after Forward / Drop /
   Forward all, only while the message is fixable (from the message and the
   queue pane). With it the message-pane menu is 25 rows, one more than the
   24-row fit, so at 80×24 it scrolls by one row (logged as a C5 follow-up).
2. "cast" copy: `Fix Content-Length on cast (this tab)` (palette),
   `Auto length` (menu, QA-2918; `Fix Content-Length on cast`, then `Fix length`, until 2026-12-13), `Content-Length 3 → 17 on cast`,
   `Content-Length: 17 added on cast`, `Content-Length → 17 on cast`, toasts
   `Content-Length is fixed on cast · this tab` / `… is cast as written ·
   this tab`, KEYBINDINGS.md, keymap comment. Ids unchanged. Palette keyword
   `fix content-length on send` so typing "send" still finds the switch.
3. Narrow forms (`border::length_caveats`, drawn by `editor_status_fit`):
   the first form that fits whole wins once the status has dropped CRLF, the
   long position, charset and kind; only the last form is ever cut.
   `! Content-Length 3 ≠ body 17 · M-K fixes` → `! Length 3 ≠ 17 · M-K fixes`
   → `! Length 3≠17 · M-K`; `! No Content-Length · body 27 B · M-K fixes` →
   `! No length · M-K fixes` → `! No length · M-K`; `! Bad length · M-K`;
   `! 2× length · M-K`; with the switch on `Length 3 → 17 on cast` →
   `Length 3→17`. Snapshot `recast_length_missing_80x24`.
4. `one_tab` fixture has `Content-Length: 27`; the baseline snapshots are
   back to the normal state.
5. Help labels the `[proxy]` row `Fix Content-Length (intercept)`.
6. A missing Content-Length on an HTTP/2 or HTTP/3 request is not warned
   about in Recast (border and status bar); a wrong value still is.
Moved out: `C6 — Editor polish` in `PROJECT_CHECKLIST.md` (#13 first); the
`Alt+K` vs Ritual Cancel attack clash is a J1 follow-up.

**UX SIGN-OFF [C5]** (re-review of `ea2cd354`, at `b6f3612d`). All six requests are verified against code, tests and snapshots (`recast_length_missing_80x24`: `! No length · M-K` keeps the key at 80 columns; the baselines show the normal state; help reads `Fix Content-Length (intercept)`). The 25-row intercept menu at 80×24 is accepted: the fix entry is row 4 and always visible, `▾ 1 more` marks the scrolled row, and the separator stays so the menu's structure does not change with the message state. C5+ follow-up: the Recast request menu's Fix row and `fix_length_before_send` should use `shown_mismatch`, so an HTTP/2 request with no length is neither offered a fix nor given a Content-Length on cast without the border saying so.

