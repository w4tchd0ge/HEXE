//! Secret masking over what output *says*, not how it is spelled (L2,
//! QA-198, QA-206).
//!
//! A tool may print a secret with anything in the middle of it: a colour
//! code, an OSC title, a charset switch (`ESC ( B`), a lone `ESC`, a NUL
//! or backspace, a C1 control (UTF-8 or a raw 8-bit byte), invalid UTF-8,
//! a zero-width space or a bidi mark. hexe shows all of those as escapes
//! or not at all, so the secret would still be readable.
//!
//! Each secret is found by a small NFA that reads the output one unit at
//! a time (an ASCII byte, a UTF-8 character, or one invalid byte) and,
//! between two characters of the secret, may skip any number of
//! **separators**:
//!
//! - an escape sequence: CSI, OSC, DCS, APC, PM, SOS and the two-byte or
//!   intermediate `ESC` forms, also spelled with a C1 introducer (UTF-8 or
//!   a raw 8-bit byte);
//! - a C0 or C1 control, `DEL`, a Unicode format character (category Cf:
//!   ZWSP, ZWJ, bidi marks, BOM, …), a byte that is not UTF-8, or the
//!   U+FFFD that stands for one in lossily decoded lines (followed also
//!   as a raw 8-bit introducer: `\u{fffd}31m` may have been `0x9B 31m`).
//!
//! Nothing is committed to: an `ESC` (or C1 introducer) is followed both
//! as the start of a sequence *and* as a lone byte, and a sequence may end
//! at any point (an interrupted or unterminated one), so `CaNa\x1bRy…`
//! matches even though `ESC R` could be a two-byte sequence. A string
//! sequence's body (OSC title, DCS data) is skipped up to its terminator,
//! or at most to the end of its line. A match is the raw span from the secret's first byte to its last;
//! that whole span (whatever sat in between) is replaced, and overlapping
//! matches merge into one span.
//!
//! Work is linear in the output: one pass per secret over states keyed by
//! (characters matched, sequence mode), keeping the earliest start for
//! each, so at most `5 × (secret length + 1)` states are alive at a time.

use super::model::Redaction;

/// The escape byte.
const ESC: u8 = 0x1b;
/// CAN and SUB abort a sequence.
const CAN: u8 = 0x18;
const SUB: u8 = 0x1a;

/// Whether `c` is a Unicode format character (general category Cf).
pub(crate) fn is_format(c: char) -> bool {
    matches!(
        u32::from(c),
        0x00AD
            | 0x0600..=0x0605
            | 0x061C
            | 0x06DD
            | 0x070F
            | 0x0890..=0x0891
            | 0x08E2
            | 0x180E
            | 0x200B..=0x200F
            | 0x202A..=0x202E
            | 0x2060..=0x2064
            | 0x2066..=0x206F
            | 0xFEFF
            | 0xFFF9..=0xFFFB
            | 0x110BD
            | 0x110CD
            | 0x13430..=0x1343F
            | 0x1BCA0..=0x1BCA3
            | 0x1D173..=0x1D17A
            | 0xE0001
            | 0xE0020..=0xE007F
    )
}

/// The UTF-8 character starting at `bytes[i]` and its length, if a valid
/// multi-byte one starts there.
fn char_at(bytes: &[u8], i: usize) -> Option<(char, usize)> {
    let lead = *bytes.get(i)?;
    let len = match lead {
        0xC2..=0xDF => 2,
        0xE0..=0xEF => 3,
        0xF0..=0xF4 => 4,
        _ => return None,
    };
    let s = std::str::from_utf8(bytes.get(i..i + len)?).ok()?;
    s.chars().next().map(|c| (c, len))
}

/// What one unit of output is, for the matcher.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// Shown text.
    Text,
    /// `ESC`.
    Esc,
    /// A control, a format character or a byte that is not UTF-8.
    Skip,
    /// A C1 CSI (`U+009B`, or the raw byte `0x9B`).
    CsiIntro,
    /// A C1 DCS, SOS, OSC, PM or APC introducer.
    StrIntro,
    /// U+FFFD: a byte that was not UTF-8 in a lossily decoded line. It may
    /// have been a raw 8-bit introducer (`0x9B 3 1 m`), so it is followed
    /// as any of them, and as a lone separator.
    Lost,
}

/// The C1 code (`0x80..=0x9F`) as a kind.
fn c1_kind(code: u32) -> Kind {
    match code {
        0x9B => Kind::CsiIntro,
        0x90 | 0x98 | 0x9D | 0x9E | 0x9F => Kind::StrIntro,
        _ => Kind::Skip,
    }
}

/// The unit starting at `raw[i]`: its length and kind.
fn unit_at(raw: &[u8], i: usize) -> (usize, Kind) {
    let Some(&b) = raw.get(i) else {
        return (1, Kind::Skip);
    };
    match b {
        ESC => (1, Kind::Esc),
        0x00..=0x1f | 0x7f => (1, Kind::Skip),
        0x20..=0x7e => (1, Kind::Text),
        0x80.. => match char_at(raw, i) {
            Some((c, n)) => {
                let code = u32::from(c);
                let kind = if (0x80..=0x9F).contains(&code) {
                    c1_kind(code)
                } else if c == char::REPLACEMENT_CHARACTER {
                    Kind::Lost
                } else if is_format(c) {
                    Kind::Skip
                } else {
                    Kind::Text
                };
                (n, kind)
            }
            // Not UTF-8: a raw 8-bit C1 byte acts as one, anything else
            // is skipped.
            None if (0x80..=0x9F).contains(&b) => (1, c1_kind(u32::from(b))),
            None => (1, Kind::Skip),
        },
    }
}

/// Where a match in progress is between two characters of the secret.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mode {
    /// Plain text (or right after a separator).
    Normal,
    /// Right after `ESC`.
    Esc,
    /// In `ESC` intermediates (`ESC (`).
    Inter,
    /// In a CSI's parameters and intermediates.
    Csi,
    /// In a string sequence's body.
    Str,
}

const MODES: usize = 5;

impl Mode {
    fn index(self) -> usize {
        match self {
            Mode::Normal => 0,
            Mode::Esc => 1,
            Mode::Inter => 2,
            Mode::Csi => 3,
            Mode::Str => 4,
        }
    }
}

/// One alive state: `k` bytes of the secret matched, in `mode`, started
/// at raw offset `start`.
#[derive(Debug, Clone, Copy)]
struct State {
    k: usize,
    mode: Mode,
    start: usize,
}

/// The next step's states, deduplicated by (k, mode) with the earliest
/// start kept (the widest span: the same future either way).
struct Next {
    states: Vec<State>,
    /// Per (k, mode): the step it was last added in, and where.
    slot: Vec<(u32, usize)>,
    step: u32,
}

impl Next {
    fn new(len: usize) -> Self {
        Self {
            states: Vec::new(),
            slot: vec![(u32::MAX, 0); (len + 1) * MODES],
            step: 0,
        }
    }

    fn begin(&mut self) {
        self.states.clear();
        self.step = self.step.wrapping_add(1);
    }

    /// Adds a state; one inside a sequence may also end there (`Normal`).
    fn add(&mut self, k: usize, mode: Mode, start: usize) {
        self.put(k, mode, start);
        if mode != Mode::Normal {
            self.put(k, Mode::Normal, start);
        }
    }

    fn put(&mut self, k: usize, mode: Mode, start: usize) {
        let idx = k * MODES + mode.index();
        let Some(slot) = self.slot.get_mut(idx) else {
            return;
        };
        if slot.0 == self.step {
            if let Some(s) = self.states.get_mut(slot.1) {
                s.start = s.start.min(start);
            }
        } else {
            *slot = (self.step, self.states.len());
            self.states.push(State { k, mode, start });
        }
    }
}

/// Runs the matcher for `secret` over `raw`: every match (raw start, raw
/// end), and the earliest start of a match still in progress at the end
/// with at least `min_tail` bytes of the secret (cut output).
fn scan(raw: &[u8], secret: &[u8], min_tail: usize) -> (Vec<(usize, usize)>, Option<usize>) {
    let m = secret.len();
    let mut found = Vec::new();
    if m == 0 {
        return (found, None);
    }
    let mut cur = Next::new(m);
    let mut next = Next::new(m);
    cur.begin();
    cur.put(0, Mode::Normal, 0);
    // The secret's first byte, for the plain-text fast path below.
    let first = secret[0];
    let mut i = 0;
    while i < raw.len() {
        // Fast path (QA-207): when the only live state is the base one (no
        // match in progress), every byte up to the next `first` can feed
        // only that `k == 0` state, which ignores separators — so skip
        // straight there instead of stepping the NFA over each byte. Keeps
        // plain output (the common case: no partial match) linear with a
        // SIMD scan. Separators still count once a match has begun, so this
        // never changes what is matched.
        if let [only] = cur.states.as_slice() {
            if only.k == 0 && only.mode == Mode::Normal {
                match memchr::memchr(first, raw.get(i..).unwrap_or_default()) {
                    Some(off) => {
                        i += off;
                        // The base state's start tracks the position.
                        if let Some(s) = cur.states.first_mut() {
                            s.start = i;
                        }
                    }
                    None => break,
                }
            }
        }
        #[cfg(test)]
        tests::count_unit();
        let (len, kind) = unit_at(raw, i);
        let unit = raw.get(i..i + len).unwrap_or_default();
        let byte = (len == 1).then(|| unit.first().copied()).flatten();
        next.begin();
        for s in &cur.states {
            let State { k, mode, start } = *s;
            match mode {
                Mode::Normal => {
                    if secret.get(k..k + len) == Some(unit) {
                        if k + len == m {
                            found.push((start, i + len));
                        } else {
                            next.add(k + len, Mode::Normal, start);
                        }
                    }
                    // Separators only count inside a secret.
                    if k > 0 {
                        match kind {
                            Kind::Text => {}
                            Kind::Skip => next.add(k, Mode::Normal, start),
                            Kind::Esc => next.add(k, Mode::Esc, start),
                            Kind::CsiIntro => next.add(k, Mode::Csi, start),
                            Kind::StrIntro => next.add(k, Mode::Str, start),
                            Kind::Lost => {
                                next.add(k, Mode::Csi, start);
                                next.add(k, Mode::Str, start);
                            }
                        }
                    }
                }
                Mode::Esc => match byte {
                    Some(b'[') => next.add(k, Mode::Csi, start),
                    Some(b']' | b'P' | b'_' | b'^' | b'X') => next.add(k, Mode::Str, start),
                    Some(0x20..=0x2f) => next.add(k, Mode::Inter, start),
                    Some(0x30..=0x7e) => next.add(k, Mode::Normal, start),
                    _ => {}
                },
                Mode::Inter => match byte {
                    Some(0x20..=0x2f) => next.add(k, Mode::Inter, start),
                    Some(0x30..=0x7e) => next.add(k, Mode::Normal, start),
                    _ => {}
                },
                Mode::Csi => match byte {
                    Some(0x20..=0x3f) => next.add(k, Mode::Csi, start),
                    Some(0x40..=0x7e) => next.add(k, Mode::Normal, start),
                    _ => {}
                },
                // A title or data string runs to its terminator; it never
                // spans lines, and ESC, CAN or SUB end it.
                Mode::Str => match byte {
                    Some(b'\n' | ESC | CAN | SUB) => {}
                    _ => next.add(k, Mode::Str, start),
                },
            }
        }
        i += len;
        next.put(0, Mode::Normal, i);
        std::mem::swap(&mut cur, &mut next);
    }
    let tail = cur
        .states
        .iter()
        .filter(|s| s.k >= min_tail && s.k > 0)
        .map(|s| s.start)
        .min();
    (found, tail)
}

/// A raw span to replace, and with what.
struct Span {
    start: usize,
    end: usize,
    /// Length of the secret it masks (the longest wins a merge).
    weight: usize,
    with: String,
}

/// Replaces every secret in `raw`, written in one piece or split by any
/// escape, control, format character or non-UTF-8 byte.
pub(crate) fn redact(raw: &[u8], redactions: &[Redaction]) -> Vec<u8> {
    let mut spans: Vec<Span> = Vec::new();
    for r in redactions.iter().filter(|r| !r.secret.is_empty()) {
        let n = r.secret.len();
        let (found, _) = scan(raw, r.secret.as_bytes(), usize::MAX);
        for (start, end) in found {
            spans.push(Span {
                start,
                end,
                weight: n,
                with: r.replacement(),
            });
        }
    }
    if spans.is_empty() {
        return raw.to_vec();
    }
    spans.sort_by_key(|s| (s.start, std::cmp::Reverse(s.end)));
    // Overlaps merge: the union goes, named by its longest secret.
    let mut merged: Vec<Span> = Vec::with_capacity(spans.len());
    for s in spans {
        match merged.last_mut() {
            Some(m) if s.start < m.end => {
                m.end = m.end.max(s.end);
                if s.weight > m.weight {
                    m.weight = s.weight;
                    m.with = s.with;
                }
            }
            _ => merged.push(s),
        }
    }
    let mut out = Vec::with_capacity(raw.len());
    let mut pos = 0;
    for s in merged {
        out.extend_from_slice(raw.get(pos..s.start).unwrap_or_default());
        out.extend_from_slice(s.with.as_bytes());
        pos = s.end;
    }
    out.extend_from_slice(raw.get(pos..).unwrap_or_default());
    out
}

/// `raw` cut at a size cap: when it ends in the first `min` or more bytes
/// of a secret (separators allowed between them, as in [`redact`]),
/// everything from that start on is replaced (the earliest such start).
pub(crate) fn redact_cut_tail(mut raw: Vec<u8>, redactions: &[Redaction], min: usize) -> Vec<u8> {
    let mut best: Option<(usize, String)> = None;
    for r in redactions.iter().filter(|r| !r.secret.is_empty()) {
        if let (_, Some(start)) = scan(&raw, r.secret.as_bytes(), min.max(1)) {
            if best.as_ref().is_none_or(|(s, _)| start < *s) {
                best = Some((start, r.replacement()));
            }
        }
    }
    if let Some((start, with)) = best {
        raw.truncate(start);
        raw.extend_from_slice(with.as_bytes());
    }
    raw
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    thread_local! {
        /// Units [`scan`] stepped the NFA over (one per non-skipped byte of
        /// output). The fast path keeps this near the count of the secret's
        /// first byte, not the output length (QA-207).
        static UNITS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    }

    /// Counts one unit stepped by [`scan`] (test instrumentation).
    pub(super) fn count_unit() {
        UNITS.with(|c| c.set(c.get() + 1));
    }

    /// Runs `f` and returns how many units [`scan`] stepped over.
    fn units_of(f: impl FnOnce()) -> usize {
        UNITS.with(|c| c.set(0));
        f();
        UNITS.with(|c| c.get())
    }

    fn secret() -> Vec<Redaction> {
        vec![Redaction {
            secret: "CaNaRy-Zx9-s3cr3t".into(),
            label: "alice-pw".into(),
        }]
    }

    const MASK: &str = "«cred:alice-pw»";

    /// QA-198 and QA-206: every case the QA runs found, masked whole.
    #[test]
    fn qa_198_and_206_splits_are_masked() {
        let mids: [&[u8]; 20] = [
            b"\x1b]0;x\x07",
            b"\x1bPq\x1b\\",
            b"\x1b(B",
            b"\0",
            b"\x08",
            "\u{9b}m".as_bytes(),
            "\u{200b}".as_bytes(),
            "\u{202e}".as_bytes(),
            b"\x1b[31m",
            b"\x1b_apc\x1b\\",
            "\u{9d}title\u{9c}".as_bytes(),
            "\u{feff}".as_bytes(),
            b"\x1b7",
            // QA-206: raw 8-bit C1 and a lone ESC.
            b"\x9b31m",
            b"\x9b",
            b"\x9d0;t\x9c",
            b"\x1b",
            b"\xff\xc3",
            b"\x1b[",
            "\u{fffd}31m".as_bytes(),
        ];
        for mid in mids {
            let mut raw = b"pw: CaNa".to_vec();
            raw.extend_from_slice(mid);
            raw.extend_from_slice(b"Ry-Zx9-s3cr3t ok");
            let out = redact(&raw, &secret());
            assert_eq!(out, format!("pw: {MASK} ok").as_bytes(), "{mid:?}");
        }
        // A lone ESC before every character.
        let raw: Vec<u8> = "CaNaRy-Zx9-s3cr3t".bytes().flat_map(|b| [ESC, b]).collect();
        assert_eq!(redact(&raw, &secret()), format!("\x1b{MASK}").as_bytes());
    }

    #[test]
    fn whole_secrets_and_ones_inside_payloads_are_masked() {
        let out = redact(b"\x1b]0;CaNaRy-Zx9-s3cr3t\x07 x", &secret());
        assert_eq!(out, format!("\x1b]0;{MASK}\x07 x").as_bytes());
        let out = redact(b"a CaNaRy-Zx9-s3cr3t b", &secret());
        assert_eq!(out, format!("a {MASK} b").as_bytes());
        // Nothing to mask: bytes unchanged, escapes kept.
        assert_eq!(redact(b"\x1b[1mok\x1b[0m", &secret()), b"\x1b[1mok\x1b[0m");
        // Text between characters is no separator.
        assert_eq!(
            redact(b"CaNa Ry-Zx9-s3cr3t", &secret()),
            b"CaNa Ry-Zx9-s3cr3t"
        );
    }

    #[test]
    fn unterminated_strings_still_match() {
        let out = redact(b"CaN\x1b]aRy-Zx9-s3cr3t", &secret());
        assert_eq!(out, MASK.as_bytes());
        // A title body ends at its line; the newline itself is a control.
        let out = redact(b"CaN\x1b]0;x\naRy-Zx9-s3cr3t", &secret());
        assert_eq!(out, MASK.as_bytes());
    }

    #[test]
    fn overlapping_secrets_merge_into_one_mask() {
        let r = vec![
            Redaction {
                secret: "bcdef".into(),
                label: "long".into(),
            },
            Redaction {
                secret: "abc".into(),
                label: "short".into(),
            },
        ];
        assert_eq!(redact(b"xabcdefy", &r), "x«cred:long»y".as_bytes());
    }

    #[test]
    fn a_cut_tail_split_by_escapes_is_masked() {
        let out = redact_cut_tail(b"pw: CaN\x1b]0;x\x07aR".to_vec(), &secret(), 3);
        assert_eq!(out, format!("pw: {MASK}").as_bytes());
        let out = redact_cut_tail(b"pw: Ca\x9b".to_vec(), &secret(), 3);
        assert_eq!(out, b"pw: Ca\x9b", "too short to be sure");
        let out = redact_cut_tail(b"pw: CaN\x1b".to_vec(), &secret(), 3);
        assert_eq!(out, format!("pw: {MASK}").as_bytes());
    }

    #[test]
    fn long_output_is_linear() {
        // 2 MB of near-misses with separators: one pass, no blow-up.
        let chunk = b"CaNa\x1b[31mRy-Zx9-s3cr3\x1b]0;";
        let raw: Vec<u8> = chunk.iter().copied().cycle().take(2 << 20).collect();
        let t = std::time::Instant::now();
        let _ = redact(&raw, &secret());
        assert!(t.elapsed() < std::time::Duration::from_secs(20));
    }

    /// QA-207: plain output with no secret costs no NFA work per byte — the
    /// fast path skips to the secret's first byte, so the matcher steps over
    /// a count tied to that byte's occurrences, not the output length. The
    /// 3x slowdown (one NFA step per byte) is gone; coverage is unchanged
    /// (the matched-secret cases below and the QA-198/206 suite still hold).
    #[test]
    fn plain_output_skips_the_nfa() {
        let s = secret();
        // 1 MiB of ordinary lines; the secret ("CaNaRy…") never appears and
        // neither does its first byte 'C'. Every byte is skipped: zero steps.
        let line = b"Nmap scan report for 10.0.0.1 (open, filtered)\n";
        let plain: Vec<u8> = line.iter().copied().cycle().take(1 << 20).collect();
        assert!(!plain.contains(&b'C'));
        let units = units_of(|| {
            let out = redact(&plain, &s);
            assert_eq!(out, plain, "nothing to mask, bytes unchanged");
        });
        assert_eq!(units, 0, "no NFA step for separator-free plain output");

        // The secret's first byte recurs but never completes: work scales
        // with those occurrences (a tiny constant each), not the 1 MiB size.
        let decoy = b"Connected to host; Content-Length: 42; Cache hit\n";
        let firsts = decoy.iter().filter(|&&b| b == b'C').count();
        let many: Vec<u8> = decoy.iter().copied().cycle().take(1 << 20).collect();
        let reps = many.len() / decoy.len();
        let units = units_of(|| {
            let _ = redact(&many, &s);
        });
        // A handful of near-miss steps per 'C', far below one per byte.
        assert!(
            units <= firsts * reps * 5,
            "{units} steps for {} first-byte hits",
            firsts * reps
        );
        assert!(
            units < many.len() / 2,
            "{units} steps for {} bytes",
            many.len()
        );
    }

    /// One thing a tool might print inside a secret.
    fn insertion() -> impl Strategy<Value = Vec<u8>> {
        let payload = "[ -~]{0,6}";
        let term = || prop::sample::select(vec!["\x07", "\x1b\\", "\u{9c}"]);
        prop_oneof![
            ("[0-9;?]{0,4}", "[@-~]").prop_map(|(p, f)| format!("\x1b[{p}{f}").into_bytes()),
            ("[0-9;]{0,3}", "[@-~]").prop_map(|(p, f)| format!("\u{9b}{p}{f}").into_bytes()),
            (
                prop::sample::select(vec!["]", "P", "_", "^", "X"]),
                payload,
                term(),
            )
                .prop_map(|(i, p, t)| format!("\x1b{i}{p}{t}").into_bytes()),
            (
                prop::sample::select(vec!['\u{90}', '\u{98}', '\u{9d}', '\u{9e}', '\u{9f}']),
                payload,
                term(),
            )
                .prop_map(|(i, p, t)| format!("{i}{p}{t}").into_bytes()),
            ("[ -/]{1,2}", "[0-~]").prop_map(|(m, f)| format!("\x1b{m}{f}").into_bytes()),
            // QA-206: a lone ESC, ESC and any printable character.
            Just(vec![ESC]),
            (0x20u8..0x7f).prop_map(|b| vec![ESC, b]),
            // Raw 8-bit C1 bytes (not UTF-8), alone or as introducers.
            (0x80u8..0xa0).prop_map(|b| vec![b]),
            ("[0-9;]{0,3}", "[@-~]").prop_map(|(p, f)| {
                let mut v = vec![0x9b];
                v.extend_from_slice(p.as_bytes());
                v.extend_from_slice(f.as_bytes());
                v
            }),
            (
                prop::sample::select(vec![0x90u8, 0x98, 0x9d, 0x9e, 0x9f]),
                payload
            )
                .prop_map(|(i, p)| {
                    let mut v = vec![i];
                    v.extend_from_slice(p.as_bytes());
                    v.push(0x9c);
                    v
                }),
            // Invalid UTF-8 (a cut lead is followed by a control, so the
            // next insertion cannot complete it into a real character).
            prop::sample::select(vec![
                vec![0xff],
                vec![0xc0],
                vec![0xc1, 0xbf],
                vec![0xc3, 0x01],
                vec![0xe2, 0x82, 0x07],
                vec![0xf0, 0x9f, 0x98, 0x00],
                vec![0xa0],
                vec![0xbf, 0xbf],
                vec![0xfe, 0xfe],
                vec![0xf5],
            ]),
            (0u8..0x20)
                .prop_filter("not ESC", |b| *b != ESC)
                .prop_map(|b| vec![b]),
            Just(vec![0x7f]),
            (0x80u32..0xa0).prop_map(|c| char::from_u32(c)
                .map(String::from)
                .unwrap_or_default()
                .into_bytes()),
            prop::sample::select(vec![
                '\u{ad}',
                '\u{61c}',
                '\u{180e}',
                '\u{200b}',
                '\u{200c}',
                '\u{200d}',
                '\u{200e}',
                '\u{200f}',
                '\u{202a}',
                '\u{202b}',
                '\u{202c}',
                '\u{202d}',
                '\u{202e}',
                '\u{2060}',
                '\u{2066}',
                '\u{2067}',
                '\u{2068}',
                '\u{2069}',
                '\u{feff}',
                '\u{e0001}',
                '\u{fffd}',
            ])
            .prop_map(|c| String::from(c).into_bytes()),
        ]
    }

    /// A secret with insertions between its characters, between text that
    /// shares no character with it: the bytes, the secret, and where each
    /// of its characters ends.
    fn spliced() -> impl Strategy<Value = (Vec<u8>, String, Vec<usize>, usize, usize)> {
        "[A-Za-z0-9!@#%-]{3,16}".prop_flat_map(|secret| {
            let gaps = secret.len() - 1;
            (
                Just(secret),
                prop::collection::vec(prop::collection::vec(insertion(), 0..3), gaps),
                "[ ~`{}|]{0,8}",
                "[ ~`{}|]{0,8}",
            )
                .prop_map(|(secret, ins, pre, post)| {
                    let mut text = pre.clone().into_bytes();
                    let mut ends = Vec::new();
                    for (k, c) in secret.bytes().enumerate() {
                        text.push(c);
                        ends.push(text.len());
                        if let Some(i) = ins.get(k) {
                            text.extend(i.concat());
                        }
                    }
                    let post_at = text.len();
                    text.extend_from_slice(post.as_bytes());
                    (text, secret, ends, pre.len(), post_at)
                })
        })
    }

    proptest! {
        /// Whatever is inserted between any characters of a secret, the
        /// span from its first to its last character is replaced whole
        /// and nothing else changes; cut anywhere, a start of three or
        /// more of its characters goes too.
        #[test]
        fn secrets_never_survive_anything_inserted(
            (text, secret, ends, pre, post_at) in spliced()
        ) {
            let r = vec![Redaction { secret: secret.clone(), label: "l".into() }];
            let mask = r[0].replacement();
            let head = |n: usize| text.get(..n).unwrap_or_default().to_vec();
            let mut want = head(pre);
            want.extend_from_slice(mask.as_bytes());
            want.extend_from_slice(text.get(post_at..).unwrap_or_default());
            let out = redact(&text, &r);
            prop_assert_eq!(&out, &want, "{:?}", String::from_utf8_lossy(&text));
            for cut in 1..text.len() {
                let part = head(cut);
                let matched = ends.iter().filter(|e| **e <= cut).count();
                if matched < 3 {
                    // Too little to be sure (an inserted sequence may
                    // itself look like a start): the text before stays.
                    let got = redact_cut_tail(redact(&part, &r), &r, 3);
                    prop_assert!(got.starts_with(&head(pre.min(cut))));
                    continue;
                }
                let got = redact_cut_tail(redact(&part, &r), &r, 3);
                let mut want = head(pre);
                want.extend_from_slice(mask.as_bytes());
                if matched == secret.len() {
                    want.extend_from_slice(text.get(post_at..cut).unwrap_or_default());
                    prop_assert_eq!(&got, &want, "cut {} of {:?}", cut, String::from_utf8_lossy(&text));
                } else {
                    // Every character so far is masked. (Printable bytes
                    // of an insertion may complete the secret early; what
                    // follows that is the insertion's own rest.)
                    prop_assert!(
                        got.starts_with(&want),
                        "cut {} of {:?}: {:?}", cut, String::from_utf8_lossy(&text),
                        String::from_utf8_lossy(&got)
                    );
                }
            }
        }
    }
}
