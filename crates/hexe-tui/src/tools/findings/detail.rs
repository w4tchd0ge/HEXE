//! The detail pane's model (`docs/ux/findings.md` §5): which rows a
//! finding shows, and the pure parsers and steppers its edits use. Nothing
//! here touches the engine; every edit is validated locally first so a
//! save the store would refuse is never sent.

use std::collections::BTreeSet;

use hexe_core::findings::cvss::{MetricDef, MetricGroup, METRICS};
use hexe_core::findings::{Asset, Cvss4, CvssError, FindingDraft, Reference, Severity, Status};

/// A Markdown text field.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TextField {
    /// What the vulnerability is.
    Description,
    /// What it means for the target.
    Risk,
    /// How to fix it.
    Remediation,
}

impl TextField {
    /// Every text field, in display order.
    pub const ALL: [TextField; 3] = [Self::Description, Self::Risk, Self::Remediation];

    /// Label (`Description`).
    pub const fn label(self) -> &'static str {
        match self {
            Self::Description => "Description",
            Self::Risk => "Risk",
            Self::Remediation => "Remediation",
        }
    }

    /// The field's text in `d`.
    pub fn get(self, d: &FindingDraft) -> &str {
        match self {
            Self::Description => &d.description,
            Self::Risk => &d.risk,
            Self::Remediation => &d.remediation,
        }
    }

    /// Replaces the field's text in `d`.
    pub fn set(self, d: &mut FindingDraft, text: String) {
        match self {
            Self::Description => d.description = text,
            Self::Risk => d.risk = text,
            Self::Remediation => d.remediation = text,
        }
    }
}

/// One selectable detail row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Row {
    /// The version-conflict notice.
    Notice,
    /// Duplicate hint `i` (one of the first [`SHOWN_HINTS`]).
    Duplicate(usize),
    /// `+ n more possible duplicates`: lists the rest (QA-131).
    MoreDuplicates,
    /// The title.
    Title,
    /// Status chips.
    Status,
    /// Severity chips.
    Severity,
    /// The CVSS vector and score.
    Cvss,
    /// A CVSS metric picker (catalogue index).
    Metric(usize),
    /// Shows or hides the optional metric groups.
    MoreMetrics,
    /// Asset `i`.
    Asset(usize),
    /// Adds an asset.
    AddAsset,
    /// Reference `i`.
    Reference(usize),
    /// Adds a reference.
    AddReference,
    /// The tags.
    Tags,
    /// A Markdown field.
    Text(TextField),
    /// Evidence item `i`.
    Evidence(usize),
}

/// Duplicate hints shown as rows; more collapse into one
/// [`Row::MoreDuplicates`] row so Title stays in view (QA-131).
pub const SHOWN_HINTS: usize = 3;

/// What decides the rows besides the draft.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Shape {
    /// Evidence items.
    pub evidence: usize,
    /// Duplicate hints held (rows for the first [`SHOWN_HINTS`]).
    pub hints: usize,
    /// A version notice is shown.
    pub notice: bool,
    /// The CVSS pickers are open.
    pub cvss_open: bool,
    /// The optional metric groups are shown.
    pub cvss_more: bool,
    /// A vector is being previewed, not set (UX-01-04: opening the CVSS
    /// editor on a finding with none writes nothing until a pick).
    pub cvss_preview: bool,
}

/// The rows of `d`, top to bottom.
pub fn rows(d: &FindingDraft, shape: Shape) -> Vec<Row> {
    let mut v = Vec::with_capacity(24 + d.assets.len() + d.references.len() + shape.evidence);
    if shape.notice {
        v.push(Row::Notice);
    }
    v.extend((0..shape.hints.min(SHOWN_HINTS)).map(Row::Duplicate));
    if shape.hints > SHOWN_HINTS {
        v.push(Row::MoreDuplicates);
    }
    v.extend([Row::Title, Row::Status, Row::Severity, Row::Cvss]);
    if shape.cvss_open && (d.cvss.is_some() || shape.cvss_preview) {
        v.extend(
            METRICS
                .iter()
                .enumerate()
                .filter(|(_, m)| matches!(m.group, MetricGroup::Base | MetricGroup::Threat))
                .map(|(i, _)| Row::Metric(i)),
        );
        v.push(Row::MoreMetrics);
        if shape.cvss_more {
            v.extend(
                METRICS
                    .iter()
                    .enumerate()
                    .filter(|(_, m)| {
                        matches!(
                            m.group,
                            MetricGroup::Environmental | MetricGroup::Supplemental
                        )
                    })
                    .map(|(i, _)| Row::Metric(i)),
            );
        }
    }
    v.extend((0..d.assets.len()).map(Row::Asset));
    v.push(Row::AddAsset);
    v.extend((0..d.references.len()).map(Row::Reference));
    v.push(Row::AddReference);
    v.push(Row::Tags);
    v.extend(TextField::ALL.map(Row::Text));
    v.extend((0..shape.evidence).map(Row::Evidence));
    v
}

/// The vector a new assessment starts from: every base metric at its
/// least severe value (score 0.0), so nothing is claimed until picked.
pub const ZERO_VECTOR: &str = "CVSS:4.0/AV:N/AC:L/AT:N/PR:N/UI:N/VC:N/VI:N/VA:N/SC:N/SI:N/SA:N";

/// The catalogue entry at `index`.
pub fn metric_def(index: usize) -> Option<&'static MetricDef> {
    METRICS.get(index)
}

/// Index of `cvss`'s value for `def` in `def.values` (an optional metric
/// that is not set is its `X`, the first value).
pub fn value_index(cvss: &Cvss4, def: &MetricDef) -> usize {
    let v = cvss.metric(def.key).unwrap_or("X");
    def.values.iter().position(|(k, _)| *k == v).unwrap_or(0)
}

/// `cvss` with metric `index` moved `delta` values along the catalogue
/// (clamped at the ends).
pub fn step_metric(cvss: &Cvss4, index: usize, delta: i32) -> Result<Cvss4, CvssError> {
    let Some(def) = metric_def(index) else {
        return Err(CvssError::UnknownMetric(String::new()));
    };
    let at = value_index(cvss, def);
    let last = def.values.len().saturating_sub(1);
    let next = if delta < 0 {
        at.saturating_sub(1)
    } else {
        (at + 1).min(last)
    };
    set_metric(cvss, index, next)
}

/// `cvss` with metric `index` set to its value `value` (indices into the
/// catalogue).
pub fn set_metric(cvss: &Cvss4, index: usize, value: usize) -> Result<Cvss4, CvssError> {
    let Some(def) = metric_def(index) else {
        return Err(CvssError::UnknownMetric(String::new()));
    };
    let Some((v, _)) = def.values.get(value) else {
        return Err(CvssError::UnknownMetric(String::new()));
    };
    cvss.with_metric(def.key, v)
}

/// The status `delta` steps from `s` (clamped).
pub fn step_status(s: Status, delta: i32) -> Status {
    step(&Status::ALL, s, delta)
}

/// The severity `delta` steps from `s` (clamped; least severe first).
pub fn step_severity(s: Severity, delta: i32) -> Severity {
    step(&Severity::ALL, s, delta)
}

fn step<T: Copy + PartialEq>(all: &[T], at: T, delta: i32) -> T {
    let i = all.iter().position(|x| *x == at).unwrap_or(0);
    let j = if delta < 0 {
        i.saturating_sub(1)
    } else {
        (i + 1).min(all.len().saturating_sub(1))
    };
    all.get(j).copied().unwrap_or(at)
}

/// Why asset input was refused.
pub const BAD_ASSET: &str = "Not a URL or host · e.g. https://shop.test/a id";
/// Why reference input was refused.
pub const BAD_REFERENCE: &str = "Use CWE-79, CVE-2024-1234, A03:2021 or a URL";

/// Parses `https://host[:port]/path [parameter]` or `host[:port]
/// [parameter]` into an asset.
pub fn parse_asset(text: &str) -> Result<Asset, &'static str> {
    let text = text.trim();
    let (loc, param) = match text.split_once(char::is_whitespace) {
        Some((l, p)) => (l, Some(p.trim()).filter(|p| !p.is_empty())),
        None => (text, None),
    };
    let (scheme, authority, url) = match loc.split_once("://") {
        Some((scheme, rest)) => {
            let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
            (
                Some(scheme.to_ascii_lowercase()),
                rest.get(..end).unwrap_or_default(),
                Some(loc.to_owned()),
            )
        }
        None => (None, loc, None),
    };
    let (host, port) = split_host_port(authority).ok_or(BAD_ASSET)?;
    if host.is_empty() || host.contains('/') || host.chars().any(char::is_control) {
        return Err(BAD_ASSET);
    }
    if scheme
        .as_deref()
        .is_some_and(|s| s.is_empty() || !s.bytes().all(|b| b.is_ascii_alphanumeric()))
    {
        return Err(BAD_ASSET);
    }
    Ok(Asset {
        host: host.to_ascii_lowercase(),
        port,
        scheme,
        url,
        parameter: param.map(str::to_owned),
        service_ref: None,
    })
}

/// `host`, `host:port`, `[v6]` or `[v6]:port`.
fn split_host_port(s: &str) -> Option<(String, Option<u16>)> {
    if let Some(rest) = s.strip_prefix('[') {
        let (host, after) = rest.split_once(']')?;
        let port = match after.strip_prefix(':') {
            Some(p) => Some(p.parse().ok()?),
            None if after.is_empty() => None,
            None => return None,
        };
        return Some((host.to_owned(), port));
    }
    match s.rsplit_once(':') {
        // More than one colon without brackets: an IPv6 literal, no port.
        Some((h, _)) if h.contains(':') => Some((s.to_owned(), None)),
        Some((h, p)) => Some((h.to_owned(), Some(p.parse().ok()?))),
        None => Some((s.to_owned(), None)),
    }
}

/// An asset as one line (`https://shop.test/a id`, `db.test:5432`).
pub fn asset_text(a: &Asset) -> String {
    let loc = match (&a.url, a.port) {
        (Some(u), _) => u.clone(),
        (None, Some(p)) if a.host.contains(':') => format!("[{}]:{p}", a.host),
        (None, Some(p)) => format!("{}:{p}", a.host),
        (None, None) => a.host.clone(),
    };
    match &a.parameter {
        Some(p) => format!("{loc} {p}"),
        None => loc,
    }
}

/// Parses `CWE-79` (or `79`), `CVE-2024-1234`, an OWASP id (`A03:2021`,
/// `owasp:…`) or an `http(s)` URL.
pub fn parse_reference(text: &str) -> Result<Reference, &'static str> {
    let t = text.trim();
    let lower = t.to_ascii_lowercase();
    if let Some(n) = lower
        .strip_prefix("cwe-")
        .or_else(|| lower.strip_prefix("cwe:"))
        .or_else(|| lower.strip_prefix("cwe "))
        .or_else(|| {
            t.bytes()
                .all(|b| b.is_ascii_digit())
                .then_some(lower.as_str())
        })
    {
        return match n.trim().parse::<u32>() {
            Ok(n) if n > 0 => Ok(Reference::Cwe(n)),
            _ => Err(BAD_REFERENCE),
        };
    }
    if lower.starts_with("cve-") {
        return Ok(Reference::Cve(t.to_ascii_uppercase()));
    }
    if lower.starts_with("http://") || lower.starts_with("https://") {
        return Ok(Reference::Url(t.to_owned()));
    }
    if let Some(rest) = lower.strip_prefix("owasp:") {
        let id = t.get(t.len() - rest.len()..).unwrap_or(rest).trim();
        return if id.is_empty() {
            Err(BAD_REFERENCE)
        } else {
            Ok(Reference::Owasp(id.to_owned()))
        };
    }
    let b = t.as_bytes();
    let owasp = b.len() >= 4
        && matches!(b.first(), Some(b'A' | b'a' | b'M' | b'm' | b'C' | b'c'))
        && b.get(1).is_some_and(u8::is_ascii_digit)
        && t.contains(':');
    if owasp {
        return Ok(Reference::Owasp(t.to_owned()));
    }
    Err(BAD_REFERENCE)
}

/// Why a tag was refused: it holds a hidden or bidi character (QA-135).
pub const BAD_TAG: &str = "Not saved · tags need visible characters";

/// Tags from comma- or space-separated text (empty items dropped). A tag
/// with a hidden or bidi character (`U+202E` alone, a zero-width space
/// inside) is refused: it would be stored, filtered and exported as
/// something that does not read as typed.
pub fn parse_tags(text: &str) -> Result<BTreeSet<String>, &'static str> {
    text.split(|c: char| c == ',' || c.is_whitespace())
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .map(|t| {
            if t.chars().any(hexe_core::http::display::is_hidden_char) {
                Err(BAD_TAG)
            } else {
                Ok(t.to_owned())
            }
        })
        .collect()
}

/// Tags as one line.
pub fn tags_text(tags: &BTreeSet<String>) -> String {
    tags.iter().cloned().collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows_follow_the_draft_and_the_shape() {
        let mut d = FindingDraft::titled("x");
        let r = rows(&d, Shape::default());
        assert_eq!(
            &r[..4],
            &[Row::Title, Row::Status, Row::Severity, Row::Cvss]
        );
        assert!(!r.iter().any(|r| matches!(r, Row::Metric(_))));
        // Open pickers need a vector.
        let open = Shape {
            cvss_open: true,
            ..Shape::default()
        };
        assert!(!rows(&d, open).iter().any(|r| matches!(r, Row::Metric(_))));
        d.cvss = Cvss4::parse(ZERO_VECTOR).ok();
        let base = rows(&d, open)
            .iter()
            .filter(|r| matches!(r, Row::Metric(_)))
            .count();
        assert_eq!(base, 12, "11 base metrics and exploit maturity");
        let all = rows(
            &d,
            Shape {
                cvss_more: true,
                ..open
            },
        )
        .iter()
        .filter(|r| matches!(r, Row::Metric(_)))
        .count();
        assert_eq!(all, METRICS.len());
        let shaped = rows(
            &d,
            Shape {
                evidence: 2,
                hints: 1,
                notice: true,
                ..Shape::default()
            },
        );
        assert_eq!(shaped[0], Row::Notice);
        assert_eq!(shaped[1], Row::Duplicate(0));
        assert_eq!(shaped.last(), Some(&Row::Evidence(1)));
    }

    /// QA-131: at most [`SHOWN_HINTS`] duplicate rows, then one
    /// `+ n more` row; Title stays near the top.
    #[test]
    fn duplicate_hints_are_capped_with_a_more_row() {
        let d = FindingDraft::titled("x");
        let shape = |hints| Shape {
            hints,
            notice: true,
            ..Shape::default()
        };
        let r = rows(&d, shape(20));
        assert_eq!(
            &r[..6],
            &[
                Row::Notice,
                Row::Duplicate(0),
                Row::Duplicate(1),
                Row::Duplicate(2),
                Row::MoreDuplicates,
                Row::Title
            ]
        );
        let r = rows(&d, shape(3));
        assert_eq!(r.get(4), Some(&Row::Title), "exactly three: no more row");
        assert!(!r.contains(&Row::MoreDuplicates));
    }

    #[test]
    fn the_zero_vector_scores_none_and_metrics_step() {
        let c = Cvss4::parse(ZERO_VECTOR).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(c.score_tenths(), 0);
        assert_eq!(c.severity(), Severity::None);
        let vc = METRICS.iter().position(|m| m.key == "VC").unwrap_or(0);
        // VC values are H, L, N: stepping back from N reaches L, then H.
        let l = step_metric(&c, vc, -1).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(l.metric("VC"), Some("L"));
        let h = step_metric(&l, vc, -1).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(h.metric("VC"), Some("H"));
        assert!(h.score_tenths() > 0);
        // Clamped at the end.
        let same = step_metric(&h, vc, -1).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(same.metric("VC"), Some("H"));
        // An optional metric starts at X and clears back to it.
        let e = METRICS.iter().position(|m| m.key == "E").unwrap_or(0);
        assert_eq!(value_index(&c, &METRICS[e]), 0);
        let set = set_metric(&c, e, 1).unwrap_or_else(|e| panic!("{e}"));
        assert!(set.metric("E").is_some());
        let cleared = set_metric(&set, e, 0).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(cleared.metric("E"), None);
        assert!(set_metric(&c, 999, 0).is_err());
        assert!(set_metric(&c, e, 99).is_err());
    }

    #[test]
    fn statuses_and_severities_step_and_clamp() {
        assert_eq!(step_status(Status::Draft, 1), Status::Confirmed);
        assert_eq!(step_status(Status::Draft, -1), Status::Draft);
        assert_eq!(step_status(Status::Retest, 1), Status::Retest);
        assert_eq!(step_severity(Severity::High, 1), Severity::Critical);
        assert_eq!(step_severity(Severity::None, -1), Severity::None);
    }

    #[test]
    fn assets_parse_from_urls_and_hosts() {
        let a = parse_asset("https://Shop.Test:8443/a?b=1 id").unwrap_or_default();
        assert_eq!(a.host, "shop.test");
        assert_eq!(a.port, Some(8443));
        assert_eq!(a.scheme.as_deref(), Some("https"));
        assert_eq!(a.url.as_deref(), Some("https://Shop.Test:8443/a?b=1"));
        assert_eq!(a.parameter.as_deref(), Some("id"));
        assert_eq!(asset_text(&a), "https://Shop.Test:8443/a?b=1 id");
        let h = parse_asset("db.test:5432").unwrap_or_default();
        assert_eq!((h.host.as_str(), h.port), ("db.test", Some(5432)));
        assert_eq!(asset_text(&h), "db.test:5432");
        let v6 = parse_asset("[::1]:80").unwrap_or_default();
        assert_eq!((v6.host.as_str(), v6.port), ("::1", Some(80)));
        assert_eq!(asset_text(&v6), "[::1]:80");
        assert_eq!(parse_asset("fe80::1").map(|a| a.port), Ok(None));
        for bad in ["", "host:notaport", "https://", "[::1", "://x", "a/b"] {
            assert!(parse_asset(bad).is_err(), "{bad}");
        }
        // Every parsed asset passes the core's validation.
        let mut d = FindingDraft::titled("t");
        d.assets = vec![a, h, v6];
        assert!(d.normalise().is_ok());
    }

    #[test]
    fn references_parse_each_kind() {
        assert_eq!(parse_reference("CWE-79"), Ok(Reference::Cwe(79)));
        assert_eq!(parse_reference("cwe:89"), Ok(Reference::Cwe(89)));
        assert_eq!(parse_reference("22"), Ok(Reference::Cwe(22)));
        assert_eq!(parse_reference("CWE-0"), Err(BAD_REFERENCE));
        assert_eq!(
            parse_reference("cve-2024-12345"),
            Ok(Reference::Cve("CVE-2024-12345".into()))
        );
        assert_eq!(
            parse_reference("A03:2021"),
            Ok(Reference::Owasp("A03:2021".into()))
        );
        assert_eq!(
            parse_reference("owasp: API1:2023"),
            Ok(Reference::Owasp("API1:2023".into()))
        );
        assert_eq!(
            parse_reference("https://cwe.mitre.org/x"),
            Ok(Reference::Url("https://cwe.mitre.org/x".into()))
        );
        assert_eq!(parse_reference("hello"), Err(BAD_REFERENCE));
    }

    #[test]
    fn tags_split_on_commas_and_spaces() {
        let t = parse_tags(" auth, sqli  auth\tlogin,,").unwrap_or_default();
        assert_eq!(tags_text(&t), "auth login sqli");
        assert_eq!(parse_tags("  "), Ok(BTreeSet::new()));
        // Unicode spaces separate too.
        let t = parse_tags("a\u{3000}b\u{a0}c").unwrap_or_default();
        assert_eq!(tags_text(&t), "a b c");
    }

    /// QA-135: a tag made only of (or holding) a hidden or bidi character
    /// is refused, never stored as an invisible tag.
    #[test]
    fn hidden_and_bidi_tags_are_refused() {
        for bad in [
            "auth, sqli xss ,,  Aß \u{202e}",
            "\u{200b}",
            "x\u{2066}y",
            "ok \u{feff}",
        ] {
            assert_eq!(parse_tags(bad), Err(BAD_TAG), "{bad:?}");
        }
        assert!(parse_tags("Aß über").is_ok());
    }
}
