//! CVSS v4.0 vectors: parse, validate, canonicalise and score.
//!
//! A [`Cvss4`] can only be built from a vector string ([`Cvss4::parse`]) or
//! by changing one metric of another ([`Cvss4::with_metric`]); its score is
//! always computed, never typed. Validation is hexe's own and strict:
//! the prefix must be `CVSS:4.0`, metric keys and values are case-sensitive
//! as in the specification, unknown or duplicate metrics and missing
//! mandatory (Base) metrics are rejected with a typed [`CvssError`]. Metrics
//! may come in any order; the stored vector is canonical (specification
//! order, `X` / "Not Defined" values dropped), so two spellings of the same
//! assessment compare equal.
//!
//! Scoring (MacroVector lookup plus interpolation, FIRST CVSS v4.0
//! specification §8) is delegated to RustSec's `cvss` crate, fed the
//! canonical vector this module has already validated. The metric catalogue
//! ([`METRICS`]) drives validation here and the metric pickers in the UI.

use std::fmt;

use serde::{Deserialize, Serialize};

use super::Severity;

/// The only vector prefix accepted.
pub const PREFIX: &str = "CVSS:4.0";
/// Longest vector string accepted (a full vector is about 200 bytes).
pub const MAX_VECTOR_LEN: usize = 512;

/// The metric groups of CVSS v4.0.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MetricGroup {
    /// Base (exploitability and impact); all mandatory.
    Base,
    /// Threat (exploit maturity).
    Threat,
    /// Environmental (security requirements and modified base metrics).
    Environmental,
    /// Supplemental (never changes the score).
    Supplemental,
}

/// One metric of the catalogue.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MetricDef {
    /// Abbreviation as written in the vector (`AV`).
    pub key: &'static str,
    /// Full name (`Attack Vector`).
    pub name: &'static str,
    /// Its group.
    pub group: MetricGroup,
    /// Allowed values, abbreviation and name. Optional metrics list `X`
    /// ("Not Defined") first.
    pub values: &'static [(&'static str, &'static str)],
}

impl MetricDef {
    /// Whether a vector must carry this metric.
    pub fn mandatory(&self) -> bool {
        self.group == MetricGroup::Base
    }
}

const X: (&str, &str) = ("X", "Not Defined");
const CIA: &[(&str, &str)] = &[("H", "High"), ("L", "Low"), ("N", "None")];
const MOD_CIA: &[(&str, &str)] = &[X, ("H", "High"), ("L", "Low"), ("N", "None")];
const REQ: &[(&str, &str)] = &[X, ("H", "High"), ("M", "Medium"), ("L", "Low")];
const MOD_SUB_IA: &[(&str, &str)] = &[
    X,
    ("S", "Safety"),
    ("H", "High"),
    ("L", "Low"),
    ("N", "Negligible"),
];

const fn m(
    key: &'static str,
    name: &'static str,
    group: MetricGroup,
    values: &'static [(&'static str, &'static str)],
) -> MetricDef {
    MetricDef {
        key,
        name,
        group,
        values,
    }
}

/// Every CVSS v4.0 metric, in the order the specification writes them.
pub const METRICS: &[MetricDef] = {
    use MetricGroup::{Base as B, Environmental as E, Supplemental as S, Threat as T};
    &[
        m(
            "AV",
            "Attack Vector",
            B,
            &[
                ("N", "Network"),
                ("A", "Adjacent"),
                ("L", "Local"),
                ("P", "Physical"),
            ],
        ),
        m("AC", "Attack Complexity", B, &[("L", "Low"), ("H", "High")]),
        m(
            "AT",
            "Attack Requirements",
            B,
            &[("N", "None"), ("P", "Present")],
        ),
        m(
            "PR",
            "Privileges Required",
            B,
            &[("N", "None"), ("L", "Low"), ("H", "High")],
        ),
        m(
            "UI",
            "User Interaction",
            B,
            &[("N", "None"), ("P", "Passive"), ("A", "Active")],
        ),
        m("VC", "Vulnerable System Confidentiality", B, CIA),
        m("VI", "Vulnerable System Integrity", B, CIA),
        m("VA", "Vulnerable System Availability", B, CIA),
        m("SC", "Subsequent System Confidentiality", B, CIA),
        m("SI", "Subsequent System Integrity", B, CIA),
        m("SA", "Subsequent System Availability", B, CIA),
        m(
            "E",
            "Exploit Maturity",
            T,
            &[X, ("A", "Attacked"), ("P", "POC"), ("U", "Unreported")],
        ),
        m("CR", "Confidentiality Requirement", E, REQ),
        m("IR", "Integrity Requirement", E, REQ),
        m("AR", "Availability Requirement", E, REQ),
        m(
            "MAV",
            "Modified Attack Vector",
            E,
            &[
                X,
                ("N", "Network"),
                ("A", "Adjacent"),
                ("L", "Local"),
                ("P", "Physical"),
            ],
        ),
        m(
            "MAC",
            "Modified Attack Complexity",
            E,
            &[X, ("L", "Low"), ("H", "High")],
        ),
        m(
            "MAT",
            "Modified Attack Requirements",
            E,
            &[X, ("N", "None"), ("P", "Present")],
        ),
        m(
            "MPR",
            "Modified Privileges Required",
            E,
            &[X, ("N", "None"), ("L", "Low"), ("H", "High")],
        ),
        m(
            "MUI",
            "Modified User Interaction",
            E,
            &[X, ("N", "None"), ("P", "Passive"), ("A", "Active")],
        ),
        m(
            "MVC",
            "Modified Vulnerable System Confidentiality",
            E,
            MOD_CIA,
        ),
        m("MVI", "Modified Vulnerable System Integrity", E, MOD_CIA),
        m("MVA", "Modified Vulnerable System Availability", E, MOD_CIA),
        m(
            "MSC",
            "Modified Subsequent System Confidentiality",
            E,
            MOD_CIA,
        ),
        m("MSI", "Modified Subsequent System Integrity", E, MOD_SUB_IA),
        m(
            "MSA",
            "Modified Subsequent System Availability",
            E,
            MOD_SUB_IA,
        ),
        m(
            "S",
            "Safety",
            S,
            &[X, ("N", "Negligible"), ("P", "Present")],
        ),
        m("AU", "Automatable", S, &[X, ("N", "No"), ("Y", "Yes")]),
        m(
            "R",
            "Recovery",
            S,
            &[X, ("A", "Automatic"), ("U", "User"), ("I", "Irrecoverable")],
        ),
        m(
            "V",
            "Value Density",
            S,
            &[X, ("D", "Diffuse"), ("C", "Concentrated")],
        ),
        m(
            "RE",
            "Vulnerability Response Effort",
            S,
            &[X, ("L", "Low"), ("M", "Moderate"), ("H", "High")],
        ),
        m(
            "U",
            "Provider Urgency",
            S,
            &[
                X,
                ("Clear", "Clear"),
                ("Green", "Green"),
                ("Amber", "Amber"),
                ("Red", "Red"),
            ],
        ),
    ]
};

/// The catalogue entry for `key`, if it is a CVSS v4.0 metric.
pub fn metric(key: &str) -> Option<&'static MetricDef> {
    METRICS.iter().find(|d| d.key == key)
}

/// Which metric groups a score was computed from (specification §1.3:
/// shown next to every score).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Nomenclature {
    /// Base metrics only.
    #[serde(rename = "CVSS-B")]
    B,
    /// Base and Threat.
    #[serde(rename = "CVSS-BT")]
    BT,
    /// Base and Environmental.
    #[serde(rename = "CVSS-BE")]
    BE,
    /// Base, Threat and Environmental.
    #[serde(rename = "CVSS-BTE")]
    BTE,
}

impl Nomenclature {
    /// `CVSS-B`, `CVSS-BT`, `CVSS-BE` or `CVSS-BTE`.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::B => "CVSS-B",
            Self::BT => "CVSS-BT",
            Self::BE => "CVSS-BE",
            Self::BTE => "CVSS-BTE",
        }
    }
}

impl fmt::Display for Nomenclature {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Why a vector was refused. Quoted input is cut to a few characters.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum CvssError {
    /// Nothing (or only whitespace) was given.
    #[error("empty CVSS vector")]
    Empty,
    /// Longer than [`MAX_VECTOR_LEN`].
    #[error("CVSS vector is {0} bytes long (at most {MAX_VECTOR_LEN})")]
    TooLong(usize),
    /// Does not start with `CVSS:4.0`.
    #[error("not a CVSS 4.0 vector (it must start with {PREFIX})")]
    Prefix,
    /// A component is not `KEY:VALUE`.
    #[error("malformed CVSS component {0:?}")]
    Malformed(String),
    /// A metric CVSS v4.0 does not define.
    #[error("unknown CVSS 4.0 metric {0:?}")]
    UnknownMetric(String),
    /// A value the metric does not allow.
    #[error("invalid value {value:?} for CVSS metric {metric}")]
    InvalidValue {
        /// The metric.
        metric: &'static str,
        /// The value given.
        value: String,
    },
    /// The same metric twice.
    #[error("CVSS metric {0} appears twice")]
    Duplicate(&'static str),
    /// A mandatory (Base) metric is absent.
    #[error("CVSS vector lacks the mandatory metric {0}")]
    Missing(&'static str),
    /// The scoring library refused a vector this module accepted (a bug).
    #[error("CVSS vector could not be scored")]
    Unscorable,
}

/// A validated CVSS v4.0 vector with its computed score.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Cvss4 {
    /// Canonical vector string.
    vector: String,
    /// Metric values in [`METRICS`] order (`None`: not given or `X`).
    values: [Option<&'static str>; METRIC_COUNT],
    /// Score × 10 (0..=100).
    score_tenths: u8,
    nomenclature: Nomenclature,
}

const METRIC_COUNT: usize = 32;
const _: () = assert!(METRICS.len() == METRIC_COUNT);

impl Cvss4 {
    /// Parses and validates `text` (surrounding whitespace is ignored) and
    /// computes its score.
    pub fn parse(text: &str) -> Result<Self, CvssError> {
        let text = text.trim();
        if text.is_empty() {
            return Err(CvssError::Empty);
        }
        if text.len() > MAX_VECTOR_LEN {
            return Err(CvssError::TooLong(text.len()));
        }
        let mut parts = text.split('/');
        if parts.next() != Some(PREFIX) {
            return Err(CvssError::Prefix);
        }
        let mut values: [Option<&'static str>; METRIC_COUNT] = [None; METRIC_COUNT];
        let mut seen = [false; METRIC_COUNT];
        for part in parts {
            let Some((key, value)) = part.split_once(':') else {
                return Err(CvssError::Malformed(clip(part)));
            };
            let Some(index) = METRICS.iter().position(|d| d.key == key) else {
                return Err(CvssError::UnknownMetric(clip(key)));
            };
            // In bounds: `index` comes from a position in METRICS.
            let def = &METRICS[index];
            let Some(&(allowed, _)) = def.values.iter().find(|(v, _)| *v == value) else {
                return Err(CvssError::InvalidValue {
                    metric: def.key,
                    value: clip(value),
                });
            };
            if std::mem::replace(&mut seen[index], true) {
                return Err(CvssError::Duplicate(def.key));
            }
            values[index] = (allowed != "X").then_some(allowed);
        }
        Self::from_values(values)
    }

    /// Builds from metric values in [`METRICS`] order; checks the
    /// mandatory metrics and scores.
    fn from_values(values: [Option<&'static str>; METRIC_COUNT]) -> Result<Self, CvssError> {
        for (def, value) in METRICS.iter().zip(values.iter()) {
            if def.mandatory() && value.is_none() {
                return Err(CvssError::Missing(def.key));
            }
        }
        let mut vector = String::from(PREFIX);
        for (def, value) in METRICS.iter().zip(values.iter()) {
            if let Some(v) = value {
                vector.push('/');
                vector.push_str(def.key);
                vector.push(':');
                vector.push_str(v);
            }
        }
        let has = |group: MetricGroup| {
            METRICS
                .iter()
                .zip(values.iter())
                .any(|(d, v)| d.group == group && v.is_some())
        };
        let nomenclature = match (has(MetricGroup::Threat), has(MetricGroup::Environmental)) {
            (false, false) => Nomenclature::B,
            (true, false) => Nomenclature::BT,
            (false, true) => Nomenclature::BE,
            (true, true) => Nomenclature::BTE,
        };
        // The library only ever sees a canonical vector this module has
        // validated (every Base metric present, every value allowed), so
        // its scoring path never meets the inputs it would panic on.
        let parsed: cvss::v4::Vector = vector.parse().map_err(|_| CvssError::Unscorable)?;
        let score = parsed.score().value();
        if !score.is_finite() {
            return Err(CvssError::Unscorable);
        }
        let score_tenths = (score.clamp(0.0, 10.0) * 10.0).round() as u8;
        Ok(Self {
            vector,
            values,
            score_tenths,
            nomenclature,
        })
    }

    /// The canonical vector string.
    pub fn vector(&self) -> &str {
        &self.vector
    }

    /// The score, 0.0 to 10.0 with one decimal.
    pub fn score(&self) -> f32 {
        f32::from(self.score_tenths) / 10.0
    }

    /// The score × 10 (exact; 93 for 9.3).
    pub fn score_tenths(&self) -> u8 {
        self.score_tenths
    }

    /// Which metric groups the score covers.
    pub fn nomenclature(&self) -> Nomenclature {
        self.nomenclature
    }

    /// The qualitative severity of the score (specification §1.4).
    pub fn severity(&self) -> Severity {
        Severity::from_score_tenths(self.score_tenths)
    }

    /// The value of metric `key` (`None`: unknown metric, not given, `X`).
    pub fn metric(&self, key: &str) -> Option<&'static str> {
        let index = METRICS.iter().position(|d| d.key == key)?;
        self.values.get(index).copied().flatten()
    }

    /// Every metric given, in specification order.
    pub fn metrics(&self) -> impl Iterator<Item = (&'static MetricDef, &'static str)> + '_ {
        METRICS
            .iter()
            .zip(self.values.iter())
            .filter_map(|(d, v)| v.map(|v| (d, v)))
    }

    /// A copy with metric `key` set to `value` (`X` clears an optional
    /// metric) and the score recomputed.
    pub fn with_metric(&self, key: &str, value: &str) -> Result<Self, CvssError> {
        let Some(index) = METRICS.iter().position(|d| d.key == key) else {
            return Err(CvssError::UnknownMetric(clip(key)));
        };
        let def = &METRICS[index];
        let Some(&(allowed, _)) = def.values.iter().find(|(v, _)| *v == value) else {
            return Err(CvssError::InvalidValue {
                metric: def.key,
                value: clip(value),
            });
        };
        let mut values = self.values;
        values[index] = (allowed != "X").then_some(allowed);
        Self::from_values(values)
    }
}

impl fmt::Display for Cvss4 {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:.1} ({})", self.score(), self.nomenclature)
    }
}

/// Wire form: the vector plus, for readers, the score and nomenclature.
/// Only the vector is read back; the score is always recomputed.
#[derive(Serialize, Deserialize)]
struct Wire {
    vector: String,
    #[serde(default, skip_deserializing)]
    score: f32,
    #[serde(default, skip_deserializing)]
    nomenclature: Option<Nomenclature>,
}

impl Serialize for Cvss4 {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        Wire {
            vector: self.vector.clone(),
            score: self.score(),
            nomenclature: Some(self.nomenclature),
        }
        .serialize(s)
    }
}

impl<'de> Deserialize<'de> for Cvss4 {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let wire = Wire::deserialize(d)?;
        Cvss4::parse(&wire.vector).map_err(serde::de::Error::custom)
    }
}

/// At most 16 characters of untrusted input, for error messages.
fn clip(s: &str) -> String {
    s.chars().take(16).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every example of FIRST's "CVSS v4.0 Examples" document
    /// (<https://www.first.org/cvss/v4.0/examples>) with the v4.0 score of
    /// its summary table. (Some per-example headings on that page carry
    /// older values, e.g. 8.6 and 9.4 for the 7.0 and 9.3 rows below; the
    /// summary tables agree with FIRST's current calculator.)
    const FIRST_EXAMPLES: &[(&str, u8)] = &[
        ("CVSS:4.0/AV:L/AC:L/AT:N/PR:N/UI:A/VC:L/VI:N/VA:N/SC:N/SI:N/SA:N", 46),
        ("CVSS:4.0/AV:N/AC:L/AT:N/PR:L/UI:P/VC:N/VI:N/VA:N/SC:L/SI:L/SA:N", 51),
        ("CVSS:4.0/AV:N/AC:L/AT:N/PR:N/UI:A/VC:N/VI:L/VA:N/SC:N/SI:N/SA:N", 51),
        ("CVSS:4.0/AV:N/AC:L/AT:N/PR:N/UI:A/VC:N/VI:N/VA:N/SC:L/SI:L/SA:N", 51),
        ("CVSS:4.0/AV:P/AC:L/AT:P/PR:N/UI:N/VC:H/VI:H/VA:H/SC:N/SI:N/SA:N", 54),
        ("CVSS:4.0/AV:N/AC:H/AT:P/PR:N/UI:N/VC:H/VI:H/VA:H/SC:N/SI:N/SA:N/E:P/MAC:L/MAT:N/MVC:N/MVI:N/MVA:L", 55),
        ("CVSS:4.0/AV:L/AC:L/AT:N/PR:H/UI:N/VC:N/VI:N/VA:N/SC:H/SI:N/SA:N", 59),
        ("CVSS:4.0/AV:A/AC:L/AT:N/PR:N/UI:N/VC:N/VI:L/VA:N/SC:H/SI:N/SA:H", 64),
        ("CVSS:4.0/AV:N/AC:L/AT:N/PR:H/UI:N/VC:H/VI:N/VA:N/SC:N/SI:N/SA:N", 69),
        ("CVSS:4.0/AV:N/AC:L/AT:N/PR:N/UI:N/VC:N/VI:L/VA:N/SC:L/SI:L/SA:L", 69),
        ("CVSS:4.0/AV:N/AC:L/AT:N/PR:N/UI:N/VC:N/VI:L/VA:N/SC:L/SI:L/SA:L/MSI:N/MSA:N", 69),
        ("CVSS:4.0/AV:N/AC:L/AT:N/PR:N/UI:N/VC:N/VI:N/VA:N/SC:L/SI:L/SA:N", 69),
        ("CVSS:4.0/AV:P/AC:L/AT:N/PR:N/UI:N/VC:H/VI:H/VA:H/SC:N/SI:N/SA:N", 70),
        ("CVSS:4.0/AV:L/AC:L/AT:P/PR:H/UI:N/VC:H/VI:H/VA:H/SC:N/SI:N/SA:N/R:I", 71),
        ("CVSS:4.0/AV:N/AC:L/AT:N/PR:L/UI:N/VC:H/VI:N/VA:N/SC:N/SI:N/SA:N", 71),
        ("CVSS:4.0/AV:L/AC:L/AT:P/PR:L/UI:N/VC:H/VI:H/VA:H/SC:N/SI:N/SA:N", 73),
        ("CVSS:4.0/AV:N/AC:L/AT:P/PR:L/UI:N/VC:H/VI:H/VA:H/SC:N/SI:N/SA:N", 77),
        ("CVSS:4.0/AV:N/AC:H/AT:P/PR:N/UI:N/VC:H/VI:H/VA:H/SC:N/SI:N/SA:N/E:P", 82),
        ("CVSS:4.0/AV:N/AC:L/AT:P/PR:N/UI:N/VC:H/VI:N/VA:N/SC:N/SI:N/SA:N", 82),
        ("CVSS:4.0/AV:P/AC:L/AT:N/PR:N/UI:N/VC:H/VI:H/VA:H/SC:N/SI:H/SA:N/S:P/V:D", 83),
        ("CVSS:4.0/AV:L/AC:L/AT:N/PR:H/UI:N/VC:H/VI:H/VA:H/SC:N/SI:N/SA:N/R:I", 84),
        ("CVSS:4.0/AV:L/AC:L/AT:N/PR:N/UI:P/VC:H/VI:H/VA:H/SC:N/SI:N/SA:N", 85),
        ("CVSS:4.0/AV:N/AC:L/AT:N/PR:L/UI:A/VC:H/VI:H/VA:H/SC:L/SI:L/SA:N", 85),
        ("CVSS:4.0/AV:N/AC:L/AT:N/PR:N/UI:N/VC:H/VI:N/VA:N/SC:N/SI:N/SA:N", 87),
        ("CVSS:4.0/AV:N/AC:L/AT:P/PR:N/UI:N/VC:H/VI:H/VA:H/SC:N/SI:N/SA:N/E:A", 92),
        ("CVSS:4.0/AV:N/AC:L/AT:N/PR:N/UI:N/VC:H/VI:H/VA:H/SC:N/SI:N/SA:N", 93),
        ("CVSS:4.0/AV:N/AC:L/AT:N/PR:N/UI:N/VC:H/VI:H/VA:H/SC:N/SI:N/SA:N/E:A", 93),
        ("CVSS:4.0/AV:N/AC:L/AT:N/PR:N/UI:N/VC:N/VI:H/VA:N/SC:H/SI:H/SA:H", 93),
        ("CVSS:4.0/AV:L/AC:L/AT:N/PR:N/UI:N/VC:H/VI:H/VA:H/SC:H/SI:H/SA:H", 94),
        ("CVSS:4.0/AV:N/AC:L/AT:N/PR:L/UI:N/VC:H/VI:H/VA:H/SC:H/SI:H/SA:H/S:P/AU:Y/V:C/RE:L", 94),
    ];

    #[test]
    fn first_examples_score_exactly() {
        let mut wrong = Vec::new();
        for (vector, tenths) in FIRST_EXAMPLES {
            let c = Cvss4::parse(vector).unwrap_or_else(|e| panic!("{vector}: {e}"));
            if c.score_tenths() != *tenths {
                wrong.push(format!("{vector}: {} != {tenths}", c.score_tenths()));
            }
            assert_eq!(c.vector(), *vector, "already canonical");
        }
        assert!(wrong.is_empty(), "{wrong:#?}");
    }

    #[test]
    fn extremes() {
        let none = Cvss4::parse("CVSS:4.0/AV:N/AC:L/AT:N/PR:N/UI:N/VC:N/VI:N/VA:N/SC:N/SI:N/SA:N")
            .unwrap();
        assert_eq!(none.score_tenths(), 0);
        assert_eq!(none.severity(), Severity::None);
        let max = Cvss4::parse("CVSS:4.0/AV:N/AC:L/AT:N/PR:N/UI:N/VC:H/VI:H/VA:H/SC:H/SI:H/SA:H")
            .unwrap();
        assert_eq!(max.score_tenths(), 100);
        assert_eq!(max.severity(), Severity::Critical);
        assert_eq!(max.to_string(), "10.0 (CVSS-B)");
    }

    #[test]
    fn severity_follows_score() {
        let s = |t| Severity::from_score_tenths(t);
        assert_eq!(s(0), Severity::None);
        assert_eq!(s(1), Severity::Low);
        assert_eq!(s(39), Severity::Low);
        assert_eq!(s(40), Severity::Medium);
        assert_eq!(s(69), Severity::Medium);
        assert_eq!(s(70), Severity::High);
        assert_eq!(s(89), Severity::High);
        assert_eq!(s(90), Severity::Critical);
        assert_eq!(s(100), Severity::Critical);
        let c = Cvss4::parse("CVSS:4.0/AV:N/AC:L/AT:N/PR:L/UI:N/VC:H/VI:N/VA:N/SC:N/SI:N/SA:N")
            .unwrap();
        assert_eq!((c.score_tenths(), c.severity()), (71, Severity::High));
    }

    const BASE: &str = "CVSS:4.0/AV:N/AC:L/AT:N/PR:N/UI:N/VC:H/VI:H/VA:H/SC:N/SI:N/SA:N";

    #[test]
    fn canonicalises_order_and_drops_not_defined() {
        let shuffled = "CVSS:4.0/SA:N/AC:L/E:X/AV:N/AT:N/PR:N/UI:N/VC:H/VI:H/VA:H/SC:N/SI:N/CR:X";
        let c = Cvss4::parse(&format!("  {shuffled}\n")).unwrap();
        assert_eq!(c.vector(), BASE);
        assert_eq!(c.nomenclature(), Nomenclature::B);
        assert_eq!(c, Cvss4::parse(BASE).unwrap());
    }

    #[test]
    fn nomenclature_tracks_groups() {
        let n = |extra: &str| {
            Cvss4::parse(&format!("{BASE}{extra}"))
                .unwrap()
                .nomenclature()
        };
        assert_eq!(n(""), Nomenclature::B);
        assert_eq!(n("/E:A"), Nomenclature::BT);
        assert_eq!(n("/CR:H"), Nomenclature::BE);
        assert_eq!(n("/E:P/MAV:L"), Nomenclature::BTE);
        assert_eq!(
            n("/S:P/U:Red"),
            Nomenclature::B,
            "supplemental never counts"
        );
    }

    #[test]
    fn rejects_bad_vectors() {
        let e = |s: &str| Cvss4::parse(s).unwrap_err();
        assert_eq!(e(""), CvssError::Empty);
        assert_eq!(e("   "), CvssError::Empty);
        assert_eq!(
            e(&"A".repeat(MAX_VECTOR_LEN + 1)),
            CvssError::TooLong(MAX_VECTOR_LEN + 1)
        );
        assert_eq!(
            e("CVSS:3.1/AV:N/AC:L/PR:N/UI:N/S:U/C:H/I:H/A:H"),
            CvssError::Prefix
        );
        assert_eq!(e("cvss:4.0/AV:N"), CvssError::Prefix);
        assert_eq!(
            e(&format!("{BASE}/XX:Y")),
            CvssError::UnknownMetric("XX".into())
        );
        assert_eq!(
            e(&format!("{BASE}/av:N")),
            CvssError::UnknownMetric("av".into())
        );
        assert_eq!(
            e(&BASE.replace("AV:N", "AV:F")),
            CvssError::InvalidValue {
                metric: "AV",
                value: "F".into()
            }
        );
        assert_eq!(
            e(&BASE.replace("AV:N", "AV:X")),
            CvssError::InvalidValue {
                metric: "AV",
                value: "X".into()
            },
            "Base metrics have no Not Defined"
        );
        assert_eq!(e(&format!("{BASE}/AV:N")), CvssError::Duplicate("AV"));
        assert_eq!(e(&format!("{BASE}/E:A/E:X")), CvssError::Duplicate("E"));
        assert_eq!(e(&BASE.replace("/AC:L", "")), CvssError::Missing("AC"));
        assert_eq!(e("CVSS:4.0"), CvssError::Missing("AV"));
        assert_eq!(e(&format!("{BASE}/")), CvssError::Malformed(String::new()));
        assert_eq!(e(&format!("{BASE}/E")), CvssError::Malformed("E".into()));
        assert_eq!(
            e(&format!("{BASE}/E:A:B")),
            CvssError::InvalidValue {
                metric: "E",
                value: "A:B".into()
            }
        );
    }

    #[test]
    fn with_metric_recomputes() {
        let c = Cvss4::parse(BASE).unwrap();
        assert_eq!(c.score_tenths(), 93);
        let attacked = c.with_metric("E", "U").unwrap();
        assert_eq!(attacked.nomenclature(), Nomenclature::BT);
        assert!(attacked.score_tenths() < 93);
        assert_eq!(attacked.metric("E"), Some("U"));
        let back = attacked.with_metric("E", "X").unwrap();
        assert_eq!(back, c);
        assert_eq!(back.metric("E"), None);
        assert!(c.with_metric("AV", "X").is_err());
        assert!(c.with_metric("ZZ", "A").is_err());
        assert_eq!(c.metrics().count(), 11);
    }

    #[test]
    fn serde_recomputes_the_score() {
        let c = Cvss4::parse(BASE).unwrap();
        let json = serde_json::to_string(&c).unwrap();
        assert_eq!(
            json,
            format!(r#"{{"vector":"{BASE}","score":9.3,"nomenclature":"CVSS-B"}}"#)
        );
        let forged = format!(r#"{{"vector":"{BASE}","score":1.0,"nomenclature":"CVSS-BTE"}}"#);
        let back: Cvss4 = serde_json::from_str(&forged).unwrap();
        assert_eq!(back, c, "a typed score is ignored");
        assert!(serde_json::from_str::<Cvss4>(r#"{"vector":"CVSS:4.0/AV:N"}"#).is_err());
    }

    #[test]
    fn catalogue_is_consistent() {
        for d in METRICS {
            assert_eq!(metric(d.key), Some(d));
            assert_eq!(d.values.first() == Some(&X), !d.mandatory(), "{}", d.key);
        }
    }

    /// Every value the validator accepts is one the scoring crate accepts
    /// too (the two catalogues agree), alone and in a full BTE vector.
    #[test]
    fn every_catalogue_value_is_scorable() {
        let base = Cvss4::parse(BASE).unwrap();
        let mut full = base.clone();
        for d in METRICS {
            for (v, _) in d.values {
                let c = base
                    .with_metric(d.key, v)
                    .unwrap_or_else(|e| panic!("{}:{v}: {e}", d.key));
                assert!(c.score_tenths() <= 100);
                assert_eq!(Cvss4::parse(c.vector()).unwrap(), c, "{}:{v}", d.key);
            }
            // The last value of each metric, all at once.
            let (v, _) = d.values[d.values.len() - 1];
            full = full.with_metric(d.key, v).unwrap();
        }
        assert_eq!(full.nomenclature(), Nomenclature::BTE);
        assert_eq!(full.metrics().count(), METRIC_COUNT);
    }

    /// Spot checks beyond FIRST's page. CVE-2025-47273 (NVD, CNA vector
    /// with every optional metric spelled `X`): normalisation drops the
    /// `X`s, keeps the score, and the nomenclature counts only `E:P`.
    #[test]
    fn explicit_not_defined_round_trips() {
        let verbose = concat!(
            "CVSS:4.0/AV:N/AC:L/AT:N/PR:N/UI:N/VC:N/VI:H/VA:N/SC:N/SI:N/SA:N",
            "/E:P/CR:X/IR:X/AR:X",
            "/MAV:X/MAC:X/MAT:X/MPR:X/MUI:X/MVC:X/MVI:X/MVA:X/MSC:X/MSI:X/MSA:X",
            "/S:X/AU:X/R:X/V:X/RE:X/U:X",
        );
        let c = Cvss4::parse(verbose).unwrap();
        assert_eq!(
            c.vector(),
            "CVSS:4.0/AV:N/AC:L/AT:N/PR:N/UI:N/VC:N/VI:H/VA:N/SC:N/SI:N/SA:N/E:P"
        );
        assert_eq!((c.score_tenths(), c.nomenclature()), (77, Nomenclature::BT));
        // Spec §2: Safety (MSI:S / MSA:S) raises a vector with no
        // subsequent-system impact.
        let safety = Cvss4::parse(&format!("{BASE}/MSI:S/MSA:S")).unwrap();
        assert!(safety.score_tenths() > Cvss4::parse(BASE).unwrap().score_tenths());
        assert_eq!(safety.score_tenths(), 100);
    }

    proptest::proptest! {
        /// Spec §4.1/§4.2/§5: Not Defined means the default (E:X ≡ E:A,
        /// CR/IR/AR:X ≡ H, M*:X ≡ the base value), and Supplemental metrics
        /// never change the score. Checks the scorer on random vectors.
        #[test]
        fn not_defined_equals_its_default(
            picks in proptest::collection::vec(0usize..8, METRIC_COUNT),
            supplemental in 0usize..8,
        ) {
            // A random vector: base values always, others possibly X.
            let mut c = Cvss4::parse(BASE).unwrap();
            for (d, pick) in METRICS.iter().zip(&picks) {
                if d.group == MetricGroup::Supplemental {
                    continue;
                }
                let (v, _) = d.values[pick % d.values.len()];
                c = c.with_metric(d.key, v).unwrap();
            }
            let score = c.score_tenths();
            let mut explicit = c.clone();
            for d in METRICS {
                if c.metric(d.key).is_some() || d.group == MetricGroup::Supplemental {
                    continue;
                }
                let default = match d.key {
                    "E" => "A",
                    "CR" | "IR" | "AR" => "H",
                    k => {
                        let base = k.strip_prefix('M').and_then(|b| c.metric(b));
                        match base {
                            Some(v) => v,
                            None => continue,
                        }
                    }
                };
                explicit = explicit.with_metric(d.key, default).unwrap();
            }
            proptest::prop_assert_eq!(explicit.score_tenths(), score, "{} vs {}", explicit.vector(), c.vector());
            for d in METRICS.iter().filter(|d| d.group == MetricGroup::Supplemental) {
                let (v, _) = d.values[supplemental % d.values.len()];
                let s = c.with_metric(d.key, v).unwrap();
                proptest::prop_assert_eq!(s.score_tenths(), score);
                proptest::prop_assert_eq!(s.nomenclature(), c.nomenclature());
            }
        }

        #[test]
        fn parse_never_panics(s in "\\PC{0,300}") {
            let _ = Cvss4::parse(&s);
        }

        #[test]
        fn parse_never_panics_on_near_vectors(
            parts in proptest::collection::vec(
                (proptest::sample::select(METRICS.iter().map(|d| d.key).chain(["ZZ", "", "av"]).collect::<Vec<_>>()),
                 proptest::sample::select(vec!["N", "A", "L", "P", "H", "X", "S", "Y", "U", "I", "D", "C", "M", "Red", "", "Q"])),
                0..40)
        ) {
            let mut v = String::from(PREFIX);
            for (k, val) in parts {
                v.push('/');
                v.push_str(k);
                v.push(':');
                v.push_str(val);
            }
            if let Ok(c) = Cvss4::parse(&v) {
                proptest::prop_assert!(c.score_tenths() <= 100);
                proptest::prop_assert_eq!(Cvss4::parse(c.vector()).ok(), Some(c.clone()));
            }
        }
    }
}
