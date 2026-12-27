//! Run an action on every matching service (L10, UX audit P5).
//!
//! Two ways in: `Run action on matching services…` (palette) takes the
//! scanned services the Map's own filter shows, collapsed hosts included
//! ([`super::surface::Surface::shown_services`], ST0.d: `name:http` with
//! the `in scope` chip means "the 7 shown"); a host's menu has `Run on
//! this host's HTTP services ▸`. Both ask the engine for the actions that
//! match at least one of the services
//! ([`crate::engine::actions::ActionsApi::batch_choices`]): the palette
//! flow shows them as a pick menu, the host menu as its submenu (asked
//! while the host is selected, as a service's `Run ▸` rows are). Intrusive
//! actions and those that need a credential or put a secret in argv are
//! listed disabled and never batched.
//!
//! A pick prepares the action on every service with every check of a
//! single run ([`crate::engine::actions::ActionsApi::prepare_batch`]),
//! then one confirm ([`confirm_dialog`]) names the targets (`+N more`
//! past [`TARGETS_SHOWN`]), the skipped ones by reason (`Skipped: 2 not
//! in scope`: a batch never overrides the scope) and one exact sample
//! command. An action not trusted yet in the project shows its first-run
//! review there (and "don't ask again"). Confirmed, each run is queued as
//! its own job (the engine re-checks its scope; the job manager's
//! per-host limits pace them).
//!
//! While it runs the Services title says `ffuf 3/7`; the jobs' own end
//! toasts are kept quiet ([`JobQuiet`]) and one summary toast says how it
//! went (`ffuf done on 7 services · 214 URLs · 1 failed`). Stop
//! (`Stop action on services`) cancels every job of the batch still
//! queued or running.

use std::path::PathBuf;
use std::time::SystemTime;

use hexe_core::actions::{
    ActionClass, Availability, BatchChoice, BatchPlan, BlockReason, PreparedAction, MAX_BATCH,
};
use hexe_core::assets::{Host, HostId, Service, ServiceId};
use hexe_core::jobs::{JobId, JobImport, JobState, JobSummary};

use super::actions::TargetCmd;
use super::api::TargetApi;
use super::run::{self, shown_output, OUTPUT_NOTE, SECRETS_NOTE, TOAST_TEXT, UPSTREAM_NOTE};
use crate::action::Action;
use crate::dialog::{Dialog, DialogId, Questions};
use crate::engine::actions::ActionsReply;
use crate::engine::jobs::JobsReply;
use crate::engine::RequestId;
use crate::menu::{Entry, Item, Menu, Submenu};
use crate::toast::ToastLevel;
use crate::tools::jobs::actions::JobsCmd;
use crate::tools::jobs::notify::{results_word, JobQuiet};
use crate::tools::proxy::columns;
use crate::tools::{AppRequest, ToolCx, ToolId};
use crate::ui::escape::escaped_text;

/// The host menu's submenu.
pub const HOST_SUBMENU: &str = "Run on this host's HTTP services";
/// Its reason on a host without an HTTP service.
pub const NO_HTTP: &str = "no HTTP service";
/// Reason on a choice of a host out of scope (chosen: the empty state).
pub const NOT_IN_SCOPE: &str = "not in scope";
/// The empty state of the host flow (with ` · a adds a host`).
pub const EMPTY_HTTP: &str = "No in-scope HTTP service";
/// The empty state of the palette flow when not every service is HTTP.
pub const EMPTY_SHOWN: &str = "No in-scope service shown";
/// Targets the confirm names before `+N more`.
pub const TARGETS_SHOWN: usize = 5;
/// Above this many services the confirm warns.
pub const LARGE_BATCH: usize = 20;
/// The confirm's first-run line (an action not trusted yet).
pub const FIRST_RUN: &str =
    "First run of this action in this project · review the command before it runs on every target";
/// The confirm's line for a remembered edit (L5).
pub const EDITED: &str = "Edited command (kept for this project) · edit it from one service";
/// The confirm's key line.
const KEYS: &str = "Enter runs all · Esc cancels";
/// The confirm's key line with "don't ask again".
const KEYS_CHECK: &str = "Enter runs all · Space ticks · Esc cancels";

/// Where a batch's services come from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    /// The services the Services filter shows.
    Shown,
    /// One host's HTTP services.
    Host(HostId),
}

/// A set of services and the engine's choices for it.
#[derive(Debug)]
struct Candidates {
    source: Source,
    pairs: Vec<(Host, Service)>,
    /// Some service of the set is on a host in scope for tools.
    in_scope: bool,
    /// Every service of the set is an HTTP one.
    all_http: bool,
    asked: Option<RequestId>,
    choices: Option<Vec<BatchChoice>>,
    /// The filter and chips that chose the set (`name:http scope`; empty
    /// for a host's), for the pick list's title.
    filter: String,
}

/// How one service of a running batch ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum End {
    Done(usize),
    Failed,
    Cancelled,
    NotQueued,
}

/// One service of a running batch.
#[derive(Debug, Clone)]
struct Member {
    host: HostId,
    service: ServiceId,
    request: Option<RequestId>,
    job: Option<JobId>,
    end: Option<End>,
}

/// The batch running.
#[derive(Debug, Clone)]
struct Running {
    id: u64,
    action_id: String,
    /// The tool id (`ffuf`), escaped: title, toasts, result words.
    tool: String,
    since: SystemTime,
    members: Vec<Member>,
    stopping: bool,
}

impl Running {
    fn ended(&self) -> usize {
        self.members.iter().filter(|m| m.end.is_some()).count()
    }

    fn finished(&self) -> bool {
        self.members.iter().all(|m| m.end.is_some())
    }
}

/// What a pick of a disabled choice should show (the Target tool shows
/// it: an info dialog for a missing tool, else a toast).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PickBlocked {
    /// The action's label.
    pub label: String,
    /// Its tool id.
    pub tool: String,
    /// Why.
    pub why: BlockReason,
}

/// Batches being set up and the one running.
#[derive(Debug, Default)]
pub struct Batches {
    /// The palette flow's set (the shown services).
    pick: Option<Candidates>,
    /// The selected host's HTTP services (its submenu).
    host: Option<Candidates>,
    /// The `prepare_batch` in flight.
    preparing: Option<RequestId>,
    /// The confirm waiting for its answer.
    questions: Questions<Box<BatchPlan>>,
    /// Where job directories are made (the sample's output path).
    job_root: PathBuf,
    /// The batch running.
    running: Option<Running>,
    /// The job list asked for after missed job notices (QA-471).
    resync: Option<RequestId>,
    /// The last batch id given.
    last_id: u64,
}

impl Batches {
    /// `ffuf 3/7` while a batch runs (the Services title).
    pub fn progress(&self) -> Option<String> {
        let r = self.running.as_ref()?;
        Some(format!("{} {}/{}", r.tool, r.ended(), r.members.len()))
    }

    /// The running batch's tool, for the Stop row.
    pub fn running_tool(&self) -> Option<&str> {
        self.running.as_ref().map(|r| r.tool.as_str())
    }

    /// `Run action on matching services…`: asks for the choices for
    /// `pairs` (the shown services); the pick menu opens with the answer.
    pub fn start(
        &mut self,
        pairs: Vec<(Host, Service)>,
        filter: String,
        in_scope: impl Fn(&Host) -> bool,
        api: Option<&dyn TargetApi>,
        cx: &mut ToolCx,
    ) {
        if let Some(r) = &self.running {
            cx.toast(
                format!("{} runs on services · stop it first", r.tool),
                ToastLevel::Info,
            );
            return;
        }
        if pairs.is_empty() {
            cx.request(AppRequest::ToastWithKey {
                text: "No service shown".to_owned(),
                level: ToastLevel::Info,
                action: Box::new(Action::Target(TargetCmd::Filter(
                    super::actions::TreeToggle::Clear,
                ))),
                verb: "clears the filter",
            });
            return;
        }
        let mut c = candidates(Source::Shown, pairs, in_scope);
        c.filter = filter;
        if !c.in_scope {
            empty_state(c.all_http, cx);
            return;
        }
        if c.pairs.len() > MAX_BATCH {
            cx.toast(
                format!(
                    "{} services · at most {MAX_BATCH} · narrow the filter",
                    c.pairs.len()
                ),
                ToastLevel::Info,
            );
            return;
        }
        let Some(api) = api else {
            cx.toast("The engine is still starting · try again", ToastLevel::Info);
            return;
        };
        let asked = api.actions_batch_choices(c.pairs.clone());
        self.pick = Some(Candidates {
            asked: Some(asked),
            ..c
        });
    }

    /// The selected host's HTTP services, for its submenu: asked unless
    /// held (or asked) already; `refresh` asks again (the menu opens).
    pub fn want_host(
        &mut self,
        host: &Host,
        services: Vec<Service>,
        in_scope: bool,
        refresh: bool,
        api: Option<&dyn TargetApi>,
    ) {
        let same = self
            .host
            .as_ref()
            .is_some_and(|c| c.source == Source::Host(host.id));
        if same && (!refresh || self.host.as_ref().is_some_and(|c| c.asked.is_some())) {
            if let Some(c) = self.host.as_mut() {
                c.in_scope = in_scope;
            }
            return;
        }
        let pairs: Vec<(Host, Service)> = services
            .into_iter()
            .filter(super::services::text::is_http)
            .map(|s| (host.clone(), s))
            .collect();
        let held = if same {
            self.host.as_mut().and_then(|c| c.choices.take())
        } else {
            None
        };
        let asked = match (pairs.is_empty(), api) {
            (false, Some(a)) => Some(a.actions_batch_choices(pairs.clone())),
            _ => None,
        };
        self.host = Some(Candidates {
            source: Source::Host(host.id),
            pairs,
            in_scope,
            all_http: true,
            asked,
            choices: held,
            filter: String::new(),
        });
    }

    /// Forgets the host's choices (the scope or the config changed).
    pub fn invalidate_host(&mut self) {
        self.host = None;
    }

    /// The host menu's `Run on this host's HTTP services ▸`.
    pub fn host_group(&self, host: &Host, http: usize) -> Entry {
        let empty = |why| Submenu::new(HOST_SUBMENU, Vec::new()).enabled_if(false, why);
        if http == 0 {
            return empty(NO_HTTP).into();
        }
        let Some(c) = self
            .host
            .as_ref()
            .filter(|c| c.source == Source::Host(host.id))
        else {
            return empty(run::NO_ENGINE).into();
        };
        let Some(choices) = &c.choices else {
            return empty(run::CHECKING).into();
        };
        if choices.is_empty() {
            return empty(run::NO_MATCH).into();
        }
        let rows = choice_rows(choices, c.in_scope, TargetCmd::BatchHost);
        Submenu::new(HOST_SUBMENU, rows).into()
    }

    /// An `Actions` reply: true if it was one of ours. The palette flow's
    /// choices open the pick menu; a prepared batch shows its confirm.
    pub fn on_reply(
        &mut self,
        request: RequestId,
        result: &Result<ActionsReply, String>,
        cx: &mut ToolCx,
    ) -> bool {
        for (slot, menu) in [(&mut self.pick, true), (&mut self.host, false)] {
            let Some(c) = slot.as_mut().filter(|c| c.asked == Some(request)) else {
                continue;
            };
            c.asked = None;
            match result {
                Ok(ActionsReply::BatchChoices { choices, run }) => {
                    c.choices = Some(choices.clone());
                    self.job_root = run.job_root.clone();
                    if menu {
                        open_pick_menu(c, cx);
                    }
                }
                Ok(_) => {}
                Err(e) => {
                    c.choices = Some(Vec::new());
                    cx.toast(
                        format!("Actions: {}", columns::fit(&columns::clean(e), 38)),
                        ToastLevel::Error,
                    );
                }
            }
            return true;
        }
        if self.preparing != Some(request) {
            return false;
        }
        self.preparing = None;
        match result {
            Ok(ActionsReply::BatchPrepared(plan)) => match plan.as_ref() {
                Ok(plan) => self.confirm(plan.clone(), cx),
                Err(e) => cx.toast(not_run(e), ToastLevel::Info),
            },
            Ok(_) => {}
            Err(e) => cx.toast(not_run(e), ToastLevel::Error),
        }
        true
    }

    /// Choice `n` of `source`'s set was picked: prepare it on every
    /// service, or say why not (`Err`: a disabled choice the Target tool
    /// explains).
    pub fn pick(
        &mut self,
        source: Source,
        n: u16,
        api: Option<&dyn TargetApi>,
        cx: &mut ToolCx,
    ) -> Result<(), PickBlocked> {
        let slot = match source {
            Source::Shown => &self.pick,
            Source::Host(_) => &self.host,
        };
        let Some(c) = slot.as_ref() else {
            cx.toast("That list is gone · open the menu again", ToastLevel::Info);
            return Ok(());
        };
        let Some(choice) = c.choices.as_deref().and_then(|v| v.get(usize::from(n))) else {
            cx.toast(
                "That action is gone · open the menu again",
                ToastLevel::Info,
            );
            return Ok(());
        };
        if let Some(r) = &self.running {
            cx.toast(
                format!("{} runs on services · stop it first", r.tool),
                ToastLevel::Info,
            );
            return Ok(());
        }
        if !c.in_scope {
            empty_state(c.all_http, cx);
            return Ok(());
        }
        if let Some(r) = choice.refusal {
            // QA-532: the short reason (`needs a credential`), not the long
            // sentence, so the useful end is not cut at 80 columns. All
            // short reasons fit `Not batched · …` in the 44-cell budget.
            cx.toast(format!("Not batched · {}", r.short()), ToastLevel::Info);
            return Ok(());
        }
        if let Some(why) = &choice.blocked {
            return Err(PickBlocked {
                label: choice.def.label.clone(),
                tool: choice.def.tool.clone(),
                why: why.clone(),
            });
        }
        let Some(api) = api else {
            cx.toast("The engine is still starting · try again", ToastLevel::Info);
            return Ok(());
        };
        let pairs: Vec<(Host, Service)> = c
            .pairs
            .iter()
            .filter(|(_, s)| choice.def.matcher.matches(s))
            .cloned()
            .collect();
        self.preparing = Some(api.actions_prepare_batch(choice.def.id.clone(), pairs));
        Ok(())
    }

    /// The one confirm of a prepared batch, or why nothing would run.
    fn confirm(&mut self, plan: BatchPlan, cx: &mut ToolCx) {
        if plan.runs().is_empty() {
            let skipped = skip_line(&plan);
            cx.toast(
                format!(
                    "Nothing to run · {}",
                    columns::fit(&skipped, TOAST_TEXT - 17)
                ),
                ToastLevel::Info,
            );
            return;
        }
        let dialog = confirm_dialog(&plan, &self.job_root);
        self.questions.ask(&dialog, Box::new(plan));
        cx.request(AppRequest::Confirm(Box::new(dialog)));
    }

    /// The answer to dialog `id`: true if it was our confirm. Confirmed,
    /// every run is queued as its own job.
    pub fn answer(
        &mut self,
        id: DialogId,
        confirmed: bool,
        checked: bool,
        api: Option<&dyn TargetApi>,
        cx: &mut ToolCx,
    ) -> bool {
        let Some(plan) = self.questions.answer(id) else {
            return false;
        };
        if !confirmed {
            return true;
        }
        let Some(api) = api else {
            cx.toast(
                "The engine is still starting · nothing ran",
                ToastLevel::Info,
            );
            return true;
        };
        if self.running.is_some() {
            cx.toast("A batch already runs · nothing ran", ToastLevel::Info);
            return true;
        }
        if checked && plan.may_offer_dont_ask() {
            if let Some(s) = plan.sample() {
                api.actions_trust(s);
            }
        }
        let label = escaped_text(plan.label());
        let tool = columns::fit(&escaped_text(plan.tool()), 16);
        let action_id = plan.action_id().to_owned();
        let approved = match (*plan).approve() {
            Ok(a) => a,
            Err(e) => {
                cx.toast(not_run(&e.to_string()), ToastLevel::Error);
                return true;
            }
        };
        self.last_id += 1;
        let since = SystemTime::now();
        let members: Vec<(HostId, ServiceId)> = approved
            .iter()
            .map(|a| (a.prepared().host_id(), a.prepared().service_id()))
            .collect();
        // Before any job exists, so none of their ends is toasted alone.
        cx.request(AppRequest::QuietJobEnds(Box::new(JobQuiet::Begin {
            batch: self.last_id,
            action_id: action_id.clone(),
            members: members.clone(),
            since,
        })));
        let mut running = Running {
            id: self.last_id,
            action_id,
            tool: tool.clone(),
            since,
            members: Vec::new(),
            stopping: false,
        };
        for a in approved {
            let p = a.prepared();
            tracing::info!(
                action = %p.action_id(),
                command = %p.redacted_command(),
                batch = running.id,
                "service action queued (batch)"
            );
            let (host, service) = (p.host_id(), p.service_id());
            let request = api.actions_submit(a);
            running.members.push(Member {
                host,
                service,
                request: Some(request),
                job: None,
                end: None,
            });
        }
        let n = running.members.len();
        self.running = Some(running);
        cx.request(AppRequest::ToastFit {
            texts: vec![
                format!("Queued {label} on {}", services_word(n)),
                format!("Queued {tool} on {}", services_word(n)),
                format!("{n} jobs queued"),
            ],
            level: ToastLevel::Success,
            action: Box::new(Action::Jobs(JobsCmd::Show)),
            verb: "shows them",
            quiet_on: None,
            background: false,
        });
        true
    }

    /// A `Jobs` reply: a submission of the batch got its job id, or was
    /// refused (that service ends `not queued`).
    pub fn on_jobs_reply(
        &mut self,
        request: RequestId,
        result: &Result<JobsReply, String>,
        api: Option<&dyn TargetApi>,
        cx: &mut ToolCx,
    ) {
        if self.resync.is_some() && self.resync == Some(request) {
            self.resync = None;
            if let Ok(JobsReply::List(jobs)) = result {
                for s in jobs {
                    self.on_job(s, api, cx);
                }
            }
            return;
        }
        let Some(r) = self.running.as_mut() else {
            return;
        };
        let Some(m) = r.members.iter_mut().find(|m| m.request == Some(request)) else {
            return;
        };
        m.request = None;
        match result {
            Ok(JobsReply::Submitted(id)) => {
                if m.job.is_none() {
                    m.job = Some(*id);
                }
                if r.stopping && m.end.is_none() {
                    if let Some(a) = api {
                        let _ = a.jobs_cancel(*id);
                    }
                }
            }
            Ok(_) => {}
            Err(e) => {
                tracing::warn!(error = %e, batch = r.id, "batch job not queued");
                if m.end.is_none() {
                    m.end = Some(End::NotQueued);
                }
                cx.request(AppRequest::QuietJobEnds(Box::new(JobQuiet::Drop {
                    batch: r.id,
                    members: vec![(m.host, m.service)],
                })));
            }
        }
        self.finish_if_done(cx);
    }

    /// A job changed: one of the batch's is counted when it ends.
    pub fn on_job(&mut self, s: &JobSummary, api: Option<&dyn TargetApi>, cx: &mut ToolCx) {
        let Some(r) = self.running.as_mut() else {
            return;
        };
        let at = r
            .members
            .iter()
            .position(|m| m.job == Some(s.id))
            .or_else(|| {
                // The job's first notice may come before its submission's
                // reply: matched by action, service and time.
                (s.action_id == r.action_id && s.queued >= r.since)
                    .then(|| {
                        r.members.iter().position(|m| {
                            m.job.is_none()
                                && Some(m.host) == s.host_id
                                && Some(m.service) == s.service_id
                        })
                    })
                    .flatten()
            });
        let Some(m) = at.and_then(|i| r.members.get_mut(i)) else {
            return;
        };
        if m.job.is_none() {
            m.job = Some(s.id);
            if r.stopping && !s.state.is_finished() {
                if let Some(a) = api {
                    let _ = a.jobs_cancel(s.id);
                }
            }
        }
        if s.state.is_finished() && m.end.is_none() {
            m.end = Some(end_of(s));
        }
        self.finish_if_done(cx);
    }

    /// Job notices were missed (`JobsResync`): a running batch re-reads
    /// its jobs, so one whose end was missed still ends the batch
    /// (QA-471: else it stayed `ffuf 6/7` and blocked every later batch).
    pub fn on_jobs_resync(&mut self, api: Option<&dyn TargetApi>) {
        if self.running.is_none() {
            return;
        }
        if let Some(a) = api {
            self.resync = Some(a.jobs_list());
        }
    }

    /// Stop: cancels every job of the running batch not ended yet (one
    /// whose id is not known yet is cancelled when it is).
    pub fn stop(&mut self, api: Option<&dyn TargetApi>, cx: &mut ToolCx) {
        let Some(r) = self.running.as_mut() else {
            cx.toast("No action runs on services", ToastLevel::Info);
            return;
        };
        r.stopping = true;
        let mut n = 0usize;
        for m in r.members.iter().filter(|m| m.end.is_none()) {
            n += 1;
            if let (Some(job), Some(a)) = (m.job, api) {
                if let Err(e) = a.jobs_cancel(job) {
                    tracing::warn!(error = %e, job = %job, "batch job not cancelled");
                }
            }
        }
        cx.toast(
            format!("Stopping {} · {}", r.tool, jobs_word(n)),
            ToastLevel::Info,
        );
    }

    /// The summary toast once every service of the batch ended.
    fn finish_if_done(&mut self, cx: &mut ToolCx) {
        if !self.running.as_ref().is_some_and(Running::finished) {
            return;
        }
        if let Some(r) = self.running.take() {
            cx.request(summary_toast(&r));
            // QA-473: the Jobs panel forgets the batch's quiet entries
            // (after its own pass over the notice that ended it).
            cx.request(AppRequest::QuietJobEnds(Box::new(JobQuiet::End {
                batch: r.id,
            })));
        }
    }
}

/// The candidate set for `pairs`.
fn candidates(
    source: Source,
    pairs: Vec<(Host, Service)>,
    in_scope: impl Fn(&Host) -> bool,
) -> Candidates {
    let all_http = pairs.iter().all(|(_, s)| super::services::text::is_http(s));
    let any = pairs.iter().any(|(h, _)| in_scope(h));
    Candidates {
        source,
        pairs,
        in_scope: any,
        all_http,
        asked: None,
        choices: None,
        filter: String::new(),
    }
}

/// `No in-scope HTTP service · a adds a host`.
fn empty_state(http: bool, cx: &mut ToolCx) {
    cx.request(AppRequest::ToastWithKey {
        text: if http { EMPTY_HTTP } else { EMPTY_SHOWN }.to_owned(),
        level: ToastLevel::Info,
        action: Box::new(Action::Target(TargetCmd::IncludeHost)),
        verb: "adds a host",
    });
}

/// The choices as menu rows (`ffuf: common paths · 7 services`), each
/// running `cmd(n)`; a disabled one still explains itself when chosen.
fn choice_rows(choices: &[BatchChoice], in_scope: bool, cmd: fn(u16) -> TargetCmd) -> Vec<Entry> {
    let mut rows: Vec<Entry> = Vec::new();
    let mut class: Option<ActionClass> = None;
    for (i, c) in choices.iter().enumerate() {
        let Ok(n) = u16::try_from(i) else { break };
        if class.is_some_and(|k| k != c.def.class) {
            rows.push(Entry::Separator);
        }
        class = Some(c.def.class);
        let why = if !in_scope {
            Some(NOT_IN_SCOPE)
        } else if let Some(r) = c.refusal {
            Some(r.short())
        } else if matches!(c.availability, Availability::Missing { .. }) {
            Some("not installed")
        } else {
            c.blocked.as_ref().map(run::short_reason)
        };
        // UX §15.32 #4: the label gives way, never the count.
        let count = format!(" · {}", services_word(c.matches));
        let room = row_room(why).saturating_sub(cells(&count)).max(8);
        let item = Item::new(Action::Target(cmd(n)))
            .label(format!(
                "{}{count}",
                columns::fit(&escaped_text(&c.def.label), room)
            ))
            .starts_tool();
        rows.push(match why {
            Some(w) => item.disabled_explained(w).into(),
            None => item.into(),
        });
    }
    rows
}

/// Cells a pick row's label may take in the widest menu: its border,
/// `▸ `, the trailing cell, and the reason with its gap.
fn row_room(why: Option<&str>) -> u16 {
    let reason = why.map_or(0, |w| cells(w).saturating_add(3));
    crate::ui::menu::MAX_WIDTH
        .saturating_sub(2 + 2 + 1)
        .saturating_sub(reason)
}

/// Display cells of `s`.
fn cells(s: &str) -> u16 {
    u16::try_from(columns::cells(s)).unwrap_or(u16::MAX)
}

/// Opens the palette flow's pick menu (or says nothing matches).
fn open_pick_menu(c: &Candidates, cx: &mut ToolCx) {
    let choices = c.choices.as_deref().unwrap_or_default();
    if choices.is_empty() {
        cx.toast("No action matches these services", ToastLevel::Info);
        return;
    }
    let mut m = Menu::new(choice_rows(choices, c.in_scope, TargetCmd::BatchPick));
    m.title = Some(pick_title(c.pairs.len(), &c.filter));
    m.select_first();
    cx.request(AppRequest::OpenOverlay(Box::new(
        crate::app::Overlay::Menu(m),
    )));
}

/// The pick list's title (UX §15.32 #2): `Run on 7 shown · filter
/// name:http scope`, or `Run on 8 shown` with no filter.
pub fn pick_title(n: usize, filter: &str) -> String {
    let filter = filter.trim();
    if filter.is_empty() {
        format!("Run on {n} shown")
    } else {
        format!("Run on {n} shown · filter {}", escaped_text(filter))
    }
}

/// `7 services` / `1 service`.
pub fn services_word(n: usize) -> String {
    if n == 1 {
        "1 service".to_owned()
    } else {
        format!("{n} services")
    }
}

fn jobs_word(n: usize) -> String {
    if n == 1 {
        "1 job".to_owned()
    } else {
        format!("{n} jobs")
    }
}

/// `2 not in scope · 1 no address`.
fn skip_line(plan: &BatchPlan) -> String {
    plan.skip_counts()
        .iter()
        .map(|(n, w)| format!("{n} {w}"))
        .collect::<Vec<_>>()
        .join(" · ")
}

/// `Not run · <why>` within the toast budget.
fn not_run(why: &str) -> String {
    format!(
        "Not run · {}",
        columns::fit(&columns::clean(why), TOAST_TEXT - 10)
    )
}

/// `192.0.2.10:80/tcp, … +2 more`.
pub fn targets_line(runs: &[PreparedAction]) -> String {
    let shown: Vec<String> = runs
        .iter()
        .take(TARGETS_SHOWN)
        .map(|p| escaped_text(p.target_label()))
        .collect();
    let mut line = format!("Targets: {}", shown.join(", "));
    if runs.len() > TARGETS_SHOWN {
        line.push_str(&format!(" +{} more", runs.len() - TARGETS_SHOWN));
    }
    line
}

/// The batch's one confirm: the targets, the skipped services, the
/// first-run review when the action is not trusted yet, and the exact
/// command of the first target.
pub fn confirm_dialog(plan: &BatchPlan, job_root: &std::path::Path) -> Dialog {
    let runs = plan.runs();
    let n = runs.len();
    let label = escaped_text(plan.label());
    let class = match runs.first().map(PreparedAction::class) {
        Some(ActionClass::Passive) => "Passive",
        Some(ActionClass::Intrusive) => "Intrusive",
        _ => "Active",
    };
    let mut message = vec![
        format!("{class} action · each service runs as its own job, paced by the per-host limits"),
        targets_line(runs),
    ];
    if !plan.skipped().is_empty() {
        message.push(format!(
            "Skipped: {} · a batch never overrides the scope",
            skip_line(plan)
        ));
    }
    let mut warn = None;
    if n > LARGE_BATCH {
        warn = u16::try_from(message.len()).ok();
        message.push(format!("! Large batch: {} at once", services_word(n)));
    }
    if plan.first_run() {
        message.push(FIRST_RUN.to_owned());
    }
    if runs.first().is_some_and(PreparedAction::edited) {
        message.push(EDITED.to_owned());
    }
    let (command, mut after) = match runs.first() {
        Some(p) => {
            message.push(format!(
                "This exact command runs on {}, and the same on each target:",
                escaped_text(p.target_label())
            ));
            let mut after = Vec::new();
            // The note's `· E edits` is the single run's key: a batch has
            // no editor. QA-2997: an edited command's confirm leaves the
            // definition's note out (it describes the definition's args).
            if let Some(note) = p.note().filter(|_| !p.edited()) {
                let note = note.strip_suffix(" · E edits").unwrap_or(note);
                after.push(escaped_text(note));
            }
            if p.output_file().is_some() {
                after.push(OUTPUT_NOTE.to_owned());
            }
            (
                p.display_command_with_output(&shown_output(job_root)),
                after,
            )
        }
        None => (String::new(), Vec::new()),
    };
    let optional = after.len();
    if runs.first().is_some_and(PreparedAction::masks_secrets) {
        after.push(SECRETS_NOTE.to_owned());
    }
    if runs.first().is_some_and(PreparedAction::bypasses_upstream) {
        after.push(UPSTREAM_NOTE.to_owned());
    }
    let offer = plan.may_offer_dont_ask();
    let mut d = Dialog::confirm(
        ToolId::Target,
        format!("Run {label} on {}?", services_word(n)),
        Vec::new(),
        if offer { KEYS_CHECK } else { KEYS }.to_owned(),
        "Run all",
        false,
    )
    .with_command(command, after);
    d.message = message;
    d.warn = warn;
    d.fill = false;
    if let Some(c) = d.code.as_mut() {
        c.optional = optional;
    }
    if offer {
        d = d.with_check(run::DONT_ASK_AGAIN);
    }
    // Confirmable only while shown in full (QA-154).
    d.review = true;
    d
}

/// How a job of the batch ended.
fn end_of(s: &JobSummary) -> End {
    match s.state {
        JobState::Done
            if s.error.is_none() && !s.import.as_ref().is_some_and(JobImport::is_refused) =>
        {
            let n = s
                .urls
                .as_ref()
                .map_or(s.results, |t| usize::try_from(t.kept).unwrap_or(usize::MAX));
            End::Done(n)
        }
        JobState::Cancelled => End::Cancelled,
        _ => End::Failed,
    }
}

/// `ffuf done on 7 services · 214 URLs · 1 failed`, then shorter forms
/// (`ffuf on 7 services · …`, `ffuf done · …`) for the 44-cell budget;
/// `ffuf stopped on 7 services · …` after Stop.
fn summary_toast(r: &Running) -> AppRequest {
    let n = r.members.len();
    let (mut results, mut failed, mut cancelled, mut not_queued) = (0usize, 0, 0, 0);
    for m in &r.members {
        match m.end {
            Some(End::Done(k)) => results = results.saturating_add(k),
            Some(End::Failed) => failed += 1,
            Some(End::Cancelled) => cancelled += 1,
            Some(End::NotQueued) => not_queued += 1,
            None => {}
        }
    }
    let found = results_word(&r.tool, results);
    let mut parts = vec![found];
    for (k, w) in [
        (failed, "failed"),
        (cancelled, "cancelled"),
        (not_queued, "not queued"),
    ] {
        if k > 0 {
            parts.push(format!("{k} {w}"));
        }
    }
    let tail = parts.join(" · ");
    let (tool, many) = (&r.tool, services_word(n));
    // Every form says what was found and what went wrong; the longer
    // ones also how many services (the 44-cell budget decides).
    let texts = if r.stopping {
        vec![
            format!("{tool} stopped on {many} · {tail}"),
            format!("{tool} stopped · {tail}"),
        ]
    } else {
        vec![
            format!("{tool} done on {many} · {tail}"),
            format!("{tool} on {many} · {tail}"),
            format!("{tool} done · {tail}"),
            format!("{tool} · {tail}"),
        ]
    };
    let level = if failed > 0 || not_queued > 0 {
        ToastLevel::Warn
    } else if r.stopping {
        ToastLevel::Info
    } else {
        ToastLevel::Success
    };
    AppRequest::ToastFit {
        texts,
        level,
        action: Box::new(Action::Jobs(JobsCmd::Show)),
        verb: "shows them",
        quiet_on: None,
        background: true,
    }
}
