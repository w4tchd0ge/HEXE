//! The app side of the plugin consent dialog (PC6,
//! `docs/ux/plugin-views.md` §13.4, §13.14).
//!
//! [`AppState::plugin_consent_request`] is **the one place** the dialog is
//! built ([`ConsentDialog::new`] is `pub(crate)` and called nowhere else):
//! it is reached only from [`AppRequest::PluginConsent`], which only the
//! Extensions tab's handler of a user's `extensions.enable`,
//! `extensions.load` (on the selected row), `extensions.reload` or
//! `extensions.review_access` sends. Startup autoload, engine notices,
//! plugin events, timers and tutorial steps have no route to it (guard 2,
//! pinned by a test). While the tutorial runs it toasts `asks after the
//! tutorial` instead (guard 3).
//!
//! [`AppRequest::PluginConsent`]: crate::tools::AppRequest::PluginConsent

use super::{AppState, Overlay};
use crate::action::Action;
use crate::consent::{ConsentDialog, Outcome};
use crate::engine::notice::EngineNotice;
use crate::engine::plugin_packages::{ConsentInfo, Decision, PackageFailure};
use crate::engine::plugins::{PluginsFailure, PluginsReply};
use crate::toast::ToastLevel;
use crate::tools::settings::plugin::plugin_toast;

/// `N of M allowed`.
pub(crate) fn allowed(granted: usize, of: usize) -> String {
    format!("{granted} of {of} allowed")
}

impl AppState {
    /// Opens the consent dialog about `info` for a user's enable or review
    /// (§13.4). Refused, with a toast and nothing written: while the
    /// tutorial runs, while another modal owns the screen, below 60×16.
    pub(crate) fn plugin_consent_request(&mut self, info: ConsentInfo) {
        if self.tutorial.running() {
            self.toast(
                plugin_toast(&info.id, "asks after the tutorial"),
                ToastLevel::Info,
            );
            return;
        }
        if self.overlay.is_some() {
            // Not queued past the open modal: the user enables again.
            return;
        }
        let (w, h) = crate::consent::MIN_SIZE;
        if self.screen.is_none_or(|r| r.width < w || r.height < h) {
            self.toast(
                plugin_toast(&info.id, "terminal too small"),
                ToastLevel::Warn,
            );
            return;
        }
        self.overlay = Some(Overlay::Consent(Box::new(ConsentDialog::new(
            info,
            self.now(),
        ))));
        self.dirty = true;
    }

    /// An action while the consent dialog is open.
    pub(crate) fn consent_action(&mut self, action: &Action) {
        let now = self.now();
        let plain = self.theme.glyphs == crate::shell::glyphs::Glyphs::Plain;
        let screen = self.overlay_screen();
        let (armed, fit) = {
            let Some(Overlay::Consent(d)) = &self.overlay else {
                return;
            };
            let fit = screen
                .and_then(|area| crate::ui::consent::layout(d, area, plain))
                .map(|l| l.fit())
                .unwrap_or_default();
            (d.armed(now), fit)
        };
        // A press on a grant button before it is armed is dropped whole:
        // its release fires nothing (`[ Cancel ]` stays live).
        if !armed {
            if let Action::Click(at) | Action::DoubleClick(at) | Action::TripleClick(at) = action {
                let grant = matches!(
                    &at.target,
                    Some(crate::hit::HitTarget::ReleaseButton(a))
                        if matches!(**a, Action::ConsentButton(n) if n != 0)
                );
                if grant {
                    self.drop_press = true;
                }
            }
        }
        let Some(Overlay::Consent(d)) = &mut self.overlay else {
            return;
        };
        let outcome = d.handle(action, now, fit);
        let info = d.info.clone();
        let caps = d.grantable();
        self.dirty = true;
        match outcome {
            Outcome::Open => {}
            Outcome::Cancel => {
                self.overlay = None;
                // A review of a running plugin enables nothing: its access
                // is what it was (QA-2735, §13.10).
                let what = if info.review {
                    "access unchanged"
                } else {
                    "not enabled"
                };
                self.toast(plugin_toast(&info.id, what), ToastLevel::Info);
            }
            Outcome::Without | Outcome::Grant => {
                let Some(engine) = self.engine.clone() else {
                    self.overlay = None;
                    self.toast(
                        plugin_toast(&info.id, "grants not saved · not enabled"),
                        ToastLevel::Error,
                    );
                    return;
                };
                let grant = outcome == Outcome::Grant;
                let request = if info.review {
                    engine
                        .plugins()
                        .grant_more(info.id.clone(), info.hash, caps)
                } else if grant {
                    engine.plugins().enable_package(
                        info.id.clone(),
                        Some(info.hash),
                        Decision::Grant(caps),
                    )
                } else {
                    engine.plugins().enable_package(
                        info.id.clone(),
                        Some(info.hash),
                        Decision::Without,
                    )
                };
                if let Some(Overlay::Consent(d)) = &mut self.overlay {
                    d.waiting = Some(request);
                    d.focus = if grant {
                        crate::consent::Btn::Grant
                    } else {
                        crate::consent::Btn::Without
                    };
                }
            }
        }
    }

    /// When the consent dialog's grant buttons arm, until that frame is
    /// asked for (a timer of [`AppState::next_deadline`]).
    pub(crate) fn consent_armed_at(&self) -> Option<std::time::Instant> {
        match &self.overlay {
            Some(Overlay::Consent(d)) if !d.arm_drawn => Some(d.opened + crate::consent::ARM),
            _ => None,
        }
    }

    /// Redraws the consent dialog once its grant buttons arm.
    pub(crate) fn consent_tick(&mut self, now: std::time::Instant) {
        if let Some(Overlay::Consent(d)) = &mut self.overlay {
            if !d.arm_drawn && d.armed(now) {
                d.arm_drawn = true;
                self.dirty = true;
            }
        }
    }

    /// What a notice asks of the consent dialog and of plugin access:
    /// the answer to the request it waits on (closes it with a toast, or
    /// rebuilds it from changed files), the autoload skips at start (one
    /// Warn toast). True when `notice` was the dialog's answer.
    pub(crate) fn plugin_consent_notice(&mut self, notice: &EngineNotice) -> bool {
        if let EngineNotice::PluginsAutoloadSkipped(ids) = notice {
            let text = match ids.as_slice() {
                [one] => plugin_toast(one, "files changed · autoload off"),
                many => format!("{} plugins changed · autoload off", many.len()),
            };
            self.toast(text, ToastLevel::Warn);
            return false;
        }
        let EngineNotice::Plugins { request, result } = notice else {
            return false;
        };
        let Some(Overlay::Consent(d)) = &mut self.overlay else {
            return false;
        };
        if d.waiting != Some(*request) {
            return false;
        }
        let info = d.info.clone();
        let granted = if d.focus == crate::consent::Btn::Grant {
            d.grantable().len()
        } else {
            0
        };
        match result {
            Ok(PluginsReply::List(_)) => {
                self.overlay = None;
                let what = if info.review {
                    "access granted · reload to use".to_owned()
                } else {
                    // Only what can be granted counts (QA-2733).
                    let of = info.asks.iter().filter(|c| c.available()).count();
                    format!("enabled · {}", allowed(granted, of))
                };
                self.toast(plugin_toast(&info.id, &what), ToastLevel::Info);
            }
            Err(PluginsFailure::Package(f)) => match f.as_ref() {
                PackageFailure::Changed(fresh) => {
                    let mut fresh = (**fresh).clone();
                    fresh.review = info.review;
                    let now = self.now();
                    if let Some(Overlay::Consent(d)) = &mut self.overlay {
                        d.rebuilt(fresh, now);
                    }
                    self.toast(
                        plugin_toast(&info.id, "files changed · review again"),
                        ToastLevel::Warn,
                    );
                }
                other => {
                    self.overlay = None;
                    let other = other.clone();
                    self.plugin_package_failure(other);
                }
            },
            Err(PluginsFailure::Busy(id)) => {
                self.overlay = None;
                self.toast(plugin_toast(id, "busy · still starting"), ToastLevel::Warn);
            }
            Err(PluginsFailure::Other(text)) => {
                self.overlay = None;
                self.toast(format!("Plugins · {text}"), ToastLevel::Warn);
            }
        }
        self.dirty = true;
        true
    }

    /// Says why a directory plugin's enable, grant, revoke or autoload was
    /// not carried out (§13.10).
    pub(crate) fn plugin_package_failure(&mut self, f: PackageFailure) {
        let (id, what, level) = match f {
            PackageFailure::Invalid(id) => (id, "invalid manifest".to_owned(), ToastLevel::Error),
            PackageFailure::GrantsNotSaved(id) => (
                id,
                "grants not saved · not enabled".to_owned(),
                ToastLevel::Error,
            ),
            PackageFailure::Changed(info) => (
                info.id.clone(),
                "files changed · review again".to_owned(),
                ToastLevel::Warn,
            ),
            PackageFailure::NotEnabled(id) => (id, "enable it first".to_owned(), ToastLevel::Warn),
            PackageFailure::ReloadFirst(id) => {
                (id, "reload to review first".to_owned(), ToastLevel::Warn)
            }
            PackageFailure::FilesChanged(id) => (
                id,
                "files changed · enable to review".to_owned(),
                ToastLevel::Warn,
            ),
            PackageFailure::Gone(id) => (id, "folder not found".to_owned(), ToastLevel::Warn),
            PackageFailure::Load(text) => {
                self.toast(
                    crate::ui::ellipsize(&format!("Plugin not loaded · {text}"), 60),
                    ToastLevel::Warn,
                );
                return;
            }
        };
        self.toast(plugin_toast(&id, &what), level);
    }
}
