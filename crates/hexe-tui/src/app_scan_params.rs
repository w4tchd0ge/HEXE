//! The scan params form, app side (SC5, `docs/ux/scanner-params.md` §2):
//! opening it for a check that declares parameters, feeding it actions,
//! and firing the scan it hands back through the ordinary path (intrusive
//! confirm, then the scope gate). Nothing is sent by opening or
//! cancelling it. A child of the app module so it reaches the app's
//! private state.

use super::{AppState, Overlay};
use crate::action::Action;
use crate::engine::{EngineHandle, ScanRequest};
use crate::scan_params::{Outcome, ParamsForm};
use crate::toast::ToastLevel;

impl AppState {
    /// Opens the params form for `request` when its check declares
    /// parameters, filled with the values last run this session. `false`
    /// (nothing opened) for a check without parameters.
    pub(crate) fn open_scan_params(&mut self, engine: &EngineHandle, request: ScanRequest) -> bool {
        let remembered = request
            .spec
            .check
            .as_ref()
            .and_then(|c| self.scan_params_memory.get(c.id()))
            .cloned()
            .unwrap_or_default();
        let scope = engine.scope().get();
        let Some(form) = ParamsForm::new(request, &remembered, scope) else {
            return false;
        };
        self.overlay = Some(Overlay::ScanParams(Box::new(form)));
        self.dirty = true;
        true
    }

    /// One action for the open form.
    pub(crate) fn scan_params_action(&mut self, action: &Action) {
        let Some(Overlay::ScanParams(form)) = &mut self.overlay else {
            return;
        };
        let outcome = form.handle(action);
        self.dirty = true;
        match outcome {
            Outcome::Edited | Outcome::Done(_) => {}
            Outcome::Close => self.overlay = None,
            Outcome::Refused(why) => self.toast(why, ToastLevel::Info),
            Outcome::Run(request) => {
                self.overlay = None;
                let Some(engine) = self.engine.clone() else {
                    self.toast("The engine is still starting", ToastLevel::Info);
                    return;
                };
                if let Some(check) = request.spec.check.as_ref() {
                    // §2.5: remembered when it runs (a secret never is).
                    let mut kept = hexe_core::scanner::CheckParams::new();
                    for (name, value) in request.spec.params.iter() {
                        let secret = check.params().iter().any(|p| p.name == name && p.secret);
                        if !secret {
                            kept.set(name, value.to_vec());
                        }
                    }
                    self.scan_params_memory.insert(check.id().to_owned(), kept);
                }
                self.fire_scan_request(&engine, *request);
            }
        }
    }

    /// `scanner.params_forget`: forgets the remembered scan parameters.
    pub(crate) fn forget_scan_params(&mut self) {
        let n = self.scan_params_memory.len();
        self.scan_params_memory.clear();
        let text = if n == 0 {
            "No remembered scan parameters".to_owned()
        } else {
            format!("Forgot the remembered parameters of {n} check(s)")
        };
        self.toast(text, ToastLevel::Info);
    }
}
