//! The Map lens's node card (U9, `docs/ux/map.md` §7–§9, G9–G13; EG5,
//! `docs/ux/entity-graph.md` P1–P6): the view state over the world read
//! API's [`EntityCard`].
//!
//! The card is asked for off the UI thread (`EngineHandle::graph()
//! .entity_card`, one bounded call; a newer request aborts the one in
//! flight) and lands as an `EngineNotice::Entity`. Landing turns it into a [`Shown`]: display
//! lines with every text value escaped and cut **once**, so a frame only
//! draws (rule 4: nothing aggregated in render). The last card stays on
//! screen while a new one loads (its body dims, `Loading…` on its first
//! row); a stale answer is dropped by its request id. The last
//! [`CACHE`] cards are kept by key; any invalidation (history, assets,
//! findings, scope) clears the cache and asks the standing node again.
//!
//! **Keyed by node.** Every action row carries what it runs at (an
//! orchestrate row its asset host and service), and `Enter` on a row runs
//! only while the card on screen is the standing node's (never a stale
//! card's rows): a selection change or a rebuild never retargets one.
//!
//! **Live (P6).** A world change (`EngineNotice::GraphChanged`, gated by a
//! [`RefreshGate`]) or a store change asks the standing node again *live*:
//! the card on screen stays undimmed, the answer is parked and applied
//! between frames, at most twice a second and never during a gesture;
//! surviving lines keep their order and the selected one its screen row
//! ([`crate::tools::live::merge`]); new lines carry `+` until the next key
//! or click (or 8 s) and an off-screen one counts in the `N new ↓` badge.
//!
//! **Drill-in.** A node in the tree re-centres the tree (its selection
//! follows); any other node (param, cookie, JWT, credential, session)
//! grows a breadcrumb trail (depth [`MAX_TRAIL`]) with back and forward,
//! the saved row per depth restored. Moving the tree's selection resets it.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Arc;

use hexe_core::assets::hosts_line::NameKind;
use hexe_core::findings::{FindingId, Severity};
use std::time::Instant;

use hexe_core::graph::view::{
    CanaryFact, CookieRow, EditPart, ElsewhereRow, EntityCard, EntityFact, EntityNode, EntityRef,
    EntityRow, EntitySection, EntitySectionKind, MethodRow, NameFact, ParamRow, ScopeState,
    StorageRow, TechFact, ViewKind,
};
use hexe_core::graph::{
    CardRow, CardValue, Change, Count, FactKind, FactValue, NodeId, Pivot, PivotAction, SectionKind,
};

use crate::tools::live::{self, Gesture, RefreshGate};
use hexe_core::history::{HistoryId, HistoryRecord};

use crate::engine::RequestId;
use crate::entity_edit::GraphEditCmd;
use crate::tools::peek::Peek;
use crate::tools::proxy::columns;
use crate::ui::roles::message::Pane;

/// Cards kept by key (`map.md` §12).
pub const CACHE: usize = 32;
/// Deepest breadcrumb trail (`map.md` §8).
pub const MAX_TRAIL: usize = 32;
/// Rows the preview needs under the sections (rule + 6, `map.md` §7.5).
pub const PREVIEW_MIN: u16 = 7;
/// The sections' share of the card body when a preview shows (percent).
pub const SECTIONS_PCT: u16 = 35;
/// Their share in the card opened over the body under 100 cells (§7.5).
pub const SECTIONS_PCT_OPENED: u16 = 60;
/// Fewest section rows under a preview (MAP-E2).
pub const SECTIONS_MIN: u16 = 3;
/// Most values revealed in one session (QA-2253; older ones mask again).
pub const MAX_REVEALED: usize = 4_096;
/// Longest error text the card's error state shows (chars, escaped).
pub const ERROR_CHARS: usize = 160;
/// The mask of a secret value (`••• (32)`).
pub const MASK: &str = "•••";
/// Most lines an unfolded import shows under its row (MAP-03).
pub const UNFOLD_LINES: usize = 4;
/// The card width the scroll reserve of an unfolded import assumes until
/// a frame has recorded the real one (cells).
const UNFOLD_MIN_COLS: u16 = 40;
/// The note of a selected request a live update would have dropped from
/// the newest sample: it stays while selected (QA-EG5-6).
pub const PINNED_NOTE: &str = "kept while selected";
/// An unfolded import whose file recorded no command (MAP-03).
pub const NO_COMMAND: &str = "no command recorded in this file";

/// The lines an unfolded import row shows under it (MAP-03, CONV-05):
/// its whole command (`more`, already escaped) wrapped to `cols` cells,
/// at most [`UNFOLD_LINES`] (the last one cut with `…`), or
/// [`NO_COMMAND`].
pub fn unfold_lines(more: Option<&str>, cols: u16) -> Vec<String> {
    let cols = cols.max(1);
    let Some(text) = more.filter(|m| !m.is_empty()) else {
        return vec![columns::fit(NO_COMMAND, cols)];
    };
    let max = usize::from(cols);
    let mut out: Vec<String> = Vec::new();
    let mut cur = String::new();
    let mut w = 0usize;
    // Breaks between words; a word wider than the pane breaks between
    // characters (never inside a wide glyph's cells).
    for word in text.split_inclusive(' ') {
        let ww = columns::cells(word.trim_end());
        if w + ww > max && !cur.is_empty() {
            out.push(cur.trim_end().to_owned());
            cur.clear();
            w = 0;
        }
        for c in word.chars() {
            let cw = columns::cells(c.encode_utf8(&mut [0; 4]));
            if w + cw > max && c != ' ' && !cur.is_empty() {
                out.push(cur.trim_end().to_owned());
                cur.clear();
                w = 0;
            }
            cur.push(c);
            w += cw;
        }
    }
    let cur = cur.trim_end();
    if !cur.is_empty() {
        out.push(cur.to_owned());
    }
    if out.len() > UNFOLD_LINES {
        // The last shown line ends in `…` (never glued to the next one).
        out.truncate(UNFOLD_LINES);
        if let Some(last) = out.last_mut() {
            while !last.is_empty() && columns::cells(last) + 1 > max {
                last.pop();
            }
            let kept = last.trim_end().len();
            last.truncate(kept);
            last.push('…');
        }
    }
    out
}

/// A card row's hit-target id: the shown card's generation in the high 32
/// bits, the line in the low 32 (QA-2250). A click recorded against one
/// card can never select or run a line of another card that landed since
/// the frame was drawn.
pub fn row_hit(gen: u32, line: usize) -> u64 {
    (u64::from(gen) << 32) | u64::from(u32::try_from(line).unwrap_or(u32::MAX))
}

/// The (generation, line) a [`row_hit`] id names.
pub fn row_of_hit(row: u64) -> (u32, usize) {
    let gen = u32::try_from(row >> 32).unwrap_or(u32::MAX);
    let line = usize::try_from(row & u64::from(u32::MAX)).unwrap_or(usize::MAX);
    (gen, line)
}

/// How a display segment draws.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    /// `text`.
    Text,
    /// `text` bold.
    Bold,
    /// `text_muted`.
    Muted,
    /// `warn`.
    Warn,
    /// `text_disabled`.
    Disabled,
    /// A param or cookie name (the editor's `name` role).
    Name,
    /// A param or cookie value (the editor's `string` role).
    Value,
    /// A severity badge.
    Sev(Severity),
    /// An HTTP status (its class colour).
    Status(u16),
}

/// One piece of a row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Seg {
    /// Escaped text.
    pub text: String,
    /// How it draws.
    pub role: Role,
    /// It gives way first when the row is short (a finding's title, so its
    /// `F-n  evidence #id` label stays).
    pub flex: bool,
}

impl Seg {
    fn new(text: impl Into<String>, role: Role) -> Self {
        Self {
            text: text.into(),
            role,
            flex: false,
        }
    }

    fn flex(text: impl Into<String>, role: Role) -> Self {
        Self {
            flex: true,
            ..Self::new(text, role)
        }
    }
}

/// A row that shows secret values masked (QA-2253): the segments with the
/// values in the clear, drawn instead once the user reveals `id` (for the
/// session, `map.reveal_value` or a click on the row's note).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mask {
    /// What the reveal is remembered by (the card's node and the row).
    pub id: String,
    /// The row's segments with the values shown.
    pub shown: Vec<Seg>,
}

/// What `Enter` (or a click) on a row does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Act {
    /// Re-centre the Map on this node.
    Drill {
        /// The node (a world entity, or an old node the world never holds).
        node: EntityRef,
        /// Its title (escaped), for the trail.
        title: String,
    },
    /// Preview it; `Enter` opens the exchange.
    Request(HistoryId),
    /// Open the finding in the Findings lens.
    Finding(FindingId),
    /// Run this pivot through its ordinary path.
    Run(Box<Pivot>),
    /// Runs nothing: toasts why.
    Disabled(String),
    /// These requests in Traffic (`map.show_in_traffic`).
    Traffic,
    /// `+N more` of the Requests section (in Traffic).
    MoreRequests,
    /// `+N more` of the Findings section (the Findings lens).
    MoreFindings,
    /// The discovered-URL table.
    Urls,
    /// A job, by its id: `Enter` opens that job in Jobs, selected with
    /// its output shown (playtest F4).
    Job(i64),
    /// An import: `Enter` unfolds its whole command under it (MAP-03).
    Import,
    /// A canary seen here, by its id (EG5 P4): `Enter` opens the Canary
    /// tab (it cannot select a hit by endpoint, so only the tab opens).
    Canary(String),
    /// The `Tags` / `Note` row (EG5b, spec P5b): opens its dialog on the
    /// card's entity.
    Edit(crate::entity_edit::GraphEditCmd),
    /// A name of the service's TLS certificate (playtest I2, I3): `Enter`
    /// opens the row's menu (copy the hosts-file line, the command that
    /// adds it, the name).
    CertName {
        /// The name as the certificate has it: **unescaped** (it is what
        /// is checked and copied, never drawn).
        name: String,
        /// What it is (only a host name goes into a hosts-file line).
        kind: NameKind,
    },
    /// The row under the certificate names when there are more than the
    /// card lists at first (QA-2914): `+N more` shows every name, `show
    /// fewer` (when `open`) folds them again.
    Names {
        /// Every name is listed.
        open: bool,
    },
}

/// The row that folds an opened list of certificate names again.
pub const NAMES_FEWER: &str = "show fewer";

/// The muted note of an empty `Tags` / `Note` row while it is selected
/// (spec P5b).
pub const EDIT_HINT: &str = "click to edit";

/// Hosts with at least this many requests and no tags bring the tags live
/// tip (EG5b, `entity-graph.md` §9).
pub const BUSY_HOST_REQUESTS: u64 = 5;

/// One display line of the card.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Line {
    /// A section rule `─ Title N · crumb ─`.
    Rule {
        /// The title.
        title: &'static str,
        /// The bounded count (`4`, `500+`).
        count: Option<String>,
        /// A muted crumb (`POST`: the folded method column).
        crumb: Option<String>,
        /// Next: the rule carries `{target.run_action} run ▸`.
        run_hint: bool,
    },
    /// A fact (not selectable).
    Fact {
        /// The 12-cell label.
        label: &'static str,
        /// The escaped value.
        value: String,
        /// Drawn `warn`.
        warn: bool,
        /// Drawn `text_muted` (tags, a quiet note; EG5).
        muted: bool,
    },
    /// A TLS issue (playtest I2; not selectable): the label column, the
    /// severity word in its colour, what the tool said.
    Issue {
        /// How bad it is.
        severity: Severity,
        /// The escaped text.
        text: String,
    },
    /// A selectable row.
    Row {
        /// Its pieces, left to right.
        segs: Vec<Seg>,
        /// What it does.
        act: Act,
        /// The action whose live chord runs exactly this row (the muted
        /// right-aligned note, `map.md` §7.3).
        key: Option<crate::action::Action>,
        /// A muted second line under it while selected (an import's
        /// command).
        more: Option<String>,
        /// Its values are masked until revealed (QA-2253).
        mask: Option<Box<Mask>>,
        /// A muted right-aligned note of its own (`+2 elsewhere`, EG5 P3),
        /// drawn when no key or reveal note takes the place.
        tail: Option<String>,
    },
}

impl Line {
    /// True for a row the selection can stand on.
    pub fn selectable(&self) -> bool {
        matches!(self, Line::Row { .. })
    }

    /// The row's action.
    pub fn act(&self) -> Option<&Act> {
        match self {
            Line::Row { act, .. } => Some(act),
            _ => None,
        }
    }

    /// The row's mask, if it shows a secret value.
    pub fn mask(&self) -> Option<&Mask> {
        match self {
            Line::Row { mask, .. } => mask.as_deref(),
            _ => None,
        }
    }
}

/// A landed card, ready to draw.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Shown {
    /// What it was asked for.
    pub key: EntityRef,
    /// Its lines.
    pub lines: Vec<Line>,
    /// Each line's stable key (P6: a live refresh follows lines by it).
    pub keys: Vec<String>,
    /// The requests it lists (oldest first: the newest is last).
    pub requests: Vec<HistoryId>,
    /// The line of the Next section's rule, if any (`region:card next`).
    pub next_at: Option<usize>,
    /// The line of the Facts section's rule, if any (`region:card facts`).
    pub facts_at: Option<usize>,
    /// The world was still reading history: its counts are lower bounds.
    pub building: bool,
    /// The entity carries a tag (EG5b: `entity has tag`).
    pub tagged: bool,
    /// A host with [`BUSY_HOST_REQUESTS`] or more requests and no tags
    /// (EG5b: the tags live tip).
    pub untagged_busy_host: bool,
    /// Why an edit of its tags or note would be refused now (EG5b review:
    /// the menu's `Edit` rows are disabled with it).
    pub edit_block: Option<hexe_core::graph::view::EditBlock>,
    /// Every certificate name is listed (the `+N more` row was opened,
    /// QA-2914).
    pub names_open: bool,
    /// The certificate names past the first
    /// [`hexe_core::graph::CARD_CERT_NAMES`] while the list is folded:
    /// the lines `+N more` stands for, in order.
    pub names_folded: Vec<Line>,
    /// Its empty `Tags` row took no line (MAP-E2): the action row's
    /// `Tag…` is the way in.
    pub tag_way: bool,
    /// Its empty `Note` row took no line (MAP-E2): the action row's
    /// `Note…` is the way in.
    pub note_way: bool,
}

impl Shown {
    /// The same card with its lines in the order of `keys` (each a key of
    /// [`Self::keys`]; an unknown one is skipped); the section marks are
    /// found again.
    pub fn reordered(&self, keys: &[String]) -> Shown {
        let at: HashMap<&str, usize> = self
            .keys
            .iter()
            .enumerate()
            .map(|(i, k)| (k.as_str(), i))
            .collect();
        let mut lines = Vec::with_capacity(keys.len());
        let mut out_keys = Vec::with_capacity(keys.len());
        for k in keys {
            if let Some(line) = at.get(k.as_str()).and_then(|i| self.lines.get(*i)) {
                lines.push(line.clone());
                out_keys.push(k.clone());
            }
        }
        let rule_at = |want: &str| {
            lines
                .iter()
                .position(|l| matches!(l, Line::Rule { title, .. } if *title == want))
        };
        Shown {
            key: self.key.clone(),
            next_at: self.next_at.and_then(|_| rule_at("Next")),
            facts_at: self.facts_at.and_then(|_| rule_at("Facts")),
            requests: self.requests.clone(),
            building: self.building,
            tagged: self.tagged,
            untagged_busy_host: self.untagged_busy_host,
            edit_block: self.edit_block,
            names_open: self.names_open,
            names_folded: self.names_folded.clone(),
            tag_way: self.tag_way,
            note_way: self.note_way,
            keys: out_keys,
            lines,
        }
    }

    /// The same card with every certificate name listed (`open`) or the
    /// list folded to its first rows again (QA-2914); the keys and the
    /// section marks are found again.
    pub fn with_names(&self, open: bool) -> Shown {
        // The whole list first: the fold row out, the folded names back
        // where it stood.
        let mut whole = Vec::with_capacity(self.lines.len() + self.names_folded.len());
        for l in &self.lines {
            if matches!(l.act(), Some(Act::Names { .. })) {
                whole.extend(self.names_folded.iter().cloned());
            } else {
                whole.push(l.clone());
            }
        }
        let (lines, names_folded) = fold_names(whole, open);
        let rule_at = |want: &str| {
            lines
                .iter()
                .position(|l| matches!(l, Line::Rule { title, .. } if *title == want))
        };
        Shown {
            key: self.key.clone(),
            next_at: self.next_at.and_then(|_| rule_at("Next")),
            facts_at: self.facts_at.and_then(|_| rule_at("Facts")),
            requests: self.requests.clone(),
            building: self.building,
            tagged: self.tagged,
            untagged_busy_host: self.untagged_busy_host,
            edit_block: self.edit_block,
            names_open: open,
            names_folded,
            tag_way: self.tag_way,
            note_way: self.note_way,
            keys: line_keys(&lines),
            lines,
        }
    }

    /// The line the selection starts on: an endpoint's newest request (so
    /// the preview shows it, mock 9), else the first selectable line.
    pub fn first_selection(&self) -> Option<usize> {
        if let Some(newest) = self.requests.last() {
            if let Some(i) = self
                .lines
                .iter()
                .position(|l| l.act() == Some(&Act::Request(*newest)))
            {
                return Some(i);
            }
        }
        // EG5b: the `Tags` / `Note` rows are where you go to edit, never
        // where a card starts (Enter on the first row opens what it did).
        self.lines
            .iter()
            .position(|l| l.selectable() && !matches!(l.act(), Some(Act::Edit(_))))
            .or_else(|| self.lines.iter().position(Line::selectable))
    }
}

/// What the tree knows that the card shows as is (`map.md` §7.4: the tree's
/// `Req` is exact, the card never recounts it).
#[derive(Debug, Clone, Default)]
pub struct LandCx {
    /// The node is a tree row (host, service, path).
    pub tree_node: bool,
    /// The tree's exact request count for the node.
    pub requests: Option<u64>,
    /// A host card's services: port → (requests, badge).
    pub services: HashMap<u16, (Option<u64>, Option<Severity>)>,
    /// A host's traffic-only services as the tree synthesised them from
    /// its traffic (port, scheme), listed next to the scanned ones
    /// (QA-2263, QA-2273).
    pub traffic_services: Vec<(u16, String)>,
    /// Canary labels by id, read from the Canary tab's snapshot when the
    /// card landed (the world keeps only the id; P4).
    pub canary_labels: HashMap<String, String>,
    /// The tree row is a folder: a path never requested itself, with
    /// requests below it (QA-EG5-5).
    pub folder: bool,
    /// The user opened this card's certificate names (`+N more`): a
    /// re-read keeps every name listed (QA-2914).
    pub names_open: bool,
}

/// `193 B`, `1.2 kB`.
fn size_text(n: u64) -> String {
    columns::size(n)
}

/// A bounded count; while the world still reads history an exact one is a
/// lower bound too (`12+`, P6 rule 8).
fn count_text(c: Count, building: bool) -> String {
    match c {
        Count::Exact(n) if building => format!("{n}+"),
        c => c.label(),
    }
}

fn sev_word(s: Severity) -> &'static str {
    super::surface_render::badge(s)
}

/// A store-half card as the world API's card ([`EntityCard`]): the same
/// sections, rows wrapped, no world facts (tests). Its empty title keeps
/// the tree's.
#[cfg(test)]
pub fn wrap_old(card: &hexe_core::graph::Card) -> EntityCard {
    EntityCard {
        entity: EntityRef::from_node(card.node.clone()),
        title: String::new(),
        kind: ViewKind::Virtual,
        place: None,
        sections: card
            .sections
            .iter()
            .cloned()
            .map(EntitySection::from_base)
            .collect(),
        building: false,
        edit_block: None,
    }
}

/// The old section kind of `k` (`Facts` stands in for a new kind, which
/// none of the old row rules look at).
fn base_kind(k: EntitySectionKind) -> SectionKind {
    match k {
        EntitySectionKind::Base(k) => k,
        _ => SectionKind::Facts,
    }
}

/// Folds the certificate names of `lines` (every name a line, no fold
/// row): with more than [`hexe_core::graph::CARD_CERT_NAMES`] of them the
/// rest is taken out and a `+N more` row stands for it, or with `open`
/// every name stays and a [`NAMES_FEWER`] row follows the last. Returns
/// the lines and the names taken out (QA-2914: a name that can be copied
/// can be seen).
fn fold_names(lines: Vec<Line>, open: bool) -> (Vec<Line>, Vec<Line>) {
    let cap = hexe_core::graph::CARD_CERT_NAMES;
    let is_name = |l: &Line| matches!(l.act(), Some(Act::CertName { .. }));
    let total = lines.iter().filter(|l| is_name(l)).count();
    if total <= cap {
        return (lines, Vec::new());
    }
    let fold_row = |text: String, open: bool| Line::Row {
        segs: vec![Seg::new(text, Role::Muted)],
        act: Act::Names { open },
        key: None,
        more: None,
        mask: None,
        tail: None,
    };
    let mut out = Vec::with_capacity(lines.len() + 1);
    let mut folded = Vec::new();
    let mut seen = 0;
    for l in lines {
        if !is_name(&l) {
            out.push(l);
            continue;
        }
        seen += 1;
        if open || seen <= cap {
            out.push(l);
        } else {
            folded.push(l);
        }
        if seen == total {
            out.push(if open {
                fold_row(NAMES_FEWER.to_owned(), true)
            } else {
                fold_row(format!("+{} more", total - cap), false)
            });
        }
    }
    (out, folded)
}

/// Turns `card` into display lines (escaped once, here).
pub fn build(card: &EntityCard, cx: &LandCx) -> Shown {
    let mut lines = Vec::new();
    let mut requests = Vec::new();
    let mut next_at = None;
    let mut facts_at = None;
    let building = card.building;
    let editable = card.editable();
    // Why an edit of the tags or the note is refused now, if it is.
    let blocked = |part: EditPart| card.edit_block.and_then(|b| b.blocks(part));
    let sections = arrange(card, cx);
    let is_requests = |s: &EntitySection| s.kind == EntitySectionKind::Base(SectionKind::Requests);
    // EG5 §10 must-fix 1: the Requests rule, its `+N more` and the Traffic
    // row all count from the one answer that lists the rows.
    let req_total = sections
        .iter()
        .find(|s| is_requests(s))
        .and_then(|s| requests_count(s.total, cx));
    // A Methods row's status: the newest listed request of that method
    // (P2 mock: `GET  1 request  200`).
    let mut method_status: HashMap<String, (i64, Option<u16>)> = HashMap::new();
    let mut methods_known: Option<HashSet<&str>> = None;
    for s in &sections {
        for r in &s.rows {
            match r {
                EntityRow::Base(CardRow::Request {
                    id, method, status, ..
                }) => {
                    let e = method_status
                        .entry(method.clone())
                        .or_insert((id.0, *status));
                    if id.0 >= e.0 {
                        *e = (id.0, *status);
                    }
                }
                EntityRow::Method(m) => {
                    methods_known
                        .get_or_insert_with(HashSet::new)
                        .insert(m.method.as_str());
                }
                _ => {}
            }
        }
    }
    for s in &sections {
        let total = if is_requests(s) { req_total } else { s.total };
        let kind = base_kind(s.kind);
        let base = matches!(s.kind, EntitySectionKind::Base(_));
        let mut count = total.map(|c| count_text(c, building));
        let mut crumb = None;
        // The method column folds when every request of the set has one
        // method (`Requests 4 · POST`, §7.2): an endpoint's own, a path
        // with one method, or a list with nothing hidden; the rows shown
        // alone never decide it (QA-EG5-6: `get` is not `GET`).
        let mut fold_method = false;
        if base && kind == SectionKind::Requests {
            let methods: Vec<&str> = s
                .rows
                .iter()
                .filter_map(|r| match r {
                    EntityRow::Base(CardRow::Request { method, .. }) => Some(method.as_str()),
                    _ => None,
                })
                .collect();
            let all_shown = total.is_none_or(|t| t.value() <= s.rows.len())
                && !matches!(total, Some(Count::AtLeast(_)));
            if let Some(first) = methods.first().copied() {
                let one = methods.len() > 1 && methods.iter().all(|m| *m == first);
                let whole = card.kind == ViewKind::Endpoint
                    || methods_known
                        .as_ref()
                        .map_or(all_shown, |k| k.len() == 1 && k.contains(first));
                if one && whole {
                    fold_method = true;
                    crumb = Some(clean(first));
                }
            }
        }
        let facts = base && kind == SectionKind::Facts;
        let next = base && kind == SectionKind::Next;
        if facts || next {
            count = None;
        }
        if next {
            next_at = Some(lines.len());
        }
        if facts {
            facts_at = Some(lines.len());
        }
        lines.push(Line::Rule {
            title: s.kind.title(),
            count,
            crumb,
            run_hint: next
                && s.rows.iter().any(|r| {
                    matches!(r, EntityRow::Base(CardRow::Next(p)) if matches!(p.action, PivotAction::Orchestrate(_)))
                }),
        });
        // Params and cookies align their values (mock 9: `sku     A-1001`).
        let name_w = s
            .rows
            .iter()
            .filter_map(|r| match r {
                EntityRow::Base(
                    CardRow::Param { name, .. }
                    | CardRow::Cookie { name, .. }
                    | CardRow::Value { name, .. },
                ) => Some(columns::cells(&clean(name))),
                EntityRow::Param(p) => Some(columns::cells(&clean(&p.name))),
                EntityRow::Cookie(c) => Some(columns::cells(&clean(&c.name))),
                EntityRow::Storage(st) => Some(columns::cells(&clean(&st.key))),
                _ => None,
            })
            .max()
            .unwrap_or(0)
            .min(16);
        let lead_w = s
            .rows
            .iter()
            .filter_map(|r| match r {
                EntityRow::Param(p) => Some(columns::cells(&clean(&p.location))),
                EntityRow::Method(m) => Some(columns::cells(&clean(&m.method))),
                EntityRow::Storage(st) => Some(columns::cells(st.area)),
                _ => None,
            })
            .max()
            .unwrap_or(0)
            .min(16);
        // Requests align their columns (P2 mock: `#14  GET  200`).
        let (id_w, method_w) = s
            .rows
            .iter()
            .filter_map(|r| match r {
                EntityRow::Base(CardRow::Request { id, method, .. }) => Some((
                    columns::cells(&format!("#{}", id.0)),
                    columns::cells(&clean(method)),
                )),
                _ => None,
            })
            .fold((0, 0), |(a, b), (x, y)| (a.max(x), b.max(y)));
        // Methods rows align their request counts.
        let count_w = s
            .rows
            .iter()
            .filter_map(|r| match r {
                EntityRow::Method(MethodRow {
                    requests: Some(n), ..
                }) => Some(columns::cells(&plural(*n, "request", "requests"))),
                _ => None,
            })
            .max()
            .unwrap_or(0);
        let w = Widths {
            name: name_w,
            lead: lead_w,
            id: id_w,
            method: method_w.min(16),
            count: count_w,
        };
        for r in &s.rows {
            match r {
                EntityRow::Base(b) => {
                    if let CardRow::Request { id, .. } = b {
                        requests.push(*id);
                    }
                    lines.push(row_line(
                        &card.entity,
                        kind,
                        b,
                        fold_method,
                        w,
                        cx,
                        (building, req_total),
                    ));
                }
                // QA-EG5-5: a folder (no requests of its own) is not a path
                // past the per-method cap.
                EntityRow::Fact(EntityFact::NotTracked(why))
                    if cx.folder && why.starts_with("not tracked per method") =>
                {
                    lines.push(folder_fact(req_total, building));
                }
                // EG5b: an editable entity's Tags and Note are buttons.
                EntityRow::Fact(f @ EntityFact::Tags(_)) if editable => {
                    lines.extend(edit_row(
                        fact_lines(f, card.kind),
                        GraphEditCmd::TagAdd,
                        blocked(EditPart::Tags),
                    ));
                }
                EntityRow::Fact(EntityFact::Note { bytes: 0, .. }) if editable => {
                    lines.extend(edit_row(
                        vec![fact_line("Note", String::new())],
                        GraphEditCmd::NoteEdit,
                        blocked(EditPart::Note),
                    ));
                }
                EntityRow::Fact(f @ EntityFact::Note { .. }) if editable => {
                    lines.extend(edit_row(
                        fact_lines(f, card.kind),
                        GraphEditCmd::NoteEdit,
                        blocked(EditPart::Note),
                    ));
                }
                EntityRow::Fact(f) => lines.extend(fact_lines(f, card.kind)),
                other => lines.push(world_row(card, other, w, cx, &method_status)),
            }
        }
        let hidden = total.map_or(0, |t| t.value().saturating_sub(s.rows.len()));
        if hidden > 0 {
            // QA-2265: one honest form: an exact remainder is `+N more`; past
            // a bound (the rule says `500+`) it is `more…`, never `+475+`.
            let exact = !matches!(total, Some(Count::AtLeast(_)));
            let more = if exact {
                format!("+{hidden} more")
            } else {
                "more…".to_owned()
            };
            let (act, key) = match (base, kind) {
                (true, SectionKind::Requests) if cx.tree_node => (
                    Act::MoreRequests,
                    Some(crate::action::Action::Target(
                        super::actions::TargetCmd::MapShowInTraffic,
                    )),
                ),
                (true, SectionKind::Findings) => (Act::MoreFindings, None),
                _ => (Act::Disabled(format!("{more} · filter to narrow")), None),
            };
            lines.push(Line::Row {
                segs: vec![Seg::new(more, Role::Muted)],
                act,
                key,
                more: None,
                mask: None,
                tail: None,
            });
        }
    }
    // QA-2263: never an empty card.
    if lines.is_empty() {
        lines.push(fact_line(
            FactKind::Source.label(),
            "nothing recorded here yet".to_owned(),
        ));
    }
    // QA-2914: the names past the twelfth fold under `+N more`, which
    // opens them (the section holds every name).
    let (lines, names_folded) = fold_names(lines, cx.names_open);
    let keys = line_keys(&lines);
    let tagged = card
        .facts()
        .any(|f| matches!(f, EntityFact::Tags(t) if !t.is_empty()));
    let seen = card
        .facts()
        .find_map(|f| match f {
            EntityFact::Seen { count, .. } => Some(*count),
            _ => None,
        })
        .unwrap_or(0);
    let requests_seen = cx.requests.filter(|_| cx.tree_node).unwrap_or(0).max(seen);
    // Only the tree's own card: a drilled-in card has no action row.
    let trim: fn(Shown) -> Shown = if cx.tree_node { trim } else { |s| s };
    trim(Shown {
        key: card.entity.clone(),
        lines,
        keys,
        requests,
        next_at,
        facts_at,
        building,
        tagged,
        untagged_busy_host: editable
            && card.kind == ViewKind::Host
            && !tagged
            && requests_seen >= BUSY_HOST_REQUESTS,
        edit_block: card.edit_block,
        names_open: cx.names_open,
        names_folded,
        tag_way: false,
        note_way: false,
    })
}

/// The key of the line that stands for the rows of a tool that is not
/// installed (MAP-E2).
pub const INSTALL_KEY: &str = "install-";

/// The card without what the Map's action row already offers (MAP-E2,
/// `map.md` §31.5): the Next rows that repeat it (Recast, Ritual, Traffic,
/// the insertion points) go; the rows of a tool that is not installed
/// become one line (`install nxc, ffuf for 5 more actions here`); an empty
/// `Tags` or `Note` row takes no line (the action row's `Tag…` and
/// `Note…` are the way in, with the row's menu and the palette); a Next
/// rule with nothing under it goes too.
fn trim(shown: Shown) -> Shown {
    let mut lines = Vec::with_capacity(shown.lines.len());
    let mut keys = Vec::with_capacity(shown.keys.len());
    let mut section = "";
    // (tool, rows) of the tools that are not installed, in order.
    let mut missing: Vec<(String, usize)> = Vec::new();
    let (mut tag_way, mut note_way) = (false, false);
    for (line, line_key) in shown.lines.iter().zip(shown.keys.iter()) {
        if let Line::Rule { title, .. } = line {
            section = title;
        }
        let drop = match line {
            Line::Row { segs, act, key, .. } => {
                let text: String = segs.iter().map(|sg| sg.text.as_str()).collect();
                let text = text.trim();
                if section == "Next" {
                    let tool = match act {
                        Act::Disabled(why) if why.contains("not installed") => why
                            .strip_prefix("needs ")
                            .and_then(|r| r.split_whitespace().next()),
                        _ => None,
                    };
                    if let Some(tool) = tool {
                        match missing.iter_mut().find(|(t, _)| t == tool) {
                            Some(m) => m.1 += 1,
                            None => missing.push((tool.to_owned(), 1)),
                        }
                    }
                    tool.is_some()
                        || matches!(act, Act::Traffic)
                        || matches!(
                            key,
                            Some(
                                crate::action::Action::SendToRecast
                                    | crate::action::Action::SendToRitual
                                    | crate::action::Action::Target(
                                        crate::action::TargetCmd::MapShowInTraffic
                                    )
                            )
                        )
                        || matches!(
                            act,
                            Act::Run(p) if matches!(
                                p.action,
                                hexe_core::graph::PivotAction::RevealInsertion(_)
                                    // QA-3084: a found path's `request it ·
                                    // send to Recast` is the row's `→ Recast`.
                                    | hexe_core::graph::PivotAction::SendUrlToRecast { .. }
                            )
                        )
                } else if section == "Facts" && matches!(text, "Tags" | "Note") {
                    tag_way |= text == "Tags";
                    note_way |= text == "Note";
                    true
                } else {
                    false
                }
            }
            _ => false,
        };
        if !drop {
            lines.push(line.clone());
            keys.push(line_key.clone());
        }
    }
    let is_rule = |l: &Line, want: Option<&str>| match l {
        Line::Rule { title, .. } => want.is_none_or(|w| *title == w),
        _ => false,
    };
    if let Some(next) = lines.iter().position(|l| is_rule(l, Some("Next"))) {
        // The end of the Next section: the next rule, or the card's end.
        let mut at = lines
            .iter()
            .skip(next + 1)
            .position(|l| is_rule(l, None))
            .map_or(lines.len(), |i| next + 1 + i);
        if !missing.is_empty() {
            // One line for every tool that is not installed.
            let n: usize = missing.iter().map(|(_, n)| n).sum();
            let tools: Vec<&str> = missing.iter().map(|(t, _)| t.as_str()).collect();
            let what = if n == 1 { "action" } else { "actions" };
            lines.insert(
                at,
                Line::Fact {
                    label: "",
                    value: format!("install {} for {n} more {what} here", tools.join(", ")),
                    warn: false,
                    muted: true,
                },
            );
            keys.insert(at, format!("{INSTALL_KEY}tools"));
            at += 1;
        }
        // A Next rule with nothing under it goes too.
        if at == next + 1 {
            lines.remove(next);
            keys.remove(next);
        }
    }
    let rule_at = |want: &str| {
        lines
            .iter()
            .position(|l| matches!(l, Line::Rule { title, .. } if *title == want))
    };
    Shown {
        next_at: rule_at("Next"),
        facts_at: rule_at("Facts"),
        lines,
        keys,
        tag_way,
        note_way,
        ..shown
    }
}

/// `lines` (a `Tags` or `Note` fact) with its first line turned into the
/// row that opens `cmd`'s dialog (EG5b); a continuation line stays a fact.
/// The label keeps the fact column (`▸ ` + 11 cells = ` ` + 12). When an
/// edit is refused now (`blocked`: `tags unavailable`, `saved by a newer
/// HEXE`) the row says so instead of `click to edit`, always (QA-EG5b-1,
/// QA-EG5b-3); a click still tries and toasts the whole reason.
fn edit_row(lines: Vec<Line>, cmd: GraphEditCmd, blocked: Option<&'static str>) -> Vec<Line> {
    lines
        .into_iter()
        .enumerate()
        .map(|(i, l)| match (i, l) {
            (
                0,
                Line::Fact {
                    label,
                    value,
                    muted,
                    ..
                },
            ) => {
                let empty = value.is_empty();
                Line::Row {
                    segs: vec![
                        Seg::new(format!("{label:<11}"), Role::Muted),
                        Seg::new(value, if muted { Role::Muted } else { Role::Text }),
                    ],
                    act: Act::Edit(cmd),
                    key: None,
                    more: None,
                    mask: None,
                    tail: match blocked {
                        Some(why) => Some(why.to_owned()),
                        None => empty.then(|| EDIT_HINT.to_owned()),
                    },
                }
            }
            (_, l) => l,
        })
        .collect()
}

fn usize_of(n: u64) -> usize {
    usize::try_from(n).unwrap_or(usize::MAX)
}

/// The Requests count a card shows: the answer's own total (the query that
/// listed the rows, EG5 §10 must-fix 1). The tree's exact `Req` only
/// replaces a bound it reaches (`500+` while the tree knows 612), never an
/// exact answer, so a live answer is never overruled by an older tree.
fn requests_count(total: Option<Count>, cx: &LandCx) -> Option<Count> {
    let tree = cx
        .requests
        .filter(|_| cx.tree_node)
        .map(|n| Count::Exact(usize_of(n)));
    match (total, tree) {
        (Some(Count::AtLeast(b)), Some(Count::Exact(n))) if n >= b => Some(Count::Exact(n)),
        (None, t) => t,
        (t, _) => t,
    }
}

/// A folder's Facts row (QA-EG5-5): it was never requested itself; the
/// requests are below it.
fn folder_fact(below: Option<Count>, building: bool) -> Line {
    let value = match below {
        Some(c) => {
            let noun = if c == Count::Exact(1) && !building {
                "request"
            } else {
                "requests"
            };
            format!(
                "not requested itself · {} {noun} below",
                count_text(c, building)
            )
        }
        None => "not requested itself".to_owned(),
    };
    Line::Fact {
        label: "Folder",
        value,
        warn: false,
        muted: true,
    }
}

/// Column widths of a section's aligned rows.
#[derive(Debug, Clone, Copy)]
struct Widths {
    /// Param and cookie names.
    name: usize,
    /// A param's location, a method.
    lead: usize,
    /// A request's `#id`.
    id: usize,
    /// A request's method.
    method: usize,
    /// A Methods row's `N requests`.
    count: usize,
}

/// The card's sections in the order the spec gives them: a traffic-only
/// host's `Services N` from the tree after its facts (QA-2263, `map.md`
/// §7.2) when the engine had no scanned ones; the world's facts placed
/// among the old ones (P1, P4, P5); an endpoint's `Canary` after its
/// `Params` (P4 "after Params/Values and before Findings").
fn arrange(card: &EntityCard, cx: &LandCx) -> Vec<EntitySection> {
    let mut out: Vec<EntitySection> = card.sections.clone();
    // EG5b (spec P5b): an editable entity always shows its `Tags` and
    // `Note` rows, empty ones as the way in (`click to edit`).
    if card.editable() {
        let facts = EntitySectionKind::Base(SectionKind::Facts);
        if !out.iter().any(|s| s.kind == facts) {
            out.insert(0, EntitySection::new(facts, Vec::new(), None));
        }
        if let Some(s) = out.iter_mut().find(|s| s.kind == facts) {
            let has = |f: fn(&EntityFact) -> bool| {
                s.rows
                    .iter()
                    .any(|r| matches!(r, EntityRow::Fact(x) if f(x)))
            };
            let tags = has(|f| matches!(f, EntityFact::Tags(_)));
            let note = has(|f| matches!(f, EntityFact::Note { .. }));
            if !tags {
                s.rows.push(EntityRow::Fact(EntityFact::Tags(Vec::new())));
            }
            if !note {
                s.rows.push(EntityRow::Fact(EntityFact::Note {
                    text: String::new(),
                    bytes: 0,
                }));
            }
        }
    }
    for s in &mut out {
        if s.kind == EntitySectionKind::Base(SectionKind::Facts) {
            order_facts(&mut s.rows);
        }
    }
    let is = |s: &EntitySection, k: SectionKind| s.kind == EntitySectionKind::Base(k);
    // P4: the endpoint's Canary sits after its Params (before Findings).
    if let Some(c) = out.iter().position(|s| s.kind == EntitySectionKind::Canary) {
        if card.kind == ViewKind::Endpoint {
            let canary = out.remove(c);
            let at = match out.iter().position(|s| is(s, SectionKind::Params)) {
                Some(p) => p + 1,
                None => out
                    .iter()
                    .position(|s| is(s, SectionKind::Findings) || is(s, SectionKind::Next))
                    .unwrap_or(out.len()),
            };
            out.insert(at.min(out.len()), canary);
        }
    }
    let host = match card.entity.to_node() {
        Some(NodeId::Host(h)) => h,
        _ => return out,
    };
    if cx.traffic_services.is_empty() {
        return out;
    }
    let row_of = |port: u16, name: &str| {
        EntityRow::Base(CardRow::Node {
            node: NodeId::Service {
                host: host.clone(),
                port,
            },
            label: format!("{port}  {name}"),
            detail: "not scanned".to_owned(),
            note: None,
        })
    };
    if let Some(i) = out.iter().position(|s| is(s, SectionKind::Services)) {
        // QA-2273: a host with an import kept only the imported services
        // on its card; the traffic-only siblings the tree lists stay.
        let sec = &mut out[i];
        let listed: Vec<u16> = sec
            .rows
            .iter()
            .filter_map(|r| match r {
                EntityRow::Base(CardRow::Node {
                    node: NodeId::Service { port, .. },
                    ..
                }) => Some(*port),
                _ => None,
            })
            .collect();
        let mut added = 0usize;
        for (port, name) in &cx.traffic_services {
            if listed.contains(port) {
                continue;
            }
            sec.rows.push(row_of(*port, name));
            added += 1;
        }
        if added > 0 {
            sec.total = sec.total.map(|t| match t {
                Count::Exact(n) => Count::Exact(n + added),
                Count::AtLeast(n) => Count::AtLeast(n + added),
            });
        }
        return out;
    }
    // QA-2263: a traffic-only host lists the services the tree
    // synthesised from its traffic.
    let rows: Vec<EntityRow> = cx
        .traffic_services
        .iter()
        .map(|(port, name)| row_of(*port, name))
        .collect();
    let n = rows.len();
    let services = EntitySection::new(
        EntitySectionKind::Base(SectionKind::Services),
        rows,
        Some(Count::Exact(n)),
    );
    let at = out
        .iter()
        .position(|s| is(s, SectionKind::Facts))
        .map_or(0, |i| i + 1);
    out.insert(at, services);
    out
}

/// Where a fact sits in `Facts` (stable within a rank): who it is
/// (address, names, the join), the user's tags and note, the old card's
/// facts in their order (Product, OS, …), then where it came from (Tech,
/// Seen, Sources, Scope, Canary; P4's table).
fn fact_rank(r: &EntityRow) -> u8 {
    match r {
        EntityRow::Fact(f) => match f {
            EntityFact::Address(_) => 0,
            EntityFact::Names(_) => 1,
            EntityFact::Joined { .. } => 2,
            EntityFact::NotTracked(_) => 3,
            EntityFact::Tags(_) => 4,
            EntityFact::Note { .. } => 5,
            EntityFact::Tech(_) => 20,
            EntityFact::Seen { .. } => 21,
            EntityFact::Sources(_) => 22,
            EntityFact::Scope { .. } => 23,
            EntityFact::CanaryEndpoints(_) => 24,
            EntityFact::Truncated => 25,
        },
        _ => 10,
    }
}

/// Orders a Facts section ([`fact_rank`]); an unseen endpoint's own
/// `unseen · ffuf 403` is dropped when the old `Source` fact says it.
fn order_facts(rows: &mut Vec<EntityRow>) {
    let has_source = rows.iter().any(|r| {
        matches!(
            r,
            EntityRow::Base(CardRow::Fact {
                kind: FactKind::Source,
                ..
            })
        )
    });
    if has_source {
        rows.retain(
            |r| !matches!(r, EntityRow::Fact(EntityFact::NotTracked(w)) if w.starts_with("unseen")),
        );
    }
    rows.sort_by_key(fact_rank);
}

/// Most cells an untrusted item shows (P4: 48, then `…`).
const ITEM_CELLS: u16 = 48;
/// Most items of a list fact before `+N more` (P4).
const ITEMS: usize = 3;
/// Most names a host's `Names` lists before `+N more`.
const NAME_ROWS: usize = 6;
/// Most lines of a note (P5: then `…`).
const NOTE_LINES: usize = 3;

/// Escaped and cut to [`ITEM_CELLS`].
fn item(s: &str) -> String {
    escaped_cut(s, usize::from(ITEM_CELLS))
}

/// A plain fact line.
fn fact_line(label: &'static str, value: String) -> Line {
    Line::Fact {
        label,
        value,
        warn: false,
        muted: false,
    }
}

/// `a · b · c +2`: at most [`ITEMS`] escaped items.
fn items(v: &[String]) -> String {
    let mut out: Vec<String> = v.iter().take(ITEMS).map(|s| item(s)).collect();
    if v.len() > ITEMS {
        out.push(format!("+{}", v.len() - ITEMS));
    }
    out.join(" · ")
}

fn plural(n: u64, one: &str, many: &str) -> String {
    if n == 1 {
        format!("{n} {one}")
    } else {
        format!("{n} {many}")
    }
}

/// One world fact as display lines (P1, P4, P5): a label column, items on
/// their own rows with a hanging indent, every value escaped and capped.
fn fact_lines(f: &EntityFact, kind: ViewKind) -> Vec<Line> {
    let one = |label: &'static str, value: String| vec![fact_line(label, value)];
    match f {
        EntityFact::Address(a) => one(
            "Address",
            a.iter().map(|s| item(s)).collect::<Vec<_>>().join(" · "),
        ),
        EntityFact::Names(names) => names_lines(names),
        EntityFact::Joined {
            name,
            source,
            claimed,
            kinds,
        } => one(
            "Joined",
            format!(
                "by name {} ({}{}): {}",
                item(name),
                item(source),
                if *claimed { " · claimed" } else { "" },
                kinds
                    .iter()
                    .map(|k| clean(k))
                    .collect::<Vec<_>>()
                    .join(" + ")
            ),
        ),
        EntityFact::Sources(s) => one("Sources", items(s)),
        EntityFact::Seen { first, last, count } => {
            let mut v = seen_text(*first, *last);
            if kind != ViewKind::Host && *count > 0 {
                v.push_str(&format!(" · {}", plural(*count, "request", "requests")));
            }
            one("Seen", v)
        }
        EntityFact::Scope {
            state,
            rule,
            rules_enabled,
        } => {
            // P4: the reason only (the context line says in or out); no
            // row without an enabled include rule (decision 2, `map.md`).
            if !rules_enabled {
                return Vec::new();
            }
            let (value, warn) = match (state, rule) {
                (ScopeState::Excluded, Some(r)) => {
                    (format!("rule {} · tools never run", item(r)), true)
                }
                (ScopeState::Excluded, None) => ("excluded · tools never run".to_owned(), true),
                (ScopeState::Neither, _) => {
                    ("no rule includes it · tools ask first".to_owned(), false)
                }
                (ScopeState::In, Some(r)) => (format!("rule {}", item(r)), false),
                (ScopeState::In, None) => return Vec::new(),
            };
            vec![Line::Fact {
                label: "Scope",
                value,
                warn,
                muted: false,
            }]
        }
        EntityFact::Tech(t) => tech_lines(t),
        EntityFact::CanaryEndpoints(n) => {
            let n = u64::try_from(*n).unwrap_or(u64::MAX);
            let verb = if n == 1 { "reflects" } else { "reflect" };
            one(
                "Canary",
                format!("{} {verb} a canary", plural(n, "endpoint", "endpoints")),
            )
        }
        EntityFact::Tags(tags) => vec![Line::Fact {
            label: "Tags",
            value: tags
                .iter()
                .map(|(t, _)| format!("#{}", item(t)))
                .collect::<Vec<_>>()
                .join(" "),
            warn: false,
            muted: true,
        }],
        EntityFact::Note { text, bytes } => note_lines(text, *bytes),
        EntityFact::NotTracked(why) => match kind {
            ViewKind::Host => one("Not tracked", format!("as a host · {}", item(why))),
            ViewKind::Port => one("Not tracked", format!("as a service · {}", item(why))),
            // The Map's rows say `found by ffuf 403` (MAP-E2).
            _ if why.starts_with("unseen") => {
                one("Source", item(&why.replacen("unseen · ", "found by ", 1)))
            }
            _ => vec![Line::Fact {
                label: "Not tracked",
                value: item(why.strip_prefix("not tracked ").unwrap_or(why)),
                warn: false,
                muted: true,
            }],
        },
        EntityFact::Truncated => vec![Line::Fact {
            label: "Truncated",
            value: "more are not tracked one by one".to_owned(),
            warn: false,
            muted: true,
        }],
    }
}

/// `Names`: one row per name with its source, `· claimed` for a PTR or
/// certificate name (the target side's claim), `· seen in traffic`; a name
/// that fails the syntax `! name … · unverified` in `warn` (P1).
fn names_lines(names: &[NameFact]) -> Vec<Line> {
    let mut sorted: Vec<&NameFact> = names.iter().collect();
    sorted.sort_by_key(|n| !n.validated);
    let mut out = Vec::new();
    let mut labelled = false;
    let mut unverified = false;
    for n in sorted.iter().take(NAME_ROWS) {
        let mut tail = clean(&n.source);
        if n.claimed {
            tail.push_str(" · claimed");
        }
        if n.seen_in_traffic {
            tail.push_str(" · seen in traffic");
        }
        if n.validated {
            out.push(fact_line(
                if labelled { "" } else { "Names" },
                format!("{}  {tail}", item(&n.name)),
            ));
            labelled = true;
        } else {
            out.push(Line::Fact {
                label: if unverified { "" } else { "Name" },
                value: format!("! {}  {tail} · unverified", item(&n.name)),
                warn: true,
                muted: false,
            });
            unverified = true;
        }
    }
    if sorted.len() > NAME_ROWS {
        out.push(Line::Fact {
            label: "",
            value: format!("+{} more", sorted.len() - NAME_ROWS),
            warn: false,
            muted: true,
        });
    }
    out
}

/// `Tech`: `name version · where read`, `· claimed` for a header, one item
/// per row, at most [`ITEMS`] then `+N more` (P4).
fn tech_lines(t: &[TechFact]) -> Vec<Line> {
    let mut out = Vec::new();
    for (i, f) in t.iter().take(ITEMS).enumerate() {
        let name = match &f.version {
            Some(v) => format!("{} {}", f.name, v),
            None => f.name.clone(),
        };
        let mut value = format!("{} · {}", item(&name), f.read_from);
        if f.claimed {
            value.push_str(" · claimed");
        }
        out.push(fact_line(if i == 0 { "Tech" } else { "" }, value));
    }
    if t.len() > ITEMS {
        out.push(Line::Fact {
            label: "",
            value: format!("+{} more", t.len() - ITEMS),
            warn: false,
            muted: true,
        });
    }
    out
}

/// `Note`: its first [`NOTE_LINES`] lines, escaped, a hanging indent, then
/// `…` (P5: display only; editing is EG5b).
fn note_lines(text: &str, bytes: usize) -> Vec<Line> {
    let all: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
    let mut out: Vec<Line> = all
        .iter()
        .take(NOTE_LINES)
        .enumerate()
        .map(|(i, l)| fact_line(if i == 0 { "Note" } else { "" }, clean(l.trim_end())))
        .collect();
    let cut = all.len() > NOTE_LINES || bytes > text.len();
    if cut {
        if let Some(Line::Fact { value, .. }) = out.last_mut() {
            value.push('…');
        }
    }
    if out.is_empty() {
        out.push(fact_line("Note", format!("{bytes} bytes")));
    }
    out
}

/// A row of the world (P2 Methods, P3 Params / Same name elsewhere /
/// Cookies, P4 Canary, a neighbour to drill into).
fn world_row(
    card: &EntityCard,
    r: &EntityRow,
    w: Widths,
    cx: &LandCx,
    method_status: &HashMap<String, (i64, Option<u16>)>,
) -> Line {
    let row = |segs: Vec<Seg>, act: Act| Line::Row {
        segs,
        act,
        key: None,
        more: None,
        mask: None,
        tail: None,
    };
    let drill = |node: &EntityRef, title: String| Act::Drill {
        node: node.clone(),
        title,
    };
    let lead = w.lead;
    match r {
        EntityRow::Method(MethodRow {
            entity,
            method,
            requests,
            status,
            unseen,
            worst,
        }) => {
            let m = clean(method);
            let mut segs = vec![Seg::new(format!("{m:<lead$}"), Role::Text)];
            match (requests, unseen) {
                (Some(n), _) => {
                    let cw = w.count;
                    segs.push(Seg::new(
                        format!("  {:<cw$}", plural(*n, "request", "requests")),
                        Role::Muted,
                    ));
                    // §10 should-fix 7: the status of the method's own
                    // newest request (QA-EG5-12: from the answer, so a
                    // method the newest sample no longer lists keeps it),
                    // else the newest listed one's.
                    let listed = method_status.get(method).and_then(|(_, st)| *st);
                    if let Some(st) = status.or(listed) {
                        segs.push(Seg::new(format!("  {st}"), Role::Status(st)));
                    }
                }
                (None, Some((tool, st))) => {
                    let st = st.map(|s| format!(" {s}")).unwrap_or_default();
                    segs.push(Seg::new(
                        format!("  found by {}{st}", item(tool)),
                        Role::Disabled,
                    ));
                }
                (None, None) => segs.push(Seg::new("  no requests yet", Role::Muted)),
            }
            if let Some(s) = worst.filter(|s| *s != Severity::None) {
                segs.push(Seg::new("  ", Role::Text));
                segs.push(Seg::new(sev_word(s).trim_end(), Role::Sev(s)));
            }
            let title = format!("{m} {}", clean(&card.title));
            row(segs, drill(entity, title))
        }
        EntityRow::Param(p) => param_row(card, p, w),
        EntityRow::Elsewhere(ElsewhereRow {
            entity,
            endpoint,
            location,
            requests,
        }) => row(
            vec![
                Seg::new(item(endpoint), Role::Text),
                Seg::new(format!("  {}", clean(location)), Role::Muted),
                Seg::new(
                    format!("  {}", plural(*requests, "request", "requests")),
                    Role::Muted,
                ),
            ],
            drill(entity, clean(&card.title)),
        ),
        EntityRow::Canary(c) => canary_row(c, cx),
        EntityRow::Cookie(c) => cookie_row(card, c, w),
        EntityRow::Storage(st) => storage_row(card, st, w),
        EntityRow::Node(EntityNode {
            entity,
            label,
            detail,
        }) => {
            let mut segs = vec![Seg::new(item(label), Role::Text)];
            if let Some(d) = detail.as_deref().filter(|d| !d.is_empty()) {
                segs.push(Seg::new(format!("  {}", clean(d)), Role::Muted));
            }
            row(segs, drill(entity, clean(label)))
        }
        // Base and Fact rows are drawn by the callers.
        EntityRow::Base(_) | EntityRow::Fact(_) => row(Vec::new(), Act::Disabled(String::new())),
    }
}

/// A port's cookie (P3; BX6 adds what HEXE's browser captured): `sid  in 4
/// requests · browser · HttpOnly`, or `sid  from the browser · HttpOnly ·
/// Secure · ab12cd34` when only the browser saw it; a captured value is
/// masked until revealed.
fn cookie_row(card: &EntityCard, c: &CookieRow, w: Widths) -> Line {
    let nw = w.name;
    let mut what = match (c.requests, &c.browser) {
        (0, Some(_)) => "from the browser".to_owned(),
        (n, b) => {
            let seen = format!("in {}", plural(n, "request", "requests"));
            if b.is_some() {
                format!("{seen} · browser")
            } else {
                seen
            }
        }
    };
    if let Some(b) = &c.browser {
        if b.http_only {
            what.push_str(" · HttpOnly");
        }
        if b.secure {
            what.push_str(" · Secure");
        }
        if c.requests == 0 {
            what.push_str(&format!(" · {}", b.digest));
        }
    }
    let value = c.browser.as_ref().and_then(|b| b.value.clone());
    let segs = |reveal: bool| {
        let mut v = vec![
            Seg::new(format!("{:<nw$}", clean(&c.name)), Role::Name),
            Seg::new(format!("  {what}"), Role::Muted),
        ];
        if let Some(val) = &value {
            v.push(Seg::new(
                format!("  {}", value_text(val, reveal)),
                Role::Value,
            ));
        }
        v
    };
    masked_row(
        format!("{:?}\u{1f}cookie\u{1f}{}", card.entity, c.name),
        value.as_ref().is_some_and(|v| v.secret),
        segs,
        Act::Drill {
            node: c.entity.clone(),
            title: clean(&c.name),
        },
    )
}

/// What `Enter` on a client-storage row says (BX6): it runs nothing.
pub const STORAGE_NOTE: &str = "captured from HEXE's browser · nothing to run";

/// A port's client-storage key (BX6, `hexglass.md` §9.4): `local  token
/// 1.2 KiB  JWT  9f2c11aa`, the value masked when it was captured.
fn storage_row(card: &EntityCard, st: &StorageRow, w: Widths) -> Line {
    let (lead, nw) = (w.lead, w.name);
    let mut facts = size_text(st.size);
    if st.jwt {
        facts.push_str("  JWT");
    }
    facts.push_str(&format!("  {}", st.digest));
    let segs = |reveal: bool| {
        let mut v = vec![
            Seg::new(format!("{:<lead$}", st.area), Role::Muted),
            Seg::new(format!("  {:<nw$}", clean(&st.key)), Role::Name),
            Seg::new(format!("  {facts}"), Role::Muted),
        ];
        if let Some(val) = &st.value {
            v.push(Seg::new(
                format!("  {}", value_text(val, reveal)),
                Role::Value,
            ));
        }
        v
    };
    masked_row(
        format!("{:?}\u{1f}{}\u{1f}{}", card.entity, st.area, st.key),
        st.value.as_ref().is_some_and(|v| v.secret),
        segs,
        Act::Disabled(STORAGE_NOTE.to_owned()),
    )
}

/// An endpoint's param (P3): `location  name  value summary`, `+N
/// elsewhere` right-aligned when other endpoints carry the name (part of
/// the row: a click drills to the param, whose card lists them).
fn param_row(card: &EntityCard, p: &ParamRow, w: Widths) -> Line {
    let (lead, name_w) = (w.lead, w.name);
    let segs = |reveal: bool| {
        let shown: Vec<String> = p.values.iter().map(|v| value_text(v, reveal)).collect();
        let value = if p.distinct.value() > 1 {
            format!("{} values: {}", p.distinct.label(), shown.join(" · "))
        } else {
            shown.join(" · ")
        };
        vec![
            Seg::new(format!("{:<lead$}", clean(&p.location)), Role::Muted),
            Seg::new(format!("  {:<name_w$}", clean(&p.name)), Role::Name),
            Seg::new(format!("  {value}"), Role::Value),
        ]
    };
    let node = p
        .entity
        .clone()
        .unwrap_or_else(|| EntityRef::from_node(NodeId::ParamName(p.name.clone())));
    let mut line = masked_row(
        format!("{:?}\u{1f}{}\u{1f}{}", card.entity, p.location, p.name),
        p.values.iter().any(|v| v.secret),
        segs,
        Act::Drill {
            node,
            title: clean(&p.name),
        },
    );
    if p.elsewhere.value() > 0 {
        if let Line::Row { tail, .. } = &mut line {
            *tail = Some(format!("+{} elsewhere", p.elsewhere.label()));
        }
    }
    line
}

/// A canary seen here (P4): label (from the Canary tab), id, hits, where,
/// the latest row.
fn canary_row(c: &CanaryFact, cx: &LandCx) -> Line {
    let mut segs = Vec::new();
    match cx.canary_labels.get(&c.canary) {
        Some(label) => {
            segs.push(Seg::new(item(label), Role::Text));
            segs.push(Seg::new(format!("  {}", item(&c.canary)), Role::Muted));
        }
        None => segs.push(Seg::new(item(&c.canary), Role::Text)),
    }
    segs.push(Seg::new(
        format!("  {}", plural(c.hits, "hit", "hits")),
        Role::Text,
    ));
    let side = match (c.request, c.response) {
        (true, true) => "request · response",
        (true, false) => "request",
        _ => "response",
    };
    segs.push(Seg::new(format!("  {side}"), Role::Muted));
    segs.push(Seg::new(format!("  last #{}", c.last.0), Role::Muted));
    Line::Row {
        segs,
        act: Act::Canary(c.canary.clone()),
        key: None,
        more: None,
        mask: None,
        tail: None,
    }
}

/// What joins a continuation row's key to its owner line's key
/// ([`line_keys`]): a control character no drawn (escaped) text holds.
const CONT: &str = "\u{1f}\u{1e}";

/// The key of the line a continuation row's `key` belongs to, if it is one.
fn continuation_owner(key: &str) -> Option<&str> {
    key.rsplit_once(CONT).map(|(owner, _)| owner)
}

/// A stable key per line (P6): what the line stands for, in its section,
/// so a live refresh keeps it where it was. A repeated key gets `#n`; a
/// continuation row is keyed by the line it continues.
pub fn line_keys(lines: &[Line]) -> Vec<String> {
    let mut section = "";
    // The line a continuation row (`""`) belongs to, and its place under
    // it (EG5b review: a note's own lines follow the note's row).
    let mut owner = String::new();
    let mut cont_n = 0usize;
    let mut seen: HashMap<String, usize> = HashMap::new();
    let mut out = Vec::with_capacity(lines.len());
    for l in lines {
        let base = match l {
            Line::Rule { title, .. } => {
                section = title;
                format!("rule\u{1f}{title}")
            }
            Line::Fact { label: "", .. } => {
                cont_n += 1;
                format!("{owner}{CONT}{cont_n}")
            }
            Line::Fact { label, .. } => format!("{section}\u{1f}fact\u{1f}{label}"),
            Line::Issue { text, .. } => format!("{section}\u{1f}issue\u{1f}{text}"),
            Line::Row { segs, act, .. } => {
                let first = segs.first().map_or("", |s| s.text.as_str());
                let what = match act {
                    Act::Drill { node, .. } => format!("drill\u{1f}{node}"),
                    Act::Request(id) => format!("req\u{1f}{}", id.0),
                    Act::Finding(id) => format!("finding\u{1f}{id}"),
                    Act::MoreRequests | Act::MoreFindings => "more".to_owned(),
                    Act::Disabled(_) if first.ends_with(" more") || first == "more…" => {
                        "more".to_owned()
                    }
                    Act::Traffic => "traffic".to_owned(),
                    Act::Urls => "urls".to_owned(),
                    Act::Run(p) => format!("run\u{1f}{}", pivot_key(p)),
                    Act::Canary(id) => format!("canary\u{1f}{id}"),
                    Act::Edit(cmd) => format!("edit\u{1f}{cmd:?}"),
                    Act::CertName { name, .. } => format!("cert\u{1f}{name}"),
                    Act::Names { .. } => "names".to_owned(),
                    Act::Job(id) => format!("job\u{1f}{id}"),
                    Act::Disabled(_) | Act::Import => format!("row\u{1f}{first}"),
                };
                format!("{section}\u{1f}{what}")
            }
        };
        let n = seen.entry(base.clone()).or_insert(0);
        *n += 1;
        let key = if *n == 1 { base } else { format!("{base}#{n}") };
        if !matches!(l, Line::Fact { label, .. } if label.is_empty()) {
            owner.clone_from(&key);
            cont_n = 0;
        }
        out.push(key);
    }
    out
}

/// A Next row's identity (EG5 §10 must-fix 2): its action and target, never
/// a label that names the newest request or a count. A Send/Scan row acts on
/// the previewed request (its `#id` is rewritten when drawn), so a newer
/// request arriving is the same row, not a new one.
fn pivot_key(p: &Pivot) -> String {
    let strip = |s: &str| -> String { s.chars().filter(|c| !c.is_ascii_digit()).collect() };
    match &p.action {
        PivotAction::SendToRecast(_) => "send-recast".to_owned(),
        PivotAction::SendToRitual(_) => "send-ritual".to_owned(),
        PivotAction::SendToScry(_) => "send-scry".to_owned(),
        PivotAction::RevealInsertion(_) => "insertion".to_owned(),
        PivotAction::OpenRequest(_) => "open-request".to_owned(),
        PivotAction::ShowInTraffic(_) => "show-in-traffic".to_owned(),
        PivotAction::FilterHistory(_) => format!("traffic\u{1f}{}", strip(&p.label)),
        PivotAction::Orchestrate(t) => format!("run\u{1f}{}\u{1f}{}", t.action_id, p.label),
        PivotAction::Plugin { plugin, item, .. } => format!("plugin\u{1f}{plugin}\u{1f}{item}"),
        _ => p.label.clone(),
    }
}

/// `#1 ffuf: common paths`: the tool once, even when the job's label
/// already starts with it (QA-2261).
fn job_text(tool: &str, label: &str) -> String {
    let (tool, label) = (clean(tool), clean(label));
    // Playtest F4: a Jobs-form job is labelled by its tool alone.
    let named = label.eq_ignore_ascii_case(&tool)
        || label
            .get(..tool.len())
            .is_some_and(|head| head.eq_ignore_ascii_case(&tool))
            && label
                .get(tool.len()..)
                .is_some_and(|rest| rest.starts_with([':', ' ']));
    if tool.is_empty() || named {
        format!(" {label}")
    } else {
        format!(" {tool}: {label}")
    }
}

/// Untrusted text through the project escape model (EG5 §10 must-fix 4,
/// the Graph view's `ui::escape` and the editor's): control bytes as
/// `\xNN`, bidi and zero-width characters as `\u{…}`, so nothing is
/// dropped and no escaped character reads like the card's own ` · `.
fn clean(s: &str) -> String {
    escaped_cut(s, usize::MAX)
}

/// [`clean`] cut to at most `max` cells at a glyph boundary (an escape is
/// never split), ending in `…` when cut. A tab is `\x09` (one line, no
/// tab stops).
pub(crate) fn escaped_cut(s: &str, max: usize) -> String {
    use hexe_core::http::display::{DisplayOptions, GlyphKind, Glyphs};
    let bytes = s.as_bytes();
    let glyphs = Glyphs::new(
        bytes,
        hexe_core::http::Span::new(0, bytes.len()),
        0,
        DisplayOptions::default(),
    );
    let mut out = String::new();
    let mut used = 0usize;
    // The length of `out` while one cell is still left for `…`.
    let mut keep = 0usize;
    for g in glyphs {
        let (text, w) = match g.kind {
            GlyphKind::Tab => ("\\x09".to_owned(), 4),
            _ => (g.text().to_string(), g.width),
        };
        if used.saturating_add(w) > max {
            out.truncate(keep);
            out.push('…');
            return out;
        }
        out.push_str(&text);
        used += w;
        if used < max {
            keep = out.len();
        }
    }
    out
}

/// `••• (32)` for a secret value not revealed, else its escaped text.
fn value_text(v: &CardValue, reveal: bool) -> String {
    if v.secret && !reveal {
        format!("{MASK} ({})", v.chars)
    } else {
        clean(&v.text)
    }
}

/// `qty -3 · token ••• (32)` (G12).
fn note_text(note: &[Change], reveal: bool) -> String {
    note.iter()
        .map(|c| format!("{} {}", clean(&c.name), value_text(&c.value, reveal)))
        .collect::<Vec<_>>()
        .join(" · ")
}

/// The segments of a row with values, masked (`false`) or shown (`true`),
/// and its mask when any value is secret.
fn masked_row(id: String, secret: bool, segs: impl Fn(bool) -> Vec<Seg>, act: Act) -> Line {
    let mask = secret.then(|| {
        Box::new(Mask {
            id,
            shown: segs(true),
        })
    });
    Line::Row {
        segs: segs(false),
        act,
        key: None,
        more: None,
        mask,
        tail: None,
    }
}

/// A drill into an old node.
fn drill_old(node: &NodeId, title: String) -> Act {
    Act::Drill {
        node: EntityRef::from_node(node.clone()),
        title,
    }
}

fn row_line(
    card: &EntityRef,
    kind: SectionKind,
    r: &CardRow,
    fold_method: bool,
    w: Widths,
    cx: &LandCx,
    (building, req_total): (bool, Option<Count>),
) -> Line {
    let name_w = w.name;
    let row = |segs: Vec<Seg>, act: Act| Line::Row {
        segs,
        act,
        key: None,
        more: None,
        mask: None,
        tail: None,
    };
    let reveal_id = |what: &str, name: &str| format!("{card:?}\u{1f}{what}\u{1f}{name}");
    match r {
        CardRow::Fact { kind, value, warn } => Line::Fact {
            label: kind.label(),
            value: match value {
                FactValue::Text(t) => clean(t),
                FactValue::Seen(a, b) => seen_text(*a, *b),
            },
            warn: *warn || matches!(kind, FactKind::Unverified),
            muted: false,
        },
        CardRow::Node {
            node,
            label,
            detail,
            note,
        } => {
            let mut segs = vec![Seg::new(clean(label), Role::Text)];
            if !detail.is_empty() {
                segs.push(Seg::new(format!("  {}", clean(detail)), Role::Muted));
            }
            if kind == SectionKind::Services {
                if let NodeId::Service { port, .. } = node {
                    if let Some((req, sev)) = cx.services.get(port) {
                        if let Some(n) = req.filter(|n| *n > 0) {
                            let noun = if n == 1 { "request" } else { "requests" };
                            segs.push(Seg::new(format!(" · {n} {noun}"), Role::Muted));
                        }
                        if let Some(s) = sev.filter(|s| *s != Severity::None) {
                            segs.push(Seg::new("  ", Role::Text));
                            segs.push(Seg::new(sev_word(s).trim_end(), Role::Sev(s)));
                        }
                    }
                }
            }
            if let Some(n) = note {
                let role = if n == "filtered" {
                    Role::Warn
                } else {
                    Role::Muted
                };
                segs.push(Seg::new(format!("  {}", clean(n)), role));
            }
            match node {
                NodeId::Request(id) => row(segs, Act::Request(*id)),
                NodeId::Finding(id) => row(segs, Act::Finding(*id)),
                NodeId::InsertionPoint { .. } => {
                    row(segs, Act::Disabled("an insertion point".into()))
                }
                other => row(segs, drill_old(other, clean(label))),
            }
        }
        CardRow::Request {
            id,
            method,
            url: _,
            status,
            size,
            source,
            note,
        } => {
            // §10 should-fix 6: id and method padded to the section's widest.
            let (iw, mw) = (w.id, w.method);
            let mut segs = vec![Seg::new(
                format!("{:<iw$}", format!("#{}", id.0)),
                Role::Bold,
            )];
            if !fold_method {
                segs.push(Seg::new(format!("  {:<mw$}", clean(method)), Role::Text));
            }
            match status {
                Some(c) => segs.push(Seg::new(format!("  {c:<3}"), Role::Status(*c))),
                None => segs.push(Seg::new("  —  ", Role::Muted)),
            }
            if let Some(n) = size {
                segs.push(Seg::new(format!("  {:>7}", size_text(*n)), Role::Text));
            }
            segs.push(Seg::new(format!("  {}", clean(source)), Role::Muted));
            let secret = note.iter().any(|c| c.value.secret);
            let with_note = |reveal: bool| {
                let mut segs = segs.clone();
                if !note.is_empty() {
                    segs.push(Seg::new(
                        format!("  {}", note_text(note, reveal)),
                        Role::Muted,
                    ));
                }
                segs
            };
            masked_row(
                reveal_id("request", &id.0.to_string()),
                secret,
                with_note,
                Act::Request(*id),
            )
        }
        CardRow::Finding {
            id,
            label,
            severity,
            title,
            evidence,
        } => {
            // The title gives way first: `F-n  evidence #id` stays (U9 fix
            // round).
            let mut segs = vec![
                Seg::new(sev_word(*severity), Role::Sev(*severity)),
                Seg::flex(format!("  {}", clean(title)), Role::Text),
                Seg::new(format!("  {}", clean(label)), Role::Muted),
            ];
            if let Some(e) = evidence {
                segs.push(Seg::new(format!("  evidence #{}", e.0), Role::Muted));
            }
            row(segs, Act::Finding(*id))
        }
        CardRow::Param {
            taxonomy,
            name,
            values,
            distinct,
        } => {
            let segs = |reveal: bool| {
                let shown: Vec<String> = values.iter().map(|v| value_text(v, reveal)).collect();
                let value = if distinct.value() > 1 {
                    format!("{} values: {}", distinct.label(), shown.join(" · "))
                } else {
                    shown.join(" · ")
                };
                vec![
                    Seg::new(clean(taxonomy), Role::Muted),
                    Seg::new(format!("  {:<name_w$}", clean(name)), Role::Name),
                    Seg::new(format!("  {value}"), Role::Value),
                ]
            };
            masked_row(
                reveal_id(taxonomy, name),
                values.iter().any(|v| v.secret),
                segs,
                drill_old(&NodeId::ParamName(name.clone()), clean(name)),
            )
        }
        CardRow::Cookie {
            name,
            value,
            requests,
        } => masked_row(
            reveal_id("cookie", name),
            value.secret,
            |reveal| {
                vec![
                    Seg::new(format!("{:<name_w$}", clean(name)), Role::Name),
                    Seg::new(format!("  {}", value_text(value, reveal)), Role::Value),
                    Seg::new(
                        format!(
                            "  in {} {} on this host",
                            requests.label(),
                            if *requests == Count::Exact(1) {
                                "request"
                            } else {
                                "requests"
                            }
                        ),
                        Role::Muted,
                    ),
                ]
            },
            drill_old(&NodeId::Cookie(name.clone()), clean(name)),
        ),
        CardRow::Value {
            node,
            name,
            value,
            detail,
        } => masked_row(
            reveal_id("value", &format!("{node:?}")),
            value.secret,
            |reveal| {
                let mut segs = vec![
                    Seg::new(format!("{:<name_w$}", clean(name)), Role::Name),
                    Seg::new(format!("  {}", value_text(value, reveal)), Role::Value),
                ];
                if !detail.is_empty() {
                    segs.push(Seg::new(format!("  {}", clean(detail)), Role::Muted));
                }
                segs
            },
            // The trail names it masked (the crumb is not a way round).
            drill_old(
                node,
                format!("{} {}", clean(name), value_text(value, false)),
            ),
        ),
        CardRow::Urls { found, ok } => row(
            vec![
                Seg::new(format!("{} found", found.label()), Role::Text),
                Seg::new(format!(" · {ok} answered 2xx"), Role::Muted),
            ],
            Act::Urls,
        ),
        CardRow::Job {
            id,
            label,
            tool,
            at,
            state,
        } => row(
            vec![
                Seg::new(format!("#{id}"), Role::Bold),
                Seg::new(job_text(tool, label), Role::Text),
                Seg::new(
                    format!(
                        "  {} · {}",
                        crate::tools::oracle::text::month_day_minute(*at),
                        clean(state)
                    ),
                    Role::Muted,
                ),
            ],
            Act::Job(*id),
        ),
        CardRow::Import {
            file,
            at,
            what,
            command,
        } => Line::Row {
            segs: vec![
                Seg::new(clean(file), Role::Text),
                Seg::new(
                    format!(
                        "  {} · {}",
                        crate::tools::oracle::text::month_day_minute(*at),
                        clean(what)
                    ),
                    Role::Muted,
                ),
            ],
            act: Act::Import,
            key: None,
            more: command.as_deref().map(clean),
            mask: None,
            tail: None,
        },
        CardRow::TlsIssue { severity, text } => Line::Issue {
            severity: *severity,
            text: clean(text),
        },
        // Playtest I2: the name in the accent of a name (it is what the
        // row is for), what it is beside it; a name a hosts file cannot
        // hold says so and stays selectable (its menu says why).
        CardRow::CertName {
            name,
            kind,
            subject,
        } => {
            let mut segs = vec![Seg::new(clean(name), Role::Name)];
            let mut notes: Vec<&str> = Vec::new();
            if *subject {
                notes.push("subject");
            }
            match kind {
                NameKind::Host => {}
                NameKind::Wildcard => notes.push("wildcard"),
                NameKind::Address => notes.push("address"),
                NameKind::Other => notes.push("not a host name"),
            }
            if !notes.is_empty() {
                let role = if *kind == NameKind::Other {
                    Role::Warn
                } else {
                    Role::Muted
                };
                segs.push(Seg::new(format!("  {}", notes.join(" · ")), role));
            }
            row(
                segs,
                Act::CertName {
                    name: name.clone(),
                    kind: *kind,
                },
            )
        }
        CardRow::Next(p) => next_line(p, cx, building, req_total),
    }
}

/// A Next row: label, `! intrusive`, the count, a disabled row's reason,
/// a runnable out-of-scope row's `asks first · not in scope` (`map.md`
/// §7.3, G9; words, so it reads without colour).
fn next_line(p: &Pivot, cx: &LandCx, building: bool, req_total: Option<Count>) -> Line {
    let mut label = clean(p.label.trim_start_matches("→ "));
    // The Traffic row counts what the Requests rule above it counts (EG5
    // §10 must-fix 1: one answer; QA-2265: a bound the tree reaches is the
    // tree's exact count; `12+` while history is read, P6).
    let count = req_total.or_else(|| cx.requests.map(|n| Count::Exact(usize_of(n))));
    if let (PivotAction::FilterHistory(_), true, Some(c), Some(_)) =
        (&p.action, cx.tree_node, count, p.count)
    {
        label = if c == Count::Exact(1) && !building {
            "this request in Traffic".to_owned()
        } else {
            let n = count_text(c, building);
            format!("these {n} requests in Traffic")
        };
    }
    let disabled = p.disabled.as_deref().map(clean);
    let role = if disabled.is_some() {
        Role::Disabled
    } else {
        Role::Text
    };
    let mut segs = vec![Seg::new(label, role)];
    if p.intrusive() {
        segs.push(Seg::new("  ! intrusive", Role::Warn));
    }
    if let Some(why) = &disabled {
        segs.push(Seg::new(format!("  {why}"), Role::Disabled));
    } else if let Some(note) = &p.note {
        segs.push(Seg::new(format!("  {}", clean(note)), Role::Muted));
    }
    let traffic = matches!(p.action, PivotAction::FilterHistory(_)) && cx.tree_node;
    let act = match (&disabled, traffic) {
        (Some(why), _) => Act::Disabled(why.clone()),
        (None, true) => Act::Traffic,
        (None, false) => Act::Run(Box::new(p.clone())),
    };
    let key = match (&act, &p.action) {
        (Act::Traffic, _) => Some(crate::action::Action::Target(
            super::actions::TargetCmd::MapShowInTraffic,
        )),
        (Act::Run(_), PivotAction::SendToRecast(_)) => Some(crate::action::Action::SendToRecast),
        (Act::Run(_), PivotAction::SendToRitual(_)) => Some(crate::action::Action::SendToRitual),
        _ => None,
    };
    Line::Row {
        segs,
        act,
        key,
        more: None,
        mask: None,
        tail: None,
    }
}

/// `Nov 17 10:02 to Nov 18 13:52 UTC` (§16 #11).
fn seen_text(a: std::time::SystemTime, b: std::time::SystemTime) -> String {
    let f = crate::tools::oracle::text::month_day_minute;
    // §10 should-fix 11: one time when both read the same (same minute).
    let (a, b) = (f(a), f(b));
    if a == b {
        format!("{a} UTC")
    } else {
        format!("{a} to {b} UTC")
    }
}

/// The kind word a crumb names (`param`, `cookie`, `endpoint`): the old
/// node's tag where the ref has an old form, else the entity's kind.
pub fn crumb_kind(r: &EntityRef) -> &'static str {
    match r.to_node() {
        Some(n) => n.kind().tag(),
        None => r.kind_word(),
    }
}

/// One breadcrumb: a drilled-into node not in the tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Crumb {
    /// Its key.
    pub key: EntityRef,
    /// Its title (escaped).
    pub title: String,
    /// Its kind word (`param`, `cookie`).
    pub kind: &'static str,
    /// The selection and scroll left there.
    pub saved: (Option<usize>, usize),
}

/// The loaded record of the previewed request.
pub struct Loaded {
    /// The record.
    pub record: Box<HistoryRecord>,
    /// The request viewer (the message role's pane).
    pub request: Pane,
    /// The response viewer.
    pub response: Option<Pane>,
}

impl Loaded {
    /// What the exchange verbs of its viewers act on (the message role):
    /// the request as stored, where it went, its Traffic row.
    pub fn exchange(&self) -> crate::ui::roles::message::Exchange {
        let s = &self.record.summary;
        crate::ui::roles::message::Exchange {
            history: Some(s.id),
            target: Some(hexe_core::net::Target::new(
                s.scheme,
                s.host.clone(),
                s.port,
            )),
            request: Some(self.record.request.clone()),
            response: self.record.response.clone(),
            positions: Vec::new(),
            mark: None,
        }
    }

    /// The opened exchange's pane `k` (0 the request, 1 the response).
    pub fn pane_mut(&mut self, k: usize) -> Option<&mut Pane> {
        if k == 0 {
            Some(&mut self.request)
        } else {
            self.response.as_mut()
        }
    }
}

impl std::fmt::Debug for Loaded {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Loaded")
            .field("id", &self.record.summary.id)
            .finish_non_exhaustive()
    }
}

/// The card's state (session only).
#[derive(Debug, Default)]
pub struct CardState {
    /// The tree's selected node (the trail's root).
    pub(super) tree_key: Option<EntityRef>,
    /// Drilled-into nodes, standing node last.
    pub(super) trail: Vec<Crumb>,
    /// Nodes popped by back, for forward.
    pub(super) forward: Vec<Crumb>,
    /// The card on screen (maybe an older node's while one loads).
    pub(super) shown: Option<Arc<Shown>>,
    /// The request in flight and what it asks for.
    pub(super) pending: Option<(RequestId, EntityRef)>,
    /// The request in flight is a live re-ask of the card on screen (P6:
    /// no dimming; its answer is parked, then applied between frames).
    pub(super) pending_live: bool,
    /// The standing node's card could not be read.
    pub(super) error: Option<(EntityRef, String)>,
    /// The live refresh state (P6).
    pub(super) live: LiveState,
    /// The last cards, newest last.
    cache: VecDeque<Arc<Shown>>,
    /// The selected line.
    pub(super) sel: Option<usize>,
    /// The first line shown.
    pub(super) offset: usize,
    /// Lines the card's list shows (last frame).
    pub(super) view_rows: u16,
    /// Width of the card's list (last frame; 0 before the first).
    pub(super) view_cols: u16,
    /// The preview's peek state (brief / raw, scroll).
    pub(super) peek: Peek,
    /// The previewed request's record (the old one stays while the next
    /// loads).
    pub(super) loaded: Option<Loaded>,
    /// The record load in flight.
    pub(super) load: Option<(RequestId, HistoryId)>,
    /// The record that could not be loaded.
    pub(super) load_error: Option<(HistoryId, String)>,
    /// The opened exchange over the body (`Enter` on a request).
    pub(super) exchange: bool,
    /// The opened exchange's focused message (0 request, 1 response).
    pub(super) exchange_pane: usize,
    /// The preview was drawn in the last frame.
    pub(super) preview_shown: bool,
    /// The selection and scroll left on the tree's own card when the trail
    /// grew (restored by back).
    saved_root: (Option<usize>, usize),
    /// The data under the card changed: the standing node is asked again
    /// (its card stays on screen until the answer).
    pub(super) stale: bool,
    /// Bumped whenever another card (or a re-read of the same one) goes on
    /// screen: the card rows' hit targets carry it ([`row_hit`], QA-2250).
    pub(super) gen: u32,
    /// Masked values the user revealed this session (by [`Mask::id`]).
    pub(super) revealed: HashSet<String>,
    /// Reveal order, oldest first (the set is capped at [`MAX_REVEALED`]).
    revealed_order: VecDeque<String>,
    /// The unfolded import row (MAP-03): the card's generation and the
    /// line, so another card never shows it unfolded.
    unfolded: Option<(u32, usize)>,
}

/// A line key as [`live::merge`] reads it.
struct KeyRow(String);

impl live::LiveRow for KeyRow {
    type Key = String;

    fn key(&self) -> String {
        self.0.clone()
    }
}

/// The card's live refresh (P6, `entity-graph.md`): when a world change
/// re-asks it, the parked answer, the `+` marks, the badge's unseen lines,
/// the `↻ reading history` hint.
#[derive(Debug)]
pub struct LiveState {
    /// Decides when a world change re-asks the card (the card reads nearly
    /// every component: it depends on everything) and the hint's delay.
    pub(super) gate: RefreshGate,
    /// A live re-ask of the standing node is due (the next sync asks).
    pub(super) due: bool,
    /// The next request [`CardState::sent`] records is a live one.
    ask_live: bool,
    /// A live answer waiting to be applied.
    pub(super) parked: Option<Shown>,
    /// When the last live answer was applied.
    applied_at: Option<Instant>,
    /// Per line of the card on screen: since when it carries `+`.
    marks: Vec<Option<Instant>>,
    /// Per line: new and not yet inside the viewport (the badge counts it).
    unseen: Vec<bool>,
    /// The generation a live apply replaced and its line keys: a click on
    /// that frame acts on the same line (rule 3), not on what moved there.
    prev: Option<(u32, Vec<String>)>,
    /// `↻ reading history` shows (the build ran past the hint's delay).
    pub(super) reading: bool,
    /// When the hint is due.
    hint_due: Option<Instant>,
    /// A wheel burst over the card holds updates (rule 4).
    pub(super) wheel: live::WheelBurst,
    /// When a gesture last held a parked answer: the card looks again
    /// [`HOLD_POLL`] later (the app does not tell a tool when a button is
    /// released or a menu closes), never in a busy loop.
    held_at: Option<Instant>,
}

/// How long a held live answer waits before the card looks again.
const HOLD_POLL: std::time::Duration = std::time::Duration::from_millis(100);

impl Default for LiveState {
    fn default() -> Self {
        Self {
            gate: RefreshGate::new(hexe_core::graph::ComponentMask::everything()),
            due: false,
            ask_live: false,
            parked: None,
            applied_at: None,
            marks: Vec::new(),
            unseen: Vec::new(),
            prev: None,
            reading: false,
            hint_due: None,
            wheel: live::WheelBurst::default(),
            held_at: None,
        }
    }
}

impl CardState {
    /// A world-changed notice (P6): true when the standing node is asked
    /// again (live, the card on screen stays as it is until the answer is
    /// applied). The cache goes either way (its cards are older).
    pub fn graph_changed(&mut self, n: live::GraphNotice<'_>, now: Instant) -> bool {
        let refresh = self.live.gate.on_notice(n, now);
        self.live.reading = self.live.gate.hint_visible(now);
        self.live.hint_due = self.live.gate.hint_due(now);
        if refresh {
            self.refresh_live();
        }
        refresh
    }

    /// The data under the card changed: the cache goes and the standing
    /// node is asked again, live when its card is on screen and nothing is
    /// in flight for it (an older read in flight is dropped and asked
    /// again at once, as before).
    pub fn refresh_live(&mut self) {
        self.cache.clear();
        match &self.pending {
            Some(_) if !self.pending_live => {
                self.pending = None;
                self.stale = true;
            }
            Some(_) => self.live.due = true,
            None if self.current() => self.live.due = true,
            None => self.stale = true,
        }
    }

    /// The tree rows the card samples just landed (QA-EG2-2, QA-EG2-3,
    /// QA-EG5-7): a re-ask made at the change notice, before this build
    /// landed, baked the previous rows — the card lagged one change behind
    /// until the next change. The cache goes and the standing node is asked
    /// again against these rows; an ask already in flight answers after
    /// this landing and so reads them itself, and is kept.
    pub fn rows_landed(&mut self) {
        self.cache.clear();
        if self.pending.is_none() {
            if self.current() {
                self.live.due = true;
            } else {
                self.stale = true;
            }
        }
    }

    /// The live answer for the card on screen landed: parked, and applied
    /// now when nothing holds it (else by a later [`Self::live_tick`]).
    pub fn land_live(&mut self, shown: Shown, now: Instant, gesture: Gesture) {
        self.live.parked = Some(shown);
        self.try_apply(now, gesture);
    }

    /// The card's tick (P6): expires `+` marks, shows the hint, applies a
    /// parked answer when allowed; true when anything drawn changed.
    pub fn live_tick(&mut self, now: Instant, gesture: Gesture) -> bool {
        let mut changed = false;
        for m in &mut self.live.marks {
            if m.is_some_and(|at| now.saturating_duration_since(at) >= live::NEW_MARK_FOR) {
                *m = None;
                changed = true;
            }
        }
        let reading = self.live.gate.hint_visible(now);
        changed |= reading != self.live.reading;
        self.live.reading = reading;
        self.live.hint_due = self.live.gate.hint_due(now);
        changed | self.try_apply(now, gesture)
    }

    /// When [`Self::live_tick`] next has work (an answer whose gap ends, a
    /// mark that expires, the hint).
    pub fn live_deadline(&self) -> Option<Instant> {
        let apply = match self.live.held_at {
            // Held: look again after the poll, even when the gap is over.
            Some(at) if self.live.parked.is_some() => Some(at + HOLD_POLL),
            _ => self
                .live
                .parked
                .as_ref()
                .and(self.live.applied_at.map(|at| at + live::APPLY_GAP)),
        };
        let mark = self
            .live
            .marks
            .iter()
            .flatten()
            .min()
            .map(|at| *at + live::NEW_MARK_FOR);
        [apply, mark, self.live.hint_due]
            .into_iter()
            .flatten()
            .min()
    }

    fn try_apply(&mut self, now: Instant, gesture: Gesture) -> bool {
        if self.live.parked.is_none() {
            self.live.held_at = None;
            return false;
        }
        if gesture.holds() {
            self.live.held_at = Some(now);
            return false;
        }
        self.live.held_at = None;
        if self
            .live
            .applied_at
            .is_some_and(|at| now.saturating_duration_since(at) < live::APPLY_GAP)
        {
            return false;
        }
        let Some(new) = self.live.parked.take() else {
            return false;
        };
        self.live.applied_at = Some(now);
        self.apply_live(new, now);
        true
    }

    /// Applies a live answer: surviving lines keep their order and the
    /// selected one its screen row; new lines are placed by the answer's
    /// order and marked `+` (rules 1, 2, 6).
    fn apply_live(&mut self, new: Shown, now: Instant) {
        let old = match self.shown.as_ref() {
            Some(s) if s.key == new.key => Arc::clone(s),
            _ => {
                self.land(new);
                return;
            }
        };
        let new = self.pin_selected(&old, new);
        let merged = live::merge::<KeyRow>(
            &old.keys,
            new.keys.iter().cloned().map(KeyRow).collect(),
            live::Placement::Sorted,
        );
        let order: Vec<String> = merged.rows.iter().map(|r| r.0.clone()).collect();
        let shown = new.reordered(&order);
        let old_marks: HashMap<&str, (Option<Instant>, bool)> = old
            .keys
            .iter()
            .enumerate()
            .map(|(i, k)| {
                (
                    k.as_str(),
                    (
                        self.live.marks.get(i).copied().flatten(),
                        self.live.unseen.get(i).copied().unwrap_or(false),
                    ),
                )
            })
            .collect();
        // EG5b review: a continuation row is part of the line it continues
        // (a saved note's second line is not new when its row was there).
        let had: HashSet<&str> = old.keys.iter().map(String::as_str).collect();
        let fresh: HashSet<&str> = order
            .iter()
            .zip(&merged.new)
            .filter(|(_, n)| **n)
            .map(|(k, _)| k.as_str())
            .filter(|k| continuation_owner(k).is_none_or(|o| !had.contains(o)))
            .collect();
        let (marks, unseen): (Vec<Option<Instant>>, Vec<bool>) = shown
            .keys
            .iter()
            .map(|k| {
                if fresh.contains(k.as_str()) {
                    (Some(now), true)
                } else {
                    old_marks.get(k.as_str()).copied().unwrap_or((None, false))
                }
            })
            .unzip();
        // The anchor: the selected line (else the top one) and its row.
        let anchor_at = self.sel.unwrap_or(self.offset);
        let screen_row = anchor_at.saturating_sub(self.offset);
        let index: HashMap<&str, usize> = shown
            .keys
            .iter()
            .enumerate()
            .map(|(i, k)| (k.as_str(), i))
            .collect();
        let selectable = |i: usize| shown.lines.get(i).is_some_and(Line::selectable);
        // Where an old line is now, or the nearest survivor above, then
        // below (rule 1).
        let land = |at: usize, want_selectable: bool| -> Option<usize> {
            let ok = |i: &usize| !want_selectable || selectable(*i);
            let here = old
                .keys
                .get(at)
                .and_then(|k| index.get(k.as_str()).copied())
                .filter(ok);
            let above = || {
                old.keys
                    .get(..at)
                    .unwrap_or(&[])
                    .iter()
                    .rev()
                    .filter_map(|k| index.get(k.as_str()).copied())
                    .find(ok)
            };
            let below = || {
                old.keys
                    .get(at..)
                    .unwrap_or(&[])
                    .iter()
                    .filter_map(|k| index.get(k.as_str()).copied())
                    .find(ok)
            };
            here.or_else(above).or_else(below)
        };
        let unfolded = self.sel.is_some_and(|i| self.is_unfolded(i));
        let was_gen = self.gen;
        self.live.prev = Some((was_gen, old.keys.clone()));
        self.gen = self.gen.wrapping_add(1);
        self.error = None;
        let had_sel = self.sel.is_some();
        self.sel = match self.sel {
            Some(s) => land(s, true).or_else(|| shown.first_selection()),
            None => shown.first_selection(),
        };
        // The selected line keeps its screen row (a line that fell takes
        // it); without one the top line stays on top.
        let anchor_now = if had_sel {
            self.sel
        } else {
            land(anchor_at, false)
        };
        if let Some(i) = anchor_now {
            self.offset = i.saturating_sub(screen_row);
        }
        self.unfolded = None;
        if unfolded {
            if let Some(i) = self.sel {
                if matches!(shown.lines.get(i).and_then(Line::act), Some(Act::Import)) {
                    self.unfolded = Some((self.gen, i));
                }
            }
        }
        self.live.marks = marks;
        self.live.unseen = unseen;
        let shown = Arc::new(shown);
        self.cache.retain(|s| s.key != shown.key);
        self.cache.push_back(Arc::clone(&shown));
        while self.cache.len() > CACHE {
            self.cache.pop_front();
        }
        self.shown = Some(shown);
        self.clamp();
    }

    /// QA-EG5-6: a live answer whose newest sample no longer lists the
    /// selected request keeps it, after the section's last request row with
    /// the note [`PINNED_NOTE`], so the selection (and the preview) stay on
    /// it; it goes at the next update once the selection has left it.
    fn pin_selected(&self, old: &Shown, mut new: Shown) -> Shown {
        let Some(i) = self.sel else { return new };
        let (Some(line), Some(key)) = (old.lines.get(i), old.keys.get(i)) else {
            return new;
        };
        if !matches!(line.act(), Some(Act::Request(_))) || new.keys.contains(key) {
            return new;
        }
        let at = new
            .lines
            .iter()
            .rposition(|l| matches!(l.act(), Some(Act::Request(_))))
            .or_else(|| {
                new.lines.iter().position(|l| {
                    matches!(
                        l,
                        Line::Rule {
                            title: "Requests",
                            ..
                        }
                    )
                })
            })
            .map(|p| p + 1);
        let Some(at) = at else { return new };
        let mut line = line.clone();
        if let Line::Row { tail, .. } = &mut line {
            *tail = Some(PINNED_NOTE.to_owned());
        }
        new.lines.insert(at, line);
        new.keys.insert(at, key.clone());
        let shift = |p: Option<usize>| p.map(|p| if p >= at { p + 1 } else { p });
        new.next_at = shift(new.next_at);
        new.facts_at = shift(new.facts_at);
        Self::unhide_pinned(&mut new, at + 1);
        new
    }

    /// QA-EG5-12: the pinned row is shown, so the section's exact `+N more`
    /// right under it (at `more_at`) counts one row less; at zero it goes.
    /// A bounded `more…` stays as it is.
    fn unhide_pinned(new: &mut Shown, more_at: usize) {
        let Some(Line::Row { segs, act, .. }) = new.lines.get_mut(more_at) else {
            return;
        };
        if !matches!(act, Act::MoreRequests | Act::Disabled(_)) {
            return;
        }
        let Some(first) = segs.first_mut() else {
            return;
        };
        let Some(n) = first
            .text
            .strip_prefix('+')
            .and_then(|t| t.strip_suffix(" more"))
            .and_then(|t| t.parse::<u64>().ok())
        else {
            return;
        };
        if n > 1 {
            let more = format!("+{} more", n - 1);
            if let Act::Disabled(why) = act {
                *why = format!("{more} · filter to narrow");
            }
            first.text = more;
            return;
        }
        new.lines.remove(more_at);
        if more_at < new.keys.len() {
            new.keys.remove(more_at);
        }
        let shift = |p: Option<usize>| p.map(|p| if p > more_at { p - 1 } else { p });
        new.next_at = shift(new.next_at);
        new.facts_at = shift(new.facts_at);
    }

    /// The line of the card on screen that `line` of generation `gen` was
    /// (a live apply moved it; rule 3); `None` when it went away or the
    /// generation is not the one just replaced.
    pub fn remap(&self, gen: u32, line: usize) -> Option<usize> {
        if gen == self.gen {
            return Some(line);
        }
        let (was, keys) = self.live.prev.as_ref()?;
        if *was != gen {
            return None;
        }
        let key = keys.get(line)?;
        self.shown.as_ref()?.keys.iter().position(|k| k == key)
    }

    /// True when line `i` carries the `+` marker.
    pub fn is_new(&self, i: usize) -> bool {
        self.live.marks.get(i).is_some_and(Option::is_some)
    }

    /// The user pressed a key or clicked: the `+` marks clear (rule 6);
    /// true when any showed.
    pub fn acknowledge(&mut self) -> bool {
        let any = self.live.marks.iter().any(Option::is_some);
        self.live.marks.fill(None);
        any
    }

    /// The `N new ↓`/`↑` badge: new lines not yet seen in the viewport.
    pub fn badge(&self) -> live::Badge {
        let page = usize::from(self.view_rows.max(1));
        let mut badge = live::Badge::default();
        for (i, u) in self.live.unseen.iter().enumerate() {
            if !*u {
                continue;
            }
            if i < self.offset {
                badge.above += 1;
            } else if i >= self.offset + page {
                badge.below += 1;
            }
        }
        badge
    }

    /// The badge was clicked: scrolls to the first new line (the selection
    /// does not move) and clears the badge.
    pub fn show_new(&mut self) {
        if let Some(first) = self.live.unseen.iter().position(|u| *u) {
            let n = self.shown.as_ref().map_or(0, |s| s.lines.len());
            let max = n.saturating_sub(usize::from(self.view_rows.max(1)));
            // The section's rule above it stays in view.
            self.offset = first.saturating_sub(1).min(max);
        }
        self.live.unseen.fill(false);
    }

    /// Lines inside the viewport are seen (the badge stops counting them).
    fn see(&mut self) {
        let page = usize::from(self.view_rows.max(1));
        let end = self.offset.saturating_add(page);
        for u in self.live.unseen.iter_mut().take(end).skip(self.offset) {
            *u = false;
        }
    }

    /// The node the card stands on.
    pub fn standing(&self) -> Option<&EntityRef> {
        self.trail.last().map(|c| &c.key).or(self.tree_key.as_ref())
    }

    /// The card on screen is the standing node's (its rows may run).
    pub fn current(&self) -> bool {
        match (&self.shown, self.standing()) {
            (Some(s), Some(k)) => s.key == *k,
            _ => false,
        }
    }

    /// A card for the standing node is being read (a live re-ask of the
    /// card on screen does not count: nothing dims, P6).
    pub fn loading(&self) -> bool {
        self.pending.is_some() && !(self.pending_live && self.current())
    }

    /// The standing node's card could not be read: the reason (raw).
    pub fn error_here(&self) -> Option<&str> {
        let k = self.standing()?;
        self.error
            .as_ref()
            .filter(|(e, _)| e == k)
            .map(|(_, why)| why.as_str())
    }

    /// Forgets the standing node's error so [`CardState::want`] asks again
    /// (`nav.confirm` or a click on the error state); true if there was one.
    pub fn retry(&mut self) -> bool {
        if self.error_here().is_none() {
            return false;
        }
        self.error = None;
        // Asked again even when an older card of this node is on screen.
        self.stale = true;
        true
    }

    /// True when `mask` is revealed.
    pub fn is_revealed(&self, mask: &Mask) -> bool {
        self.revealed.contains(&mask.id)
    }

    /// Reveals line `i`'s masked values (or masks them again); `None` when
    /// the line has none, else whether they now show.
    pub fn toggle_reveal(&mut self, i: usize) -> Option<bool> {
        let id = self.shown.as_ref()?.lines.get(i)?.mask()?.id.clone();
        if self.revealed.remove(&id) {
            self.revealed_order.retain(|x| *x != id);
            return Some(false);
        }
        while self.revealed.len() >= MAX_REVEALED {
            match self.revealed_order.pop_front() {
                Some(old) => {
                    self.revealed.remove(&old);
                }
                None => break,
            }
        }
        self.revealed.insert(id.clone());
        self.revealed_order.push_back(id);
        Some(true)
    }

    /// True when line `i` of the card on screen is the unfolded import.
    pub fn is_unfolded(&self, i: usize) -> bool {
        self.unfolded == Some((self.gen, i))
    }

    /// Unfolds the selected import row (its whole command under it), or
    /// folds it again; `None` when the selection is not an import, else
    /// whether it is now unfolded (MAP-03).
    pub fn toggle_unfold(&mut self) -> Option<bool> {
        let i = self.sel?;
        if !matches!(self.selected_line()?.act()?, Act::Import) {
            return None;
        }
        let open = !self.is_unfolded(i);
        self.unfolded = open.then_some((self.gen, i));
        self.clamp();
        Some(open)
    }

    /// Lines drawn under the selected row: an unfolded import's command,
    /// else a selected row's muted second line (the scroll keeps them in
    /// view, MAP-03).
    fn rows_under_selection(&self) -> usize {
        let Some(Line::Row { more, .. }) = self.selected_line() else {
            return 0;
        };
        match self.sel {
            Some(i) if self.is_unfolded(i) => {
                // The draw's own wrap width: the list's width less the
                // 3-cell indent (UA2 fix round: a narrow lens card).
                let cols = match self.view_cols {
                    0 => UNFOLD_MIN_COLS,
                    w => w,
                };
                unfold_lines(more.as_deref(), cols.saturating_sub(3)).len()
            }
            _ => usize::from(more.is_some()),
        }
    }

    /// The card on screen is the standing node's and lists discovered URLs
    /// (its `URLs` row, ST0.d: read before the service's results load).
    pub fn lists_urls(&self) -> bool {
        self.current()
            && self
                .shown
                .as_ref()
                .is_some_and(|s| s.lines.iter().any(|l| matches!(l.act(), Some(Act::Urls))))
    }

    /// The selected line.
    pub fn selected_line(&self) -> Option<&Line> {
        let shown = self.shown.as_ref()?;
        shown.lines.get(self.sel?)
    }

    /// The tree's selection is now `key`: the trail resets (the tree is the
    /// authority, §8). True if it changed.
    pub fn follow_tree(&mut self, key: Option<EntityRef>) -> bool {
        if self.tree_key == key {
            return false;
        }
        self.tree_key = key;
        self.trail.clear();
        self.forward.clear();
        self.error = None;
        self.exchange = false;
        true
    }

    /// The key to ask the engine for, if the standing node has no card on
    /// screen and none in flight. A cached card lands at once instead.
    pub fn want(&mut self) -> Option<EntityRef> {
        let key = self.standing()?.clone();
        self.live.ask_live = false;
        if self.pending.as_ref().is_some_and(|(_, k)| *k == key) {
            return None;
        }
        if self.stale {
            self.stale = false;
            self.live.due = false;
            self.error = None;
            return Some(key);
        }
        // P6: a live re-ask of the card on screen (its answer is parked).
        if self.live.due {
            self.live.due = false;
            if self.current() {
                self.live.ask_live = true;
                return Some(key);
            }
        }
        if self.current() && self.shown.as_ref().is_some_and(|s| s.key == key) {
            return None;
        }
        if self.error.as_ref().is_some_and(|(k, _)| *k == key) {
            return None;
        }
        if let Some(hit) = self.cache.iter().rev().find(|s| s.key == key).cloned() {
            self.put(hit);
            return None;
        }
        Some(key)
    }

    /// A request for `key` went out as `id`.
    pub fn sent(&mut self, id: RequestId, key: EntityRef) {
        self.pending = Some((id, key));
        self.pending_live = std::mem::take(&mut self.live.ask_live);
    }

    /// The engine answered `request`: what it was for and whether it was a
    /// live re-ask; `None` if it was not ours (stale).
    pub fn take_reply(&mut self, request: RequestId) -> Option<(EntityRef, bool)> {
        match &self.pending {
            Some((id, k)) if *id == request => {
                let k = k.clone();
                self.pending = None;
                Some((k, std::mem::take(&mut self.pending_live)))
            }
            _ => None,
        }
    }

    /// The answer for `key` failed.
    pub fn failed(&mut self, key: EntityRef, why: String) {
        self.error = Some((key, why));
    }

    /// True when the user opened the certificate names of `key`'s card
    /// (on screen or among the last cards): a re-read keeps them open.
    pub fn names_open(&self, key: &EntityRef) -> bool {
        self.shown
            .iter()
            .chain(self.cache.iter())
            .any(|s| s.key == *key && s.names_open)
    }

    /// Opens the certificate names (the selected `+N more` row) or folds
    /// them again (`show fewer`); `None` off such a row, else whether
    /// every name is listed now (QA-2914). The selection lands on the
    /// first name that came into view, or on `+N more` after a fold.
    pub fn toggle_names(&mut self) -> Option<bool> {
        let at = self.sel?;
        let Some(Act::Names { open }) = self.selected_line()?.act() else {
            return None;
        };
        let open = !*open;
        let new = self.shown.as_ref()?.with_names(open);
        let sel = if open {
            // The row `+N more` stood on is the first name it hid.
            Some(at)
        } else {
            new.lines
                .iter()
                .position(|l| matches!(l.act(), Some(Act::Names { .. })))
        };
        self.land(new);
        if let Some(i) = sel {
            self.select(i);
        }
        Some(open)
    }

    /// Lands `shown` (built for the standing node).
    pub fn land(&mut self, shown: Shown) {
        let shown = Arc::new(shown);
        self.cache.retain(|s| s.key != shown.key);
        self.cache.push_back(Arc::clone(&shown));
        while self.cache.len() > CACHE {
            self.cache.pop_front();
        }
        self.put(shown);
    }

    fn put(&mut self, shown: Arc<Shown>) {
        let same = self.shown.as_ref().is_some_and(|s| s.key == shown.key);
        let unfolded = self.sel.is_some_and(|i| self.is_unfolded(i));
        self.unfolded = None;
        let restore = self
            .trail
            .last()
            .filter(|c| c.key == shown.key)
            .map(|c| c.saved)
            .filter(|(s, _)| s.is_some());
        self.error = None;
        self.gen = self.gen.wrapping_add(1);
        if same {
            // QA-2251: a re-read of the same node may add or drop rows above
            // the selection; the selection follows the row it stood on (the
            // same action), never the index, so `Enter` right after a
            // refresh runs what the user selected.
            // Two rows may run the same action (two import or job rows):
            // the identical line wins, so the selection (and an unfolded
            // import) never jumps to the first of them (UA2, MAP-03).
            let was = self.selected_line().cloned();
            if let Some(act) = was.as_ref().and_then(Line::act) {
                let exact = was
                    .as_ref()
                    .and_then(|w| shown.lines.iter().position(|l| l == w));
                match exact.or_else(|| shown.lines.iter().position(|l| l.act() == Some(act))) {
                    Some(i) => self.sel = Some(i),
                    None => self.sel = None,
                }
            }
        } else {
            match restore {
                Some((sel, off)) => {
                    self.sel = sel;
                    self.offset = off;
                }
                None => {
                    self.sel = shown.first_selection();
                    self.offset = 0;
                }
            }
        }
        // Clamp to the new lines.
        let n = shown.lines.len();
        if self.sel.is_some_and(|s| s >= n) || self.sel.is_none() {
            self.sel = shown.first_selection();
        }
        self.offset = self.offset.min(n.saturating_sub(1));
        self.shown = Some(shown);
        // A landing (not a live apply) starts with nothing marked new.
        self.live.marks = vec![None; n];
        self.live.unseen = vec![false; n];
        self.live.prev = None;
        self.live.parked = None;
        // A re-read keeps the import the user unfolded (it follows the
        // selection, like the row itself).
        if same && unfolded {
            if let Some(i) = self.sel {
                if matches!(self.selected_line().and_then(Line::act), Some(Act::Import)) {
                    self.unfolded = Some((self.gen, i));
                }
            }
        }
        self.clamp();
    }

    /// Moves the selection by `delta` selectable rows.
    pub fn move_by(&mut self, delta: i64) {
        let Some(shown) = self.shown.as_ref() else {
            return;
        };
        let sel: Vec<usize> = shown
            .lines
            .iter()
            .enumerate()
            .filter(|(_, l)| l.selectable())
            .map(|(i, _)| i)
            .collect();
        if sel.is_empty() {
            return;
        }
        let at = self
            .sel
            .and_then(|s| sel.iter().position(|i| *i == s))
            .unwrap_or(0);
        let at = i64::try_from(at).unwrap_or(0).saturating_add(delta);
        let last = i64::try_from(sel.len() - 1).unwrap_or(0);
        let k = usize::try_from(at.clamp(0, last)).unwrap_or(0);
        self.sel = sel.get(k).copied();
        self.clamp();
    }

    /// Selects line `i` when it is selectable.
    pub fn select(&mut self, i: usize) -> bool {
        let ok = self
            .shown
            .as_ref()
            .and_then(|s| s.lines.get(i))
            .is_some_and(Line::selectable);
        if ok {
            self.sel = Some(i);
            self.clamp();
        }
        ok
    }

    /// Scrolls the card without moving the selection (the wheel).
    pub fn scroll_by(&mut self, delta: i32) {
        let n = self.shown.as_ref().map_or(0, |s| s.lines.len());
        let max = n.saturating_sub(usize::from(self.view_rows.max(1)));
        let next = i64::try_from(self.offset)
            .unwrap_or(0)
            .saturating_add(i64::from(delta));
        self.offset = usize::try_from(next.max(0)).unwrap_or(0).min(max);
        self.see();
    }

    fn clamp(&mut self) {
        let page = usize::from(self.view_rows.max(1));
        let n = self.shown.as_ref().map_or(0, |s| s.lines.len());
        // The lines drawn under the selected row count as card lines here,
        // so an unfolded import never unfolds off the bottom (MAP-03).
        let under = self.rows_under_selection();
        self.offset = self.offset.min((n + under).saturating_sub(page));
        if let Some(s) = self.sel {
            if s < self.offset {
                // Keep the section's rule in view above its first row.
                self.offset = s.saturating_sub(1);
            } else if s + under >= self.offset + page {
                self.offset = (s + under + 1).saturating_sub(page).min(s);
            }
        }
        self.see();
    }

    /// Records the card list's height and width (true if either changed).
    pub fn set_view(&mut self, rows: u16, cols: u16) -> bool {
        if self.view_rows == rows && self.view_cols == cols {
            return false;
        }
        self.view_rows = rows;
        self.view_cols = cols;
        self.clamp();
        true
    }

    /// Drills into `node` (not a tree row): the trail grows; true if it
    /// moved. The trail stops at [`MAX_TRAIL`].
    pub fn push(&mut self, node: EntityRef, title: String) -> bool {
        if self.standing().is_some_and(|k| *k == node) {
            return false;
        }
        if let Some(last) = self.trail.last_mut() {
            last.saved = (self.sel, self.offset);
        } else {
            self.saved_root = (self.sel, self.offset);
        }
        if self.trail.len() >= MAX_TRAIL {
            self.trail.remove(0);
        }
        let kind = crumb_kind(&node);
        self.trail.push(Crumb {
            key: node,
            title,
            kind,
            saved: (None, 0),
        });
        self.forward.clear();
        self.error = None;
        self.exchange = false;
        true
    }

    /// Back one node; false with no trail (focus goes to the tree).
    pub fn back(&mut self) -> bool {
        let Some(mut gone) = self.trail.pop() else {
            return false;
        };
        gone.saved = (self.sel, self.offset);
        self.forward.push(gone);
        self.restore_here();
        true
    }

    /// Forward one node; false when there is none.
    pub fn forward(&mut self) -> bool {
        let Some(next) = self.forward.pop() else {
            return false;
        };
        if let Some(last) = self.trail.last_mut() {
            last.saved = (self.sel, self.offset);
        } else {
            self.saved_root = (self.sel, self.offset);
        }
        self.trail.push(next);
        self.restore_here();
        true
    }

    /// Goes to trail depth `depth` (0: the tree's node).
    pub fn go_to_depth(&mut self, depth: usize) -> bool {
        if depth >= self.trail.len() {
            return false;
        }
        while self.trail.len() > depth {
            if !self.back() {
                break;
            }
        }
        true
    }

    /// After back/forward: the cached card of the standing node (with its
    /// saved row) lands at once when it is cached.
    fn restore_here(&mut self) {
        self.error = None;
        self.exchange = false;
        let saved = match self.trail.last() {
            Some(c) => c.saved,
            None => self.saved_root,
        };
        let key = self.standing().cloned();
        if let Some(hit) = key
            .as_ref()
            .and_then(|k| self.cache.iter().rev().find(|s| &s.key == k).cloned())
        {
            self.gen = self.gen.wrapping_add(1);
            self.shown = Some(hit);
            self.sel = saved.0;
            self.offset = saved.1;
            if self.sel.is_none() {
                self.sel = self.shown.as_ref().and_then(|s| s.first_selection());
            }
            self.clamp();
        }
    }

    /// The request the preview shows: the selected request row, else the
    /// card's newest request.
    pub fn subject(&self) -> Option<HistoryId> {
        if !self.current() {
            return self.loaded.as_ref().map(|l| l.record.summary.id);
        }
        match self.selected_line().and_then(Line::act) {
            Some(Act::Request(id)) => Some(*id),
            _ => self.shown.as_ref().and_then(|s| s.requests.last().copied()),
        }
    }

    /// The loaded record of the preview subject (the old one while the new
    /// loads).
    pub fn loaded_for(&self, id: HistoryId) -> Option<&Loaded> {
        self.loaded.as_ref().filter(|l| l.record.summary.id == id)
    }

    /// The previewed exchange while the preview shows it as the message
    /// role's two panes (any view but the brief glance, §7.5): they take
    /// the caret, a selection and every view of the role.
    pub fn preview_panes(&self) -> Option<&Loaded> {
        if self.exchange || self.peek.view != crate::tools::peek::PeekView::Raw {
            return None;
        }
        self.subject().and_then(|id| self.loaded_for(id))
    }

    /// The loaded record of the preview subject, for writing (the opened
    /// exchange's viewers): `None` while another request's record is still
    /// the loaded one, so a key, wheel or click never acts on a request the
    /// exchange is not showing (QA-2252).
    pub fn subject_loaded_mut(&mut self) -> Option<&mut Loaded> {
        let id = self.subject()?;
        self.loaded.as_mut().filter(|l| l.record.summary.id == id)
    }

    /// The record the preview wants loaded, if it is neither loaded nor in
    /// flight.
    pub fn want_record(&self) -> Option<HistoryId> {
        let id = self.subject()?;
        if self
            .loaded
            .as_ref()
            .is_some_and(|l| l.record.summary.id == id)
            || self.load.is_some_and(|(_, h)| h == id)
            || self.load_error.as_ref().is_some_and(|(h, _)| *h == id)
        {
            return None;
        }
        Some(id)
    }

    /// A record answer; true if it was ours.
    pub fn on_record(
        &mut self,
        request: RequestId,
        result: &Result<Option<Box<HistoryRecord>>, String>,
    ) -> bool {
        let Some((id, hid)) = self.load else {
            return false;
        };
        if id != request {
            return false;
        }
        self.load = None;
        match result {
            Ok(Some(rec)) => self.set_record(rec.clone()),
            Ok(None) => self.load_error = Some((hid, "This request was deleted".into())),
            Err(e) => self.load_error = Some((hid, e.clone())),
        }
        true
    }

    /// Puts `record` in the preview.
    pub fn set_record(&mut self, record: Box<HistoryRecord>) {
        self.load_error = None;
        // The view chosen on the last request stays on the next one.
        let was = self.loaded.take();
        let pane = |msg: &hexe_core::http::HttpMessage, was: Option<&Pane>| {
            let mut p = Pane::viewer();
            p.set_message(msg);
            if let Some(was) = was {
                p.keep_view_of(was);
            }
            p
        };
        let took = crate::tools::peek::response_took(&record.summary, true);
        self.loaded = Some(Loaded {
            request: pane(&record.request, was.as_ref().map(|l| &l.request)),
            response: record.response.as_ref().map(|m| {
                let mut p = pane(m, was.as_ref().and_then(|l| l.response.as_ref()));
                // The bottom bar's time.
                p.set_time(took);
                p
            }),
            record,
        });
    }
}

#[cfg(test)]
mod job_text_tests {
    use super::job_text;

    /// Playtest F4: a Jobs-form job (label = tool) reads its tool once.
    #[test]
    fn a_job_labelled_by_its_tool_names_it_once() {
        assert_eq!(job_text("subfinder", "subfinder"), " subfinder");
        assert_eq!(
            job_text("nxc", "nxc: smb enumeration"),
            " nxc: smb enumeration"
        );
        assert_eq!(
            job_text("ffuf", "content discovery"),
            " ffuf: content discovery"
        );
    }
}
