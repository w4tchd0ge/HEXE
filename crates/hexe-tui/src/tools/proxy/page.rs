//! Traffic's **page** on the left bar (`docs/ux/proxy-history.md` §19;
//! bar slots, `docs/arch/semantic-tree.md` §8.2), one for Traffic › proxy
//! and Traffic › all:
//!
//! ```text
//!  ← Places                 back to the places
//!   all  proxy  sockets     the lens's views
//!
//!  Hosts              4     the hosts, most rows first; one is picked
//! ▸all                      at a time
//!  shop.localhost   112
//!  22 more…
//!
//!  Tags                     there once something is tagged (TAGS)
//! ▸pdf generator     3
//!  edit tags…              every tag: show, rename, delete
//!
//!  Status                   checks: any of them
//!  [ ] 2xx          132
//!  [x] 5xx            1
//!
//!  Marks
//!  [ ] ● marked       3
//!
//!  Hide                     the count is what the switch leaves out
//!  [x] assets        14
//! ```
//!
//! **The text is the one state** (§15): a row writes or removes a term of
//! the filter, so what is typed and what is ticked never disagree. Every
//! group is counted without its own terms ([`FacetCounts`]), so a number
//! says what picking that row shows. The counts come with the list's
//! facets, off the UI thread; until they land a row has no number, and a
//! capped pass writes `n+`.
//!
//! The page is not drawn under 100 columns, while the left bar is hidden
//! and after `← Places`: the context line's chips are the filters then.
//!
//! Every control is a node of the left bar's tree ([`entry`]) and its press
//! is that node's action; [`item`] draws. A host's name is text a target
//! wrote: cleaned, cut and marked so. Nothing here sends anything or
//! changes the scope.

use hexe_core::history::{FacetCounts, RowCount};
use hexe_core::tree::{
    ActionKind, ActionName, BarEdge, ContextName, NodeAction, NodeId, NodeKey, NodeSpec, NodeState,
    Role, SlotPos, TreeText,
};
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::Widget as _;

use super::actions::{FilterToggle, HistoryAction, HistoryColumn, StatusClass};
use super::api::HistoryApi;
use super::columns;
use super::filter::HistoryFilter;
use super::lens_list::{self, Fold};
use super::render::status_style;
use super::table::HistoryTable;
use crate::action::Action;
use crate::hit::{HitMap, HitTarget, LayoutNote};
use crate::keymap::Context;
use crate::menu::{Entry, Item};
use crate::shell::bars::{def, EntryDef, SidePage};
use crate::shell::context_line::{Crumb, QuickChip};
use crate::shell::lens::{Lens, LensView};
use crate::shell::levels::Level;
use crate::tags::TagCmd;
use crate::theme::Theme;
use crate::toast::ToastLevel;
use crate::tools::logger::actions::{LoggerCmd, SourceChip};
use crate::tools::tab::TabId;
use crate::tools::{AppRequest, Hint, RenderCx, ToolCx, HINT_FILTER};
use crate::tree::Node;
use crate::ui::roles::bar::{BarItem, Form, Size};
use crate::ui::roles::Part;

/// `← Places` and the view switch.
const HEAD: &str = "traffic-head";
/// The filter groups.
const FILTERS: &str = "traffic-filters";

/// The layout note the filters record: their area.
pub(crate) const NOTE: usize = 34;
/// The layout note whose height is how far the filters scroll.
const NOTE_BELOW: usize = 35;
/// Fewest cells under the list, beside the page, with request │ response
/// side by side (a terminal of 100 cells leaves 74).
pub(crate) const PAIR_FROM: u16 = 73;
/// Hosts listed while there is room.
const HOSTS: usize = 8;
/// Hosts always listed, whatever the room.
const HOSTS_MIN: usize = 3;
/// Tags listed; `n more…` opens the rest.
const TAGS: usize = 5;
/// Toast when a list has no row to tag.
pub(crate) const NOTHING_TO_TAG: &str = "Nothing to tag · select a request first";
/// Cells of a host's name kept in the tree and the menu.
const HOST_CELLS: u16 = 64;

/// The page's state (session only).
#[derive(Debug, Clone, Default)]
pub struct Page {
    /// `← Places` was pressed: the left bar shows the places until
    /// `traffic.page` (or Traffic is left and shown again).
    pub places: bool,
    /// The keys walk the page's rows.
    pub keys: bool,
    /// The page was drawn on the left bar in the last frame.
    pub on_rail: bool,
    /// Rows the filters had in the last frame (0: not drawn yet).
    pub rows: u16,
    /// The row the keys are on (by key: rows come and go with traffic).
    cursor: Option<NodeKey>,
    /// Where that row stood (group, row): the row there has the keys when
    /// the cursor's own is gone.
    cursor_at: (usize, usize),
    /// Lines scrolled off the top.
    scroll: u16,
    /// The most lines that can be, in the last frame.
    below: u16,
}

/// What the page reads of the view it stands beside.
pub(crate) struct Src<'a> {
    /// The view shown.
    pub view: LensView,
    /// Its tab (the owner of the layout note).
    pub tab: TabId,
    /// The page's state.
    pub page: &'a Page,
    /// The list; `None`: a view with filters of its own (sockets), where
    /// the page is the view switch alone.
    pub table: Option<&'a HistoryTable>,
    /// The tools offered as sources, in order (Traffic › all).
    pub sources: Vec<SourceChip>,
    /// The keys are on the page.
    pub keys: bool,
}

fn slot(s: &'static str) -> NodeKey {
    NodeKey::slot(s)
}

/// The key of a host's name, any case (FNV-1a): what
/// [`HistoryAction::Host`] carries.
pub(crate) fn host_key(host: &str) -> u64 {
    host.bytes().fold(0xcbf2_9ce4_8422_2325, |h, b| {
        (h ^ u64::from(b.to_ascii_lowercase())).wrapping_mul(0x0000_0100_0000_01b3)
    })
}

/// `112`, `12.5k`, `200000+`.
pub(crate) fn count_text(c: RowCount) -> String {
    let n = if c.n < 10_000 {
        c.n.to_string()
    } else {
        crate::ui::compact_count(c.n)
    };
    if c.more {
        format!("{n}+")
    } else {
        n
    }
}

/// How a row reads and is drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// One of a list, one picked (`▸`).
    Pick,
    /// A check, its label in this class's colour.
    Status(u16),
    /// A check of the marked rows (`●` before the label).
    Marked,
    /// A plain check.
    Check,
    /// Opens the rest of the hosts.
    More,
}

/// One row of a group.
#[derive(Debug, Clone)]
struct Row {
    key: NodeKey,
    label: String,
    /// A target wrote the label.
    untrusted: bool,
    count: Option<RowCount>,
    on: bool,
    kind: Kind,
    action: Action,
}

/// One group of rows under a heading.
#[derive(Debug, Clone)]
struct Group {
    key: &'static str,
    label: &'static str,
    total: Option<RowCount>,
    rows: Vec<Row>,
}

fn filter_row(
    key: &'static str,
    label: &str,
    kind: Kind,
    t: FilterToggle,
    f: &HistoryFilter,
    count: Option<RowCount>,
) -> Row {
    Row {
        key: slot(key),
        label: label.to_owned(),
        untrusted: false,
        count,
        on: f.is_on(t),
        kind,
        action: Action::History(HistoryAction::Filter(t)),
    }
}

/// The key of a host's row.
fn row_key(host: &str) -> NodeKey {
    NodeKey::Slot(format!("host-{:016x}", host_key(host)).into())
}

/// The hosts group: `all`, the biggest hosts, a picked host that is not
/// among them, and the way to the rest.
/// `exact`: the counts are of this filter; else the hosts stand without
/// numbers. `keep`: the row the keys are on, listed whatever its count.
fn hosts(
    f: &HistoryFilter,
    counts: Option<&FacetCounts>,
    exact: bool,
    room: usize,
    keep: Option<&NodeKey>,
) -> Group {
    let picked = f.hosts();
    let is_picked = |h: &str| picked.iter().any(|p| p.eq_ignore_ascii_case(h));
    let more = counts.is_some_and(|c| c.hosts_more);
    let row = |host: &str, n: Option<u64>| Row {
        key: row_key(host),
        label: crate::ui::ellipsize(&columns::clean(host), HOST_CELLS)
            .trim_end()
            .to_owned(),
        untrusted: true,
        count: n.filter(|_| exact).map(|n| RowCount { n, more }),
        on: is_picked(host),
        kind: Kind::Pick,
        action: Action::History(HistoryAction::Host(host_key(host))),
    };
    let mut rows = vec![Row {
        key: slot("all"),
        label: "all".to_owned(),
        untrusted: false,
        count: None,
        on: !f.narrows_hosts(),
        kind: Kind::Pick,
        action: Action::History(HistoryAction::AllHosts),
    }];
    let listed = counts.map_or(&[][..], |c| c.hosts.get(..room).unwrap_or(&c.hosts));
    rows.extend(listed.iter().map(|h| row(&h.host, Some(h.count))));
    // A picked host is never out of sight, listed or typed.
    let unlisted = |h: &&String| !listed.iter().any(|l| l.host.eq_ignore_ascii_case(h));
    let mut extra: Vec<&String> = picked.iter().filter(unlisted).take(HOSTS).collect();
    // Nor is the one the keys are on, when bigger hosts push it out.
    let rest = counts.map_or(&[][..], |c| c.hosts.get(listed.len()..).unwrap_or(&[]));
    let held = keep.and_then(|k| rest.iter().map(|h| &h.host).find(|h| row_key(h) == *k));
    if let Some(h) = held.filter(|h| !is_picked(h)) {
        extra.push(h);
    }
    rows.extend(
        extra
            .iter()
            .map(|h| row(h, counts.map(|c| c.host(h).unwrap_or(0)))),
    );
    let known = extra
        .iter()
        .filter(|h| counts.is_some_and(|c| c.host(h).is_some()))
        .count();
    let left = counts
        .map_or(0, |c| c.host_total)
        .saturating_sub((listed.len() + known) as u64);
    if left > 0 {
        rows.push(Row {
            key: slot("more"),
            label: if exact {
                format!("{} more…", count_text(RowCount { n: left, more }))
            } else {
                "more…".to_owned()
            },
            untrusted: false,
            count: None,
            on: false,
            kind: Kind::More,
            action: Action::History(HistoryAction::HostMenu),
        });
    }
    Group {
        key: "hosts",
        label: "Hosts",
        total: counts.filter(|_| exact).map(|c| RowCount {
            n: c.host_total,
            more,
        }),
        rows,
    }
}

/// The tags group: the most used, a picked one that is not among them, and
/// the way to all of them. `None` while nothing is tagged.
fn tags(f: &HistoryFilter, counts: Option<&FacetCounts>, exact: bool) -> Option<Group> {
    let counts = counts?;
    let picked = f.tags();
    let is_picked = |t: &str| {
        let same = |p: &String| hexe_core::tag::normalise(p).is_ok_and(|p| p == t);
        picked.iter().any(same)
    };
    let row = |tag: &str, n: Option<u64>| Row {
        key: tag_key(tag),
        label: crate::ui::ellipsize(&crate::ui::escape::escaped_text(tag), HOST_CELLS)
            .trim_end()
            .to_owned(),
        untrusted: true,
        count: n.filter(|_| exact).map(|n| RowCount { n, more: false }),
        on: is_picked(tag),
        kind: Kind::Pick,
        action: Action::Tag(TagCmd::Pick(tag.into())),
    };
    let listed = counts.tags.get(..TAGS).unwrap_or(&counts.tags);
    let mut rows: Vec<Row> = listed.iter().map(|t| row(&t.tag, Some(t.count))).collect();
    let unlisted = |p: &String| {
        let name = hexe_core::tag::normalise(p).ok()?;
        (!p.contains('*') && !listed.iter().any(|t| t.tag == name)).then_some(name)
    };
    let extra: Vec<String> = picked.iter().filter_map(unlisted).take(TAGS).collect();
    rows.extend(
        extra
            .iter()
            .map(|t| row(t, Some(counts.tag(t).unwrap_or(0)))),
    );
    if rows.is_empty() {
        return None;
    }
    let left = counts.tags.len().saturating_sub(listed.len());
    rows.push(Row {
        key: slot("tags-all"),
        label: if left > 0 {
            format!("{left} more…")
        } else {
            "edit tags…".to_owned()
        },
        untrusted: false,
        count: None,
        on: false,
        kind: Kind::More,
        action: Action::Tag(TagCmd::List),
    });
    Some(Group {
        key: "tags",
        label: "Tags",
        total: None,
        rows,
    })
}

/// The key of `tag`'s row in the Tags group.
pub(crate) fn tag_key(tag: &str) -> NodeKey {
    NodeKey::Slot(format!("tag-{:016x}", host_key(tag)).into())
}

/// The one tag action that is the list's: its row on the page. The others
/// are the app's, which a tool lets pass (false).
pub(crate) fn tag_command(
    cmd: &TagCmd,
    table: &mut HistoryTable,
    api: Option<&dyn HistoryApi>,
) -> bool {
    let TagCmd::Pick(tag) = cmd else {
        return false;
    };
    table.edit_filter(|f| f.pick_tag(tag), api);
    if table.filter.one_tag().is_some() {
        table.tag_picks += 1;
    }
    true
}

/// A page's row that is the app's to run (`edit tags…`): handed to it.
/// False: the view runs it itself.
pub(crate) fn for_the_app(action: &Action, cx: &mut ToolCx) -> bool {
    let apps = matches!(action, Action::Tag(c) if !matches!(c, TagCmd::Pick(_)));
    if apps {
        cx.request(AppRequest::Run(Box::new(action.clone())));
    }
    apps
}

/// The delete question's line about a row's tags; none without tags.
pub(crate) fn tags_lost(tags: &[String]) -> Option<String> {
    (!tags.is_empty()).then(|| format!("Its tags go with it: {}", crate::tags::brief(tags, 36)))
}

/// The groups after the hosts.
fn checks(src: &Src, f: &HistoryFilter, counts: Option<&FacetCounts>) -> Vec<Group> {
    let mut out = Vec::new();
    let status = |c: StatusClass| {
        let class = u8::try_from(c.range().start() / 100).unwrap_or(0);
        let count = counts.map(|k| RowCount {
            n: k.status_class(class),
            more: k.status_more,
        });
        let key = match c {
            StatusClass::Success => "2xx",
            StatusClass::Redirect => "3xx",
            StatusClass::ClientError => "4xx",
            StatusClass::ServerError => "5xx",
        };
        filter_row(
            key,
            key,
            Kind::Status(*c.range().start()),
            FilterToggle::Status(c),
            f,
            count,
        )
    };
    out.push(Group {
        key: "status",
        label: "Status",
        total: None,
        rows: [
            StatusClass::Success,
            StatusClass::Redirect,
            StatusClass::ClientError,
            StatusClass::ServerError,
        ]
        .map(status)
        .to_vec(),
    });
    if !src.sources.is_empty() {
        let on = f.sources();
        out.push(Group {
            key: "from",
            label: "From",
            total: None,
            rows: src
                .sources
                .iter()
                .map(|c| Row {
                    key: slot(c.label()),
                    label: c.label().to_owned(),
                    untrusted: false,
                    count: None,
                    on: on.contains(&c.source()),
                    kind: Kind::Check,
                    action: Action::Logger(LoggerCmd::Source(*c)),
                })
                .collect(),
        });
    }
    let marks = |n: fn(&FacetCounts) -> u64| {
        counts.map(|c| RowCount {
            n: n(c),
            more: c.marks_more,
        })
    };
    out.push(Group {
        key: "marks",
        label: "Marks",
        total: None,
        rows: vec![
            filter_row(
                "marked",
                "marked",
                Kind::Marked,
                FilterToggle::Marked,
                f,
                marks(|c| c.marked),
            ),
            filter_row(
                "noted",
                "with a note",
                Kind::Check,
                FilterToggle::Noted,
                f,
                marks(|c| c.noted),
            ),
        ],
    });
    let hidden = |n: fn(&FacetCounts) -> Option<RowCount>| counts.and_then(n);
    let mut hide = Vec::new();
    // B8: no hide list (Traffic › all, an empty `[proxy] history_hide`),
    // no switch.
    if !f.hide.is_empty() {
        hide.push(filter_row(
            "assets",
            "assets",
            Kind::Check,
            FilterToggle::HideList,
            f,
            hidden(|c| c.hidden_assets),
        ));
    }
    hide.push(filter_row(
        "static",
        "static",
        Kind::Check,
        FilterToggle::HideStatic,
        f,
        hidden(|c| c.hidden_static),
    ));
    hide.push(filter_row(
        "scope",
        "out of scope",
        Kind::Check,
        FilterToggle::InScope,
        f,
        hidden(|c| c.hidden_scope),
    ));
    out.push(Group {
        key: "hide",
        label: "Hide",
        total: None,
        rows: hide,
    });
    out
}

/// Every group, the hosts cut to what last frame's room leaves them.
fn groups(src: &Src) -> Vec<Group> {
    let Some(t) = src.table else {
        return Vec::new();
    };
    let f = &t.filter;
    let counts = t.facets().map(|f| &f.counts);
    // TRAFFICVIEW-7: another filter's numbers are no numbers.
    let exact = t.counts_exact();
    let mut checks = checks(src, f, counts.filter(|_| exact));
    if let Some(tags) = tags(f, counts, exact) {
        checks.insert(0, tags);
    }
    let room = if src.page.rows == 0 {
        HOSTS
    } else {
        // The other groups with their headings, and the hosts' heading,
        // `all` and `n more…`.
        let others: usize = checks.iter().map(|g| g.rows.len() + 1).sum();
        usize::from(src.page.rows)
            .saturating_sub(others + 3)
            .clamp(HOSTS_MIN, HOSTS)
    };
    let keep = src.page.cursor.as_ref().filter(|_| src.page.keys);
    let mut out = vec![hosts(f, counts, exact, room, keep)];
    out.extend(checks);
    out
}

/// One line of the filters, top to bottom.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LineOf {
    Blank,
    Head(usize),
    Row(usize, usize),
}

/// The lines of `groups` in `height` rows: a blank between two groups
/// while everything fits with them.
fn lines(groups: &[Group], height: u16) -> Vec<LineOf> {
    let full: usize = groups.iter().map(|g| g.rows.len() + 1).sum();
    let blanks = full + groups.len().saturating_sub(1) <= usize::from(height);
    let mut out = Vec::with_capacity(full + groups.len());
    for (g, group) in groups.iter().enumerate() {
        if g > 0 && blanks {
            out.push(LineOf::Blank);
        }
        out.push(LineOf::Head(g));
        out.extend((0..group.rows.len()).map(|r| LineOf::Row(g, r)));
    }
    out
}

/// The first line shown: `scroll`, never past the last full window.
fn first_line(lines: usize, scroll: u16, height: u16) -> usize {
    usize::from(scroll).min(lines.saturating_sub(usize::from(height)))
}

/// Which row the keys are on: the cursor's, else the picked host.
fn cursor(page: &Page, groups: &[Group]) -> Option<(usize, usize)> {
    let find = |want: &dyn Fn(&Row) -> bool| {
        groups
            .iter()
            .enumerate()
            .find_map(|(g, group)| group.rows.iter().position(want).map(|r| (g, r)))
    };
    page.cursor
        .as_ref()
        .and_then(|k| find(&|r: &Row| r.key == *k))
        .or_else(|| {
            // Its row is gone: the one in its place.
            let (g, r) = page.cursor.as_ref().map(|_| page.cursor_at)?;
            let last = groups.get(g)?.rows.len().checked_sub(1)?;
            Some((g, r.min(last)))
        })
        .or_else(|| find(&|r: &Row| r.kind == Kind::Pick && r.on))
        .or_else(|| find(&|_| true))
}

/// What a key on the page asks of the view.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Step {
    /// Not a key of the page.
    Pass,
    /// The page took it.
    Taken,
    /// Run this row's action.
    Run(Action),
}

/// The page's keys: the arrows walk the rows, Enter picks, Esc goes back
/// to the list. Call only while the keys are on the page.
pub(crate) fn key(src: &Src, action: &Action) -> (Step, Page) {
    let groups = groups(src);
    let flat: Vec<(usize, usize)> = groups
        .iter()
        .enumerate()
        .flat_map(|(g, group)| (0..group.rows.len()).map(move |r| (g, r)))
        .collect();
    let mut page = src.page.clone();
    let now = cursor(src.page, &groups);
    let at = now
        .and_then(|c| flat.iter().position(|f| *f == c))
        .unwrap_or(0);
    let last = flat.len().saturating_sub(1);
    let to = match action {
        Action::ScrollUp => at.saturating_sub(1),
        Action::ScrollDown => (at + 1).min(last),
        // A page is a group: its first row.
        Action::PageUp => flat
            .iter()
            .take(at)
            .rposition(|(_, r)| *r == 0)
            .unwrap_or(0),
        Action::PageDown => flat
            .iter()
            .skip(at + 1)
            .position(|(_, r)| *r == 0)
            .map_or(last, |i| at + 1 + i),
        Action::ScrollTop => 0,
        Action::ScrollBottom => last,
        Action::Confirm => {
            let run = now.and_then(|(g, r)| groups.get(g)?.rows.get(r));
            return match run {
                Some(row) => {
                    page.cursor = Some(row.key.clone());
                    page.cursor_at = now.unwrap_or_default();
                    (Step::Run(row.action.clone()), page)
                }
                None => (Step::Taken, page),
            };
        }
        Action::Cancel => {
            page.keys = false;
            return (Step::Taken, page);
        }
        _ => return (Step::Pass, page),
    };
    if let Some((g, r)) = flat.get(to).copied() {
        page.cursor = groups
            .get(g)
            .and_then(|group| group.rows.get(r))
            .map(|row| row.key.clone());
        page.cursor_at = (g, r);
        // Keep it in the window.
        let all = lines(&groups, page.rows);
        if let Some(line) = all.iter().position(|l| *l == LineOf::Row(g, r)) {
            let h = usize::from(page.rows.max(1));
            let first = first_line(all.len(), page.scroll, page.rows);
            // The group's heading comes along with its first row.
            let top = if r == 0 { line.saturating_sub(1) } else { line };
            let first = if top < first {
                top
            } else if line >= first + h {
                line + 1 - h
            } else {
                first
            };
            page.scroll = u16::try_from(first).unwrap_or(u16::MAX);
        }
    }
    (Step::Taken, page)
}

impl Page {
    /// `Tab` with the page drawn: page → `order` (the panes in reading
    /// order) → page. The pane to focus, or `None` when the step is not to
    /// or from the page.
    pub(crate) fn tab(&mut self, forward: bool, focus: usize, order: &[usize]) -> Option<usize> {
        let (first, last) = (*order.first()?, *order.last()?);
        if self.keys {
            self.keys = false;
            return Some(if forward { first } else { last });
        }
        let edge = if forward { last } else { first };
        if self.on_rail && focus == edge {
            self.keys = true;
            return Some(first);
        }
        None
    }

    /// Layout feedback: where the page was drawn in `hits` for `tab`, if it
    /// was. True when the next frame would differ.
    pub(crate) fn on_layout(&mut self, hits: &HitMap, tab: TabId) -> bool {
        let area = hits.notes_for(tab).find_map(|(slot, note)| match note {
            LayoutNote::Area(r) if slot == NOTE => Some(r),
            _ => None,
        });
        let before = (self.on_rail, self.rows);
        self.on_rail = area.is_some();
        self.rows = area.map_or(0, |a| a.height);
        let below = hits.notes_for(tab).find_map(|(slot, note)| match note {
            LayoutNote::Area(r) if slot == NOTE_BELOW => Some(r.height),
            _ => None,
        });
        self.below = below.unwrap_or(0);
        if !self.on_rail {
            self.keys = false;
        }
        before != (self.on_rail, self.rows)
    }
}

/// The hints while the keys are on the page.
pub(crate) const HINTS: &[Hint] = &[
    Hint::new(Action::Confirm, "pick"),
    Hint::new(Action::Cancel, "list").kept(),
    HINT_FILTER,
];

/// The chip that brings the page back after `← Places`, for the context
/// line; `None` while the page is up or the terminal has no room for it.
/// It never gives way: nothing else on the line brings the page back.
pub(crate) fn back_chip(page: &Page, level: Level) -> Option<QuickChip> {
    (page.places && level != Level::One).then(|| QuickChip {
        held: true,
        ..QuickChip::command("filters", Action::History(HistoryAction::Page))
    })
}

/// Runs the page's and the hosts' commands; false: not one of them.
pub(crate) fn command(
    h: HistoryAction,
    page: &mut Page,
    table: &mut HistoryTable,
    api: Option<&dyn HistoryApi>,
    cx: &mut ToolCx,
) -> bool {
    match h {
        HistoryAction::Places => {
            page.places = true;
            page.keys = false;
        }
        HistoryAction::Page => {
            if !page.places && !page.on_rail {
                cx.toast(
                    "Left bar needs 100 columns · use the filter line",
                    ToastLevel::Info,
                );
            }
            page.places = false;
            page.keys = true;
        }
        HistoryAction::PageScroll(down) => {
            let now = page.scroll.min(page.below);
            page.scroll = if down {
                now.saturating_add(1).min(page.below)
            } else {
                now.saturating_sub(1)
            };
        }
        HistoryAction::Host(key) => {
            let listed = table.facets().and_then(|f| {
                let mut hosts = f.counts.hosts.iter().map(|h| &h.host);
                hosts.find(|h| host_key(h) == key).cloned()
            });
            let host = listed.or_else(|| {
                let mut hosts = table.filter.hosts().into_iter();
                hosts.find(|h| host_key(h) == key)
            });
            if let Some(host) = host {
                table.edit_filter(|f| f.pick_host(&host), api);
            }
        }
        HistoryAction::AllHosts => {
            if table.filter.narrows_hosts() {
                table.edit_filter(HistoryFilter::clear_hosts, api);
            }
        }
        HistoryAction::HostMenu => {
            let entries = host_menu(table);
            cx.request(AppRequest::OpenMenu(entries));
        }
        _ => return false,
    }
    true
}

/// The menu of hosts: every host, the way to type one, then each with its
/// rows (the biggest first; a letter jumps to the next that starts so).
fn host_menu(table: &HistoryTable) -> Vec<Entry> {
    let f = &table.filter;
    let picked = f.hosts();
    let exact = table.counts_exact();
    let mut v: Vec<Entry> = vec![
        Item::new(Action::History(HistoryAction::AllHosts))
            .label("All hosts")
            .checked(!f.narrows_hosts())
            .into(),
        Item::new(Action::Search).label("Type host:…").into(),
    ];
    let Some(c) = table.facets().map(|f| &f.counts) else {
        return v;
    };
    if !c.hosts.is_empty() {
        v.push(Entry::Separator);
    }
    v.extend(c.hosts.iter().map(|h| {
        let n = count_text(RowCount {
            n: h.count,
            more: c.hosts_more,
        });
        let name = crate::ui::ellipsize(&columns::clean(&h.host), HOST_CELLS);
        let name = name.trim_end();
        let label = if exact {
            format!("{name} · {n}")
        } else {
            name.to_owned()
        };
        Item::new(Action::History(HistoryAction::Host(host_key(&h.host))))
            .label(label)
            .checked(picked.iter().any(|p| p.eq_ignore_ascii_case(&h.host)))
            .into()
    }));
    v
}

/// What the page asks of the left bar.
/// (`filters`: the view has filters for it, else the head alone).
pub(crate) fn side_page(filters: bool) -> SidePage {
    const ENTRIES: [EntryDef; 2] = [
        def(HEAD, BarEdge::Left, SlotPos::Start, 10),
        def(FILTERS, BarEdge::Left, SlotPos::Mid, 10),
    ];
    SidePage {
        entries: ENTRIES
            .into_iter()
            .filter(|e| filters || e.id == HEAD)
            .collect(),
    }
}

// ---- the tree ---------------------------------------------------------------

/// The left bar's entry `id` as a node (keyed `id`), its actions resolved
/// into `resolve`.
pub(crate) fn entry(
    src: &Src,
    id: &str,
    at: NodeId,
    resolve: &mut Vec<(NodeId, ActionName, Action)>,
) -> Option<NodeSpec> {
    let mut act = |id: NodeId, action: &Action, kind: ActionKind| {
        let name = action.id();
        resolve.push((id, ActionName::new(name), action.clone()));
        NodeAction::new(name, action.title(), kind).agent(crate::shell::tree::exposure(action))
    };
    match id {
        HEAD => {
            let back = slot("places");
            let back_id = at.child(&back);
            let views = slot("views");
            let views_id = at.child(&views);
            let mut list = NodeSpec::new(views, Role::TabList, TreeText::hexe("Traffic views"));
            for v in Lens::Traffic.views() {
                let key = slot(v.label());
                let nid = views_id.child(&key);
                let mut tab = NodeSpec::new(key, Role::Tab, TreeText::hexe(v.label())).action(act(
                    nid,
                    &v.action(),
                    ActionKind::Primary,
                ));
                if *v == src.view {
                    tab = tab.state(NodeState::SELECTED);
                }
                list = list.child(tab);
            }
            Some(
                NodeSpec::new(slot(HEAD), Role::Group, TreeText::hexe("Traffic"))
                    .child(
                        NodeSpec::new(back, Role::Button, TreeText::hexe("Places")).action(act(
                            back_id,
                            &Action::History(HistoryAction::Places),
                            ActionKind::Primary,
                        )),
                    )
                    .child(list),
            )
        }
        FILTERS => {
            let groups = groups(src);
            let focus = src.keys.then(|| cursor(src.page, &groups)).flatten();
            let list_id = at.child(&slot("groups"));
            let mut list = NodeSpec::new(slot("groups"), Role::Group, TreeText::hexe("Filters"))
                .context(ContextName::new(Context::List.name()));
            for down in [true, false] {
                list = list.action(act(
                    list_id,
                    &Action::History(HistoryAction::PageScroll(down)),
                    ActionKind::Navigation,
                ));
            }
            for (g, group) in groups.iter().enumerate() {
                let gid = list_id.child(&slot(group.key));
                let role = if matches!(group.key, "hosts" | "tags") {
                    Role::List
                } else {
                    Role::Group
                };
                let mut spec = NodeSpec::new(slot(group.key), role, TreeText::hexe(group.label));
                if let Some(n) = group.total {
                    spec = spec.value(TreeText::hexe(count_text(n)));
                }
                for (r, row) in group.rows.iter().enumerate() {
                    let nid = gid.child(&row.key);
                    let mut state = NodeState::FOCUSABLE;
                    if focus == Some((g, r)) {
                        state |= NodeState::FOCUSED;
                    }
                    let label = if row.untrusted {
                        TreeText::target(row.label.clone())
                    } else {
                        TreeText::hexe(row.label.clone())
                    };
                    let count = row.count.map(count_text);
                    let mut n = match row.kind {
                        Kind::Pick => {
                            if row.on {
                                state |= NodeState::SELECTED;
                            }
                            let n = NodeSpec::new(row.key.clone(), Role::ListItem, label);
                            match count {
                                Some(c) => n.value(TreeText::hexe(c)),
                                None => n,
                            }
                        }
                        Kind::More => NodeSpec::new(row.key.clone(), Role::Button, label),
                        Kind::Status(_) | Kind::Marked | Kind::Check => {
                            let n = NodeSpec::new(row.key.clone(), Role::CheckBox, label)
                                .value(TreeText::hexe(if row.on { "on" } else { "off" }));
                            match count {
                                Some(c) => n.description(TreeText::hexe(format!("{c} rows"))),
                                None => n,
                            }
                        }
                    };
                    n = n
                        .state(state)
                        .action(act(nid, &row.action, ActionKind::Primary));
                    spec = spec.child(n);
                }
                list = list.child(spec);
            }
            Some(
                NodeSpec::new(
                    slot(FILTERS),
                    Role::Region,
                    TreeText::hexe("Traffic filters"),
                )
                .context(ContextName::new(Context::History.name()))
                .child(list),
            )
        }
        _ => None,
    }
}

// ---- drawing ----------------------------------------------------------------

/// `left` cut to leave `right` flush right on a line `width` cells wide.
fn two_ends(left: Vec<Span<'static>>, right: Span<'static>, width: u16) -> Line<'static> {
    let fill = Style {
        bg: right.style.bg,
        ..Style::default()
    };
    crate::ui::two_ends(left, vec![right], width, fill)
}

/// How the left bar's entry `id` draws, from its `node` of the bar's tree.
pub(crate) fn item<'a>(
    src: Src<'a>,
    id: &str,
    node: &'a Node,
    view: &'a crate::dispatch::View,
    cx: &'a RenderCx<'a>,
) -> Option<BarItem<'a>> {
    let form = match id {
        HEAD => Form::draw(Size::Rows(2), 0, move |rect, buf, hits| {
            draw_head(node, view, rect, buf, hits, cx.theme);
        }),
        FILTERS => Form::draw(Size::Fill { min: 4 }, 0, move |rect, buf, hits| {
            draw_filters(&src, node, view, rect, buf, hits, cx);
        }),
        _ => return None,
    };
    Some(BarItem {
        id: node.id,
        forms: vec![form],
    })
}

/// `← Places`, then the view switch.
fn draw_head(
    node: &Node,
    view: &crate::dispatch::View,
    rect: Rect,
    buf: &mut Buffer,
    hits: &mut HitMap,
    theme: &Theme,
) {
    let tree = view.tree();
    let row = Rect { height: 1, ..rect };
    crate::shell::rail::back_line(theme).render(row, buf);
    if let Some(back) = tree.get(node.id.child(&slot("places"))) {
        let spot = Rect {
            width: rect.width.min(10),
            ..row
        };
        let gesture = crate::dispatch::gesture(back, view.actions(), false);
        hits.place_node(spot, back.id, Part::Body, gesture);
    }
    let Some(tabs) = tree.get(node.id.child(&slot("views"))) else {
        return;
    };
    if rect.height < 2 {
        return;
    }
    let mut x = rect.x;
    for tab in tree.children(tabs) {
        let text = format!(" {} ", tab.label.text);
        let w = crate::ui::width(&text);
        if x.saturating_add(w) > rect.right() {
            break;
        }
        let style = if tab.state.contains(NodeState::SELECTED) {
            theme.active_subtab()
        } else {
            theme.muted()
        };
        let r = Rect::new(x, rect.y + 1, w, 1);
        Line::from(Span::styled(text, style)).render(r, buf);
        let press = view
            .actions()
            .of_kind(tab, ActionKind::Primary)
            .map(|a| HitTarget::Button(Box::new(a.clone())));
        hits.place_node(r, tab.id, Part::Body, press);
        x = x.saturating_add(w);
    }
}

fn draw_filters(
    src: &Src,
    node: &Node,
    view: &crate::dispatch::View,
    area: Rect,
    buf: &mut Buffer,
    hits: &mut HitMap,
    cx: &RenderCx,
) {
    if area.is_empty() {
        return;
    }
    hits.note(src.tab, NOTE, LayoutNote::Area(area));
    let theme = cx.theme;
    let tree = view.tree();
    let Some(list) = tree.get(node.id.child(&slot("groups"))) else {
        return;
    };
    hits.place_node(area, list.id, Part::Body, None);
    view.actions().wheel(tree, list, hits);
    let groups = groups(src);
    let all = lines(&groups, area.height);
    let below = u16::try_from(all.len().saturating_sub(usize::from(area.height)));
    let below = Rect::new(0, 0, 1, below.unwrap_or(u16::MAX));
    hits.note(src.tab, NOTE_BELOW, LayoutNote::Area(below));
    let first = first_line(all.len(), src.page.scroll, area.height);
    for (y, line) in (area.y..area.bottom()).zip(all.iter().skip(first)) {
        let r = Rect {
            y,
            height: 1,
            ..area
        };
        match *line {
            LineOf::Blank => {}
            LineOf::Head(g) => {
                let Some(group) = groups.get(g) else { continue };
                let total = group.total.map(count_text).unwrap_or_default();
                two_ends(
                    vec![
                        Span::raw(" "),
                        Span::styled(group.label, theme.muted().add_modifier(Modifier::BOLD)),
                    ],
                    Span::styled(format!("{total} "), theme.muted()),
                    r.width,
                )
                .render(r, buf);
            }
            LineOf::Row(g, k) => {
                let Some((group, row)) = groups.get(g).and_then(|g| Some((g, g.rows.get(k)?)))
                else {
                    continue;
                };
                let nid = list.id.child(&slot(group.key)).child(&row.key);
                let n = tree.get(nid);
                let keys = cx.show_focus && n.is_some_and(|n| n.state.contains(NodeState::FOCUSED));
                row_line(row, keys, r.width, theme).render(r, buf);
                if let Some(n) = n {
                    let gesture = crate::dispatch::gesture(n, view.actions(), false);
                    hits.place_node(r, nid, Part::Body, gesture);
                }
            }
        }
    }
    let height = u64::from(area.height);
    if all.len() as u64 > height {
        // More lines than rows: where the window is, in the last column.
        let x = area.right().saturating_sub(1);
        let thumb =
            crate::ui::kit::scrollbar::thumb(area.height, all.len() as u64, height, first as u64);
        if let Some(th) = thumb {
            for k in th.pos..th.pos.saturating_add(th.len).min(area.height) {
                if let Some(cell) = buf.cell_mut((x, area.y + k)) {
                    cell.set_symbol(theme.glyphs.glyph(crate::shell::glyphs::Glyph::ScrollThumb));
                    cell.set_style(Style::default().fg(theme.text_muted));
                }
            }
        }
    }
}

/// One row, `width` cells wide; `keys`: the keys are on it (the selection
/// band). A row that would show nothing is muted before the click.
fn row_line(row: &Row, keys: bool, width: u16, theme: &Theme) -> Line<'static> {
    let base = if keys {
        theme.selected()
    } else {
        Style::default().fg(theme.text)
    };
    let tint = |c| theme.tint(base, c, keys);
    let muted = tint(if keys {
        theme.selection_fg
    } else {
        theme.text_muted
    });
    let zero = !row.on && row.count.is_some_and(|c| c.n == 0 && !c.more);
    let text = if zero { muted } else { base };
    let check = Span::styled(if row.on { " [x] " } else { " [ ] " }, text);
    let left = match row.kind {
        Kind::Pick => {
            let marker = if keys {
                tint(theme.accent).add_modifier(Modifier::BOLD)
            } else {
                muted
            };
            let label = if row.on {
                base.add_modifier(Modifier::BOLD)
            } else {
                text
            };
            vec![
                Span::styled(if row.on { "▸" } else { " " }, marker),
                Span::styled(row.label.clone(), label),
            ]
        }
        Kind::More => vec![
            Span::styled(" ", base),
            Span::styled(row.label.clone(), muted),
        ],
        Kind::Check => vec![check, Span::styled(row.label.clone(), text)],
        Kind::Status(code) => {
            let colour = status_style(Some(code), theme).fg.unwrap_or(theme.text);
            let label = if zero { muted } else { tint(colour) };
            vec![check, Span::styled(row.label.clone(), label)]
        }
        Kind::Marked => {
            let dot = theme.highlight(hexe_core::history::Highlight::Red);
            vec![
                check,
                Span::styled("● ", if zero { muted } else { tint(dot) }),
                Span::styled(row.label.clone(), text),
            ]
        }
    };
    let count = row.count.map(count_text).unwrap_or_default();
    two_ends(left, Span::styled(format!("{count} "), muted), width)
}

/// The page has a row for this toggle (its chip leaves the context line).
pub(crate) fn has(t: FilterToggle) -> bool {
    match t {
        FilterToggle::Status(_)
        | FilterToggle::HideList
        | FilterToggle::HideStatic
        | FilterToggle::InScope
        | FilterToggle::Marked
        | FilterToggle::Noted => true,
        FilterToggle::HasParams
        | FilterToggle::MimeNext
        | FilterToggle::Since
        | FilterToggle::Last
        | FilterToggle::Clear
        | FilterToggle::Reset => false,
    }
}

/// The rows a chip's toggle is about, where there are any. While the
/// numbers of a new filter are on their way: blanks as wide as the old
/// one, so the chips beside it stay where they are.
pub(crate) fn chip_rows(t: FilterToggle, table: &HistoryTable) -> Option<String> {
    let n = chip_count(t, table.facets().map(|f| &f.counts))?;
    Some(if table.counts_exact() {
        n
    } else {
        " ".repeat(n.chars().count())
    })
}

/// The words of the exchange's header as chips on the list's line, where
/// the pair under the list has no header of its own; the note word is the
/// selected row's comment once there is one. They give way first.
pub(crate) fn word_chips(table: &HistoryTable) -> Vec<QuickChip> {
    let tags = table.selected_row().map(|r| r.tags.as_slice());
    let words = crate::tools::peek::exchange_words(tags.unwrap_or_default());
    let note = table
        .selected_row()
        .and_then(|r| r.comment.as_deref())
        .map(columns::note_line)
        .filter(|c| !c.is_empty());
    let chip = |(i, w): (usize, crate::shell::exchange_line::Word)| QuickChip {
        command: true,
        group: i == 0,
        ..QuickChip::filter(w.text(note.as_deref()), false, w.action)
    };
    words.into_iter().enumerate().map(chip).collect()
}

/// The context line's crumbs: the folded columns and `4 hosts ▾`. With the
/// page beside the list its Hosts group says the host.
///
/// The second value is how many of them are kept to the last
/// ([`crate::shell::context_line::ContextLine::crumbs_held`]): the hosts,
/// whose menu has no other control there.
pub(crate) fn line_crumbs(table: &HistoryTable, folds: &[Fold], page: bool) -> (Vec<Crumb>, usize) {
    let shown: Vec<Fold> = folds
        .iter()
        .filter(|f| !page || f.col != HistoryColumn::Host)
        .cloned()
        .collect();
    let hosts = (!page).then(|| hosts_crumb(table)).flatten();
    let held = usize::from(hosts.is_some());
    let all = hosts.into_iter().chain(lens_list::crumbs(&shown)).collect();
    (all, held)
}

/// The filter chips' counts on the context line, where no page is drawn:
/// `5xx 1`, only for rows there are.
fn chip_count(t: FilterToggle, counts: Option<&FacetCounts>) -> Option<String> {
    let c = counts?;
    let count = match t {
        FilterToggle::Status(s) => RowCount {
            n: c.status_class(u8::try_from(s.range().start() / 100).ok()?),
            more: c.status_more,
        },
        FilterToggle::HideList => c.hidden_assets?,
        FilterToggle::HideStatic => c.hidden_static?,
        FilterToggle::InScope => c.hidden_scope?,
        FilterToggle::Marked => RowCount {
            n: c.marked,
            more: c.marks_more,
        },
        FilterToggle::Noted => RowCount {
            n: c.noted,
            more: c.marks_more,
        },
        _ => return None,
    };
    (count.n > 0 || count.more).then(|| count_text(count))
}

/// `4 hosts ▾` on the context line, where no page is drawn: opens the menu
/// of hosts. `None` with one host at most and none picked.
fn hosts_crumb(table: &HistoryTable) -> Option<Crumb> {
    let c = &table.facets()?.counts;
    if c.host_total < 2 {
        return None;
    }
    let n = count_text(RowCount {
        n: c.host_total,
        more: c.hosts_more,
    });
    Some(Crumb {
        text: if table.counts_exact() {
            format!("{n} hosts ▾")
        } else {
            "hosts ▾".to_owned()
        },
        action: Some(Action::History(HistoryAction::HostMenu)),
    })
}
