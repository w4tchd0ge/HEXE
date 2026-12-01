//! "Scan with nmap…" (L9): the form, the host menu's `Rescan host ▸` and
//! the run between them and the job queue.
//!
//! The form (`n` in Services, the empty state's `[ Scan with nmap… ]`,
//! the palette) has a target field, filled with the scope's include
//! rules' hosts and CIDR blocks ([`hexe_core::actions::scope_targets`]),
//! and the four profiles ([`SCAN_PROFILES`]), each with its exact
//! arguments. `Rescan host ▸` lists the same profiles for one host's
//! addresses ([`hexe_core::actions::host_targets`]).
//!
//! A run is checked as the Tools form checks one (every target
//! validated, an excluded one refused before anything is asked), then
//! nmap is looked up (the engine's cached `Run ▸` lookup): missing, the
//! usual `nmap is not installed` dialog with its install command; found,
//! the Tools form's exact-command confirm ([`crate::tools::jobs::run_dialog`],
//! the scope gate with its recorded override, a warning when a root-only
//! profile runs without root). The confirmed job goes to the engine,
//! which checks the scope once more ([`TargetApi::jobs_submit`]); its
//! output is imported into Services when it ends (L1).

use std::path::PathBuf;

use hexe_core::actions::{
    prepare_scan, running_as_root, scope_targets, Availability, ScanProfile, ScopeTargets,
    SCAN_PROFILES,
};
use hexe_core::assets::HostId;
use hexe_core::jobs::{JobRequest, ScopeOverride};
use hexe_core::scope::Scope;
use hexe_core::tools::Decision;

use super::actions::TargetCmd;
use super::api::TargetApi;
use crate::action::Action;
use crate::dialog::{DialogId, Questions};
use crate::engine::actions::ActionsReply;
use crate::engine::RequestId;
use crate::keymap::chord::Key;
use crate::keymap::Mods;
use crate::menu::{Entry, Item};
use crate::toast::ToastLevel;
use crate::tools::proxy::columns;
use crate::tools::recast::input::{InputOutcome, LineInput};
use crate::tools::{AppRequest, ToolCx, ToolId};
use crate::ui::escape::escaped_text;

/// The form's title.
pub const TITLE: &str = "Scan with nmap";
/// The source line when no include rule exists.
pub const NO_INCLUDE: &str = "No include rule · add scope first, or type a target";
/// The source line when the include rules name no host or block.
pub const NO_HOST_RULE: &str = "No host or CIDR in the include rules · type a target";
/// The form's key line.
pub const KEYS: &str = "Enter reviews · ↑↓ profile · Tab target/profiles · Esc cancels";
/// The form's state line when nothing else is to say (UX §15.26 #1).
pub const NEXT: &str = "Runs as a job after you review the command";
/// The form's line while nmap is looked up.
pub const CHECKING: &str = "Checking for nmap…";
/// The confirm's warning for a root-only profile run without root.
pub const ROOT_WARNING: &str =
    "! This profile needs root · hexe is not running as root, so nmap stops at once";
/// The tool id nmap is looked up by.
const NMAP: &str = "nmap";
/// The submenu's label.
pub const RESCAN: &str = "Rescan host";
/// Reason on `Rescan host ▸` rows for a host with no address or name.
pub const NO_ADDRESS: &str = "no address";

/// The review error when the pasted target list was cut at the field's cap
/// (QA-371): a clear message instead of validating a cut-off address.
pub fn too_long_error() -> String {
    format!(
        "the target list is too long · it is cut at {} characters, so scan fewer hosts at a time",
        crate::tools::recast::input::MAX_INPUT_CHARS
    )
}

/// Whether nmap is installed, as last looked up.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum Nmap {
    /// Not looked up yet.
    #[default]
    Unknown,
    /// Found here.
    Present(PathBuf),
    /// Not installed; how to get it.
    Missing(String),
}

/// What a key or click did to the form.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FormOutcome {
    /// Still open.
    Open,
    /// Review the command of the selected profile.
    Review,
    /// Closed.
    Cancel,
}

/// Where the form's keys go (UX §15.26 #2): typing goes to the target
/// field only while it has focus; `↑`/`↓` pick a profile either way.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ScanFocus {
    /// The target field (a caret, `Target ›`, a dimmed `▸`).
    #[default]
    Target,
    /// The profile list (a bright `▸`, no caret).
    Profiles,
}

/// The "Scan with nmap…" form.
#[derive(Debug, Clone)]
pub struct ScanForm {
    /// Where the keys go.
    pub focus: ScanFocus,
    /// The targets, space separated.
    pub target: LineInput,
    /// The selected profile (index into [`SCAN_PROFILES`]).
    pub profile: usize,
    /// What the scope's include rules gave.
    pub from_scope: ScopeTargets,
    /// Why the last review was refused.
    pub error: Option<String>,
    /// nmap is being looked up for a review.
    pub waiting: bool,
}

impl ScanForm {
    /// The form with the target from `scope`'s include rules.
    pub fn new(scope: &Scope) -> Self {
        let from_scope = scope_targets(scope);
        Self {
            focus: ScanFocus::Target,
            target: LineInput::new(&from_scope.targets.join(" ")),
            profile: 0,
            from_scope,
            error: None,
            waiting: false,
        }
    }

    /// The selected profile.
    pub fn selected(&self) -> &'static ScanProfile {
        SCAN_PROFILES.get(self.profile).unwrap_or(&SCAN_PROFILES[0])
    }

    /// The targets typed.
    pub fn targets(&self) -> Vec<String> {
        hexe_core::actions::split_targets(self.target.text())
    }

    /// Where the target came from (under the field) and whether it is a
    /// warning: `From scope · 2 include rules`, with what was skipped, or
    /// [`NO_INCLUDE`] / [`NO_HOST_RULE`].
    pub fn source_line(&self) -> (String, bool) {
        let s = &self.from_scope;
        if s.includes == 0 {
            return (NO_INCLUDE.to_owned(), true);
        }
        let mut line = if s.targets.is_empty() {
            NO_HOST_RULE.to_owned()
        } else {
            let n = s.includes;
            let noun = if n == 1 {
                "include rule"
            } else {
                "include rules"
            };
            format!("From scope · {n} {noun}")
        };
        if !s.skipped.is_empty() {
            let skipped: Vec<String> = s
                .skipped
                .iter()
                .map(|(rule, why)| format!("{} ({})", columns::clean(rule), why.as_str()))
                .collect();
            line.push_str(&format!(
                " · {} left out: {}",
                s.skipped.len(),
                skipped.join(", ")
            ));
        }
        (line, s.targets.is_empty())
    }

    /// Handles a key or click while open.
    pub fn handle(&mut self, action: &Action) -> FormOutcome {
        if self.waiting && !matches!(action, Action::Cancel) {
            if let Action::Key(c) = action {
                if c.key == Key::Esc {
                    return FormOutcome::Cancel;
                }
            }
            return FormOutcome::Open;
        }
        let n = SCAN_PROFILES.len();
        match action {
            Action::Target(TargetCmd::ScanProfile(k)) => {
                let k = usize::from(*k);
                if k < n {
                    self.profile = k;
                    self.focus = ScanFocus::Profiles;
                }
                return FormOutcome::Open;
            }
            Action::FocusNext | Action::FocusPrev => {
                self.toggle_focus();
                return FormOutcome::Open;
            }
            Action::Key(c)
                if matches!(c.key, Key::Tab | Key::BackTab)
                    && !c.mods.ctrl
                    && !c.mods.alt
                    && !c.mods.super_ =>
            {
                self.toggle_focus();
                return FormOutcome::Open;
            }
            Action::Key(c) if c.mods == Mods::NONE && c.key == Key::Up => {
                self.profile = (self.profile + n - 1) % n;
                return FormOutcome::Open;
            }
            Action::Key(c) if c.mods == Mods::NONE && c.key == Key::Down => {
                self.profile = (self.profile + 1) % n;
                return FormOutcome::Open;
            }
            _ => {}
        }
        if self.focus == ScanFocus::Profiles {
            return match action {
                Action::Confirm => FormOutcome::Review,
                Action::Cancel => FormOutcome::Cancel,
                Action::Key(c) if c.key == Key::Enter && c.mods == Mods::NONE => {
                    FormOutcome::Review
                }
                Action::Key(c) if c.key == Key::Esc => FormOutcome::Cancel,
                _ => FormOutcome::Open,
            };
        }
        match self.target.handle(action) {
            InputOutcome::Commit => FormOutcome::Review,
            InputOutcome::Cancel => FormOutcome::Cancel,
            InputOutcome::Edited => {
                self.error = None;
                FormOutcome::Open
            }
            InputOutcome::Ignored => FormOutcome::Open,
        }
    }
}

impl ScanForm {
    fn toggle_focus(&mut self) {
        self.focus = match self.focus {
            ScanFocus::Target => ScanFocus::Profiles,
            ScanFocus::Profiles => ScanFocus::Target,
        };
    }
}

/// What starting a run needs from the Target tool.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Start {
    /// The confirm (or the lookup) is on its way.
    Asked,
    /// nmap is not installed: show the install dialog with this hint.
    Missing(String),
    /// Refused before anything was asked: why (for the form or a toast).
    Refused(String),
}

/// A run waiting for nmap's lookup.
#[derive(Debug, Clone)]
struct Waiting {
    request: RequestId,
    profile: &'static ScanProfile,
    targets: Vec<String>,
    host: Option<HostId>,
    scope: Scope,
}

/// Scans being set up and in flight.
#[derive(Debug, Default)]
pub struct Scans {
    /// Whether nmap is installed, as last looked up.
    pub nmap: Nmap,
    /// The lookup in flight that only refreshes [`Self::nmap`].
    asked: Option<RequestId>,
    /// The run waiting for its lookup.
    waiting: Option<Waiting>,
    /// Confirms not answered yet.
    questions: Questions<Box<JobRequest>>,
    /// Submissions not answered yet, with their labels.
    submitted: Vec<(RequestId, String)>,
}

impl Scans {
    /// Looks nmap up again unless it was found (a menu or the form opens:
    /// a tool installed meanwhile is noticed).
    pub fn refresh(&mut self, api: Option<&dyn TargetApi>) {
        if matches!(self.nmap, Nmap::Present(_)) || self.asked.is_some() {
            return;
        }
        if let Some(a) = api {
            self.asked = Some(a.actions_presence(NMAP.to_owned()));
        }
    }

    /// The reason on a profile row while nmap is known to be missing.
    pub fn row_reason(&self) -> Option<&'static str> {
        matches!(self.nmap, Nmap::Missing(_)).then_some("not installed")
    }

    /// Whether a run waits for nmap's lookup.
    pub fn is_waiting(&self) -> bool {
        self.waiting.is_some()
    }

    /// Forgets a waiting run (its form was closed).
    pub fn cancel_waiting(&mut self) {
        self.waiting = None;
    }

    /// Starts `profile` on `targets` (`host`: a rescan of that host),
    /// checked against `scope` first: the confirm, the lookup, or why not.
    pub fn start(
        &mut self,
        profile: &'static ScanProfile,
        targets: Vec<String>,
        host: Option<HostId>,
        scope: Scope,
        api: Option<&dyn TargetApi>,
        cx: &mut ToolCx,
    ) -> Start {
        // What the Tools form checks, before anything is looked up.
        if let Err(e) = prepare_scan(profile, &targets, None, &scope) {
            return Start::Refused(sentence(&e.to_string()));
        }
        match self.nmap.clone() {
            Nmap::Present(path) => self.confirm(profile, &targets, host, Some(path), &scope, cx),
            Nmap::Missing(hint) => {
                // Looked up again, so installing it is noticed next time.
                self.nmap = Nmap::Unknown;
                self.refresh(api);
                Start::Missing(hint)
            }
            Nmap::Unknown => match api {
                Some(a) => {
                    self.waiting = Some(Waiting {
                        request: a.actions_presence(NMAP.to_owned()),
                        profile,
                        targets,
                        host,
                        scope,
                    });
                    Start::Asked
                }
                None => Start::Refused("The engine is still starting · try again".to_owned()),
            },
        }
    }

    /// The exact-command confirm of `profile` on `targets`.
    fn confirm(
        &mut self,
        profile: &'static ScanProfile,
        targets: &[String],
        host: Option<HostId>,
        program: Option<PathBuf>,
        scope: &Scope,
        cx: &mut ToolCx,
    ) -> Start {
        let mut scan = match prepare_scan(profile, targets, program, scope) {
            Ok(s) => s,
            Err(e) => return Start::Refused(sentence(&e.to_string())),
        };
        scan.request.meta.host_id = host;
        let title = format!("Run {}?", escaped_text(&profile.label()));
        let hosts = scan.request.meta.hosts.clone();
        // QA-312, QA-313 and the root warning: one warn paragraph.
        let mut warns: Vec<String> = Vec::new();
        warns.extend(hexe_core::actions::size_warning(profile, &hosts));
        warns.extend(
            hexe_core::actions::include_limits(scope, &hosts)
                .into_iter()
                .map(|l| format!("! {l} · this profile scans more")),
        );
        if profile.needs_root && !running_as_root() {
            warns.push(ROOT_WARNING.to_owned());
        }
        let warn = (!warns.is_empty()).then(|| warns.join(" · "));
        // UX §15.26 #4: the command already lists the targets; the scope
        // line names only the ones out of scope.
        let scope_line = if scan.out_of_scope.is_empty() {
            "Every target is in scope".to_owned()
        } else {
            format!(
                "Not in scope: {} · runs only if you confirm (recorded)",
                scan.out_of_scope.join(" ")
            )
        };
        let mut d = crate::tools::jobs::run_dialog(
            ToolId::Target,
            &scan.request,
            scan.decision,
            title,
            Vec::new(),
            warn,
            Some(scope_line),
        );
        // QA-CQ1-2: a wide range is never one Enter away, in scope or not.
        crate::tools::jobs::guard_wide_range(&mut d, &scan.request);
        self.questions.ask(&d, Box::new(scan.request));
        cx.request(AppRequest::Confirm(Box::new(d)));
        Start::Asked
    }

    /// An `Actions` reply: true if it was one of ours. A run that waited
    /// for the lookup goes on ([`Start`] for the Target tool).
    pub fn on_reply(
        &mut self,
        request: RequestId,
        result: &Result<ActionsReply, String>,
        cx: &mut ToolCx,
    ) -> Option<Start> {
        let mine = self.asked == Some(request)
            || self.waiting.as_ref().is_some_and(|w| w.request == request);
        if !mine {
            return None;
        }
        if self.asked == Some(request) {
            self.asked = None;
        }
        self.nmap = match result {
            Ok(ActionsReply::Presence {
                availability: Availability::Present { path, .. },
                ..
            }) => Nmap::Present(path.clone()),
            Ok(ActionsReply::Presence {
                availability: Availability::Missing { hint },
                ..
            }) => Nmap::Missing(hint.clone()),
            _ => Nmap::Unknown,
        };
        let w = self.waiting.take_if(|w| w.request == request)?;
        Some(match self.nmap.clone() {
            Nmap::Present(path) => {
                self.confirm(w.profile, &w.targets, w.host, Some(path), &w.scope, cx)
            }
            Nmap::Missing(hint) => Start::Missing(hint),
            Nmap::Unknown => Start::Refused(match result {
                Err(e) => format!("nmap not checked · {}", columns::clean(e)),
                Ok(_) => "nmap not checked · try again".to_owned(),
            }),
        })
    }

    /// The answer to confirm `id`: true if it was ours. Confirmed, the
    /// job is queued (an out-of-scope run with its recorded override).
    pub fn answer(
        &mut self,
        id: DialogId,
        confirmed: bool,
        api: Option<&dyn TargetApi>,
        cx: &mut ToolCx,
    ) -> bool {
        let Some(request) = self.questions.answer(id) else {
            return false;
        };
        if !confirmed {
            return true;
        }
        let mut request = *request;
        if request.meta.scope.decision == Decision::NeedsConfirmation {
            request.meta.scope.overridden =
                Some(ScopeOverride::now("confirmed in the Scan with nmap dialog"));
        }
        let Some(api) = api else {
            cx.toast(
                "The engine is still starting · nothing ran",
                ToastLevel::Info,
            );
            return true;
        };
        tracing::info!(
            action = %request.meta.action_id,
            command = %request.display_command(),
            scope_override = request.meta.scope.overridden.is_some(),
            "nmap scan queued"
        );
        let label = escaped_text(&request.meta.label);
        let req = api.jobs_submit(request);
        cx.request(super::run::queued_toast(&label, NMAP));
        self.submitted.push((req, label));
        true
    }

    /// A Jobs reply: a refused submission of ours says why.
    pub fn on_jobs_reply(&mut self, request: RequestId, error: Option<&str>, cx: &mut ToolCx) {
        let Some(i) = self.submitted.iter().position(|(r, _)| *r == request) else {
            return;
        };
        self.submitted.remove(i);
        if let Some(e) = error {
            cx.toast(
                format!(
                    "Not queued · {}",
                    columns::fit(&columns::clean(e), super::run::TOAST_TEXT - 13)
                ),
                ToastLevel::Error,
            );
        }
    }
}

/// `why` as a sentence for the form: first letter upper-case.
fn sentence(why: &str) -> String {
    let mut c = why.chars();
    match c.next() {
        Some(f) => f.to_uppercase().chain(c).collect(),
        None => String::new(),
    }
}

/// The `Rescan host ▸` rows: every profile with its arguments, disabled
/// with `reason` (nmap missing, no address) but still explaining itself
/// when chosen.
pub fn rescan_rows(reason: Option<&'static str>) -> Vec<Entry> {
    SCAN_PROFILES
        .iter()
        .enumerate()
        .map(|(k, p)| {
            let k = u8::try_from(k).unwrap_or(u8::MAX);
            let item = Item::new(Action::Target(TargetCmd::RescanHost(k)))
                .label(p.name)
                .tag(p.args_text())
                .starts_tool();
            match reason {
                Some(why) => item.disabled_explained(why).into(),
                None => item.into(),
            }
        })
        .collect()
}
