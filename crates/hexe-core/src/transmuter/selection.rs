//! Selection transforms (Q4 Cast Settings; built once so Cauldron N4
//! "Transform selection" reuses it): what a selected run of bytes decodes
//! to, layer by layer, how an edited decoded value is encoded back through
//! **the same layers**, and running a chain over a selection. Everything is
//! an adapter over Transmuter's [`Transform`] (no second codec) and bounded.
//!
//! Raw bytes stay authoritative: nothing here writes anywhere. A caller
//! (an editor host) replaces exactly the selected bytes with what
//! [`encode_back`] or [`transform_selection`] returns, through its own edit
//! path.
//!
//! # Layers
//!
//! [`Layers`] is the selection's smart-decode chain (outermost first), each
//! [`Layer`] with the decode that ran, its output and — when one exists —
//! the encoder that reproduces the layer's input **exactly** from its output
//! ([`inverse_of`]). A layer without an exact inverse (an uppercase-hex
//! input, a decompression, `+` for space) is *lossy*: [`encode_back`]
//! refuses through it rather than change bytes the user did not edit.

use super::{
    smart_decode, smart_decode_within, Base64Variant, Chain, ChainError, DecodeError,
    HtmlEncodeMode, Transform, UnicodeEscapeMode, UrlEncodeMode,
};

/// Largest selection decoded at all (C.8: `Too large to decode here`).
pub const MAX_INPUT: usize = 256 * 1024;
/// Most layers listed.
pub const MAX_LAYERS: usize = 8;
/// Largest output a listed layer may have; decoding stops before a layer
/// that would hold more.
pub const MAX_LAYER_OUTPUT: usize = 64 * 1024;
/// Largest decoded value offered to Edit decoded (`over 4 KiB · use
/// Transmuter`).
pub const MAX_EDIT: usize = 4 * 1024;
/// Largest result [`transform_selection`] produces.
pub const MAX_TRANSFORM_OUTPUT: usize = 16 * 1024 * 1024;

/// One decode layer of a selection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Layer {
    /// The decode that produced [`Self::output`] from the layer above.
    pub decode: Transform,
    /// What it produced.
    pub output: Vec<u8>,
    /// The encoder that turns `output` back into the layer's input byte for
    /// byte, if one exists ([`inverse_of`]); `None` = lossy.
    pub encode: Option<Transform>,
}

/// The decode layers of a selection, outermost first.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Layers {
    /// The selected bytes (as sent).
    pub input: Vec<u8>,
    /// The layers smart decode found (at most [`MAX_LAYERS`]).
    pub layers: Vec<Layer>,
}

/// The selection is over [`MAX_INPUT`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("selection is {0} bytes, over the decode limit")]
pub struct TooLarge(pub usize);

impl Layers {
    /// The layers of `input` by Transmuter's smart decode. May decompress
    /// (capped by the transforms themselves): run it off the UI thread, or
    /// use [`Self::quick`] there.
    pub fn decode(input: &[u8]) -> Result<Self, TooLarge> {
        if input.len() > MAX_INPUT {
            return Err(TooLarge(input.len()));
        }
        Ok(Self::from_steps(input, &smart_decode(input), None))
    }

    /// [`Self::decode`] for a UI thread: `None` when `input` is longer than
    /// `limit` or the guess would decompress anything (the caller then runs
    /// [`Self::decode`] on a worker).
    pub fn quick(input: &[u8], limit: usize) -> Option<Self> {
        if input.len() > limit.min(MAX_INPUT) {
            return None;
        }
        let steps = smart_decode_within(input, limit)?;
        if steps
            .iter()
            .any(|t| matches!(t, Transform::GzipDecode | Transform::DeflateDecode))
        {
            return None;
        }
        Some(Self::from_steps(input, &steps, None))
    }

    /// The layers of `input` for decodes `steps`, reusing `outputs` (a
    /// Transmuter job's per-step outputs) where given, else running them.
    /// Stops at the first failing step, at [`MAX_LAYERS`] and before a layer
    /// over [`MAX_LAYER_OUTPUT`]; never panics.
    pub fn from_steps(input: &[u8], steps: &[Transform], outputs: Option<&[Vec<u8>]>) -> Self {
        let mut layers: Vec<Layer> = Vec::new();
        for (i, step) in steps.iter().take(MAX_LAYERS).enumerate() {
            let above = layers.last().map_or(input, |l| l.output.as_slice());
            let output = match outputs.and_then(|o| o.get(i)) {
                Some(o) => o.clone(),
                None => match step.apply(above) {
                    Ok(o) => o,
                    Err(_) => break,
                },
            };
            if output.len() > MAX_LAYER_OUTPUT || output == above {
                break;
            }
            let encode = inverse_of(*step, above, &output);
            layers.push(Layer {
                decode: *step,
                output,
                encode,
            });
        }
        Self {
            input: input.to_vec(),
            layers,
        }
    }

    /// The decoded value at `depth` (0 = the first layer's output), if any.
    pub fn value(&self, depth: usize) -> Option<&[u8]> {
        self.layers.get(depth).map(|l| l.output.as_slice())
    }

    /// The deepest layer's index (the default target of Edit decoded).
    pub fn deepest(&self) -> Option<usize> {
        self.layers.len().checked_sub(1)
    }

    /// The first layer down to `depth` that cannot be encoded back exactly.
    pub fn lossy_at(&self, depth: usize) -> Option<&Layer> {
        self.layers
            .iter()
            .take(depth.saturating_add(1))
            .find(|l| l.encode.is_none())
    }
}

/// The encoder that reproduces `encoded` exactly from `decoded` (what
/// `decode` made of it), trying the variants of the matching encoder from
/// the most minimal up; `None` when none does (the layer is lossy).
pub fn inverse_of(decode: Transform, encoded: &[u8], decoded: &[u8]) -> Option<Transform> {
    candidates(decode)
        .into_iter()
        .find(|e| e.apply(decoded).is_ok_and(|out| out == encoded))
}

/// The encoders that may undo `decode`, in preference order.
fn candidates(decode: Transform) -> Vec<Transform> {
    use Transform as T;
    match decode {
        T::UrlDecode { form: false, .. } => [
            UrlEncodeMode::KeyChars,
            UrlEncodeMode::NonUnreserved,
            UrlEncodeMode::AllChars,
        ]
        .into_iter()
        .map(|mode| T::UrlEncode { mode })
        .collect(),
        T::Base64Decode => [
            Base64Variant::Standard,
            Base64Variant::StandardNoPad,
            Base64Variant::UrlSafe,
            Base64Variant::UrlSafeNoPad,
        ]
        .into_iter()
        .map(|variant| T::Base64Encode { variant })
        .collect(),
        T::Base32Decode => vec![T::Base32Encode],
        T::HexDecode => vec![T::HexEncode],
        T::HtmlDecode => [
            HtmlEncodeMode::KeyChars,
            HtmlEncodeMode::NonAscii,
            HtmlEncodeMode::AllChars,
        ]
        .into_iter()
        .map(|mode| T::HtmlEncode { mode })
        .collect(),
        T::UnicodeUnescape => [UnicodeEscapeMode::NonAscii, UnicodeEscapeMode::AllChars]
            .into_iter()
            .map(|mode| T::UnicodeEscape { mode })
            .collect(),
        // Form decoding (`+` for space), decompression, encoders and hashes
        // have no exact inverse here.
        _ => Vec::new(),
    }
}

/// Why [`encode_back`] refused.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum EncodeBackError {
    /// The selection has no layer at `depth`.
    #[error("nothing to decode")]
    NoLayer,
    /// A layer down to `depth` cannot be inverted exactly.
    #[error("can't encode back through {0}")]
    Lossy(Transform),
    /// The edited value is over [`MAX_EDIT`].
    #[error("decoded value is over 4 KiB")]
    TooLarge,
}

/// Encodes `value` — the edited decoded value at `depth` — back through the
/// inverse of every layer from `depth` up to the selection, innermost first.
/// The result replaces the selection; an unedited value gives the selection
/// back byte for byte.
pub fn encode_back(
    layers: &Layers,
    depth: usize,
    value: &[u8],
) -> Result<Vec<u8>, EncodeBackError> {
    if depth >= layers.layers.len() {
        return Err(EncodeBackError::NoLayer);
    }
    if value.len() > MAX_EDIT {
        return Err(EncodeBackError::TooLarge);
    }
    if let Some(l) = layers.lossy_at(depth) {
        return Err(EncodeBackError::Lossy(l.decode));
    }
    let mut out = value.to_vec();
    for layer in layers.layers.iter().take(depth.saturating_add(1)).rev() {
        // `lossy_at` above saw every one of these has an encoder.
        let Some(e) = layer.encode else {
            return Err(EncodeBackError::Lossy(layer.decode));
        };
        out = e
            .apply(&out)
            .map_err(|_| EncodeBackError::Lossy(layer.decode))?;
    }
    Ok(out)
}

/// Runs `chain` over a selection's bytes (Transmute…): the bytes that
/// replace the selection, or the failing step. A step whose output would
/// pass [`MAX_TRANSFORM_OUTPUT`] fails as too large before it is kept.
pub fn transform_selection(input: &[u8], chain: &Chain) -> Result<Vec<u8>, ChainError> {
    let mut current = input.to_vec();
    for (step, t) in chain.steps.iter().enumerate() {
        let out = t.apply(&current).map_err(|source| ChainError {
            step,
            transform: *t,
            source,
        })?;
        if out.len() > MAX_TRANSFORM_OUTPUT {
            return Err(ChainError {
                step,
                transform: *t,
                source: DecodeError::OutputTooLarge {
                    limit: MAX_TRANSFORM_OUTPUT as u64,
                },
            });
        }
        current = out;
    }
    Ok(current)
}

/// `bytes` made safe to show in at most `max_chars` characters: printable
/// UTF-8 as itself; controls, invalid bytes as `\xNN`; bidi, zero-width
/// and other invisible characters as `\u{XXXX}` (the editor's display
/// model); cut with `…`. Never panics, never reads past what it shows.
pub fn escape_display(bytes: &[u8], max_chars: usize) -> String {
    let mut out = String::new();
    let mut shown = 0usize;
    let mut push = |out: &mut String, s: &str, n: usize| -> bool {
        if shown.saturating_add(n) > max_chars {
            return false;
        }
        out.push_str(s);
        shown = shown.saturating_add(n);
        true
    };
    // At most four bytes per shown character are ever looked at.
    let cap = bytes
        .len()
        .min(max_chars.saturating_mul(4).saturating_add(4));
    let head = bytes.get(..cap).unwrap_or(bytes);
    let mut cut = cap < bytes.len();
    'outer: for chunk in head.utf8_chunks() {
        for c in chunk.valid().chars() {
            let ok = if c.is_control() {
                let e = format!("\\x{:02x}", u32::from(c) & 0xff);
                if u32::from(c) < 0x80 {
                    push(&mut out, &e, 4)
                } else {
                    let e = format!("\\u{{{:04x}}}", u32::from(c));
                    let n = e.chars().count();
                    push(&mut out, &e, n)
                }
            } else if crate::http::display::is_hidden_char(c) {
                let e = format!("\\u{{{:04x}}}", u32::from(c));
                let n = e.chars().count();
                push(&mut out, &e, n)
            } else {
                let mut b = [0u8; 4];
                push(&mut out, c.encode_utf8(&mut b), 1)
            };
            if !ok {
                cut = true;
                break 'outer;
            }
        }
        for b in chunk.invalid() {
            if !push(&mut out, &format!("\\x{b:02x}"), 4) {
                cut = true;
                break 'outer;
            }
        }
    }
    if cut {
        out.push('…');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn layers(s: &str) -> Layers {
        match Layers::decode(s.as_bytes()) {
            Ok(l) => l,
            Err(e) => panic!("{e}"),
        }
    }

    #[test]
    fn url_layer_decodes_and_encodes_back_exactly() {
        let l = layers("%3Cscript%3E");
        assert_eq!(l.layers.len(), 1);
        assert_eq!(l.value(0), Some(&b"<script>"[..]));
        assert_eq!(
            encode_back(&l, 0, b"<script>").as_deref(),
            Ok(&b"%3Cscript%3E"[..])
        );
        assert_eq!(encode_back(&l, 0, b"<b>").as_deref(), Ok(&b"%3Cb%3E"[..]));
    }

    #[test]
    fn base64_hex_html_round_trip() {
        // base64 of `{"role":"user"}` (text-like, so smart decode takes it).
        let b64 = "eyJyb2xlIjoidXNlciJ9";
        let l = layers(b64);
        assert_eq!(l.value(0), Some(&br#"{"role":"user"}"#[..]));
        assert_eq!(
            encode_back(&l, 0, br#"{"role":"user"}"#).as_deref(),
            Ok(b64.as_bytes())
        );
        let edited = match encode_back(&l, 0, br#"{"role":"admin"}"#) {
            Ok(e) => e,
            Err(e) => panic!("{e}"),
        };
        assert_eq!(
            Transform::Base64Decode.apply(&edited).as_deref(),
            Ok(&br#"{"role":"admin"}"#[..])
        );

        let hex = "3c7363726970743e";
        let l = layers(hex);
        assert_eq!(l.value(0), Some(&b"<script>"[..]));
        assert_eq!(encode_back(&l, 0, b"<b>").as_deref(), Ok(&b"3c623e"[..]));

        let html = "&lt;script&gt;";
        let l = layers(html);
        assert_eq!(l.value(0), Some(&b"<script>"[..]));
        assert_eq!(encode_back(&l, 0, b"<b>").as_deref(), Ok(&b"&lt;b&gt;"[..]));
    }

    #[test]
    fn nested_layers_encode_back_innermost_first() {
        // url(base64(`<script>alert</script>`)).
        let inner = Transform::Base64Encode {
            variant: Base64Variant::Standard,
        }
        .apply(b"<script>alert(1)</script>")
        .unwrap_or_default();
        let outer = Transform::UrlEncode {
            mode: UrlEncodeMode::AllChars,
        }
        .apply(&inner)
        .unwrap_or_default();
        let l = match Layers::decode(&outer) {
            Ok(l) => l,
            Err(e) => panic!("{e}"),
        };
        assert!(l.layers.len() >= 2, "{l:?}");
        let deepest = l.deepest().unwrap_or(0);
        assert_eq!(l.value(deepest), Some(&b"<script>alert(1)</script>"[..]));
        // Unchanged value: the selection back, byte for byte.
        assert_eq!(
            encode_back(&l, deepest, b"<script>alert(1)</script>").as_deref(),
            Ok(outer.as_slice())
        );
        let edited = match encode_back(&l, deepest, b"<b>bold</b>") {
            Ok(e) => e,
            Err(e) => panic!("{e}"),
        };
        let back = match Layers::decode(&edited) {
            Ok(l) => l,
            Err(e) => panic!("{e}"),
        };
        assert_eq!(
            back.value(back.deepest().unwrap_or(0)),
            Some(&b"<b>bold</b>"[..])
        );
    }

    #[test]
    fn a_lossy_layer_is_refused() {
        // Uppercase hex: the encoder writes lowercase, so it is not exact.
        let l = layers("3C7363726970743E");
        assert_eq!(l.value(0), Some(&b"<script>"[..]));
        assert_eq!(l.layers.first().and_then(|x| x.encode), None);
        assert_eq!(
            encode_back(&l, 0, b"<b>"),
            Err(EncodeBackError::Lossy(Transform::HexDecode))
        );
        // Lowercase percent-escapes: the encoder writes uppercase.
        let l = layers("%3cscript%3e");
        assert!(matches!(
            encode_back(&l, 0, b"<b>"),
            Err(EncodeBackError::Lossy(_))
        ));
    }

    #[test]
    fn nothing_to_decode_and_limits() {
        let l = layers("plain");
        assert!(l.layers.is_empty());
        assert_eq!(encode_back(&l, 0, b"x"), Err(EncodeBackError::NoLayer));
        let l = layers("%3Cx%3E");
        assert_eq!(
            encode_back(&l, 0, &vec![b'a'; MAX_EDIT + 1]),
            Err(EncodeBackError::TooLarge)
        );
        assert_eq!(
            Layers::decode(&vec![b'a'; MAX_INPUT + 1]),
            Err(TooLarge(MAX_INPUT + 1))
        );
        assert!(Layers::quick(&vec![b'a'; 5000], 4096).is_none());
        assert_eq!(
            Layers::quick(b"%3Cx%3E", 4096).map(|l| l.layers.len()),
            Some(1)
        );
    }

    #[test]
    fn quick_never_decompresses() {
        let gz = [
            0x1f, 0x8b, 0x08, 0, 0, 0, 0, 0, 0, 0x03, 0x03, 0, 0, 0, 0, 0, 0, 0, 0, 0,
        ];
        assert!(Layers::quick(&gz, 4096).is_none());
    }

    #[test]
    fn transform_selection_runs_the_chain_or_names_the_failing_step() {
        let chain = Chain::new(vec![
            Transform::UrlEncode {
                mode: UrlEncodeMode::AllChars,
            },
            Transform::HexDecode,
        ]);
        // `%3C` is not hex: step 2 fails.
        let err = transform_selection(b"<", &chain).err();
        assert_eq!(err.map(|e| e.step), Some(1));
        let ok = transform_selection(
            b"<b>",
            &Chain::new(vec![Transform::Base64Encode {
                variant: Base64Variant::Standard,
            }]),
        );
        assert_eq!(ok.as_deref(), Ok(&b"PGI+"[..]));
    }

    /// Q4 review: lossy or ambiguous encodings (non-canonical base64,
    /// mixed-case hex/percent escapes, `+` for space, partial encoding,
    /// invalid escapes) are refused, never normalised.
    #[test]
    fn ambiguous_encodings_are_refused_or_exact() {
        for s in [
            "YQ==",
            "YR==",
            "YQ",
            "Pz8_",
            "Pz8/",
            "3c3C3e",
            "%3c%3E",
            "a+b%20c",
            "a%3Cb<c",
            "%zz%3C",
            "%3C%",
            "&lt;&#60;&#x3c;",
            "\\u003c\\u003C",
        ] {
            let l = layers(s);
            for depth in 0..l.layers.len() {
                let v = l.value(depth).unwrap_or_default().to_vec();
                if let Ok(back) = encode_back(&l, depth, &v) {
                    assert_eq!(back, s.as_bytes(), "{s} at depth {depth}");
                }
            }
        }
    }

    proptest::proptest! {
        /// The invariant every apply rests on: encoding the *unedited*
        /// decoded value back through the layers gives the selection back
        /// byte for byte, or is refused.
        #[test]
        fn unedited_values_encode_back_exactly_or_refuse(
            raw in proptest::collection::vec(proptest::num::u8::ANY, 0..48),
            pick in 0usize..6,
        ) {
            let encoders = [
                Transform::UrlEncode { mode: UrlEncodeMode::AllChars },
                Transform::Base64Encode { variant: Base64Variant::UrlSafeNoPad },
                Transform::HexEncode,
                Transform::HtmlEncode { mode: HtmlEncodeMode::AllChars },
                Transform::UnicodeEscape { mode: UnicodeEscapeMode::AllChars },
                Transform::Base64Encode { variant: Base64Variant::Standard },
            ];
            let enc = encoders[pick];
            for input in [raw.clone(), enc.apply(&raw).unwrap_or_default()] {
                let Ok(l) = Layers::decode(&input) else { continue };
                for depth in 0..l.layers.len() {
                    let v = l.value(depth).unwrap_or_default().to_vec();
                    if let Ok(back) = encode_back(&l, depth, &v) {
                        proptest::prop_assert_eq!(&back, &input);
                    }
                }
            }
        }
    }

    #[test]
    fn escape_display_is_bounded_and_escapes_hostile_bytes() {
        assert_eq!(escape_display(b"<script>", 80), "<script>");
        assert_eq!(escape_display(b"a\x1b[31mb", 80), "a\\x1b[31mb");
        assert_eq!(escape_display(b"\xff\xfe", 80), "\\xff\\xfe");
        assert_eq!(escape_display("a\u{202e}b".as_bytes(), 80), "a\\u{202e}b");
        let huge = vec![b'x'; 10 * 1024 * 1024];
        let shown = escape_display(&huge, 20);
        assert_eq!(shown.chars().count(), 21);
        assert!(shown.ends_with('…'));
    }
}
