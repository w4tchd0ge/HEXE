//! Render jobs (R2): the engine side of the Render view.
//!
//! [`EngineHandle::render`](super::EngineHandle::render) hands a full
//! response to the core [`RenderService`] on a spawned task and answers
//! with [`EngineNotice::Rendered`](super::EngineNotice::Rendered) (W1
//! request-id pattern; results are `Arc`s into the cache, so the notice
//! carries no body). At most [`MAX_RUNNING`] renders run at once; a pane
//! that moves on cancels its previous request
//! ([`EngineHandle::cancel_render`](super::EngineHandle::cancel_render)),
//! so holding `j` in the history never queues a render per row.
//!
//! [`write_default`] is "Save renderer as default for <category>": it sets
//! `[render.renderer] <category>` in `config.toml` through
//! [`crate::config::edit`] (only the key's bytes change; comments and
//! layout kept), atomically, on the engine's one config write queue (shared
//! with the Settings tool, J5), and the reload then reaches every pane.

use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};

use hexe_core::history::HistoryStore;
use hexe_core::net::Client;
use hexe_core::render::{
    CancellationToken, Category, Choice, HistoryImageSource, ImagePolicy, RenderService,
};
use hexe_core::scope::SharedScope;
use tokio::sync::Semaphore;

use super::RequestId;

/// The live client to attach to the Chromium image source for `images`
/// (R10): the engine's own client **only** under the per-project
/// `history+live-in-scope` opt-in, otherwise `None`. Any other policy keeps
/// the history-only source with no client, so it never fetches.
pub fn live_client(images: ImagePolicy, client: Option<Client>) -> Option<Client> {
    images.allows_live().then_some(client).flatten()
}

/// Renders running at once; more wait (cancelled ones never start).
pub const MAX_RUNNING: usize = 2;

/// The render service and the requests in flight.
#[derive(Debug)]
pub struct RenderJobs {
    /// The core pipeline (settings, registry, cache).
    pub service: Arc<RenderService>,
    tokens: Mutex<HashMap<RequestId, CancellationToken>>,
    running: Semaphore,
}

impl Default for RenderJobs {
    fn default() -> Self {
        Self {
            service: Arc::new(RenderService::default()),
            tokens: Mutex::new(HashMap::new()),
            running: Semaphore::new(MAX_RUNNING),
        }
    }
}

impl RenderJobs {
    /// Registers `request` and returns its cancellation token.
    pub fn start(&self, request: RequestId) -> CancellationToken {
        let token = CancellationToken::new();
        self.tokens
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(request, token.clone());
        token
    }

    /// Forgets `request` (it finished).
    pub fn finish(&self, request: RequestId) {
        self.tokens
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&request);
    }

    /// Cancels `request` if it is still running or waiting.
    pub fn cancel(&self, request: RequestId) {
        if let Some(t) = self
            .tokens
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&request)
        {
            t.cancel();
        }
    }

    /// Requests in flight.
    #[cfg(test)]
    pub fn in_flight(&self) -> usize {
        self.tokens
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .len()
    }

    /// Test gate (QA-ST5-01): hold a render slot so a request waits for
    /// one; dropping the permit releases it. While every slot is held a
    /// request cannot start, so a cancel lands while it waits.
    #[cfg(test)]
    pub async fn hold_slot(&self) -> tokio::sync::SemaphorePermit<'_> {
        self.running
            .acquire()
            .await
            .expect("the render semaphore is never closed")
    }

    /// (Re)builds the Chromium image source from the project `history` and
    /// `scope` and hands it to the render service (R6). `client` is `Some`
    /// only for a project that opted into `history+live-in-scope` (R10): the
    /// service then serves image requests from history first and, on a miss,
    /// a scoped live fetch. Without a client the source never fetches, so a
    /// project that did not opt in stays zero-egress. A `None` history leaves
    /// the previous source untouched (no project store, no images to serve).
    pub fn set_image_source(
        &self,
        history: Option<HistoryStore>,
        scope: SharedScope,
        client: Option<Client>,
    ) {
        if history.is_none() {
            return;
        }
        let source = HistoryImageSource::new(history, scope, client);
        self.service.set_image_source(Arc::new(source));
    }

    /// Waits for a free slot, or `None` once `cancel` fires.
    pub async fn slot(
        &self,
        cancel: &CancellationToken,
    ) -> Option<tokio::sync::SemaphorePermit<'_>> {
        tokio::select! {
            p = self.running.acquire() => p.ok(),
            () = cancel.cancelled() => None,
        }
    }
}

/// Sets `[render.renderer] <category> = "<choice>"` in the config file at
/// `path` (created if missing), keeping everything else as written. Blocking
/// (file I/O): call off the UI thread.
pub fn write_default(path: &Path, category: Category, choice: &Choice) -> Result<(), String> {
    if !Category::CONFIGURABLE.contains(&category)
        || Choice::parse(choice.as_str(), category).is_none()
    {
        return Err(format!(
            "{} cannot be the default for {category}",
            choice.as_str()
        ));
    }
    write_values(
        path,
        &[(&["render", "renderer"], category.key(), choice.as_str())],
    )
}

/// Sets `[render] image_backend` and `[render] protocol` in the config
/// file at `path` ("Save image settings as default", R3), like
/// [`write_default`]. Blocking.
pub fn write_image_defaults(path: &Path, backend: &str, protocol: &str) -> Result<(), String> {
    if crate::render_view::image::ImageBackend::parse(backend).is_none()
        || crate::config::render::GraphicsChoice::parse(protocol).is_none()
    {
        return Err(format!("{backend} / {protocol} is not an image setting"));
    }
    write_values(
        path,
        &[
            (&["render"], "image_backend", backend),
            (&["render"], "protocol", protocol),
        ],
    )
}

/// Sets string values in the config file at `path`, keeping everything
/// else as written ([`crate::config::edit::write_values`]).
fn write_values(path: &Path, edits: &[(&[&str], &str, &str)]) -> Result<(), String> {
    crate::config::edit::write_values(path, edits)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_keep_comments_and_other_keys() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        std::fs::write(
            &path,
            "# mine\n[ui]\ntheme = \"dark\" # keep\n\n[render.renderer]\npdf = \"off\"\n",
        )
        .unwrap();
        write_default(&path, Category::Html, &Choice::Renderer("body".into())).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.starts_with("# mine\n[ui]\ntheme = \"dark\" # keep\n"));
        assert!(text.contains("pdf = \"off\""));
        assert!(text.contains("html = \"body\""));
        // The result loads, with the new default.
        let c = crate::config::load(dir.path()).unwrap();
        assert_eq!(
            c.settings.render.resolve().0.settings.renderer.html,
            Choice::Renderer("body".into())
        );
        assert!(c.warnings.is_empty(), "{:?}", c.warnings);
    }

    #[test]
    fn creates_the_file_and_refuses_bad_input() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sub").join("config.toml");
        write_default(&path, Category::Pdf, &Choice::Auto).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert_eq!(text.trim(), "[render.renderer]\npdf = \"auto\"");
        assert!(write_default(&path, Category::Other, &Choice::Auto).is_err());
        assert!(
            write_default(&path, Category::Pdf, &Choice::Renderer("svg".into())).is_err(),
            "not a PDF renderer"
        );
        std::fs::write(&path, "render = 3\n").unwrap();
        let e = write_default(&path, Category::Pdf, &Choice::Off).unwrap_err();
        assert!(e.contains("not a table"), "{e}");
        std::fs::write(&path, "[render\n").unwrap();
        let e = write_default(&path, Category::Pdf, &Choice::Off).unwrap_err();
        assert!(e.contains("fix it first"), "{e}");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "[render\n");
    }

    #[cfg(unix)]
    #[test]
    fn a_symlinked_config_stays_a_symlink() {
        let dir = tempfile::tempdir().unwrap();
        let real = dir.path().join("real.toml");
        std::fs::write(&real, "[ui]\n").unwrap();
        let link = dir.path().join("config.toml");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        write_default(&link, Category::Svg, &Choice::Off).unwrap();
        assert!(std::fs::symlink_metadata(&link)
            .unwrap()
            .file_type()
            .is_symlink());
        assert!(std::fs::read_to_string(&real)
            .unwrap()
            .contains("svg = \"off\""));
    }

    /// QA R2: a dangling symlink stays a link (no regular file replaces
    /// it), a directory is refused, a private file stays private, and a
    /// file that does not parse or is not UTF-8 is never rewritten.
    #[cfg(unix)]
    #[test]
    fn links_modes_and_bad_files_are_never_clobbered() {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = tempfile::tempdir().unwrap();
        let link = dir.path().join("config.toml");
        std::os::unix::fs::symlink(dir.path().join("gone.toml"), &link).unwrap();
        let e = write_default(&link, Category::Html, &Choice::Off).unwrap_err();
        assert!(e.contains("missing file"), "{e}");
        assert!(std::fs::symlink_metadata(&link)
            .unwrap()
            .file_type()
            .is_symlink());
        assert!(!dir.path().join("gone.toml").exists());

        let sub = dir.path().join("as-dir");
        std::fs::create_dir(&sub).unwrap();
        assert!(write_default(&sub, Category::Html, &Choice::Off).is_err());

        let private = dir.path().join("private.toml");
        std::fs::write(&private, "# secret = \"x\"\n").unwrap();
        std::fs::set_permissions(&private, std::fs::Permissions::from_mode(0o600)).unwrap();
        write_default(&private, Category::Html, &Choice::Off).unwrap();
        let mode = std::fs::metadata(&private).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
        let text = std::fs::read_to_string(&private).unwrap();
        // Kept (toml_edit puts a comment-only file's trailing comments
        // after the new table).
        assert!(text.contains("# secret = \"x\"\n"), "{text}");

        let bad = dir.path().join("bad.toml");
        std::fs::write(&bad, b"token = \"hunter2\"\n[render\n\xff").unwrap();
        let e = write_default(&bad, Category::Html, &Choice::Off).unwrap_err();
        assert!(!e.contains("hunter2"), "no file content echoed: {e}");
        assert_eq!(
            std::fs::read(&bad).unwrap(),
            b"token = \"hunter2\"\n[render\n\xff"
        );
        std::fs::write(&bad, "token = \"hunter2\"\n[render\n").unwrap();
        let e = write_default(&bad, Category::Html, &Choice::Off).unwrap_err();
        assert!(!e.contains("hunter2"), "no file content echoed: {e}");
        // No temp files are left behind by the refusals.
        let names: Vec<_> = std::fs::read_dir(dir.path())
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        assert!(names.iter().all(|n| !n.starts_with(".tmp")), "{names:?}");
    }

    /// R3: "Save render image backend and protocol as default" writes both
    /// keys under `[render]`, through the same symlink-safe writer.
    #[cfg(unix)]
    #[test]
    fn image_defaults_are_written_through_links() {
        let dir = tempfile::tempdir().unwrap();
        let real = dir.path().join("real.toml");
        std::fs::write(&real, "[render]\n# mine\nenabled = true\n").unwrap();
        let link = dir.path().join("config.toml");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        write_image_defaults(&link, "builtin", "sixel").unwrap();
        assert!(std::fs::symlink_metadata(&link)
            .unwrap()
            .file_type()
            .is_symlink());
        let text = std::fs::read_to_string(&real).unwrap();
        assert!(text.contains("# mine\nenabled = true\n"), "{text}");
        assert!(text.contains("image_backend = \"builtin\""), "{text}");
        assert!(text.contains("protocol = \"sixel\""), "{text}");
        let c = crate::config::load(dir.path()).unwrap();
        let o = c.settings.render.resolve().0;
        assert_eq!(
            o.graphics,
            crate::config::render::GraphicsChoice::Fixed(
                hexe_core::render::GraphicsProtocol::Sixel
            )
        );
        assert!(write_image_defaults(&link, "chafa", "sixel").is_err());
        assert!(write_image_defaults(&link, "builtin", "vt340").is_err());
    }

    /// R10: the live client is attached only under the per-project
    /// `history+live-in-scope` opt-in; every other policy gets no client, so
    /// the image source never fetches.
    #[test]
    fn live_client_attaches_only_under_the_opt_in() {
        let client = || Client::new(hexe_core::net::ClientConfig::default()).unwrap();
        // Opt-in with a client available: attached.
        assert!(live_client(ImagePolicy::HistoryLiveInScope, Some(client())).is_some());
        // History-only / none: never attached, even with a client available.
        assert!(live_client(ImagePolicy::HistoryOnly, Some(client())).is_none());
        assert!(live_client(ImagePolicy::None, Some(client())).is_none());
        // Opt-in but no client (no data directory): still none.
        assert!(live_client(ImagePolicy::HistoryLiveInScope, None).is_none());
    }

    #[tokio::test]
    async fn cancelled_requests_never_take_a_slot() {
        let jobs = RenderJobs::default();
        let a = jobs.start(1);
        let b = jobs.start(2);
        let _one = jobs.slot(&a).await;
        let _two = jobs.slot(&b).await;
        let c = jobs.start(3);
        jobs.cancel(3);
        assert!(jobs.slot(&c).await.is_none(), "full and cancelled: no slot");
        jobs.finish(1);
        jobs.finish(2);
        assert_eq!(jobs.in_flight(), 0);
    }
}
