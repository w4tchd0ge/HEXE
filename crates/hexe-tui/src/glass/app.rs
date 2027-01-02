//! Hexglass, app side (BX3, `docs/ux/hexglass.md` §2, §3.4): a child of
//! `app`, so it reaches the app's private state.
//!
//! - **`hexe.go`** ([`AppState::browser_go`]): the browser asks to move the
//!   TUI. Refused with `busy` while anything `Esc` would close first is open
//!   (a dialog, an overlay, a menu, a prompt, a lens's own modal), so nothing
//!   moves under a question; else the lens opens with its tabs, cursor and
//!   view kept, plus the page's host (Traffic adds a `host:` filter term,
//!   Map selects the host's entity, never creating one). A toast says where
//!   the jump came from; the first one brings the live tip.
//! - **The menu's data** ([`AppState::glass_sync`]): once a second, the
//!   letters, keys, theme tokens and lens counts go to the engine for
//!   `status.menu` when they changed, and a `[browser]` change while the
//!   browser runs is said once (it applies at the next launch).
//! - **`glass.*` actions** ([`AppState::glass_not_here`]): run in the TUI,
//!   they say where their key works.
//! - **`intercept.set`** ([`AppState::browser_intercept`], BX4): the same
//!   app path as `Ctrl+T` (the Proxy tool toggles, so edited held messages
//!   go out with their edits), refused `busy` under the same rule as a
//!   jump; the reply names how many held requests went out.
//! - **`scope.add_host`** ([`AppState::browser_scope`], BX4): Target asks
//!   the operator (always; undoable), refused `busy` under the same rule.
//! - **Send to HEXE** ([`AppState::browser_send`], BX5): `traffic.show`
//!   selects the row in Traffic; `recast.open` / `ritual.open` open a
//!   preloaded tab that names where it came from and **never sends**
//!   (rule 9); refused `busy` under the same rule.
//! - **Capture state** (BX6): a recorded capture is toasted
//!   ([`AppState::browser_captured`]; the Map reads its extras again on the
//!   same notice); `credential.offer` opens Target › Credentials' add form
//!   prefilled ([`AppState::browser_credential`]), refused `busy` under the
//!   same rule. Nothing is saved until the operator saves the form.
//! - **Logins, Replay as and tags** (BX9): `replay.open` opens the Replay-as
//!   view on the row and **never sends**, `busy` also while a replay runs;
//!   what `identity.save` and `tag.add` kept is toasted
//!   ([`AppState::browser_kept`]).

use super::*;
use crate::engine::bridge::{
    BridgeMenu, Captured, CredAnswer, CredAsk, GoAnswer, GoRequest, GoTo, InterceptAnswer,
    InterceptAsk, ScopeAnswer, ScopeAsk, SendAnswer, SendAsk, SendTool, SendWhat,
};
use crate::shell::lens::Lens;

/// How often the menu's data is compared and sent.
const MENU_EVERY: std::time::Duration = std::time::Duration::from_secs(1);

/// The toast when the Chrome shortcuts change while the browser runs.
pub const SHORTCUT_CHANGED: &str =
    "Browser shortcut changed · applies the next time HEXE's browser opens";

/// What the app keeps about Hexglass between frames.
#[derive(Debug, Default)]
pub struct GlassState {
    /// The menu data last sent to the engine.
    sent: Option<BridgeMenu>,
    /// When it is next compared.
    next: Option<Instant>,
    /// The first jump of this run offered its tip (once a run; the tip's
    /// own count and `Don't show again` hold across runs).
    tipped: bool,
}

impl AppState {
    /// True while a jump from the browser must wait: something `Esc` would
    /// close first is open (§2.3).
    pub(crate) fn browser_go_blocked(&self) -> bool {
        use crate::keymap::Context;
        self.live_covered()
            || self.scry.is_some()
            || self.mode.is_some()
            || self.tool_chain().iter().any(|c| {
                matches!(
                    c,
                    Context::TextInput | Context::Insertion | Context::MarkRows | Context::Resize
                )
            })
    }

    /// `hexe.go` from HEXE's browser (§2): move, toast, tip, answer.
    pub(crate) fn browser_go(&mut self, go: &GoRequest) {
        if go.reply.is_closed() {
            // The browser already said "HEXE did not answer": moving now
            // would surprise the user mid-task.
            tracing::info!(to = go.to.as_str(), "Hexglass: a late jump was dropped");
            return;
        }
        if self.browser_go_blocked() {
            tracing::info!(
                to = go.to.as_str(),
                "Hexglass: a jump waited on a dialog: busy"
            );
            go.reply.send(GoAnswer::Busy);
            return;
        }
        let host = go.host.as_deref();
        let place = go.to.title();
        match go.to {
            GoTo::Traffic => {
                self.go_lens_kept(Lens::Traffic);
                if let Some(h) = host {
                    self.run_requests(vec![AppRequest::TrafficHost(h.to_owned())], 0);
                }
                self.toast(crate::glass::jump_toast(place, host, ""), ToastLevel::Info);
            }
            GoTo::Map => match host {
                // The toast first: a host the Map does not have replaces it
                // with `… not mapped yet` (Target says so when it looks).
                Some(h) => {
                    self.toast(crate::glass::jump_toast(place, host, ""), ToastLevel::Info);
                    self.run_requests(vec![AppRequest::MapHost(h.to_owned())], 0);
                }
                None => self.jump_to(Lens::Map, place),
            },
            GoTo::Held => self.jump_to(Lens::Held, place),
            GoTo::Findings => self.jump_to(Lens::Findings, place),
            GoTo::Signals => self.jump_to(Lens::Signals, place),
            GoTo::Jobs => self.jump_to(Lens::Jobs, place),
            GoTo::Apprentice => self.jump_to(Lens::Apprentice, place),
            GoTo::Settings => {
                if let Some(a) = Action::from_id("settings.show") {
                    self.apply(a);
                }
                self.toast(crate::glass::jump_toast(place, None, ""), ToastLevel::Info);
            }
        }
        tracing::info!(to = go.to.as_str(), "Hexglass: jumped from the browser");
        // A jump is the user's own act, in the browser.
        self.tutorial.user_acted = true;
        if !self.glass.tipped {
            self.glass.tipped = true;
            self.offer_tip(crate::tutorial::model::Moment::BrowserJump);
        }
        self.dirty = true;
        go.reply.send(GoAnswer::Moved(place));
    }

    /// `intercept.set` from HEXE's browser (BX4): HEXE's one switch through
    /// the `Ctrl+T` path; a toast says the browser did it.
    pub(crate) fn browser_intercept(&mut self, ask: &InterceptAsk) {
        if ask.reply.is_closed() {
            tracing::info!(on = ask.on, "Hexglass: a late intercept change was dropped");
            return;
        }
        if self.browser_go_blocked() {
            tracing::info!(on = ask.on, "Hexglass: intercept waited on a dialog: busy");
            ask.reply.send(InterceptAnswer::Busy);
            return;
        }
        let Some(engine) = self.engine.clone() else {
            ask.reply.send(InterceptAnswer::Busy);
            return;
        };
        let was = engine.intercept().is_enabled();
        if was == ask.on {
            ask.reply.send(InterceptAnswer::Done {
                on: was,
                forwarded: 0,
            });
            return;
        }
        let held = engine.intercept().pending().len();
        let before = self.toast.as_ref().map(|t| (t.text.clone(), t.expires));
        self.apply(Action::ToggleIntercept);
        let on = engine.intercept().is_enabled();
        let forwarded = if was && !on { held } else { 0 };
        // The Proxy tool names what turning off sent (and any edits); when
        // it said nothing, say where the change came from.
        if self.toast.as_ref().map(|t| (t.text.clone(), t.expires)) == before {
            let text = if on {
                "From the browser · Intercept on"
            } else {
                "From the browser · Intercept off"
            };
            self.toast(text, ToastLevel::Info);
        }
        self.dirty = true;
        ask.reply.send(InterceptAnswer::Done { on, forwarded });
    }

    /// `scope.add_host` from HEXE's browser (BX4): Target asks the operator.
    pub(crate) fn browser_scope(&mut self, ask: &ScopeAsk) {
        if ask.reply.is_closed() {
            tracing::info!("Hexglass: a late scope question was dropped");
            return;
        }
        if self.browser_go_blocked() {
            tracing::info!("Hexglass: a scope question waited on a dialog: busy");
            ask.reply.send(ScopeAnswer::Busy);
            return;
        }
        self.run_requests(
            vec![AppRequest::IncludeHostFromBrowser(Box::new(ask.clone()))],
            0,
        );
        self.dirty = true;
    }

    /// A page, link or form from HEXE's browser (BX5): Traffic selects the
    /// row; Recast and Ritual open a preloaded tab (the tool's own toast
    /// says `from the browser · not sent`). Nothing is sent.
    pub(crate) fn browser_send(&mut self, ask: &SendAsk) {
        if ask.reply.is_closed() {
            tracing::info!("Hexglass: a late send was dropped");
            return;
        }
        if self.browser_go_blocked() {
            tracing::info!("Hexglass: a send waited on a dialog: busy");
            ask.reply.send(SendAnswer::Busy);
            return;
        }
        // The view keeps what it has under way: a run, or a new identity's
        // form (BX9).
        let under_way = |m: &dyn crate::tools::Modal| m.modal_open() || !m.held().is_empty();
        let replay = self.tools.get(ToolId::Replay.index());
        if matches!(ask.what, SendWhat::Replay(_))
            && replay.and_then(|t| t.modal()).is_some_and(under_way)
        {
            tracing::info!("Hexglass: Replay as has something under way: busy");
            ask.reply.send(SendAnswer::Busy);
            return;
        }
        let place = match &ask.what {
            SendWhat::Replay(id) => {
                self.run_requests(
                    vec![AppRequest::ReplayAs {
                        source: Box::new(crate::engine::replay::ReplaySource::Row(*id)),
                        identity: false,
                        from: Some("HEXE's browser".to_owned()),
                    }],
                    0,
                );
                self.toast(
                    format!("From the browser · Replay as › {id} · not sent"),
                    ToastLevel::Info,
                );
                "Replay as"
            }
            SendWhat::Traffic(id) => {
                self.run_requests(
                    vec![AppRequest::ShowInTraffic {
                        id: *id,
                        filter: None,
                        mark: None,
                    }],
                    0,
                );
                self.toast(
                    format!("From the browser · Traffic › {id}"),
                    ToastLevel::Info,
                );
                "Traffic"
            }
            SendWhat::Open { tool, prepared } => {
                let tab = match tool {
                    SendTool::Recast => ToolId::Recast.tab(),
                    SendTool::Ritual => ToolId::Ritual.tab(),
                };
                self.select_tool(tab);
                self.run_requests(
                    vec![AppRequest::SendFromBrowser {
                        tool: *tool,
                        prepared: prepared.clone(),
                    }],
                    0,
                );
                tool.title()
            }
        };
        tracing::info!(
            place,
            "Hexglass: the browser sent HEXE a request (not sent on)"
        );
        self.tutorial.user_acted = true;
        self.dirty = true;
        ask.reply.send(SendAnswer::Opened(place));
    }

    /// A capture HEXE recorded (BX6): the toast says what (the Map follows
    /// the same notice in Target). Nothing moves.
    pub(crate) fn browser_captured(&mut self, c: &Captured) {
        self.toast(
            crate::glass::capture_toast(&c.host, &c.recorded),
            ToastLevel::Info,
        );
        self.dirty = true;
    }

    /// A login or tags HEXE kept for the browser (BX9). Nothing moves.
    pub(crate) fn browser_kept(&mut self, kept: &crate::engine::bridge::Kept) {
        self.toast(crate::glass::kept_toast(kept), ToastLevel::Info);
        self.dirty = true;
    }

    /// New canary sightings from HEXE's browser (BX7): one toast per burst,
    /// with its count; the sightings themselves are Signals › canary's
    /// `browser DOM` view.
    pub(crate) fn canary_sighted(&mut self, s: &crate::engine::bridge::Sighted) {
        self.toast(
            crate::glass::sighted_toast(s.sink, &s.host, s.count),
            ToastLevel::Info,
        );
        self.dirty = true;
    }

    /// `credential.offer` from HEXE's browser (BX6): Target › Credentials
    /// opens its add form prefilled; the operator saves it, or `Esc`
    /// drops it with the secret.
    pub(crate) fn browser_credential(&mut self, ask: &CredAsk) {
        if ask.reply.is_closed() {
            tracing::info!("Hexglass: a late credential offer was dropped");
            return;
        }
        if self.browser_go_blocked() {
            tracing::info!("Hexglass: a credential offer waited on a dialog: busy");
            ask.reply.send(CredAnswer::Busy);
            return;
        }
        self.run_requests(
            vec![AppRequest::CredentialFromBrowser(Box::new(ask.clone()))],
            0,
        );
        self.tutorial.user_acted = true;
        self.dirty = true;
    }

    /// Goes to `lens` and toasts the jump.
    fn jump_to(&mut self, lens: Lens, place: &str) {
        self.go_lens_kept(lens);
        self.toast(crate::glass::jump_toast(place, None, ""), ToastLevel::Info);
    }

    /// Goes to `lens` keeping its tabs, cursor and view: nothing happens when
    /// it is already shown (a re-select would return it to its top).
    fn go_lens_kept(&mut self, lens: Lens) {
        if self.lens_shown() != Some(lens) {
            self.apply(lens.go_action());
        }
    }

    /// A `glass.*` action run in the TUI: where its key works (§3.3).
    pub(crate) fn glass_not_here(&mut self) {
        let menu = Action::Glass(crate::glass::GlassCmd::Shortcut(
            crate::glass::Shortcut::Menu,
        ));
        let labels = self.labeler();
        let key = self
            .keymap
            .declared(crate::keymap::Context::Browser, &menu)
            .first()
            .map(|c| labels.full(c));
        self.toast(crate::glass::not_here(key.as_deref()), ToastLevel::Info);
    }

    /// Sends the menu's data to the engine when it changed (at most once a
    /// second), and says once when a `[browser]` change waits for the next
    /// launch.
    pub(crate) fn glass_sync(&mut self, now: Instant) {
        if self.glass.next.is_some_and(|t| now < t) {
            return;
        }
        self.glass.next = Some(now + MENU_EVERY);
        let Some(engine) = self.engine.clone() else {
            return;
        };
        let menu = self.glass_menu();
        if self.glass.sent.as_ref() == Some(&menu) {
            return;
        }
        if engine.bridge_menu(menu.clone()) {
            self.toast(SHORTCUT_CHANGED, ToastLevel::Info);
        }
        self.glass.sent = Some(menu);
    }

    /// The menu's data from state: keys, letters, theme, counts.
    pub(crate) fn glass_menu(&self) -> BridgeMenu {
        let count = |l: Lens| {
            self.lens_count(l)
                .map_or(serde_json::Value::Null, serde_json::Value::from)
        };
        let counts = serde_json::json!({
            "held": count(Lens::Held),
            "findings": count(Lens::Findings),
            "signals": count(Lens::Signals),
            "jobs": count(Lens::Jobs),
            "apprentice": count(Lens::Apprentice),
        });
        BridgeMenu {
            shortcuts: crate::glass::shortcuts(&self.keymap),
            body: crate::glass::menu_body(&self.keymap, &self.theme, counts),
        }
    }
}
