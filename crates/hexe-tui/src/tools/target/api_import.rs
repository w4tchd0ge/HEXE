//! The steps of "Import API description…" (OPENAPI): read (a file or a
//! response, off the UI thread), ask for the address ([`super::api_form`]),
//! file, show. Nothing here sends a request or changes the scope.

use super::api_form::{operations, ApiForm, FormOutcome};
use super::{svc_text, Modal, Target, TargetApi, SURF_TREE};
use crate::action::Action;
use crate::engine::assets::AssetsReply;
use crate::engine::RequestId;
use crate::toast::ToastLevel;
use crate::tools::proxy::columns;
use crate::tools::ToolCx;
use hexe_core::assets::ApiOutcome;
use hexe_core::history::HistoryId;

/// What was asked of the engine.
#[derive(Debug, Default)]
pub(super) struct Asked {
    /// The response being read (a file's is the prompt's own).
    reading: Option<RequestId>,
    /// The import being filed.
    filing: Option<RequestId>,
}

impl Target {
    /// Reads the API description in the response of row `id`.
    pub(super) fn read_api_response(
        &mut self,
        id: HistoryId,
        api: Option<&dyn TargetApi>,
        cx: &mut ToolCx,
    ) {
        match api {
            Some(a) => self.api_import.reading = Some(a.assets_read_api_response(id)),
            None => cx.toast("The engine is still starting · try again", ToastLevel::Info),
        }
    }

    /// An `Assets` reply to a read or an import; false when it is not one.
    pub(super) fn on_api(
        &mut self,
        request: RequestId,
        result: &Result<AssetsReply, String>,
        api: Option<&dyn TargetApi>,
        cx: &mut ToolCx,
    ) -> bool {
        let prompt = match self.modal.as_mut() {
            Some(Modal::Path(p)) if p.waiting == Some(request) => Some(p),
            _ => None,
        };
        let from_row = self.api_import.reading == Some(request);
        if from_row {
            self.api_import.reading = None;
        }
        match result {
            Ok(AssetsReply::ApiRead(source)) => {
                // Esc closed the prompt meanwhile, or another form is open.
                if prompt.is_some() || (from_row && self.modal.is_none()) {
                    let scope = api.map(|a| a.scope_view());
                    let form = ApiForm::new((**source).clone(), scope);
                    self.modal = Some(Modal::Api(Box::new(form)));
                }
                true
            }
            Ok(AssetsReply::ApiImported(o)) => {
                self.api_import.filing = None;
                cx.toast(imported(o), ToastLevel::Success);
                self.reread_map(api);
                true
            }
            Err(e) if from_row || self.api_import.filing == Some(request) => {
                self.api_import.filing = None;
                cx.toast(svc_text::refused_toast(e), ToastLevel::Error);
                true
            }
            Err(e) => match prompt.filter(|p| p.kind == super::PathKind::Api) {
                Some(p) => {
                    p.waiting = None;
                    p.error = Some(svc_text::refused_line(e));
                    true
                }
                None => false,
            },
            _ => false,
        }
    }

    /// A key or click while the form is open.
    pub(super) fn api_form_action(
        &mut self,
        action: &Action,
        api: Option<&dyn TargetApi>,
        cx: &mut ToolCx,
    ) {
        let Some(Modal::Api(form)) = self.modal.as_mut() else {
            return;
        };
        match form.handle(action) {
            FormOutcome::Open => {}
            FormOutcome::Cancel => self.modal = None,
            FormOutcome::Import(ask) => {
                let Some(api) = api else {
                    cx.toast("Not imported · no project is open", ToastLevel::Warn);
                    return;
                };
                self.api_import.filing = Some(api.assets_import_api(*ask));
                self.modal = None;
                // The Map shows them: its rows are what comes next.
                self.surface_panes.set_focus(SURF_TREE);
            }
        }
    }
}

/// `42 operations on the Map · 3 new, 39 known`, in at most 44 cells.
fn imported(o: &ApiOutcome) -> String {
    let known = o.updated + o.unchanged;
    let head = operations(o.new + known);
    let left = o.invalid + o.capped;
    let text = if left > 0 {
        format!("{head} on the Map · {left} left out")
    } else if known == 0 {
        format!("{head} on the Map · not seen yet")
    } else if o.new == 0 && o.updated == 0 {
        format!("{head} · all known already")
    } else {
        format!("{head} · {} new, {} changed", o.new, o.updated)
    };
    columns::fit(&text, 44)
}
