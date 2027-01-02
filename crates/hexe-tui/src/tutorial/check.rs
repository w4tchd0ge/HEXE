//! The fixed set of named state checks (`tour.md` §6.2): the only way a
//! Do step (or the `then` of a Press) reads the app. Each is a pure function
//! over a [`Probe`], a snapshot the app takes after a state change (never in
//! render); there is no free code and no closure in the data, only these
//! variants, parsed from their spec spelling (`filter shows only status
//! 5xx`, `view is traffic › exchange › raw`).

/// What the active tool reports for the checks
/// ([`crate::tools::TutorialFacts::tutorial_facts`]); everything is optional,
/// a tool fills in what it has.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ToolFacts {
    /// The tool's view below its lens (`exchange`, `exchange › raw`,
    /// `scans`); empty for its main view.
    pub view: String,
    /// The selected row: its id, when it has one, and its label (a path, a
    /// setting key).
    pub selection: Option<Selected>,
    /// The shown list.
    pub list: Option<ListFacts>,
    /// The request a Recast item or an opened exchange holds.
    pub request: Option<Vec<u8>>,
    /// The response shown with it.
    pub response: Option<Vec<u8>>,
    /// Attempts of the shown Recast item.
    pub attempts: Option<usize>,
    /// The attempt shown (1 the first), `None` on the item's own draft.
    pub attempt_shown: Option<usize>,
    /// Findings in the project (the Findings tool knows).
    pub findings: Option<usize>,
    /// Settings rows whose shown value differs from the stored one.
    pub settings_changed: Vec<String>,
    /// The newest scan task's state (`running`, `done`, …).
    pub task_state: Option<String>,
    /// Tools an edit was applied through, as far as the tool knows.
    pub edits_applied: Vec<String>,
    /// How the shown message is drawn (`brief`, `raw`, `hex`), at every
    /// width (the exchange column from 100 cells included).
    pub msg_view: Option<String>,
    /// Members of the shown Recast item's group that hold an attempt.
    pub group_attempts: Option<usize>,
    /// Scan tasks in the project.
    pub tasks: Option<usize>,
    /// Scan tasks that ran with a saved recipe.
    pub recipe_tasks: Option<usize>,
    /// The newest scan task's check id (`reflected-input`), once its
    /// record is in.
    pub task_check: Option<String>,
    /// `{{name}}`s the shown Recast attempt left as typed (QA-2431);
    /// `None` on the item's own draft.
    pub withheld: Option<usize>,
    /// The shown Recast item has an attempt that left a `{{name}}` as
    /// typed and a later one that filled its variables and left none.
    pub withheld_then_filled: bool,
    /// The entity shown (the Map card) carries a tag (EG5b).
    pub entity_tagged: bool,
    /// Traffic is filtered by a tag and the selected request has it (TAGS).
    pub found_by_tag: bool,
    /// The Transmuter recipe view's last completed final bake (not a step
    /// preview): `recipe output is` (TX-T8).
    /// As a [`digest`] (length and hash): the facts are read after every
    /// action, and an output can be 64 MiB (QA TX-T8 #8).
    pub recipe_output: Option<(usize, u64)>,
    /// Transforms in the Transmuter panels chain (the from-panels tip).
    pub panel_steps: Option<usize>,
}

/// The length and a hash of `bytes`: what `recipe output is` compares, so
/// the facts never copy an output.
pub fn digest(bytes: &[u8]) -> (usize, u64) {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    bytes.hash(&mut h);
    (bytes.len(), h.finish())
}

/// A selected row.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Selected {
    /// Its id (`#11`), if it has one.
    pub id: Option<u64>,
    /// Its label: a request's path, a setting's key.
    pub label: String,
}

/// The shown list of a tool.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ListFacts {
    /// Rows matching the filter, when known.
    pub shown: Option<u64>,
    /// Rows without the filter, when known.
    pub total: Option<u64>,
    /// The shown rows when the tool holds them all.
    pub rows: Option<Vec<RowFact>>,
    /// The filter prompt has the keyboard (being typed in, not applied
    /// yet): no `filter shows` check holds then (QA-1921).
    pub editing: bool,
    /// The filter or search text (as typed so far while `editing`, else
    /// the applied one): `search is` reads it (QA-2301).
    pub query: String,
    /// Rows are hidden only by the view's own hide list (the Proxy
    /// history's `assets`, playtest B8), nothing the user set: `filter
    /// shows all` holds, as it does once the user's own filters are off
    /// by whatever route (QA-2903).
    pub list_only: bool,
    /// The list is still reading its count or first page off the UI thread
    /// (QA-TUT-1): a scripted move that needs a row (`nav.top` after a
    /// restore) waits for this to clear, so a selection has settled before
    /// the step's start is read. A tool that lists no rows keeps it `false`.
    pub loading: bool,
}

/// Most rows a tool lists for the checks (the Map's tree, U9).
pub const MAX_ROW_FACTS: usize = 2_000;

/// One shown row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RowFact {
    /// Its id (`#11`).
    pub id: Option<u64>,
    /// Its response status.
    pub status: Option<u16>,
    /// Its path (with the query).
    pub path: String,
    /// The row is open (a Map tree row expanded into its children, EG5:
    /// `row expanded`; a list row never is).
    pub expanded: bool,
}

/// The app as the checks see it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Probe {
    /// The lens shown (`traffic`, `map`), or the tool's config id when it
    /// has none (`recast`, `settings`).
    pub lens: String,
    /// The open overlay's name (`help`, `palette`, `go menu`, `space menu`,
    /// `mode menu`, `menu`, `dialog`, …), `None` when none is open.
    pub overlay: Option<&'static str>,
    /// The active tool's facts.
    pub tool: ToolFacts,
    /// The hot insertion point's label (`param.value q`), in insertion mode.
    pub point: Option<String>,
    /// A cheap fingerprint of the navigation state (for `Esc` leaving when
    /// it changed nothing).
    pub nav: u64,
}

impl Probe {
    /// `lens › view`, the path `view is` compares with.
    pub fn view_path(&self) -> String {
        if self.tool.view.is_empty() {
            self.lens.clone()
        } else {
            format!("{} › {}", self.lens, self.tool.view)
        }
    }
}

/// What relative checks compare with: the probe at the step's start.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Baseline {
    /// The selection then.
    pub selection: Option<Selected>,
    /// Findings then.
    pub findings: Option<usize>,
    /// Attempts then.
    pub attempts: Option<usize>,
    /// The hot point then.
    pub point: Option<String>,
    /// Scan tasks then.
    pub tasks: Option<usize>,
    /// The overlay open then ([`Probe::overlay`]).
    pub overlay: Option<&'static str>,
}

impl Baseline {
    /// The baseline of `probe`.
    pub fn of(probe: &Probe) -> Self {
        Self {
            selection: probe.tool.selection.clone(),
            findings: probe.tool.findings,
            attempts: probe.tool.attempts,
            point: probe.point.clone(),
            tasks: probe.tool.tasks,
            overlay: probe.overlay,
        }
    }
}

/// `selection is …`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SelectionTarget {
    /// Differs from the step's start.
    Moved,
    /// Row `#n`.
    Id(u64),
    /// A path starting with this (`path /api/v1/cart`).
    Path(String),
    /// A label containing this (`theme`).
    Label(String),
}

/// `filter shows …`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FilterTarget {
    /// Exactly `n` rows.
    Rows(u64),
    /// Every row (no filter narrows it).
    All,
    /// Only rows of status class `n`xx (at least one).
    OnlyStatus(u16),
    /// Only rows whose path contains this (at least one).
    OnlyPath(String),
}

/// `… count is N` or `+N` (relative to the step's start).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Count {
    /// Exactly.
    Exactly(usize),
    /// This many more than at the step's start.
    More(usize),
    /// At least this many (`at least N`).
    AtLeast(usize),
}

impl Count {
    fn parse(s: &str) -> Result<Self, String> {
        let s = s.trim();
        if let Some(n) = s.strip_prefix("at least ") {
            return n
                .trim()
                .parse()
                .map(Count::AtLeast)
                .map_err(|_| format!("bad count `{s}`"));
        }
        match s.strip_prefix('+') {
            Some(n) => n.parse().map(Count::More),
            None => s.parse().map(Count::Exactly),
        }
        .map_err(|_| format!("bad count `{s}`"))
    }

    fn holds(self, now: Option<usize>, then: Option<usize>) -> bool {
        match (self, now) {
            (Count::Exactly(n), Some(v)) => v == n,
            (Count::More(n), Some(v)) => v == then.unwrap_or(0).saturating_add(n),
            (Count::AtLeast(n), Some(v)) => v >= n,
            (_, None) => false,
        }
    }
}

/// Which message `body contains` reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Which {
    /// The request.
    Request,
    /// The response.
    Response,
}

/// One named check (the fixed set, `tour.md` §6.2).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NamedCheck {
    /// `selection is …`.
    SelectionIs(SelectionTarget),
    /// `filter shows …`.
    FilterShows(FilterTarget),
    /// `row expanded <path>`: a visible row of that path is open (the Map
    /// tree's row expanded into its methods, EG5 §10 item 14).
    RowExpanded(String),
    /// `body contains [request|response] <bytes>`.
    BodyContains(Which, String),
    /// `attempt count is N`.
    AttemptCountIs(Count),
    /// `attempt shown is N`: the shown Recast attempt (QA-2305: the step
    /// back to the first cast holds there for the look that follows).
    AttemptShownIs(usize),
    /// `view is <path>` or `view is no overlay` / `view is <overlay>`.
    ViewIs(String),
    /// `finding count is N` / `+N`.
    FindingCountIs(Count),
    /// `point is <label>`; `point is not start` (moved off the start).
    PointIs(Option<String>),
    /// `setting changed <key>`.
    SettingChanged(String),
    /// `task state is <state>`.
    TaskStateIs(String),
    /// `edit applied <tool>`.
    EditApplied(String),
    /// `message view is <brief|raw|hex>`.
    MessageViewIs(String),
    /// `response status is <n>xx`: the shown response's status class.
    ResponseStatusIs(u16),
    /// `response holds a foreign account`: the shown response carries a
    /// record of a demo-shop user other than the signed-in one
    /// ([`hexe_core::demo::FOREIGN_ACCOUNT_MARKERS`]).
    ForeignRecord,
    /// `group attempts is N`: members of the shown group with an attempt.
    GroupAttemptsIs(Count),
    /// `task count is N`.
    TaskCountIs(Count),
    /// `recipe tasks is N`: scan tasks run with a saved recipe.
    RecipeTasksIs(Count),
    /// `a withheld variable fills`: the shown Recast item has an attempt
    /// that left a `{{name}}` as typed and a later one that filled its
    /// variables and left none (`variables.md`).
    WithheldFills,
    /// `search is <text>`: the whole text was typed into the list's filter
    /// or search and applied (never a prefix while it is still being
    /// typed, QA-2301).
    SearchIs(String),
    /// `scan started is [not] <check id>`: a scan task started during the
    /// step and the newest one runs (or, with `not`, does not run) the
    /// check with this id (QA-2083).
    ScanStarted {
        /// The check's id (`reflected-input`).
        check: String,
        /// `not`: another check.
        not: bool,
    },
    /// `entity has tag`: the entity shown carries any tag (EG5b, the
    /// practice task `Tag a host you will come back to`).
    EntityHasTag,
    /// `request found by tag`: Traffic is filtered by one tag and the
    /// selected request carries it (TAGS, the practice task).
    FoundByTag,
    /// `recipe output is <bytes>`: the Transmuter recipe view's last
    /// completed final bake equals the bytes (TX-T8, practice 8).
    RecipeOutputIs(String),
    /// `issue source is <active|passive>`: the Scanner's selected issue
    /// came from that source (SC2, the practice task `Find a passive
    /// issue`).
    IssueSourceIs(String),
}

/// Overlays `view is` can name.
pub const OVERLAYS: &[&str] = &[
    "help",
    "palette",
    "go menu",
    "mode menu",
    "space menu",
    "menu",
    "dialog",
    "projects",
    "walkthrough",
    "terminal",
    "apprentice",
    "go to id",
    "tutorial",
];

impl NamedCheck {
    /// Parses one check in its spec spelling.
    pub fn parse(s: &str) -> Result<Self, String> {
        let s = s.trim();
        let rest = |p: &str| s.strip_prefix(p).map(str::trim);
        if let Some(r) = rest("selection is") {
            let t = if r == "moved" {
                SelectionTarget::Moved
            } else if let Some(n) = r.strip_prefix('#') {
                SelectionTarget::Id(n.parse().map_err(|_| format!("bad row `{r}`"))?)
            } else if let Some(p) = r.strip_prefix("path ") {
                SelectionTarget::Path(p.trim().to_owned())
            } else if r.is_empty() {
                return Err("`selection is` needs a target".into());
            } else {
                SelectionTarget::Label(r.to_owned())
            };
            return Ok(Self::SelectionIs(t));
        }
        if let Some(r) = rest("filter shows") {
            let t = if r == "all" {
                FilterTarget::All
            } else if let Some(c) = r.strip_prefix("only status ") {
                let c = c.trim();
                let class = c
                    .strip_suffix("xx")
                    .and_then(|d| d.parse::<u16>().ok())
                    .filter(|d| (1..=5).contains(d))
                    .ok_or_else(|| format!("bad status class `{c}`"))?;
                FilterTarget::OnlyStatus(class)
            } else if let Some(p) = r.strip_prefix("only path ") {
                FilterTarget::OnlyPath(p.trim().to_owned())
            } else if let Some(n) = r.strip_suffix(" rows") {
                FilterTarget::Rows(n.trim().parse().map_err(|_| format!("bad rows `{r}`"))?)
            } else {
                return Err(format!("bad filter target `{r}`"));
            };
            return Ok(Self::FilterShows(t));
        }
        if let Some(r) = rest("row expanded ") {
            if r.is_empty() {
                return Err("`row expanded` needs a path".into());
            }
            return Ok(Self::RowExpanded(r.to_owned()));
        }
        if let Some(r) = rest("body contains") {
            let (which, bytes) = if let Some(b) = r.strip_prefix("response ") {
                (Which::Response, b)
            } else {
                (Which::Request, r.strip_prefix("request ").unwrap_or(r))
            };
            if bytes.is_empty() {
                return Err("`body contains` needs bytes".into());
            }
            return Ok(Self::BodyContains(which, bytes.to_owned()));
        }
        if let Some(r) = rest("attempt shown is") {
            return Ok(Self::AttemptShownIs(
                r.parse().map_err(|_| format!("bad attempt `{r}`"))?,
            ));
        }
        if let Some(r) = rest("attempt count is") {
            return Ok(Self::AttemptCountIs(Count::parse(r)?));
        }
        if let Some(r) = rest("finding count is") {
            return Ok(Self::FindingCountIs(Count::parse(r)?));
        }
        if let Some(r) = rest("view is") {
            if r.is_empty() {
                return Err("`view is` needs a view".into());
            }
            return Ok(Self::ViewIs(r.to_owned()));
        }
        if let Some(r) = rest("point is") {
            return Ok(Self::PointIs(match r {
                "not start" => None,
                "" => return Err("`point is` needs a label".into()),
                l => Some(l.to_owned()),
            }));
        }
        if let Some(r) = rest("setting changed") {
            return Ok(Self::SettingChanged(r.to_owned()));
        }
        if let Some(r) = rest("task state is") {
            return Ok(Self::TaskStateIs(r.to_owned()));
        }
        if let Some(r) = rest("edit applied") {
            return Ok(Self::EditApplied(r.to_owned()));
        }
        if let Some(r) = rest("message view is") {
            if !MODES.contains(&r) {
                return Err(format!("bad message view `{r}`"));
            }
            return Ok(Self::MessageViewIs(r.to_owned()));
        }
        if let Some(r) = rest("response status is") {
            let class = r
                .strip_suffix("xx")
                .and_then(|d| d.parse::<u16>().ok())
                .filter(|d| (1..=5).contains(d))
                .ok_or_else(|| format!("bad status class `{r}`"))?;
            return Ok(Self::ResponseStatusIs(class));
        }
        if s == "response holds a foreign account" {
            return Ok(Self::ForeignRecord);
        }
        if s == "a withheld variable fills" {
            return Ok(Self::WithheldFills);
        }
        if let Some(r) = rest("issue source is") {
            if !matches!(r, "active" | "passive") {
                return Err("`issue source is` needs active or passive".into());
            }
            return Ok(Self::IssueSourceIs(r.to_owned()));
        }
        if s == "entity has tag" {
            return Ok(Self::EntityHasTag);
        }
        if s == "request found by tag" {
            return Ok(Self::FoundByTag);
        }
        if let Some(r) = rest("group attempts is") {
            return Ok(Self::GroupAttemptsIs(Count::parse(r)?));
        }
        if let Some(r) = rest("task count is") {
            return Ok(Self::TaskCountIs(Count::parse(r)?));
        }
        if let Some(r) = rest("recipe output is") {
            if r.is_empty() {
                return Err("`recipe output is` needs bytes".into());
            }
            return Ok(Self::RecipeOutputIs(r.to_owned()));
        }
        if let Some(r) = rest("recipe tasks is") {
            return Ok(Self::RecipeTasksIs(Count::parse(r)?));
        }
        if let Some(r) = rest("search is") {
            if r.is_empty() {
                return Err("`search is` needs text".into());
            }
            return Ok(Self::SearchIs(r.to_owned()));
        }
        if let Some(r) = rest("scan started is") {
            let (not, name) = match r.strip_prefix("not ") {
                Some(n) => (true, n.trim()),
                None => (false, r),
            };
            if name.is_empty() {
                return Err("`scan started is` needs a check id".into());
            }
            return Ok(Self::ScanStarted {
                check: name.to_owned(),
                not,
            });
        }
        Err(format!("unknown check `{s}`"))
    }

    /// True if this holds for `p`, against the step's start `base`.
    pub fn holds(&self, p: &Probe, base: &Baseline) -> bool {
        let t = &p.tool;
        match self {
            Self::SelectionIs(target) => match (target, &t.selection) {
                (SelectionTarget::Moved, now) => now.is_some() && *now != base.selection,
                (SelectionTarget::Id(n), Some(s)) => s.id == Some(*n),
                (SelectionTarget::Path(path), Some(s)) => s.label.starts_with(path.as_str()),
                (SelectionTarget::Label(l), Some(s)) => s.label.contains(l.as_str()),
                (_, None) => false,
            },
            Self::FilterShows(target) => {
                // Only an applied filter counts: while its prompt has the
                // keyboard the next step's keys would type into it
                // (QA-1921).
                let Some(list) = t.list.as_ref().filter(|l| !l.editing) else {
                    return false;
                };
                match target {
                    FilterTarget::Rows(n) => list.shown == Some(*n),
                    FilterTarget::All => {
                        list.shown.is_some() && (list.shown == list.total || list.list_only)
                    }
                    FilterTarget::OnlyStatus(class) => list.rows.as_ref().is_some_and(|rows| {
                        !rows.is_empty()
                            && rows
                                .iter()
                                .all(|r| r.status.is_some_and(|s| s / 100 == *class))
                    }),
                    FilterTarget::OnlyPath(path) => list.rows.as_ref().is_some_and(|rows| {
                        !rows.is_empty() && rows.iter().all(|r| r.path.contains(path.as_str()))
                    }),
                }
            }
            Self::RowExpanded(path) => t
                .list
                .as_ref()
                .and_then(|l| l.rows.as_ref())
                .is_some_and(|rows| rows.iter().any(|r| r.expanded && r.path == *path)),
            Self::BodyContains(which, bytes) => {
                let msg = match which {
                    Which::Request => &t.request,
                    Which::Response => &t.response,
                };
                msg.as_ref().is_some_and(|m| {
                    let body = body_of(m);
                    let needle = bytes.as_bytes();
                    !needle.is_empty() && body.windows(needle.len()).any(|w| w == needle)
                })
            }
            Self::AttemptCountIs(c) => c.holds(t.attempts, base.attempts),
            Self::AttemptShownIs(n) => t.attempt_shown == Some(*n),
            Self::FindingCountIs(c) => c.holds(t.findings, base.findings),
            Self::ViewIs(v) => match v.as_str() {
                "no overlay" => p.overlay.is_none(),
                o if OVERLAYS.contains(&o) => p.overlay == Some(OVERLAYS[index_of(o)]),
                path => p.overlay.is_none() && view_matches(&p.view_path(), path),
            },
            Self::PointIs(Some(label)) => p.point.as_deref() == Some(label.as_str()),
            Self::PointIs(None) => p.point.is_some() && p.point != base.point,
            Self::SettingChanged(key) => t.settings_changed.iter().any(|k| k == key),
            Self::TaskStateIs(s) => t.task_state.as_deref() == Some(s.as_str()),
            Self::EditApplied(tool) => t.edits_applied.iter().any(|e| e == tool),
            Self::MessageViewIs(m) => t.msg_view.as_deref() == Some(m.as_str()),
            Self::ResponseStatusIs(class) => t
                .response
                .as_deref()
                .and_then(status_of)
                .is_some_and(|s| s / 100 == *class),
            Self::ForeignRecord => t.response.as_deref().is_some_and(|m| {
                let body = body_of(m);
                hexe_core::demo::FOREIGN_ACCOUNT_MARKERS.iter().any(|k| {
                    let k = k.as_bytes();
                    !k.is_empty() && body.windows(k.len()).any(|w| w == k)
                })
            }),
            Self::WithheldFills => t.withheld_then_filled,
            Self::EntityHasTag => t.entity_tagged,
            Self::FoundByTag => t.found_by_tag,
            // The Scanner reports its selected issue as `<source> issue
            // <check>`.
            Self::IssueSourceIs(src) => t
                .selection
                .as_ref()
                .is_some_and(|s| s.label.starts_with(&format!("{src} issue "))),
            Self::RecipeOutputIs(bytes) => t.recipe_output == Some(digest(bytes.as_bytes())),
            Self::GroupAttemptsIs(c) => c.holds(t.group_attempts, None),
            Self::TaskCountIs(c) => c.holds(t.tasks, None),
            Self::RecipeTasksIs(c) => c.holds(t.recipe_tasks, None),
            Self::SearchIs(text) => t.list.as_ref().is_some_and(|l| {
                !l.editing && l.query.to_lowercase().contains(&text.to_lowercase())
            }),
            Self::ScanStarted { check, not } => {
                let started = t.tasks.unwrap_or(0) > base.tasks.unwrap_or(0);
                started
                    && t.task_check
                        .as_deref()
                        .is_some_and(|id| (id == check) != *not)
            }
        }
    }
}

/// A message view mode a view path may end in.
const MODES: [&str; 4] = ["brief", "raw", "pretty", "hex"];

/// `view is want` against the shown `path`: the same path, or `want` with
/// one message view mode after it (`traffic › exchange` holds for
/// `traffic › exchange › raw`; `traffic` does not hold for an exchange).
fn view_matches(path: &str, want: &str) -> bool {
    path == want
        || path
            .strip_prefix(want)
            .and_then(|r| r.strip_prefix(" › "))
            .is_some_and(|m| MODES.contains(&m))
}

fn index_of(o: &str) -> usize {
    OVERLAYS.iter().position(|x| *x == o).unwrap_or(0)
}

/// The status code of a raw response (`HTTP/1.1 302 Found` -> 302).
fn status_of(raw: &[u8]) -> Option<u16> {
    let line = raw.split(|b| *b == b'\n').next()?;
    let code = line.split(|b| *b == b' ').nth(1)?;
    std::str::from_utf8(code).ok()?.trim().parse().ok()
}

/// The body of raw message bytes: what follows the first blank line (or
/// everything when there is none).
fn body_of(raw: &[u8]) -> &[u8] {
    raw.windows(4)
        .position(|w| w == b"\r\n\r\n")
        .map(|i| i + 4)
        .or_else(|| raw.windows(2).position(|w| w == b"\n\n").map(|i| i + 2))
        .and_then(|i| raw.get(i..))
        .unwrap_or(raw)
}

/// Checks combined with `and` or `or` (one kind per expression).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CheckExpr {
    /// One check.
    One(NamedCheck),
    /// Every one holds (`a and b`; a Do step's parts).
    All(Vec<CheckExpr>),
    /// One of them holds (`a or b`).
    Any(Vec<CheckExpr>),
}

impl CheckExpr {
    /// Parses `check`, `check and check …` or `check or check …`.
    pub fn parse(s: &str) -> Result<Self, String> {
        let ands: Vec<&str> = s.split(" and ").collect();
        let ors: Vec<&str> = s.split(" or ").collect();
        match (ands.len() > 1, ors.len() > 1) {
            (true, true) => Err(format!("`{s}` mixes `and` and `or`")),
            (true, false) => Ok(Self::All(
                ands.iter()
                    .map(|c| NamedCheck::parse(c).map(Self::One))
                    .collect::<Result<_, _>>()?,
            )),
            (false, true) => Ok(Self::Any(
                ors.iter()
                    .map(|c| NamedCheck::parse(c).map(Self::One))
                    .collect::<Result<_, _>>()?,
            )),
            (false, false) => NamedCheck::parse(s).map(Self::One),
        }
    }

    /// True if it holds.
    pub fn holds(&self, p: &Probe, base: &Baseline) -> bool {
        match self {
            Self::One(c) => c.holds(p, base),
            Self::All(v) => v.iter().all(|c| c.holds(p, base)),
            Self::Any(v) => v.iter().any(|c| c.holds(p, base)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn probe() -> Probe {
        Probe {
            lens: "traffic".into(),
            overlay: None,
            tool: ToolFacts {
                view: "exchange › raw".into(),
                selection: Some(Selected {
                    id: Some(12),
                    label: "/api/v1/export?fmt=csv".into(),
                }),
                list: Some(ListFacts {
                    shown: Some(1),
                    total: Some(20),
                    rows: Some(vec![RowFact {
                        id: Some(12),
                        status: Some(500),
                        path: "/api/v1/export?fmt=csv".into(),
                        expanded: false,
                    }]),
                    editing: false,
                    query: "export".into(),
                    list_only: false,
                    loading: false,
                }),
                request: Some(b"POST /c HTTP/1.1\r\nA: \"qty\":-3\r\n\r\n{\"qty\":3}".to_vec()),
                attempts: Some(2),
                findings: Some(1),
                ..ToolFacts::default()
            },
            point: Some("param.value q".into()),
            nav: 0,
        }
    }

    fn holds(s: &str, base: &Baseline) -> bool {
        match CheckExpr::parse(s) {
            Ok(c) => c.holds(&probe(), base),
            Err(e) => panic!("{s}: {e}"),
        }
    }

    #[test]
    fn every_check_of_the_fixed_set_reads_the_probe() {
        let base = Baseline::default();
        assert!(holds("selection is #12", &base));
        assert!(holds("selection is path /api/v1/export", &base));
        assert!(holds("selection is moved", &base));
        assert!(!holds("selection is moved", &Baseline::of(&probe())));
        assert!(holds("filter shows only status 5xx", &base));
        assert!(!holds("filter shows only status 2xx", &base));
        assert!(holds("filter shows 1 rows", &base));
        assert!(!holds("filter shows all", &base));
        assert!(holds("filter shows only path export", &base));
        // The body, not the headers.
        assert!(holds("body contains \"qty\":3", &base));
        assert!(!holds("body contains \"qty\":-3", &base));
        assert!(holds("attempt count is 2", &base));
        assert!(holds("finding count is +1", &base));
        assert!(holds("view is traffic › exchange › raw", &base));
        assert!(holds("view is traffic › exchange", &base));
        assert!(!holds("view is traffic", &base));
        assert!(holds("view is no overlay", &base));
        assert!(!holds("view is help", &base));
        assert!(holds("point is param.value q", &base));
        assert!(holds("point is not start", &base));
        assert!(!holds("setting changed ui.theme", &base));
        assert!(!holds("task state is done", &base));
        assert!(!holds("edit applied cast settings", &base));
        assert!(holds("view is help or selection is #12", &base));
        assert!(!holds("message view is raw", &base));
        assert!(!holds("response status is 3xx", &base));
        assert!(!holds("response holds a foreign account", &base));
        assert!(!holds("group attempts is 2", &base));
        assert!(!holds("task count is at least 2", &base));
        assert!(!holds("recipe tasks is at least 1", &base));
        assert!(!holds("view is help and selection is #12", &base));
        // EG5b: the entity shown carries a tag.
        assert!(!holds("entity has tag", &base));
        let mut tagged = probe();
        tagged.tool.entity_tagged = true;
        assert!(CheckExpr::parse("entity has tag")
            .unwrap_or_else(|e| panic!("{e}"))
            .holds(&tagged, &base));
        // TAGS: the request was found by its tag.
        assert!(!holds("request found by tag", &base));
        tagged.tool.found_by_tag = true;
        assert!(CheckExpr::parse("request found by tag")
            .unwrap_or_else(|e| panic!("{e}"))
            .holds(&tagged, &base));
    }

    /// QA-EG5-13: `row expanded <path>` holds for a visible row of that
    /// path that is open, and for no other row (another folder's expand
    /// does not satisfy it).
    #[test]
    fn a_row_expanded_reads_the_open_row_of_its_path() {
        let base = Baseline::default();
        let mut p = probe();
        let h = |p: &Probe, s: &str| CheckExpr::parse(s).map(|c| c.holds(p, &base));
        assert_eq!(h(&p, "row expanded /api/v1/export?fmt=csv"), Ok(false));
        if let Some(l) = p.tool.list.as_mut() {
            if let Some(rows) = l.rows.as_mut() {
                rows.push(RowFact {
                    id: Some(13),
                    status: None,
                    path: "/api/v1/users/42".into(),
                    expanded: true,
                });
                rows.push(RowFact {
                    id: Some(14),
                    status: None,
                    path: "/static".into(),
                    expanded: false,
                });
            }
        }
        assert_eq!(h(&p, "row expanded /api/v1/users/42"), Ok(true));
        assert_eq!(h(&p, "row expanded /static"), Ok(false));
        assert_eq!(h(&p, "row expanded /api/v1/export?fmt=csv"), Ok(false));
        assert!(CheckExpr::parse("row expanded").is_err());
        assert!(CheckExpr::parse("row expanded ").is_err());
    }

    /// QA-1921: while the filter prompt has the keyboard no `filter shows`
    /// check holds (the list may already show the rows as you type).
    #[test]
    fn a_filter_still_being_typed_shows_nothing_yet() {
        let mut p = probe();
        if let Some(l) = p.tool.list.as_mut() {
            l.editing = true;
        }
        let base = Baseline::default();
        for s in [
            "filter shows only path export",
            "filter shows only status 5xx",
            "filter shows 1 rows",
        ] {
            let c = CheckExpr::parse(s).unwrap_or_else(|e| panic!("{s}: {e}"));
            assert!(!c.holds(&p, &base), "{s}");
        }
    }

    /// QA-2301: `search is` holds for the whole text, applied — never for
    /// a prefix, never while it is still being typed.
    #[test]
    fn a_search_holds_only_for_the_whole_text_once_applied() {
        let base = Baseline::default();
        let theme = CheckExpr::parse("search is theme").unwrap_or_else(|e| panic!("{e}"));
        let mut p = probe();
        let set = |p: &mut Probe, q: &str, editing: bool| {
            if let Some(l) = p.tool.list.as_mut() {
                l.query = q.to_owned();
                l.editing = editing;
            }
        };
        set(&mut p, "th", false);
        assert!(!theme.holds(&p, &base), "a prefix");
        set(&mut p, "theme", true);
        assert!(!theme.holds(&p, &base), "still typing");
        set(&mut p, "Theme", false);
        assert!(theme.holds(&p, &base), "typed and applied");
        assert!(CheckExpr::parse("search is").is_err());
    }

    /// The practice checks that need the shop (Q7) read what they say.
    #[test]
    fn practice_checks_read_the_shown_exchange_and_the_counts() {
        let base = Baseline::default();
        let mut p = probe();
        p.tool.response = Some(b"HTTP/1.1 302 Found\r\nLocation: /account\r\n\r\n".to_vec());
        p.tool.msg_view = Some("raw".into());
        p.tool.group_attempts = Some(2);
        p.tool.tasks = Some(2);
        p.tool.recipe_tasks = Some(1);
        let h = |p: &Probe, s: &str| CheckExpr::parse(s).map(|c| c.holds(p, &base));
        assert_eq!(h(&p, "response status is 3xx"), Ok(true));
        assert_eq!(h(&p, "response status is 2xx"), Ok(false));
        assert_eq!(h(&p, "message view is raw"), Ok(true));
        assert_eq!(h(&p, "group attempts is 2"), Ok(true));
        assert_eq!(h(&p, "a withheld variable fills"), Ok(false));
        p.tool.withheld_then_filled = true;
        assert_eq!(h(&p, "a withheld variable fills"), Ok(true));
        assert_eq!(
            h(
                &p,
                "task count is at least 2 and recipe tasks is at least 1"
            ),
            Ok(true)
        );
        assert_eq!(h(&p, "task count is at least 3"), Ok(false));
        let marker = hexe_core::demo::FOREIGN_ACCOUNT_MARKERS[0];
        p.tool.response =
            Some(format!("HTTP/1.1 200 OK\r\n\r\n{{\"id\":43,{marker}}}").into_bytes());
        assert_eq!(h(&p, "response holds a foreign account"), Ok(true));
        // The signed-in user's own record is not a foreign one.
        p.tool.response =
            Some(b"HTTP/1.1 200 OK\r\n\r\n{\"id\":42,\"account\":\"acme-42\"}".to_vec());
        assert_eq!(h(&p, "response holds a foreign account"), Ok(false));
    }

    #[test]
    fn bad_checks_are_refused() {
        for bad in [
            "rm -rf /",
            "filter shows only status 9xx",
            "selection is #x",
            "attempt count is many",
            "view is help and x or y",
            "point is",
        ] {
            assert!(CheckExpr::parse(bad).is_err(), "{bad}");
        }
    }
}
