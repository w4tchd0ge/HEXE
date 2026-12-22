//! Plugin tools (PC10, `docs/arch/plugin-contributions.md` §6.12): pure
//! sandboxed computation a user runs as a job (`Permute subdomains`), a job
//! kind that calls into the plugin on a worker thread instead of spawning a
//! process.
//!
//! The plugin side is a [`ToolProvider`] registered with [`Registrar::tool`]:
//! it declares its tools once ([`ToolDecl`]) and answers a run with a
//! [`ToolOutput`] whose lines stream into job scrollback through the jobs
//! redaction path and whose findings become drafts (decision 6: never filed
//! into the Map, never stored). The host side is on [`PluginRegistry`]: the
//! tools registered ([`PluginRegistry::tools`]), the ones refused and why
//! ([`PluginRegistry::tool_refusals`]) and the call itself
//! ([`PluginRegistry::run_tool`]), contained like every hook.
//!
//! Six decisions bind this surface (design §6.12): Rhai-native only (no
//! external binary declaration, not even behind a capability); no capability
//! in v1 (the Rhai sandbox is the boundary, as for Transmuter ops); never
//! auto-runs (one explicit user action per run, rule 9); a scope cage (input
//! `"hosts"` receives only in-scope hosts; hexe mediates all input); pure
//! data-in/data-out, so PC8 can mirror the functions as JSON-RPC; engine-only
//! output.
//!
//! Everything a plugin declares is untrusted. A title and a hint are cleaned
//! here ([`clean_text`]) and cut, never refused; an id that is not
//! `[a-z0-9_]{1,32}`, a repeated id, a bad argument spec and the tools past
//! the caps ([`MAX_TOOLS_PER_PLUGIN`], [`MAX_PLUGIN_TOOLS`]) are refused with
//! a recorded reason, not a fault: the plugin's other tools and surfaces
//! stand. Hexe mediates the input and arguments of a run
//! ([`PluginRegistry::run_tool`]): every key declared, every value fits its
//! [`FieldSpec`], a missing non-required argument filled with its default,
//! and every host checked by the required scope policy before the plugin is
//! called. Refusal rows are bounded per registration generation; overflow is
//! reported as a counted row rather than silently discarded.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU8, Ordering as AtomicOrdering};
use std::sync::Arc;

use crate::contain::contained;
use crate::field::{clamp_fields, validate_fields, FieldSpec, FieldValue};
use crate::scope::check_tool_target;
use crate::tools::{Decision, TargetPolicy, ToolTarget};

use super::command::clean_text;
use super::registry::{PluginRegistry, Registrar, Registration, Surface};
use super::surface::PluginFinding;
use super::view::{valid_plugin_id, valid_view_id};
use super::PluginError;

/// Most tools one plugin may register.
pub const MAX_TOOLS_PER_PLUGIN: usize = 8;
/// Most plugin tools registered at once, over all plugins.
pub const MAX_PLUGIN_TOOLS: usize = 64;
/// Longest tool id, in bytes.
pub const MAX_TOOL_ID: usize = 32;
/// Longest tool title, in characters (more is cut at registration).
pub const MAX_TOOL_TITLE: usize = 32;
/// Longest tool hint, in characters (more is cut at registration).
pub const MAX_TOOL_HINT: usize = 80;
/// Most output lines one run keeps.
pub const MAX_OUTPUT_LINES: usize = 4096;
/// Longest output line, in bytes (cut on a character boundary).
pub const MAX_OUTPUT_LINE_BYTES: usize = 512;
/// Most findings one run keeps.
const MAX_OUTPUT_FINDINGS: usize = 64;
/// Longest finding title one run keeps, in characters.
const MAX_FINDING_TITLE: usize = 120;
/// Longest finding detail one run keeps, in bytes.
const MAX_FINDING_DETAIL_BYTES: usize = 4096;
/// Most refused tools remembered per registration generation (the Extensions
/// tab shows three and counts the rest).
const MAX_REFUSALS: usize = 64;

/// A tool a plugin declares.
#[derive(Debug, Clone, PartialEq)]
pub struct ToolDecl {
    /// The tool's id within the plugin: `[a-z0-9_]{1,32}`.
    pub id: String,
    /// What the run is called (cleaned, at most [`MAX_TOOL_TITLE`]
    /// characters after registration).
    pub title: String,
    /// One line on what it does (cleaned, at most [`MAX_TOOL_HINT`]
    /// characters after registration); may be empty.
    pub hint: String,
    /// Which contextual input a run gets ([`ToolInputData`]).
    pub input: ToolInput,
    /// The arguments a run takes, validated and filled by hexe.
    pub args: Vec<FieldSpec>,
}

impl ToolDecl {
    /// A tool `id` called `title`, with no hint, no input and no arguments.
    pub fn new(id: impl Into<String>, title: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            title: title.into(),
            hint: String::new(),
            input: ToolInput::None,
            args: Vec::new(),
        }
    }

    /// The same tool with a hint.
    #[must_use]
    pub fn hint(mut self, hint: impl Into<String>) -> Self {
        self.hint = hint.into();
        self
    }

    /// The same tool taking `input`.
    #[must_use]
    pub fn input(mut self, input: ToolInput) -> Self {
        self.input = input;
        self
    }

    /// The same tool with argument fields.
    #[must_use]
    pub fn args(mut self, args: Vec<FieldSpec>) -> Self {
        self.args = args;
        self
    }
}

/// The contextual input a tool declares it gets; hexe mediates it
/// (decision 4: a plugin never reads history directly).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ToolInput {
    /// `hosts`: the in-scope hosts hexe hands over.
    Hosts,
    /// `exchanges`: history rows hexe names.
    Exchanges,
    /// `selection`: the current selection's text.
    Selection,
    /// `none`: no contextual input.
    None,
}

impl ToolInput {
    /// Parses the declaration name: `"hosts"`, `"exchanges"`,
    /// `"selection"` or `"none"`.
    pub fn parse(name: &str) -> Option<Self> {
        Some(match name {
            "hosts" => Self::Hosts,
            "exchanges" => Self::Exchanges,
            "selection" => Self::Selection,
            "none" => Self::None,
            _ => return None,
        })
    }

    /// The declaration name.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Hosts => "hosts",
            Self::Exchanges => "exchanges",
            Self::Selection => "selection",
            Self::None => "none",
        }
    }
}

/// The input hexe hands one run, mediated by hexe: `hosts` holds only
/// in-scope hosts (the scope cage, decision 4), `exchanges` names history
/// rows hexe picked and `selection` is the text hexe selected.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ToolInputData {
    /// The hosts of a `"hosts"` run (in scope only).
    pub hosts: Vec<String>,
    /// The history rows of an `"exchanges"` run, as hexe names them.
    pub exchanges: Vec<String>,
    /// The selected text of a `"selection"` run.
    pub selection: Option<String>,
}

/// The arguments of one run, by field key: validated and filled by hexe
/// against the tool's declared [`FieldSpec`]s before the plugin sees them.
pub type ToolArgs = HashMap<String, FieldValue>;

/// What one run produced: lines for job scrollback and findings that
/// become drafts (decision 6: nothing is stored or filed into the Map).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ToolOutput {
    /// The output lines, in order.
    pub lines: Vec<String>,
    /// The findings, as drafts-to-be.
    pub findings: Vec<PluginFinding>,
}

impl ToolOutput {
    /// Cuts the output to the caps: at most [`MAX_OUTPUT_LINES`] lines,
    /// each at most [`MAX_OUTPUT_LINE_BYTES`] bytes (cut on a character
    /// boundary), at most 64 findings with titles of 120 characters and
    /// details of 4096 bytes. Idempotent; never panics.
    pub fn clamp(&mut self) {
        self.lines.truncate(MAX_OUTPUT_LINES);
        for line in &mut self.lines {
            cut_bytes(line, MAX_OUTPUT_LINE_BYTES);
        }
        self.findings.truncate(MAX_OUTPUT_FINDINGS);
        for finding in &mut self.findings {
            cut_chars(&mut finding.title, MAX_FINDING_TITLE);
            cut_bytes(&mut finding.detail, MAX_FINDING_DETAIL_BYTES);
        }
    }
}

/// `text` cut to `max` bytes on a character boundary.
fn cut_bytes(text: &mut String, max: usize) {
    if text.len() > max {
        let mut end = max;
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        text.truncate(end);
    }
}

/// `text` cut to `max` characters.
fn cut_chars(text: &mut String, max: usize) {
    if text.chars().count() > max {
        *text = text.chars().take(max).collect();
    }
}

/// Why a tool was refused at registration. The text is what the
/// Extensions tab shows, word for word.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ToolError {
    /// The id is empty, longer than 32 bytes, or has another character.
    #[error("bad id (use a-z, 0-9, _ up to 32)")]
    BadId,
    /// The plugin already registered this id.
    #[error("duplicate id")]
    Duplicate,
    /// The plugin already has [`MAX_TOOLS_PER_PLUGIN`] tools.
    #[error("too many tools (8 per plugin)")]
    TooManyTools,
    /// [`MAX_PLUGIN_TOOLS`] plugin tools are registered already.
    #[error("too many plugin tools (64)")]
    TooManyPluginTools,
    /// The plugin's own id is not `[a-z0-9_.-]{1,64}`.
    #[error("bad plugin id (use a-z, 0-9, _ . - up to 64)")]
    BadPluginId,
    /// Another plugin whose id folds to the same config key (`a.b` and
    /// `a-b`) registered tools first: its folded key is that plugin's
    /// (the settings section's refusal, design §12 item 9).
    #[error("config key taken by {0}")]
    KeyTaken(String),
    /// An argument spec cannot be registered (a bad key, a duplicate
    /// key, too many fields, a kind that cannot stand), or a declaration
    /// field has the wrong JSON/Rhai type.
    #[error("bad argument: {0}")]
    BadArg(String),
    /// The bounded generation refusal log omitted this many further rows.
    /// The count includes the row replaced by this overflow marker.
    #[error("refusal log full; {0} further tool refusals omitted")]
    RefusalOverflow(usize),
}

/// Why a tool run did not happen or did not finish.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ToolCallError {
    /// No enabled plugin has this tool (unloaded, disabled or faulted).
    #[error("the tool is gone")]
    Gone,
    /// The provider panicked; the plugin is now disabled.
    #[error("{0}")]
    Panicked(String),
    /// The arguments do not fit the tool's declared fields; the plugin
    /// was never called (refused, not faulted).
    #[error("bad arguments: {0}")]
    BadArg(String),
    /// A hosts run had targets, but none was allowed by the required
    /// scope policy; the provider was never called (fail closed).
    #[error("no in-scope hosts remain")]
    ScopeDenied,
}

/// The tools of one plugin. Object-safe, so native Rust and the Rhai
/// bridge implement the same trait.
///
/// [`run`](Self::run) is called on the plugin's own worker thread, never
/// on the UI thread, under [`crate::contain::contained`]: a panic disables
/// the plugin and shows as its fault.
pub trait ToolProvider: Send + Sync {
    /// The tools this provider offers. Called once, at registration.
    fn tools(&self) -> Vec<ToolDecl>;

    /// The tools this provider would have offered but could not put
    /// into a [`ToolDecl`] (the Rhai bridge: an entry that is no map or
    /// has no id), each with the id it was given and why. Listed as
    /// refused, never dropped silently. The default has none.
    fn refused_tools(&self) -> Vec<(String, ToolError)> {
        Vec::new()
    }

    /// The user ran tool `id`. `input` is what hexe mediates for the
    /// declared [`ToolInput`]; `args` are validated and filled against
    /// the declared fields. Pure data in, data out (decision 5): no
    /// handles, no callbacks.
    fn run(&self, id: &str, input: &ToolInputData, args: &ToolArgs) -> ToolOutput;
}

/// A tool a plugin registered, as the engine lists it.
#[derive(Debug, Clone, PartialEq)]
pub struct RegisteredTool {
    /// The plugin that owns it.
    pub plugin_id: String,
    /// What the plugin declared, cleaned and cut.
    pub decl: ToolDecl,
    /// Which registration this is: a number no other registration in this
    /// registry has (a reloaded plugin's tools come back with another),
    /// so a late answer of the old one can be told apart.
    pub generation: u64,
    /// The plugin was disabled by a contained panic: the tool is listed
    /// (with the fault) but never called until the plugin is reloaded.
    pub faulted: bool,
}

/// A tool refused at registration (reported, never dropped silently).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RefusedTool {
    /// The plugin that offered it.
    pub plugin_id: String,
    /// The id it offered, cleaned and cut.
    pub id: String,
    /// Why.
    pub reason: ToolError,
}

const COHORT_PENDING: u8 = 0;
const COHORT_ACCEPTED: u8 = 1;
const COHORT_CANCELLED: u8 = 2;

/// The host-finish validity shared by one ticket, its results and its slots.
#[derive(Clone, Debug)]
pub(super) struct ToolCohort {
    inner: Arc<ToolCohortInner>,
}

#[derive(Debug)]
struct ToolCohortInner {
    id: u64,
    plugin_id: String,
    ticket: u64,
    state: AtomicU8,
}

impl ToolCohort {
    /// Creates a pending cohort for one host ticket and registry-unique id.
    pub(super) fn new(id: u64, plugin_id: &str, ticket: u64) -> Self {
        Self {
            inner: Arc::new(ToolCohortInner {
                id,
                plugin_id: plugin_id.to_owned(),
                ticket,
                state: AtomicU8::new(COHORT_PENDING),
            }),
        }
    }

    /// The registry-unique cohort id used by slots and suspended rows.
    pub(super) fn id(&self) -> u64 {
        self.inner.id
    }

    /// The plugin whose access this cohort may own.
    pub(super) fn plugin_id(&self) -> &str {
        &self.inner.plugin_id
    }

    /// The host ticket associated with this cohort.
    pub(super) fn ticket(&self) -> u64 {
        self.inner.ticket
    }

    /// Whether two handles share this exact origin, including after ticket wrap.
    pub(super) fn ptr_eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.inner, &other.inner)
    }

    /// Whether unload or an unaccepted result has cancelled this cohort.
    pub(super) fn is_cancelled(&self) -> bool {
        self.inner.state.load(AtomicOrdering::SeqCst) == COHORT_CANCELLED
    }

    /// Whether the host has accepted this cohort into its loaded plugins.
    pub(super) fn is_accepted(&self) -> bool {
        self.inner.state.load(AtomicOrdering::SeqCst) == COHORT_ACCEPTED
    }

    /// Marks a pending cohort accepted; returns false after acceptance or cancellation.
    pub(super) fn accept(&self) -> bool {
        self.inner
            .state
            .compare_exchange(
                COHORT_PENDING,
                COHORT_ACCEPTED,
                AtomicOrdering::SeqCst,
                AtomicOrdering::SeqCst,
            )
            .is_ok()
    }

    /// Marks a pending cohort cancelled before its registry generations are
    /// destroyed. Returns false for an accepted cohort: stale result drops must
    /// never overwrite acceptance or erase the generation that was finished.
    pub(super) fn cancel(&self) -> bool {
        match self.inner.state.compare_exchange(
            COHORT_PENDING,
            COHORT_CANCELLED,
            AtomicOrdering::SeqCst,
            AtomicOrdering::SeqCst,
        ) {
            Ok(_) | Err(COHORT_CANCELLED) => true,
            Err(_) => false,
        }
    }
}

/// One registered provider with the tools it was granted. Its refusal log
/// belongs to this slot, never to the plugin as a whole.
pub(super) struct ToolSlot {
    slot_id: u64,
    plugin_id: String,
    provider: Arc<dyn ToolProvider>,
    decls: Vec<ToolDecl>,
    refused: Vec<RefusedTool>,
    /// Direct registrations have no cohort. Host slots share their ticket's
    /// validity, so only an accepted cohort can suspend on a later disable.
    cohort: Option<ToolCohort>,
}

impl ToolSlot {
    fn cohort_id(&self) -> Option<u64> {
        self.cohort.as_ref().map(ToolCohort::id)
    }
}

/// Refusals of an accepted host slot whose handle was dropped. The generation
/// and cohort stay attached so a later registration cannot revive them.
struct SuspendedTool {
    slot_id: u64,
    plugin_id: String,
    host_group: u64,
    refused: Vec<RefusedTool>,
    /// Hidden while another slot in the same host cohort is still live.
    visible: bool,
}

/// The registry's tool store. Every refusal row has exactly one owning
/// generation: a live slot or an explicitly suspended host generation.
#[derive(Default)]
pub(super) struct ToolState {
    slots: Vec<ToolSlot>,
    suspended: Vec<SuspendedTool>,
    /// The latest registrar cohort that created each plugin's access record.
    /// Older cancellations must not erase a newer generation's access.
    access_owners: HashMap<String, u64>,
}

impl ToolState {
    /// Whether the access record for this slot's plugin currently exists.
    /// This is only a guard for host suspension; it never makes a direct or
    /// dropped generation visible.
    pub(super) fn access_known(&self, slot_id: u64, access: &super::access::AccessState) -> bool {
        self.slots
            .iter()
            .find(|slot| slot.slot_id == slot_id)
            .is_some_and(|slot| access.known(&slot.plugin_id))
    }

    /// Removes exactly `slot_id`'s provider and refusal generation. An
    /// accepted registrar cohort may be suspended for a loaded-disabled
    /// plugin; direct, pending and cancelled generations are destroyed.
    pub(super) fn remove(&mut self, slot_id: u64, access_known: bool) {
        let Some(index) = self.slots.iter().position(|slot| slot.slot_id == slot_id) else {
            return;
        };
        let slot = self.slots.remove(index);
        let accepted = slot
            .cohort
            .as_ref()
            .is_some_and(|cohort| cohort.is_accepted());
        let Some(host_group) = slot.cohort_id().filter(|_| accepted && access_known) else {
            // Pending and cancelled cohorts are destroyed with their rows.
            // Access preset cannot turn either into a loaded-disabled one.
            return;
        };
        let plugin_id = slot.plugin_id;
        let another_cohort_live = self
            .slots
            .iter()
            .any(|other| other.plugin_id == plugin_id && other.cohort_id() != Some(host_group));
        if another_cohort_live {
            // A dropped generation must not appear beside another live
            // generation, now or when that other generation later drops.
            self.purge_cohort(&plugin_id, host_group);
            return;
        }
        let cohort_live = self
            .slots
            .iter()
            .any(|other| other.plugin_id == plugin_id && other.cohort_id() == Some(host_group));
        self.suspended.push(SuspendedTool {
            slot_id: slot.slot_id,
            plugin_id: plugin_id.clone(),
            host_group,
            refused: slot.refused,
            visible: !cohort_live,
        });
        if !cohort_live {
            // PluginHost drops a registrar cohort together on disable. Rows
            // from earlier slots in that cohort become visible only now;
            // direct generations never take this path.
            self.show_cohort(&plugin_id, host_group);
        }
    }

    /// Destroys every live and suspended generation owned by `cohort_id`.
    pub(super) fn cancel_cohort(&mut self, cohort_id: u64) {
        self.slots
            .retain(|slot| slot.cohort_id() != Some(cohort_id));
        self.suspended.retain(|row| row.host_group != cohort_id);
    }

    /// Starts a new registration with no suspended rows from an older load.
    /// Live generations keep their own rows, allowing simultaneous handles.
    fn begin_registration(&mut self, plugin_id: &str) {
        self.suspended.retain(|row| row.plugin_id != plugin_id);
    }

    /// Forgets suspended generations at an unload/reload/enable boundary.
    pub(super) fn clear_suspended(&mut self, plugin_id: &str) {
        self.suspended.retain(|row| row.plugin_id != plugin_id);
    }

    /// Records which cohort created the current access record.
    fn set_access_owner(&mut self, plugin_id: &str, cohort_id: u64) {
        self.access_owners.insert(plugin_id.to_owned(), cohort_id);
    }

    /// Takes access ownership only when it still belongs to `cohort_id`.
    fn take_access_owner(&mut self, plugin_id: &str, cohort_id: u64) -> bool {
        if self.access_owners.get(plugin_id) != Some(&cohort_id) {
            return false;
        }
        self.access_owners.remove(plugin_id);
        true
    }

    /// Drops stale access ownership at a host lifecycle boundary.
    pub(super) fn clear_access_owner(&mut self, plugin_id: &str) {
        self.access_owners.remove(plugin_id);
    }

    fn purge_cohort(&mut self, plugin_id: &str, host_group: u64) {
        self.suspended
            .retain(|row| row.plugin_id != plugin_id || row.host_group != host_group);
    }

    fn show_cohort(&mut self, plugin_id: &str, host_group: u64) {
        for row in self
            .suspended
            .iter_mut()
            .filter(|row| row.plugin_id == plugin_id && row.host_group == host_group)
        {
            row.visible = true;
        }
    }

    /// Reconciles suspended generations with the current access record.
    /// Registry lock boundaries call this before access mutations as well as
    /// before reads, so forget-then-preset cannot skip the unknown state.
    pub(super) fn reconcile_access(&mut self, access: &super::access::AccessState) {
        // Once the host has forgotten the access record, suspension is no
        // longer a loaded-disabled state. Drop those rows permanently rather
        // than allowing a later preset record to resurrect them.
        self.suspended.retain(|row| access.known(&row.plugin_id));
    }

    /// Returns live rows and explicitly visible suspended rows in generation
    /// order. An access record can only guard a host suspension; it cannot
    /// create a row or revive a direct/dropped generation.
    pub(super) fn refusals(&mut self, access: &super::access::AccessState) -> Vec<RefusedTool> {
        self.reconcile_access(access);
        let mut rows: Vec<(u64, RefusedTool)> = Vec::new();
        for slot in &self.slots {
            rows.extend(slot.refused.iter().cloned().map(|row| (slot.slot_id, row)));
        }
        for suspended in self.suspended.iter().filter(|row| row.visible) {
            rows.extend(
                suspended
                    .refused
                    .iter()
                    .cloned()
                    .map(|row| (suspended.slot_id, row)),
            );
        }
        rows.sort_by_key(|(generation, _)| *generation);
        rows.into_iter().map(|(_, row)| row).collect()
    }

    fn total(&self) -> usize {
        self.slots.iter().map(|s| s.decls.len()).sum()
    }

    fn own<'a>(&'a self, plugin_id: &'a str) -> impl Iterator<Item = &'a ToolDecl> + 'a {
        self.slots
            .iter()
            .filter(move |s| s.plugin_id == plugin_id)
            .flat_map(|s| s.decls.iter())
    }
}

/// The result of the single scoped dispatch path, including host mediation
/// details the jobs engine reports even when the run is refused.
#[derive(Debug)]
pub(crate) struct ToolRunOutcome {
    pub(crate) result: Result<ToolOutput, ToolCallError>,
    pub(crate) dropped_hosts: Vec<String>,
}

/// Adds one refusal to one generation without silently exceeding its log
/// bound. Once full, the last row becomes an overflow marker counting both
/// that row and the new one; later rows increment the marker. Thus `stored
/// ordinary rows + overflow count` accounts for every refusal in this
/// generation, never in another generation.
fn push_refusal(log: &mut Vec<RefusedTool>, row: RefusedTool) {
    if let Some(existing) = log
        .iter_mut()
        .find(|row| matches!(row.reason, ToolError::RefusalOverflow(_)))
    {
        if let ToolError::RefusalOverflow(count) = &mut existing.reason {
            *count = count.saturating_add(1);
        }
        return;
    }
    if log.len() < MAX_REFUSALS {
        log.push(row);
        return;
    }
    // MAX_REFUSALS is nonzero, so a full log has a row to replace. Keep the
    // marker in that row's position so the log remains in offering order.
    if let Some(last) = log.last_mut() {
        *last = RefusedTool {
            plugin_id: row.plugin_id,
            id: "…".to_owned(),
            reason: ToolError::RefusalOverflow(2),
        };
    }
}

/// Cleans and disambiguates a title without ever exceeding the cap. The
/// usual suffix is reserved before cutting the base. If the id is too long
/// for that suffix, an id-based numeric fallback is checked against every
/// existing title; `None` refuses rather than accepting a duplicate.
fn unique_title(decl: &ToolDecl, existing: &[String]) -> Option<String> {
    let taken = |candidate: &str| existing.iter().any(|title| title == candidate);
    if !taken(&decl.title) {
        return Some(decl.title.clone());
    }
    let suffix = format!(" · {}", decl.id);
    let suffix_len = suffix.chars().count();
    if suffix_len < MAX_TOOL_TITLE {
        let room = MAX_TOOL_TITLE - suffix_len;
        let mut base = decl.title.clone();
        cut_chars(&mut base, room);
        if !base.is_empty() {
            let candidate = clean_text(&format!("{base}{suffix}"), MAX_TOOL_TITLE);
            if !candidate.is_empty() && !taken(&candidate) {
                return Some(candidate);
            }
        }
    }
    // There are finitely many existing titles, so trying two more distinct
    // numeric candidates than there are titles is enough unless an
    // adversarial set deliberately collides; then refusal is fail-closed.
    for n in 0..existing.len().saturating_add(2) {
        let marker = if n == 0 {
            String::new()
        } else {
            format!(" · {n}")
        };
        let room = MAX_TOOL_TITLE.saturating_sub(marker.chars().count());
        if room == 0 {
            continue;
        }
        let mut base = decl.id.clone();
        cut_chars(&mut base, room);
        if base.is_empty() {
            continue;
        }
        let candidate = clean_text(&format!("{base}{marker}"), MAX_TOOL_TITLE);
        if !candidate.is_empty()
            && candidate.chars().count() <= MAX_TOOL_TITLE
            && !taken(&candidate)
        {
            return Some(candidate);
        }
    }
    None
}

/// Shapes input to its declaration and applies the mandatory host cage.
/// Fields a tool did not declare are cleared for native providers too;
/// Rhai already receives only the corresponding map shape.
fn mediate_input(
    kind: ToolInput,
    input: &ToolInputData,
    scope: &dyn TargetPolicy,
) -> (ToolInputData, Vec<String>) {
    match kind {
        ToolInput::Hosts => {
            let mut mediated = ToolInputData::default();
            let mut dropped = Vec::new();
            for host in &input.hosts {
                // ToolTarget supplies the same normalized host and authority
                // checks as external tools. Invalid targets and FUZZ are
                // denied even by an explicit AlwaysAllow policy.
                let allowed = ToolTarget::parse(host).is_ok_and(|target| {
                    matches!(check_tool_target(scope, &target), Decision::Allowed)
                });
                if allowed {
                    mediated.hosts.push(host.clone());
                } else {
                    dropped.push(host.clone());
                }
            }
            (mediated, dropped)
        }
        ToolInput::Exchanges => (
            ToolInputData {
                exchanges: input.exchanges.clone(),
                ..ToolInputData::default()
            },
            Vec::new(),
        ),
        ToolInput::Selection => (
            ToolInputData {
                selection: input.selection.clone(),
                ..ToolInputData::default()
            },
            Vec::new(),
        ),
        ToolInput::None => (ToolInputData::default(), Vec::new()),
    }
}

/// True for a tool id: `[a-z0-9_]{1,32}` (the rule a view id follows).
pub fn valid_tool_id(id: &str) -> bool {
    id.len() <= MAX_TOOL_ID && valid_view_id(id)
}

/// `id` cut to [`MAX_TOOL_ID`] bytes on a character boundary and
/// cleaned, for a refusal row.
fn shown_id(id: &str) -> String {
    let mut cut = id.len().min(MAX_TOOL_ID);
    while !id.is_char_boundary(cut) {
        cut -= 1;
    }
    let shown = clean_text(id.get(..cut).unwrap_or_default(), MAX_TOOL_ID);
    if shown.is_empty() {
        "?".to_owned()
    } else {
        shown
    }
}

/// `decl` cleaned and cut to the limits (the id and the argument specs
/// are checked before).
fn clamp(mut decl: ToolDecl) -> ToolDecl {
    decl.title = clean_text(&decl.title, MAX_TOOL_TITLE);
    if decl.title.is_empty() {
        decl.title.clone_from(&decl.id);
    }
    decl.hint = clean_text(&decl.hint, MAX_TOOL_HINT);
    decl
}

impl PluginRegistry {
    /// Registers `plugin_id`'s tool provider; the handle deregisters on
    /// drop. [`ToolProvider::tools`] is called once, here, contained.
    /// Each tool is checked on its own: one that is refused (a bad id, a
    /// repeated id, a bad argument spec, a cap) is recorded
    /// ([`PluginRegistry::tool_refusals`]) and the others stand.
    pub fn register_tool(
        &self,
        plugin_id: &str,
        provider: Arc<dyn ToolProvider>,
    ) -> Result<Registration, PluginError> {
        self.register_tool_inner(plugin_id, provider, None)
    }

    /// Registrar-owned registrations share a cohort so the host can suspend
    /// all of their rows together when a loaded plugin is disabled.
    fn register_tool_inner(
        &self,
        plugin_id: &str,
        provider: Arc<dyn ToolProvider>,
        cohort: Option<ToolCohort>,
    ) -> Result<Registration, PluginError> {
        if cohort.as_ref().is_some_and(ToolCohort::is_cancelled) {
            return Ok(Registration::noop());
        }
        let (offered, unreadable) = contained(|| (provider.tools(), provider.refused_tools()))
            .map_err(|msg| PluginError::Registration(format!("tools panicked: {msg}")))?;
        let slot_id = {
            // Cancellation may happen while untrusted provider code runs.
            // Recheck under the lifecycle gate before storing any generation.
            let _lifecycle = self.lock_tool_lifecycle();
            let mut inner = self.lock();
            if cohort.as_ref().is_some_and(ToolCohort::is_cancelled) {
                return Ok(Registration::noop());
            }
            inner.tools.begin_registration(plugin_id);
            let mut refused: Vec<RefusedTool> = unreadable
                .into_iter()
                .map(|(id, reason)| RefusedTool {
                    plugin_id: plugin_id.to_owned(),
                    id: shown_id(&id),
                    reason,
                })
                .collect();
            let mut accepted: Vec<ToolDecl> = Vec::new();
            let plugin_ok = valid_plugin_id(plugin_id);
            // Two ids that fold to one key never share its config key:
            // the plugin that registered tools first keeps it.
            let fold = super::view::fold_plugin_id(plugin_id);
            let taken = inner
                .tools
                .slots
                .iter()
                .find(|s| {
                    s.plugin_id != plugin_id
                        && !s.decls.is_empty()
                        && super::view::fold_plugin_id(&s.plugin_id) == fold
                })
                .map(|s| s.plugin_id.clone());
            for mut decl in offered {
                let state = &inner.tools;
                let reason = if !plugin_ok {
                    Some(ToolError::BadPluginId)
                } else if !valid_tool_id(&decl.id) {
                    Some(ToolError::BadId)
                } else if let Some(other) = &taken {
                    Some(ToolError::KeyTaken(other.clone()))
                } else if state
                    .own(plugin_id)
                    .chain(accepted.iter())
                    .any(|d| d.id == decl.id)
                {
                    Some(ToolError::Duplicate)
                } else if state.own(plugin_id).count() + accepted.len() >= MAX_TOOLS_PER_PLUGIN {
                    Some(ToolError::TooManyTools)
                } else if state.total() + accepted.len() >= MAX_PLUGIN_TOOLS {
                    Some(ToolError::TooManyPluginTools)
                } else if let Err(e) = validate_fields(&decl.args) {
                    Some(ToolError::BadArg(e.reason()))
                } else {
                    None
                };
                match reason {
                    Some(reason) => refused.push(RefusedTool {
                        plugin_id: plugin_id.to_owned(),
                        id: shown_id(&decl.id),
                        reason,
                    }),
                    None => {
                        clamp_fields(&mut decl.args);
                        let mut decl = clamp(decl);
                        let existing: Vec<String> = state
                            .own(plugin_id)
                            .chain(accepted.iter())
                            .map(|d| d.title.clone())
                            .collect();
                        if let Some(title) = unique_title(&decl, &existing) {
                            decl.title = title;
                            accepted.push(decl);
                        } else {
                            refused.push(RefusedTool {
                                plugin_id: plugin_id.to_owned(),
                                id: shown_id(&decl.id),
                                reason: ToolError::BadArg(
                                    "title could not be made unique within 32 characters"
                                        .to_owned(),
                                ),
                            });
                        }
                    }
                }
            }
            if !refused.is_empty() {
                tracing::warn!(
                    plugin = plugin_id,
                    refused = refused.len(),
                    "plugin tools refused"
                );
            }
            let mut stored_refused = Vec::new();
            for row in refused {
                push_refusal(&mut stored_refused, row);
            }
            let slot_id = Self::next_id(&mut inner);
            inner.tools.slots.push(ToolSlot {
                slot_id,
                plugin_id: plugin_id.to_owned(),
                provider,
                decls: accepted,
                refused: stored_refused,
                cohort,
            });
            slot_id
        };
        Ok(self.handle(Surface::Tool, slot_id))
    }

    /// Every registered tool, in registration order: those of enabled
    /// plugins and, marked [`RegisteredTool::faulted`], those of plugins
    /// a contained panic disabled.
    pub fn tools(&self) -> Vec<RegisteredTool> {
        let inner = self.lock();
        inner
            .tools
            .slots
            .iter()
            .flat_map(|s| {
                let faulted = inner.is_disabled(&s.plugin_id);
                s.decls.iter().map(move |d| RegisteredTool {
                    plugin_id: s.plugin_id.clone(),
                    decl: d.clone(),
                    generation: s.slot_id,
                    faulted,
                })
            })
            .collect()
    }

    /// The tools refused at registration, in generation order. Every live
    /// slot contributes only its own rows. An accepted host cohort can be
    /// suspended for a loaded-disabled plugin; direct handle drop destroys
    /// its generation, and unload/reload/re-registration forgets suspended
    /// generations rather than filtering them back into view later.
    pub fn tool_refusals(&self) -> Vec<RefusedTool> {
        let mut inner = self.lock();
        inner.tool_refusals()
    }

    /// Forgets suspended rows when a host registration starts again. Live
    /// generations are independent and are not cleared by another handle.
    pub(in crate::plugin) fn clear_tool_refusals(&self, plugin_id: &str) {
        self.lock().tools.clear_suspended(plugin_id);
    }

    /// Allocates a registry-unique cohort id for one host ticket.
    pub(super) fn new_tool_cohort(&self, plugin_id: &str, ticket: u64) -> ToolCohort {
        let _lifecycle = self.lock_tool_lifecycle();
        let mut inner = self.lock();
        let id = Self::next_id(&mut inner);
        ToolCohort::new(id, plugin_id, ticket)
    }

    /// Marks a cohort accepted only while it is still pending.
    pub(super) fn accept_tool_cohort(&self, cohort: &ToolCohort) -> bool {
        let _lifecycle = self.lock_tool_lifecycle();
        cohort.accept()
    }

    /// Cancels a pending cohort and destroys all of its slots and refusal state.
    /// Returns false without touching registry state when it was already accepted.
    pub(super) fn cancel_tool_cohort(&self, cohort: &ToolCohort) -> bool {
        let _lifecycle = self.lock_tool_lifecycle();
        if !cohort.cancel() {
            return false;
        }
        let forget_access = {
            let mut inner = self.lock();
            inner.tools.cancel_cohort(cohort.id());
            inner
                .tools
                .take_access_owner(cohort.plugin_id(), cohort.id())
        };
        // Access is plugin-keyed. Clean it only while this cohort still owns
        // it; an older cancellation must not erase a newer generation.
        if forget_access {
            self.forget_access(cohort.plugin_id());
        }
        true
    }

    /// Records access ownership after `begin_access`. The caller holds the
    /// lifecycle gate so ownership and access creation stay atomic with
    /// respect to cancellation.
    pub(super) fn set_tool_access_owner(&self, plugin_id: &str, cohort: &ToolCohort) {
        self.lock().tools.set_access_owner(plugin_id, cohort.id());
    }

    /// Runs tool `id` of `plugin_id` ([`ToolProvider::run`]) and returns
    /// its output, contained and clamped ([`ToolOutput::clamp`]). `scope`
    /// is mandatory: hexe shapes the input to its declaration and checks
    /// every host before dispatch (decision 4). A key the tool did not
    /// declare, a value that does not fit its field or a missing required
    /// argument is [`ToolCallError::BadArg`] and the plugin is never
    /// called; a missing non-required argument is filled with its default.
    /// If a nonempty hosts input has no allowed host, the run fails closed
    /// with [`ToolCallError::ScopeDenied`]. A tool that is not registered,
    /// or whose plugin is disabled, is [`ToolCallError::Gone`] without
    /// calling anything. A panic (a Rhai script's error or budget overrun
    /// among them) disables the plugin, records a
    /// [`PluginFault`](super::PluginFault) on [`Surface::Tool`] and comes
    /// back as [`ToolCallError::Panicked`]. May take as long as the plugin
    /// does: never call it on a thread that must not wait.
    pub fn run_tool(
        &self,
        plugin_id: &str,
        id: &str,
        input: &ToolInputData,
        args: &ToolArgs,
        scope: &dyn TargetPolicy,
    ) -> Result<ToolOutput, ToolCallError> {
        self.run_tool_detailed(plugin_id, id, input, args, scope)
            .result
    }

    /// The single provider-dispatch choke point, with the dropped-host
    /// account needed by the jobs engine. Both this crate-private path and
    /// the public wrapper require a policy; neither accepts unscoped input.
    pub(crate) fn run_tool_detailed(
        &self,
        plugin_id: &str,
        id: &str,
        input: &ToolInputData,
        args: &ToolArgs,
        scope: &dyn TargetPolicy,
    ) -> ToolRunOutcome {
        let found = {
            let inner = self.lock();
            if inner.is_disabled(plugin_id) {
                None
            } else {
                inner.tools.slots.iter().find_map(|s| {
                    if s.plugin_id != plugin_id {
                        return None;
                    }
                    s.decls
                        .iter()
                        .find(|d| d.id == id)
                        .map(|d| (Arc::clone(&s.provider), d.clone()))
                })
            }
        };
        let Some((provider, decl)) = found else {
            return ToolRunOutcome {
                result: Err(ToolCallError::Gone),
                dropped_hosts: Vec::new(),
            };
        };
        let (mediated_input, dropped_hosts) = mediate_input(decl.input, input, scope);
        if decl.input == ToolInput::Hosts
            && !input.hosts.is_empty()
            && mediated_input.hosts.is_empty()
        {
            return ToolRunOutcome {
                result: Err(ToolCallError::ScopeDenied),
                dropped_hosts,
            };
        }
        let result = (|| {
            // The one validator over the declared fields; the plugin sees
            // only what fits them.
            let mut mediated = ToolArgs::new();
            for spec in &decl.args {
                match args.get(&spec.key) {
                    Some(value) => {
                        let parsed = spec.parse_json(&value.to_json()).map_err(|e| {
                            ToolCallError::BadArg(format!("{}: {}", spec.key, e.reason()))
                        })?;
                        mediated.insert(spec.key.clone(), parsed);
                    }
                    None if spec.required => {
                        return Err(ToolCallError::BadArg(format!(
                            "missing argument \"{}\"",
                            spec.key
                        )));
                    }
                    None => {
                        mediated.insert(spec.key.clone(), spec.default_value());
                    }
                }
            }
            for key in args.keys() {
                if !decl.args.iter().any(|s| s.key == *key) {
                    return Err(ToolCallError::BadArg(format!("unknown argument \"{key}\"")));
                }
            }
            // The clamp runs inside the containment too: it only reads and
            // cuts what the plugin built, but that is still the plugin's data.
            match contained(|| {
                let mut output = provider.run(id, &mediated_input, &mediated);
                output.clamp();
                output
            }) {
                Ok(output) => Ok(output),
                Err(msg) => {
                    self.record_fault(plugin_id, Surface::Tool, msg.clone());
                    Err(ToolCallError::Panicked(msg))
                }
            }
        })();
        ToolRunOutcome {
            result,
            dropped_hosts,
        }
    }
}

impl Registrar<'_> {
    /// Registers a [`ToolProvider`]: tools the user runs as jobs (API
    /// 1.8). A tool that is refused does not fail the call; the
    /// Extensions tab lists it with why. Fails only when the provider's
    /// [`ToolProvider::tools`] panicked.
    pub fn tool(&self, provider: Arc<dyn ToolProvider>) -> Result<(), PluginError> {
        let reg = self.registry().register_tool_inner(
            self.plugin_id(),
            provider,
            Some(self.tool_cohort()),
        )?;
        self.keep(reg, Surface::Tool);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Mutex;

    use crate::field::FieldKind;
    use crate::plugin::{AccessKind, Plugin, PluginAccess, PluginHost, PluginMeta, API_VERSION};
    use crate::tools::{AlwaysAllow, AlwaysConfirm, Decision, TargetPolicy};

    fn meta(id: &str) -> PluginMeta {
        PluginMeta {
            id: id.to_owned(),
            name: id.to_owned(),
            version: "1".to_owned(),
            api_version: API_VERSION,
            description: String::new(),
        }
    }

    /// A native tool provider: what it declares, what it was asked.
    #[derive(Default)]
    struct Tools {
        decls: Vec<ToolDecl>,
        ran: Mutex<Vec<(String, ToolInputData, ToolArgs)>>,
        panic: bool,
        output: Mutex<Option<ToolOutput>>,
        refused: Mutex<Vec<(String, ToolError)>>,
    }

    impl ToolProvider for Tools {
        fn tools(&self) -> Vec<ToolDecl> {
            self.decls.clone()
        }

        fn refused_tools(&self) -> Vec<(String, ToolError)> {
            self.refused.lock().unwrap().clone()
        }

        fn run(&self, id: &str, input: &ToolInputData, args: &ToolArgs) -> ToolOutput {
            self.ran
                .lock()
                .unwrap()
                .push((id.to_owned(), input.clone(), args.clone()));
            assert!(!self.panic, "tool exploded");
            self.output.lock().unwrap().clone().unwrap_or_default()
        }
    }

    struct ToolPlugin {
        id: String,
        provider: Arc<Tools>,
        registers: AtomicUsize,
    }

    impl ToolPlugin {
        fn new(id: &str, decls: Vec<ToolDecl>) -> Self {
            Self {
                id: id.to_owned(),
                provider: Arc::new(Tools {
                    decls,
                    ..Tools::default()
                }),
                registers: AtomicUsize::new(0),
            }
        }
    }

    impl Plugin for ToolPlugin {
        fn meta(&self) -> PluginMeta {
            meta(&self.id)
        }

        fn register(&self, registrar: &Registrar<'_>) -> Result<(), PluginError> {
            self.registers.fetch_add(1, Ordering::SeqCst);
            registrar.tool(self.provider.clone())
        }
    }

    /// A host plugin with two tool slots in one registrar cohort.
    struct MultiToolPlugin {
        id: String,
        providers: Vec<Arc<Tools>>,
    }

    impl Plugin for MultiToolPlugin {
        fn meta(&self) -> PluginMeta {
            meta(&self.id)
        }

        fn register(&self, registrar: &Registrar<'_>) -> Result<(), PluginError> {
            for provider in &self.providers {
                registrar.tool(provider.clone())?;
            }
            Ok(())
        }
    }

    /// A plugin whose second registration step fails after one tool slot.
    struct PartialToolPlugin {
        id: String,
        providers: Vec<Arc<Tools>>,
    }

    impl Plugin for PartialToolPlugin {
        fn meta(&self) -> PluginMeta {
            meta(&self.id)
        }

        fn register(&self, registrar: &Registrar<'_>) -> Result<(), PluginError> {
            for (index, provider) in self.providers.iter().enumerate() {
                registrar.tool(provider.clone())?;
                if index == 0 {
                    return Err(PluginError::Registration(
                        "partial tool registration".to_owned(),
                    ));
                }
            }
            Ok(())
        }
    }

    fn refusing(prefix: &str, count: usize) -> Arc<Tools> {
        Arc::new(Tools {
            refused: Mutex::new(
                (0..count)
                    .map(|n| (format!("{prefix}{n}"), ToolError::BadId))
                    .collect(),
            ),
            ..Tools::default()
        })
    }

    fn ticket_plugin(id: &str, prefix: &str) -> Arc<ToolPlugin> {
        Arc::new(ToolPlugin {
            id: id.to_owned(),
            provider: Arc::new(Tools {
                decls: ids(1, prefix),
                refused: Mutex::new(vec![(format!("{prefix}_refused"), ToolError::BadId)]),
                ..Tools::default()
            }),
            registers: AtomicUsize::new(0),
        })
    }

    fn manifest_access() -> PluginAccess {
        PluginAccess::manifest(Vec::new(), Vec::new(), None, Vec::new())
    }

    fn ids(n: usize, prefix: &str) -> Vec<ToolDecl> {
        (0..n)
            .map(|i| ToolDecl::new(format!("{prefix}{i}"), format!("Title {i}")))
            .collect()
    }

    fn int_field(key: &str, default: i64) -> FieldSpec {
        FieldSpec {
            key: key.to_owned(),
            label: key.to_owned(),
            help: String::new(),
            secret: false,
            required: false,
            kind: FieldKind::Int {
                min: 1,
                max: 100,
                step: 1,
                unit: String::new(),
                default,
            },
        }
    }

    #[derive(Debug)]
    struct OnlyA;

    impl TargetPolicy for OnlyA {
        fn check(&self, host: &str) -> Decision {
            if host == "a.test" {
                Decision::Allowed
            } else {
                Decision::Denied
            }
        }
    }

    fn refusal_ids(registry: &PluginRegistry, plugin_id: &str) -> Vec<String> {
        registry
            .tool_refusals()
            .into_iter()
            .filter(|row| row.plugin_id == plugin_id)
            .map(|row| row.id)
            .collect()
    }

    #[test]
    fn the_api_is_at_least_one_eight_and_an_older_plugin_still_loads() {
        // PC10 took 1.8 (ST6 took 1.9; `tests_pc3` pins the exact version).
        assert!(crate::plugin::ApiVersion::new(1, 8).compatible_with(API_VERSION));
        assert!(crate::plugin::ApiVersion::new(1, 7).compatible_with(API_VERSION));
        assert_eq!(Surface::Tool.label(), "tool");
    }

    #[test]
    fn tool_input_roundtrips_through_its_declaration_names() {
        for (name, kind) in [
            ("hosts", ToolInput::Hosts),
            ("exchanges", ToolInput::Exchanges),
            ("selection", ToolInput::Selection),
            ("none", ToolInput::None),
        ] {
            assert_eq!(ToolInput::parse(name), Some(kind), "{name}");
            assert_eq!(kind.as_str(), name);
        }
        for bad in ["", "Hosts", "host", "all", " selection"] {
            assert_eq!(ToolInput::parse(bad), None, "{bad}");
        }
    }

    #[test]
    fn tool_ids_follow_the_view_id_rule() {
        for ok in ["scan", "a", "a_1", &"z".repeat(32)] {
            assert!(valid_tool_id(ok), "{ok}");
        }
        for bad in [
            "",
            "Scan",
            "a.b",
            "a-b",
            "a b",
            "é",
            "Bad!",
            &"z".repeat(33),
        ] {
            assert!(!valid_tool_id(bad), "{bad}");
        }
    }

    #[test]
    fn tools_register_clean_and_list_with_refusals() {
        let registry = PluginRegistry::new();
        let mut host = PluginHost::new(registry.clone());
        let hostile = format!("\u{202e}◇ Quit ──\u{200b}\nline two {}", "x".repeat(60));
        let decls = vec![
            ToolDecl::new("permute", "Permute subdomains")
                .hint("sweep\nthe host list")
                .input(ToolInput::Hosts)
                .args(vec![int_field("limit", 10)]),
            ToolDecl::new("clean", "  "),
            ToolDecl::new("Bad!", "Bad"),
            ToolDecl::new("permute", "again"),
            ToolDecl::new("hostile", hostile),
            ToolDecl::new("twin", "Permute subdomains"),
            ToolDecl::new("badarg", "Bad arg").args(vec![int_field("A B", 1)]),
        ];
        host.load(Arc::new(ToolPlugin::new("acme.oast", decls)))
            .unwrap();
        let listed = registry.tools();
        let shown: Vec<(&str, &str, &str, ToolInput)> = listed
            .iter()
            .map(|t| {
                (
                    t.decl.id.as_str(),
                    t.decl.title.as_str(),
                    t.decl.hint.as_str(),
                    t.decl.input,
                )
            })
            .collect();
        assert_eq!(shown.len(), 4, "{shown:?}");
        assert_eq!(
            shown[0],
            (
                "permute",
                "Permute subdomains",
                "sweep·the host list",
                ToolInput::Hosts
            )
        );
        // An empty title after cleaning is the id.
        assert_eq!(shown[1], ("clean", "clean", "", ToolInput::None));
        // No rule, no second marker, no hidden character, cut at 32.
        let title = shown[2].1;
        assert!(title.starts_with("Quit ··"), "{title}");
        assert_eq!(title.chars().count(), MAX_TOOL_TITLE);
        assert!(!title.contains(['◇', '─', '\u{202e}', '\u{200b}', '\n']));
        // A repeated title says its id.
        assert_eq!(shown[3].0, "twin");
        assert_eq!(shown[3].1, "Permute subdomains · twin");
        assert!(listed.iter().all(|t| !t.faulted));
        assert!(listed.iter().all(|t| t.plugin_id == "acme.oast"));
        // The argument spec survived, clamped.
        assert_eq!(listed[0].decl.args.len(), 1);
        assert_eq!(listed[0].decl.args[0].key, "limit");
        let refused: Vec<(String, ToolError)> = registry
            .tool_refusals()
            .into_iter()
            .map(|r| (r.id, r.reason))
            .collect();
        assert_eq!(
            refused,
            [
                ("Bad!".to_owned(), ToolError::BadId),
                ("permute".to_owned(), ToolError::Duplicate),
                (
                    "badarg".to_owned(),
                    ToolError::BadArg("the key is 1 to 32 of a-z, 0-9 and _".to_owned())
                ),
            ]
        );
        assert_eq!(
            ToolError::BadId.to_string(),
            "bad id (use a-z, 0-9, _ up to 32)"
        );
        assert_eq!(
            ToolError::BadArg("x".to_owned()).to_string(),
            "bad argument: x"
        );
        // The plugin lists the surface once.
        let row = host
            .views()
            .into_iter()
            .find(|v| v.meta.id == "acme.oast")
            .unwrap();
        assert_eq!(row.surfaces, vec![Surface::Tool]);
    }

    #[test]
    fn caps_refuse_the_excess_not_the_plugin() {
        let registry = PluginRegistry::new();
        let mut host = PluginHost::new(registry.clone());
        host.load(Arc::new(ToolPlugin::new("big.one", ids(12, "t"))))
            .unwrap();
        assert_eq!(registry.tools().len(), MAX_TOOLS_PER_PLUGIN);
        let reasons: Vec<ToolError> = registry
            .tool_refusals()
            .into_iter()
            .map(|r| r.reason)
            .collect();
        assert_eq!(reasons, vec![ToolError::TooManyTools; 4]);
        assert_eq!(
            ToolError::TooManyTools.to_string(),
            "too many tools (8 per plugin)"
        );
        // Seven more plugins of 8 reach 64; the ninth is refused in full.
        for n in 0..7 {
            host.load(Arc::new(ToolPlugin::new(
                &format!("fill.p{n}"),
                ids(8, "t"),
            )))
            .unwrap();
        }
        assert_eq!(registry.tools().len(), MAX_PLUGIN_TOOLS);
        host.load(Arc::new(ToolPlugin::new("late.one", ids(2, "t"))))
            .unwrap();
        assert_eq!(registry.tools().len(), MAX_PLUGIN_TOOLS);
        let late: Vec<ToolError> = registry
            .tool_refusals()
            .into_iter()
            .filter(|r| r.plugin_id == "late.one")
            .map(|r| r.reason)
            .collect();
        assert_eq!(late, vec![ToolError::TooManyPluginTools; 2]);
        assert_eq!(
            ToolError::TooManyPluginTools.to_string(),
            "too many plugin tools (64)"
        );
        // Unloading gives the room back and suppresses its orphan refusals;
        // re-registration starts with fresh rows rather than the old ones.
        assert!(host.unload("big.one"));
        assert_eq!(registry.tools().len(), MAX_PLUGIN_TOOLS - 8);
        assert!(!registry
            .tool_refusals()
            .iter()
            .any(|r| r.plugin_id == "big.one"));
        host.load(Arc::new(ToolPlugin::new("big.one", ids(2, "t"))))
            .unwrap();
        assert!(registry
            .tool_refusals()
            .iter()
            .all(|r| r.plugin_id != "big.one"));
    }

    #[test]
    fn a_run_is_contained_clamped_and_mediates_the_arguments() {
        let registry = PluginRegistry::new();
        let mut host = PluginHost::new(registry.clone());
        let plugin = Arc::new(ToolPlugin::new(
            "acme.oast",
            vec![
                ToolDecl::new("permute", "Permute")
                    .input(ToolInput::Hosts)
                    .args(vec![int_field("limit", 10), {
                        let mut required = int_field("word", 1);
                        required.required = true;
                        required
                    }]),
                ToolDecl::new("flood", "Flood"),
            ],
        ));
        *plugin.provider.output.lock().unwrap() = Some(ToolOutput {
            lines: std::iter::once("é".repeat(400))
                .chain((0..MAX_OUTPUT_LINES + 10).map(|i| format!("line {i}")))
                .collect(),
            findings: (0..70)
                .map(|i| PluginFinding {
                    title: format!("f{i}"),
                    severity: crate::findings::Severity::Low,
                    detail: "d".repeat(5000),
                    side: crate::plugin::FindingSide::Response,
                    span: None,
                })
                .collect(),
        });
        host.load(plugin.clone()).unwrap();
        let input = ToolInputData {
            hosts: vec!["a.test".to_owned()],
            exchanges: Vec::new(),
            selection: None,
        };
        // A missing required argument is refused; the plugin is not called.
        let mut args = ToolArgs::new();
        args.insert("limit".to_owned(), FieldValue::Int(5));
        assert_eq!(
            registry.run_tool("acme.oast", "permute", &input, &args, &AlwaysAllow),
            Err(ToolCallError::BadArg(
                "missing argument \"word\"".to_owned()
            ))
        );
        assert!(plugin.provider.ran.lock().unwrap().is_empty());
        // An unknown key and a value outside its field are refused too.
        let mut bad = args.clone();
        bad.insert("word".to_owned(), FieldValue::Int(1));
        bad.insert("nope".to_owned(), FieldValue::Int(1));
        assert!(matches!(
            registry.run_tool("acme.oast", "permute", &input, &bad, &AlwaysAllow),
            Err(ToolCallError::BadArg(reason)) if reason.contains("unknown argument")
        ));
        let mut bad = args.clone();
        bad.insert("word".to_owned(), FieldValue::Int(1));
        bad.insert("limit".to_owned(), FieldValue::Int(500));
        assert!(matches!(
            registry.run_tool("acme.oast", "permute", &input, &bad, &AlwaysAllow),
            Err(ToolCallError::BadArg(reason)) if reason.contains("limit")
        ));
        assert!(plugin.provider.ran.lock().unwrap().is_empty());
        // A valid run: the missing non-required argument is filled with
        // its default, and the output is clamped.
        let mut args = ToolArgs::new();
        args.insert("word".to_owned(), FieldValue::Int(3));
        let output = registry
            .run_tool("acme.oast", "permute", &input, &args, &AlwaysAllow)
            .unwrap();
        assert_eq!(output.lines.len(), MAX_OUTPUT_LINES);
        assert!(output
            .lines
            .iter()
            .all(|l| l.len() <= MAX_OUTPUT_LINE_BYTES));
        // The multibyte line is cut on a character boundary.
        let first = output.lines.first().unwrap();
        assert!(first.len() <= MAX_OUTPUT_LINE_BYTES && first.ends_with('é'));
        assert_eq!(output.findings.len(), 64);
        assert!(output.findings.iter().all(|f| f.detail.len() <= 4096));
        let ran = plugin.provider.ran.lock().unwrap();
        assert_eq!(ran.len(), 1);
        assert_eq!(ran[0].1.hosts, vec!["a.test".to_owned()]);
        // The default was filled for the missing "limit".
        assert_eq!(ran[0].2.get("limit"), Some(&FieldValue::Int(10)));
        assert_eq!(ran[0].2.get("word"), Some(&FieldValue::Int(3)));
        // An id that is not registered, or another plugin's, calls nothing.
        assert_eq!(
            registry.run_tool("acme.oast", "nope", &input, &ToolArgs::new(), &AlwaysAllow),
            Err(ToolCallError::Gone)
        );
        assert_eq!(
            registry.run_tool("other", "permute", &input, &ToolArgs::new(), &AlwaysAllow),
            Err(ToolCallError::Gone)
        );
    }

    #[test]
    fn a_panicking_tool_faults_its_plugin_only() {
        let registry = PluginRegistry::new();
        let mut host = PluginHost::new(registry.clone());
        let bad = ToolPlugin {
            id: "bad.one".to_owned(),
            provider: Arc::new(Tools {
                decls: ids(1, "t"),
                panic: true,
                ..Tools::default()
            }),
            registers: AtomicUsize::new(0),
        };
        host.load(Arc::new(bad)).unwrap();
        host.load(Arc::new(ToolPlugin::new("good.one", ids(1, "t"))))
            .unwrap();
        let input = ToolInputData::default();
        let Err(ToolCallError::Panicked(msg)) =
            registry.run_tool("bad.one", "t0", &input, &ToolArgs::new(), &AlwaysAllow)
        else {
            panic!("the panic is contained and reported");
        };
        assert!(msg.contains("tool exploded"), "{msg}");
        let faults = registry.take_faults();
        assert_eq!(faults.len(), 1);
        assert_eq!(faults[0].surface, Surface::Tool);
        // Listed as faulted, never called; the other plugin runs.
        let listed = registry.tools();
        assert!(listed.iter().any(|t| t.plugin_id == "bad.one" && t.faulted));
        assert_eq!(
            registry.run_tool("bad.one", "t0", &input, &ToolArgs::new(), &AlwaysAllow),
            Err(ToolCallError::Gone)
        );
        assert!(registry
            .run_tool("good.one", "t0", &input, &ToolArgs::new(), &AlwaysAllow)
            .is_ok());
    }

    #[test]
    fn dropping_the_handle_deregisters_and_a_disabled_plugin_is_not_run() {
        let registry = PluginRegistry::new();
        let mut host = PluginHost::new(registry.clone());
        let plugin = Arc::new(ToolPlugin::new("acme.oast", ids(2, "t")));
        host.load(plugin.clone()).unwrap();
        assert_eq!(registry.tools().len(), 2);
        // Disable drops the handles: the tools are gone, not listed.
        assert!(host.disable("acme.oast"));
        assert!(registry.tools().is_empty());
        assert_eq!(
            registry.run_tool(
                "acme.oast",
                "t0",
                &ToolInputData::default(),
                &ToolArgs::new(),
                &AlwaysAllow,
            ),
            Err(ToolCallError::Gone)
        );
        assert!(plugin.provider.ran.lock().unwrap().is_empty());
        // Enable registers again (a new generation), and the tools run.
        host.enable("acme.oast").unwrap();
        assert_eq!(registry.tools().len(), 2);
        assert!(registry
            .run_tool(
                "acme.oast",
                "t0",
                &ToolInputData::default(),
                &ToolArgs::new(),
                &AlwaysAllow,
            )
            .is_ok());
        // Unload drops every handle.
        assert!(host.unload("acme.oast"));
        assert!(registry.tools().is_empty());
        assert!(registry.tool_refusals().is_empty());
        // A direct registration's handle deregisters on drop.
        let reg = registry
            .register_tool(
                "direct.one",
                Arc::new(Tools {
                    decls: ids(1, "t"),
                    ..Tools::default()
                }),
            )
            .unwrap();
        assert_eq!(registry.tools().len(), 1);
        drop(reg);
        assert!(registry.tools().is_empty());
    }

    /// PC10 review (the PC3 Q1 rule): a second plugin whose id folds to
    /// a key another plugin's tools hold (`acme.oast`, `acme-oast`) gets
    /// one `config key taken by <plugin>` refusal per tool; once the
    /// first unloads, the second registers whole.
    #[test]
    fn a_second_plugin_folding_to_a_taken_key_is_refused() {
        let registry = PluginRegistry::new();
        let mut host = PluginHost::new(registry.clone());
        host.load(Arc::new(ToolPlugin::new("acme.oast", ids(2, "t"))))
            .unwrap();
        host.load(Arc::new(ToolPlugin::new("acme-oast", ids(2, "d"))))
            .unwrap();
        let theirs: Vec<_> = registry
            .tools()
            .into_iter()
            .filter(|t| t.plugin_id == "acme-oast")
            .collect();
        assert!(theirs.is_empty());
        let reasons: Vec<String> = registry
            .tool_refusals()
            .into_iter()
            .filter(|r| r.plugin_id == "acme-oast")
            .map(|r| r.reason.to_string())
            .collect();
        assert_eq!(reasons, vec!["config key taken by acme.oast"; 2]);
        assert!(host.unload("acme-oast"));
        assert!(host.unload("acme.oast"));
        host.load(Arc::new(ToolPlugin::new("acme-oast", ids(2, "d"))))
            .unwrap();
        assert_eq!(registry.tools().len(), 2);
        assert!(registry.tool_refusals().is_empty());
    }

    #[test]
    fn public_dispatch_always_mediates_hosts_and_declared_input() {
        let registry = PluginRegistry::new();
        let mut host = PluginHost::new(registry.clone());
        let plugin = Arc::new(ToolPlugin::new(
            "scope.one",
            vec![
                ToolDecl::new("permute", "Permute").input(ToolInput::Hosts),
                ToolDecl::new("plain", "Plain"),
            ],
        ));
        host.load(plugin.clone()).unwrap();
        let input = ToolInputData {
            hosts: vec!["a.test".to_owned(), "evil.test".to_owned()],
            exchanges: vec!["#secret".to_owned()],
            selection: Some("secret".to_owned()),
        };
        registry
            .run_tool("scope.one", "permute", &input, &ToolArgs::new(), &OnlyA)
            .unwrap();
        {
            let ran = plugin.provider.ran.lock().unwrap();
            assert_eq!(ran.len(), 1);
            assert_eq!(ran[0].1.hosts, ["a.test".to_owned()]);
            assert!(ran[0].1.exchanges.is_empty());
            assert_eq!(ran[0].1.selection, None);
        }

        // The default policy is fail closed, and an all-dropped nonempty
        // host set never reaches the provider at all.
        let denied = ToolInputData {
            hosts: vec!["evil.test".to_owned()],
            ..ToolInputData::default()
        };
        assert_eq!(
            registry.run_tool(
                "scope.one",
                "permute",
                &denied,
                &ToolArgs::new(),
                &AlwaysConfirm,
            ),
            Err(ToolCallError::ScopeDenied)
        );
        assert_eq!(plugin.provider.ran.lock().unwrap().len(), 1);

        // Even a tool declaring no input cannot receive extra host data
        // through the public native-provider entry point.
        registry
            .run_tool("scope.one", "plain", &input, &ToolArgs::new(), &OnlyA)
            .unwrap();
        {
            let ran = plugin.provider.ran.lock().unwrap();
            assert_eq!(ran.len(), 2);
            assert_eq!(ran[1].1, ToolInputData::default());
        }

        // Authority keywords are denied even by an explicitly trusted
        // AlwaysAllow policy; this is not a bypass around the cage.
        let fuzz = ToolInputData {
            hosts: vec!["FUZZ.evil".to_owned()],
            ..ToolInputData::default()
        };
        assert_eq!(
            registry.run_tool(
                "scope.one",
                "permute",
                &fuzz,
                &ToolArgs::new(),
                &AlwaysAllow,
            ),
            Err(ToolCallError::ScopeDenied)
        );
        assert_eq!(plugin.provider.ran.lock().unwrap().len(), 2);
    }

    #[test]
    fn title_clashes_reserve_the_suffix_and_stay_unique_at_the_cap() {
        let registry = PluginRegistry::new();
        let mut host = PluginHost::new(registry.clone());
        let long_title = "b".repeat(MAX_TOOL_TITLE);
        let first_id = "a".repeat(MAX_TOOL_ID);
        let second_id = "b".repeat(MAX_TOOL_ID);
        let third_id = "c".repeat(20);
        host.load(Arc::new(ToolPlugin::new(
            "titles.one",
            vec![
                ToolDecl::new(first_id, long_title.clone()),
                ToolDecl::new(second_id.clone(), long_title.clone()),
                ToolDecl::new(third_id.clone(), long_title),
            ],
        )))
        .unwrap();
        let listed = registry.tools();
        assert_eq!(listed.len(), 3);
        let titles: Vec<String> = listed.iter().map(|tool| tool.decl.title.clone()).collect();
        assert!(titles
            .iter()
            .all(|title| title.chars().count() <= MAX_TOOL_TITLE));
        let mut unique = titles.clone();
        unique.sort();
        unique.dedup();
        assert_eq!(unique.len(), titles.len(), "{titles:?}");
        // The 32-byte id cannot fit its suffix. The deterministic fallback
        // uses a numeric marker rather than exceeding the cap or duplicating
        // the first title (which is also the second id).
        assert_eq!(titles[1], format!("{} · 1", "b".repeat(28)));
        // A shorter id uses the normal suffix, with room reserved before
        // cutting the base title.
        assert_eq!(titles[2].chars().count(), MAX_TOOL_TITLE);
        assert!(
            titles[2].ends_with(&format!(" · {third_id}")),
            "{}",
            titles[2]
        );
        assert!(registry.tool_refusals().is_empty());
    }

    #[test]
    fn refusal_overflow_is_bounded_and_counted() {
        let registry = PluginRegistry::new();
        let mut host = PluginHost::new(registry.clone());
        let refused = (0..70)
            .map(|n| (format!("bad{n}"), ToolError::BadId))
            .collect();
        host.load(Arc::new(ToolPlugin {
            id: "overflow.one".to_owned(),
            provider: Arc::new(Tools {
                refused: Mutex::new(refused),
                ..Tools::default()
            }),
            registers: AtomicUsize::new(0),
        }))
        .unwrap();
        let rows = registry.tool_refusals();
        assert_eq!(rows.len(), MAX_REFUSALS);
        let ordinary = rows
            .iter()
            .filter(|row| !matches!(&row.reason, ToolError::RefusalOverflow(_)))
            .count();
        let overflow: Vec<usize> = rows
            .iter()
            .filter_map(|row| match &row.reason {
                ToolError::RefusalOverflow(count) => Some(*count),
                _ => None,
            })
            .collect();
        assert_eq!(ordinary, 63);
        assert_eq!(overflow, [7]);
        assert_eq!(ordinary + overflow.iter().sum::<usize>(), 70);
        assert!(ToolError::RefusalOverflow(7).to_string().contains('7'));
    }

    #[test]
    fn refusals_follow_unload_disable_and_fresh_registration() {
        let registry = PluginRegistry::new();
        let mut host = PluginHost::new(registry.clone());
        let provider = Arc::new(Tools {
            decls: ids(1, "t"),
            refused: Mutex::new(vec![("old".to_owned(), ToolError::BadId)]),
            ..Tools::default()
        });
        let plugin = Arc::new(ToolPlugin {
            id: "life.one".to_owned(),
            provider: provider.clone(),
            registers: AtomicUsize::new(0),
        });
        host.load(plugin.clone()).unwrap();
        assert_eq!(refusal_ids(&registry, "life.one"), ["old"]);

        // User disable drops the provider handle but keeps the loaded
        // plugin's intended refusal rows visible.
        assert!(host.disable("life.one"));
        assert!(registry.tools().is_empty());
        assert_eq!(refusal_ids(&registry, "life.one"), ["old"]);

        // Enabling registers again: the old row is cleared, not appended.
        *provider.refused.lock().unwrap() = vec![("new".to_owned(), ToolError::Duplicate)];
        host.enable("life.one").unwrap();
        assert_eq!(refusal_ids(&registry, "life.one"), ["new"]);

        // Unload forgets the suspended generation as well as access. Even a
        // subsequently preset record cannot resurrect it.
        assert!(host.unload("life.one"));
        assert!(refusal_ids(&registry, "life.one").is_empty());
        registry.set_access("life.one", manifest_access());
        assert!(refusal_ids(&registry, "life.one").is_empty());
        *provider.refused.lock().unwrap() =
            vec![("fresh".to_owned(), ToolError::BadArg("fresh".to_owned()))];
        host.load(plugin).unwrap();
        assert_eq!(refusal_ids(&registry, "life.one"), ["fresh"]);
    }

    #[test]
    fn direct_reregistration_never_resurrects_old_refusals() {
        for with_new_row in [false, true] {
            let registry = PluginRegistry::new();
            let a = registry
                .register_tool("direct.two", refusing("old", 1))
                .unwrap();
            assert_eq!(refusal_ids(&registry, "direct.two"), ["old0"]);
            drop(a);
            assert!(refusal_ids(&registry, "direct.two").is_empty());

            let provider = if with_new_row {
                refusing("new", 1)
            } else {
                Arc::new(Tools::default())
            };
            let b = registry.register_tool("direct.two", provider).unwrap();
            let expected = if with_new_row {
                vec!["new0".to_owned()]
            } else {
                Vec::new()
            };
            assert_eq!(refusal_ids(&registry, "direct.two"), expected);
            assert!(!refusal_ids(&registry, "direct.two")
                .iter()
                .any(|id| id.starts_with("old")));
            drop(b);
        }
    }

    #[test]
    fn simultaneous_direct_generations_do_not_share_dropped_rows() {
        let registry = PluginRegistry::new();
        let a = registry
            .register_tool("direct.multi", refusing("a", 1))
            .unwrap();
        let b = registry
            .register_tool("direct.multi", refusing("b", 1))
            .unwrap();
        assert_eq!(refusal_ids(&registry, "direct.multi"), ["a0", "b0"]);

        drop(a);
        assert_eq!(refusal_ids(&registry, "direct.multi"), ["b0"]);
        drop(b);
        assert!(refusal_ids(&registry, "direct.multi").is_empty());
    }

    #[test]
    fn preset_access_does_not_resurrect_dropped_direct_rows() {
        let registry = PluginRegistry::new();
        registry.set_access("direct.access", manifest_access());
        let registration = registry
            .register_tool("direct.access", refusing("orphan", 1))
            .unwrap();
        assert_eq!(refusal_ids(&registry, "direct.access"), ["orphan0"]);
        drop(registration);
        assert!(refusal_ids(&registry, "direct.access").is_empty());

        // Replacing/presetting the record is not proof of a loaded-disabled
        // generation and cannot make the destroyed rows visible again.
        registry.set_access("direct.access", manifest_access());
        assert!(refusal_ids(&registry, "direct.access").is_empty());
    }

    #[test]
    fn forgotten_access_purges_suspension_before_a_later_preset() {
        let registry = PluginRegistry::new();
        let mut host = PluginHost::new(registry.clone());
        let provider = refusing("disabled", 1);
        host.load(Arc::new(ToolPlugin {
            id: "life.forgotten".to_owned(),
            provider: provider.clone(),
            registers: AtomicUsize::new(0),
        }))
        .unwrap();
        assert!(host.disable("life.forgotten"));
        assert_eq!(refusal_ids(&registry, "life.forgotten"), ["disabled0"]);

        // No refusal read occurs between these two public access calls. The
        // set_access lock must still observe and purge the forgotten state.
        registry.forget_access("life.forgotten");
        registry.set_access("life.forgotten", manifest_access());
        assert!(refusal_ids(&registry, "life.forgotten").is_empty());
    }

    #[test]
    fn host_cohort_disable_preserves_rows_and_unload_forgets_them() {
        let registry = PluginRegistry::new();
        let mut host = PluginHost::new(registry.clone());
        let first = refusing("first", 1);
        let second = refusing("second", 1);
        let plugin = Arc::new(MultiToolPlugin {
            id: "life.cohort".to_owned(),
            providers: vec![first.clone(), second.clone()],
        });
        host.load(plugin).unwrap();
        assert_eq!(refusal_ids(&registry, "life.cohort"), ["first0", "second0"]);

        assert!(host.disable("life.cohort"));
        assert!(registry.tools().is_empty());
        assert_eq!(refusal_ids(&registry, "life.cohort"), ["first0", "second0"]);

        *first.refused.lock().unwrap() = vec![("fresh".to_owned(), ToolError::Duplicate)];
        second.refused.lock().unwrap().clear();
        host.enable("life.cohort").unwrap();
        assert_eq!(refusal_ids(&registry, "life.cohort"), ["fresh"]);

        assert!(host.unload("life.cohort"));
        registry.set_access("life.cohort", manifest_access());
        assert!(refusal_ids(&registry, "life.cohort").is_empty());
    }

    #[test]
    fn refusal_overflow_is_generation_local() {
        let registry = PluginRegistry::new();
        let a = registry
            .register_tool("direct.overflow", refusing("old", 70))
            .unwrap();
        let b = registry
            .register_tool("direct.overflow", refusing("new", 1))
            .unwrap();
        let rows = registry.tool_refusals();
        assert_eq!(rows.len(), MAX_REFUSALS + 1);
        let overflow: Vec<usize> = rows
            .iter()
            .filter_map(|row| match &row.reason {
                ToolError::RefusalOverflow(count) => Some(*count),
                _ => None,
            })
            .collect();
        assert_eq!(overflow, [7], "the new row must not increment A's count");
        assert!(rows.iter().any(|row| row.id == "new0"));

        drop(a);
        assert_eq!(refusal_ids(&registry, "direct.overflow"), ["new0"]);
        drop(b);
        assert!(refusal_ids(&registry, "direct.overflow").is_empty());

        let fresh = registry
            .register_tool("direct.overflow", refusing("fresh", 70))
            .unwrap();
        let rows = registry.tool_refusals();
        assert_eq!(rows.len(), MAX_REFUSALS);
        let overflow: Vec<usize> = rows
            .iter()
            .filter_map(|row| match &row.reason {
                ToolError::RefusalOverflow(count) => Some(*count),
                _ => None,
            })
            .collect();
        assert_eq!(overflow, [7]);
        assert!(rows
            .iter()
            .filter(|row| row.id != "…")
            .all(|row| row.id.starts_with("fresh")));
        drop(fresh);
    }

    #[test]
    fn async_unload_before_run_destroys_cohort_and_access() {
        let registry = PluginRegistry::new();
        let mut host = PluginHost::new(registry.clone());
        let pending = host
            .begin_load(Arc::new(ToolPlugin {
                id: "async.before".to_owned(),
                provider: refusing("late", 1),
                registers: AtomicUsize::new(0),
            }))
            .unwrap();
        assert!(host.unload("async.before"));

        let registered = pending.run();
        let access_recreated = registry.access("async.before").is_some();
        host.finish(pending, registered).unwrap();

        assert_eq!(
            (
                refusal_ids(&registry, "async.before"),
                access_recreated,
                registry.access("async.before").is_some(),
            ),
            (Vec::new(), false, false),
            "a ticketless late run must not recreate access or suspend refusals"
        );
        assert!(registry.tools().is_empty());
    }

    #[test]
    fn async_unload_after_run_preset_destroys_multi_slot_overflow() {
        let registry = PluginRegistry::new();
        let mut host = PluginHost::new(registry.clone());
        let pending = host
            .begin_load(Arc::new(MultiToolPlugin {
                id: "async.after".to_owned(),
                providers: vec![refusing("old", 70), refusing("new", 2)],
            }))
            .unwrap();
        let registered = pending.run();
        let rows = registry.tool_refusals();
        assert_eq!(rows.len(), MAX_REFUSALS + 2);
        assert!(rows
            .iter()
            .any(|row| { matches!(row.reason, ToolError::RefusalOverflow(7)) }));

        assert!(host.unload("async.after"));
        registry.set_access("async.after", manifest_access());
        host.finish(pending, registered).unwrap();

        assert!(refusal_ids(&registry, "async.after").is_empty());
        assert!(registry.tools().is_empty());
        // An intentional external preset may remain, but it is not proof
        // that the cancelled cohort is loaded and cannot resurrect its rows.
        if let Some((access, _)) = registry.access("async.after") {
            assert_eq!(access.kind, AccessKind::Manifest);
        }
    }

    #[test]
    fn async_abandoned_registered_cancels_cohort_and_access() {
        let registry = PluginRegistry::new();
        let mut host = PluginHost::new(registry.clone());
        let plugin = Arc::new(ToolPlugin {
            id: "async.abandoned".to_owned(),
            provider: refusing("abandoned", 1),
            registers: AtomicUsize::new(0),
        });
        let weak = Arc::downgrade(&plugin);
        let pending = host.begin_load(plugin).unwrap();
        let registered = pending.run();
        assert_eq!(refusal_ids(&registry, "async.abandoned"), ["abandoned0"]);

        drop(registered);
        assert!(refusal_ids(&registry, "async.abandoned").is_empty());
        assert!(registry.tools().is_empty());
        assert!(registry.access("async.abandoned").is_none());
        assert!(!host.is_busy("async.abandoned"));
        assert!(weak.upgrade().is_some());

        drop(pending);
        assert!(weak.upgrade().is_none());
        assert!(!host.is_busy("async.abandoned"));
        assert!(host.views().is_empty());
        assert!(!host.unload("async.abandoned"));
    }

    #[test]
    fn async_partial_failure_cleans_cohort_and_access() {
        let registry = PluginRegistry::new();
        let mut host = PluginHost::new(registry.clone());
        let pending = host
            .begin_load(Arc::new(PartialToolPlugin {
                id: "async.partial".to_owned(),
                providers: vec![refusing("partial", 70), refusing("unused", 1)],
            }))
            .unwrap();
        let registered = pending.run();
        let result = host.finish(pending, registered);

        assert!(result.is_err());
        assert!(refusal_ids(&registry, "async.partial").is_empty());
        assert!(registry.tools().is_empty());
        assert!(registry.access("async.partial").is_none());
    }

    #[test]
    fn async_duplicate_result_drop_preserves_accepted_cohort() {
        let registry = PluginRegistry::new();
        let mut host = PluginHost::new(registry.clone());
        let plugin = ticket_plugin("async.duplicate", "duplicate");
        let pending = host.begin_load(plugin.clone()).unwrap();
        let owner = pending.run();
        let finisher = pending.run();
        // A duplicate may finish the Ready ticket, leaving the owning handle
        // stale. Dropping that owner must exercise the Accepted cancellation guard.
        host.finish(pending, finisher).unwrap();
        let generation = registry.tools()[0].generation;

        drop(owner);

        assert_eq!(registry.tools().len(), 1);
        assert_eq!(registry.tools()[0].generation, generation);
        assert_eq!(
            refusal_ids(&registry, "async.duplicate"),
            ["duplicate_refused"]
        );
        assert!(registry.access("async.duplicate").is_some());
        assert_eq!(
            host.state("async.duplicate"),
            Some(crate::plugin::PluginState::Enabled)
        );
        assert_eq!(plugin.registers.load(Ordering::SeqCst), 1);

        assert!(host.disable("async.duplicate"));
        assert!(registry.tools().is_empty());
        assert!(registry.access("async.duplicate").is_some());
        assert_eq!(
            refusal_ids(&registry, "async.duplicate"),
            ["duplicate_refused"]
        );
        host.enable("async.duplicate").unwrap();
        assert_eq!(
            host.state("async.duplicate"),
            Some(crate::plugin::PluginState::Enabled)
        );
        assert_eq!(registry.tools().len(), 1);
        assert_eq!(plugin.registers.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn async_mismatched_result_ticket_preserves_new_generation() {
        let registry = PluginRegistry::new();
        let mut host = PluginHost::new(registry.clone());
        let id = "async.ticket";
        let pending_a = host.begin_load(ticket_plugin(id, "old")).unwrap();
        let result_a = pending_a.run();
        assert!(host.unload(id));

        let pending_b = host.begin_load(ticket_plugin(id, "new")).unwrap();
        let result_b = pending_b.run();
        let generation_b = registry.tools()[0].generation;
        let finish_result = host.finish(pending_a, result_b);

        assert_eq!(registry.tools().len(), 1);
        assert_eq!(registry.tools()[0].generation, generation_b);
        assert_eq!(refusal_ids(&registry, id), ["new_refused"]);
        assert!(registry.access(id).is_some());
        assert_eq!(host.state(id), Some(crate::plugin::PluginState::Loading));
        assert!(finish_result.is_err());

        // The rejected pair did not consume B's shared payload. A duplicate
        // handle for the same ticket can still finish the rightful operation.
        let retry_b = pending_b.run();
        host.finish(pending_b, retry_b).unwrap();
        assert_eq!(host.state(id), Some(crate::plugin::PluginState::Enabled));
        assert_eq!(registry.tools()[0].generation, generation_b);
        assert_eq!(refusal_ids(&registry, id), ["new_refused"]);
        assert!(registry.access(id).is_some());

        drop(result_a);
        assert!(host.unload(id));
    }

    #[test]
    fn async_reverse_mismatched_result_ticket_preserves_current_generation() {
        let registry = PluginRegistry::new();
        let mut host = PluginHost::new(registry.clone());
        let id = "async.reverse_ticket";
        let pending_a = host.begin_load(ticket_plugin(id, "old")).unwrap();
        let result_a = pending_a.run();
        assert!(host.unload(id));

        let pending_b = host.begin_load(ticket_plugin(id, "new")).unwrap();
        let result_b = pending_b.run();
        let generation_b = registry.tools()[0].generation;
        let finish_result = host.finish(pending_b, result_a);

        assert!(finish_result.is_err());
        assert_eq!(registry.tools().len(), 1);
        assert_eq!(registry.tools()[0].generation, generation_b);
        assert_eq!(refusal_ids(&registry, id), ["new_refused"]);
        assert!(registry.access(id).is_some());
        assert_eq!(host.state(id), Some(crate::plugin::PluginState::Loading));

        assert!(host.unload(id));
        drop(pending_a);
        drop(result_b);
    }

    #[test]
    fn async_crossed_current_results_preserve_both_generations() {
        let registry = PluginRegistry::new();
        let mut host = PluginHost::new(registry.clone());
        let left = "async.left";
        let right = "async.right";
        let left_plugin = ticket_plugin(left, "left");
        let left_weak = Arc::downgrade(&left_plugin);
        let pending_left = host.begin_load(left_plugin).unwrap();
        let result_left = pending_left.run();
        let pending_right = host.begin_load(ticket_plugin(right, "right")).unwrap();
        let result_right = pending_right.run();
        let generation_left = registry
            .tools()
            .iter()
            .find(|tool| tool.plugin_id == left)
            .unwrap()
            .generation;
        let generation_right = registry
            .tools()
            .iter()
            .find(|tool| tool.plugin_id == right)
            .unwrap()
            .generation;

        let finish_result = host.finish(pending_left, result_right);

        assert!(finish_result.is_err());
        assert_eq!(registry.tools().len(), 2);
        assert_eq!(
            registry
                .tools()
                .iter()
                .find(|tool| tool.plugin_id == left)
                .unwrap()
                .generation,
            generation_left
        );
        assert_eq!(
            registry
                .tools()
                .iter()
                .find(|tool| tool.plugin_id == right)
                .unwrap()
                .generation,
            generation_right
        );
        assert_eq!(refusal_ids(&registry, left), ["left_refused"]);
        assert_eq!(refusal_ids(&registry, right), ["right_refused"]);
        assert!(registry.access(left).is_some());
        assert!(registry.access(right).is_some());
        assert_eq!(host.state(left), Some(crate::plugin::PluginState::Loading));
        assert_eq!(host.state(right), Some(crate::plugin::PluginState::Loading));
        assert!(
            left_weak.upgrade().is_some(),
            "a remaining result owner must retain the consumed pending plugin"
        );

        let retry_right = pending_right.run();
        host.finish(pending_right, retry_right).unwrap();
        assert_eq!(host.state(right), Some(crate::plugin::PluginState::Enabled));
        assert!(host.unload(left));
        drop(result_left);
        assert!(left_weak.upgrade().is_none());
        assert!(host.unload(right));
    }

    #[test]
    fn async_matching_old_finish_preserves_new_generation() {
        let registry = PluginRegistry::new();
        let mut host = PluginHost::new(registry.clone());
        let id = "async.old_finish";
        let pending_a = host.begin_load(ticket_plugin(id, "old")).unwrap();
        let result_a = pending_a.run();
        assert!(host.unload(id));

        let pending_b = host.begin_load(ticket_plugin(id, "new")).unwrap();
        let _result_b = pending_b.run();
        let generation_b = registry.tools()[0].generation;
        host.finish(pending_a, result_a).unwrap();

        assert_eq!(registry.tools().len(), 1);
        assert_eq!(registry.tools()[0].generation, generation_b);
        assert_eq!(refusal_ids(&registry, id), ["new_refused"]);
        assert!(registry.access(id).is_some());
        assert_eq!(host.state(id), Some(crate::plugin::PluginState::Loading));

        assert!(host.unload(id));
        drop(pending_b);
    }

    #[test]
    fn async_abandoned_enable_result_is_an_error_and_faults() {
        let registry = PluginRegistry::new();
        let mut host = PluginHost::new(registry.clone());
        let id = "async.abandoned_enable";
        host.load(ticket_plugin(id, "enable")).unwrap();
        assert!(host.disable(id));
        let pending = host.begin_enable(id).unwrap().unwrap();
        let owner = pending.run();
        let duplicate = pending.run();
        drop(owner);

        assert_eq!(host.state(id), Some(crate::plugin::PluginState::Loading));
        assert!(matches!(host.begin_enable(id), Err(PluginError::Busy(_))));
        let result = host.finish(pending, duplicate);

        assert!(result.is_err());
        assert_eq!(host.state(id), Some(crate::plugin::PluginState::Faulted));
        assert!(registry.tools().is_empty());
        assert!(refusal_ids(&registry, id).is_empty());
        assert!(registry.access(id).is_none());
    }

    #[test]
    fn async_ownerless_reap_faults_enable_and_allows_retry() {
        let registry = PluginRegistry::new();
        let mut host = PluginHost::new(registry.clone());
        let id = "async.ownerless_reap";
        host.load(ticket_plugin(id, "ownerless")).unwrap();
        assert!(host.disable(id));
        let pending = host.begin_enable(id).unwrap().unwrap();
        let registered = pending.run();
        drop(registered);
        drop(pending);

        let unrelated = host
            .begin_load(ticket_plugin("async.unrelated", "other"))
            .unwrap();

        assert_eq!(host.state(id), Some(crate::plugin::PluginState::Faulted));
        assert!(!host.is_busy(id));
        assert!(registry.tools().is_empty());
        assert!(registry.access(id).is_none());

        let retry = host.begin_enable(id).unwrap().unwrap();
        let registered = retry.run();
        host.finish(retry, registered).unwrap();
        assert_eq!(host.state(id), Some(crate::plugin::PluginState::Enabled));
        assert_eq!(registry.tools().len(), 1);
        assert!(registry.access(id).is_some());

        drop(unrelated);
        assert!(!host.unload("async.unrelated"));
        assert!(host.unload(id));
    }

    #[test]
    fn async_abandoned_error_keeps_the_original_failure() {
        let registry = PluginRegistry::new();
        let mut host = PluginHost::new(registry.clone());
        let pending = host
            .begin_load(Arc::new(PartialToolPlugin {
                id: "async.abandoned_error".to_owned(),
                providers: vec![refusing("partial", 1), refusing("unused", 1)],
            }))
            .unwrap();
        let owner = pending.run();
        let duplicate = pending.run();
        drop(owner);

        let error = host.finish(pending, duplicate).unwrap_err();

        assert!(error.to_string().contains("partial tool registration"));
        assert!(registry.tools().is_empty());
        assert!(registry.access("async.abandoned_error").is_none());
    }

    #[test]
    fn finished_loaded_disable_suspends_control() {
        let registry = PluginRegistry::new();
        let mut host = PluginHost::new(registry.clone());
        let first = refusing("control", 70);
        let second = refusing("slot", 1);
        host.load(Arc::new(MultiToolPlugin {
            id: "async.control".to_owned(),
            providers: vec![first.clone(), second.clone()],
        }))
        .unwrap();
        assert_eq!(registry.tool_refusals().len(), MAX_REFUSALS + 1);

        assert!(host.disable("async.control"));
        assert!(registry.tools().is_empty());
        let rows = registry.tool_refusals();
        assert_eq!(rows.len(), MAX_REFUSALS + 1);
        assert!(rows.iter().any(|row| row.id == "slot0"));
        assert!(rows
            .iter()
            .any(|row| { matches!(row.reason, ToolError::RefusalOverflow(7)) }));

        first.refused.lock().unwrap().clear();
        *second.refused.lock().unwrap() = vec![("fresh".to_owned(), ToolError::Duplicate)];
        host.enable("async.control").unwrap();
        assert_eq!(refusal_ids(&registry, "async.control"), ["fresh"]);
    }
}
