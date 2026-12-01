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
//!    content set only on `about:blank`, and every request failed by
//!    `Fetch` interception that is on before the content is set. Images
//!    are never continued (R5 policy `none`; R6 serves them from
//!    history). `Network.setBlockedURLs` refuses every network URL as
//!    well, and the profile turns network prediction off: `Fetch` does
//!    not see `<link rel=prefetch>` or preconnects (QA-511).
//!
//! The screenshot is the whole page at the pane's width (cells × cell
//! pixels, or `[render.chromium] viewport`), at most 16 000 px tall; the
//! front end draws it at the pane's width and scrolls it
//! ([`PixelPage::page`](super::PixelPage::page)), and renders again after
//! a resize ([`Renderer::reflows`]).

pub mod args;
pub mod bridge;
pub mod host;
pub mod lockdown;
pub mod profile;

#[cfg(test)]
mod tests;

use std::sync::{Arc, Mutex, Once, PoisonError};

use tokio::sync::{mpsc, oneshot};
use tokio_util::sync::CancellationToken;

use super::{
    charset, Availability, Category, ImageSource, Limits, PageInfo, PixelPage, RenderEnv,
    RenderError, RenderFuture, RenderInput, RenderOutput, RenderSettings, Renderer, Viewport, Why,
    VIEWPORT_PX,
};
use host::{Job, JobError, LaunchSpec, Shared};

/// Id of the Chromium renderer.
pub const CHROMIUM_ID: &str = "html.chromium";

/// Why Chromium is unavailable off Linux.
pub const NOT_LINUX: &str = "network isolation needs Linux namespaces";

/// Why Chromium is unavailable without a namespace wrapper.
pub const NO_ISOLATION: &str = "neither bwrap nor unshare found for network isolation";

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

/// The viewport width for `cells` columns.
pub fn viewport_width(viewport: Viewport, cells: u16, cell_px: (u16, u16)) -> u32 {
    let (lo, hi) = (
        u32::from(*VIEWPORT_PX.start()),
        u32::from(*VIEWPORT_PX.end()),
    );
    match viewport {
        Viewport::Px(px) => u32::from(px).clamp(lo, hi),
        Viewport::Auto if cells == 0 || cell_px.0 == 0 => DEFAULT_VIEWPORT,
        Viewport::Auto => (u32::from(cells) * u32::from(cell_px.0)).clamp(lo, hi),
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

    fn needs_graphics(&self) -> bool {
        true
    }

    fn availability(&self, _: &RenderEnv) -> Availability {
        if !cfg!(target_os = "linux") {
            return Availability::Unavailable(Why::SandboxUnavailable {
                detail: NOT_LINUX.into(),
            });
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
            let width = viewport_width(c.settings.viewport, cells, c.env.cell_px);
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
            let host =
                host.ok_or_else(|| RenderError::Failed("no async runtime for Chromium".into()))?;
            let html = tokio::task::spawn_blocking(move || page_text(&input))
                .await
                .map_err(|e| RenderError::Failed(format!("render job failed: {e}")))?;
            let (reply, answer) = oneshot::channel();
            let job = Job {
                spec,
                html,
                width,
                timeout,
                policy,
                source,
                cancel: cancel.clone(),
                reply,
            };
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
                full_height: shot.shot.content_height,
                pdf: None,
            };
            let png = shot.shot.png;
            tokio::task::spawn_blocking(move || to_pixels(&png, info))
                .await
                .map_err(|e| RenderError::Failed(format!("screenshot decode failed: {e}")))?
                .map(RenderOutput::Pixels)
        })
    }
}
