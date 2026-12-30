//! What a file handed to `Import scan…` is (L4, QA-191; L8): nmap XML,
//! grepable output or an ffuf JSON report, or one of the files people
//! pick by mistake (nmap's normal `-oN` output, other JSON, UTF-32 text),
//! so the refusal can say what to import instead; UTF-16 text from a
//! PowerShell `>` redirect is decoded first. Only the first
//! [`SNIFF_BYTES`] are looked at.

use super::model::ImportFormat;

/// Bytes [`sniff`] looks at.
pub const SNIFF_BYTES: usize = 64 * 1024;

/// A text file's encoding, from its byte-order mark or NUL pattern.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Encoding {
    /// UTF-8 (or ASCII, or anything else without a wide pattern).
    Utf8,
    /// UTF-16, little- or big-endian.
    Utf16 {
        /// Big-endian.
        big_endian: bool,
    },
    /// UTF-32 (refused).
    Utf32,
}

/// The encoding of `bytes` by BOM, else by the NULs around the first
/// ASCII character (`<\0` / `\0<` for UTF-16, `<\0\0\0` / `\0\0\0<` for
/// UTF-32) **and** a plausible text pattern over the first
/// [`WIDE_PROBE`] bytes ([`plausible_wide`]): a binary that happens to
/// start `00 01` (a TrueType font) is not UTF-16 (QA-205).
pub fn text_encoding(bytes: &[u8]) -> Encoding {
    let at = |i: usize| bytes.get(i).copied();
    match (at(0), at(1), at(2), at(3)) {
        (Some(0xFF), Some(0xFE), Some(0), Some(0)) | (Some(0), Some(0), Some(0xFE), Some(0xFF)) => {
            Encoding::Utf32
        }
        (Some(0xFF), Some(0xFE), ..) => Encoding::Utf16 { big_endian: false },
        (Some(0xFE), Some(0xFF), ..) => Encoding::Utf16 { big_endian: true },
        (Some(a), Some(0), Some(0), Some(0)) if a != 0 && plausible_wide(bytes, 4, false) => {
            Encoding::Utf32
        }
        (Some(0), Some(0), Some(0), Some(a)) if a != 0 && plausible_wide(bytes, 4, true) => {
            Encoding::Utf32
        }
        (Some(a), Some(0), ..) if a.is_ascii() && a != 0 && plausible_wide(bytes, 2, false) => {
            Encoding::Utf16 { big_endian: false }
        }
        (Some(0), Some(a), ..) if a.is_ascii() && a != 0 && plausible_wide(bytes, 2, true) => {
            Encoding::Utf16 { big_endian: true }
        }
        _ => Encoding::Utf8,
    }
}

/// Bytes [`plausible_wide`] looks at.
const WIDE_PROBE: usize = 1024;

/// Whether the first [`WIDE_PROBE`] bytes of `bytes` read as BOM-less
/// UTF-16/UTF-32 text in `width`-byte units: at least 3/4 of the units
/// fit in one byte (ASCII-heavy text, as a scan is, has every high byte
/// zero) and at least 9/10 are printable or `\t`/`\n`/`\r` (no C0/C1
/// control, no NUL). A trailing partial unit is ignored.
fn plausible_wide(bytes: &[u8], width: usize, big_endian: bool) -> bool {
    let head = bytes.get(..WIDE_PROBE).unwrap_or(bytes);
    let mut units = 0usize;
    let mut narrow = 0usize;
    let mut printable = 0usize;
    for unit in head.chunks_exact(width) {
        let fold = |acc: u32, b: &u8| (acc << 8) | u32::from(*b);
        let v = if big_endian {
            unit.iter().fold(0, fold)
        } else {
            unit.iter().rev().fold(0, fold)
        };
        units += 1;
        if v < 0x100 {
            narrow += 1;
        }
        let control = v < 0x20 && !matches!(v, 0x09 | 0x0A | 0x0D) || (0x7F..=0x9F).contains(&v);
        if !control {
            printable += 1;
        }
    }
    units > 0 && narrow * 4 >= units * 3 && printable * 10 >= units * 9
}

/// `bytes` as UTF-16 decoded to a `String` (BOM dropped, unpaired
/// surrogates as U+FFFD); `None` for an odd length.
pub fn decode_utf16(bytes: &[u8], big_endian: bool) -> Option<String> {
    let (pairs, rest) = bytes.as_chunks::<2>();
    if !rest.is_empty() {
        return None;
    }
    let units = pairs.iter().map(|p| {
        if big_endian {
            u16::from_be_bytes(*p)
        } else {
            u16::from_le_bytes(*p)
        }
    });
    let text: String = char::decode_utf16(units)
        .map(|c| c.unwrap_or(char::REPLACEMENT_CHARACTER))
        .collect();
    Some(text.strip_prefix('\u{feff}').unwrap_or(&text).to_owned())
}

/// What a file looks like.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sniffed {
    /// Something the import reads.
    Scan(ImportFormat),
    /// nmap's normal output (`-oN`, `.nmap`, or the console's).
    NmapNormal,
    /// An OpenAPI or Swagger description: a file for the other import
    /// (OPENAPI, [`crate::apispec`]).
    ApiDescription,
    /// Some other JSON document.
    Json,
    /// UTF-32 text.
    Utf32,
    /// No bytes, or only white space.
    Empty,
    /// Not text (NULs or control bytes).
    Binary,
    /// Text we do not recognise.
    Unknown,
}

impl Sniffed {
    /// Why the import refuses it and what to import instead (`None` for
    /// [`Self::Scan`]).
    pub fn advice(self) -> Option<&'static str> {
        Some(match self {
            Self::Scan(_) => return None,
            Self::NmapNormal => {
                "this is nmap's normal output · import the .xml (-oX/-oA) or the .gnmap (-oG)"
            }
            Self::ApiDescription => {
                "this is an API description · Import API description… in the Map reads it"
            }
            Self::Json => {
                "this is a JSON file · hexe reads ffuf's JSON report (-of json), nmap XML (-oX) or grepable (-oG) output"
            }
            Self::Utf32 => "this is UTF-32 text · save the scan as UTF-8 or re-run nmap with -oX",
            Self::Empty => "the file is empty · nmap writes the XML when the scan ends",
            Self::Binary => {
                "this is not a text file · import nmap XML (-oX), grepable (-oG) or ffuf JSON (-of json)"
            }
            Self::Unknown => {
                "not a scan file · hexe reads nmap XML (-oX), grepable (-oG) or ffuf JSON (-of json)"
            }
        })
    }
}

/// What `bytes` look like (UTF-16 is decoded first; see
/// [`text_encoding`]).
pub fn sniff(bytes: &[u8]) -> Sniffed {
    let head = bytes.get(..SNIFF_BYTES).unwrap_or(bytes);
    match text_encoding(head) {
        Encoding::Utf32 => return Sniffed::Utf32,
        Encoding::Utf16 { big_endian } => {
            // An odd cut at SNIFF_BYTES: drop the last byte.
            let even = head.get(..head.len() & !1).unwrap_or_default();
            return match decode_utf16(even, big_endian) {
                Some(text) => sniff_text(text.as_bytes()),
                None => Sniffed::Binary,
            };
        }
        Encoding::Utf8 => {}
    }
    sniff_text(head)
}

fn sniff_text(head: &[u8]) -> Sniffed {
    let head = head.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(head);
    let Some(start) = head.iter().position(|b| !b.is_ascii_whitespace()) else {
        return Sniffed::Empty;
    };
    let rest = head.get(start..).unwrap_or_default();
    if rest.starts_with(b"<") {
        return Sniffed::Scan(ImportFormat::NmapXml);
    }
    let has = |needle: &[u8]| rest.windows(needle.len()).any(|w| w == needle);
    if rest.starts_with(b"{") || rest.starts_with(b"[") {
        return if has(b"\"commandline\"") && has(b"\"results\"") {
            Sniffed::Scan(ImportFormat::FfufJson)
        } else if (has(b"\"openapi\"") || has(b"\"swagger\"")) && has(b"\"info\"") {
            Sniffed::ApiDescription
        } else {
            Sniffed::Json
        };
    }
    let key = |k: &[u8]| {
        rest.split(|b| *b == b'\n')
            .any(|l| l.strip_prefix(k).is_some_and(|l| l.starts_with(b":")))
    };
    if key(b"openapi") || key(b"swagger") {
        return Sniffed::ApiDescription;
    }
    // Normal output names each host on its own line; grepable output never
    // does (both start with the same `# Nmap … scan initiated` comment).
    let normal = has(b"Nmap scan report for ") || rest.starts_with(b"Starting Nmap ");
    if normal && !has(b"\nHost: ") {
        return Sniffed::NmapNormal;
    }
    // QA L4 Q3: normal output with no host up has no `Nmap scan report`
    // line either. Without gnmap's `Host:` lines, a `# Nmap … scan
    // initiated` file is normal output if it has a line that is not a
    // comment (`Note: Host seems down…`) or its command wrote -oN.
    if rest.starts_with(b"# Nmap") && !has(b"\nHost: ") {
        let first = rest.split(|b| *b == b'\n').next().unwrap_or_default();
        let wrote = |flag: &[u8]| first.windows(flag.len()).any(|w| w == flag);
        let body = rest
            .split(|b| *b == b'\n')
            .any(|l| !l.trim_ascii().is_empty() && !l.starts_with(b"#"));
        let grepable = wrote(b" -oG") || wrote(b" -oA");
        if body || (wrote(b" -oN") && !grepable) {
            return Sniffed::NmapNormal;
        }
    }
    if rest.starts_with(b"# Nmap") || rest.starts_with(b"Host: ") {
        return Sniffed::Scan(ImportFormat::Gnmap);
    }
    let control = rest
        .iter()
        .filter(|b| b.is_ascii_control() && !matches!(b, b'\n' | b'\r' | b'\t' | 0x0C))
        .count();
    if control > 0 && control * 100 >= rest.len().min(4096) {
        return Sniffed::Binary;
    }
    if rest.contains(&0) {
        return Sniffed::Binary;
    }
    Sniffed::Unknown
}

#[cfg(test)]
mod tests {
    use super::*;

    fn utf16(text: &str, big_endian: bool, bom: bool) -> Vec<u8> {
        let mut out = Vec::new();
        let units = bom.then_some(0xFEFF).into_iter().chain(text.encode_utf16());
        for u in units {
            out.extend(if big_endian {
                u.to_be_bytes()
            } else {
                u.to_le_bytes()
            });
        }
        out
    }

    /// QA-191: each wrong file is told apart, with advice.
    #[test]
    fn wrong_files_are_recognised() {
        let normal = b"# Nmap 7.94 scan initiated Sun Nov  1 10:00:00 2026 as: nmap -oN x 192.0.2.10\nNmap scan report for 192.0.2.10\nHost is up (0.00s latency).\nPORT   STATE SERVICE\n22/tcp open  ssh\n";
        assert_eq!(sniff(normal), Sniffed::NmapNormal);
        let console =
            b"Starting Nmap 7.94 ( https://nmap.org ) at 2026-11-01\nNmap scan report for x\n";
        assert_eq!(sniff(console), Sniffed::NmapNormal);
        let gnmap = b"# Nmap 7.94 scan initiated x as: nmap -oG - 192.0.2.10\nHost: 192.0.2.10 ()\tStatus: Up\n";
        assert_eq!(sniff(gnmap), Sniffed::Scan(ImportFormat::Gnmap));
        // QA L4 Q3: no host up. Normal output (a note, or -oN) is still
        // told apart; an empty grepable file still imports.
        let down = b"# Nmap 7.94 scan initiated x as: nmap -oN x 192.0.2.10\nNote: Host seems down. If it is really up, but blocking our ping probes, try -Pn\n# Nmap done at x -- 1 IP address (0 hosts up) scanned in 3.04 seconds\n";
        assert_eq!(sniff(down), Sniffed::NmapNormal);
        let quiet = b"# Nmap 7.94 scan initiated x as: nmap -oN x 192.0.2.10\n# Nmap done at x -- 1 IP address (0 hosts up) scanned in 3.04 seconds\n";
        assert_eq!(sniff(quiet), Sniffed::NmapNormal);
        let empty_g = b"# Nmap 7.94 scan initiated x as: nmap -oG x 192.0.2.10\n# Nmap done at x -- 1 IP address (0 hosts up) scanned in 3.04 seconds\n";
        assert_eq!(sniff(empty_g), Sniffed::Scan(ImportFormat::Gnmap));
        let ffuf = br#"{"commandline":"ffuf -u http://x/FUZZ","time":"t","results":[]}"#;
        assert_eq!(sniff(ffuf), Sniffed::Scan(ImportFormat::FfufJson));
        assert_eq!(sniff(b"  {\"a\": 1}"), Sniffed::Json);
        assert_eq!(
            sniff(br#"{"openapi":"3.0.0","info":{}}"#),
            Sniffed::ApiDescription
        );
        assert_eq!(
            sniff(b"# comment\nswagger: '2.0'\n"),
            Sniffed::ApiDescription
        );
        assert_eq!(sniff(b""), Sniffed::Empty);
        assert_eq!(sniff(b" \n\t"), Sniffed::Empty);
        assert_eq!(sniff(b"hello world\n"), Sniffed::Unknown);
        assert_eq!(sniff(b"\x7fELF\x02\x01\x01\0\0\0\0"), Sniffed::Binary);
        assert_eq!(
            sniff(b"\xEF\xBB\xBF<?xml version=\"1.0\"?>"),
            Sniffed::Scan(ImportFormat::NmapXml)
        );
        for s in [
            Sniffed::NmapNormal,
            Sniffed::Json,
            Sniffed::Utf32,
            Sniffed::Empty,
            Sniffed::Binary,
            Sniffed::Unknown,
        ] {
            assert!(s.advice().is_some(), "{s:?}");
        }
        assert!(Sniffed::NmapNormal
            .advice()
            .is_some_and(|a| a.contains("-oX")));
    }

    /// L8: the sniff's order. Markup is XML whatever it mentions; a JSON
    /// document is ffuf's only with both `commandline` and `results`; a
    /// grepable or normal file that quotes ffuf stays what it is; UTF-16
    /// ffuf JSON is ffuf JSON.
    #[test]
    fn sniff_order_is_stable() {
        let xml = br#"<?xml version="1.0"?><nmaprun args="ffuf &quot;commandline&quot; &quot;results&quot;"/>"#;
        assert_eq!(sniff(xml), Sniffed::Scan(ImportFormat::NmapXml));
        let ffuf = r#"  {"commandline":"ffuf","results":[{"url":"http://a/"}]}"#;
        assert_eq!(
            sniff(ffuf.as_bytes()),
            Sniffed::Scan(ImportFormat::FfufJson)
        );
        assert_eq!(
            sniff(br#"[{"commandline":"x","results":[]}]"#),
            Sniffed::Scan(ImportFormat::FfufJson),
            "an array holding one still names both keys"
        );
        assert_eq!(sniff(br#"{"results":[]}"#), Sniffed::Json);
        assert_eq!(sniff(br#"{"commandline":"ffuf"}"#), Sniffed::Json);
        let gnmap = b"# Nmap 7.94 scan initiated x as: nmap -oG - \"commandline\" \"results\"\nHost: 192.0.2.10 ()\tStatus: Up\n";
        assert_eq!(sniff(gnmap), Sniffed::Scan(ImportFormat::Gnmap));
        for (be, bom) in [(false, true), (true, false)] {
            assert_eq!(
                sniff(&utf16(ffuf, be, bom)),
                Sniffed::Scan(ImportFormat::FfufJson),
                "{be} {bom}"
            );
        }
        // Past SNIFF_BYTES of leading white space: nothing to go on.
        let mut far = vec![b' '; SNIFF_BYTES];
        far.extend_from_slice(ffuf.as_bytes());
        assert_eq!(sniff(&far), Sniffed::Empty);
    }

    /// QA-191: UTF-16 (either order, with or without BOM) is decoded.
    #[test]
    fn utf16_is_decoded() {
        let xml = "<?xml version=\"1.0\" encoding=\"UTF-16\"?><nmaprun/>";
        for (be, bom) in [(false, true), (true, true), (false, false), (true, false)] {
            let bytes = utf16(xml, be, bom);
            assert_eq!(
                text_encoding(&bytes),
                Encoding::Utf16 { big_endian: be },
                "{be} {bom}"
            );
            assert_eq!(decode_utf16(&bytes, be).as_deref(), Some(xml));
            assert_eq!(sniff(&bytes), Sniffed::Scan(ImportFormat::NmapXml));
        }
        assert_eq!(decode_utf16(b"<\0x", false), None, "odd length");
        let lone = [0x00, 0xD8, b'a', 0];
        assert_eq!(decode_utf16(&lone, false).as_deref(), Some("\u{fffd}a"));
        assert_eq!(text_encoding(b"<\0\0\0"), Encoding::Utf32);
        assert_eq!(text_encoding(b"\xFF\xFE\0\0<\0\0\0"), Encoding::Utf32);
        assert_eq!(sniff(b"\0\0\0<"), Sniffed::Utf32);
        assert_eq!(text_encoding(b"<nmaprun>"), Encoding::Utf8);
    }

    /// QA-205: a binary that starts like BOM-less UTF-16 or UTF-32 (a
    /// TrueType font, `00 01 00 00`) is not text; real wide text still is.
    #[test]
    fn binaries_are_not_taken_for_wide_text() {
        let ttf: Vec<u8> = [
            0x00, 0x01, 0x00, 0x00, 0x00, 0x0C, 0x00, 0x80, 0x00, 0x03, 0x00, 0x40, b'O', b'S',
            b'/', b'2', 0x8A, 0x1B, 0x5C, 0x7E, 0x00, 0x00, 0x01, 0x48,
        ]
        .into_iter()
        .chain((0u8..=255).cycle().take(2000))
        .collect();
        assert_eq!(text_encoding(&ttf), Encoding::Utf8);
        assert_eq!(sniff(&ttf), Sniffed::Binary);
        let counting: Vec<u8> = (0u8..=255).cycle().take(600).collect();
        assert_eq!(sniff(&counting), Sniffed::Binary);
        let le = [0x41, 0x00, 0x01, 0x02, 0x03, 0x04, 0x05, 0x06, 0xFF, 0xEE];
        assert_eq!(text_encoding(&le), Encoding::Utf8);
        let le32 = [
            0x01, 0x00, 0x00, 0x00, 0x02, 0x00, 0x00, 0x00, 0x03, 0, 0, 0,
        ];
        assert_eq!(text_encoding(&le32), Encoding::Utf8);
        // Wide text with some non-ASCII and line breaks still decodes.
        let text = "<?xml version=\"1.0\"?>\r\n<nmaprun args=\"nmap é ü\">\n\t<host/>\n";
        for be in [false, true] {
            assert_eq!(
                text_encoding(&utf16(text, be, false)),
                Encoding::Utf16 { big_endian: be }
            );
        }
        assert_eq!(text_encoding(b"<\0"), Encoding::Utf16 { big_endian: false });
    }

    proptest::proptest! {
        #[test]
        fn hostile_bytes_never_panic(
            head in proptest::sample::select(vec![
                &b""[..], b"\xFF\xFE", b"\xFE\xFF", b"<\0", b"\0<", b"\xEF\xBB\xBF", b"# Nmap ",
                b"Host: ", b"{",
            ]),
            bytes in proptest::collection::vec(proptest::prelude::any::<u8>(), 0..512),
        ) {
            let doc = [head, bytes.as_slice()].concat();
            let _ = sniff(&doc).advice();
            let _ = decode_utf16(&doc, true);
            let _ = decode_utf16(&doc, false);
        }

        #[test]
        fn utf16_text_round_trips(
            text in "\\PC{0,64}",
            big_endian in proptest::prelude::any::<bool>(),
            bom in proptest::prelude::any::<bool>(),
        ) {
            let bytes = utf16(&text, big_endian, bom);
            proptest::prop_assert_eq!(decode_utf16(&bytes, big_endian), Some(text));
        }
    }
}
