//! TLS scan results (S5): what sslscan reported about one TLS endpoint,
//! and the weaknesses hexe reads from it ([`TlsResult::assess`]).
//!
//! Every string here came from the scanned host (certificate fields) or
//! the tool (cipher and protocol names): untrusted, capped by the parser
//! ([`crate::tools::parse_sslscan_xml`]), rendered escaped. The issues are
//! hexe's own reading of the parsed fields; nothing in the output can add
//! an issue directly.

use std::time::SystemTime;

use serde::{Deserialize, Serialize};

use super::model::ServiceId;
use crate::findings::{Asset, FindingDraft, Origin, OriginKind, Reference, Severity};
use crate::jobs::JobId;

/// A protocol version and whether the server accepts it.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct TlsProtocol {
    /// `SSLv3`, `TLSv1.2`, … (built from sslscan's `type` and `version`).
    pub name: String,
    /// Accepted by the server.
    pub enabled: bool,
}

/// How strong sslscan rates a cipher suite.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CipherStrength {
    /// No encryption.
    Null,
    /// No authentication (ADH, AECDH).
    Anonymous,
    /// Export grade or otherwise broken.
    Weak,
    /// Usable but dated (RC4, 3DES, …).
    Medium,
    /// Fine, with caveats.
    Acceptable,
    /// Strong.
    Strong,
    /// Not reported, or a word hexe does not know.
    Unknown,
}

impl CipherStrength {
    /// From sslscan's `strength` attribute.
    pub fn parse(s: &str) -> Self {
        match s.to_ascii_lowercase().as_str() {
            "null" => Self::Null,
            "anonymous" => Self::Anonymous,
            "weak" => Self::Weak,
            "medium" => Self::Medium,
            "acceptable" => Self::Acceptable,
            "strong" => Self::Strong,
            _ => Self::Unknown,
        }
    }

    /// Display word.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Null => "null",
            Self::Anonymous => "anonymous",
            Self::Weak => "weak",
            Self::Medium => "medium",
            Self::Acceptable => "acceptable",
            Self::Strong => "strong",
            Self::Unknown => "unknown",
        }
    }
}

/// One accepted cipher suite.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct TlsCipher {
    /// Protocol it was accepted with (`TLSv1.2`).
    pub protocol: String,
    /// Suite name (`ECDHE-RSA-AES128-GCM-SHA256`).
    pub name: String,
    /// Key bits.
    pub bits: Option<u16>,
    /// sslscan's rating.
    pub strength: CipherStrength,
    /// The server's preferred suite for that protocol.
    pub preferred: bool,
}

/// The leaf certificate, as sslscan printed it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct TlsCert {
    /// Subject.
    pub subject: Option<String>,
    /// Subject alternative names.
    pub alt_names: Option<String>,
    /// Issuer.
    pub issuer: Option<String>,
    /// Signature algorithm (`sha256WithRSAEncryption`).
    pub signature_algorithm: Option<String>,
    /// Public key type (`RSA`, `EC`).
    pub key_type: Option<String>,
    /// Public key bits.
    pub key_bits: Option<u32>,
    /// Not valid before (sslscan's text).
    pub not_before: Option<String>,
    /// Not valid after (sslscan's text).
    pub not_after: Option<String>,
    /// Self-signed, if sslscan said.
    pub self_signed: Option<bool>,
    /// Expired, if sslscan said.
    pub expired: Option<bool>,
}

/// A kind of TLS weakness.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TlsIssueKind {
    /// SSLv2, SSLv3, TLS 1.0 or TLS 1.1 accepted.
    LegacyProtocol,
    /// A suite without encryption accepted.
    NullCipher,
    /// A suite without authentication accepted.
    AnonymousCipher,
    /// A weak or medium-strength suite (or one under 128 bits) accepted.
    WeakCipher,
    /// An RSA/DSA key under 2048 bits or an EC key under 224 bits.
    WeakKey,
    /// An MD5 or SHA-1 certificate signature.
    WeakSignature,
    /// A self-signed certificate.
    SelfSigned,
    /// An expired certificate.
    Expired,
    /// Heartbleed (CVE-2014-0160).
    Heartbleed,
    /// Insecure client-initiated renegotiation.
    InsecureRenegotiation,
    /// TLS compression (CRIME).
    Compression,
}

impl TlsIssueKind {
    /// Short label.
    pub fn label(self) -> &'static str {
        match self {
            Self::LegacyProtocol => "Legacy protocol",
            Self::NullCipher => "Null cipher",
            Self::AnonymousCipher => "Anonymous cipher",
            Self::WeakCipher => "Weak cipher",
            Self::WeakKey => "Weak key",
            Self::WeakSignature => "Weak signature",
            Self::SelfSigned => "Self-signed certificate",
            Self::Expired => "Expired certificate",
            Self::Heartbleed => "Heartbleed",
            Self::InsecureRenegotiation => "Insecure renegotiation",
            Self::Compression => "TLS compression",
        }
    }

    /// The CWE it maps to: 326 (inadequate encryption strength) for short
    /// keys and weak suites, 327 (broken or risky algorithm) for legacy
    /// protocols, null/anonymous suites, weak signatures, renegotiation
    /// and compression, 295/298 for certificate trust, 125 for Heartbleed.
    pub fn cwe(self) -> u32 {
        match self {
            Self::WeakCipher | Self::WeakKey => 326,
            Self::LegacyProtocol
            | Self::NullCipher
            | Self::AnonymousCipher
            | Self::WeakSignature
            | Self::InsecureRenegotiation
            | Self::Compression => 327,
            Self::SelfSigned => 295,
            Self::Expired => 298,
            Self::Heartbleed => 125,
        }
    }
}

/// One weakness, with what triggered it.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct TlsIssue {
    /// What kind.
    pub kind: TlsIssueKind,
    /// The suggested severity.
    pub severity: Severity,
    /// What triggered it (`TLSv1.0, TLSv1.1`; untrusted tool text).
    pub detail: String,
}

/// What sslscan reported for one endpoint, and hexe's reading of it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct TlsResult {
    /// Host as sslscan reported it.
    pub host: String,
    /// Port as reported.
    pub port: Option<u16>,
    /// SNI name sent.
    pub sni: Option<String>,
    /// sslscan's version.
    pub scanner_version: Option<String>,
    /// Protocol versions probed.
    pub protocols: Vec<TlsProtocol>,
    /// Accepted suites.
    pub ciphers: Vec<TlsCipher>,
    /// The leaf certificate.
    pub cert: Option<TlsCert>,
    /// Protocols reported vulnerable to Heartbleed.
    pub heartbleed: Vec<String>,
    /// Renegotiation supported and not secure.
    pub insecure_renegotiation: bool,
    /// TLS compression supported.
    pub compression: bool,
    /// TLS_FALLBACK_SCSV supported, if reported.
    pub fallback_scsv: Option<bool>,
    /// A parser cap cut the report (more suites than kept).
    pub truncated: bool,
    /// What [`Self::assess`] found.
    pub issues: Vec<TlsIssue>,
}

/// Most names listed in one issue's detail.
const DETAIL_NAMES: usize = 6;

fn names_detail<'a>(names: impl Iterator<Item = &'a str>) -> String {
    let mut seen: Vec<&str> = Vec::new();
    for n in names {
        if !seen.contains(&n) {
            seen.push(n);
        }
    }
    let more = seen.len().saturating_sub(DETAIL_NAMES);
    let mut out = seen
        .iter()
        .take(DETAIL_NAMES)
        .copied()
        .collect::<Vec<_>>()
        .join(", ");
    if more > 0 {
        out.push_str(&format!(" +{more} more"));
    }
    out
}

impl TlsResult {
    /// Recomputes [`Self::issues`] from the parsed fields, most severe
    /// first.
    pub fn assess(&mut self) {
        let mut issues = Vec::new();
        let enabled = |p: &&TlsProtocol| p.enabled;
        let ssl: Vec<&str> = self
            .protocols
            .iter()
            .filter(enabled)
            .map(|p| p.name.as_str())
            .filter(|n| n.to_ascii_uppercase().starts_with("SSL"))
            .collect();
        let old_tls: Vec<&str> = self
            .protocols
            .iter()
            .filter(enabled)
            .map(|p| p.name.as_str())
            .filter(|n| matches!(n.to_ascii_uppercase().as_str(), "TLSV1.0" | "TLSV1.1"))
            .collect();
        if !ssl.is_empty() || !old_tls.is_empty() {
            issues.push(TlsIssue {
                kind: TlsIssueKind::LegacyProtocol,
                severity: if ssl.is_empty() {
                    Severity::Low
                } else {
                    Severity::Medium
                },
                detail: names_detail(ssl.iter().chain(old_tls.iter()).copied()),
            });
        }
        let suites = |pred: &dyn Fn(&TlsCipher) -> bool| -> Vec<&str> {
            self.ciphers
                .iter()
                .filter(|c| pred(c))
                .map(|c| c.name.as_str())
                .collect()
        };
        let null = suites(&|c| c.strength == CipherStrength::Null);
        if !null.is_empty() {
            issues.push(TlsIssue {
                kind: TlsIssueKind::NullCipher,
                severity: Severity::High,
                detail: names_detail(null.into_iter()),
            });
        }
        let anon = suites(&|c| c.strength == CipherStrength::Anonymous);
        if !anon.is_empty() {
            issues.push(TlsIssue {
                kind: TlsIssueKind::AnonymousCipher,
                severity: Severity::High,
                detail: names_detail(anon.into_iter()),
            });
        }
        let weak_only = |c: &TlsCipher| {
            c.strength == CipherStrength::Weak
                || (c.bits.is_some_and(|b| b < 128)
                    && !matches!(c.strength, CipherStrength::Null | CipherStrength::Anonymous))
        };
        let weak = suites(&weak_only);
        let medium = suites(&|c| c.strength == CipherStrength::Medium && !weak_only(c));
        if !weak.is_empty() || !medium.is_empty() {
            issues.push(TlsIssue {
                kind: TlsIssueKind::WeakCipher,
                severity: if weak.is_empty() {
                    Severity::Low
                } else {
                    Severity::Medium
                },
                detail: names_detail(weak.into_iter().chain(medium)),
            });
        }
        if let Some(cert) = &self.cert {
            let key = cert
                .key_type
                .as_deref()
                .unwrap_or_default()
                .to_ascii_uppercase();
            if let Some(bits) = cert.key_bits {
                let floor = if key.starts_with("EC") { 224 } else { 2048 };
                if bits < floor && !key.is_empty() {
                    issues.push(TlsIssue {
                        kind: TlsIssueKind::WeakKey,
                        severity: Severity::Medium,
                        detail: format!("{key} {bits} bits"),
                    });
                }
            }
            if let Some(sig) = &cert.signature_algorithm {
                let low = sig.to_ascii_lowercase();
                if low.contains("md5") || low.contains("md2") || low.contains("sha1") {
                    issues.push(TlsIssue {
                        kind: TlsIssueKind::WeakSignature,
                        severity: Severity::Low,
                        detail: sig.clone(),
                    });
                }
            }
            if cert.self_signed == Some(true) {
                issues.push(TlsIssue {
                    kind: TlsIssueKind::SelfSigned,
                    severity: Severity::Low,
                    detail: cert.subject.clone().unwrap_or_default(),
                });
            }
            if cert.expired == Some(true) {
                issues.push(TlsIssue {
                    kind: TlsIssueKind::Expired,
                    severity: Severity::Low,
                    detail: cert.not_after.clone().unwrap_or_default(),
                });
            }
        }
        if !self.heartbleed.is_empty() {
            issues.push(TlsIssue {
                kind: TlsIssueKind::Heartbleed,
                severity: Severity::High,
                detail: names_detail(self.heartbleed.iter().map(String::as_str)),
            });
        }
        if self.insecure_renegotiation {
            issues.push(TlsIssue {
                kind: TlsIssueKind::InsecureRenegotiation,
                severity: Severity::Low,
                detail: String::new(),
            });
        }
        if self.compression {
            issues.push(TlsIssue {
                kind: TlsIssueKind::Compression,
                severity: Severity::Low,
                detail: String::new(),
            });
        }
        // Most severe first; the kind order breaks ties (stable sort).
        issues.sort_by_key(|i| std::cmp::Reverse(i.severity));
        self.issues = issues;
    }

    /// The most severe issue's severity, if any.
    pub fn worst(&self) -> Option<Severity> {
        self.issues.iter().map(|i| i.severity).max()
    }

    /// Enabled protocol names, oldest first as reported.
    pub fn enabled_protocols(&self) -> Vec<&str> {
        self.protocols
            .iter()
            .filter(|p| p.enabled)
            .map(|p| p.name.as_str())
            .collect()
    }
}

/// A stored sslscan result of one job, under its service.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TlsRecord {
    /// Row id.
    pub id: i64,
    /// The job that produced it.
    pub job_id: JobId,
    /// The service it is about.
    pub service_id: ServiceId,
    /// When it was stored.
    pub at: SystemTime,
    /// The result.
    pub result: TlsResult,
}

/// Where a TLS finding is about, for [`TlsRecord::finding_draft`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TlsFindingTarget {
    /// The host label (address or validated name).
    pub host: String,
    /// The port.
    pub port: u16,
    /// The service name (`https`, `smtp`), if known.
    pub service: Option<String>,
}

/// Longest description line taken from tool text.
const MAX_DETAIL_CHARS: usize = 300;

pub(super) fn cut_detail(s: &str) -> String {
    if s.chars().count() <= MAX_DETAIL_CHARS {
        return s.to_owned();
    }
    let mut out: String = s.chars().take(MAX_DETAIL_CHARS - 1).collect();
    out.push('…');
    out
}

/// Markdown-inert form of tool text for a description: control and
/// invisible characters become `\u{…}` escapes (so the text stays on its
/// bullet's line, where no block syntax can start), and the punctuation
/// that has inline meaning is backslash-escaped, so a certificate subject
/// cannot form links, images, HTML, emphasis, code or tables (the findings
/// export escapes again). Punctuation that only matters at a line start
/// (`-`, `+`, `#`) is left alone: cipher names read as they are.
pub(super) fn inert(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        if c.is_control() || crate::http::display::is_hidden_char(c) {
            out.push_str(&format!("\\u{{{:x}}}", u32::from(c)));
        } else if "\\`*_[]<>|~&".contains(c) {
            out.push('\\');
            out.push(c);
        } else {
            out.push(c);
        }
    }
    out
}

/// A finding asset's scheme from an nmap service name (untrusted): `ssl/`
/// dropped (`ssl/http` is `https`), lower case, and only when it is a
/// plain scheme word (letters, digits, `+`, `-`, `.`; at most 32 bytes).
fn asset_scheme(name: &str) -> Option<String> {
    let low = name.to_ascii_lowercase();
    let (tls, rest) = match low.strip_prefix("ssl/") {
        Some(r) => (true, r),
        None => (false, low.as_str()),
    };
    let scheme = if tls && rest == "http" { "https" } else { rest };
    (!scheme.is_empty()
        && scheme.len() <= 32
        && scheme
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'-' | b'.')))
    .then(|| scheme.to_owned())
}

impl TlsRecord {
    /// Whether "Create finding" has something to say: any issue.
    pub fn is_weak(&self) -> bool {
        !self.result.issues.is_empty()
    }

    /// The prefilled draft for "Create finding" from this result: title,
    /// the most severe issue's severity, one asset (the service), the CWEs
    /// of every issue (326/327 first), a description listing the issues,
    /// generic remediation and the job as origin. `None` without issues.
    pub fn finding_draft(&self, at: &TlsFindingTarget, author: &str) -> Option<FindingDraft> {
        let worst = self.result.worst()?;
        let host = at.host.to_ascii_lowercase();
        let authority = if host.contains(':') {
            format!("[{host}]:{}", at.port)
        } else {
            format!("{host}:{}", at.port)
        };
        let mut d = FindingDraft::titled(format!("Weak TLS configuration on {authority}"));
        d.severity = worst;
        d.assets.push(Asset {
            host,
            port: Some(at.port),
            scheme: at.service.as_deref().and_then(asset_scheme),
            service_ref: Some(self.service_id.0.to_string()),
            ..Asset::default()
        });
        let mut cwes: Vec<u32> = self.result.issues.iter().map(|i| i.kind.cwe()).collect();
        cwes.sort_by_key(|c| (!matches!(c, 326 | 327), *c));
        cwes.dedup();
        d.references = cwes.into_iter().map(Reference::Cwe).collect();
        if self
            .result
            .issues
            .iter()
            .any(|i| i.kind == TlsIssueKind::Heartbleed)
        {
            d.references
                .push(Reference::Cve("CVE-2014-0160".to_owned()));
        }
        let mut text = format!(
            "sslscan (job #{}) reported these weaknesses on {authority}:\n\n",
            self.job_id.0
        );
        for i in &self.result.issues {
            let detail = cut_detail(&i.detail);
            if detail.is_empty() {
                text.push_str(&format!("- {} ({})\n", i.kind.label(), i.severity.label()));
            } else {
                text.push_str(&format!(
                    "- {} ({}): {}\n",
                    i.kind.label(),
                    i.severity.label(),
                    inert(&detail)
                ));
            }
        }
        d.description = text;
        d.remediation = "Disable SSL 3.0, TLS 1.0 and TLS 1.1 and every null, anonymous, \
            export or other weak cipher suite; offer TLS 1.2 and 1.3 with AEAD suites only. \
            Serve a certificate from a trusted CA with a 2048-bit (or larger) RSA or a \
            P-256 (or larger) EC key and a SHA-256 (or stronger) signature, and renew it \
            before it expires."
            .to_owned();
        d.tags.insert("tls".to_owned());
        d.author = author.to_owned();
        d.origin = Some(Origin {
            kind: OriginKind::Job,
            reference: format!("Job #{}", self.job_id.0),
        });
        Some(d)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn proto(name: &str, enabled: bool) -> TlsProtocol {
        TlsProtocol {
            name: name.to_owned(),
            enabled,
        }
    }

    fn cipher(name: &str, bits: u16, strength: CipherStrength) -> TlsCipher {
        TlsCipher {
            protocol: "TLSv1.2".to_owned(),
            name: name.to_owned(),
            bits: Some(bits),
            strength,
            preferred: false,
        }
    }

    fn weak() -> TlsResult {
        let mut r = TlsResult {
            host: "192.0.2.10".to_owned(),
            port: Some(443),
            protocols: vec![
                proto("SSLv3", false),
                proto("TLSv1.0", true),
                proto("TLSv1.2", true),
            ],
            ciphers: vec![
                cipher("ECDHE-RSA-AES128-GCM-SHA256", 128, CipherStrength::Strong),
                cipher("DES-CBC3-SHA", 112, CipherStrength::Medium),
                cipher("RC4-MD5", 128, CipherStrength::Medium),
                cipher("EXP-RC4-MD5", 40, CipherStrength::Weak),
            ],
            cert: Some(TlsCert {
                subject: Some("[evil](http://x) <b>".to_owned()),
                key_type: Some("RSA".to_owned()),
                key_bits: Some(1024),
                signature_algorithm: Some("sha1WithRSAEncryption".to_owned()),
                self_signed: Some(true),
                expired: Some(false),
                ..TlsCert::default()
            }),
            ..TlsResult::default()
        };
        r.assess();
        r
    }

    #[test]
    fn assess_reads_weaknesses() {
        let r = weak();
        let kinds: Vec<TlsIssueKind> = r.issues.iter().map(|i| i.kind).collect();
        assert_eq!(
            kinds,
            vec![
                TlsIssueKind::WeakCipher,
                TlsIssueKind::WeakKey,
                TlsIssueKind::LegacyProtocol,
                TlsIssueKind::WeakSignature,
                TlsIssueKind::SelfSigned,
            ]
        );
        assert_eq!(r.worst(), Some(Severity::Medium));
        let wc = &r.issues[0];
        assert_eq!(wc.detail, "DES-CBC3-SHA, EXP-RC4-MD5, RC4-MD5");
        assert_eq!(r.issues[2].detail, "TLSv1.0");
        assert_eq!(r.issues[2].severity, Severity::Low);
    }

    #[test]
    fn strong_result_has_no_issues() {
        let mut r = TlsResult {
            protocols: vec![proto("TLSv1.2", true), proto("TLSv1.3", true)],
            ciphers: vec![cipher(
                "TLS_AES_256_GCM_SHA384",
                256,
                CipherStrength::Strong,
            )],
            cert: Some(TlsCert {
                key_type: Some("EC".to_owned()),
                key_bits: Some(256),
                signature_algorithm: Some("ecdsa-with-SHA256".to_owned()),
                self_signed: Some(false),
                expired: Some(false),
                ..TlsCert::default()
            }),
            ..TlsResult::default()
        };
        r.assess();
        assert!(r.issues.is_empty(), "{:?}", r.issues);
        assert_eq!(r.worst(), None);
    }

    #[test]
    fn finding_draft_is_prefilled_and_inert() {
        let rec = TlsRecord {
            id: 1,
            job_id: JobId(7),
            service_id: ServiceId(12),
            at: SystemTime::UNIX_EPOCH,
            result: weak(),
        };
        let at = TlsFindingTarget {
            host: "192.0.2.10".to_owned(),
            port: 443,
            service: Some("https".to_owned()),
        };
        let d = rec.finding_draft(&at, "tester").unwrap();
        assert_eq!(d.title, "Weak TLS configuration on 192.0.2.10:443");
        assert_eq!(d.severity, Severity::Medium);
        assert_eq!(
            d.references,
            vec![
                Reference::Cwe(326),
                Reference::Cwe(327),
                Reference::Cwe(295)
            ]
        );
        assert_eq!(d.assets[0].service_ref.as_deref(), Some("12"));
        assert_eq!(d.assets[0].scheme.as_deref(), Some("https"));
        assert_eq!(asset_scheme("ssl/http").as_deref(), Some("https"));
        assert_eq!(asset_scheme("SMTP").as_deref(), Some("smtp"));
        assert_eq!(asset_scheme("a b\u{1b}"), None);
        assert_eq!(asset_scheme("ssl/"), None);
        assert_eq!(d.origin.as_ref().unwrap().kind, OriginKind::Job);
        assert!(d.description.contains("job #7"));
        assert!(d.description.contains("\\[evil\\](http://x) \\<b\\>"));
        // Regression (S5 QA): cipher names are not littered with escapes.
        assert!(
            d.description.contains("DES-CBC3-SHA, EXP-RC4-MD5"),
            "{}",
            d.description
        );
        let lines: Vec<&str> = d.description.lines().collect();
        assert!(
            lines.iter().skip(2).all(|l| l.starts_with("- ")),
            "{lines:?}"
        );
        assert!(d.clone().normalise().is_ok());
        let mut fine = rec.clone();
        fine.result.issues.clear();
        assert!(fine.finding_draft(&at, "t").is_none());
        let v6 = TlsFindingTarget {
            host: "2001:DB8::1".to_owned(),
            ..at
        };
        assert_eq!(
            rec.finding_draft(&v6, "t").unwrap().title,
            "Weak TLS configuration on [2001:db8::1]:443"
        );
    }
}
