//! `html.chromium` (R5, design §4.6): HTML rendered by a headless,
//! sandboxed Chromium with no network, as a full-page screenshot.
//!
//! Compiled only with the cargo feature `render-chromium` (off by
//! default; chromiumoxide pinned `=0.9.1`). Isolation is not
//! configurable and is in layers, each enough on its own for most pages:
//!
//! 1. **Sandbox always on**: no flag disabling it can be on the command
//!    line ([`args::check_argv`]); if it cannot start, the renderer is
//!    unavailable with the browser's reason and the Render view falls
//!    back.
//! 2. **No network**: the browser runs in a fresh Linux network namespace
//!    (`bwrap --unshare-net`, else `unshare --net`); CDP crosses it as a
//!    pipe ([`bridge`]). No wrapper (or not Linux) ⇒ unavailable.
//! 3. **Black-hole proxy and quiet flags** ([`args::FLAGS`]).
//! 4. **Fresh 0700 profile** per launch, deleted afterwards; stale ones
//!    are swept when the renderer is created ([`profile`]).
//! 5. **Page lockdown** ([`lockdown`]): scripts off
//!    (`Emulation.setScriptExecutionDisabled`), service workers bypassed,
//!    downloads denied, navigation and new windows abandon the render,
//!    content given only to a fresh `about:blank` page (set there, or, when
//!    the response's URL is known and images can be served, loaded as that
//!    URL's document with its one request answered by hexe, so relative
//!    URLs resolve; the URL is never fetched), and every request failed by
//!    `Fetch` interception that is on before the content is set. Images
//!    are never continued (R5 policy `none`; R6 serves them from
//!    history). `Network.setBlockedURLs` refuses every network URL as
//!    well, and the profile turns network prediction off: `Fetch` does
//!    not see `<link rel=prefetch>` or preconnects (QA-511).
//!
//! The screenshot is the whole page at the pane's width (cells × cell
//! pixels, or `[render.chromium] viewport`), drawn at a device scale
//! factor chosen from the cell height where the picture is shown pixel
//! for pixel ([`device_scale`], [`capture`], or
//! `[render.chromium] scale`), at most 16 000 CSS px tall and within the
//! picture caps ([`lockdown::shot_height`]); the
//! front end draws it at the pane's width and scrolls it
//! ([`PixelPage::page`](super::PixelPage::page)), and renders again after
//! a resize ([`Renderer::reflows`]).
//!
//! A front end without a pixel protocol gets the same screenshot and
//! draws it as half blocks (renderer audit D3;
//! [`ChromiumSettings::on_halfblocks`](super::ChromiumSettings), which
//! the TUI turns on by default).

pub mod args;
pub mod bridge;
pub mod host;
pub mod lockdown;
pub mod profile;

#[cfg(test)]
mod tests;

#[cfg(test)]
mod halfblock_tests {
    //! Renderer audit D3: availability on a half-block front end.

    use super::*;
    use crate::render::{GraphicsProtocol, RenderSettings};

    fn availability(on_halfblocks: bool, graphics: GraphicsProtocol) -> Availability {
        let r = ChromiumRenderer::new();
        let env = RenderEnv {
            graphics,
            cell_px: (8, 16),
        };
        let mut settings = RenderSettings::default();
        settings.chromium.on_halfblocks = on_halfblocks;
        r.configure(&settings, &env);
        r.availability(&env)
    }

    /// User decision 2026-12-02 (audit D3 over CQ-13): with
    /// `on_halfblocks` the page is what `auto` takes on half blocks too,
    /// so Chromium then does not ask for a pixel protocol
    /// (`RenderRegistry::resolve` skips renderers that do).
    #[test]
    fn auto_takes_the_page_on_half_blocks_when_the_front_end_asks() {
        let r = ChromiumRenderer::new();
        let env = RenderEnv {
            graphics: GraphicsProtocol::Halfblocks,
            cell_px: (8, 16),
        };
        let mut settings = RenderSettings::default();
        r.configure(&settings, &env);
        assert!(r.needs_graphics());
        settings.chromium.on_halfblocks = true;
        r.configure(&settings, &env);
        assert!(!r.needs_graphics());
    }

    /// With `on_halfblocks`, half blocks are enough (whether the browser
    /// itself can run is another reason); without it (the engine's own
    /// default) the answer stays "no terminal graphics"; a pixel protocol
    /// never needs it.
    #[test]
    fn half_blocks_are_enough_when_the_front_end_asks() {
        assert!(!RenderSettings::default().chromium.on_halfblocks);
        let no_graphics = Availability::Unavailable(Why::NoGraphicsProtocol);
        assert_ne!(
            availability(true, GraphicsProtocol::Halfblocks),
            no_graphics
        );
        assert_ne!(availability(true, GraphicsProtocol::Kitty), no_graphics);
        assert_ne!(availability(false, GraphicsProtocol::Kitty), no_graphics);
        if cfg!(target_os = "linux") {
            assert_eq!(
                availability(false, GraphicsProtocol::Halfblocks),
                no_graphics
            );
            // With and without a pixel protocol the answer is the same
            // (available, or the same missing browser / sandbox).
            assert_eq!(
                availability(true, GraphicsProtocol::Halfblocks),
                availability(true, GraphicsProtocol::Sixel)
            );
        }
    }
}

use std::sync::{Arc, Mutex, Once, PoisonError};

use tokio::sync::{mpsc, oneshot};
use tokio_util::sync::CancellationToken;

use super::{
    charset, Availability, Category, ImageSource, Limits, PageInfo, PixelPage, RenderEnv,
    RenderError, RenderFuture, RenderInput, RenderOutput, RenderSettings, Renderer, Scale,
    Viewport, Why, VIEWPORT_PX,
};
use host::{Job, JobError, LaunchSpec, Shared};
use lockdown::Capture;

/// Id of the Chromium renderer.
pub const CHROMIUM_ID: &str = "html.chromium";

/// Why Chromium is unavailable off Linux.
pub const NOT_LINUX: &str = "network isolation needs Linux namespaces";

/// Why Chromium is unavailable without a namespace wrapper.
pub const NO_ISOLATION: &str = "neither bwrap nor unshare found for network isolation";

/// Height, CSS pixels, of the line a page's default 16 px text sits on:
/// the cell height at which a scale of 1 suits ([`device_scale`]).
pub const CSS_CELL_HEIGHT: f64 = 20.0;

/// Viewport width when the pane's is not known yet, CSS pixels.
pub const DEFAULT_VIEWPORT: u32 = 1024;

/// Jobs queued for the host at once.
const QUEUE: usize = 4;

#[derive(Debug, Default)]
struct Config {
    settings: super::ChromiumSettings,
    env: RenderEnv,
    /// The browser and wrappers found for `settings`, or why not.
    spec: Option<Result<LaunchSpec, Why>>,
    /// Resolves paused image requests (project history; R10 adds live).
    /// `None` until the engine attaches it, which fails every image.
    image_source: Option<Arc<dyn ImageSource>>,
}

/// The `html.chromium` renderer. See the [module docs](self).
#[derive(Debug)]
pub struct ChromiumRenderer {
    config: Mutex<Config>,
    shared: Arc<Shared>,
    host: Mutex<Option<mpsc::Sender<Job>>>,
}

impl Default for ChromiumRenderer {
    fn default() -> Self {
        Self::new()
    }
}

static SWEEP: Once = Once::new();

/// Finds the browser and the namespace wrappers for `binary`.
fn find_spec(binary: &str) -> Result<LaunchSpec, Why> {
    if !cfg!(target_os = "linux") {
        return Err(Why::SandboxUnavailable {
            detail: NOT_LINUX.into(),
        });
    }
    let path = std::env::var_os("PATH");
    let browser =
        args::find_browser(binary, path.as_deref()).map_err(|name| Why::BinaryMissing { name })?;
    let isolation = args::find_isolation(path.as_deref());
    if isolation.is_empty() {
        return Err(Why::SandboxUnavailable {
            detail: NO_ISOLATION.into(),
        });
    }
    Ok(LaunchSpec { browser, isolation })
}

/// The device scale factor for a terminal whose cells are `cell_px`
/// (renderer audit D8). `auto` is
///
/// ```text
/// scale = clamp(round(cell height in px / 20), 1, 3)
/// ```
///
/// A page's default 16 px text sits on a line about [`CSS_CELL_HEIGHT`]
/// CSS pixels tall, so one CSS pixel is drawn with as many device pixels
/// as make that line about one terminal row: page text comes out about as
/// tall as the terminal's own, and is drawn at the screen's resolution
/// instead of being scaled up afterwards. 1 for an unknown cell size. A
/// fixed `[render.chromium] scale` is used as it is (within
/// [`SCALE`](super::SCALE)).
pub fn device_scale(scale: Scale, cell_px: (u16, u16)) -> u32 {
    let (lo, hi) = (
        u32::from(*super::SCALE.start()),
        u32::from(*super::SCALE.end()),
    );
    match scale {
        Scale::Fixed(n) => u32::from(n).clamp(lo, hi),
        Scale::Auto if cell_px.1 == 0 => lo,
        // At most 65 535 / 20, not negative: the cast is exact.
        Scale::Auto => ((f64::from(cell_px.1) / CSS_CELL_HEIGHT).round() as u32).clamp(lo, hi),
    }
}

/// What to capture for a pane `cells` columns wide (D8, R2).
///
/// Under `viewport = "auto"` the screenshot is exactly the pane's pixels
/// wide (`cells × cell width`), so the front end shows it without scaling,
/// and the layout viewport is that width divided by the scale
/// ([`device_scale`]), rounded up. A layout viewport outside
/// [`VIEWPORT_PX`] is clamped into it (the screenshot is then
/// `viewport × scale` wide), as is a fixed `viewport`, which is CSS pixels.
///
/// `scale = "auto"` is above 1 only where the picture is shown pixel for
/// pixel (renderer audit run 2, R2): the front end never enlarges a
/// picture, so device pixels beyond the pane's are thrown away when it is
/// shrunk to fit, and they count against the picture caps
/// ([`lockdown::shot_height`]), which cuts a long page earlier. So `auto`
/// is
///
/// - 1 under a fixed `viewport` (the picture is that many pixels wide and
///   is shown at that size or smaller) and while the pane is not known;
/// - under `viewport = "auto"`, at most `pane pixels / 320`: a narrow pane
///   whose layout viewport would be clamped up to 320 CSS px gets the
///   highest scale at which the picture is still the pane's pixels.
///
/// A fixed `scale` is used as the user set it.
pub fn capture(viewport: Viewport, scale: Scale, cells: u16, cell_px: (u16, u16)) -> Capture {
    let (lo, hi) = (
        u32::from(*VIEWPORT_PX.start()),
        u32::from(*VIEWPORT_PX.end()),
    );
    let auto = scale == Scale::Auto;
    let scale = device_scale(scale, cell_px);
    // The scale of a picture that is not the pane's pixels.
    let unfitted = if auto { 1 } else { scale };
    let whole = |css_width: u32, scale: u32| Capture {
        css_width,
        device_width: css_width * scale,
        scale,
    };
    match viewport {
        Viewport::Px(px) => whole(u32::from(px).clamp(lo, hi), unfitted),
        Viewport::Auto if cells == 0 || cell_px.0 == 0 => whole(DEFAULT_VIEWPORT, unfitted),
        Viewport::Auto => {
            let device_width = u32::from(cells) * u32::from(cell_px.0);
            // Up to this scale the layout viewport is not clamped up to
            // `lo` (which is not 0), so the picture is the pane's pixels.
            let scale = if auto {
                scale.min(device_width / lo).max(1)
            } else {
                scale
            };
            let css_width = device_width.div_ceil(scale);
            if (lo..=hi).contains(&css_width) {
                Capture {
                    css_width,
                    device_width,
                    scale,
                }
            } else {
                whole(css_width.clamp(lo, hi), scale)
            }
        }
    }
}

impl ChromiumRenderer {
    /// The renderer; sweeps stale profiles once per process (on a thread
    /// of its own: it is file I/O).
    pub fn new() -> Self {
        SWEEP.call_once(|| {
            if cfg!(target_os = "linux") {
                let _ = std::thread::Builder::new()
                    .name("hexe-chromium-sweep".into())
                    .spawn(|| {
                        let gone = profile::sweep();
                        if !gone.is_empty() {
                            tracing::debug!(n = gone.len(), "removed stale Chromium profiles");
                        }
                    });
            }
        });
        Self {
            config: Mutex::new(Config::default()),
            shared: Arc::new(Shared::default()),
            host: Mutex::new(None),
        }
    }

    fn config(&self) -> std::sync::MutexGuard<'_, Config> {
        self.config.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The launch spec (found on first use, then cached until the
    /// settings change).
    fn spec(&self) -> Result<LaunchSpec, Why> {
        let mut c = self.config();
        if c.spec.is_none() {
            c.spec = Some(find_spec(&c.settings.binary));
        }
        c.spec.clone().unwrap_or(Err(Why::Unknown))
    }

    /// A sender to the host task, started on first use (and again if it
    /// ended). `None` outside a tokio runtime (QA-510: `render` is a plain
    /// fn and must not panic when called from one).
    fn host(&self) -> Option<mpsc::Sender<Job>> {
        let mut h = self.host.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(tx) = h.as_ref().filter(|tx| !tx.is_closed()) {
            return Some(tx.clone());
        }
        let rt = tokio::runtime::Handle::try_current().ok()?;
        let (tx, rx) = mpsc::channel(QUEUE);
        rt.spawn(host::run(rx, Arc::clone(&self.shared)));
        *h = Some(tx.clone());
        Some(tx)
    }
}

/// The page as text: the body decoded with its charset (BOM, header,
/// `<meta>`, sniffed), as a browser would.
fn page_text(input: &RenderInput) -> String {
    let cs = charset::detect(&input.body, input.charset.as_deref());
    charset::decode(&input.body, &cs).0.into_owned()
}

/// Decodes a screenshot into the picture the front end scrolls.
fn to_pixels(png: &[u8], info: PageInfo) -> Result<PixelPage, RenderError> {
    use image::ImageFormat;
    let fail = |e: super::image::ImageError| RenderError::Failed(format!("screenshot: {e}"));
    if png.len() > super::image::MAX_INPUT_BYTES * 4 {
        return Err(RenderError::Failed("screenshot is too large".into()));
    }
    let (w, h) = super::image::probe(png, ImageFormat::Png).map_err(fail)?;
    let mut reader = image::ImageReader::with_format(std::io::Cursor::new(png), ImageFormat::Png);
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(super::image::MAX_DIMENSION);
    limits.max_image_height = Some(super::image::MAX_DIMENSION);
    limits.max_alloc = Some(super::image::MAX_DECODE_ALLOC);
    reader.limits(limits);
    let img = reader
        .decode()
        .map_err(|e| RenderError::Failed(format!("screenshot: {e}")))?
        .into_rgba8();
    super::image::check_size(img.width(), img.height()).map_err(fail)?;
    Ok(PixelPage {
        id: super::image::next_pixel_id(),
        width: img.width(),
        height: img.height(),
        rgba: img.into_raw(),
        format: "HTML",
        source: (w, h),
        text_not_drawn: false,
        page: Some(info),
    })
}

impl Renderer for ChromiumRenderer {
    fn id(&self) -> &'static str {
        CHROMIUM_ID
    }

    fn name(&self) -> &'static str {
        "Chromium"
    }

    fn categories(&self) -> &'static [Category] {
        &[Category::Html]
    }

    /// With `on_halfblocks` (renderer audit D3; the TUI's default) the
    /// page is drawn as half blocks and `auto` takes it there too (user
    /// decision 2026-12-02, over CQ-13's "text under auto"); without it
    /// Chromium wants a pixel protocol.
    fn needs_graphics(&self) -> bool {
        !self.config().settings.on_halfblocks
    }

    fn availability(&self, env: &RenderEnv) -> Availability {
        if !cfg!(target_os = "linux") {
            return Availability::Unavailable(Why::SandboxUnavailable {
                detail: NOT_LINUX.into(),
            });
        }
        // Renderer audit D3: a half-block front end (no pixel protocol:
        // plain terminals, `protocol = "halfblocks"`, tmux without a
        // detected protocol) still gets the page, drawn as half blocks,
        // when the front end asked for it (`on_halfblocks`; the TUI's
        // `[render] chromium_on_halfblocks`, on by default there).
        if !env.has_pixels() && !self.config().settings.on_halfblocks {
            return Availability::Unavailable(Why::NoGraphicsProtocol);
        }
        if let Some(why) = self
            .shared
            .unavailable
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
        {
            return Availability::Unavailable(why);
        }
        match self.spec() {
            Ok(_) => Availability::Available,
            Err(why) => Availability::Unavailable(why),
        }
    }

    fn reflows(&self) -> bool {
        self.config().settings.viewport == Viewport::Auto
    }

    fn configure(&self, settings: &RenderSettings, env: &RenderEnv) {
        let mut c = self.config();
        if c.settings != settings.chromium {
            c.settings = settings.chromium.clone();
            c.spec = None;
            // A new binary (or a fixed system) gets another try.
            *self
                .shared
                .unavailable
                .lock()
                .unwrap_or_else(PoisonError::into_inner) = None;
        }
        c.env = *env;
    }

    fn set_image_source(&self, source: Arc<dyn ImageSource>) {
        self.config().image_source = Some(source);
    }

    fn render(
        &self,
        input: RenderInput,
        limits: &Limits,
        cancel: CancellationToken,
    ) -> RenderFuture {
        let (spec, width, policy, source) = {
            let spec = self.spec();
            let c = self.config();
            let cells = if input.width == 0 {
                0
            } else {
                input.text_width()
            };
            let width = capture(c.settings.viewport, c.settings.scale, cells, c.env.cell_px);
            // R6: images follow `[render.chromium] images` (default
            // `history-only`); the source resolves them from history.
            // `history+live-in-scope` is not reachable here until R10.
            (spec, width, c.settings.images, c.image_source.clone())
        };
        let timeout = limits.timeout;
        let host = match spec {
            Ok(_) => self.host(),
            Err(_) => None,
        };
        Box::pin(async move {
            let spec = spec.map_err(RenderError::Unavailable)?;
            let scale = width.scale;
            let device_width = width.device_width;
            let host =
                host.ok_or_else(|| RenderError::Failed("no async runtime for Chromium".into()))?;
            let url = input.url.clone();
            let html = tokio::task::spawn_blocking(move || page_text(&input))
                .await
                .map_err(|e| RenderError::Failed(format!("render job failed: {e}")))?;
            let (reply, answer) = oneshot::channel();
            let job = Job {
                url,
                spec,
                html,
                width,
                timeout,
                policy,
                source,
                cancel: cancel.clone(),
                reply,
            };
            // Run 5, R5-6: where a refit's time goes (debug log).
            let started = std::time::Instant::now();
            if host.send(job).await.is_err() {
                return Err(RenderError::Failed("Chromium host stopped".into()));
            }
            let shot = tokio::select! {
                r = answer => r.map_err(|_| RenderError::Failed("Chromium host stopped".into()))?,
                () = cancel.cancelled() => return Err(RenderError::Cancelled),
            };
            let shot = shot.map_err(|e| match e {
                JobError::Unavailable(why) => RenderError::Unavailable(why),
                JobError::Failed(m) => RenderError::Failed(m),
                JobError::TimedOut(d) => RenderError::TimedOut(d),
                JobError::Cancelled => RenderError::Cancelled,
            })?;
            let info = PageInfo {
                blocked: shot.blocked,
                images_history: shot.images_history,
                images_live: shot.images_live,
                // Device pixels, the unit of the picture.
                full_height: shot.shot.content_height,
                // R5-1: the page's width and the viewport's; the picture
                // is as wide as was captured (`PixelPage::width`).
                full_width: shot.shot.content_width,
                view_width: shot.shot.view_width,
                scale,
                pdf: None,
            };
            let png = shot.shot.png;
            let shot_ms = started.elapsed().as_millis();
            let png_bytes = png.len();
            let out = tokio::task::spawn_blocking(move || to_pixels(&png, info))
                .await
                .map_err(|e| RenderError::Failed(format!("screenshot decode failed: {e}")))?
                .map(RenderOutput::Pixels);
            tracing::debug!(
                target: "hexe::render",
                width = device_width,
                shot_ms,
                png_bytes,
                decode_ms = started.elapsed().as_millis() - shot_ms,
                "Chromium screenshot"
            );
            out
        })
    }
}
