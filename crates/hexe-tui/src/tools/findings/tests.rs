//! Findings tests (V2/V3): the tool against a fake findings API backed by
//! an in-memory world (list paging and filters, versions and conflicts,
//! evidence and blobs), action-level behaviour, snapshots at 80×24 and
//! 200×60, Create finding from this through the app, and a round trip
//! through the real engine (create from a history row, edit, reload).

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::time::{Duration, UNIX_EPOCH};

use hexe_core::findings::{
    BlobRef, DuplicateHint, DuplicateProbe, DuplicateReason, Evidence, EvidenceId, EvidenceKind,
    Exchange, Finding, FindingDraft, FindingId, FindingSort, FindingSummary, FindingTally,
    FindingsQuery, Highlight, NewEvidence, NewEvidenceKind, PlaceCut, Reference, Severity, Side,
    SortDir, Status,
};
use hexe_core::history::HistoryId;
use hexe_core::http::HttpMessage;
use hexe_core::net::{Scheme, Target};

use super::actions::{FindingColumn, FindingsCmd};
use super::detail::Row;
use super::source::{FindingSource, SourceExchange};
use super::*;
use crate::app::AppState;
use crate::engine::findings::FindingsReply;
use crate::keymap::Keymap;
use crate::testkit::App;
use crate::tools::Lifecycle;
use crate::tools::Modal as _;

// ---- fake engine ----------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
enum Call {
    List(FindingsQuery),
    Get(FindingId),
    Create(FindingDraft, Vec<NewEvidence>),
    CreateFromHistory(FindingDraft, HistoryId, Vec<Highlight>),
    CreateFromHistoryWith(FindingDraft, HistoryId, Vec<NewEvidence>),
    Update(FindingId, u64, FindingDraft),
    Keep(Vec<crate::engine::findings_keep::LeftEdit>),
    Delete(FindingId),
    Evidence(FindingId),
    AddEvidence(FindingId, NewEvidence),
    AddFromHistory(FindingId, HistoryId, Vec<Highlight>),
    Remove(EvidenceId),
    Blob(BlobRef),
    Duplicates(DuplicateProbe),
    Export(
        hexe_core::findings::Selection,
        Vec<Status>,
        hexe_core::findings::export::ExportOptions,
        std::path::PathBuf,
    ),
    Import(std::path::PathBuf),
    Merge(FindingId, FindingId),
    Dismiss(FindingId, FindingId),
    Places(FindingId),
    Markdown(FindingId),
}

#[derive(Debug, Default)]
struct Fake {
    next: Cell<RequestId>,
    calls: RefCell<Vec<(RequestId, Call)>>,
}

impl Fake {
    fn push(&self, c: Call) -> RequestId {
        let id = self.next.get() + 1;
        self.next.set(id);
        self.calls.borrow_mut().push((id, c));
        id
    }

    fn take(&self) -> Vec<(RequestId, Call)> {
        std::mem::take(&mut *self.calls.borrow_mut())
    }
}

impl FindingsCalls for Fake {
    fn list(&self, query: FindingsQuery) -> RequestId {
        self.push(Call::List(query))
    }
    fn get(&self, id: FindingId) -> RequestId {
        self.push(Call::Get(id))
    }
    fn create(&self, draft: FindingDraft, evidence: Vec<NewEvidence>) -> RequestId {
        self.push(Call::Create(draft, evidence))
    }
    fn create_from_history(
        &self,
        draft: FindingDraft,
        row: HistoryId,
        highlights: Vec<Highlight>,
    ) -> RequestId {
        self.push(Call::CreateFromHistory(draft, row, highlights))
    }
    fn create_from_history_with(
        &self,
        draft: FindingDraft,
        row: HistoryId,
        _highlights: Vec<Highlight>,
        extra: Vec<NewEvidence>,
    ) -> RequestId {
        self.push(Call::CreateFromHistoryWith(draft, row, extra))
    }
    fn update(&self, id: FindingId, version: u64, draft: FindingDraft) -> RequestId {
        self.push(Call::Update(id, version, draft))
    }
    fn keep(&self, left: Vec<crate::engine::findings_keep::LeftEdit>) {
        self.push(Call::Keep(left));
    }
    fn delete(&self, id: FindingId) -> RequestId {
        self.push(Call::Delete(id))
    }
    fn evidence(&self, id: FindingId) -> RequestId {
        self.push(Call::Evidence(id))
    }
    fn add_evidence(&self, finding: FindingId, evidence: NewEvidence) -> RequestId {
        self.push(Call::AddEvidence(finding, evidence))
    }
    fn add_evidence_from_history(
        &self,
        finding: FindingId,
        row: HistoryId,
        highlights: Vec<Highlight>,
    ) -> RequestId {
        self.push(Call::AddFromHistory(finding, row, highlights))
    }
    fn remove_evidence(&self, id: EvidenceId) -> RequestId {
        self.push(Call::Remove(id))
    }
    fn blob(&self, blob: BlobRef) -> RequestId {
        self.push(Call::Blob(blob))
    }
    fn duplicates(&self, probe: DuplicateProbe) -> RequestId {
        self.push(Call::Duplicates(probe))
    }
    fn export(
        &self,
        selection: hexe_core::findings::Selection,
        statuses: Vec<Status>,
        options: hexe_core::findings::export::ExportOptions,
        path: std::path::PathBuf,
    ) -> RequestId {
        self.push(Call::Export(selection, statuses, options, path))
    }
    fn import(&self, path: std::path::PathBuf) -> RequestId {
        self.push(Call::Import(path))
    }
    fn merge_evidence(&self, from: FindingId, into: FindingId) -> RequestId {
        self.push(Call::Merge(from, into))
    }
    fn dismiss_duplicate(&self, a: FindingId, b: FindingId) -> RequestId {
        self.push(Call::Dismiss(a, b))
    }
    fn places(&self, id: FindingId) -> RequestId {
        self.push(Call::Places(id))
    }
    fn markdown(&self, id: FindingId) -> RequestId {
        self.push(Call::Markdown(id))
    }
    fn complete_path(&self, _typed: String) -> Option<RequestId> {
        // The fake answers through `EngineNotice::Findings` only; a path
        // completion goes through `Assets`, so the unit tests do not drive it.
        None
    }
}

/// An in-memory findings store answering the fake's calls.
#[derive(Debug, Default)]
struct World {
    findings: Vec<Finding>,
    evidence: BTreeMap<FindingId, Vec<Evidence>>,
    blobs: BTreeMap<BlobRef, bytes::Bytes>,
    duplicates: Vec<DuplicateHint>,
    /// Export targets that exist already.
    existing: Vec<std::path::PathBuf>,
    /// Lists come by severity with their counts, as the engine sends them.
    /// Off, a list is its rows alone (tests of paging, menus and Detail).
    grouped: bool,
    /// The cut-outs [`World::answer`] gives.
    places: BTreeMap<FindingId, Vec<PlaceCut>>,
}

fn id(n: u32) -> FindingId {
    let mut b = [0u8; 16];
    b[12..].copy_from_slice(&n.to_be_bytes());
    FindingId::from_bytes(b)
}

fn eid(n: u32) -> EvidenceId {
    let mut b = [0u8; 16];
    b[12..].copy_from_slice(&n.to_be_bytes());
    EvidenceId::from_bytes(b)
}

fn finding(seq: u32, title: &str, severity: Severity, status: Status, host: &str) -> Finding {
    let mut d = FindingDraft::titled(title);
    d.severity = severity;
    d.status = status;
    d.assets.push(hexe_core::findings::Asset::host(host));
    let at = UNIX_EPOCH + Duration::from_secs(1_790_000_000 + u64::from(seq) * 3600);
    Finding {
        id: id(seq),
        seq,
        draft: d,
        evidence: Vec::new(),
        created_at: at,
        updated_at: at,
        version: 1,
    }
}

fn summary(f: &Finding) -> FindingSummary {
    FindingSummary {
        id: f.id,
        seq: f.seq,
        title: f.draft.title.clone(),
        status: f.draft.status,
        severity: f.draft.severity,
        cvss_tenths: f
            .draft
            .cvss
            .as_ref()
            .map(hexe_core::findings::Cvss4::score_tenths),
        host: f.draft.assets.first().map(|a| a.host.clone()),
        tags: f.draft.tags.iter().cloned().collect(),
        evidence_count: 0,
        exchange_count: 0,
        created_at: f.created_at,
        updated_at: f.updated_at,
        version: f.version,
    }
}

impl World {
    fn sample() -> Self {
        let mut w = World::default();
        let titles = [
            (
                "Verbose error page leaks stack trace",
                Severity::Info,
                Status::Draft,
                "shop.test",
            ),
            (
                "Reflected XSS in search",
                Severity::Medium,
                Status::Confirmed,
                "shop.test",
            ),
            (
                "SQL injection in login",
                Severity::High,
                Status::Draft,
                "api.shop.test",
            ),
            (
                "Default credentials on admin",
                Severity::Critical,
                Status::Retest,
                "admin.shop.test",
            ),
            (
                "Missing HSTS header",
                Severity::Low,
                Status::FalsePositive,
                "shop.test",
            ),
        ];
        for (i, (t, s, st, h)) in titles.into_iter().enumerate() {
            let seq = u32::try_from(i + 1).unwrap_or(0);
            w.findings.push(finding(seq, t, s, st, h));
        }
        // F-3 has a CVSS vector and an exchange with a highlight.
        if let Some(f) = w.findings.get_mut(2) {
            f.draft.cvss = hexe_core::findings::Cvss4::parse(
                "CVSS:4.0/AV:N/AC:L/AT:N/PR:N/UI:N/VC:H/VI:H/VA:N/SC:N/SI:N/SA:N",
            )
            .ok();
            if let Some(c) = &f.draft.cvss {
                f.draft.severity = c.severity();
            }
            f.draft.references.push(Reference::Cwe(89));
            f.draft.description =
                "The `user` parameter is concatenated into SQL.\nSee the evidence.".into();
            let req = bytes::Bytes::from_static(
                b"POST /login HTTP/1.1\r\nHost: api.shop.test\r\nContent-Type: application/x-www-form-urlencoded\r\n\r\nuser=admin'--&pass=x",
            );
            let resp = bytes::Bytes::from_static(
                b"HTTP/1.1 500 Internal Server Error\r\nContent-Type: text/plain\r\n\r\nSQLSTATE[42000]: syntax error near '--'",
            );
            let (rq, rs) = (BlobRef::of(&req), BlobRef::of(&resp));
            w.blobs.insert(rq, req);
            w.blobs.insert(rs, resp);
            w.evidence.insert(
                f.id,
                vec![Evidence {
                    id: eid(1),
                    finding: f.id,
                    kind: EvidenceKind::Exchange(Exchange {
                        request: rq,
                        response: Some(rs),
                        target: Target::new(Scheme::Https, "api.shop.test", 443),
                        source_history: Some(HistoryId(7)),
                        request_truncated: false,
                        response_truncated: true,
                        highlights: vec![
                            Highlight::new(Side::Request, 99..107),
                            Highlight::new(Side::Response, 64..79),
                        ],
                    }),
                    caption: None,
                    created_at: f.created_at,
                }],
            );
        }
        w
    }

    fn rows(&self, q: &FindingsQuery) -> Vec<FindingSummary> {
        let mut rows: Vec<FindingSummary> = self
            .findings
            .iter()
            .filter(|f| q.severities.is_empty() || q.severities.contains(&f.draft.severity))
            .filter(|f| q.statuses.is_empty() || q.statuses.contains(&f.draft.status))
            .filter(|f| !q.hidden.contains(&f.draft.status))
            .filter(|f| {
                q.text.as_ref().is_none_or(|t| {
                    let t = t.to_lowercase();
                    [&f.draft.title, &f.draft.note]
                        .iter()
                        .any(|s| s.to_lowercase().contains(&t))
                })
            })
            .map(summary)
            .collect();
        rows.sort_by_key(|r| match q.sort {
            FindingSort::Severity => u32::from(r.severity.rank()) * 1000 + r.seq,
            _ => r.seq,
        });
        if q.dir == SortDir::Desc {
            rows.reverse();
        }
        if self.grouped {
            rows.sort_by_key(|r| std::cmp::Reverse(r.severity.rank()));
            for r in &mut rows {
                r.exchange_count = self
                    .places
                    .get(&r.id)
                    .map_or(0, |p| u32::try_from(p.len()).unwrap_or(0));
            }
        }
        rows
    }

    /// What the engine counts beside a grouped list.
    fn tally(&self, q: &FindingsQuery) -> Vec<FindingTally> {
        let mut all = q.clone();
        all.hidden.clear();
        let mut out: Vec<FindingTally> = Vec::new();
        for r in self.rows(&all) {
            match out
                .iter_mut()
                .find(|t| t.severity == r.severity && t.status == r.status)
            {
                Some(t) => t.count += 1,
                None => out.push(FindingTally {
                    severity: r.severity,
                    status: r.status,
                    count: 1,
                }),
            }
        }
        out
    }

    fn answer(&mut self, call: &Call) -> Result<FindingsReply, String> {
        Ok(match call {
            Call::List(q) => {
                let all = self.rows(q);
                let total = all.len() as u64;
                let rows = all.into_iter().skip(q.offset).take(q.limit).collect();
                let tally = if self.grouped {
                    self.tally(q)
                } else {
                    Vec::new()
                };
                FindingsReply::Page { rows, total, tally }
            }
            Call::Get(id) => FindingsReply::Finding(
                self.findings
                    .iter()
                    .find(|f| f.id == *id)
                    .cloned()
                    .map(Box::new),
            ),
            Call::Evidence(id) => {
                FindingsReply::Evidence(self.evidence.get(id).cloned().unwrap_or_default())
            }
            Call::Update(id, version, draft) => {
                let Some(f) = self.findings.iter_mut().find(|f| f.id == *id) else {
                    return Err(format!("finding {id} not found"));
                };
                if f.version != *version {
                    return Err(format!(
                        "finding changed meanwhile (now version {}, edit based on {version})",
                        f.version
                    ));
                }
                f.draft = draft.clone().normalise().map_err(|e| e.to_string())?;
                f.version += 1;
                FindingsReply::Saved(Box::new(f.clone()))
            }
            Call::Keep(left) => {
                for e in left {
                    let Some(f) = self.findings.iter_mut().find(|f| f.id == e.id) else {
                        return Err(format!("finding {} not found", e.id));
                    };
                    if let Some(next) = e.onto(&f.draft).map_err(|e| e.to_string())? {
                        f.draft = next;
                        f.version += 1;
                    }
                }
                FindingsReply::Reordered
            }
            Call::Create(draft, _)
            | Call::CreateFromHistory(draft, ..)
            | Call::CreateFromHistoryWith(draft, ..) => {
                let seq = u32::try_from(self.findings.len() + 1).unwrap_or(0);
                let mut f = finding(seq, &draft.title, draft.severity, draft.status, "x");
                f.draft = draft.clone().normalise().map_err(|e| e.to_string())?;
                self.findings.push(f.clone());
                FindingsReply::Saved(Box::new(f))
            }
            Call::Blob(b) => FindingsReply::Blob(self.blobs.get(b).cloned()),
            Call::Duplicates(_) => FindingsReply::Duplicates(self.duplicates.clone()),
            Call::Delete(id) => {
                let before = self.findings.len();
                self.findings.retain(|f| f.id != *id);
                FindingsReply::Deleted(before != self.findings.len())
            }
            Call::Remove(_) => FindingsReply::Deleted(true),
            // The evidence itself is not modelled; the tool only needs a
            // success to toast.
            Call::AddEvidence(..) | Call::AddFromHistory(..) => FindingsReply::Reordered,
            Call::Export(_, statuses, options, path) => {
                if !options.overwrite && self.existing.contains(path) {
                    FindingsReply::ExportExists(path.clone())
                } else {
                    FindingsReply::Exported(hexe_core::findings::export::ExportWritten {
                        findings: self
                            .findings
                            .iter()
                            .filter(|f| statuses.contains(&f.draft.status))
                            .count(),
                        files: 1,
                        redacted: 0,
                        path: path.clone(),
                    })
                }
            }
            Call::Import(_) => FindingsReply::Imported(hexe_core::findings::ImportOutcome {
                imported: 2,
                renumbered: 1,
            }),
            Call::Merge(..) => FindingsReply::Merged(hexe_core::findings::MergeOutcome {
                copied: 1,
                skipped: 0,
                version: 2,
            }),
            Call::Dismiss(..) => FindingsReply::Dismissed,
            Call::Places(id) => {
                FindingsReply::Places(self.places.get(id).cloned().unwrap_or_default())
            }
            Call::Markdown(id) => {
                let f = self.findings.iter().find(|f| f.id == *id);
                FindingsReply::Markdown {
                    copy: hexe_core::findings::export::MarkdownCopy {
                        text: f.map_or_else(String::new, |f| {
                            format!("# {}\n\n{}\n", f.draft.title, f.draft.note)
                        }),
                        cut: 0,
                        left_out: 0,
                    },
                    redacted: 0,
                }
            }
        })
    }
}

fn reply(
    f: &mut Findings,
    fake: &Fake,
    request: RequestId,
    result: Result<FindingsReply, String>,
) -> Vec<AppRequest> {
    let mut cx = ToolCx::default();
    f.on_notice(
        &EngineNotice::Findings { request, result },
        Some(fake),
        &mut cx,
    );
    cx.take_requests()
}

/// Answers every call until none is left; returns the app requests made.
fn serve(f: &mut Findings, fake: &Fake, w: &mut World) -> Vec<AppRequest> {
    let mut out = Vec::new();
    for _ in 0..20 {
        let calls = fake.take();
        if calls.is_empty() {
            break;
        }
        for (req, call) in calls {
            let result = w.answer(&call);
            out.extend(reply(f, fake, req, result));
        }
    }
    out
}

fn act(f: &mut Findings, fake: &Fake, action: Action) -> Vec<AppRequest> {
    let mut cx = ToolCx::default();
    f.handle_with(&action, Some(fake), &mut cx);
    cx.take_requests()
}

fn key(k: Key) -> Action {
    Action::Key(KeyChord::new(Mods::NONE, k))
}

fn toasts(reqs: &[AppRequest]) -> Vec<String> {
    reqs.iter()
        .filter_map(|r| match r {
            AppRequest::Toast(t, _) | AppRequest::ToastWithKeys(t, _) => Some(t.clone()),
            _ => None,
        })
        .collect()
}

/// A tool attached to `w`, listed, with the first row open.
fn loaded(w: &mut World, fake: &Fake) -> Findings {
    // Every finding, with the rare fields beside the list; the page has
    // its own tests (`page_tests`).
    let mut f = Findings {
        show_rejected: true,
        content: Content::Details,
        ..Findings::default()
    };
    f.refresh(Some(fake));
    serve(&mut f, fake, w);
    f
}

/// The sample findings listed with the newest open (U6: the Space menu's
/// Act group on a finding node).
pub(crate) fn sample_loaded() -> Findings {
    let mut w = World::sample();
    let fake = Fake::default();
    loaded(&mut w, &fake)
}

fn open_seq(f: &mut Findings, fake: &Fake, w: &mut World, seq: u32) {
    let at = f.rows.iter().position(|r| r.seq == seq).unwrap_or(0);
    let mut cx = ToolCx::default();
    f.select(f.start + at, Some(fake), &mut cx);
    serve(f, fake, w);
}

fn state_with(f: Findings) -> AppState {
    let mut s = match Keymap::defaults() {
        Ok(k) => AppState::new(k),
        Err(e) => panic!("{e}"),
    };
    s.tools[ToolId::Findings.index()] = Box::new(f);
    s.active = ToolId::Findings.tab();
    s
}

// ---- list -----------------------------------------------------------------

#[test]
fn the_list_loads_newest_first_and_opens_the_selection() {
    let mut w = World::sample();
    let fake = Fake::default();
    let f = loaded(&mut w, &fake);
    assert_eq!(f.total, Some(5));
    assert_eq!(f.rows.first().map(|r| r.seq), Some(5), "# descending");
    assert_eq!(f.selected, Some(0));
    let open = f.open.as_ref().map(|o| o.finding.seq);
    assert_eq!(open, Some(5));
    assert!(f.open.as_ref().is_some_and(|o| o.evidence.is_some()));
}

#[test]
fn graph_node_resolves_to_the_selected_finding() {
    // M9b: the selected finding stands on a finding node (the pivot popup).
    let mut w = World::sample();
    let fake = Fake::default();
    let f = loaded(&mut w, &fake);
    assert!(
        matches!(
            crate::tools::Sources::graph_node(&f).and_then(|e| e.to_node()),
            Some(hexe_core::graph::NodeId::Finding(_))
        ),
        "the selected finding should be a finding node"
    );
}

#[test]
fn chips_sort_and_text_build_the_query() {
    let mut w = World::sample();
    let fake = Fake::default();
    let mut f = loaded(&mut w, &fake);
    act(
        &mut f,
        &fake,
        Action::Findings(FindingsCmd::FilterSeverity(Severity::Critical)),
    );
    act(
        &mut f,
        &fake,
        Action::Findings(FindingsCmd::FilterStatus(Status::Draft)),
    );
    // One query in flight at a time; the second change waits for it.
    let calls = fake.take();
    let lists = calls
        .iter()
        .filter(|(_, c)| matches!(c, Call::List(q) if q.limit > 0))
        .count();
    assert_eq!(lists, 1, "{calls:?}");
    // An unfiltered count rides along while filtered (`n of m`).
    assert!(calls
        .iter()
        .any(|(_, c)| matches!(c, Call::List(q) if q.limit == 0)));
    let q = f.query(0);
    assert_eq!(q.severities, vec![Severity::Critical]);
    assert_eq!(q.statuses, vec![Status::Draft]);
    for (req, call) in calls {
        let r = w.answer(&call);
        reply(&mut f, &fake, req, r);
    }
    serve(&mut f, &fake, &mut w);
    assert_eq!(f.total, Some(1));
    assert_eq!(f.everything, Some(5));

    // The text filter reads host: and tag: terms.
    act(&mut f, &fake, Action::Search);
    for c in "sql host:api tag:auth".chars() {
        act(&mut f, &fake, key(Key::Char(c)));
    }
    act(&mut f, &fake, Action::Confirm);
    let calls = fake.take();
    let Some((_, Call::List(q))) = calls
        .iter()
        .rev()
        .find(|(_, c)| matches!(c, Call::List(q) if q.limit > 0))
    else {
        panic!("{calls:?}");
    };
    assert_eq!(q.text.as_deref(), Some("sql"));
    assert_eq!(q.host.as_deref(), Some("api"));
    assert_eq!(q.tag.as_deref(), Some("auth"));

    // Sort by a column, again reverses; x clears every filter.
    act(
        &mut f,
        &fake,
        Action::Findings(FindingsCmd::SortBy(FindingColumn::Severity)),
    );
    assert_eq!((f.sort, f.dir), (FindingColumn::Severity, SortDir::Desc));
    act(
        &mut f,
        &fake,
        Action::Findings(FindingsCmd::SortBy(FindingColumn::Severity)),
    );
    assert_eq!(f.dir, SortDir::Asc);
    act(
        &mut f,
        &fake,
        Action::Findings(FindingsCmd::SortBy(FindingColumn::Title)),
    );
    assert_eq!((f.sort, f.dir), (FindingColumn::Title, SortDir::Asc));
    act(&mut f, &fake, Action::Findings(FindingsCmd::ClearFilters));
    assert!(!f.filter.is_active());
}

#[test]
fn the_window_follows_the_viewport() {
    let mut w = World::default();
    for seq in 1..=1000 {
        w.findings.push(finding(
            seq,
            &format!("Finding {seq}"),
            Severity::Low,
            Status::Draft,
            "h.test",
        ));
    }
    let fake = Fake::default();
    let mut f = loaded(&mut w, &fake);
    assert_eq!(f.total, Some(1000));
    assert!(f.rows.len() <= WINDOW, "virtualised: {}", f.rows.len());
    // Jump to the bottom: a window at the end is fetched, never all rows.
    act(&mut f, &fake, Action::ScrollBottom);
    let calls = fake.take();
    let Some((_, Call::List(q))) = calls.iter().find(|(_, c)| matches!(c, Call::List(_))) else {
        panic!("{calls:?}");
    };
    assert!(q.offset > 900, "{q:?}");
    assert_eq!(q.limit, WINDOW);
    for (req, call) in calls {
        let r = w.answer(&call);
        reply(&mut f, &fake, req, r);
    }
    serve(&mut f, &fake, &mut w);
    assert_eq!(f.selected_row().map(|r| r.seq), Some(1));
    assert_eq!(f.open.as_ref().map(|o| o.finding.seq), Some(1));
}

// ---- editing --------------------------------------------------------------

#[test]
fn edits_save_with_the_version_and_queue_while_saving() {
    let mut w = World::sample();
    let fake = Fake::default();
    let mut f = loaded(&mut w, &fake);
    f.focus(DETAIL);
    // Title row: Enter opens the field, typing and Enter save.
    f.select_detail(Row::Title);
    act(&mut f, &fake, Action::Confirm);
    assert_eq!(f.pane_chain(DETAIL)[0], Context::TextInput);
    act(&mut f, &fake, key(Key::Char('!')));
    act(&mut f, &fake, Action::Confirm);
    let calls = fake.take();
    let updates: Vec<_> = calls
        .iter()
        .filter(|(_, c)| matches!(c, Call::Update(..)))
        .collect();
    assert_eq!(updates.len(), 1, "{calls:?}");
    let Some((save, Call::Update(_, 1, d))) = updates.first().map(|(r, c)| (*r, c.clone())) else {
        panic!("{calls:?}");
    };
    assert_eq!(d.title, "Missing HSTS header!");
    // A second edit while that save is in flight waits for its reply.
    f.select_detail(Row::Status);
    act(&mut f, &fake, key(Key::Right));
    assert!(fake
        .take()
        .iter()
        .all(|(_, c)| !matches!(c, Call::Update(..))));
    assert!(f.detail_title_saving());
    let r = w.answer(&Call::Update(id(5), 1, d));
    reply(&mut f, &fake, save, r);
    let calls = fake.take();
    let Some((_, Call::Update(_, 2, d2))) =
        calls.iter().find(|(_, c)| matches!(c, Call::Update(..)))
    else {
        panic!("{calls:?}");
    };
    assert_eq!(d2.status, Status::Fixed, "FalsePositive → Fixed");
    assert_eq!(d2.title, "Missing HSTS header!", "kept");
}

#[test]
fn a_conflict_reloads_and_never_overwrites() {
    let mut w = World::sample();
    let fake = Fake::default();
    let mut f = loaded(&mut w, &fake);
    f.focus(DETAIL);
    // Someone else saved meanwhile.
    if let Some(x) = w.findings.iter_mut().find(|x| x.seq == 5) {
        x.version = 4;
        x.draft.title = "Changed elsewhere".into();
        x.draft.severity = Severity::High;
    }
    act(
        &mut f,
        &fake,
        Action::Findings(FindingsCmd::SetStatus(Status::Confirmed)),
    );
    let reqs = serve(&mut f, &fake, &mut w);
    let t = toasts(&reqs);
    assert!(
        t.iter().any(|t| t == "F-5 changed elsewhere · edit again"),
        "{t:?}"
    );
    let o = f.open.as_ref().unwrap_or_else(|| panic!("open"));
    assert_eq!(o.finding.version, 4, "reloaded");
    assert_eq!(o.draft.title, "Changed elsewhere");
    assert_eq!(o.draft.status, Status::FalsePositive, "not overwritten");
    assert!(o.notice.is_some());
    assert_eq!(f.detail_rows().first(), Some(&Row::Notice));
    // The store kept the other edit.
    assert_eq!(w.findings[4].draft.title, "Changed elsewhere");
    // QA-132: the list row shows the reloaded finding too (a conflict
    // reload comes with no store event to refresh the list).
    let row = f.rows.iter().find(|r| r.seq == 5);
    assert_eq!(
        row.map(|r| (r.title.as_str(), r.severity, r.status, r.version)),
        Some((
            "Changed elsewhere",
            Severity::High,
            Status::FalsePositive,
            4
        ))
    );
    // Del on the notice dismisses it.
    f.detail_row = 0;
    act(&mut f, &fake, Action::Findings(FindingsCmd::Remove));
    assert!(f.open.as_ref().is_some_and(|o| o.notice.is_none()));
}

/// UX-01-04 (F-KB-14, F-MB-09): Enter on a not-set CVSS row then Esc leaves
/// the finding exactly as it was: no vector, the same severity, nothing
/// sent to the store.
#[test]
fn opening_and_cancelling_the_cvss_editor_changes_nothing() {
    let mut w = World::sample();
    let fake = Fake::default();
    let mut f = loaded(&mut w, &fake);
    f.focus(DETAIL);
    f.select_detail(Row::Cvss);
    let before = f
        .open
        .as_ref()
        .map(|o| o.draft.clone())
        .unwrap_or_else(|| panic!("open"));
    let reqs = act(&mut f, &fake, Action::Confirm);
    assert!(toasts(&reqs).is_empty(), "{:?}", toasts(&reqs));
    assert!(f.cvss_open);
    assert!(f.detail_rows().iter().any(|r| matches!(r, Row::Metric(_))));
    act(&mut f, &fake, Action::Cancel);
    serve(&mut f, &fake, &mut w);
    let o = f.open.as_ref().unwrap_or_else(|| panic!("open"));
    assert_eq!(o.draft, before, "the finding is as it was");
    assert!(!f.cvss_open);
    assert!(f.shown_cvss().is_none());
    // Enter twice (open, close) is no write either.
    f.select_detail(Row::Cvss);
    act(&mut f, &fake, Action::Confirm);
    act(&mut f, &fake, Action::Confirm);
    serve(&mut f, &fake, &mut w);
    let o = f.open.as_ref().unwrap_or_else(|| panic!("open"));
    assert_eq!(o.draft, before);
}

#[test]
fn cvss_is_picked_never_typed_and_severity_follows() {
    let mut w = World::sample();
    let fake = Fake::default();
    let mut f = loaded(&mut w, &fake);
    f.focus(DETAIL);
    f.select_detail(Row::Cvss);
    let before = f
        .open
        .as_ref()
        .map(|o| o.draft.severity)
        .unwrap_or_else(|| panic!("open"));
    act(&mut f, &fake, Action::Confirm);
    serve(&mut f, &fake, &mut w);
    // UX-01-04: opening the editor writes nothing; the zero vector is a
    // preview until a metric is picked.
    let o = f.open.as_ref().unwrap_or_else(|| panic!("open"));
    assert_eq!(o.draft.cvss, None, "opening is never a write");
    assert_eq!(o.draft.severity, before, "severity unchanged");
    assert_eq!(
        f.shown_cvss().map(|c| c.vector()),
        Some(detail::ZERO_VECTOR)
    );
    assert!(f.cvss_open);
    // VC: N → L → H with ←.
    let vc = hexe_core::findings::cvss::METRICS
        .iter()
        .position(|m| m.key == "VC")
        .unwrap_or(0);
    f.select_detail(Row::Metric(vc));
    act(&mut f, &fake, key(Key::Left));
    act(&mut f, &fake, key(Key::Left));
    serve(&mut f, &fake, &mut w);
    let o = f.open.as_ref().unwrap_or_else(|| panic!("open"));
    let c = o.draft.cvss.clone().unwrap_or_else(|| panic!("cvss"));
    assert_eq!(c.metric("VC"), Some("H"));
    assert_eq!(o.draft.severity, c.severity());
    assert!(c.score_tenths() > 0);
    // Severity chips refuse while a vector is set.
    let reqs = act(
        &mut f,
        &fake,
        Action::Findings(FindingsCmd::SetSeverity(Severity::Low)),
    );
    assert!(toasts(&reqs)[0].starts_with("Severity follows CVSS"));
    // A click on a value sets it (mouse).
    act(
        &mut f,
        &fake,
        Action::Findings(FindingsCmd::CvssSet {
            metric: u8::try_from(vc).unwrap_or(0),
            value: 2,
        }),
    );
    assert_eq!(
        f.open
            .as_ref()
            .and_then(|o| o.draft.cvss.as_ref())
            .and_then(|c| c.metric("VC")),
        Some("N")
    );
    // A pasted vector is validated; a bad one changes nothing.
    f.select_detail(Row::Cvss);
    let reqs = act(&mut f, &fake, Action::Paste("CVSS:4.0/AV:Q".into()));
    assert!(
        toasts(&reqs)[0].starts_with("Bad CVSS vector"),
        "{:?}",
        toasts(&reqs)
    );
    act(
        &mut f,
        &fake,
        Action::Paste("CVSS:4.0/AV:N/AC:L/AT:N/PR:N/UI:N/VC:H/VI:H/VA:H/SC:H/SI:H/SA:H".into()),
    );
    let o = f.open.as_ref().unwrap_or_else(|| panic!("open"));
    assert_eq!(o.draft.severity, Severity::Critical);
    // Del clears the vector; severity chips work again.
    act(&mut f, &fake, Action::Findings(FindingsCmd::Remove));
    act(
        &mut f,
        &fake,
        Action::Findings(FindingsCmd::SetSeverity(Severity::Low)),
    );
    let o = f.open.as_ref().unwrap_or_else(|| panic!("open"));
    assert!(o.draft.cvss.is_none());
    assert_eq!(o.draft.severity, Severity::Low);
}

#[test]
fn assets_references_and_tags_are_parsed_or_refused() {
    let mut w = World::sample();
    let fake = Fake::default();
    let mut f = loaded(&mut w, &fake);
    f.focus(DETAIL);
    let type_in = |f: &mut Findings, text: &str| {
        for c in text.chars() {
            act(f, &fake, key(Key::Char(c)));
        }
        act(f, &fake, Action::Confirm)
    };
    f.select_detail(Row::AddReference);
    act(&mut f, &fake, Action::Confirm);
    let reqs = type_in(&mut f, "nonsense");
    assert_eq!(toasts(&reqs), vec![detail::BAD_REFERENCE.to_owned()]);
    assert!(f.input.is_some(), "the field stays open");
    act(&mut f, &fake, Action::Cancel);
    f.select_detail(Row::AddReference);
    act(&mut f, &fake, Action::Confirm);
    type_in(&mut f, "CWE-319");
    f.select_detail(Row::AddAsset);
    act(&mut f, &fake, Action::Confirm);
    type_in(&mut f, "https://shop.test/login user");
    f.select_detail(Row::Tags);
    act(&mut f, &fake, Action::Confirm);
    type_in(&mut f, "tls, headers");
    let o = f.open.as_ref().unwrap_or_else(|| panic!("open"));
    assert_eq!(o.draft.references, vec![Reference::Cwe(319)]);
    assert_eq!(o.draft.assets.len(), 2);
    assert_eq!(o.draft.assets[1].parameter.as_deref(), Some("user"));
    assert_eq!(detail::tags_text(&o.draft.tags), "headers tls");
    // Del removes the asset under the cursor.
    f.select_detail(Row::Asset(1));
    act(&mut f, &fake, Action::Findings(FindingsCmd::Remove));
    assert_eq!(f.open.as_ref().map(|o| o.draft.assets.len()), Some(1));
    // Each reference edit asks for duplicates again (V4), once the edits
    // pause: not at once, then one probe for the burst.
    assert!(!fake
        .take()
        .iter()
        .any(|(_, c)| matches!(c, Call::Duplicates(_))));
    let due = f.deadline().unwrap_or_else(|| panic!("a probe is due"));
    f.tick_with(due, Some(&fake));
    let probes: Vec<_> = fake
        .take()
        .into_iter()
        .filter_map(|(_, c)| match c {
            Call::Duplicates(p) => Some(p),
            _ => None,
        })
        .collect();
    assert_eq!(probes.len(), 1, "debounced to one probe");
    assert_eq!(probes[0].exclude, f.open.as_ref().map(|o| o.finding.id));
    assert_eq!(probes[0].hosts.len(), 1, "the draft as it reads now");
}

#[test]
fn markdown_text_saves_when_focus_leaves_or_on_save() {
    let mut w = World::sample();
    let fake = Fake::default();
    let mut f = loaded(&mut w, &fake);
    f.focus(DETAIL);
    f.select_detail(Row::Text(TextField::Risk));
    act(&mut f, &fake, Action::Confirm);
    assert_eq!(f.panes.focus(), VIEWER);
    assert_eq!(f.focused_title(), "Risk");
    assert_eq!(
        f.pane_chain(VIEWER),
        vec![Context::Editor, Context::Findings]
    );
    for c in "Account takeover".chars() {
        act(&mut f, &fake, key(Key::Char(c)));
    }
    assert!(f.viewer.dirty);
    assert!(fake
        .take()
        .iter()
        .all(|(_, c)| !matches!(c, Call::Update(..))));
    act(&mut f, &fake, Action::FocusNext);
    let calls = fake.take();
    let Some((_, Call::Update(_, _, d))) =
        calls.iter().find(|(_, c)| matches!(c, Call::Update(..)))
    else {
        panic!("{calls:?}");
    };
    assert_eq!(d.risk, "Account takeover");
    assert!(!f.viewer.dirty);
    // Ctrl+S with nothing to save says so.
    let reqs = act(&mut f, &fake, Action::Findings(FindingsCmd::Save));
    assert_eq!(
        toasts(&reqs),
        vec!["Nothing to save · edits save as you go".to_owned()]
    );
}

#[test]
fn evidence_opens_with_its_highlights_as_overlays() {
    let mut w = World::sample();
    let fake = Fake::default();
    let mut f = loaded(&mut w, &fake);
    open_seq(&mut f, &fake, &mut w, 3);
    f.focus(DETAIL);
    f.select_detail(Row::Evidence(0));
    act(&mut f, &fake, Action::Confirm);
    serve(&mut f, &fake, &mut w);
    let ed = f.viewer.ed().unwrap_or_else(|| panic!("no viewer"));
    assert!(ed.message().as_bytes().starts_with(b"POST /login"));
    assert_eq!(ed.overlays().len(), 1);
    assert_eq!(
        ed.overlays()[0].span,
        hexe_core::http::Span {
            start: 99,
            end: 107
        }
    );
    assert_eq!(&ed.message().as_bytes()[99..107], b"admin'--");
    assert!(ed.options().read_only);
    // Alt+→ shows the response with its own highlight.
    act(&mut f, &fake, Action::Findings(FindingsCmd::ViewNext));
    serve(&mut f, &fake, &mut w);
    let ed = f.viewer.ed().unwrap_or_else(|| panic!("no viewer"));
    assert!(ed.message().as_bytes().starts_with(b"HTTP/1.1 500"));
    assert_eq!(ed.overlays().len(), 1);
    // The bytes are never changed.
    let before = ed.message().as_bytes().to_vec();
    f.focus(VIEWER);
    let reqs = act(&mut f, &fake, key(Key::Char('x')));
    assert_eq!(toasts(&reqs), vec!["Read-only message".to_owned()]);
    let ed = f.viewer.ed().unwrap_or_else(|| panic!("no viewer"));
    assert_eq!(ed.message().as_bytes(), &before[..]);
}

#[test]
fn delete_asks_and_removes() {
    let mut w = World::sample();
    let fake = Fake::default();
    let mut f = loaded(&mut w, &fake);
    let reqs = act(&mut f, &fake, Action::Findings(FindingsCmd::Delete));
    let Some(AppRequest::Confirm(d)) = reqs.first() else {
        panic!("{reqs:?}");
    };
    assert!(d.title.contains("Delete F-5?"), "{}", d.title);
    f.on_dialog_with(d.id, true, Some(&fake));
    let calls = fake.take();
    assert!(
        matches!(calls.first(), Some((_, Call::Delete(x))) if *x == id(5)),
        "{calls:?}"
    );
}

// ---- create from this (V3) -----------------------------------------------

fn history_source() -> FindingSource {
    FindingSource {
        exchange: SourceExchange::History(HistoryId(42)),
        target: Target::new(Scheme::Https, "shop.test", 443),
        origin: hexe_core::findings::Origin {
            kind: hexe_core::findings::OriginKind::History,
            reference: "Proxy #42".into(),
        },
        title: "GET /login".into(),
        url: Some("https://shop.test/login?next=/".into()),
        highlight: Some(Highlight::new(Side::Request, 4..10)),
        as_sent: false,
        prefill: None,
    }
}

#[test]
fn create_from_a_history_row_pins_it_and_toasts_without_switching() {
    let mut w = World::sample();
    w.duplicates = vec![DuplicateHint {
        id: id(2),
        seq: 2,
        title: "Reflected XSS in search".into(),
        reason: DuplicateReason::SameCwe {
            host: "shop.test".into(),
            cwe: 79,
        },
    }];
    let fake = Fake::default();
    let mut f = loaded(&mut w, &fake);
    let mut cx = ToolCx::default();
    assert!(f.receive(
        &AppRequest::CreateFinding(Box::new(history_source())),
        &mut cx
    ));
    // Without an engine in cx it says so; with the fake it creates.
    assert_eq!(
        toasts(&cx.take_requests()),
        vec!["Findings are not available yet".to_owned()]
    );
    let mut cx = ToolCx::default();
    f.create_from(&history_source(), Some(&fake), &mut cx);
    let calls = fake.take();
    let Some((req, Call::CreateFromHistory(d, row, hl))) = calls.first().cloned() else {
        panic!("{calls:?}");
    };
    assert_eq!(d.title, "GET /login");
    assert_eq!(d.status, Status::Draft);
    assert_eq!(row, HistoryId(42));
    assert_eq!(
        hl,
        vec![Highlight::new(Side::Request, 4..10)],
        "selection → first highlight"
    );
    assert_eq!(d.assets[0].host, "shop.test");
    assert_eq!(
        d.origin.as_ref().map(|o| o.reference.as_str()),
        Some("Proxy #42")
    );
    let r = w.answer(&Call::CreateFromHistory(d, row, hl));
    let reqs = reply(&mut f, &fake, req, r);
    assert_eq!(
        toasts(&reqs),
        vec!["Created F-6 · {findings.show} goes there".to_owned()]
    );
    serve(&mut f, &fake, &mut w);
    // The new finding is selected and open, with the duplicate hint row.
    assert_eq!(f.open.as_ref().map(|o| o.finding.seq), Some(6));
    assert_eq!(f.detail_rows().first(), Some(&Row::Duplicate(0)));
}

/// QA-131: twenty duplicate hints show as three rows and one
/// `+ 17 more possible duplicates` link; Title stays in view at 80×24,
/// and the link (or Enter on it) lists them all.
#[test]
fn many_duplicate_hints_are_capped_with_a_list() {
    let mut w = World::sample();
    w.duplicates = (1..=20)
        .rev()
        .map(|seq| DuplicateHint {
            id: id(seq),
            seq,
            title: "GET /p/x".into(),
            reason: DuplicateReason::SimilarTitle {
                host: Some("shop.test".into()),
                similarity: 1.0,
            },
        })
        .collect();
    let fake = Fake::default();
    let mut f = loaded(&mut w, &fake);
    let mut cx = ToolCx::default();
    f.create_from(&history_source(), Some(&fake), &mut cx);
    serve(&mut f, &fake, &mut w);
    let rows = f.detail_rows();
    assert_eq!(
        &rows[..5],
        &[
            Row::Duplicate(0),
            Row::Duplicate(1),
            Row::Duplicate(2),
            Row::MoreDuplicates,
            Row::Title
        ]
    );
    let mut app = App::with_state(state_with(f), 80, 24);
    app.settle();
    let screen = app.screen();
    let shown = screen
        .lines()
        // The lens Detail pane is wide enough for the long lead.
        .filter(|l| l.contains("Duplicate? F-") || l.contains("Possible duplicate of F-"))
        .count();
    assert_eq!(shown, 3, "capped: {screen}");
    assert!(screen.contains("+ 17 more possible dupl"), "{screen}");
    for want in ["Title", "Status", "Severity"] {
        assert!(screen.contains(want), "{want} in view: {screen}");
    }
    // A click on the link lists every hint; choosing one goes there.
    let (x, y) = app.find_text("+ 17 more");
    app.click(x + 2, y);
    let Some(crate::app::Overlay::Menu(m)) = &app.state.overlay else {
        panic!("no list: {}", app.screen());
    };
    assert_eq!(m.entries().len(), 20);
    assert_eq!(
        m.actions().last(),
        Some(&Action::Findings(FindingsCmd::Open(1)))
    );
    assert!(app.screen().contains("F-11"), "{}", app.screen());
    app.keys("esc");
    assert!(app.state.overlay.is_none());
}

/// QA-136: a tool's exchange over the 32 MiB blob cap is pinned cut and
/// marked truncated, not refused; the viewer says `truncated` on the cut
/// side.
#[test]
fn oversized_exchanges_are_pinned_truncated_and_marked() {
    let mut w = World::sample();
    let fake = Fake::default();
    let mut f = loaded(&mut w, &fake);
    let req = HttpMessage::request(&b"GET /dl HTTP/1.1\r\nHost: r.test\r\n\r\n"[..]);
    let mut big = b"HTTP/1.1 200 OK\r\n\r\n".to_vec();
    big.resize(hexe_core::findings::MAX_BLOB_BYTES + 1024, b'z');
    let src = FindingSource::new(
        SourceExchange::Bytes {
            request: req.clone(),
            response: Some(HttpMessage::response(big)),
        },
        req.as_bytes(),
        Target::new(Scheme::Http, "r.test", 80),
        hexe_core::findings::OriginKind::Recast,
        "Recast #1".into(),
    );
    let mut cx = ToolCx::default();
    f.create_from(&src, Some(&fake), &mut cx);
    let calls = fake.take();
    let Some((_, Call::Create(_, ev))) = calls.first() else {
        panic!("{calls:?}");
    };
    let Some(NewEvidenceKind::Exchange {
        response,
        response_truncated,
        request_truncated,
        ..
    }) = ev.first().map(|e| &e.kind)
    else {
        panic!("{ev:?}");
    };
    assert!(*response_truncated && !*request_truncated);
    assert_eq!(
        response.as_ref().map(bytes::Bytes::len),
        Some(hexe_core::findings::MAX_BLOB_BYTES)
    );

    // The marking: F-3's exchange has a truncated response.
    open_seq(&mut f, &fake, &mut w, 3);
    f.show(Shown::Evidence(0, Side::Response), Some(&fake));
    serve(&mut f, &fake, &mut w);
    let mut app = App::with_state(state_with(f), 200, 60);
    app.settle();
    let screen = app.screen();
    assert!(screen.contains("Response · truncated"), "{screen}");
    assert!(screen.contains("· truncated · 2 highlights"), "{screen}");
}

#[test]
fn bytes_sources_carry_their_exchange() {
    let mut w = World::sample();
    let fake = Fake::default();
    let mut f = loaded(&mut w, &fake);
    let req = HttpMessage::request(&b"POST /api HTTP/1.1\r\nHost: r.test\r\n\r\n"[..]);
    let src = FindingSource::new(
        SourceExchange::Bytes {
            request: req.clone(),
            response: None,
        },
        req.as_bytes(),
        Target::new(Scheme::Http, "r.test", 8080),
        hexe_core::findings::OriginKind::Recast,
        "Recast #2".into(),
    );
    let mut cx = ToolCx::default();
    f.create_from(&src, Some(&fake), &mut cx);
    let calls = fake.take();
    let Some((_, Call::Create(d, ev))) = calls.first() else {
        panic!("{calls:?}");
    };
    assert_eq!(d.title, "POST /api");
    assert_eq!(d.assets[0].url.as_deref(), Some("http://r.test:8080/api"));
    let Some(NewEvidenceKind::Exchange {
        request, response, ..
    }) = ev.first().map(|e| &e.kind)
    else {
        panic!("{ev:?}");
    };
    assert_eq!(&request[..], req.as_bytes());
    assert!(response.is_none());
}

/// §7 (§14 request 1): a source pinned as sent while the tool shows an
/// edited request says so in both success toasts, within the budget; an
/// unedited one keeps `goes there`.
#[test]
fn as_sent_sources_say_so_when_created_or_added() {
    let req = HttpMessage::request(&b"GET /a HTTP/1.1\r\nHost: r.test\r\n\r\n"[..]);
    let src = |as_sent: bool| {
        FindingSource::new(
            SourceExchange::Bytes {
                request: req.clone(),
                response: None,
            },
            req.as_bytes(),
            Target::new(Scheme::Http, "r.test", 80),
            hexe_core::findings::OriginKind::Recast,
            "Recast #1".into(),
        )
        .with_as_sent(as_sent)
    };
    for (as_sent, created, added) in [
        (
            true,
            "Created F-6 · as sent, not as edited",
            "Added to F-2 · as sent, not as edited",
        ),
        (
            false,
            "Created F-6 · {findings.show} goes there",
            "Added to F-2 · {findings.show} goes there",
        ),
    ] {
        let mut w = World::sample();
        let fake = Fake::default();
        let mut f = loaded(&mut w, &fake);
        let mut cx = ToolCx::default();
        f.create_from(&src(as_sent), Some(&fake), &mut cx);
        let calls = fake.take();
        let Some((req, call)) = calls.first().cloned() else {
            panic!("{calls:?}");
        };
        let r = w.answer(&call);
        let reqs = reply(&mut f, &fake, req, r);
        assert_eq!(toasts(&reqs), vec![created.to_owned()]);
        assert!(created.chars().count() <= crate::toast::BUDGET);

        let mut w = World::sample();
        let fake = Fake::default();
        let mut f = loaded(&mut w, &fake);
        f.add_evidence(src(as_sent), Some(&fake), &mut cx);
        serve(&mut f, &fake, &mut w);
        let pick = f
            .pick
            .as_ref()
            .and_then(|(_, rows)| rows.iter().position(|r| r.seq == 2));
        let Some(pick) = pick else {
            panic!("F-2 not offered");
        };
        act(
            &mut f,
            &fake,
            Action::Findings(FindingsCmd::AddEvidenceTo(pick)),
        );
        let reqs = serve(&mut f, &fake, &mut w);
        assert_eq!(toasts(&reqs), vec![added.to_owned()]);
    }
}

#[test]
fn add_as_evidence_opens_a_picker_of_recent_findings() {
    let mut w = World::sample();
    let fake = Fake::default();
    let mut f = loaded(&mut w, &fake);
    let mut cx = ToolCx::default();
    f.add_evidence(history_source(), Some(&fake), &mut cx);
    let calls = fake.take();
    let Some((req, Call::List(q))) = calls.first().cloned() else {
        panic!("{calls:?}");
    };
    assert_eq!(
        (q.sort, q.dir, q.limit),
        (FindingSort::Updated, SortDir::Desc, 12)
    );
    let r = w.answer(&Call::List(q));
    let reqs = reply(&mut f, &fake, req, r);
    let Some(AppRequest::OpenOverlay(o)) = reqs.first() else {
        panic!("{reqs:?}");
    };
    let crate::app::Overlay::Menu(m) = &**o else {
        panic!("not a menu");
    };
    assert_eq!(m.entries().len(), 5);
    assert!(
        m.entries()[0].label().starts_with("F-"),
        "{}",
        m.entries()[0].label()
    );
    act(
        &mut f,
        &fake,
        Action::Findings(FindingsCmd::AddEvidenceTo(1)),
    );
    let calls = fake.take();
    assert!(
        matches!(calls.first(), Some((_, Call::AddFromHistory(_, HistoryId(42), hl))) if hl.len() == 1),
        "{calls:?}"
    );
    // The waiting evidence is used once.
    let reqs = act(
        &mut f,
        &fake,
        Action::Findings(FindingsCmd::AddEvidenceTo(1)),
    );
    assert_eq!(
        toasts(&reqs),
        vec!["Nothing to add · pick a request first".to_owned()]
    );
    // With no findings it says how to create one.
    let mut empty = World::default();
    let mut g = Findings::default();
    g.add_evidence(history_source(), Some(&fake), &mut cx);
    let reqs = serve(&mut g, &fake, &mut empty);
    assert_eq!(
        toasts(&reqs),
        vec!["No findings yet · {findings.create_from} creates one".to_owned()]
    );
}

/// A tool whose selected row is a history row (stands in for Proxy).
#[derive(Debug)]
struct Source(PaneSet);

impl ToolView for Source {
    fn tree(&self) -> crate::dispatch::LensTree {
        // ST6.2: a test probe's tree stands for its pane chain.
        crate::dispatch::chain_tree("probe", "Probe", &self.focus_chain())
    }

    fn id(&self) -> ToolId {
        ToolId::Proxy
    }

    crate::tools::sources_self!();
    fn panes(&self) -> &PaneSet {
        &self.0
    }
    fn panes_mut(&mut self) -> &mut PaneSet {
        &mut self.0
    }
    fn context_menu(&self, _at: &MenuTarget) -> Option<Menu> {
        Some(Menu::new(crate::menu::send_entries(None)))
    }
}

impl crate::tools::Sources for Source {
    fn finding_source(&self) -> Result<FindingSource, &'static str> {
        Ok(history_source())
    }
}

#[test]
fn alt_f_and_the_menu_create_from_any_tool_without_switching() {
    let mut app = App::sized(120, 40);
    app.install(Box::new(Source(PaneSet::new(
        &PANES[..1],
        Split::Rows(&[100]),
    ))));
    app.act(Action::SelectTab(ToolId::Proxy.tab()));
    app.keys("alt+f");
    assert_eq!(app.active(), ToolId::Proxy, "never switches tools");
    assert!(
        app.toast().contains("Findings are not available yet"),
        "{}",
        app.toast()
    );
    // The menu offers both rows right after the send group.
    app.keys("alt+m");
    let Some(crate::app::Overlay::Menu(m)) = &app.state.overlay else {
        panic!("no menu");
    };
    let labels: Vec<&str> = m.entries().iter().map(crate::menu::Entry::label).collect();
    assert_eq!(
        labels,
        [
            "Send to Recast",
            "Send to Ritual",
            "Create finding from this",
            "Add as evidence to…"
        ]
    );
    app.keys("esc");
    // Go to Findings is Alt+Shift+F.
    app.keys("alt+shift+f");
    assert_eq!(app.active(), ToolId::Findings);
    // In Findings, a tool with nothing selected says why.
    app.act(Action::SelectTab(ToolId::Transmuter.tab()));
    app.keys("alt+f");
    assert!(
        app.toast().starts_with("Nothing to record"),
        "{}",
        app.toast()
    );
}

// ---- rendering ------------------------------------------------------------

/// The rare fields beside the list: the list is the left bar's page from
/// 100 columns; below them the body shows one of the two.
#[test]
fn details_snapshots_at_80x24_and_200x60() {
    for (w_, h_) in [(80, 24), (200, 60)] {
        let mut w = World::sample();
        let fake = Fake::default();
        let mut f = loaded(&mut w, &fake);
        open_seq(&mut f, &fake, &mut w, 3);
        f.focus(DETAIL);
        let mut app = App::with_state(state_with(f), w_, h_);
        app.settle();
        let screen = app.screen();
        assert!(screen.contains("SQL injection in login"), "{screen}");
        assert!(screen.contains("Detail · F-3 · v1"), "{screen}");
        insta::assert_snapshot!(format!("findings_details_{w_}x{h_}"), screen);
        let want = HitTarget::Button(Box::new(Action::Findings(FindingsCmd::SetStatus(
            Status::Confirmed,
        ))));
        app.find(|t| *t == want);
        app.find(|t| matches!(t, HitTarget::Row { pane: DETAIL, .. }));
        if w_ >= 100 {
            assert!(screen.contains("← Places"), "{screen}");
            app.find(|t| matches!(t, HitTarget::Row { pane: LIST, .. }));
        }
    }
}

#[test]
fn empty_state_teaches_the_create_key() {
    let mut app = App::with_state(state_with(Findings::default()), 80, 24);
    app.settle();
    let screen = app.screen();
    assert!(screen.contains("No findings yet"), "{screen}");
    assert!(
        screen.contains("Right-click a request › Create finding"),
        "{screen}"
    );
    assert!(
        screen.contains("N starts a blank one") || screen.contains("n starts a blank one"),
        "{screen}"
    );
    insta::assert_snapshot!("findings_empty_80x24", screen);
}

/// Beside an empty list on the left bar the page alone says that there is
/// nothing and what to do, before a project answered too.
#[test]
fn an_empty_list_on_the_bar_leaves_the_words_to_the_page() {
    for total in [None, Some(0)] {
        let f = Findings {
            total,
            ..Findings::default()
        };
        let mut app = App::with_state(state_with(f), 160, 40);
        app.settle();
        let screen = app.screen();
        assert_eq!(screen.matches("No findings yet").count(), 1, "{screen}");
        assert!(screen.contains("or press n for a blank one"), "{screen}");
        assert!(!screen.contains("No finding selected"), "{screen}");
    }
}

#[test]
fn cvss_pickers_snapshot() {
    let mut w = World::sample();
    let fake = Fake::default();
    let mut f = loaded(&mut w, &fake);
    open_seq(&mut f, &fake, &mut w, 3);
    f.focus(DETAIL);
    f.select_detail(Row::Cvss);
    act(&mut f, &fake, Action::Confirm);
    assert!(f.cvss_open);
    f.select_detail(Row::Metric(0));
    let mut app = App::with_state(state_with(f), 80, 24);
    app.settle();
    let screen = app.screen();
    assert!(
        screen.contains("  AV        [N] A  L  P   Attack Ve"),
        "{screen}"
    );
    // The selected metric in full, and the scroll cue, in the border.
    assert!(screen.contains("AV Attack Vector: Network"), "{screen}");
    assert!(screen.contains("↓"), "scroll cue: {screen}");
    assert!(screen.contains("[N]"), "{screen}");
    insta::assert_snapshot!("findings_cvss_80x24", screen);
    // Clicking a value sets it.
    let want = Action::Findings(FindingsCmd::CvssSet {
        metric: 0,
        value: 1,
    });
    app.find(|t| *t == HitTarget::Button(Box::new(want.clone())));
}

/// E6: an app state with Findings showing evidence 1 (an exchange; its
/// response side when `response`, else its request) in the viewer.
pub(crate) fn evidence_state(response: bool) -> AppState {
    state_with(evidence_open(response))
}

/// The Findings of [`evidence_state`]: Detail over Viewer, whose divider is
/// the view's only one.
pub(crate) fn evidence_open(response: bool) -> Findings {
    let mut w = World::sample();
    let fake = Fake::default();
    let mut f = loaded(&mut w, &fake);
    open_seq(&mut f, &fake, &mut w, 3);
    f.focus(DETAIL);
    f.select_detail(Row::Evidence(0));
    act(&mut f, &fake, Action::Confirm);
    serve(&mut f, &fake, &mut w);
    if response {
        // The blob loads through the engine, which the app driver lacks.
        f.show(Shown::Evidence(0, Side::Response), Some(&fake));
        serve(&mut f, &fake, &mut w);
    }
    f
}

#[test]
fn evidence_snapshot_shows_the_exchange_and_its_highlight() {
    let mut w = World::sample();
    let fake = Fake::default();
    let mut f = loaded(&mut w, &fake);
    open_seq(&mut f, &fake, &mut w, 3);
    f.focus(DETAIL);
    f.select_detail(Row::Evidence(0));
    act(&mut f, &fake, Action::Confirm);
    serve(&mut f, &fake, &mut w);
    let mut app = App::with_state(state_with(f), 200, 60);
    app.settle();
    let screen = app.screen();
    assert!(
        screen.contains("Evidence 1 · Request │ Response"),
        "{screen}"
    );
    assert!(
        screen.contains("1 Exchange POST /login · truncated · 2 highlights"),
        "{screen}"
    );
    assert!(screen.contains("user=admin'--&pass=x"), "{screen}");
    insta::assert_snapshot!("findings_evidence_200x60", screen);
    // The highlight is drawn as an insertion overlay.
    let styled = app.styled();
    assert!(styled.contains("insertion"), "{styled}");
    // The side labels are buttons.
    app.find(|t| *t == HitTarget::Button(Box::new(Action::Findings(FindingsCmd::ViewNext))));
}

impl Findings {
    /// The detail title says `saving…` (tests).
    fn detail_title_saving(&self) -> bool {
        self.open.as_ref().is_some_and(|o| o.saving.is_some())
    }
}

// ---- real engine ----------------------------------------------------------

/// Create from a Proxy history row by keyboard, edit the title in
/// Findings, then reload the project: the finding, its edit and its pinned
/// exchange survive.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn engine_round_trip_create_edit_reload() {
    use crate::testkit::RealEngine;
    use hexe_core::history::{NewEntry, ToolSource};
    let mut rig = RealEngine::start().await;
    let Some(history) = rig.engine.handle().history().cloned() else {
        panic!("no history store");
    };
    let inserted = history
        .insert(vec![NewEntry::new(
            ToolSource::Proxy,
            Target::new(Scheme::Https, "app.example", 443),
            HttpMessage::request(
                &b"GET /v3-roundtrip?q=1 HTTP/1.1\r\nHost: app.example\r\n\r\n"[..],
            ),
            Some(HttpMessage::response(
                &b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok"[..],
            )),
        )])
        .await;
    assert!(inserted.is_ok(), "{inserted:?}");
    let mut app = App::sized(200, 60);
    app.attach(&rig);
    app.act(Action::SelectTab(ToolId::Proxy.tab()));
    app.wait_for_screen(&mut rig, "/v3-roundtrip").await;
    let (x, y) = app.find_text("/v3-roundtrip");
    app.click(x, y);
    app.pump(&mut rig, Duration::from_millis(200)).await;
    app.keys("alt+f");
    app.wait_for_screen(&mut rig, "Created F-1").await;
    assert_eq!(app.active(), ToolId::Proxy, "never switches tools");

    app.keys("alt+shift+f");
    app.wait_for_screen(&mut rig, "GET /v3-roundtrip").await;
    app.wait_for_screen(&mut rig, "1 Exchange GET /v3-roundtrip")
        .await;
    // Edit the title: Detail, Title row, Enter, clear, type, Enter.
    app.keys("tab");
    app.act(Action::ScrollTop);
    app.keys("enter ctrl+u");
    app.type_text("Open redirect in v3-roundtrip");
    app.keys("enter");
    app.wait_for_screen(&mut rig, "· v2").await;

    // Reload: a new engine on the same project shows the edit.
    let mut rig = rig.restart().await;
    let mut app = App::sized(200, 60);
    app.attach(&rig);
    app.act(Action::SelectTab(ToolId::Findings.tab()));
    app.wait_for_screen(&mut rig, "Open redirect in v3-roundtrip")
        .await;
    app.wait_for_screen(&mut rig, "1 Exchange GET /v3-roundtrip")
        .await;
    // History cleared: the pinned exchange still opens from the store.
    if let Some(h) = rig.engine.handle().history().cloned() {
        let _ = h.clear().await;
    }
    app.keys("tab");
    let rows = app.screen();
    assert!(rows.contains("Evidence"), "{rows}");
    rig.shutdown(Duration::from_secs(3)).await;
}

// ---- QA review V2/V3: data integrity ---------------------------------------

/// The update calls in `calls`, in order.
fn updates(calls: &[(RequestId, Call)]) -> Vec<(RequestId, u64, FindingDraft)> {
    calls
        .iter()
        .filter_map(|(r, c)| match c {
            Call::Update(_, v, d) => Some((*r, *v, d.clone())),
            _ => None,
        })
        .collect()
}

/// Answers every call but the updates; returns those unanswered.
fn serve_but_updates(f: &mut Findings, fake: &Fake, w: &mut World) -> Vec<(RequestId, Call)> {
    let mut held = Vec::new();
    for _ in 0..20 {
        let calls = fake.take();
        if calls.is_empty() {
            break;
        }
        for (req, call) in calls {
            if matches!(call, Call::Update(..)) {
                held.push((req, call));
            } else {
                let result = w.answer(&call);
                reply(f, fake, req, result);
            }
        }
    }
    held
}

/// Title edit (`!` appended) on the open finding; returns its update.
fn edit_title(f: &mut Findings, fake: &Fake) -> (RequestId, Call) {
    f.focus(DETAIL);
    f.select_detail(Row::Title);
    act(f, fake, Action::Confirm);
    act(f, fake, key(Key::Char('!')));
    act(f, fake, Action::Confirm);
    let calls = fake.take();
    let Some(u) = calls
        .into_iter()
        .find(|(_, c)| matches!(c, Call::Update(..)))
    else {
        panic!("no update");
    };
    u
}

/// Regression: an edit queued behind an in-flight save was dropped when
/// another finding was opened before the save answered (`on_loaded`
/// replaced the open finding, and the reply found nothing to chain to).
#[test]
fn switching_findings_while_saving_keeps_the_queued_edit() {
    let mut w = World::sample();
    let fake = Fake::default();
    let mut f = loaded(&mut w, &fake);
    let (save, call) = edit_title(&mut f, &fake);
    // Queued behind the save: status FalsePositive → Fixed.
    f.select_detail(Row::Status);
    act(&mut f, &fake, Action::Findings(FindingsCmd::StepNext));
    assert!(fake.take().is_empty(), "queued, not sent");
    // Open F-4 before the save answers.
    f.focus(LIST);
    act(&mut f, &fake, Action::ScrollDown);
    let held = serve_but_updates(&mut f, &fake, &mut w);
    assert!(held.is_empty(), "{held:?}");
    assert_eq!(f.open.as_ref().map(|o| o.finding.seq), Some(4));
    // The save answers: the queued edit follows, on the new version.
    let r = w.answer(&call);
    reply(&mut f, &fake, save, r);
    let calls = fake.take();
    let ups = updates(&calls);
    assert_eq!(ups.len(), 1, "{calls:?}");
    assert_eq!(ups[0].1, 2);
    assert_eq!(ups[0].2.status, Status::Fixed);
    assert_eq!(ups[0].2.title, "Missing HSTS header!");
    let r = w.answer(&Call::Update(id(5), 2, ups[0].2.clone()));
    reply(&mut f, &fake, ups[0].0, r);
    let stored = &w.findings[4].draft;
    assert_eq!(
        (stored.title.as_str(), stored.status),
        ("Missing HSTS header!", Status::Fixed)
    );
    assert!(f.parked.is_empty());
    // F-4 stayed open throughout.
    assert_eq!(f.open.as_ref().map(|o| o.finding.seq), Some(4));
}

/// Regression: a save of a finding the user had left failed silently.
#[test]
fn a_failed_save_of_a_finding_left_is_toasted() {
    let mut w = World::sample();
    let fake = Fake::default();
    let mut f = loaded(&mut w, &fake);
    let (save, call) = edit_title(&mut f, &fake);
    f.focus(LIST);
    act(&mut f, &fake, Action::ScrollDown);
    serve_but_updates(&mut f, &fake, &mut w);
    // Someone else saved F-5 meanwhile.
    w.findings[4].version = 9;
    let r = w.answer(&call);
    assert!(r.is_err());
    let reqs = reply(&mut f, &fake, save, r);
    assert_eq!(
        toasts(&reqs),
        vec!["F-5 changed elsewhere · last edit not saved".to_owned()]
    );
    assert!(f.parked.is_empty());
    assert!(updates(&fake.take()).is_empty(), "never retried blindly");
}

/// Going back to a finding whose save is still in flight carries on with
/// the local draft (never the older stored copy).
#[test]
fn returning_to_a_finding_still_saving_keeps_its_draft() {
    let mut w = World::sample();
    let fake = Fake::default();
    let mut f = loaded(&mut w, &fake);
    let (save, call) = edit_title(&mut f, &fake);
    f.focus(LIST);
    act(&mut f, &fake, Action::ScrollDown);
    serve_but_updates(&mut f, &fake, &mut w);
    act(&mut f, &fake, Action::ScrollUp);
    serve_but_updates(&mut f, &fake, &mut w);
    let o = f.open.as_ref().unwrap_or_else(|| panic!("open"));
    assert_eq!(o.finding.seq, 5);
    assert_eq!(o.draft.title, "Missing HSTS header!");
    assert!(o.saving.is_some());
    let r = w.answer(&call);
    reply(&mut f, &fake, save, r);
    let o = f.open.as_ref().unwrap_or_else(|| panic!("open"));
    assert_eq!((o.finding.version, o.saving), (2, None));
}

/// Regression: a resync reload while a save was in flight overwrote the
/// draft and dropped the edit queued behind it.
#[test]
fn a_reload_during_a_save_never_drops_queued_edits() {
    let mut w = World::sample();
    let fake = Fake::default();
    let mut f = loaded(&mut w, &fake);
    let (save, call) = edit_title(&mut f, &fake);
    f.select_detail(Row::Status);
    act(&mut f, &fake, Action::Findings(FindingsCmd::StepNext));
    let mut cx = ToolCx::default();
    f.on_notice(&EngineNotice::FindingsResync, Some(&fake), &mut cx);
    let held = serve_but_updates(&mut f, &fake, &mut w);
    assert!(held.is_empty());
    let o = f.open.as_ref().unwrap_or_else(|| panic!("open"));
    assert_eq!(o.draft.status, Status::Fixed, "kept");
    let r = w.answer(&call);
    reply(&mut f, &fake, save, r);
    let ups = updates(&fake.take());
    assert_eq!(ups.len(), 1);
    assert_eq!(ups[0].2.status, Status::Fixed);
}

/// Section 11: after a conflict, Markdown text that was not stored stays
/// in the viewer marked unsaved (`•`), so it can be saved on purpose.
#[test]
fn a_conflict_keeps_viewer_text_marked_unsaved() {
    let mut w = World::sample();
    let fake = Fake::default();
    let mut f = loaded(&mut w, &fake);
    f.focus(DETAIL);
    f.select_detail(Row::Text(TextField::Risk));
    act(&mut f, &fake, Action::Confirm);
    for c in "Takeover".chars() {
        act(&mut f, &fake, key(Key::Char(c)));
    }
    w.findings[4].version = 7;
    w.findings[4].draft.title = "Changed elsewhere".into();
    act(&mut f, &fake, Action::FocusNext);
    let reqs = serve(&mut f, &fake, &mut w);
    assert!(toasts(&reqs)
        .iter()
        .any(|t| t.contains("changed elsewhere")));
    let o = f.open.as_ref().unwrap_or_else(|| panic!("open"));
    assert_eq!(o.finding.version, 7);
    assert_eq!(o.draft.risk, "", "nothing overwritten");
    assert!(f.viewer.dirty, "marked unsaved");
    let text = f
        .viewer
        .editor
        .as_ref()
        .map(|e| e.message().as_bytes().to_vec());
    assert_eq!(text.as_deref(), Some(&b"Takeover"[..]));
    // Saving it again is deliberate and goes on top of version 7.
    act(&mut f, &fake, Action::Findings(FindingsCmd::Save));
    let ups = updates(&fake.take());
    assert_eq!(ups.len(), 1);
    assert_eq!((ups[0].1, ups[0].2.risk.as_str()), (7, "Takeover"));
    assert_eq!(ups[0].2.title, "Changed elsewhere", "their edit kept");
}

/// Someone else's edit to the text shown (unedited) in the viewer shows
/// up after the reload, instead of the stale copy.
#[test]
fn a_reload_refreshes_unedited_viewer_text() {
    let mut w = World::sample();
    let fake = Fake::default();
    let mut f = loaded(&mut w, &fake);
    f.focus(DETAIL);
    f.select_detail(Row::Text(TextField::Description));
    act(&mut f, &fake, Action::Confirm);
    w.findings[4].version = 2;
    w.findings[4].draft.description = "Written elsewhere".into();
    let mut cx = ToolCx::default();
    f.on_notice(
        &EngineNotice::FindingsChanged(FindingsEvent::Updated {
            id: id(5),
            version: 2,
        }),
        Some(&fake),
        &mut cx,
    );
    serve(&mut f, &fake, &mut w);
    let text = f
        .viewer
        .editor
        .as_ref()
        .map(|e| e.message().as_bytes().to_vec());
    assert_eq!(text.as_deref(), Some(&b"Written elsewhere"[..]));
    assert!(!f.viewer.dirty);
}

/// The duplicate probe runs on a real title change only.
#[test]
fn an_unchanged_title_does_not_probe_for_duplicates() {
    let mut w = World::sample();
    let fake = Fake::default();
    let mut f = loaded(&mut w, &fake);
    f.focus(DETAIL);
    f.select_detail(Row::Title);
    act(&mut f, &fake, Action::Confirm);
    act(&mut f, &fake, Action::Confirm);
    let calls = fake.take();
    assert!(
        calls
            .iter()
            .all(|(_, c)| !matches!(c, Call::Duplicates(_) | Call::Update(..))),
        "{calls:?}"
    );
}

/// A pasted vector with control characters is refused without echoing
/// them into the toast.
#[test]
fn a_bad_pasted_vector_toasts_without_controls() {
    let mut w = World::sample();
    let fake = Fake::default();
    let mut f = loaded(&mut w, &fake);
    f.focus(DETAIL);
    f.select_detail(Row::Cvss);
    let reqs = act(
        &mut f,
        &fake,
        Action::Paste("CVSS:4.0/\u{1b}[2J\u{202e}:N".into()),
    );
    let t = toasts(&reqs);
    assert_eq!(t.len(), 1, "{t:?}");
    assert!(t[0].starts_with("Bad CVSS vector"), "{t:?}");
    assert!(
        !t[0].contains('\u{1b}') && !t[0].contains('\u{202e}'),
        "{t:?}"
    );
    assert!(f.open.as_ref().is_some_and(|o| o.draft.cvss.is_none()));
}

/// Hostile titles, Markdown and notes render escaped and within the
/// panes at every size.
#[test]
fn hostile_content_renders_escaped() {
    let evil = "\u{1b}[2J\u{1b}]52;c;AAAA\u{7}\u{202e}gnp.exe\u{200b}\r\n";
    let mut w = World::sample();
    w.findings[4].draft.title = format!("XSS {evil} {}", "A".repeat(4000));
    w.findings[4].draft.description = format!("{evil}{}", "line\n".repeat(20_000));
    w.findings[4].draft.tags.insert(format!("t{}", "\u{202e}x"));
    w.evidence.insert(
        id(5),
        vec![Evidence {
            id: eid(9),
            finding: id(5),
            kind: EvidenceKind::Note {
                text: format!("note {evil}"),
            },
            caption: Some(format!("cap {evil}")),
            created_at: UNIX_EPOCH,
        }],
    );
    for (wd, ht) in [(60, 16), (80, 24), (200, 60)] {
        let fake = Fake::default();
        let mut f = loaded(&mut w, &fake);
        f.focus(DETAIL);
        f.select_detail(Row::Text(TextField::Description));
        act(&mut f, &fake, Action::Confirm);
        let mut app = App::with_state(state_with(f), wd, ht);
        app.settle();
        let screen = app.screen();
        for bad in ['\u{1b}', '\u{7}', '\u{202e}', '\u{200b}', '\r'] {
            assert!(!screen.contains(bad), "{bad:?} at {wd}x{ht}:\n{screen}");
        }
        for line in screen.lines() {
            assert!(crate::ui::width(line) <= wd, "{wd}x{ht} overflow: {line:?}");
        }
    }
}

// ---- UX review V2/V3: hints, links, narrow layout ---------------------------

/// Section 9: Detail's hints follow the row (no hint for a key that does
/// nothing there), and ←/→ is taught on the CVSS metric rows.
#[test]
fn detail_hints_follow_the_selected_row() {
    let mut w = World::sample();
    let fake = Fake::default();
    let mut f = loaded(&mut w, &fake);
    open_seq(&mut f, &fake, &mut w, 3);
    f.focus(DETAIL);
    let verbs = |f: &Findings| -> Vec<&'static str> { f.hints().iter().map(|h| h.verb).collect() };
    f.select_detail(Row::Title);
    assert_eq!(verbs(&f), ["edit", "status"]);
    f.select_detail(Row::Status);
    assert_eq!(verbs(&f), ["menu", "next", "prev", "status"]);
    f.select_detail(Row::Severity);
    assert_eq!(verbs(&f), ["status"], "follows CVSS");
    f.select_detail(Row::Cvss);
    assert_eq!(verbs(&f), ["metrics", "clear", "status"]);
    act(&mut f, &fake, Action::Confirm);
    assert_eq!(verbs(&f), ["close", "clear", "status"]);
    f.select_detail(Row::Metric(0));
    assert_eq!(verbs(&f), ["next", "prev", "clear", "status"]);
    f.select_detail(Row::Tags);
    assert_eq!(verbs(&f), ["edit", "status"], "no Del without tags");
    f.select_detail(Row::Text(TextField::Description));
    assert_eq!(verbs(&f), ["open", "status"]);
    f.select_detail(Row::Text(TextField::Risk));
    assert_eq!(verbs(&f), ["write", "status"]);
    f.select_detail(Row::Evidence(0));
    assert_eq!(verbs(&f), ["open", "recast", "remove", "status"]);
    // The status bar shows the keys: → / ← step a metric.
    f.select_detail(Row::Metric(0));
    let mut app = App::with_state(state_with(f), 200, 60);
    app.settle();
    let screen = app.screen();
    let bar = screen.lines().last().unwrap_or_default();
    assert!(bar.contains("next") && bar.contains("prev"), "{bar}");
    // → steps the metric through the keymap (AV: N → A).
    app.keys("right");
    let screen = app.screen();
    assert!(screen.contains("AV Attack Vector: Adjacent"), "{screen}");
}

fn with_duplicate(seq_open: u32) -> (World, Fake, Findings) {
    let mut w = World::sample();
    let fake = Fake::default();
    let mut f = loaded(&mut w, &fake);
    open_seq(&mut f, &fake, &mut w, seq_open);
    let open = f.open.as_ref().map(|o| o.finding.id).unwrap_or(id(0));
    f.hints.insert(
        open,
        vec![DuplicateHint {
            id: id(2),
            seq: 2,
            title: "Reflected XSS in search".into(),
            reason: DuplicateReason::SameCwe {
                host: "shop.test".into(),
                cwe: 79,
            },
        }],
    );
    f.focus(DETAIL);
    (w, fake, f)
}

/// Whether the finding `label` is the open one.
fn opened(screen: &str, label: &str) -> bool {
    screen.contains(&format!("Detail · {label} · "))
}

/// Section 5 / request 7: `F-n` is a link (accent, underlined); a single
/// click on it opens that finding, a single click elsewhere on the row
/// only selects the row, a double click anywhere opens.
#[test]
fn the_duplicate_link_opens_and_the_row_selects() {
    let (_, _, f) = with_duplicate(3);
    let mut app = App::with_state(state_with(f), 200, 60);
    app.settle();
    assert!(opened(&app.screen(), "F-3"), "{}", app.screen());
    // Elsewhere on the row: selects it, F-3 stays.
    let (x, y) = app.find_text("Possible duplicate");
    app.click(x, y);
    assert!(opened(&app.screen(), "F-3"), "{}", app.screen());
    // The link: opens F-2.
    let link = HitTarget::Button(Box::new(Action::Findings(FindingsCmd::Open(2))));
    let (lx, ly) = app.find(|t| *t == link);
    assert_eq!(ly, y);
    // Fold 15: the `F-2` cells themselves are `accent` + underlined, on
    // the `warn` row (other cells on screen are `accent` too).
    let Some((rect, _)) = app.hits().region_at(lx, ly) else {
        panic!("no link region");
    };
    let theme = app.state.theme;
    let cells: Vec<_> = (rect.x..rect.right())
        .map(|cx| app.buffer()[(cx, ly)].clone())
        .collect();
    let text: String = cells.iter().map(|c| c.symbol()).collect();
    assert_eq!(text, "F-2");
    for c in &cells {
        assert_eq!(c.fg, theme.accent, "{c:?}");
        assert!(
            c.modifier.contains(ratatui::style::Modifier::UNDERLINED),
            "{c:?}"
        );
    }
    let before = app.buffer()[(rect.x - 1, ly)].clone();
    assert!(
        !before
            .modifier
            .contains(ratatui::style::Modifier::UNDERLINED),
        "{before:?}"
    );
    let (px, _) = app.find_text("Possible duplicate");
    assert_eq!(app.buffer()[(px, ly)].fg, theme.warn);
    app.click(lx, ly);
    assert!(opened(&app.screen(), "F-2"), "{}", app.screen());

    // A double click elsewhere on the row opens too.
    let (_, _, f) = with_duplicate(3);
    let mut app = App::with_state(state_with(f), 200, 60);
    app.settle();
    let (x, y) = app.find_text("Possible duplicate");
    app.dbl(x, y);
    assert!(opened(&app.screen(), "F-2"), "{}", app.screen());
}

/// A small terminal: the list, or Detail and Viewer in one deck slot.
#[test]
fn narrow_layout_snapshots_at_60x16() {
    let mut w = World::sample();
    let fake = Fake::default();
    let mut f = loaded(&mut w, &fake);
    open_seq(&mut f, &fake, &mut w, 3);
    f.focus(LIST);
    let mut app = App::with_state(state_with(f), 60, 16);
    app.settle();
    let screen = app.screen();
    assert!(screen.contains("Default credentials on admin"), "{screen}");
    assert!(!screen.contains("Detail · "), "the list alone: {screen}");
    insta::assert_snapshot!("findings_list_60x16", screen);

    let mut f = loaded(&mut w, &fake);
    open_seq(&mut f, &fake, &mut w, 3);
    f.focus(DETAIL);
    f.select_detail(Row::Title);
    let mut app = App::with_state(state_with(f), 60, 16);
    app.settle();
    let screen = app.screen();
    assert!(screen.contains("SQL injection in login"), "{screen}");
    insta::assert_snapshot!("findings_detail_60x16", screen);
    // The deck's Viewer title is a button that flips the deck.
    let show = HitTarget::Button(Box::new(Action::Findings(FindingsCmd::ShowPane(
        u8::try_from(VIEWER).unwrap_or(0),
    ))));
    app.find(|t| *t == show);
    // Enter on a text row flips the deck to the viewer; Esc flips back.
    app.keys("end");
    app.keys("up up up");
    app.keys("enter");
    assert!(
        app.screen().contains("Detail · F-3 · v1 │ ▸ Description"),
        "{}",
        app.screen()
    );
    app.keys("esc");
    let screen = app.screen();
    assert!(
        screen.contains("▸ Detail · F-3 · v1 │ Description"),
        "{screen}"
    );
}

/// The list has no chips and no headers: its menu filters and sorts, and
/// a filter that is on says so over the rows.
#[test]
fn the_lists_menu_filters_and_sorts() {
    let mut w = World::sample();
    let fake = Fake::default();
    let mut f = loaded(&mut w, &fake);
    let Some(m) = f.context_menu(&MenuTarget::Keyboard) else {
        panic!("no menu")
    };
    let labels: Vec<&str> = m.entries().iter().map(crate::menu::Entry::label).collect();
    for want in ["Filter", "Sort", "Copy as Markdown", "Show not real"] {
        assert!(labels.contains(&want), "{want}: {labels:?}");
    }
    // F-3 follows its CVSS vector to Critical and nothing in the sample is
    // High, so Medium is the severity that narrows the list to one finding
    // (Confirmed F-2).
    f.filter.severities.push(Severity::Medium);
    f.refresh(Some(&fake));
    serve(&mut f, &fake, &mut w);
    let mut app = App::with_state(state_with(f), 60, 16);
    app.settle();
    let screen = app.screen();
    assert!(screen.contains("1 of 5  clear"), "{screen}");
}

/// QA-134: an open inline field and the `/` filter name the key that
/// commits them (Enter is typed into the field, so the keymap's text-entry
/// rule hides its binding); a click on the hint commits too.
#[test]
fn open_fields_name_enter_in_the_status_bar() {
    let mut w = World::sample();
    let fake = Fake::default();
    let mut f = loaded(&mut w, &fake);
    f.focus(DETAIL);
    f.select_detail(Row::Title);
    let mut app = App::with_state(state_with(f), 120, 40);
    app.settle();
    let bottom = |app: &App| app.screen().lines().last().unwrap_or_default().to_owned();
    app.keys("enter");
    assert!(
        // The lens status line puts `F8 mode` after the pane's hints (U7).
        bottom(&app).contains("Enter save · Esc cancel · F8 mode"),
        "{}",
        bottom(&app)
    );
    app.type_text("!");
    let (x, y) = app.find_text("Enter save");
    app.click(x, y);
    assert!(
        !bottom(&app).contains("Enter save"),
        "the click saved and closed the field: {}",
        bottom(&app)
    );
    app.keys("shift+tab");
    app.keys("/");
    assert!(
        bottom(&app).contains("Enter apply · Esc cancel · F8 mode"),
        "{}",
        bottom(&app)
    );
    app.keys("esc");
}

/// ST0 (U7): at 120 columns `F8 mode` comes after the pane's own hints,
/// before `^Q quit`.
#[test]
fn f8_mode_follows_the_panes_hints_at_120() {
    let mut w = World::sample();
    let fake = Fake::default();
    let f = loaded(&mut w, &fake);
    let mut app = App::with_state(state_with(f), 120, 40);
    app.settle();
    let bar = app.screen().lines().last().unwrap_or_default().to_owned();
    let hints = bar.rsplit("  ").next().unwrap_or_default().to_owned();
    let segs: Vec<&str> = hints.trim().split(" · ").collect();
    let mode = segs
        .iter()
        .position(|s| *s == "F8 mode")
        .unwrap_or_else(|| panic!("no F8 mode: {bar}"));
    let tail =
        |s: &str| s == "^Q quit" || s == "^G go to" || s == "^P palette" || s.ends_with(" menu");
    assert!(mode >= 2, "after the pane's hints: {bar}");
    assert!(
        segs.iter().skip(mode + 1).all(|s| tail(s)),
        "only the tail after F8 mode: {bar}"
    );
}

/// QA-135: a tag made only of a bidi override is refused with a toast;
/// nothing is saved and the field stays open to fix it.
#[test]
fn an_invisible_tag_is_refused() {
    let mut w = World::sample();
    let fake = Fake::default();
    let mut f = loaded(&mut w, &fake);
    f.focus(DETAIL);
    f.select_detail(Row::Tags);
    act(&mut f, &fake, Action::Confirm);
    act(
        &mut f,
        &fake,
        Action::Paste("auth, sqli xss ,,  Aß \u{202e}".into()),
    );
    let reqs = act(&mut f, &fake, Action::Confirm);
    assert_eq!(toasts(&reqs), vec![detail::BAD_TAG.to_owned()]);
    assert!(updates(&fake.take()).is_empty(), "nothing saved");
    assert!(matches!(f.input, Some(Input::Field(Row::Tags, _))));
    // Without it the same text saves.
    act(&mut f, &fake, key(Key::Backspace));
    act(&mut f, &fake, Action::Confirm);
    let ups = updates(&fake.take());
    assert_eq!(ups.len(), 1);
    let tags: Vec<&str> = ups[0].2.tags.iter().map(String::as_str).collect();
    assert_eq!(tags, ["Aß", "auth", "sqli", "xss"]);
}

/// QA-133: `Ctrl+E` on a Markdown field is a plain-text round trip, so
/// the toast never talks about an HTTP head.
#[test]
fn external_edit_of_markdown_is_plain_text() {
    let mut w = World::sample();
    let fake = Fake::default();
    let mut f = loaded(&mut w, &fake);
    f.focus(VIEWER);
    let mut app = App::with_state(state_with(f), 120, 40);
    app.state.editors = match toml::from_str(r#"default = "vi""#) {
        Ok(c) => c,
        Err(e) => panic!("{e}"),
    };
    app.settle();
    app.keys("ctrl+e");
    let Some(launch) = app.state.take_external() else {
        panic!("no launch; toast {:?}", app.toast());
    };
    assert!(launch.text, "a Markdown field is plain text");
    assert_eq!(launch.stem, "finding-description");
    let out = crate::external_editor::Outcome::Changed {
        bytes: b"Typed\nfrom the editor".to_vec(),
        editor: "vi".into(),
        notes: vec![],
        skipped: vec![],
    };
    app.state.finish_external(&launch, out);
    assert_eq!(app.toast(), "Applied edit from vi");
}

// ---- V5 export / import, V4 merge / dismiss --------------------------------

fn home(p: &str) -> std::path::PathBuf {
    crate::engine::scope_file::expand_home(p)
}

/// The one call made since the last take, or a panic naming them all.
fn only_call(fake: &Fake) -> (RequestId, Call) {
    let mut calls = fake.take();
    assert_eq!(calls.len(), 1, "{calls:?}");
    calls.remove(0)
}

#[test]
fn export_sends_the_dialog_choices_and_toasts_the_path() {
    let mut w = World::sample();
    let fake = Fake::default();
    let mut f = loaded(&mut w, &fake);
    act(&mut f, &fake, Action::Findings(FindingsCmd::Export));
    assert!(f.transfer.is_some());
    assert!(f.modal_open());
    assert_eq!(
        f.pane_chain(LIST),
        vec![Context::TextInput, Context::Findings]
    );
    assert_eq!(f.focused_title(), "Export findings");
    // The dialog is modal: a list key reaches it, not the list.
    act(&mut f, &fake, Action::Findings(FindingsCmd::New));
    assert!(fake.take().is_empty());
    // JSON, with redaction on.
    act(&mut f, &fake, key(Key::Right));
    act(&mut f, &fake, key(Key::Right));
    for _ in 0..4 {
        act(&mut f, &fake, key(Key::Down));
    }
    act(&mut f, &fake, key(Key::Char(' ')));
    act(&mut f, &fake, Action::Confirm);
    let (req, call) = only_call(&fake);
    let Call::Export(selection, statuses, options, path) = &call else {
        panic!("{call:?}");
    };
    assert_eq!(*selection, hexe_core::findings::Selection::All);
    assert_eq!(
        *statuses,
        vec![
            Status::Draft,
            Status::Confirmed,
            Status::Fixed,
            Status::Retest
        ],
        "Not real left out by default"
    );
    assert_eq!(
        options.format,
        hexe_core::findings::export::ExportFormat::Json
    );
    assert!(options.include_bytes);
    assert_eq!(
        options.redact,
        Some(hexe_core::findings::export::default_redact_headers())
    );
    assert!(!options.overwrite);
    assert_eq!(*path, home("~/hexe-findings.json"), "~ expanded");
    // While the engine works another Enter sends nothing.
    act(&mut f, &fake, Action::Confirm);
    assert!(fake.take().is_empty());
    let r = w.answer(&call);
    let reqs = reply(&mut f, &fake, req, r);
    let t = toasts(&reqs);
    assert_eq!(t.len(), 1, "{t:?}");
    assert!(t[0].starts_with("Exported 4 of 5 findings · "), "{t:?}");
    assert!(t[0].ends_with("findings.json"), "{t:?}");
    assert!(t[0].chars().count() <= crate::toast::BUDGET, "{t:?}");
    assert!(f.transfer.is_none(), "closed on success");
}

#[test]
fn export_takes_the_filtered_list_or_the_selected_finding() {
    let mut w = World::sample();
    let fake = Fake::default();
    let mut f = loaded(&mut w, &fake);
    act(
        &mut f,
        &fake,
        Action::Findings(FindingsCmd::FilterStatus(Status::Draft)),
    );
    serve(&mut f, &fake, &mut w);
    act(&mut f, &fake, Action::Findings(FindingsCmd::Export));
    act(&mut f, &fake, Action::Confirm);
    let (_, call) = only_call(&fake);
    let Call::Export(hexe_core::findings::Selection::Matching(q), ..) = &call else {
        panic!("filtered by default while a filter is set: {call:?}");
    };
    assert_eq!(q.statuses, vec![Status::Draft]);
    // A click on `Selected F-n` takes the open finding only.
    open_seq(&mut f, &fake, &mut w, 3);
    let open = f.open.as_ref().map(|o| o.finding.id);
    assert_eq!(open, Some(id(3)));
    f.transfer = None;
    act(&mut f, &fake, Action::Findings(FindingsCmd::Export));
    act(
        &mut f,
        &fake,
        Action::Findings(FindingsCmd::TransferPick { field: 1, value: 2 }),
    );
    act(&mut f, &fake, Action::Confirm);
    let (_, call) = only_call(&fake);
    let Call::Export(hexe_core::findings::Selection::Ids(ids), ..) = &call else {
        panic!("{call:?}");
    };
    assert_eq!(ids.first().copied(), open);
}

/// Types `text` into the dialog's Path row (replacing the prefill).
fn type_path(f: &mut Findings, fake: &Fake, text: &str) {
    if let Some(t) = f.transfer.as_mut() {
        t.focus = transfer::Field::Path;
    }
    for c in text.chars() {
        act(f, fake, key(Key::Char(c)));
    }
}

/// §17 request 19 (QA-165): a relative path is sent absolute (against the
/// launch directory, which the Path help names) and the toast says where
/// the file went; `~name/` is refused before anything is sent.
#[test]
fn export_paths_are_absolute_and_tilde_user_is_refused() {
    let mut w = World::sample();
    let fake = Fake::default();
    let mut f = loaded(&mut w, &fake);
    act(&mut f, &fake, Action::Findings(FindingsCmd::Export));
    type_path(&mut f, &fake, "~root/x.md");
    act(&mut f, &fake, key(Key::Enter));
    assert!(fake.take().is_empty(), "nothing sent");
    assert_eq!(
        f.transfer.as_ref().and_then(|t| t.error.clone()).as_deref(),
        Some("~root/ is not supported · use ~/ or a full path")
    );
    if let Some(t) = f.transfer.as_mut() {
        t.path = crate::tools::recast::input::LineInput::default();
        t.launch_dir = Some("~/src/app".into());
    }
    type_path(&mut f, &fake, "rel.md");
    let help = f.transfer.as_ref().map(|t| t.help().0);
    assert_eq!(
        help.as_deref(),
        Some("Relative to ~/src/app · ~ is your home")
    );
    act(&mut f, &fake, key(Key::Enter));
    let (req, call) = only_call(&fake);
    let Call::Export(_, _, _, path) = &call else {
        panic!("{call:?}");
    };
    let want = std::env::current_dir().unwrap().join("rel.md");
    assert!(path.is_absolute(), "{path:?}");
    assert_eq!(*path, want);
    let r = w.answer(&call);
    let reqs = reply(&mut f, &fake, req, r);
    let toast = toasts(&reqs).remove(0);
    let shown = super::display_path(
        &want,
        directories::BaseDirs::new().as_ref().map(|b| b.home_dir()),
    );
    assert!(toast.contains("rel.md"), "{toast}");
    assert!(
        toast.contains(&shown) || toast.contains('…'),
        "the toast names the resolved path: {toast}"
    );
    assert!(
        !toast.contains(" · rel.md"),
        "not just the typed path: {toast}"
    );
    // An absolute or `~/` path keeps the plain help.
    act(&mut f, &fake, Action::Findings(FindingsCmd::Import));
    let help = f.transfer.as_ref().map(|t| t.help().0);
    assert_eq!(
        help.as_deref(),
        Some("A hexe.findings/v1 JSON export · ~ is your home")
    );
}

/// §17 request 20 (QA-166): the Replace confirm cuts a long path from the
/// left, so the file name stays.
#[test]
fn the_replace_confirm_keeps_the_file_name() {
    let typed = "~/clients/acme-corp/2026/q4/web-assessment/reports/final/hexe-findings.md";
    let mut w = World::sample();
    w.existing = vec![home(typed)];
    let fake = Fake::default();
    let mut f = loaded(&mut w, &fake);
    act(&mut f, &fake, Action::Findings(FindingsCmd::Export));
    type_path(&mut f, &fake, typed);
    act(&mut f, &fake, key(Key::Enter));
    let (req, call) = only_call(&fake);
    let r = w.answer(&call);
    let reqs = reply(&mut f, &fake, req, r);
    let Some(AppRequest::Confirm(d)) = reqs.first() else {
        panic!("{reqs:?}");
    };
    let line = &d.message[0];
    assert!(typed.chars().count() > 60);
    assert!(line.starts_with('…'), "{line}");
    assert!(line.ends_with("/final/hexe-findings.md"), "{line}");
    assert_eq!(line.chars().count(), 60, "{line}");
}

#[test]
fn an_existing_file_is_replaced_only_after_a_confirm() {
    let mut w = World::sample();
    w.existing = vec![home("~/hexe-findings.md")];
    let fake = Fake::default();
    let mut f = loaded(&mut w, &fake);
    act(&mut f, &fake, Action::Findings(FindingsCmd::Export));
    act(&mut f, &fake, Action::Confirm);
    let (req, call) = only_call(&fake);
    let r = w.answer(&call);
    let reqs = reply(&mut f, &fake, req, r);
    let Some(AppRequest::Confirm(d)) = reqs.first() else {
        panic!("{reqs:?}");
    };
    assert_eq!(d.title, "Replace hexe-findings.md?");
    assert_eq!(d.selected, crate::dialog::Button::Cancel, "Cancel default");
    assert!(
        f.transfer.as_ref().is_some_and(|t| t.waiting.is_none()),
        "the dialog stays, ready again"
    );
    // Kept: nothing is sent.
    f.on_dialog_with(d.id, false, Some(&fake));
    assert!(fake.take().is_empty());
    // Asked again and confirmed: the same export with overwrite.
    act(&mut f, &fake, Action::Confirm);
    let (req, call) = only_call(&fake);
    let r = w.answer(&call);
    let reqs = reply(&mut f, &fake, req, r);
    let Some(AppRequest::Confirm(d)) = reqs.first() else {
        panic!("{reqs:?}");
    };
    f.on_dialog_with(d.id, true, Some(&fake));
    let (req, call) = only_call(&fake);
    let Call::Export(_, _, options, path) = &call else {
        panic!("{call:?}");
    };
    assert!(options.overwrite);
    assert_eq!(*path, home("~/hexe-findings.md"));
    let r = w.answer(&call);
    let reqs = reply(&mut f, &fake, req, r);
    assert!(toasts(&reqs)[0].starts_with("Exported "), "{reqs:?}");
    assert!(f.transfer.is_none());
}

#[test]
fn export_problems_stay_in_the_dialog() {
    let mut w = World::sample();
    let fake = Fake::default();
    let mut f = loaded(&mut w, &fake);
    act(&mut f, &fake, Action::Findings(FindingsCmd::Export));
    act(&mut f, &fake, Action::Confirm);
    let (req, _) = only_call(&fake);
    let reqs = reply(
        &mut f,
        &fake,
        req,
        Err("/root/x.md is a symbolic link · not written".into()),
    );
    assert!(toasts(&reqs).is_empty());
    let t = f.transfer.as_ref().unwrap_or_else(|| panic!("closed"));
    assert_eq!(
        t.error.as_deref(),
        Some("Not exported · /root/x.md is a symbolic link · not written")
    );
    assert!(t.waiting.is_none());
    // Nothing chosen, or no path: said in the dialog, nothing sent.
    if let Some(t) = f.transfer.as_mut() {
        t.statuses = [false; 5];
    }
    act(&mut f, &fake, Action::Confirm);
    assert!(fake.take().is_empty());
    assert_eq!(
        f.transfer.as_ref().and_then(|t| t.error.clone()).as_deref(),
        Some("Choose at least one status")
    );
    if let Some(t) = f.transfer.as_mut() {
        t.path = crate::tools::recast::input::LineInput::default();
    }
    act(&mut f, &fake, Action::Confirm);
    assert_eq!(
        f.transfer.as_ref().and_then(|t| t.error.clone()).as_deref(),
        Some("Type a path")
    );
    act(&mut f, &fake, Action::Cancel);
    assert!(f.transfer.is_none());
}

#[test]
fn import_reads_a_path_and_refreshes() {
    let mut w = World::sample();
    let fake = Fake::default();
    let mut f = loaded(&mut w, &fake);
    act(&mut f, &fake, Action::Findings(FindingsCmd::Import));
    assert_eq!(f.focused_title(), "Import findings");
    for c in "~/in.json".chars() {
        act(&mut f, &fake, key(Key::Char(c)));
    }
    act(&mut f, &fake, key(Key::Enter));
    let (req, call) = only_call(&fake);
    assert_eq!(call, Call::Import(home("~/in.json")));
    // A refusal stays in the dialog.
    let reqs = reply(
        &mut f,
        &fake,
        req,
        Err("F-1 is already in this project · nothing changed".into()),
    );
    assert!(toasts(&reqs).is_empty());
    assert!(f
        .transfer
        .as_ref()
        .and_then(|t| t.error.as_deref())
        .is_some_and(|e| e == "Not imported · F-1 is already in this project · nothing changed"));
    act(&mut f, &fake, Action::Confirm);
    let (req, call) = only_call(&fake);
    let r = w.answer(&call);
    let reqs = reply(&mut f, &fake, req, r);
    assert_eq!(
        toasts(&reqs),
        vec!["Imported 2 findings · 1 renumbered".to_owned()]
    );
    assert!(f.transfer.is_none());
    assert!(
        fake.take().iter().any(|(_, c)| matches!(c, Call::List(_))),
        "the list reloads"
    );
}

#[test]
fn export_dialog_snapshots_at_80x24_and_60x16() {
    for (w_, h_) in [(80, 24), (60, 16)] {
        let mut w = World::sample();
        let fake = Fake::default();
        let mut f = loaded(&mut w, &fake);
        open_seq(&mut f, &fake, &mut w, 3);
        act(&mut f, &fake, Action::Findings(FindingsCmd::Export));
        let mut app = App::with_state(state_with(f), w_, h_);
        app.settle();
        let screen = app.screen();
        for want in [
            "Export findings",
            "[Markdown]",
            "Selected F-3",
            "[new]",
            // The off False-positive chip stays cryptic `fp` for now; full
            // labels are the deferred fold item (findings.md §16 request 9).
            " fp ",
            "[x] include",
            "[x] mask credential headers",
            "~/hexe-findings.md",
            "[ Export ]",
            "[ Cancel ]",
            "Esc cancels",
        ] {
            assert!(screen.contains(want), "{want} at {w_}x{h_}:\n{screen}");
        }
        insta::assert_snapshot!(format!("findings_export_{w_}x{h_}"), screen);
        // Every control is a click target.
        for (field, value) in [(0, 2), (1, 0), (1, 2), (2, 2), (3, 0), (4, 0), (5, 0)] {
            let want = HitTarget::Button(Box::new(Action::Findings(FindingsCmd::TransferPick {
                field,
                value,
            })));
            app.find(|t| *t == want);
        }
        app.find(|t| *t == HitTarget::ReleaseButton(Box::new(Action::Confirm)));
        app.find(|t| *t == HitTarget::ReleaseButton(Box::new(Action::Cancel)));
    }
}

/// Mouse throughout: chips and boxes toggle by click, Cancel closes.
#[test]
fn the_export_dialog_works_by_mouse() {
    let mut w = World::sample();
    let fake = Fake::default();
    let mut f = loaded(&mut w, &fake);
    act(&mut f, &fake, Action::Findings(FindingsCmd::Export));
    let mut app = App::with_state(state_with(f), 80, 24);
    app.settle();
    let (x, y) = app.find_text(" JSON ");
    app.click(x + 1, y);
    let (x, y) = app.find_text("[ ] mask");
    app.click(x + 1, y);
    let (x, y) = app.find_text("[new]");
    app.click(x + 1, y);
    let screen = app.screen();
    assert!(screen.contains("[JSON]"), "{screen}");
    assert!(screen.contains("~/hexe-findings.json"), "{screen}");
    assert!(screen.contains("[x] mask"), "{screen}");
    assert!(screen.contains(" new "), "{screen}");
    let (x, y) = app.find_text("[ Cancel ]");
    app.click(x + 2, y);
    assert!(
        !app.screen().contains("Export findings"),
        "{}",
        app.screen()
    );
}

/// §17 request 22 (QA-169): a fresh tool over a store with a near
/// duplicate shows the hint when the finding is opened, with no edit,
/// after the debounce (arrowing past a row does not probe it); an import
/// drops cached hints and the open finding asks again.
#[test]
fn opening_a_finding_asks_for_duplicates() {
    let mut w = World::sample();
    w.duplicates = vec![DuplicateHint {
        id: id(2),
        seq: 2,
        title: "Reflected XSS in search".into(),
        reason: DuplicateReason::SameCwe {
            host: "shop.test".into(),
            cwe: 79,
        },
    }];
    let fake = Fake::default();
    let mut f = loaded(&mut w, &fake);
    assert!(f.hints.is_empty(), "no hints before the probe");
    let open = f.open.as_ref().map(|o| o.finding.id);
    assert!(open.is_some());
    // Not at once: only after the quiet time.
    assert!(!fake
        .take()
        .iter()
        .any(|(_, c)| matches!(c, Call::Duplicates(_))));
    let due = f.deadline().unwrap_or_else(|| panic!("a probe is due"));
    f.tick_with(due - Duration::from_millis(1), Some(&fake));
    assert!(fake.take().is_empty(), "debounced");
    f.tick_with(due, Some(&fake));
    let calls = fake.take();
    let probes: Vec<_> = calls
        .iter()
        .filter_map(|(r, c)| match c {
            Call::Duplicates(p) => Some((*r, p.clone())),
            _ => None,
        })
        .collect();
    assert_eq!(probes.len(), 1, "{calls:?}");
    assert_eq!(probes[0].1.exclude, open);
    let r = w.answer(&Call::Duplicates(probes[0].1.clone()));
    reply(&mut f, &fake, probes[0].0, r);
    f.focus(DETAIL);
    assert_eq!(f.detail_rows().first(), Some(&Row::Duplicate(0)));
    // Moving on before the quiet time ends probes only the last one.
    open_seq(&mut f, &fake, &mut w, 2);
    open_seq(&mut f, &fake, &mut w, 3);
    let due = f.deadline().unwrap_or_else(|| panic!("a probe is due"));
    f.tick_with(due, Some(&fake));
    let probes: Vec<_> = fake
        .take()
        .into_iter()
        .filter_map(|(_, c)| match c {
            Call::Duplicates(p) => Some(p),
            _ => None,
        })
        .collect();
    assert_eq!(probes.len(), 1);
    assert_eq!(probes[0].exclude, Some(id(3)));
    // An import drops every cached hint and asks again for the open one.
    act(&mut f, &fake, Action::Findings(FindingsCmd::Import));
    act(&mut f, &fake, key(Key::Enter));
    let (req, call) = only_call(&fake);
    let r = w.answer(&call);
    reply(&mut f, &fake, req, r);
    assert!(f.hints.is_empty(), "{:?}", f.hints);
    assert!(f.dup_due.is_some_and(|(_, d)| d == id(3)));
}

/// QA-168: `+ 1 more possible duplicate` in the singular, and off a
/// duplicate row the disabled merge item is `Merge evidence…`.
#[test]
fn duplicate_wording_singular_and_short_menu_label() {
    let (_, _, mut f) = with_duplicate(3);
    let open = f.open.as_ref().map(|o| o.finding.id).unwrap_or(id(0));
    let hint = |seq| DuplicateHint {
        id: id(seq),
        seq,
        title: "Reflected XSS in search".into(),
        reason: DuplicateReason::SameCwe {
            host: "shop.test".into(),
            cwe: 79,
        },
    };
    let n = detail::SHOWN_HINTS as u32 + 1;
    f.hints
        .insert(open, (1..=n).map(|s| hint(s + 10)).collect());
    f.select_detail(Row::Title);
    let menu = f.detail_menu();
    let item = menu
        .entries()
        .iter()
        .find(|e| e.label() == "Merge evidence…")
        .cloned()
        .unwrap_or_else(|| panic!("{menu:?}"));
    assert!(!item.enabled());
    assert_eq!(item.reason(), Some("select a possible duplicate"));
    let mut app = App::with_state(state_with(f), 200, 60);
    app.settle();
    let screen = app.screen();
    assert!(screen.contains("+ 1 more possible duplicate "), "{screen}");
    assert!(!screen.contains("+ 1 more possible duplicates"), "{screen}");
}

#[test]
fn merge_evidence_then_offers_to_delete_this_one() {
    let (mut w, fake, mut f) = with_duplicate(3);
    f.select_detail(Row::Duplicate(0));
    // The row's hints and menu name the merge.
    assert!(f
        .hints()
        .iter()
        .any(|h| h.action == Action::Findings(FindingsCmd::MergeDuplicate)));
    let menu = f.detail_menu();
    assert!(
        menu.entries()
            .iter()
            .any(|e| e.label() == "Merge evidence into F-2…"),
        "{menu:?}"
    );
    let reqs = act(&mut f, &fake, Action::Findings(FindingsCmd::MergeDuplicate));
    // UX-01-04 (F-KB-16): asked first, naming the target; nothing merged
    // until the yes, and no word of deleting yet.
    assert!(fake.take().is_empty(), "nothing merged before the answer");
    let d = merge_question(&reqs);
    assert_eq!(d.title, "Merge evidence into F-2?");
    assert_eq!(d.confirm, "Merge");
    assert_eq!(d.selected, crate::dialog::Button::Cancel, "Cancel default");
    assert!(!d.title.contains("Delete"));
    f.on_dialog_with(d.id, true, Some(&fake));
    let (req, call) = only_call(&fake);
    assert_eq!(call, Call::Merge(id(3), id(2)), "from this one into F-2");
    let r = w.answer(&call);
    let reqs = reply(&mut f, &fake, req, r);
    assert_eq!(
        toasts(&reqs),
        vec!["Copied 1 evidence item to F-2".to_owned()]
    );
    let Some(AppRequest::Confirm(d)) = reqs.iter().find(|r| matches!(r, AppRequest::Confirm(_)))
    else {
        panic!("{reqs:?}");
    };
    assert_eq!(d.title, "Delete F-3 now?");
    assert_eq!(d.selected, crate::dialog::Button::Cancel, "Cancel default");
    // Kept: nothing deleted, nothing merged on its own.
    f.on_dialog_with(d.id, false, Some(&fake));
    assert!(fake.take().is_empty());
    // Through the link, confirmed: F-3 is deleted.
    let reqs = act(&mut f, &fake, Action::Findings(FindingsCmd::MergeInto(2)));
    f.on_dialog_with(merge_question(&reqs).id, true, Some(&fake));
    let (req, call) = only_call(&fake);
    let r = w.answer(&call);
    let reqs = reply(&mut f, &fake, req, r);
    let Some(AppRequest::Confirm(d)) = reqs.iter().find(|r| matches!(r, AppRequest::Confirm(_)))
    else {
        panic!("{reqs:?}");
    };
    f.on_dialog_with(d.id, true, Some(&fake));
    assert_eq!(only_call(&fake).1, Call::Delete(id(3)));
    // Off a duplicate row the candidates are offered first (UX-01-04).
    f.select_detail(Row::Title);
    let reqs = act(&mut f, &fake, Action::Findings(FindingsCmd::MergeDuplicate));
    assert!(
        reqs.iter().any(|r| matches!(r, AppRequest::OpenOverlay(_))),
        "{reqs:?}"
    );
    assert!(fake.take().is_empty());
}

/// The `Merge evidence into F-N?` question in `reqs` (UX-01-04).
fn merge_question(reqs: &[AppRequest]) -> crate::dialog::Dialog {
    match reqs.iter().find_map(|r| match r {
        AppRequest::Confirm(d) if d.title.starts_with("Merge") => Some((**d).clone()),
        _ => None,
    }) {
        Some(d) => d,
        None => panic!("no merge question: {reqs:?}"),
    }
}

#[test]
fn dismiss_remembers_the_pair() {
    let (_, fake, mut f) = with_duplicate(3);
    f.select_detail(Row::Duplicate(0));
    let reqs = act(&mut f, &fake, Action::Findings(FindingsCmd::Remove));
    assert_eq!(only_call(&fake).1, Call::Dismiss(id(3), id(2)));
    assert_eq!(
        toasts(&reqs),
        vec!["F-2 is no longer suggested here".to_owned()]
    );
    assert!(!f.detail_rows().contains(&Row::Duplicate(0)));
    // The link does the same.
    let (_, fake, mut f) = with_duplicate(3);
    act(
        &mut f,
        &fake,
        Action::Findings(FindingsCmd::DismissDuplicate(2)),
    );
    assert_eq!(only_call(&fake).1, Call::Dismiss(id(3), id(2)));
    assert!(f.hints.is_empty());
}

#[test]
fn the_duplicate_row_has_merge_and_dismiss_links_when_wide() {
    let (_, _, f) = with_duplicate(3);
    let mut app = App::with_state(state_with(f), 200, 60);
    app.settle();
    app.find(|t| *t == HitTarget::Button(Box::new(Action::Findings(FindingsCmd::MergeInto(2)))));
    let (x, y) = app.find(|t| {
        *t == HitTarget::Button(Box::new(Action::Findings(FindingsCmd::DismissDuplicate(2))))
    });
    app.click(x, y);
    assert!(
        !app.screen().contains("Possible duplicate of F-2"),
        "{}",
        app.screen()
    );
}

#[test]
fn the_title_threshold_comes_from_the_config() {
    let mut w = World::sample();
    let fake = Fake::default();
    let mut f = loaded(&mut w, &fake);
    f.findings_config(&crate::config::settings::FindingsSettings {
        duplicate_title_similarity: 0.9,
    });
    let mut cx = ToolCx::default();
    f.create_from(&history_source(), Some(&fake), &mut cx);
    serve(&mut f, &fake, &mut w);
    f.focus(DETAIL);
    f.select_detail(Row::Title);
    act(&mut f, &fake, Action::Confirm);
    for c in " v2".chars() {
        act(&mut f, &fake, key(Key::Char(c)));
    }
    act(&mut f, &fake, Action::Confirm);
    let due = f.deadline().unwrap_or_else(|| panic!("due"));
    f.tick_with(due, Some(&fake));
    let probe = fake
        .take()
        .into_iter()
        .find_map(|(_, c)| match c {
            Call::Duplicates(p) => Some(p),
            _ => None,
        })
        .unwrap_or_else(|| panic!("no probe"));
    assert!((probe.threshold - 0.9).abs() < 1e-6);
    assert!(probe.title.ends_with("v2"), "{}", probe.title);
}

/// V5 through the real engine: export a finding to Markdown (0600), the
/// second export asks before replacing, JSON exports and re-importing
/// into the same project is refused (same ids), nothing on the UI thread.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn engine_exports_asks_before_replacing_and_refuses_reimport() {
    use crate::testkit::RealEngine;
    /// Pumps until the dialog titled `title` has closed.
    async fn closed(app: &mut App, rig: &mut RealEngine, title: &str) {
        for _ in 0..crate::testkit::engine::polls(25) {
            app.pump(rig, Duration::from_millis(25)).await;
            if !app.screen().contains(title) {
                return;
            }
        }
        panic!("{title} stayed open:\n{}", app.screen());
    }
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let mut rig = RealEngine::start().await;
    let mut app = App::sized(200, 60);
    app.attach(&rig);
    app.act(Action::SelectTab(ToolId::Findings.tab()));
    app.keys("ctrl+n");
    app.wait_for_screen(&mut rig, "Detail · F-1").await;
    app.keys("ctrl+u");
    app.type_text("<script>x</script>");
    app.keys("enter");
    app.wait_for_screen(&mut rig, "· v2").await;

    let md = dir.path().join("report.md");
    app.act(Action::Findings(FindingsCmd::Export));
    app.wait_for_screen(&mut rig, "Export findings").await;
    // Status chips: Draft is in by default. Path: typing replaces it.
    app.keys("tab tab tab tab tab");
    app.keys("ctrl+u");
    app.type_text(&md.display().to_string());
    app.keys("enter");
    closed(&mut app, &mut rig, "Export findings").await;
    app.wait_for_screen(&mut rig, "Exported 1 finding").await;
    let text = std::fs::read_to_string(&md).unwrap_or_else(|e| panic!("{e}"));
    assert!(
        text.contains("## F-1 · &lt;script&gt;x&lt;/script&gt;"),
        "{text}"
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&md).map(|m| m.permissions().mode() & 0o777);
        assert_eq!(mode.ok(), Some(0o600));
    }

    // Again to the same file: asks; Esc keeps it, y replaces.
    std::fs::write(&md, b"old").unwrap_or_else(|e| panic!("{e}"));
    app.act(Action::Findings(FindingsCmd::Export));
    app.wait_for_screen(&mut rig, "Export findings").await;
    app.keys("tab tab tab tab tab ctrl+u");
    app.type_text(&md.display().to_string());
    app.keys("enter");
    app.wait_for_screen(&mut rig, "Replace report.md?").await;
    app.keys("esc");
    app.pump(&mut rig, Duration::from_millis(200)).await;
    assert_eq!(std::fs::read(&md).ok().as_deref(), Some(&b"old"[..]));
    app.keys("enter");
    app.wait_for_screen(&mut rig, "Replace report.md?").await;
    app.keys("y");
    closed(&mut app, &mut rig, "Export findings").await;
    app.wait_for_screen(&mut rig, "Exported 1 finding").await;
    assert!(std::fs::read_to_string(&md)
        .unwrap_or_default()
        .starts_with("# Findings"));

    // JSON, then import it back: the same ids are refused, in the dialog.
    let json = dir.path().join("f.json");
    app.act(Action::Findings(FindingsCmd::Export));
    app.wait_for_screen(&mut rig, "Export findings").await;
    app.keys("right right");
    app.keys("tab tab tab tab tab ctrl+u");
    app.type_text(&json.display().to_string());
    app.keys("enter");
    closed(&mut app, &mut rig, "Export findings").await;
    app.wait_for_screen(&mut rig, "Exported 1 finding").await;
    app.act(Action::Findings(FindingsCmd::Import));
    app.wait_for_screen(&mut rig, "Import findings").await;
    app.type_text(&json.display().to_string());
    app.keys("enter");
    app.wait_for_screen(&mut rig, "already in this project")
        .await;
    app.keys("esc");
    rig.shutdown(Duration::from_secs(3)).await;
}

/// A merged-then-deleted finding is nobody's duplicate any more.
#[test]
fn a_deleted_finding_leaves_every_hint_list() {
    let (_, fake, mut f) = with_duplicate(3);
    assert!(f.detail_rows().contains(&Row::Duplicate(0)));
    let mut cx = ToolCx::default();
    f.on_notice(
        &EngineNotice::FindingsChanged(FindingsEvent::Deleted(id(2))),
        Some(&fake),
        &mut cx,
    );
    assert!(f.hints.is_empty());
    assert!(!f.detail_rows().contains(&Row::Duplicate(0)));
}

// ---- UX review 2026-11-04 (§16) ------------------------------------------------

/// The confirm a merge offers, after merging the open finding into F-2.
fn merge_confirm(w: &mut World, fake: &Fake, f: &mut Findings) -> crate::dialog::Dialog {
    f.select_detail(Row::Duplicate(0));
    let reqs = act(f, fake, Action::Findings(FindingsCmd::MergeDuplicate));
    f.on_dialog_with(merge_question(&reqs).id, true, Some(fake));
    let (req, call) = only_call(fake);
    let r = w.answer(&call);
    let reqs = reply(f, fake, req, r);
    match reqs.into_iter().find_map(|r| match r {
        AppRequest::Confirm(d) => Some(*d),
        _ => None,
    }) {
        Some(d) => d,
        None => panic!("no confirm"),
    }
}

/// §16 request 6: the delete-after-merge confirm names what only this
/// finding holds; with nothing but evidence it keeps the old line.
#[test]
fn the_delete_after_merge_confirm_says_what_is_lost() {
    let (mut w, fake, mut f) = with_duplicate(3);
    let d = merge_confirm(&mut w, &fake, &mut f);
    assert_eq!(d.title, "Delete F-3 now?");
    assert_eq!(
        d.message.get(1).map(String::as_str),
        Some("Only evidence was copied · its text, 1 asset, 1 reference and CVSS go with it")
    );
    assert!(d.paragraphs, "wrapped, never cut");

    let (mut w, fake, mut f) = with_duplicate(3);
    if let Some(o) = f.open.as_mut() {
        o.draft = FindingDraft::titled("SQL injection in login");
    }
    let d = merge_confirm(&mut w, &fake, &mut f);
    assert_eq!(
        d.message.get(1).map(String::as_str),
        Some("Its evidence is in F-2 now · F-2 stays as it is")
    );

    // A list over 60 cells becomes `its details`.
    let mut big = FindingDraft::titled("x");
    big.risk = "r".into();
    for i in 0..12 {
        big.assets
            .push(hexe_core::findings::Asset::host(format!("h{i}.test")));
    }
    for i in 0..13 {
        big.references.push(Reference::Cwe(i));
    }
    for i in 0..14 {
        big.tags.insert(format!("t{i}"));
    }
    big.cvss = hexe_core::findings::Cvss4::parse(
        "CVSS:4.0/AV:N/AC:L/AT:N/PR:N/UI:N/VC:H/VI:H/VA:N/SC:N/SI:N/SA:N",
    )
    .ok();
    assert_eq!(
        lost_on_delete(&big).as_deref(),
        Some("Only evidence was copied · its details go with it")
    );
    let mut one = FindingDraft::titled("x");
    one.tags.insert("a".into());
    assert_eq!(
        lost_on_delete(&one).as_deref(),
        Some("Only evidence was copied · 1 tag goes with it")
    );
    // QA-168: `go` for a plural or a list, `goes` for one singular item.
    one.tags.insert("b".into());
    assert_eq!(
        lost_on_delete(&one).as_deref(),
        Some("Only evidence was copied · 2 tags go with it")
    );
    let mut cvss = FindingDraft::titled("x");
    cvss.cvss = big.cvss.clone();
    assert_eq!(
        lost_on_delete(&cvss).as_deref(),
        Some("Only evidence was copied · CVSS goes with it")
    );
    let mut text = FindingDraft::titled("x");
    text.risk = "r".into();
    assert_eq!(
        lost_on_delete(&text).as_deref(),
        Some("Only evidence was copied · its text goes with it")
    );
}

/// §16 request 5: away from a duplicate row the palette and the menu
/// dismiss only the version notice; saved pair dismissals need a
/// duplicate row or `+ n more`; the menu names what it will do.
#[test]
fn dismiss_away_from_a_duplicate_row_only_dismisses_the_notice() {
    let (_, fake, mut f) = with_duplicate(3);
    f.select_detail(Row::Title);
    // No notice: nothing to dismiss, and no pair is touched.
    let menu = f.detail_menu();
    let item = menu
        .entries()
        .iter()
        .find(|e| e.label() == "Dismiss notice")
        .cloned()
        .unwrap_or_else(|| panic!("{menu:?}"));
    assert!(!item.enabled(), "disabled without a notice");
    let reqs = act(&mut f, &fake, Action::Findings(FindingsCmd::DismissHint));
    assert!(
        fake.take().is_empty(),
        "no pair dismissed from the Title row"
    );
    assert_eq!(
        toasts(&reqs),
        vec!["No notice here · select a possible duplicate".to_owned()]
    );
    assert!(f.detail_rows().contains(&Row::Duplicate(0)));
    // With a notice: only the notice goes.
    if let Some(o) = f.open.as_mut() {
        o.notice = Some("Changed elsewhere · reloaded".into());
    }
    // The notice row comes first: the selection stays on Title.
    f.select_detail(Row::Title);
    assert!(f
        .detail_menu()
        .entries()
        .iter()
        .any(|e| e.label() == "Dismiss notice" && e.enabled()));
    act(&mut f, &fake, Action::Findings(FindingsCmd::DismissHint));
    assert!(fake.take().is_empty(), "the hint stays");
    assert!(f.open.as_ref().is_some_and(|o| o.notice.is_none()));
    assert!(f.detail_rows().contains(&Row::Duplicate(0)));

    // On the duplicate row: that pair, named in the menu.
    f.select_detail(Row::Duplicate(0));
    assert!(f
        .detail_menu()
        .entries()
        .iter()
        .any(|e| e.label() == "Don't suggest F-2 again" && e.enabled()));
    act(&mut f, &fake, Action::Findings(FindingsCmd::DismissHint));
    assert_eq!(only_call(&fake).1, Call::Dismiss(id(3), id(2)));

    // On `+ n more`: every hint, with the count in the menu and toast.
    let (_, fake, mut f) = with_duplicate(3);
    let open = id(3);
    let many: Vec<DuplicateHint> = [1u32, 2, 4, 5]
        .into_iter()
        .map(|seq| DuplicateHint {
            id: id(seq),
            seq,
            title: "x".into(),
            reason: DuplicateReason::SameCwe {
                host: "shop.test".into(),
                cwe: 79,
            },
        })
        .collect();
    f.hints.insert(open, many);
    f.select_detail(Row::MoreDuplicates);
    assert!(f
        .detail_menu()
        .entries()
        .iter()
        .any(|e| e.label() == "Don't suggest these 4 again"));
    let reqs = act(&mut f, &fake, Action::Findings(FindingsCmd::Remove));
    assert_eq!(fake.take().len(), 4);
    assert_eq!(
        toasts(&reqs),
        vec!["4 duplicates no longer suggested".to_owned()]
    );
    // The palette title says both.
    assert_eq!(
        FindingsCmd::DismissHint.meta().1,
        "Dismiss notice or duplicate hint"
    );
}

/// §16 request 7: a folder export that would replace files names the
/// folder and says other files stay.
#[test]
fn a_folder_export_asks_to_replace_files_in_the_folder() {
    let mut w = World::sample();
    let fake = Fake::default();
    let mut f = loaded(&mut w, &fake);
    act(&mut f, &fake, Action::Findings(FindingsCmd::Export));
    act(
        &mut f,
        &fake,
        Action::Findings(FindingsCmd::TransferPick { field: 0, value: 1 }),
    );
    act(&mut f, &fake, Action::Confirm);
    let (req, call) = only_call(&fake);
    let Call::Export(_, _, _, path) = &call else {
        panic!("{call:?}");
    };
    assert_eq!(*path, home("~/hexe-findings"));
    let reqs = reply(
        &mut f,
        &fake,
        req,
        Ok(FindingsReply::ExportExists(home(
            "~/hexe-findings/index.md",
        ))),
    );
    let Some(AppRequest::Confirm(d)) = reqs.first() else {
        panic!("{reqs:?}");
    };
    assert_eq!(d.title, "Replace files in hexe-findings/?");
    assert_eq!(
        d.message.get(1).map(String::as_str),
        Some("index.md and other files exist · other files in the folder stay")
    );
    assert_eq!(d.selected, crate::dialog::Button::Cancel);
}

/// §16 fold 13: the toast states the subset and redaction.
#[test]
fn the_export_toast_states_the_subset_and_redaction() {
    let w = |findings, redacted| hexe_core::findings::export::ExportWritten {
        findings,
        files: 1,
        redacted,
        path: home("~/hexe-findings.md"),
    };
    // The path is cut from the left to the toast budget.
    let t = exported_toast(&w(3, 0), Some(5));
    assert!(t.starts_with("Exported 3 of 5 findings · "), "{t}");
    assert!(t.ends_with("findings.md"), "{t}");
    let t = exported_toast(&w(5, 2), Some(5));
    assert!(t.starts_with("Exported 5 findings · "), "{t}");
    assert!(t.ends_with(".md · redacted"), "{t}");
    assert_eq!(
        exported_toast(&w(1, 0), None),
        "Exported 1 finding · ~/hexe-findings.md"
    );
    let t = exported_toast(&w(3, 1), Some(500));
    assert!(t.chars().count() <= crate::toast::BUDGET, "{t}");
    assert!(t.ends_with(" · redacted"), "{t}");
}

/// §16 request 4: an unavailable scope chip is drawn `text_disabled`
/// (not `text_muted`, which is "off"); fold 16: a click on a checkbox
/// label toggles it.
#[test]
fn unavailable_scope_chips_look_unavailable_and_labels_toggle() {
    let mut w = World::sample();
    let fake = Fake::default();
    let f = loaded(&mut w, &fake);
    let mut f = f;
    f.close_open();
    act(&mut f, &fake, Action::Findings(FindingsCmd::Export));
    let mut app = App::with_state(state_with(f), 80, 24);
    app.settle();
    let theme = app.state.theme;
    for chip in ["Filtered", "Selected"] {
        let (x, y) = app.find_text(&format!(" {chip} "));
        for k in 1..=u16::try_from(chip.len()).unwrap_or(0) {
            assert_eq!(app.buffer()[(x + k, y)].fg, theme.text_disabled, "{chip}");
        }
    }
    let (x, y) = app.find_text("]  fp  [");
    assert_eq!(
        app.buffer()[(x + 3, y)].fg,
        theme.text_muted,
        "off, not unavailable"
    );
    // Down to the Findings row: the help says why.
    app.keys("down");
    assert!(
        app.screen()
            .contains("No filter is set · no finding is open"),
        "{}",
        app.screen()
    );
    let (x, y) = app.find_text("Evidence ");
    app.click(x + 1, y);
    assert!(app.screen().contains("[ ] include"), "{}", app.screen());
    let (x, y) = app.find_text("Redact ");
    app.click(x + 1, y);
    assert!(app.screen().contains("[ ] mask"), "{}", app.screen());
}

/// §16 request 2 on screen: JSON without bytes warns in `warn`.
#[test]
fn json_without_bytes_warns_before_enter() {
    let mut w = World::sample();
    let fake = Fake::default();
    let mut f = loaded(&mut w, &fake);
    act(&mut f, &fake, Action::Findings(FindingsCmd::Export));
    act(
        &mut f,
        &fake,
        Action::Findings(FindingsCmd::TransferPick { field: 0, value: 2 }),
    );
    act(
        &mut f,
        &fake,
        Action::Findings(FindingsCmd::TransferPick { field: 3, value: 0 }),
    );
    let mut app = App::with_state(state_with(f), 80, 24);
    app.settle();
    let (x, y) = app.find_text("Without bytes this JSON cannot be imported back");
    assert_eq!(app.buffer()[(x, y)].fg, app.state.theme.warn);
}

/// §16 requests 1 and 10: an import refusal reads in full at 80×24.
#[test]
fn import_error_snapshot_at_80x24() {
    let mut w = World::sample();
    let fake = Fake::default();
    let mut f = loaded(&mut w, &fake);
    act(&mut f, &fake, Action::Findings(FindingsCmd::Import));
    act(&mut f, &fake, key(Key::Enter));
    let (req, call) = only_call(&fake);
    assert_eq!(
        call,
        Call::Import(home("~/hexe-findings.json")),
        "Enter keeps the prefilled path"
    );
    reply(
        &mut f,
        &fake,
        req,
        Err("F-1 is already in this project · nothing changed".into()),
    );
    let mut app = App::with_state(state_with(f), 80, 24);
    app.settle();
    let screen = app.screen();
    assert!(
        screen.contains("Not imported · F-1 is already in this project · nothing changed"),
        "{screen}"
    );
    assert!(!screen.contains("Tab next"), "{screen}");
    insta::assert_snapshot!("findings_import_error_80x24", screen);
}

/// §17 request 18 (QA-163): every bad-blob reason reads in full at 60×16.
#[test]
fn blob_import_errors_read_in_full_at_60x16() {
    for reason in [
        "does not match its hash",
        "is not used by any evidence",
        "is over 32 MiB",
    ] {
        let mut w = World::sample();
        let fake = Fake::default();
        let mut f = loaded(&mut w, &fake);
        act(&mut f, &fake, Action::Findings(FindingsCmd::Import));
        act(&mut f, &fake, key(Key::Enter));
        let (req, _) = only_call(&fake);
        reply(
            &mut f,
            &fake,
            req,
            Err(format!("blob 937395ef0c1a… {reason}")),
        );
        let mut app = App::with_state(state_with(f), 60, 16);
        app.settle();
        let screen = app.screen();
        let joined: String = screen
            .lines()
            // Box drawing (U+2500..U+257F) and the gutter.
            .map(|l| l.trim_matches(|c: char| ('\u{2500}'..='\u{257f}').contains(&c) || c == ' '))
            .collect::<Vec<_>>()
            .join(" ");
        assert!(
            joined.contains(&format!("Not imported · blob 937395ef0c1a… {reason}")),
            "{screen}"
        );
        if reason.starts_with("does") {
            insta::assert_snapshot!("findings_import_error_blob_60x16", screen);
        }
    }
}

/// QA-202: a long reason (the whole `expected one of …` list) grows the
/// dialog instead of being cut with `…`, at 80×24 and 200×60.
#[test]
fn a_long_import_reason_grows_the_dialog() {
    let reason = "finding 2: finding.origin.kind: unknown variant \"ultra\", expected one of \
                  \"history\", \"recast\", \"ritual\", \"oracle\", \"scan_issue\", \"service\", \
                  \"job\" (also read: \"repeater\", \"intruder\", \"collaborator\")";
    for (w, h) in [(80, 24), (200, 60)] {
        let mut world = World::sample();
        let fake = Fake::default();
        let mut f = loaded(&mut world, &fake);
        act(&mut f, &fake, Action::Findings(FindingsCmd::Import));
        act(&mut f, &fake, key(Key::Enter));
        let (req, _) = only_call(&fake);
        reply(&mut f, &fake, req, Err(reason.into()));
        let mut app = App::with_state(state_with(f), w, h);
        app.settle();
        let screen = app.screen();
        // The dialog's own rows: between its two thick borders (the lens
        // panes draw none of their own).
        let joined: String = screen
            .lines()
            .filter_map(|l| l.split('┃').nth(1).map(str::trim))
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join(" ");
        assert!(
            joined.contains(&format!("Not imported · {reason}")),
            "{w}x{h}\n{joined}\n{screen}"
        );
        assert!(screen.contains("[ Import ]"), "{screen}");
        if w == 80 {
            insta::assert_snapshot!("findings_import_error_long_80x24", screen);
        }
    }
}

/// §16 request 1: a long path in an error is cut from the left and the
/// error wraps over the key line, so the reason is never lost.
#[test]
fn a_long_path_error_keeps_its_reason_at_60x16() {
    let mut w = World::sample();
    let fake = Fake::default();
    let mut f = loaded(&mut w, &fake);
    act(&mut f, &fake, Action::Findings(FindingsCmd::Export));
    let typed = "~/clients/acme-corp/2026/q4/web-assessment/reports/final/hexe-findings.md";
    if let Some(t) = f.transfer.as_mut() {
        t.focus = transfer::Field::Path;
    }
    for c in typed.chars() {
        act(&mut f, &fake, key(Key::Char(c)));
    }
    act(&mut f, &fake, key(Key::Enter));
    let (req, _) = only_call(&fake);
    reply(
        &mut f,
        &fake,
        req,
        Err(format!(
            "{} is a symbolic link · not written",
            home(typed).display()
        )),
    );
    assert_eq!(
        f.transfer.as_ref().and_then(|t| t.error.clone()),
        Some(format!(
            "Not exported · {typed} is a symbolic link · not written"
        )),
        "the home directory reads ~"
    );
    let mut app = App::with_state(state_with(f), 60, 16);
    app.settle();
    let screen = app.screen();
    // The dialog grows by the row it has to spare (QA-202); the path is
    // still cut from the left.
    assert!(screen.contains("Not exported ·"), "{screen}");
    assert!(
        screen.contains("Not exported · …sment/reports/"),
        "{screen}"
    );
    assert!(
        screen.contains("is a symbolic link · not written"),
        "{screen}"
    );
    assert!(
        !screen.contains("Enter exports"),
        "the error takes the key line"
    );
}

/// §16 request 10: the duplicate row at 80×24 (selected, no links, the
/// status bar names merge and dismiss) and at 200×60 (`merge` and
/// `dismiss` links, accent and underlined).
#[test]
fn duplicate_snapshots_at_80x24_and_200x60() {
    let (_, _, mut f) = with_duplicate(3);
    f.select_detail(Row::Duplicate(0));
    let mut app = App::with_state(state_with(f), 80, 24);
    app.settle();
    let screen = app.screen();
    // Lens (QA-2757): beside the fixed anchors 80 cells keep the pane's
    // first two hints; `Del dismiss` needs 3 cells more than even the
    // room `^G go to` gives up below 100 (ST0 ruling), so it joins
    // `merge` on the status line from 100 cells (it is the row's own link
    // here).
    let bar = screen.lines().last().unwrap_or_default();
    assert!(bar.contains("m merge"), "{bar}");
    assert!(bar.contains("^G go to"), "nothing gained, ^G stays: {bar}");
    app.resize(100, 30);
    app.settle();
    let wide = app.screen();
    let wide_bar = wide.lines().last().unwrap_or_default();
    assert!(
        wide_bar.contains("m merge") && wide_bar.contains("dismiss"),
        "{wide_bar}"
    );
    app.resize(80, 24);
    app.settle();
    // Narrow: the lead shortens so the `F-2` link stays on screen (the
    // lens Detail column is wide enough for the long lead at 80).
    assert!(
        screen.contains("Duplicate? F-2") || screen.contains("Possible duplicate of F-2"),
        "{screen}"
    );
    app.find(|t| *t == HitTarget::Button(Box::new(Action::Findings(FindingsCmd::Open(2)))));
    insta::assert_snapshot!("findings_duplicate_80x24", screen);

    let (_, _, mut f) = with_duplicate(3);
    f.select_detail(Row::Duplicate(0));
    let mut app = App::with_state(state_with(f), 200, 60);
    app.settle();
    let theme = app.state.theme;
    for (cmd, text) in [
        (FindingsCmd::MergeInto(2), "merge"),
        (FindingsCmd::DismissDuplicate(2), "dismiss"),
    ] {
        let want = HitTarget::Button(Box::new(Action::Findings(cmd)));
        let (lx, ly) = app.find(|t| *t == want);
        let Some((rect, _)) = app.hits().region_at(lx, ly) else {
            panic!("no {text} region");
        };
        let cells: Vec<_> = (rect.x..rect.right())
            .map(|cx| app.buffer()[(cx, ly)].clone())
            .collect();
        let shown: String = cells.iter().map(|c| c.symbol()).collect();
        assert_eq!(shown, text);
        for c in &cells {
            assert_eq!(c.fg, theme.accent, "{text}: {c:?}");
            assert!(
                c.modifier.contains(ratatui::style::Modifier::UNDERLINED),
                "{text}: {c:?}"
            );
        }
        let before = app.buffer()[(rect.x - 1, ly)].clone();
        assert!(
            !before
                .modifier
                .contains(ratatui::style::Modifier::UNDERLINED),
            "{text}: the gap is no link"
        );
    }
    insta::assert_snapshot!("findings_duplicate_200x60", app.screen());
}

/// Shell L12: the lens's name gives way before the row's third verb does,
/// and is there where both fit.
#[test]
fn the_lens_name_gives_way_before_a_rows_third_verb() {
    let bar = |w: u16| {
        let (_, _, mut f) = with_duplicate(3);
        f.select_detail(Row::Duplicate(0));
        let mut app = App::with_state(state_with(f), w, 30);
        app.settle();
        app.screen().lines().last().unwrap_or_default().to_owned()
    };
    let narrow = bar(100);
    assert!(narrow.starts_with(" 3/5 │"), "{narrow}");
    assert!(narrow.contains("Del dismiss"), "{narrow}");
    let wide = bar(120);
    assert!(wide.starts_with(" Findings › 3/5 │"), "{wide}");
    assert!(wide.contains("Del dismiss"), "{wide}");
}

// ---- UA2: evidence out ------------------------------------------------------

fn sent_recast(reqs: &[AppRequest]) -> Option<(&HttpMessage, &Target)> {
    reqs.iter().find_map(|r| match r {
        AppRequest::SendToRecast { request, target } => Some((request, target)),
        _ => None,
    })
}

/// FINDINGS-02: Ctrl+R on the list row sends the finding's first exchange
/// (its blob read first), never `Nothing to send`.
#[test]
fn send_to_recast_from_the_list_row_reads_and_sends_the_pinned_request() {
    let mut w = World::sample();
    let fake = Fake::default();
    let mut f = loaded(&mut w, &fake);
    open_seq(&mut f, &fake, &mut w, 3);
    f.focus(LIST);
    let mut reqs = act(&mut f, &fake, Action::SendToRecast);
    reqs.extend(serve(&mut f, &fake, &mut w));
    let (request, target) = sent_recast(&reqs).unwrap_or_else(|| panic!("{reqs:?}"));
    assert!(request.as_bytes().starts_with(b"POST /login"));
    assert_eq!(target.host, "api.shop.test");
    // Once read, it goes at once.
    let reqs = act(&mut f, &fake, Action::SendToRecast);
    assert!(sent_recast(&reqs).is_some(), "{reqs:?}");
}

/// FINDINGS-02: the viewer and the Evidence row send too; a finding with
/// no exchange says so.
#[test]
fn send_to_recast_from_the_viewer_and_without_an_exchange() {
    let mut w = World::sample();
    let fake = Fake::default();
    let mut f = loaded(&mut w, &fake);
    open_seq(&mut f, &fake, &mut w, 3);
    f.show(Shown::Evidence(0, Side::Request), Some(&fake));
    serve(&mut f, &fake, &mut w);
    f.focus(VIEWER);
    let reqs = act(&mut f, &fake, Action::SendToRitual);
    assert!(
        reqs.iter()
            .any(|r| matches!(r, AppRequest::SendToRitual { .. })),
        "{reqs:?}"
    );
    open_seq(&mut f, &fake, &mut w, 1);
    f.focus(LIST);
    let reqs = act(&mut f, &fake, Action::SendToRecast);
    assert_eq!(toasts(&reqs), ["No request in this finding"]);
}

/// FINDINGS-03: the list, Evidence-row and viewer menus carry the send rows
/// and Show in Traffic, which lands on the pinned row.
#[test]
fn the_evidence_menus_send_and_show_in_traffic() {
    let mut w = World::sample();
    let fake = Fake::default();
    let mut f = loaded(&mut w, &fake);
    open_seq(&mut f, &fake, &mut w, 3);
    f.show(Shown::Evidence(0, Side::Response), Some(&fake));
    serve(&mut f, &fake, &mut w);
    f.focus(VIEWER);
    // The viewer's menu is the message role's: Show in Traffic under the
    // one id every message viewer uses; Findings' own id stays an alias.
    let traffic = Action::Findings(FindingsCmd::ShowInTraffic);
    let m = f.context_menu(&MenuTarget::Keyboard).expect("menu");
    for a in [
        Action::SendToRecast,
        Action::SendToRitual,
        Action::ShowInTraffic,
    ] {
        assert!(m.item(&a).is_some_and(|i| i.disabled.is_none()), "{a:?}");
    }
    let by_role = act(&mut f, &fake, Action::ShowInTraffic);
    assert!(
        matches!(by_role.as_slice(), [AppRequest::ShowInTraffic { id, .. }] if *id == HistoryId(7)),
        "{by_role:?}"
    );
    let reqs = act(&mut f, &fake, traffic);
    match reqs.as_slice() {
        [AppRequest::ShowInTraffic { id, mark, .. }] => {
            assert_eq!(*id, HistoryId(7));
            assert_eq!(mark.as_ref().map(|m| m.0), Some(Side::Response));
        }
        other => panic!("{other:?}"),
    }
    // UA2 QA: evidence sent to the Scry keeps its history row (the
    // recording tool is not kept with evidence), so the item leads back.
    let src = crate::tools::Sources::compare_source(&f, crate::tools::ComparePart::Response)
        .expect("the evidence's response");
    assert_eq!(
        src.origin,
        Some(crate::tools::CompareOrigin {
            id: HistoryId(7),
            source: None,
        })
    );
    assert!(!src.pasted);
    f.focus(LIST);
    let m = f.context_menu(&MenuTarget::Keyboard).expect("menu");
    assert!(m
        .item(&Action::SendToRecast)
        .is_some_and(|i| i.disabled.is_none()));
}

/// The evidence viewer is the message role's pane: a view switch item
/// changes the view (never the bytes), and the view stays when the side
/// switches.
#[test]
fn the_evidence_viewer_switches_views_and_keeps_them_across_sides() {
    let mut w = World::sample();
    let fake = Fake::default();
    let mut f = loaded(&mut w, &fake);
    open_seq(&mut f, &fake, &mut w, 3);
    f.show(Shown::Evidence(0, Side::Request), Some(&fake));
    serve(&mut f, &fake, &mut w);
    f.focus(VIEWER);
    let before = f.viewer.ed().map(|e| e.message().as_bytes().to_vec());
    let hex = Action::MessageView {
        response: false,
        view: crate::action::ViewCmd::Hex,
    };
    act(&mut f, &fake, hex);
    let pane = f.viewer.pane.as_ref().expect("the exchange pane");
    assert_eq!(pane.view(), crate::tools::peek::MsgView::Hex);
    assert_eq!(
        f.viewer.ed().map(|e| e.message().as_bytes().to_vec()),
        before
    );
    act(&mut f, &fake, Action::Findings(FindingsCmd::ViewNext));
    serve(&mut f, &fake, &mut w);
    let pane = f.viewer.pane.as_ref().expect("the response pane");
    assert!(pane.response());
    assert_eq!(pane.view(), crate::tools::peek::MsgView::Hex);
}

/// QA review: a Send to Recast still waiting for its blob is dropped when
/// another finding opens, so the late blob never opens a tab nobody asked for.
#[test]
fn a_queued_send_is_dropped_when_another_finding_opens() {
    let mut w = World::sample();
    let fake = Fake::default();
    let mut f = loaded(&mut w, &fake);
    open_seq(&mut f, &fake, &mut w, 3);
    f.focus(LIST);
    // Not read yet (opening prefetches it; forget it to queue the send).
    f.blobs.clear();
    let reqs = act(&mut f, &fake, Action::SendToRecast);
    assert!(sent_recast(&reqs).is_none(), "the blob is not read yet");
    let held = fake.take();
    assert!(!held.is_empty(), "the blob read is asked");
    open_seq(&mut f, &fake, &mut w, 1);
    let mut out = Vec::new();
    for (req, call) in held {
        let result = w.answer(&call);
        out.extend(reply(&mut f, &fake, req, result));
    }
    out.extend(serve(&mut f, &fake, &mut w));
    assert!(sent_recast(&out).is_none(), "{out:?}");
}

/// QA review: a blob that is gone ends the queued send with a toast (never
/// silent), and a later read of the same blob does not send.
#[test]
fn a_queued_send_whose_blob_is_gone_says_so_and_stays_dropped() {
    let mut w = World::sample();
    let fake = Fake::default();
    let mut f = loaded(&mut w, &fake);
    open_seq(&mut f, &fake, &mut w, 3);
    f.focus(LIST);
    f.blobs.clear();
    act(&mut f, &fake, Action::SendToRecast);
    let held = fake.take();
    let mut out = Vec::new();
    for (req, call) in &held {
        let result = match call {
            Call::Blob(_) => Ok(FindingsReply::Blob(None)),
            other => w.answer(other),
        };
        out.extend(reply(&mut f, &fake, *req, result));
    }
    assert!(sent_recast(&out).is_none(), "{out:?}");
    assert!(
        toasts(&out)
            .iter()
            .any(|t| t == "That request is no longer stored"),
        "{out:?}"
    );
    // The same blob read again (the viewer) opens no tab.
    for (req, call) in held {
        let result = w.answer(&call);
        let again = reply(&mut f, &fake, req, result);
        assert!(sent_recast(&again).is_none(), "{again:?}");
    }
}

#[path = "page_tests.rs"]
mod page_tests;
#[path = "tree_tests.rs"]
mod tree_tests;
