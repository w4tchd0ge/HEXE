//! Page lockdown (R5, design §4.6.5–8): the fixed order in which a fresh
//! `about:blank` page is locked down, given its content and photographed,
//! and what happens to every request it makes.
//!
//! [`render_page`] is generic over [`PageDriver`] so the order is tested
//! without a browser: scripts are off, the navigation watch and the
//! `Fetch.requestPaused` listener are registered, `Fetch.enable("*")` is
//! acknowledged, and only then is the content set. Nothing the page asks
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

/// Most pixels in one screenshot (the image renderer's cap: 64 MiB RGBA).
pub const MAX_SHOT_PIXELS: u64 = crate::render::image::MAX_PIXELS;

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
    /// Width, CSS pixels.
    pub width: u32,
    /// The page's laid-out height, CSS pixels.
    pub content_height: u32,
    /// Height captured (at most [`MAX_PAGE_HEIGHT`] and
    /// [`MAX_SHOT_PIXELS`] / width).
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
    /// `Emulation.setDeviceMetricsOverride(width, VIEWPORT_HEIGHT, 1)`.
    async fn set_viewport(&mut self, width: u32) -> Result<(), PageError>;
    /// Starts watching main-frame navigations and window opens.
    async fn watch_navigation(&mut self) -> Result<(), PageError>;
    /// Registers the `Fetch.requestPaused` listener and its responder.
    async fn listen_paused(&mut self) -> Result<(), PageError>;
    /// `Fetch.enable { patterns: [{ urlPattern: "*", requestStage: Request }] }`,
    /// acknowledged.
    async fn fetch_enable(&mut self) -> Result<(), PageError>;
    /// The main frame's URL now.
    async fn main_frame_url(&mut self) -> Result<String, PageError>;
    /// `Page.setDocumentContent` on the main frame.
    async fn set_content(&mut self, html: &str) -> Result<(), PageError>;
    /// Waits for the load event (bounded by the driver).
    async fn wait_load(&mut self);
    /// Where the page tried to go, if it did.
    fn escaped(&self) -> Option<String>;
    /// The laid-out content height, CSS pixels.
    async fn content_height(&mut self) -> Result<f64, PageError>;
    /// `Page.captureScreenshot` of `0, 0, width, height`, PNG.
    async fn screenshot(&mut self, width: u32, height: u32) -> Result<Vec<u8>, PageError>;
}

/// The captured height for a page `content` px tall at `width` px.
pub fn shot_height(width: u32, content: f64) -> u32 {
    let content = if content.is_finite() && content > 0.0 {
        // Finite, positive and clamped below: the cast saturates at most.
        content.ceil().min(f64::from(MAX_PAGE_HEIGHT)) as u32
    } else {
        1
    };
    let by_pixels = u32::try_from(MAX_SHOT_PIXELS / u64::from(width.max(1))).unwrap_or(u32::MAX);
    content.min(by_pixels).clamp(1, MAX_PAGE_HEIGHT)
}

fn check(d: &impl PageDriver) -> Result<(), PageError> {
    match d.escaped() {
        Some(to) => Err(PageError::Navigated(to)),
        None => Ok(()),
    }
}

/// Renders `html` on the fresh `about:blank` page behind `d` at `width`
/// CSS pixels, in the fixed order (see the [module docs](self)).
pub(crate) async fn render_page(
    d: &mut impl PageDriver,
    html: &str,
    width: u32,
) -> Result<Shot, PageError> {
    d.disable_scripts().await?;
    d.harden().await?;
    d.set_viewport(width).await?;
    d.watch_navigation().await?;
    // Listener → Fetch.enable → content: interception is on before the
    // page holds anything that could ask for a resource.
    d.listen_paused().await?;
    d.fetch_enable().await?;
    let url = d.main_frame_url().await?;
    if url != "about:blank" {
        return Err(PageError::NotBlank(url));
    }
    d.set_content(html).await?;
    d.wait_load().await;
    check(d)?;
    let content = d.content_height().await?;
    let height = shot_height(width, content);
    let png = d.screenshot(width, height).await?;
    check(d)?;
    Ok(Shot {
        png,
        width,
        content_height: if content.is_finite() && content > 0.0 {
            // Clamped to u32 by the float→int cast's saturation.
            content.ceil() as u32
        } else {
            0
        },
        height,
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
        height: f64,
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
        async fn set_viewport(&mut self, _: u32) -> Result<(), PageError> {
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
        async fn set_content(&mut self, _: &str) -> Result<(), PageError> {
            self.step("set_content")
        }
        async fn wait_load(&mut self) {
            let _ = self.step("wait_load");
        }
        fn escaped(&self) -> Option<String> {
            self.escaped.clone()
        }
        async fn content_height(&mut self) -> Result<f64, PageError> {
            self.step("content_height")?;
            Ok(self.height)
        }
        async fn screenshot(&mut self, _: u32, _: u32) -> Result<Vec<u8>, PageError> {
            self.step("screenshot")?;
            Ok(vec![1, 2, 3])
        }
    }

    fn run(d: &mut Recorder) -> Result<Shot, PageError> {
        let rt = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        rt.block_on(render_page(d, "<p>x</p>", 1000))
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
                "content_height",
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
        }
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
        assert_eq!(shot_height(1000, 500.5), 501);
        assert_eq!(shot_height(1000, 1e9), MAX_PAGE_HEIGHT);
        // 2560 px wide: the pixel cap is lower than the height cap.
        let h = shot_height(2560, 1e9);
        assert_eq!(u64::from(h), MAX_SHOT_PIXELS / 2560);
        for bad in [f64::NAN, f64::INFINITY, -5.0, 0.0] {
            assert_eq!(shot_height(1000, bad), 1);
        }
        assert_eq!(shot_height(0, 100.0), 100);
    }
}
