//! `html.chromium` against real processes. Tests that need a browser or a
//! namespace wrapper print why they skip and pass when it is missing (CI
//! builds without the feature never compile them).

use std::io::Read as _;
use std::net::TcpListener;
use std::sync::Arc;
use std::time::Duration;

use super::*;
use crate::history::{HistoryStore, NewEntry, StoreOptions, ToolSource};
use crate::http::HttpMessage;
use crate::net::{Client, ClientConfig};
use crate::net::{Scheme, Target};
use crate::render::{GraphicsProtocol, HistoryImageSource, ImagePolicy, Limits, RenderSettings};
use crate::scope::{Scope, SharedScope};

/// A local listener that must see no connection.
struct Sink(TcpListener);

impl Sink {
    fn new() -> Self {
        let l = TcpListener::bind("127.0.0.1:0").expect("bind");
        l.set_nonblocking(true).expect("nonblocking");
        Self(l)
    }

    fn addr(&self) -> String {
        self.0.local_addr().expect("addr").to_string()
    }

    /// Connections seen so far (each accepted and read briefly).
    fn connections(&self) -> Vec<String> {
        let mut out = Vec::new();
        while let Ok((mut s, peer)) = self.0.accept() {
            let _ = s.set_read_timeout(Some(Duration::from_millis(200)));
            let mut head = [0u8; 256];
            let n = s.read(&mut head).unwrap_or(0);
            out.push(format!(
                "{peer}: {}",
                String::from_utf8_lossy(&head[..n])
                    .lines()
                    .next()
                    .unwrap_or("")
            ));
        }
        out
    }
}

fn skip(why: &str) {
    eprintln!("SKIPPED (html.chromium): {why}");
}

/// The namespace wrappers really cut the network: a process inside cannot
/// reach a listener on the host's loopback, while the same process outside
/// can (so the test can see a connection when there is one).
#[test]
fn the_namespace_has_no_network() {
    let path = std::env::var_os("PATH");
    let Some(bash) = args::search_path("bash".as_ref(), path.as_deref()) else {
        return skip("no bash to probe the namespace with");
    };
    let tools = args::find_isolation(path.as_deref());
    if tools.is_empty() {
        return skip(NO_ISOLATION);
    }
    let sink = Sink::new();
    let port = sink.0.local_addr().expect("addr").port();
    let probe = format!("exec 3<>/dev/tcp/127.0.0.1/{port} && echo connected");
    // Control: outside a namespace the probe connects.
    let out = std::process::Command::new(&bash)
        .args(["-c", &probe])
        .output()
        .expect("bash");
    std::thread::sleep(Duration::from_millis(100));
    assert!(out.status.success(), "control probe failed: {out:?}");
    assert_eq!(sink.connections().len(), 1, "control connection");
    let mut ran = false;
    for iso in tools {
        let (program, mut args) = iso.prefix();
        args.extend([
            bash.clone().into_os_string(),
            "-c".into(),
            probe.clone().into(),
        ]);
        let out = std::process::Command::new(&program)
            .args(&args)
            .output()
            .expect("wrapper");
        let stderr = String::from_utf8_lossy(&out.stderr);
        if stderr.contains(&format!("{}:", iso.name())) && !stderr.contains("/dev/tcp") {
            skip(&format!(
                "{} cannot create namespaces here: {stderr}",
                iso.name()
            ));
            continue;
        }
        ran = true;
        assert!(
            !out.status.success(),
            "{}: connected from inside the namespace: {out:?}",
            iso.name()
        );
        std::thread::sleep(Duration::from_millis(100));
        assert_eq!(sink.connections(), Vec::<String>::new(), "{}", iso.name());
    }
    if !ran {
        skip("no wrapper could create a namespace");
    }
}

/// Whether some other open file description holds an exclusive `flock` on
/// `marker` (a non-blocking try-lock that would conflict): `true` while the
/// sleeper tree is alive, `false` once it is gone.
#[cfg(unix)]
fn lock_is_held(marker: &std::path::Path) -> bool {
    use std::os::fd::AsFd;
    let Ok(f) = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(marker)
    else {
        return false;
    };
    match rustix::fs::flock(
        f.as_fd(),
        rustix::fs::FlockOperation::NonBlockingLockExclusive,
    ) {
        // Acquired: nobody else holds it (dropping `f` releases ours again).
        Ok(()) => false,
        // Held by the sleeper tree.
        Err(rustix::io::Errno::WOULDBLOCK) => true,
        Err(_) => false,
    }
}

/// QA-512: a `SIGKILL` of hexe takes the whole `unshare` browser tree with
/// it (as the bwrap path already does via its pid namespace and
/// `--die-with-parent`). A stand-in parent shell runs the real wrapper
/// command around a pid-1 process that holds an `flock` for its lifetime;
/// SIGKILLing only that parent must free the lock within ~2 s. Skips when
/// `unshare`/`setpriv`/`flock` are missing or a namespace cannot be created
/// here (so it is meaningful where it can run, inert where it cannot).
#[cfg(unix)]
#[test]
fn a_sigkilled_parent_takes_the_unshared_browser_tree_with_it() {
    use std::os::unix::process::CommandExt;
    use std::time::Instant;

    let path = std::env::var_os("PATH");
    let tools = args::find_isolation(path.as_deref());
    let Some(iso) = tools
        .into_iter()
        .find(|i| matches!(i, args::Isolation::Unshare { .. }))
    else {
        return skip("no unshare wrapper for the parent-death test");
    };
    // The SIGKILL guarantee needs setpriv's --pdeathsig on unshare.
    if !matches!(
        &iso,
        args::Isolation::Unshare {
            setpriv: Some(_),
            ..
        }
    ) {
        return skip("no setpriv to set the parent-death signal");
    }
    let Some(flock_bin) = args::search_path("flock".as_ref(), path.as_deref()) else {
        return skip("no flock(1) to hold the liveness lock");
    };

    let dir = tempfile::tempdir().expect("dir");
    let marker = dir.path().join("alive.lock");
    std::fs::write(&marker, b"x").expect("marker");

    // Payload: pid-1 of the new pid namespace holds an flock on the marker
    // around a long sleep, so the tree is alive exactly while it is locked.
    let (program, mut wargs) = iso.prefix();
    wargs.push("/bin/sh".into());
    wargs.push("-c".into());
    wargs.push(
        format!(
            "exec {} -x {} sleep 300",
            flock_bin.display(),
            marker.display()
        )
        .into(),
    );

    // A killable stand-in for hexe: a shell that runs the wrapper as a
    // foreground child (so the wrapper's parent is this shell, not the test
    // process), in its own process group so any survivor can be swept.
    let mut parent = std::process::Command::new("/bin/sh");
    parent
        .arg("-c")
        .arg(r#""$@""#)
        .arg("sh")
        .arg(&program)
        .args(&wargs);
    parent.process_group(0);
    let mut child = parent.spawn().expect("spawn parent shell");
    let pid = i32::try_from(child.id()).expect("pid");

    let kill_group = || {
        if let Some(p) = rustix::process::Pid::from_raw(pid) {
            let _ = rustix::process::kill_process_group(p, rustix::process::Signal::KILL);
        }
    };

    // Wait for the tree to come up (the lock becomes held). A namespace that
    // cannot be created here makes the wrapper exit early: skip then.
    let started = Instant::now();
    let mut up = false;
    while started.elapsed() < Duration::from_secs(5) {
        if lock_is_held(&marker) {
            up = true;
            break;
        }
        if matches!(child.try_wait(), Ok(Some(_))) {
            break; // the wrapper exited before taking the lock
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    if !up {
        kill_group();
        let _ = child.wait();
        return skip("the unshare tree could not start here (namespace/flock)");
    }

    // The real test: SIGKILL only the parent (as `kill -9 hexe` would) — not
    // the group — then the whole browser tree must die with it, freeing the
    // lock within ~2 s.
    if let Some(p) = rustix::process::Pid::from_raw(pid) {
        let _ = rustix::process::kill_process(p, rustix::process::Signal::KILL);
    }
    let after = Instant::now();
    let mut freed = false;
    while after.elapsed() < Duration::from_secs(2) {
        if !lock_is_held(&marker) {
            freed = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    // Sweep any survivor before asserting, so a failure never leaks a tree.
    kill_group();
    let _ = child.wait();
    assert!(
        freed,
        "the unshared browser tree outlived a SIGKILL of its parent (QA-512)"
    );
}

/// The renderer's settings for tests: a kitty terminal, 10 × 20 px cells.
fn renderer() -> Option<ChromiumRenderer> {
    renderer_with(ImagePolicy::HistoryOnly)
}

/// A renderer configured for a specific image policy (R9 per-policy egress).
fn renderer_with(images: ImagePolicy) -> Option<ChromiumRenderer> {
    let r = ChromiumRenderer::new();
    let env = RenderEnv {
        graphics: GraphicsProtocol::Kitty,
        cell_px: (10, 20),
    };
    let settings = RenderSettings {
        chromium: crate::render::ChromiumSettings {
            images,
            ..RenderSettings::default().chromium
        },
        ..RenderSettings::default()
    };
    r.configure(&settings, &env);
    match r.availability(&env) {
        Availability::Available => Some(r),
        Availability::Unavailable(why) => {
            skip(&format!("Chromium unavailable here: {why}"));
            None
        }
    }
}

fn input(html: &str) -> RenderInput {
    RenderInput {
        body: Arc::from(html.as_bytes()),
        category: Category::Html,
        content_type: Some("text/html".into()),
        complete: true,
        charset: Some("utf-8".into()),
        width: 80,
        url: None,
    }
}

fn render(r: &ChromiumRenderer, html: &str) -> Result<RenderOutput, RenderError> {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .expect("runtime");
    let limits = Limits {
        timeout: Duration::from_secs(30),
        ..Limits::default()
    };
    // Inside the runtime: the renderer starts its host task there.
    rt.block_on(async {
        r.render(input(html), &limits, CancellationToken::new())
            .await
    })
}

/// QA-510: `render` called outside a tokio runtime fails the render
/// instead of panicking in `tokio::spawn`.
#[test]
fn render_outside_a_runtime_does_not_panic() {
    let r = ChromiumRenderer::new();
    let env = RenderEnv {
        graphics: GraphicsProtocol::Kitty,
        cell_px: (10, 20),
    };
    r.configure(&RenderSettings::default(), &env);
    let fut = r.render(
        input("<p>x</p>"),
        &Limits::default(),
        CancellationToken::new(),
    );
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("runtime");
    // Unavailable (no browser here) or Failed (no runtime): never a panic.
    match rt.block_on(fut) {
        Err(RenderError::Unavailable(_)) => {}
        Err(RenderError::Failed(m)) => assert!(m.contains("runtime"), "{m}"),
        other => panic!("unexpected: {other:?}"),
    }
}

/// The R4 hostile fixture: every way a page can reach the network, aimed
/// at a local listener. Whatever the render does (it may be abandoned for
/// the meta refresh), the listener sees nothing.
#[test]
fn hostile_page_makes_no_connection() {
    let Some(r) = renderer() else { return };
    let sink = Sink::new();
    let page = include_str!("../html/hostile.html").replace("SINK", &sink.addr());
    let out = render(&r, &page);
    match &out {
        Ok(RenderOutput::Pixels(p)) => {
            let info = p.page.expect("a page");
            assert!(info.blocked > 0, "{info:?}");
        }
        Err(RenderError::Failed(m)) => assert!(m.contains("navigate"), "{m}"),
        other => panic!("unexpected: {other:?}"),
    }
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(sink.connections(), Vec::<String>::new());
}

/// R9: the hostile fixture makes ZERO outbound connections under EVERY image
/// policy value (`none`, `history-only`, `history+live-in-scope`). The page's
/// image URLs are neither in history nor in scope, so even the live opt-in
/// fails every one; all other vectors are blocked outright. The namespace
/// (no interface up) is the DNS stub: nothing the page does can resolve or
/// reach the sink.
#[test]
fn hostile_page_is_egress_free_under_every_image_policy() {
    for policy in [
        ImagePolicy::None,
        ImagePolicy::HistoryOnly,
        ImagePolicy::HistoryLiveInScope,
    ] {
        let Some(r) = renderer_with(policy) else {
            return;
        };
        // An empty-scope source with a live client: live fetching is
        // configured but nothing the hostile page asks for is in scope, so
        // every image still fails. (No history at all either.)
        let client = Client::new(ClientConfig::default()).expect("client");
        let source = HistoryImageSource::new(None, SharedScope::new(Scope::new()), Some(client));
        r.set_image_source(Arc::new(source));

        let sink = Sink::new();
        let page = include_str!("../html/hostile.html").replace("SINK", &sink.addr());
        match render(&r, &page) {
            Ok(RenderOutput::Pixels(p)) => {
                let info = p.page.expect("a page");
                assert!(info.blocked > 0, "{policy:?}: {info:?}");
                assert_eq!(info.images_history, 0, "{policy:?}: {info:?}");
                assert_eq!(info.images_live, 0, "{policy:?}: {info:?}");
            }
            Err(RenderError::Failed(m)) => assert!(m.contains("navigate"), "{policy:?}: {m}"),
            other => panic!("{policy:?}: unexpected {other:?}"),
        }
        std::thread::sleep(Duration::from_millis(500));
        assert_eq!(
            sink.connections(),
            Vec::<String>::new(),
            "{policy:?}: zero egress"
        );
    }
}

/// A quiet page renders: pixels at the viewport's width, scripts off,
/// its image request blocked, nothing reaching the listener.
#[test]
fn a_page_renders_without_scripts_or_network() {
    let Some(r) = renderer() else { return };
    let sink = Sink::new();
    let page = format!(
        "<!doctype html><body style='background:#00ff00;margin:0'>\
         <div style='height:3000px'>tall</div>\
         <img src='http://{}/pixel.png'>\
         <script>document.body.style.background='#ff0000'</script>",
        sink.addr()
    );
    let out = render(&r, &page).expect("rendered");
    let RenderOutput::Pixels(p) = out else {
        panic!("pixels");
    };
    // 80 cells × 10 px.
    assert_eq!(p.width, 800);
    assert!(p.height >= 3000, "{}", p.height);
    let info = p.page.expect("a page");
    assert!(info.blocked >= 1, "{info:?}");
    // The script did not run: the first pixel is green, not red.
    assert_eq!(&p.rgba[..3], &[0, 255, 0]);
    assert_eq!(sink.connections(), Vec::<String>::new());
}

/// A hostile-sized page (50 000 nested elements, ~8 MiB, 10^6 px tall):
/// the render ends within its timeout (picture capped at 16 000 px and
/// the pixel cap) or fails cleanly; it never panics or hangs.
#[test]
fn a_huge_deep_tall_page_stays_bounded() {
    let Some(r) = renderer() else { return };
    let depth = 50_000;
    let mut page = String::from("<!doctype html><body style='margin:0'>");
    page.push_str(&"<div>".repeat(depth));
    page.push_str(&"x".repeat(8 << 20));
    page.push_str(&"</div>".repeat(depth));
    page.push_str("<div style='height:1000000px;background:#00f'></div>");
    let started = std::time::Instant::now();
    match render(&r, &page) {
        Ok(RenderOutput::Pixels(p)) => {
            assert!(p.height <= lockdown::MAX_PAGE_HEIGHT, "{}", p.height);
            assert!(
                u64::from(p.width) * u64::from(p.height) <= lockdown::MAX_SHOT_PIXELS,
                "{} × {}",
                p.width,
                p.height
            );
        }
        Err(RenderError::TimedOut(_) | RenderError::Failed(_)) => {}
        other => panic!("unexpected: {other:?}"),
    }
    // The 30 s render timeout plus page recycle and decode.
    assert!(started.elapsed() < Duration::from_secs(45));
}

/// A 2×2 PNG, so a fulfilled image really decodes in the browser.
fn png_bytes() -> Vec<u8> {
    let img = image::DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(
        2,
        2,
        image::Rgba([0, 128, 255, 255]),
    ));
    let mut buf = std::io::Cursor::new(Vec::new());
    img.write_to(&mut buf, image::ImageFormat::Png)
        .expect("encode png");
    buf.into_inner()
}

/// A 1×1 GIF, for the no-namespace egress test's tracking pixel.
fn gif_bytes() -> Vec<u8> {
    let img = image::DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(
        1,
        1,
        image::Rgba([255, 0, 0, 255]),
    ));
    let mut buf = std::io::Cursor::new(Vec::new());
    img.write_to(&mut buf, image::ImageFormat::Gif)
        .expect("encode gif");
    buf.into_inner()
}

/// A history store holding one 2xx response (`content_type` / `body`) for
/// `http://127.0.0.1:{port}{path}`.
fn seed_history_body(
    rt: &tokio::runtime::Runtime,
    port: u16,
    path: &str,
    content_type: &str,
    body: &[u8],
) -> HistoryStore {
    rt.block_on(async {
        let store = HistoryStore::open_in_memory(StoreOptions::default())
            .await
            .expect("store");
        let req = HttpMessage::request(
            format!("GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n\r\n").into_bytes(),
        );
        let mut resp = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\n\r\n",
            body.len()
        )
        .into_bytes();
        resp.extend_from_slice(body);
        let entry = NewEntry::new(
            ToolSource::Proxy,
            Target::new(Scheme::Http, "127.0.0.1", port),
            req,
            Some(HttpMessage::response(resp)),
        );
        store.insert(vec![entry]).await.expect("insert");
        store
    })
}

/// A history store holding one 2xx PNG for `http://127.0.0.1:{port}{path}`.
fn seed_history(rt: &tokio::runtime::Runtime, port: u16, path: &str) -> HistoryStore {
    seed_history_body(rt, port, path, "image/png", &png_bytes())
}

fn attach(r: &ChromiumRenderer, store: Option<HistoryStore>) {
    let source = HistoryImageSource::new(store, SharedScope::new(Scope::new()), None);
    r.set_image_source(Arc::new(source));
}

/// Points `r` at a fake `unshare` wrapper that creates no namespace and
/// drops the black-hole proxy flags, so only the in-process layers (Fetch,
/// scripts off, blocked URLs) stand between a page and the listener. Keeps
/// the temp dir alive via the returned handle. `None` skips (no browser).
#[cfg(unix)]
fn install_fake_unshare(r: &ChromiumRenderer) -> Option<tempfile::TempDir> {
    use std::os::unix::fs::PermissionsExt;
    let browser = match r.spec() {
        Ok(s) => s.browser,
        Err(why) => {
            skip(&why.to_string());
            return None;
        }
    };
    let dir = tempfile::tempdir().expect("dir");
    let fake = dir.path().join("unshare");
    std::fs::write(
        &fake,
        "#!/bin/bash\n\
         while [ \"$1\" != -- ]; do shift; done; shift\n\
         args=()\n\
         for a in \"$@\"; do case \"$a\" in --proxy-server=*|--proxy-bypass-list=*) ;; \
         *) args+=(\"$a\");; esac; done\n\
         exec \"${args[@]}\"\n",
    )
    .expect("write");
    std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).expect("chmod");
    r.config().spec = Some(Ok(LaunchSpec {
        browser,
        isolation: vec![args::Isolation::Unshare {
            unshare: fake,
            setpriv: None,
        }],
    }));
    Some(dir)
}

/// R6: under `history-only` (the default) an image whose exact URL is in
/// the project history is served to the browser from history — magic
/// checked, never continued to the network — and the sink sees nothing.
#[test]
fn history_only_serves_an_in_history_image() {
    let Some(r) = renderer() else { return };
    let sink = Sink::new();
    let port = sink.0.local_addr().expect("addr").port();
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .expect("runtime");
    let store = seed_history(&rt, port, "/logo.png");
    attach(&r, Some(store));
    let page = format!(
        "<!doctype html><body style='margin:0'>\
         <img src='http://127.0.0.1:{port}/logo.png'></body>"
    );
    let limits = Limits {
        timeout: Duration::from_secs(30),
        ..Limits::default()
    };
    let ri = input(&page);
    let out = rt.block_on(async { r.render(ri, &limits, CancellationToken::new()).await });
    let RenderOutput::Pixels(p) = out.expect("rendered") else {
        panic!("pixels");
    };
    let info = p.page.expect("a page");
    // The one in-history image is served (a stray favicon, if any, is not
    // in history and would only add to `blocked`, never here).
    assert_eq!(
        info.images_history, 1,
        "image served from history: {info:?}"
    );
    assert_eq!(info.images_live, 0, "no live fetch: {info:?}");
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(sink.connections(), Vec::<String>::new(), "zero egress");
}

/// R6: under `history-only` an image that is NOT in history is failed, not
/// fetched; the browser shows no image and the sink sees nothing.
#[test]
fn history_only_blocks_an_image_not_in_history() {
    let Some(r) = renderer() else { return };
    let sink = Sink::new();
    let port = sink.0.local_addr().expect("addr").port();
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .expect("runtime");
    // History has a different path, so this image URL misses.
    let store = seed_history(&rt, port, "/other.png");
    attach(&r, Some(store));
    let page = format!(
        "<!doctype html><body style='margin:0'>\
         <img src='http://127.0.0.1:{port}/missing.png'></body>"
    );
    let limits = Limits {
        timeout: Duration::from_secs(30),
        ..Limits::default()
    };
    let ri = input(&page);
    let out = rt.block_on(async { r.render(ri, &limits, CancellationToken::new()).await });
    let RenderOutput::Pixels(p) = out.expect("rendered") else {
        panic!("pixels");
    };
    let info = p.page.expect("a page");
    assert_eq!(info.images_history, 0, "nothing served: {info:?}");
    assert!(info.blocked >= 1, "the miss was blocked: {info:?}");
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(sink.connections(), Vec::<String>::new(), "zero egress");
}

/// QA-511: `Fetch` interception holds on its own. A fake wrapper runs the
/// browser with no namespace and drops the black-hole proxy flags, so only
/// interception (and scripts off) stand between the hostile page and a
/// local listener, which must still see no connection (unprotected, the
/// same page makes ~24 connections: R5 review per-layer probe).
#[cfg(unix)]
#[test]
fn interception_alone_blocks_every_request() {
    let Some(r) = renderer() else { return };
    let Some(_dir) = install_fake_unshare(&r) else {
        return;
    };
    let sink = Sink::new();
    let page = include_str!("../html/hostile.html").replace("SINK", &sink.addr());
    match render(&r, &page) {
        Ok(RenderOutput::Pixels(p)) => {
            let info = p.page.expect("a page");
            assert!(info.blocked > 0, "{info:?}");
        }
        Err(RenderError::Failed(m)) => assert!(m.contains("navigate"), "{m}"),
        other => panic!("unexpected: {other:?}"),
    }
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(sink.connections(), Vec::<String>::new());
}

/// R6: serving images from history leaves `http`/`https` for the `Fetch`
/// layer (the hard URL block would pre-empt it). This test proves that
/// does not open egress even without a namespace: with a fake wrapper (no
/// namespace, no proxy flags) a page whose one in-history image is served
/// from history makes **zero** connections — every other `http` request
/// (a miss image, a stylesheet, a background image) is failed by `Fetch`
/// alone.
#[cfg(unix)]
#[test]
fn history_serving_stays_egress_free_without_a_namespace() {
    let Some(r) = renderer() else { return };
    let Some(_dir) = install_fake_unshare(&r) else {
        return;
    };
    let sink = Sink::new();
    let port = sink.0.local_addr().expect("addr").port();
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .expect("runtime");
    // Only `/pixel.gif` is in history; the other requests must be failed.
    let store = seed_history_body(&rt, port, "/pixel.gif", "image/gif", &gif_bytes());
    attach(&r, Some(store));
    let page = format!(
        "<!doctype html><body style='margin:0'>\
         <img src='http://127.0.0.1:{port}/pixel.gif'>\
         <img src='http://127.0.0.1:{port}/track.gif'>\
         <link rel='stylesheet' href='http://127.0.0.1:{port}/style.css'>\
         <div style='background:url(http://127.0.0.1:{port}/bg.png)'>x</div></body>"
    );
    let ri = input(&page);
    let limits = Limits {
        timeout: Duration::from_secs(30),
        ..Limits::default()
    };
    let out = rt.block_on(async { r.render(ri, &limits, CancellationToken::new()).await });
    let RenderOutput::Pixels(p) = out.expect("rendered") else {
        panic!("pixels");
    };
    let info = p.page.expect("a page");
    assert_eq!(info.images_history, 1, "only the pixel is served: {info:?}");
    assert!(info.blocked >= 1, "the other requests are failed: {info:?}");
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(sink.connections(), Vec::<String>::new(), "zero egress");
}

/// [`input`] for a page that answered `url`.
fn input_at(html: &str, url: &str) -> RenderInput {
    RenderInput {
        url: Some(url.to_owned()),
        ..input(html)
    }
}

/// A history store holding a 2xx PNG for each of `paths` on
/// `http://{host}:{port}`.
fn seed_history_paths(
    rt: &tokio::runtime::Runtime,
    host: &str,
    port: u16,
    paths: &[&str],
) -> HistoryStore {
    rt.block_on(async {
        let store = HistoryStore::open_in_memory(StoreOptions::default())
            .await
            .expect("store");
        let png = png_bytes();
        let entries = paths
            .iter()
            .map(|path| {
                let req = HttpMessage::request(
                    format!("GET {path} HTTP/1.1\r\nHost: {host}:{port}\r\n\r\n").into_bytes(),
                );
                let mut resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: image/png\r\nContent-Length: {}\r\n\r\n",
                    png.len()
                )
                .into_bytes();
                resp.extend_from_slice(&png);
                NewEntry::new(
                    ToolSource::Proxy,
                    Target::new(Scheme::Http, host, port),
                    req,
                    Some(HttpMessage::response(resp)),
                )
            })
            .collect();
        store.insert(entries).await.expect("insert");
        store
    })
}

fn runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .expect("runtime")
}

fn render_at(
    rt: &tokio::runtime::Runtime,
    r: &ChromiumRenderer,
    html: &str,
    url: &str,
) -> Result<RenderOutput, RenderError> {
    let limits = Limits {
        timeout: Duration::from_secs(30),
        ..Limits::default()
    };
    let ri = input_at(html, url);
    rt.block_on(async { r.render(ri, &limits, CancellationToken::new()).await })
}

/// A page with a root-relative and a relative image, a script and a green
/// background.
const RELATIVE_PAGE: &str = "<!doctype html><body style='background:#00ff00;margin:0'>\
     <div style='height:40px'>x</div><img src='/a.png'><img src='b.png'>\
     <script>document.body.style.background='#ff0000'</script></body>";

/// Renderer audit D1: `src="/a.png"` and `src="b.png"` resolve against the
/// response's URL, so both are found in history (R6 `history-only`), and
/// the page still makes no connection (its URL is never fetched: the one
/// document request is answered by hexe). Scripts stay off at that URL.
#[test]
fn relative_image_urls_load_from_history() {
    let Some(r) = renderer() else { return };
    let sink = Sink::new();
    let port = sink.0.local_addr().expect("addr").port();
    let rt = runtime();
    let store = seed_history_paths(&rt, "127.0.0.1", port, &["/a.png", "/shop/b.png"]);
    attach(&r, Some(store));
    let url = format!("http://127.0.0.1:{port}/shop/page.html?id=1");
    let out = render_at(&rt, &r, RELATIVE_PAGE, &url);
    let RenderOutput::Pixels(p) = out.expect("rendered") else {
        panic!("pixels");
    };
    let info = p.page.expect("a page");
    assert_eq!(info.images_history, 2, "both images served: {info:?}");
    assert_eq!(info.images_live, 0, "{info:?}");
    assert_eq!(&p.rgba[..3], &[0, 255, 0], "the script did not run");
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(sink.connections(), Vec::<String>::new(), "zero egress");

    // Without the URL (a response whose request is not known) the same
    // page loads neither: the behaviour the audit found.
    let ri = input(RELATIVE_PAGE);
    let limits = Limits {
        timeout: Duration::from_secs(30),
        ..Limits::default()
    };
    let out = rt.block_on(async { r.render(ri, &limits, CancellationToken::new()).await });
    let RenderOutput::Pixels(p) = out.expect("rendered") else {
        panic!("pixels");
    };
    assert_eq!(p.page.expect("a page").images_history, 0);
}

/// D1 with a host name (not loopback): the page keeps the `http` scheme it
/// was received under, so its relative images match the `http` rows in
/// history (no HTTPS upgrade of the document).
#[test]
fn relative_image_urls_keep_the_scheme_of_a_named_host() {
    let Some(r) = renderer() else { return };
    let rt = runtime();
    let store = seed_history_paths(&rt, "shop.example", 80, &["/a.png", "/shop/b.png"]);
    attach(&r, Some(store));
    let out = render_at(&rt, &r, RELATIVE_PAGE, "http://shop.example/shop/");
    let RenderOutput::Pixels(p) = out.expect("rendered") else {
        panic!("pixels");
    };
    let info = p.page.expect("a page");
    assert_eq!(info.images_history, 2, "both images served: {info:?}");
}

/// D1: loading the page as its URL's document opens no egress even with no
/// namespace and no black-hole proxy (the fake wrapper): the document
/// request is fulfilled by `Fetch`, the in-history image is served, every
/// other request is failed, and the listener at the page's own origin sees
/// nothing.
#[cfg(unix)]
#[test]
fn a_page_at_its_url_stays_egress_free_without_a_namespace() {
    let Some(r) = renderer() else { return };
    let Some(_dir) = install_fake_unshare(&r) else {
        return;
    };
    let sink = Sink::new();
    let port = sink.0.local_addr().expect("addr").port();
    let rt = runtime();
    let store = seed_history_paths(&rt, "127.0.0.1", port, &["/a.png"]);
    attach(&r, Some(store));
    let page = "<!doctype html><link rel='stylesheet' href='style.css'>\
         <link rel='prefetch' href='/next.html'><body style='margin:0'>\
         <img src='/a.png'><img src='track.gif'><iframe src='/frame.html'></iframe>\
         <div style='background:url(bg.png)'>x</div></body>";
    let url = format!("http://127.0.0.1:{port}/shop/page.html");
    let out = render_at(&rt, &r, page, &url);
    let RenderOutput::Pixels(p) = out.expect("rendered") else {
        panic!("pixels");
    };
    let info = p.page.expect("a page");
    assert_eq!(info.images_history, 1, "only /a.png is served: {info:?}");
    assert!(info.blocked >= 3, "the rest is failed: {info:?}");
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(sink.connections(), Vec::<String>::new(), "zero egress");
}

/// D1: a page loaded as its URL's document that then tries to go somewhere
/// else (meta refresh) is abandoned as before; only our own navigation is
/// let through, once.
#[test]
fn a_page_at_its_url_that_navigates_away_is_abandoned() {
    let Some(r) = renderer() else { return };
    let sink = Sink::new();
    let port = sink.0.local_addr().expect("addr").port();
    let rt = runtime();
    attach(&r, None);
    let page = "<!doctype html><meta http-equiv='refresh' content='0;url=/next'><p>x</p>";
    let url = format!("http://127.0.0.1:{port}/page.html");
    match render_at(&rt, &r, page, &url) {
        Err(RenderError::Failed(m)) => assert!(m.contains("navigate"), "{m}"),
        other => panic!("unexpected: {other:?}"),
    }
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(sink.connections(), Vec::<String>::new(), "zero egress");
}

/// Renderer audit D8: `scale = "auto"` follows the cell height, so page
/// text is about as tall as the terminal's own.
#[test]
fn auto_scale_follows_the_cell_height() {
    use crate::render::Scale;
    for (cell, want) in [
        ((10, 20), 1),
        ((20, 40), 2),
        ((8, 16), 1),
        ((12, 25), 1),
        // Halves round up: 1.5 → 2, 2.5 → 3.
        ((15, 30), 2),
        ((25, 50), 3),
        ((30, 60), 3),
        ((64, 128), 3),
        ((5, 9), 1),
        // Not known.
        ((0, 0), 1),
        ((10, 0), 1),
    ] {
        assert_eq!(device_scale(Scale::Auto, cell), want, "{cell:?}");
    }
    // A fixed scale is taken as it is, within 1..=3.
    for (n, want) in [(0, 1), (1, 1), (2, 2), (3, 3), (9, 3)] {
        assert_eq!(device_scale(Scale::Fixed(n), (20, 40)), want);
        assert_eq!(device_scale(Scale::Fixed(n), (0, 0)), want);
    }
}

/// D8: under `viewport = "auto"` the screenshot is exactly the pane's
/// pixels wide (cells × cell width), whatever the scale; the layout
/// viewport is that divided by the scale and stays within 320..=2560.
#[test]
fn the_capture_is_the_pane_in_device_pixels() {
    use crate::render::Scale;
    let c = |css_width, device_width, scale| Capture {
        css_width,
        device_width,
        scale,
    };
    let auto = |cells, cell| capture(Viewport::Auto, Scale::Auto, cells, cell);
    assert_eq!(auto(80, (10, 20)), c(800, 800, 1));
    assert_eq!(auto(80, (20, 40)), c(800, 1600, 2));
    assert_eq!(auto(100, (27, 54)), c(900, 2700, 3));
    // Not a multiple of the scale: the viewport rounds up, the picture is
    // still the pane's pixels.
    assert_eq!(auto(89, (19, 38)), c(846, 1691, 2));
    assert_eq!(
        capture(Viewport::Auto, Scale::Fixed(3), 100, (10, 20)),
        c(334, 1000, 3)
    );
    // The layout viewport is clamped; the picture is then viewport × scale.
    assert_eq!(auto(20, (10, 20)), c(320, 320, 1));
    assert_eq!(
        capture(Viewport::Auto, Scale::Fixed(2), 30, (20, 40)),
        c(320, 640, 2)
    );
    assert_eq!(auto(400, (20, 40)), c(2560, 5120, 2));
    // The pane is not known yet.
    assert_eq!(
        capture(Viewport::Auto, Scale::Fixed(2), 0, (20, 40)),
        c(DEFAULT_VIEWPORT, 2048, 2)
    );
    assert_eq!(auto(80, (0, 0)), c(DEFAULT_VIEWPORT, 1024, 1));
    // A fixed viewport is CSS pixels.
    assert_eq!(
        capture(Viewport::Px(1000), Scale::Fixed(2), 80, (20, 40)),
        c(1000, 2000, 2)
    );
    assert_eq!(
        capture(Viewport::Px(9), Scale::Fixed(1), 80, (20, 40)),
        c(320, 320, 1)
    );
    for cells in [0u16, 1, 20, 79, 80, 213, 400, u16::MAX] {
        for cell in [
            (0, 0),
            (1, 2),
            (7, 15),
            (10, 20),
            (19, 38),
            (33, 66),
            (64, 128),
        ] {
            for scale in [
                Scale::Auto,
                Scale::Fixed(1),
                Scale::Fixed(2),
                Scale::Fixed(3),
            ] {
                let got = capture(Viewport::Auto, scale, cells, cell);
                let pane = u32::from(cells) * u32::from(cell.0);
                assert!((320..=2560).contains(&got.css_width), "{got:?}");
                assert!((1..=3).contains(&got.scale), "{got:?}");
                assert!(got.device_width <= lockdown::MAX_SHOT_SIDE, "{got:?}");
                assert!(got.device_width <= got.css_width * got.scale, "{got:?}");
                assert!(
                    got.device_width > (got.css_width - 1) * got.scale,
                    "{got:?}"
                );
                let fits = (320 * got.scale..=2560 * got.scale).contains(&pane);
                if pane > 0 && fits {
                    assert_eq!(got.device_width, pane, "{cells} × {cell:?} {scale:?}");
                }
                // R2: `auto` never draws more device pixels than the pane
                // shows, unless the viewport's 320 px floor forces it.
                if scale == Scale::Auto && pane > 0 {
                    assert!(
                        got.device_width <= pane.max(320),
                        "{cells} × {cell:?}: {got:?}"
                    );
                }
            }
        }
    }
}

/// Renderer audit run 2, R2: `scale = "auto"` is above 1 only where the
/// picture is shown pixel for pixel. Under a fixed viewport it is 1, so
/// the picture caps (device pixels) cut a long page where they did before
/// D8; a fixed scale stays as the user set it.
#[test]
fn auto_scale_is_one_when_the_picture_is_not_the_panes_pixels() {
    use crate::render::Scale;
    let c = |css_width, device_width, scale| Capture {
        css_width,
        device_width,
        scale,
    };
    let cell = (20, 40);
    let auto = |viewport, cells, cell| capture(viewport, Scale::Auto, cells, cell);
    // The audit's case: `viewport = 2560` on 20×40 px cells.
    let wide = auto(Viewport::Px(2560), 80, cell);
    assert_eq!(wide, c(2560, 2560, 1));
    assert_eq!(lockdown::shot_height(wide, 22_051.0), 6553, "run 1's reach");
    // `viewport = 320`: the whole 16 000 CSS px again, not 8192.
    let narrow = auto(Viewport::Px(320), 80, cell);
    assert_eq!(narrow, c(320, 320, 1));
    assert_eq!(
        lockdown::shot_height(narrow, 22_051.0),
        lockdown::MAX_PAGE_HEIGHT
    );
    // An automatic viewport is shown 1:1: the cell's scale.
    assert_eq!(auto(Viewport::Auto, 80, cell), c(800, 1600, 2));
    // The pane is not known yet: 1024 px would be shrunk or shown as is.
    assert_eq!(
        auto(Viewport::Auto, 0, cell),
        c(DEFAULT_VIEWPORT, DEFAULT_VIEWPORT, 1)
    );
    // A pane too narrow for its scale (the viewport would be clamped up
    // to 320 and the picture shrunk): the highest scale that still fits.
    assert_eq!(auto(Viewport::Auto, 30, cell), c(600, 600, 1));
    assert_eq!(auto(Viewport::Auto, 32, cell), c(320, 640, 2));
    assert_eq!(auto(Viewport::Auto, 30, (30, 60)), c(450, 900, 2));
    assert_eq!(auto(Viewport::Auto, 10, cell), c(320, 320, 1));
    // An explicit scale is the user's, under either viewport.
    for n in 1..=3u8 {
        let s = u32::from(n);
        assert_eq!(
            capture(Viewport::Px(2560), Scale::Fixed(n), 80, cell),
            c(2560, 2560 * s, s)
        );
        assert_eq!(capture(Viewport::Auto, Scale::Fixed(n), 0, cell).scale, s);
    }
}

/// A renderer for a kitty terminal with `cell` pixel cells and `scale`.
fn renderer_sized(cell: (u16, u16), scale: crate::render::Scale) -> Option<ChromiumRenderer> {
    let r = ChromiumRenderer::new();
    let env = RenderEnv {
        graphics: GraphicsProtocol::Kitty,
        cell_px: cell,
    };
    let settings = RenderSettings {
        chromium: crate::render::ChromiumSettings {
            scale,
            ..RenderSettings::default().chromium
        },
        ..RenderSettings::default()
    };
    r.configure(&settings, &env);
    match r.availability(&env) {
        Availability::Available => Some(r),
        Availability::Unavailable(why) => {
            skip(&format!("Chromium unavailable here: {why}"));
            None
        }
    }
}

/// The RGB of the picture's pixel at `x`, `y`.
fn pixel(p: &PixelPage, x: u32, y: u32) -> [u8; 3] {
    let i = (y as usize * p.width as usize + x as usize) * 4;
    [p.rgba[i], p.rgba[i + 1], p.rgba[i + 2]]
}

/// A green 800 × 100 CSS px block over a blue one.
const BLOCKS: &str = "<!doctype html><body style='margin:0;background:#fff'>\
     <div style='width:800px;height:100px;background:#00ff00'></div>\
     <div style='width:800px;height:100px;background:#0000ff'></div></body>";

/// D8: on 20 × 40 px cells `auto` captures at scale 2. The picture is the
/// pane's 80 × 20 = 1600 device pixels wide (no resize afterwards), the
/// page is laid out 800 CSS px wide and every CSS pixel is 2 × 2 device
/// pixels; with the page loaded as its URL's document (D1) just the same.
#[test]
fn hidpi_cells_are_captured_at_device_resolution() {
    let Some(r) = renderer_sized((20, 40), crate::render::Scale::Auto) else {
        return;
    };
    let rt = runtime();
    attach(&r, None);
    let limits = Limits {
        timeout: Duration::from_secs(30),
        ..Limits::default()
    };
    for url in [None, Some("http://shop.example/page.html")] {
        let ri = RenderInput {
            url: url.map(str::to_owned),
            ..input(BLOCKS)
        };
        let out = rt.block_on(async { r.render(ri, &limits, CancellationToken::new()).await });
        let RenderOutput::Pixels(p) = out.expect("rendered") else {
            panic!("pixels");
        };
        assert_eq!(p.width, 1600, "{url:?}: cells × cell width");
        // The 800 px layout viewport, twice.
        assert_eq!(p.height, 2 * lockdown::VIEWPORT_HEIGHT, "{url:?}");
        assert_eq!(p.page.expect("a page").full_height, p.height, "not cut");
        // CSS (799, 99) is green and (799, 100) blue: device rows 199/200.
        assert_eq!(pixel(&p, 1599, 199), [0, 255, 0], "{url:?}");
        assert_eq!(pixel(&p, 1599, 200), [0, 0, 255], "{url:?}");
        assert_eq!(pixel(&p, 0, 399), [0, 0, 255], "{url:?}");
        assert_eq!(pixel(&p, 0, 400), [255, 255, 255], "{url:?}");
    }
}

/// D8: 10 × 20 px cells stay at scale 1 (one device pixel per CSS pixel).
#[test]
fn plain_cells_are_captured_at_scale_1() {
    let Some(r) = renderer_sized((10, 20), crate::render::Scale::Auto) else {
        return;
    };
    let RenderOutput::Pixels(p) = render(&r, BLOCKS).expect("rendered") else {
        panic!("pixels");
    };
    assert_eq!((p.width, p.height), (800, lockdown::VIEWPORT_HEIGHT));
    assert_eq!(pixel(&p, 799, 99), [0, 255, 0]);
    assert_eq!(pixel(&p, 799, 100), [0, 0, 255]);
}

/// D8: the picture is the pane's pixels wide even when that is not a
/// multiple of the scale (a fractional clip), at a fixed scale too. The
/// page fits every viewport here (R5-1: [`BLOCKS`] is 800 CSS px, wider
/// than a 347 px viewport, and would be captured to its own width).
#[test]
fn the_picture_width_is_exact_at_odd_widths() {
    use crate::render::Scale;
    const BLOCKS: &str = "<!doctype html><body style='margin:0;background:#fff'>\
         <div style='height:100px;background:#00ff00'></div></body>";
    for (cell, scale, want) in [
        ((13, 26), Scale::Fixed(3), 1040),
        ((10, 20), Scale::Fixed(2), 800),
        ((19, 38), Scale::Auto, 1520),
        ((14, 28), Scale::Fixed(3), 1120),
        ((13, 26), Scale::Fixed(2), 1040),
        ((17, 51), Scale::Auto, 1360),
    ] {
        let Some(r) = renderer_sized(cell, scale) else {
            return;
        };
        let RenderOutput::Pixels(p) = render(&r, BLOCKS).expect("rendered") else {
            panic!("pixels");
        };
        assert_eq!(p.width, want, "{cell:?} {scale:?}");
        assert_eq!(pixel(&p, 0, 0), [0, 255, 0], "{cell:?} {scale:?}");
    }
}

/// D8: the caps hold in device pixels at scale 3. A page far taller than
/// they allow is cut (and says so through `full_height`), never over the
/// decoder's longest side or the 16 Mpx budget.
#[test]
fn a_tall_page_at_scale_3_stays_within_the_caps() {
    let Some(r) = renderer_sized((30, 60), crate::render::Scale::Auto) else {
        return;
    };
    let page = "<!doctype html><body style='margin:0'>\
         <div style='height:100000px;background:#00ff00'></div></body>";
    let RenderOutput::Pixels(p) = render(&r, page).expect("rendered") else {
        panic!("pixels");
    };
    // 80 cells × 30 px, scale 3: 16 Mpx / 2400 = 6990 device rows.
    assert_eq!(p.width, 2400);
    assert_eq!(
        u64::from(p.height),
        lockdown::MAX_SHOT_PIXELS / 2400 / 3 * 3
    );
    assert!(p.height <= lockdown::MAX_SHOT_SIDE);
    assert!(u64::from(p.width) * u64::from(p.height) <= lockdown::MAX_SHOT_PIXELS);
    assert_eq!(p.page.expect("a page").full_height, 300_000, "cut is shown");
    assert_eq!(pixel(&p, 2399, p.height - 1), [0, 255, 0]);
}

/// Renders `html` laid out `cols` cells (10 px each) wide at scale 1.
fn render_cols(r: &ChromiumRenderer, html: &str, cols: u16) -> PixelPage {
    let rt = runtime();
    let limits = Limits {
        timeout: Duration::from_secs(30),
        ..Limits::default()
    };
    let ri = RenderInput {
        width: cols,
        ..input(html)
    };
    let out = rt.block_on(async { r.render(ri, &limits, CancellationToken::new()).await });
    match out.expect("rendered") {
        RenderOutput::Pixels(p) => p,
        RenderOutput::Text(_) => panic!("pixels"),
    }
}

/// Run 5, R5-1: a page 3000 px wide in a 1000 px viewport is captured to
/// its full width (it was cut silently at the viewport's), laid out for
/// the viewport all the same (a 100 % wide banner stays 1000 px), and
/// reports the viewport's and the page's widths. A page wider than the
/// cap is cut at the cap and reports its full width.
#[test]
fn a_page_wider_than_the_viewport_is_captured_to_its_width() {
    let Some(r) = renderer_sized((10, 20), crate::render::Scale::Fixed(1)) else {
        return;
    };
    let page = "<!doctype html><body style='margin:0;background:#fff'>\
         <div style='display:flex'>\
         <div style='flex:none;width:1000px;height:100px;background:#00ff00'></div>\
         <div style='flex:none;width:2000px;height:100px;background:#0000ff'></div></div>\
         <div style='height:50px;background:#ff0000'></div></body>";
    let p = render_cols(&r, page, 100);
    let info = p.page.expect("a page");
    assert_eq!(p.width, 3000, "the whole width");
    assert_eq!((info.view_width, info.full_width), (1000, 3000));
    assert_eq!(info.width_cut(p.width), None, "not cut");
    assert_eq!(pixel(&p, 999, 50), [0, 255, 0]);
    assert_eq!(pixel(&p, 1000, 50), [0, 0, 255]);
    assert_eq!(pixel(&p, 2999, 50), [0, 0, 255], "the right edge");
    // Laid out for the viewport: the banner is 1000 px, not 3000.
    assert_eq!(pixel(&p, 500, 120), [255, 0, 0]);
    assert_eq!(pixel(&p, 2500, 120), [255, 255, 255]);
    // Wider than the cap: cut at the cap, the full width said.
    let page = "<!doctype html><body style='margin:0'>\
         <div style='width:20000px;height:100px;background:#00ff00'></div></body>";
    let p = render_cols(&r, page, 100);
    let info = p.page.expect("a page");
    let cap = lockdown::Capture::plain(1000).max_device_width();
    assert_eq!(p.width, cap);
    assert_eq!(info.full_width, 20_000);
    assert_eq!(info.width_cut(p.width), Some(20_000));
    assert_eq!(pixel(&p, cap - 1, 50), [0, 255, 0]);
    assert!(u64::from(p.width) * u64::from(p.height) <= lockdown::MAX_SHOT_PIXELS);
}

/// D8 hot reload: a changed `[render.chromium] scale` (or cell size)
/// applies to the next render through `configure`, with no restart of the
/// renderer.
#[test]
fn a_changed_scale_applies_to_the_next_render() {
    use crate::render::Scale;
    let Some(r) = renderer_sized((20, 40), Scale::Auto) else {
        return;
    };
    let env = RenderEnv {
        graphics: GraphicsProtocol::Kitty,
        cell_px: (20, 40),
    };
    let size = |r: &ChromiumRenderer| {
        let RenderOutput::Pixels(p) = render(r, BLOCKS).expect("rendered") else {
            panic!("pixels");
        };
        (p.width, p.height, pixel(&p, 0, 150))
    };
    // Scale 2: CSS row 75 is green.
    assert_eq!(size(&r), (1600, 1600, [0, 255, 0]));
    let mut settings = RenderSettings::default();
    settings.chromium.scale = Scale::Fixed(1);
    r.configure(&settings, &env);
    // Scale 1: the same pane pixels, laid out 1600 CSS px wide; CSS row
    // 150 is blue.
    assert_eq!(size(&r), (1600, 800, [0, 0, 255]));
    // The terminal's font got smaller: scale 1 under `auto`, 800 px.
    r.configure(
        &RenderSettings::default(),
        &RenderEnv {
            graphics: GraphicsProtocol::Kitty,
            cell_px: (10, 20),
        },
    );
    assert_eq!(size(&r), (800, 800, [0, 0, 255]));
}
