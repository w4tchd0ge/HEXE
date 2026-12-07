//! Page lockdown (R5, design §4.6.5–8): the fixed order in which a fresh
//! `about:blank` page is locked down, given its content and photographed,
//! and what happens to every request it makes.
//!
//! [`render_page`] is generic over [`PageDriver`] so the order is tested
//! without a browser: scripts are off, the navigation watch and the
//! `Fetch.requestPaused` listener are registered, `Fetch.enable("*")` is
//! acknowledged, and only then is the content set (or, when the
//! response's URL is known, the page sent to that URL and its one
//! document request answered with the content by the `Fetch` layer, so
//! relative URLs resolve as they did on the wire). Nothing the page asks
//! for can leave before interception is active.
//!
//! [`decide`] is the request classifier: every paused request is failed
//! with `BlockedByClient`. Images are never continued either; under the
//! R5 policy (`none`) they are failed too, and R6 will answer them from
//! history with `Fetch.fulfillRequest`.

use std::fmt;

use super::super::ImagePolicy;

/// Height of the layout viewport, CSS pixels (the screenshot goes beyond
/// it).
pub const VIEWPORT_HEIGHT: u32 = 800;

/// Tallest screenshot, CSS pixels (design §4.9).
pub const MAX_PAGE_HEIGHT: u32 = 16_000;

/// Most pixels in one screenshot, device pixels (the image renderer's cap:
/// 64 MiB RGBA).
pub const MAX_SHOT_PIXELS: u64 = crate::render::image::MAX_PIXELS;

/// Longest side of a screenshot, device pixels (the image decoder's cap).
pub const MAX_SHOT_SIDE: u32 = crate::render::image::MAX_DIMENSION;

/// How far down a page wider than the viewport is still captured, CSS
/// pixels (three viewports; renderer audit run 5, R5-1). The width and
/// the height of a screenshot share one budget ([`MAX_SHOT_PIXELS`]):
/// every column more is rows fewer. So a wide page is captured to at
/// most the width that leaves this much height
/// ([`Capture::max_device_width`]); a page wider still is cut at that
/// width, and says so.
pub const MIN_WIDE_REACH: u32 = 3 * VIEWPORT_HEIGHT;

/// What is captured: the layout viewport and how many device pixels the
/// browser draws per CSS pixel (renderer audit D8).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Capture {
    /// Layout viewport width, CSS pixels.
    pub css_width: u32,
    /// Screenshot width, device pixels: `css_width × scale`, or up to
    /// `scale − 1` fewer when the pane's pixel width is not a multiple of
    /// `scale` (the last CSS pixel is then captured in part).
    pub device_width: u32,
    /// Device pixels per CSS pixel (`deviceScaleFactor`), 1..=3.
    pub scale: u32,
}

impl Capture {
    /// `css_width` CSS pixels at one device pixel each.
    pub fn plain(css_width: u32) -> Self {
        Self {
            css_width,
            device_width: css_width,
            scale: 1,
        }
    }

    /// The scale, never 0.
    fn factor(&self) -> u32 {
        self.scale.max(1)
    }

    /// Width of the screenshot's clip, CSS pixels (`device_width / scale`).
    pub fn clip_width(&self) -> f64 {
        f64::from(self.device_width) / f64::from(self.factor())
    }

    /// The widest screenshot of a page wider than the viewport, device
    /// pixels: what leaves [`MIN_WIDE_REACH`] CSS pixels of height in the
    /// pixel budget at this scale, at most [`MAX_SHOT_SIDE`], never less
    /// than the viewport. At scale 1 that is 6990 px; at scale 2, 3495
    /// device px (1747 CSS px).
    pub fn max_device_width(&self) -> u32 {
        let reach = u64::from(MIN_WIDE_REACH) * u64::from(self.factor());
        let by_pixels = u32::try_from(MAX_SHOT_PIXELS / reach.max(1)).unwrap_or(u32::MAX);
        by_pixels.min(MAX_SHOT_SIDE).max(self.device_width)
    }

    /// This capture for a page `content` CSS pixels wide (R5-1): the
    /// screenshot (`device_width`, and so [`Self::clip_width`]) takes the
    /// page's whole width when it is wider than the layout viewport, up
    /// to [`Self::max_device_width`]; the viewport is unchanged. A page
    /// that fits the viewport in whole CSS pixels keeps the capture as is.
    pub fn widened(self, content: f64) -> Self {
        if !content.is_finite() || content.ceil() <= f64::from(self.css_width) {
            return self;
        }
        let want = self.device_px(content.ceil());
        if want <= self.device_width {
            return self;
        }
        Self {
            device_width: want.min(self.max_device_width()),
            ..self
        }
    }

    /// `css` CSS pixels (a height) in device pixels, rounded up.
    pub fn device_px(&self, css: f64) -> u32 {
        if css.is_finite() && css > 0.0 {
            // Finite and positive: the cast saturates at most.
            (css * f64::from(self.factor())).ceil() as u32
        } else {
            0
        }
    }
}

/// How a paused request's resource is used (CDP `Network.ResourceType`,
/// reduced to what the classifier needs).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Resource {
    /// An image (`<img>`, CSS backgrounds, favicons).
    Image,
    /// A document (navigation, iframe).
    Document,
    /// Anything else (style sheets, fonts, media, fetch, prefetch, …).
    Other,
}

/// What hexe answers a paused request with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decision {
    /// `Fetch.failRequest(BlockedByClient)`.
    Block,
    /// An image, refused under the image policy: also
    /// `Fetch.failRequest(BlockedByClient)`, never `continueRequest`.
    BlockImage,
}

/// The classifier. Nothing is ever continued to the browser's own network:
/// non-images are always blocked, and images are always [`BlockImage`] so
/// the browser never fetches them. Under `history-only` (R6) and the
/// per-project `history+live-in-scope` opt-in (R10) hexe answers the image
/// from its own source (history, then a scoped live fetch); under `none` it
/// is simply refused. The policy branch is kept explicit so a new variant
/// cannot silently fall through to `continueRequest`.
///
/// [`Decision::BlockImage`] never means "continue": a `BlockImage` image is
/// either fulfilled from hexe's source or failed with `BlockedByClient`.
pub fn decide(resource: Resource, _url: &str, policy: ImagePolicy) -> Decision {
    match (resource, policy) {
        (
            Resource::Image,
            ImagePolicy::None | ImagePolicy::HistoryOnly | ImagePolicy::HistoryLiveInScope,
        ) => Decision::BlockImage,
        (Resource::Document | Resource::Other, _) => Decision::Block,
    }
}

/// A screenshot of a page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Shot {
    /// PNG bytes from `Page.captureScreenshot`.
    pub png: Vec<u8>,
    /// Width, device pixels: [`Capture::device_width`] of the capture
    /// [`Capture::widened`] for the page (more than `view_width` for a
    /// page wider than the viewport).
    pub width: u32,
    /// The layout viewport's width, device pixels (the capture asked for).
    pub view_width: u32,
    /// The page's laid-out width, device pixels (more than `width` when
    /// the screenshot was cut at [`Capture::max_device_width`]).
    pub content_width: u32,
    /// The page's laid-out height, device pixels.
    pub content_height: u32,
    /// Height captured, device pixels (see [`shot_height`]).
    pub height: u32,
}

/// Why a page render stopped.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PageError {
    /// A CDP command failed (the browser is suspect: recycle the page).
    Cdp(String),
    /// The page tried to navigate away (meta refresh, form, link target)
    /// or open a window; the render is abandoned.
    Navigated(String),
    /// The page was not a fresh `about:blank` when content was to be set.
    NotBlank(String),
}

impl fmt::Display for PageError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PageError::Cdp(e) => write!(f, "Chromium: {e}"),
            PageError::Navigated(to) => {
                write!(f, "the page tried to navigate to {to} · blocked")
            }
            PageError::NotBlank(url) => write!(f, "page was {url}, not about:blank"),
        }
    }
}

/// The CDP steps of a page render, implemented over a real page by the
/// host and by a recorder in tests.
pub(crate) trait PageDriver {
    /// `Emulation.setScriptExecutionDisabled(true)`.
    async fn disable_scripts(&mut self) -> Result<(), PageError>;
    /// Service workers bypassed, downloads denied, etc.
    async fn harden(&mut self) -> Result<(), PageError>;
    /// `Emulation.setDeviceMetricsOverride(css_width, VIEWPORT_HEIGHT, scale)`.
    async fn set_viewport(&mut self, capture: Capture) -> Result<(), PageError>;
    /// Starts watching main-frame navigations and window opens.
    async fn watch_navigation(&mut self) -> Result<(), PageError>;
    /// Registers the `Fetch.requestPaused` listener and its responder.
    async fn listen_paused(&mut self) -> Result<(), PageError>;
    /// `Fetch.enable { patterns: [{ urlPattern: "*", requestStage: Request }] }`,
    /// acknowledged.
    async fn fetch_enable(&mut self) -> Result<(), PageError>;
    /// The main frame's URL now.
    async fn main_frame_url(&mut self) -> Result<String, PageError>;
    /// `Page.navigate` to `url` (the response's own URL), its one
    /// main-document request fulfilled with `html` by the `Fetch` layer:
    /// the page gets its real base URL and nothing reaches the network.
    /// A driver that cannot (requests hard-blocked) sets the content on
    /// `about:blank` instead.
    async fn navigate(&mut self, url: &str, html: &str) -> Result<(), PageError>;
    /// `Page.setDocumentContent` on the main frame.
    async fn set_content(&mut self, html: &str) -> Result<(), PageError>;
    /// Waits for the load event (bounded by the driver).
    async fn wait_load(&mut self);
    /// Where the page tried to go, if it did.
    fn escaped(&self) -> Option<String>;
    /// The laid-out content size, `(width, height)` CSS pixels.
    async fn content_size(&mut self) -> Result<(f64, f64), PageError>;
    /// `Page.captureScreenshot` of `0, 0, clip_width, height` CSS pixels
    /// (so `device_width` × `height × scale` device pixels), PNG. The
    /// capture is the one [`Capture::widened`] for the page: its clip may
    /// be wider than the viewport.
    async fn screenshot(&mut self, capture: Capture, height: u32) -> Result<Vec<u8>, PageError>;
}

/// The captured height, CSS pixels, for a page `content` CSS pixels tall.
/// The caps are re-derived for the capture's scale: at most
/// [`MAX_PAGE_HEIGHT`] CSS pixels, and in device pixels (`× scale`) at
/// most [`MAX_SHOT_SIDE`] tall and [`MAX_SHOT_PIXELS`] in all. A higher
/// scale therefore captures less of a very long page.
pub fn shot_height(capture: Capture, content: f64) -> u32 {
    let scale = capture.factor();
    let content = if content.is_finite() && content > 0.0 {
        // Finite, positive and clamped below: the cast saturates at most.
        content.ceil().min(f64::from(MAX_PAGE_HEIGHT)) as u32
    } else {
        1
    };
    let device_rows = MAX_SHOT_PIXELS / u64::from(capture.device_width.max(1));
    let by_pixels = u32::try_from(device_rows / u64::from(scale)).unwrap_or(u32::MAX);
    let by_side = MAX_SHOT_SIDE / scale;
    content
        .min(by_pixels)
        .min(by_side)
        .clamp(1, MAX_PAGE_HEIGHT)
}

fn check(d: &impl PageDriver) -> Result<(), PageError> {
    match d.escaped() {
        Some(to) => Err(PageError::Navigated(to)),
        None => Ok(()),
    }
}

/// Renders `html` (the document at the URL `at`, when known) on the fresh
/// `about:blank` page behind `d` with the viewport and scale of `capture`,
/// in the fixed order (see the [module docs](self)).
pub(crate) async fn render_page(
    d: &mut impl PageDriver,
    html: &str,
    at: Option<&str>,
    capture: Capture,
) -> Result<Shot, PageError> {
    d.disable_scripts().await?;
    d.harden().await?;
    d.set_viewport(capture).await?;
    d.watch_navigation().await?;
    // Listener → Fetch.enable → content: interception is on before the
    // page holds anything that could ask for a resource.
    d.listen_paused().await?;
    d.fetch_enable().await?;
    let url = d.main_frame_url().await?;
    if url != "about:blank" {
        return Err(PageError::NotBlank(url));
    }
    match at {
        Some(url) => d.navigate(url, html).await?,
        None => d.set_content(html).await?,
    }
    d.wait_load().await;
    check(d)?;
    let (content_w, content) = d.content_size().await?;
    // R5-1: a page wider than the viewport is captured to its width (up
    // to the cap); the height left in the budget follows from that.
    let shot = capture.widened(content_w);
    let height = shot_height(shot, content);
    let png = d.screenshot(shot, height).await?;
    check(d)?;
    Ok(Shot {
        png,
        width: shot.device_width,
        view_width: capture.device_width,
        // Whole CSS pixels first, so a page that fits is never "cut".
        content_width: capture.device_px(content_w.ceil()),
        content_height: capture.device_px(content.ceil()),
        height: height.saturating_mul(capture.factor()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Records the steps; fails the one named in `fail`.
    #[derive(Default)]
    struct Recorder {
        steps: Vec<&'static str>,
        fail: Option<&'static str>,
        url: String,
        escaped: Option<String>,
        escape_on: Option<&'static str>,
        /// The document URL given to `render_page`.
        to: Option<String>,
        height: f64,
        /// The laid-out width, CSS pixels (default 0: narrower than any
        /// viewport).
        width: f64,
        /// What `render_page` is asked to capture (default: 1000 px, scale 1).
        capture: Option<Capture>,
        /// What the viewport (height 0) and the screenshot were given.
        seen: Vec<(Capture, u32)>,
    }

    impl Recorder {
        fn new() -> Self {
            Self {
                url: "about:blank".into(),
                height: 1234.2,
                ..Self::default()
            }
        }

        fn step(&mut self, name: &'static str) -> Result<(), PageError> {
            self.steps.push(name);
            if self.escape_on == Some(name) {
                self.escaped = Some("http://x/".into());
            }
            if self.fail == Some(name) {
                return Err(PageError::Cdp(format!("{name} failed")));
            }
            Ok(())
        }
    }

    impl PageDriver for Recorder {
        async fn disable_scripts(&mut self) -> Result<(), PageError> {
            self.step("disable_scripts")
        }
        async fn harden(&mut self) -> Result<(), PageError> {
            self.step("harden")
        }
        async fn set_viewport(&mut self, c: Capture) -> Result<(), PageError> {
            self.seen.push((c, 0));
            self.step("set_viewport")
        }
        async fn watch_navigation(&mut self) -> Result<(), PageError> {
            self.step("watch_navigation")
        }
        async fn listen_paused(&mut self) -> Result<(), PageError> {
            self.step("listen_paused")
        }
        async fn fetch_enable(&mut self) -> Result<(), PageError> {
            self.step("fetch_enable")
        }
        async fn main_frame_url(&mut self) -> Result<String, PageError> {
            self.step("main_frame_url")?;
            Ok(self.url.clone())
        }
        async fn navigate(&mut self, _: &str, _: &str) -> Result<(), PageError> {
            self.step("navigate")
        }
        async fn set_content(&mut self, _: &str) -> Result<(), PageError> {
            self.step("set_content")
        }
        async fn wait_load(&mut self) {
            let _ = self.step("wait_load");
        }
        fn escaped(&self) -> Option<String> {
            self.escaped.clone()
        }
        async fn content_size(&mut self) -> Result<(f64, f64), PageError> {
            self.step("content_size")?;
            Ok((self.width, self.height))
        }
        async fn screenshot(&mut self, c: Capture, height: u32) -> Result<Vec<u8>, PageError> {
            self.seen.push((c, height));
            self.step("screenshot")?;
            Ok(vec![1, 2, 3])
        }
    }

    fn run(d: &mut Recorder) -> Result<Shot, PageError> {
        let rt = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        let to = d.to.clone();
        let capture = d.capture.unwrap_or(Capture::plain(1000));
        rt.block_on(render_page(d, "<p>x</p>", to.as_deref(), capture))
    }

    #[test]
    fn interception_is_on_before_content_is_set() {
        let mut d = Recorder::new();
        let shot = run(&mut d).unwrap();
        assert_eq!(
            d.steps,
            [
                "disable_scripts",
                "harden",
                "set_viewport",
                "watch_navigation",
                "listen_paused",
                "fetch_enable",
                "main_frame_url",
                "set_content",
                "wait_load",
                "content_size",
                "screenshot",
            ]
        );
        assert_eq!(shot.content_height, 1235);
        assert_eq!(shot.height, 1235);
        assert_eq!(shot.png, [1, 2, 3]);
    }

    #[test]
    fn a_failed_lockdown_step_never_sets_content() {
        for step in [
            "disable_scripts",
            "harden",
            "set_viewport",
            "watch_navigation",
            "listen_paused",
            "fetch_enable",
            "main_frame_url",
        ] {
            let mut d = Recorder::new();
            d.fail = Some(step);
            assert!(run(&mut d).is_err(), "{step}");
            assert!(!d.steps.contains(&"set_content"), "{step}: {:?}", d.steps);
            // Nor is the page sent to its URL.
            let mut d = Recorder::new();
            d.fail = Some(step);
            d.to = Some("http://shop.example/".into());
            assert!(run(&mut d).is_err(), "{step}");
            assert!(!d.steps.contains(&"navigate"), "{step}: {:?}", d.steps);
        }
    }

    /// D1: with the response's URL the page is sent there (and answered by
    /// the `Fetch` layer) at the very point the content would be set:
    /// after interception is on, and only from a fresh `about:blank`.
    #[test]
    fn a_known_url_is_navigated_to_after_interception_is_on() {
        let mut d = Recorder::new();
        d.to = Some("http://shop.example/a/page.html".into());
        run(&mut d).unwrap();
        assert_eq!(
            d.steps.get(5..9),
            Some(&["fetch_enable", "main_frame_url", "navigate", "wait_load"][..])
        );
        assert!(!d.steps.contains(&"set_content"));
        let mut d = Recorder::new();
        d.to = Some("http://shop.example/".into());
        d.url = "http://target.example/".into();
        assert!(matches!(run(&mut d), Err(PageError::NotBlank(_))));
        assert!(!d.steps.contains(&"navigate"));
    }

    #[test]
    fn content_goes_only_onto_about_blank() {
        let mut d = Recorder::new();
        d.url = "http://target.example/".into();
        assert_eq!(
            run(&mut d),
            Err(PageError::NotBlank("http://target.example/".into()))
        );
        assert!(!d.steps.contains(&"set_content"));
    }

    #[test]
    fn a_navigation_attempt_abandons_the_render() {
        for at in ["wait_load", "screenshot"] {
            let mut d = Recorder::new();
            d.escape_on = Some(at);
            assert_eq!(
                run(&mut d),
                Err(PageError::Navigated("http://x/".into())),
                "{at}"
            );
        }
    }

    #[test]
    fn nothing_is_ever_continued() {
        for policy in [
            ImagePolicy::None,
            ImagePolicy::HistoryOnly,
            ImagePolicy::HistoryLiveInScope,
        ] {
            assert_eq!(
                decide(Resource::Image, "http://x/a.png", policy),
                Decision::BlockImage
            );
            for r in [Resource::Document, Resource::Other] {
                assert_eq!(decide(r, "http://x/", policy), Decision::Block);
            }
        }
    }

    #[test]
    fn screenshots_are_capped() {
        let plain = Capture::plain;
        assert_eq!(shot_height(plain(1000), 500.5), 501);
        assert_eq!(shot_height(plain(1000), 1e9), MAX_PAGE_HEIGHT);
        // 2560 px wide: the pixel cap is lower than the height cap.
        let h = shot_height(plain(2560), 1e9);
        assert_eq!(u64::from(h), MAX_SHOT_PIXELS / 2560);
        for bad in [f64::NAN, f64::INFINITY, -5.0, 0.0] {
            assert_eq!(shot_height(plain(1000), bad), 1);
        }
        assert_eq!(shot_height(plain(0), 100.0), 100);
    }

    /// D8: the caps are in device pixels, so they hold at every scale and
    /// width (the height asked for is CSS pixels).
    #[test]
    fn the_caps_hold_at_every_scale() {
        for scale in 0..=4u32 {
            for device_width in [0u32, 1, 319, 640, 801, 1600, 2560, 5120, 7680, 16_384] {
                let c = Capture {
                    css_width: device_width.div_ceil(scale.max(1)),
                    device_width,
                    scale,
                };
                for content in [0.0, 0.4, 1.0, 799.5, 5461.0, 5462.0, 8192.5, 16_000.0, 1e12] {
                    let css = shot_height(c, content);
                    let rows = u64::from(css) * u64::from(scale.max(1));
                    assert!((1..=MAX_PAGE_HEIGHT).contains(&css), "{c:?} {content}");
                    assert!(rows <= u64::from(MAX_SHOT_SIDE), "{c:?} {content}");
                    assert!(
                        rows * u64::from(device_width) <= MAX_SHOT_PIXELS,
                        "{c:?} {content}: {rows} rows"
                    );
                }
            }
        }
        // The CSS caps, re-derived: 16 000 px at scale 1, the decoder's
        // longest side at 2 and 3, the pixel budget on a wide pane.
        let at = |device_width, scale| Capture {
            css_width: device_width / scale,
            device_width,
            scale,
        };
        assert_eq!(shot_height(at(800, 1), 1e9), 16_000);
        assert_eq!(shot_height(at(800, 2), 1e9), MAX_SHOT_SIDE / 2);
        assert_eq!(shot_height(at(900, 3), 1e9), MAX_SHOT_SIDE / 3);
        assert_eq!(
            u64::from(shot_height(at(4000, 2), 1e9)),
            MAX_SHOT_PIXELS / 4000 / 2
        );
        // A page that fits is whole at any scale.
        assert_eq!(shot_height(at(1600, 2), 3000.2), 3001);
    }

    /// D8: the viewport and the screenshot get the capture as asked, and the
    /// shot reports device pixels (the unit of the PNG).
    #[test]
    fn the_shot_is_in_device_pixels() {
        let mut d = Recorder::new();
        let capture = Capture {
            css_width: 401,
            device_width: 801,
            scale: 2,
        };
        d.capture = Some(capture);
        let shot = run(&mut d).unwrap();
        assert_eq!(d.seen, [(capture, 0), (capture, 1235)]);
        assert_eq!((shot.width, shot.height), (801, 2470));
        assert_eq!(shot.content_height, 2470, "not cut");
        assert_eq!(capture.clip_width(), 400.5);
        // Cut: the page is taller than the caps allow at this scale.
        let mut d = Recorder::new();
        d.capture = Some(capture);
        d.height = 20_000.0;
        let shot = run(&mut d).unwrap();
        assert_eq!(shot.height, MAX_SHOT_SIDE);
        assert_eq!(shot.content_height, 40_000);
    }

    /// Run 5, R5-1: a page wider than the viewport is captured to its
    /// width (the viewport stays), the height budget follows from that
    /// width, and the shot reports the viewport, full and captured widths.
    #[test]
    fn a_wide_page_is_captured_to_its_width() {
        let mut d = Recorder::new();
        d.width = 3000.0;
        d.height = 20_000.0;
        let shot = run(&mut d).unwrap();
        let viewport = Capture::plain(1000);
        let wide = Capture {
            device_width: 3000,
            ..viewport
        };
        assert_eq!(d.seen, [(viewport, 0), (wide, shot_height(wide, 20_000.0))]);
        assert_eq!(
            (shot.width, shot.view_width, shot.content_width),
            (3000, 1000, 3000)
        );
        // The budget is shared: 16 Mpx / 3000 rows, not 16 000.
        assert_eq!(u64::from(shot.height), MAX_SHOT_PIXELS / 3000);
        // Wider than the cap: cut at it, and the full width is kept.
        let mut d = Recorder::new();
        d.width = 50_000.0;
        let shot = run(&mut d).unwrap();
        assert_eq!(shot.width, viewport.max_device_width());
        assert_eq!(shot.content_width, 50_000);
        assert!(u64::from(shot.width) * u64::from(MIN_WIDE_REACH) <= MAX_SHOT_PIXELS);
        // A page that fits (or is narrower) keeps the viewport's width.
        for w in [0.0, 640.0, 999.6, 1000.0, f64::NAN, f64::INFINITY] {
            let mut d = Recorder::new();
            d.width = w;
            let shot = run(&mut d).unwrap();
            assert_eq!(shot.width, 1000, "{w}");
        }
    }

    /// R5-1: the width cap leaves [`MIN_WIDE_REACH`] at every scale, is
    /// never narrower than the viewport, and an odd device width (a
    /// fractional clip) is not widened by its own rounding.
    #[test]
    fn the_width_cap_leaves_the_reach() {
        for scale in 1..=3u32 {
            let c = Capture {
                css_width: 800,
                device_width: 800 * scale,
                scale,
            };
            let max = c.max_device_width();
            assert!(max <= MAX_SHOT_SIDE);
            let wide = c.widened(1e9);
            assert_eq!(wide.device_width, max.max(c.device_width), "{scale}");
            if max > c.device_width {
                assert!(
                    shot_height(wide, 1e9) >= MIN_WIDE_REACH.min(MAX_SHOT_SIDE / scale),
                    "{scale}"
                );
            }
        }
        assert_eq!(Capture::plain(1000).max_device_width(), 6990);
        let odd = Capture {
            css_width: 401,
            device_width: 801,
            scale: 2,
        };
        assert_eq!(odd.widened(401.0), odd);
        assert_eq!(odd.widened(400.2), odd);
        assert_eq!(odd.widened(500.0).device_width, 1000);
        // The cap is never below the viewport.
        let huge = Capture::plain(MAX_SHOT_SIDE);
        assert_eq!(huge.max_device_width(), MAX_SHOT_SIDE);
    }
}
