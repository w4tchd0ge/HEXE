//! `pdf.hayro` (R7, design §4.8): a PDF response rendered to page images by
//! a **sandboxed subprocess**, the same `hexe` binary re-invoked as
//! `hexe --render-worker pdf`.
//!
//! Compiled only with the cargo feature `render-pdf-hayro` (off by
//! default). Nothing untrusted runs in the main process: the parent only
//! spawns the worker, writes the raw PDF down a pipe and reads back one
//! composite PNG. The worker ([`worker`]) is where [`hayro`](https://docs.rs/hayro)
//! parses and rasterises the document, behind these layers:
//!
//! 1. **Separate process.** A parser bug cannot touch hexe's address space.
//! 2. **Network namespace** where available ([`sandbox`]: `bwrap
//!    --unshare-net`, else `unshare --net`) so the worker has no route at
//!    all. hayro opens no sockets regardless, so a PDF never causes an
//!    outbound connection (asserted by the egress test).
//! 3. **Resource limits** set by the worker itself (`RLIMIT_AS`,
//!    `RLIMIT_CPU`, `RLIMIT_NOFILE` via `rustix`).
//! 4. **Wall-clock timeout + SIGKILL** from the parent (this module).
//! 5. **No inherited fds**: the child gets only stdin/stdout/stderr; every
//!    other descriptor hexe holds is `O_CLOEXEC`.
//! 6. **Hard caps**: pages ≤ 20, DPI ≤ 200, input ≤ 32 MiB, and a total
//!    output pixel budget — all clamped by [`Limits`], enforced again in
//!    the worker.
//! 7. **No JavaScript, forms, actions or embedded files**: hayro implements
//!    none of them, so the attack surface is absent, not merely disabled.
//!
//! The worker returns the pages composited top to bottom into one tall
//! image; the Render pane draws it at the pane width and scrolls it, like a
//! Chromium page screenshot ([`PixelPage::page`]).

pub mod extract;
pub mod proto;
pub mod render;
pub mod sandbox;
pub mod worker;

#[cfg(test)]
mod tests;

use std::ffi::OsString;
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio_util::sync::CancellationToken;

use super::{
    Availability, Category, Limits, PageInfo, PixelPage, RenderEnv, RenderError, RenderFuture,
    RenderInput, RenderOutput, Renderer, StyledText, TextLine, TextStyle, Why, TEXT_MAX_BYTES,
};
use proto::{WorkerMode, WorkerReply, WorkerRequest};

/// Id of the hayro PDF renderer.
pub const PDF_HAYRO_ID: &str = "pdf.hayro";

/// Id of the PDF text-extraction renderer (R8).
pub const PDF_TEXT_ID: &str = "pdf.text";

/// Why the PDF worker is unavailable off Unix.
pub const NOT_UNIX: &str = "the PDF render worker needs a Unix subprocess";

/// Longest worker stderr tail kept for a failure message, bytes.
const STDERR_TAIL: usize = 2 * 1024;

/// How long to wait for the worker to exit after its reply has been read
/// before killing it. A healthy worker closes immediately; a worker that
/// floods stdout past the cap makes the bounded reader stop reading, so the
/// child can block forever on a full pipe — this bounds the reap (QA-700).
const REAP_GRACE: Duration = Duration::from_secs(2);

/// The `pdf.hayro` renderer. See the [module docs](self).
#[derive(Debug, Default)]
pub struct PdfHayroRenderer {
    /// The namespace wrapper found on first use (then cached). `None` means
    /// "not looked up yet"; `Some(None)` means "no wrapper, run directly".
    isolation: Mutex<Option<Option<sandbox::Isolation>>>,
}

impl PdfHayroRenderer {
    /// A new renderer.
    pub fn new() -> Self {
        Self::default()
    }

    /// The namespace wrapper to use (looked up once).
    fn isolation(&self) -> Option<sandbox::Isolation> {
        let mut guard = self
            .isolation
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if guard.is_none() {
            *guard = Some(sandbox::find_isolation(std::env::var_os("PATH").as_deref()));
        }
        guard.clone().flatten()
    }
}

/// Decodes the worker's composite PNG into the picture the Render pane
/// scrolls. The bytes are hexe's own PNG, but the decoder is still bounded.
fn to_pixels(
    png: &[u8],
    pages_rendered: u32,
    pages_total: u32,
    max_pages: u32,
    sandboxed: bool,
) -> Result<PixelPage, RenderError> {
    use image::ImageFormat;
    let fail = |e: super::image::ImageError| RenderError::Failed(format!("PDF render: {e}"));
    if png.len() > super::image::MAX_INPUT_BYTES * 4 {
        return Err(RenderError::Failed("PDF render is too large".into()));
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
        .map_err(|e| RenderError::Failed(format!("PDF render: {e}")))?
        .into_rgba8();
    super::image::check_size(img.width(), img.height()).map_err(fail)?;
    let full_height = img.height();
    Ok(PixelPage {
        id: super::image::next_pixel_id(),
        width: img.width(),
        height: img.height(),
        rgba: img.into_raw(),
        format: "PDF",
        source: (w, h),
        text_not_drawn: false,
        // Drawn at the pane width and scrolled, like a page screenshot.
        page: Some(PageInfo {
            blocked: 0,
            images_history: 0,
            images_live: 0,
            full_height,
            // The composite is its own width: nothing beside it.
            full_width: 0,
            view_width: 0,
            scale: 1,
            // The Render view shows the page count and the isolation note
            // from this (QA-701, multi-page notice).
            pdf: Some(super::PdfInfo {
                pages_rendered,
                pages_total,
                max_pages,
                sandboxed,
            }),
        }),
    })
}

/// A short, single-line tail of the worker's stderr for a failure message.
fn tail(bytes: &[u8]) -> String {
    let start = bytes.len().saturating_sub(STDERR_TAIL);
    let text = String::from_utf8_lossy(&bytes[start..]);
    let line = text.lines().last().unwrap_or("").trim();
    line.chars().take(200).collect()
}

/// Spawns the worker, runs the protocol with a hard timeout, and kills the
/// child (and its process group) if it overruns or the render is cancelled.
async fn run_worker(
    program: PathBuf,
    args: Vec<OsString>,
    request: Vec<u8>,
    timeout: Duration,
    cancel: CancellationToken,
) -> Result<WorkerReply, RenderError> {
    let mut cmd = tokio::process::Command::new(&program);
    cmd.args(&args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    // Defence in depth: the worker never reads these, but a hostile PDF must
    // not be able to lean on an inherited proxy either.
    for v in [
        "http_proxy",
        "https_proxy",
        "all_proxy",
        "HTTP_PROXY",
        "HTTPS_PROXY",
        "ALL_PROXY",
    ] {
        cmd.env_remove(v);
    }
    // QA-1746: nor HEXE's own variables (the API key above all).
    crate::childenv::scrub_own(&mut cmd);
    #[cfg(unix)]
    {
        // Own process group so the whole wrapper + worker tree can be
        // killed with one signal on timeout (`process_group` is tokio's own
        // inherent method on Unix).
        cmd.process_group(0);
    }
    let mut child = cmd.spawn().map_err(|e| {
        RenderError::Unavailable(Why::StartFailed {
            detail: e.to_string(),
        })
    })?;

    let (Some(mut stdin), Some(mut stdout), Some(mut stderr)) =
        (child.stdin.take(), child.stdout.take(), child.stderr.take())
    else {
        kill(&mut child);
        return Err(RenderError::Failed("no pipes to the PDF worker".into()));
    };

    let stderr_buf = Arc::new(Mutex::new(Vec::new()));
    let stderr_sink = Arc::clone(&stderr_buf);
    let stderr_task = tokio::spawn(async move {
        let mut buf = [0u8; 1024];
        while let Ok(n) = stderr.read(&mut buf).await {
            if n == 0 {
                break;
            }
            let mut g = stderr_sink.lock().unwrap_or_else(PoisonError::into_inner);
            g.extend_from_slice(&buf[..n]);
            let overflow = g.len().saturating_sub(STDERR_TAIL);
            if overflow > 0 {
                g.drain(..overflow);
            }
        }
    });

    let exchange = async {
        let writer = async move {
            let _ = stdin.write_all(&request).await;
            let _ = stdin.shutdown().await;
            drop(stdin);
        };
        let reader = async {
            let mut out = Vec::new();
            let cap = proto::MAX_PNG_BYTES + 1024;
            let mut buf = [0u8; 16 * 1024];
            loop {
                match stdout.read(&mut buf).await {
                    Ok(0) | Err(_) => break,
                    Ok(n) => {
                        if out.len() + n > cap {
                            break;
                        }
                        out.extend_from_slice(&buf[..n]);
                    }
                }
            }
            out
        };
        let (_, bytes) = tokio::join!(writer, reader);
        bytes
    };

    let outcome = tokio::select! {
        bytes = tokio::time::timeout(timeout, exchange) => bytes,
        () = cancel.cancelled() => {
            kill(&mut child);
            stderr_task.abort();
            return Err(RenderError::Cancelled);
        }
    };

    let bytes = match outcome {
        Ok(bytes) => bytes,
        Err(_) => {
            kill(&mut child);
            stderr_task.abort();
            return Err(RenderError::TimedOut(timeout));
        }
    };
    // The worker has written its reply; let it exit, then collect stderr.
    // Bounded: if the worker wrote past the cap the reader stopped reading, so
    // the child could block forever on a full stdout pipe — kill it rather
    // than wait unboundedly (QA-700).
    if tokio::time::timeout(REAP_GRACE, child.wait())
        .await
        .is_err()
    {
        kill(&mut child);
        let _ = child.wait().await;
    }
    let _ = stderr_task.await;
    let errtail = tail(&stderr_buf.lock().unwrap_or_else(PoisonError::into_inner));

    match proto::read_response(&mut &bytes[..]) {
        Ok(WorkerReply::Error(msg)) => Err(RenderError::Failed(msg)),
        Ok(reply) => Ok(reply),
        Err(_) if !errtail.is_empty() => {
            Err(RenderError::Failed(format!("PDF worker failed: {errtail}")))
        }
        Err(e) => Err(RenderError::Failed(format!("PDF worker: {e}"))),
    }
}

/// SIGKILLs the child and, on Linux, its whole process group.
fn kill(child: &mut tokio::process::Child) {
    #[cfg(target_os = "linux")]
    if let Some(pid) = child.id().and_then(|p| i32::try_from(p).ok()) {
        if let Some(pid) = rustix::process::Pid::from_raw(pid) {
            let _ = rustix::process::kill_process_group(pid, rustix::process::Signal::KILL);
        }
    }
    let _ = child.start_kill();
}

impl Renderer for PdfHayroRenderer {
    fn id(&self) -> &'static str {
        PDF_HAYRO_ID
    }

    fn name(&self) -> &'static str {
        "PDF (hayro)"
    }

    fn categories(&self) -> &'static [Category] {
        &[Category::Pdf]
    }

    fn needs_graphics(&self) -> bool {
        true
    }

    fn availability(&self, _: &RenderEnv) -> Availability {
        if !cfg!(unix) {
            return Availability::Unavailable(Why::SandboxUnavailable {
                detail: NOT_UNIX.into(),
            });
        }
        match std::env::current_exe() {
            Ok(_) => Availability::Available,
            Err(e) => Availability::Unavailable(Why::StartFailed {
                detail: format!("cannot find the hexe binary: {e}"),
            }),
        }
    }

    fn render(
        &self,
        input: RenderInput,
        limits: &Limits,
        cancel: CancellationToken,
    ) -> RenderFuture {
        let worker = std::env::current_exe();
        let isolation = self.isolation();
        // QA-701: a PDF rendered without a namespace wrapper is
        // resource-limited only, not network-sandboxed; the Render view
        // warns, so carry the fact through to the picture.
        let sandboxed = isolation.is_some();
        let max_pages = limits.pdf_max_pages;
        let request = WorkerRequest {
            mode: WorkerMode::Render,
            max_pages,
            dpi: limits.pdf_dpi,
            max_total_pixels: u32::try_from(super::image::MAX_PIXELS).unwrap_or(u32::MAX),
            max_side: super::image::MAX_OUTPUT_SIDE,
            pdf: input.body.to_vec(),
        };
        let timeout = limits.timeout;
        Box::pin(async move {
            if request.pdf.len() > proto::MAX_PDF_BYTES {
                return Err(RenderError::TooLarge {
                    category: Category::Pdf,
                    limit: proto::MAX_PDF_BYTES as u64,
                });
            }
            let worker = worker.map_err(|e| {
                RenderError::Failed(format!(
                    "PDF worker could not start (cannot find the hexe binary: {e})"
                ))
            })?;
            let (program, args) = sandbox::command_line(isolation.as_ref(), &worker);
            tracing::debug!(?program, sandboxed, "launching PDF render worker");
            let encoded = request.encode();
            // A spawn failure is surfaced as "PDF worker could not start
            // (<detail>)" rather than a generic failure (UX R7 should #3).
            let reply = match run_worker(program, args, encoded, timeout, cancel).await {
                Ok(reply) => reply,
                Err(RenderError::Unavailable(Why::StartFailed { detail })) => {
                    return Err(RenderError::Failed(format!(
                        "PDF worker could not start ({detail})"
                    )));
                }
                Err(e) => return Err(e),
            };
            let res = match reply {
                WorkerReply::Pixels(res) => res,
                WorkerReply::Text(_) => {
                    return Err(RenderError::Failed(
                        "PDF worker returned text for a render request".into(),
                    ))
                }
                // `Error` is mapped to `Failed` inside `run_worker`.
                WorkerReply::Error(msg) => return Err(RenderError::Failed(msg)),
            };
            let (png, rendered, total) = (res.png, res.pages_rendered, res.pages_total);
            tokio::task::spawn_blocking(move || {
                to_pixels(&png, rendered, total, max_pages, sandboxed)
            })
            .await
            .map_err(|e| RenderError::Failed(format!("PDF decode failed: {e}")))?
            .map(RenderOutput::Pixels)
        })
    }
}

/// The `pdf.text` renderer (R8): extracts the page text of a PDF in the same
/// sandboxed `hexe --render-worker pdf` subprocess as [`PdfHayroRenderer`],
/// and shows it as a read-only styled-text view. It needs **no** graphics
/// protocol, so it is the PDF fallback on a plain terminal (and the
/// text-only view a tester can always reach).
///
/// Extraction is best-effort and font-naive (see [`extract`]); the view
/// says so for a document whose text does not come out cleanly. The input
/// is as hostile as for the rasteriser, so the same process/rlimit/kill/
/// network-namespace isolation applies, and egress stays zero.
#[derive(Debug, Default)]
pub struct PdfTextRenderer {
    isolation: Mutex<Option<Option<sandbox::Isolation>>>,
}

impl PdfTextRenderer {
    /// A new renderer.
    pub fn new() -> Self {
        Self::default()
    }

    /// The namespace wrapper to use (looked up once).
    fn isolation(&self) -> Option<sandbox::Isolation> {
        let mut guard = self
            .isolation
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if guard.is_none() {
            *guard = Some(sandbox::find_isolation(std::env::var_os("PATH").as_deref()));
        }
        guard.clone().flatten()
    }
}

/// Turns extracted text into the read-only styled view: an isolation and
/// page-count note, then the text with the decoded-body glyph rules (control
/// bytes and bidi/zero-width characters become visible escapes), then a
/// truncation note. Returns `None` only if the shared text layout cancels.
fn text_to_view(
    res: &proto::TextResponse,
    sandboxed: bool,
    cancel: &CancellationToken,
) -> StyledText {
    let mut lines: Vec<TextLine> = Vec::new();

    if !sandboxed {
        let mut l = TextLine::default();
        l.push(
            "⚠ no network sandbox (bwrap/unshare not found)",
            TextStyle::Warn,
        );
        lines.push(l);
    }
    if res.pages_rendered < res.pages_total {
        let mut l = TextLine::default();
        l.push(
            &format!(
                "text from pages 1–{} of {}",
                res.pages_rendered, res.pages_total
            ),
            TextStyle::Muted,
        );
        lines.push(l);
    }
    // A blank separator after any notes.
    if !lines.is_empty() {
        lines.push(TextLine::default());
    }

    if res.text.trim().is_empty() {
        let mut l = TextLine::default();
        l.push(
            "(no extractable text — the PDF may be scanned images, or use \
             fonts this minimal extractor cannot map)",
            TextStyle::Muted,
        );
        lines.push(l);
        return StyledText {
            lines,
            cut: None,
            tabular: false,
        };
    }

    // Reuse the decoded-body styling so escapes match the rest of hexe.
    let shown = res
        .text
        .as_bytes()
        .get(..TEXT_MAX_BYTES.min(res.text.len()))
        .unwrap_or(res.text.as_bytes());
    let mut cut = None;
    if let Some(body) = super::text::styled_view(shown, cancel, |_| TextStyle::Plain) {
        lines.extend(body.lines);
    }
    if res.truncated || res.text.len() > shown.len() {
        let mut l = TextLine::default();
        l.push("… text truncated", TextStyle::Muted);
        lines.push(l);
        cut = Some("PDF text truncated".to_owned());
    }
    StyledText {
        lines,
        cut,
        tabular: false,
    }
}

impl Renderer for PdfTextRenderer {
    fn id(&self) -> &'static str {
        PDF_TEXT_ID
    }

    fn name(&self) -> &'static str {
        "PDF text"
    }

    fn categories(&self) -> &'static [Category] {
        &[Category::Pdf]
    }

    fn needs_graphics(&self) -> bool {
        false
    }

    fn availability(&self, _env: &RenderEnv) -> Availability {
        if !cfg!(unix) {
            return Availability::Unavailable(Why::SandboxUnavailable {
                detail: NOT_UNIX.into(),
            });
        }
        match std::env::current_exe() {
            Ok(_) => Availability::Available,
            Err(e) => Availability::Unavailable(Why::StartFailed {
                detail: format!("cannot find the hexe binary: {e}"),
            }),
        }
    }

    fn render(
        &self,
        input: RenderInput,
        limits: &Limits,
        cancel: CancellationToken,
    ) -> RenderFuture {
        let worker = std::env::current_exe();
        let isolation = self.isolation();
        let sandboxed = isolation.is_some();
        let request = WorkerRequest {
            mode: WorkerMode::Text,
            max_pages: limits.pdf_max_pages,
            dpi: limits.pdf_dpi,
            max_total_pixels: 0,
            max_side: 0,
            pdf: input.body.to_vec(),
        };
        let timeout = limits.timeout;
        Box::pin(async move {
            if request.pdf.len() > proto::MAX_PDF_BYTES {
                return Err(RenderError::TooLarge {
                    category: Category::Pdf,
                    limit: proto::MAX_PDF_BYTES as u64,
                });
            }
            let worker = worker.map_err(|e| {
                RenderError::Failed(format!(
                    "PDF worker could not start (cannot find the hexe binary: {e})"
                ))
            })?;
            let (program, args) = sandbox::command_line(isolation.as_ref(), &worker);
            tracing::debug!(?program, sandboxed, "launching PDF text worker");
            let encoded = request.encode();
            let reply = match run_worker(program, args, encoded, timeout, cancel.clone()).await {
                Ok(reply) => reply,
                Err(RenderError::Unavailable(Why::StartFailed { detail })) => {
                    return Err(RenderError::Failed(format!(
                        "PDF worker could not start ({detail})"
                    )));
                }
                Err(e) => return Err(e),
            };
            let res = match reply {
                WorkerReply::Text(res) => res,
                WorkerReply::Pixels(_) => {
                    return Err(RenderError::Failed(
                        "PDF worker returned pixels for a text request".into(),
                    ))
                }
                WorkerReply::Error(msg) => return Err(RenderError::Failed(msg)),
            };
            Ok(RenderOutput::Text(text_to_view(&res, sandboxed, &cancel)))
        })
    }
}
