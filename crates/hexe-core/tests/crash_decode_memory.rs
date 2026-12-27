//! Peak memory of decoders on small hostile input. A JSON document of
//! `[0,0,…]` costs two bytes per element on the wire and a whole
//! `serde_json::Value` per element once parsed into a tree.
//!
//! Its own test binary with one test, so that the process's peak resident
//! set (`VmHWM`, reset through `/proc/self/clear_refs`) measures one case at
//! a time. Linux only; elsewhere the test is a no-op. The inputs are small
//! enough that a failing run stays under a few hundred MiB.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

#[cfg(target_os = "linux")]
mod linux {
    use std::io::Write as _;
    use std::time::Duration;

    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
    use tokio::net::TcpListener;
    use tokio_util::sync::CancellationToken;

    use hexe_core::graph::feed::RequestParams;
    use hexe_core::http::HttpMessage;
    use hexe_core::net::{Client, ClientConfig, Scheme, Target};
    use hexe_core::send::{
        Capture, CaptureSource, CaptureVia, SendEngine, SendParams, SendPlan, Step,
    };
    use hexe_core::transmuter::{smart_decode, Transform};

    /// Size of the JSON documents.
    const JSON: usize = 4 << 20;
    /// What decoding [`JSON`] bytes may add: sixteen copies.
    const JSON_BUDGET: u64 = 64 << 20;
    /// What reading a 32 KiB request may add.
    const REQUEST_BUDGET: u64 = 32 << 20;

    fn status_bytes(field: &str) -> u64 {
        let s = std::fs::read_to_string("/proc/self/status").expect("status");
        let kib: u64 = s
            .lines()
            .find(|l| l.starts_with(field))
            .and_then(|l| l.split_whitespace().nth(1))
            .and_then(|v| v.parse().ok())
            .unwrap_or_else(|| panic!("no {field} in /proc/self/status"));
        kib << 10
    }

    /// How far `f` raises the resident set at its peak; `None` where the
    /// peak cannot be reset.
    fn peak_of(f: impl FnOnce()) -> Option<u64> {
        std::fs::write("/proc/self/clear_refs", "5").ok()?;
        let before = status_bytes("VmRSS:");
        f();
        Some(status_bytes("VmHWM:").saturating_sub(before))
    }

    /// `[0,0,…]` of `len` bytes or one more.
    fn zeros(len: usize) -> Vec<u8> {
        let mut v = b"[0".to_vec();
        while v.len() < len {
            v.extend_from_slice(b",0");
        }
        v.push(b']');
        v
    }

    fn smart_decode_of_gzipped_json() -> Option<u64> {
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::best());
        gz.write_all(&zeros(JSON)).unwrap();
        let input = gz.finish().unwrap();
        assert!(input.len() < 64 * 1024, "HARNESS ERROR: {}", input.len());
        peak_of(|| {
            assert_eq!(smart_decode(&input), vec![Transform::GzipDecode]);
        })
    }

    /// One step whose capture reads a json-path from a response body.
    fn json_capture_of_a_response() -> Option<u64> {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .unwrap();
        let listener = rt.block_on(TcpListener::bind("127.0.0.1:0")).unwrap();
        let port = listener.local_addr().unwrap().port();
        let mut reply = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            zeros(JSON).len()
        )
        .into_bytes();
        reply.extend_from_slice(&zeros(JSON));
        rt.spawn(async move {
            let (mut sock, _) = listener.accept().await.unwrap();
            let mut buf = [0u8; 4096];
            let _ = sock.read(&mut buf).await;
            let _ = sock.write_all(&reply).await;
        });
        let step = Step::template(HttpMessage::request(
            b"GET /token HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n".to_vec(),
        ))
        .with_capture(Capture {
            name: "id".into(),
            source: CaptureSource::Body,
            via: CaptureVia::Json("0".into()),
            required: true,
        });
        let engine = SendEngine::new(Client::new(ClientConfig::default()).unwrap());
        let target = Target::new(Scheme::Http, "127.0.0.1".to_owned(), port);
        let params = SendParams {
            timeout: Some(Duration::from_secs(60)),
            max_response_body: None,
        };
        peak_of(|| {
            let report = rt
                .block_on(engine.execute(
                    &SendPlan::sequence_shared(),
                    &target,
                    &[step],
                    &params,
                    &CancellationToken::new(),
                ))
                .expect("plan runs");
            let mut runs = report.iterations.iter().flat_map(|i| &i.runs);
            assert!(runs.all(|r| r.result.is_ok()), "the capture was read");
        })
    }

    /// What the entity graph reads from every recorded request.
    fn parameters_of_a_request() -> Option<u64> {
        let body = format!("{{\"{}\":[{}0]}}", "K".repeat(16 * 1024), "0,".repeat(8191));
        let raw = format!(
            "POST /x HTTP/1.1\r\nHost: h.test\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        );
        peak_of(|| drop(RequestParams::of(raw.as_bytes())))
    }

    #[test]
    fn small_hostile_json_keeps_peak_memory_bounded() {
        // The case with many small allocations is last: what the allocator
        // keeps of it would hide a later peak.
        /// Name, most bytes allowed, and what the case allocated.
        type Case = (&'static str, u64, fn() -> Option<u64>);
        let cases: [Case; 3] = [
            ("smart decode", JSON_BUDGET, smart_decode_of_gzipped_json),
            ("json capture", JSON_BUDGET, json_capture_of_a_response),
            (
                "request parameters",
                REQUEST_BUDGET,
                parameters_of_a_request,
            ),
        ];
        let mut over = Vec::new();
        for (name, budget, case) in cases {
            let Some(grew) = case() else {
                eprintln!("skipped: /proc/self/clear_refs is not writable");
                return;
            };
            if grew > budget {
                over.push(format!(
                    "{name}: {} MiB of {} MiB",
                    grew >> 20,
                    budget >> 20
                ));
            }
        }
        assert!(over.is_empty(), "over budget: {}", over.join("; "));
    }
}
