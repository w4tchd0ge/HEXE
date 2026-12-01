//! The worker side of the PDF renderer (R7): the body of
//! `hexe --render-worker pdf`.
//!
//! The process does one thing and exits: drop its own resource limits,
//! read a single [`WorkerRequest`] from stdin, rasterise it
//! ([`super::render`]) and write one response to stdout. It starts no
//! threads, no tokio runtime and no sockets, so the only way out is the
//! parent's pipe. The parent additionally runs it inside a network
//! namespace and kills it on a wall-clock timeout; the limits here are the
//! in-process backstop the design (§4.8) asks for.

use std::io::{BufReader, Read, Write};

use super::proto::WorkerMode;
use super::{extract, proto, render};

/// `RLIMIT_AS` (address space) the worker caps itself to, bytes. The design
/// allows up to 1 GiB; this is that hard maximum, enough for the largest
/// in-cap composite plus hayro's working set, and a hard wall against a
/// memory-bomb PDF.
const AS_LIMIT: u64 = 1024 * 1024 * 1024;

/// `RLIMIT_CPU` the worker caps itself to, seconds. A backstop well above
/// the parent's wall-clock timeout (≤ 30 s): the parent's SIGKILL is the
/// primary stop, this catches a CPU spin the parent somehow misses.
const CPU_SECS: u64 = 35;

/// `RLIMIT_NOFILE` the worker caps itself to: stdin/stdout/stderr and a
/// small margin. It opens no files of its own.
const NOFILE: u64 = 32;

/// Lowers the worker's resource limits. Best effort: a kernel that refuses
/// (unusual) still leaves the namespace and the parent's kill timeout in
/// place, so rendering proceeds either way.
#[cfg(unix)]
fn set_limits() {
    use rustix::process::{setrlimit, Resource, Rlimit};
    let set = |resource: Resource, bytes: u64, what: &str| {
        let limit = Rlimit {
            current: Some(bytes),
            maximum: Some(bytes),
        };
        if let Err(e) = setrlimit(resource, limit) {
            // stderr only; stdout is the protocol channel.
            let _ = writeln!(std::io::stderr(), "hexe render-worker: {what} rlimit: {e}");
        }
    };
    set(Resource::As, AS_LIMIT, "address-space");
    set(Resource::Cpu, CPU_SECS, "cpu");
    set(Resource::Nofile, NOFILE, "nofile");
}

#[cfg(not(unix))]
fn set_limits() {}

/// Runs the worker to completion, returning the process exit code. Never
/// panics: a malformed request or an unrenderable PDF is reported as an
/// error response, not a crash.
pub fn run() -> i32 {
    set_limits();

    let stdin = std::io::stdin();
    let mut reader = BufReader::new(stdin.lock());
    let response = match proto::WorkerRequest::read(&mut reader) {
        Ok(req) => match req.mode {
            WorkerMode::Render => match render::render_request(&req) {
                Ok(res) => res.encode(),
                Err(fault) => proto::encode_error(&fault.to_string()),
            },
            WorkerMode::Text => match extract::extract_text(&req) {
                Ok(res) => res.encode(),
                Err(fault) => proto::encode_error(&fault.to_string()),
            },
        },
        Err(e) => proto::encode_error(&format!("bad request: {e}")),
    };
    // Drain any trailing bytes so the parent's write never blocks on a full
    // pipe while we are already writing the reply.
    drain(&mut reader);

    let stdout = std::io::stdout();
    let mut out = stdout.lock();
    match out.write_all(&response).and_then(|()| out.flush()) {
        Ok(()) => 0,
        Err(_) => 1,
    }
}

/// Reads and discards whatever is left on `reader` without allocating,
/// stopping at EOF or the first error.
fn drain<R: Read>(reader: &mut R) {
    let mut sink = [0u8; 4096];
    while let Ok(n) = reader.read(&mut sink) {
        if n == 0 {
            break;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::pdf::render::tests::sample_pdf;

    #[test]
    fn round_trips_a_request_through_the_codec_and_renderer() {
        let req = proto::WorkerRequest {
            mode: WorkerMode::Render,
            max_pages: 5,
            dpi: 110,
            max_total_pixels: 16 * 1024 * 1024,
            max_side: 2048,
            pdf: sample_pdf(),
        };
        let encoded = req.encode();
        let parsed = proto::WorkerRequest::read(&mut &encoded[..]).expect("decode");
        let res = render::render_request(&parsed).expect("render");
        let bytes = res.encode();
        let back = match proto::read_response(&mut &bytes[..]).expect("decode") {
            proto::WorkerReply::Pixels(r) => r,
            other => panic!("expected pixels, got {other:?}"),
        };
        assert_eq!(back.pages_rendered, 1);
        assert_eq!(&back.png[..8], b"\x89PNG\r\n\x1a\n");
    }

    #[test]
    fn round_trips_a_text_request_through_the_codec_and_extractor() {
        let req = proto::WorkerRequest {
            mode: WorkerMode::Text,
            max_pages: 5,
            dpi: 110,
            max_total_pixels: 16 * 1024 * 1024,
            max_side: 2048,
            pdf: sample_pdf(),
        };
        let encoded = req.encode();
        let parsed = proto::WorkerRequest::read(&mut &encoded[..]).expect("decode");
        let res = extract::extract_text(&parsed).expect("extract");
        let bytes = res.encode();
        let back = match proto::read_response(&mut &bytes[..]).expect("decode") {
            proto::WorkerReply::Text(t) => t,
            other => panic!("expected text, got {other:?}"),
        };
        assert_eq!(back.pages_rendered, 1);
        assert!(back.text.contains("Hello hexe PDF"), "{:?}", back.text);
    }
}
