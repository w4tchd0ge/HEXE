//! The form that edits what one Oracle link answers (K10,
//! `docs/ux/signals.md` §12): status, headers and body for one payload. The
//! form holds the three editable fields; the engine keeps the answer and
//! sends it in the background, and what it reports comes back as a
//! [`LinkState`] the form reads for its state line.
//!
//! Nothing here is offered to agents (rule 10): a saved response is served
//! to third parties from the user's domain. Header values and the body are
//! never put in the tree (only the status, the header names and the body's
//! size are).

use hexe_core::oast::responses::{LinkResponse, LinkState, Opened, Part, Phase, Problem, Support};
use hexe_core::oast::PayloadId;
use hexe_core::tree::{
    ActionKind, ActionName, AgentExposure, ContextName, NodeAction, NodeId, NodeKey, NodeSpec,
    NodeState, Role, TreeText,
};
use ratatui::layout::Rect;

use crate::action::{Action, OastCmd};
use crate::editor::{Editor, EditorOptions, ViewMode};
use crate::engine::ResponseRefused;
use crate::keymap::Context;
use crate::line_input::LineInput;
use crate::tools::proxy::columns;
use crate::tools::tab::TabId;
use crate::ui::roles::field::Look as FieldLook;
use crate::ui::roles::form::{EditorLook, Form as FormLayout, Look, Piece, Tone};
use crate::ui::roles::{Paint, PaintItem};

/// Longest status line the field takes (`302 Found` and then some).
const MAX_STATUS: usize = 128;
/// The label column of the form's rows.
const LABEL_W: u16 = 10;
/// Widest the form's box gets.
const MAX_W: u16 = 100;
/// Tallest the form's box gets.
const MAX_H: u16 = 34;

/// Which field of the form has the keys.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Focus {
    Status,
    Headers,
    Body,
    /// Button `n` of the row ([`Form::buttons`]).
    Button(usize),
}

/// One button of the form.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Button {
    Save,
    Reset,
    Overwrite,
    UseServers,
    Cancel,
}

impl Button {
    fn label(self) -> &'static str {
        match self {
            Self::Save => "Save",
            Self::Reset => "Reset to default",
            Self::Overwrite => "Overwrite",
            Self::UseServers => "Use the server's",
            Self::Cancel => "Cancel",
        }
    }

    fn key(self) -> &'static str {
        match self {
            Self::Save => "save",
            Self::Reset => "reset",
            Self::Overwrite => "overwrite",
            Self::UseServers => "theirs",
            Self::Cancel => "cancel",
        }
    }
}

/// What a save or reset asked the engine to do.
pub(super) enum Ask {
    /// Set the link's response (`None`: the default one), at this revision.
    Set(Option<LinkResponse>, u64),
    /// End the conflict, taking the server's.
    TakeServers,
}

/// The open form for one payload's link.
pub(super) struct Form {
    /// The payload whose link this edits.
    pub id: PayloadId,
    /// The link as copied (`<label>.<domain>`), target text when shown.
    link: String,
    /// The revision the form was opened at; a save carries it so a change
    /// since is caught ([`ResponseBook`](hexe_core::oast::responses)).
    rev: u64,
    /// The server has a different response than the one opened: the user
    /// decides (`Overwrite` / `Use the server's`).
    conflict: bool,
    /// The link had a custom response when the form opened.
    had_custom: bool,
    /// The status line (`302 Found`).
    status: LineInput,
    /// The headers, `Content-Type` first, one `Name: value` a line.
    headers: Editor,
    /// The body bytes.
    body: Editor,
    /// Where the keys are.
    focus: Focus,
    /// The status text the editors started with, to tell edits.
    base_status: String,
    base_headers: Vec<u8>,
    base_body: Vec<u8>,
    /// What was wrong with the fields at the last save (cleared on an edit).
    problem: Option<Problem>,
    /// A first `Esc`/`Cancel` with edits armed the drop; the next drops.
    leaving: bool,
}

impl std::fmt::Debug for Form {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ResponseForm")
            .field("id", &self.id.as_str())
            .field("focus", &self.focus)
            .field("conflict", &self.conflict)
            .finish_non_exhaustive()
    }
}

/// A plain-text editor for a header block or a body (no HTTP parsing; its
/// own line ends are kept).
fn editor(bytes: Vec<u8>) -> Editor {
    Editor::new(hexe_core::http::HttpMessage::response(bytes)).with_options(EditorOptions {
        mode: ViewMode::Text,
        wrap: true,
        line_numbers: false,
        show_status: false,
        private: true,
        plain_breaks: true,
        ..EditorOptions::default()
    })
}

impl Form {
    /// Opens the form for payload `id` (link `link`) at what the engine has
    /// ([`Opened`]).
    pub(super) fn open(id: PayloadId, link: String, opened: Opened) -> Self {
        let base = opened.wanted.as_deref().cloned().unwrap_or_default();
        let base_status = base.status_text();
        let base_headers = base.header_text().into_bytes();
        let mut status = LineInput::capped(MAX_STATUS);
        status.insert_str(&base_status);
        Self {
            id,
            link,
            rev: opened.rev,
            conflict: opened.theirs.is_some(),
            had_custom: opened.wanted.is_some(),
            status,
            headers: editor(base_headers.clone()),
            body: editor(base.body.clone()),
            focus: Focus::Status,
            base_status,
            base_headers,
            base_body: base.body,
            problem: None,
            leaving: false,
        }
    }

    /// True while the form's fields differ from what was last saved.
    pub(super) fn edited(&self) -> bool {
        self.status.text() != self.base_status
            || self.headers.message().as_bytes() != self.base_headers
            || self.body.message().as_bytes() != self.base_body
    }

    /// The buttons in the row, in order.
    fn buttons(&self) -> [Button; 3] {
        if self.conflict {
            [Button::Overwrite, Button::UseServers, Button::Cancel]
        } else {
            [Button::Save, Button::Reset, Button::Cancel]
        }
    }

    /// Builds the response from the fields (`None`: the default one, when
    /// they spell exactly it).
    fn compose(&self) -> Result<Option<LinkResponse>, Problem> {
        let response = LinkResponse::from_text(
            self.status.text(),
            self.headers.message().as_bytes(),
            self.body.message().as_bytes(),
        )?;
        Ok((response != LinkResponse::default()).then_some(response))
    }

    /// Puts `response`'s text into the fields and takes it as the base, so
    /// nothing counts as edited until the user types again.
    fn show(&mut self, response: &LinkResponse) {
        self.base_status = response.status_text();
        self.base_headers = response.header_text().into_bytes();
        self.base_body = response.body.clone();
        self.status = LineInput::capped(MAX_STATUS);
        self.status.insert_str(&self.base_status);
        let _ = self.headers.replace_all(&self.base_headers);
        let _ = self.body.replace_all(&self.base_body);
        self.problem = None;
    }

    /// Moves the keys to the field a problem is in.
    fn focus_problem(&mut self) {
        if let Some(p) = &self.problem {
            self.focus = match p.part {
                Part::Status => Focus::Status,
                Part::Headers => Focus::Headers,
                Part::Body => Focus::Body,
            };
        }
    }

    /// Steps the focus by `delta` through Status, Headers, Body and the
    /// buttons.
    fn step_focus(&mut self, delta: i32) {
        let order = [Focus::Status, Focus::Headers, Focus::Body];
        let n = order.len() as i32 + 3;
        let at = match self.focus {
            Focus::Status => 0,
            Focus::Headers => 1,
            Focus::Body => 2,
            Focus::Button(b) => 3 + b.min(2) as i32,
        };
        let next = (at + delta).rem_euclid(n);
        self.focus = match next {
            0 => Focus::Status,
            1 => Focus::Headers,
            2 => Focus::Body,
            b => Focus::Button((b - 3) as usize),
        };
    }

    /// Moves between the buttons; `false` when the focus is not on one.
    fn step_button(&mut self, delta: i32) -> bool {
        if let Focus::Button(b) = self.focus {
            let n = self.buttons().len() as i32;
            self.focus = Focus::Button((b as i32 + delta).rem_euclid(n) as usize);
            true
        } else {
            false
        }
    }

    /// What pressing the focused button does; `None` for a field.
    fn pressed(&mut self) -> Outcome {
        match self.focus {
            Focus::Button(b) => {
                let button = self.buttons().get(b).copied().unwrap_or(Button::Cancel);
                self.press(button)
            }
            // Enter in the status field saves; in an editor it is a line end.
            Focus::Status => self.press(if self.conflict {
                Button::Overwrite
            } else {
                Button::Save
            }),
            _ => Outcome::None,
        }
    }

    /// Carries out `button`.
    fn press(&mut self, button: Button) -> Outcome {
        match button {
            Button::Save | Button::Overwrite => match self.compose() {
                Ok(response) => Outcome::Ask(Ask::Set(response, self.rev)),
                Err(problem) => {
                    self.problem = Some(problem);
                    self.focus_problem();
                    Outcome::None
                }
            },
            Button::Reset => {
                let had = self.had_custom || self.edited();
                let default = LinkResponse::default();
                let nothing = !self.had_custom && self.base_is_default() && !self.edited();
                self.show(&default);
                if nothing {
                    Outcome::Toast("This link already has the default response")
                } else if had && self.had_custom {
                    Outcome::Ask(Ask::Set(None, self.rev))
                } else {
                    // Only unsaved edits: the default text is back, nothing
                    // to send.
                    Outcome::None
                }
            }
            Button::UseServers => Outcome::Ask(Ask::TakeServers),
            Button::Cancel => self.leave(),
        }
    }

    /// Whether the saved base is the default response.
    fn base_is_default(&self) -> bool {
        let default = LinkResponse::default();
        self.base_status == default.status_text()
            && self.base_headers == default.header_text().into_bytes()
            && self.base_body == default.body
    }

    /// A first `Esc`/`Cancel` with edits warns; the next drops.
    fn leave(&mut self) -> Outcome {
        if self.edited() && !self.leaving {
            self.leaving = true;
            Outcome::Stay
        } else {
            Outcome::Close
        }
    }

    /// How a save or reset went; the engine answered `result` for `ask`.
    pub(super) fn settled(
        &mut self,
        ask: &Ask,
        result: Result<u64, ResponseRefused>,
        reopen: Opened,
    ) {
        match result {
            Ok(rev) => {
                self.rev = rev;
                self.conflict = false;
                self.leaving = false;
                if let Ask::Set(response, _) = ask {
                    let shown = response.clone().unwrap_or_default();
                    self.show(&shown);
                    self.had_custom = response.is_some();
                } else {
                    // Took the server's: show what it has now.
                    self.reopen(reopen);
                }
            }
            Err(ResponseRefused::Changed) => self.reopen(reopen),
            Err(ResponseRefused::NotRunning) => {
                self.problem = Some(Problem {
                    part: Part::Status,
                    text: "Oracle is not running".to_owned(),
                });
            }
        }
    }

    /// Re-reads the server's response into the form after a conflict.
    fn reopen(&mut self, opened: Opened) {
        self.rev = opened.rev;
        self.conflict = opened.theirs.is_some();
        self.had_custom = opened.wanted.is_some();
        let shown = opened.wanted.as_deref().cloned().unwrap_or_default();
        self.show(&shown);
        if let Focus::Button(_) = self.focus {
            self.focus = Focus::Status;
        }
    }

    /// Clears the armed-drop and any problem after an edit.
    fn touched(&mut self) {
        self.leaving = false;
        self.problem = None;
    }

    /// The focus chain while the form has the keys.
    pub(super) fn chain(&self) -> Vec<Context> {
        match self.focus {
            Focus::Status => vec![Context::TextInput, Context::Oracle],
            Focus::Headers | Focus::Body => vec![Context::Editor, Context::Oracle],
            Focus::Button(_) => vec![Context::Oracle],
        }
    }
}

/// The mark after a payload's name in the list (`[302 ↻]`); `None` for a
/// link with the default response and nothing in flight.
pub(super) fn list_mark(state: &LinkState) -> Option<String> {
    let code = match (state.wanted, state.live) {
        (None, None) => return None,
        (Some(c), _) => c.to_string(),
        (None, Some(_)) => "default".to_owned(),
    };
    let tag = match &state.phase {
        Phase::Sending => " ↻",
        Phase::Failed { .. } => " ✗",
        Phase::Changed => " !",
        Phase::Unconfirmed | Phase::Held => " •",
        Phase::Live(_) => "",
    };
    Some(format!("[{code}{tag}]"))
}

/// What handling an action in the form led to.
pub(super) enum Outcome {
    /// Nothing more to do; the form stays open.
    None,
    /// Ask the engine to do this.
    Ask(Ask),
    /// Toast this and stay.
    Toast(&'static str),
    /// Close the form.
    Close,
    /// Keep it open (a first Esc with edits).
    Stay,
}

impl Form {
    /// Handles `action` while the form has the keys. `None` means the form
    /// did not use it (the caller decides, e.g. leaves an unedited form).
    pub(super) fn handle(&mut self, action: &Action) -> Option<Outcome> {
        use crate::editor::EditorOutcome;
        use crate::keymap::chord::Key;
        use crate::keymap::Mods;
        use crate::line_input::InputOutcome;
        match action {
            Action::Cancel => return Some(self.leave()),
            Action::Confirm => return Some(self.pressed()),
            Action::FocusNext => {
                self.step_focus(1);
                return Some(Outcome::None);
            }
            Action::FocusPrev => {
                self.step_focus(-1);
                return Some(Outcome::None);
            }
            Action::Oast(OastCmd::SaveResponse) => return Some(self.press(Button::Save)),
            Action::Oast(OastCmd::ResetResponse) => return Some(self.press(Button::Reset)),
            Action::Oast(OastCmd::ReloadResponse) if self.conflict => {
                return Some(self.press(Button::UseServers))
            }
            // A click put the keys in a field (mouse only).
            Action::Signals(super::actions::SignalsCmd::ResponseField(n)) => {
                self.focus_field(*n);
                return Some(Outcome::None);
            }
            // On a button: Space presses it, ←→ move between buttons.
            Action::Key(chord) if matches!(self.focus, Focus::Button(_)) => {
                let plain = chord.mods == Mods::NONE;
                return Some(match chord.key {
                    Key::Char(' ') if plain => self.pressed(),
                    Key::Left if plain => {
                        self.step_button(-1);
                        Outcome::None
                    }
                    Key::Right if plain => {
                        self.step_button(1);
                        Outcome::None
                    }
                    _ => Outcome::None,
                });
            }
            _ => {}
        }
        // Everything else goes to the focused field or editor; an action it
        // does not use is left to the caller.
        match self.focus {
            Focus::Status => match self.status.handle(action) {
                InputOutcome::Ignored => None,
                InputOutcome::Commit => Some(self.pressed()),
                InputOutcome::Cancel => Some(self.leave()),
                InputOutcome::Edited => {
                    self.touched();
                    Some(Outcome::None)
                }
            },
            Focus::Headers => match self.headers.handle(action) {
                EditorOutcome::Ignored => None,
                EditorOutcome::Edited => {
                    self.touched();
                    Some(Outcome::None)
                }
                _ => Some(Outcome::None),
            },
            Focus::Body => match self.body.handle(action) {
                EditorOutcome::Ignored => None,
                EditorOutcome::Edited => {
                    self.touched();
                    Some(Outcome::None)
                }
                _ => Some(Outcome::None),
            },
            Focus::Button(_) => None,
        }
    }

    /// Sets which field the keys are in (a click on it; mouse only).
    pub(super) fn focus_field(&mut self, n: usize) {
        self.focus = match n {
            1 => Focus::Headers,
            2 => Focus::Body,
            _ => Focus::Status,
        };
    }

    /// The view geometry of editor `pane` after a frame, so the mouse hits
    /// the right byte.
    pub(super) fn set_view(&mut self, pane: usize, view: crate::editor::EditorView) {
        if pane == super::FORM_HEADERS_PANE {
            self.headers.set_view(view);
        } else if pane == super::FORM_BODY_PANE {
            self.body.set_view(view);
        }
    }

    /// Moves the caret of editor `pane` to a cell (a right-click).
    pub(super) fn point_at(&mut self, pane: usize, col: u16, row: u16) {
        self.focus_field(if pane == super::FORM_HEADERS_PANE {
            1
        } else {
            2
        });
        if pane == super::FORM_HEADERS_PANE {
            self.headers.point_at(col, row);
        } else {
            self.body.point_at(col, row);
        }
    }

    /// Scrolls or clicks in editor `pane` (the mouse under the form).
    pub(super) fn editor_mouse(&mut self, pane: usize, action: &Action) {
        self.focus_field(if pane == super::FORM_HEADERS_PANE {
            1
        } else {
            2
        });
        let edited = if pane == super::FORM_HEADERS_PANE {
            matches!(
                self.headers.handle(action),
                crate::editor::EditorOutcome::Edited
            )
        } else {
            matches!(
                self.body.handle(action),
                crate::editor::EditorOutcome::Edited
            )
        };
        if edited {
            self.touched();
        }
    }
}

/// The dialog's node id under the Signals lens.
pub(super) fn dialog_id() -> NodeId {
    super::tree::Ids::lens().child(&NodeKey::slot("response"))
}

/// `action` on node `id`, never an agent's (rule 10).
fn act(
    resolve: &mut Vec<(NodeId, ActionName, Action)>,
    id: NodeId,
    action: Action,
    kind: ActionKind,
) -> NodeAction {
    let name = action.id();
    let a = NodeAction::new(name, action.title(), kind).agent(AgentExposure::Never);
    resolve.push((id, ActionName::new(name), action));
    a
}

/// The state line for the form, and the mark for the list, computed from
/// the engine's [`LinkState`] and the form's own edits.
fn state_line(form: &Form, state: Option<&LinkState>, support: Option<Support>) -> (String, Tone) {
    if form.conflict {
        return ("! changed on the server meanwhile".to_owned(), Tone::Warn);
    }
    if form.edited() {
        return ("• not saved yet".to_owned(), Tone::Warn);
    }
    // Support off: what was saved cannot be live; say so plainly.
    if let Some(why) = support.and_then(Support::problem) {
        if state.map(|s| s.wanted.is_some()).unwrap_or(false) {
            return (format!("✗ not live · {why}"), Tone::Danger);
        }
    }
    match state.map(|s| &s.phase) {
        Some(Phase::Unconfirmed) => (
            "• saved in the project, not confirmed yet".to_owned(),
            Tone::Muted,
        ),
        Some(Phase::Held) => (
            "• saved in the project, not sent · Save sends it".to_owned(),
            Tone::Muted,
        ),
        Some(Phase::Sending) => ("↻ saving…".to_owned(), Tone::Muted),
        Some(Phase::Live(at)) => (
            format!(
                "✓ live on the server since {}",
                super::text::when(Some(*at), std::time::SystemTime::now())
            ),
            Tone::Ok,
        ),
        Some(Phase::Failed { why, again }) => {
            let live = state.and_then(|s| s.live).is_some();
            let mut line = if live {
                format!("✗ not saved · {why} · the one before stays live")
            } else {
                format!("✗ not live · {why}")
            };
            if *again {
                line.push_str(" · HEXE tries again");
            }
            (line, Tone::Danger)
        }
        Some(Phase::Changed) => ("! changed on the server meanwhile".to_owned(), Tone::Warn),
        None => ("default response".to_owned(), Tone::Muted),
    }
}

/// The note under the body.
fn note(form: &Form, state: Option<&LinkState>, unsaved: bool) -> Option<(String, Tone)> {
    if let Some(p) = &form.problem {
        return Some((p.text.clone(), Tone::Danger));
    }
    if form.leaving {
        return Some(("Unsaved edits · again to drop them".to_owned(), Tone::Warn));
    }
    if unsaved {
        return Some((
            "The project file could not be written · HEXE tries again".to_owned(),
            Tone::Warn,
        ));
    }
    if state.is_some_and(|s| s.shared) {
        return Some((
            "Another rule on the server also matches this link".to_owned(),
            Tone::Muted,
        ));
    }
    let no_body = form
        .status
        .text()
        .split_whitespace()
        .next()
        .and_then(|c| c.parse::<u16>().ok())
        .is_some_and(|c| matches!(c, 204 | 205 | 304));
    Some(if no_body {
        ("A 204 is sent without a body".to_owned(), Tone::Muted)
    } else {
        (
            "The server adds Content-Length and Connection itself".to_owned(),
            Tone::Muted,
        )
    })
}

/// The header names, for the tree (not their values).
fn header_names(form: &Form) -> String {
    let text = String::from_utf8_lossy(form.headers.message().as_bytes());
    let names: Vec<String> = text
        .lines()
        .filter_map(|l| l.split_once(':').map(|(n, _)| n.trim().to_owned()))
        .filter(|n| !n.is_empty())
        .collect();
    columns::clean(&names.join(", "))
}

/// `3 lines`, `1 line`.
fn lines_caption(bytes: &[u8]) -> String {
    let n = String::from_utf8_lossy(bytes).lines().count().max(1);
    format!("{n} line{}", if n == 1 { "" } else { "s" })
}

/// The hint line.
const HINT: &str = "Tab next field · Enter in Status saves · Esc cancels";
/// The hint while a conflict is shown.
const HINT_CONFLICT: &str = "Overwrite keeps yours · Use the server's takes theirs · Esc cancels";

/// The form as a `MODAL` `Dialog` node under the Signals lens, its actions
/// pushed to `resolve`. `state` is what the engine reports for the link.
pub(super) fn node(
    form: &Form,
    state: Option<&LinkState>,
    support: Option<Support>,
    unsaved: bool,
    resolve: &mut Vec<(NodeId, ActionName, Action)>,
) -> NodeSpec {
    let id = dialog_id();
    let focused = |f: Focus| form.focus == f;
    let mut dialog = NodeSpec::new(
        NodeKey::slot("response"),
        Role::Dialog,
        TreeText::hexe("Edit Oracle's Response"),
    )
    .state(NodeState::MODAL)
    .context(ContextName::new(Context::Oracle.name()));
    // The link (target text: it carries the chosen custom data).
    dialog = dialog.child(
        NodeSpec::new(
            NodeKey::slot("link"),
            Role::Paragraph,
            TreeText::hexe("Link"),
        )
        .value(TreeText::target(columns::clean(&form.link))),
    );
    // The state, as the server last reported it.
    let (line, _) = state_line(form, state, support);
    dialog = dialog.child(
        NodeSpec::new(
            NodeKey::slot("state"),
            Role::Status,
            TreeText::hexe("State"),
        )
        .value(TreeText::hexe(line)),
    );
    // Status: a one-line text field.
    let status_id = id.child(&NodeKey::slot("status"));
    let mut status = NodeSpec::new(
        NodeKey::slot("status"),
        Role::Field(hexe_core::field::FieldKind::Text {
            max: MAX_STATUS,
            default: String::new(),
            hint: String::new(),
        }),
        TreeText::hexe("Status"),
    )
    .value(TreeText::hexe(form.status.text().to_owned()))
    .state(if focused(Focus::Status) {
        NodeState::FOCUSABLE | NodeState::FOCUSED
    } else {
        NodeState::FOCUSABLE
    })
    .action(act(
        resolve,
        status_id,
        Action::Signals(super::actions::SignalsCmd::ResponseField(0)),
        ActionKind::Primary,
    ));
    if focused(Focus::Status) {
        status = status.context(ContextName::new(Context::TextInput.name()));
    }
    dialog = dialog.child(status);
    // Headers and body: the editors (names and size only in the tree).
    dialog = dialog.child(editor_node(
        form,
        "headers",
        "Headers",
        Focus::Headers,
        TreeText::target(header_names(form)),
        lines_caption(form.headers.message().as_bytes()),
        1,
        resolve,
    ));
    let body_len = form.body.message().as_bytes().len() as u64;
    dialog = dialog.child(editor_node(
        form,
        "body",
        "Body",
        Focus::Body,
        TreeText::hexe(columns::size(body_len)),
        columns::size(body_len),
        2,
        resolve,
    ));
    // The note / problem.
    if let Some((text, _)) = note(form, state, unsaved) {
        let role = if form.problem.is_some() {
            Role::Alert
        } else {
            Role::Paragraph
        };
        dialog = dialog.child(NodeSpec::new(
            NodeKey::slot("note"),
            role,
            TreeText::hexe(text),
        ));
    }
    // The buttons.
    let bar = id.child(&NodeKey::slot("buttons"));
    let mut row = NodeSpec::new(
        NodeKey::slot("buttons"),
        Role::Toolbar,
        TreeText::hexe("Buttons"),
    );
    for (i, button) in form.buttons().iter().enumerate() {
        let key = button.key();
        let node_id = bar.child(&NodeKey::Slot(std::borrow::Cow::Owned(key.to_owned())));
        let mut b = NodeSpec::new(
            NodeKey::Slot(std::borrow::Cow::Owned(key.to_owned())),
            Role::Button,
            TreeText::hexe(button.label()),
        )
        .state(NodeState::FOCUSABLE)
        .action(act(
            resolve,
            node_id,
            press_action(*button),
            ActionKind::Primary,
        ));
        if focused(Focus::Button(i)) {
            b = b.state(NodeState::FOCUSABLE | NodeState::FOCUSED);
        }
        row = row.child(b);
    }
    dialog = dialog.child(row);
    dialog.child(NodeSpec::new(
        NodeKey::slot("hint"),
        Role::Paragraph,
        TreeText::hexe(if form.conflict { HINT_CONFLICT } else { HINT }),
    ))
}

/// The action a button runs (resolved as the form's command).
fn press_action(button: Button) -> Action {
    match button {
        Button::Save | Button::Overwrite => Action::Oast(OastCmd::SaveResponse),
        Button::Reset => Action::Oast(OastCmd::ResetResponse),
        Button::UseServers => Action::Oast(OastCmd::ReloadResponse),
        Button::Cancel => Action::Cancel,
    }
}

/// A `MultilineTextInput` node for an editor field.
#[allow(clippy::too_many_arguments)]
fn editor_node(
    form: &Form,
    key: &'static str,
    label: &'static str,
    focus: Focus,
    value: TreeText,
    _caption: String,
    _pane: usize,
    resolve: &mut Vec<(NodeId, ActionName, Action)>,
) -> NodeSpec {
    let id = dialog_id().child(&NodeKey::slot(key));
    let mut node = NodeSpec::new(
        NodeKey::slot(key),
        Role::MultilineTextInput,
        TreeText::hexe(label),
    )
    .value(value)
    .state(if form.focus == focus {
        NodeState::FOCUSABLE | NodeState::FOCUSED
    } else {
        NodeState::FOCUSABLE
    })
    .action(act(
        resolve,
        id,
        Action::Signals(super::actions::SignalsCmd::ResponseField(
            if focus == Focus::Headers { 1 } else { 2 },
        )),
        ActionKind::Primary,
    ));
    if form.focus == focus {
        node = node.context(ContextName::new(Context::Editor.name()));
    }
    node
}

/// Fills the form's status input and its two editors into `paint`, keyed by
/// their nodes.
pub(super) fn fill<'a>(form: &'a Form, paint: &mut Paint<'a>) {
    let id = dialog_id();
    paint.put(
        id.child(&NodeKey::slot("status")),
        PaintItem::Input(&form.status),
    );
    paint.put(
        id.child(&NodeKey::slot("headers")),
        PaintItem::Editor(&form.headers),
    );
    paint.put(
        id.child(&NodeKey::slot("body")),
        PaintItem::Editor(&form.body),
    );
}

/// The form's dialog node, if one is open (pulls the link's state and the
/// server's support from `t`).
pub(super) fn node_if(
    t: &super::Signals,
    resolve: &mut Vec<(NodeId, ActionName, Action)>,
) -> Option<NodeSpec> {
    let form = t.response.as_ref()?;
    let state = t.responses.links.get(&form.id);
    Some(node(
        form,
        state,
        t.responses.support,
        t.responses.unsaved,
        resolve,
    ))
}

/// The form's layout in `area` for the `tab`, if one is open.
pub(super) fn layout_if(t: &super::Signals, tab: TabId, area: Rect) -> Option<FormLayout> {
    let form = t.response.as_ref()?;
    let state = t.responses.links.get(&form.id);
    Some(layout(
        form,
        state,
        t.responses.support,
        t.responses.unsaved,
        tab,
        area,
    ))
}

/// Fills the open form's payloads into `paint`, if one is open.
pub(super) fn fill_if<'a>(t: &'a super::Signals, paint: &mut Paint<'a>) {
    if let Some(form) = t.response.as_ref() {
        fill(form, paint);
    }
}

/// Rows the form needs inside its border, at least.
fn inner_rows() -> u16 {
    // Link, state(2), blank, status, headers label + >=3, blank, body label
    // + >=3, note, buttons, hint.
    1 + 2 + 1 + 1 + 4 + 1 + 4 + 1 + 1 + 1
}

/// Where the form goes in `area` and how each node is drawn.
pub(super) fn layout(
    form: &Form,
    state: Option<&LinkState>,
    support: Option<Support>,
    unsaved: bool,
    tab: TabId,
    area: Rect,
) -> FormLayout {
    let w = area.width.saturating_sub(2).min(MAX_W);
    let h = inner_rows().saturating_add(2).min(area.height).min(MAX_H);
    let mut layout = FormLayout {
        rect: crate::tools::recast::render::place(area, w, h),
        ..FormLayout::default()
    };
    let inner = layout.inner();
    if inner.height < 8 || inner.width < 24 {
        return layout;
    }
    let id = dialog_id();
    let line = |row: u16| Rect::new(inner.x + 1, inner.y + row, inner.width.saturating_sub(2), 1);
    let short = inner.height < 17;
    // Fixed rows at the bottom: hint, buttons, note.
    let hint_row = inner.height.saturating_sub(1);
    let buttons_row = inner.height.saturating_sub(2);
    let note_row = inner.height.saturating_sub(3);
    // Top rows.
    let mut row = 0u16;
    layout.put(
        id.child(&NodeKey::slot("link")),
        line(row),
        Look::Row {
            cue: None,
            pieces: vec![(
                format!(
                    "Link      {}",
                    columns::fit(&columns::clean(&form.link), inner.width.saturating_sub(12))
                ),
                Tone::Text,
            )],
        },
    );
    row += 1;
    let (state_text, tone) = state_line(form, state, support);
    let state_rows = if short { 1 } else { 2 };
    layout.put(
        id.child(&NodeKey::slot("state")),
        Rect {
            height: state_rows,
            ..line(row)
        },
        Look::Lines(wrap_label(
            "State",
            &state_text,
            tone,
            inner.width.saturating_sub(2),
        )),
    );
    row += state_rows;
    if !short {
        row += 1; // blank
    }
    // Status field.
    layout.put(
        id.child(&NodeKey::slot("status")),
        line(row),
        Look::Field(FieldLook {
            cue: Some(form.focus == Focus::Status),
            label: None,
            indent: 0,
            label_w: LABEL_W,
            cells: line(row).width.saturating_sub(2 + LABEL_W),
            underline: true,
            problem: None,
        }),
    );
    row += 1;
    // Headers and body editors fill the middle down to the note.
    let middle_top = row;
    let middle_bottom = note_row.min(buttons_row);
    let avail = middle_bottom.saturating_sub(middle_top);
    // Each editor: one label row + text rows; split the rest.
    let text_rows = avail.saturating_sub(2);
    let headers_text = (text_rows / 2)
        .clamp(1, 8)
        .min(text_rows.saturating_sub(1).max(1));
    let body_text = text_rows.saturating_sub(headers_text).max(1);
    let headers_rect = Rect {
        y: inner.y + middle_top,
        height: (1 + headers_text).min(avail),
        ..line(middle_top)
    };
    layout.put(
        id.child(&NodeKey::slot("headers")),
        headers_rect,
        Look::Editor(EditorLook {
            tool: tab,
            pane: super::FORM_HEADERS_PANE,
            slot: super::SLOT_FORM_HEADERS,
            label_w: LABEL_W,
            caption: lines_caption(form.headers.message().as_bytes()),
        }),
    );
    let body_y = middle_top + headers_rect.height;
    if body_y < middle_bottom {
        let body_rect = Rect {
            y: inner.y + body_y,
            height: (1 + body_text).min(middle_bottom.saturating_sub(body_y)),
            ..line(body_y)
        };
        let body_len = form.body.message().as_bytes().len() as u64;
        layout.put(
            id.child(&NodeKey::slot("body")),
            body_rect,
            Look::Editor(EditorLook {
                tool: tab,
                pane: super::FORM_BODY_PANE,
                slot: super::SLOT_FORM_BODY,
                label_w: LABEL_W,
                caption: columns::size(body_len),
            }),
        );
    }
    // The note.
    if let Some((text, tone)) = note(form, state, unsaved) {
        let role_note = line(note_row);
        layout.put(
            id.child(&NodeKey::slot("note")),
            role_note,
            Look::Row {
                cue: None,
                pieces: vec![(columns::fit(&text, role_note.width), tone)],
            },
        );
    }
    // The buttons and the hint.
    let bx = inner.x + 1;
    layout.put(
        id.child(&NodeKey::slot("buttons")),
        Rect::new(
            bx,
            inner.y + buttons_row,
            inner.right().saturating_sub(bx),
            1,
        ),
        Look::Buttons {
            lead: String::new(),
        },
    );
    if !short {
        let hr = line(hint_row);
        layout.put(
            id.child(&NodeKey::slot("hint")),
            hr,
            Look::Row {
                cue: None,
                pieces: vec![(
                    columns::fit(if form.conflict { HINT_CONFLICT } else { HINT }, hr.width),
                    Tone::Muted,
                )],
            },
        );
    }
    layout
}

/// `label` then `text` wrapped to `width`, as toned rows for [`Look::Lines`].
fn wrap_label(label: &str, text: &str, tone: Tone, width: u16) -> Vec<Vec<Piece>> {
    let first = format!("{label:<w$}{text}", w = LABEL_W as usize);
    crate::ui::word_wrap(&first, width)
        .into_iter()
        .map(|l| vec![(l, tone)])
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::SystemTime;

    fn pid() -> PayloadId {
        PayloadId::parse("c58bduhe008dovpvhvugmz6kfa5g00001").expect("a valid id")
    }

    fn form() -> Form {
        Form::open(pid(), "x.oast.example.com".to_owned(), Opened::default())
    }

    fn live(wanted: Option<u16>, serving: Option<u16>, phase: Phase) -> LinkState {
        LinkState {
            rev: 1,
            wanted,
            live: serving,
            phase,
            shared: false,
        }
    }

    #[test]
    fn a_fresh_form_is_the_default_and_composes_none() {
        let f = form();
        assert!(!f.edited());
        assert_eq!(f.compose().expect("ok"), None);
    }

    #[test]
    fn a_changed_status_is_edited_and_composes_a_custom_response() {
        let mut f = form();
        f.status = LineInput::capped(MAX_STATUS);
        f.status.insert_str("302 Found");
        assert!(f.edited());
        let r = f.compose().expect("ok").expect("custom");
        assert_eq!(r.status, 302);
    }

    #[test]
    fn a_status_that_is_not_a_number_is_refused_at_its_field() {
        let mut f = form();
        f.status = LineInput::capped(MAX_STATUS);
        f.status.insert_str("nope");
        assert!(matches!(
            f.compose(),
            Err(Problem {
                part: Part::Status,
                ..
            })
        ));
    }

    #[test]
    fn esc_with_edits_arms_then_drops() {
        let mut f = form();
        f.status.insert_str("4");
        assert!(matches!(f.leave(), Outcome::Stay));
        assert!(f.leaving);
        assert!(matches!(f.leave(), Outcome::Close));
    }

    #[test]
    fn esc_without_edits_closes_at_once() {
        let mut f = form();
        assert!(matches!(f.leave(), Outcome::Close));
    }

    #[test]
    fn focus_steps_through_the_fields_and_wraps() {
        let mut f = form();
        assert_eq!(f.focus, Focus::Status);
        f.step_focus(1);
        assert_eq!(f.focus, Focus::Headers);
        f.step_focus(1);
        assert_eq!(f.focus, Focus::Body);
        f.step_focus(1);
        assert_eq!(f.focus, Focus::Button(0));
        f.step_focus(3);
        assert_eq!(f.focus, Focus::Status);
    }

    #[test]
    fn the_list_mark_reflects_the_state() {
        let now = SystemTime::now();
        assert_eq!(
            list_mark(&live(Some(302), Some(302), Phase::Live(now))),
            Some("[302]".to_owned())
        );
        assert_eq!(
            list_mark(&live(Some(302), None, Phase::Sending)),
            Some("[302 ↻]".to_owned())
        );
        assert_eq!(list_mark(&live(None, None, Phase::Live(now))), None);
        assert_eq!(
            list_mark(&live(None, Some(302), Phase::Sending)),
            Some("[default ↻]".to_owned())
        );
    }

    #[test]
    fn a_failed_save_over_a_live_one_says_the_old_stays() {
        let f = form();
        let state = live(
            Some(500),
            Some(302),
            Phase::Failed {
                why: "boom".to_owned(),
                again: false,
            },
        );
        let (line, tone) = state_line(&f, Some(&state), Some(Support::Yes));
        assert!(line.contains("the one before stays live"), "{line}");
        assert_eq!(tone, Tone::Danger);
    }

    #[test]
    fn support_off_says_a_saved_response_is_not_live() {
        let f = form();
        let state = live(Some(302), None, Phase::Unconfirmed);
        let (line, _) = state_line(&f, Some(&state), Some(Support::SwitchedOff));
        assert!(line.starts_with("✗ not live"), "{line}");
    }

    #[test]
    fn settled_not_running_sets_a_problem() {
        let mut f = form();
        f.settled(
            &Ask::Set(None, 0),
            Err(ResponseRefused::NotRunning),
            Opened::default(),
        );
        assert!(f.problem.is_some());
    }

    #[test]
    fn settled_ok_clears_edited_and_keeps_the_form() {
        let mut f = form();
        f.status.insert_str("x");
        assert!(f.edited());
        let saved = LinkResponse::from_text("302 Found", b"", b"moved").expect("valid");
        f.settled(&Ask::Set(Some(saved), 0), Ok(7), Opened::default());
        assert_eq!(f.rev, 7);
        assert!(!f.edited());
        assert!(f.compose().expect("ok").is_some());
    }
}
