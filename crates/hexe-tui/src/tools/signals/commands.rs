//! What the Signals view does: its own commands, the `oast.*` and
//! `canary.*` commands on the selected token, the one-line dialog, the
//! context menu, and what other tools take from it (`docs/ux/signals.md`
//! §6–§8).

use std::sync::Arc;

use hexe_core::canary::pairing;
use hexe_core::canary::CanaryId;
use hexe_core::findings::{Origin, OriginKind};
use hexe_core::history::HistoryId;
use hexe_core::net::{Scheme, Target};
use hexe_core::oast::PayloadId;
use hexe_core::signals::{finding, Token, Via};

use super::shown::{Load, Subject};
use super::{payload_of, Row, Signals, BACK, PAGE, PLANTED, SOURCES};
use crate::action::{Action, CanaryCmd, FindingsCmd, OastCmd, SignalsCmd};
use crate::dialog::Dialog;
use crate::hit::HitTarget;
use crate::keymap::chord::Key;
use crate::keymap::{KeyChord, Mods};
use crate::line_input::{InputOutcome, LineInput};
use crate::menu::{Entry, Item, Menu, MenuTarget};
use crate::shell::quick_menu::ShellCmd;
use crate::toast::ToastLevel;
use crate::tools::findings::source::{self, FindingSource, SourceExchange};
use crate::tools::oracle::{text as oast_text, OracleApi, MAX_CUSTOM, MAX_NOTE};
use crate::tools::{AppRequest, CompareOrigin, ComparePart, CompareSource, Handled, ToolCx};
use crate::tools::{ToolId, ToolView as _};
use crate::ui::roles::message::{self, Exchange};
use crate::ui::roles::table::SortState;
use hexe_core::tree::SortDir;

/// Longest label or chain typed into the dialog.
const MAX_FIELD: usize = 80;

/// What a confirm dialog this view opened is about.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Ask {
    /// Delete the canary.
    Delete(CanaryId),
}

/// What the one-line dialog collects.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum FieldKind {
    /// A new canary's label.
    New,
    /// Another label for the canary.
    Rename(CanaryId),
    /// A match form to add to the canary.
    AddChain(CanaryId),
    /// The Oracle payload to pair the canary with (BX7).
    Pair(CanaryId),
    /// Custom data for a new payload.
    Custom,
    /// A payload's note.
    Note(PayloadId),
}

/// The one-line dialog.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Field {
    pub kind: FieldKind,
    pub text: LineInput,
}

impl Field {
    /// Its title (UX-03-08 #3).
    pub fn title(&self) -> &'static str {
        match self.kind {
            FieldKind::New => "New canary",
            FieldKind::Rename(_) => "Rename canary",
            FieldKind::AddChain(_) => "Add form",
            FieldKind::Pair(_) => "Pair with Oracle",
            FieldKind::Custom => "New payload with custom data",
            FieldKind::Note(_) => "Payload note",
        }
    }

    /// The confirm button's word.
    pub fn verb(&self) -> &'static str {
        match self.kind {
            FieldKind::New => "Create",
            FieldKind::Rename(_) => "Rename",
            FieldKind::AddChain(_) => "Add",
            FieldKind::Pair(_) => "Pair",
            FieldKind::Custom => "Copy",
            FieldKind::Note(_) => "Save",
        }
    }

    /// The toast when the dialog is left without confirming.
    fn dropped(&self) -> &'static str {
        match self.kind {
            FieldKind::New => "Not created",
            FieldKind::Rename(_) => "Not renamed",
            FieldKind::AddChain(_) => "No form added",
            FieldKind::Pair(_) => "Pairing unchanged",
            FieldKind::Custom => "Nothing copied",
            FieldKind::Note(_) => "Note unchanged",
        }
    }

    /// The field's label; what is wrong with the text while something is.
    pub fn prompt(&self) -> &'static str {
        match self.kind {
            FieldKind::New => "Label",
            FieldKind::Rename(_) => "New label",
            FieldKind::AddChain(_) => "Form chain (e.g. base64 -> hex)",
            FieldKind::Pair(_) => "Oracle payload (id or host · empty unpairs)",
            FieldKind::Custom if !self.valid() => oast_text::CUSTOM_INVALID,
            FieldKind::Custom => "Custom data (letters and digits)",
            FieldKind::Note(_) => "Note",
        }
    }

    /// Whether the custom data is acceptable (letters and digits, ≤ 16).
    fn valid(&self) -> bool {
        self.kind != FieldKind::Custom
            || (self.text.chars().count() <= MAX_CUSTOM
                && self.text.chars().all(|c| c.is_ascii_alphanumeric()))
    }
}

impl Signals {
    /// Handles `action`.
    pub(super) fn act(&mut self, action: &Action, cx: &mut ToolCx) -> Handled {
        if self.response.is_some() {
            if let Some(h) = self.response_action(action, cx) {
                return h;
            }
        }
        if self.field.is_some() {
            if let Some(h) = self.field_action(action, cx) {
                return h;
            }
        }
        if self.on_page() && self.page.typing {
            if let Some(h) = self.filter_action(action, cx) {
                return h;
            }
        }
        if let Some(h) = self.render_action(action, cx) {
            return h;
        }
        match action {
            Action::Signals(cmd) => return self.command(cmd, cx),
            Action::Oast(cmd) => return self.oast_command(*cmd, cx),
            Action::Canary(cmd) => return self.canary_command(*cmd, cx),
            Action::OastPollNow => {
                let api = cx.engine().cloned();
                self.oracle
                    .poll_now(api.as_ref().map(|a| a as &dyn OracleApi), cx);
                return Handled::Yes;
            }
            Action::OastNewClient => {
                self.oracle.new_client(cx);
                return Handled::Yes;
            }
            Action::FocusNext => {
                self.focus_next();
                return Handled::Yes;
            }
            Action::FocusPrev => {
                self.focus_prev();
                return Handled::Yes;
            }
            Action::Message(cmd) => {
                let back = cmd.response(self.panes.shown_in(&[PLANTED, BACK]) == BACK);
                self.focus_pane(if back { BACK } else { PLANTED });
                return Handled::Yes;
            }
            Action::Click(at) | Action::DoubleClick(at) | Action::TripleClick(at) => {
                if let Some(HitTarget::Row { row, .. }) = &at.target {
                    self.page.focused = true;
                    self.select_row(usize::try_from(*row).unwrap_or(usize::MAX), cx);
                    if !matches!(action, Action::Click(_)) {
                        self.open();
                    }
                    return Handled::Yes;
                }
            }
            _ => {}
        }
        if self.message_action(action, cx) {
            return Handled::Yes;
        }
        match action {
            Action::SendToRecast | Action::SendToRitual | Action::ShowInTraffic => {
                self.exchange_action(action, cx);
                return Handled::Yes;
            }
            _ => {}
        }
        if self.on_page() {
            return match action {
                Action::Search => {
                    self.search();
                    Handled::Yes
                }
                // The empty view's button, while Oracle was kept off.
                Action::Confirm if self.is_empty() && self.loaded && self.oracle.kept_off() => {
                    self.oast_command(OastCmd::AskAgain, cx)
                }
                Action::Confirm => {
                    self.open();
                    Handled::Yes
                }
                Action::Copy => self.canary_command(CanaryCmd::Copy, cx),
                _ => {
                    let page = i32::from(self.page.height.max(2)) / 2;
                    crate::tools::list_nav::handle_list_nav(self, action, page, cx)
                }
            };
        }
        if matches!(self.back.subject, Subject::Sighting(_)) && self.panes.focus() == BACK {
            let page = crate::tools::PAGE_LINES;
            let delta = match action {
                Action::ScrollUp => -1,
                Action::ScrollDown => 1,
                Action::PageUp => -page,
                Action::PageDown => page,
                Action::ScrollTop => i32::MIN / 2,
                _ => return Handled::No,
            };
            self.scroll_sighting(delta);
            return Handled::Yes;
        }
        Handled::No
    }

    /// Moves the sighting's text; its end is found by the drawing.
    pub(super) fn scroll_sighting(&mut self, delta: i32) {
        let max = u16::try_from(self.sighting_text().len()).unwrap_or(u16::MAX);
        let at = i64::from(self.page.sighting_top) + i64::from(delta);
        let at = at.clamp(0, i64::from(max.saturating_sub(1)));
        self.page.sighting_top = u16::try_from(at).unwrap_or(0);
    }

    /// The keys go to what the selected row says: what came back, else the
    /// request.
    fn open(&mut self) {
        if self.sel.is_some() {
            let back = self.back.subject != Subject::Nothing;
            self.focus_pane(if back { BACK } else { PLANTED });
        }
    }

    fn search(&mut self) {
        self.page.focused = true;
        self.page.typing = true;
        self.page.places = false;
    }

    fn command(&mut self, cmd: &SignalsCmd, cx: &mut ToolCx) -> Handled {
        match cmd {
            SignalsCmd::Focus => {
                self.focus_pane(PAGE);
            }
            SignalsCmd::Search => self.search(),
            SignalsCmd::Places => self.page.places = true,
            SignalsCmd::Page => {
                self.page.places = false;
                self.focus_pane(PAGE);
            }
            SignalsCmd::ReturnNext | SignalsCmd::ReturnPrev => {
                let n = self.returns().len();
                if let (Some((at, _)), true) = (self.selected_return(), n > 1) {
                    let next = if *cmd == SignalsCmd::ReturnNext {
                        (at + 1) % n
                    } else {
                        (at + n - 1) % n
                    };
                    self.show_return(next, cx);
                }
            }
            SignalsCmd::RequestNext | SignalsCmd::RequestPrev => {
                let n = self.card().map_or(0, |c| c.plants.len());
                let next = match self.selected_plant() {
                    // None is shown when it is not sure which: the likeliest.
                    None => {
                        let first = self.card().zip(self.selected_return());
                        first
                            .and_then(|(c, (_, i))| c.candidates(i).first().copied())
                            .or(n.checked_sub(1))
                    }
                    Some(_) if n < 2 => None,
                    Some(at) if *cmd == SignalsCmd::RequestNext => Some((at + 1) % n),
                    Some(at) => Some((at + n - 1) % n),
                };
                if let Some(next) = next {
                    self.plant_held = false;
                    self.plant = self
                        .card()
                        .and_then(|c| c.plants.get(next))
                        .map(|p| p.entry);
                    self.moved = true;
                    self.sync(cx);
                }
            }
            SignalsCmd::Pick(i) => {
                self.focus_pane(PAGE);
                self.select_row(*i, cx);
            }
            SignalsCmd::Return(i) => self.show_return(*i, cx),
            SignalsCmd::InPane { pane, action } => {
                if matches!(**action, Action::PaneFind { .. }) {
                    self.focus_pane(*pane);
                }
                if let Some(p) = self.shown_mut(*pane).pane_mut() {
                    p.handle(action, cx);
                }
            }
            // A click in the response form's field reaches here only when the
            // form is not open to take it: nothing to do.
            SignalsCmd::ResponseField(_) => {}
        }
        Handled::Yes
    }

    // ---- oast.* -----------------------------------------------------------

    fn oast_command(&mut self, cmd: OastCmd, cx: &mut ToolCx) -> Handled {
        let copy = |t: &mut Self, custom, url, what, instead, cx: &mut ToolCx| {
            let api = cx.engine().cloned();
            let api = api.as_ref().map(|a| a as &dyn OracleApi);
            t.oracle.copy_new(custom, url, what, instead, api, cx);
            t.ask(cx);
            // It is stored in the background: look once more.
            t.stale = true;
        };
        match cmd {
            OastCmd::CopyPayload => copy(self, None, false, oast_text::COPIED, None, cx),
            OastCmd::CopyPayloadUrl => copy(self, None, true, oast_text::COPIED_URL, None, cx),
            OastCmd::CopyInstead => {
                let instead = Some(oast_text::READ_ONLY);
                copy(self, None, false, oast_text::COPIED, instead, cx);
            }
            OastCmd::CopyPayloadCustom => {
                if self.oracle.is_off() {
                    cx.toast(self.oracle.off_text(), ToastLevel::Warn);
                } else {
                    self.open_field(FieldKind::Custom);
                }
            }
            // The panes are read-only: the insert falls through to a copy
            // (`oracle.md` §8).
            OastCmd::InsertPayload | OastCmd::InsertPayloadUrl => {
                if self.on_page() {
                    cx.toast_keys(oast_text::NO_EDITOR, ToastLevel::Info);
                } else {
                    let instead = Some(oast_text::READ_ONLY);
                    copy(self, None, false, oast_text::COPIED, instead, cx);
                }
            }
            OastCmd::Show => {}
            OastCmd::AskAgain => {
                let api = cx.engine().cloned();
                let api = api.as_ref().map(|a| a as &dyn OracleApi);
                self.oracle.ask_again(api, cx);
            }
            OastCmd::ShowInteractions | OastCmd::ShowPayloads => {
                let hit = cmd == OastCmd::ShowInteractions;
                self.focus_pane(PAGE);
                let row = self
                    .rows
                    .iter()
                    .position(|r| matches!(r, Row::Hit(_)) == hit);
                match row {
                    Some(i) => self.select_row(i, cx),
                    None if hit => cx.toast("No hits in the list", ToastLevel::Info),
                    None => cx.toast("Nothing is waiting", ToastLevel::Info),
                }
            }
            OastCmd::FilterPayload => {
                if self.filter.only.take().is_some() {
                    self.filtered(cx);
                } else if let Some(token) = self.card().map(|c| c.key.token.clone()) {
                    self.show_only(token, cx);
                } else {
                    cx.toast("Select a token first", ToastLevel::Info);
                }
            }
            OastCmd::FilterClear => self.clear_filters(cx),
            OastCmd::FilterKind(kind) => {
                match self.filter.kinds.iter().position(|k| *k == kind) {
                    Some(i) => {
                        self.filter.kinds.remove(i);
                    }
                    None => self.filter.kinds.push(kind),
                }
                self.filtered(cx);
            }
            OastCmd::SelectNewest => {
                self.focus_pane(PAGE);
                self.select_row(0, cx);
                self.moved = false;
            }
            OastCmd::PayloadNote => {
                let id = self.card().and_then(|c| payload_of(&c.key.token)).cloned();
                match id {
                    Some(id) => self.open_field(FieldKind::Note(id)),
                    None => cx.toast("Select a payload first", ToastLevel::Info),
                }
            }
            OastCmd::SortBy(column) => {
                match self.order.as_mut() {
                    Some(s) => s.sort_by(column),
                    None => {
                        self.order = Some(SortState {
                            column,
                            dir: SortDir::Asc,
                        });
                    }
                }
                self.filtered(cx);
            }
            OastCmd::ViewNext => self.set_side(true),
            OastCmd::ViewPrev => self.set_side(false),
            OastCmd::EditResponse => return self.edit_response(cx),
            OastCmd::SaveResponse | OastCmd::ResetResponse | OastCmd::ReloadResponse => {
                cx.toast("No Oracle response is open", ToastLevel::Info);
            }
        }
        Handled::Yes
    }

    /// Handles `action` while the "Edit Oracle's Response" form is open.
    /// `None` lets `act` go on (the form closed, or had nothing to do).
    fn response_action(&mut self, action: &Action, cx: &mut ToolCx) -> Option<Handled> {
        // Re-target the form at another payload while it is open.
        if matches!(action, Action::Oast(OastCmd::EditResponse)) {
            return Some(self.edit_response(cx));
        }
        let outcome = self.response.as_mut()?.handle(action);
        let Some(outcome) = outcome else {
            // The form did not use it. With edits it stays and swallows the
            // key; without, it closes and the action runs as usual.
            let edited = self
                .response
                .as_ref()
                .is_some_and(super::response::Form::edited);
            if edited {
                return Some(Handled::Yes);
            }
            self.response = None;
            return None;
        };
        use super::response::Outcome;
        match outcome {
            Outcome::None | Outcome::Stay => {}
            Outcome::Close => self.response = None,
            Outcome::Toast(text) => cx.toast(text, ToastLevel::Info),
            Outcome::Ask(ask) => self.run_ask(ask, cx),
        }
        Some(Handled::Yes)
    }

    /// Opens the form for the selected payload, or toasts why it cannot.
    fn edit_response(&mut self, cx: &mut ToolCx) -> Handled {
        match self.response_reason() {
            Ok((id, link)) => {
                let opened = cx
                    .engine()
                    .map(|e| e.oast_response(&id))
                    .unwrap_or_default();
                self.response = Some(super::response::Form::open(id, link, opened));
            }
            Err(why) => cx.toast(why, ToastLevel::Info),
        }
        Handled::Yes
    }

    /// The payload to edit and its link, or why one cannot be edited.
    pub(super) fn response_reason(&self) -> Result<(PayloadId, String), String> {
        use hexe_core::oast::responses::Support;
        let card = self
            .card()
            .ok_or_else(|| "Select an Oracle payload first".to_owned())?;
        let id = payload_of(&card.key.token)
            .ok_or_else(|| "Only an Oracle payload has a response".to_owned())?
            .clone();
        if self.oracle.is_off() {
            return Err("Oracle is off".to_owned());
        }
        let view = &self.responses;
        let stored = view.links.contains_key(&id);
        match view.support {
            Some(Support::Yes) => {}
            Some(other) => {
                if let Some(why) = other.problem() {
                    return Err(why);
                }
            }
            None if !stored => {
                return Err("The Oracle server has not said yet whether it can".to_owned())
            }
            None => {}
        }
        if let Some(client) = &view.client {
            if id.correlation() != client {
                return Err("This payload belongs to an earlier Oracle client".to_owned());
            }
        }
        Ok((id, card.text.clone()))
    }

    /// Carries out a save or reset the form asked for, then shows the
    /// engine's answer in the form.
    fn run_ask(&mut self, ask: super::response::Ask, cx: &mut ToolCx) {
        use super::response::Ask;
        let Some(id) = self.response.as_ref().map(|f| f.id.clone()) else {
            return;
        };
        let Some(engine) = cx.engine().cloned() else {
            if let Some(form) = self.response.as_mut() {
                form.settled(
                    &ask,
                    Err(crate::engine::ResponseRefused::NotRunning),
                    Default::default(),
                );
            }
            return;
        };
        self.saved_session.insert(id.clone(), false);
        let result = match &ask {
            Ask::Set(response, rev) => engine.oast_set_response(&id, response.clone(), *rev),
            Ask::TakeServers => {
                engine.oast_take_servers_response(&id);
                Ok(0)
            }
        };
        engine.oast_check_responses();
        let opened = engine.oast_response(&id);
        if let Some(form) = self.response.as_mut() {
            form.settled(&ask, result, opened);
        }
        self.stale = true;
    }

    /// Toasts the finished result of a response saved this session, when the
    /// form is not open to show it (said once).
    pub(super) fn toast_saved_results(&mut self, cx: &mut ToolCx) {
        use hexe_core::oast::responses::Phase;
        let view = Arc::clone(&self.responses);
        let mut said = Vec::new();
        for (id, told) in self.saved_session.iter_mut() {
            if *told {
                continue;
            }
            match view.links.get(id).map(|s| (&s.phase, s.wanted)) {
                Some((Phase::Live(_), wanted)) => {
                    let code = wanted.map_or_else(|| "default".to_owned(), |c| c.to_string());
                    said.push((format!("Response is live · {code}"), ToastLevel::Info));
                    *told = true;
                }
                Some((Phase::Failed { again: false, .. }, _)) => {
                    said.push((
                        "Response not live · see Signals".to_owned(),
                        ToastLevel::Warn,
                    ));
                    *told = true;
                }
                _ => {}
            }
        }
        for (text, level) in said {
            cx.toast(text, level);
        }
    }

    fn filtered(&mut self, cx: &ToolCx) {
        self.goal = None;
        self.rebuild();
        self.sync(cx);
        if self.asked_for != self.wanted() {
            self.ask(cx);
        }
    }

    fn clear_filters(&mut self, cx: &ToolCx) {
        self.filter = super::Filter::default();
        self.page.filter.clear();
        self.forms_hidden.clear();
        self.source = 0;
        self.filtered(cx);
    }

    /// Shows the request (`false`) or the response of the acting pane's
    /// exchange.
    fn set_side(&mut self, response: bool) {
        // From the list: what came back, as its row stands for it.
        let pane = if self.on_page() && self.back.two_sided() {
            BACK
        } else {
            self.acting()
        };
        let shown = self.shown_mut(pane);
        if shown.two_sided() {
            shown.response = response;
        }
    }

    // ---- canary.* ---------------------------------------------------------

    /// The selected canary.
    fn canary(&self) -> Option<CanaryId> {
        match &self.card()?.key.token {
            Token::Canary(id) => Some(id.clone()),
            Token::Payload(_) => None,
        }
    }

    /// The selected canary, or a toast that says to select one.
    fn canary_or_say(&self, cx: &mut ToolCx) -> Option<CanaryId> {
        let id = self.canary();
        if id.is_none() {
            cx.toast("Select a canary first", ToastLevel::Info);
        }
        id
    }

    fn canary_command(&mut self, cmd: CanaryCmd, cx: &mut ToolCx) -> Handled {
        match cmd {
            CanaryCmd::Show => return Handled::No,
            CanaryCmd::New => self.open_field(FieldKind::New),
            CanaryCmd::Copy => match self.card() {
                Some(c) => cx.request(AppRequest::Copy {
                    text: c.text.clone(),
                    what: if c.canary.is_some() {
                        "canary token"
                    } else {
                        oast_text::COPIED_ROW
                    },
                }),
                None => cx.toast("Nothing selected", ToastLevel::Info),
            },
            CanaryCmd::ToggleActive => {
                let Some(id) = self.canary() else {
                    // The list's key for it opens the Space menu on any
                    // other row, as in every list.
                    cx.request(AppRequest::Run(Box::new(Action::Shell(
                        ShellCmd::SpaceMenu,
                    ))));
                    return Handled::Yes;
                };
                let on = !self.card().is_some_and(|c| c.active);
                if let Some(engine) = cx.engine() {
                    engine.canary_set_active(&id, on);
                }
                self.ask(cx);
                let state = if on { "armed" } else { "paused" };
                cx.toast(format!("Canary {state}"), ToastLevel::Info);
            }
            CanaryCmd::Rename => {
                if let Some(id) = self.canary_or_say(cx) {
                    self.open_field(FieldKind::Rename(id));
                }
            }
            CanaryCmd::Delete => self.ask_delete(cx),
            CanaryCmd::Pair => {
                if let Some(id) = self.canary_or_say(cx) {
                    self.open_field(FieldKind::Pair(id));
                }
            }
            CanaryCmd::FormAddChain => {
                if let Some(id) = self.canary_or_say(cx) {
                    self.open_field(FieldKind::AddChain(id));
                }
            }
            CanaryCmd::FormToggle(n) => {
                let index = usize::from(n).saturating_sub(1);
                let form = self
                    .card()
                    .and_then(|c| c.canary.as_ref()?.forms.get(index))
                    .map(|f| f.label.clone());
                if let Some(form) = form {
                    let hidden = !self.forms_hidden.remove(&index);
                    if hidden {
                        self.forms_hidden.insert(index);
                    }
                    let word = if hidden { "hidden" } else { "shown" };
                    cx.toast(format!("Returns as {form} {word}"), ToastLevel::Info);
                    self.filtered(cx);
                }
            }
            CanaryCmd::FormAll => {
                self.forms_hidden.clear();
                self.filtered(cx);
            }
            CanaryCmd::HitsSource => {
                self.source = (self.source + 1) % (SOURCES.len() + 1);
                let word = match SOURCES.get(self.source) {
                    Some(None) => "every tool".to_owned(),
                    Some(Some(s)) => s.to_string(),
                    None => "HEXE's browser".to_owned(),
                };
                cx.toast(format!("Canary returns from {word}"), ToastLevel::Info);
                self.filtered(cx);
            }
            CanaryCmd::HitOpen => self.open(),
            CanaryCmd::HitShowInTraffic => self.show_return_in_traffic(cx),
            CanaryCmd::FilterClear => self.clear_filters(cx),
            CanaryCmd::ViewNext => self.set_side(true),
            CanaryCmd::ViewPrev => self.set_side(false),
            CanaryCmd::SortBy(column) => {
                match self.sort.as_mut() {
                    Some(s) => s.sort_by(column),
                    None => {
                        self.sort = Some(SortState {
                            column,
                            dir: SortDir::Asc,
                        });
                    }
                }
                self.sync(cx);
            }
        }
        Handled::Yes
    }

    fn ask_delete(&mut self, cx: &mut ToolCx) {
        let Some(id) = self.canary_or_say(cx) else {
            return;
        };
        let label = self.card().map_or(String::new(), |c| c.name.clone());
        let dialog = Dialog::destructive(
            ToolId::Oast,
            format!("Delete canary {id}?"),
            vec![
                format!("Label: {label}"),
                "Its hits are forgotten; the token definition is removed.".into(),
            ],
            ("deletes", "keeps it"),
            "Delete",
            Action::Canary(CanaryCmd::Delete),
        );
        self.asked.ask(&dialog, Ask::Delete(id));
        cx.request(AppRequest::Confirm(Box::new(dialog)));
    }

    /// The exchange that carried the canary back, else the request that
    /// planted the token.
    fn show_return_in_traffic(&mut self, cx: &mut ToolCx) {
        if let Subject::Sighting(_) = self.back.subject {
            match self.sighting.as_ref().and_then(|s| s.page) {
                Some(id) => cx.request(AppRequest::ShowInTraffic {
                    id: HistoryId(id),
                    filter: None,
                    mark: None,
                }),
                None => cx.toast(
                    "page not recorded · load it through HEXE's browser",
                    ToastLevel::Info,
                ),
            }
            return;
        }
        let back = self.back.exchange(&self.oracle);
        if back.history.is_some() {
            back.run(&Action::ShowInTraffic, cx);
        } else {
            self.verb(PLANTED, &Action::ShowInTraffic, cx);
        }
    }

    // ---- the message panes ------------------------------------------------

    /// What `pane`'s exchange verbs act on.
    pub(super) fn exchange(&self, pane: usize) -> Exchange {
        self.shown(pane).exchange(&self.oracle)
    }

    /// An action of a message pane: the pointer's pane, else the one with
    /// the keys. True when the pane took it.
    fn message_action(&mut self, action: &Action, cx: &mut ToolCx) -> bool {
        let of = |t: &Option<HitTarget>| t.as_ref().and_then(HitTarget::pane).map(|(_, p)| p);
        let pane = match action {
            Action::Click(at) | Action::DoubleClick(at) | Action::TripleClick(at) => of(&at.target),
            Action::Drag { from, .. } | Action::DragEnd { from, .. } => of(&from.target),
            // A press that does not name its pane: the one with that side.
            Action::MessageView { response, .. } | Action::PaneFind { response, .. } => {
                let acting = self.acting();
                [acting, PLANTED, BACK].into_iter().find(|p| {
                    self.shown(*p)
                        .pane()
                        .is_some_and(|m| m.response() == *response)
                })
            }
            Action::FocusNext
            | Action::FocusPrev
            | Action::SendToRecast
            | Action::SendToRitual
            | Action::ShowInTraffic => None,
            _ => (!self.on_page()).then(|| self.panes.focus()),
        };
        let Some(pane) = pane.filter(|p| *p != PAGE) else {
            return false;
        };
        self.shown_mut(pane)
            .pane_mut()
            .is_some_and(|p| p.handle(action, cx))
    }

    /// Send to Recast / Ritual, Show in Traffic from the pane with the keys
    /// or the row. A callback has no row in Traffic: its request has.
    fn exchange_action(&mut self, action: &Action, cx: &mut ToolCx) {
        let mut pane = self.acting();
        if *action == Action::ShowInTraffic && pane == BACK {
            return self.show_return_in_traffic(cx);
        }
        if self.shown(pane).load == Load::Gone && *action != Action::ShowInTraffic {
            pane = BACK;
        }
        self.verb(pane, action, cx);
    }

    fn verb(&mut self, pane: usize, action: &Action, cx: &mut ToolCx) {
        match &self.shown(pane).load {
            Load::Loading => {
                cx.toast("Request still loading · try again", ToastLevel::Info);
                return;
            }
            Load::Gone => {
                cx.toast("That request no longer exists", ToastLevel::Warn);
                return;
            }
            _ => {}
        }
        // §4.2 R2: a callback's Host names the payload, so sending it adds
        // a hit from the tester; the tab and the toast say so.
        if let (Action::SendToRecast, Some(c)) = (action, self.shown(pane).callback()) {
            let title = format!("Oracle #{}", c.seq.0);
            let ex = self.exchange(pane);
            match (ex.request, ex.target) {
                (Some(request), Some(target)) => cx.request(AppRequest::SendToRecastAs {
                    request,
                    target,
                    title,
                    caution: oast_text::RECAST_CAUTION,
                }),
                (None, _) => cx.toast("Only HTTP interactions go to Recast", ToastLevel::Info),
                (_, None) => cx.toast("No Oracle server to send to", ToastLevel::Info),
            }
            return;
        }
        if !self.exchange(pane).run(action, cx) {
            cx.toast("No request with this token yet", ToastLevel::Info);
        }
    }

    /// Render view actions, and scrolling while a render is shown; `None`
    /// for everything else.
    fn render_action(&mut self, action: &Action, cx: &mut ToolCx) -> Option<Handled> {
        self.sync_render(cx);
        if let Action::Render(cmd) = action {
            if !self.render.has_subject() {
                return Some(crate::render_view::no_response(cx, false));
            }
            return self.render.run(*cmd, cx).then_some(Handled::Yes);
        }
        if !self.back.response {
            return None;
        }
        let focused = !self.on_page() && self.panes.focus() == BACK;
        if let Some(h) =
            crate::render_view::selection_action(&mut self.render, BACK, focused, action, cx)
        {
            return Some(h);
        }
        if !focused || !self.render.rendering() {
            return None;
        }
        crate::render_view::scroll_action(&mut self.render, action).then_some(Handled::Yes)
    }

    // ---- the filter -------------------------------------------------------

    /// A key while the filter has the keys; `None` lets the action through.
    fn filter_action(&mut self, action: &Action, cx: &mut ToolCx) -> Option<Handled> {
        if let Action::Key(c) = action {
            if c.mods == Mods::NONE && matches!(c.key, Key::Up | Key::Down) {
                let nav = if c.key == Key::Up {
                    Action::ScrollUp
                } else {
                    Action::ScrollDown
                };
                return Some(crate::tools::list_nav::handle_list_nav(self, &nav, 1, cx));
            }
        }
        match self.page.filter.handle(action) {
            InputOutcome::Commit => self.page.typing = false,
            InputOutcome::Cancel => {
                if self.page.filter.text().is_empty() {
                    self.page.typing = false;
                } else {
                    self.page.filter.clear();
                    self.filtered(cx);
                }
            }
            InputOutcome::Edited => self.filtered(cx),
            InputOutcome::Ignored => {
                // Tab goes to the list; anything else leaves the field and
                // runs.
                self.page.typing = false;
                return matches!(action, Action::FocusNext).then_some(Handled::Yes);
            }
        }
        Some(Handled::Yes)
    }

    // ---- the dialog -------------------------------------------------------

    fn open_field(&mut self, kind: FieldKind) {
        let card = self.card();
        let text = match &kind {
            FieldKind::Rename(_) => card
                .and_then(|c| c.canary.as_ref())
                .map_or(String::new(), |c| c.label.clone()),
            FieldKind::Pair(_) => card
                .and_then(|c| c.canary.as_ref()?.oast.as_ref())
                .map_or(String::new(), |p| p.as_str().to_owned()),
            FieldKind::Note(_) => card.map_or(String::new(), |c| c.note.clone()),
            _ => String::new(),
        };
        let mut input = LineInput::capped(match kind {
            FieldKind::Custom => MAX_CUSTOM * 4,
            FieldKind::Note(_) => MAX_NOTE,
            _ => MAX_FIELD,
        });
        input.insert(&text);
        self.field = Some(Field { kind, text: input });
    }

    /// A key, paste or press while the dialog is open; `None` lets the
    /// action through.
    fn field_action(&mut self, action: &Action, cx: &mut ToolCx) -> Option<Handled> {
        let field = self.field.as_mut()?;
        match action {
            Action::Cancel => self.field = None,
            Action::Confirm => self.submit_field(cx),
            Action::Key(KeyChord { mods, key }) if *mods == Mods::NONE && *key == Key::Enter => {
                self.submit_field(cx);
            }
            Action::Key(_) | Action::Paste(_) | Action::SelectAll => {
                field.text.handle(action);
            }
            // A click inside the dialog (not on its buttons) keeps it.
            Action::Click(at) | Action::DoubleClick(at)
                if matches!(at.target, Some(HitTarget::Overlay)) => {}
            // UX-03-08 #3: leaving by Tab or a click outside cancels
            // visibly.
            Action::FocusNext | Action::FocusPrev | Action::Click(_) => {
                let why = field.dropped();
                self.field = None;
                cx.toast(why, ToastLevel::Info);
                return None;
            }
            _ => return None,
        }
        Some(Handled::Yes)
    }

    fn submit_field(&mut self, cx: &mut ToolCx) {
        if self.field.as_ref().is_some_and(|f| !f.valid()) {
            return; // the prompt says why
        }
        let Some(field) = self.field.take() else {
            return;
        };
        let text = field.text.trim().to_owned();
        match field.kind {
            FieldKind::New => {
                let label = if text.is_empty() { "probe" } else { &text };
                let Some(engine) = cx.engine() else { return };
                match engine.canary_create(label) {
                    Ok(canary) => {
                        // The new one is selected once the snapshot has it.
                        let key = hexe_core::signals::CardKey::of(Token::Canary(canary.id.clone()));
                        self.wish = Some((key, 1));
                        self.goal = None;
                        self.moved = true;
                        cx.request(AppRequest::Copy {
                            text: canary.id.to_string(),
                            what: "canary token",
                        });
                    }
                    Err(e) => cx.toast(format!("Canary not created · {e}"), ToastLevel::Warn),
                }
            }
            FieldKind::Rename(id) => {
                if let (false, Some(engine)) = (text.is_empty(), cx.engine()) {
                    engine.canary_rename(&id, &text);
                }
            }
            FieldKind::AddChain(id) => match hexe_core::canary::resolve_spec(&text) {
                Some(forms) if !forms.is_empty() => {
                    let mut added = true;
                    if let Some(engine) = cx.engine() {
                        // Any of the preset's forms counts.
                        added = false;
                        for form in forms {
                            added |= engine.canary_add_form(&id, form);
                        }
                    }
                    if added {
                        cx.toast("Form added · sweeping history", ToastLevel::Info);
                    } else {
                        cx.toast(
                            "Form not added · its result is empty or too long",
                            ToastLevel::Warn,
                        );
                    }
                }
                _ => cx.toast("Unrecognised form chain", ToastLevel::Warn),
            },
            FieldKind::Pair(id) => self.submit_pair(&id, &text, cx),
            FieldKind::Custom => {
                let custom = text.to_ascii_lowercase();
                let custom = (!custom.is_empty()).then_some(custom);
                let what = if custom.is_some() {
                    oast_text::COPIED_CUSTOM
                } else {
                    oast_text::COPIED
                };
                let api = cx.engine().cloned();
                let api = api.as_ref().map(|a| a as &dyn OracleApi);
                self.oracle
                    .copy_new(custom.as_deref(), false, what, None, api, cx);
            }
            FieldKind::Note(id) => {
                if let Some(engine) = cx.engine() {
                    engine.set_note(id, (!text.is_empty()).then_some(text));
                }
            }
        }
        self.ask(cx);
        // A note is stored in the background: look once more.
        self.stale = true;
    }

    /// Pairs `id` with the payload in `text` (an id, a host or a URL with
    /// one), or unpairs it when `text` is empty (BX7, §10.7).
    fn submit_pair(&mut self, id: &CanaryId, text: &str, cx: &mut ToolCx) {
        let payload = if text.is_empty() {
            None
        } else {
            match hexe_core::oast::Payload::parse_any(text) {
                Some((p, _)) => Some(p),
                None => {
                    cx.toast(
                        "Not an Oracle payload · paste its id or its host",
                        ToastLevel::Warn,
                    );
                    return;
                }
            }
        };
        let words = match &payload {
            Some(p) => format!(
                "Paired with Oracle payload {}",
                pairing::short_id(p.as_str())
            ),
            None => "Unpaired".to_owned(),
        };
        let paired = cx.engine().is_some_and(|e| e.canary_pair(id, payload));
        if paired {
            cx.toast(words, ToastLevel::Info);
        }
        self.ask_pairing(cx);
    }

    // ---- the menu ---------------------------------------------------------

    /// The rows for the selected token: a payload's or a canary's, then
    /// what makes a new one.
    fn token_rows(&self) -> Vec<Entry> {
        let mut out: Vec<Entry> = Vec::new();
        if let Some(c) = self.card() {
            out.push(
                Item::new(Action::Canary(CanaryCmd::Copy))
                    .label("Copy again")
                    .into(),
            );
            if c.canary.is_some() {
                let own = [
                    Action::Canary(CanaryCmd::ToggleActive),
                    Action::Canary(CanaryCmd::Rename),
                    Action::Canary(CanaryCmd::FormAddChain),
                    Action::Canary(CanaryCmd::Pair),
                    Action::Canary(CanaryCmd::Delete),
                    Action::Canary(CanaryCmd::HitsSource),
                    Action::Canary(CanaryCmd::FormAll),
                ];
                out.extend(own.into_iter().map(|a| Item::new(a).into()));
            } else {
                out.push(Item::new(Action::Oast(OastCmd::PayloadNote)).into());
                // K10: edit what this link answers. A press opens the form, or
                // toasts why it cannot be done right now (`signals.md` §12).
                out.push(Item::new(Action::Oast(OastCmd::EditResponse)).into());
            }
            // Which number hides which form, and how much stands behind it.
            let forms = c.canary.iter().flat_map(|k| &k.forms).zip(1u8..=9);
            for (form, n) in forms {
                let index = usize::from(n) - 1;
                let count = c
                    .returns
                    .iter()
                    .filter(|r| matches!(&r.via, Via::Traffic { form_index, .. } if *form_index == index))
                    .count();
                let word = if self.forms_hidden.contains(&index) {
                    "Show"
                } else {
                    "Hide"
                };
                let name = crate::tools::proxy::columns::clean(&form.label);
                out.push(
                    Item::new(Action::Canary(CanaryCmd::FormToggle(n)))
                        .label(format!("{word} returns as {name} ({count})"))
                        .into(),
                );
            }
            out.push(
                Item::new(Action::Oast(OastCmd::FilterPayload))
                    .label("Only this token")
                    .into(),
            );
            out.push(Entry::Separator);
        }
        let make = [
            Action::Canary(CanaryCmd::New),
            Action::Oast(OastCmd::CopyPayload),
            Action::Oast(OastCmd::CopyPayloadUrl),
            Action::Oast(OastCmd::CopyPayloadCustom),
        ];
        out.extend(make.into_iter().map(|a| Item::new(a).into()));
        out.push(Entry::Separator);
        let view = [
            Action::OastPollNow,
            Action::Oast(OastCmd::SelectNewest),
            Action::Oast(OastCmd::FilterClear),
        ];
        out.extend(view.into_iter().map(|a| Item::new(a).into()));
        out
    }

    pub(super) fn menu(&self, at: &MenuTarget) -> Option<Menu> {
        if self.field.is_some() {
            return None;
        }
        let pane = match at {
            MenuTarget::Keyboard if self.on_page() => PAGE,
            MenuTarget::Keyboard => self.panes.focus(),
            MenuTarget::Pointer(p) => p.target.as_ref().and_then(HitTarget::pane)?.1,
        };
        if pane == BACK && self.rendering() {
            // E6: the Render view copies its own text.
            let send = vec![Item::new(Action::SendToRecast).into()];
            return Some(Menu::new(crate::render_view::menu_entries(
                &self.render,
                send,
            )));
        }
        if pane != PAGE {
            if let Some(p) = self.shown(pane).pane() {
                let own = vec![
                    Item::new(Action::Canary(CanaryCmd::ViewPrev)).into(),
                    Item::new(Action::Canary(CanaryCmd::ViewNext)).into(),
                ];
                return Some(message::menu(p, &self.exchange(pane), own));
            }
        }
        let mut entries = Vec::new();
        if self.card().is_some() {
            let blocked = |p: usize, response: bool| match &self.shown(p).load {
                Load::Ready if self.exchange(p).has(response) => None,
                Load::Loading => Some("loading"),
                _ => Some("no request with this token"),
            };
            let why = blocked(PLANTED, false).and(blocked(BACK, false));
            entries.extend(crate::menu::send_entries(why));
            entries.extend(crate::menu::scry_row_entries(
                blocked(PLANTED, false),
                blocked(PLANTED, true),
            ));
            entries.push(
                Item::new(Action::ShowInTraffic)
                    .enabled_if(
                        self.exchange(PLANTED).history.is_some(),
                        "no request with this token",
                    )
                    .into(),
            );
            entries.push(
                Item::new(Action::Canary(CanaryCmd::HitShowInTraffic))
                    .label("Show return in Traffic")
                    .into(),
            );
            let why = self.finding().err().unwrap_or_default();
            entries.push(
                Item::new(Action::Findings(FindingsCmd::CreateFrom))
                    .enabled_if(why.is_empty(), why)
                    .into(),
            );
            entries.push(Entry::Separator);
        }
        entries.extend(self.token_rows());
        Some(Menu::new(entries))
    }

    // ---- findings ---------------------------------------------------------

    /// The finding for what came back: the request that planted the token
    /// is the evidence, the callbacks a note (`signals.md` §7).
    pub(super) fn finding(&self) -> Result<FindingSource, &'static str> {
        let card = self.card().ok_or(source::NO_SOURCE)?;
        let ret = self.shown_return().ok_or("nothing came back yet")?;
        match &ret.via {
            Via::Traffic { .. } => {
                let record = match &self.back.load {
                    Load::Loading => return Err(source::LOADING),
                    _ => self.back.record().ok_or("that response is gone")?,
                };
                let ed = self
                    .back
                    .response
                    .then(|| self.back.pane())
                    .flatten()
                    .map(|p| (p.editor(), hexe_core::findings::Side::Response));
                Ok(source::from_history(
                    &record.summary,
                    Some(record),
                    ed,
                    "Signals",
                ))
            }
            Via::Dom { .. } => self.sighting_finding(),
            Via::Callback { .. } => {
                if self.planted.load == Load::Loading {
                    return Err(source::LOADING);
                }
                // Only a request that can be behind the callbacks is evidence.
                let plant = self
                    .selected_plant()
                    .and_then(|i| card.plants.get(i))
                    .filter(|p| finding::names(card, p));
                let record = self.planted.record().filter(|_| plant.is_some());
                let target = record.map(|r| {
                    let s = &r.summary;
                    Target::new(s.scheme, s.host.clone(), s.port)
                });
                let (draft, note) =
                    finding::draft(card, plant, target.as_ref()).map_err(|r| r.reason())?;
                // With the request gone the finding is about the callback
                // alone; it still needs an address, the server that took it.
                let target = target.unwrap_or_else(|| {
                    let (https, host, port) =
                        oast_text::server_endpoint(&self.oracle.setup.server_url);
                    let scheme = if https { Scheme::Https } else { Scheme::Http };
                    Target::new(scheme, host, port)
                });
                let mut src = match record {
                    Some(r) => source::from_history(&r.summary, Some(r), None, "Signals"),
                    None => FindingSource {
                        exchange: SourceExchange::History(HistoryId(0)),
                        target: target.clone(),
                        origin: Origin {
                            kind: OriginKind::Oracle,
                            reference: "Oracle".to_owned(),
                        },
                        title: String::new(),
                        url: None,
                        highlight: None,
                        as_sent: false,
                        prefill: None,
                    },
                };
                src.exchange = SourceExchange::Paired {
                    row: record.map(|r| r.summary.id),
                    extra: vec![note],
                };
                src.title = draft.title.clone();
                if let Some(origin) = &draft.origin {
                    src.origin = origin.clone();
                }
                src.prefill = Some(Box::new(draft));
                Ok(src)
            }
        }
    }

    /// A paired sighting as a finding source (BX7, §10.7). Refused while
    /// the pairing is unread, unpaired, uncalled or self-triggered.
    fn sighting_finding(&self) -> Result<FindingSource, &'static str> {
        let s = self.sighting.as_ref().ok_or("no sighting selected")?;
        let card = self.card().ok_or(source::NO_SOURCE)?;
        let canary = card.canary.as_ref().ok_or(source::NO_SOURCE)?;
        let report = match self.pair_report() {
            Some(Ok(r)) => r,
            Some(Err(_)) => return Err("Oracle pairing unreadable"),
            None => return Err(source::LOADING),
        };
        let (draft, extra) = pairing::finding(canary, s, report).map_err(|r| r.reason())?;
        let page = s.page_url().ok_or(source::NO_SOURCE)?;
        let row = s.page.map(HistoryId).or_else(|| {
            // Only a certain one, or the user's choice: evidence cannot say
            // "probably".
            let chosen = self.plant.filter(|_| !self.plant_held);
            let ret = self.selected_return()?.1;
            let named = || Some(card.plants.get(card.plant_of(ret)?)?.entry);
            chosen
                .filter(|id| {
                    let mut all = card.plants.iter();
                    all.any(|p| p.entry == *id && card.can_be_behind(ret, p))
                })
                .or_else(named)
        });
        Ok(FindingSource {
            exchange: SourceExchange::Paired { row, extra },
            target: Target::new(page.scheme, page.host.clone(), page.port),
            origin: draft.origin.clone().unwrap_or(Origin {
                kind: OriginKind::Oracle,
                reference: "Oracle".to_owned(),
            }),
            title: draft.title.clone(),
            url: Some(s.url.clone()),
            highlight: None,
            as_sent: false,
            prefill: Some(Box::new(draft)),
        })
    }
}

impl crate::tools::Sources for Signals {
    fn save_source(&self) -> Option<crate::app::save_file::SaveSource> {
        self.exchange(self.acting()).save_source()
    }

    fn finding_source(&self) -> Result<FindingSource, &'static str> {
        self.finding()
    }

    fn render_source(&self) -> Option<crate::render_view::RenderSource> {
        if self.on_page() || self.panes.focus() != BACK || !self.back.response {
            return None;
        }
        self.render.source()
    }

    fn compare_source(&self, part: ComparePart) -> Option<CompareSource> {
        let record = self.shown(self.acting()).record()?;
        let id = record.summary.id;
        let (bytes, what) = match part {
            ComparePart::Request => (record.request.clone(), "request"),
            ComparePart::Response => (record.response.clone()?, "response"),
        };
        Some(CompareSource {
            bytes,
            label: format!("Signals {id} · {what}"),
            origin: Some(CompareOrigin {
                id,
                source: Some(record.summary.source.clone()),
            }),
            pasted: false,
        })
    }

    /// The request the row or the pane stands on.
    fn graph_node(&self) -> Option<hexe_core::graph::view::EntityRef> {
        let id = match &self.shown(self.acting()).subject {
            Subject::Exchange { entry, .. } => *entry,
            _ => return None,
        };
        Some(hexe_core::graph::view::EntityRef::Node(
            hexe_core::graph::NodeId::Request(id),
        ))
    }
}
