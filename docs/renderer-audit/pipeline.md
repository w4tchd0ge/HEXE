# Chromium render pipeline — map (before the audit)

Branch `renderer-audit`, base `main` `efc18f80` (2026-11-29). Paths are relative to the repo
root; `core/` = `crates/hexe-core/src/`, `tui/` = `crates/hexe-tui/src/`. Read-only code map;
the audit runs (`run-N/`) test it on real terminals.

```
 HTML body (history / Recast / Oracle response)
   │  RenderRequest{ params = pane width in cells }            core/render/mod.rs:116, :644-657
   ▼
 [1] CAPTURE  headless Chromium in bwrap/unshare (no net)       core/render/chromium/args.rs:109-248
     viewport W = cells × cell_px.w  (clamp 320..2560)          core/render/chromium/mod.rs:117-127, :290-303
                 cells = 0 on the first request → W = 1024 !    chromium/mod.rs:65, tui/render_view/draw.rs:396
     viewport H = 800 CSS px                                    core/render/chromium/lockdown.rs:22
     DPR (deviceScaleFactor) = 1.0  ← fixed                     core/render/chromium/host.rs:787-797, :994
     Page.setDocumentContent → load (3 s + 150 ms settle)       host.rs:89-92, :961-968
     Page.captureScreenshot PNG, full page, captureBeyondViewport
       height ≤ min(16 000, 16 Mpx / W)                         lockdown.rs:25-28, :141-150
   ▼
 [2] TRANSPORT  base64 → PNG → image::decode → RGBA8            host.rs:1001-1004, chromium/mod.rs:189-218
     cached as Arc<Rendered>, key {sha256, renderer, cells}     core/render/cache.rs:16-24, service.rs:291-296
   ▼
 [3] PLACE + CROP  page_view(): cols = min(pane, ceil(W/cw)),   tui/render_view/image/mod.rs:584-609
     s = cols·cw / W; rows = min(ceil(H·s/ch), pane h);
     crop = visible slice for page_top (scroll)                  image/mod.rs:538-556
   ▼
 [4] RESIZE  (Triangle filter each time)
     a) half blocks ALWAYS: crop → cols × 2·rows                tui/render_view/image/halfblocks.rs:31-41, :77-82
     b) pixel protocols: crop → cols·cw × rows·ch (≤ 4096/side)  image/mod.rs:65, :658-666
     c) the TERMINAL rescales again if its real cell ≠ cell_px  (kitty c=/r=, iTerm2 width=/height= in cells)
   ▼
 [5] ENCODE  off the UI thread (spawn_blocking)                 tui/engine/mod.rs:1125-1142
     kitty: a=T f=24 zlib, 4 KiB chunks, new id per encode,     image/kitty.rs:16-97
            tmux-wrapped when TERM/TERM_PROGRAM say tmux
     iTerm2: PNG, OSC 1337 width/height in cells,               image/iterm2.rs:14-35
             preserveAspectRatio=0
     Sixel: fixed 6×6×6 cube, floor bucketing, no dithering,    image/sixel.rs:16-68
            never tmux-wrapped
     half blocks: ▀ fg/bg; 256/16 nearest, no dithering          halfblocks.rs:55-116
     (optional ratatui-image backend: own fit/resize)            image/rimage.rs:40-77
   ▼
 [6] DRAW  ratatui writes half blocks + ImagePlacement (hit map)  tui/render_view/draw.rs:665-742
     after term.draw: ImageLayer::sync — kitty delete by id,     tui/render_view/image/layer.rs:42-97
     Sixel/iTerm2 rely on cells being overwritten; any overlay   image/mod.rs:509-525
     occludes every placement; cache 64 MiB LRU by ImageKey     image/mod.rs:72, :306-333
     (key includes crop → every scroll step is a new encode)
```

## Cell pixel size and protocol detection

| Step | Where | Notes |
|---|---|---|
| Probe at startup: kitty `a=q`, `CSI 16t`, `CSI 14t`, DA1; 1 s cap | `tui/terminal/probe.rs:84-160` | only unix, `[render] enabled`, protocol not forced to half blocks (`tui/app.rs:8034-8052`) |
| Cell px precedence | `tui/render_view/graphics.rs:209-219` | `[render] cell_px` → `16t` → window px ÷ cells (`app.rs:1463-1473`) → default 10×20 |
| Re-detection | `app.rs:1393-1411`, `:1549`, `:1594-1610` | on config reload / protocol switch only — **not on resize or font change** |
| No `TIOCGWINSZ` `ws_xpixel` path | — | grep finds none |
| Clamps | `image/mod.rs:69`, `:167-170` | encode clamps cell to 1..=64; Chromium viewport uses the unclamped value |
| Protocol order | `graphics.rs:186-228` | kitty reply → iTerm2 env vars → DA1 Sixel bit → half blocks; `[render] protocol` overrides |
| tmux | `graphics.rs:62-92` | detected by `TERM`=tmux*/`TERM_PROGRAM`=tmux only; tmux answers `16t` with its own guess (QA-2593/2594); `allow_tmux_passthrough` gates ratatui-image only |
| Chromium needs a pixel protocol | `chromium/mod.rs:243-245`, `render/mod.rs:227-229` | half-block-only terminals do not get the Chromium renderer under `auto` |

## User settings that affect pictures

| Key | Default | Range |
|---|---|---|
| `[render] protocol` | `auto` | `auto, kitty, iterm2, sixel, halfblocks` |
| `[render] image_backend` | `builtin` | `builtin, ratatui-image` (feature `render-ratatui-image`, Rust ≥ 1.90) |
| `[render] cell_px` | `"auto"` | `[w, h]`, 1..=64 each |
| `[render] allow_tmux_passthrough` | false | |
| `[render] cache_mb` | 128 | ≤ 1024 |
| `[render.chromium] viewport` | `auto` | 320..=2560 px |
| `[render.chromium] timeout_secs` | 10 | 1..=30 |
| `[render.chromium] images` | `history-only` | `none`, `history-only` (live only in project config) |

There is no DPR, quality, filter or max-height setting (16 000 px / 16 Mpx are constants).

## Where resolution or fidelity can be lost (hypotheses for the audit)

| # | Loss / risk | Where | Expected symptom |
|---|---|---|---|
| H1 | DPR fixed at 1; text drawn at 1 CSS px = 1 device px | `host.rs:792`, `:994` | small, soft text whenever the terminal draws more pixels per cell than cell_px says (HiDPI, large fonts) |
| H2 | First request has `cells = 0` → 1024 px viewport | `draw.rs:396`, `chromium/mod.rs:65`, refit `render_view/mod.rs:865-878` | first picture downscaled (blur) or a second render shortly after (flicker) |
| H3 | Resize chain: page → (Triangle) → `cols·cw × rows·ch` → terminal rescale | `image/mod.rs:584-666`, `halfblocks.rs:31-41` | blur whenever `s ≠ 1` or the real cell ≠ `cell_px` |
| H4 | Cell size detected once; tmux and some terminals report wrong/none; default 10×20 | `graphics.rs:209-219`, `app.rs:2298-2319` | wrong aspect, wrong viewport, stretched text after font/zoom change |
| H5 | iTerm2 `preserveAspectRatio=0` with cell-based size | `iterm2.rs:14-35` | stretched pictures when cell_px is wrong |
| H6 | Sixel 216-colour cube, floor buckets, no dithering | `sixel.rs:16-30` | banding, shifted greys, unreadable light-grey text |
| H7 | Sixel bigger than its rect is never cleared | `layer.rs`, ratatui cell diff | stale pixels outside the pane after resize/tab switch |
| H8 | Vertical stretch of the last/short slice (≤ 1 cell) | `image/mod.rs:591-601` | squashed/stretched bottom slice |
| H9 | Every scroll/resize/re-render is a cache miss; spinner replaces the picture | `image/mod.rs:174-187`, `draw.rs:691-742` | flicker on scroll, resize, tab switch |
| H10 | `MAX_ENCODE_SIDE` 4096; cell > 64 px clamped | `image/mod.rs:65`, `:69` | downscale then upscale on 4K panes / huge fonts |
| H11 | Sixel never tmux-wrapped; kitty under tmux needs `allow-passthrough` | `sixel.rs:7-8`, `kitty.rs:39-53` | no image or garbage under tmux |
| H12 | Overlays/toasts occlude every placement | `image/mod.rs:509-525` | picture vanishes while a toast shows |
| H13 | Page cut at 16 000 px / 16 Mpx | `lockdown.rs:25-28` | very long pages end early (a note is shown) |

## How to run it

- Build: `cargo build -p hexe-tui --features render-chromium` (needs Linux, a system Chromium on
  `PATH`, and `bwrap` or `unshare` with user+net namespaces).
- In the app: the Render view of Proxy history / Recast / Oracle responses; `render.toggle`
  (`Ctrl+Shift+E` / `Alt+R`), `render.cycle` (`Alt+N` / `F6`); arrows, PgUp/PgDn, Home/End and the
  wheel scroll the page. Under `auto`, Chromium is used only when a pixel protocol is active.
- Content: send HTML through the proxy from a loopback origin (or `hexe --example`'s demo shop).
- Existing tests: `core/render/chromium/tests.rs` (real browser, skipped without one),
  `tui/render_view/tests/chromium_r5.rs` (snapshots).
