# Render — HTML, image & PDF preview

> A Render view beside the raw response: decoded bodies, pictures, HTML as text or a
> sandboxed screenshot, and PDFs — every untrusted renderer isolated. Part of the
> wiki; see [Architecture](../01-Architecture.md) and the
> [Tutorials](../10-Tutorials.md).

## Purpose

Wherever a response is shown (Proxy history, Recast, Oracle), a **Render** chip
toggles the raw editor for a rendered view of the body: a decoded text/hex dump, a
raster image or SVG, HTML as reflowed text or a browser screenshot, or a PDF. The
guiding constraint is that **the bytes are hostile** — a response body is attacker
controlled — so every renderer that interprets rich content runs isolated, and the
view is honest about what it is (a preview, images off, exploit still possible).

## How it works

### The pipeline

Drawing reads only a finished result; the actual work is a request to the engine
(`EngineHandle::render` → `EngineNotice::Rendered`, `crates/hexe-tui/src/engine/
render.rs`) that hashes, decodes, classifies and renders on tokio's blocking pool
under a hard timeout (never block the UI thread, rule 5). Two run at once; moving off
a row cancels the previous request; results are cached by response digest × renderer
choice. The classifier `crates/hexe-core/src/render/classify.rs` decides the
`Category` **by the bytes** (`classify`, `:40`; `is_image`, `:115`; `image_mime`,
`:122`) — a `Content-Type` that disagrees with the bytes becomes a `⚠` row. The
renderer registry (`render/registry.rs`) resolves `auto` or an explicit
`[render.renderer]` id to an available renderer and records any fallback.

### HTML text & source (R4)

`html.text` (the default for HTML under `auto`, `render/html.rs`) lays the page out
for the pane width with **`html2text`** (DOM pruned first — depth 200, 200k nodes,
`colspan`/`rowspan` budget). Links are numbered footnotes **shown, never followed**;
nothing is fetched (no images, styles, frames, fonts), no script runs, and page
colours are ignored (theme colours only, so a page cannot dress up as a HEXE
warning). Charset is resolved browser-style (BOM → Content-Type → `<meta>` prescan →
UTF-8 sniff → windows-1252, `render/charset.rs`). `html.source` is core `StyledText`
with markup tokens, sharing the Render view's scrolling and selection. Every control,
bidi or zero-width character is a visible `\u{…}` escape, so a hostile page cannot
emit terminal sequences.

### Sandboxed Chromium (R5, feature `render-chromium`)

`html.chromium` **screenshots** the page with JavaScript off (`chromiumoxide`,
`crates/hexe-core/src/render/chromium/`). It is off by default because it launches a
real browser on untrusted HTML. HEXE — not chromiumoxide — launches it inside a
network namespace: `bwrap --unshare-net` (else `unshare --user --net`), then
Chromium with `--remote-debugging-pipe`; `render::chromium::bridge` serves that pipe
as a one-shot loopback WebSocket (random path token, no `Origin`, size caps) for
`Browser::connect`. Content is set via CDP `Page.setDocumentContent` on
`about:blank` (no JS). **Image policy (R6):** `Network.setBlockedURLs` pre-empts the
fetch layer; with the default `images = "history-only"` an image whose exact URL is
in *this project's history* is served from history — decoded and magic-checked, no
network — and everything else is `failRequest(BlockedByClient)`. Live in-scope
fetching is a per-project opt-in (R10), off by default, and a project without it has
**zero egress**. A page that tries to navigate or open a window is abandoned with a
visible warning.

### Image backends (R3)

A raster image or SVG is drawn by one of **two backends**
(`crates/hexe-tui/src/render_view/image/`):

- **`builtin`** (default): HEXE's own **kitty** (`a=T`, RGB, zlib, chunked),
  **iTerm2** (PNG), **Sixel** (fixed 6×6×6 cube) and **half-block** encoders — safe
  Rust, MSRV 1.88, and **never touches tmux**. Half blocks are drawn first (what a
  terminal without the protocol keeps showing) with pixels layered over after the
  frame; a menu/dialog over the picture removes the pixels and they return on close.
- **`ratatui-image`** (optional, feature `render-ratatui-image`, Rust ≥ 1.90): drawn
  as a widget; under tmux only with `allow_tmux_passthrough = true`, because its
  `Picker` runs `tmux set -p allow-passthrough on`.

SVG decodes with `resvg`/`usvg` **without a font database** (so `<text>` is not
drawn — a muted note says so), and a `<image href>` resolver that only accepts
sniffed `data:` rasters within caps. Terminal graphics are detected once at startup
by the A6 probe. Full UX in [`docs/ux/render.md`](../../ux/render.md).

### PDF via hayro in a sandboxed subprocess (R7, feature `render-pdf-hayro`)

`pdf.hayro` rasterises the first pages with the pure-Rust, `#![forbid(unsafe_code)]`
**`hayro`** (pinned `=0.4.0` for MSRV 1.88). Nothing untrusted runs in the main
process: HEXE re-invokes **itself** as the hidden `hexe --render-worker pdf`
(`crates/hexe-tui/src/cli.rs:143`, `main.rs:326`; worker in
`render/pdf/worker.rs`), hands it the raw PDF over a pipe and reads back one PNG. The
worker runs in a **network namespace** where available
(`bwrap`/`unshare`, `render/pdf/sandbox.rs`), drops its own address-space / CPU /
open-file rlimits (`rustix`), inherits only its pipe, is SIGKILLed (whole process
group) on timeout, and clamps pages ≤ 20, DPI ≤ 200, input ≤ 32 MiB, output ≤ 16
Mpx. hayro interprets page content streams **only** — no JavaScript, `/OpenAction`,
`/Launch`, `/URI`, forms or embedded files exist in it, so that attack surface is
**absent, not merely disabled**. Egress is zero either way (hayro opens no sockets —
asserted by a hostile-PDF egress test). `pdf.text` (R8) extracts page text in the
same sandboxed worker, needing no graphics protocol. `pdf.pdfium` / `pdf.mupdf` are
reserved feature stubs (MuPDF is AGPL and kept out of default builds).

### Per-project & saved overrides

Renderer choice, image backend/protocol and Chromium image policy are config
(`[render]`, `[render.chromium]`, `[render.pdf]`). "Save as default" writes the
shown renderer into `config.toml` with `toml_edit` (comments kept, atomic, off the UI
thread). The live-image opt-in is set *only* in a project's own
`[settings.render.chromium]` — global config warns and falls back to history-only.
The browser `binary` is the reverse: global config only; a project's value is ignored
with a warning, so a shared project cannot name the program hexe starts.

## Design choices & rationale

- **The bytes are hostile; isolate what interprets them.** HTML text and SVG drop
  everything risky (no fetch, no script, no fonts, theme colours only); Chromium and
  PDF run in a network namespace HEXE itself sets up, so even a browser or parser
  exploit cannot reach the network. "Sandboxed" is claimed only when a namespace is
  in use — otherwise "resource-limited" — and the UI says which.
- **HEXE owns the launch, not the library.** Chromium and the PDF worker are started
  by HEXE with fixed flags inside the sandbox, never by the renderer crate, so there
  is no `no_sandbox` path to trip over.
- **Zero egress by default, opt-in made loud.** A Chromium screenshot serves images
  only from your own history; live fetching is per-project, off by default, and shows
  a start-up notice because it changes that guarantee. A PDF never makes a network
  request at all.
- **Two image backends, builtin first.** The default encoders are safe Rust on MSRV
  1.88 and never mutate the user's tmux; `ratatui-image` is an off-by-default feature
  precisely because its `Picker` silently flips a tmux option.
- **MSRV drove the pins.** hayro `=0.4.0` (not 0.5+, which needs Rust 1.89–1.92) and
  `chromiumoxide =0.9.1` keep the whole tree on 1.88; optional-dep features mean their
  newer transitive crates are listed in the lockfile but never compiled by default.
- **Honest, never silent.** Unavailable or failed renderers show a visible `⚠` reason
  while the fallback draws; a cut page, a capped page count, a non-UTF-8 charset and a
  reduced sandbox all get their own row. A Render pane never looks broken without
  saying why.
- **Rendering is a pure function of state** (rule 4): draw records hit regions and
  image placements; builtin escapes are written after `term.draw`.

## Use cases

- **Read a gzip/brotli body** as decoded text or a hex dump without leaving the
  response.
- **Preview an HTML page** as reflowed text (links shown, never followed) or, with
  the feature on, a true screenshot — safely.
- **Inspect an image or SVG** inline in a graphics-capable terminal.
- **Open a PDF response** rasterised, or extract its text, with no risk of its
  actions firing.

## See also

- [Home](../Home.md) · [Architecture](../01-Architecture.md) (rule 4 rendering, rule
  5 off-thread) · [Tutorials](../10-Tutorials.md)
- Siblings: [Proxy & capture](proxy.md) (where responses come from),
  [Recast & send plans](recast.md) and [Oracle / OAST](oracle.md) (other Render
  hosts), [Transaction store](store.md) (the history the image policy reads),
  [TUI shell](tui-shell.md) (the editor and styled-text surfaces Render reuses)
- Reference: [`docs/ux/render.md`](../../ux/render.md), `docs/design/render-tab.md`,
  [`CLAUDE.md`](../../../CLAUDE.md) (the R-series decision log)
