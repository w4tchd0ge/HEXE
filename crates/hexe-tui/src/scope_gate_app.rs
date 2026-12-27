//! The app's part of manual scope enforcement (SCOPE-MAN, see
//! [`crate::scope_gate`]): the setting as it is in effect (the config's,
//! or off at once after `Turn enforcement off`), its write through the J5
//! queue, and the quick scan's question. A quick scan the operator sends
//! once (or with enforcement off) carries its target as accepted: the
//! engine runs it through the same scope-attached runner with the scope
//! widened by exactly that target for that run.
//!
//! No I/O here: the write is queued on the engine, the scan is spawned
//! there; the dialog only holds the scan it asks about.

use super::AppState;
use crate::config::edit::{EditValue, KeyEdit, SaveError, Saved, SettingsEdit};
use crate::engine::{EngineHandle, RequestId, ScanRequest};
use crate::scope_gate::{self, ScanScope, TURN_OFF_BUTTON};
use crate::toast::ToastLevel;

/// Quick scans waiting on one question: all to the same target (two
/// checks fired in a row, e.g. with an armed recipe), answered together.
#[derive(Debug)]
pub struct PendingScan {
    /// What runs once it is answered, in the order fired.
    pub requests: Vec<ScanRequest>,
}

/// The answer to a quick scan's `<host> is out of scope`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Answer {
    /// `[ Send once ]`.
    Once,
    /// An extra button (`[ Turn enforcement off ]`).
    Extra(u8),
    /// `[ Cancel ]` or Esc: nothing is sent.
    Cancel,
}

impl AppState {
    /// Sets the manual enforcement in effect (and the engine's copy the
    /// tools read).
    pub(crate) fn sync_manual_enforcement(&mut self, on: bool) {
        if self.manual_enforcement != on {
            self.dirty = true;
        }
        self.manual_enforcement = on;
        if let Some(e) = &self.engine {
            e.set_manual_enforcement(on);
        }
    }

    /// `[ Turn enforcement off ]` (any tool's dialog): off at once, then
    /// `[scope] manual_enforcement = false` through the J5 writer; the
    /// reload that follows agrees. A failed write says so (off for this
    /// session only).
    pub(crate) fn turn_scope_enforcement_off(&mut self) {
        self.sync_manual_enforcement(false);
        // No config folder (or no engine to write through): it holds for
        // this session only, and says so like a failed write.
        let target = match (&self.config, &self.engine) {
            (Some(c), Some(e)) if !c.dir.as_os_str().is_empty() => Some((c.dir.clone(), e.clone())),
            _ => None,
        };
        let Some((dir, e)) = target else {
            self.toast(scope_gate::SESSION_ONLY, ToastLevel::Warn);
            return;
        };
        self.toast(scope_gate::TURNED_OFF, ToastLevel::Info);
        let edit = KeyEdit::set(&["scope"], "manual_enforcement", EditValue::Bool(false));
        let mut edit = SettingsEdit::new(edit, None);
        edit.force = true;
        self.scope_write = Some(e.save_settings(dir, edit));
    }

    /// The write's answer: quiet on success (the reload applies it), a
    /// toast when it failed.
    pub(crate) fn scope_enforcement_saved(
        &mut self,
        request: RequestId,
        result: &Result<Saved, SaveError>,
    ) {
        if self.scope_write != Some(request) {
            return;
        }
        self.scope_write = None;
        match result {
            Ok(_) => {
                if let (Some(e), Some(config)) = (&self.engine, &self.config) {
                    e.reload_config(config.dir.clone());
                }
            }
            Err(SaveError::Superseded) => {}
            Err(err) => {
                tracing::warn!(reason = %err.reason(), "[scope] manual_enforcement not saved");
                self.toast(scope_gate::SESSION_ONLY, ToastLevel::Warn);
            }
        }
    }

    /// A quick scan's scope gate: in scope it runs as always; excluded it
    /// is refused; out of scope it runs widened by its target when
    /// enforcement is off, else asks (Cancel the default).
    pub(crate) fn gate_scan(&mut self, engine: &EngineHandle, request: ScanRequest) {
        let scope = engine.scope().get();
        let target = request.spec.target.clone();
        match scope_gate::scan_scope(&scope, &target, request.spec.base.as_ref()) {
            ScanScope::In => self.launch_scan(engine, request),
            ScanScope::Excluded => {
                self.toast(
                    scope_gate::excluded_toast(&target.authority()),
                    ToastLevel::Warn,
                );
            }
            ScanScope::Out if !self.manual_enforcement => {
                self.launch_scan(engine, request.accepting(Some(target)));
            }
            ScanScope::Out => {
                // A question whose dialog is gone (replaced by another
                // overlay) can never be answered: drop what waited on it
                // (nothing was sent) and ask again.
                if self.scope_scan.is_some() && !self.scope_scan_asked() {
                    self.scope_scan = None;
                }
                // A question already open: the same target waits for its
                // answer; another target is refused (one question at once).
                if let Some(p) = self.scope_scan.as_mut() {
                    let same = p
                        .requests
                        .first()
                        .is_some_and(|r| crate::engine::same_service(&r.spec.target, &target));
                    if same {
                        p.requests.push(request);
                    } else {
                        self.toast(
                            "Not scanned · answer the open scope question first",
                            ToastLevel::Warn,
                        );
                    }
                    return;
                }
                let mut d = scope_gate::ask(
                    crate::dialog::Purpose::ScopeScan,
                    &target.authority(),
                    scope_gate::Send::Scan,
                );
                self.arm_dialog(&mut d);
                self.scope_scan = Some(Box::new(PendingScan {
                    requests: vec![request],
                }));
                // An armed recipe's scan fires when its read lands, maybe
                // over another overlay: never replace it, wait for it.
                if self.overlay.is_none() {
                    self.show_dialog(d);
                } else {
                    self.deferred.push(d);
                }
            }
        }
    }

    /// SC4 §5.3: an intrusive check's quick scan asks `Run <check> (changes
    /// server state)?`, Cancel the default. Confirmed, it goes on to the
    /// scope gate like any other scan. One question at a time: another
    /// intrusive scan fired while it is open is refused (nothing is sent).
    pub(crate) fn ask_intrusive_scan(&mut self, request: ScanRequest) {
        let asked = |d: &crate::dialog::Dialog| d.purpose == crate::dialog::Purpose::IntrusiveScan;
        let open = matches!(&self.overlay, Some(super::Overlay::Dialog(d)) if asked(d))
            || self.deferred.iter().any(asked);
        if self.intrusive_scan.is_some() && open {
            self.toast(
                "Not scanned · answer the open question first",
                ToastLevel::Warn,
            );
            return;
        }
        let name = crate::tools::proxy::columns::clean(&request.spec.check_name);
        let mut d = crate::dialog::Dialog::destructive(
            crate::tools::ToolId::Scanner,
            format!("Run {name} (changes server state)?"),
            vec![
                "This check is intrusive: it can change data on the server or lock an account."
                    .to_owned(),
                "Nothing is sent unless you choose Run.".to_owned(),
            ],
            ("runs it", "sends nothing"),
            "Run",
            crate::action::Action::Cancel,
        )
        .sized_to_content();
        d.purpose = crate::dialog::Purpose::IntrusiveScan;
        d.trigger = None;
        d.arm(Vec::new(), None);
        self.intrusive_scan = Some(Box::new(request));
        // An armed recipe's scan fires when its read lands, maybe over
        // another overlay: never replace it, wait for it.
        if self.overlay.is_none() {
            self.show_dialog(d);
        } else {
            self.deferred.push(d);
        }
    }

    /// The intrusive scan question's answer: `Run` hands the scan to the
    /// scope gate; Cancel or Esc sends nothing.
    pub(crate) fn intrusive_scan_answer(&mut self, run: bool) {
        let Some(request) = self.intrusive_scan.take() else {
            return;
        };
        if !run {
            self.toast("Not scanned · nothing was sent", ToastLevel::Info);
            return;
        }
        if let Some(engine) = self.engine.clone() {
            self.gate_scan(&engine, *request);
        }
    }

    /// The quick scan's question is shown or waiting to be shown.
    fn scope_scan_asked(&self) -> bool {
        let asks = |d: &crate::dialog::Dialog| d.purpose == crate::dialog::Purpose::ScopeScan;
        matches!(&self.overlay, Some(super::Overlay::Dialog(d)) if asks(d))
            || self.deferred.iter().any(asks)
    }

    /// The quick scan question's answer.
    pub(crate) fn scope_scan_answer(&mut self, answer: Answer) {
        let Some(pending) = self.scope_scan.take() else {
            return;
        };
        match answer {
            Answer::Cancel => {
                self.toast("Not scanned · nothing was sent", ToastLevel::Info);
            }
            Answer::Extra(n) if n != TURN_OFF_BUTTON => {}
            Answer::Once | Answer::Extra(_) => {
                if let Some(engine) = self.engine.clone() {
                    for request in pending.requests {
                        let target = request.spec.target.clone();
                        self.launch_scan(&engine, request.accepting(Some(target)));
                    }
                }
                // After the scan's own toast: this one says what changed.
                if answer != Answer::Once {
                    self.turn_scope_enforcement_off();
                }
            }
        }
    }
}
