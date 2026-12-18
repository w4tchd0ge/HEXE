# Render view spec (R2, R3, R4, R5)

Owner: ux-engineer. Status: **R2 signed off (§6). R3 pictures built; UX
review 2026-11-03: changes requested (§8). R4 HTML text and source built
(§9); UX review 2026-11-08: changes requested (§10), fixed. R5 Chromium
built behind the cargo feature `render-chromium` (§11); UX review
2026-11-09: changes requested (§12), fixed.**
Follows `interaction.md` (keys, mouse, menus) and `shell.md` (panes, status
bar, empty states). Design and threat model: `docs/design/render-tab.md`.
Domain model: a Render view next to the raw response.
Code: `crates/hexe-tui/src/render_view/` (chips, pane state, drawing,
graphics detection), `crates/hexe-core/src/render/` (classifier,
registry, renderers, cache, service), `crates/hexe-tui/src/engine/render.rs`
(jobs, Save as default).

R2 ships the pipeline with one renderer, **Decoded body** (`body`): the
response body after de-chunking and `Content-Encoding`, as text or a hex
dump. R3 adds pictures: **Image** (`image`), **SVG** (`svg`) and **SVG
source** (`svg.source`), drawn by one of two image backends (§7). R4 adds
**HTML text** (`html.text`, the default for HTML) and **HTML source**
(`html.source`) (§9). Chromium (R5) and PDF (R7) plug into the same view.

## 1. Where

| Pane | Chips | Notes |
|---|---|---|
| Proxy › HTTP history › Response | right end of the top border | the selected row's full response (the loaded record, never the editor's 256 KiB cut) |
| Recast › Response | right after the `Response` title | the active tab's response; the status (`200 OK · 1,234 B · 87 ms`) keeps the right end |
| Oracle › HTTP detail | after `Request  Response`, when Response is on | the interaction's recorded response |
| Proxy › Intercept | none | an intercepted response is being edited: raw only |

Chips appear once there is a response and `[render] enabled` is true.

```
┌ Response · 200 · 1 KiB ─────────── Raw ─ Render ─┐
│ HTML · Decoded body ▸                            │
│ ⚠ Content-Type says image/png; the bytes look    │
│   like HTML                                      │
│ HTML preview isn't in this build · showing the   │
│   decoded body                                   │
│ <!doctype html>                                  │
│ <title>Login</title>                             │
```

*(R2 review)* The header row keeps only category and renderer; every
notice gets its own wrapped row at the top of the scrolled output (warn
`⚠` for facts about the response, muted for facts about this build), so
none is ever cut or hidden behind `(+N)`.

- **Raw** shows the read-only editor as before. **Render** replaces it with
  the render, inside the same border.
- The header row names the **category** (by the body's bytes: image, SVG,
  HTML, PDF, other), the **renderer** (accent and `▸` when another one can
  show this response; a click cycles). Notices are rows above the output:
  `⚠` warnings about the response (a body over the category's cap, a
  decode that stopped: cap, corrupt stream, unsupported coding; a
  `Content-Type` that disagrees with the bytes), then muted notes about
  the build (a fallback, `Chromium unavailable (not compiled in) · showing
  Decoded body`; `HTML preview isn't in this build · showing the decoded
  body`).
- Text output wraps at the pane width; ↑ ↓ PgUp PgDn Home End (and the
  wheel) scroll it by wrapped rows when the pane is focused *(QA R2: by
  rows, so the end of a long minified line is reachable)*.

## 2. States

| State | Shows |
|---|---|
| Pending | centred `⠋ Rendering…` (the spinner turns every 120 ms while shown) |
| Ready | header row + output |
| Failed | header row (category) + centred `✗ <why>` in warn, then `Alt+N tries another renderer` (when there is another) and `Alt+R shows the raw response` |
| No engine yet | centred **Render unavailable** / `Waiting for the engine to start` |

Failures read like `Rendering HTML is off · [render.renderer] html =
"off"`, `render timed out after 10 s`.

## 3. Keys, mouse, palette

| Action (id) | Default | Notes |
|---|---|---|
| Toggle Raw \| Render (`render.toggle`) | `Alt+R` | from any pane of the tool, like a tab switch; status-bar hint `render` on response panes |
| Next renderer, this response (`render.cycle`) | `Alt+N` | quick switch through the renderers available for the category; not saved; a new response starts from the configured one; from Raw it first shows Render |
| Show raw response (`render.raw`), Show rendered response (`render.show`) | none | the chips |
| Pan the page left / right (`render.pan_left`, `render.pan_right`), Pan to the page's left / right edge (`render.pan_start`, `render.pan_end`) *(renderer audit run 5, R5-1)* | none in `keymap.toml` (the user picks the chords) | a page wider than the pane (§11). With the Render view focused the **unbound** arrow keys already pan: `←` `→` by 8 columns, `Shift+←` `Shift+→` to the edges (the far step, as in Settings and Resize panes); also the horizontal wheel and `Shift`+wheel (as in the editor). For text, a picture or a page that fits, the keys pass on and the palette rows toast `Nothing to pan · the page fits the pane` |
| Save renderer as default for images / SVG / HTML / PDF (`render.save_default.<kind>`) *(R2 review: title)* | none | palette: writes the renderer shown into `[render.renderer]` in `config.toml` (comments kept, no confirm); the reload re-renders. Refused with a toast when no render is shown, the shown response is another kind, *(R2 review)* or nothing was picked with `Alt+N` (the shown renderer is already the configured one, or a fallback for it) |

Mouse: a press on a chip switches; a press on the renderer name cycles;
the wheel scrolls the render. Palette rows are in the Message group. With
no response shown, the actions toast `No response here to render` (in
Recast followed by `· Ctrl+Space casts`); in a tool without a Render
view, `Render is in Proxy, Recast and Oracle` *(QA R2: the
review's longer wording broke the 48-cell toast rule)*; with
`[render] enabled = false`, `Render is off · [render] enabled = false in
config.toml`.

**Selecting rendered text (E6).** Text output (the decoded body, a hex
dump, and the notices above them) selects like a read-only editor
(`interaction.md` §6): press places the caret, drag extends, dragging past
the top or bottom edge scrolls a row per motion event and keeps scrolling
every 50 ms while held there, double-click selects the word, triple-click
the whole output line (rendered text has no HTTP tokens, so E1's token
step is the word), `Ctrl+A` selects all of the body output, never the
notices above it, and nothing for a picture *(E6 review: a drag may still
take a notice)*. The bottom border shows `N ch sel` while text is
selected *(E6 review: characters, not bytes, next to Raw's `B sel`)*. The selection is drawn in
`selection` over the text's own colour. **Copy (`Ctrl+C`, or the menu)
copies the text as displayed**, output lines joined with `\n` (a line
wrapped on screen copies as one line; `\xNN` escapes copy as written):
- *Decoded body:* the decoded text shown, not the wire bytes (no
  `Content-Encoding`, the charset already decoded).
- *Hex dump:* the dump as shown, offsets, hex and the ASCII column
  included, so a dragged run of `48 54 54 50` pastes as that text.
  Decided against copying bytes: the selection is over displayed glyphs
  that do not map 1:1 to bytes (offset and ASCII columns, one byte as two
  hex digits), and the Raw chip (or the editor's hex view) already copies
  bytes byte-exact.

Pictures (images, SVG) have no text: a press or drag on one selects
nothing and does nothing else; Copy says `Nothing selected`. The right-
click menu of a Render view is its own, never the hidden editor's: the
editor's message group first (Send to Recast, Ritual, …, Send to
Transmuter and Scry, which take the rendered selection if there is one,
else the response bytes) *(E6 review)*, then Copy, Select all, then Show
raw response, Next renderer; with nothing
selected Copy is disabled and `Ctrl+C` toasts `Nothing selected`, never
copying the hidden editor's old selection. A new response, a re-render
or a renderer switch clears the selection. Selection state lives in the
pane's view state; drawing only reads it (rule 4).

## 4. Off the UI thread

Drawing reads only the finished result. A render is a request to the
engine (`EngineHandle::render`, answered by `EngineNotice::Rendered` with
the same request id): hashing, decoding, classifying and rendering run on
tokio's blocking pool with a hard timeout. Two run at once; moving to
another row cancels the previous request, so holding `j` never queues work.
Results are cached by response digest × quick-switch choice, bounded by
`[render] cache_mb`; the cache empties on any `[render]` change.

## 5. Terminal graphics

Detected once at startup by the A6 probe (one stdin reader, typed keys
replayed): the kitty graphics query, Sixel in the DA1 attributes, the
cell size (`CSI 16 t`, else `CSI 14 t` ÷ the size in cells), iTerm2 from
`TERM_PROGRAM` / `LC_TERMINAL`. `[render] graphics` overrides (tmux,
SSH). The result is logged (`render graphics protocol=… cell=…`) and
handed to the engine; pictures are drawn with it (§7).

**Inside tmux** (renderer audit D4; `$TMUX` set, or `TERM` /
`TERM_PROGRAM` naming tmux). tmux answers the probe itself and has no
kitty graphics, so the same kitty query goes out a second time wrapped
for passthrough (`ESC P tmux; … ESC \`, id 32). With `allow-passthrough`
on, the terminal around tmux answers through it. An answer is not
enough for kitty (renderer audit run 3, S1): through tmux a kitty picture
can only be placed as placeholder cells (§7), and WezTerm 20240203
answers the query but draws such a picture at the window's top-left,
over the UI. So the reader thread also asks tmux which terminal its
client is (`tmux display-message -p
'#{client_termname}|#{client_termtype}'`, at most 250 ms, read-only,
once), and `auto` decides by it:

| Terminal around tmux (as tmux names it) | `auto` picks |
|---|---|
| kitty ≥ 0.28 (`kitty(0.41.1)`; `TERM=xterm-kitty` when it gave no name), Ghostty | kitty, as placeholder cells |
| WezTerm, iTerm2 | iTerm2 pictures through passthrough (also when only tmux says passthrough is on) |
| any other, a kitty before 0.28, or unknown (no `tmux` to run, no client attached, no answer in time) | no kitty picture: Sixel if there is, else half blocks with the footer reason `kitty placeholders unconfirmed` |

`[render] kitty_placeholders = true` is the user's word that the
terminal draws placeholders (the last row then picks kitty), and a forced
`protocol` is never second-guessed. A terminal started from a tmux pane
inherits `$TMUX`; when it answers the **direct** kitty query (tmux drops
that one), there is no tmux in between and pictures are placed directly.
The passthrough answer comes after tmux's own
DA1, so the reader thread waits up to 300 ms more for it; the UI is on
screen and takes keys meanwhile. The reader thread also asks tmux once
for the option (`tmux show-options -Apv allow-passthrough`, at most
250 ms, read-only; never on the UI thread), so "off" is known without
waiting. Sixel inside tmux stays tmux's own (it re-emits it), and
`auto` picks it when both ends can (run 3, S5): tmux's own DA1 lists
Sixel (`?1;2;4c`: a tmux built with Sixel says that in **every**
terminal, so alone it proves nothing) and tmux's terminal features for
its client list `sixel` (`#{client_termfeatures}`, the third field of
the `display-message` above; tmux sets it from the outer terminal's own
DA1). So foot, WezTerm with passthrough off, and xterm started as a
VT340 get Sixel inside tmux; a plain xterm gets half blocks. When
passthrough is off (tmux says so; or, under `auto`, nothing answered
through tmux and tmux did not say it is on), pictures are half blocks,
also against `protocol = "kitty"` / `"iterm2"` (their escapes would be
dropped), and one info toast per session names the fix: `Pictures need
tmux: set -g allow-passthrough on` (48 cells; the log has the long
form). hexe never changes tmux; after turning the option on, restart
hexe.

## 7. Pictures (R3)

*(R3, built; UX review §8: changes requested.)* A raster image or an SVG in Render mode:

```
┌ Response · 200 · 4 KiB ──────────── Raw ─ Render ─┐
│ Image · Image ▸                                   │
│ ratatui-image isn't in this build · using builtin │   muted backend note (only when it applies)
│                                                   │
│             ▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀              │   picture: fitted, centred
│             ▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀              │
│                                                   │
│ PNG · 640 × 480 px · builtin · kitty              │   footer: format, own size, backend · protocol
```

- **Fit.** Natural size (one image pixel per screen pixel; one per half
  block without a pixel protocol), scaled down to the space between the
  notices and the footer, aspect kept by the cell size, centred. Never
  upscaled; at least one cell. Resizing the pane re-fits it.
- **Footer** (UX fold 7, cheap part): `PNG · 640 × 480 px · builtin ·
  kitty`, muted, on the pane's last row. The size is the image's own (a
  picture over 2048 px is kept scaled down for drawing). The protocol
  named is the one that **draws** (renderer audit D4): `kitty
  placeholders` when kitty pictures are placeholder cells (inside tmux),
  `halfblocks · tmux passthrough off` when tmux lets no kitty or
  iTerm2 picture through, whatever `[render] protocol` asks for, and
  `halfblocks · kitty placeholders unconfirmed` when the terminal around
  tmux has kitty graphics but is not known to draw placeholders (§5). The
  reason explains a coarse picture, so in a narrow pane it outlives the
  parts that matter less (renderer audit run 3, S8): the backend goes
  first (`halfblocks · tmux passthrough off ▸`), then the word `tmux`,
  then the protocol's name (`passthrough off ▸`), then the format and
  the size on the left (`12 requests blocked · passthrough off ▸` fits
  40 cells). Only when not even that fits is the reason dropped.
- **Cell size** (renderer audit D2). Pictures are sized in pixels from
  the cell the terminal measured (`CSI 16 t`, else window pixels ÷
  cells, else the tty's `TIOCGWINSZ` pixels ÷ cells), measured at
  startup and again after every resize (the queries go out after the
  frame, the answers come back through the input reader; nothing
  waits). `[render] cell_px` is only the fallback when nothing is
  measured, except inside tmux with kitty or iTerm2 pictures (tmux only
  guesses). A `cell_px` more than 15 % off the measured cell is said
  once: `cell_px 64×64 ignored · terminal says 8×16` (warn toast, 43
  cells; `kept · tmux says …` when it won). A Sixel picture is encoded
  for exactly `cols × rows` of the measured cell, so it is never wider
  than its rect or taller than its rows (the terminal never scrolls);
  iTerm2 pictures keep their aspect (`preserveAspectRatio=1`).
- **Sixel colours** (renderer audit D6). The builtin Sixel encoder
  builds an adaptive palette per picture (at most 256 registers, median
  cut over a 6-bit colour histogram; a flat colour that dominates its
  box keeps its exact value), maps every pixel to the nearest register
  and diffuses the rest (Floyd–Steinberg), so dark panels (`#0d1117`,
  `#161b22`, `#21262d`) stay distinct dark greys and gradients stay
  smooth instead of 4–6 bands. Flat areas stay flat (no speckle). All of
  it runs in the encode job, off the UI thread.
- **Waiting.** Scaling and protocol encoding run off the UI thread, at
  most two jobs per picture (the one under way and the one for what is
  shown now, so a scroll step never waits for the slices scrolled past;
  renderer audit run 3, S2). The result is cached per size and mode. A
  response that never had a picture in this pane shows `Scaling the
  picture…`, centred, muted. After that there is **no blink** (renderer
  audit D7, R6, R11): while a new size, scroll slice or re-render is
  encoded, the pane keeps the encoding it drew last **at its own
  size**, cut off at the new rect (a page from the top-left, a picture
  centred). It is never scaled, so text keeps its shape, and it is
  shown in its own pixels on every protocol (run 3, S3 and S4): kitty
  crops with a source rectangle; through placeholders the picture
  stays as it is and only the cells of the part left are drawn; a Sixel
  is cut to that part; an iTerm2 picture is framed again from its own
  pixels. Only a Sixel after the cell size changed, a Sixel over 2 MiB
  and an iTerm2 part over 1 Mpx fall back to that part of the half
  blocks. The same holds for a Chromium page while it is rendered again
  for a narrower pane: its left part is shown pixel for pixel until the
  new render lands, not the whole page scaled down. For a wider pane
  the old page stays as it is and the cells beside it take the colour
  of its edge until the new render lands (run 3, S6: no blank strip).
  Coming back to a tab whose pane kept its size draws the stored
  encoding in the first frame. A re-render of the same response
  (new settings, a newly measured cell) keeps the picture under the
  `⠋ Rendering with Chromium… 2s / 10s` row. Another response or
  renderer never shows the old picture.
- **Notices.** Response warnings (`⚠`) and build notes as for text, then
  the muted backend note when the backend asked for is not drawing:
  `ratatui-image isn't in this build · using builtin`, `ratatui-image
  needs allow_tmux_passthrough = true under tmux · using builtin`. Under `auto`, a picture
  that does not decode hands over to the next renderer with a `⚠` row
  (`Image failed: image is corrupt or cut short: … · showing Decoded
  body`; `SVG failed: … · showing SVG source`).
- **Colour.** Half blocks (`▀`, top pixel in the foreground, bottom in the
  background) follow the theme's depth: truecolor, the 256 cube, the 16
  named colours. Without colour (`NO_COLOR`, `[ui] color = "none"`) a cell
  is a shade ` ░▒▓█` by brightness (inverted on a light theme), so a
  picture still reads as a picture. Transparency shows the theme
  background.
- **Pixels.** With kitty, iTerm2 or Sixel the half blocks are drawn first
  (they are what a terminal without the protocol, or tmux without
  passthrough, keeps showing) and the pixels go over them after the
  frame. Only a picture that a menu, the palette's box, a dialog or a
  toast actually **touches** loses its pixels until it is uncovered
  (renderer audit D5); a picture beside the box stays a picture (a
  Sixel or iTerm2 one is written again when the backdrop changed the
  cells under it). Where the half blocks themselves show under the
  dimming backdrop, both halves of each `▀` go 60 % towards the theme
  background, so the picture is evenly darker, never striped. Moving to another
  response, Raw, another tab or closing the pane leaves no ghost picture.
- **kitty inside tmux** (renderer audit D4). A kitty picture placed at
  the cursor lands at the *outer* terminal's cursor there (top-left,
  over the rail). Inside tmux (and with `[render] kitty_placeholders =
  true` anywhere) the picture is instead a grid of **placeholder cells**
  in the frame: the image goes out first with a virtual placement
  (`a=T,U=1`, each chunk wrapped for passthrough), then the cells
  (U+10EEEE, row and column marks, the image id as a 256-colour
  foreground). They are text, so tmux moves them with the pane, clips
  them at its edge and clears them when the cells change; a palette or
  toast over part of the picture hides only the cells it covers, the
  rest stays a picture (the backdrop does not dim it: a cell's colour is
  its image id). The image is deleted by id when no frame shows it, and
  on exit, also after a panic.

### Backends and protocol

| Setting (`[render]`) | Values | Palette (this session) |
|---|---|---|
| `image_backend` | `builtin` (default), `ratatui-image` (builds with `render-ratatui-image`, Rust ≥ 1.90) | `Next render image backend (this session)` toasts `Images: builtin · kitty (session)`, or why it cannot (`ratatui-image isn't in this build`, `ratatui-image needs tmux passthrough`; toasts fit 48 cells, the pane's note has the long form) |
| `protocol` | `auto` (default), `kitty`, `iterm2`, `sixel`, `halfblocks` | `Next render image protocol (this session)` cycles them and toasts `Image protocol: sixel (session)` / `auto (kitty) (session)` |
| `allow_tmux_passthrough` | `false` (default), `true` | (config only: it lets `ratatui-image` change the tmux pane option) |
| `kitty_placeholders` | `false` (default), `true` | (config only: kitty pictures as placeholder cells outside tmux too; inside tmux always. Also the user's word that the terminal draws them: inside tmux `auto` then picks kitty for a terminal hexe does not know, §5) |

`Save render image backend and protocol as default` writes both keys into
`config.toml` (comments kept, symlinks followed) and toasts `Saved builtin ·
sixel in config.toml`. Palette rows are in the Message group;
typing `image` or `render` finds them. Under tmux, builtin never changes
tmux settings; `ratatui-image` runs `tmux set -p allow-passthrough on`
(off the UI thread) and so is used there only with
`allow_tmux_passthrough = true`.

## 6. UX review (R2, 2026-11-02)

Reviewed from 2d8af03 / e7313dc by snapshots and tests only, no build:
`render_view/snapshots/*` (Raw, Pending, Ready, Failed, no engine), the
R2 diffs of the Proxy, Recast, Oracle and help-overlay snapshots
(80×24, 100×30 styled / C16 / no-colour, 120×40, stacked 60×16 and 79×24),
`render_view/{mod,draw}.rs` and `keymap.default.toml`.

### Decisions on the open questions

1. **Chips on the border, not a chip row: kept.** A row would cost every
   response pane a line and move the editor; the border costs only title
   parts that are shown elsewhere. At 80×24 Proxy drops `· 101 B · 45ms`,
   but the size is still in the editor footer (`0/101 B`) and the table's
   Length column, so only the time is lost. The placement differs by tool
   on purpose, and the rule is "chips never move while you browse". Proxy's
   title changes length with every row (status, size, time), so the chips
   sit right-aligned. Recast's title is the fixed word `Response`, so they
   follow it. Oracle keeps its existing sub-tab row. Styling is the
   shared `active_subtab` (selection background, bold). In C16 and
   no-colour the active chip is bold and underlined, so it reads without
   colour. The chips are 5 and 8 cells wide, which is a good click target.
2. **`Alt+R` / `Alt+N` global: kept, no alternates needed.** No context in
   `keymap.default.toml` binds either chord (Ritual uses `Alt+P K A X U
   W`, Recast uses `Alt+W`, the editor uses `Alt+Z L C`). In legacy mode
   they arrive as `ESC r` / `ESC n`, which stay distinct from
   `Alt+Shift+R` (Go to Recast, `ESC R`) except under Caps Lock. That
   wart is shared by every Alt+letter and is now noted in KEYBINDINGS.md.
   On macOS without Option-as-Meta, `Option+R` types `®` and `Option+N` is
   the `˜` dead key. The help overlay's Terminal note already covers this,
   and the palette is the fallback. Reserve `Alt+N` for this action: "new"
   stays `Ctrl+N`. Being global is right because the switch
   works from the history table without first focusing the response.
3. **Palette wording: "Save renderer as default for HTML"** (likewise
   images, SVG, PDF). The palette shows it as `Message: Save as default for
   HTML`, which does not say *what* becomes the default, and typing
   `render` does not find it. **No confirm dialog.** It is a deliberate
   palette command whose scope is in its title, the write is atomic and
   keeps comments, it changes one key, and the success toast names the
   result and the file. However, it must never write a value the user did
   not choose (request 1).
4. **Render mode with only Decoded body.** R2 already does three things
   right. The header shows `HTML · Decoded body` muted with no `▸`.
   `Alt+N` toasts `Only Decoded body can show HTML here`. The failure
   text teaches the next key using live labels. What R2 lacks: a user who
   picks Render on an HTML page sees the source and nothing says why, so
   it looks broken. For image, SVG, HTML and PDF, when `auto` resolved to
   `body` because nothing better is compiled, show a **muted** notice:
   `HTML preview isn't in this build · showing the decoded body`. It is
   not `⚠`, because warn stays reserved for facts about the response.
   "Other" (JSON, text) gets no note, because Decoded body is its proper
   renderer.

### Checklist

1. *What is this, what next?* Chips, header and states are clear. Fails
   on the silent source view (decision 4) and on notices cut to
   `⚠ Content…` at 80×24 with `(+1)` unreadable (request 2).
2. *Keyboard = mouse?* Chips, renderer-name click, wheel: yes. Save as
   default and the notices are keyboard/palette only; no context-menu
   entries (request 9).
3. *Hidden things?* Extra notices (request 2); the palette entries are
   invisible to a `render` search (decision 3); the status hint always
   says `render`, even in Render (request 8).
4. *Consistency?* The Recast status ends in a mid-part `…` at 80×24
   (`200 · 97 B…`), where Proxy drops whole parts (request 4). Alt+R in
   Ritual results, Logger and similar panes toasts `No response here to
   render` while a response is plainly on screen (request 5).
5. *Sizes?* 80×24 and 120×40 hold. There is no snapshot of Render inside
   a real tool frame at 80×24, 60×16 or 200×60 (requests 2 and 4 add
   them). The Render-mode footer is blank where Raw shows its position
   (request 7).

### Requests

**Fix now:**

1. **Save renderer as default must not pin or clobber.** It currently
   writes whatever renderer ran. In R2 that means `html = "body"`, which
   silently keeps HTML on Decoded body after R4/R5 ship. If the user had
   set `html = "html.chromium"` and got the fallback, it overwrites their
   choice. Write only when the user picked a renderer with `Alt+N` this
   response (`quick.is_some()`) **and** that renderer is the one that ran.
   Otherwise toast `Decoded body is already how HTML renders · {render.cycle}
   picks another` (or `… is a fallback for html.chromium, not saved`).
   Add regression tests for both refusals.
2. **Every notice is readable.** Drop `⚠ first (+N)` from the header row.
   Draw each note as its own word-wrapped row at the top of the scrolled
   output: warn `⚠` for facts about the response, muted for facts about the
   build. The rows scroll away with the text. Add snapshots of Proxy 80×24
   and Recast 80×24 in Ready with two notes.
3. **Build-gap note** (decision 4): image/SVG/HTML/PDF resolved by `auto`
   to `body` get the muted `<Kind> preview isn't in this build · showing
   the decoded body`. Add a test that "other" does not get it.
4. **Recast status shortens by whole parts, like Proxy.** Drop
   `· 87 ms` before `· 97 B` and never cut mid-part. At 80×24 that gives
   `┌ Response ─ Raw ─ Render ─ 200 · 97 B ┐` (40 cells). Update the 80×24 snapshot
   and add a stacked 60×16 Render-Failed snapshot.
5. **The Alt+R / Alt+N toast says where Render is.** In a tool without a
   render pane, show `No Render view here · it's in Proxy history,
   Recast and Oracle`. In those three tools before there is a
   response, keep `No response here to render`, and in Recast append
   `· {recast.cast} casts`.
6. **Palette titles** as decided in decision 3: `Save renderer as default
   for images|SVG|HTML|PDF`. Update `KEYBINDINGS.md` §global and the
   `config.default.toml` comment (`"Save as default for this category"`).

**Fold (R3 or later, track in the checklist):**

7. Render-mode footer on the bottom border, mirroring Raw: `Ln 12/340 ·
   Decoded body · 1.2 KiB decoded` (hex: offset). It is blank today.
8. Status hint flips with the view: `M-R render` in Raw, `M-R raw` in
   Render.
9. Response context menu: Show raw / Show rendered response, Next
   renderer, Save renderer as default, and **Copy decoded body**. Also
   `Ctrl+C` in Render copies the decoded body text, which is the reason to
   look at it for gzip and brotli bodies.
10. Chips on Ritual results, Logger, Target site map and Findings
    evidence responses (Render belongs wherever a response is shown).
11. Idle wording: `⠋ Starting the render engine…` muted, not a bold
    `Render unavailable`. If the engine failed, say that and point to the
    log.
12. Header category capitalised at line start (`Image`). For "other",
    name the output `Text` or `Binary (hex)`.
13. Oracle: a `│` between `Request  Response` and `Raw  Render` so
    the two toggle groups don't read as one row of four.
14. A way back to `auto` without editing the file: `Reset renderer default
    for <kind>` in the palette (writes `"auto"`).

15. Notice rows: hanging indent of 2 cells on continuation lines so a
    wrapped `⚠` note reads as one item (today the second row starts under
    the `⚠`). Break long words at the pane width only when no space fits.
16. When the notices fill the visible output (Proxy 80×24 with three notes
    shows no body row at all), the footer from request 7 must show that
    more is below (`Ln 1/12 ↓`), so the source isn't mistaken for empty.
17. Toast `A fallback for <name> · not saved` reads as if the *picked*
    renderer were the fallback. When a 48-cell budget allows, prefer
    `<name> fell back · not saved`.

### Re-check (R2 fix commit d3b39e0, 2026-11-02)

Checked from the diff, the code and the snapshots
(`render_ready_80x24`, `history_render_notices_80x24`,
`recast_render_notices_80x24`, `recast_render_failed_stacked_60x16`,
`recast_response_80x24`). No build.

1. **Done.** `save_default` writes only when `quick` is set *and* equals
   the renderer that ran. Otherwise it toasts `Already the <kind> default
   · {render.cycle} picks another` (the longest, `image`, is 47
   cells with `Alt+N`) or `A fallback for <name> · not saved`. The shorter
   wording is **accepted**; see fold 17.
2. **Done.** Notices are wrapped rows, `⚠` first, then muted build notes,
   and `(+N)` is gone (the test asserts that). The missing hanging indent
   and the word cut are **accepted** for R2, with the colour holding a
   wrapped note together; see fold 15. Proxy 80×24 with three notes has
   no body row left; see fold 16.
3. **Done.** Only `auto` → `body` for image, SVG, HTML and PDF, and never
   for a fallback (that path has its own note). The capitalised `kind_title`
   matches decision 4.
4. **Done.** The Recast title drops whole parts (`Response ─ Raw ─
   Render ─ 200 · 97 B`, 40 cells, as specified). The 60×16 stacked
   Failed snapshot keeps `200 OK · 97 B · 87 ms`, with the failure text
   centred and the next key named. The body is inset by 1 cell, like
   Proxy.
5. **Done.** The deviation `Render is in Proxy, Recast and
   Oracle` (45 cells) is **accepted**. It still names all three
   places, and the 48-cell rule wins. The Recast send hint uses the live
   label.
6. **Done.** The palette has `Save renderer as default for
   images|SVG|HTML|PDF`, so typing `render` finds it. KEYBINDINGS.md,
   CONFIG.md, `config.default.toml` and the keymap comment were updated.

Folds 15–17 join 7–14 in the checklist (R3+).

**UX SIGN-OFF [R2]**

## 8. UX review (R3, 2026-11-03)

Reviewed from 102338f (merged in 2a52979) using snapshots, code and tests
only. Nothing was built or run. Sources: `render_view/snapshots/
render_picture_{halfblocks,scaling}_80x24`, `render_view/image/snapshots/*`
(the half-block cells in truecolor, 256, 16 and no colour, dark and light;
the iTerm2 escape), `render_view/{draw,mod}.rs`, `image/{mod,halfblocks,
kitty}.rs`, `app.rs` (`image_command`, `draw_frame`) and `core render::{svg,
registry}`. Geometry is worked out from the R2 tool-frame snapshots:

- Recast at 80×24: the response is 38×18 inside, 37 cells after the
  inset.
- Proxy history at 80×24: the response is 38×7.
- Recast stacked at 60×16: the response is 58×4.

### Decisions on the open questions

1. **Switching backend and protocol: palette plus a clickable footer
   part.** Palette only is not enough. The usual first-run question is
   "why is my picture blocky?" (tmux, SSH, a terminal the probe
   misread). The footer already answers part of it, because it says
   `halfblocks`, but nothing on screen says the value can change.
   - The footer's `builtin · kitty` part becomes the target. It takes the
     renderer-name convention (accent, `▸`), and a click runs **Next
     render image protocol**. That is the setting worth changing from
     the pane.
   - The **backend** switch stays in the palette. It is rare and depends
     on the build: in the default build the only thing it can do is
     toast that ratatui-image is missing.
   - No separate chip. The border already carries Raw | Render, and a
     third toggle group there would compete with them.
   - Context-menu entries come with R2 fold 9 (request 14).
2. **`Scaling…` gets the spinner.** Pending already spins (`⠋
   Rendering…`, accent spinner) and Scaling is the same kind of wait, so
   it should look the same. A Sixel encode of a large picture at 200×60
   with a 2× cell size is not instant. A static line cannot tell "busy"
   from "stuck". The flash on a fast scale is the same either way. The
   real cure for that flash is to keep the previous size on screen while
   re-fitting (request 10).
3. **SVG `<text>`: yes, a muted note.** It must be shown whenever the
   document has text content, not only when the picture comes out
   empty. A text-only SVG (badges, wordmarks, chart labels) rasterises
   to nothing, and the user sees a blank, fitted rectangle. That is the
   same "looks broken, nothing says why" case that R2 decision 4 fixed
   for the source view. The note is a build fact, so it is muted, not
   `⚠`, and it names the way out with live labels:
   `SVG text isn't drawn (no fonts) · Alt+N shows the source`.
4. **Half blocks in 16 colours and without colour: kept, no automatic
   fallback.**
   - The job of Render is to show *what the picture is*. Shape and rough
     colour read in C16. The ` ░▒▓█` shading reads in NO_COLOR, and it
     is inverted correctly on light themes (snapshot
     `halfblocks_no_colour_light`).
   - The footer says `halfblocks`. The decoded body (a hex dump for
     images) is one `Alt+N` away, and Raw is one `Alt+R` away.
   - An automatic switch to hex would make Render show a different thing
     depending on `NO_COLOR`. A tester would read that as a bug.
   - C16 maps to xterm's default palette, which the user's theme may
     remap, so colours can come out posterised. That is accepted for a
     preview.
5. **Footer: the copy is right. The cut and the placement are not.**
   - Keep `PNG · 640 × 480 px · builtin · kitty`: format, the picture's
     own size, then who draws it and how.
   - It is a `Paragraph` that clips at the right edge. At Recast 80×24
     (37 cells) the 41-cell `PNG · 640 × 480 px · builtin · halfblocks`
     becomes `… · builtin · halfbl`. That breaks the R2 rule "drop whole
     parts, never cut mid-part" (request 1).
   - The last inner row is **accepted for R3**. The long-term place is
     the bottom border, mirroring Raw (`1:1 · 0/97 B ── read-only ·
     JSON`): left `PNG · 640 × 480 px`, right `builtin · kitty ▸`. That
     move is R2 fold 7, and it gives the picture its row back (request
     9).
6. **80×24 holds. 60×16 degrades to a smudge in half blocks.**
   - Recast 80×24: 37×16 cells for the picture. A 640×480 PNG draws
     at about 37×14, which is good.
   - Proxy 80×24: 5 rows. The same PNG draws at about 13×5 cells, a
     usable thumbnail. With a backend note wrapped over 2 rows, it drops
     to 8×3.
   - Stacked 60×16: 4 inner rows. That is the header, 2 picture rows and
     the footer, so 4 pixel rows in half blocks. With a note there is 1
     row. That is noise, not a thumbnail. With kitty or Sixel the same 2
     rows are about 40 px tall and still recognisable.
   - So the threshold is in **pixels**, not cells (request 8).
   - The 200×60 issue is the other way round. A 16×16 favicon under
     kitty is 2×1 cells in a 100-column pane (request 13).
   - None of these sizes has a snapshot inside a real tool frame
     (request 7).

### Checklist

1. *What is this, what next?* The header, the footer and the fallback
   notes are clear. The gaps:
   - The header starts with a lowercase `image · Image ▸`, which looks
     like a typo and repeats itself (requests 5 and 11).
   - A text-only SVG is a silent blank (decision 3).
   - The static Scaling line (decision 2).
   - The passthrough note does not name the setting that fixes it
     (request 6).
2. *Keyboard = mouse?*
   - Renderer cycle: click and `Alt+N`.
   - Backend and protocol switches: palette only. The palette is
     clickable, but nothing in the pane leads to it (decision 1).
   - No context-menu entries yet (R2 fold 9).
3. *Hidden things?*
   - The protocol setting (decision 1).
   - The `<text>` gap (decision 3).
   - A GIF shows its first frame and nothing says so (request 12).
   - A picture over 2048 px is drawn scaled down. The footer correctly
     shows the image's own size, but not that it is scaled (request 12).
   - The palette rows are found by typing `image` or `render`. That is
     good.
4. *Consistency?*
   - Good:
     - Notes follow R2: `⚠` for the response, muted for the build.
     - The toasts are within 48 cells: `Image protocol: auto
       (halfblocks) (session)` is 43 cells, `Saved builtin · sixel in
       config.toml` is 31.
     - Kitty pixels are sent as opaque RGB composited onto the theme
       background, so no half blocks show through transparent areas.
   - Off:
     - Scaling does not spin like Pending (decision 2).
     - The footer cuts mid-part (decision 5).
     - The two backend notes end differently (`using builtin` and
       `using builtin images`).
     - `auto (halfblocks) (session)` has two pairs of parentheses
       (request 15).
5. *Sizes?* See decision 6. There is no frame snapshot at 80×24, 60×16 or
   200×60. The picture snapshots draw a 48-cell pane on an empty 80×24
   screen.

### Requests

**Fix now:**

1. **Footer drops whole parts.** In order: backend
   (`PNG · 640 × 480 px · halfblocks`), then protocol
   (`PNG · 640 × 480 px`), then format (`640 × 480 px`). Never cut
   inside a part. Add a test at 37 cells (Recast 80×24) and one at 20.
2. **Protocol is clickable in the footer.** Draw `builtin · kitty ▸`
   in accent, as the renderer name is drawn. A press runs
   `Action::Render(RenderCmd::NextImageProtocol)` through a hit region,
   so it is the same Action as the palette row. Add a hit test.
   Once request 1 has dropped the protocol part, there is no target, and
   the palette remains.
3. **Scaling spins.** Show `⠋ Scaling the picture…` with the Pending
   spinner style: accent spinner, then text in `text_muted`, with the
   same 120 ms tick. It ticks only while a visible placement is not
   ready. Extend `the_spinner_ticks_only_while_shown_and_pending` and the
   `render_picture_scaling_80x24` snapshot.
4. **SVG text note.** When the parsed document has a `text`, `tspan` or
   `textPath` element with non-whitespace content, add the muted build
   note `SVG text isn't drawn (no fonts) · {render.cycle} shows the
   source`, using live labels. This needs a core flag on the render
   result, because the TUI must not re-parse the document. Add tests:
   one SVG with `<text>` that gets the note, and one shapes-only SVG
   that does not.
5. **Header category capitalised at line start.** Use `Image · Image ▸`
   and `Image` in Failed headers. Keep `Category::title()` lowercase
   where it is used mid-sentence (toasts, `Save renderer as default for
   images`), and capitalise in `draw::header` or add a `heading()`
   method. This is the cheap half of R2 fold 12. Images are now the
   first category most users see in Render.
6. **The passthrough note names the fix and matches its sibling.** Use
   `ratatui-image needs allow_tmux_passthrough = true under tmux · using
   builtin`. Keep both notes ending in `· using builtin`. Keep the
   48-cell toast `ratatui-image needs tmux passthrough` as it is.
7. **Snapshots in real tool frames**, using half blocks and a 640×480
   PNG:
   - Recast 80×24, with the picture and footer.
   - Proxy history 80×24.
   - Recast stacked 60×16.
   - Recast 200×60 with a 16×16 favicon.
   - Recast 100×30 in C16, and in no colour, styled, so the shading
     can be reviewed in place.

**Fold (R3+, track in the checklist):**

8. **Too small to draw.** In half blocks, when the fitted picture is
   under 3 rows and the image is larger than that, centre the muted
   lines `640 × 480 px` and `too small here · {render.toggle} shows the
   raw response`. Pixel protocols keep the thumbnail, because 2 rows is
   still about 40 px. Drop the footer before the picture whenever the
   inner height is under 4 rows.
9. **Footer on the bottom border** together with R2 fold 7: left
   `PNG · 640 × 480 px`, right `builtin · kitty ▸`. The picture gets its
   row back.
10. **No blank while re-fitting.** While a new size is encoding, keep the
    last encoding of the same picture on screen, centred and clipped,
    and show the spinner only if no encoding exists yet. Without this,
    dragging a splitter flashes the picture on every step.
11. **No echo in the header.** When the renderer's name equals the
    category (`Image · Image`, `SVG · SVG`), show only `Image ▸`. After
    `Alt+N` it reads `Image · Decoded body ▸`.
12. **Honest footer.** For GIFs, `GIF · frame 1 of 12 · …`. For a
    picture drawn below its own size, add `· 50 %`, the share of its own
    size that is drawn. It uses the same part-dropping order (it drops
    first).
13. **Tiny pictures on big panes.** For images of 64 px or less on a
    side (favicons, tracking pixels), use an integer nearest-neighbour
    upscale up to about a quarter of the pane, with `· 4×` in the
    footer. Otherwise a 16×16 icon is 2×1 cells at 200×60 under kitty.
14. **Context menu on a picture** (with R2 fold 9): Show raw response,
    Next renderer, Next image protocol, Save render image backend and
    protocol as default.
15. **Toast copy and occlusion.**
    - Copy: `Image protocol: auto → halfblocks (session)`.
    - **qa-tester to check in kitty, with and without tmux:**
      `mark_occluded` hides *all* pixels when a toast touches *any* cell
      of the picture. The protocol-cycle toast could then show half
      blocks for as long as it lasts, right when the user is comparing
      protocols.
    - If that happens, leave out the session toast while a picture is
      visible, since the footer shows the new value live.
16. **Picture notes are never cut silently.** Today `picture()` caps the
    note rows at the pane height minus the footer and minus one picture
    row, and any rows past that disappear without a trace. R2's rule is
    that every notice is readable.
    - When notes are cut, the last visible row reads `+N more notes ·
      ↑↓ scrolls them`.
    - ↑ ↓ and the wheel then scroll the note block. A picture has no
      other use for them.

**UX CHANGES REQUESTED [R3]**

### Re-check (R3 fix commit 4b9d3c1, merged d01d725, 2026-11-04)

Checked from the diff, `render_view/tests/ux_r3.rs`, `app.rs`
(`image_command`, `picture_shown`) and the snapshots
`recast_render_picture_{80x24,stacked_60x16}`,
`recast_render_favicon_200x60`,
`recast_render_picture_{c16,no_colour}_100x30_styled`,
`history_render_picture_80x24` and `render_picture_scaling_80x24`. No
build.

1. **Done.** The footer drops backend, then protocol, then format, and
   never cuts inside a part. Every width from 0 to 59 lands on one of
   the five allowed strings. Recast and Proxy 80×24 read `PNG · 640 ×
   480 px · halfblocks ▸`, which is the expected step.
2. **Done.** `backend · protocol ▸` is `accent` (styled snapshots: cols
   73–95, while the format part is `text_muted`). It is a
   `Button(Render(NextImageProtocol))`, the palette's Action, and the
   hit test checks both ends and that `PNG` is not the button.
3. **Done.** `⠋ Scaling the picture…` uses an accent spinner and muted
   text, the same look as Pending. `ScalingClock` ticks only while a
   shown placement is waiting, as tested.
4. **Done.** The note text and the live `Alt+N` label are right. A
   shapes-only SVG gets no note. The flag is computed in core
   (`text_not_drawn`), so the TUI does not re-parse.
5. **Done.** `Image · Image ▸` and `Image` in Failed headers.
   Mid-sentence uses stay lowercase.
6. **Done.** Both backend notes end in `· using builtin`. The 48-cell
   toast is unchanged.
7. **Done.** Six tool-frame snapshots. They hold up:
   - Recast 80×24: header, a blank row, a 37×14 picture, a blank row,
     then the footer. Good rhythm.
   - Proxy 80×24: a centred 13×5 thumbnail.
   - 200×60: the favicon is 16×8 cells, centred.
   - C16 and no colour: the picture and the footer read correctly in
     place.
   - Stacked 60×16 is still a 5×2 smudge in half blocks. That is fold 8,
     as expected.

**Fold 15 (occlusion): done.** With a picture shown, the session
backend and protocol toasts are skipped, so they never hold its pixels
back. The footer shows the new value live. Two consequences are folded
below (folds 17 and 18).

Minor polish, folded (none blocks):

17. **`auto` shows in the footer.** The cycle goes `auto → kitty → iterm2
    → sixel → halfblocks → auto`. Without the toast, the click from
    `halfblocks` to `auto` resolves to `halfblocks` again on a terminal
    without pixel graphics. The footer stays the same, so the click looks
    dead. While the choice is `auto`, draw the part as `builtin · auto →
    halfblocks ▸`. It drops in one piece, like the rest of the part.
    Add a test for the footer string.
18. **Toast copy, the rest of fold 15.** When no picture is shown (for
    example, palette use over a text render), the toast still reads
    `Image protocol: auto (halfblocks) (session)`. Change it to `Image
    protocol: auto → halfblocks (session)` so it matches fold 17.
19. **Right gutter for a full-width picture.** At Recast 80×24 the
    37-cell picture touches the right border (`│ ▀▀…▀│`). Text output
    keeps a 1-cell inset on the left only, but a solid block makes the
    missing right gutter obvious. Fit pictures to the inner width minus
    2, centred.
20. **Styled-dump readability.** In the C16 and no-colour snapshots,
    the picture cells are labelled with whichever theme token happens to
    share their colour (`http.version@http.status_3xx`). That is correct
    output but misleading in review. Have the styled dumper print raw
    colours (`#rrggbb` / `c16:3`) for cells inside an `ImagePlacement`.

Folds 8–14, 16 and 17–20 go on the checklist under R3+.

**UX SIGN-OFF [R3]**

## 9. HTML text and source (R4, as built)

*(R4, built; awaiting UX review.)* An HTML response in Render mode shows
**HTML text** under `auto` (until Chromium, R5, exists); `Alt+N` cycles
HTML text → HTML source → Decoded body.

```
┏ ▸ Response · 200 · 2 KiB ━━━━━━━━━━━━━━━━━━━━━━━━━━ Raw ━ Render ━┓
┃ HTML · HTML text ▸                                                 ┃
┃ Home[1] | Docs[2] | Sign in[3]                                     ┃   links: accent, underlined
┃                                                                    ┃
┃ # Sign in to Acme                                                  ┃   headings: `#` per level
┃ Use your work account. Accounts are locked after five failed       ┃   bold / italic / code styled
┃ attempts; see the lockout policy[4].                               ┃
┃ ───────┬────────┬─────                                             ┃   tables with rules
┃ Service│State   │Since                                             ┃
┃ …                                                                  ┃
┃ [4]: https://acme.test/help/lockout                                ┃   link targets as footnotes
```

- **HTML text** lays the page out for the pane's width (headings,
  lists with nested levels indented, tables, block quotes, `<pre>`).
  Links are the accent colour, underlined, numbered `[n]`; their targets
  are listed at the end, muted, under `── Links (shown, never followed)
  ──`. Nothing is followed or fetched (no images, style sheets, frames,
  fonts), no script runs, page colours are ignored (theme colours only, so
  a page cannot hide text or dress up as a hexe warning). Image `alt` text
  is muted.
- **Forms** *(R4 review)*: each form gets a row `form POST /session`
  (method, default `GET`, and action as written), and each control a
  label: `[input: email]` (`=value` when prefilled), `[password:
  password]`, `[hidden: csrf=7f3a9c]`, `[checkbox: remember=on]`,
  `[file: upload]`, `[select: role]`, `[textarea: bio]`, `[button: Sign
  in]`. Muted italic (the form style); values over 120 characters end in
  `…`; escapes inside them are escapes like all text.
- **Links** *(R4 review)*: click a link (or its `[n]`) and open the menu:
  `Go to link [n] target` scrolls to its line in the link list, `Copy
  link [n] target` copies the target as shown. Never followed.
- **Header row** *(R4 review)*: after the renderer, muted, the key that
  cycles and what it shows next, `HTML · HTML text ▸ · Alt+N source`, and
  when the output is cut `· truncated · 256 KiB of 1.2 MiB`. While a Render
  view has focus, the status bar shows `Alt+R raw · Alt+N renderer`.
  Cycle renderer (`render.cycle`, palette "Cycle renderer (this
  response)") is bound to `Alt+N` and `F6` (the non-Alt alternate every
  terminal sends).
- **Escapes.** Every control, bidi or zero-width character is shown as a
  `\u{…}` escape in the escape colour, in text, form labels and link
  targets, whether raw in the bytes or written as a character reference
  (`&#x1b;`; `&#0;` and a raw NUL show as `\u{0}`). In the source, raw
  bytes that are not UTF-8 show as `\xNN` (UTF-8 pages are byte-exact).
  Escapes are laid out at their drawn width, so table rules stay straight
  *(R4 review)*. Up to two combining marks on a letter are drawn (`é`
  written as `e` + U+0301); a third, or one with no letter before it, is
  an escape. The source keeps the editor's model (every mark escaped).
- **Charset** like a browser: byte-order mark, then `Content-Type`'s
  `charset`, then a `<meta>` in the first 1024 bytes, else UTF-8 when the
  bytes are valid UTF-8, else windows-1252. A muted first row names it
  when it is not plain UTF-8: `Charset windows-1251 (from <meta>)`,
  `Charset windows-1252 (nothing declared, not UTF-8)`, `· some bytes are
  not valid UTF-8 (shown as �)`. The source of a non-UTF-8 page is shown
  decoded, with the same row.
- **Limits** (muted rows at the end, never an error): `… laid out the
  first 4 MiB of N bytes`; `… elements nested
  deeper than 200 levels are not shown`; `… stopped after 200000 elements
  and text runs`; `… stopped after 100000 lines`; `… table cells past
  100000 spanned rows and columns are laid out unspanned` (`colspan` /
  `rowspan` read as browsers do, capped at 1000 / 65534). An empty page shows
  `(no text on this page)`. A failure inside the layout library fails
  this render only (`HTML text failed on this page: …`; under `auto` the
  next renderer takes over with a `⚠` row).
- Off the UI thread like every render (§4): charset, parsing and layout
  run on the blocking pool; the render cache keys HTML text by pane width
  too.

## 10. R4 UX review (2026-11-08)

- Sign-off: NO until the form and Alt+N items are done.
- Must: show form controls in text mode (`[input: name]`, `[password:
  name]`, `[hidden: name=value]`, `[button: label]`) plus a `form METHOD
  action` row. (QA-320)
- Must: make the Alt+N source/text switch discoverable. Put "Alt+N
  source" in the subtitle and the status bar. Palette and help list the
  live binding and a non-Alt alternate. (QA-321)
- Should: put a truncation hint in the subtitle, not only in the end row.
  (QA-322)
- Should: add a jump-to-link-n and copy action. Links are never
  followed. (QA-323)
- Should: pad table cells by display width so escapes don't shift rules.
  (QA-324)
- Should: indent nested lists. Allow combining marks after a base letter.
  Render NUL as `\u{0}`. (QA-325, QA-326, QA-327)
- Good: hostile-page escaping, no control leakage, footnote numbering,
  theme-only colours, the 300 ms keep-old-layout resize.
- Checked at 80x24 and 200x60: both OK. Below the minimum, the generic
  too-small state applies.

**Fixed in 97e60ed0** (all items; §9 describes what was built). Notes:
the status bar's quick switch reads `Alt+N renderer` (status hints are
static per pane; the header row names the next renderer, `Alt+N
source`). Nested lists were already indented by `html2text`; a test now
pins it. Link footnotes are muted under a separator; the jump and copy
actions are in the Render view's menu for the link at the caret.

## 11. Chromium (R5, as built)

*(R5, built. Only in builds with the cargo feature `render-chromium`, on
Linux with `bwrap` or `unshare`.)* **Chromium takes a screenshot of the
page**, isolated and with JavaScript off: it is a preview, not a live
browser, and images are not loaded in this release, so a page looks
plainer than it would in a real browser (and a browser exploit is still
possible — the feature is off by default for that reason). Under `auto`,
HTML shows as **Chromium** when it is available: in real pixels with a
pixel protocol (kitty, iTerm2, Sixel), as a half-block picture without
one (renderer audit D3; `[render] chromium_on_halfblocks = false` keeps
HTML text there).
`Alt+N` **or `F6`** cycles Chromium → HTML text → HTML source → Decoded
body (F6 is the non-Alt alternate, shown in the header and status bar for
terminals that swallow Alt chords).

```
┏ ▸ Response · 200 · 1 KiB ━━━━━━━ Raw ━ Render ━┓
┃ HTML · Chromium ▸ · Alt+N / F6 text            ┃
┃ ▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀┃   the page, pane-wide, from the top
┃ …                                              ┃   (pixels over the half blocks)
┃ HTML · 470 × 2000 px · 9 requests blocked      ┃   footer: size, blocked counter
┗━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┛
```

- The page is one screenshot of the whole page at the pane's width (cells
  × the cell width the terminal reported; `[render.chromium] viewport`
  fixes it). It is drawn from the top-left at the pane's width (a page
  narrower than the pane keeps its width) and **scrolled**, not fitted:
  ↑ ↓ PgUp PgDn Home End and the wheel move it by rows; only the visible
  slice is scaled and encoded (off the UI thread, like pictures).
- Resizing the pane keeps the old picture and renders again for the new
  width 300 ms after the size settles (as HTML text reflows).
- Footer: `HTML · <w> × <h> px · N requests blocked · M images from history
  · builtin · kitty ▸`, dropping whole parts when narrow (backend, protocol,
  then `HTML ·`, then the size; the counters go last). Non-image requests
  are always refused. With `[render.chromium] images = "history-only"` (the
  default, R6) an image whose exact URL is in **this project's history** is
  served from history — decoded and magic-checked, no network — and counted
  in `M images from history`; an image not in history is refused and counted
  in `N requests blocked`. `images = "none"` refuses every image. Live
  in-scope fetching (`history+live-in-scope`) is a **per-project opt-in**
  (R10), OFF by default and set only in a project's own
  `[settings.render.chromium] images` (global config still warns and falls
  back to history-only). The other way round, `binary` is **global config
  only**: a project's `[settings.render.chromium] binary` is dropped and a
  warning toast at start says `Project: [settings.render.chromium] binary
  ignored; set [render.chromium] binary in config.toml` (PT-L3.0: a project
  received from someone else never names the program hexe starts). When a project opts in, an image not in history is
  fetched live with hexe's own client — GET only, no cookies, scope-checked
  per hop, ≤3 redirects — and counted in a `K live` footer part; it still
  has to pass the magic-byte image check. A project without the opt-in never
  fetches (zero egress); opting in shows a start-up notice because it changes
  that guarantee.
- A page taller than 16 000 px (or 16 Mpx) is cut, with a muted row
  `Page cut at 16000 px of 23000 px` above it. Both numbers are the
  page's CSS pixels at every `[render.chromium] scale` (renderer audit
  run 3, S7): at scale 2 the picture is cut at 16 384 device px and the
  row says `Page cut at 8192 px`.
- **Wider than the viewport** *(renderer audit run 5, R5-1; it used to be
  cut at the viewport's width, silently)*: the page is still laid out for
  the viewport, but the screenshot takes its whole laid-out width
  (`scrollWidth`), up to a cap. The width and the height share the 16 Mpx
  budget, so a wider capture reaches less far down: the cap is the width
  that still leaves 2400 CSS px (three viewports) of height — 6990 px at
  scale 1, 1747 CSS px at scale 2 — and a 3000 px page at scale 1 is
  captured 5592 px deep instead of 16 000. A page wider than the cap is
  cut there, with the muted row `Page cut at 6990 px of 20000 px wide`
  (CSS px, like the height cut).
  The viewport is drawn at the pane's width as before; the rest is the
  same scale and **pans**: `←` `→` (8 columns), `Shift+←` `Shift+→` (the
  edges), the horizontal wheel or `Shift`+wheel, and the `render.pan_*`
  actions (palette; no default chord). The footer leads with where the
  view is, `↔ 940–1410 of 1410 px` (visible CSS px of the captured
  width), kept longest; it shows whenever the page is wider than the pane.
  Only the visible slice (rows and columns) is scaled and encoded.
- A page that tries to navigate (meta refresh, link target) or open a
  window is abandoned: under `auto` HTML text shows with the warning row
  `Chromium failed: the page tried to navigate to … · blocked · showing
  HTML text`; chosen with `Alt+N`, it is the failure.
- **Pending** names the renderer and shows elapsed against the hard
  timeout: `⠋ Rendering with Chromium… 4s / 10s` (the timeout is
  `[render.chromium] timeout_secs`, up to 30 s; a first render also starts
  the browser, a second or two). On timeout the render fails with
  `✗ render timed out after 10 s` and, under `auto`, hands over to HTML
  text with a warning row; the Failed header still names the renderer
  (`HTML · Chromium`).
- **Unavailable or failed is never silent, including under `auto`**: a
  fault (`chromium not found`; `sandbox could not start: <Chromium's
  reason>`; `could not start: <reason>` — e.g. a `$TMPDIR` too long for
  the sandbox socket) shows as a **visible ⚠ warning row**,
  `Chromium unavailable (<reason>) · showing HTML text`, while the
  fallback renderer draws. Expected facts (`not compiled in`,
  `no terminal graphics` — the terminal has no pixel protocol **and**
  `[render] chromium_on_halfblocks = false`) are a muted build row
  (`Chromium unavailable (no terminal graphics) · showing HTML text`)
  **only when `html = "html.chromium"` is pinned**; under `auto` they
  are no row at all: the next renderer is picked without a word
  (renderer audit run 3, S10).
  Since renderer audit D3 a half-block terminal (no pixel protocol,
  `protocol = "halfblocks"`, tmux without a detected protocol) gets the
  Chromium page too, drawn as half blocks (`HTML · … px · halfblocks`
  in the footer): low resolution, but layout and colours read.
  *(CQ-13: half blocks do not make `PDF (hayro)` unavailable; the cycle
  keys and an explicit choice get it, `auto` prefers text there.)*
  A failed launch is not retried until the settings change
  (changing `[render.chromium] binary` retries). Chromium is never
  offered by the cycle keys when unavailable.
- Leaving the tab mid-render cancels the render so a slow page does not
  keep a browser busy unseen; returning renders it again.

## 12. R5 UX review (2026-11-09)

### R5 UX review (2026-11-09): changes requested
Verdict: Chromium is clearly named (`HTML · Chromium ▸`) and the unavailable
reasons are specific and honest. Three items to fix first.
1. Header/status hint show only `Alt+N`; add `F6` (non-Alt alternate) to the
   header or status bar when Chromium is an option. docs/ux/render.md §11 should say F6 cycles.
2. Pending shows a bare `Rendering…`. Name the renderer, show elapsed /
   timeout (up to 30 s), and document the timeout failure text; add a snapshot.
3. Keep the `Chromium unavailable (<reason>) · showing HTML text` row visible
   (not muted) while the fallback is shown; add snapshots for it and for failure.
Should:
4. Alt+N never offers an unavailable renderer, so a user who picked Chromium and got the fallback can't cycle back to the reason — reword or give a way back.
5. Say why the feature is off by default (it launches a real browser on untrusted HTML); lead with: the section has no effect unless the build has the feature.
6. Explain `no terminal graphics` and the auto fallback via the `protocol` key in CONFIG.md.
7. Soften safety wording: the renderer produces a screenshot, a browser exploit is still possible, and the page looks different from a real browser because images are not loaded in this release (footer/notice, not only the config table).
Not signed off until 1-3 are done.

**Fixed in this R5 review round.** MUST 1–3: the header shows every
deliverable cycle key (`Alt+N / F6`) and the status bar appends the
alternate (`M-N/F6`); pending reads `Rendering with Chromium… 4s / 10s`
(snapshot `render_pending_chromium_80x24`); the unavailable/failed reason
is a visible ⚠ row under `auto` too (snapshots
`render_chromium_unavailable_80x24`, `render_chromium_timeout_80x24`), and
a timeout under `auto` now hands over to HTML text. Should 4: the warning
row keeps the reason on screen while the fallback draws, so it is no
longer hidden behind a renderer the cycle keys skip. Should 5–7: CONFIG.md
leads with "no effect unless the build has the feature" and why it is off
by default; `no terminal graphics` and the `protocol` fallback are
explained; the footer/notice and this section say it is a screenshot with
images off, a preview, exploit still possible. Hands-on fixes: QA-540
(long `$TMPDIR` → a short sandbox base and an actionable reason), QA-543
(leaving the tab cancels the render), QA-544 (Chromium's scratch dirs are
kept inside the profile and deleted with it).

## 13. PDF renderer (R7)

`pdf.hayro` renders a PDF response as pictures: the first pages, rasterised
by the pure-Rust [`hayro`](https://docs.rs/hayro) engine, composited top to
bottom on a white canvas and drawn at the pane's width — scrolled like a
long HTML page, not fitted. It is compiled in only with the cargo feature
`render-pdf-hayro` (off by default; `cargo build -p hexe-tui --features
render-pdf-hayro`). Like Chromium it is what `auto` shows only with a
pixel graphics protocol (kitty, iTerm2, Sixel); with half blocks `auto`
shows `PDF text`, and `PDF (hayro)` is offered by the cycle keys and by
`[render.renderer] pdf = "pdf.hayro"`, drawn in half blocks (CQ-13). The
footer shows `PDF · W × H px`.

- **Pending** names the renderer and shows elapsed against the hard
  timeout, as Chromium does: `⠋ Rendering with PDF (hayro)… 2s / 10s`.
- **Unavailable or failed is never silent, including under `auto`**: the
  reason shows as a visible ⚠ warning row while `body` draws — `not
  compiled in` (a muted build row), `no terminal graphics`, `could not
  parse the PDF`, `render timed out after 10 s`, and a worker that cannot
  be launched reads `PDF worker could not start (<detail>)` (header
  `PDF · PDF (hayro)` when it was the chosen renderer).
- **Reduced isolation is shown (QA-701).** When no namespace wrapper is
  found (neither `bwrap` nor `unshare`, or off Linux) the worker is
  **resource-limited** but not network-isolated, so the picture carries a
  persistent warn row `⚠ no network sandbox (bwrap/unshare not found)`.
  Egress is still zero — hayro opens no sockets — so the row is a
  defence-in-depth note, not a breach warning; the docs stay honest about
  the difference.
- **The page count is never dropped silently.** When the document has more
  pages than were drawn, a muted row reads
  `showing pages 1–N of M (max_pages K)`. A PDF makes no
  network requests, so the footer carries **no** "requests blocked"
  counter (unlike a Chromium screenshot).

Nothing untrusted runs in hexe itself: hexe re-invokes itself as the hidden
`hexe --render-worker pdf`, hands it the raw PDF over a pipe and reads back
one PNG. "Sandboxed" is used only when a namespace wrapper is in use;
otherwise the worker is "resource-limited". The worker:

- runs in a **network namespace** where Linux `bwrap`/`unshare` is present
  (none, or off Linux: it runs directly, resource-limited only — hayro
  opens no sockets either way, so a PDF never causes an outbound
  connection; this is asserted by an egress test that feeds a PDF whose
  actions all point at a local sink and checks the sink stays at zero
  connections);
- drops its own **address-space, CPU-time and open-file limits** (`rustix`
  `setrlimit`, applied with or without a namespace) and inherits no
  descriptors beyond its pipe;
- is **killed (SIGKILL, whole process group)** if it overruns the render
  timeout or the tab is left mid-render;
- renders **at most `[render.pdf] max_pages` (≤ 20) pages** at `dpi`
  (≤ 200), input ≤ 32 MiB, total output ≤ 16 Mpx — caps settings may only
  lower.

hayro has no JavaScript engine and interprets page content streams only, so
a PDF's `/OpenAction`, `/Launch`, `/URI`, `/GoToR`, form submissions and
embedded files are inert — the attack surface is absent, not disabled. A
malformed, truncated or oversized PDF faults cleanly (`could not parse the
PDF`) instead of hanging or crashing.

### 13.1 PDF text (`pdf.text`, R8)

`pdf.text` extracts a PDF's page text and shows it in a **read-only text
view** — the same styled-text surface as `html.source` / the decoded body,
with the editor's glyph rules (control bytes and bidi/zero-width characters
become visible escapes, so a hostile PDF cannot emit terminal sequences).
It is one of the renderers cycled with `Alt+N` / `F6`, alongside `pdf.hayro`
(pictures) and `body`.

- It runs in the **same** sandboxed `hexe --render-worker pdf` subprocess as
  the rasteriser (a mode byte selects render vs. text), so every isolation
  layer above applies unchanged and **egress stays zero** — the hostile-PDF
  egress test runs in text mode too.
- It needs **no graphics protocol**, so on a terminal without pixels `auto`
  resolves a PDF to `pdf.text` (then `body`), and it is always reachable with
  `Alt+N`.
- Notices come through as text rows: `⚠ no network sandbox (bwrap/unshare not
  found)` when isolation is reduced, `text from pages 1–N of M` when the page
  cap bit, and `… text truncated` at the 1 MiB output cap.
- Extraction is **best-effort and font-naive** (hayro 0.4 has no text API;
  hexe walks the content stream and decodes show-text operands as Latin-1).
  Plain PDFs read cleanly; CID/Type0 fonts with a custom encoding can be
  garbled, and a scanned (image-only) PDF yields `(no extractable text …)`.
  The view never claims more than it delivers.

### 13.2 Further PDF engines (reserved seams, R8)

`pdf.pdfium` and `pdf.mupdf` are renderer ids and `[render.renderer] pdf`
values, but their engine support is **not built** in this release — they are
cargo-feature seams (`render-pdf-pdfium`, `render-pdf-mupdf`) that register an
always-unavailable stub. Picking one shows one honest line and `auto` falls
through to `pdf.hayro` / `pdf.text` / `body`; no stub ever renders with less
isolation. **MuPDF is AGPL-3.0** and is kept out of default features, release
binaries and `cargo install` defaults on purpose (see `docs/CONFIG.md`).

### R7 UX review (2026-11-10)
Verdict: changes requested.
OK: pending names the renderer with elapsed/timeout; unavailable and failed reasons are visible ⚠ rows
(as R5); the header is shared with Chromium (Alt+N/F6); CONFIG states the off-by-default rationale and
that the attack surface is absent, not disabled.
Must: (1) QA-701 — when neither bwrap nor unshare is found, the footer shows `⚠ no network sandbox
(bwrap/unshare not found)`; the docs say "sandboxed" only with a namespace, otherwise "resource-limited".
(2) Multi-page — when pages_rendered < pages_total, show `showing pages 1-N of M (max_pages)`; no
silent drop.
Should: (3) worker spawn failure reads `PDF worker could not start (<detail>)`, with a snapshot test.
(4) CONFIG [render.pdf] leads with the off-by-default and subprocess rationale.

**Fixed in this round.** MUST 1 (QA-701): a PDF rendered without a namespace carries a persistent
`TextStyle::Warn` row `⚠ no network sandbox (bwrap/unshare not found)` (wired through
`PageInfo::pdf: Option<PdfInfo>` → the render-notice area, the same place as "Page cut"; more visible and
never truncated than a footer segment, and the footer no longer shows a misleading "0 requests blocked"
for a PDF). Docs here and in CONFIG say "sandboxed" only with a namespace, "resource-limited" otherwise,
and stay honest that egress is zero regardless because hayro opens no sockets. MUST 2 (multi-page): a
muted row `showing pages 1–N of M (max_pages K)` replaces the silent drop; snapshot
`render_pdf_capped_80x24`. SHOULD 3: a spawn failure is surfaced as `PDF worker could not start
(<detail>)` (header `PDF · PDF (hayro)` when chosen); snapshot `render_pdf_worker_failed_80x24` beside
the Chromium-unavailable one. SHOULD 4: CONFIG `[render.pdf]` leads with the off-by-default + subprocess
rationale before the build command.
