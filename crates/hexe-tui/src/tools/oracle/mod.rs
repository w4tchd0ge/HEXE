//! HEXE's Oracle client as the UI keeps it (K5–K7, `docs/ux/oracle.md`):
//! what `[oracle]` says, the client's health, copying payloads, the poll and
//! the two dialogs (the privacy notice, a new client). The view that shows
//! what came back is Signals ([`super::signals`], `docs/ux/signals.md`),
//! which holds one [`Oracle`].
//!
//! # Hostile content
//!
//! Interaction text is server-controlled: every string drawn in a cell goes
//! through [`text::clean`], the viewer escapes bytes itself, and toasts
//! carry only counts, kinds and local names (`oracle.md` §9).
//!
//! # Engine
//!
//! Through [`OracleApi`] ([`EngineHandle`](crate::engine::EngineHandle) in
//! the app, a fake in tests).

pub mod actions;
mod api;
mod render;
pub mod text;

#[cfg(test)]
pub(crate) mod tests;

use std::time::{Instant, SystemTime};

use hexe_core::http::HttpMessage;
use hexe_core::net::{Scheme, Target};
use hexe_core::oast::{HttpProtocol, InteractionKind, OastError, StoredInteraction};

pub use self::api::OracleApi;
pub(crate) use self::render::status_crumb;
use super::{AppRequest, ToolCx, ToolId};
use crate::config::OracleConfig;
use crate::dialog::{Dialog, DialogId, Questions};
use crate::editor::EditorOptions;
use crate::engine::notice::OastAsk;
use crate::engine::{EngineNotice, OastAnswer, OastHealth};
use crate::toast::ToastLevel;
use crate::ui::roles::message::{Kind, Pane};

/// Longest custom data.
pub const MAX_CUSTOM: usize = 16;
/// Longest note typed in the field.
pub const MAX_NOTE: usize = 200;

/// Input discarded after the privacy notice appears (§12.2 R1).
pub const CONSENT_GRACE: std::time::Duration = std::time::Duration::from_secs(1);

/// Quiet time after a hit toast before the next one (§11 rule 2).
pub const HIT_TOAST_QUIET: std::time::Duration = std::time::Duration::from_secs(60);

/// Coalesces the hit toasts shown outside the Oracle tool
/// (`oracle.md` §11): while one shows, new hits update its count in
/// place without restarting its timer; after it, at most one per
/// [`HIT_TOAST_QUIET`]. The app keeps the indicator count either way.
#[derive(Debug, Clone, Default)]
pub struct HitToasts {
    count: u64,
    text: Option<String>,
    quiet_until: Option<Instant>,
}

impl HitToasts {
    /// Whether `toast` (the status bar's text) is the last hit toast.
    pub fn is_showing(&self, toast: &str) -> bool {
        self.text.as_deref() == Some(toast)
    }

    /// `n` hits at `now`; `showing` says whether the hit toast is still on
    /// screen. Returns the count to show and whether it is a new toast, or
    /// `None` while quiet.
    pub fn hit(&mut self, now: Instant, showing: bool, n: u64) -> Option<(u64, bool)> {
        if showing {
            self.count = self.count.saturating_add(n);
            return Some((self.count, false));
        }
        if self.quiet_until.is_some_and(|q| now < q) {
            return None;
        }
        self.count = n;
        self.quiet_until = Some(now + ToastLevel::Info.duration() + HIT_TOAST_QUIET);
        Some((n, true))
    }

    /// Records the text shown for the current count.
    pub fn shown(&mut self, text: String) {
        self.text = Some(text);
    }
}

/// `[oracle]` as read at startup (it applies at startup only).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Setup {
    /// A backend is configured.
    pub configured: bool,
    /// The configured server URL, as written.
    pub server_url: String,
    /// The server as the header names it (cleaned).
    pub server: String,
    /// Seconds between polls.
    pub poll_secs: u64,
    /// `server_url` is plain http to another machine.
    pub plain_http: bool,
    /// `accept_invalid_certs` is on.
    pub no_cert_check: bool,
}

impl Setup {
    /// The setup `[oracle]` describes.
    pub fn from_config(c: &OracleConfig) -> Self {
        let configured = !c.backend.is_off();
        // The URL and cert settings are the built-in backends' only.
        let builtin = c.backend.plugin().is_none();
        let url = c.server_url.clone().unwrap_or_default();
        Self {
            configured,
            // A plugin provider is named by its plugin (PC7): the server
            // is the provider's business.
            server: match c.backend.plugin() {
                Some((plugin, _)) => format!("◇ {plugin}"),
                None => text::server_host(&url),
            },
            plain_http: configured && builtin && text::plain_http_remote(&url),
            no_cert_check: configured && builtin && c.accept_invalid_certs,
            server_url: url,
            poll_secs: c.poll_interval_secs,
        }
    }

    /// The startup warning (§12.1): the toast and one log line per
    /// insecure setting.
    pub fn warning(&self) -> Option<(&'static str, Vec<&'static str>)> {
        let mut log = Vec::new();
        if self.plain_http {
            log.push(text::LOG_PLAIN_HTTP);
        }
        if self.no_cert_check {
            log.push(text::LOG_NO_CERT_CHECK);
        }
        let toast = match (self.plain_http, self.no_cert_check) {
            (true, true) => text::INSECURE_BOTH,
            (true, false) => text::INSECURE_HTTP,
            (false, true) => text::INSECURE_TLS,
            (false, false) => return None,
        };
        Some((toast, log))
    }
}

/// What one of this tool's dialogs asks.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Pending {
    /// Oracle question number so-and-so ([`EngineNotice::OastConsent`]).
    Ask(u64, OastAsk),
    /// "Use the old one?" after the identity question of this number.
    KeepIdentity(u64),
    /// Start a new client.
    NewClient,
}

/// The Oracle client's side of the Signals view.
#[derive(Debug)]
pub struct Oracle {
    /// `[oracle]` from startup.
    pub setup: Setup,
    /// Health as the engine reports it.
    pub health: OastHealth,
    /// "Keep it off" was chosen for this session.
    pub declined: bool,
    /// The last successful poll of this run.
    pub last_ok: Option<SystemTime>,
    /// A requested poll has not reported yet.
    pub polling: bool,
    /// Dialogs this tool asked for and not had answered, by dialog id (a
    /// deferred privacy notice can queue behind an open New-client
    /// dialog; each answer names its own dialog).
    pending: Questions<Pending>,
    /// Whether the engine waits for an answer ([`OastAsk`]).
    pub asking: bool,
    /// What the engine asked last: after a no, why Oracle is off.
    pub last_ask: Option<OastAsk>,
}

impl Default for Oracle {
    fn default() -> Self {
        Self {
            setup: Setup::default(),
            health: OastHealth::Off,
            declined: false,
            last_ok: None,
            polling: false,
            pending: Questions::default(),
            asking: false,
            last_ask: None,
        }
    }
}

impl Oracle {
    /// A tool for `setup` (health `Starting` when a backend is configured).
    pub fn with_setup(setup: Setup) -> Self {
        Self {
            health: if setup.configured {
                OastHealth::Starting
            } else {
                OastHealth::Off
            },
            setup,
            ..Self::default()
        }
    }

    /// True while the Off pane is shown.
    pub fn is_off(&self) -> bool {
        self.health == OastHealth::Off
    }

    /// True while Oracle is off because a question was answered with a no:
    /// [`Self::ask_again`] asks it again.
    pub fn kept_off(&self) -> bool {
        self.is_off() && self.declined
    }

    /// The toast for an Oracle action while it is off.
    pub(crate) fn off_text(&self) -> &'static str {
        if self.declined {
            text::KEPT_OFF
        } else {
            crate::engine::OAST_OFF
        }
    }

    /// Asks again what was answered with a no, or says why there is
    /// nothing to ask.
    pub fn ask_again(&self, api: Option<&dyn OracleApi>, cx: &mut ToolCx) {
        match (&self.health, api) {
            (OastHealth::Off, Some(api)) if self.declined => api.ask_again(),
            (OastHealth::Off, _) => cx.toast(self.off_text(), ToastLevel::Warn),
            (OastHealth::Ok | OastHealth::Unreachable { .. }, _) => {
                cx.toast(text::NOTHING_TO_ASK, ToastLevel::Info);
            }
            (OastHealth::Stopped { .. }, _) => {
                cx.toast("Oracle stopped · see header", ToastLevel::Info);
            }
            (OastHealth::Starting, _) => cx.toast(text::STARTING, ToastLevel::Info),
        }
    }

    /// Makes a payload (with `custom` data) and copies it; the app toasts
    /// `Copied <what>` (E2), then `toast` replaces that if given (the
    /// read-only fall-through says why it copied).
    pub fn copy_new(
        &mut self,
        custom: Option<&str>,
        url: bool,
        what: &'static str,
        toast: Option<&'static str>,
        api: Option<&dyn OracleApi>,
        cx: &mut ToolCx,
    ) {
        let note = if url { "Copied as URL" } else { "Copied" };
        let result = match api {
            Some(api) if !self.is_off() => api.generate(custom, Some(note.to_owned())),
            Some(_) => Err(OastError::Disabled),
            None if self.is_off() => Err(OastError::Disabled),
            None => Err(OastError::Unreachable("no engine".into())),
        };
        match result {
            Ok(p) => {
                let shown = if url {
                    format!("http://{p}")
                } else {
                    p.to_string()
                };
                cx.request(AppRequest::Copy { text: shown, what });
                if let Some(t) = toast {
                    cx.toast(t, ToastLevel::Success);
                }
            }
            Err(OastError::Disabled) => cx.toast(self.off_text(), ToastLevel::Warn),
            Err(OastError::InvalidCustomData(_)) => {
                cx.toast(text::CUSTOM_INVALID, ToastLevel::Warn);
            }
            Err(_) => cx.toast(text::NOT_READY_COPY, ToastLevel::Warn),
        }
    }

    /// Polls the server now, or says why it cannot; one poll at a time.
    pub fn poll_now(&mut self, api: Option<&dyn OracleApi>, cx: &mut ToolCx) {
        match (&self.health, api) {
            (OastHealth::Off, _) => cx.toast(self.off_text(), ToastLevel::Warn),
            (OastHealth::Starting, _) | (_, None) => cx.toast(text::STARTING, ToastLevel::Info),
            (OastHealth::Stopped { .. }, Some(_)) => {
                cx.toast("Oracle stopped · see header", ToastLevel::Info);
            }
            (_, Some(api)) => {
                if !self.polling {
                    self.polling = true;
                    api.poll_now();
                }
            }
        }
    }

    /// "Start a new Oracle client": always the destructive dialog
    /// (§6.6, QA-27), whether a client runs or the saved one is unusable;
    /// old payloads stop reporting either way. It is irreversible, so it
    /// is answered like the privacy notice: `Cancel` is the default, no
    /// letter and not the action's own chord confirm, and input in the
    /// first [`CONSENT_GRACE`] is discarded. It waits its turn behind an
    /// open overlay (`ConfirmWhenFree`).
    pub fn new_client(&mut self, cx: &mut ToolCx) {
        let saved_unusable = match &self.health {
            OastHealth::Off => {
                cx.toast(self.off_text(), ToastLevel::Warn);
                return;
            }
            OastHealth::Stopped {
                new_client: true, ..
            } => true,
            OastHealth::Stopped { .. } | OastHealth::Starting => {
                cx.toast(text::STARTING, ToastLevel::Info);
                return;
            }
            OastHealth::Ok | OastHealth::Unreachable { .. } => false,
        };
        if self.pending.any(|p| *p == Pending::NewClient) {
            return; // one is open or queued
        }
        let first = if saved_unusable {
            "Payloads of the saved client stop reporting"
        } else {
            "Payloads you already used stop reporting"
        };
        let mut dialog = Dialog::confirm(
            ToolId::Oast,
            "Start a new Oracle client?",
            vec![
                first.to_owned(),
                "Interactions received so far are kept".to_owned(),
            ],
            "Tab, Enter starts it · Esc keeps the current one".to_owned(),
            "New client",
            true,
        );
        dialog.selected = crate::dialog::Button::Cancel;
        dialog.accelerators = false;
        dialog.grace = CONSENT_GRACE;
        self.pending.ask(&dialog, Pending::NewClient);
        cx.request(AppRequest::ConfirmWhenFree(Box::new(dialog)));
    }

    /// The dialog for `ask`.
    pub fn question_dialog(ask: &OastAsk) -> Dialog {
        match ask {
            OastAsk::Server { server } => Self::consent_dialog(server),
            OastAsk::Provider {
                plugin,
                hosts,
                new_hosts,
            } => Self::provider_dialog(plugin, hosts, new_hosts),
            OastAsk::Identity => Self::identity_dialog(),
        }
    }

    /// The privacy notice (§12.2) for `server`.
    pub fn consent_dialog(server_url: &str) -> Dialog {
        // Whole (the paragraph wraps): it is where the data goes.
        let host = crate::ui::target_text::fit_target(
            &text::server_host(server_url),
            crate::ui::target_text::WRAPPED,
        );
        if text::is_public(server_url) {
            return Self::privacy_dialog(
                vec![format!("Server: {host} (public interactsh server)")],
                "Whoever runs it",
                " Self-host for sensitive engagements.",
            );
        }
        // Already self-hosted: no advice to self-host.
        Self::privacy_dialog(
            vec![format!("Server: {host} (your server)")],
            "The server's operator",
            "",
        )
    }

    /// The privacy notice for plugin `plugin`'s provider (PC7): every host
    /// it may use, whole and counted, since the hosts are what the user
    /// agrees to. Those granted since an earlier yes come first (QA-3017);
    /// the plugin's manifest has no say in what is easy to miss.
    pub fn provider_dialog(plugin: &str, hosts: &[String], new_hosts: &[String]) -> Dialog {
        let list = |hosts: &[String]| text::clean(&hosts.join(", "));
        let s = |n: usize| if n == 1 { "" } else { "s" };
        let plugin = text::clean(plugin);
        if new_hosts.is_empty() {
            let server = match hosts.len() {
                0 => format!("Server: ◇ {plugin} · no granted host"),
                n => format!("Server: ◇ {plugin} · {n} host{}: {}", s(n), list(hosts)),
            };
            return Self::privacy_dialog(vec![server], "The server's operator", "");
        }
        let (n, all) = (new_hosts.len(), hosts.len());
        let before: Vec<String> = hosts
            .iter()
            .filter(|h| !new_hosts.contains(h))
            .cloned()
            .collect();
        let mut message = vec![
            format!("New host{} ({n} of {all}): {}", s(n), list(new_hosts)),
            "Granted after you agreed to this provider. Oracle waits for your \
             answer; to go on without it, revoke it in Extensions."
                .to_owned(),
        ];
        message.push(if before.is_empty() {
            format!("Server: ◇ {plugin}")
        } else {
            format!("Server: ◇ {plugin} · agreed before: {}", list(&before))
        });
        let mut d = Self::privacy_dialog(message, "The server's operator", "");
        d.title = "Let Oracle use a new host?".to_owned();
        d
    }

    /// `server` (what the user agrees to), then who sees the hits.
    ///
    /// Answer safety (R1): it arrives on its own while the user may be
    /// typing, and accepting shares data with a third party, so `Keep it
    /// off` is the default, no letter answers it, and input in the first
    /// [`CONSENT_GRACE`] is discarded. The dialog word-wraps the paragraphs
    /// (never cut with `…`), scrolls when they do not fit, and takes no yes
    /// before all of it was on screen ([`Dialog::read_all`]).
    fn privacy_dialog(server: Vec<String>, who: &str, self_host: &str) -> Dialog {
        let mut d = Dialog::confirm(
            ToolId::Oast,
            "Turn on Oracle?",
            Vec::new(),
            "Tab, Enter turns it on · Esc keeps it off".to_owned(),
            "Turn on",
            false,
        );
        d.cancel = "Keep it off".to_owned();
        d.selected = crate::dialog::Button::Cancel;
        d.accelerators = false;
        d.grace = CONSENT_GRACE;
        d.paragraphs = true;
        d.review = true;
        d.read_all = true;
        d.message = server;
        d.message.push(format!(
            "{who} sees every hit on your payloads: the IP addresses of the \
             systems you test and of their DNS resolvers, and full HTTP \
             requests and SMTP sessions.{self_host} Test only systems you \
             are authorised to test."
        ));
        d
    }

    /// The question about a saved client HEXE has no record of making on
    /// this machine (QA-3105). `Keep it off` is the default: every project
    /// from before the record asks this once, and a new identity stops the
    /// payloads its user already placed. Off loses nothing, and the Off
    /// view asks again ([`OastCmd::AskAgain`]).
    pub fn identity_dialog() -> Dialog {
        let mut d = Dialog::confirm(
            ToolId::Oast,
            "Which Oracle identity?",
            Vec::new(),
            "Tab, Enter chooses · Esc keeps it off".to_owned(),
            "New identity",
            true,
        )
        .with_extra("Old identity…", 'o');
        d.cancel = "Keep it off".to_owned();
        d.selected = crate::dialog::Button::Cancel;
        d.accelerators = false;
        d.grace = CONSENT_GRACE;
        d.paragraphs = true;
        d.review = true;
        d.read_all = true;
        d.message = vec![
            "This project came with an Oracle identity that this computer has \
             no record of making. Whoever made it could read the hits on your \
             payloads. Your own project asks this once too, after you moved \
             it or updated HEXE."
                .to_owned(),
            "What happens to payloads you already placed:".to_owned(),
            "· Old identity: they keep reporting.".to_owned(),
            "· New identity: they stop reporting. The old one is kept in the \
             project folder as oast/client-….json.bak."
                .to_owned(),
            "· Keep it off: nothing changes; hits are not fetched until you \
             choose."
                .to_owned(),
        ];
        d
    }

    /// The second question before the old identity is used: a letter can
    /// press the button that leads here, so this one takes none.
    pub fn keep_identity_dialog() -> Dialog {
        let mut d = Dialog::confirm(
            ToolId::Oast,
            "Use the old Oracle identity?",
            Vec::new(),
            "Tab, Enter uses it · Esc goes back".to_owned(),
            "Use the old one",
            true,
        );
        d.cancel = "Go back".to_owned();
        d.selected = crate::dialog::Button::Cancel;
        d.accelerators = false;
        d.grace = CONSENT_GRACE;
        d.paragraphs = true;
        d.review = true;
        d.read_all = true;
        d.message = vec![
            "Only if you made this project yourself. Anyone else who has had \
             this folder can read every hit on your payloads."
                .to_owned(),
        ];
        d
    }

    /// Where a Recast copy of an HTTP callback goes: the Oracle
    /// server that recorded it (so nothing reaches the original target),
    /// from the record's server, else the configured `server_url`; never
    /// parsed back out of display text. The port is the protocol's
    /// default unless the configured URL names that host with this scheme
    /// on another port (a self-hosted server).
    pub fn callback_target(
        &self,
        i: &hexe_core::oast::Interaction,
        protocol: HttpProtocol,
    ) -> Option<Target> {
        let (scheme, https, default) = match protocol {
            HttpProtocol::Http => (Scheme::Http, false, 80),
            HttpProtocol::Https => (Scheme::Https, true, 443),
        };
        let (url_https, url_host, url_port) = text::server_endpoint(&self.setup.server_url);
        let host = match &i.server {
            Some(s) if !s.address.is_empty() => s.address.clone(),
            _ if !url_host.is_empty() => url_host.clone(),
            _ => return None,
        };
        let port = if host.eq_ignore_ascii_case(&url_host) && url_https == https {
            url_port
        } else {
            default
        };
        Some(Target::new(scheme, host, port))
    }

    /// Follows the engine's Oracle notices.
    pub fn notice(&mut self, notice: &EngineNotice, cx: &mut ToolCx) {
        match notice {
            EngineNotice::OastStatus(h) => {
                self.health = h.clone();
                if *h == OastHealth::Off && self.setup.configured && self.asking {
                    self.declined = true;
                }
                if !matches!(h, OastHealth::Starting) {
                    self.asking = false;
                }
                // Oracle came back after a no (the refused host was revoked,
                // the provider reloaded): it is not off any more.
                if *h != OastHealth::Off {
                    self.declined = false;
                }
            }
            EngineNotice::OastPolled(r) => {
                if r.last_ok.is_some() {
                    self.last_ok = r.last_ok;
                }
                if r.requested && self.polling {
                    self.polling = false;
                    if !r.ok {
                        cx.toast(text::POLL_FAILED, ToastLevel::Warn);
                    } else if r.new == 0 {
                        cx.toast(text::POLLED_NONE, ToastLevel::Info);
                    }
                }
            }
            EngineNotice::OastConsent { id, ask } => {
                self.asking = true;
                self.last_ask = Some(ask.clone());
                let open = |p: &Pending| matches!(p, Pending::Ask(q, _) | Pending::KeepIdentity(q) if q == id);
                if !self.pending.any(open) {
                    // A new question replaces an older one: the engine takes
                    // no answer to that any more.
                    self.pending
                        .retain(|p| !matches!(p, Pending::Ask(..) | Pending::KeepIdentity(_)));
                    let dialog = self.ask(*id, ask.clone());
                    cx.request(AppRequest::ConfirmWhenFree(Box::new(dialog)));
                }
            }
            _ => {}
        }
    }

    /// The dialog for Oracle question `id`, remembered as open.
    fn ask(&mut self, id: u64, ask: OastAsk) -> Dialog {
        let dialog = Self::question_dialog(&ask);
        self.pending.ask(&dialog, Pending::Ask(id, ask));
        dialog
    }

    /// The answer to the dialog `id` this tool opened; the dialog to show
    /// next, if the answer leads to one.
    pub fn answer(
        &mut self,
        id: DialogId,
        confirmed: bool,
        api: Option<&dyn OracleApi>,
    ) -> Option<Dialog> {
        match self.pending.answer(id)? {
            Pending::Ask(question, _) => {
                let answer = if confirmed {
                    OastAnswer::Yes
                } else {
                    self.declined = true;
                    OastAnswer::No
                };
                if let Some(api) = api {
                    api.consent(question, answer);
                }
            }
            Pending::KeepIdentity(question) => {
                if !confirmed {
                    return Some(self.ask(question, OastAsk::Identity));
                }
                if let Some(api) = api {
                    api.consent(question, OastAnswer::KeepIdentity);
                }
            }
            Pending::NewClient if confirmed => {
                if let Some(api) = api {
                    api.reset_client();
                }
            }
            Pending::NewClient => {}
        }
        None
    }

    /// The extra button of dialog `id`: *Old identity…* asks once more,
    /// since a letter pressed it.
    pub fn answer_extra(&mut self, id: DialogId) -> Option<Dialog> {
        let Pending::Ask(question, OastAsk::Identity) = self.pending.answer(id)? else {
            return None;
        };
        let dialog = Self::keep_identity_dialog();
        self.pending.ask(&dialog, Pending::KeepIdentity(question));
        Some(dialog)
    }
}

/// The message panes for a stored interaction: what came in (the request,
/// the DNS query, the SMTP transcript) and the HTTP answer.
pub fn load(r: &StoredInteraction) -> (Option<Pane>, Option<Pane>) {
    let i = &r.interaction;
    let (main, response) = match i.kind {
        InteractionKind::Http => match &i.http {
            Some(h) => (
                Some(h.request.as_bytes().to_vec()),
                h.response.as_ref().map(|m| m.as_bytes().to_vec()),
            ),
            None => (None, None),
        },
        InteractionKind::Dns => (i.dns.as_ref().map(|d| dns_view(&d.raw_query)), None),
        InteractionKind::Smtp => (
            i.smtp.as_ref().map(|s| s.conversation.as_bytes().to_vec()),
            None,
        ),
    };
    let kind = if i.kind == InteractionKind::Http {
        Kind::Http
    } else {
        Kind::Bytes
    };
    let viewer = |bytes: Vec<u8>, response: bool| {
        let msg = if response {
            HttpMessage::response(bytes)
        } else {
            HttpMessage::request(bytes)
        };
        let mut pane = Pane::new(
            kind,
            EditorOptions {
                line_numbers: false,
                wrap: true,
                read_only: true,
                show_status: false,
                ..EditorOptions::default()
            },
        );
        pane.set_message(&msg);
        pane
    };
    let main = main.map(|b| viewer(b, false));
    let response = response.map(|b| viewer(b, true));
    (main, response)
}

/// The DNS query as shown: text when it is text (interactsh sends a
/// dig-style dump), else a one-line head and the packet as a body, which
/// the viewer shows as read-only hex.
fn dns_view(raw: &[u8]) -> Vec<u8> {
    let text = std::str::from_utf8(raw).is_ok_and(|s| {
        s.chars()
            .all(|c| !c.is_control() || matches!(c, '\t' | '\r' | '\n'))
    });
    if text {
        return raw.to_vec();
    }
    let mut out = format!("; binary DNS query, {} bytes\r\n\r\n", raw.len()).into_bytes();
    out.extend_from_slice(raw);
    out
}
