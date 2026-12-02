//! What Magic records about a piece of data (design §16): entropy, valid
//! UTF-8, the printable share, a language fit, the file type by its magic
//! bytes, and the score that ranks candidates.
//!
//! Pure functions of the bytes; no randomness, no clock. The letter
//! frequencies are published facts about each language (percent of letters
//! in ordinary text), written here, not taken from another tool's tables.

/// Letter frequencies a–z in percent of letters, per language.
type Freq = [f64; 26];

const ENGLISH: Freq = [
    8.17, 1.49, 2.78, 4.25, 12.70, 2.23, 2.02, 6.09, 6.97, 0.15, 0.77, 4.03, 2.41, 6.75, 7.51,
    1.93, 0.10, 5.99, 6.33, 9.06, 2.76, 0.98, 2.36, 0.15, 1.97, 0.07,
];
const GERMAN: Freq = [
    6.52, 1.89, 2.73, 5.08, 16.40, 1.66, 3.01, 4.58, 6.55, 0.27, 1.42, 3.44, 2.53, 9.78, 2.59,
    0.67, 0.02, 7.00, 7.27, 6.15, 4.17, 0.85, 1.92, 0.03, 0.04, 1.13,
];
const FRENCH: Freq = [
    7.64, 0.90, 3.26, 3.67, 14.72, 1.07, 0.87, 0.74, 7.53, 0.61, 0.07, 5.46, 2.97, 7.10, 5.80,
    2.52, 1.36, 6.69, 7.95, 7.24, 6.31, 1.84, 0.05, 0.43, 0.13, 0.33,
];
const SPANISH: Freq = [
    11.53, 2.22, 4.02, 5.01, 12.18, 0.69, 1.77, 0.70, 6.25, 0.49, 0.01, 4.97, 3.16, 6.71, 8.68,
    2.51, 0.88, 6.87, 7.98, 4.63, 2.93, 1.14, 0.02, 0.22, 1.01, 0.47,
];
const ITALIAN: Freq = [
    11.75, 0.93, 4.50, 3.74, 11.79, 1.15, 1.64, 0.64, 10.14, 0.01, 0.01, 6.51, 2.51, 6.88, 9.83,
    3.06, 0.51, 6.37, 4.98, 5.62, 3.01, 2.10, 0.03, 0.01, 0.02, 1.18,
];
const PORTUGUESE: Freq = [
    14.63, 1.04, 3.88, 4.99, 12.57, 1.02, 1.30, 0.78, 6.19, 0.40, 0.02, 2.78, 4.74, 4.45, 9.74,
    2.52, 1.20, 6.53, 6.81, 4.34, 3.64, 1.58, 0.04, 0.25, 0.01, 0.47,
];
const DUTCH: Freq = [
    7.49, 1.58, 1.24, 5.93, 18.91, 0.81, 3.40, 2.38, 6.50, 1.46, 2.25, 3.57, 2.21, 10.03, 6.06,
    1.57, 0.01, 6.41, 3.73, 6.79, 1.99, 2.85, 1.52, 0.04, 0.04, 1.39,
];

/// The languages compared without and with extensive language support.
const COMMON: &[(&str, &Freq)] = &[("English", &ENGLISH)];
const EXTENSIVE: &[(&str, &Freq)] = &[
    ("English", &ENGLISH),
    ("German", &GERMAN),
    ("French", &FRENCH),
    ("Spanish", &SPANISH),
    ("Italian", &ITALIAN),
    ("Portuguese", &PORTUGUESE),
    ("Dutch", &DUTCH),
];

/// Non-Latin scripts named by their code point ranges.
const SCRIPTS: &[(&str, u32, u32)] = &[
    ("Greek", 0x0370, 0x03ff),
    ("Cyrillic", 0x0400, 0x052f),
    ("Hebrew", 0x0590, 0x05ff),
    ("Arabic", 0x0600, 0x06ff),
    ("Devanagari", 0x0900, 0x097f),
    ("Thai", 0x0e00, 0x0e7f),
    ("Hangul", 0xac00, 0xd7af),
    ("Kana", 0x3040, 0x30ff),
    ("Han", 0x4e00, 0x9fff),
];

/// File types by their leading magic bytes: (name, offset, bytes).
const FILE_TYPES: &[(&str, usize, &[u8])] = &[
    ("gzip", 0, b"\x1f\x8b\x08"),
    ("zlib", 0, b"\x78\x9c"),
    ("zlib", 0, b"\x78\xda"),
    ("zlib", 0, b"\x78\x01"),
    ("DER", 0, b"\x30\x82"),
    ("bzip2", 0, b"BZh"),
    ("xz", 0, b"\xfd7zXZ\x00"),
    ("lz4", 0, b"\x04\x22\x4d\x18"),
    ("zip", 0, b"PK\x03\x04"),
    ("pdf", 0, b"%PDF-"),
    ("png", 0, b"\x89PNG\r\n\x1a\n"),
    ("jpeg", 0, b"\xff\xd8\xff"),
    ("gif", 0, b"GIF8"),
    ("elf", 0, b"\x7fELF"),
    ("pe", 0, b"MZ"),
    ("java class", 0, b"\xca\xfe\xba\xbe"),
    ("sqlite", 0, b"SQLite format 3\x00"),
    ("wasm", 0, b"\x00asm"),
    ("7z", 0, b"7z\xbc\xaf\x27\x1c"),
    ("rar", 0, b"Rar!\x1a\x07"),
];

/// The properties of one piece of data.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Props {
    /// Shannon entropy, bits per byte (0–8).
    pub entropy: f64,
    /// The whole data is valid UTF-8.
    pub utf8: bool,
    /// Share of printable characters (0–1).
    pub printable: f64,
    /// How much it reads like a language (0–1).
    pub fit: f64,
    /// The best-fitting language or script, when the fit is fair.
    pub language: Option<String>,
    /// The file type its first bytes name.
    pub file_type: Option<&'static str>,
}

/// Shannon entropy of `data` in bits per byte.
pub(super) fn entropy(data: &[u8]) -> f64 {
    if data.is_empty() {
        return 0.0;
    }
    let mut counts = [0u64; 256];
    for &b in data {
        counts[usize::from(b)] += 1;
    }
    let n = data.len() as f64;
    counts
        .iter()
        .filter(|&&c| c > 0)
        .map(|&c| {
            let p = c as f64 / n;
            -p * p.log2()
        })
        .sum()
}

/// The file type `data` starts with.
pub(super) fn file_type(data: &[u8]) -> Option<&'static str> {
    FILE_TYPES
        .iter()
        .find(|(_, at, magic)| data.get(*at..).is_some_and(|d| d.starts_with(magic)))
        .map(|(name, _, _)| *name)
}

/// Mean log-likelihood ratio of the letters against a uniform alphabet:
/// positive for text in the language, negative for random letters.
fn letter_affinity(counts: &[u64; 26], letters: u64, freq: &Freq) -> f64 {
    if letters == 0 {
        return f64::NEG_INFINITY;
    }
    let sum: f64 = counts
        .iter()
        .zip(freq)
        .map(|(&c, &f)| c as f64 * (26.0 * f.max(0.005) / 100.0).ln())
        .sum();
    sum / letters as f64
}

/// Records the properties of `data`.
pub(super) fn props(data: &[u8], extensive: bool) -> Props {
    let entropy = entropy(data);
    let text = std::str::from_utf8(data).ok();
    let utf8 = text.is_some() && !data.is_empty();
    // Printable share: characters of valid UTF-8 text that are not control
    // characters (tab and newlines count); bytes otherwise.
    let (printable, chars) = match text {
        Some(t) => {
            let mut ok = 0u64;
            let mut all = 0u64;
            for c in t.chars() {
                all += 1;
                if !c.is_control() || matches!(c, '\t' | '\n' | '\r') {
                    ok += 1;
                }
            }
            (ratio(ok, all), all)
        }
        None => {
            let ok = data
                .iter()
                .filter(|b| matches!(b, 0x20..=0x7e | b'\t' | b'\n' | b'\r'))
                .count() as u64;
            (ratio(ok, data.len() as u64), data.len() as u64)
        }
    };
    let (fit, language) = language(data, text, chars, extensive);
    Props {
        entropy,
        utf8,
        printable,
        fit,
        language,
        file_type: file_type(data),
    }
}

fn ratio(a: u64, b: u64) -> f64 {
    if b == 0 {
        0.0
    } else {
        a as f64 / b as f64
    }
}

/// How much `data` reads like a language (0–1) and which one.
fn language(data: &[u8], text: Option<&str>, chars: u64, extensive: bool) -> (f64, Option<String>) {
    if chars == 0 {
        return (0.0, None);
    }
    // A non-Latin script: most letters of valid UTF-8 text in one range.
    if let Some(t) = text {
        let mut per = [0u64; SCRIPTS.len()];
        let mut letters = 0u64;
        for c in t.chars().filter(|c| c.is_alphabetic()) {
            letters += 1;
            let cp = u32::from(c);
            if let Some(i) = SCRIPTS
                .iter()
                .position(|(_, lo, hi)| (*lo..=*hi).contains(&cp))
            {
                per[i] += 1;
            }
        }
        if let Some((i, &n)) = per
            .iter()
            .enumerate()
            .max_by_key(|(i, &n)| (n, usize::MAX - i))
        {
            if n >= 4 && ratio(n, letters) >= 0.6 {
                let share = ratio(letters + count_spaces(data), chars);
                let fit = (0.8 * share).min(1.0);
                return (fit, Some(format!("{} script", SCRIPTS[i].0)));
            }
        }
    }
    // Latin letters: affinity with each language's letter frequencies.
    let mut counts = [0u64; 26];
    let mut letters = 0u64;
    for &b in data {
        if b.is_ascii_alphabetic() {
            counts[usize::from(b.to_ascii_lowercase() - b'a')] += 1;
            letters += 1;
        }
    }
    if letters == 0 {
        return (0.0, None);
    }
    let spaces = count_spaces(data);
    let langs = if extensive { EXTENSIVE } else { COMMON };
    let (name, best) = langs
        .iter()
        .map(|(name, freq)| (*name, letter_affinity(&counts, letters, freq)))
        .fold(
            ("", f64::NEG_INFINITY),
            |acc, x| if x.1 > acc.1 { x } else { acc },
        );
    // English text scores about +0.6, random letters about -0.5.
    let fit = ((best + 0.5) / 1.1).clamp(0.0, 1.0) * plausibility(data, &counts, letters);
    // Words: spaces between them.
    let space_share = ratio(spaces, chars);
    let fit = if fit > 0.0 && (0.05..=0.35).contains(&space_share) && ratio(letters, chars) >= 0.5 {
        (fit + 0.2).min(1.0)
    } else {
        fit
    };
    // Weighted by how much of the data is letters and spaces, and by how
    // many letters there are to judge.
    let share = ratio(letters + spaces, chars).min(1.0);
    let confidence = (letters as f64 / 8.0).min(1.0);
    let fit = fit * share * confidence;
    let named = (fit >= 0.5).then(|| name.to_owned());
    (fit, named)
}

/// How much the letters look like prose rather than a crafted or encoded
/// run (QA TX-T17 #2), as a factor 0–1: enough distinct letters (not only
/// the hex digits a–f), no letter far above any language's most frequent,
/// a plausible share of vowels, and words: more than one run of letters,
/// of ordinary length.
fn plausibility(data: &[u8], counts: &[u64; 26], letters: u64) -> f64 {
    let distinct = counts.iter().filter(|&&c| c > 0).count();
    let hex_only = counts.iter().skip(6).all(|&c| c == 0);
    if distinct < 4 || hex_only || (letters >= 20 && distinct < 8) {
        return 0.0;
    }
    let mut f = 1.0;
    // No language has a letter above about 19 %; a short sample may.
    let top = ratio(counts.iter().copied().max().unwrap_or(0), letters);
    if top > 0.3 {
        f *= (0.3 / top).powi(2);
    }
    let vowels: u64 = [0usize, 4, 8, 14, 20, 24].iter().map(|&i| counts[i]).sum();
    if !(0.15..=0.65).contains(&ratio(vowels, letters)) {
        f *= 0.5;
    }
    // Words: runs of letters between whitespace or punctuation.
    let words = data
        .split(|b| !b.is_ascii_alphabetic())
        .filter(|w| !w.is_empty())
        .count() as u64;
    if words < 2 {
        f *= 0.4;
    } else if !(2.0..=12.0).contains(&(letters as f64 / words as f64)) {
        f *= 0.5;
    }
    f
}

fn count_spaces(data: &[u8]) -> u64 {
    data.iter().filter(|&&b| b == b' ').count() as u64
}

/// What ranks a candidate (design §16), times 100 as an integer so the
/// order is exact. `steps` is the recipe's length.
pub(super) fn score(p: &Props, steps: usize, useful: bool, crib: bool) -> i64 {
    let mut base = p.printable * 30.0 + if p.utf8 { 10.0 } else { 0.0 } + p.fit * 40.0;
    if p.file_type.is_some() {
        base = base.max(55.0);
    }
    if useful {
        base = base.max(60.0);
    }
    if crib {
        base += 100.0;
    }
    let s = base - 3.0 * steps as f64 - 2.0 * p.entropy;
    // Bounded inputs: the value is in a few hundreds.
    (s * 100.0).round() as i64
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn english_reads_as_english_and_base64_does_not() {
        let en = props(b"test string", false);
        let b64 = props(b"dGVzdCBzdHJpbmc=", false);
        assert!(en.fit > 0.8, "{en:?}");
        assert_eq!(en.language.as_deref(), Some("English"));
        assert!(b64.fit < 0.2, "{b64:?}");
        assert!(score(&en, 3, false, false) > score(&b64, 2, false, false));
    }

    #[test]
    fn entropy_and_file_types() {
        assert_eq!(entropy(b""), 0.0);
        assert_eq!(entropy(b"aaaa"), 0.0);
        assert!((entropy(&(0..=255u8).collect::<Vec<_>>()) - 8.0).abs() < 1e-9);
        assert_eq!(file_type(b"\x1f\x8b\x08\x00"), Some("gzip"));
        assert_eq!(file_type(b"\x89PNG\r\n\x1a\nxx"), Some("png"));
        assert_eq!(file_type(b"hello"), None);
        assert_eq!(file_type(b"\x78\x9c\x01"), Some("zlib"));
        assert_eq!(file_type(b"\x30\x82\x01\x2c"), Some("DER"));
    }

    #[test]
    fn scripts_are_named() {
        let ru = props("Быстрая коричневая лиса".as_bytes(), false);
        assert_eq!(ru.language.as_deref(), Some("Cyrillic script"));
        let yi = props("די שנעל ברוין פאָקס".as_bytes(), true);
        assert_eq!(yi.language.as_deref(), Some("Hebrew script"));
    }

    /// QA TX-T17 #2: crafted or encoded letter runs are not English.
    #[test]
    fn crafted_letter_runs_are_not_english() {
        for t in [
            "eeeeeeeeeeeeeeee",
            "deadbeefcafebabe",
            "deadbeef cafebabe f00dface",
            "etaoinshrdlucmfwypvbgkjqxz",
            "facade",
            "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
        ] {
            let p = props(t.as_bytes(), false);
            assert_eq!(p.language, None, "{t}: {p:?}");
            assert!(p.fit < 0.5, "{t}: {p:?}");
        }
        for t in [
            "test string",
            "the cat sat on the mat and then it went to sleep",
        ] {
            assert_eq!(
                props(t.as_bytes(), false).language.as_deref(),
                Some("English"),
                "{t}"
            );
        }
    }

    #[test]
    fn extensive_names_more_languages() {
        let de = b"der schnelle braune fuchs springt ueber den faulen hund und dann noch weiter";
        assert_eq!(props(de, true).language.as_deref(), Some("German"));
    }
}
