//! The "port in use" dialog, app side (playtest C1, spec
//! `docs/ux/proxy-port.md`): opening it when the engine says the proxy's
//! port is held by other software, queued behind whatever is on screen
//! (the first-start steps, the project picker, a tutorial); starting the
//! proxy on the chosen port; and saving the address as `[proxy] listen`
//! once the proxy listens on it. A child of the app module so it reaches
//! the app's private state.
//!
//! Nothing here binds a socket or touches the disk: the port is tried by
//! `EngineHandle::restart_proxy_on` and saved through the settings write
//! queue, both off the UI thread.

use std::net::SocketAddr;

use super::{AppState, Overlay};
use crate::action::Action;
use crate::engine::{ListenerState, RequestId};
use crate::port_prompt::{Outcome, PortPrompt};
use crate::toast::ToastLevel;

/// Toast for `proxy.choose_port` when no port is known to be taken.
pub(crate) const NOT_BLOCKED: &str = "The proxy's port is not in use by other software";

/// The engine's news that the proxy's port is taken.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct PortBlocked {
    /// The address the proxy could not listen on.
    pub addr: SocketAddr,
    /// The next free port the engine found.
    pub free: Option<u16>,
    /// The dialog was shown for it (it opens once per failed start).
    pub asked: bool,
}

impl AppState {
    /// The engine could not bind `addr` because it is in use; `free` is
    /// the next free port it found. An open dialog that asked for this
    /// port says so inline; else the dialog is due.
    pub(crate) fn port_in_use(&mut self, addr: SocketAddr, free: Option<u16>) {
        if let Some(Overlay::PortInUse(p)) = &mut self.overlay {
            p.in_use(addr, free);
            self.dirty = true;
            return;
        }
        // The example project never asks (it falls back to a free port).
        if self.example.is_some() {
            return;
        }
        self.port_blocked = Some(PortBlocked {
            addr,
            free,
            asked: false,
        });
        self.open_port_prompt_if_due();
    }

    /// Opens the dialog when one is due and nothing else is on screen:
    /// never over the first-start steps, another overlay or a running
    /// tutorial (it waits behind them).
    pub(crate) fn open_port_prompt_if_due(&mut self) {
        let Some(blocked) = self.port_blocked.filter(|b| !b.asked) else {
            return;
        };
        if self.overlay.is_some()
            || self.example.is_some()
            || self.tutorial.running()
            || self.tutorial.first_start
            || self.tutorial.resume_walk.is_some()
        {
            return;
        }
        let can_save = self
            .config
            .as_ref()
            .is_some_and(|c| !c.dir.as_os_str().is_empty());
        self.port_blocked = Some(PortBlocked {
            asked: true,
            ..blocked
        });
        self.overlay = Some(Overlay::PortInUse(PortPrompt::new(
            blocked.addr,
            blocked.free,
            can_save,
        )));
        self.dirty = true;
    }

    /// `proxy.choose_port`: the dialog again, while the port is taken.
    pub(crate) fn reopen_port_prompt(&mut self) {
        match self.port_blocked {
            Some(b) => {
                self.port_blocked = Some(PortBlocked { asked: false, ..b });
                self.open_port_prompt_if_due();
            }
            None => self.toast(NOT_BLOCKED, ToastLevel::Info),
        }
    }

    /// The listener changed state: a running proxy ends the matter (the
    /// dialog closes and, when asked, the address is saved); a try that
    /// failed for another reason is said in the dialog.
    pub(crate) fn port_listener_changed(&mut self, state: &ListenerState) {
        match state {
            ListenerState::Starting(_) => {}
            ListenerState::Running(addr) => {
                self.port_blocked = None;
                if let Some(Overlay::PortInUse(p)) = &self.overlay {
                    let save = p.save && p.can_save && p.trying == Some(addr.port());
                    self.overlay = None;
                    self.dirty = true;
                    if save {
                        self.write_proxy_listen(*addr);
                    }
                }
            }
            ListenerState::Stopped { reason, .. } => {
                if let Some(Overlay::PortInUse(p)) = &mut self.overlay {
                    if p.failed_with(reason) {
                        self.dirty = true;
                    }
                }
            }
        }
    }

    /// One action for the open dialog.
    pub(crate) fn port_prompt_action(&mut self, action: &Action) {
        let Some(Overlay::PortInUse(p)) = &mut self.overlay else {
            return;
        };
        let outcome = p.handle(action);
        self.dirty = true;
        match outcome {
            Outcome::Open => {}
            Outcome::Keep => self.overlay = None,
            Outcome::Try(addr) => match &self.engine {
                Some(engine) => engine.restart_proxy_on(Some(addr)),
                None => {
                    if let Some(Overlay::PortInUse(p)) = &mut self.overlay {
                        p.failed_with("the engine is still starting");
                    }
                }
            },
            Outcome::Run(run) => {
                self.overlay = None;
                self.apply(run);
            }
        }
    }

    /// Writes `[proxy] listen = "<addr>"` through the settings write
    /// queue (comments kept, dry-run through the loader, off the UI
    /// thread).
    fn write_proxy_listen(&mut self, addr: SocketAddr) {
        let (Some(config), Some(engine)) = (&self.config, &self.engine) else {
            return;
        };
        if config.dir.as_os_str().is_empty() {
            return;
        }
        let edit = crate::config::edit::KeyEdit::set(
            &["proxy"],
            "listen",
            crate::config::edit::EditValue::Str(addr.to_string()),
        );
        let mut edit = crate::config::edit::SettingsEdit::new(edit, None);
        // Whatever the file holds there becomes the address in use.
        edit.force = true;
        self.port_write = Some((engine.save_settings(config.dir.clone(), edit), addr));
    }

    /// The answer to [`Self::write_proxy_listen`].
    pub(crate) fn port_saved(
        &mut self,
        request: RequestId,
        result: &Result<crate::config::edit::Saved, crate::config::edit::SaveError>,
    ) {
        let Some((sent, addr)) = self.port_write else {
            return;
        };
        if sent != request {
            return;
        }
        self.port_write = None;
        match result {
            Ok(_) => {
                if let (Some(e), Some(config)) = (&self.engine, &self.config) {
                    e.reload_config(config.dir.clone());
                }
                self.toast(
                    format!("Saved [proxy] listen = {addr}"),
                    ToastLevel::Success,
                );
            }
            Err(crate::config::edit::SaveError::Superseded) => {}
            Err(err) => {
                tracing::warn!(reason = %err.reason(), "[proxy] listen not saved");
                self.toast(
                    crate::ui::ellipsize(&format!("Port not saved · {}", err.reason()), 60),
                    ToastLevel::Error,
                );
            }
        }
    }
}

#[cfg(test)]
#[path = "port_prompt_app_tests.rs"]
mod tests;
