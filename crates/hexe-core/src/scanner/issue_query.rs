//! One query over the project's [`IssueBook`] for both kinds of issue:
//! active-scan issues and passive-check issues (the lens shell's findings
//! menu, `docs/design/lens-shell-bench-statsbar.md` "Rebased onto main").
//!
//! [`IssueBook::query`] filters by source, sorts by severity (highest
//! first) then by `seq` (newest first) and returns owned
//! [`IssueSummary`]s, so a caller can drop the book's lock before it reads
//! them. Evidence stays by reference: a summary names the history row its
//! evidence lives in, never bytes.

use crate::findings::{Severity, Side};
use crate::matcher::TransactionId;

use super::dedup::{BookEntry, IssueBook, IssueKey};
use super::passive::THIRD_PARTY_TAG;

/// Which issues a query returns.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Hash)]
pub enum IssueSource {
    /// Active and passive.
    #[default]
    All,
    /// Raised by active scans.
    Active,
    /// Raised by passive checks.
    Passive,
}

impl IssueSource {
    /// The next filter in `all → active → passive → all` order.
    pub fn next(self) -> Self {
        match self {
            Self::All => Self::Active,
            Self::Active => Self::Passive,
            Self::Passive => Self::All,
        }
    }

    /// The lower-case word (`all`, `active`, `passive`).
    pub fn word(self) -> &'static str {
        match self {
            Self::All => "all",
            Self::Active => "active",
            Self::Passive => "passive",
        }
    }

    /// True when an entry with this key passes the filter.
    fn admits(self, key: &IssueKey) -> bool {
        match self {
            Self::All => true,
            Self::Active => !key.is_passive(),
            Self::Passive => key.is_passive(),
        }
    }
}

/// What [`IssueBook::query`] returns.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IssueQuery {
    /// Which issues.
    pub source: IssueSource,
    /// At most this many rows (the highest ranked).
    pub limit: usize,
}

/// One byte range of an issue's evidence on its primary exchange.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EvidenceMark {
    /// Request or response.
    pub side: Side,
    /// Half-open byte range into that message.
    pub range: std::ops::Range<usize>,
}

/// One issue as a list shows it: owned, so the book's lock is not held.
#[derive(Debug, Clone, PartialEq)]
pub struct IssueSummary {
    /// When it was first recorded (higher is newer).
    pub seq: u64,
    /// Its identity in the book.
    pub key: IssueKey,
    /// The highest severity seen.
    pub severity: Severity,
    /// Active or passive (never [`IssueSource::All`]).
    pub source: IssueSource,
    /// The check's display name.
    pub title: String,
    /// Host (with a non-default port) and path template:
    /// `shop.test/search`.
    pub location: String,
    /// The insertion point's label (`taxonomy:name`); `None` for a passive
    /// issue, which has none.
    pub insertion: Option<String>,
    /// The check's description, if it has one.
    pub description: Option<String>,
    /// How many times it was reported.
    pub occurrences: usize,
    /// The history row its evidence lives in, if any.
    pub evidence: Option<TransactionId>,
    /// The evidence ranges on that row, at most one per side.
    pub marks: Vec<EvidenceMark>,
    /// That row went to a host out of scope ([`THIRD_PARTY_TAG`], SR8.a):
    /// its request is shown, never offered for sending.
    pub third_party: bool,
}

impl IssueSummary {
    /// The summary of `e`.
    fn of(e: &BookEntry) -> Self {
        let issue = &e.issue;
        let key = &e.key;
        let passive = key.is_passive();
        let port = if key.port == key.scheme.default_port() {
            String::new()
        } else {
            format!(":{}", key.port)
        };
        let path = if key.path_template == "/" {
            ""
        } else {
            key.path_template.as_str()
        };
        // The primary exchange: the first span's (what the evidence
        // highlights), else the first transaction named.
        let evidence = issue
            .hit
            .spans
            .first()
            .map(|s| s.txn)
            .or_else(|| issue.hit.txns.first().copied());
        let mut marks: Vec<EvidenceMark> = Vec::new();
        for s in issue.hit.spans.iter().filter(|s| Some(s.txn) == evidence) {
            if marks.iter().any(|m| m.side == s.which) {
                continue;
            }
            let (Ok(start), Ok(end)) = (
                usize::try_from(s.byte_range.start),
                usize::try_from(s.byte_range.end),
            ) else {
                continue;
            };
            marks.push(EvidenceMark {
                side: s.which,
                range: start..end,
            });
        }
        Self {
            seq: e.seq(),
            key: key.clone(),
            severity: issue.severity,
            source: if passive {
                IssueSource::Passive
            } else {
                IssueSource::Active
            },
            title: issue.name.clone(),
            location: format!("{}{port}{path}", key.host),
            insertion: (!passive).then(|| key.point.clone()),
            description: issue.info.description.clone(),
            occurrences: e.occurrences,
            evidence,
            marks,
            third_party: issue.tags.iter().any(|t| t == THIRD_PARTY_TAG),
        }
    }
}

impl IssueBook {
    /// The issues `q` asks for: severity, highest first, then newest
    /// first; at most `q.limit`.
    pub fn query(&self, q: &IssueQuery) -> Vec<IssueSummary> {
        let mut hits: Vec<&BookEntry> = self
            .entries()
            .iter()
            .filter(|e| q.source.admits(&e.key))
            .collect();
        hits.sort_by(|a, b| {
            b.issue
                .severity
                .cmp(&a.issue.severity)
                .then(b.seq().cmp(&a.seq()))
        });
        hits.into_iter()
            .take(q.limit)
            .map(IssueSummary::of)
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::insertion::Context;
    use crate::matcher::{EvidenceSpan, HitRecord, MatcherId, PayloadView};
    use crate::net::{Scheme, Target};
    use crate::scanner::{CheckInfo, Issue, IssueCounts, MAX_BOOK_ENTRIES};

    fn issue(name: &str, sev: Severity, txn: Option<i64>) -> Issue {
        let mut hit = HitRecord::empty(MatcherId::new("m"), 0.9);
        if let Some(t) = txn {
            hit.txns.push(TransactionId(t));
            hit.spans
                .push(EvidenceSpan::response(TransactionId(t), 3..7));
        }
        Issue {
            check_id: name.into(),
            name: name.into(),
            severity: sev,
            tags: Vec::new(),
            confidence: 0.9,
            insertion: Context::Plugin("passive.exchange".into()),
            payload: PayloadView::verbatim(Vec::new()),
            hit,
            origin_ref: "o".into(),
            info: Arc::new(CheckInfo {
                description: Some(format!("about {name}")),
                ..CheckInfo::default()
            }),
            oast: Vec::new(),
        }
    }

    fn passive_key(check: &str, host: &str) -> IssueKey {
        IssueKey::passive(check, &Target::new(Scheme::Https, host, 443), None, None)
    }

    fn active_key(check: &str, host: &str, path: &str) -> IssueKey {
        IssueKey {
            check_id: check.into(),
            scheme: Scheme::Http,
            host: host.into(),
            port: 8080,
            method: "GET".into(),
            path_template: path.into(),
            point: "query:q".into(),
            variant: None,
        }
    }

    fn q(source: IssueSource) -> IssueQuery {
        IssueQuery { source, limit: 100 }
    }

    #[test]
    fn seq_counts_up_and_repeats_keep_their_seq() {
        let mut book = IssueBook::new();
        book.record_keyed(passive_key("a", "x.test"), &issue("a", Severity::Low, None));
        book.record_keyed(
            active_key("b", "x.test", "/s"),
            &issue("b", Severity::High, None),
        );
        book.record_keyed(passive_key("a", "x.test"), &issue("a", Severity::Low, None));
        let seqs: Vec<u64> = book.entries().iter().map(BookEntry::seq).collect();
        assert_eq!(seqs, vec![1, 2]);
        assert_eq!(
            book.counts(),
            IssueCounts {
                total: 2,
                active: 1,
                passive: 1,
                newest_seq: 2,
                stored_seq: 0,
            }
        );
        assert_eq!(book.unseen(0), 2);
        assert_eq!(book.unseen(1), 1);
        assert_eq!(book.unseen(2), 0);
    }

    #[test]
    fn query_sorts_by_severity_then_newest_and_filters_by_source() {
        let mut book = IssueBook::new();
        book.record_keyed(
            passive_key("low", "a.test"),
            &issue("low", Severity::Low, None),
        );
        book.record_keyed(
            active_key("high1", "a.test", "/x"),
            &issue("high1", Severity::High, Some(4)),
        );
        book.record_keyed(
            passive_key("high2", "b.test"),
            &issue("high2", Severity::High, None),
        );
        book.record_keyed(
            active_key("med", "a.test", "/"),
            &issue("med", Severity::Medium, None),
        );
        let titles =
            |src| -> Vec<String> { book.query(&q(src)).into_iter().map(|s| s.title).collect() };
        assert_eq!(titles(IssueSource::All), ["high2", "high1", "med", "low"]);
        assert_eq!(titles(IssueSource::Active), ["high1", "med"]);
        assert_eq!(titles(IssueSource::Passive), ["high2", "low"]);
        let limited = book.query(&IssueQuery {
            source: IssueSource::All,
            limit: 2,
        });
        assert_eq!(limited.len(), 2);
        let all = book.query(&q(IssueSource::All));
        let high1 = &all[1];
        assert_eq!(high1.source, IssueSource::Active);
        assert_eq!(high1.location, "a.test:8080/x");
        assert_eq!(high1.insertion.as_deref(), Some("query:q"));
        assert_eq!(high1.evidence, Some(TransactionId(4)));
        assert_eq!(
            high1.marks,
            vec![EvidenceMark {
                side: Side::Response,
                range: 3..7
            }]
        );
        assert_eq!(high1.description.as_deref(), Some("about high1"));
        let high2 = &all[0];
        assert_eq!(high2.source, IssueSource::Passive);
        assert_eq!(high2.location, "b.test");
        assert_eq!(high2.insertion, None);
        assert_eq!(all[2].location, "a.test:8080", "a bare / is not shown");
    }

    #[test]
    fn eviction_and_retain_keep_the_counts_right() {
        let mut book = IssueBook::new();
        book.record_keyed(
            active_key("act", "a.test", "/"),
            &issue("act", Severity::High, None),
        );
        for i in 0..MAX_BOOK_ENTRIES {
            book.record_keyed(
                passive_key(&format!("p{i}"), "a.test"),
                &issue("p", Severity::Low, None),
            );
        }
        let c = book.counts();
        assert_eq!(c.total, MAX_BOOK_ENTRIES);
        assert_eq!(c.active, 1, "the active issue outlives passive ones");
        assert_eq!(c.passive, MAX_BOOK_ENTRIES - 1);
        assert_eq!(
            c.newest_seq,
            u64::try_from(MAX_BOOK_ENTRIES).unwrap_or(0) + 1
        );
        book.retain(|e| !e.key.is_passive());
        let c = book.counts();
        assert_eq!((c.total, c.active, c.passive), (1, 1, 0));
        assert_eq!(c.newest_seq, 1);
    }

    #[test]
    fn a_reload_numbers_in_file_order_and_counts_nothing_as_unseen() {
        let mut book = IssueBook::new();
        book.record_keyed(
            passive_key("a", "x.test"),
            &issue("a", Severity::Low, Some(1)),
        );
        book.record_keyed(
            active_key("b", "x.test", "/s"),
            &issue("b", Severity::High, Some(2)),
        );
        let text = book.to_jsonl();
        assert!(!text.contains("seq"), "the file format is unchanged");
        let (mut back, skipped) = IssueBook::from_jsonl_bytes(text.as_bytes());
        assert_eq!(skipped, 0);
        let seqs: Vec<u64> = back.entries().iter().map(BookEntry::seq).collect();
        assert_eq!(seqs, vec![1, 2]);
        assert_eq!(back.counts().stored_seq, 2);
        assert_eq!(back.unseen(0), 0, "read from the file: seen before");
        // Booked live before the load finished, merged in: new.
        let mut live = IssueBook::new();
        live.record_keyed(
            passive_key("c", "y.test"),
            &issue("c", Severity::Info, None),
        );
        live.record_keyed(passive_key("a", "x.test"), &issue("a", Severity::Low, None));
        back.merge(live);
        let seqs: Vec<u64> = back.entries().iter().map(BookEntry::seq).collect();
        assert_eq!(seqs, vec![1, 2, 3], "a shared key keeps its seq");
        assert_eq!(back.unseen(0), 1);
        assert_eq!(back.counts().passive, 2);
    }
}
