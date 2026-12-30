//! The discovered-URL table of one service (L6, `docs/ux/target.md`
//! §15.23): the ffuf hits filed under it as rows `St Size Words Lines
//! Type Path → redirect`, a `/` filter (`status:200,403 size:!1234
//! words:>10 type:json` and free text) with chips, soft-404 grouping by
//! status and size, four sorts, marks for multi-row actions, and jumps
//! between URLs new in the last run.
//!
//! The table only holds indices into the service's cached
//! [`super::Results::urls`] and finds its selection again by URL id (or
//! group key) whenever they change. Every string in a URL row is
//! untrusted; the renderer escapes it.

use std::collections::HashSet;

use hexe_core::assets::{natural_cmp, DiscoveredUrl, ServiceId};

use crate::tools::proxy::filter::LineInput;
use crate::tools::target::actions::{UrlChip, UrlSort};

/// A numeric condition of a filter word (`size:!1234`, `words:>10`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NumCond {
    /// One of these values (`status:200,403`; `4xx` is a range).
    Any(Vec<(u64, u64)>),
    /// None of these values (`size:!1234`).
    NoneOf(Vec<(u64, u64)>),
    /// Greater than.
    Gt(u64),
    /// Greater than or equal.
    Ge(u64),
    /// Less than.
    Lt(u64),
    /// Less than or equal.
    Le(u64),
}

impl NumCond {
    /// Parses `200,403`, `!1234`, `>10`, `<=5`, `4xx` (`allow_xx`: status
    /// classes). `None` when the value is not one.
    fn parse(v: &str, allow_xx: bool) -> Option<Self> {
        let num = |s: &str| s.parse::<u64>().ok();
        for (op, make) in [
            (">=", NumCond::Ge as fn(u64) -> NumCond),
            ("<=", NumCond::Le),
            (">", NumCond::Gt),
            ("<", NumCond::Lt),
        ] {
            if let Some(rest) = v.strip_prefix(op) {
                return num(rest).map(make);
            }
        }
        let (neg, list) = match v.strip_prefix('!') {
            Some(rest) => (true, rest),
            None => (false, v),
        };
        let mut ranges = Vec::new();
        for item in list.split(',') {
            let item = item.to_ascii_lowercase();
            let range = match item.strip_suffix("xx") {
                Some(d) if allow_xx && d.len() == 1 => {
                    let c = num(d)?;
                    (c * 100, c * 100 + 99)
                }
                _ => {
                    let n = num(&item)?;
                    (n, n)
                }
            };
            ranges.push(range);
        }
        if ranges.is_empty() {
            return None;
        }
        Some(if neg {
            NumCond::NoneOf(ranges)
        } else {
            NumCond::Any(ranges)
        })
    }

    /// Whether `v` passes; a missing value passes only `NoneOf`.
    fn ok(&self, v: Option<u64>) -> bool {
        let inside = |rs: &[(u64, u64)], n: u64| rs.iter().any(|(a, b)| (*a..=*b).contains(&n));
        match (self, v) {
            (NumCond::NoneOf(rs), Some(n)) => !inside(rs, n),
            (NumCond::NoneOf(_), None) => true,
            (_, None) => false,
            (NumCond::Any(rs), Some(n)) => inside(rs, n),
            (NumCond::Gt(x), Some(n)) => n > *x,
            (NumCond::Ge(x), Some(n)) => n >= *x,
            (NumCond::Lt(x), Some(n)) => n < *x,
            (NumCond::Le(x), Some(n)) => n <= *x,
        }
    }
}

/// The filter text parsed: field words and free words (lower case). A
/// field word whose value does not parse (`size:abc`) is a free word.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct UrlQuery {
    /// `status:` conditions (all must hold).
    pub status: Vec<NumCond>,
    /// `size:` (or `length:`) conditions.
    pub size: Vec<NumCond>,
    /// `words:` conditions.
    pub words: Vec<NumCond>,
    /// `lines:` conditions.
    pub lines: Vec<NumCond>,
    /// `type:` substrings of the content type.
    pub types: Vec<String>,
    /// Substrings of the URL or the redirect.
    pub text: Vec<String>,
}

impl UrlQuery {
    /// Parses the filter text (space-separated words, all must match).
    pub fn parse(text: &str) -> Self {
        let mut q = UrlQuery::default();
        for word in text.split_whitespace() {
            let lower = word.to_lowercase();
            let Some((field, value)) = lower.split_once(':') else {
                q.text.push(lower);
                continue;
            };
            let parsed = match field {
                "status" | "st" => NumCond::parse(value, true).map(|c| q.status.push(c)),
                "size" | "length" => NumCond::parse(value, false).map(|c| q.size.push(c)),
                "words" => NumCond::parse(value, false).map(|c| q.words.push(c)),
                "lines" => NumCond::parse(value, false).map(|c| q.lines.push(c)),
                "type" if !value.is_empty() => {
                    q.types.push(value.to_owned());
                    Some(())
                }
                _ => None,
            };
            if parsed.is_none() {
                q.text.push(lower);
            }
        }
        q
    }

    /// Whether `u` passes every word.
    pub fn matches(&self, u: &DiscoveredUrl) -> bool {
        let all = |cs: &[NumCond], v: Option<u64>| cs.iter().all(|c| c.ok(v));
        if !all(&self.status, u.status.map(u64::from))
            || !all(&self.size, u.length)
            || !all(&self.words, u.words)
            || !all(&self.lines, u.lines)
        {
            return false;
        }
        if !self.types.is_empty() {
            let ty = u.content_type.as_deref().unwrap_or_default().to_lowercase();
            if !self.types.iter().all(|t| ty.contains(t.as_str())) {
                return false;
            }
        }
        if !self.text.is_empty() {
            let mut hay = u.url.to_lowercase();
            if let Some(r) = &u.redirect {
                hay.push(' ');
                hay.push_str(&r.to_lowercase());
            }
            if !self.text.iter().all(|t| hay.contains(t.as_str())) {
                return false;
            }
        }
        true
    }
}

/// What the table shows: the filter text and the chips.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct UrlFilter {
    /// The `/` filter text.
    pub text: String,
    /// The chips that are on.
    pub chips: Vec<UrlChip>,
}

impl UrlFilter {
    /// True when anything narrows the rows.
    pub fn is_active(&self) -> bool {
        !self.text.trim().is_empty() || !self.chips.is_empty()
    }

    /// Whether chip `c` is on.
    pub fn is_on(&self, c: UrlChip) -> bool {
        self.chips.contains(&c)
    }

    /// Turns chip `c` on or off.
    pub fn toggle(&mut self, c: UrlChip) {
        match self.chips.iter().position(|x| *x == c) {
            Some(i) => {
                self.chips.remove(i);
            }
            None => self.chips.push(c),
        }
    }

    /// Whether `u` passes the chips (`new`: it is new in the last run).
    fn chips_ok(&self, u: &DiscoveredUrl, new: bool) -> bool {
        let status: Vec<UrlChip> = self
            .chips
            .iter()
            .copied()
            .filter(|c| *c != UrlChip::New)
            .collect();
        if self.is_on(UrlChip::New) && !new {
            return false;
        }
        if status.is_empty() {
            return true;
        }
        let s = u.status.unwrap_or(0);
        status.iter().any(|c| match c {
            UrlChip::Ok => (200..300).contains(&s),
            UrlChip::Redirect => (300..400).contains(&s),
            UrlChip::Denied => s == 401 || s == 403,
            UrlChip::ServerError => (500..600).contains(&s),
            UrlChip::New => false,
        })
    }
}

/// A soft-404 cluster: one status and one size.
pub type GroupKey = (Option<u16>, Option<u64>);

/// One row of the table.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UrlRow {
    /// A URL: its index in the service's URL list, and whether it sits in
    /// an open group (indented).
    Url {
        /// Index into the URL list.
        index: usize,
        /// Drawn inside an open group.
        nested: bool,
    },
    /// A group of URLs with one status and size (grouping on, two or
    /// more members).
    Group {
        /// Status and size.
        key: GroupKey,
        /// Its members' indices, in sort order.
        members: Vec<usize>,
        /// Its members are listed below it.
        open: bool,
    },
}

/// Finds a row again across refreshes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RowKey {
    Url(i64),
    Group(GroupKey),
}

/// Whether `u` is new in the last run: the newest job that filed URLs
/// (`last_job`) found it first.
pub fn is_new(u: &DiscoveredUrl, last_job: Option<i64>) -> bool {
    last_job.is_some() && u.job_id.map(|j| j.0) == last_job && u.first_seen == u.last_seen
}

/// The newest job among `urls`.
pub fn last_job(urls: &[DiscoveredUrl]) -> Option<i64> {
    urls.iter().filter_map(|u| u.job_id.map(|j| j.0)).max()
}

/// The table's state. See the [module docs](self).
#[derive(Debug, Clone)]
pub struct UrlTable {
    /// The service whose URLs these are.
    pub service: ServiceId,
    /// What is shown.
    pub filter: UrlFilter,
    /// The filter field, while open.
    pub field: Option<LineInput>,
    /// The filter text when the field opened (Esc restores it).
    pub field_before: String,
    /// Rows grouped by status and size.
    pub grouped: bool,
    /// Groups whose members are listed.
    pub open_groups: HashSet<GroupKey>,
    /// The order.
    pub sort: UrlSort,
    /// Marked URL ids.
    pub marked: HashSet<i64>,
    rows: Vec<UrlRow>,
    /// URLs the filter keeps.
    shown: usize,
    selected: Option<RowKey>,
    sel: Option<usize>,
    offset: usize,
    view_rows: u16,
}

impl UrlTable {
    /// A table for `service`, nothing selected yet.
    pub fn new(service: ServiceId) -> Self {
        Self {
            service,
            filter: UrlFilter::default(),
            field: None,
            field_before: String::new(),
            grouped: false,
            open_groups: HashSet::new(),
            sort: UrlSort::default(),
            marked: HashSet::new(),
            rows: Vec::new(),
            shown: 0,
            selected: None,
            sel: None,
            offset: 0,
            view_rows: 10,
        }
    }

    /// The rows.
    pub fn rows(&self) -> &[UrlRow] {
        &self.rows
    }

    /// How many URLs the filter keeps.
    pub fn shown(&self) -> usize {
        self.shown
    }

    /// Index of the selected row.
    pub fn selected(&self) -> Option<usize> {
        self.sel
    }

    /// The selected row.
    pub fn selected_row(&self) -> Option<&UrlRow> {
        self.sel.and_then(|i| self.rows.get(i))
    }

    /// First shown row.
    pub fn offset(&self) -> usize {
        self.offset
    }

    /// Recomputes the rows over `urls` and finds the selection again
    /// (else selects the first row).
    pub fn refresh(&mut self, urls: &[DiscoveredUrl]) {
        let query = UrlQuery::parse(&self.filter.text);
        let last = last_job(urls);
        let mut kept: Vec<usize> = (0..urls.len())
            .filter(|i| {
                urls.get(*i)
                    .is_some_and(|u| query.matches(u) && self.filter.chips_ok(u, is_new(u, last)))
            })
            .collect();
        self.shown = kept.len();
        sort_indices(&mut kept, urls, self.sort);
        let mut rows = Vec::with_capacity(kept.len());
        if self.grouped {
            let mut order: Vec<GroupKey> = Vec::new();
            let mut members: std::collections::HashMap<GroupKey, Vec<usize>> =
                std::collections::HashMap::new();
            for i in kept {
                let Some(u) = urls.get(i) else { continue };
                let key = (u.status, u.length);
                let list = members.entry(key).or_default();
                if list.is_empty() {
                    order.push(key);
                }
                list.push(i);
            }
            for key in order {
                let list = members.remove(&key).unwrap_or_default();
                match list.as_slice() {
                    [one] => rows.push(UrlRow::Url {
                        index: *one,
                        nested: false,
                    }),
                    _ => {
                        let open = self.open_groups.contains(&key);
                        let nested: Vec<UrlRow> = if open {
                            list.iter()
                                .map(|i| UrlRow::Url {
                                    index: *i,
                                    nested: true,
                                })
                                .collect()
                        } else {
                            Vec::new()
                        };
                        rows.push(UrlRow::Group {
                            key,
                            members: list,
                            open,
                        });
                        rows.extend(nested);
                    }
                }
            }
        } else {
            rows.extend(kept.into_iter().map(|index| UrlRow::Url {
                index,
                nested: false,
            }));
        }
        self.rows = rows;
        self.sel = self.selected.and_then(|k| self.find(k, urls));
        if self.sel.is_none() && !self.rows.is_empty() {
            self.sel = Some(0);
        }
        self.selected = self.sel.and_then(|i| self.key_of(i, urls));
        self.clamp();
    }

    fn key_of(&self, i: usize, urls: &[DiscoveredUrl]) -> Option<RowKey> {
        match self.rows.get(i)? {
            UrlRow::Url { index, .. } => urls.get(*index).map(|u| RowKey::Url(u.id)),
            UrlRow::Group { key, .. } => Some(RowKey::Group(*key)),
        }
    }

    fn find(&self, key: RowKey, urls: &[DiscoveredUrl]) -> Option<usize> {
        let exact = self.rows.iter().position(|r| match (r, key) {
            (UrlRow::Url { index, .. }, RowKey::Url(id)) => {
                urls.get(*index).is_some_and(|u| u.id == id)
            }
            (UrlRow::Group { key: k, .. }, RowKey::Group(g)) => *k == g,
            _ => false,
        });
        // A URL folded into a closed group: the group.
        exact.or_else(|| match key {
            RowKey::Url(id) => self.rows.iter().position(|r| match r {
                UrlRow::Group { members, .. } => members
                    .iter()
                    .any(|i| urls.get(*i).is_some_and(|u| u.id == id)),
                UrlRow::Url { .. } => false,
            }),
            RowKey::Group(_) => None,
        })
    }

    /// The selected URL, if a URL row is selected.
    pub fn selected_url<'a>(&self, urls: &'a [DiscoveredUrl]) -> Option<&'a DiscoveredUrl> {
        match self.selected_row()? {
            UrlRow::Url { index, .. } => urls.get(*index),
            UrlRow::Group { .. } => None,
        }
    }

    /// The URLs a multi-row action takes: the marked ones (in list order),
    /// else the selected group's members, else the selected URL.
    pub fn targets<'a>(&self, urls: &'a [DiscoveredUrl]) -> Vec<&'a DiscoveredUrl> {
        if !self.marked.is_empty() {
            return urls
                .iter()
                .filter(|u| self.marked.contains(&u.id))
                .collect();
        }
        match self.selected_row() {
            Some(UrlRow::Group { members, .. }) => {
                members.iter().filter_map(|i| urls.get(*i)).collect()
            }
            Some(UrlRow::Url { index, .. }) => urls.get(*index).into_iter().collect(),
            None => Vec::new(),
        }
    }

    /// Records the rows the pane shows; true if it changed.
    pub fn set_view_rows(&mut self, rows: u16) -> bool {
        if rows == self.view_rows {
            return false;
        }
        self.view_rows = rows;
        self.clamp();
        true
    }

    fn page(&self) -> usize {
        usize::from(self.view_rows.max(1))
    }

    fn clamp(&mut self) {
        let max = self.rows.len().saturating_sub(self.page());
        self.offset = self.offset.min(max);
        if let Some(s) = self.sel {
            if s < self.offset {
                self.offset = s;
            } else if s >= self.offset + self.page() {
                self.offset = s + 1 - self.page();
            }
        }
    }

    /// Selects row `i` (clamped).
    pub fn select(&mut self, i: usize, urls: &[DiscoveredUrl]) {
        let Some(last) = self.rows.len().checked_sub(1) else {
            return;
        };
        let i = i.min(last);
        self.sel = Some(i);
        self.selected = self.key_of(i, urls);
        self.clamp();
    }

    /// Moves the selection by `delta` rows.
    pub fn move_by(&mut self, delta: i64, urls: &[DiscoveredUrl]) {
        let cur = i64::try_from(self.sel.unwrap_or(0)).unwrap_or(i64::MAX);
        let next = usize::try_from(cur.saturating_add(delta).max(0)).unwrap_or(0);
        self.select(next, urls);
    }

    /// Moves by a page.
    pub fn page_by(&mut self, pages: i64, urls: &[DiscoveredUrl]) {
        let page = i64::try_from(self.page()).unwrap_or(1);
        self.move_by(pages.saturating_mul(page), urls);
    }

    /// Scrolls the viewport (the wheel) without moving the selection.
    pub fn scroll_by(&mut self, delta: i32) {
        let max = self.rows.len().saturating_sub(self.page());
        let next = i64::try_from(self.offset)
            .unwrap_or(i64::MAX)
            .saturating_add(i64::from(delta));
        self.offset = usize::try_from(next.max(0)).unwrap_or(0).min(max);
    }

    /// Opens or closes the group on row `i`; false if it is not a group.
    pub fn toggle_group(&mut self, i: usize, urls: &[DiscoveredUrl]) -> bool {
        let Some(UrlRow::Group { key, open, .. }) = self.rows.get(i) else {
            return false;
        };
        let (key, open) = (*key, *open);
        if open {
            self.open_groups.remove(&key);
        } else {
            self.open_groups.insert(key);
        }
        self.selected = Some(RowKey::Group(key));
        self.refresh(urls);
        true
    }

    /// The group row the selection sits in (an open group's member), if
    /// any.
    pub fn enclosing_group(&self) -> Option<usize> {
        let i = self.sel?;
        match self.rows.get(i)? {
            UrlRow::Url { nested: true, .. } => (0..i)
                .rev()
                .find(|j| matches!(self.rows.get(*j), Some(UrlRow::Group { .. }))),
            _ => None,
        }
    }

    /// Selects the next (`forward`) or previous row holding a URL new in
    /// the last run (a group: one of its members); false if there is none
    /// that way.
    pub fn jump_new(&mut self, forward: bool, urls: &[DiscoveredUrl]) -> bool {
        let last = last_job(urls);
        let new_at = |r: &UrlRow| match r {
            UrlRow::Url { index, .. } => urls.get(*index).is_some_and(|u| is_new(u, last)),
            UrlRow::Group { members, open, .. } => {
                !open
                    && members
                        .iter()
                        .any(|i| urls.get(*i).is_some_and(|u| is_new(u, last)))
            }
        };
        let n = self.rows.len();
        let start = self.sel;
        let found = if forward {
            let from = start.map_or(0, |s| s + 1);
            (from..n).find(|i| self.rows.get(*i).is_some_and(new_at))
        } else {
            let to = start.unwrap_or(n);
            (0..to)
                .rev()
                .find(|i| self.rows.get(*i).is_some_and(new_at))
        };
        match found {
            Some(i) => {
                self.select(i, urls);
                true
            }
            None => false,
        }
    }

    /// Marks or unmarks the selected row (a group: all its members, or
    /// none if all were marked) and moves down. The number marked now.
    pub fn mark(&mut self, urls: &[DiscoveredUrl]) -> usize {
        let ids: Vec<i64> = match self.selected_row() {
            Some(UrlRow::Url { index, .. }) => urls.get(*index).map(|u| u.id).into_iter().collect(),
            Some(UrlRow::Group { members, .. }) => members
                .iter()
                .filter_map(|i| urls.get(*i).map(|u| u.id))
                .collect(),
            None => Vec::new(),
        };
        if !ids.is_empty() {
            let all = ids.iter().all(|id| self.marked.contains(id));
            for id in ids {
                if all {
                    self.marked.remove(&id);
                } else {
                    self.marked.insert(id);
                }
            }
            self.move_by(1, urls);
        }
        self.marked.len()
    }

    /// Drops marks on URLs no longer listed.
    pub fn prune_marks(&mut self, urls: &[DiscoveredUrl]) {
        let ids: HashSet<i64> = urls.iter().map(|u| u.id).collect();
        self.marked.retain(|id| ids.contains(id));
    }
}

/// Orders indices into `urls` by `sort` (path, natural, breaks ties).
fn sort_indices(v: &mut [usize], urls: &[DiscoveredUrl], sort: UrlSort) {
    use std::cmp::Ordering;
    v.sort_by(|a, b| {
        let (Some(x), Some(y)) = (urls.get(*a), urls.get(*b)) else {
            return a.cmp(b);
        };
        // Missing values last.
        let opt = |p: Option<u64>, q: Option<u64>| match (p, q) {
            (Some(p), Some(q)) => p.cmp(&q),
            (Some(_), None) => Ordering::Less,
            (None, Some(_)) => Ordering::Greater,
            (None, None) => Ordering::Equal,
        };
        let primary = match sort {
            UrlSort::Status => opt(x.status.map(u64::from), y.status.map(u64::from)),
            UrlSort::Size => opt(x.length, y.length),
            UrlSort::Words => opt(x.words, y.words),
            UrlSort::Lines => opt(x.lines, y.lines),
            UrlSort::Type => x
                .content_type
                .as_deref()
                .unwrap_or("\u{10ffff}")
                .to_lowercase()
                .cmp(
                    &y.content_type
                        .as_deref()
                        .unwrap_or("\u{10ffff}")
                        .to_lowercase(),
                ),
            UrlSort::Path => Ordering::Equal,
            UrlSort::Newest => y.first_seen.cmp(&x.first_seen),
        };
        primary.then_with(|| natural_cmp(&x.url, &y.url))
    });
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, UNIX_EPOCH};

    use hexe_core::jobs::JobId;

    use super::*;

    fn url(id: i64, path: &str, status: u16, len: u64, job: i64, first: u64) -> DiscoveredUrl {
        DiscoveredUrl {
            described: Vec::new(),
            import_id: None,
            id,
            service_id: ServiceId(1),
            url: format!("https://www.example{path}"),
            status: Some(status),
            length: Some(len),
            words: Some(len / 10),
            lines: Some(len / 100),
            content_type: Some(if path.ends_with(".json") {
                "application/json".to_owned()
            } else {
                "text/html; charset=utf-8".to_owned()
            }),
            redirect: None,
            job_id: Some(JobId(job)),
            first_seen: UNIX_EPOCH + Duration::from_secs(first),
            last_seen: UNIX_EPOCH + Duration::from_secs(if job == 2 { 20 } else { first }),
        }
    }

    /// `/p2` and `/p10` (job 1, seen again by job 2), three soft 404s of
    /// 1234 bytes, a 401, a JSON 200 and a 500 (job 2, new).
    fn urls() -> Vec<DiscoveredUrl> {
        let mut v = vec![
            url(1, "/p10", 200, 900, 2, 10),
            url(2, "/p2", 200, 500, 2, 10),
            url(3, "/a", 403, 1234, 2, 20),
            url(4, "/b", 403, 1234, 2, 20),
            url(5, "/c", 403, 1234, 2, 20),
            url(6, "/login", 401, 50, 2, 20),
            url(7, "/api.json", 200, 70, 2, 20),
            url(8, "/boom", 500, 10, 2, 20),
        ];
        v.sort_by(|a, b| natural_cmp(&a.url, &b.url));
        v
    }

    fn paths(t: &UrlTable, urls: &[DiscoveredUrl]) -> Vec<String> {
        t.rows()
            .iter()
            .map(|r| match r {
                UrlRow::Url { index, nested } => format!(
                    "{}{}",
                    if *nested { "  " } else { "" },
                    urls[*index].url.trim_start_matches("https://www.example")
                ),
                UrlRow::Group { key, members, open } => format!(
                    "{} {} x {:?}/{:?}",
                    if *open { "v" } else { ">" },
                    members.len(),
                    key.0,
                    key.1
                ),
            })
            .collect()
    }

    fn table(text: &str) -> (UrlTable, Vec<DiscoveredUrl>) {
        let u = urls();
        let mut t = UrlTable::new(ServiceId(1));
        t.filter.text = text.to_owned();
        t.refresh(&u);
        (t, u)
    }

    #[test]
    fn filter_words_parse() {
        let q = UrlQuery::parse(
            "status:200,4xx size:!1234 words:>10 lines:<=3 type:JSON admin size:abc",
        );
        assert_eq!(q.status, [NumCond::Any(vec![(200, 200), (400, 499)])]);
        assert_eq!(q.size, [NumCond::NoneOf(vec![(1234, 1234)])]);
        assert_eq!(q.words, [NumCond::Gt(10)]);
        assert_eq!(q.lines, [NumCond::Le(3)]);
        assert_eq!(q.types, ["json"]);
        // A value that does not parse is searched as text.
        assert_eq!(q.text, ["admin", "size:abc"]);
        assert_eq!(UrlQuery::parse("size:4xx").text, ["size:4xx"]);
        assert_eq!(UrlQuery::parse("status:").text, ["status:"]);
    }

    #[test]
    fn filters_narrow_the_rows() {
        let (t, u) = table("status:200,403");
        assert_eq!(
            paths(&t, &u),
            ["/a", "/api.json", "/b", "/c", "/p2", "/p10"]
        );
        let (t, u) = table("size:!1234");
        assert_eq!(
            paths(&t, &u),
            ["/api.json", "/boom", "/login", "/p2", "/p10"]
        );
        let (t, u) = table("words:>10");
        assert_eq!(paths(&t, &u), ["/a", "/b", "/c", "/p2", "/p10"]);
        let (t, u) = table("type:json");
        assert_eq!(paths(&t, &u), ["/api.json"]);
        let (t, u) = table("P1");
        assert_eq!(paths(&t, &u), ["/p10"]);
        assert_eq!(t.shown(), 1);
        let (t, u) = table("status:5xx login");
        assert!(paths(&t, &u).is_empty());
        assert_eq!(t.selected(), None);
    }

    #[test]
    fn chips_add_up_and_new_narrows() {
        let u = urls();
        let mut t = UrlTable::new(ServiceId(1));
        t.filter.toggle(UrlChip::Denied);
        t.filter.toggle(UrlChip::ServerError);
        t.refresh(&u);
        assert_eq!(paths(&t, &u), ["/a", "/b", "/boom", "/c", "/login"]);
        t.filter.toggle(UrlChip::Denied);
        t.filter.toggle(UrlChip::Ok);
        t.filter.toggle(UrlChip::New);
        t.refresh(&u);
        // /p2 and /p10 were found by job 1 first, so not new.
        assert_eq!(paths(&t, &u), ["/api.json", "/boom"]);
        assert!(t.filter.is_active());
    }

    #[test]
    fn grouping_folds_soft_404_clusters() {
        let u = urls();
        let mut t = UrlTable::new(ServiceId(1));
        t.grouped = true;
        t.refresh(&u);
        assert_eq!(
            paths(&t, &u),
            [
                "> 3 x Some(403)/Some(1234)",
                "/api.json",
                "/boom",
                "/login",
                "/p2",
                "/p10"
            ]
        );
        // Enter opens it; the selection stays on the group.
        assert!(t.toggle_group(0, &u));
        assert_eq!(
            paths(&t, &u)[..4],
            ["v 3 x Some(403)/Some(1234)", "  /a", "  /b", "  /c"]
        );
        assert_eq!(t.selected(), Some(0));
        t.select(2, &u);
        assert_eq!(t.enclosing_group(), Some(0));
        assert!(!t.toggle_group(2, &u), "a URL row is not a group");
        // Ungrouping keeps the selected URL.
        t.grouped = false;
        t.refresh(&u);
        assert_eq!(t.selected_url(&u).map(|x| x.id), Some(4));
    }

    #[test]
    fn sorts() {
        let u = urls();
        let mut t = UrlTable::new(ServiceId(1));
        let mut order = Vec::new();
        for s in [
            UrlSort::Status,
            UrlSort::Size,
            UrlSort::Path,
            UrlSort::Newest,
        ] {
            t.sort = s;
            t.refresh(&u);
            order.push(paths(&t, &u).join(" "));
        }
        assert_eq!(
            order,
            [
                "/api.json /p2 /p10 /login /a /b /c /boom",
                "/boom /login /api.json /p2 /p10 /a /b /c",
                "/a /api.json /b /boom /c /login /p2 /p10",
                "/a /api.json /b /boom /c /login /p2 /p10",
            ]
        );
        assert_eq!(UrlSort::Status.next(), UrlSort::Size);
        assert_eq!(UrlSort::Newest.next(), UrlSort::Status);
        assert_eq!(UrlSort::Words.next(), UrlSort::Status);
        t.sort = UrlSort::Type;
        t.refresh(&u);
        assert_eq!(paths(&t, &u)[0], "/api.json");
    }

    #[test]
    fn new_jumps_and_marks() {
        let u = urls();
        let mut t = UrlTable::new(ServiceId(1));
        t.refresh(&u);
        // Path order: /a /api.json /b /boom /c /login /p2 /p10; all but
        // /p2 and /p10 are new.
        t.select(5, &u);
        assert!(!t.jump_new(true, &u), "nothing new after /login");
        assert!(t.jump_new(false, &u));
        assert_eq!(t.selected(), Some(4));
        // Marks: a row, then a group (all members), then unmark.
        t.select(0, &u);
        assert_eq!(t.mark(&u), 1);
        assert_eq!(t.selected(), Some(1), "moved down");
        assert_eq!(t.targets(&u).iter().map(|x| x.id).collect::<Vec<_>>(), [3]);
        t.select(0, &u);
        t.mark(&u);
        assert!(t.marked.is_empty());
        t.grouped = true;
        t.refresh(&u);
        t.select(0, &u);
        assert_eq!(t.mark(&u), 3);
        t.select(0, &u);
        assert_eq!(t.mark(&u), 0, "a fully marked group unmarks");
        // Without marks a group's members are the targets.
        t.select(0, &u);
        assert_eq!(t.targets(&u).len(), 3);
        t.marked.insert(99);
        t.prune_marks(&u);
        assert!(t.marked.is_empty());
    }

    // ---- QA (L6): untrusted filter text and table operations ------------

    #[test]
    fn filter_numbers_at_the_edges() {
        // u64::MAX parses; one more is not a number and is searched as text.
        let q = UrlQuery::parse("size:>=18446744073709551615 words:18446744073709551616");
        assert_eq!(q.size, [NumCond::Ge(u64::MAX)]);
        assert_eq!(q.text, ["words:18446744073709551616"]);
        // Status classes are one digit only, and only for status.
        let q = UrlQuery::parse("status:9xx status:10xx status:!5XX");
        assert_eq!(
            q.status,
            [
                NumCond::Any(vec![(900, 999)]),
                NumCond::NoneOf(vec![(500, 599)])
            ]
        );
        assert_eq!(q.text, ["status:10xx"]);
        // Empty list items and bare operators are text, never a panic.
        for w in [
            "status:!",
            "status:,",
            "size:>",
            "size:<=",
            "lines:1,,2",
            "type:",
        ] {
            assert_eq!(UrlQuery::parse(w).text, [w.to_lowercase()], "{w}");
        }
        // A missing value only passes a negation.
        let mut u = url(1, "/x", 200, 10, 1, 1);
        u.length = None;
        assert!(UrlQuery::parse("size:!10").matches(&u));
        assert!(!UrlQuery::parse("size:<=10").matches(&u));
    }

    proptest::proptest! {
        #![proptest_config(proptest::prelude::ProptestConfig::with_cases(256))]

        /// Any filter text parses and matches without panicking, and a
        /// table driven by any sequence of operations keeps a valid
        /// selection and viewport.
        #[test]
        fn any_filter_and_operations_keep_the_table_sound(
            text in "(status|st|size|length|words|lines|type|[a-z]{0,3})?:?[!<>=,0-9xX/a-z\u{1b}\u{202e} ]{0,24}( [ -~]{0,12}){0,3}",
            ops in proptest::collection::vec(0u8..14, 0..40),
            rows in 0u16..30,
        ) {
            let u = urls();
            let q = UrlQuery::parse(&text);
            for x in &u {
                let _ = q.matches(x);
            }
            let mut t = UrlTable::new(ServiceId(1));
            t.filter.text = text;
            t.set_view_rows(rows);
            t.refresh(&u);
            for op in ops {
                match op {
                    0 => t.move_by(1, &u),
                    1 => t.move_by(-3, &u),
                    2 => t.page_by(i64::MAX, &u),
                    3 => t.page_by(i64::MIN, &u),
                    4 => { t.grouped = !t.grouped; t.refresh(&u); }
                    5 => { t.sort = t.sort.next(); t.refresh(&u); }
                    6 => { let _ = t.mark(&u); }
                    7 => { let _ = t.jump_new(true, &u); }
                    8 => { let _ = t.jump_new(false, &u); }
                    9 => { if let Some(i) = t.selected() { t.toggle_group(i, &u); } }
                    10 => t.scroll_by(i32::MAX),
                    11 => t.scroll_by(i32::MIN),
                    12 => { t.filter.toggle(UrlChip::Denied); t.refresh(&u); }
                    _ => t.select(usize::MAX, &u),
                }
                let n = t.rows().len();
                proptest::prop_assert!(t.selected().is_none_or(|s| s < n));
                proptest::prop_assert!(n == 0 || t.selected().is_some());
                proptest::prop_assert!(t.offset() <= n);
                proptest::prop_assert!(t.shown() <= u.len());
                let _ = t.targets(&u);
                let _ = t.enclosing_group();
            }
        }
    }
}
