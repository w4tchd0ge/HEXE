//! Recast's side of Cast Settings (Q4, `docs/ux/recast.md` §C): building
//! the pane's [`Subject`] from the active tab, routing its commands, the
//! Edit decoded / Transmute… dialogs, the per-tab options and following a
//! redirect by hand. Every byte change goes through the request editor's
//! own edit path ([`Editor::replace_selection`], one undo step) and is then
//! written back to the tab like a typed edit ([`Recast::commit_edit`]).
//!
//! [`Editor::replace_selection`]: crate::editor::Editor::replace_selection

use std::collections::BTreeMap;

use hexe_core::http::{HttpMessage, Span};
use hexe_core::net::Scheme;
use hexe_core::recast::{
    HistoryItem, ProtocolPreference, RecastError, RecastSet, RecastTab, RedirectPolicy, TabId,
};
use hexe_core::transmuter::selection::{self as sel, Layers};
use hexe_core::transmuter::Transform;

use super::input::{InputOutcome, LineInput, MAX_INPUT_CHARS};
use super::{display_text, Recast, TabUi, ALREADY_SENDING, REQUEST, RESPONSE, TOAST_CELLS};
use crate::action::{Action, CastSettingsCmd, InsertionCmd};
use crate::editor::EditorOutcome;
use crate::engine::transmute::{Steps, TransmuteJob, TransmuteOutput};
use crate::engine::RequestId;
use crate::keymap::chord::Key;
use crate::keymap::{Context, Mods};
use crate::toast::ToastLevel;
use crate::tools::cast_settings::{
    follows, wants_h2, Dialog, EditDialog, Picker, Preview, RowAct, Sel, Side, Subject, ValueAt,
    ValueEdit, QUICK_DECODE,
};
use crate::tools::{AppRequest, Handled, Hint, PaneSet, ToolCx};

/// Status-bar hints while the pane has focus.
pub(super) const HINTS: &[Hint] = &[
    Hint::new(Action::CastSettings(CastSettingsCmd::Activate), "run"),
    Hint::new(
        Action::CastSettings(CastSettingsCmd::EditDecoded),
        "edit decoded",
    ),
    Hint::new(
        Action::CastSettings(CastSettingsCmd::Transmute),
        "transmute",
    ),
    Hint::new(Action::CastSettings(CastSettingsCmd::Back), "back"),
];

/// Status-bar hints while a value is edited in its row.
pub(super) const VALUE_HINTS: &[Hint] = &[
    Hint::new(Action::Confirm, "apply"),
    Hint::new(Action::Cancel, "cancel"),
];

/// True when the shown attempt is a `3xx` the user may follow by hand: it
/// has a usable `Location` and the tab does not follow redirects itself.
pub(crate) fn follow_offered(tab: &RecastTab) -> bool {
    // An auto-follow that stopped at a hop needing a yes (QA-1849) offers
    // the control too: it asks first.
    let held = tab.shown_item().is_some_and(|i| i.redirect_held.is_some());
    if tab.is_sending() || (follows(tab.options()) && !held) {
        return false;
    }
    let Some(r) = tab.shown_item().and_then(HistoryItem::final_response) else {
        return false;
    };
    matches!(r.status_code(), Some(301 | 302 | 303 | 307 | 308))
        && r.header("location").is_some()
        && tab.next_redirect().is_some()
}

/// What the pane looks at: the active tab's editors, the focused message
/// pane's selection (the Render view has none) and the tab's options.
pub(super) fn subject_of<'a>(
    set: &'a RecastSet,
    tabs: &'a BTreeMap<TabId, TabUi>,
    panes: &PaneSet,
    rendering: bool,
) -> Subject<'a> {
    let tab = set.active();
    let ui = tab.and_then(|t| tabs.get(&t.id()));
    let focus = if panes.focus() == RESPONSE {
        Side::Response
    } else {
        Side::Request
    };
    // The focused message pane's selection; with none there, the other
    // pane's (Tab passes the response on its way to the pane).
    let pick = |side: Side| {
        ui.and_then(|ui| match side {
            Side::Response if rendering => None,
            Side::Response => ui.response.selection().map(|span| Sel {
                side: Side::Response,
                span,
                msg: ui.response.message(),
            }),
            Side::Request => ui.request.selection().map(|span| Sel {
                side: Side::Request,
                span,
                msg: ui.request.message(),
            }),
        })
    };
    let other = match focus {
        Side::Request => Side::Response,
        Side::Response => Side::Request,
    };
    let selection = pick(focus).or_else(|| pick(other));
    let item = tab.and_then(RecastTab::shown_item);
    Subject {
        request: ui.map(|u| u.request.message()),
        response: tab.and_then(RecastTab::response),
        selection,
        request_editable: true,
        elapsed: item.map(|i| i.elapsed),
        sending: tab.is_some_and(RecastTab::is_sending),
        error: item.and_then(|i| i.error.as_deref()),
        options: tab.map(RecastTab::options),
        https: tab
            .and_then(RecastTab::target)
            .is_some_and(|t| t.scheme == Scheme::Https),
        follow_offered: tab.is_some_and(follow_offered),
        redirect_held: item.and_then(|i| i.redirect_held.as_deref()),
        focus,
    }
}

impl Recast {
    /// The focus chain while the pane or one of its dialogs has focus.
    pub(super) fn settings_chain(&self) -> Option<Vec<Context>> {
        if self.modal.is_some() || self.target_edit.is_some() {
            return None;
        }
        if self.settings.dialog.is_some() {
            return Some(vec![
                Context::TextInput,
                Context::CastSettings,
                Context::Recast,
            ]);
        }
        self.settings
            .focused
            .then(|| vec![Context::CastSettings, Context::Recast])
    }

    /// Re-reads what the pane shows and starts a worker decode once a large
    /// selection has settled.
    pub(super) fn sync_settings(&mut self, cx: &mut ToolCx) {
        if !self.settings.open {
            return;
        }
        let now = cx.now();
        let rendering = self.render.rendering();
        let job = {
            let s = subject_of(&self.set, &self.tabs, &self.panes, rendering);
            self.settings.sync(&s, now)
        };
        if let Some(input) = job {
            let request = cx.engine().map(|e| {
                e.transmute(TransmuteJob {
                    input: HttpMessage::request(input.clone()),
                    steps: Steps::Smart,
                })
            });
            self.settings.started(request, input, now);
        }
    }

    /// A Transmuter job answered: a worker decode, or a Transmute… preview.
    pub(super) fn on_transmuted(
        &mut self,
        request: RequestId,
        result: &Result<Box<TransmuteOutput>, String>,
        cx: &mut ToolCx,
    ) {
        if let Ok(out) = result {
            if self.settings.decoded(request, &out.steps, &out.outputs) {
                return;
            }
        }
        if let Some(Dialog::Transmute(p)) = &mut self.settings.dialog {
            if p.preview == Preview::Pending(request) {
                p.preview = Preview::Ready(match result {
                    Ok(out) => match &out.error {
                        Some(e) => Err(e.to_string()),
                        None if out.outputs.len() == out.steps.len() => out
                            .outputs
                            .last()
                            .cloned()
                            .ok_or_else(|| "nothing to show".to_owned()),
                        None => Err("too large to preview · use Transmuter".to_owned()),
                    },
                    Err(e) => Err(e.clone()),
                });
            }
        }
        let _ = cx;
    }

    /// Cast Settings actions (and the redirect follow); `None` for the
    /// rest. While a dialog is open it traps every action but Quit and the
    /// palette.
    pub(super) fn settings_action(&mut self, action: &Action, cx: &mut ToolCx) -> Option<Handled> {
        if self.modal.is_some() || self.target_edit.is_some() {
            return None;
        }
        if self.settings.dialog.is_some() {
            if matches!(action, Action::Quit | Action::CommandPalette) {
                return Some(Handled::No);
            }
            // A value edited in its row had the action first
            // ([`Self::value_step`]).
            if self.settings.value_edit().is_none() {
                self.dialog_action(action, cx);
                return Some(Handled::Yes);
            }
        }
        match action {
            Action::RecastFollowRedirect => {
                self.follow_redirect(None, None, cx);
                Some(Handled::Yes)
            }
            Action::CastSettings(cmd) => Some(self.settings_cmd(*cmd, cx)),
            Action::FocusNext | Action::FocusPrev if self.settings.open => {
                self.cycle_focus(*action == Action::FocusNext)
            }
            Action::Cancel if self.settings.focused => {
                self.settings.focused = false;
                Some(Handled::Yes)
            }
            Action::ScrollUp | Action::ScrollDown | Action::PageUp | Action::PageDown
                if self.settings.focused =>
            {
                let d: i64 = match action {
                    Action::ScrollUp => -1,
                    Action::ScrollDown => 1,
                    Action::PageUp => -10,
                    _ => 10,
                };
                let s = i64::try_from(self.settings.scroll).unwrap_or(0) + d;
                self.settings.scroll = usize::try_from(s.max(0)).unwrap_or(0);
                Some(Handled::Yes)
            }
            // The pane is not text entry: a key it does not bind never
            // types into the request behind it.
            Action::Key(_) | Action::Paste(_) | Action::InsertText(_) if self.settings.focused => {
                Some(Handled::Yes)
            }
            _ => None,
        }
    }

    /// Tab / Shift+Tab: request → response → Cast Settings → request.
    fn cycle_focus(&mut self, forward: bool) -> Option<Handled> {
        let focus = self.panes.focus();
        match (self.settings.focused, forward, focus) {
            (true, true, _) => {
                self.settings.focused = false;
                self.panes.set_focus(REQUEST);
            }
            (true, false, _) => {
                self.settings.focused = false;
                self.panes.set_focus(RESPONSE);
            }
            (false, true, RESPONSE) | (false, false, REQUEST) => self.settings.focused = true,
            _ => return None,
        }
        Some(Handled::Yes)
    }

    /// The shown view and its rows (no key labels: for routing only).
    fn settings_rows(
        &self,
    ) -> (
        crate::tools::cast_settings::View,
        Vec<crate::tools::cast_settings::Row>,
    ) {
        let s = subject_of(&self.set, &self.tabs, &self.panes, self.render.rendering());
        let view = self.settings.view(&s);
        (view, self.settings.rows(view, &s, None, None))
    }

    fn settings_cmd(&mut self, cmd: CastSettingsCmd, cx: &mut ToolCx) -> Handled {
        use crate::tools::cast_settings::View;
        match cmd {
            CastSettingsCmd::Toggle => {
                self.settings.toggle();
                if self.settings.open {
                    self.sync_settings(cx);
                }
            }
            CastSettingsCmd::ViewSelection => self.settings.pin(View::Selection),
            CastSettingsCmd::ViewRequest => self.settings.pin(View::Request),
            CastSettingsCmd::ViewResponse => self.settings.pin(View::Response),
            CastSettingsCmd::ViewOptions => self.settings.pin(View::Options),
            CastSettingsCmd::ViewNext | CastSettingsCmd::ViewPrev => {
                let s = subject_of(&self.set, &self.tabs, &self.panes, self.render.rendering());
                let view = self.settings.view(&s);
                self.settings
                    .pin(view.step(cmd == CastSettingsCmd::ViewNext));
            }
            CastSettingsCmd::RowNext | CastSettingsCmd::RowPrev => {
                let (_, rows) = self.settings_rows();
                self.settings
                    .move_cursor(&rows, cmd == CastSettingsCmd::RowNext);
            }
            CastSettingsCmd::Activate => {
                let (view, rows) = self.settings_rows();
                let act = self
                    .settings
                    .cursor_row(&rows)
                    .and_then(|i| rows.get(i))
                    .and_then(|r| r.act.clone());
                if let Some(act) = act {
                    let done = self.run_row(view, act, cx);
                    self.edit_value(cx, false);
                    return done;
                }
            }
            CastSettingsCmd::Row(i) => {
                let (view, rows) = self.settings_rows();
                if let Some(row) = rows.get(i) {
                    let Some(act) = row.act.clone() else {
                        return Handled::Yes;
                    };
                    // A first click selects the bytes, one on the selected
                    // row edits its value.
                    let again = self.selects(&act);
                    self.settings.put_cursor(&rows, i);
                    self.settings.focused = self.settings.open;
                    let done = self.run_row(view, act, cx);
                    if again {
                        self.edit_value(cx, false);
                    }
                    return done;
                }
            }
            CastSettingsCmd::EditValue => self.edit_value(cx, true),
            CastSettingsCmd::EditDecoded => self.refusable(cx, Self::open_edit),
            CastSettingsCmd::Transmute => self.refusable(cx, Self::open_transmute),
            CastSettingsCmd::CopyDecoded => self.refusable(cx, Self::copy_decoded),
            CastSettingsCmd::Back => self.settings.focused = false,
            CastSettingsCmd::HttpVersion => self.set_http2(None, cx),
            CastSettingsCmd::SetHttp2(on) => self.set_http2(Some(on), cx),
            CastSettingsCmd::FollowRedirects => self.set_follow(None, cx),
            CastSettingsCmd::SetFollow(on) => self.set_follow(Some(on), cx),
            CastSettingsCmd::Apply | CastSettingsCmd::PickOp(_) | CastSettingsCmd::DropStep(_) => {}
        }
        Handled::Yes
    }

    /// Runs a row: selects its span (the pane keeps focus and the view),
    /// marks a layer, or runs its action.
    fn run_row(
        &mut self,
        view: crate::tools::cast_settings::View,
        act: RowAct,
        cx: &mut ToolCx,
    ) -> Handled {
        match act {
            RowAct::Select(side, span) => {
                let Some(ui) = self.set.active_id().and_then(|id| self.tabs.get_mut(&id)) else {
                    return Handled::Yes;
                };
                let (pane, editor) = match side {
                    Side::Request => (REQUEST, &mut ui.request),
                    Side::Response => (RESPONSE, &mut ui.response),
                };
                editor.set_selection(span);
                self.panes.set_focus(pane);
                // Selecting from the overview keeps the view it came from.
                self.settings.hold(view);
                Handled::Yes
            }
            RowAct::Layer(i) => {
                self.settings.pick_layer(i);
                Handled::Yes
            }
            RowAct::Run(Action::Insertion(InsertionCmd::Toggle)) => {
                // Insertion points attach to the request pane.
                self.settings.focused = false;
                self.panes.set_focus(REQUEST);
                Handled::Instead(Action::Insertion(InsertionCmd::Toggle))
            }
            RowAct::Run(Action::RecastFollowRedirect) => {
                self.follow_redirect(None, None, cx);
                Handled::Yes
            }
            RowAct::Run(Action::CastSettings(cmd)) => self.settings_cmd(cmd, cx),
            RowAct::Run(other) => Handled::Instead(other),
        }
    }

    // ---- a value in its row (P-DE-13) ----------------------------------------

    /// True when `act` selects what the request pane has selected already.
    fn selects(&self, act: &RowAct) -> bool {
        let selected = self.active_ui().and_then(|(_, ui)| ui.request.selection());
        matches!(act, RowAct::Select(Side::Request, span) if selected == Some(*span))
    }

    /// Opens the field of the value in the cursor's row. `asked`: the
    /// command itself ran, so a row without a value says so.
    fn edit_value(&mut self, cx: &mut ToolCx, asked: bool) {
        if !self.settings.open {
            self.settings.toggle();
            self.sync_settings(cx);
        }
        let (view, rows) = self.settings_rows();
        let at = self
            .settings
            .cursor_row(&rows)
            .and_then(|i| rows.get(i))
            .and_then(|r| r.value.clone());
        let Some(at) = at else {
            if asked {
                cx.toast("Pick a value in Cast Settings first", ToastLevel::Info);
            }
            return;
        };
        let origin = self.dialog_origin();
        let Some((_, ui)) = self.active_ui() else {
            return;
        };
        match value_edit(ui.request.message(), at, origin) {
            Ok(edit) => {
                self.settings.dialog = Some(Dialog::Value(edit));
                self.settings.focused = true;
                self.settings.hold(view);
            }
            Err(why) => cx.toast(why, ToastLevel::Info),
        }
    }

    /// The field of a value edited in its row takes `action` before
    /// anything else in Recast. `None`: it is not the field's. The value is
    /// written then and the rows are those of the request as it is now, so
    /// what runs next (another row, a cast, a group cast) works on what the
    /// screen says.
    pub(super) fn value_step(&mut self, action: &Action, cx: &mut ToolCx) -> Option<Handled> {
        self.settings.value_edit()?;
        if self.modal.is_some() || self.target_edit.is_some() {
            return None;
        }
        if matches!(action, Action::Quit | Action::CommandPalette) {
            return Some(Handled::No);
        }
        let pressed = self.pressed_row(action);
        let taken = self.value_action(action);
        self.sync_settings(cx);
        if !taken {
            // The rows may have moved under the press: it is for the row
            // the user saw, not for what has its number now.
            let act = pressed.map(|(act, moved)| self.after_edit(act, moved))?;
            let (_, rows) = self.settings_rows();
            let i = rows.iter().position(|r| r.act.as_ref() == Some(&act));
            return Some(i.map_or(Handled::Yes, |i| {
                self.settings_cmd(CastSettingsCmd::Row(i), cx)
            }));
        }
        // The reason stands under the row, which may be scrolled away: a
        // command it held up says it aloud too.
        let at_row = matches!(
            action,
            Action::Key(_)
                | Action::Confirm
                | Action::CastSettings(
                    CastSettingsCmd::Apply | CastSettingsCmd::RowNext | CastSettingsCmd::RowPrev
                )
        );
        let refused = self.settings.value_edit().and_then(|e| e.error.clone());
        if let Some(why) = refused.filter(|_| !at_row) {
            cx.toast(format!("Value not written · {why}"), ToastLevel::Warn);
        }
        Some(Handled::Yes)
    }

    /// The row a press names while a value is being edited, with the span
    /// that value has and the request's length now ([`Self::after_edit`]).
    fn pressed_row(&self, action: &Action) -> Option<(RowAct, (Span, usize))> {
        let Action::CastSettings(CastSettingsCmd::Row(i)) = action else {
            return None;
        };
        let edited = self.settings.value_edit()?.at.span;
        let (_, ui) = self.active_ui()?;
        let act = self.settings_rows().1.get(*i)?.act.clone()?;
        Some((act, (edited, ui.request.message().len())))
    }

    /// `act` as its row has it once the value at `edited` was written into
    /// a request that was `before` bytes long: what stood behind the value
    /// moved, what held it grew or shrank.
    fn after_edit(&self, act: RowAct, (edited, before): (Span, usize)) -> RowAct {
        let RowAct::Select(Side::Request, s) = act else {
            return act;
        };
        let now = self
            .active_ui()
            .map_or(before, |(_, ui)| ui.request.message().len());
        let moved = |at: usize| (at + now).saturating_sub(before);
        let start = if s.start >= edited.end && s.start > edited.start {
            moved(s.start)
        } else {
            s.start
        };
        let end = if s.end >= edited.end {
            moved(s.end)
        } else {
            s.end
        };
        RowAct::Select(Side::Request, Span::new(start, end.max(start)))
    }

    /// Writes a value still in its field, for something outside Recast that
    /// reads the request next; a refusal is said aloud.
    pub(super) fn settle_value(&mut self, cx: &mut ToolCx) -> bool {
        let done = self.leave_value();
        self.sync_settings(cx);
        let why = self.settings.value_edit().and_then(|e| e.error.clone());
        if let Some(why) = why.filter(|_| !done) {
            cx.toast(format!("Value not written · {why}"), ToastLevel::Warn);
        }
        done
    }

    /// Another tab is about to be shown: a value still in its field is
    /// written to the tab it belongs to. One that is refused is dropped with
    /// its reason; its field would hold the keys with no row to show it.
    pub(super) fn close_value(&mut self, cx: &mut ToolCx) {
        if self.settings.value_edit().is_some() && !self.settle_value(cx) {
            self.settings.dialog = None;
        }
    }

    /// True when `cmd` is a press on the row being edited (its field is part
    /// of the row) or asks for the field that is open.
    fn on_open_field(&self, cmd: CastSettingsCmd) -> bool {
        match cmd {
            CastSettingsCmd::EditValue | CastSettingsCmd::Activate => true,
            CastSettingsCmd::Row(i) => {
                let (_, rows) = self.settings_rows();
                rows.get(i).is_some_and(|r| r.input.is_some())
            }
            _ => false,
        }
    }

    /// An action while a value is edited in its row; false when it is not
    /// the field's: the value is written back then and the action runs (a
    /// cast sends what the row says).
    fn value_action(&mut self, action: &Action) -> bool {
        if matches!(action, Action::CastSettings(cmd) if self.on_open_field(*cmd)) {
            return true;
        }
        let Some(Dialog::Value(edit)) = &mut self.settings.dialog else {
            return false;
        };
        match action {
            Action::Cancel | Action::CastSettings(CastSettingsCmd::Back) => {
                self.settings.dialog = None;
                return true;
            }
            Action::CastSettings(CastSettingsCmd::Apply) => {
                let _ = self.leave_value();
                return true;
            }
            // The arrows stay in the field; the pane may scroll under it.
            Action::CastSettings(CastSettingsCmd::RowNext | CastSettingsCmd::RowPrev) => {
                return true;
            }
            Action::ScrollUp | Action::ScrollDown | Action::PageUp | Action::PageDown => {
                return false;
            }
            _ => {}
        }
        match edit.input.handle(action) {
            InputOutcome::Commit => {
                let _ = self.leave_value();
                true
            }
            InputOutcome::Cancel => {
                self.settings.dialog = None;
                true
            }
            InputOutcome::Edited => {
                edit.error = None;
                true
            }
            // A key the field does not know does nothing.
            InputOutcome::Ignored if matches!(action, Action::Key(_)) => true,
            InputOutcome::Ignored => !self.leave_value(),
        }
    }

    /// Writes the value being edited back over its bytes (one undo step; an
    /// unchanged one writes nothing) and closes its field. False when it
    /// was refused: the field stays and says why.
    pub(super) fn leave_value(&mut self) -> bool {
        let Some(edit) = self.settings.value_edit().cloned() else {
            return true;
        };
        let done = match edit.bytes() {
            None => Ok(()),
            Some(bytes) => self.replace_request_span(edit.origin, edit.at.span, &edit.raw, &bytes),
        };
        match done {
            Ok(()) => {
                self.settings.dialog = None;
                true
            }
            Err(why) => {
                if let Some(Dialog::Value(e)) = &mut self.settings.dialog {
                    e.error = Some(why);
                }
                false
            }
        }
    }

    // ---- options ------------------------------------------------------------

    fn set_http2(&mut self, on: Option<bool>, cx: &mut ToolCx) {
        let Some(tab) = self.set.active_mut() else {
            cx.toast("No Recast tab yet", ToastLevel::Info);
            return;
        };
        let now = wants_h2(tab.options(), Some(tab.request()));
        let h2 = on.unwrap_or(!now);
        tab.options_mut().protocol = if h2 {
            ProtocolPreference::Http2
        } else {
            ProtocolPreference::Http1
        };
        let https = tab.target().is_some_and(|t| t.scheme == Scheme::Https);
        let text = match (h2, https) {
            (true, true) => "HTTP/2 · this tab (falls back to HTTP/1.1 without h2)",
            (true, false) => "HTTP/2 needs https · this target is sent HTTP/1.1",
            (false, _) => "HTTP/1.1 · this tab",
        };
        cx.toast(text, ToastLevel::Info);
    }

    fn set_follow(&mut self, on: Option<bool>, cx: &mut ToolCx) {
        let Some(tab) = self.set.active_mut() else {
            cx.toast("No Recast tab yet", ToastLevel::Info);
            return;
        };
        let on = on.unwrap_or(!follows(tab.options()));
        tab.options_mut().follow_redirects = if on {
            RedirectPolicy::Always
        } else {
            RedirectPolicy::Never
        };
        let text = if on {
            "Redirects are followed · this tab"
        } else {
            "Redirects wait for Follow redirect · this tab"
        };
        cx.toast(text, ToastLevel::Info);
    }

    // ---- follow a redirect by hand -----------------------------------------

    /// The scope a hand-followed hop is checked against (the app's reading:
    /// an empty scope means everything, excludes still apply).
    pub(super) fn redirect_scope(
        &self,
        cx: &ToolCx,
    ) -> Option<std::sync::Arc<hexe_core::scope::Scope>> {
        #[cfg(test)]
        if let Some(s) = &self.test_scope {
            return Some(std::sync::Arc::new(s.clone()));
        }
        cx.engine().map(|e| e.scope().get())
    }

    /// `[ Follow redirect ]`: the shown `3xx`'s next hop as a new attempt,
    /// after the scope check: while manual enforcement is on, an
    /// out-of-scope hop asks as a cast does (`accepted` is the yes for that
    /// target) and an excluded one is refused; off, both are refused.
    /// A hop to another host or an internal address asks first, naming the
    /// address (QA-1849); `consent` is the yes to that question.
    pub(super) fn follow_redirect(
        &mut self,
        consent: Option<hexe_core::recast::HopConsent>,
        accepted: Option<hexe_core::net::Target>,
        cx: &mut ToolCx,
    ) {
        let Some(id) = self.set.active_id() else {
            cx.toast("No Recast tab yet", ToastLevel::Info);
            return;
        };
        let Some(engine) = self.engine(cx) else {
            cx.toast("The engine is still starting · try again", ToastLevel::Info);
            return;
        };
        let scope = self.redirect_scope(cx);
        let enforced = self.enforced(cx);
        // What the check refused: the hop's target, and the exclude rule.
        let mut refused = None;
        let allow = |t: &hexe_core::net::Target, r: &HttpMessage| {
            let Some(s) = &scope else {
                return true;
            };
            let rule = s.excluding_rule(t, r);
            let ok = rule.is_none()
                && (s.request_in_scope_or_everything(t, r) || accepted.as_ref() == Some(t));
            if !ok {
                refused = Some((t.clone(), rule.map(crate::tools::target::scope::rule_text)));
            }
            ok
        };
        match engine.follow_redirect(&mut self.set, id, allow, consent.as_ref()) {
            Ok(_) => {
                if let Some(ui) = self.tabs.get_mut(&id) {
                    ui.cancelling = false;
                }
            }
            Err(RecastError::OutOfScope(t)) => match refused {
                Some((target, None)) if enforced => {
                    self.ask_follow_out_of_scope(id, target, consent, cx);
                }
                Some((_, Some(rule))) if enforced => cx.toast(
                    display_text(&format!("Not followed · excluded by {rule}"), TOAST_CELLS),
                    ToastLevel::Warn,
                ),
                _ => cx.toast(
                    display_text(&format!("Not followed · out of scope: {t}"), TOAST_CELLS),
                    ToastLevel::Warn,
                ),
            },
            Err(RecastError::RedirectNeedsConfirm(risk)) => {
                self.ask_follow(id, &risk, accepted, cx);
            }
            Err(RecastError::NoRedirect(_)) => cx.toast(
                "Nothing to follow · the shown attempt is not a redirect",
                ToastLevel::Info,
            ),
            Err(RecastError::AlreadySending(_)) => cx.toast_keys(ALREADY_SENDING, ToastLevel::Info),
            Err(e) => cx.toast(
                display_text(&format!("Not sent · {e}"), TOAST_CELLS),
                ToastLevel::Error,
            ),
        }
    }

    /// Moves the response | Cast Settings boundary by `delta` rows (a drag
    /// on the pane's rule, Resize panes, `Shift+F11`), within the panes
    /// `area`; the pane keeps at least eight content rows (§C.1). The first
    /// move starts from the split as drawn (the default grows to fit).
    pub(super) fn resize_settings(&mut self, delta: i32, area: ratatui::layout::Rect) {
        use super::render::{settings_rows, RESPONSE_MIN_ROWS, SETTINGS_MIN_ROWS};
        let h = self.panes.rects(area).get(RESPONSE).map_or(0, |r| r.height);
        if h < SETTINGS_MIN_ROWS + RESPONSE_MIN_ROWS {
            return;
        }
        if self.settings_split.value().is_none() {
            let s = subject_of(&self.set, &self.tabs, &self.panes, self.render.rendering());
            let view = self.settings.view(&s);
            let want = self.settings.rows(view, &s, None, None).len();
            let want = u16::try_from(want).unwrap_or(u16::MAX).saturating_add(1);
            let rows = settings_rows(h, None, want);
            let pct = u32::from(h - rows) * 100 / u32::from(h);
            self.settings_split.apply(Some(
                u16::try_from(pct).unwrap_or(super::render::RESPONSE_PCT),
            ));
        }
        let before = self.settings_split.pct();
        self.settings_split.resize(delta, h, RESPONSE_MIN_ROWS);
        // Never past the pane's minimum: undo a step that would cross it.
        let rows = settings_rows(h, Some(self.settings_split.pct()), 0);
        let share = h - u16::try_from(u32::from(h) * u32::from(self.settings_split.pct()) / 100)
            .unwrap_or(h);
        if share < SETTINGS_MIN_ROWS && rows == SETTINGS_MIN_ROWS {
            let floor = u32::from(h - SETTINGS_MIN_ROWS) * 100 / u32::from(h);
            self.settings_split
                .apply(Some(u16::try_from(floor).unwrap_or(before)));
        }
    }

    /// `Follow redirect?` (QA-1849): names where the hop goes and why it
    /// asks; `[ Cancel ]` is the default. The yes covers this hop's target
    /// (and the address named), once. `accepted` is the out-of-scope
    /// target already accepted for this hop.
    pub(super) fn ask_follow(
        &mut self,
        tab: TabId,
        risk: &hexe_core::recast::HopRisk,
        accepted: Option<hexe_core::net::Target>,
        cx: &mut ToolCx,
    ) {
        let dialog = follow_confirm(risk);
        self.asked.ask(
            &dialog,
            super::Asked::FollowRedirect(tab, risk.consent(), accepted),
        );
        cx.request(AppRequest::Confirm(Box::new(dialog)));
    }

    /// `<host> is out of scope` for a redirect followed by hand; `consent`
    /// is kept for the follow after the answer.
    fn ask_follow_out_of_scope(
        &mut self,
        tab: TabId,
        target: hexe_core::net::Target,
        consent: Option<hexe_core::recast::HopConsent>,
        cx: &mut ToolCx,
    ) {
        let dialog = crate::scope_gate::ask(
            crate::dialog::Purpose::Tool(crate::tools::ToolId::Recast),
            &target.authority(),
            crate::scope_gate::Send::Follow,
        );
        self.asked.ask(
            &dialog,
            super::Asked::FollowOutOfScope(tab, target, consent),
        );
        cx.request(AppRequest::Confirm(Box::new(dialog)));
    }

    /// The answer to `Follow redirect?` or to the scope question: follows
    /// only when the same tab is still shown and still shows a hop to
    /// `target`.
    pub(super) fn follow_confirmed(
        &mut self,
        tab: TabId,
        target: &hexe_core::net::Target,
        consent: Option<hexe_core::recast::HopConsent>,
        accepted: Option<hexe_core::net::Target>,
        cx: &mut ToolCx,
    ) {
        let same = self.set.active_id() == Some(tab)
            && self
                .set
                .tab(tab)
                .and_then(RecastTab::next_redirect)
                .is_some_and(|h| h.target == *target);
        if same {
            self.follow_redirect(consent, accepted, cx);
        } else {
            cx.toast("Not followed · the shown attempt changed", ToastLevel::Info);
        }
    }

    // ---- selection: edit, transmute, copy ----------------------------------

    /// Runs a selection command that may refuse (F-KC-09, ux-loop iter 2):
    /// a refusal is a toast only. The pane is opened only to decode; when
    /// the command opened no dialog and no decode is still running, the
    /// pane goes back to how it was, and focus never moves.
    fn refusable(&mut self, cx: &mut ToolCx, run: fn(&mut Self, &mut ToolCx)) {
        let was_open = self.settings.open;
        let was_focused = self.settings.focused;
        let pane = self.panes.focus();
        run(self, cx);
        if self.settings.dialog.is_some() {
            return;
        }
        let decoding = self.settings.layers().is_none()
            && (self.settings.deadline().is_some() || self.settings.shows_decoding(None));
        if !was_open && self.settings.open && !decoding {
            self.settings.toggle();
        }
        self.settings.focused = was_focused && self.settings.open;
        self.panes.set_focus(pane);
    }

    /// The pane's selection and its ready layers (opening the pane and
    /// decoding first when it is closed); a toast says why when there are
    /// none.
    fn selection_layers(
        &mut self,
        cx: &mut ToolCx,
    ) -> Option<(Side, hexe_core::http::Span, Layers)> {
        if !self.settings.open {
            self.settings.toggle();
        }
        self.sync_settings(cx);
        let s = subject_of(&self.set, &self.tabs, &self.panes, self.render.rendering());
        let Some(sel) = s.selection else {
            cx.toast(
                "Select bytes first · Cast Settings decodes them",
                ToastLevel::Info,
            );
            return None;
        };
        let (side, span) = (sel.side, sel.span);
        let Some(layers) = self.settings.layers().cloned() else {
            cx.toast("Still decoding · try again in a moment", ToastLevel::Info);
            return None;
        };
        Some((side, span, layers))
    }

    fn open_edit(&mut self, cx: &mut ToolCx) {
        let Some((side, span, layers)) = self.selection_layers(cx) else {
            return;
        };
        if side == Side::Response {
            cx.toast(
                "A response cannot be edited · use Transmute…",
                ToastLevel::Info,
            );
            return;
        }
        let Some(depth) = self.settings.marked_layer() else {
            cx.toast(
                "Nothing to decode · edit the bytes in the request",
                ToastLevel::Info,
            );
            return;
        };
        let Some(value) = layers.value(depth) else {
            return;
        };
        let Ok(text) = std::str::from_utf8(value).map(str::to_owned) else {
            cx.toast(
                "Decoded bytes are not text · use Transmute…",
                ToastLevel::Info,
            );
            return;
        };
        if value.len() > sel::MAX_EDIT || text.chars().count() > MAX_INPUT_CHARS {
            cx.toast(
                "Decoded value is over 4 KiB · use Transmuter",
                ToastLevel::Info,
            );
            return;
        }
        if text.chars().any(char::is_control) {
            cx.toast(
                "The decoded value holds control characters · use Transmute…",
                ToastLevel::Info,
            );
            return;
        }
        self.settings.dialog = Some(Dialog::Edit(EditDialog {
            span,
            layers,
            depth,
            input: LineInput::new(&text),
            error: None,
            origin: self.dialog_origin(),
        }));
    }

    /// The active tab and the attempt it shows (QA-1848).
    fn dialog_origin(&self) -> crate::tools::cast_settings::Origin {
        self.set.active().map(|t| (t.id(), t.view()))
    }

    fn open_transmute(&mut self, cx: &mut ToolCx) {
        if !self.settings.open {
            self.settings.toggle();
        }
        let s = subject_of(&self.set, &self.tabs, &self.panes, self.render.rendering());
        let Some(sel) = s.selection else {
            cx.toast(
                "Select bytes first · Transmute… changes them",
                ToastLevel::Info,
            );
            return;
        };
        let input = sel.msg.span_bytes(sel.span).to_vec();
        if input.len() > sel::MAX_INPUT {
            cx.toast(
                "Selection is too large here · use Transmuter",
                ToastLevel::Info,
            );
            return;
        }
        let read_only = sel.side == Side::Response || !s.request_editable;
        self.settings.dialog = Some(Dialog::Transmute(Picker {
            span: sel.span,
            side: sel.side,
            input,
            chain: Vec::new(),
            filter: LineInput::default(),
            pick: 0,
            preview: Preview::Empty,
            read_only,
            origin: self.dialog_origin(),
        }));
    }

    fn copy_decoded(&mut self, cx: &mut ToolCx) {
        let Some((_, _, layers)) = self.selection_layers(cx) else {
            return;
        };
        let Some(value) = self.settings.marked_layer().and_then(|d| layers.value(d)) else {
            cx.toast(
                "Nothing to decode · Copy copies the bytes as sent",
                ToastLevel::Info,
            );
            return;
        };
        cx.request(AppRequest::Copy {
            text: String::from_utf8_lossy(value).into_owned(),
            what: "decoded value",
        });
    }

    /// Replaces exactly `span` of the request with `bytes` through the
    /// editor (one undo step) when it still holds `expected`; the reason
    /// when it cannot.
    fn replace_request_span(
        &mut self,
        origin: crate::tools::cast_settings::Origin,
        span: hexe_core::http::Span,
        expected: &[u8],
        bytes: &[u8],
    ) -> Result<(), String> {
        let Some(id) = self.set.active_id() else {
            return Err("no Recast tab".to_owned());
        };
        // QA-1848: the very tab and attempt it was opened on, not only the
        // same bytes (two tabs can hold the same selection).
        if self.dialog_origin() != origin {
            return Err("another tab or attempt is shown · close and select again".to_owned());
        }
        let Some(ui) = self.tabs.get_mut(&id) else {
            return Err("no Recast tab".to_owned());
        };
        if ui.request.message().span_bytes(span) != expected {
            return Err("the selection changed · close and select again".to_owned());
        }
        match ui.request.replace_selection(span, bytes) {
            EditorOutcome::Edited => {
                self.commit_edit(id);
                self.settings_edits = self.settings_edits.saturating_add(1);
                Ok(())
            }
            EditorOutcome::Rejected(r) => Err(r.message().to_owned()),
            EditorOutcome::Handled | EditorOutcome::Ignored => Ok(()),
        }
    }

    fn dialog_action(&mut self, action: &Action, cx: &mut ToolCx) {
        let Some(dialog) = self.settings.dialog.as_mut() else {
            return;
        };
        let cancel = matches!(
            action,
            Action::Cancel | Action::CastSettings(CastSettingsCmd::Back)
        );
        if cancel {
            self.settings.dialog = None;
            return;
        }
        match dialog {
            Dialog::Edit(e) => {
                let apply = match action {
                    Action::CastSettings(CastSettingsCmd::Apply) | Action::Confirm => true,
                    _ => match e.input.handle(action) {
                        InputOutcome::Commit => true,
                        InputOutcome::Cancel => {
                            self.settings.dialog = None;
                            return;
                        }
                        InputOutcome::Edited => {
                            e.error = None;
                            false
                        }
                        InputOutcome::Ignored => false,
                    },
                };
                if apply {
                    self.apply_edit(cx);
                }
            }
            Dialog::Transmute(p) => {
                let next = picker_step(p, action);
                match next {
                    Next::Stay => {}
                    Next::Preview => self.preview(cx),
                    Next::Apply => self.apply_transform(cx),
                    Next::Close => self.settings.dialog = None,
                    Next::ToTransmuter(bytes) => {
                        self.settings.dialog = None;
                        cx.request(AppRequest::SendToTransmuter {
                            bytes,
                            from_transmuter: false,
                        });
                    }
                }
            }
            // Its own actions ([`Self::value_action`]).
            Dialog::Value(_) => {}
        }
    }

    /// Recomputes the Transmute… preview: on the UI thread for a small
    /// selection and a chain that decompresses nothing, else on the
    /// blocking pool.
    fn preview(&mut self, cx: &mut ToolCx) {
        let Some(Dialog::Transmute(p)) = self.settings.dialog.as_mut() else {
            return;
        };
        if p.chain.is_empty() {
            p.preview = Preview::Empty;
            return;
        }
        let decompresses = p
            .chain
            .iter()
            .any(|t| matches!(t, Transform::GzipDecode | Transform::DeflateDecode));
        if p.input.len() <= QUICK_DECODE && !decompresses {
            let chain = hexe_core::transmuter::Chain::new(p.chain.clone());
            p.preview = Preview::Ready(
                sel::transform_selection(&p.input, &chain).map_err(|e| e.to_string()),
            );
            return;
        }
        p.preview = match cx.engine() {
            Some(e) => Preview::Pending(e.transmute(TransmuteJob {
                input: HttpMessage::request(p.input.clone()),
                steps: Steps::Fixed(p.chain.clone()),
            })),
            None => Preview::Ready(Err("previewing needs the engine".to_owned())),
        };
    }

    fn apply_edit(&mut self, _cx: &mut ToolCx) {
        let Some(Dialog::Edit(e)) = self.settings.dialog.as_ref() else {
            return;
        };
        let (span, input, origin) = (e.span, e.layers.input.clone(), e.origin);
        let bytes = match e.preview() {
            Ok(b) => b,
            Err(msg) => {
                if let Some(Dialog::Edit(e)) = self.settings.dialog.as_mut() {
                    e.error = Some(msg);
                }
                return;
            }
        };
        match self.replace_request_span(origin, span, &input, &bytes) {
            Ok(()) => self.settings.dialog = None,
            Err(msg) => {
                if let Some(Dialog::Edit(e)) = self.settings.dialog.as_mut() {
                    e.error = Some(msg);
                }
            }
        }
    }

    fn apply_transform(&mut self, cx: &mut ToolCx) {
        let Some(Dialog::Transmute(p)) = self.settings.dialog.as_ref() else {
            return;
        };
        let Some(result) = p.result().map(<[u8]>::to_vec) else {
            cx.toast("Nothing to apply yet · pick an operation", ToastLevel::Info);
            return;
        };
        if p.read_only {
            self.settings.dialog = None;
            cx.request(AppRequest::Copy {
                text: String::from_utf8_lossy(&result).into_owned(),
                what: "result",
            });
            return;
        }
        let (span, input, origin) = (p.span, p.input.clone(), p.origin);
        match self.replace_request_span(origin, span, &input, &result) {
            Ok(()) => self.settings.dialog = None,
            Err(msg) => cx.toast(display_text(&msg, TOAST_CELLS), ToastLevel::Warn),
        }
    }
}

/// The edit of the value `at` in `msg`, or why it cannot be edited in a
/// one-line field.
fn value_edit(
    msg: &HttpMessage,
    at: ValueAt,
    origin: crate::tools::cast_settings::Origin,
) -> Result<ValueEdit, &'static str> {
    let raw = msg.span_bytes(at.span).to_vec();
    let Ok(before) = String::from_utf8(at.place.read(&raw)) else {
        return Err("The value is not text · edit it in the request");
    };
    if raw.len() > sel::MAX_EDIT || before.chars().count() > MAX_INPUT_CHARS {
        return Err("Too long for a row · edit it in the request");
    }
    if before.chars().any(char::is_control) {
        return Err("Has control characters · edit it in the request");
    }
    Ok(ValueEdit {
        at,
        raw,
        input: LineInput::selected(&before),
        before,
        error: None,
        origin,
    })
}

/// What a key or click in the Transmute… picker asks for next.
enum Next {
    /// Nothing more (the pick moved).
    Stay,
    /// The chain changed: recompute the preview.
    Preview,
    /// Apply the result.
    Apply,
    /// Close the picker.
    Close,
    /// Open the selection in Transmuter.
    ToTransmuter(Vec<u8>),
}

/// Feeds one action to the picker.
fn picker_step(p: &mut Picker, action: &Action) -> Next {
    match action {
        Action::CastSettings(CastSettingsCmd::Apply) => Next::Apply,
        Action::SendToTransmuter => Next::ToTransmuter(p.input.clone()),
        Action::CastSettings(CastSettingsCmd::PickOp(i)) => match Transform::CATALOG.get(*i) {
            Some(t) => {
                p.chain.push(*t);
                Next::Preview
            }
            None => Next::Stay,
        },
        Action::CastSettings(CastSettingsCmd::DropStep(i)) if *i < p.chain.len() => {
            p.chain.remove(*i);
            Next::Preview
        }
        Action::Key(chord) if chord.mods == Mods::NONE && chord.key == Key::Up => {
            p.pick = p.pick.saturating_sub(1);
            Next::Stay
        }
        Action::Key(chord) if chord.mods == Mods::NONE && chord.key == Key::Down => {
            let n = p.matches().len();
            p.pick = (p.pick + 1).min(n.saturating_sub(1));
            Next::Stay
        }
        Action::Key(chord)
            if chord.mods == Mods::NONE
                && chord.key == Key::Backspace
                && p.filter.text().is_empty() =>
        {
            if p.chain.pop().is_some() {
                Next::Preview
            } else {
                Next::Stay
            }
        }
        _ => match p.filter.handle(action) {
            InputOutcome::Commit => {
                // Applying is `[ Apply ]` only: Enter on an empty filter
                // adds nothing and applies nothing.
                if p.filter.text().trim().is_empty() && !p.chain.is_empty() {
                    return Next::Stay;
                }
                match p.matches().get(p.pick).copied() {
                    Some(t) => {
                        p.chain.push(t);
                        p.filter = LineInput::default();
                        p.pick = 0;
                        Next::Preview
                    }
                    None => Next::Stay,
                }
            }
            InputOutcome::Cancel => Next::Close,
            InputOutcome::Edited => {
                p.pick = 0;
                Next::Stay
            }
            InputOutcome::Ignored => Next::Stay,
        },
    }
}

/// `Follow redirect?` for a hop that needs a yes (QA-1849): where it goes
/// and why, `[ Cancel ]` the default.
pub(crate) fn follow_confirm(risk: &hexe_core::recast::HopRisk) -> crate::dialog::Dialog {
    use crate::ui::target_text::{fit_target, WRAPPED};
    use hexe_core::recast::HopRisk;
    // As the risk reads (`HopRisk`'s `Display`), with only the host cut.
    let to = fit_target(&risk.target().to_string(), WRAPPED);
    let hop = match risk {
        HopRisk::Internal {
            target,
            address,
            kind,
            ..
        } if *address != target.host => {
            format!("{to} resolves to {} ({kind})", fit_target(address, 48))
        }
        HopRisk::Internal { kind, .. } => format!("{to} is {kind}"),
        _ => format!("{to} is another host"),
    };
    let why = match risk {
        HopRisk::OtherHost { .. } => "Another host than the one you cast to.",
        _ => "An internal address: never followed without a yes.",
    };
    crate::dialog::Dialog::destructive(
        crate::tools::ToolId::Recast,
        "Follow redirect?",
        vec![
            hop,
            why.to_owned(),
            "Nothing is sent unless you follow.".to_owned(),
        ],
        ("follows it", "sends nothing"),
        "Follow",
        Action::RecastFollowRedirect,
    )
    .wrapping()
}
