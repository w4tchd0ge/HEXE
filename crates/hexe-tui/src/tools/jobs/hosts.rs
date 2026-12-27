//! Jobs by host (`docs/ux/jobs.md` §12): which hosts have jobs and scans,
//! which of them belong to the chosen host, and in what order. A model
//! only: [`Jobs::regroup`] recomputes it when a job or a scan changed, the
//! drawing and the tree read it.
//!
//! A job is listed under the host its target names, not the address it was
//! scope-checked on. A job without a host is under *No host*, one that
//! names several (a list, a range) under *Several hosts*. Host names come
//! from targets and traffic: capped here, escaped where they are drawn.

use std::collections::{HashMap, HashSet};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use hexe_core::jobs::{JobId, JobState, JobSummary};
use hexe_core::scanner::TaskState;
use hexe_core::tools::{CidrBlock, Discovery, DropReason, ToolTarget};
use hexe_core::tree::SortDir;

use super::actions::JobColumn;
use super::{cmp_rows, render, Jobs, JobsPort, TABLE};
use crate::action::Action;
use crate::engine::RequestId;
use crate::keymap::chord::Key;
use crate::keymap::Mods;
use crate::tools::scanner::feed::{ScanFeed, ScanLine};
use crate::tools::scanner::ScannerCmd;
use crate::tools::{AppRequest, ToolCx};

/// Longest host name kept (DNS allows 253 characters).
const MAX_HOST: usize = 255;
/// Most jobs of the chosen host whose results are read for their sections.
const PREVIEWS: usize = 12;
/// Most results of a job its section keeps.
pub(super) const PREVIEW_LINES: usize = 8;
/// Longest result text a section keeps, in characters.
const PREVIEW_CHARS: usize = 300;

/// What a job is listed under.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum HostKey {
    /// One host, in lower case.
    Named(String),
    /// Its target names more than one host.
    Several,
    /// It has no host.
    NoHost,
}

impl HostKey {
    /// The name shown (untrusted when it is a host's).
    pub fn name(&self) -> &str {
        match self {
            Self::Named(h) => h,
            Self::Several => "Several hosts",
            Self::NoHost => "No host",
        }
    }
}

/// A job or a scan.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Item {
    /// A tool job.
    Job(JobId),
    /// The Scanner's task of this number.
    Scan(u32),
}

/// One host of the list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostRow {
    /// Which host.
    pub key: HostKey,
    /// Its jobs and scans.
    pub total: usize,
    /// Those running or waiting to.
    pub running: usize,
    /// Those that failed.
    pub failed: usize,
    /// Those that ended before they were done: cancelled, or cut off when
    /// HEXE closed (a clean close stores a job as cancelled).
    pub stopped: usize,
    newest: SystemTime,
}

/// What a finished job's section shows of its results.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct Preview {
    /// The first results, new ones first: their place among the parsed
    /// ones, whether they are new (`None`: cannot tell), their text.
    pub lines: Vec<(usize, Option<bool>, String)>,
    /// How many results the job has.
    pub total: usize,
    /// What was left out because there was too much of it.
    pub left_out: Option<String>,
}

/// The by-host state of the Jobs view.
#[derive(Debug, Default)]
pub struct ByHost {
    /// The Scanner's scans, as it handed them over.
    pub scans: Vec<ScanLine>,
    /// Kinds of passive issue in the Scans view.
    pub passive: usize,
    /// The chosen host.
    pub host: Option<HostKey>,
    /// The selected scan (then no job is selected).
    pub scan: Option<u32>,
    /// The hosts, the one with the newest job first.
    pub hosts: Vec<HostRow>,
    /// The chosen host's jobs and scans, running ones first.
    pub items: Vec<Item>,
    /// Everything running, on every host.
    pub running: Vec<Item>,
    /// `← Places` was pressed: the left bar shows the places.
    pub places: bool,
    /// The keys walk the hosts on the page.
    pub keys: bool,
    /// The page was drawn in the last frame.
    pub on_page: bool,
    /// Host rows the page had in the last frame.
    pub page_rows: u16,
    /// First host row drawn on the page.
    pub page_top: usize,
    /// Results of the chosen host's jobs.
    pub(super) previews: HashMap<JobId, Preview>,
    waits: HashMap<RequestId, JobId>,
    /// Each job's host (a target is parsed once).
    of_job: HashMap<JobId, HostKey>,
}

/// The host part of `text`: without scheme, path, port and user.
fn host_part(text: &str) -> Option<String> {
    let t = text.trim();
    let t = t.split_once("://").map_or(t, |(_, rest)| rest);
    let t = t.split(['/', '?', '#']).next().unwrap_or("");
    let t = t.rsplit('@').next().unwrap_or("");
    let t = match t.strip_prefix('[') {
        Some(v6) => v6.split(']').next().unwrap_or(""),
        // More than one colon: an address, not a port.
        None if t.matches(':').count() == 1 => t.split(':').next().unwrap_or(""),
        None => t,
    };
    let t = t.trim_end_matches('.');
    (!t.is_empty() && !t.chars().any(char::is_whitespace) && !t.contains(','))
        .then(|| t.chars().take(MAX_HOST).collect::<String>().to_lowercase())
}

/// What `row` is listed under.
pub(super) fn host_of_job(row: &JobSummary) -> HostKey {
    let block = |t: &str| CidrBlock::parse(t).is_some();
    if block(row.target.trim()) {
        return HostKey::Several;
    }
    let parsed = ToolTarget::parse(&row.target)
        .map(|t| t.hosts().to_vec())
        .unwrap_or_default();
    let named = match parsed.as_slice() {
        [one] => host_part(one),
        [] => host_part(&row.target),
        _ => return HostKey::Several,
    };
    match (named, row.hosts.as_slice()) {
        (Some(h), _) => HostKey::Named(h),
        (None, [one]) if !block(one) => host_part(one).map_or(HostKey::NoHost, HostKey::Named),
        (None, []) => HostKey::NoHost,
        (None, _) => HostKey::Several,
    }
}

/// What a scan is listed under.
fn host_of_scan(line: &ScanLine) -> HostKey {
    host_part(&line.task.spec.target.host).map_or(HostKey::NoHost, HostKey::Named)
}

fn scan_time(line: &ScanLine) -> SystemTime {
    UNIX_EPOCH + Duration::from_millis(line.task.created_ms)
}

fn job_time(row: &JobSummary) -> SystemTime {
    row.started.unwrap_or(row.queued)
}

/// A result in a section: its name first, without the kind and the host
/// (the section says both).
fn short_result(d: &Discovery) -> String {
    let opt = |o: &Option<String>| o.clone().unwrap_or_default();
    match d {
        Discovery::OpenPort {
            port,
            proto,
            service,
            product,
            version,
            tunnel,
            ..
        } => {
            let name = match (tunnel.as_deref(), service.as_deref()) {
                (Some(t), Some(s)) => format!("{t}/{s}"),
                (Some(t), None) => format!("{t}/"),
                (None, s) => s.unwrap_or_default().to_owned(),
            };
            let what = format!("{} {}", opt(product), opt(version));
            let port = format!("{port}/{proto}");
            match what.trim() {
                "" => format!("{port:<9} {name}"),
                what => format!("{port:<9} {name} · {what}"),
            }
        }
        Discovery::Url {
            url,
            status,
            length,
            ..
        } => {
            let path = url
                .split_once("://")
                .and_then(|(_, rest)| rest.find('/').and_then(|i| rest.get(i..)))
                .unwrap_or(url);
            let status = status.map_or_else(|| "—".to_owned(), |s| s.to_string());
            match length {
                Some(l) => format!(
                    "{status:<4} {path} · {}",
                    crate::tools::proxy::columns::size(*l)
                ),
                None => format!("{status:<4} {path}"),
            }
        }
        Discovery::Subdomain { name, .. } => name.clone(),
        d => {
            let text = render::result_text(d);
            // Without the kind word of the Results view.
            text.split_once(' ')
                .map_or_else(|| text.clone(), |(_, rest)| rest.trim_start().to_owned())
        }
    }
}

impl Preview {
    /// The preview of a loaded record.
    pub(super) fn of(rec: &hexe_core::jobs::JobRecord) -> Self {
        let results = || rec.parsed.iter().enumerate().filter(|(_, d)| d.is_result());
        let fresh = |i: usize| rec.fresh.get(i).copied().flatten();
        let mut at: Vec<usize> = Vec::with_capacity(PREVIEW_LINES);
        for new in [true, false] {
            for (i, _) in results() {
                if at.len() >= PREVIEW_LINES {
                    break;
                }
                if (fresh(i) == Some(true)) == new {
                    at.push(i);
                }
            }
        }
        Self {
            lines: at
                .into_iter()
                .filter_map(|i| {
                    let text = short_result(rec.parsed.get(i)?);
                    Some((i, fresh(i), text.chars().take(PREVIEW_CHARS).collect()))
                })
                .collect(),
            total: results().count(),
            left_out: rec.parsed.iter().find_map(|d| match d {
                Discovery::Dropped {
                    what,
                    count,
                    reason: DropReason::Capped,
                } if *count > 0 => Some(format!("{count} {what} left out, over the cap")),
                _ => None,
            }),
        }
    }
}

impl Jobs {
    /// Scan `number`, if the Scanner still lists it.
    pub(super) fn scan_line(&self, number: u32) -> Option<&ScanLine> {
        self.by.scans.iter().rev().find(|l| l.task.number == number)
    }

    /// The selected scan.
    pub(super) fn picked_scan(&self) -> Option<&ScanLine> {
        self.by.scan.and_then(|n| self.scan_line(n))
    }

    /// The selected job or scan.
    pub(super) fn picked(&self) -> Option<Item> {
        self.by
            .scan
            .map(Item::Scan)
            .or(self.selected.map(Item::Job))
    }

    /// Where the selection is among the chosen host's items.
    pub(super) fn picked_at(&self) -> Option<usize> {
        let it = self.picked()?;
        self.by.items.iter().position(|i| *i == it)
    }

    fn host_of(&self, item: Item) -> Option<HostKey> {
        match item {
            Item::Job(id) => self.by.of_job.get(&id).cloned(),
            Item::Scan(n) => self.scan_line(n).map(host_of_scan),
        }
    }

    /// Recomputes the hosts, the chosen host's items and what runs. The
    /// chosen host stays while it has jobs; else the selection's, else the
    /// newest one's.
    pub(super) fn regroup(&mut self) {
        let top_item = self.by.items.get(self.top).copied();
        let had = self.by.items.len();
        let mut of_job = HashMap::with_capacity(self.rows.len());
        for r in &self.rows {
            let key = self
                .by
                .of_job
                .remove(&r.id)
                .unwrap_or_else(|| host_of_job(r));
            of_job.insert(r.id, key);
        }
        self.by.of_job = of_job;

        let mut hosts: Vec<HostRow> = Vec::new();
        let mut at: HashMap<HostKey, usize> = HashMap::new();
        let mut count =
            |key: HostKey, when: SystemTime, (running, failed, stopped): (bool, bool, bool)| {
                let i = *at.entry(key.clone()).or_insert_with(|| {
                    hosts.push(HostRow {
                        key,
                        total: 0,
                        running: 0,
                        failed: 0,
                        stopped: 0,
                        newest: when,
                    });
                    hosts.len() - 1
                });
                if let Some(h) = hosts.get_mut(i) {
                    h.total += 1;
                    h.running += usize::from(running);
                    h.failed += usize::from(failed);
                    h.stopped += usize::from(stopped);
                    h.newest = h.newest.max(when);
                }
            };
        for r in &self.rows {
            if let Some(k) = self.by.of_job.get(&r.id) {
                count(
                    k.clone(),
                    job_time(r),
                    (
                        !r.state.is_finished(),
                        r.state == JobState::Failed,
                        matches!(r.state, JobState::Cancelled | JobState::Interrupted),
                    ),
                );
            }
        }
        for l in &self.by.scans {
            count(
                host_of_scan(l),
                scan_time(l),
                (
                    l.task.state == TaskState::Running,
                    matches!(l.task.state, TaskState::Rejected { .. }),
                    matches!(l.task.state, TaskState::Cancelled | TaskState::Interrupted),
                ),
            );
        }
        let last = |k: &HostKey| !matches!(k, HostKey::Named(_));
        hosts.sort_by(|a, b| {
            last(&a.key)
                .cmp(&last(&b.key))
                .then(b.newest.cmp(&a.newest))
                .then_with(|| a.key.name().cmp(b.key.name()))
        });
        self.by.hosts = hosts;

        let listed = |k: &HostKey| self.by.hosts.iter().any(|h| h.key == *k);
        let host = self
            .by
            .host
            .clone()
            .filter(&listed)
            .or_else(|| self.picked().and_then(|i| self.host_of(i)).filter(&listed))
            .or_else(|| self.by.hosts.first().map(|h| h.key.clone()));
        self.by.host = host;
        self.by.items = self.items_of(self.by.host.as_ref());
        let mut running: Vec<(SystemTime, Item)> = self
            .rows
            .iter()
            .filter(|r| !r.state.is_finished())
            .map(|r| (job_time(r), Item::Job(r.id)))
            .chain(
                self.by
                    .scans
                    .iter()
                    .filter(|l| l.task.state == TaskState::Running)
                    .map(|l| (scan_time(l), Item::Scan(l.task.number))),
            )
            .collect();
        // The one that started first keeps its place on the line.
        running.sort_by_key(|(t, _)| *t);
        self.by.running = running.into_iter().map(|(_, i)| i).collect();

        // What was at the top stays there when rows come in above it.
        if self.top > 0 {
            if let Some(i) = top_item.and_then(|t| self.by.items.iter().position(|x| *x == t)) {
                self.top = i;
            }
        }
        if had != self.by.items.len() {
            self.reveal();
        }
        self.top = self.top.min(self.by.items.len().saturating_sub(1));
    }

    /// The jobs and scans of `host`: running ones first, then in the
    /// list's order. An order by time covers jobs and scans; any other
    /// lists the jobs in it, then the scans, newest first.
    fn items_of(&self, host: Option<&HostKey>) -> Vec<Item> {
        let Some(host) = host else {
            return Vec::new();
        };
        let mut jobs: Vec<&JobSummary> = self
            .rows
            .iter()
            .filter(|r| self.by.of_job.get(&r.id) == Some(host))
            .collect();
        jobs.sort_by(|a, b| cmp_rows(self.sort, self.clock, a, b));
        let mut items: Vec<(bool, SystemTime, Item)> = jobs
            .into_iter()
            .map(|r| (r.state.is_finished(), job_time(r), Item::Job(r.id)))
            .collect();
        let mut scans: Vec<(bool, SystemTime, Item)> = self
            .by
            .scans
            .iter()
            .filter(|l| host_of_scan(l) == *host)
            .map(|l| {
                (
                    l.task.state != TaskState::Running,
                    scan_time(l),
                    Item::Scan(l.task.number),
                )
            })
            .collect();
        scans.reverse();
        items.append(&mut scans);
        if matches!(self.sort.column, JobColumn::Id | JobColumn::Started) {
            // Stable: jobs of one second keep their order.
            match self.sort.dir {
                SortDir::Desc => items.sort_by_key(|a| std::cmp::Reverse(a.1)),
                SortDir::Asc => items.sort_by_key(|a| a.1),
            }
        }
        items.sort_by_key(|(done, ..)| *done);
        items.into_iter().map(|(_, _, i)| i).collect()
    }

    /// Reads the results the chosen host's sections show, for the jobs
    /// that have any and were not read yet.
    pub(super) fn read_previews(&mut self, port: Option<&dyn JobsPort>) {
        let Some(port) = port else {
            return;
        };
        let shown: HashSet<JobId> = self
            .by
            .items
            .iter()
            .filter_map(|i| match i {
                Item::Job(id) => Some(*id),
                Item::Scan(_) => None,
            })
            .collect();
        self.by.previews.retain(|id, _| shown.contains(id));
        let from = self.top;
        let mut want: Vec<JobId> = Vec::new();
        for it in self.by.items.iter().skip(from).take(PREVIEWS) {
            let Item::Job(id) = it else { continue };
            let has = self
                .rows
                .iter()
                .any(|r| r.id == *id && r.state.is_finished() && r.results > 0);
            // The shown job reads its whole record (the pane and, from it,
            // this section's preview), so it never reads a preview on its
            // own: a second read would also shift the request ids a caller
            // counts on.
            if has
                && self.shown.job != Some(*id)
                && !self.by.previews.contains_key(id)
                && !self.by.waits.values().any(|w| w == id)
            {
                want.push(*id);
            }
        }
        for id in want {
            self.by.waits.insert(port.results(id), id);
        }
    }

    /// Takes the answer to a preview's read; false when it is not one.
    pub(super) fn preview_reply(
        &mut self,
        request: RequestId,
        result: &Result<crate::engine::jobs::JobsReply, String>,
    ) -> bool {
        let Some(id) = self.by.waits.remove(&request) else {
            return false;
        };
        let preview = match result {
            Ok(crate::engine::jobs::JobsReply::Record(rec)) if rec.summary.id == id => {
                Preview::of(rec)
            }
            // Not read again: the pane says why when it is opened.
            _ => Preview::default(),
        };
        self.by.previews.insert(id, preview);
        true
    }

    /// Forgets what was read of job `id` (it ended, or ran on).
    pub(super) fn forget_preview(&mut self, id: JobId) {
        self.by.previews.remove(&id);
        self.by.waits.retain(|_, w| *w != id);
    }

    /// The Scanner's scans changed.
    pub(super) fn take_scans(
        &mut self,
        feed: &ScanFeed,
        port: Option<&dyn JobsPort>,
        cx: &mut ToolCx,
    ) {
        match feed {
            ScanFeed::Passive(n) => {
                self.by.passive = *n;
                return;
            }
            ScanFeed::All { lines, passive } => {
                self.by.scans.clone_from(lines);
                self.by.passive = *passive;
            }
            ScanFeed::One(line) => {
                let at = self.by.scans.iter().position(|l| l.task.id == line.task.id);
                match at.and_then(|i| self.by.scans.get_mut(i)) {
                    Some(slot) => *slot = (**line).clone(),
                    None => self.by.scans.push((**line).clone()),
                }
            }
        }
        if self.by.scan.is_some() && self.picked_scan().is_none() {
            self.by.scan = None;
        }
        self.regroup();
        if self.picked().is_none() {
            self.pick_at(0, port, cx);
        }
        self.refresh_requests(port);
    }

    /// Selects `item`: its host is chosen, the panes show it.
    pub(super) fn pick(&mut self, item: Item, port: Option<&dyn JobsPort>, cx: &mut ToolCx) {
        match item {
            Item::Job(id) => self.select(id, port),
            Item::Scan(n) => {
                if self.scan_line(n).is_none() {
                    return;
                }
                if self.by.scan != Some(n) {
                    self.selected = None;
                    self.shown.reset(None);
                    self.reset_lower();
                    self.find_close();
                    self.record = None;
                    self.by.scan = Some(n);
                    self.sync_scanner(cx);
                }
                self.show_host_of(item);
                self.refresh_requests(port);
            }
        }
        self.read_previews(port);
    }

    /// The Scanner's own commands act on its selection: it is the scan
    /// selected here. Only while this view shows: in the Scans view the
    /// selection and the focus are the user's (`on_show` catches up).
    pub(super) fn sync_scanner(&self, cx: &mut ToolCx) {
        if let Some(number) = self.by.scan.filter(|_| self.visible) {
            cx.request(AppRequest::ScanTask { number, cmd: None });
        }
    }

    /// Runs `cmd` on the selected scan; false when a job is selected.
    pub(super) fn scan_do(&self, cmd: ScannerCmd, cx: &mut ToolCx) -> bool {
        let Some(number) = self.by.scan else {
            return false;
        };
        cx.request(AppRequest::ScanTask {
            number,
            cmd: Some(cmd),
        });
        true
    }

    /// Chooses the host `item` is under and scrolls to it.
    pub(super) fn show_host_of(&mut self, item: Item) {
        if let Some(h) = self.host_of(item) {
            if self.by.host.as_ref() != Some(&h) {
                self.by.host = Some(h);
                self.top = 0;
                self.regroup();
            }
        }
        self.reveal();
    }

    /// Selects item `i` of the chosen host (clamped).
    pub(super) fn pick_at(&mut self, i: usize, port: Option<&dyn JobsPort>, cx: &mut ToolCx) {
        let last = self.by.items.len().saturating_sub(1);
        if let Some(it) = self.by.items.get(i.min(last)).copied() {
            self.pick(it, port, cx);
        }
    }

    /// Chooses host row `i` (clamped) and selects its first job.
    pub(super) fn pick_host(&mut self, i: usize, port: Option<&dyn JobsPort>, cx: &mut ToolCx) {
        let last = self.by.hosts.len().saturating_sub(1);
        let Some(key) = self.by.hosts.get(i.min(last)).map(|h| h.key.clone()) else {
            return;
        };
        if self.by.host.as_ref() != Some(&key) {
            self.by.host = Some(key);
            self.top = 0;
            self.regroup();
            self.pick_at(0, port, cx);
        }
        self.reveal_host();
    }

    /// The chosen host's row.
    pub(super) fn host_at(&self) -> Option<usize> {
        let key = self.by.host.as_ref()?;
        self.by.hosts.iter().position(|h| h.key == *key)
    }

    /// Steps to the next or previous host, wrapping.
    pub(super) fn step_host(
        &mut self,
        forward: bool,
        port: Option<&dyn JobsPort>,
        cx: &mut ToolCx,
    ) {
        let n = self.by.hosts.len();
        if n == 0 {
            return;
        }
        let at = self.host_at().unwrap_or(0);
        self.pick_host(
            if forward {
                (at + 1) % n
            } else {
                (at + n - 1) % n
            },
            port,
            cx,
        );
    }

    /// Goes to the next running job or scan after the selected one.
    pub(super) fn next_running(&mut self, port: Option<&dyn JobsPort>, cx: &mut ToolCx) {
        let n = self.by.running.len();
        let at = self
            .picked()
            .and_then(|p| self.by.running.iter().position(|r| *r == p));
        let next = at.map_or(0, |i| (i + 1) % n.max(1));
        match self.by.running.get(next).copied() {
            Some(it) => {
                self.pick(it, port, cx);
                self.by.keys = false;
                self.panes.set_focus(TABLE);
            }
            None => cx.toast("Nothing is running", crate::toast::ToastLevel::Info),
        }
    }

    /// Scrolls the page so the chosen host is on it.
    pub(super) fn reveal_host(&mut self) {
        let rows = usize::from(self.by.page_rows);
        let Some(at) = self.host_at().filter(|_| rows > 0) else {
            return;
        };
        if at < self.by.page_top {
            self.by.page_top = at;
        } else if at >= self.by.page_top + rows {
            self.by.page_top = at + 1 - rows;
        }
        self.by.page_top = self
            .by
            .page_top
            .min(self.by.hosts.len().saturating_sub(rows));
    }

    /// True while the keys walk the page's hosts.
    pub(super) fn keys_on_page(&self) -> bool {
        self.by.keys && self.by.on_page && !self.by.places
    }

    /// The page's keys: the arrows walk the hosts, Enter and Esc go to the
    /// chosen host's jobs. False: not the page's.
    pub(super) fn page_action(
        &mut self,
        action: &Action,
        port: Option<&dyn JobsPort>,
        cx: &mut ToolCx,
    ) -> bool {
        if !self.keys_on_page() {
            return false;
        }
        let page = isize::try_from(self.by.page_rows.max(1)).unwrap_or(1);
        let step = match action {
            Action::ScrollUp => -1,
            Action::ScrollDown => 1,
            Action::PageUp => -page,
            Action::PageDown => page,
            Action::ScrollTop => isize::MIN / 2,
            Action::ScrollBottom => isize::MAX / 2,
            Action::Key(k) if k.mods == Mods::NONE && k.key == Key::Up => -1,
            Action::Key(k) if k.mods == Mods::NONE && k.key == Key::Down => 1,
            Action::Confirm | Action::Cancel => {
                self.by.keys = false;
                self.panes.set_focus(TABLE);
                return true;
            }
            _ => return false,
        };
        let at = self.host_at().unwrap_or(0).saturating_add_signed(step);
        self.pick_host(at, port, cx);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn host_part_reads_every_way_a_target_is_written() {
        for (text, host) in [
            ("shop.localhost", Some("shop.localhost")),
            ("https://Shop.LOCALHOST:8080/a?b#c", Some("shop.localhost")),
            ("www.example:443/tcp", Some("www.example")),
            ("[::1]:443", Some("::1")),
            ("::1", Some("::1")),
            ("user@h.test.", Some("h.test")),
            ("3 hosts", None),
            ("a,b", None),
            ("", None),
            ("https:///x", None),
        ] {
            assert_eq!(host_part(text).as_deref(), host, "{text}");
        }
    }

    #[test]
    fn a_long_host_is_capped() {
        assert_eq!(
            host_part(&"a".repeat(100_000)).map(|h| h.len()),
            Some(MAX_HOST)
        );
    }
}
