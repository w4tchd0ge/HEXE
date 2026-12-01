# Render tab — design (Phase R)

Status: **R1 done; R2 skeleton built** (core `hexe_core::render`, `[render]`
settings, probe graphics detection, `EngineHandle::render`, Raw | Render
chips; UX in `docs/ux/render.md`). Deviations from this design, decided in
R2: `ratatui-image` is not a dependency yet (its ratatui-0.30 releases need
Rust 1.90; see CLAUDE.md), so R2 carries the detected protocol and cell size
for R3; the R2 renderer is `body` (the decoded body as text or hex), the last
step of every `auto` order; the cache key is digest × quick-switch choice ×
params (the `auto` resolution depends on settings, which clear the cache).
R3 (pictures) deviations: two image backends selected by `[render]
image_backend` — hexe's own encoders (`builtin`, default) and
`ratatui-image` behind the off-by-default feature `render-ratatui-image`
(Rust ≥ 1.90); `[render] graphics` is now `protocol` (old name still read);
usvg is built without `text` (no font database at all); under `auto` a
renderer that fails on its input hands over to the next one with a note.
R3 QA: resvg has no limits of its own, so `render::svg_budget` walks the
converted tree first and refuses an SVG whose upper-bound cost is over
2^29 pixel operations or 256 MiB of live layers (morphology / convolve /
turbulence kernels, kept filter results, nested isolated groups, pattern
tiles, dashes, absurd blur deviations); decoder and rasteriser panics
on crafted input are contained to the render (`hexe_core::contain`, the
panic hook only logs them). See `docs/ux/render.md` §7 and CLAUDE.md.
R5 (Chromium, feature `render-chromium`) deviations: CDP crosses the
namespace as `--remote-debugging-pipe` (the browser's fds 3/4, handed over
by `/bin/sh` redirections, no in-namespace bridge process and no loopback
interface needed) and hexe relays it to a one-shot loopback WebSocket for
chromiumoxide (`render::chromium::bridge`); content goes in with
`Page.setDocumentContent` (chromiumoxide's `set_content` runs JavaScript);
no `<base href>` yet (R6 needs it for image lookups); off Linux, or
without `bwrap`/`unshare`, Chromium is unavailable rather than "reduced
isolation"; the image policy is `none` whatever `[render.chromium] images`
says until R6.
Roadmap items: `PROJECT_CHECKLIST.md` → Phase R.

## 1. Summary and motivation

Intercepting-proxy tools let a tester *see* a response: an HTML page, an image, a PDF.
hexe today only shows bytes (the C3 editor, hex view for binary). A Render
tab next to the raw response makes it faster to recognise login pages,
error pages, CAPTCHAs, generated documents and image-based leaks.

The catch is that every response body is attacker-controlled. Rendering
HTML/SVG/PDF is the most dangerous thing a security tool can do with
hostile input: it can leak the tester's IP to the target (tracking pixels,
CSS imports, fonts, prefetch), execute code, or hang the UI. This design
treats isolation as a hard requirement that no setting can weaken.

## 2. Where this fits in the current codebase

| Concern | Today | Consequence for Render |
|---|---|---|
| Message model | `hexe_core::http::HttpMessage` (raw bytes authoritative, `body_detection()` → `Detection { kind: BodyKind, content_encoding: Vec<ContentCoding>, chunked, … }`) | Render consumes `HttpMessage`, never mutates it. |
| Body decoding | **Not done in `http`.** `Detection` only *reports* `ContentCoding::{Gzip, Deflate, Brotli, Zstd}` and `chunked`; the editor shows encoded bodies in hex. `transmuter::Transform::{GzipDecode, DeflateDecode}` (then `decoder::`) exist (capped by `transmuter::MAX_DECOMPRESSED_LEN` = 64 MiB); **no Brotli/Zstd decoder; no de-chunking** (open follow-up "C3/B4 — chunked bodies"). | **New prerequisite R1:** `hexe_core::http::decode` producing the *decoded body* (de-chunk → content-codings in reverse order) with size caps. |
| Content sniffing | `http::body::detect` sniffs JSON/HTML/XML/…; `BodyKind::Binary(BinaryKind::Image)` from Content-Type/magic. | Render needs its own **magic-byte** classifier over the *decoded* body (§4.2); it may reuse `detect` helpers but must not trust Content-Type. |
| Response views | Read-only C3 `Editor` panes: Proxy › HTTP history Request/Response (`tools/proxy/mod.rs` `viewer()`, cut to `VIEW_LIMIT` = 256 KiB), Recast response (`tools/recast/render.rs`), Proxy › Intercept (editable), Oracle detail (`tools/oracle/`, already has Request/Response chips). | Add a **Raw \| Render** chip pair to *response* panes (same pattern as Oracle's chips). Render reads the **full** message (via `EngineHandle::load_history`), never the 256 KiB view cut. |
| Async / background | tokio runtime; engine→UI over the bounded notice channel (W1 `EngineNotice`, request-id replies via `EngineHandle`); editor highlight jobs use `spawn_blocking` + generation counter (`editor/job.rs`). | Render worker follows the W1 request-id pattern: `EngineHandle::render(..) -> RequestId`, reply `EngineNotice::Rendered`. Draw loop never renders. |
| Terminal capabilities | A6 `terminal/probe.rs` owns **the single stdin reader** at startup (kitty keyboard `CSI ? u`, OSC 11, DA1 sentinel). `EventStream` is created only after the probe. | **Conflict:** `ratatui_image::picker::Picker::from_query_stdio()` reads stdin itself. It must **not** be used. Graphics detection is added to the A6 probe (§4.4). |
| Config | A5: `config.toml` in the platform config dir, typed `config::settings::Settings` (sections `ui`, `mouse`, `proxy`, `oracle`, `clipboard`, …), unknown keys warn, type errors carry file:line:col, hot reload via `config::watch::ConfigWatcher` → `ConfigEvent::Reloaded`. | New `[render]` section with the same validation/reload rules. |
| Per-project settings | **Do not exist yet.** Data dir has `projects/default/` (history, oast) but there is no project file or project-scoped config; the Settings tab (J2) is a placeholder. | **Conflict with the requested layering.** Global config ships first; per-project override is a later milestone that depends on project files (see §8, open questions). Live image fetching — which must be per-project — stays unavailable until then. |
| Scope / outbound | `scope::SharedScope` + `tools::policy::TargetPolicy`; `net::Client` is a byte-exact client that does *not* go through the proxy listener. | Live image fetches use `net::Client` directly (never the proxy) and check `SharedScope` per hop. |
| Build rules | MSRV 1.88 (CI job), `unsafe_code = "forbid"`, `ring` everywhere, crates pinned when they lift MSRV. | Every new crate must pass the MSRV job; heavy/FFI/licensed backends are cargo features. |

## 3. Threat model

**Attacker:** controls every byte of the response being rendered (HTML, CSS,
SVG, PDF, image headers), and possibly the target server.

**Assets:** the tester's network identity/OPSEC, the tester's machine, the
integrity and responsiveness of hexe, the confidentiality of other traffic
in the project.

**Attacker goals and our answers:**

| Goal | Vector | Mitigation (layer) |
|---|---|---|
| Learn that/when/where the tester looked (OPSEC leak, tracking pixel) | `<img>`, CSS `@import`/`url()`, `@font-face`, `<link rel=prefetch/preconnect/dns-prefetch>`, `<iframe>`, `fetch`/XHR/beacon, WebSocket, WebRTC (STUN), service workers, meta refresh, form auto-submit | JS off (not configurable) · CDP `Fetch` intercept: everything except `Image` failed; images *fulfilled* by hexe, never continued · Chromium in a network namespace with no route (Linux) · background-networking flags · fresh profile |
| Code execution / sandbox escape | browser/PDF/image parser bugs | Chromium sandbox always on · PDF in a subprocess with rlimits and no network · pure-Rust decoders preferred (`image`, `resvg`, `hayro`) · size/dimension/page caps |
| Hang or exhaust the UI | decompression bombs, huge SVG/PDF, infinite layouts | Worker off the draw loop · per-render hard timeout · kill/recycle · caps on decoded size, pixels, pages, DPI · LRU cache bounded by bytes |
| Weaken isolation via config | `config.toml`, CLI, env var asking for `--no-sandbox`, JS, unlimited pages | Isolation knobs **do not exist** as settings; unknown keys warn; limits are clamped to hard maxima; a test asserts this (§6) |
| Pollute the project | live image fetch appearing in history, triggering intercept/match-replace | Live fetches bypass the proxy listener and are never recorded |

Out of scope: protecting against a malicious *hexe config author* who edits
code or swaps the Chromium binary; local attackers with the tester's uid.

## 4. Design

### 4.1 Data flow

```
selected response (HttpMessage, full bytes via EngineHandle::load_history)
  → R1 decode: de-chunk → reverse Content-Encoding (gzip/deflate/br/zstd), capped
  → classify by magic bytes → Category {RasterImage, Svg, Html, Pdf, Other}
  → resolve renderer: per-response quick switch → (project override) → global [render] → auto rules
  → RenderService (engine side): cache lookup (key: response digest × renderer id × params)
      miss → job on worker (spawn_blocking / subprocess / browser task) with hard timeout
  → EngineNotice::Rendered { request, key, result: Ready(RenderOutput) | Failed(reason) | Fallback{used, why} }
  → TUI Render pane state: Pending (spinner) | Ready | Failed; draws only cached output
```

`RenderOutput` is either `Pixels { image: RgbaImage (or encoded), full_height }`
(handed to `ratatui-image`; protocol encoding — Sixel/kitty/iterm2 — also
done off the UI thread via `ratatui_image::thread::ThreadProtocol`) or
`Text(Vec<ratatui::text::Line>)` for a `Paragraph`. Text output is built
from sanitised strings only (the `ui` sanitiser / core `is_hidden_char`), so
hostile text can't emit control sequences.

### 4.2 Content classification (magic bytes on the decoded body)

| Category | Signals (in order) |
|---|---|
| RasterImage | PNG `89 50 4E 47`, JPEG `FF D8 FF`, GIF `GIF87a/89a`, WebP `RIFF….WEBP`, BMP `BM`, ICO `00 00 01 00`, AVIF/HEIF `ftyp` brands (only if the `image` features support them) |
| Svg | XML/whitespace prefix then `<svg` root (bounded scan, ≤ 64 KiB) |
| Pdf | `%PDF-` within the first 1024 bytes |
| Html | `<!doctype html`, `<html`, `<head`, `<body`, or C2 `BodyKind::Html` sniff confirmed by tag scan |
| Other | everything else → "Not renderable · <kind>" |

Content-Type is shown as a hint and a mismatch is flagged (reusing C2's
`Detection::mismatch`), but never decides.

### 4.3 Renderer trait and registry (hexe-core, no terminal types)

```rust
// hexe_core::render
pub enum Category { RasterImage, Svg, Html, Pdf }
pub enum RenderOutput { Pixels(PixelPage), Text(StyledText) }   // StyledText = core-side spans, mapped to ratatui in the TUI
pub enum Availability { Available, Unavailable(Why) }          // Why: FeatureNotCompiled | BinaryMissing{name} | SandboxUnavailable{detail} | NoGraphicsProtocol | Disabled

pub trait Renderer: Send + Sync + Debug {
    fn id(&self) -> &'static str;                 // "image", "svg", "html.text", "html.source", "html.chromium", "pdf.hayro", "pdf.pdfium", "pdf.mupdf", "pdf.text"
    fn name(&self) -> &'static str;
    fn categories(&self) -> &'static [Category];
    fn needs_graphics(&self) -> bool;             // pixel renderers
    fn availability(&self, env: &RenderEnv) -> Availability;   // cheap, cached; RenderEnv = graphics protocol, binaries found, sandbox probe result
    fn render(&self, input: RenderInput, limits: &Limits, cancel: CancellationToken)
        -> BoxFuture<'static, Result<RenderOutput, RenderError>>;
}

pub struct RenderRegistry { /* all compiled-in renderers, availability snapshot */ }
impl RenderRegistry {
    pub fn compiled() -> Self;
    pub fn available_for(&self, c: Category, env: &RenderEnv) -> Vec<&dyn Renderer>;
    pub fn resolve(&self, c: Category, choice: &Choice, env: &RenderEnv) -> Resolution; // Resolution { renderer, fell_back_from: Option<(id, Why)> }
}
```

The settings UI / palette / quick switch only ever list
`available_for(..)`. Core stays terminal-free (CLAUDE.md rule 1): "graphics
protocol available" arrives as a plain field in `RenderEnv` filled by the TUI.

### 4.4 Terminal graphics detection (extends A6 probe)

`ratatui-image`'s own stdio query is **not** used (it would be a second
stdin reader, breaking A6). Instead `terminal/probe.rs` adds, before the DA1
sentinel: the kitty graphics query (`ESC _Gi=31,s=1,v=1,a=q,t=d,f=24;AAAA ESC \`),
the DA1 reply's Sixel attribute (`4`), `CSI 16 t` (cell size in px) with
`CSI 14 t` fallback, and iTerm2 detection via `TERM_PROGRAM`/`LC_TERMINAL`.
The result builds a `Picker` with `Picker::from_fontsize(..)` and an explicit
protocol type. The `[render] graphics = auto|kitty|sixel|iterm2|halfblocks`
override replaces detection (needed under tmux/SSH). Probe replies are
parsed by the existing `ReplyParser` (bounded, hostile-terminal safe).

### 4.5 Backends

| Renderer id | Category | Crate(s) | Why | Feature |
|---|---|---|---|---|
| `image` | RasterImage | `image` (png, jpeg, gif first frame, webp, bmp, ico) → `ratatui-image` | pure Rust, already the de-facto choice; `ratatui-image` matches ratatui widgets and does protocol encoding | default |
| `svg` | Svg | `resvg` + `usvg` + `tiny-skia` | pure Rust, no network by design (we pass an empty `fontdb` + `resources_dir = None` and an image-href resolver that refuses external refs) | default |
| `svg.source` | Svg | C3 editor highlighting (markup tokens) | fallback text view | default |
| `html.text` | Html | `html2text` | pure Rust, no network, no JS; output sanitised | default |
| `html.source` | Html | C3 editor (read-only, markup tokens) | exact bytes, always available | default |
| `html.chromium` | Html | `chromiumoxide` (pinned `=x.y.z`, features `tokio-runtime`; `_fetcher-*` only behind `render-chromium-fetch`) | real layout; CDP gives `Fetch` interception + `Emulation.setScriptExecutionDisabled` | `render-chromium` (off by default) |
| `pdf.hayro` | Pdf | `hayro` | pure Rust PDF rasteriser: memory-safe parsing of hostile PDFs, no external binary, permissive licence | `render-pdf-hayro` |
| `pdf.pdfium` | Pdf | `pdfium-render` + system `libpdfium` | most mature rendering; needs the pdfium shared library at runtime (BSD-3 / Apache) | `render-pdf-pdfium` |
| `pdf.mupdf` | Pdf | `mupdf` bindings | excellent fidelity, **AGPL-3.0** | `render-pdf-mupdf` (**off by default**, see licence note) |
| `pdf.text` | Pdf | content-stream extraction in the PDF subprocess (hayro has no text API) | text-only fallback without a graphics protocol | `render-pdf-hayro` (R8: same worker as `pdf.hayro`) |

**PDF recommendation:** implement **`pdf.hayro` first** (no binary to
distribute, pure Rust parser for hostile input, simplest sandboxing story,
licence-compatible with Apache-2.0); add **`pdf.pdfium`** second for fidelity
where installed; offer **`pdf.mupdf`** only as an explicitly opt-in feature.
Gate milestone R7 on a short evaluation (fidelity on a corpus of ~20 PDFs,
MSRV-1.88 compatibility, crash/timeout behaviour); if `hayro` is not good
enough, swap order with pdfium.

**Licence note (MuPDF):** MuPDF is AGPL-3.0. Building hexe with
`render-pdf-mupdf` produces a binary whose combined work must be distributed
under AGPL terms (including source for network use). It must never be in
default features, release binaries, or `cargo install` defaults; `docs/CONFIG.md`
and `README` state this, and CI builds it only in a dedicated, non-published job.

### 4.6 Chromium renderer — isolation (hard, not configurable)

1. **Sandbox on.** Never `BrowserConfig::no_sandbox()`, never `--no-sandbox`
   / `--disable-setuid-sandbox`. If Chromium's sandbox cannot start (e.g. no
   user namespaces), the renderer reports `SandboxUnavailable` → fallback +
   notice. The final argv is logged once at debug level; a test asserts the
   sandbox-disabling flags are absent (chromiumoxide's default args have
   changed across versions — hence the exact version pin and the test).
2. **Launch flags** (always added): `--disable-background-networking`,
   `--disable-component-update`, `--disable-sync`, `--no-first-run`,
   `--no-default-browser-check`, `--dns-prefetch-disable`,
   `--disable-domain-reliability`, `--disable-client-side-phishing-detection`,
   `--metrics-recording-only`, `--disable-breakpad`,
   `--disable-features=Translate,OptimizationHints,MediaRouter,InterestFeedContentSuggestions,AutofillServerCommunication`,
   `--force-webrtc-ip-handling-policy=disable_non_proxied_udp`,
   `--proxy-server=127.0.0.1:9` + `--proxy-bypass-list=<-loopback>` (black-hole
   any request that slips past interception), `--headless=new`.
3. **Fresh profile** per launch in a 0700 temp dir (`--user-data-dir`), no
   extensions (`--disable-extensions`), deleted on exit and swept at startup.
4. **No network for the process (Linux):** run Chromium inside a new network
   namespace (bubblewrap `--unshare-net` or `unshare -n`) so even DNS fails.
   **Architectural constraint:** chromiumoxide talks CDP over a **TCP
   WebSocket**; inside a namespace without the host network the debugging
   port is unreachable from hexe. Plan: launch via our own wrapper
   (`bwrap --unshare-net … chromium --remote-debugging-port=0`) plus a tiny
   bridge inside the namespace (`hexe --cdp-bridge`) that forwards a Unix
   socket on a bind-mounted 0700 dir to `127.0.0.1:<port>` in the namespace;
   chromiumoxide then connects with `Browser::connect` to a local forwarder.
   Alternative: implement CDP over `--remote-debugging-pipe` (fds 3/4) if
   chromiumoxide gains pipe transport. **macOS/Windows:** no unprivileged
   network namespace; rely on JS-off + Fetch interception + black-hole proxy
   + background-networking flags, and show "network isolation: reduced" in
   the Render tab footer on those platforms.
5. **JS disabled** via `Emulation.setScriptExecutionDisabled(true)` before any
   content; not a setting. Also `Page.setBypassCSP(false)`, service workers
   blocked (`ServiceWorker.disable` / `--disable-features=ServiceWorker` where
   supported), downloads denied (`Browser.setDownloadBehavior(deny)`), and
   navigation pinned: any `Page.frameRequestedNavigation`/`frameNavigated`
   away from the initial `about:blank` document aborts the render (catches
   meta refresh, form submit, `target` links). **CDP `Fetch` does NOT reliably
   see WebSockets, WebRTC or DNS prefetch** — that is exactly why JS-off, the
   network namespace and the black-hole proxy are mandatory layers, not
   optional ones.
6. **Content via `set_content` on `about:blank`**; the browser is never
   navigated to the target URL. A `<base href>` is injected so relative image
   URLs resolve against the response URL *for lookup purposes only*.
7. **Ordering:** register the `EventRequestPaused` listener → `Fetch.enable
   { patterns: [{urlPattern: "*", requestStage: Request}] }` → only then
   `set_content`. Nothing can leave before interception is active.
8. **Per paused request:** `resourceType != Image` → `Fetch.failRequest(BlockedByClient)`.
   `Image` → never `continueRequest`; hexe resolves it (§4.7) and answers
   with `Fetch.fulfillRequest` (bytes + content-type) or fails it. `data:` URLs
   never pause and are fine.
9. **Lifecycle:** chromiumoxide's `Handler` stream is drained in its own
   long-lived task; if it ends or errors, the renderer becomes unavailable,
   the browser is killed and restarted lazily. Hard timeout per render
   (default 10 s, max 30 s): on timeout the page is closed and recycled; on
   crash the browser restarts. One page at a time per browser (serialised
   queue), max one browser process.
10. **Counter:** the Render tab footer shows `N requests blocked · M images from history · K live`.

### 4.7 Image loading policy (Chromium only)

`none` → every image request failed. `history-only` (default) → look up the
exact absolute URL in the project's `HistoryStore` (newest matching 2xx
response with an image MIME / magic), decode its body (R1), verify magic
bytes, fulfil. `history+live-in-scope` → as `history-only`, and on a miss,
if the URL is in `scope::SharedScope`, fetch with **our own** `net::Client`
(not via the proxy listener, so it never appears in history and never hits
intercept/match-replace): GET only, no cookies / Authorization / custom
headers, `Accept: image/*`, timeout 5 s, size cap (default 2 MiB, hard max
8 MiB), redirects followed manually ≤ 3 hops with scope re-checked per hop,
response must pass the image magic-byte check, then fulfilled. Live mode is
**per-project and OFF by default**; until per-project config exists it is
not selectable (shown as "needs a project setting").

### 4.8 PDF subprocess isolation (any engine)

Rendering runs in a child process: the same `hexe` binary with a hidden
`hexe --render-worker pdf` mode (keeps distribution simple), talking a
length-prefixed bincode/JSON protocol over stdin/stdout.

- **Limits:** wall-clock timeout (default 10 s, max 30 s) → SIGKILL;
  `RLIMIT_AS` (default 512 MiB, max 1 GiB) and `RLIMIT_CPU` via
  `rustix::process::setrlimit` in the child (safe API, compatible with
  `unsafe_code = "forbid"`); `RLIMIT_NOFILE` low; no inherited fds.
- **No network:** Linux network namespace (`unshare -n`/bwrap) when
  available; otherwise the worker simply never opens sockets (engines are
  configured without network/file resolvers) and the footer shows reduced
  isolation.
- **Engine config:** no JavaScript, no forms, no actions/launch/URI handling,
  no embedded-file extraction, no external resources; rasterise or extract
  text only.
- **Hard caps (settings may lower, never raise):** pages ≤ 20 (default 5),
  page area ≤ 20 Mpx after scaling, DPI ≤ 200 (default 110), output total
  ≤ 64 Mpx, input ≤ 32 MiB.

### 4.9 Worker, cache and scrolling (TUI)

- `RenderService` lives on the engine side; requests come from the Render
  pane via `EngineHandle::render(key, choice) -> RequestId`; results are
  `EngineNotice::Rendered` on the bounded channel (bodies are not sent —
  outputs are `Arc` handles to the cache).
- State per `(response digest, renderer id, params)`: `Pending | Ready | Failed`;
  LRU cache bounded by bytes (default 128 MiB), invalidated on settings change.
- Pixel scaling and protocol encoding (Sixel is expensive) run off the UI
  thread (`ratatui_image::thread::ThreadProtocol` or our own worker).
- **HTML scrolling:** take one full-page screenshot (`captureBeyondViewport`,
  height capped at 16 000 px) at viewport width = pane width in cells ×
  `picker.font_size().0`, then crop the visible slice locally; re-render on
  pane resize after a 300 ms debounce.
- Spinner while pending; a one-line notice above the image for fallbacks,
  truncation and blocked-request counts.

## 5. Settings model

New `[render]` section in `config.toml` (A5 rules: unknown keys warn, type
errors with file:line:col, hot reload). **Isolation knobs do not exist** —
there is no key for sandbox, JavaScript or network; adding one only produces
an "unknown key ignored" warning.

```toml
[render]
enabled  = true                # master switch for the Render chip
graphics = "auto"              # auto | kitty | sixel | iterm2 | halfblocks
cache_mb = 128

[render.renderer]              # per category: auto | off | <renderer id>
html  = "auto"                 # auto | html.chromium | html.text | html.source | off
pdf   = "auto"                 # auto | pdf.hayro | pdf.pdfium | pdf.mupdf | pdf.text | off
image = "auto"                 # auto | off
svg   = "auto"                 # auto | svg.source | off

[render.chromium]
binary          = ""           # empty = search PATH (chromium, chromium-browser, google-chrome); "bundled" = chromiumoxide fetcher (feature render-chromium-fetch)
timeout_secs    = 10           # hard max 30
viewport        = "auto"       # auto (pane width × cell px) | <px, 320..=2560>
images          = "history-only"   # none | history-only   (history+live-in-scope only in project config)

[render.pdf]
max_pages = 5                  # hard max 20
dpi       = 110                # hard max 200

[render.limits]
max_body_mb = { html = 5, svg = 2, pdf = 32, image = 16 }   # each clamped to its hard max
max_images  = 50               # per render; hard max 200
```

**`auto` resolution (documented in CONFIG.md):**

- **HTML:** `html.chromium` if compiled in, available (binary found, sandbox
  ok) **and** a graphics protocol exists → otherwise `html.text`.
- **PDF:** first available of `pdf.hayro → pdf.pdfium → pdf.mupdf` (mupdf only
  if compiled in) **if** a graphics protocol exists → otherwise `pdf.text` →
  otherwise "not renderable".
- **Images / SVG:** pixels via the detected protocol → else halfblocks
  (`ratatui-image`'s Unicode fallback). SVG falls back to `svg.source` only
  if rasterisation fails.

**Layering:** built-in defaults → global `config.toml [render]` → per-project
override (**later**, R10; needs project files) → per-response quick switch in
the Render tab (`render.cycle`, not persisted; "Save as default for <category>"
palette action writes the global value).

**Unavailable choice:** fall back along the `auto` order, never to a *less
isolated* way of running the same renderer (e.g. Chromium without its
sandbox, PDF in-process), and show one line: `Chromium unavailable (sandbox
could not start) · showing text`.

**Validation:** invalid values → default + warning toast/log; numeric limits
clamped to hard maxima with a warning. **Hot reload:** `ConfigEvent::Reloaded`
invalidates the render cache and restarts the browser/worker if its settings
changed.

## 6. Acceptance criteria (summary; checklist items in Phase R)

- [ ] Hostile HTML fixture (fetch, XHR, WebSocket, iframe, CSS `@import`,
      `@font-face`, `<link rel=prefetch|preconnect|dns-prefetch>`, meta refresh,
      form auto-submit, `navigator.sendBeacon`, `<img>`, WebRTC STUN) rendered
      with each policy (`none`, `history-only`, `history+live-in-scope`)
      produces **zero** outbound connections except images allowed by that
      policy — verified by a local sink server/DNS stub that records every
      connection and by the namespace (Linux).
- [ ] Config trying to set `no_sandbox`, `javascript`, `network`, `--no-sandbox`
      in `extra_args`, or limits above hard maxima is ignored/clamped with a
      warning; a test asserts the launched argv never contains
      `--no-sandbox`/`--disable-setuid-sandbox` and that JS is disabled.
- [ ] Selecting an unavailable renderer falls back per `auto` with a visible notice.
- [ ] Malformed/oversized PDFs (deep object nesting, huge page boxes,
      decompression bombs, 10 000 pages) time out or are capped cleanly in
      **every** compiled PDF engine; the UI stays responsive.
- [ ] Decompression bombs in Content-Encoding stop at the cap (R1).
- [ ] No render work on the draw loop (asserted: draw time with a pending
      Chromium render stays < 16 ms).
- [ ] Live image fetches never appear in HTTP history, never hit intercept.
- [ ] MuPDF is absent from default features and release builds (CI check).

## 7. Milestones

See Phase R in `PROJECT_CHECKLIST.md`: R1 decode → R2 trait/registry/settings
skeleton + graphics probe → R3 images/SVG → R4 HTML text/source → R5 Chromium
pixel mode with full blocking → R6 image policy (history-only, then live
in-scope) → R7 PDF engine #1 → R8 PDF text + further engines → R9 hardening
tests → R10 per-project overrides.

## 8. Open questions

1. **Per-project config.** No project files exist yet. Should R10 wait for a
   real project format (J-phase), or should we add a minimal
   `<data>/projects/<name>/project.toml` now?
2. **CDP inside a network namespace.** Bridge (`--cdp-bridge`) vs. adding
   pipe transport to our chromiumoxide usage vs. accepting no namespace
   on day one with the black-hole proxy. Recommendation: bridge.
3. **Chromium distribution.** System binary only, or allow chromiumoxide's
   fetcher (downloads ~150 MB at runtime from Google's CDN — itself an
   outbound connection and supply-chain dependency)? Recommendation: system
   binary by default, fetcher only behind `render-chromium-fetch`.
4. **hayro maturity / MSRV.** Needs evaluation against MSRV 1.88 and a PDF corpus.
5. **tmux/SSH.** Kitty/Sixel passthrough in tmux needs `allow-passthrough on`;
   do we detect tmux and default to halfblocks?
6. **History lookup cost.** Image lookups need an indexed exact-URL query on
   `history` (B4 schema has host index follow-up only); add a migration.
7. **Animated GIF/WebP** — first frame only in v1?
8. **Windows sandboxing** for the PDF worker (job objects need a crate; no
   network isolation) — document as reduced isolation or not support PDF on
   Windows initially?
