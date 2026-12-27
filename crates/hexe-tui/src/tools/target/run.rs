//! Running a service action (S3): the confirmations between the engine's
//! [`PreparedAction`] and the job queue (S4).
//!
//! The Services view (S2) asks the engine to prepare an action
//! ([`crate::engine::actions::ActionsApi::prepare`]), then calls
//! [`RunConfirm::start`]. Either the run needs no question (a trusted,
//! in-scope, non-intrusive action) and comes back
//! [`RunStart::Approved`], or it comes back with the one dialog to show
//! ([`RunStart::Ask`]):
//!
//! - **Out of scope** ([`PreparedAction::needs_scope_override`]): a
//!   destructive-style dialog, `Cancel` the default, no letter
//!   accelerators, naming the out-of-scope targets and the exact command.
//!   Confirming is the per-run override, logged with who and when. No
//!   "don't ask again": an override is never remembered. Arguments that
//!   point the run elsewhere ([`PreparedAction::retargets`]: ffuf `-x`,
//!   `-H Host:`) need the same override even for an in-scope target; the
//!   dialog names them (`Also points the run elsewhere: …`) and says
//!   `In scope: … hexe cannot check where those arguments go` (QA-153).
//!
//! Both dialogs are [`Dialog::review`]: below the size that shows them in
//! full they say `Terminal too small to review this command` and only
//! Esc answers them (QA-154).
//! - **First run** ([`PreparedAction::needs_command_confirmation`]): the
//!   exact command (the `CommandSpec` display, redacted), word-wrapped in
//!   full, with "Don't ask again for this action in this project" unless
//!   the action is intrusive. An intrusive action's dialog is
//!   destructive-style too (Cancel default, no accelerators) and always
//!   shown.
//!
//! The tool records the [`RunConfirm`] under the dialog's id
//! ([`crate::dialog::Questions`]) and feeds the answer to
//! [`RunConfirm::answer`] from
//! [`Modal::on_dialog_checked`](crate::tools::Modal::on_dialog_checked).
//!
//! # The `Run ▸` submenu
//!
//! [`RunRows`] keeps the engine's rows for the selected service
//! ([`crate::engine::actions::ActionsApi::actions_for`], asked whenever the
//! selection moves to another service or the scope changes) and builds the
//! service menu's first group ([`RunRows::group`]): actions by class
//! (passive, active, intrusive, separated), a missing tool disabled with
//! its install hint, a blocked value disabled with its reason. A row runs
//! [`TargetCmd::RunEntry`]: prepare → confirmations → a job (S4) through
//! [`ApprovedAction::job_request`].

use hexe_core::actions::{
    ActionClass, ActionEntry, Approval, ApprovalError, ApprovedAction, Availability, BlockReason,
    PreparedAction, RunOptions, ScopeOverride,
};
use hexe_core::assets::{Host, HostId, Service, ServiceId};
use hexe_core::creds::{CredKind, CredentialId};

use super::actions::TargetCmd;
use super::api::TargetApi;
use crate::action::Action;
use crate::dialog::{Button, Dialog, Questions};
use crate::engine::actions::{ActionsReply, RunContext};
use crate::engine::RequestId;
use crate::menu::{Entry, Item, Menu, Submenu};
use crate::toast::ToastLevel;
use crate::tools::proxy::columns;
use crate::tools::{AppRequest, ToolCx, ToolId};
use crate::ui::escape::escaped_text;

/// The palette's "Run action on service…" with no service selected in
/// Target › Services. (Toasts stay within 48 cells.)
pub const NO_SERVICE_SELECTED: &str = "Select a service in Map › surface first";
/// `Run ▸` when no action applies to the service.
pub const NO_MATCH: &str = "no action matches this service";
/// `Run ▸` while the engine looks the rows up.
pub const CHECKING: &str = "checking…";
/// `Run ▸` without an engine.
pub const NO_ENGINE: &str = "engine starting";

/// The checkbox of the first-run dialog.
pub const DONT_ASK_AGAIN: &str = "Don't ask again for this action in this project";

/// Widest version shown after a label.
const VERSION_CELLS: u16 = 18;

/// The `Run ▸` rows of the selected service and the runs in flight.
#[derive(Debug, Default)]
pub struct RunRows {
    /// The service the rows are for.
    key: Option<(HostId, ServiceId)>,
    /// The `actions_for` request in flight.
    asked: Option<RequestId>,
    /// The rows, once the engine answered.
    entries: Option<Vec<ActionEntry>>,
    /// The `prepare` in flight, with the label for its toasts.
    preparing: Option<(RequestId, String)>,
    /// Job submissions not answered yet, with their labels.
    submitted: Vec<(RequestId, String)>,
    /// First-run and scope-override questions not answered yet.
    questions: Questions<RunConfirm>,
    /// Info dialogs of disabled rows: what their buttons do.
    info: Questions<InfoAnswer>,
    /// What an answered info dialog asks the Target tool to do next.
    follow: Option<InfoFollow>,
    /// The wordlists, detections and job root of the last rows (L3/L5).
    context: RunContext,
    /// The run being set up, to prepare again with the user's choices (a
    /// wordlist picked in the confirm, an edited command).
    current: Option<RunSetup>,
    /// "Edit command…" was pressed: what the Target tool's editor opens
    /// with (taken once).
    edit: Option<EditStart>,
    /// The confirm an extra button left, to show again on Esc.
    paused: Option<RunConfirm>,
    /// M9c orchestration-from-node: a run requested by action id on a specific
    /// host/service, waiting for that service's rows to load before it goes
    /// through the ordinary [`Self::run`] path.
    orchestrate: Option<OrchestrateRun>,
    /// F3: the next prepared run opens Edit command instead of its
    /// confirm (`Run again from here…`: the folder is the one editable
    /// part of the target).
    edit_first: bool,
}

/// A pending orchestration run (M9c): run `action_id` on `service` of `host`
/// as soon as the service's Run ▸ rows have loaded.
#[derive(Debug, Clone)]
struct OrchestrateRun {
    /// The action id to activate.
    action_id: String,
    /// The host to run it on.
    host: Host,
    /// The service it applies to.
    service: Service,
    /// The folder it starts in (`{path}`, F3).
    from: Option<String>,
}

/// What the argument editor opens with (L5).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EditStart {
    /// The action's label, for the title.
    pub label: String,
    /// The program that runs (not editable).
    pub program: String,
    /// The template the run was prepared from.
    pub args: Vec<String>,
    /// The definition's own template (`Reset`).
    pub defaults: Vec<String>,
    /// The definition, to check an edit before sending it.
    pub def: Option<std::sync::Arc<hexe_core::actions::ActionDef>>,
    /// The run being confirmed (the typed dialog's preview, G2).
    pub prepared: Box<PreparedAction>,
    /// The configured wordlists (the typed dialog's List field).
    pub wordlists: Vec<crate::engine::actions::WordlistInfo>,
    /// Where job directories go (how `{output_file}` is shown).
    pub job_root: std::path::PathBuf,
}

/// One run being set up: what [`RunRows::run`] prepared, and the choices
/// made since (L3).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunSetup {
    /// The action.
    pub action_id: String,
    /// Its label, for toasts.
    pub label: String,
    /// The host.
    pub host: Host,
    /// The service.
    pub service: Service,
    /// The credential picked (S6).
    pub cred: Option<CredentialId>,
    /// The choices made in the confirm.
    pub options: RunOptions,
    /// What the prepare does with the project's remembered edit (L5).
    pub saved: crate::engine::actions::SavedArgs,
    /// The edited command is for this run only (G2 `Once`): the confirm
    /// says so instead of "kept for this project".
    pub once: bool,
}

/// What an info dialog's buttons do: the default one, and its extra.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InfoAnswer {
    /// The default button.
    pub button: InfoButton,
    /// The extra button (`Choose file…`), if it has one.
    pub extra: Option<InfoFollow>,
}

/// What an info dialog's default button does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InfoButton {
    /// Copy `text` (the toast calls it `what`).
    Copy(String, &'static str),
    /// Leave the menu for the Target tool to act on.
    Follow(InfoFollow),
    /// Save `[wordlists] <name> = "<path>"` (L3 `Use this list`).
    UseWordlist {
        /// The `[wordlists]` name.
        name: String,
        /// The file found.
        path: String,
        /// The entry exists but is unusable: replace it.
        replace: bool,
    },
}

/// A credential info dialog's follow-up (UX §16.1 fix-now 5), done by the
/// Target tool.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InfoFollow {
    /// `needs credentials`: open Credentials and the Add form with
    /// `hosts` prefilled; the save toast names `host`.
    AddCredential {
        /// The Hosts field's text (the service host's address).
        hosts: String,
        /// The host as the toast names it.
        host: String,
        /// The Kind the form starts on (the first kind the action takes).
        kind: Option<hexe_core::creds::CredKind>,
    },
    /// `no keychain`: show Credentials (it explains and offers Check again).
    OpenCredentials,
    /// `credential unusable`: edit credential `id` with `field` focused.
    EditCredential {
        /// The credential.
        id: hexe_core::creds::CredentialId,
        /// The field that lacks what the action needs.
        field: super::creds::CredField,
    },
    /// `no wordlist`: ask for a file to save as `[wordlists] <name>` (L3
    /// `Choose file…`).
    ChooseWordlist {
        /// The `[wordlists]` name.
        name: String,
        /// The entry exists but is unusable: replace it.
        replace: bool,
    },
}

impl RunRows {
    /// Asks for the rows of `service` on `host` unless they are the ones
    /// held (or asked for) already.
    pub fn want(&mut self, host: &Host, service: &Service, api: Option<&dyn TargetApi>) {
        let key = (host.id, service.id);
        if self.key == Some(key) {
            return;
        }
        let Some(api) = api else { return };
        self.key = Some(key);
        self.entries = None;
        self.asked = Some(api.actions_for(host.clone(), service.clone()));
    }

    /// Forgets the rows, so the next [`Self::want`] asks again (the scope
    /// or the config changed what they say).
    pub fn invalidate(&mut self) {
        self.key = None;
        self.asked = None;
    }

    /// The menu is opening (QA-145): asks for `service`'s rows again,
    /// keeping the ones held until the answer replaces them, unless a
    /// request is already in flight. The engine looks for missing tools
    /// again (after a short cache) and re-checks the wordlist files, so a
    /// tool installed or a wordlist created since shows at once.
    pub fn refresh(&mut self, host: &Host, service: &Service, api: Option<&dyn TargetApi>) {
        let key = (host.id, service.id);
        if self.key != Some(key) {
            self.want(host, service, api);
            return;
        }
        if self.asked.is_some() {
            return;
        }
        let Some(api) = api else { return };
        self.asked = Some(api.actions_for(host.clone(), service.clone()));
    }

    /// The rows held for `service`, if they are its.
    fn rows_for(&self, host: &Host, service: &Service) -> Option<&[ActionEntry]> {
        (self.key == Some((host.id, service.id)))
            .then_some(self.entries.as_deref())
            .flatten()
    }

    /// The service menu's `Run ▸` group.
    pub fn group(&self, host: &Host, service: &Service) -> Vec<Entry> {
        let Some(rows) = self.rows_for(host, service) else {
            // Asked (the key is this service's) but not answered yet, or
            // never asked: there was no engine to ask.
            let why = if self.key == Some((host.id, service.id)) {
                CHECKING
            } else {
                NO_ENGINE
            };
            return vec![Submenu::new("Run", Vec::new())
                .enabled_if(false, why)
                .into()];
        };
        if rows.is_empty() {
            return vec![Submenu::new("Run", Vec::new())
                .enabled_if(false, NO_MATCH)
                .into()];
        }
        let mut items: Vec<Entry> = Vec::new();
        let mut class = None;
        for (i, e) in rows.iter().enumerate() {
            if class.is_some_and(|c| c != e.def.class) {
                items.push(Entry::Separator);
            }
            class = Some(e.def.class);
            let Ok(n) = u16::try_from(i) else { break };
            items.push(row(e, n));
        }
        vec![Submenu::new("Run", items).into()]
    }

    /// An `Actions` reply; follow-ups (dialogs, toasts) go through `cx`.
    pub fn on_reply(
        &mut self,
        request: RequestId,
        result: &Result<ActionsReply, String>,
        api: Option<&dyn TargetApi>,
        cx: &mut ToolCx,
    ) {
        if self.asked == Some(request) {
            self.asked = None;
            match result {
                Ok(ActionsReply::Entries { entries, run, .. }) => {
                    self.entries = Some(entries.clone());
                    self.context = (**run).clone();
                    // M9c: a pending orchestration run fires now its rows are in.
                    self.try_orchestrate(api, cx);
                }
                Ok(_) => {}
                Err(e) => {
                    self.entries = Some(Vec::new());
                    self.orchestrate = None;
                    cx.toast(
                        format!("Actions: {}", columns::fit(&columns::clean(e), 38)),
                        ToastLevel::Error,
                    );
                }
            }
            return;
        }
        if self.preparing.as_ref().is_some_and(|(r, _)| *r == request) {
            self.preparing = None;
            // F3: only the first prepare of `Run again from here…` opens
            // the editor first.
            let edit_first = std::mem::take(&mut self.edit_first);
            match result {
                Ok(ActionsReply::Prepared {
                    result: p,
                    edit_refused,
                }) => {
                    // QA-210: the project's remembered edit was refused by the
                    // rules and ignored; say so rather than dropping it
                    // silently. The run below uses the action's own command.
                    if let Some(why) = edit_refused {
                        cx.toast(
                            columns::fit(
                                &format!("Saved command edit ignored · {}", columns::clean(why)),
                                TOAST_TEXT,
                            ),
                            ToastLevel::Warn,
                        );
                    }
                    match p.as_ref() {
                        Ok(p) => self.start(p.clone(), edit_first, api, cx),
                        Err(b) => cx.toast(blocked_toast(&b.reason), ToastLevel::Info),
                    }
                }
                Ok(_) => {}
                Err(e) => cx.toast(not_run(e), ToastLevel::Error),
            }
            return;
        }
        match result {
            Ok(ActionsReply::Trusted { .. }) => {
                cx.toast("Won't ask again in this project", ToastLevel::Info);
            }
            // A trust that could not be saved (the run itself went ahead).
            Err(e) => cx.toast(
                columns::fit(&columns::clean(e), TOAST_TEXT),
                ToastLevel::Error,
            ),
            Ok(_) => {}
        }
    }

    /// Row `n` was chosen (with its credential `cred`, an index into the
    /// row's [`ActionEntry::credentials`], S6): prepare it on `service` of
    /// `host`.
    pub fn run(
        &mut self,
        n: u16,
        cred: Option<u16>,
        host: &Host,
        service: &Service,
        api: Option<&dyn TargetApi>,
        cx: &mut ToolCx,
    ) {
        self.edit_first = false;
        self.run_with(n, cred, host, service, None, api, cx);
    }

    /// [`Self::run`] started in folder `from` (`{path}`, F3).
    #[allow(clippy::too_many_arguments)]
    fn run_with(
        &mut self,
        n: u16,
        cred: Option<u16>,
        host: &Host,
        service: &Service,
        from: Option<String>,
        api: Option<&dyn TargetApi>,
        cx: &mut ToolCx,
    ) {
        let Some(e) = self
            .rows_for(host, service)
            .and_then(|r| r.get(usize::from(n)))
        else {
            cx.toast(
                "That action is gone · open the menu again",
                ToastLevel::Info,
            );
            return;
        };
        if let Some(why) = &e.blocked_reason {
            let (dialog, answer) = match why {
                // L3: a found list is one Enter away, any file one prompt.
                BlockReason::WordlistMissing { name }
                | BlockReason::WordlistInvalid { name, .. } => {
                    let found = self
                        .context
                        .found
                        .get(name)
                        .map(|p| p.display().to_string());
                    wordlist_dialog(&e.def.label, why, found.as_deref())
                }
                _ => {
                    let (d, button) = blocked_dialog(&e.def.label, &e.def.tool, why, host, None);
                    (
                        d,
                        InfoAnswer {
                            button,
                            extra: None,
                        },
                    )
                }
            };
            self.info.ask(&dialog, answer);
            cx.request(AppRequest::Confirm(Box::new(dialog)));
            return;
        }
        // S6: a credential row runs with the one picked in its submenu;
        // without a pick, the only usable one (else the user picks).
        let picked = if e.credentials.is_empty() {
            None
        } else {
            let usable: Vec<_> = e
                .credentials
                .iter()
                .filter(|c| c.blocked_reason.is_none())
                .collect();
            let choice = match cred {
                Some(k) => e.credentials.get(usize::from(k)),
                None if usable.len() == 1 => usable.first().copied(),
                None => {
                    cx.toast(PICK_CREDENTIAL, ToastLevel::Info);
                    return;
                }
            };
            let Some(c) = choice else {
                cx.toast(
                    "That credential is gone · open the menu again",
                    ToastLevel::Info,
                );
                return;
            };
            if let Some(why) = &c.blocked_reason {
                let (dialog, button) =
                    blocked_dialog(&e.def.label, &e.def.tool, why, host, Some(c.id));
                self.info.ask(
                    &dialog,
                    InfoAnswer {
                        button,
                        extra: None,
                    },
                );
                cx.request(AppRequest::Confirm(Box::new(dialog)));
                return;
            }
            Some(c.id)
        };
        let setup = RunSetup {
            action_id: e.def.id.clone(),
            label: e.def.label.clone(),
            host: host.clone(),
            service: service.clone(),
            cred: picked,
            options: RunOptions {
                path: from,
                ..RunOptions::default()
            },
            saved: crate::engine::actions::SavedArgs::UseSaved,
            once: false,
        };
        self.prepare(setup, api, cx);
    }

    /// M9c orchestration-from-node: run action `action_id` on `service` of
    /// `host` exactly as if the user had opened this service's Run ▸ menu and
    /// chosen the row. It loads the service's rows first (so availability,
    /// blocked reasons, wordlists and the job root are the live ones), then
    /// activates the matching row — reusing the whole scope-confirm / argv-
    /// review / job path. There is no second runner.
    pub fn run_action_by_id(
        &mut self,
        action_id: String,
        host: Host,
        service: Service,
        api: Option<&dyn TargetApi>,
        cx: &mut ToolCx,
    ) {
        self.orchestrate = Some(OrchestrateRun {
            action_id,
            host: host.clone(),
            service: service.clone(),
            from: None,
        });
        self.edit_first = false;
        // Always re-ask for the rows: scope and availability may have changed
        // since the service was last looked at (the verdicts are part of the
        // rows). The run fires in `on_reply` once the entries arrive.
        self.invalidate();
        self.want(&host, &service, api);
        // Already loaded (same service, fresh rows): fire now.
        self.try_orchestrate(api, cx);
    }

    /// F3 `Run again from here…`: action `action_id` on `service` of
    /// `host`, started in folder `path` (`{path}`), through the ordinary
    /// Run ▸ path; the typed Edit command opens on it (the folder
    /// editable), and its confirm follows.
    pub fn run_from_here(
        &mut self,
        action_id: String,
        host: Host,
        service: Service,
        path: String,
        api: Option<&dyn TargetApi>,
        cx: &mut ToolCx,
    ) {
        self.orchestrate = Some(OrchestrateRun {
            action_id,
            host: host.clone(),
            service: service.clone(),
            from: Some(path),
        });
        self.edit_first = true;
        self.invalidate();
        self.want(&host, &service, api);
        self.try_orchestrate(api, cx);
    }

    /// Fires the pending orchestration run (M9c) once its service's rows have
    /// loaded, by activating the row whose action id matches. A no-op while
    /// the rows are still in flight; it is retried from [`Self::on_reply`].
    fn try_orchestrate(&mut self, api: Option<&dyn TargetApi>, cx: &mut ToolCx) {
        let Some(pending) = self.orchestrate.as_ref() else {
            return;
        };
        let (host, service, action_id, from) = (
            pending.host.clone(),
            pending.service.clone(),
            pending.action_id.clone(),
            pending.from.clone(),
        );
        let Some(rows) = self.rows_for(&host, &service) else {
            return; // rows not loaded yet; on_reply retries
        };
        // Resolve the row and, while the rows are borrowed, note whether it
        // needs a credential the project cannot supply (QA-1372): an
        // Orchestrate pivot carries none, so a cred-needing action with no
        // usable credential is answered with an actionable message instead of
        // dropping into the generic Run ▸ dialog mid-pivot. The in-flow
        // credential picker stays deferred (QA-1372 follow-up).
        let decision = rows
            .iter()
            .enumerate()
            .find(|(_, e)| e.def.id == action_id)
            .and_then(|(n, e)| {
                let n = u16::try_from(n).ok()?;
                let needs_unmet = e.def.needs_credential()
                    && !e.credentials.iter().any(|c| c.blocked_reason.is_none());
                Some((n, needs_unmet))
            });
        self.orchestrate = None;
        match decision {
            Some((_, true)) => cx.toast(
                "That tool needs a credential · add one in Map › creds (or Settings), then run the pivot again",
                ToastLevel::Info,
            ),
            Some((n, false)) => self.run_with(n, None, &host, &service, from, api, cx),
            None => {
                cx.toast(
                    "That tool no longer applies to this service",
                    ToastLevel::Info,
                );
            }
        }
    }

    /// What the editor opens with on prepared run `p`.
    fn edit_start(&self, p: &PreparedAction) -> EditStart {
        let def = self
            .entries
            .as_deref()
            .unwrap_or_default()
            .iter()
            .find(|e| e.def.id == p.action_id())
            .map(|e| std::sync::Arc::clone(&e.def));
        EditStart {
            label: p.label().to_owned(),
            program: p.spec().program.display().to_string(),
            args: p.args_text().to_vec(),
            defaults: p.default_args().to_vec(),
            def,
            prepared: Box::new(p.clone()),
            wordlists: self.context.wordlists.clone(),
            job_root: self.context.job_root.clone(),
        }
    }

    /// The folder the next prepare of the current run starts in (F3: the
    /// typed dialog's `Start in`).
    pub fn set_from(&mut self, path: Option<String>) {
        if let (Some(setup), Some(p)) = (self.current.as_mut(), path) {
            setup.options.path = Some(p);
        }
    }

    /// The editor's start, once, after `Edit command…` (L5).
    pub fn take_edit(&mut self) -> Option<EditStart> {
        self.edit.take()
    }

    /// The editor's answer (L5): run with `args` (remembered for the
    /// project), or `None` for the definition's own command (the
    /// remembered edit forgotten). The confirm comes back with the result.
    pub fn apply_edit(
        &mut self,
        args: Option<Vec<String>>,
        api: Option<&dyn TargetApi>,
        cx: &mut ToolCx,
    ) {
        self.apply_edit_with(args, None, false, api, cx);
    }

    /// [`Self::apply_edit`] from the typed dialog (G2): with the
    /// `[wordlists]` entry it picked, and `once` for `Once` (this run
    /// only: nothing remembered or forgotten).
    pub fn apply_edit_with(
        &mut self,
        args: Option<Vec<String>>,
        wordlist: Option<String>,
        once: bool,
        api: Option<&dyn TargetApi>,
        cx: &mut ToolCx,
    ) {
        let Some(mut setup) = self.current.clone() else {
            cx.toast("That run is gone · open the menu again", ToastLevel::Info);
            return;
        };
        setup.once = once && args.is_some();
        setup.saved = match (&args, once) {
            (_, true) => crate::engine::actions::SavedArgs::Keep,
            (Some(_), false) => crate::engine::actions::SavedArgs::Save,
            (None, false) => crate::engine::actions::SavedArgs::Forget,
        };
        if wordlist.is_some() {
            setup.options.wordlist = wordlist;
        }
        // L11: an edit without one `-u {origin}/…` cannot carry the
        // session; the confirm comes back without it (the box hidden).
        if args
            .as_deref()
            .is_some_and(|a| hexe_core::actions::session::slot(a).is_none())
        {
            setup.options.session = false;
        }
        setup.options.args = args;
        self.prepare(setup, api, cx);
    }

    /// Shows the confirm an extra button left again (Esc in `Edit
    /// command…` or the `Wordlist…` menu, review should-fix 1).
    pub fn resume(&mut self, cx: &mut ToolCx) {
        let Some(pending) = self.paused.take() else {
            return;
        };
        let dialog = pending.full_dialog(ToolId::Target);
        self.questions.ask(&dialog, pending);
        cx.request(AppRequest::Confirm(Box::new(dialog)));
    }

    /// Asks the engine to prepare `setup` (the confirm follows its answer).
    fn prepare(&mut self, setup: RunSetup, api: Option<&dyn TargetApi>, cx: &mut ToolCx) {
        let Some(api) = api else {
            cx.toast("The engine is still starting · try again", ToastLevel::Info);
            return;
        };
        let req = api.actions_prepare_with(
            setup.action_id.clone(),
            setup.host.clone(),
            setup.service.clone(),
            setup.cred,
            setup.options.clone(),
            setup.saved,
        );
        self.paused = None;
        self.preparing = Some((req, setup.label.clone()));
        self.current = Some(setup);
    }

    /// The configured wordlists a run may pick from (L3), by name; the
    /// pick menu disables the unusable ones.
    fn wordlist_choices(&self) -> Vec<&crate::engine::actions::WordlistInfo> {
        self.context.wordlists.iter().collect()
    }

    /// Extra button `n` of dialog `id`, if the dialog is ours: true if it
    /// was. `Choose file…` of a wordlist info dialog leaves a follow-up;
    /// `Wordlist…` of a run confirm opens the pick menu; `Use session from
    /// history` (L11) prepares the run again with the box flipped.
    pub fn answer_extra(
        &mut self,
        id: crate::dialog::DialogId,
        n: u8,
        api: Option<&dyn TargetApi>,
        cx: &mut ToolCx,
    ) -> bool {
        if let Some(answer) = self.info.answer(id) {
            if let (0, Some(f)) = (n, answer.extra) {
                self.follow = Some(f);
            }
            return true;
        }
        let Some(pending) = self.questions.answer(id) else {
            return false;
        };
        self.paused = Some(pending.clone());
        // The choices of the run this confirm showed carry over.
        if let Some(setup) = self.current.as_mut() {
            setup.options = pending.prepared.options().clone();
            setup.saved = crate::engine::actions::SavedArgs::Keep;
        }
        match pending.extras.get(usize::from(n)) {
            Some(RunExtra::Edit) => {
                self.edit = Some(self.edit_start(&pending.prepared));
            }
            Some(RunExtra::Wordlist) => {
                let current = pending.prepared.wordlist().map(|(n, _)| n.to_owned());
                let entries: Vec<Entry> = self
                    .wordlist_choices()
                    .iter()
                    .enumerate()
                    .filter_map(|(k, w)| {
                        let k = u16::try_from(k).ok()?;
                        let item = Item::new(Action::Target(TargetCmd::RunWordlist(k)))
                            .label(format!(
                                "{} · {}",
                                escaped_text(&w.name),
                                columns::fit(&escaped_text(&w.path.display().to_string()), 40)
                            ))
                            .checked(current.as_deref() == Some(w.name.as_str()));
                        Some(match w.problem {
                            Some(_) => item.disabled_explained("not usable").into(),
                            None => item.into(),
                        })
                    })
                    .collect();
                let mut m = Menu::new(entries);
                m.select_first();
                m.on_close = Some(Box::new(Action::Target(TargetCmd::RunResume)));
                cx.request(AppRequest::OpenOverlay(Box::new(
                    crate::app::Overlay::Menu(m),
                )));
            }
            Some(RunExtra::Session) => {
                // L11: the confirm comes back with the command it runs
                // now (`-request «session template #N»` or `-u …`).
                if let Some(mut setup) = self.current.clone() {
                    setup.options.session = !pending.prepared.uses_session();
                    self.prepare(setup, api, cx);
                }
            }
            Some(RunExtra::Live) => {
                // L11b: the confirm comes back with `-replay-proxy «live
                // recorder»` added (ticked) or removed (unticked).
                if let Some(mut setup) = self.current.clone() {
                    setup.options.record_live = !pending.prepared.records_live();
                    self.prepare(setup, api, cx);
                }
            }
            None => {}
        }
        true
    }

    /// Wordlist `k` of the pick menu (L3): prepare the run again with it;
    /// the confirm comes back with the new command.
    pub fn pick_wordlist(&mut self, k: u16, api: Option<&dyn TargetApi>, cx: &mut ToolCx) {
        let name = self
            .wordlist_choices()
            .get(usize::from(k))
            .filter(|w| w.problem.is_none())
            .map(|w| w.name.clone());
        let (Some(name), Some(mut setup)) = (name, self.current.clone()) else {
            cx.toast(
                "That wordlist is gone · open the menu again",
                ToastLevel::Info,
            );
            return;
        };
        setup.options.wordlist = Some(name);
        self.prepare(setup, api, cx);
    }

    /// A prepared run: approve it at once or ask.
    fn start(
        &mut self,
        prepared: PreparedAction,
        edit_first: bool,
        api: Option<&dyn TargetApi>,
        cx: &mut ToolCx,
    ) {
        let shown = Shown {
            wordlists: self
                .context
                .wordlists
                .iter()
                .filter(|w| w.problem.is_none())
                .count(),
            job_root: self.context.job_root.clone(),
            once: self.current.as_ref().is_some_and(|s| s.once),
        };
        match RunConfirm::start_shown(prepared, ToolId::Target, &shown) {
            RunStart::Approved(a) => self.hand_off(&a, api, cx),
            // F3: the typed dialog first (the folder editable); its Esc
            // shows this confirm.
            RunStart::Ask { pending, .. } if edit_first => {
                if let Some(setup) = self.current.as_mut() {
                    setup.options = pending.prepared.options().clone();
                }
                self.edit = Some(self.edit_start(&pending.prepared));
                self.paused = Some(*pending);
            }
            RunStart::Ask { pending, dialog } => {
                self.questions.ask(&dialog, *pending);
                cx.request(AppRequest::Confirm(dialog));
            }
        }
    }

    /// The answer to dialog `id`, if it is one of ours: true if it was.
    pub fn answer(
        &mut self,
        id: crate::dialog::DialogId,
        confirmed: bool,
        checked: bool,
        api: Option<&dyn TargetApi>,
        cx: &mut ToolCx,
    ) -> bool {
        if self.answer_info(id, confirmed, cx) {
            return true;
        }
        let Some(pending) = self.questions.answer(id) else {
            return false;
        };
        match pending.answer(confirmed, checked) {
            RunStep::Run { approved, remember } => {
                if let (true, Some(a)) = (remember, api) {
                    a.actions_trust(approved.prepared());
                }
                self.hand_off(&approved, api, cx);
            }
            RunStep::Cancelled => {}
            RunStep::Refused(e) => cx.toast(not_run(&e.to_string()), ToastLevel::Error),
        }
        true
    }

    /// Queues an approved run as a job (S4) and says so. The one seam to
    /// the job queue: the engine re-checks the scope as it is now
    /// ([`ApprovedAction::recheck_scope`]), then
    /// [`ApprovedAction::job_request`] carries the vetted `CommandSpec`
    /// unchanged, with the scope verdict and any override.
    fn hand_off(
        &mut self,
        approved: &ApprovedAction,
        api: Option<&dyn TargetApi>,
        cx: &mut ToolCx,
    ) {
        let p = approved.prepared();
        let Some(api) = api else {
            cx.toast(
                "The engine is still starting · nothing ran",
                ToastLevel::Info,
            );
            return;
        };
        // Logged masked (QA-152): only the confirmation showed it whole.
        tracing::info!(
            action = %p.action_id(),
            command = %p.redacted_command(),
            scope_override = approved.scope_override().is_some(),
            "service action queued"
        );
        let req = api.actions_submit(approved.clone());
        let label = escaped_text(p.label());
        let tool = p
            .spec()
            .program
            .file_name()
            .map(|n| escaped_text(&n.to_string_lossy()))
            .unwrap_or_default();
        let queued = queued_toast(&label, &tool);
        // A trusted action runs without a dialog: this is where it says so.
        cx.request(if p.bypasses_upstream() {
            not_proxied(queued)
        } else {
            queued
        });
        self.submitted.push((req, label));
    }

    /// The answer to an info dialog of a disabled row (true if it was
    /// ours): Copy puts its fix on the clipboard.
    pub fn answer_info(
        &mut self,
        id: crate::dialog::DialogId,
        confirmed: bool,
        cx: &mut ToolCx,
    ) -> bool {
        let Some(answer) = self.info.answer(id) else {
            return false;
        };
        if confirmed {
            match answer.button {
                InfoButton::Copy(text, what) => cx.request(AppRequest::Copy { text, what }),
                InfoButton::Follow(f) => self.follow = Some(f),
                InfoButton::UseWordlist {
                    name,
                    path,
                    replace,
                } => cx.request(AppRequest::SaveWordlist {
                    name,
                    path,
                    replace,
                }),
            }
        }
        true
    }

    /// Shows info dialog `dialog` whose default button does `button`
    /// (L9: `nmap is not installed` from Scan with nmap).
    pub fn show_info(&mut self, dialog: Dialog, button: InfoButton, cx: &mut ToolCx) {
        self.info.ask(
            &dialog,
            InfoAnswer {
                button,
                extra: None,
            },
        );
        cx.request(AppRequest::Confirm(Box::new(dialog)));
    }

    /// The follow-up an answered info dialog asked for, once.
    pub fn take_follow(&mut self) -> Option<InfoFollow> {
        self.follow.take()
    }

    /// A Jobs reply: only a refused submission of ours needs saying.
    pub fn on_jobs_reply(&mut self, request: RequestId, error: Option<&str>, cx: &mut ToolCx) {
        let Some(i) = self.submitted.iter().position(|(r, _)| *r == request) else {
            return;
        };
        self.submitted.remove(i);
        if let Some(e) = error {
            // The verb stays, the reason is cut (≤ 44 cells with the glyph).
            cx.toast(
                format!(
                    "Not queued · {}",
                    columns::fit(&columns::clean(e), TOAST_TEXT - 13)
                ),
                ToastLevel::Error,
            );
        }
    }
}

/// Cells a toast's text may take (the 44-cell budget less the glyph).
pub const TOAST_TEXT: u16 = 42;

/// The hand-off toast: `Queued <label> · <key> shows it` when it fits the
/// budget with the live `jobs.show` key, else `Queued <tool> · …` (UX
/// should-fix 11: the run is still named), else `Job queued · …`; the
/// key part is dropped when it is unbound or nothing fits with it.
pub fn queued_toast(label: &str, tool: &str) -> AppRequest {
    let mut texts: Vec<String> = [label, tool]
        .iter()
        .filter(|t| !t.is_empty())
        .map(|t| format!("Queued {t}"))
        .collect();
    texts.dedup();
    texts.push("Job queued".to_owned());
    AppRequest::ToastFit {
        texts,
        level: ToastLevel::Success,
        action: Box::new(Action::Jobs(crate::tools::jobs::actions::JobsCmd::Show)),
        verb: "shows it",
        quiet_on: None,
        background: false,
    }
}

/// [`queued_toast`] of a tool that connects directly while HEXE's own
/// requests go through the upstream proxy.
fn not_proxied(toast: AppRequest) -> AppRequest {
    match toast {
        AppRequest::ToastFit {
            mut texts,
            action,
            verb,
            quiet_on,
            background,
            ..
        } => {
            for t in &mut texts {
                t.push_str(" · not proxied");
            }
            AppRequest::ToastFit {
                texts,
                level: ToastLevel::Warn,
                action,
                verb,
                quiet_on,
                background,
            }
        }
        other => other,
    }
}

/// The right-column mark of an intrusive row.
pub const INTRUSIVE_TAG: &str = "! intrusive";
/// The right-column mark of a credential hinted for this host (S6).
pub const FOR_HOST_TAG: &str = "for this host";
/// A credential row run without a pick (palette) and more than one fits.
pub const PICK_CREDENTIAL: &str = "Pick a credential in the Run ▸ submenu";

/// One `Run ▸` row: the short reason of a blocked row (the whole one is
/// its info dialog), `! intrusive` on an intrusive one. A letter never
/// runs it (interaction.md §8 #10).
fn row(e: &ActionEntry, n: u16) -> Entry {
    // Escaped, not `·` (QA-157): `evil\u{202e}x`, as the Jobs table.
    let mut label = escaped_text(&e.def.label);
    if let Availability::Present {
        version: Some(v), ..
    } = &e.availability
    {
        label = format!(
            "{label} · {}",
            columns::fit(&columns::clean(v), VERSION_CELLS)
        );
    }
    let mut item = Item::new(Action::Target(TargetCmd::RunEntry(n)))
        .label(label)
        .starts_tool();
    if e.def.class == ActionClass::Intrusive {
        item = item.tag(INTRUSIVE_TAG);
    }
    // S6: an action that needs a credential opens a submenu of the
    // project's credentials (hinted ones first); each runs with it.
    if e.blocked_reason.is_none() && !e.credentials.is_empty() {
        let creds: Vec<Entry> = e
            .credentials
            .iter()
            .enumerate()
            .filter_map(|(k, c)| {
                let k = u16::try_from(k).ok()?;
                // UX §16.1 fix-now 6: label + who stay within
                // CRED_ROW_CELLS so the reason column still fits a
                // 60-column screen; the label gives way first.
                let who = if c.who == "—" {
                    String::new()
                } else {
                    format!(" · {}", columns::fit(&escaped_text(&c.who), CRED_WHO_CELLS))
                };
                let label_w = CRED_ROW_CELLS
                    .saturating_sub(u16::try_from(columns::cells(&who)).unwrap_or(u16::MAX))
                    .max(8);
                let mut it = Item::new(Action::Target(TargetCmd::RunEntryWith(n, k)))
                    .label(format!(
                        "{}{who}",
                        columns::fit(&escaped_text(&c.label), label_w)
                    ))
                    .starts_tool();
                if c.for_host {
                    it = it.tag(FOR_HOST_TAG);
                }
                Some(match &c.blocked_reason {
                    None => it.into(),
                    Some(why) => it.disabled_explained(short_reason(why)).into(),
                })
            })
            .collect();
        let label = format!("{} with", item.label);
        return Submenu::new(label, creds).into();
    }
    match &e.blocked_reason {
        None => item.into(),
        Some(why) => item.disabled_explained(short_reason(why)).into(),
    }
}

/// The info dialog of a blocked row (UX §15.11 #1) and what its Copy
/// button copies: the install command, the `[wordlists]` line, or the
/// whole reason. Copy is the default button.
pub fn info_dialog(
    label: &str,
    tool_id: &str,
    why: &BlockReason,
    tool: ToolId,
) -> (Dialog, (String, &'static str)) {
    let label = escaped_text(label);
    let tool_name = columns::clean(tool_id);
    let (title, message, command, after, prompt, copy, what, button) = match why {
        BlockReason::ToolMissing { hint, .. } => {
            let hint = columns::clean(hint);
            let cmd = hint.split("  (").next().unwrap_or(&hint).trim().to_owned();
            (
                format!("{tool_name} is not installed"),
                vec!["Install it, then open this menu again:".to_owned()],
                Some(hint.clone()),
                vec![format!("Or set [tools.{tool_name}] binary in config.toml")],
                "$ ",
                cmd,
                "install command",
                "Copy command",
            )
        }
        BlockReason::WordlistMissing { name } => {
            let name = columns::clean(name);
            let line = format!("{name} = \"/path/to/{name}.txt\"");
            (
                format!("{label} needs a wordlist"),
                vec![
                    "hexe ships no wordlists. Add one in Settings › Wordlists, or this line under [wordlists] in config.toml:"
                        .to_owned(),
                ],
                Some(line.clone()),
                vec![
                    "Saving reloads the config and enables the row · docs/CONFIG.md › [wordlists]"
                        .to_owned(),
                ],
                "",
                line,
                "config line",
                "Copy line",
            )
        }
        other => {
            let reason = columns::clean(&other.to_string());
            (
                format!("Can't run {label}"),
                vec![reason.clone()],
                None,
                Vec::new(),
                "$ ",
                reason,
                "reason",
                "Copy reason",
            )
        }
    };
    let mut d = Dialog::confirm(
        tool,
        columns::fit(&title, 50),
        message,
        "Enter copies · Esc closes".to_owned(),
        button,
        false,
    );
    d.cancel = "Close".to_owned();
    d.selected = Button::Confirm;
    d.accelerators = false;
    d.paragraphs = true;
    // Never filled (UX §15.12 #1): every variant may carry untrusted text
    // (a scanned host name in an UnsafeValue reason), drawn as is.
    d.fill = false;
    if let Some(c) = command {
        d = d.with_command(c, after);
        if let Some(code) = d.code.as_mut() {
            code.prompt = prompt;
        }
    }
    (d, (copy, what))
}

/// The info dialog of a disabled row or credential, and what its default
/// button does: the credential reasons lead somewhere (UX §16.1 fix-now
/// 5: `Add credential…` with Hosts prefilled, `Open Credentials`, `Edit
/// credential…` on the missing field); the rest copy their fix
/// ([`info_dialog`]). `cred` is the credential picked, if any.
pub fn blocked_dialog(
    label: &str,
    tool_id: &str,
    why: &BlockReason,
    host: &Host,
    cred: Option<hexe_core::creds::CredentialId>,
) -> (Dialog, InfoButton) {
    let follow = |message: Vec<String>, button: &str, keys: &str, f: InfoFollow| {
        let mut d = Dialog::confirm(
            ToolId::Target,
            columns::fit(&format!("Can't run {}", escaped_text(label)), 50),
            message,
            keys.to_owned(),
            button,
            false,
        );
        d.cancel = "Close".to_owned();
        d.selected = Button::Confirm;
        d.accelerators = false;
        d.paragraphs = true;
        (d, InfoButton::Follow(f))
    };
    let reason = columns::clean(&why.to_string());
    match (why, cred) {
        (BlockReason::NoCredentials | BlockReason::NoCredentialsOfKind(_), _) => {
            // UX §15.17 #2: a kind-limited row presets the form's Kind.
            let kind = match why {
                BlockReason::NoCredentialsOfKind(kinds) => kinds.first().copied(),
                _ => None,
            };
            let addr = host
                .addresses
                .first()
                .map(ToString::to_string)
                .or_else(|| host.hostnames.first().map(|h| h.name.clone()))
                .unwrap_or_default();
            let shown = escaped_text(&addr);
            let mut message = vec![reason];
            if !addr.is_empty() {
                message.push(format!(
                    "Add credential… fills in {shown} as its host hint."
                ));
            }
            follow(
                message,
                ADD_CREDENTIAL,
                "Enter adds one · Esc closes",
                InfoFollow::AddCredential {
                    hosts: addr,
                    host: shown,
                    kind,
                },
            )
        }
        (BlockReason::CredentialsUnavailable(_), _) => follow(
            vec![reason],
            OPEN_CREDENTIALS,
            "Enter opens Credentials · Esc closes",
            InfoFollow::OpenCredentials,
        ),
        (BlockReason::CredentialUnusable { why: what, .. }, Some(id)) => {
            let field = if what.contains("domain") && !what.contains("user name") {
                super::creds::CredField::Domain
            } else if what.contains("secret") {
                super::creds::CredField::Secret
            } else {
                super::creds::CredField::User
            };
            follow(
                vec![reason],
                EDIT_CREDENTIAL,
                "Enter edits it · Esc closes",
                InfoFollow::EditCredential { id, field },
            )
        }
        _ => {
            let (d, (text, what)) = info_dialog(label, tool_id, why, ToolId::Target);
            (d, InfoButton::Copy(text, what))
        }
    }
}

/// The `needs a wordlist` dialog (L3, QA-189): with a list `found` on this
/// system, `Use this list` saves it as the `[wordlists]` entry (J5 writer)
/// and `Choose file…` asks for another; without, `Choose file…` is the
/// default. Both point at Settings › Wordlists.
pub fn wordlist_dialog(
    label: &str,
    why: &BlockReason,
    found: Option<&str>,
) -> (Dialog, InfoAnswer) {
    let label = escaped_text(label);
    let (name, problem) = match why {
        BlockReason::WordlistMissing { name } => (name.clone(), None),
        BlockReason::WordlistInvalid { name, why } => (name.clone(), Some(*why)),
        _ => (String::new(), None),
    };
    let replace = problem.is_some();
    let shown = escaped_text(&name);
    let mut message = vec![match problem {
        None => "hexe ships no wordlists.".to_owned(),
        Some(p) => format!("The [wordlists] entry {shown} cannot be used: {p}."),
    }];
    let saved = format!(
        "It is saved as [wordlists] {shown} in config.toml · Settings › Wordlists lists them all."
    );
    let keys;
    let mut d = match found {
        Some(path) => {
            message.push("Found one on this system:".to_owned());
            // L3/L5 review M3: say what the default button does.
            let saved = format!(
                "Use this list saves it as [wordlists] {shown} in config.toml · Settings › Wordlists lists them all."
            );
            keys = "Enter uses it · C chooses a file · Esc closes";
            Dialog::confirm(
                ToolId::Target,
                columns::fit(&format!("{label} needs a wordlist"), 50),
                message,
                keys.to_owned(),
                "Use this list",
                false,
            )
            .with_command(path, vec![saved])
            .with_extra("Choose file…", 'c')
        }
        None => {
            message.push(
                "None was found in the usual places (SecLists, dirb). Choose a file:".to_owned(),
            );
            message.push(saved);
            keys = "Enter chooses a file · Esc closes";
            let mut d = Dialog::confirm(
                ToolId::Target,
                columns::fit(&format!("{label} needs a wordlist"), 50),
                message,
                keys.to_owned(),
                "Choose file…",
                false,
            );
            d.paragraphs = true;
            d
        }
    };
    if let Some(code) = d.code.as_mut() {
        code.prompt = "";
    }
    d.cancel = "Close".to_owned();
    d.selected = Button::Confirm;
    d.accelerators = false;
    d.fill = false;
    let choose = InfoFollow::ChooseWordlist {
        name: name.clone(),
        replace,
    };
    let answer = match found {
        Some(path) => InfoAnswer {
            button: InfoButton::UseWordlist {
                name,
                path: path.to_owned(),
                replace,
            },
            extra: Some(choose),
        },
        None => InfoAnswer {
            button: InfoButton::Follow(choose),
            extra: None,
        },
    };
    (d, answer)
}

/// Most cells of a credential row's label and ` · who` together.
pub const CRED_ROW_CELLS: u16 = 32;
/// Most cells of a credential row's `who`.
pub const CRED_WHO_CELLS: u16 = 16;

/// Row reason (≤ 19 cells): the keychain cannot be used (S6).
pub const NO_KEYCHAIN: &str = "no keychain";
/// Row reason: the project has no credential.
pub const NEEDS_CREDENTIALS: &str = "needs credentials";
/// Row reason: the action takes only NTLM hashes and the project has none.
pub const NEEDS_HASH: &str = "needs NTLM hash";
/// Row reason: the action takes only passwords and the project has none.
pub const NEEDS_PASSWORD: &str = "needs a password";
/// Row reason: the action takes only tokens and the project has none.
pub const NEEDS_TOKEN: &str = "needs a token";
/// Row reason: the action takes only key files and the project has none.
pub const NEEDS_KEY_FILE: &str = "needs a key file";
/// Row reason: run without a pick, and more than one fits.
pub const PICK_A_CREDENTIAL: &str = "pick a credential";
/// Row reason: the credential lacks what the action uses (at the limit).
pub const CREDENTIAL_UNUSABLE: &str = "credential unusable";

/// The `needs credentials` info dialog's button.
pub const ADD_CREDENTIAL: &str = "Add credential…";
/// The `no keychain` info dialog's button.
pub const OPEN_CREDENTIALS: &str = "Open Credentials";
/// The `credential unusable` info dialog's button.
pub const EDIT_CREDENTIAL: &str = "Edit credential…";

/// The fixed short reason behind a run-time one (also the batch rows, L10).
pub fn short_reason(why: &BlockReason) -> &'static str {
    match why {
        BlockReason::ToolMissing { .. } => "not installed",
        BlockReason::ToolUnchecked { .. } => CHECKING,
        BlockReason::UnsafeValue { .. } => "unsafe value",
        BlockReason::WordlistMissing { .. } | BlockReason::WordlistInvalid { .. } => "no wordlist",
        BlockReason::CredentialsUnavailable(_) => NO_KEYCHAIN,
        BlockReason::NoCredentials => NEEDS_CREDENTIALS,
        // UX §15.17 #2: name the kind when there is one.
        BlockReason::NoCredentialsOfKind(kinds) => match kinds.as_slice() {
            [CredKind::NtlmHash] => NEEDS_HASH,
            [CredKind::Password] => NEEDS_PASSWORD,
            [CredKind::Token] => NEEDS_TOKEN,
            [CredKind::KeyFile] => NEEDS_KEY_FILE,
            _ => NEEDS_CREDENTIALS,
        },
        BlockReason::CredentialRequired => PICK_A_CREDENTIAL,
        BlockReason::CredentialNotFound | BlockReason::CredentialUnusable { .. } => {
            CREDENTIAL_UNUSABLE
        }
        BlockReason::ScopeDenied { .. } => "excluded from scope",
        BlockReason::NoAddress => "no address",
        _ => "cannot run",
    }
}

/// The line before the command block of both confirm dialogs.
const RUNS: &str = "This exact command runs:";

/// The start of the argv warning of a `secret_in_argv` run (S6); the
/// line ends `· the log shows «cred:<label>»` ([`argv_warning`]).
pub const ARGV_WARNING: &str =
    "! Other local users can read the secret in the process list while this runs · hexe asks every run";

/// The argv warning for credential `label` (UX §16.1 fix-now 4).
pub fn argv_warning(label: &str) -> String {
    format!("{ARGV_WARNING} · the log shows «cred:{label}»")
}

/// Adds the run's credential lines (S6) to `message`; returns the index
/// of the argv warning, if any (drawn as a `warn` paragraph).
fn push_credential_lines(p: &PreparedAction, message: &mut Vec<String>) -> Option<u16> {
    let lines = credential_lines(p);
    let n = lines.len();
    let mut warn = None;
    for (i, l) in lines.into_iter().enumerate() {
        if p.secret_in_argv() && i + 1 == n && n > 1 {
            warn = u16::try_from(message.len()).ok();
        }
        message.push(l);
    }
    warn
}

/// What the run dialog says about the run's credential (S6): which one,
/// how its secret is passed, and the argv warning (last).
fn credential_lines(p: &PreparedAction) -> Vec<String> {
    let Some(c) = p.credential() else {
        return Vec::new();
    };
    let mut how: Vec<String> = Vec::new();
    if !c.file_args.is_empty() {
        how.push("in a 0600 file removed when it ends".to_owned());
    }
    if let Some(var) = &c.env {
        how.push(format!(
            "in an environment variable (${})",
            escaped_text(var)
        ));
    }
    if !c.argv_args.is_empty() {
        how.push("on the command line".to_owned());
    }
    let who = match (c.domain.is_empty(), c.username.is_empty()) {
        (_, true) => String::new(),
        (true, false) => format!(" ({})", escaped_text(&c.username)),
        (false, false) => format!(
            " ({}\\{})",
            escaped_text(&c.domain),
            escaped_text(&c.username)
        ),
    };
    let label = escaped_text(&c.label);
    let mut out = vec![format!(
        "Credential: {label}{who} · passed {}",
        how.join(" and ")
    )];
    if p.secret_in_argv() {
        out.push(argv_warning(&label));
    }
    out
}

/// The extra button that opens the argument editor (L5).
pub const EDIT_COMMAND: &str = "Edit command…";

/// Cells the buttons of a dialog may take (the widest dialog's row).
const DIALOG_ROW: u16 = 56;

/// `Edited for this project · E edits it again or resets it` (L5), or
/// the run-only note after the typed dialog's `Once` (G2).
fn push_edited_line(p: &PreparedAction, once: bool, message: &mut Vec<String>) {
    if p.edited() {
        message.push(if once { ONCE_NOTE } else { EDITED_NOTE }.to_owned());
    }
}

/// The line of a confirm whose command was edited (L5).
pub const EDITED_NOTE: &str = "Edited command (kept for this project) · E edits or resets it";

/// The confirm's note after `Once` in the typed Edit command (G2).
pub const ONCE_NOTE: &str = "Edited command (this run only) · E edits it again";

/// `Wordlist: common · W picks another` (L3), when there is a choice (the
/// path is in the command).
fn push_wordlist_line(p: &PreparedAction, message: &mut Vec<String>) {
    if let Some((name, _)) = p.wordlist() {
        message.push(format!(
            "Wordlist: {} · W picks another",
            escaped_text(name)
        ));
    }
}

/// `Active action on 192.0.2.10:445/tcp.`: what kind of run, and where.
fn class_lead(p: &PreparedAction) -> String {
    let class = match p.class() {
        ActionClass::Passive => "Passive",
        ActionClass::Active => "Active",
        ActionClass::Intrusive => "Intrusive",
    };
    format!("{class} action on {}.", p.target_label())
}

/// A block found at prepare time (the scope changed between menu and
/// run): `Not run · 192.0.2.10 is excluded from scope`, ≤ 44 cells.
fn blocked_toast(why: &BlockReason) -> String {
    match why {
        // Short enough for an IPv4 address and the verb in 44 cells.
        BlockReason::ScopeDenied { target } => not_run(&format!("{target} excluded from scope")),
        other => not_run(&other.to_string()),
    }
}

/// `Not run · <why>` within the toast budget (the reason is cut).
fn not_run(why: &str) -> String {
    format!(
        "Not run · {}",
        columns::fit(&columns::clean(why), TOAST_TEXT - 10)
    )
}

/// Which question a dialog asks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Question {
    /// Run against out-of-scope targets?
    ScopeOverride,
    /// Run this exact command?
    Command,
}

/// A run waiting for the user's answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunConfirm {
    prepared: PreparedAction,
    question: Question,
    /// What the dialog's extra buttons do, in order.
    extras: Vec<RunExtra>,
    /// Where job directories are made (the shown output path).
    job_root: std::path::PathBuf,
    /// The edit is for this run only (G2 `Once`).
    once: bool,
}

/// An extra button of a run confirm.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RunExtra {
    /// `Edit command…`: the argument list editor (L5).
    Edit,
    /// `Wordlist…`: pick another `[wordlists]` entry (L3).
    Wordlist,
    /// `[ ] Send my session (Cookie/Authorization) with each request`: a
    /// toggle row (L11).
    Session,
    /// `[ ] Record hits live through a private recorder`: a toggle row
    /// (L11b). Off (default) replays hits after the run.
    Live,
}

/// The session toggle's label (L11; L7's replay wording, UX §15.31 #1).
pub const USE_SESSION: &str = "Send my session (Cookie/Authorization) with each request";

/// The live-recording toggle's label (L11b): unticked replays hits after
/// the run (current behaviour), ticked records them live through a
/// private, scope-checked recorder.
pub const RECORD_LIVE: &str = "Record hits live through a private recorder";

/// The Don't-ask box's reason while the session is ticked (UX §15.31 #4).
pub const NOT_WITH_SESSION: &str = "not offered with a session";

/// The keys line's session part (UX §15.31 #3).
const SESSION_KEY: &str = "S sends session";

/// The keys line's live-recording part (UX §15.33 #3).
const LIVE_KEY: &str = "L records live";

/// The session lines of a run confirm (L11) and the index of the `warn`
/// one among them: where the template comes from (`Session in history:
/// #1234 GET /account · not sent`, ticked `Session: #1234 GET /account`)
/// and, ticked, who receives it (UX §15.31 #2): `Cookie, Authorization
/// sent to www.example with every request`. History text, escaped.
fn session_lines(p: &PreparedAction) -> (Vec<String>, Option<usize>) {
    let Some(offer) = p.session_offer() else {
        return (Vec::new(), None);
    };
    // A long path is cut: the line must not cost the confirm its fit.
    let what = format!(
        "{} {} {}",
        offer.id,
        columns::fit(&escaped_text(&offer.method), 10),
        columns::fit(&escaped_text(&offer.path), 32)
    );
    let Some(used) = p.session() else {
        return (vec![format!("Session in history: {what} · not sent")], None);
    };
    let host = used
        .origin
        .split_once("://")
        .map_or(used.origin.as_str(), |(_, rest)| rest)
        .trim_end_matches('/');
    let headers = if offer.carried.is_empty() {
        "The session".to_owned()
    } else {
        offer
            .carried
            .iter()
            .map(|c| escaped_text(c))
            .collect::<Vec<_>>()
            .join(", ")
    };
    (
        vec![
            format!("Session: {what}"),
            format!(
                "{headers} sent to {} with every request",
                escaped_text(host)
            ),
        ],
        Some(1),
    )
}

/// Adds the session lines to `message`; the `warn` line's index, if any.
fn push_session_lines(p: &PreparedAction, message: &mut Vec<String>) -> Option<u16> {
    let (lines, warn) = session_lines(p);
    let at = message.len();
    message.extend(lines);
    warn.and_then(|w| u16::try_from(at + w).ok())
}

/// The live-recording note (UX §15.33 #1), shown only when the toggle is
/// ticked: an honest account of what goes out and what is kept. Real
/// requests go out live as ffuf sends them; only this service's origin and
/// in-scope hits are recorded — anything else is dropped, never forwarded.
/// No "safe"/"nothing leaves" claims. Added to the command's optional
/// notes, so it gives way first on a small terminal.
fn live_line(p: &PreparedAction) -> Option<String> {
    let r = p.recorder()?;
    Some(format!(
        "Live: hits recorded as ffuf sends them · only {}:{} + in-scope kept; \
         off-origin/out-of-scope dropped, never forwarded",
        escaped_text(&r.host),
        r.port
    ))
}

/// The keys line of a confirm that offers the session and/or live
/// recording (UX §15.31 #3, §15.33 #3): `S sends session` and
/// `L records live` in every state, kept within the dialog's 56 cells, so
/// the droppable parts give way in order — the tail (`Esc cancels` first,
/// then `Space ticks`), then `E edits`, then the `L`/`S` hints (the toggle
/// rows still show their letters). The run action and Esc always stay.
fn toggle_keys(
    question: Question,
    intrusive: bool,
    dont_ask: bool,
    session: bool,
    live: bool,
) -> String {
    let lead = match (question, intrusive) {
        (Question::ScopeOverride, _) => "Tab, then Enter runs anyway",
        (Question::Command, true) => "Tab to Run, then Enter",
        (Question::Command, false) => "Enter runs",
    };
    let tail = match (question, intrusive, dont_ask) {
        (Question::Command, false, true) => Some("Space ticks"),
        (Question::Command, false, false) => Some("Esc cancels"),
        _ => None,
    };
    // (text, priority) in display order; the lowest priority is dropped
    // first until the whole line fits DIALOG_ROW.
    let mut parts: Vec<(&str, u8)> = vec![("E edits", 1)];
    if session {
        parts.push((SESSION_KEY, 3));
    }
    if live {
        parts.push((LIVE_KEY, 2));
    }
    if let Some(t) = tail {
        parts.push((t, 0));
    }
    loop {
        let line = std::iter::once(lead)
            .chain(parts.iter().map(|(t, _)| *t))
            .collect::<Vec<_>>()
            .join(" · ");
        if crate::ui::width(&line) <= DIALOG_ROW || parts.is_empty() {
            return line;
        }
        if let Some((idx, _)) = parts.iter().enumerate().min_by_key(|(_, (_, p))| *p) {
            parts.remove(idx);
        }
    }
}

/// The job directory's name as the confirm shows it: `tempfile` puts six
/// random characters after `hexe-job-` when the job starts.
pub const JOB_DIR_SHOWN: &str = "hexe-job-XXXXXX";

/// The note under a command whose inline secrets are masked (QA-201).
pub const SECRETS_NOTE: &str = "secrets shown as «redacted» · they still go to the tool";
/// While an upstream proxy is set: the tool is a program of its own.
pub const UPSTREAM_NOTE: &str = "Does not use the upstream proxy · connects directly";

/// The note under a command that writes `{output_file}` (QA-192).
pub const OUTPUT_NOTE: &str = "hexe-job-XXXXXX: the job's private folder, made when it starts";

/// The path `{output_file}` is shown as under `root` (QA-192): the real
/// job directory but for its random part; `$TMPDIR` when the engine has
/// not said where jobs go.
pub fn shown_output(root: &std::path::Path) -> String {
    let root = if root.as_os_str().is_empty() {
        "$TMPDIR".to_owned()
    } else {
        root.display().to_string()
    };
    format!("{}/{JOB_DIR_SHOWN}/output", root.trim_end_matches('/'))
}

/// What a run confirm shows besides the prepared action (L3/L5).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Shown {
    /// How many usable `[wordlists]` entries there are (two or more: the
    /// confirm offers `Wordlist…`).
    pub wordlists: usize,
    /// Where job directories are made.
    pub job_root: std::path::PathBuf,
    /// The edit is for this run only (G2 `Once`).
    pub once: bool,
}

/// What an answer leads to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RunStep {
    /// Queue it (S4). `remember`: also record "don't ask again"
    /// ([`crate::engine::actions::ActionsApi::trust`]).
    Run {
        /// The approved action.
        approved: Box<ApprovedAction>,
        /// The box was ticked (only ever on an offer).
        remember: bool,
    },
    /// The user said no; nothing runs.
    Cancelled,
    /// The approval was refused (a bug or a stale answer); nothing runs.
    Refused(ApprovalError),
}

/// How a run starts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RunStart {
    /// Nothing to ask: queue it.
    Approved(Box<ApprovedAction>),
    /// Show `dialog`; record `pending` under its id for the answer.
    Ask {
        /// The question waiting for the answer.
        pending: Box<RunConfirm>,
        /// The dialog to request ([`crate::tools::AppRequest::Confirm`]).
        dialog: Box<Dialog>,
    },
}

impl RunConfirm {
    /// The run approved at once when it needs no question, else the
    /// pending question and its dialog for `tool`.
    #[cfg_attr(not(test), allow(dead_code))] // tests build plain confirms
    pub fn start(prepared: PreparedAction, tool: ToolId) -> RunStart {
        Self::start_shown(prepared, tool, &Shown::default())
    }

    /// [`Self::start`] with what the confirm shows besides the command
    /// (the wordlist choice, L3).
    pub fn start_shown(prepared: PreparedAction, tool: ToolId, shown: &Shown) -> RunStart {
        // A choice to make asks even when the action is trusted.
        let choose = prepared.wordlist().is_some() && shown.wordlists > 1;
        // L11: so does a session template in history (the box is off by
        // default, so the run is the trusted one unless ticked).
        let session = prepared.session_offer().is_some();
        let question = if prepared.needs_scope_override() {
            Question::ScopeOverride
        } else if prepared.needs_command_confirmation() || choose || session {
            Question::Command
        } else {
            match prepared.clone().approve(Approval::default()) {
                Ok(a) => return RunStart::Approved(Box::new(a)),
                // Not expected after the checks above: ask rather than run.
                Err(_) => Question::Command,
            }
        };
        // L5: every confirm can edit the command before the run.
        let mut extras = vec![RunExtra::Edit];
        if choose {
            extras.push(RunExtra::Wordlist);
        }
        if session {
            extras.push(RunExtra::Session);
        }
        // L11b: an ffuf run can record its hits live through a private
        // recorder instead of replaying them after the run.
        if prepared.live_offered() {
            extras.push(RunExtra::Live);
        }
        let pending = Self {
            prepared,
            question,
            extras,
            job_root: shown.job_root.clone(),
            once: shown.once,
        };
        let dialog = pending.full_dialog(tool);
        RunStart::Ask {
            pending: Box::new(pending),
            dialog: Box::new(dialog),
        }
    }

    /// The confirm with its extra buttons (shown again when Esc leaves
    /// `Edit command…` or `Wordlist…`, review should-fix 1).
    pub fn full_dialog(&self, tool: ToolId) -> Dialog {
        let mut dialog = self.dialog(tool);
        // The long label while every button fits the dialog's row.
        let confirm = crate::ui::width(&format!("[ {} ]", dialog.confirm));
        let edit = if confirm + 17 + 13 + 10 + 9 <= DIALOG_ROW
            || !self.extras.contains(&RunExtra::Wordlist)
        {
            EDIT_COMMAND
        } else {
            "Edit…"
        };
        for e in &self.extras {
            dialog = match e {
                RunExtra::Edit => dialog.with_extra(edit, 'e'),
                RunExtra::Wordlist => dialog.with_extra("Wordlist…", 'w'),
                RunExtra::Session => {
                    dialog.with_toggle(USE_SESSION, 's', self.prepared.uses_session())
                }
                RunExtra::Live => {
                    dialog.with_toggle(RECORD_LIVE, 'l', self.prepared.records_live())
                }
            };
        }
        dialog
    }

    fn dialog(&self, tool: ToolId) -> Dialog {
        let p = &self.prepared;
        let label = escaped_text(p.label());
        // QA-192: the real output path (but for the job directory's random
        // part), never the `'{output_file}'` placeholder.
        // QA-201: inline secrets masked as the job shows them.
        let command = p.display_command_with_output(&shown_output(&self.job_root));
        let mut after = Vec::new();
        // The definition's note first (review should-fix 4); config text,
        // so escaped like every other value. QA-2997: not for an edited
        // command — the note describes the definition's own args, not the
        // command shown, so an edited confirm leaves it out.
        if let Some(note) = p.note().filter(|_| !p.edited()) {
            after.push(escaped_text(note));
        }
        // L11b UX §15.33 #1: when live recording is ticked, an honest line
        // about what goes out and what is kept. Droppable like the other
        // notes (it never costs a small terminal the confirm).
        if let Some(line) = live_line(p) {
            after.push(line);
        }
        if p.output_file().is_some() {
            after.push(OUTPUT_NOTE.to_owned());
        }
        // Both lines explain; neither may cost a small terminal the
        // confirm (QA-154): they are dropped first. The masked-secrets
        // line is not optional: it says the command shown is not all.
        let optional = after.len();
        if p.masks_secrets() {
            after.push(SECRETS_NOTE.to_owned());
        }
        if p.bypasses_upstream() {
            after.push(UPSTREAM_NOTE.to_owned());
        }
        let mut d = match self.question {
            Question::ScopeOverride => {
                let targets = p
                    .scope()
                    .targets
                    .iter()
                    .filter(|(_, d)| *d != hexe_core::tools::Decision::Allowed)
                    .map(|(t, _)| t.as_str())
                    .collect::<Vec<_>>()
                    .join(", ");
                // The class leads: an intrusive out-of-scope run is
                // approved by this one dialog.
                let mut message = vec![class_lead(p)];
                let mut exact = Vec::new();
                if !p.retargets().is_empty() {
                    // QA-153: as the Jobs confirm says it, exactly.
                    exact.push(message.len());
                    message.push(format!(
                        "Also points the run elsewhere: {}",
                        p.retargets().join(" · ")
                    ));
                }
                let title = if targets.is_empty() {
                    // Only the arguments need the override: the target
                    // itself is in scope, and the dialog says so.
                    let all = p
                        .scope()
                        .targets
                        .iter()
                        .map(|(t, _)| t.as_str())
                        .collect::<Vec<_>>()
                        .join(", ");
                    message.push(format!(
                        "In scope: {all} · hexe cannot check where those arguments go · runs only if you confirm (recorded)"
                    ));
                    format!("Run {label}?")
                } else {
                    // QA-175: the host's address may be in scope (its
                    // `● in scope` mark) while the action targets a name
                    // that is not; a name never inherits the address's
                    // verdict (it may resolve elsewhere), so say which.
                    let allowed = p
                        .scope()
                        .targets
                        .iter()
                        .filter(|(_, d)| *d == hexe_core::tools::Decision::Allowed)
                        .map(|(t, _)| t.as_str())
                        .collect::<Vec<_>>()
                        .join(", ");
                    // QA-2352: an address is not a name; say which one
                    // the command uses.
                    let addresses = p
                        .scope()
                        .targets
                        .iter()
                        .filter(|(_, d)| *d != hexe_core::tools::Decision::Allowed)
                        .all(|(t, _)| t.parse::<std::net::IpAddr>().is_ok());
                    let why = match (allowed.is_empty(), addresses) {
                        (true, _) => String::new(),
                        (false, true) => format!(
                            " The command connects to that address; only {allowed} is in scope."
                        ),
                        (false, false) => {
                            format!(" The action targets that name; only {allowed} is in scope.")
                        }
                    };
                    message.push(format!("{targets} is not in scope.{why} Running anyway is logged as a scope override, with your user name and the time."));
                    format!("Out of scope · run {label}?")
                };
                let warn = push_credential_lines(p, &mut message);
                push_edited_line(p, self.once, &mut message);
                if self.extras.contains(&RunExtra::Wordlist) {
                    push_wordlist_line(p, &mut message);
                }
                let session_warn = push_session_lines(p, &mut message);
                message.push(RUNS.to_owned());
                let keys = if p.session_offer().is_some() || p.live_offered() {
                    toggle_keys(
                        Question::ScopeOverride,
                        false,
                        false,
                        p.session_offer().is_some(),
                        p.live_offered(),
                    )
                } else {
                    "Tab to Run anyway, then Enter · E edits · Esc cancels".to_owned()
                };
                let mut d = Dialog::confirm(tool, title, Vec::new(), keys, "Run anyway", true)
                    .with_command(command, after);
                // Every line, uncapped: the review rule checks they fit.
                d.message = message;
                d.exact = exact;
                d.warn = warn.or(session_warn);
                d.selected = Button::Cancel;
                d.accelerators = false;
                d
            }
            Question::Command => {
                let intrusive = p.class() == ActionClass::Intrusive;
                let keys = if p.session_offer().is_some() || p.live_offered() {
                    toggle_keys(
                        Question::Command,
                        intrusive,
                        p.may_offer_dont_ask(),
                        p.session_offer().is_some(),
                        p.live_offered(),
                    )
                } else if intrusive {
                    "Tab to Run, then Enter · E edits · Esc cancels".to_owned()
                } else if p.may_offer_dont_ask() {
                    "Enter runs · E edits · Space ticks · Esc cancels".to_owned()
                } else {
                    "Enter runs · E edits · Esc cancels".to_owned()
                };
                // UX §15.31 #4: with the session ticked the box stays,
                // greyed, where "don't ask again" is otherwise offered.
                let greyed = p.uses_session()
                    && !intrusive
                    && !p.secret_in_argv()
                    && !p.edited()
                    && !p.needs_scope_override();
                let mut message = vec![class_lead(p)];
                if intrusive {
                    message.push(
                        "Intrusive actions can lock accounts or change data · hexe asks every time"
                            .to_owned(),
                    );
                }
                let warn = push_credential_lines(p, &mut message);
                push_edited_line(p, self.once, &mut message);
                if self.extras.contains(&RunExtra::Wordlist) {
                    push_wordlist_line(p, &mut message);
                }
                let session_warn = push_session_lines(p, &mut message);
                message.push(RUNS.to_owned());
                let mut d = Dialog::confirm(
                    tool,
                    format!("Run {label}?"),
                    Vec::new(),
                    keys,
                    "Run",
                    intrusive,
                )
                .with_command(command, after);
                d.message = message;
                d.warn = warn.or(session_warn);
                if intrusive {
                    d.selected = Button::Cancel;
                    d.accelerators = false;
                }
                if p.may_offer_dont_ask() {
                    d = d.with_check(DONT_ASK_AGAIN);
                } else if greyed {
                    d = d.with_check_disabled(DONT_ASK_AGAIN, NOT_WITH_SESSION);
                }
                d
            }
        };
        if let Some(c) = d.code.as_mut() {
            c.optional = optional;
        }
        // Confirmable only while shown in full (QA-154).
        d.review = true;
        // UX §15.31 #4 / §15.33: toggling the session or live recording
        // shows the dialog again in place (its top stays put).
        d.anchor_top = p.session_offer().is_some() || p.live_offered();
        d
    }

    /// The step after the user answered (`checked`: the dialog's box).
    pub fn answer(self, confirmed: bool, checked: bool) -> RunStep {
        if !confirmed {
            return RunStep::Cancelled;
        }
        let remember =
            checked && self.question == Question::Command && self.prepared.may_offer_dont_ask();
        let approval = match self.question {
            // The override dialog shows the command too.
            Question::ScopeOverride => Approval {
                command_confirmed: true,
                scope_override: Some(ScopeOverride::now(&self.prepared)),
            },
            Question::Command => Approval {
                command_confirmed: true,
                scope_override: None,
            },
        };
        match self.prepared.approve(approval) {
            Ok(approved) => RunStep::Run {
                approved: Box::new(approved),
                remember,
            },
            Err(e) => RunStep::Refused(e),
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use std::cell::RefCell;
    use std::collections::BTreeMap;
    use std::path::PathBuf;
    use std::rc::Rc;
    use std::time::SystemTime;

    use hexe_core::actions::{ActionRegistry, Availability, PrepareEnv, TrustedActions};
    use hexe_core::assets::{Host, HostId, Proto, Service, ServiceId};
    use hexe_core::tools::{AlwaysAllow, AlwaysConfirm, TargetPolicy};

    use super::*;
    use crate::action::Action;
    use crate::dialog::{check_toggle, DialogId, Outcome};
    use crate::hit::HitTarget;
    use crate::testkit::{assert_screen, App};
    use crate::tools::{AppRequest, PaneSet, PaneSpec, Split, ToolCx, ToolView};

    const INTRUSIVE: &str = "[[actions]]\nid = \"u.spray\"\nlabel = \"nxc: password spray\"\ntool = \"nxc\"\nclass = \"intrusive\"\nmatch = { any = true }\nargs = [\"smb\", \"{ip}\", \"-u\", \"users.txt\"]\n
[[actions]]
id = \"http.qa.retarget\"
label = \"qa: retargeting ffuf\"
tool = \"ffuf\"
class = \"active\"
match = { any = true }
args = [\"-u\", \"{scheme}://{ip}:{port}/FUZZ\", \"-x\", \"http://127.0.0.1:8080\", \"-H\", \"Host: evil.test\"]
output = \"none\"

[[actions]]
id = \"u.hostile\"
label = \"evil\\u202E\\u200Bx\"
tool = \"nxc\"
class = \"active\"
match = { any = true }
args = [\"smb\", \"{ip}\"]
";

    fn host() -> Host {
        Host {
            id: HostId(1),
            addresses: vec!["192.0.2.10".parse().unwrap()],
            mac: None,
            hostnames: Vec::new(),
            os: None,
            os_accuracy: None,
            os_cpe: Vec::new(),
            state: "up".into(),
            scripts: Vec::new(),
            first_seen: SystemTime::UNIX_EPOCH,
            last_seen: SystemTime::UNIX_EPOCH,
            last_import: None,
            notes: String::new(),
        }
    }

    fn smb() -> Service {
        Service {
            source: None,
            id: ServiceId(3),
            host_id: HostId(1),
            proto: Proto::Tcp,
            port: 445,
            state: "open".into(),
            name: Some("microsoft-ds".into()),
            product: None,
            version: None,
            extrainfo: None,
            ostype: None,
            tunnel: None,
            cpe: Vec::new(),
            scripts: Vec::new(),
            first_seen: SystemTime::UNIX_EPOCH,
            last_seen: SystemTime::UNIX_EPOCH,
            last_import: None,
            seen_in_last_import: true,
        }
    }

    fn prepared(id: &str, policy: &dyn TargetPolicy, trusted: bool) -> PreparedAction {
        prepared_on(id, policy, trusted, &host())
    }

    fn prepared_on(
        id: &str,
        policy: &dyn TargetPolicy,
        trusted: bool,
        on: &Host,
    ) -> PreparedAction {
        let reg = ActionRegistry::load(Some(INTRUSIVE), &BTreeMap::new()).unwrap();
        let mut tools = BTreeMap::new();
        for tool in ["nxc", "ffuf"] {
            tools.insert(
                tool.to_owned(),
                Availability::Present {
                    path: PathBuf::from(format!("/usr/bin/{tool}")),
                    version: None,
                },
            );
        }
        let mut wordlists = BTreeMap::new();
        wordlists.insert(
            "common".to_owned(),
            PathBuf::from("/home/tester/wordlists/seclists/Discovery/Web-Content/common.txt"),
        );
        let service = if id.starts_with("http.") {
            let mut s = smb();
            s.port = 8443;
            s.name = Some("http".into());
            s.tunnel = Some(hexe_core::assets::Tunnel::Ssl);
            s
        } else {
            smb()
        };
        let mut t = TrustedActions::new();
        if trusted {
            let d = reg.get(id).unwrap();
            let program = PathBuf::from(format!("/usr/bin/{}", d.tool));
            let wordlist = d.wordlist.as_ref().and_then(|w| wordlists.get(w));
            let key =
                hexe_core::actions::trust_key(d, &program, wordlist.map(PathBuf::as_path), None);
            t.trust(&d.id, &key, d.class);
        }
        let env = PrepareEnv {
            session: None,
            policy,
            tools: &tools,
            wordlists: &wordlists,
            wordlist_problems: &std::collections::BTreeMap::new(),
            trusted: &t,
            creds: hexe_core::actions::CredEnv::NONE,
        };
        reg.prepare(id, on, &service, &env).unwrap()
    }

    #[test]
    fn long_commands_are_shown_in_full() {
        let p = prepared("http.ffuf.common", &AlwaysAllow, false);
        let (mut app, _, _) = app_with_dialog(p.clone());
        assert_screen!(app, "run_long_command");
        // The dialog's text, its rows joined (wrapping may split anywhere).
        let screen: String = app
            .screen()
            .lines()
            .filter_map(|l| {
                let (_, rest) = l.split_once('┃')?;
                let (body, _) = rest.rsplit_once('┃')?;
                Some(body.trim().to_owned())
            })
            .collect();
        for arg in &p.spec().args {
            // QA-192: `{output_file}` is shown as the job's path.
            let arg = if arg == hexe_core::jobs::OUTPUT_FILE {
                "$TMPDIR/hexe-job-XXXXXX/output"
            } else {
                arg.as_str()
            };
            assert!(screen.contains(arg), "{arg} missing:\n{}", app.screen());
        }
        app.resize(120, 40);
        assert!(app.screen().contains("[ ] Don't ask again"));
    }

    /// The question `start` asks (panics if it asks none).
    fn ask(p: PreparedAction, tool: ToolId) -> (RunConfirm, Dialog) {
        match RunConfirm::start(p, tool) {
            RunStart::Ask { pending, dialog } => (*pending, *dialog),
            RunStart::Approved(a) => panic!("approved without asking: {a:?}"),
        }
    }

    #[test]
    fn trusted_in_scope_runs_without_a_question() {
        let p = prepared("smb.nxc.info", &AlwaysAllow, true);
        let RunStart::Approved(a) = RunConfirm::start(p, ToolId::Target) else {
            panic!("asked");
        };
        assert_eq!(a.scope_override(), None);
    }

    #[test]
    fn first_run_shows_the_exact_command_and_offers_dont_ask() {
        let p = prepared("smb.nxc.info", &AlwaysAllow, false);
        let cmd = p.display_command().to_owned();
        assert_eq!(cmd, "/usr/bin/nxc smb 192.0.2.10 --port 445");
        let (pending, d) = ask(p, ToolId::Target);
        assert_eq!(d.command(), Some(cmd.as_str()));
        assert_eq!(
            d.message,
            [
                "Active action on 192.0.2.10:445/tcp.",
                "This exact command runs:"
            ]
        );
        assert_eq!(
            d.check.as_ref().map(|c| c.label.as_str()),
            Some(DONT_ASK_AGAIN)
        );
        assert!(!d.checked());
        assert_eq!(d.selected, Button::Confirm);
        assert!(!d.destructive);
        assert_eq!(pending.clone().answer(false, true), RunStep::Cancelled);
        match pending.clone().answer(true, true) {
            RunStep::Run { approved, remember } => {
                assert!(remember);
                assert_eq!(approved.prepared().display_command(), cmd);
            }
            other => panic!("{other:?}"),
        }
        assert!(matches!(
            pending.answer(true, false),
            RunStep::Run {
                remember: false,
                ..
            }
        ));
    }

    #[test]
    fn intrusive_always_asks_destructively_without_dont_ask() {
        // Even with a (forged) trusted entry.
        let p = prepared("u.spray", &AlwaysAllow, true);
        let (pending, mut d) = ask(p, ToolId::Target);
        assert!(d.check.is_none());
        assert!(d.destructive);
        assert_eq!(d.selected, Button::Cancel);
        assert!(!d.accelerators);
        // Enter on the default cancels; `y` does nothing.
        let mut copy = d.clone();
        assert_eq!(copy.handle(&Action::Confirm), Outcome::Cancelled);
        let y = Action::Key(crate::keymap::KeyChord::new(
            crate::keymap::Mods::NONE,
            crate::keymap::chord::Key::Char('y'),
        ));
        assert_eq!(d.handle(&y), Outcome::Open);
        // Space has no box to toggle.
        assert_eq!(d.handle(&check_toggle()), Outcome::Open);
        assert!(!d.checked());
        assert!(matches!(
            pending.answer(true, true),
            RunStep::Run {
                remember: false,
                ..
            }
        ));
    }

    #[test]
    fn out_of_scope_asks_for_a_logged_override() {
        let p = prepared("smb.nxc.info", &AlwaysConfirm, true);
        let (pending, mut d) = ask(p, ToolId::Target);
        assert!(d.check.is_none(), "an override is never remembered");
        assert!(d.destructive);
        assert_eq!(d.selected, Button::Cancel);
        assert!(!d.accelerators);
        assert!(d
            .message
            .iter()
            .any(|m| m.contains("192.0.2.10 is not in scope")));
        assert_eq!(d.command(), Some("/usr/bin/nxc smb 192.0.2.10 --port 445"));
        assert!(d.message[0].starts_with("Active action on "));
        assert_eq!(d.handle(&Action::FocusNext), Outcome::Open);
        assert_eq!(d.selected, Button::Confirm);
        match pending.answer(true, true) {
            RunStep::Run { approved, remember } => {
                assert!(!remember);
                let o = approved.scope_override().unwrap();
                assert_eq!(o.targets, ["192.0.2.10"]);
                assert!(!o.by.is_empty());
            }
            other => panic!("{other:?}"),
        }
    }

    /// Allows one host, asks for every other.
    #[derive(Debug)]
    struct Only(&'static str);

    impl TargetPolicy for Only {
        fn check(&self, host: &str) -> hexe_core::tools::Decision {
            if host == self.0 {
                hexe_core::tools::Decision::Allowed
            } else {
                hexe_core::tools::Decision::NeedsConfirmation
            }
        }
    }

    /// QA-175: an in-scope address with an out-of-scope name the action
    /// targets: the confirm says the name is what is out of scope.
    #[test]
    fn an_out_of_scope_name_on_an_in_scope_address_says_which() {
        let mut h = host();
        h.hostnames.push(hexe_core::assets::Hostname {
            name: "app.test".into(),
            source: hexe_core::assets::HostnameSource::User,
            validated: true,
        });
        let p = prepared_on("http.ffuf.common", &Only("192.0.2.10"), true, &h);
        let (_, d) = ask(p, ToolId::Target);
        assert!(
            d.message.iter().any(|m| m.starts_with(
                "app.test is not in scope. The action targets that name; only 192.0.2.10 is in scope."
            )),
            "{:?}",
            d.message
        );
        // Out of scope altogether: no such note.
        let (_, d) = ask(
            prepared("smb.nxc.info", &AlwaysConfirm, true),
            ToolId::Target,
        );
        assert!(!d.message.iter().any(|m| m.contains("targets that name")));
    }

    type Got = Rc<RefCell<Vec<(DialogId, bool, bool)>>>;

    /// Records the answers it gets, with the checkbox.
    #[derive(Debug)]
    struct Recorder {
        panes: PaneSet,
        got: Got,
    }

    const PANES: &[PaneSpec] = &[PaneSpec {
        title: "Recorder",
        context: crate::keymap::Context::List,
        empty: &["recorder"],
        hints: &[],
    }];

    impl ToolView for Recorder {
        fn tree(&self) -> crate::dispatch::LensTree {
            // ST6.2: a test probe's tree stands for its pane chain.
            crate::dispatch::chain_tree("probe", "Probe", &self.focus_chain())
        }

        fn id(&self) -> ToolId {
            ToolId::Logger
        }
        fn panes(&self) -> &PaneSet {
            &self.panes
        }
        fn panes_mut(&mut self) -> &mut PaneSet {
            &mut self.panes
        }
        crate::tools::modal_self!();
    }

    impl crate::tools::Modal for Recorder {
        fn on_dialog(&mut self, id: DialogId, confirmed: bool, _cx: &mut ToolCx) {
            self.got.borrow_mut().push((id, confirmed, false));
        }
        fn on_dialog_checked(
            &mut self,
            id: DialogId,
            confirmed: bool,
            checked: bool,
            _cx: &mut ToolCx,
        ) {
            self.got.borrow_mut().push((id, confirmed, checked));
        }
    }

    fn app_with_dialog(p: PreparedAction) -> (App, DialogId, Got) {
        let got: Got = Rc::new(RefCell::new(Vec::new()));
        let mut app = App::sized(80, 24);
        app.install(Box::new(Recorder {
            panes: PaneSet::new(PANES, Split::Rows(&[100])),
            got: got.clone(),
        }));
        let (_, d) = ask(p, ToolId::Logger);
        let id = d.id;
        app.request(AppRequest::Confirm(Box::new(d)));
        (app, id, got)
    }

    #[test]
    fn dont_ask_box_by_keyboard_reaches_the_tool() {
        let (mut app, id, got) = app_with_dialog(prepared("smb.nxc.info", &AlwaysAllow, false));
        assert_screen!(app, "run_first_confirm");
        app.keys("space");
        assert!(
            app.screen().contains("[x] Don't ask again"),
            "{}",
            app.screen()
        );
        app.keys("space space enter");
        assert_eq!(*got.borrow(), [(id, true, true)]);
    }

    #[test]
    fn dont_ask_box_by_mouse_reaches_the_tool() {
        let (mut app, id, got) = app_with_dialog(prepared("smb.nxc.info", &AlwaysAllow, false));
        let (x, y) = app.find(|t| *t == HitTarget::ReleaseButton(Box::new(check_toggle())));
        app.click(x, y);
        assert!(
            app.screen().contains("[x] Don't ask again"),
            "{}",
            app.screen()
        );
        let (x, y) = app.find(|t| *t == HitTarget::ReleaseButton(Box::new(Action::Confirm)));
        app.click(x, y);
        assert_eq!(*got.borrow(), [(id, true, true)]);
    }

    #[test]
    fn unticked_box_answers_through_on_dialog() {
        let (mut app, id, got) = app_with_dialog(prepared("smb.nxc.info", &AlwaysAllow, false));
        app.keys("enter");
        assert_eq!(*got.borrow(), [(id, true, false)]);
    }

    #[test]
    fn scope_override_dialog_defaults_to_cancel() {
        let (mut app, id, got) = app_with_dialog(prepared("smb.nxc.info", &AlwaysConfirm, false));
        assert_screen!(app, "run_scope_override");
        app.keys("y");
        assert!(got.borrow().is_empty(), "no accelerator");
        app.keys("enter");
        assert_eq!(*got.borrow(), [(id, false, false)], "Enter cancels");
    }

    /// QA-153: retargeting arguments in an in-scope action get the
    /// destructive confirm with the Jobs wording, Cancel by default, and
    /// never "don't ask again", even when the action was trusted.
    #[test]
    fn retargeting_arguments_get_the_destructive_confirm() {
        let p = prepared("http.qa.retarget", &AlwaysAllow, true);
        let (pending, mut d) = ask(p, ToolId::Target);
        assert_eq!(d.title, "Run qa: retargeting ffuf?");
        assert!(d.check.is_none(), "never don't ask again");
        assert!(d.destructive);
        assert_eq!(d.selected, Button::Cancel);
        assert!(!d.accelerators);
        assert!(d.review);
        assert!(
            d.message.contains(
                &"Also points the run elsewhere: -x http://127.0.0.1:8080 · -H Host: evil.test"
                    .to_owned()
            ),
            "{:?}",
            d.message
        );
        assert!(
            d.message.iter().any(|m| m
                .starts_with("In scope: 192.0.2.10 · hexe cannot check where those arguments go")),
            "{:?}",
            d.message
        );
        assert_eq!(
            d.handle(&Action::Confirm),
            Outcome::Cancelled,
            "Enter cancels"
        );
        match pending.answer(true, true) {
            RunStep::Run { approved, remember } => {
                assert!(!remember);
                assert!(approved.scope_override().is_some(), "recorded");
                assert_eq!(
                    approved.job_request().meta.scope.decision,
                    hexe_core::tools::Decision::NeedsConfirmation
                );
            }
            other => panic!("{other:?}"),
        }
        let (mut app, _, _) = app_with_dialog(prepared("http.qa.retarget", &AlwaysAllow, false));
        app.resize(100, 30);
        assert_screen!(app, "run_retargeting_confirm");
    }

    /// QA-154: a confirm the terminal cannot show in full says so and
    /// only cancels; Enter, `y` and a click where Run was do nothing.
    #[test]
    fn a_too_small_confirm_cannot_be_confirmed() {
        let (mut app, id, got) = app_with_dialog(prepared("smb.nxc.info", &AlwaysAllow, false));
        let (rx, ry) = app.find(|t| *t == HitTarget::ReleaseButton(Box::new(Action::Confirm)));
        app.resize(20, 8);
        let screen = app.screen();
        assert!(screen.contains("Terminal too"), "{screen}");
        assert!(!screen.contains("[ Run ]"), "{screen}");
        assert!(!screen.contains("cut to fit"), "{screen}");
        app.keys("enter y space enter");
        app.click(rx.min(19), ry.min(7));
        assert!(
            got.borrow().is_empty(),
            "nothing confirmed: {:?}",
            got.borrow()
        );
        assert_screen!(app, "run_confirm_too_small_20x8");
        // Back at a size that shows it all, it is the same dialog again.
        app.resize(80, 24);
        assert!(app.screen().contains("[ Run ]"), "{}", app.screen());
        app.resize(20, 8);
        app.keys("esc");
        assert_eq!(*got.borrow(), [(id, false, false)]);

        // The scope override confirm too; Cancel by the mouse works.
        let (mut app, id, got) = app_with_dialog(prepared("smb.nxc.info", &AlwaysConfirm, false));
        app.resize(40, 12);
        app.keys("tab enter");
        assert!(got.borrow().is_empty());
        let (x, y) = app.find(|t| *t == HitTarget::ReleaseButton(Box::new(Action::Cancel)));
        app.click(x, y);
        assert_eq!(*got.borrow(), [(id, false, false)]);
    }

    /// QA-157: bidi and zero-width characters in a label are escaped in
    /// the submenu row, the confirm title and the queued toast, not `·`.
    #[test]
    fn hostile_labels_are_escaped_not_dotted() {
        const SHOWN: &str = "evil\\u{202e}\\u{200b}x";
        let p = prepared("u.hostile", &AlwaysAllow, false);
        assert_eq!(p.label(), "evil\u{202e}\u{200b}x");
        let (_, d) = ask(p.clone(), ToolId::Target);
        assert_eq!(d.title, format!("Run {SHOWN}?"));
        let entry = ActionEntry {
            def: ActionRegistry::load(Some(INTRUSIVE), &BTreeMap::new())
                .unwrap()
                .get("u.hostile")
                .unwrap()
                .clone(),
            availability: Availability::Present {
                path: PathBuf::from("/usr/bin/nxc"),
                version: None,
            },
            blocked_reason: None,
            credentials: Vec::new(),
        };
        assert_eq!(row(&entry, 0).label(), SHOWN);
        // Too long with its escapes for the toast budget: the tool name.
        match queued_toast(&escaped_text(p.label()), "nxc") {
            AppRequest::ToastFit {
                texts,
                action,
                verb,
                ..
            } => {
                // QA-146: the key in the suffix is derived live from
                // `jobs.show`, so it stays correct after the no-ALT remap
                // (never a hardcoded chord). Here it is faked for the fit
                // check only.
                assert_eq!(
                    *action,
                    Action::Jobs(crate::tools::jobs::actions::JobsCmd::Show)
                );
                assert_eq!(verb, "shows it");
                let t = crate::toast::first_fit(
                    &texts,
                    ToastLevel::Success,
                    Some("M-Sh-J"),
                    "shows it",
                );
                assert_eq!(t, "Queued nxc · M-Sh-J shows it");
            }
            other => panic!("{other:?}"),
        }
        match queued_toast(&escaped_text("e\u{202e}x"), "") {
            AppRequest::ToastFit { texts, .. } => {
                assert_eq!(texts, ["Queued e\\u{202e}x", "Job queued"]);
            }
            other => panic!("{other:?}"),
        }
    }

    /// QA-152: the log line of a queued action masks an inline secret.
    #[test]
    fn the_logged_command_masks_inline_secrets() {
        let reg = ActionRegistry::load(
            Some("[[actions]]\nid = \"qa.secret\"\nlabel = \"qa\"\ntool = \"nxc\"\nclass = \"active\"\nmatch = { any = true }\nargs = [\"-H\", \"Authorization: Bearer CANARY-1\", \"{ip}\"]\n"),
            &BTreeMap::new(),
        )
        .unwrap();
        let mut tools = BTreeMap::new();
        tools.insert(
            "nxc".to_owned(),
            Availability::Present {
                path: PathBuf::from("/usr/bin/nxc"),
                version: None,
            },
        );
        let t = TrustedActions::new();
        let env = PrepareEnv {
            session: None,
            policy: &AlwaysAllow,
            tools: &tools,
            wordlists: &BTreeMap::new(),
            wordlist_problems: &std::collections::BTreeMap::new(),
            trusted: &t,
            creds: hexe_core::actions::CredEnv::NONE,
        };
        let p = reg.prepare("qa.secret", &host(), &smb(), &env).unwrap();
        let (_, d) = ask(p.clone(), ToolId::Target);
        // QA-201 (supersedes "shown to confirm"): masked as the job shows
        // it, with a note that the tool still gets it.
        assert!(
            !d.command().unwrap().contains("CANARY"),
            "{:?}",
            d.command()
        );
        assert!(d
            .code
            .as_ref()
            .unwrap()
            .after
            .contains(&SECRETS_NOTE.to_owned()));
        assert!(!p.redacted_command().contains("CANARY"));
        assert!(p.redacted_command().contains("Authorization: «redacted»"));
    }

    /// UPSTREAM-PROXY: a tool is a program of its own; while HEXE's own
    /// requests go through a proxy the confirm says the tool's do not.
    #[test]
    fn the_confirm_says_that_the_tool_goes_direct() {
        for bypasses in [false, true] {
            let p =
                prepared("http.ffuf.common", &AlwaysAllow, false).with_upstream_bypass(bypasses);
            let (_, d) = ask(p, ToolId::Target);
            let after = &d.code.as_ref().unwrap().after;
            assert_eq!(after.contains(&UPSTREAM_NOTE.to_owned()), bypasses);
        }
        // A trusted one asks nothing: its toast says it.
        match not_proxied(queued_toast("ffuf: common paths", "ffuf")) {
            AppRequest::ToastFit { texts, level, .. } => {
                assert_eq!(level, ToastLevel::Warn);
                let t = crate::toast::first_fit(&texts, level, None, "shows it");
                assert_eq!(t, "Queued ffuf: common paths · not proxied");
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn palette_entry_explains_why_it_is_unavailable() {
        let mut app = App::sized(80, 24);
        app.act(Action::Target(
            crate::tools::target::actions::TargetCmd::RunAction,
        ));
        // The Map's surface: nothing is selected before it is shown.
        assert_eq!(app.toast(), "Select a host, service or path first");
    }
}
