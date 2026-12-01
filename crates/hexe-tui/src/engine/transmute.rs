//! Transmuter jobs (G2-UI): transform chains, smart decode and JWT detection,
//! run off the UI thread.
//!
//! A [`TransmuteJob`] carries one Transmuter panel's bytes (an [`HttpMessage`],
//! so handing over 10 MiB costs a reference count, not a copy) and the
//! steps to run from there. [`EngineHandle::transmute`](super::EngineHandle::transmute)
//! runs it on tokio's blocking pool and answers with
//! [`EngineNotice::Transmuted`](super::EngineNotice::Transmuted); the Transmuter
//! drops answers to anything but its latest request. Small jobs also run
//! on the UI thread through [`TransmuteJob::run_bounded`], which gives up as
//! soon as a buffer grows past its limit, so a keystroke in a short input
//! updates every panel in the same frame.

use hexe_core::http::HttpMessage;
use hexe_core::transmuter::{
    jwt_decode, looks_like_jwt, smart_decode, smart_decode_within, ChainError, DecodeError,
    JwtParts, Transform, MAX_DECOMPRESSED_LEN,
};

/// JWTs longer than this are not looked for (real ones are a few KiB).
pub const MAX_JWT_LEN: usize = 64 * 1024;

/// No step may produce more than this (the decompression cap): ten panels
/// of it is the most a Transmuter can hold, and a chain of encoders would
/// otherwise grow without bound (nine hex encodes of 10 MiB is 5 GiB).
pub const MAX_STEP_OUTPUT: usize = MAX_DECOMPRESSED_LEN as usize;

/// Which steps a job runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Steps {
    /// These, in order (empty: only look for a JWT).
    Fixed(Vec<Transform>),
    /// Guess a chain with `smart_decode`, then run it.
    Smart,
}

/// Work for the blocking pool: run `steps` over `input`.
#[derive(Debug, Clone)]
pub struct TransmuteJob {
    /// The starting panel's bytes.
    pub input: HttpMessage,
    /// What to run.
    pub steps: Steps,
}

/// What a job produced.
#[derive(Debug, Clone, PartialEq)]
pub struct TransmuteOutput {
    /// The steps that ran or were meant to (smart decode's guess).
    pub steps: Vec<Transform>,
    /// `outputs[i]` is step `i`'s output; shorter than `steps` on error.
    pub outputs: Vec<Vec<u8>>,
    /// The first failing step, if any.
    pub error: Option<ChainError>,
    /// The decoded JWT in the input (index 0) and each output, where one
    /// is found.
    pub jwts: Vec<Option<Box<JwtParts>>>,
}

impl TransmuteJob {
    /// Runs the job to the end (blocking pool).
    pub fn run(&self) -> TransmuteOutput {
        let input = self.input.as_bytes();
        let steps = match &self.steps {
            Steps::Fixed(s) => s.clone(),
            Steps::Smart => smart_decode(input),
        };
        self.run_steps(steps, usize::MAX)
    }

    /// Runs the job only if no buffer it reads is longer than `limit` and
    /// it decompresses nothing (a few KiB of gzip can be 64 MiB, and so can
    /// a few KiB of base64 that smart decode would gunzip); `None` means
    /// "too big here, use the blocking pool".
    pub fn run_bounded(&self, limit: usize) -> Option<TransmuteOutput> {
        let input = self.input.as_bytes();
        if input.len() > limit {
            return None;
        }
        let steps = match &self.steps {
            Steps::Fixed(steps) if steps.iter().any(is_decompress) => return None,
            Steps::Fixed(steps) => steps.clone(),
            Steps::Smart => smart_decode_within(input, limit)?,
        };
        let out = self.run_steps(steps, limit);
        let cut_short = out.error.is_none() && out.outputs.len() < out.steps.len();
        (!cut_short).then_some(out)
    }

    /// Runs `steps`; stops early (with no error) once a step's input
    /// exceeds `limit`, and fails a step that would produce more than
    /// [`MAX_STEP_OUTPUT`] before allocating it.
    fn run_steps(&self, steps: Vec<Transform>, limit: usize) -> TransmuteOutput {
        let input = self.input.as_bytes();
        let mut outputs: Vec<Vec<u8>> = Vec::with_capacity(steps.len());
        let mut error = None;
        for (step, t) in steps.iter().enumerate() {
            let current = outputs.last().map_or(input, Vec::as_slice);
            if current.len() > limit {
                break;
            }
            let result = if max_output_len(t, current.len()) > MAX_STEP_OUTPUT {
                Err(DecodeError::OutputTooLarge {
                    limit: MAX_DECOMPRESSED_LEN,
                })
            } else {
                t.apply(current)
            };
            match result {
                Ok(out) => outputs.push(out),
                Err(source) => {
                    error = Some(ChainError {
                        step,
                        transform: *t,
                        source,
                    });
                    break;
                }
            }
        }
        let jwts = std::iter::once(input)
            .chain(outputs.iter().map(Vec::as_slice))
            .map(find_jwt)
            .collect();
        TransmuteOutput {
            steps,
            outputs,
            error,
            jwts,
        }
    }
}

/// An upper bound on what `t` makes of `n` bytes (decompression is capped
/// by the core itself, so it counts as zero here). Exact for the fixed-ratio
/// encoders; checked against every transform by a test.
pub fn max_output_len(t: &Transform, n: usize) -> usize {
    use Transform as T;
    match t {
        T::GzipDecode | T::DeflateDecode => 0,
        T::Md5 | T::Sha1 | T::Sha256 | T::Sha512 => 128,
        // An HTML entity like `&gnE;` (5 B) decodes to 6 B.
        T::HtmlDecode => n.saturating_mul(2),
        T::UrlDecode { .. }
        | T::Base64Decode
        | T::Base32Decode
        | T::HexDecode
        | T::UnicodeUnescape => n,
        T::HexEncode => n.saturating_mul(2),
        T::Base64Encode { .. } => n.div_ceil(3).saturating_mul(4),
        T::Base32Encode => n.div_ceil(5).saturating_mul(8),
        T::UrlEncode { .. } => n.saturating_mul(3),
        // `&#x41;`, `&quot;`, `\u0041`: six bytes for one.
        T::HtmlEncode { .. } | T::UnicodeEscape { .. } => n.saturating_mul(6),
        // 79 bytes per row of 16.
        T::HexDump => n.div_ceil(16).saturating_mul(79),
    }
}

/// True for the transforms whose output can be far larger than the input.
pub fn is_decompress(t: &Transform) -> bool {
    matches!(t, Transform::GzipDecode | Transform::DeflateDecode)
}

/// The JWT in `bytes` (surrounding whitespace and `Bearer ` allowed).
pub fn find_jwt(bytes: &[u8]) -> Option<Box<JwtParts>> {
    if bytes.len() > MAX_JWT_LEN {
        return None;
    }
    let text = std::str::from_utf8(bytes).ok()?;
    let token = text.trim();
    let token = match token.get(..7) {
        Some(p) if p.eq_ignore_ascii_case("bearer ") => token.get(7..).unwrap_or_default(),
        _ => token,
    };
    if !looks_like_jwt(token.as_bytes()) {
        return None;
    }
    jwt_decode(token).ok().map(Box::new)
}

#[cfg(test)]
mod tests {
    use super::*;
    use hexe_core::transmuter::Base64Variant;

    fn job(input: &[u8], steps: Steps) -> TransmuteJob {
        TransmuteJob {
            input: HttpMessage::request(input.to_vec()),
            steps,
        }
    }

    const JWT: &str = "eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9.eyJzdWIiOiIxMjM0In0.c2ln";

    #[test]
    fn fixed_chain_collects_outputs_and_jwts() {
        let out = job(
            b"aGk=",
            Steps::Fixed(vec![
                Transform::Base64Decode,
                Transform::Base64Encode {
                    variant: Base64Variant::Standard,
                },
            ]),
        )
        .run();
        assert_eq!(out.outputs, vec![b"hi".to_vec(), b"aGk=".to_vec()]);
        assert!(out.error.is_none());
        assert_eq!(out.jwts.len(), 3);
        assert!(out.jwts.iter().all(Option::is_none));
    }

    #[test]
    fn errors_stop_the_chain() {
        let out = job(
            b"zz",
            Steps::Fixed(vec![Transform::HexDecode, Transform::Md5]),
        )
        .run();
        assert!(out.outputs.is_empty());
        assert_eq!(out.error.map(|e| e.step), Some(0));
        assert_eq!(out.jwts.len(), 1);
    }

    #[test]
    fn smart_guesses_and_runs() {
        let out = job(b"aGVsbG8gd29ybGQ%3D", Steps::Smart).run();
        assert_eq!(
            out.steps,
            vec![
                Transform::UrlDecode {
                    strict: false,
                    form: false
                },
                Transform::Base64Decode
            ]
        );
        assert_eq!(
            out.outputs.last().map(Vec::as_slice),
            Some(&b"hello world"[..])
        );
    }

    #[test]
    fn jwts_are_found_with_bearer_and_whitespace() {
        assert!(find_jwt(JWT.as_bytes()).is_some());
        assert!(find_jwt(format!("  Bearer {JWT}\n").as_bytes()).is_some());
        assert!(find_jwt(b"a.b.c").is_none());
        assert!(find_jwt(&[0xff, b'.', b'.']).is_none());
        let out = job(JWT.as_bytes(), Steps::Fixed(Vec::new())).run();
        assert_eq!(out.jwts.len(), 1);
        assert_eq!(
            out.jwts[0].as_ref().and_then(|j| j.alg.clone()).as_deref(),
            Some("HS256")
        );
    }

    /// QA G2: the size bound used to refuse runaway chains really bounds
    /// every transform, on inputs that maximise each encoder's growth.
    #[test]
    fn max_output_len_bounds_every_transform() {
        let all_bytes: Vec<u8> = (0..=255u8).cycle().take(4096).collect();
        let inputs: [&[u8]; 8] = [
            b"",
            b"a",
            b"\"\"\"\"<<>>&&''",
            "\u{1F600}é\u{7ff}x".as_bytes(),
            b"&gnE;&gnE;&NotNestedGreaterGreater;&#x10FFFF;",
            b"%41%4\\u0041\\u{1F600}",
            &all_bytes,
            b"0123456789abcdefABCDEF==",
        ];
        for t in Transform::CATALOG {
            for input in inputs {
                if let Ok(out) = t.apply(input) {
                    assert!(
                        out.len() <= max_output_len(t, input.len()),
                        "{t:?} made {} B of {} B",
                        out.len(),
                        input.len()
                    );
                }
            }
        }
    }

    /// QA G2: a chain that would grow past [`MAX_STEP_OUTPUT`] fails the
    /// step that would cross it instead of allocating gigabytes.
    #[test]
    fn runaway_encoder_chains_fail_instead_of_allocating() {
        let input = vec![b'a'; 12 * 1024 * 1024];
        let out = job(&input, Steps::Fixed(vec![Transform::HexEncode; 9])).run();
        // 12 -> 24 -> 48 MiB fit, the third would be 96 MiB.
        assert_eq!(out.outputs.len(), 2);
        let err = out.error.expect("third step refused");
        assert_eq!(err.step, 2);
        assert_eq!(
            err.source,
            DecodeError::OutputTooLarge {
                limit: MAX_DECOMPRESSED_LEN
            }
        );
    }

    /// QA G2: smart decode of base64-wrapped gzip must not inflate on the
    /// UI thread: the bounded run hands it to the engine.
    #[test]
    fn bounded_smart_decode_never_gunzips() {
        use std::io::Write as _;
        let mut e = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::best());
        e.write_all(&vec![0u8; 1 << 20]).unwrap();
        let gz = e.finish().unwrap();
        let b64 = Transform::Base64Encode {
            variant: Base64Variant::Standard,
        }
        .apply(&gz)
        .unwrap();
        assert!(b64.len() < 16 * 1024, "{}", b64.len());
        assert!(job(&b64, Steps::Smart).run_bounded(16 * 1024).is_none());
        // The engine runs it in full.
        let out = job(&b64, Steps::Smart).run();
        assert_eq!(
            out.steps,
            vec![Transform::Base64Decode, Transform::GzipDecode]
        );
        assert_eq!(out.outputs.last().map(Vec::len), Some(1 << 20));
    }

    #[test]
    fn bounded_runs_refuse_big_or_decompressing_work() {
        let big = vec![b'a'; 100];
        assert!(job(&big, Steps::Fixed(vec![Transform::HexEncode]))
            .run_bounded(50)
            .is_none());
        // The input fits, the second step's input does not.
        assert!(job(
            &big[..40],
            Steps::Fixed(vec![Transform::HexEncode, Transform::HexEncode])
        )
        .run_bounded(50)
        .is_none());
        assert!(job(b"x", Steps::Fixed(vec![Transform::GzipDecode]))
            .run_bounded(50)
            .is_none());
        assert!(job(&[0x1f, 0x8b, 0], Steps::Smart)
            .run_bounded(50)
            .is_none());
        // A failing step inside the limit is a result, not a refusal.
        let out = job(b"zz", Steps::Fixed(vec![Transform::HexDecode]))
            .run_bounded(50)
            .map(|o| o.error.is_some());
        assert_eq!(out, Some(true));
        // Unbounded, the same jobs run.
        assert_eq!(
            job(&big, Steps::Fixed(vec![Transform::HexEncode]))
                .run()
                .outputs[0]
                .len(),
            200
        );
    }
}
