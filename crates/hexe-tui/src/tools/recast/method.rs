//! Recast's **method picker** (playtest K1, `docs/ux/recast.md` §E): the
//! bar's `[ POST ▾ ]` button, the request menu's `Change method` row and
//! [`Action::RecastMethodMenu`] open one small menu (`GET`, `POST`, `PUT`,
//! `PATCH`, `DELETE`, `HEAD`, `OPTIONS`, `Custom…`); a row runs
//! [`Action::RecastSetMethod`]. The bytes are rewritten by
//! [`hexe_core::recast::method::change_method`] (a form payload moves
//! between the query and the body; `Content-Length` follows the tab's Auto
//! length) and applied to the request editor as **one** undo step.

use hexe_core::http::Span;
use hexe_core::recast::method::{
    change_method, MethodChange, MethodError, COMMON_METHODS, MAX_METHOD_LEN,
};

use super::{LineInput, Modal, Recast, NO_REQUEST};
use crate::action::{Action, MethodPick};
use crate::menu::{Entry, Item};
use crate::toast::ToastLevel;
use crate::tools::ToolCx;
use crate::ui::ellipsize;

/// The muted line under the picker's rows.
pub(crate) const FORM_NOTE: &str = "Form parameters move between query and body";

/// The longest method the bar's button shows before it is cut.
const BUTTON_METHOD_CELLS: u16 = 8;

impl Recast {
    /// The shown request's method, as written (`None`: no tab, or no
    /// request line).
    pub(super) fn method(&self) -> Option<&[u8]> {
        let (_, ui) = self.active_ui()?;
        ui.request.message().method().filter(|m| !m.is_empty())
    }

    /// The label of the bar's method button: the method, escaped and cut
    /// (it is text the request holds), then `▾`.
    pub(super) fn method_button(&self) -> Option<String> {
        let method = self.method()?;
        let text = crate::ui::escape::escaped_text(&String::from_utf8_lossy(method));
        let shown = ellipsize(&text, BUTTON_METHOD_CELLS);
        Some(format!("{shown} ▾"))
    }

    /// The picker's rows; the request's own method is ticked.
    pub(super) fn method_entries(&self) -> Vec<Entry> {
        let current = self.method();
        // QA K1: what else a change does, a muted line over the rows (a
        // menu never ends on a header).
        let mut rows: Vec<Entry> = vec![Entry::Header(FORM_NOTE.to_owned())];
        rows.extend(COMMON_METHODS.iter().map(|m| {
            Item::new(Action::RecastSetMethod(MethodPick::Named(m)))
                .label(*m)
                .checked(current == Some(m.as_bytes()))
                .into()
        }));
        rows.push(Entry::Separator);
        rows.push(
            Item::new(Action::RecastSetMethod(MethodPick::Custom))
                .label("Custom…")
                .into(),
        );
        rows
    }

    /// [`Action::RecastMethodMenu`]: the picker, or why there is none.
    pub(super) fn open_method_menu(&mut self, cx: &mut ToolCx) {
        if self.set.active().is_none() {
            cx.toast_keys(NO_REQUEST, ToastLevel::Info);
        } else if self.method().is_none() {
            cx.toast("The request has no request line", ToastLevel::Info);
        } else {
            cx.request(crate::tools::AppRequest::OpenMenu(self.method_entries()));
        }
    }

    /// [`Action::RecastSetMethod`]: a named method is applied; `Custom…`
    /// opens the one-line field with the current method selected.
    pub(super) fn pick_method(&mut self, pick: MethodPick, cx: &mut ToolCx) {
        match pick {
            MethodPick::Named(m) => {
                self.set_method(m.as_bytes(), cx);
            }
            MethodPick::Custom => {
                let Some(tab) = self.set.active_id() else {
                    cx.toast_keys(NO_REQUEST, ToastLevel::Info);
                    return;
                };
                let current = self
                    .method()
                    .filter(|m| m.len() <= MAX_METHOD_LEN)
                    .map(|m| String::from_utf8_lossy(m).into_owned())
                    .unwrap_or_default();
                self.modal = Some(Modal::Method {
                    tab,
                    input: LineInput::selected(&current),
                });
            }
        }
    }

    /// Rewrites the active request with `method` as one undo step and says
    /// what moved. False if the method was refused (the custom field stays
    /// open then).
    pub(super) fn set_method(&mut self, method: &[u8], cx: &mut ToolCx) -> bool {
        match self.try_set_method(method) {
            Ok(text) => {
                cx.toast(text, ToastLevel::Info);
                true
            }
            Err(why) => {
                cx.toast(format!("Method not changed · {why}"), ToastLevel::Warn);
                false
            }
        }
    }

    /// The change itself: the toast's text, or why nothing changed.
    pub(super) fn try_set_method(&mut self, method: &[u8]) -> Result<String, String> {
        let Some(id) = self.set.active_id() else {
            return Err("no request".to_owned());
        };
        let auto = self
            .set
            .active()
            .is_some_and(|t| t.options().update_content_length);
        let Some(ui) = self.tabs.get_mut(&id) else {
            return Err("no request".to_owned());
        };
        let (new, change) = change_method(ui.request.message(), method, auto).map_err(refusal)?;
        let name = ellipsize(
            &crate::ui::escape::escaped_text(&String::from_utf8_lossy(method)),
            BUTTON_METHOD_CELLS,
        );
        if change == MethodChange::Unchanged {
            return Ok(format!("The request already uses {name}"));
        }
        let old = ui.request.message().as_bytes();
        let (start, old_end, new_end) = crate::external_editor::changed_lines(old, new.as_bytes());
        let Some(bytes) = new.as_bytes().get(start..new_end).map(<[u8]>::to_vec) else {
            return Err("the edit could not be applied".to_owned());
        };
        // One edit, so one undo step. The brief and hex views are read-only
        // for typing; this is a named action on the request, as the
        // Content-Length fix is.
        ui.request
            .apply_edit(Span::new(start, old_end), &bytes)
            .map_err(|_| "the edit failed".to_owned())?;
        ui.request.set_cursor(0);
        self.commit_edit(id);
        // Each at most 44 cells with the longest name shown.
        Ok(match change {
            MethodChange::QueryToBody => format!("Method {name} · query is now a form body"),
            MethodChange::BodyToQuery => format!("Method {name} · form body is now the query"),
            MethodChange::BodyKept => format!("Method {name} · the body is kept"),
            MethodChange::TokenOnly | MethodChange::Unchanged => format!("Method {name}"),
        })
    }
}

/// A refusal in the toast's few words (`Method not changed · …`).
fn refusal(e: MethodError) -> String {
    match e {
        MethodError::NoRequestLine => "no request line".to_owned(),
        MethodError::Empty => "it is empty".to_owned(),
        MethodError::TooLong => format!("at most {MAX_METHOD_LEN} bytes"),
        MethodError::NotAToken => "no spaces or controls".to_owned(),
        MethodError::Http(_) => "the edit failed".to_owned(),
    }
}
