//! End-to-end tests for the sandboxed PDF render worker (R7).
//!
//! These spawn the **real** `hexe` binary as `hexe --render-worker pdf`,
//! speak the bounded protocol over its stdin/stdout, and assert two things:
//!
//! 1. a valid PDF is rasterised to a PNG, and its text is extracted; and
//! 2. a **hostile** PDF — one whose catalog, annotations and actions all
//!    point a naive viewer at a local sink — produces **zero** outbound
//!    connections to that sink, in **both** the render and the text modes.
//!    A PDF must never cause a network request.
//!
//! Compiled only with the `render-pdf-hayro` feature (which is what builds
//! the worker into the binary).
#![cfg(feature = "render-pdf-hayro")]
#![allow(clippy::expect_used, clippy::unwrap_used)] // test code: fail loudly

use std::io::{Read, Write};
use std::net::TcpListener;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use hexe_core::render::pdf::proto::{
    read_response, TextResponse, WorkerMode, WorkerReply, WorkerRequest, WorkerResponse,
};

/// Path to the hexe binary built by cargo for this integration test.
const HEXE: &str = env!("CARGO_BIN_EXE_hexe");

fn request(mode: WorkerMode, pdf: Vec<u8>) -> WorkerRequest {
    WorkerRequest {
        mode,
        max_pages: 5,
        dpi: 110,
        max_total_pixels: 16 * 1024 * 1024,
        max_side: 2048,
        pdf,
    }
}

/// Runs the worker subprocess in `mode` with `pdf` and returns its reply.
fn run_mode(mode: WorkerMode, pdf: Vec<u8>) -> WorkerReply {
    let mut child = Command::new(HEXE)
        .args(["--render-worker", "pdf"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn hexe --render-worker pdf");
    let encoded = request(mode, pdf).encode();
    child
        .stdin
        .take()
        .expect("stdin")
        .write_all(&encoded)
        .expect("write request");
    let mut out = Vec::new();
    child
        .stdout
        .take()
        .expect("stdout")
        .read_to_end(&mut out)
        .expect("read response");
    let status = child.wait().expect("wait");
    assert!(status.success(), "worker exited with {status:?}");
    read_response(&mut &out[..]).expect("decode response")
}

/// Runs the render worker with `pdf` and returns the pixel response, or the
/// worker's error message.
fn run_worker(pdf: Vec<u8>) -> Result<WorkerResponse, String> {
    match run_mode(WorkerMode::Render, pdf) {
        WorkerReply::Pixels(res) => Ok(res),
        WorkerReply::Error(msg) => Err(msg),
        WorkerReply::Text(_) => panic!("render mode returned text"),
    }
}

/// Runs the text worker with `pdf` and returns the text response, or the
/// worker's error message.
fn run_text(pdf: Vec<u8>) -> Result<TextResponse, String> {
    match run_mode(WorkerMode::Text, pdf) {
        WorkerReply::Text(res) => Ok(res),
        WorkerReply::Error(msg) => Err(msg),
        WorkerReply::Pixels(_) => panic!("text mode returned pixels"),
    }
}

/// A valid one-page PDF (300×200 pt) with text and a filled rectangle.
fn valid_pdf() -> Vec<u8> {
    let content =
        b"BT /F1 24 Tf 40 120 Td (Hello hexe PDF) Tj ET\n0 0 1 rg 40 40 200 40 re f".to_vec();
    assemble(&[
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 300 200] /Resources << /Font << /F1 5 0 R >> >> /Contents 4 0 R >>".to_vec(),
        stream_obj(&content),
        b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_vec(),
    ])
}

/// A PDF whose catalog `OpenAction`, a page link annotation, a document
/// `URI` base and a `Launch` action all point at `sink` — every network
/// hook a hostile PDF has. hayro acts on none of them.
fn hostile_pdf(sink: &str) -> Vec<u8> {
    let content = b"BT /F1 18 Tf 30 150 Td (hostile) Tj ET".to_vec();
    let catalog = format!(
        "<< /Type /Catalog /Pages 2 0 R \
/OpenAction << /S /URI /URI (http://{sink}/open) >> \
/URI << /Base (http://{sink}/base) >> \
/AA << /O << /S /URI /URI (http://{sink}/aa) >> \
/WC << /S /JavaScript /JS (app.launchURL\\(\"http://{sink}/js\"\\)) >> >> \
/Names << /EmbeddedFiles << /Names [(f) 6 0 R] >> \
/JavaScript << /Names [(j) << /S /JavaScript /JS (app.launchURL\\(\"http://{sink}/docjs\"\\)) >> ] >> >> >>"
    )
    .into_bytes();
    let page = format!(
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 300 200] \
/Resources << /Font << /F1 5 0 R >> >> /Contents 4 0 R \
/Annots [ << /Type /Annot /Subtype /Link /Rect [0 0 300 200] \
/A << /S /Launch /F (http://{sink}/launch) >> >> \
<< /Type /Annot /Subtype /Link /Rect [0 0 150 100] \
/A << /S /GoToR /F (http://{sink}/gotor) >> >> ] >>"
    )
    .into_bytes();
    let embedded =
        format!("<< /Type /Filespec /F (http://{sink}/file) /EF << /F 7 0 R >> >>").into_bytes();
    assemble(&[
        catalog,
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
        page,
        stream_obj(&content),
        b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_vec(),
        embedded,
        stream_obj(b"embedded file body"),
    ])
}

/// A PDF whose one page declares a 1 000 000 × 1 000 000 pt MediaBox: the
/// worker's scale caps must shrink it, never allocate the declared area.
fn huge_mediabox_pdf() -> Vec<u8> {
    assemble(&[
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 1000000 1000000] /Contents 4 0 R >>".to_vec(),
        stream_obj(b"1 0 0 rg 10 10 100 100 re f"),
    ])
}

/// A valid `n`-page PDF (each 200×200 pt, a filled rectangle, no fonts): the
/// worker's page cap must bound how many it rasterises.
fn multi_page_pdf(n: usize) -> Vec<u8> {
    let mut objs: Vec<Vec<u8>> = vec![
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        Vec::new(), // the Pages node, filled once the kids are known
    ];
    let kids: String = (0..n).map(|k| format!("{} 0 R ", 3 + 2 * k)).collect();
    objs[1] = format!("<< /Type /Pages /Kids [{}] /Count {n} >>", kids.trim()).into_bytes();
    for k in 0..n {
        let content = 4 + 2 * k;
        objs.push(
            format!(
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] /Contents {content} 0 R >>"
            )
            .into_bytes(),
        );
        objs.push(stream_obj(b"1 0 0 rg 10 10 100 100 re f"));
    }
    assemble(&objs)
}

fn stream_obj(stream: &[u8]) -> Vec<u8> {
    [
        format!("<< /Length {} >>\nstream\n", stream.len()).into_bytes(),
        stream.to_vec(),
        b"\nendstream".to_vec(),
    ]
    .concat()
}

/// Wraps object bodies into a cross-referenced PDF file.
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
fn worker_rasterises_a_valid_pdf() {
    let res = run_worker(valid_pdf()).expect("render ok");
    assert_eq!(res.pages_rendered, 1);
    assert_eq!(res.pages_total, 1);
    assert_eq!(&res.png[..8], b"\x89PNG\r\n\x1a\n", "a PNG came back");
    assert!(res.width > 100 && res.height > 100);
}

#[test]
fn worker_rejects_a_non_pdf_without_crashing() {
    let err = run_worker(b"not a pdf at all".to_vec()).unwrap_err();
    assert!(!err.is_empty(), "a clean error message, not a crash");
}

#[test]
fn worker_extracts_text_from_a_valid_pdf() {
    let res = run_text(valid_pdf()).expect("text ok");
    assert_eq!(res.pages_total, 1);
    assert_eq!(res.pages_rendered, 1);
    assert!(!res.truncated);
    assert!(
        res.text.contains("Hello hexe PDF"),
        "extracted text was {:?}",
        res.text
    );
}

#[test]
fn text_worker_rejects_a_non_pdf_without_crashing() {
    let err = run_text(b"not a pdf at all".to_vec()).unwrap_err();
    assert!(!err.is_empty(), "a clean error message, not a crash");
}

/// R9 (item 4): a corpus of malformed and truncated PDFs is handled by the
/// real worker subprocess with a clean error in BOTH modes — never a crash,
/// never a hang (the worker returns promptly and the harness reaps it).
#[test]
fn a_hostile_pdf_corpus_faults_cleanly_in_both_modes() {
    let corpus: Vec<Vec<u8>> = vec![
        Vec::new(),
        b"%PDF-".to_vec(),
        b"%PDF-1.7\n total garbage, no objects".to_vec(),
        vec![0u8; 128 * 1024],
        // A self-referential catalog.
        b"%PDF-1.4\n1 0 obj\n<< /Type /Catalog /Pages 1 0 R >>\nendobj\n%%EOF".to_vec(),
        // A truncated valid PDF (first half only).
        {
            let v = valid_pdf();
            v[..v.len() / 2].to_vec()
        },
    ];
    for bytes in corpus {
        let n = bytes.len();
        let render = run_worker(bytes.clone());
        // Either a clean error, or (for inputs hayro can partly parse) a PNG.
        if let Ok(res) = render {
            assert_eq!(&res.png[..8], b"\x89PNG\r\n\x1a\n", "{n} bytes: a real PNG");
        }
        let text = run_text(bytes);
        if let Ok(res) = text {
            // A page count that never exceeds what was parsed.
            assert!(res.pages_rendered <= res.pages_total, "{n} bytes");
        }
    }
}

/// R9 (item 4): an enormous page box is clamped to the worker's pixel/side
/// caps rather than allocating the declared area, in the real subprocess.
#[test]
fn an_oversized_page_is_capped_by_the_worker() {
    let res = run_worker(huge_mediabox_pdf()).expect("renders a clamped page");
    assert_eq!(&res.png[..8], b"\x89PNG\r\n\x1a\n");
    assert!(res.width <= 2048, "side capped: {}", res.width);
    let area = u64::from(res.width) * u64::from(res.height);
    assert!(
        area <= 16 * 1024 * 1024,
        "area within the pixel budget: {area}"
    );
}

/// R9 (item 4): a many-page PDF is bounded by the page cap in the request
/// (`max_pages = 5`); the total is still reported for the footer notice.
#[test]
fn the_page_cap_bounds_the_worker_render() {
    let res = run_worker(multi_page_pdf(30)).expect("render");
    assert_eq!(res.pages_total, 30, "all pages counted");
    assert!(
        res.pages_rendered <= 5,
        "at most max_pages rendered, got {}",
        res.pages_rendered
    );
}

#[test]
fn a_hostile_pdf_makes_zero_outbound_connections() {
    // A local sink that counts any connection. A naive PDF viewer chasing
    // the OpenAction / Launch / URI / embedded-file targets would land here.
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind sink");
    let addr = listener.local_addr().expect("addr");
    listener.set_nonblocking(true).expect("nonblocking");
    let hits = Arc::new(AtomicUsize::new(0));
    let stop = Arc::new(AtomicBool::new(false));

    let sink_hits = Arc::clone(&hits);
    let sink_stop = Arc::clone(&stop);
    let watcher = std::thread::spawn(move || {
        while !sink_stop.load(Ordering::Relaxed) {
            match listener.accept() {
                Ok(_) => {
                    sink_hits.fetch_add(1, Ordering::Relaxed);
                }
                Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    std::thread::sleep(Duration::from_millis(10));
                }
                Err(_) => break,
            }
        }
    });

    let sink = addr.to_string();
    // Both the rasteriser and the text extractor parse the same hostile PDF;
    // neither may touch the wire (R8 extends this to the text mode).
    let res = run_worker(hostile_pdf(&sink));
    // It rendered the visible page (or faulted cleanly) — either way, the
    // point is what did NOT happen on the wire.
    if let Ok(ref r) = res {
        assert!(r.pages_rendered >= 1);
    }
    let text = run_text(hostile_pdf(&sink));
    if let Ok(ref t) = text {
        assert!(t.pages_rendered >= 1);
    }

    // Give any stray connection attempt time to land before we stop.
    let deadline = Instant::now() + Duration::from_millis(400);
    while Instant::now() < deadline {
        if hits.load(Ordering::Relaxed) != 0 {
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    stop.store(true, Ordering::Relaxed);
    let _ = watcher.join();

    assert_eq!(
        hits.load(Ordering::Relaxed),
        0,
        "a hostile PDF caused an outbound connection to {sink}"
    );
}

/// The worker must inherit only stdin/stdout/stderr and open no files of its
/// own: any history DB, socket or secret-file handle the parent holds is
/// `O_CLOEXEC` and must not reach it. We block the worker mid-request (it is
/// waiting for the PDF body it was promised) and read `/proc/<pid>/fd`.
#[cfg(target_os = "linux")]
#[test]
fn the_worker_inherits_only_stdio() {
    use std::io::Read as _;

    let mut child = Command::new(HEXE)
        .args(["--render-worker", "pdf"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn worker");
    let pid = child.id();

    // A request header that promises 4096 PDF bytes but delivers none, so the
    // worker's `read_exact` for the body blocks and the process stays alive.
    let mut header = b"HPDF".to_vec();
    header.push(2); // version
    header.push(0); // mode: render
    for v in [5u32, 110, 16 * 1024 * 1024, 2048] {
        header.extend_from_slice(&v.to_le_bytes());
    }
    header.extend_from_slice(&4096u32.to_le_bytes()); // promised PDF length
    let mut stdin = child.stdin.take().expect("stdin");
    stdin.write_all(&header).expect("write header");
    stdin.flush().expect("flush");
    // Keep `stdin` open: closing it would hand the worker EOF.

    // Let it reach the blocking read, then snapshot its open fds.
    let mut fds: Vec<String> = Vec::new();
    for _ in 0..50 {
        std::thread::sleep(Duration::from_millis(20));
        if let Ok(dir) = std::fs::read_dir(format!("/proc/{pid}/fd")) {
            fds = dir
                .filter_map(|e| e.ok())
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .collect();
            if !fds.is_empty() {
                break;
            }
        }
    }
    fds.sort();

    let _ = child.kill();
    let _ = child.wait();
    drop(stdin);

    // Only the three standard streams; nothing numbered 3+ leaked in.
    let extra: Vec<&String> = fds
        .iter()
        .filter(|f| !matches!(f.as_str(), "0" | "1" | "2"))
        .collect();
    assert!(
        extra.is_empty(),
        "worker inherited or opened extra fds: {fds:?}"
    );
    assert!(
        fds.iter().any(|f| f == "0"),
        "worker is missing stdin: {fds:?}"
    );

    // Drain so the kill does not leave a write stuck (best effort).
    if let Some(mut out) = child.stdout.take() {
        let mut buf = Vec::new();
        let _ = out.read_to_end(&mut buf);
    }
}
