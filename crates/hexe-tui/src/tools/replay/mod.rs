//! Replay as (BK 1.1, `docs/ux/replay-as.md`): one request as several
//! identities, a row each, compared with the original answer.
//!
//! The requests are built by the engine before anything is sent
//! ([`ReplayApi::prepare`]); the lower pane shows the one of the row under
//! the cursor, and exactly those go out once the user has confirmed them.
//! Row 0 is the original, as it was recorded; row `n` is the plan's row
//! `n - 1`.
//!
//! Credentials are masked in the pane until asked for and are in no node,
//! toast or log. The view tells who got what; it never says what that means.

pub mod actions;
mod form;
mod render;
mod tree;

#[cfg(test)]
pub(crate) mod tests;

use std::cmp::Ordering;
use std::time::Duration;

use hexe_core::history::HistoryId;
use hexe_core::http::HttpMessage;
use hexe_core::net::Target;
use hexe_core::recast::RecastError;
use hexe_core::replay::{
    can_change_data, masked, masked_answer, other_hosts, Change, ChangeKind, Compared, Identity,
    IdentityError, Item as Named, PlannedRow, ReplayError, ReplayPlan, ReplayRow, RowError,
};
use hexe_core::tree::{ActionKind, NodeKey, TreeText};
use hexe_core::vars::target_key;
use ratatui::layout::Rect;

use self::actions::ReplayCmd;
use super::{
    handle_pane_navigation, AppRequest, Exchange, Handled, Hint, PaneSet, PaneSpec, RenderCx,
    Split, ToolCx, ToolId, ToolView,
};
use crate::action::{Action, MouseAt};
use crate::dialog::{Dialog, DialogId, Purpose, Questions};
use crate::editor::{Editor, EditorOptions, EditorOutcome};
use crate::engine::replay::{Prepared, ReplayNotice, ReplaySource};
use crate::engine::{EngineHandle, EngineNotice, RequestId};
use crate::hit::{HitMap, HitTarget, LayoutNote};
use crate::keymap::chord::Key;
use crate::keymap::{Context, Mods};
use crate::menu::{Entry, Item, Menu, MenuTarget};
use crate::scry::ScryItem;
use crate::toast::ToastLevel;
use crate::tools::proxy::columns;
use crate::tools::tab::TabId;
use crate::ui::roles::table::Align;
use crate::ui::roles::table_state::{Cell, CellTone, Column, Row, TableState};

/// The table.
const TABLE: usize = 0;
/// Its verbs.
const VERBS: usize = 1;
/// The request of the row under the cursor.
const REQUEST: usize = 2;
/// Its answer.
const ANSWER: usize = 3;

const fn pane(title: &'static str, context: Context) -> PaneSpec {
    PaneSpec {
        title,
        context,
        empty: &[],
        hints: &[],
    }
}

const PANES: &[PaneSpec] = &[
    pane("Identities", Context::List),
    pane("Actions", Context::List),
    pane("Request", Context::Editor),
    pane("Answer", Context::Editor),
];

const fn column(
    key: &'static str,
    label: &'static str,
    width: u16,
    align: Align,
    rank: Option<u8>,
) -> Column {
    Column {
        key,
        label,
        width,
        align,
        grows: false,
        rank,
    }
}

const COLUMNS: &[Column] = &[
    column("identity", "Identity", 20, Align::Left, None),
    column("status", "Status", 8, Align::Right, None),
    column("length", "Length", 9, Align::Right, Some(1)),
    column("time", "Time", 7, Align::Right, Some(0)),
    Column {
        grows: true,
        ..column("compared", "Compared with original", 20, Align::Left, None)
    },
];

const STARTING: &str = "The engine is still starting · try again";
/// Said wherever HEXE lists what it changed or kept: the list is no promise.
const REFERENCE: &str = "HEXE lists what it recognises · the request itself is the reference";
const NO_ANSWER: &str = "no answer yet";
const TOO_LARGE: &str = "too large to hold here · it is in Traffic";

/// What the view needs of the engine, so tests can stand in for it.
pub(crate) trait ReplayApi {
    /// Builds the requests; [`ReplayNotice::Prepared`] answers.
    fn prepare(&self, source: ReplaySource) -> RequestId;
    /// Whether the plan would be let out.
    fn check(&self, plan: &ReplayPlan, accepted: Option<&Target>) -> Result<(), ReplayError>;
    /// Sends the plan.
    fn send(&self, plan: ReplayPlan, accepted: Option<Target>) -> RequestId;
    /// Stops the run.
    fn cancel(&self);
    /// Keeps an identity.
    fn put(&self, identity: Identity) -> Result<(), IdentityError>;
    /// Drops one.
    fn remove(&self, name: &str, origin: &str, hosts: &[String]) -> Result<(), IdentityError>;
}

impl ReplayApi for EngineHandle {
    fn prepare(&self, source: ReplaySource) -> RequestId {
        self.replay_prepare(source)
    }
    fn check(&self, plan: &ReplayPlan, accepted: Option<&Target>) -> Result<(), ReplayError> {
        self.replay_check(plan, accepted)
    }
    fn send(&self, plan: ReplayPlan, accepted: Option<Target>) -> RequestId {
        self.replay_send(plan, accepted)
    }
    fn cancel(&self) {
        self.replay_cancel();
    }
    fn put(&self, identity: Identity) -> Result<(), IdentityError> {
        self.identity_put(identity)
    }
    fn remove(&self, name: &str, origin: &str, hosts: &[String]) -> Result<(), IdentityError> {
        self.identity_remove(name, origin, hosts)
    }
}

type Api<'a> = Option<&'a dyn ReplayApi>;

/// Where a row stands.
#[derive(Debug, Clone, Default)]
enum State {
    #[default]
    Idle,
    Sending,
    Done(Box<ReplayRow>),
}

/// One identity's row.
#[derive(Debug)]
struct Line {
    planned: PlannedRow,
    ticked: bool,
    state: State,
}

impl Line {
    /// It is ticked and may be sent.
    fn goes(&self) -> bool {
        self.ticked && self.planned.refused.is_none()
    }

    /// Its answer, when all of it is here.
    fn whole(&self) -> Result<(&ReplayRow, &HttpMessage), &'static str> {
        match self.answer() {
            Some((r, _)) if r.too_large => Err(TOO_LARGE),
            Some(x) => Ok(x),
            None => Err(NO_ANSWER),
        }
    }

    fn answer(&self) -> Option<(&ReplayRow, &HttpMessage)> {
        match &self.state {
            State::Done(r) => r.answer.as_ref().ok().map(|a| (r.as_ref(), a)),
            _ => None,
        }
    }
}

/// The request shown.
#[derive(Debug)]
struct Shown {
    request: HttpMessage,
    target: Target,
    original: Option<HttpMessage>,
    cut: bool,
    elapsed: Option<Duration>,
    parent: Option<HistoryId>,
    /// The bytes of its last send, if variables made them others.
    sent: Option<HttpMessage>,
    lines: Vec<Line>,
}

impl Shown {
    /// The plan of the ticked rows, and which rows those are.
    fn ticked(&self) -> Batch {
        let ticked = self.lines.iter().enumerate().filter(|(_, l)| l.goes());
        let (at, rows) = ticked.map(|(i, l)| (i, l.planned.clone())).unzip();
        let plan = ReplayPlan {
            target: self.target.clone(),
            original: self.original.clone(),
            original_cut: self.cut,
            parent: self.parent,
            // Rows are sent one by one as well: the cap is the view's.
            held: self.held(),
            rows,
        };
        Batch { plan, at }
    }

    /// Body bytes of the answers a send of the ticked rows leaves in place.
    fn held(&self) -> usize {
        let stay = self.lines.iter().filter(|l| !l.goes());
        let sizes = stay.filter_map(|l| l.answer().map(|(_, a)| a.body().len()));
        sizes.fold(0, usize::saturating_add)
    }

    /// The request's first line for a title or a question, without what may
    /// be a credential in its path.
    fn title_of(&self, request: &HttpMessage) -> String {
        request_line(&masked(request, &self.known()))
    }

    /// The form for a new identity: from the bytes that were sent, if there
    /// are any, since the written ones may hold a variable's name.
    fn form(&self) -> form::Form {
        let request = self.sent.as_ref().unwrap_or(&self.request);
        form::Form::new(request, &self.target, &self.known())
    }

    fn known(&self) -> Vec<Identity> {
        let of = |l: &Line| l.planned.identity.clone();
        self.lines.iter().map(of).collect()
    }
}

/// Requests to send, and the lines they belong to.
#[derive(Debug)]
struct Batch {
    plan: ReplayPlan,
    at: Vec<usize>,
}

/// What an open question is about.
#[derive(Debug)]
enum Asked {
    OutOfScope(Box<Batch>),
    Send(Box<Batch>, Option<Target>),
    Delete {
        name: String,
        origin: String,
        hosts: Vec<String>,
    },
}

/// A verb of the row under the table.
struct Verb {
    key: &'static str,
    label: String,
    cmd: ReplayCmd,
    enabled: Result<(), &'static str>,
}

/// The Replay-as view.
#[derive(Debug)]
pub struct Replay {
    panes: PaneSet,
    table: TableState,
    /// The table's rows' area at the last frame.
    body: Option<Rect>,
    source: Option<ReplaySource>,
    /// Who asked, when it was not one of HEXE's own views.
    from: Option<String>,
    /// The requests being built, and whether a form follows.
    pending: Option<(RequestId, bool)>,
    /// The identities changed while a run was on.
    stale: bool,
    shown: Option<Shown>,
    error: Option<String>,
    /// The run on now, and the lines its answers belong to.
    run: Option<(RequestId, Vec<usize>)>,
    reveal: bool,
    /// The row marked to compare with.
    mark: Option<usize>,
    /// The verb with the keys.
    verb: usize,
    request: Editor,
    answer: Option<Editor>,
    form: Option<form::Form>,
    asked: Questions<Asked>,
}

impl Default for Replay {
    fn default() -> Self {
        Self {
            panes: PaneSet::new(PANES, Split::Rows(&[25, 25, 25, 25])),
            table: TableState::default(),
            body: None,
            source: None,
            from: None,
            pending: None,
            stale: false,
            shown: None,
            error: None,
            run: None,
            reveal: false,
            mark: None,
            verb: 0,
            request: viewer(HttpMessage::request(Vec::new())),
            answer: None,
            form: None,
            asked: Questions::default(),
        }
    }
}

/// A read-only view of `message`; what is selected in it is offered to no
/// plugin or agent.
fn viewer(message: HttpMessage) -> Editor {
    Editor::new(message).with_options(EditorOptions {
        read_only: true,
        private: true,
        show_status: false,
        line_numbers: false,
        wrap: true,
        ..EditorOptions::default()
    })
}

/// Bytes of `m`'s body.
fn body_len(m: &HttpMessage) -> u64 {
    u64::try_from(m.body().len()).unwrap_or(u64::MAX)
}

/// How an answer compares, and shorter ways to say it.
fn compared(c: Option<Compared>, mentions: &[String]) -> Cell {
    let (text, shorter, tone): (String, Vec<String>, CellTone) = match c {
        Some(Compared::Same) => (
            "same as original".to_owned(),
            vec!["same as original".to_owned(), "same".to_owned()],
            CellTone::Strong,
        ),
        Some(Compared::Differs(d)) => {
            let parts = [
                (d.status, "status"),
                (d.location, "location"),
                (d.described, "length or type"),
                (d.body.is_some(), "body"),
            ];
            let parts: Vec<&str> = parts.iter().filter(|p| p.0).map(|p| p.1).collect();
            let what = format!("differs · {}", parts.join(", "));
            // Always the word: a list alone could be read as what is the same.
            let first = parts.first().copied().unwrap_or("body");
            let first = match parts.len() {
                0 | 1 => format!("differs · {first}"),
                n => format!("differs · {first} +{}", n - 1),
            };
            let full = match d.body {
                Some(p) => format!("{what} ({p}% alike)"),
                None => what.clone(),
            };
            (
                full,
                vec![what, first, "differs".to_owned()],
                CellTone::Text,
            )
        }
        Some(Compared::CutShort) => (
            "same as far as it was recorded".to_owned(),
            vec!["cut short".to_owned()],
            CellTone::Muted,
        ),
        Some(Compared::NoOriginal) => (
            "no original answer to compare with".to_owned(),
            vec!["no original".to_owned()],
            CellTone::Muted,
        ),
        None => (String::new(), Vec::new(), CellTone::Muted),
    };
    let mut cell = Cell {
        shorter,
        ..Cell::new(text.clone(), tone)
    };
    if !mentions.is_empty() {
        // Never the bare word: at every width it says there is more.
        let n = mentions.len();
        let notes = if n == 1 { "1 note" } else { "notes" };
        let more = |short: &String| match n {
            1 => format!("{short} · {notes}"),
            _ => format!("{short} · {n} {notes}"),
        };
        cell.shorter = cell.shorter.iter().map(more).collect();
        // The names are the target's.
        let all = listed(mentions.iter().cloned());
        cell.text = TreeText::target(format!("{text} · {all}"));
    }
    cell
}

/// The first names of a list, escaped, and how many more there are.
fn listed(names: impl Iterator<Item = String>) -> String {
    const MOST: usize = 8;
    let mut all: Vec<String> = names
        .map(|n| columns::fit(&columns::clean(&n), 40))
        .collect();
    let more = all.len().saturating_sub(MOST);
    all.truncate(MOST);
    let mut out = all.join(", ");
    if more > 0 {
        out.push_str(&format!(" and {more} more"));
    }
    out
}

/// What stayed of the original, as the user reads it.
fn kept<'a>(all: impl Iterator<Item = &'a Named>) -> String {
    let mut seen = std::collections::HashSet::new();
    let once: Vec<&Named> = all.filter(|k| seen.insert(*k)).collect();
    listed(once.into_iter().map(ToString::to_string))
}

/// The identities of `plan` as a sentence: `admin, user and logged out`.
fn names(plan: &ReplayPlan) -> String {
    let all: Vec<&str> = plan.rows.iter().map(|r| r.identity.name.as_str()).collect();
    match all.split_last() {
        Some((last, rest)) if !rest.is_empty() => format!("{} and {last}", rest.join(", ")),
        Some((last, _)) => (*last).to_owned(),
        None => String::new(),
    }
}

/// `n request(s)`.
fn requests(n: usize) -> String {
    format!("{n} request{}", if n == 1 { "" } else { "s" })
}

/// `GET /admin`, escaped and bounded.
fn request_line(m: &HttpMessage) -> String {
    let text = |b: Option<&[u8]>| String::from_utf8_lossy(b.unwrap_or_default()).into_owned();
    let what = format!("{} {}", text(m.method()), text(m.path()));
    columns::fit(&columns::clean(&what), 60)
}

/// The cells of a row whose answer is `answer`.
fn cells(
    name: Cell,
    answer: Option<&HttpMessage>,
    size: u64,
    elapsed: Option<Duration>,
    note: Cell,
) -> Vec<Cell> {
    let status = answer.and_then(HttpMessage::status_code);
    // Exact, as in Traffic: one byte more is a different answer.
    let size = answer.map_or_else(String::new, |_| size.to_string());
    let took = elapsed.filter(|_| answer.is_some());
    vec![
        name,
        status.map_or_else(
            || Cell::new("", CellTone::Muted),
            |s| Cell::new(s.to_string(), CellTone::Http(s)),
        ),
        Cell::new(size, CellTone::Text),
        Cell::new(
            took.map_or_else(String::new, crate::tools::proxy::lens_list::time_text),
            CellTone::Text,
        ),
        note,
    ]
}

impl Replay {
    // ---- what the tree and the drawing read ---------------------------------

    /// Rows of the table.
    fn row_count(&self) -> usize {
        self.shown.as_ref().map_or(0, |s| s.lines.len() + 1)
    }

    /// The row under the cursor.
    fn cursor(&self) -> usize {
        self.table.selected().unwrap_or(0)
    }

    fn line(&self, row: usize) -> Option<&Line> {
        self.shown.as_ref()?.lines.get(row.checked_sub(1)?)
    }

    fn line_mut(&mut self, row: usize) -> Option<&mut Line> {
        self.shown.as_mut()?.lines.get_mut(row.checked_sub(1)?)
    }

    /// The row has an answer.
    fn has_answer(&self, row: usize) -> bool {
        match self.line(row) {
            Some(l) => l.answer().is_some(),
            None => self.shown.as_ref().is_some_and(|s| s.original.is_some()),
        }
    }

    /// `GET /admin · https://shop.test` (escaped).
    fn headline(&self) -> String {
        let Some(s) = &self.shown else {
            return String::new();
        };
        let mut out = format!(
            "{} · {}",
            s.title_of(&s.request),
            columns::clean(&target_key(&s.target))
        );
        if let Some(from) = &self.from {
            out.push_str(&format!(
                " · from {}",
                columns::fit(&columns::clean(from), 60)
            ));
        }
        out
    }

    /// What stands there while no request does.
    fn status_lines(&self) -> Vec<String> {
        if self.pending.is_some() {
            return vec!["Building the requests…".to_owned()];
        }
        if let Some(e) = &self.error {
            return vec!["Not ready to replay".to_owned(), columns::clean(e)];
        }
        vec![
            "No request chosen".to_owned(),
            "Replay as… in the menu of a request in Traffic, Recast or the Map".to_owned(),
            "It sends the request as other users and compares what each gets".to_owned(),
        ]
    }

    /// Row `n` of the table.
    fn row(&self, n: usize) -> Row {
        let mark = (self.mark == Some(n)).then_some("A");
        let Some(l) = self.line(n) else {
            let s = self.shown.as_ref();
            let answer = s.and_then(|s| s.original.as_ref());
            let note = match (answer, s.is_some_and(|s| s.cut)) {
                (None, _) => "no answer recorded",
                (_, true) => "recorded only in part",
                _ => "as recorded",
            };
            return Row {
                key: NodeKey::slot("original"),
                label: TreeText::hexe("original"),
                ticked: None,
                mark,
                cells: cells(
                    Cell::new("original", CellTone::Muted),
                    answer,
                    answer.map_or(0, body_len),
                    s.and_then(|s| s.elapsed),
                    Cell::new(note, CellTone::Muted),
                ),
                actions: vec![(Action::Replay(ReplayCmd::Mark), ActionKind::Secondary)],
            };
        };
        let name = columns::clean(&l.planned.identity.name);
        let first = Cell::new(name.clone(), CellTone::Text);
        let none = Cell::new("", CellTone::Muted);
        // Refused before anything was sent, or no answer: the word and why.
        let without = |first: Cell, word: &str, why: &str, tone: CellTone| {
            let mut c = cells(first, None, 0, None, Cell::new("", CellTone::Muted));
            if let Some(status) = c.get_mut(1) {
                *status = Cell::new(word, tone);
            }
            if let Some(last) = c.last_mut() {
                last.text = TreeText::target(columns::clean(why));
            }
            c
        };
        let row = match &l.state {
            State::Idle => match &l.planned.refused {
                Some(why) => without(first, "not sent", why, CellTone::Warn),
                None => cells(first, None, 0, None, none),
            },
            State::Sending => {
                let note = Cell::new("sending…", CellTone::Muted);
                cells(first, None, 0, None, note)
            }
            State::Done(r) => match &r.answer {
                Ok(a) => {
                    let note = compared(r.compared, &r.mentions);
                    let size = u64::try_from(r.body_len).unwrap_or(u64::MAX);
                    cells(first, Some(a), size, Some(r.elapsed), note)
                }
                Err(e) => {
                    let (word, why, tone) = match e {
                        RowError::Failed(w) => ("failed", w, CellTone::Danger),
                        RowError::NotSent(w) => ("not sent", w, CellTone::Warn),
                    };
                    without(first, word, why, tone)
                }
            },
        };
        let toggle = Action::Replay(ReplayCmd::Toggle);
        let actions = if l.answer().is_some() {
            vec![
                (Action::Replay(ReplayCmd::Open), ActionKind::Primary),
                (toggle, ActionKind::Secondary),
            ]
        } else {
            vec![(toggle, ActionKind::Primary)]
        };
        Row {
            key: NodeKey::Slot(format!("as-{n}").into()),
            label: TreeText::hexe(name),
            ticked: Some(l.goes()),
            mark,
            cells: row,
            actions,
        }
    }

    /// What can be done here, the verbs first.
    fn own_commands(&self) -> Vec<ReplayCmd> {
        let mut out: Vec<ReplayCmd> = self.verbs().into_iter().map(|v| v.cmd).collect();
        out.extend([ReplayCmd::Toggle, ReplayCmd::Mark, ReplayCmd::Delete]);
        out
    }

    fn verbs(&self) -> Vec<Verb> {
        let lines = self.shown.as_ref().map_or(&[][..], |s| &s.lines);
        let n = lines.iter().filter(|l| l.goes()).count();
        let row = self.cursor();
        let verb = |key, label: &str, cmd, enabled| Verb {
            key,
            label: label.to_owned(),
            cmd,
            enabled,
        };
        let ok = |on: bool, why| if on { Ok(()) } else { Err(why) };
        let first = if self.run.is_some() {
            verb("send", "Stop", ReplayCmd::Stop, Ok(()))
        } else {
            let ready = ok(n > 0, "tick an identity first");
            verb("send", &format!("Send {n}…"), ReplayCmd::Send, ready)
        };
        let open = self
            .line(row)
            .map_or(Err(NO_ANSWER), |l| l.whole().map(|_| ()));
        let reveal = if self.reveal {
            "Mask credentials"
        } else {
            "Show credentials"
        };
        vec![
            first,
            verb("open", "Open in Recast", ReplayCmd::Open, open),
            verb(
                "compare",
                "Compare",
                ReplayCmd::Compare,
                self.pair().map(|_| ()),
            ),
            verb("new", "New identity…", ReplayCmd::New, Ok(())),
            verb("reveal", reveal, ReplayCmd::Reveal, Ok(())),
        ]
    }

    /// The title of the request's or the answer's pane.
    fn pane_title(&self, pane: usize) -> String {
        let Some(l) = self.line(self.cursor()) else {
            let title = if pane == REQUEST {
                "Original request"
            } else {
                "Original answer"
            };
            return title.to_owned();
        };
        let name = columns::clean(&l.planned.identity.name);
        if pane == ANSWER {
            return format!("Answer · as {name}");
        }
        match &l.state {
            State::Done(r) if !matches!(r.answer, Err(RowError::NotSent(_))) => {
                format!("Request · sent as {name}")
            }
            State::Sending => format!("Request · sending as {name}"),
            _ => format!("Request · as {name} · not sent"),
        }
    }

    /// The line under that title.
    fn pane_note(&self, pane: usize) -> String {
        let Some(l) = self.line(self.cursor()) else {
            return if pane == ANSWER && !self.has_answer(0) {
                "No answer was recorded".to_owned()
            } else {
                String::new()
            };
        };
        if pane == ANSWER {
            return match &l.state {
                State::Idle => "No answer yet".to_owned(),
                State::Sending => "Waiting for the answer…".to_owned(),
                State::Done(r) => match &r.answer {
                    Ok(_) if r.too_large => format!("Its body is {TOO_LARGE}"),
                    Ok(_) if !r.mentions.is_empty() => {
                        let all = listed(r.mentions.iter().cloned());
                        format!("Unlike the original: {all}")
                    }
                    Ok(_) => String::new(),
                    Err(RowError::Failed(w)) => format!("Failed · {w}"),
                    Err(RowError::NotSent(w)) => format!("Not sent · {w}"),
                },
            };
        }
        if let Some(why) = &l.planned.refused {
            return format!("Not sent · {}", columns::clean(why));
        }
        let of = |removed: bool| -> Vec<String> {
            let all = l.planned.changes.iter();
            all.filter(|c| (c.kind == ChangeKind::Removed) == removed)
                .map(|c: &Change| columns::clean(&c.item.to_string()))
                .collect()
        };
        let mut out = Vec::new();
        for (verb, names) in [("sets", of(false)), ("removes", of(true))] {
            if !names.is_empty() {
                out.push(format!("{verb} {}", names.join(", ")));
            }
        }
        if out.is_empty() {
            out.push("The same request: it had no session to change".to_owned());
        }
        if !l.planned.kept.is_empty() {
            out.push(format!("keeps {}", kept(l.planned.kept.iter())));
        }
        out.join(" · ")
    }

    /// Whether the note names what was changed and kept.
    fn lists(&self, pane: usize) -> bool {
        let line = self.line(self.cursor());
        pane == REQUEST && line.is_some_and(|l| l.planned.refused.is_none())
    }

    fn editor(&self, pane: usize) -> Option<&Editor> {
        if pane == REQUEST {
            Some(&self.request)
        } else {
            self.answer.as_ref()
        }
    }

    fn editor_mut(&mut self, pane: usize) -> Option<&mut Editor> {
        if pane == REQUEST {
            Some(&mut self.request)
        } else {
            self.answer.as_mut()
        }
    }

    fn layout(&self, area: Rect) -> render::Layout {
        render::layout(area, self.row_count(), self.panes.focus() == ANSWER)
    }

    // ---- state ----------------------------------------------------------------

    /// Shows the messages of the row under the cursor.
    fn show_row(&mut self) {
        let row = self.cursor();
        let Some(s) = &self.shown else { return };
        let (request, answer) = match row.checked_sub(1).and_then(|i| s.lines.get(i)) {
            Some(l) => (&l.planned.request, l.answer().map(|(_, a)| a)),
            None => (&s.request, s.original.as_ref()),
        };
        let request = if self.reveal {
            request.clone()
        } else {
            masked(request, &s.known())
        };
        if self.request.message().as_bytes() != request.as_bytes() {
            self.request = viewer(request);
        }
        let hidden = answer.filter(|_| !self.reveal).map(masked_answer);
        let answer = hidden.as_ref().or(answer);
        let now = self.answer.as_ref().map(|a| a.message().as_bytes());
        if now != answer.map(HttpMessage::as_bytes) {
            self.answer = answer.cloned().map(viewer);
        }
    }

    fn arrange(&mut self) {
        let lines = self.shown.as_ref().map_or(&[][..], |s| &s.lines);
        let rows = self.row_count();
        let by = |col: usize, a: usize, b: usize| -> Ordering {
            let at = |row: usize| row.checked_sub(1).and_then(|i| lines.get(i));
            let (Some(a), Some(b)) = (at(a), at(b)) else {
                return Ordering::Equal;
            };
            let (x, y) = (a.answer(), b.answer());
            match col {
                0 => a.planned.identity.name.cmp(&b.planned.identity.name),
                1 => {
                    let of = |x: Option<(&ReplayRow, &HttpMessage)>| x?.1.status_code();
                    of(x).cmp(&of(y))
                }
                2 => x.map(|x| body_len(x.1)).cmp(&y.map(|y| body_len(y.1))),
                3 => x.map(|x| x.0.elapsed).cmp(&y.map(|y| y.0.elapsed)),
                _ => {
                    let rank = |x: Option<(&ReplayRow, &HttpMessage)>| match x
                        .and_then(|x| x.0.compared)
                    {
                        Some(Compared::Same) => 0,
                        Some(Compared::CutShort) => 1,
                        Some(Compared::Differs(d)) => 200 - u32::from(d.body.unwrap_or(99)),
                        Some(Compared::NoOriginal) => 300,
                        None => 400,
                    };
                    rank(x).cmp(&rank(y))
                }
            }
        };
        self.table.arrange(rows, 1, by);
    }

    /// Asks for the requests of `source`.
    fn prepare(&mut self, source: ReplaySource, form: bool, api: Api) {
        self.source = Some(source.clone());
        match api {
            Some(api) => self.pending = Some((api.prepare(source), form)),
            None => {
                self.shown = None;
                self.error = Some(STARTING.to_owned());
            }
        }
    }

    /// The identities changed: the requests are built again (after the run,
    /// while one is on).
    fn rebuild(&mut self, api: Api) {
        self.stale = self.run.is_some();
        if self.stale || (self.shown.is_none() && self.pending.is_none()) {
            return;
        }
        if let Some(source) = self.source.clone() {
            let form = self.pending.is_some_and(|(_, f)| f);
            self.prepare(source, form, api);
        }
    }

    fn prepared(&mut self, p: Prepared, form: bool) {
        let plan = p.plan;
        // Built again: what was ticked and answered stays, for a request
        // that is still the same.
        let mut fresh = false;
        let mut old = match self.shown.take() {
            // The same request of another row has another answer: what was
            // compared belongs to that one.
            Some(s)
                if s.request == p.request
                    && s.target == plan.target
                    && s.parent == plan.parent
                    && s.original == plan.original
                    && s.cut == plan.original_cut =>
            {
                s.lines
            }
            _ => {
                self.reveal = false;
                self.mark = None;
                fresh = true;
                Vec::new()
            }
        };
        let mut line = |planned: PlannedRow| {
            let of = &planned.identity;
            let is = |i: &Identity| i.name == of.name && i.hosts == of.hosts;
            let was = old.iter().position(|l| is(&l.planned.identity));
            let (ticked, state) = match was.map(|i| old.swap_remove(i)) {
                Some(l) if l.planned.request == planned.request => (l.ticked, l.state),
                Some(l) => (l.ticked, State::Idle),
                None => (true, State::Idle),
            };
            Line {
                planned,
                ticked,
                state,
            }
        };
        let lines: Vec<Line> = plan.rows.into_iter().map(&mut line).collect();
        let shown = Shown {
            request: p.request,
            target: plan.target,
            original: plan.original,
            cut: plan.original_cut,
            elapsed: p.elapsed,
            parent: plan.parent,
            sent: p.sent,
            lines,
        };
        self.error = None;
        self.mark = self.mark.filter(|m| *m <= shown.lines.len());
        if form {
            self.form = Some(shown.form());
        }
        self.shown = Some(shown);
        self.arrange();
        if fresh {
            // What will be sent, not what was.
            self.table.select(1);
        }
        self.show_row();
    }

    fn on_notice(&mut self, n: &ReplayNotice, api: Api, cx: &mut ToolCx) {
        match n {
            ReplayNotice::Identities => self.rebuild(api),
            ReplayNotice::Prepared { request, result } => {
                let Some((_, form)) = self.pending.filter(|(r, _)| r == request) else {
                    return;
                };
                self.pending = None;
                match result {
                    Ok(p) => self.prepared((**p).clone(), form),
                    Err(e) => {
                        self.shown = None;
                        self.error = Some(e.clone());
                    }
                }
            }
            ReplayNotice::Row { request, row } => {
                let at = match &self.run {
                    Some((r, lines)) if r == request => lines.get(row.index).copied(),
                    _ => None,
                };
                if let Some(l) = at.and_then(|i| self.line_mut(i + 1)) {
                    l.state = State::Done(row.clone());
                    self.arrange();
                    self.show_row();
                }
            }
            ReplayNotice::Done { request } => {
                if self.run.as_ref().is_none_or(|(r, _)| r != request) {
                    return;
                }
                self.run = None;
                let mut stopped = 0;
                for l in self.shown.iter_mut().flat_map(|s| s.lines.iter_mut()) {
                    if matches!(l.state, State::Sending) {
                        l.state = State::Idle;
                        stopped += 1;
                    }
                }
                if stopped > 0 {
                    let what = format!("Stopped · {} without an answer", requests(stopped));
                    cx.toast(what, ToastLevel::Info);
                }
                self.show_row();
                if self.stale {
                    self.rebuild(api);
                }
            }
        }
    }

    // ---- commands ---------------------------------------------------------------

    /// Asks about the ticked rows: the scope first, then the requests.
    fn ask_send(&mut self, api: Api, cx: &mut ToolCx) {
        let Some(s) = &self.shown else {
            cx.toast("Choose a request first", ToastLevel::Info);
            return;
        };
        if self.run.is_some() || self.pending.is_some() {
            cx.toast("Still at it · try again in a moment", ToastLevel::Info);
            return;
        }
        let batch = s.ticked();
        if batch.plan.rows.is_empty() {
            cx.toast("Tick an identity first", ToastLevel::Info);
            return;
        }
        let Some(api) = api else {
            cx.toast(STARTING, ToastLevel::Info);
            return;
        };
        match api.check(&batch.plan, None) {
            Ok(()) => self.confirm(batch, None, cx),
            Err(ReplayError::Scope(RecastError::CastOutOfScope(_))) => {
                let dialog = crate::scope_gate::ask(
                    Purpose::Tool(ToolId::Replay),
                    &batch.plan.target.authority(),
                    crate::scope_gate::Send::Replay,
                );
                self.asked.ask(&dialog, Asked::OutOfScope(Box::new(batch)));
                cx.request(AppRequest::Confirm(Box::new(dialog)));
            }
            Err(e) => {
                let why = columns::clean(&format!("Not sent · {e}"));
                cx.toast(columns::fit(&why, 72), ToastLevel::Warn);
            }
        }
    }

    /// The question before every replay: how many, where, as whom.
    fn confirm(&mut self, batch: Batch, accepted: Option<Target>, cx: &mut ToolCx) {
        let plan = &batch.plan;
        let n = plan.rows.len();
        let Some(first) = plan.rows.first().map(|r| &r.request) else {
            return;
        };
        let first_line = self.shown.as_ref().map(|s| s.title_of(first));
        let first_line = first_line.unwrap_or_default();
        // Where it goes is the connection's, the Host and the TLS name's.
        let mut to = format!("To {}", columns::clean(&target_key(&plan.target)));
        let hosts = other_hosts(&plan.target, first);
        if !hosts.is_empty() {
            to.push_str(&format!(" · Host {}", listed(hosts.into_iter())));
        }
        if plan.target.sni() != plan.target.host {
            let sni = columns::clean(plan.target.sni());
            to.push_str(&format!(" · TLS name {}", columns::fit(&sni, 60)));
        }
        let mut lines = vec![
            first_line,
            to,
            format!("As {}", columns::clean(&names(plan))),
        ];
        let changes = plan.rows.iter().any(|r| can_change_data(&r.request));
        if changes {
            let method = String::from_utf8_lossy(first.method().unwrap_or_default());
            lines.push(format!(
                "{} can change data: {} will be sent.",
                columns::fit(&columns::clean(&method), 20),
                requests(n)
            ));
        }
        let kept = kept(plan.rows.iter().flat_map(|r| &r.kept));
        if !kept.is_empty() {
            lines.push(format!("Kept from the original: {kept}"));
        }
        lines.push(REFERENCE.to_owned());
        let title = format!("Send {}?", requests(n));
        let button = format!("Send {n}");
        let copy = ("sends", "sends nothing");
        let build = if changes {
            Dialog::destructive
        } else {
            Dialog::affirm
        };
        let said = lines.clone();
        let mut dialog = build(ToolId::Replay, title, lines, copy, button, Action::Cancel)
            .sized_to_content()
            .wrapping();
        // All of it: a dialog keeps the first four lines by itself.
        dialog.message = said;
        // No key of the view confirms it by being pressed twice.
        dialog.trigger = None;
        self.asked
            .ask(&dialog, Asked::Send(Box::new(batch), accepted));
        cx.request(AppRequest::Confirm(Box::new(dialog)));
    }

    /// The user confirmed `batch`: exactly those bytes go out.
    fn send(&mut self, batch: Batch, accepted: Option<Target>, api: Api, cx: &mut ToolCx) {
        let Some(api) = api else { return };
        // Rows built again since the question would send other bytes than
        // the user agreed to.
        let same = self.shown.as_ref().is_some_and(|s| {
            let is = |(p, i): (&PlannedRow, &usize)| {
                let line = s.lines.get(*i);
                line.is_some_and(|l| l.planned.request == p.request)
            };
            s.target == batch.plan.target && batch.plan.rows.iter().zip(&batch.at).all(is)
        });
        if !same || self.run.is_some() || self.pending.is_some() {
            cx.toast("Nothing sent · the requests changed", ToastLevel::Warn);
            return;
        }
        for i in &batch.at {
            if let Some(l) = self.line_mut(i + 1) {
                l.state = State::Sending;
            }
        }
        self.run = Some((api.send(batch.plan, accepted), batch.at));
        self.arrange();
        self.show_row();
    }

    /// A question was answered; `scope_off`: by its "turn off" button.
    fn answered(
        &mut self,
        id: DialogId,
        confirmed: bool,
        scope_off: bool,
        api: Api,
        cx: &mut ToolCx,
    ) {
        let Some(asked) = self.asked.answer(id) else {
            return;
        };
        match asked {
            Asked::OutOfScope(batch) if confirmed || scope_off => {
                if scope_off {
                    cx.request(AppRequest::ScopeEnforcementOff);
                }
                let accepted = Some(batch.plan.target.clone());
                self.confirm(*batch, accepted, cx);
            }
            Asked::Send(batch, accepted) if confirmed => self.send(*batch, accepted, api, cx),
            Asked::Delete {
                name,
                origin,
                hosts,
            } if confirmed => {
                if let Some(Err(e)) = api.map(|a| a.remove(&name, &origin, &hosts)) {
                    cx.toast(format!("Not deleted · {e}"), ToastLevel::Error);
                }
            }
            _ => {}
        }
    }

    /// The two rows Compare opens: the marked one, else the original, and
    /// the one under the cursor.
    fn pair(&self) -> Result<(usize, usize), &'static str> {
        let row = self.cursor();
        let other = self.mark.filter(|m| *m != row).unwrap_or(0);
        if row == other {
            Err("pick an identity's row")
        } else if !self.has_answer(row) || !self.has_answer(other) {
            Err(NO_ANSWER)
        } else {
            for l in [other, row].into_iter().filter_map(|r| self.line(r)) {
                l.whole()?;
            }
            Ok((other, row))
        }
    }

    fn scry_item(&self, row: usize) -> Option<ScryItem> {
        let s = self.shown.as_ref()?;
        let (label, request, response) = match self.line(row) {
            Some(l) => (
                format!("as {}", columns::clean(&l.planned.identity.name)),
                l.planned.request.clone(),
                l.answer().map(|(_, a)| a.clone()),
            ),
            None => ("original".to_owned(), s.request.clone(), s.original.clone()),
        };
        Some(ScryItem {
            label,
            request: Some(request),
            response,
            key: None,
        })
    }

    fn open_row(&self, cx: &mut ToolCx) {
        let (Some(s), Some(l)) = (&self.shown, self.line(self.cursor())) else {
            cx.toast("No answer to open yet", ToastLevel::Info);
            return;
        };
        let (r, a) = match l.whole() {
            Ok(x) => x,
            Err(why) => {
                cx.toast(format!("Not opened · {why}"), ToastLevel::Info);
                return;
            }
        };
        cx.request(AppRequest::OpenExchange(Box::new(Exchange {
            title: format!("as {}", columns::clean(&l.planned.identity.name)),
            request: l.planned.request.clone(),
            target: s.target.clone(),
            response: a.clone(),
            at: r.at,
            elapsed: r.elapsed,
            row: r.history,
        })));
    }

    fn ask_delete(&mut self, cx: &mut ToolCx) {
        let identity = self.line(self.cursor()).map(|l| &l.planned.identity);
        let (Some(i), Some(s)) = (identity.filter(|i| !i.is_logged_out()), &self.shown) else {
            cx.toast("Pick an identity of yours first", ToastLevel::Info);
            return;
        };
        let (name, origin) = (i.name.clone(), target_key(&s.target));
        let hosts = i.hosts.clone();
        let dialog = Dialog::destructive(
            ToolId::Replay,
            format!(
                "Delete identity {}?",
                columns::fit(&columns::clean(&name), 32)
            ),
            vec![format!(
                "Its credentials for {} are removed from the project.",
                form::place(&origin, &hosts)
            )],
            ("deletes", "keeps it"),
            "Delete",
            Action::Replay(ReplayCmd::Delete),
        )
        .sized_to_content()
        .wrapping();
        self.asked.ask(
            &dialog,
            Asked::Delete {
                name,
                origin,
                hosts,
            },
        );
        cx.request(AppRequest::Confirm(Box::new(dialog)));
    }

    fn command(&mut self, cmd: ReplayCmd, api: Api, cx: &mut ToolCx) {
        let row = self.cursor();
        match cmd {
            ReplayCmd::Send => self.ask_send(api, cx),
            ReplayCmd::Stop => match api.filter(|_| self.run.is_some()) {
                Some(api) => api.cancel(),
                None => cx.toast("Nothing is being sent", ToastLevel::Info),
            },
            ReplayCmd::Toggle => match self.line_mut(row) {
                Some(l) => match &l.planned.refused {
                    Some(why) => {
                        let why = columns::clean(&format!("Never sent there · {why}"));
                        cx.toast(columns::fit(&why, 72), ToastLevel::Info);
                    }
                    None => l.ticked = !l.ticked,
                },
                None => cx.toast("The original is not sent again", ToastLevel::Info),
            },
            ReplayCmd::Reveal => {
                self.reveal = !self.reveal;
                self.show_row();
            }
            ReplayCmd::Open => self.open_row(cx),
            ReplayCmd::Mark => self.mark = (self.mark != Some(row)).then_some(row),
            ReplayCmd::Compare => match self.pair() {
                Ok((a, b)) => {
                    if let (Some(a), Some(b)) = (self.scry_item(a), self.scry_item(b)) {
                        cx.request(AppRequest::OpenScry {
                            a: Box::new(a),
                            b: Box::new(b),
                        });
                    }
                }
                Err(why) => cx.toast(format!("Nothing to compare · {why}"), ToastLevel::Info),
            },
            ReplayCmd::New => match &self.shown {
                Some(s) => {
                    self.form = Some(s.form());
                }
                None => cx.toast("Choose a request first", ToastLevel::Info),
            },
            ReplayCmd::Delete => self.ask_delete(cx),
            ReplayCmd::As
            | ReplayCmd::IdentityFrom
            | ReplayCmd::Show
            | ReplayCmd::FormField(_)
            | ReplayCmd::FormSave => {}
        }
    }

    /// The keys while the form is open.
    fn form_action(&mut self, action: &Action, api: Api, cx: &mut ToolCx) -> Handled {
        if *action == Action::Replay(ReplayCmd::Reveal) {
            self.command(ReplayCmd::Reveal, api, cx);
            return Handled::Yes;
        }
        let Some(form) = self.form.as_mut() else {
            return Handled::No;
        };
        match form.handle(action) {
            form::Outcome::Open => {}
            form::Outcome::Cancel => self.form = None,
            form::Outcome::Save(identity) => {
                let name = columns::clean(&identity.name);
                match api.map(|a| a.put(*identity)) {
                    Some(Ok(())) => {
                        self.form = None;
                        cx.toast(format!("Identity {name} kept"), ToastLevel::Success);
                    }
                    Some(Err(e)) => form.problem = Some(e.to_string()),
                    None => form.problem = Some(STARTING.to_owned()),
                }
            }
        }
        Handled::Yes
    }

    /// A click on a table row: its tick box ticks, a double click opens.
    fn click_row(&mut self, row: u64, at: &MouseAt, action: &Action, api: Api, cx: &mut ToolCx) {
        self.panes.set_focus(TABLE);
        self.table
            .select_at(usize::try_from(row).unwrap_or(usize::MAX));
        self.show_row();
        let on_box = |b: Rect| (3..6).contains(&at.column.saturating_sub(b.x));
        let line = self.line(self.cursor()).is_some();
        if matches!(action, Action::DoubleClick(_)) {
            self.command(ReplayCmd::Open, api, cx);
        } else if line && self.body.is_some_and(on_box) {
            self.command(ReplayCmd::Toggle, api, cx);
        }
    }

    /// `Down` on the last row goes on to the verbs, `Send` first.
    fn leaves_table(&self, action: &Action) -> bool {
        *action == Action::ScrollDown
            && self.shown.is_some()
            && self
                .table
                .position()
                .is_some_and(|at| at + 1 == self.row_count())
    }

    /// The keys on the verbs: `Left` and `Right` choose, `Up` is back in the
    /// list.
    fn verb_action(&mut self, action: &Action, api: Api, cx: &mut ToolCx) -> Handled {
        let plain = |k: Key| matches!(action, Action::Key(c) if c.mods == Mods::NONE && c.key == k);
        let mut verbs = self.verbs();
        let n = verbs.len();
        if plain(Key::Right) {
            self.verb = (self.verb + 1) % n;
        } else if plain(Key::Left) {
            self.verb = (self.verb + n - 1) % n;
        } else if *action == Action::ScrollUp {
            self.panes.set_focus(TABLE);
        } else if *action == Action::ScrollDown {
            // The last stop of the list: `Tab` goes on to the request.
        } else if *action == Action::Confirm && self.verb < n {
            let v = verbs.swap_remove(self.verb);
            match v.enabled {
                Ok(()) => self.command(v.cmd, api, cx),
                Err(why) => cx.toast(why, ToastLevel::Info),
            }
        } else {
            return Handled::No;
        }
        Handled::Yes
    }

    /// [`ToolView::handle`] over any engine.
    fn handle_with(&mut self, action: &Action, api: Api, cx: &mut ToolCx) -> Handled {
        if self.form.is_some() {
            return self.form_action(action, api, cx);
        }
        let focus = self.panes.focus();
        match action {
            Action::Replay(cmd) if !cmd.is_from_elsewhere() => {
                self.command(*cmd, api, cx);
                Handled::Yes
            }
            Action::Table(cmd) => {
                if self.table.command(*cmd, COLUMNS) {
                    self.arrange();
                }
                Handled::Yes
            }
            Action::Click(at) | Action::DoubleClick(at) | Action::TripleClick(at) => {
                if let Some(HitTarget::Row { row, .. }) = at.target {
                    self.click_row(row, at, action, api, cx);
                    return Handled::Yes;
                }
                match at.target.as_ref().and_then(HitTarget::pane) {
                    Some((_, pane)) if pane >= REQUEST => {
                        self.panes.set_focus(pane);
                        self.message_action(pane, action, cx)
                    }
                    _ => handle_pane_navigation(&mut self.panes, action),
                }
            }
            Action::Drag { from, .. } | Action::DragEnd { from, .. } => {
                match from.target.as_ref().and_then(HitTarget::pane) {
                    Some((_, pane)) if pane >= REQUEST => self.message_action(pane, action, cx),
                    _ => Handled::No,
                }
            }
            Action::Cancel if self.run.is_some() => {
                self.command(ReplayCmd::Stop, api, cx);
                Handled::Yes
            }
            Action::FocusNext | Action::FocusPrev => {
                handle_pane_navigation(&mut self.panes, action)
            }
            _ if focus >= REQUEST => self.message_action(focus, action, cx),
            _ if focus == VERBS => self.verb_action(action, api, cx),
            Action::Confirm if self.shown.is_some() => {
                let row = self.cursor();
                let cmd = if row > 0 && self.has_answer(row) {
                    ReplayCmd::Open
                } else {
                    ReplayCmd::Toggle
                };
                self.command(cmd, api, cx);
                Handled::Yes
            }
            _ if self.leaves_table(action) => {
                self.verb = 0;
                self.panes.set_focus(VERBS);
                Handled::Yes
            }
            _ if self.table.navigate(action) => {
                self.show_row();
                Handled::Yes
            }
            _ => handle_pane_navigation(&mut self.panes, action),
        }
    }

    fn message_action(&mut self, pane: usize, action: &Action, cx: &mut ToolCx) -> Handled {
        let Some(ed) = self.editor_mut(pane) else {
            return Handled::No;
        };
        match ed.handle(action) {
            EditorOutcome::Handled | EditorOutcome::Edited => Handled::Yes,
            EditorOutcome::Rejected(r) => {
                cx.toast(r.message(), ToastLevel::Info);
                Handled::Yes
            }
            EditorOutcome::Ignored => Handled::No,
        }
    }

    fn row_menu(&self) -> Menu {
        let item = |v: Verb| -> Entry {
            let i = Item::new(Action::Replay(v.cmd)).label(v.label);
            match v.enabled {
                Ok(()) => i.into(),
                Err(why) => i.enabled_if(false, why).into(),
            }
        };
        let mut entries: Vec<Entry> = self.verbs().into_iter().map(item).collect();
        let row = self.cursor();
        let line = self.line(row);
        let yours = line.is_some_and(|l| !l.planned.identity.is_logged_out());
        entries.extend([
            Entry::Separator,
            Item::new(Action::Replay(ReplayCmd::Toggle))
                .label("Send as this one")
                .checked(line.is_some_and(|l| l.ticked))
                .enabled_if(line.is_some(), "the original")
                .into(),
            Item::new(Action::Replay(ReplayCmd::Mark))
                .label("Compare the next one with this")
                .checked(self.mark == Some(row))
                .into(),
            Item::new(Action::Replay(ReplayCmd::Delete))
                .label("Delete identity…")
                .enabled_if(yours, "not one of yours")
                .into(),
            Entry::Separator,
            Item::new(Action::Tag(crate::tags::TagCmd::Edit))
                .enabled_if(
                    crate::tools::Sources::tag_target(self).is_some(),
                    "not sent yet",
                )
                .into(),
            Entry::Separator,
            Item::new(Action::ColumnMenu).into(),
        ]);
        let menu = Menu::new(entries);
        match self.body.and_then(|b| self.table.menu_cell(b)) {
            Some(at) => menu.at(at),
            None => menu,
        }
    }
}

/// What the app knows about the tab: no lens of its own and no slot key;
/// its actions, the navigation menu and the palette lead here.
pub static DESCRIPTOR: crate::tools::descriptor::TabDescriptor = {
    use crate::tools::descriptor::{GoList, PaletteEntry, TabDescriptor};
    use std::borrow::Cow;

    const SHOW: Action = Action::Replay(ReplayCmd::Show);
    const PALETTE: &[PaletteEntry] = &[
        PaletteEntry::new(GoList::Pages, 3, "Replay as", SHOW),
        PaletteEntry::new(GoList::Place, 3, "Replay as", SHOW),
    ];

    TabDescriptor {
        title: Cow::Borrowed("Replay as"),
        keymap_context: Some(Context::Replay),
        layout_key: Cow::Borrowed("replay"),
        category: None,
        settings_section: None,
        lens: Cow::Borrowed(&[]),
        bench: None,
        palette: Cow::Borrowed(PALETTE),
    }
};

/// Runs `$body` with the engine of `$cx` as an [`Api`].
macro_rules! with_api {
    ($cx:ident, |$api:ident| $body:expr) => {{
        let engine = $cx.engine().cloned();
        let $api: Api = engine.as_ref().map(|a| a as &dyn ReplayApi);
        $body
    }};
}

impl ToolView for Replay {
    fn id(&self) -> ToolId {
        ToolId::Replay
    }

    crate::tools::sources_self!();

    fn tree(&self) -> crate::dispatch::LensTree {
        tree::lens_tree(self)
    }

    fn panes(&self) -> &PaneSet {
        &self.panes
    }

    fn panes_mut(&mut self) -> &mut PaneSet {
        &mut self.panes
    }

    fn pane_rects(&self, area: Rect) -> Vec<Rect> {
        let l = self.layout(area);
        vec![l.table, l.verbs, l.request, l.answer]
    }

    crate::tools::resizable_self!();
    crate::tools::lifecycle_self!();
    crate::tools::modal_self!();

    fn tool_context(&self) -> Option<Context> {
        DESCRIPTOR.keymap_context
    }

    /// A verb that cannot run now says why in the palette too.
    fn palette_rows(&self) -> super::PaletteRows {
        let off = self.verbs().into_iter();
        let off = off.filter_map(|v| Some((Action::Replay(v.cmd).id(), v.enabled.err()?)));
        (Vec::new(), off.collect())
    }

    fn focus_chain(&self) -> Vec<Context> {
        if self.form.is_some() {
            return form::Form::chain();
        }
        self.pane_chain(self.panes.focus())
    }

    fn text_field(&mut self) -> Option<crate::ui::roles::field::TextField<'_>> {
        self.form.as_mut()?.input().map(Into::into)
    }

    fn hints(&self) -> &'static [Hint] {
        const ROW: &[Hint] = &[
            Hint::new(Action::Confirm, "tick or open"),
            Hint::new(Action::Replay(ReplayCmd::Send), "send"),
            Hint::new(Action::FocusNext, "more"),
        ];
        const BAR: &[Hint] = &[
            Hint::new(Action::Confirm, "press"),
            Hint::new(Action::FocusPrev, "list"),
        ];
        match self.panes.focus() {
            _ if self.shown.is_none() || self.form.is_some() => &[],
            TABLE => ROW,
            VERBS => BAR,
            _ => &[],
        }
    }

    fn scroll_pane(&mut self, pane: usize, delta: i32, wheel: &Action, _cx: &mut ToolCx) {
        if pane < REQUEST {
            self.table.scroll(delta);
        } else if let Some(ed) = self.editor_mut(pane) {
            ed.handle(wheel);
        }
    }

    fn point_at(&mut self, at: &MouseAt, _cx: &mut ToolCx) {
        if let Some(HitTarget::Row { row, .. }) = at.target {
            self.table
                .select_at(usize::try_from(row).unwrap_or(usize::MAX));
            self.show_row();
        }
    }

    fn column_menu(&self) -> Option<(String, Menu)> {
        (self.shown.is_some() && self.form.is_none())
            .then(|| ("Columns".to_owned(), self.table.menu(COLUMNS)))
    }

    fn context_menu(&self, at: &MenuTarget) -> Option<Menu> {
        if self.form.is_some() || self.shown.is_none() {
            return None;
        }
        if let MenuTarget::Pointer(p) = at {
            if let Some(HitTarget::Button(a)) = &p.target {
                return matches!(**a, Action::Table(_)).then(|| self.table.menu(COLUMNS));
            }
            p.target.as_ref().and_then(HitTarget::pane)?;
        }
        let pane = self.panes.focus();
        if pane < REQUEST {
            return Some(self.row_menu());
        }
        let selected = self.editor(pane)?.selection().is_some();
        Some(Menu::new(vec![
            Item::new(Action::Copy)
                .label("Copy")
                .enabled_if(selected, crate::menu::NO_SELECTION)
                .into(),
            Item::new(Action::SelectAll).into(),
            Item::new(Action::Replay(ReplayCmd::Reveal))
                .label("Show credentials")
                .checked(self.reveal)
                .into(),
        ]))
    }

    fn on_layout(&mut self, hits: &HitMap, index: TabId) -> bool {
        let mut changed = false;
        for (slot, note) in hits.notes_for(index) {
            match (slot, note) {
                (TABLE, LayoutNote::Area(r)) => {
                    self.body = Some(r);
                    changed |= self.table.laid_out(r.height);
                }
                (REQUEST | ANSWER, LayoutNote::Editor(view)) => {
                    if let Some(ed) = self.editor_mut(slot) {
                        changed |= ed.set_view(view);
                    }
                }
                _ => {}
            }
        }
        changed
    }

    fn on_engine(&mut self, notice: &EngineNotice, cx: &mut ToolCx) {
        if let EngineNotice::Replay(n) = notice {
            with_api!(cx, |api| self.on_notice(n, api, cx));
        }
    }

    fn receive(&mut self, request: &AppRequest, cx: &mut ToolCx) -> bool {
        let AppRequest::ReplayAs {
            source,
            identity,
            from,
        } = request
        else {
            return false;
        };
        // What the user has under way stays: a run, or a form half filled.
        let busy = if self.run.is_some() {
            Some("Still sending · stop it first")
        } else if self.form.is_some() {
            Some("Save or cancel the new identity first")
        } else {
            None
        };
        if let Some(why) = busy {
            cx.toast(why, ToastLevel::Info);
            return true;
        }
        self.asked.clear();
        self.panes.set_focus(TABLE);
        self.from.clone_from(from);
        with_api!(cx, |api| self.prepare((**source).clone(), *identity, api));
        true
    }

    fn handle(&mut self, action: &Action, cx: &mut ToolCx) -> Handled {
        with_api!(cx, |api| self.handle_with(action, api, cx))
    }

    fn render(
        &self,
        index: TabId,
        area: Rect,
        frame: &mut ratatui::Frame,
        hits: &mut HitMap,
        cx: &RenderCx,
    ) {
        render::render(self, index, area, frame, hits, cx);
    }
}

impl crate::tools::Modal for Replay {
    fn modal_open(&self) -> bool {
        self.form.is_some()
    }

    fn held(&self) -> Vec<String> {
        let on = |(_, at): &(RequestId, Vec<usize>)| format!("Replay as · {}", requests(at.len()));
        self.run.iter().map(on).collect()
    }

    fn on_dialog(&mut self, id: DialogId, confirmed: bool, cx: &mut ToolCx) {
        with_api!(cx, |api| self.answered(id, confirmed, false, api, cx));
    }

    fn on_dialog_extra(&mut self, id: DialogId, n: u8, cx: &mut ToolCx) {
        let off = n == crate::scope_gate::TURN_OFF_BUTTON;
        with_api!(cx, |api| self.answered(id, false, off, api, cx));
    }
}

/// The row's exchange takes tags (TAGS), the original's as well as an
/// identity's; a replay starts without the original's.
impl crate::tools::Sources for Replay {
    fn tag_target(&self) -> Option<crate::tags::TagTarget> {
        let s = self.shown.as_ref().filter(|_| self.form.is_none())?;
        let (id, who) = match self.line(self.cursor()) {
            Some(l) => (l.answer()?.0.history?, l.planned.identity.name.as_str()),
            None => (s.parent?, "original"),
        };
        Some(crate::tags::TagTarget {
            ids: vec![id],
            title: format!("{id} {}", columns::clean(who)),
        })
    }

    fn no_tag_target(&self) -> Option<&'static str> {
        if self.shown.is_none() || self.tag_target().is_some() {
            return None;
        }
        Some(match self.line(self.cursor()) {
            Some(l) if l.answer().is_none() => "Send it first · a sent request takes tags",
            _ => "This request is not in the history",
        })
    }
}

impl crate::tools::Lifecycle for Replay {
    fn on_hide(&mut self, _cx: &mut ToolCx) {
        // Credentials are not left on screen for the next visit.
        self.reveal = false;
        self.show_row();
    }
}

impl crate::tools::Resizable for Replay {
    fn split_panes(&self) -> &PaneSet {
        &self.panes
    }

    fn split_panes_mut(&mut self) -> &mut PaneSet {
        &mut self.panes
    }

    fn split_boundary_horizontal(&self, _boundary: usize, _area: Rect) -> bool {
        false
    }

    fn resize_split(&mut self, boundary: usize, delta_cells: i32, _area: Rect) {
        self.table.resize(COLUMNS, boundary, delta_cells);
    }

    fn reset_split(&mut self, boundary: usize) {
        self.table.reset(COLUMNS, boundary);
    }

    fn resize_focused_split(&mut self, _delta_cells: i32, _area: Rect) {}

    fn toggle_split(&mut self) {}

    fn view_tree(&self, _view: usize) -> Option<&crate::tools::layout::LayoutTree> {
        None
    }

    fn view_tree_mut(&mut self, _view: usize) -> Option<&mut crate::tools::layout::LayoutTree> {
        None
    }

    fn split_persist(&self) -> (Option<crate::tools::Orientation>, Option<Vec<u16>>) {
        (None, None)
    }

    fn apply_split(&mut self, _: Option<crate::tools::Orientation>, _: Option<&[u16]>) {}

    fn saved_columns(&self) -> Option<Option<String>> {
        Some(self.table.to_text(COLUMNS))
    }

    fn apply_columns(&mut self, text: &str) {
        self.table.apply_text(COLUMNS, text);
    }

    fn no_split_reason(&self) -> &'static str {
        "drag a column's edge here"
    }
}
