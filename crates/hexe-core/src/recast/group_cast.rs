//! Casting a Recast **group** (Q3, `docs/design/recast-groups.md` §4–§8):
//! the members become `send::Step`s with their own targets and run through
//! the shared [`SendEngine`](crate::send::SendEngine) under the group's
//! mode; each member then records its own attempt in its own tab and its
//! own history row.
//!
//! | Mode | Send plan |
//! |---|---|
//! | `one request` | `SendPlan::single()` over the **current member only** |
//! | `sequence, one connection` | `SendPlan::sequence_shared()`: one keep-alive connection per run of consecutive members with the same target (a change of target opens a new one) |
//! | `sequence, separate connections` | `SendPlan::sequence_multi()` |
//! | `at once, single packet` | `SendPlan::parallel(n, Sync::SinglePacket)` over the n distinct members: last-byte sync, one HTTP/1.1 connection each |
//!
//! **All or nothing.** Every member is checked first (it exists, has a
//! target and a request, is not sending) and **every member's target is
//! scope-checked** with the caller's `allow`; one refusal and nothing is
//! sent to any member. `allow` runs **again on each member's rendered
//! request** (after captures, the cookie jar and the length fix) right
//! before it is sent (QA-1845): a captured value placed in the path can
//! move a request out of a path-limited scope, and such a member stops the
//! cast there — it and every later member unsent. Redirects are not
//! followed in a group (a `3xx` is
//! that member's response; the `follow redirect` control follows it by
//! hand). Every capture is required: a value not found stops the cast and
//! the next member is never sent with a literal `{{name}}`.
//!
//! History rows stay [`ToolSource::Recast`](crate::history::ToolSource::Recast)
//! and gain `session_id = recast-group:<cast uuid>` (shared by the members of
//! one cast) and `origin_ref = recast/group:<gid>/cast:<n>/member:<tab>`;
//! `parent_id` stays empty (a member is not a mutation of the previous one).

use std::sync::atomic::Ordering;
use std::time::SystemTime;

use tokio::sync::mpsc;
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

use super::engine::{prepare_request, RecastEngine, RecastEvent, RowTag};
use super::group::{GroupId, GroupMember, GroupMode};
use super::set::RecastSet;
use super::tab::{HistoryItem, SendId, TabId, TabOptions};
use crate::http::{HttpMessage, HttpVersion};
use crate::net::{Exchange, Target};
use crate::proxy::WireFacts;
use crate::send::{self, SendParams, SendPlan, Step, StepError, Sync};

/// Why a group cast was refused. Nothing was sent to any member.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum GroupCastError {
    /// Called outside a tokio runtime.
    #[error("no tokio runtime to run the cast on")]
    NoRuntime,
    /// No group has this id.
    #[error("no such group")]
    NoSuchGroup,
    /// The group has no member.
    #[error("the group has no items")]
    Empty,
    /// A member has no target (its title).
    #[error("{0} has no target")]
    NoTarget(String),
    /// A member's request is empty (its title).
    #[error("{0} has an empty request")]
    EmptyRequest(String),
    /// A member is already sending (its title).
    #[error("{0} is already sending")]
    AlreadySending(String),
    /// These members' targets are out of scope (their titles, in order).
    #[error("{} out of scope · {}", out_of_scope_count(.0), .0.join(", "))]
    OutOfScope(Vec<String>),
    /// Under `at once` a member reads a value another member captures, which
    /// cannot pass when everything leaves together.
    #[error("{member} uses {{{{{name}}}}}: not available at once")]
    NotAtOnce {
        /// The reading member's title.
        member: String,
        /// The capture name.
        name: String,
    },
    /// A member reads a value no earlier member captures (a later member's,
    /// or any under `one request`): it would go out as a literal
    /// `{{name}}` (QA-1842).
    #[error("{member} uses {{{{{name}}}}}: no earlier item captures it")]
    NotYetCaptured {
        /// The reading member's title.
        member: String,
        /// The capture name.
        name: String,
    },
    /// A capture definition did not compile (its name).
    #[error("capture {0} is invalid")]
    BadCapture(String),
    /// Preparing a member's request (protocol rewrite) failed.
    #[error("{member}: {error}")]
    Prepare {
        /// The member's title.
        member: String,
        /// What failed.
        error: String,
    },
}

fn out_of_scope_count(titles: &[String]) -> String {
    match titles.len() {
        1 => "1 item is".to_owned(),
        n => format!("{n} items are"),
    }
}

/// A group cast in progress. Dropping it does not cancel the cast.
#[derive(Debug)]
pub struct GroupCastHandle {
    group: GroupId,
    cast: u64,
    members: Vec<(TabId, SendId)>,
    cancel: CancellationToken,
    join: JoinHandle<()>,
}

impl GroupCastHandle {
    /// The group.
    pub fn group(&self) -> GroupId {
        self.group
    }

    /// The cast number (per engine, from 1).
    pub fn cast(&self) -> u64 {
        self.cast
    }

    /// Each member's tab and the send it runs as, in cast order.
    pub fn members(&self) -> &[(TabId, SendId)] {
        &self.members
    }

    /// Cancels the whole cast (also: cancelling any member's tab).
    pub fn cancel(&self) {
        self.cancel.cancel();
    }

    /// True once every member has reported.
    pub fn is_finished(&self) -> bool {
        self.join.is_finished()
    }

    /// Waits until every member has reported.
    pub async fn wait(self) {
        if let Err(e) = self.join.await {
            tracing::warn!(error = %e, "recast group cast ended abnormally");
        }
    }
}

/// One member, ready to go.
#[derive(Debug, Clone)]
struct Prepared {
    tab: TabId,
    send: SendId,
    title: String,
    target: Target,
    /// The shown request as written (before `prepare_request`), kept on
    /// the attempt when rendering changed it.
    template: HttpMessage,
    request: HttpMessage,
    wrote_h2: bool,
    tag: RowTag,
}

/// What a step run became, for the consumer (a `StepRun` holds a
/// non-`Clone` error, so it is mapped inside the callback).
#[derive(Debug)]
enum Landed {
    /// The exchange, with the request before the pre-send hooks when
    /// they changed it (QA-2448), and the `{{name}}`s left as typed because
    /// the member's target is out of scope (QA-2431).
    Exchange(
        Box<Exchange>,
        Option<Box<HttpMessage>>,
        (Vec<String>, Option<crate::vars::WithheldWhy>),
    ),
    Failed {
        error: String,
        wire: WireFacts,
        timed_out: bool,
    },
    Cancelled,
    MissingCapture(String),
    /// A JSON capture whose response was too large to read (why).
    UnreadCapture(String),
    NotBuilt(String),
    /// The rendered request failed the scope gate (QA-1845).
    Refused(String),
}

impl From<&send::StepRun> for Landed {
    fn from(run: &send::StepRun) -> Self {
        match &run.result {
            Ok(x) => Self::Exchange(
                Box::new(x.clone()),
                run.unhooked.clone().map(Box::new),
                (run.withheld.clone(), run.withheld_why),
            ),
            Err(send::SendError::Cancelled) => Self::Cancelled,
            Err(send::SendError::Refused(why)) => Self::Refused(why.clone()),
            Err(send::SendError::Step(StepError::MissingCapture(name))) => {
                Self::MissingCapture(name.clone())
            }
            Err(send::SendError::Step(e @ StepError::CaptureTooLarge { .. })) => {
                Self::UnreadCapture(e.to_string())
            }
            Err(send::SendError::Step(e)) => Self::NotBuilt(e.to_string()),
            Err(e @ (send::SendError::Plan(_) | send::SendError::Mode(_))) => {
                Self::NotBuilt(e.to_string())
            }
            Err(e) => Self::Failed {
                error: e.to_string(),
                wire: e.wire_facts(),
                timed_out: e.is_timeout(),
            },
        }
    }
}

/// A random hex id for one cast (`session_id`), from the system CSPRNG;
/// the cast number when no randomness is available.
fn cast_uuid(cast: u64) -> String {
    use ring::rand::SecureRandom as _;
    let mut b = [0u8; 16];
    if ring::rand::SystemRandom::new().fill(&mut b).is_err() {
        return format!("cast-{cast}");
    }
    let hex: String = b.iter().map(|x| format!("{x:02x}")).collect();
    format!(
        "{}-{}-{}-{}-{}",
        hex.get(0..8).unwrap_or_default(),
        hex.get(8..12).unwrap_or_default(),
        hex.get(12..16).unwrap_or_default(),
        hex.get(16..20).unwrap_or_default(),
        hex.get(20..32).unwrap_or_default()
    )
}

/// True when `bytes` contain the placeholder `{{name}}` (also with spaces
/// inside the braces, as `Vars::interpolate` reads it).
pub fn uses_var(bytes: &[u8], name: &str) -> bool {
    let mut i = 0;
    while let Some(at) = bytes
        .get(i..)
        .and_then(|rest| rest.windows(2).position(|w| w == b"{{"))
    {
        let start = i + at + 2;
        let Some(rest) = bytes.get(start..) else {
            break;
        };
        if let Some(end) = rest.windows(2).position(|w| w == b"}}") {
            if end <= 160 {
                let inner = rest.get(..end).unwrap_or_default();
                if inner.trim_ascii() == name.as_bytes() {
                    return true;
                }
            }
        }
        i = start;
    }
    false
}

/// A member that reads a `{{name}}` value it cannot get under the group's
/// mode (see [`capture_problem`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CaptureProblem {
    /// The reading member.
    pub tab: TabId,
    /// The capture name it reads.
    pub name: String,
    /// True under `at once` (nothing passes); false in a sequence or `one
    /// request` (no earlier member captures it).
    pub at_once: bool,
}

impl CaptureProblem {
    /// The refusal for this problem, naming the member by `title`.
    pub fn error(&self, title: String) -> GroupCastError {
        if self.at_once {
            GroupCastError::NotAtOnce {
                member: title,
                name: self.name.clone(),
            }
        } else {
            GroupCastError::NotYetCaptured {
                member: title,
                name: self.name.clone(),
            }
        }
    }
}

/// What a `{{name}}` in member `tab`'s request reads under the group's mode
/// (the Recast editor's highlighting; the same rule as [`capture_problem`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VarState {
    /// An earlier member of a sequence captures it, or the engine seeds it
    /// (`target.*`).
    Captured,
    /// A member captures it, but `at once` sends everything together.
    NotAtOnce,
    /// A member captures it, but `one request` sends this member alone.
    OneRequest,
    /// Only this member or a later one captures it.
    NotEarlier,
    /// No member of the group captures it (it is sent as written).
    Nowhere,
}

impl VarState {
    /// True when the value is there when this member is cast.
    pub fn is_captured(self) -> bool {
        self == VarState::Captured
    }
}

/// The [`VarState`] of `{{name}}` in member `tab` of a group of `members`
/// cast with `mode`. A tab that is no member reads nothing (`Nowhere` or
/// `NotEarlier`).
pub fn var_state(mode: GroupMode, members: &[GroupMember], tab: TabId, name: &str) -> VarState {
    if crate::send::is_seeded(name) {
        return VarState::Captured;
    }
    let at = members.iter().position(|m| m.tab == tab);
    let captures = |m: &GroupMember| m.captures.iter().any(|c| c.name == name);
    let earlier = at.is_some_and(|at| members.iter().take(at).any(captures));
    let anywhere = members.iter().any(captures);
    match (anywhere, mode) {
        (false, _) => VarState::Nowhere,
        (true, GroupMode::AtOnce) => VarState::NotAtOnce,
        (true, GroupMode::OneRequest) => VarState::OneRequest,
        // Both sequences: only what an earlier member captured is there.
        (true, _) if earlier => VarState::Captured,
        (true, _) => VarState::NotEarlier,
    }
}

/// The first member of a group cast that reads a value it cannot get, if
/// any — the check [`RecastEngine::send_group`] refuses a cast with, shared
/// with the UI so the chip and the dialog say it before a cast. `members`
/// is the group's order (the dialog passes its working copy), `current` the
/// shown member (`one request` casts it alone), and `template(tab)` the
/// bytes that member's cast would render ([`RecastTab::cast_template`]);
/// a member with none is skipped.
///
/// A member may read only what an **earlier** member of a **sequence**
/// captures. Under `at once` everything leaves together, so no member
/// can read any capture of the group (not another's, not its own, and
/// never a value left from an earlier cast: each cast starts empty);
/// under `one request` the member is sent alone.
///
/// [`RecastTab::cast_template`]: super::tab::RecastTab::cast_template
pub fn capture_problem<'a>(
    mode: GroupMode,
    members: &[GroupMember],
    current: TabId,
    template: impl Fn(TabId) -> Option<&'a [u8]>,
) -> Option<CaptureProblem> {
    let names: Vec<&str> = members
        .iter()
        .flat_map(|m| m.captures.iter().map(|c| c.name.as_str()))
        .collect();
    if names.is_empty() {
        return None;
    }
    let cast: Vec<&GroupMember> = match mode {
        GroupMode::OneRequest => members
            .iter()
            .find(|m| m.tab == current)
            .or(members.first())
            .into_iter()
            .collect(),
        _ => members.iter().collect(),
    };
    let sequence = matches!(
        mode,
        GroupMode::SequenceOneConnection | GroupMode::SequenceSeparateConnections
    );
    let mut earlier: Vec<&str> = Vec::new();
    for m in cast {
        if let Some(bytes) = template(m.tab) {
            if let Some(name) = names
                .iter()
                .find(|n| !earlier.contains(n) && uses_var(bytes, n))
            {
                return Some(CaptureProblem {
                    tab: m.tab,
                    name: (*name).to_owned(),
                    at_once: mode == GroupMode::AtOnce,
                });
            }
        }
        if sequence {
            earlier.extend(m.captures.iter().map(|c| c.name.as_str()));
        }
    }
    None
}

impl RecastEngine {
    /// Casts group `group` with its mode. `current` is the shown member
    /// (`one request` casts it alone); `allow(member, target, request)` is
    /// the caller's scope check, asked for **every** member before anything
    /// is sent — one refusal and nothing goes out
    /// ([`GroupCastError::OutOfScope`] names them all) — and asked again on
    /// each member's **rendered** request immediately before it leaves (a
    /// refusal there ends the cast at that member with
    /// [`RecastEvent::NotSent`], nothing sent for it or later members).
    /// Marks every member in flight with one shared cancel token, emits
    /// [`RecastEvent::Started`] per member and returns at once; each member
    /// then reports `Completed`/`Failed`/`Cancelled` or
    /// [`RecastEvent::NotSent`] as it lands.
    pub fn send_group(
        &self,
        set: &mut RecastSet,
        group: GroupId,
        current: TabId,
        allow: impl Fn(TabId, &Target, &HttpMessage) -> bool + Send + std::marker::Sync + 'static,
    ) -> Result<GroupCastHandle, GroupCastError> {
        let rt = tokio::runtime::Handle::try_current().map_err(|_| GroupCastError::NoRuntime)?;
        let g = set.group(group).ok_or(GroupCastError::NoSuchGroup)?.clone();
        let mode = g.mode();
        let members: Vec<_> = match mode {
            GroupMode::OneRequest => {
                let pick = g.member(current).or(g.members().first());
                pick.into_iter().cloned().collect()
            }
            _ => g.members().to_vec(),
        };
        if members.is_empty() {
            return Err(GroupCastError::Empty);
        }
        let cast = self.next_cast_number();
        let session = format!("recast-group:{}", cast_uuid(cast));
        // 1. Every member is castable, or nothing is sent.
        let mut ready: Vec<(Prepared, Step)> = Vec::with_capacity(members.len());
        for m in &members {
            let tab = set
                .tab(m.tab)
                .ok_or_else(|| GroupCastError::NoTarget(format!("{}", m.tab)))?;
            let title = tab.title();
            let target = tab
                .target()
                .cloned()
                .ok_or_else(|| GroupCastError::NoTarget(title.clone()))?;
            if tab.is_sending() {
                return Err(GroupCastError::AlreadySending(title));
            }
            // The shown request as written: on an attempt an earlier group
            // cast rendered, its template, not the bytes with that cast's
            // captured values (QA-1920).
            let shown = tab.cast_template().clone();
            if shown.as_bytes().iter().all(u8::is_ascii_whitespace) {
                return Err(GroupCastError::EmptyRequest(title));
            }
            let opts = tab.options().clone();
            // The tab's length fix runs after rendering (a `{{var}}`
            // changes the body length), in the engine.
            let prepare_opts = TabOptions {
                update_content_length: false,
                ..opts.clone()
            };
            let request =
                prepare_request(&shown, &prepare_opts).map_err(|e| GroupCastError::Prepare {
                    member: title.clone(),
                    error: e.to_string(),
                })?;
            // The member is the user's own request: their variables fill it,
            // for its own target (QA-2431: untargeted ones only in scope).
            let mut step = Step::template(request.clone())
                .with_target(target.clone())
                .with_user_vars();
            if let Some(t) = opts.timeout {
                step = step.with_timeout(t);
            }
            if opts.update_content_length {
                step = step.with_content_length_fix();
            }
            // Under `at once` no Set-Cookie can reach another member (they
            // all leave together), and a cast never starts from an earlier
            // cast's jar: no jar at all (design note §5, QA-1920).
            step.use_cookie_jar =
                mode != GroupMode::AtOnce && g.shared_cookies() && m.use_cookie_jar;
            for c in &m.captures {
                let cap = c
                    .to_capture()
                    .map_err(|_| GroupCastError::BadCapture(c.name.clone()))?;
                step = step.with_capture(cap);
            }
            let wrote_h2 = matches!(request.version(), Some(HttpVersion::Http2));
            let tag = RowTag {
                origin_ref: format!("recast/group:{}/cast:{cast}/member:{}", g.id().0, m.tab.0),
                session_id: session.clone(),
            };
            ready.push((
                Prepared {
                    tab: m.tab,
                    send: SendId(0),
                    title,
                    target,
                    template: shown,
                    request,
                    wrote_h2,
                    tag,
                },
                step,
            ));
        }
        // 2. Scope, for every member, before anything leaves.
        let out: Vec<String> = ready
            .iter()
            .filter(|(p, _)| !allow(p.tab, &p.target, &p.request))
            .map(|(p, _)| p.title.clone())
            .collect();
        if !out.is_empty() {
            return Err(GroupCastError::OutOfScope(out));
        }
        // 3. Every `{{name}}` a member reads is one an earlier member of a
        // sequence captures; under `at once` none is (everything leaves
        // together), under `one request` none either. Anything else would go
        // out as a literal `{{name}}` (QA-1842) or pretend a value passed
        // (QA-1920). Checked on the bytes as written, never an earlier
        // cast's rendered ones.
        let problem = capture_problem(mode, g.members(), current, |tab| {
            ready
                .iter()
                .find(|(p, _)| p.tab == tab)
                .map(|(p, _)| p.template.as_bytes())
        });
        if let Some(problem) = problem {
            let title = ready
                .iter()
                .find(|(p, _)| p.tab == problem.tab)
                .map(|(p, _)| p.title.clone())
                .unwrap_or_default();
            return Err(problem.error(title));
        }
        // 4. Mark every member in flight under one cancel token.
        let cancel = CancellationToken::new();
        let mut handles = Vec::with_capacity(ready.len());
        for (p, _) in &mut ready {
            let send = SendId(self.next_send.fetch_add(1, Ordering::Relaxed));
            p.send = send;
            if let Some(t) = set.tab_mut(p.tab) {
                // Checked above: not sending, request not blank.
                let _ =
                    t.begin_send_with(send, p.target.clone(), p.request.clone(), cancel.clone());
            }
            handles.push((p.tab, send));
        }
        for (p, _) in &ready {
            self.emit(RecastEvent::Started {
                tab: p.tab,
                send: p.send,
                summary: super::engine::describe(&p.target, &p.request),
            });
        }
        let plan = match mode {
            GroupMode::OneRequest => SendPlan::single(),
            GroupMode::SequenceOneConnection => SendPlan::sequence_shared(),
            GroupMode::SequenceSeparateConnections => SendPlan::sequence_multi(),
            GroupMode::AtOnce => SendPlan::parallel(ready.len(), Sync::SinglePacket),
        };
        let engine = self.clone();
        let token = cancel.clone();
        let join = rt.spawn(async move {
            engine.run_group(plan, ready, token, allow).await;
        });
        Ok(GroupCastHandle {
            group,
            cast,
            members: handles,
            cancel,
            join,
        })
    }

    fn next_cast_number(&self) -> u64 {
        self.next_cast.fetch_add(1, Ordering::Relaxed)
    }

    /// Runs the plan, recording and reporting each member as it lands, then
    /// reports every member that was never sent.
    async fn run_group(
        &self,
        plan: SendPlan,
        ready: Vec<(Prepared, Step)>,
        cancel: CancellationToken,
        allow: impl Fn(TabId, &Target, &HttpMessage) -> bool + Send + std::marker::Sync,
    ) {
        let (members, steps): (Vec<Prepared>, Vec<Step>) = ready.into_iter().unzip();
        let tabs: Vec<TabId> = members.iter().map(|p| p.tab).collect();
        // The scope again, on exactly the bytes that would go out (QA-1845).
        let gate = move |i: usize, t: &Target, r: &HttpMessage| -> Result<(), String> {
            match tabs.get(i) {
                Some(tab) if allow(*tab, t, r) => Ok(()),
                _ => Err(super::engine::describe(t, r)),
            }
        };
        let Some(plan_target) = members.first().map(|p| p.target.clone()) else {
            return;
        };
        let (tx, mut rx) = mpsc::unbounded_channel::<(usize, Landed, SystemTime)>();
        let run = async {
            let mut on_run = |r: &send::StepRun| {
                let _ = tx.send((r.index, Landed::from(r), SystemTime::now()));
            };
            let out = self
                .send
                .execute_gated(
                    &plan,
                    &plan_target,
                    &steps,
                    &SendParams::default(),
                    &cancel,
                    &gate,
                    &mut on_run,
                )
                .await;
            drop(tx);
            out
        };
        let mut done = vec![false; members.len()];
        let mut stop: Option<String> = None;
        let consume = async {
            while let Some((index, landed, at)) = rx.recv().await {
                let Some(p) = members.get(index) else {
                    continue;
                };
                self.land(p, index, landed, at, &mut done, &mut stop).await;
            }
        };
        let (out, ()) = tokio::join!(run, consume);
        if let Err(e) = out {
            stop.get_or_insert_with(|| e.to_string());
        }
        for (i, p) in members.iter().enumerate() {
            if done.get(i).copied().unwrap_or(true) {
                continue;
            }
            let reason = if cancel.is_cancelled() {
                "cancelled".to_owned()
            } else {
                stop.clone().unwrap_or_else(|| "not reached".to_owned())
            };
            self.emit(RecastEvent::NotSent {
                tab: p.tab,
                send: p.send,
                reason,
            });
        }
    }

    /// Records and reports one landed run of member `p`.
    async fn land(
        &self,
        p: &Prepared,
        index: usize,
        landed: Landed,
        at: SystemTime,
        done: &mut [bool],
        stop: &mut Option<String>,
    ) {
        let first = !done.get(index).copied().unwrap_or(true);
        match landed {
            Landed::Exchange(x, unhooked, withheld) if first => {
                let mut ids = Vec::new();
                let started = at.checked_sub(x.timings.total).unwrap_or(at);
                self.record_tagged(&p.target, &x, started, Some(&p.tag), &mut ids)
                    .await;
                let mut item = HistoryItem::new(started, p.target.clone(), x.request.clone());
                item.response = Some(x.response.clone());
                item.timings = x.timings.into();
                item.protocol = Some(x.protocol);
                item.downgraded_h2 = p.wrote_h2 && x.protocol == crate::net::Protocol::Http1;
                item.response_truncated = x.response_truncated;
                item.elapsed = x.timings.total;
                if p.template.as_bytes() != x.request.as_bytes() {
                    item.template = Some(p.template.clone());
                }
                // A hand-followed hop is built from it (QA-2448).
                item.unhooked = unhooked.map(|u| *u);
                (item.withheld, item.withheld_why) = withheld;
                mark(done, index);
                self.emit(super::engine::outcome_event(
                    p.tab,
                    p.send,
                    Box::new(item),
                    ids,
                    false,
                ));
            }
            // A second run for a member: its required capture was not found.
            Landed::MissingCapture(name) => {
                stop.get_or_insert_with(|| {
                    format!("{{{{{name}}}}} not found in {}'s response", p.title)
                });
            }
            // Likewise, its capture was not read.
            Landed::UnreadCapture(why) => {
                stop.get_or_insert_with(|| format!("{}: {why}", p.title));
            }
            Landed::Exchange(..) => {}
            Landed::Failed {
                error,
                wire,
                timed_out,
            } => {
                let mut ids = Vec::new();
                let started = at;
                self.record_failure_tagged(
                    &p.target,
                    &p.request,
                    started,
                    (error.clone(), wire),
                    Some(&p.tag),
                    &mut ids,
                )
                .await;
                let mut item = HistoryItem::new(started, p.target.clone(), p.request.clone());
                item.error = Some(error);
                item.timed_out = timed_out;
                mark(done, index);
                stop.get_or_insert_with(|| format!("{} failed", p.title));
                self.emit(super::engine::outcome_event(
                    p.tab,
                    p.send,
                    Box::new(item),
                    ids,
                    true,
                ));
            }
            Landed::Cancelled => {
                mark(done, index);
                stop.get_or_insert_with(|| "cancelled".to_owned());
                self.emit(RecastEvent::Cancelled {
                    tab: p.tab,
                    send: p.send,
                });
            }
            Landed::Refused(what) => {
                mark(done, index);
                stop.get_or_insert_with(|| format!("{} is out of scope as rendered", p.title));
                self.emit(RecastEvent::NotSent {
                    tab: p.tab,
                    send: p.send,
                    reason: format!("out of scope as rendered · {what}"),
                });
            }
            Landed::NotBuilt(why) => {
                mark(done, index);
                stop.get_or_insert_with(|| format!("{} was not built", p.title));
                self.emit(RecastEvent::NotSent {
                    tab: p.tab,
                    send: p.send,
                    reason: format!("could not build the request · {why}"),
                });
            }
        }
    }
}

fn mark(done: &mut [bool], i: usize) {
    if let Some(d) = done.get_mut(i) {
        *d = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::net::{NetError, ProxyFailure};
    use crate::send::{SendError, StepRun, StepSource};

    /// A member's row tells of the 407 as a single cast's does.
    #[test]
    fn a_members_failure_keeps_what_the_wire_tells() {
        let run = StepRun {
            index: 0,
            source: StepSource::Template,
            result: Err(SendError::Net(NetError::UpstreamProxy {
                proxy: "http://p.test:3128".into(),
                why: Box::new(ProxyFailure::LoginRefused),
                after_send: true,
            })),
            unhooked: None,
            withheld: Vec::new(),
            withheld_why: None,
            unread: Vec::new(),
        };
        let Landed::Failed { wire, .. } = Landed::from(&run) else {
            panic!("it failed");
        };
        assert!(wire.refused);
        assert_eq!(wire.via.as_deref(), Some("http://p.test:3128"));
    }
}
