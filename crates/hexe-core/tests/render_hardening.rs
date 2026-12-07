//! R9 — render hardening acceptance suite (engine side; design §6).
//!
//! These tests assert the render subsystem's security guarantees hold under
//! adversarial input, using only `hexe_core`'s public API (no terminal, no
//! real browser). The real-browser and real-worker end-to-end variants live
//! next to their modules (`render::chromium::tests`, `crates/hexe-tui/tests/
//! pdf_worker.rs`); the TUI-side draw-time and config-load acceptance checks
//! live in the `hexe-tui` crate (no library target to reach from here).
//!
//! What is asserted here:
//!
//! 1. An unavailable renderer falls back **to a more isolated renderer** with
//!    a visible notice — never a less-isolated variant of the same one
//!    (item 3).
//! 2. The R6 live image client bypasses the proxy listener: a live fetch
//!    reaches the target directly, never lands in project history, and (by
//!    construction) cannot touch the intercept queue (item 6).
//! 3. `history-only` (and `none`) never touch the network even with a live
//!    client attached (item 1, engine side).
//! 4. Behind `render-pdf-hayro`: a hostile/oversized PDF corpus caps cleanly
//!    and never panics in the compiled rasteriser (item 4).
//! 5. Behind `render-chromium`: no command line hexe builds carries a
//!    sandbox-disabling flag (item 2, argv).

#![allow(clippy::expect_used, clippy::unwrap_used)] // test code: fail loudly

use std::sync::Arc;

use hexe_core::http::HttpMessage;
use hexe_core::render::{
    Availability, CancellationToken, Category, GraphicsProtocol, HistoryImageSource,
    HtmlTextRenderer, ImageOrigin, ImagePolicy, Limits, RenderEnv, RenderError, RenderFuture,
    RenderInput, RenderOutput, RenderRegistry, RenderRequest, RenderService, RenderSettings,
    Renderer, TextRenderer, Why, HTML_TEXT_ID,
};

// ---------------------------------------------------------------------------
// item 3: unavailable renderer → fallback + notice, never less isolated
// ---------------------------------------------------------------------------

/// A stand-in for Chromium whose sandbox "cannot start" here: it is compiled
/// in and claims the `html.chromium` id and category, but is always
/// unavailable with a fault. A render pipeline must skip it and never invent
/// a less-isolated way of running it.
#[derive(Debug)]
struct BrokenChromium;

impl Renderer for BrokenChromium {
    fn id(&self) -> &'static str {
        "html.chromium"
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
    fn availability(&self, _env: &RenderEnv) -> Availability {
        Availability::Unavailable(Why::SandboxUnavailable {
            detail: "no usable sandbox".into(),
        })
    }
    fn render(&self, _: RenderInput, _: &Limits, _: CancellationToken) -> RenderFuture {
        // A sandboxed renderer that cannot start never runs; if the pipeline
        // ever reached here it would be a downgrade, so make it a hard fail.
        Box::pin(async {
            Err(RenderError::Failed(
                "a broken sandbox must never actually render".into(),
            ))
        })
    }
}

fn kitty_env() -> RenderEnv {
    RenderEnv {
        graphics: GraphicsProtocol::Kitty,
        cell_px: (10, 20),
    }
}

/// A registry whose only HTML pixel renderer (the browser) is faulted, with
/// the safe text fallbacks behind it, in `auto` priority order.
fn registry_with_broken_browser() -> RenderRegistry {
    RenderRegistry::with(vec![
        Arc::new(BrokenChromium),
        Arc::new(HtmlTextRenderer),
        Arc::new(TextRenderer),
    ])
}

fn html_response() -> HttpMessage {
    let body =
        "<!doctype html><html><head><title>hi</title></head><body><h1>page</h1></body></html>";
    let raw = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    );
    HttpMessage::response(raw.into_bytes())
}

fn service_with(reg: RenderRegistry) -> RenderService {
    let svc = RenderService::new(reg);
    svc.configure(RenderSettings::default(), kitty_env());
    svc
}

fn render_blocking(svc: &RenderService, choice: Option<&str>) -> Arc<hexe_core::render::Rendered> {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("runtime");
    let req = RenderRequest {
        message: html_response(),
        choice: choice.map(str::to_owned),
        params: 0,
        url: None,
    };
    rt.block_on(svc.render(req, CancellationToken::new()))
        .expect("render ok")
}

#[test]
fn auto_falls_back_from_a_broken_browser_to_the_text_renderer_with_a_notice() {
    let svc = service_with(registry_with_broken_browser());
    let out = render_blocking(&svc, None);
    // The safe, in-process renderer ran — never the broken sandbox.
    assert_eq!(out.renderer, HTML_TEXT_ID, "fell back to HTML text");
    assert!(matches!(out.output, RenderOutput::Text(_)));
    // A fault is a visible warning, not a muted build note: the fallback is
    // never silent.
    assert!(
        out.notes.iter().any(|n| n.contains("Chromium")),
        "a visible notice names the unavailable browser: {:?} / {:?}",
        out.notes,
        out.build_notes
    );
}

#[test]
fn pinning_a_broken_browser_still_falls_back_and_never_runs_it() {
    let svc = service_with(registry_with_broken_browser());
    // Explicitly selecting the browser still resolves to the text fallback;
    // the broken sandbox is never run (its `render` would hard-fail).
    let out = render_blocking(&svc, Some("html.chromium"));
    assert_eq!(
        out.renderer, HTML_TEXT_ID,
        "pinned choice falls back safely"
    );
    assert!(
        out.notes
            .iter()
            .chain(&out.build_notes)
            .any(|n| n.contains("Chromium")),
        "the fallback is announced: {:?} / {:?}",
        out.notes,
        out.build_notes
    );
}

// ---------------------------------------------------------------------------
// item 6 / item 1: the live image client bypasses the proxy and history
// ---------------------------------------------------------------------------

use std::sync::atomic::{AtomicUsize, Ordering};

use hexe_core::history::{HistoryStore, NewEntry, StoreOptions, ToolSource};
use hexe_core::net::{Client, ClientConfig, Scheme, Target};
use hexe_core::scope::{Scope, ScopeRule, SharedScope};

/// Enough of a PNG for the magic-byte image check.
const PNG: &[u8] = b"\x89PNG\r\n\x1a\nPNGDATA";

/// A local image server on 127.0.0.1 that counts the connections it sees.
async fn image_server() -> (u16, Arc<AtomicUsize>) {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let hits = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&hits);
    tokio::spawn(async move {
        loop {
            let Ok((mut sock, _)) = listener.accept().await else {
                return;
            };
            counter.fetch_add(1, Ordering::SeqCst);
            tokio::spawn(async move {
                let mut buf = [0u8; 2048];
                let _ = sock.read(&mut buf).await;
                let mut resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: image/png\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    PNG.len()
                )
                .into_bytes();
                resp.extend_from_slice(PNG);
                let _ = sock.write_all(&resp).await;
            });
        }
    });
    (port, hits)
}

/// A history store seeded with `n` unrelated proxy rows (none the image URL),
/// so a live fetch's effect on the row count is observable.
async fn seeded_history(port: u16, n: usize) -> HistoryStore {
    let store = HistoryStore::open_in_memory(StoreOptions::default())
        .await
        .unwrap();
    let mut entries = Vec::new();
    for i in 0..n {
        let req = HttpMessage::request(
            format!("GET /seed/{i} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n\r\n").into_bytes(),
        );
        let resp = HttpMessage::response(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n".to_vec());
        entries.push(NewEntry::new(
            ToolSource::Proxy,
            Target::new(Scheme::Http, "127.0.0.1", port),
            req,
            Some(resp),
        ));
    }
    store.insert(entries).await.unwrap();
    store
}

#[test]
fn live_image_fetch_bypasses_the_proxy_and_leaves_history_unchanged() {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    rt.block_on(async {
        let (port, hits) = image_server().await;
        let store = seeded_history(port, 3).await;
        let before = store.len().await.unwrap();

        // The opt-in live source: its OWN client (never the proxy listener),
        // scope includes the loopback server.
        let scope = SharedScope::new(Scope::new().include(ScopeRule::host("127.0.0.1").unwrap()));
        let client = Client::new(ClientConfig::default()).unwrap();
        let src = HistoryImageSource::new(Some(store.clone()), scope, Some(client));

        let url = format!("http://127.0.0.1:{port}/live-only.png");
        let img = hexe_core::render::resolve_image(&src, &url, ImagePolicy::HistoryLiveInScope)
            .await
            .expect("live image served");
        assert_eq!(img.origin, ImageOrigin::Live);
        assert_eq!(&img.bytes[..], PNG);

        // The fetch hit the target server directly (bypassing the proxy).
        assert_eq!(hits.load(Ordering::SeqCst), 1, "one direct connection");
        // It never went through the proxy, so it is not logged to history and
        // cannot have reached the intercept queue (the live client holds no
        // handle to either).
        let after = store.len().await.unwrap();
        assert_eq!(after, before, "live fetch must not touch history");
    });
}

#[test]
fn history_only_never_fetches_even_with_a_client_attached() {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    rt.block_on(async {
        let (port, hits) = image_server().await;
        // In scope, with a client: only the policy stops a network fetch.
        let scope = SharedScope::new(Scope::new().include(ScopeRule::host("127.0.0.1").unwrap()));
        let client = Client::new(ClientConfig::default()).unwrap();
        let src = HistoryImageSource::new(None, scope, Some(client));

        let url = format!("http://127.0.0.1:{port}/missing.png");
        for policy in [ImagePolicy::HistoryOnly, ImagePolicy::None] {
            assert!(
                hexe_core::render::resolve_image(&src, &url, policy)
                    .await
                    .is_none(),
                "{policy:?} must not serve a network image"
            );
        }
        assert_eq!(
            hits.load(Ordering::SeqCst),
            0,
            "history-only / none never open a socket"
        );
    });
}

// ---------------------------------------------------------------------------
// item 4: hostile / oversized PDFs cap cleanly in the compiled rasteriser
// ---------------------------------------------------------------------------

#[cfg(feature = "render-pdf-hayro")]
mod pdf {
    use hexe_core::render::image::MAX_PIXELS;
    use hexe_core::render::pdf::proto::{WorkerMode, WorkerRequest};
    use hexe_core::render::pdf::render::{render_request, RenderFault};

    fn req(pdf: Vec<u8>) -> WorkerRequest {
        WorkerRequest {
            mode: WorkerMode::Render,
            max_pages: 20,
            dpi: 200,
            max_total_pixels: u32::try_from(MAX_PIXELS).unwrap_or(u32::MAX),
            max_side: 4096,
            pdf,
        }
    }

    fn stream(s: &[u8]) -> Vec<u8> {
        [
            format!("<< /Length {} >>\nstream\n", s.len()).into_bytes(),
            s.to_vec(),
            b"\nendstream".to_vec(),
        ]
        .concat()
    }

    /// A PDF whose single page declares an enormous MediaBox: the scale caps
    /// must shrink it, never allocate the declared area.
    fn huge_mediabox_pdf() -> Vec<u8> {
        assemble(&[
            b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
            b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
            b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 1000000 1000000] /Contents 4 0 R >>"
                .to_vec(),
            stream(b"BT /F1 12 Tf 10 10 Td (x) Tj ET"),
        ])
    }

    /// A valid two-page PDF (each 200×200 pt), so the page cap is observable.
    fn two_page_pdf() -> Vec<u8> {
        assemble(&[
            b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
            b"<< /Type /Pages /Kids [3 0 R 5 0 R] /Count 2 >>".to_vec(),
            b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] /Contents 4 0 R >>".to_vec(),
            stream(b"BT /F1 12 Tf 10 100 Td (page one) Tj ET"),
            b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] /Contents 6 0 R >>".to_vec(),
            stream(b"BT /F1 12 Tf 10 100 Td (page two) Tj ET"),
        ])
    }

    fn assemble(objs: &[Vec<u8>]) -> Vec<u8> {
        let mut out = b"%PDF-1.5\n".to_vec();
        let mut offs = Vec::new();
        for (i, body) in objs.iter().enumerate() {
            offs.push(out.len());
            out.extend_from_slice(format!("{} 0 obj\n", i + 1).as_bytes());
            out.extend_from_slice(body);
            out.extend_from_slice(b"\nendobj\n");
        }
        let xref = out.len();
        out.extend_from_slice(format!("xref\n0 {}\n", objs.len() + 1).as_bytes());
        out.extend_from_slice(b"0000000000 65535 f \n");
        for o in offs {
            out.extend_from_slice(format!("{o:010} 00000 n \n").as_bytes());
        }
        out.extend_from_slice(
            format!(
                "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{}\n%%EOF",
                objs.len() + 1,
                xref
            )
            .as_bytes(),
        );
        out
    }

    #[test]
    fn a_hostile_pdf_corpus_never_panics_and_caps_cleanly() {
        // Malformed, truncated and garbage inputs all fault cleanly.
        let garbage: Vec<Vec<u8>> = vec![
            Vec::new(),
            b"%PDF-".to_vec(),
            b"%PDF-1.7\n garbage and nothing else".to_vec(),
            vec![0u8; 64 * 1024],
            // A self-referential catalog (Pages points at itself).
            b"%PDF-1.4\n1 0 obj\n<< /Type /Catalog /Pages 1 0 R >>\nendobj\n".to_vec(),
            {
                // A stream header claiming a tiny length but a flate body: the
                // rasteriser must not trust the declared length.
                let mut v =
                    b"%PDF-1.5\n1 0 obj\n<< /Length 5 /Filter /FlateDecode >>\nstream\n".to_vec();
                v.extend_from_slice(&[0x78, 0x9c, 0x00, 0x00, 0x00]);
                v.extend_from_slice(b"\nendstream\nendobj\n%%EOF");
                v
            },
        ];
        for bytes in garbage {
            let n = bytes.len();
            let r = render_request(&req(bytes));
            assert!(
                matches!(r, Err(RenderFault::Parse | RenderFault::NoPages)),
                "hostile input ({n} bytes) must fault cleanly, got {:?}",
                r.map(|_| "ok")
            );
        }
    }

    #[test]
    fn an_enormous_page_box_is_clamped_to_the_pixel_budget() {
        let res = render_request(&req(huge_mediabox_pdf())).expect("renders a clamped page");
        assert!(res.width >= 1 && res.height >= 1);
        // The composite never exceeds the pixel budget (a single page is
        // clamped to fit on its own; one page has no inter-page gap padding).
        let area = u64::from(res.width) * u64::from(res.height);
        assert!(
            area <= MAX_PIXELS,
            "clamped area {area} within the {MAX_PIXELS} px budget"
        );
        // And never a runaway side length.
        assert!(res.width <= 4096, "side capped: {}", res.width);
    }

    #[test]
    fn the_page_cap_bounds_the_rendered_page_count() {
        // A two-page document with max_pages = 1: only the first page renders.
        let mut r = req(two_page_pdf());
        r.max_pages = 1;
        let res = render_request(&r).expect("render");
        assert_eq!(res.pages_total, 2, "both pages are counted");
        assert_eq!(res.pages_rendered, 1, "the page cap bounds rendering");
    }
}

// ---------------------------------------------------------------------------
// item 2 (argv): no launch command line hexe builds disables the sandbox
// ---------------------------------------------------------------------------

#[cfg(feature = "render-chromium")]
mod chromium_argv {
    use hexe_core::render::chromium::args::{check_argv, command_line, Isolation, FORBIDDEN};
    use std::path::Path;

    #[test]
    fn no_command_line_hexe_builds_carries_a_sandbox_disabling_flag() {
        for iso in [
            Isolation::Bwrap("/usr/bin/bwrap".into()),
            Isolation::Unshare {
                unshare: "/usr/bin/unshare".into(),
                setpriv: None,
            },
            Isolation::Unshare {
                unshare: "/usr/bin/unshare".into(),
                setpriv: Some("/usr/bin/setpriv".into()),
            },
        ] {
            let (program, args) = command_line(
                &iso,
                Path::new("/usr/bin/chromium"),
                Path::new("/run/hexe-chromium-profile"),
            );
            let argv: Vec<String> = std::iter::once(program.to_string_lossy().into_owned())
                .chain(args.iter().map(|a| a.to_string_lossy().into_owned()))
                .collect();
            for bad in FORBIDDEN {
                assert!(
                    !argv.iter().any(|a| a.starts_with(bad)),
                    "{bad} must never appear in {argv:?}"
                );
            }
            // The in-launcher guard agrees.
            assert_eq!(
                check_argv(&args),
                Ok(()),
                "check_argv accepts the built argv"
            );
        }
    }
}
