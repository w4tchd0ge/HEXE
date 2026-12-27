//! The finding itself: classification, assets, references, text, and the
//! validation every write and every import goes through.

use std::collections::BTreeSet;
use std::fmt;
use std::time::SystemTime;

use serde::{Deserialize, Serialize};

use super::cvss::{Cvss4, CvssError};
use super::id::{EvidenceId, FindingId};
use super::{
    MAX_ASSETS, MAX_LINE_BYTES, MAX_REFERENCES, MAX_TAGS, MAX_TAG_BYTES, MAX_TEXT_BYTES,
    MAX_TITLE_BYTES,
};

/// Where a finding is in its life.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    /// Recorded, not yet confirmed.
    Draft,
    /// Verified.
    Confirmed,
    /// Turned out not to be a vulnerability.
    FalsePositive,
    /// Reported fixed.
    Fixed,
    /// Waiting for (or under) a retest.
    Retest,
}

impl Status {
    /// Every status, in workflow order.
    pub const ALL: [Status; 5] = [
        Self::Draft,
        Self::Confirmed,
        Self::FalsePositive,
        Self::Fixed,
        Self::Retest,
    ];

    /// Stored tag (`draft`, `false_positive`, …).
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Draft => "draft",
            Self::Confirmed => "confirmed",
            Self::FalsePositive => "false_positive",
            Self::Fixed => "fixed",
            Self::Retest => "retest",
        }
    }

    /// Inverse of [`Status::as_str`].
    pub fn from_tag(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|v| v.as_str() == s)
    }

    /// Display label (`False positive`).
    pub const fn label(self) -> &'static str {
        match self {
            Self::Draft => "Draft",
            Self::Confirmed => "Confirmed",
            Self::FalsePositive => "False positive",
            Self::Fixed => "Fixed",
            Self::Retest => "Retest",
        }
    }
}

impl fmt::Display for Status {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.label())
    }
}

/// Qualitative severity. Ordered from least to most severe.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Severity {
    /// CVSS 0.0: no impact.
    None,
    /// Informational (hand-chosen only; CVSS never yields it).
    Info,
    /// CVSS 0.1–3.9.
    Low,
    /// CVSS 4.0–6.9.
    Medium,
    /// CVSS 7.0–8.9.
    High,
    /// CVSS 9.0–10.0.
    Critical,
}

impl Severity {
    /// Every severity, least severe first.
    pub const ALL: [Severity; 6] = [
        Self::None,
        Self::Info,
        Self::Low,
        Self::Medium,
        Self::High,
        Self::Critical,
    ];

    /// The CVSS v4.0 qualitative rating of a score given × 10.
    pub const fn from_score_tenths(tenths: u8) -> Self {
        match tenths {
            0 => Self::None,
            1..=39 => Self::Low,
            40..=69 => Self::Medium,
            70..=89 => Self::High,
            _ => Self::Critical,
        }
    }

    /// Rank for sorting (0 = None … 5 = Critical).
    pub const fn rank(self) -> u8 {
        self as u8
    }

    /// Inverse of [`Severity::rank`].
    pub fn from_rank(rank: i64) -> Option<Self> {
        Self::ALL.into_iter().find(|s| i64::from(s.rank()) == rank)
    }

    /// The lowercase word stored and exchanged as text (as serde writes it).
    pub const fn tag(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Info => "info",
            Self::Low => "low",
            Self::Medium => "medium",
            Self::High => "high",
            Self::Critical => "critical",
        }
    }

    /// Inverse of [`Severity::tag`], in any letter case.
    pub fn from_tag(tag: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|s| s.tag().eq_ignore_ascii_case(tag.trim()))
    }

    /// Display label.
    pub const fn label(self) -> &'static str {
        match self {
            Self::None => "None",
            Self::Info => "Info",
            Self::Low => "Low",
            Self::Medium => "Medium",
            Self::High => "High",
            Self::Critical => "Critical",
        }
    }
}

impl fmt::Display for Severity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.label())
    }
}

/// Something a finding affects.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub struct Asset {
    /// Host name or IP literal (stored lowercase).
    pub host: String,
    /// Port, if specific.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub port: Option<u16>,
    /// Scheme or service (`https`, `ssh`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scheme: Option<String>,
    /// Affected URL.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// Affected parameter.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parameter: Option<String>,
    /// A service record (Phase S), by id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub service_ref: Option<String>,
}

impl Asset {
    /// An asset that is just a host.
    pub fn host(host: impl Into<String>) -> Self {
        Self {
            host: host.into(),
            ..Self::default()
        }
    }
}

/// An external reference.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", content = "id", rename_all = "snake_case")]
pub enum Reference {
    /// A CWE number (`79` for CWE-79).
    Cwe(u32),
    /// A CVE id (`CVE-2024-12345`).
    Cve(String),
    /// An OWASP category (`A03:2021`).
    Owasp(String),
    /// An `http(s)` URL.
    Url(String),
}

impl fmt::Display for Reference {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Cwe(n) => write!(f, "CWE-{n}"),
            Self::Cve(s) | Self::Owasp(s) | Self::Url(s) => f.write_str(s),
        }
    }
}

/// What a finding was created from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OriginKind {
    /// A Proxy history row.
    History,
    /// A Recast tab (read from `repeater` too: findings saved before the
    /// Repeater → Recast rename).
    #[serde(alias = "repeater")]
    Recast,
    /// A Ritual result (read from `intruder` too: findings saved before the
    /// Intruder → Ritual rename).
    #[serde(alias = "intruder")]
    Ritual,
    /// An Oracle interaction (read from `collaborator` too: findings saved
    /// before the Collaborator → Oracle rename).
    #[serde(alias = "collaborator")]
    Oracle,
    /// A scanner issue.
    ScanIssue,
    /// A service (Phase S).
    Service,
    /// A job result (Phase S).
    Job,
}

/// Where a finding came from, for provenance.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Origin {
    /// The kind of source.
    pub kind: OriginKind,
    /// A tool-specific reference (`#42`, a tab name).
    #[serde(rename = "ref")]
    pub reference: String,
}

impl Origin {
    /// The history row this origin names (QA-2221): a bare `#N` for a kind
    /// that records a request, or `<tool> #N` (`Proxy #18`, `Logger #3`,
    /// what "Create finding" writes) for a history row. `Recast #1` names a
    /// tab and `Job #4` a job, never a row.
    pub fn history_row(&self) -> Option<crate::history::HistoryId> {
        origin_history_row(self.kind, &self.reference).map(crate::history::HistoryId)
    }
}

/// [`Origin::history_row`] over a kind and a reference.
pub fn origin_history_row(kind: OriginKind, reference: &str) -> Option<i64> {
    let names_request = matches!(
        kind,
        OriginKind::History
            | OriginKind::Recast
            | OriginKind::Ritual
            | OriginKind::ScanIssue
            | OriginKind::Job
    );
    if !names_request {
        return None;
    }
    let r = reference.trim();
    let digits = match r.strip_prefix('#') {
        Some(d) => d,
        // `Proxy #18`: the last word, for a history row only.
        None if kind == OriginKind::History => {
            r.rsplit(char::is_whitespace).next()?.strip_prefix('#')?
        }
        None => return None,
    };
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    digits.parse::<i64>().ok()
}

/// The editable part of a finding: what [`FindingsStore::create`] and
/// [`FindingsStore::update`] take.
///
/// [`FindingsStore::create`]: super::FindingsStore::create
/// [`FindingsStore::update`]: super::FindingsStore::update
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FindingDraft {
    /// One-line title.
    pub title: String,
    /// Workflow status.
    pub status: Status,
    /// Severity; replaced by the CVSS severity when a vector is set.
    pub severity: Severity,
    /// CVSS v4.0 assessment.
    pub cvss: Option<Cvss4>,
    /// Affected assets.
    pub assets: Vec<Asset>,
    /// Markdown source.
    pub description: String,
    /// The user's own words on it, Markdown source. Private to the user:
    /// it goes into exports and Markdown copies, never to a model or a
    /// plugin.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub note: String,
    /// Markdown source.
    pub risk: String,
    /// Markdown source.
    pub remediation: String,
    /// References (CWE, CVE, OWASP, URL).
    pub references: Vec<Reference>,
    /// Free tags.
    pub tags: BTreeSet<String>,
    /// Who wrote it.
    pub author: String,
    /// Provenance.
    pub origin: Option<Origin>,
}

impl FindingDraft {
    /// A draft with only a title (status Draft, severity Info).
    pub fn titled(title: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            status: Status::Draft,
            severity: Severity::Info,
            cvss: None,
            assets: Vec::new(),
            description: String::new(),
            note: String::new(),
            risk: String::new(),
            remediation: String::new(),
            references: Vec::new(),
            tags: BTreeSet::new(),
            author: String::new(),
            origin: None,
        }
    }

    /// Normalises (trims the title and tags, lowercases hosts, derives the
    /// severity from the CVSS score) and validates against the caps.
    pub fn normalise(mut self) -> Result<Self, ValidationError> {
        self.title = self.title.trim().to_owned();
        for a in &mut self.assets {
            a.host = a.host.trim().to_ascii_lowercase();
        }
        self.tags = std::mem::take(&mut self.tags)
            .into_iter()
            .map(|t| t.trim().to_owned())
            .collect();
        if let Some(c) = &self.cvss {
            self.severity = c.severity();
        }
        self.validate()?;
        Ok(self)
    }

    /// Checks every field against the caps and formats.
    pub fn validate(&self) -> Result<(), ValidationError> {
        check_line("title", &self.title, MAX_TITLE_BYTES)?;
        if self.title.is_empty() {
            return Err(ValidationError::Empty("title"));
        }
        if let Some(c) = &self.cvss {
            if self.severity != c.severity() {
                return Err(ValidationError::Invalid {
                    what: "severity",
                    reason: "must follow the CVSS score",
                });
            }
        }
        check_count("assets", self.assets.len(), MAX_ASSETS)?;
        for a in &self.assets {
            validate_asset(a)?;
        }
        check_text("description", &self.description)?;
        check_text("note", &self.note)?;
        check_text("risk", &self.risk)?;
        check_text("remediation", &self.remediation)?;
        check_count("references", self.references.len(), MAX_REFERENCES)?;
        for r in &self.references {
            validate_reference(r)?;
        }
        check_count("tags", self.tags.len(), MAX_TAGS)?;
        for t in &self.tags {
            check_line("tag", t, MAX_TAG_BYTES)?;
            if t.is_empty() {
                return Err(ValidationError::Empty("tag"));
            }
            // A tag is matched and exported as typed: hidden or bidi
            // characters would make tags that look alike (or invisible
            // ones) differ (QA-135).
            if t.chars().any(crate::http::display::is_hidden_char) {
                return Err(ValidationError::Invalid {
                    what: "tag",
                    reason: "hidden or bidi characters are not allowed",
                });
            }
        }
        check_line("author", &self.author, MAX_LINE_BYTES)?;
        if let Some(o) = &self.origin {
            check_line("origin", &o.reference, MAX_LINE_BYTES)?;
        }
        Ok(())
    }

    /// The CWE numbers among the references.
    pub fn cwes(&self) -> impl Iterator<Item = u32> + '_ {
        self.references.iter().filter_map(|r| match r {
            Reference::Cwe(n) => Some(*n),
            _ => None,
        })
    }
}

/// A finding as stored.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Finding {
    /// Stable identity.
    pub id: FindingId,
    /// Per-project number (`F-12`), assigned on create, never reused.
    pub seq: u32,
    /// The editable fields.
    #[serde(flatten)]
    pub draft: FindingDraft,
    /// Evidence items, in display order.
    pub evidence: Vec<EvidenceId>,
    /// When it was created.
    #[serde(with = "ts")]
    pub created_at: SystemTime,
    /// When it (or its evidence) last changed.
    #[serde(with = "ts")]
    pub updated_at: SystemTime,
    /// Local edit counter, starting at 1; every change adds one.
    pub version: u64,
}

impl Finding {
    /// The display label, `F-12`.
    pub fn label(&self) -> String {
        format!("F-{}", self.seq)
    }
}

/// Why input was refused. Never names the offending content.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ValidationError {
    /// Over a byte cap; never truncated.
    #[error("{what} is too large ({len} bytes, at most {max})")]
    TooLarge {
        /// The field.
        what: &'static str,
        /// Its size.
        len: u64,
        /// The cap.
        max: u64,
    },
    /// Over a count cap.
    #[error("too many {what} ({count}, at most {max})")]
    TooMany {
        /// The collection.
        what: &'static str,
        /// Its length.
        count: usize,
        /// The cap.
        max: usize,
    },
    /// A required field is empty.
    #[error("{0} must not be empty")]
    Empty(&'static str),
    /// Malformed.
    #[error("invalid {what}: {reason}")]
    Invalid {
        /// The field.
        what: &'static str,
        /// What is wrong.
        reason: &'static str,
    },
    /// A highlight is empty, out of bounds or overlaps another.
    #[error("highlight {index}: {reason}")]
    Highlight {
        /// Its position in the list.
        index: usize,
        /// What is wrong.
        reason: &'static str,
    },
    /// A CVSS vector did not validate.
    #[error(transparent)]
    Cvss(#[from] CvssError),
}

/// `len` against a byte cap.
pub(crate) fn check_size(
    what: &'static str,
    len: usize,
    max: usize,
) -> Result<(), ValidationError> {
    if len > max {
        return Err(ValidationError::TooLarge {
            what,
            len: len as u64,
            max: max as u64,
        });
    }
    Ok(())
}

pub(crate) fn check_count(
    what: &'static str,
    count: usize,
    max: usize,
) -> Result<(), ValidationError> {
    if count > max {
        return Err(ValidationError::TooMany { what, count, max });
    }
    Ok(())
}

/// Multi-line Markdown text: only the size cap.
pub(crate) fn check_text(what: &'static str, s: &str) -> Result<(), ValidationError> {
    check_size(what, s.len(), MAX_TEXT_BYTES)
}

/// One line: size cap and no control characters.
pub(crate) fn check_line(what: &'static str, s: &str, max: usize) -> Result<(), ValidationError> {
    check_size(what, s.len(), max)?;
    if s.chars().any(char::is_control) {
        return Err(ValidationError::Invalid {
            what,
            reason: "control characters are not allowed",
        });
    }
    Ok(())
}

fn validate_asset(a: &Asset) -> Result<(), ValidationError> {
    check_line("asset host", &a.host, 255)?;
    if a.host.is_empty() {
        return Err(ValidationError::Empty("asset host"));
    }
    if a.host.chars().any(|c| c.is_whitespace() || c == '/') {
        return Err(ValidationError::Invalid {
            what: "asset host",
            reason: "a host has no spaces or slashes",
        });
    }
    if let Some(s) = &a.scheme {
        check_line("asset scheme", s, 32)?;
        if s.is_empty()
            || !s
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'-' | b'.'))
        {
            return Err(ValidationError::Invalid {
                what: "asset scheme",
                reason: "letters, digits, '+', '-' and '.' only",
            });
        }
    }
    if let Some(u) = &a.url {
        check_line("asset url", u, MAX_LINE_BYTES)?;
    }
    if let Some(p) = &a.parameter {
        check_line("asset parameter", p, MAX_LINE_BYTES)?;
    }
    if let Some(s) = &a.service_ref {
        check_line("asset service", s, 128)?;
    }
    Ok(())
}

fn validate_reference(r: &Reference) -> Result<(), ValidationError> {
    match r {
        Reference::Cwe(0) => Err(ValidationError::Invalid {
            what: "CWE",
            reason: "CWE numbers start at 1",
        }),
        Reference::Cwe(_) => Ok(()),
        Reference::Cve(s) => {
            let ok = s
                .strip_prefix("CVE-")
                .and_then(|rest| rest.split_once('-'))
                .is_some_and(|(year, num)| {
                    year.len() == 4
                        && year.bytes().all(|b| b.is_ascii_digit())
                        && (4..=19).contains(&num.len())
                        && num.bytes().all(|b| b.is_ascii_digit())
                });
            if ok {
                Ok(())
            } else {
                Err(ValidationError::Invalid {
                    what: "CVE",
                    reason: "expected CVE-YYYY-NNNN",
                })
            }
        }
        Reference::Owasp(s) => {
            check_line("OWASP reference", s, 128)?;
            if s.trim().is_empty() {
                return Err(ValidationError::Empty("OWASP reference"));
            }
            Ok(())
        }
        Reference::Url(u) => {
            check_line("reference URL", u, MAX_LINE_BYTES)?;
            let lower = u.get(..8).unwrap_or(u).to_ascii_lowercase();
            if !(lower.starts_with("http://") || lower.starts_with("https://"))
                || u.chars().any(char::is_whitespace)
            {
                return Err(ValidationError::Invalid {
                    what: "reference URL",
                    reason: "an http(s) URL without spaces",
                });
            }
            Ok(())
        }
    }
}

/// A title reduced for duplicate matching: lowercase alphanumeric words
/// separated by single spaces.
pub fn normalise_title(title: &str) -> String {
    let mut out = String::with_capacity(title.len());
    for word in title
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
    {
        if !out.is_empty() {
            out.push(' ');
        }
        out.extend(word.chars().flat_map(char::to_lowercase));
    }
    out
}

/// Similarity of two normalised titles, 0.0 to 1.0 (Sørensen–Dice over
/// character bigrams; equal titles score 1.0).
pub fn title_similarity(a: &str, b: &str) -> f32 {
    if a == b {
        return 1.0;
    }
    dice(&bigrams(a), &bigrams(b))
}

/// The character bigrams of `s`, sorted (a multiset for [`dice`]).
pub(crate) fn bigrams(s: &str) -> Vec<(char, char)> {
    let chars: Vec<char> = s.chars().collect();
    let mut v: Vec<(char, char)> = chars.windows(2).map(|w| (w[0], w[1])).collect();
    v.sort_unstable();
    v
}

/// The best Dice coefficient two bigram multisets of these sizes can
/// reach: `2·min / (x + y)`. Lets a scan skip titles whose length alone
/// rules them out, without building their bigrams.
pub(crate) fn dice_bound(x: usize, y: usize) -> f32 {
    if x == 0 || y == 0 {
        return 0.0;
    }
    (2 * x.min(y)) as f32 / (x + y) as f32
}

/// Sørensen–Dice coefficient of two sorted bigram multisets.
pub(crate) fn dice(x: &[(char, char)], y: &[(char, char)]) -> f32 {
    if x.is_empty() || y.is_empty() {
        return 0.0;
    }
    // Multiset intersection of two sorted lists.
    let (mut i, mut j, mut common) = (0, 0, 0usize);
    while let (Some(p), Some(q)) = (x.get(i), y.get(j)) {
        match p.cmp(q) {
            std::cmp::Ordering::Less => i += 1,
            std::cmp::Ordering::Greater => j += 1,
            std::cmp::Ordering::Equal => {
                common += 1;
                i += 1;
                j += 1;
            }
        }
    }
    (2 * common) as f32 / (x.len() + y.len()) as f32
}

/// RFC 3339 timestamps for serde.
pub(crate) mod ts {
    use std::time::{SystemTime, UNIX_EPOCH};

    use serde::{Deserialize, Deserializer, Serializer};
    use time::format_description::well_known::Rfc3339;
    use time::OffsetDateTime;

    /// 0000-01-01T00:00:00Z, the first time RFC 3339 can write.
    const FIRST_NANOS: i128 = -62_167_219_200_000_000_000;
    /// 9999-12-31T23:59:59.999999999Z, the last one.
    const LAST_NANOS: i128 = 253_402_300_799_999_999_999;

    /// `t` in UTC, held within the years RFC 3339 can write. A received
    /// document or a damaged row can hold any time, and
    /// `OffsetDateTime::from` panics on one outside its range (CRASHFILES-2).
    pub(crate) fn utc(t: SystemTime) -> OffsetDateTime {
        let nanos = match t.duration_since(UNIX_EPOCH) {
            Ok(d) => i128::try_from(d.as_nanos()).unwrap_or(i128::MAX),
            Err(e) => i128::try_from(e.duration().as_nanos()).map_or(i128::MIN, |n| -n),
        };
        OffsetDateTime::from_unix_timestamp_nanos(nanos.clamp(FIRST_NANOS, LAST_NANOS))
            .unwrap_or(OffsetDateTime::UNIX_EPOCH)
    }

    pub(crate) fn serialize<S: Serializer>(t: &SystemTime, s: S) -> Result<S::Ok, S::Error> {
        let text = utc(*t)
            .format(&Rfc3339)
            .map_err(serde::ser::Error::custom)?;
        s.serialize_str(&text)
    }

    pub(crate) fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<SystemTime, D::Error> {
        let text = std::borrow::Cow::<'de, str>::deserialize(d)?;
        OffsetDateTime::parse(&text, &Rfc3339)
            // An offset can put it just outside those years in UTC.
            .map(|t| SystemTime::from(utc(SystemTime::from(t))))
            .map_err(serde::de::Error::custom)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Findings saved before the Repeater → Recast rename name their
    /// origin `repeater`; they still load, and are written back as `recast`.
    #[test]
    fn origin_kind_reads_the_pre_rename_repeater_tag() {
        let old: Origin =
            serde_json::from_str(r##"{"kind":"repeater","ref":"Repeater #1"}"##).unwrap();
        assert_eq!(old.kind, OriginKind::Recast);
        let json = serde_json::to_string(&old).unwrap();
        assert!(json.contains(r#""kind":"recast""#), "{json}");
    }

    /// Findings saved before the Intruder → Ritual rename name their
    /// origin `intruder`; they still load, and are written back as `ritual`.
    #[test]
    fn origin_kind_reads_the_pre_rename_intruder_tag() {
        let old: Origin =
            serde_json::from_str(r##"{"kind":"intruder","ref":"Intruder #1 · 3"}"##).unwrap();
        assert_eq!(old.kind, OriginKind::Ritual);
        let json = serde_json::to_string(&old).unwrap();
        assert!(json.contains(r#""kind":"ritual""#), "{json}");
    }

    /// Findings saved before the Collaborator → Oracle rename name their
    /// origin `collaborator`; they still load, and are written back as
    /// `oracle`.
    #[test]
    fn origin_kind_reads_the_pre_rename_collaborator_tag() {
        let old: Origin =
            serde_json::from_str(r##"{"kind":"collaborator","ref":"#7 · dns"}"##).unwrap();
        assert_eq!(old.kind, OriginKind::Oracle);
        let json = serde_json::to_string(&old).unwrap();
        assert!(json.contains(r#""kind":"oracle""#), "{json}");
    }

    #[test]
    fn normalise_derives_severity_and_cleans() {
        let mut d = FindingDraft::titled("  Stored XSS  ");
        d.cvss = Some(
            Cvss4::parse("CVSS:4.0/AV:N/AC:L/AT:N/PR:N/UI:N/VC:H/VI:H/VA:H/SC:N/SI:N/SA:N")
                .unwrap(),
        );
        d.severity = Severity::Low;
        d.assets.push(Asset::host(" Example.COM "));
        d.tags.insert(" xss ".into());
        let d = d.normalise().unwrap();
        assert_eq!(d.title, "Stored XSS");
        assert_eq!(d.severity, Severity::Critical);
        assert_eq!(d.assets[0].host, "example.com");
        assert!(d.tags.contains("xss"));
    }

    #[test]
    fn validation_refuses_over_cap_and_malformed() {
        let ok = FindingDraft::titled("t");
        let with = |f: &dyn Fn(&mut FindingDraft)| {
            let mut d = ok.clone();
            f(&mut d);
            d.normalise().unwrap_err()
        };
        assert_eq!(
            with(&|d| d.title = "  ".into()),
            ValidationError::Empty("title")
        );
        assert!(matches!(
            with(&|d| d.title = "a\nb".into()),
            ValidationError::Invalid { what: "title", .. }
        ));
        assert!(matches!(
            with(&|d| d.description = "x".repeat(MAX_TEXT_BYTES + 1)),
            ValidationError::TooLarge {
                what: "description",
                ..
            }
        ));
        assert!(with(&|d| d.references.push(Reference::Cwe(0)))
            .to_string()
            .contains("CWE"));
        for bad in ["CVE-24-1", "cve-2024-1234", "CVE-2024-123", "CVE-2024-12a4"] {
            assert!(
                matches!(
                    with(&|d| d.references.push(Reference::Cve(bad.into()))),
                    ValidationError::Invalid { what: "CVE", .. }
                ),
                "{bad}"
            );
        }
        assert!(with(&|d| d
            .references
            .push(Reference::Url("javascript:alert(1)".into())))
        .to_string()
        .contains("URL"));
        assert!(with(&|d| d.assets.push(Asset::host("a b")))
            .to_string()
            .contains("host"));
        assert!(matches!(
            with(&|d| d.tags = (0..=MAX_TAGS).map(|i| i.to_string()).collect()),
            ValidationError::TooMany { what: "tags", .. }
        ));
        // QA-135: hidden, bidi and whitespace-only tags.
        for bad in ["\u{202e}", "a\u{200b}", "\u{feff}x", "\u{2066}"] {
            assert!(
                matches!(
                    with(&|d| d.tags = [bad.to_owned()].into()),
                    ValidationError::Invalid { what: "tag", .. }
                ),
                "{bad:?}"
            );
        }
        for blank in [" ", "\u{3000}", "\u{a0}"] {
            assert_eq!(
                with(&|d| d.tags = [blank.to_owned()].into()),
                ValidationError::Empty("tag"),
                "{blank:?}"
            );
        }
        let mut good = ok.clone();
        good.references = vec![
            Reference::Cwe(79),
            Reference::Cve("CVE-2024-12345".into()),
            Reference::Owasp("A03:2021".into()),
            Reference::Url("HTTPS://example.com/a".into()),
        ];
        assert!(good.normalise().is_ok());
    }

    #[test]
    fn titles_normalise_and_compare() {
        assert_eq!(
            normalise_title("  Stored XSS in /profile `bio`!"),
            "stored xss in profile bio"
        );
        let a = normalise_title("Stored XSS in /profile bio");
        let b = normalise_title("stored xss in profile-bio");
        assert_eq!(title_similarity(&a, &b), 1.0);
        let c = normalise_title("Stored XSS in profile biography");
        assert!(title_similarity(&a, &c) > 0.8);
        let d = normalise_title("SQL injection in login");
        assert!(title_similarity(&a, &d) < 0.4);
        assert_eq!(title_similarity("a", "b"), 0.0);
    }

    proptest::proptest! {
        /// The duplicate scan skips titles by [`dice_bound`]; it must never
        /// be below the real score, or a duplicate would be missed.
        #[test]
        fn dice_bound_is_an_upper_bound(a in "[a-c ]{0,12}", b in "[a-c ]{0,12}") {
            let (x, y) = (bigrams(&a), bigrams(&b));
            proptest::prop_assert!(dice(&x, &y) <= dice_bound(x.len(), y.len()) + f32::EPSILON);
            proptest::prop_assert_eq!(x.len(), a.chars().count().saturating_sub(1));
        }
    }

    #[test]
    fn serde_names_are_stable() {
        assert_eq!(
            serde_json::to_string(&Status::FalsePositive).unwrap(),
            r#""false_positive""#
        );
        assert_eq!(
            serde_json::to_string(&Reference::Cwe(79)).unwrap(),
            r#"{"kind":"cwe","id":79}"#
        );
        let o = Origin {
            kind: OriginKind::ScanIssue,
            reference: "#1".into(),
        };
        assert_eq!(
            serde_json::to_string(&o).unwrap(),
            r##"{"kind":"scan_issue","ref":"#1"}"##
        );
        for s in Status::ALL {
            assert_eq!(Status::from_tag(s.as_str()), Some(s));
        }
        for s in Severity::ALL {
            assert_eq!(Severity::from_rank(i64::from(s.rank())), Some(s));
        }
    }
}
