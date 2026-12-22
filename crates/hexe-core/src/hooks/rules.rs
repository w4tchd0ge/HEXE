//! Match and replace on proxied traffic (user request 2026-12-15, MR
//! phase 1; design `docs/design/proposals/playtest-MR-match-replace.md`).
//!
//! A *proxy rule* is a pre-send hook of `hooks.toml` whose `tools` names
//! `proxy` ([`Hook::is_proxy_rule`]); there is no second rule engine. This
//! module holds what only the proxy path needs:
//!
//! - [`replace_in`]: a `replace` over one part of a request (`in`), with
//!   the cases where a body rewrite would hit the wrong bytes skipped and
//!   named (chunked, encoded, streamed);
//! - [`ProxyRules`]: the [`RequestRewriter`] the proxy calls on every
//!   buffered request *before* scope and the intercept hold, so a held
//!   request already shows the rewrite and history keeps both buffers;
//! - [`RuleSpec`]: a rule as the Settings editor writes it (one `[[hook]]`
//!   table), checked through the real loader before anything is written;
//! - [`builtin_rules`]: the shipped `no-gzip` rule, off until turned on.
//!
//! Hostile bytes are only ever haystacks: every pattern is compiled once
//! at load under the size limits of [`super::compile`], matching is the
//! `regex` crate's linear-time search, growth is capped
//! ([`super::MAX_REPLACE_GROWTH`]) and a failure is a skip, never a panic.

use std::collections::HashMap;
use std::ops::Range;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use regex::bytes::Regex;

use super::{
    replace_capped, Hook, HookAction, HookCx, HookFile, HookSet, ReplaceIn, SharedHooks,
    MAX_REPLACE_GROWTH,
};
use crate::history::ToolSource;
use crate::http::HttpMessage;
use crate::proxy::{ExchangeContext, RequestRewriter, Rewritten};

/// Most proxy rules the two files may hold together (the proposal's cap).
pub const MAX_PROXY_RULES: usize = 256;

/// Why a `replace` rule was not run on one request.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum RuleSkip {
    /// A `Transfer-Encoding` frames the body: its bytes are chunks, not
    /// the body a rule means.
    #[error("chunked")]
    Chunked,
    /// The body is compressed (`Content-Encoding: <coding>`).
    #[error("encoded ({0})")]
    Encoded(String),
    /// The body went past the in-memory limit and was streamed through.
    #[error("streamed")]
    Streamed,
    /// The result would grow the request past the cap.
    #[error("the replacement would grow the request by more than {} KiB", MAX_REPLACE_GROWTH / 1024)]
    TooLarge,
    /// The body is streamed with the client's framing: the rule would
    /// change `Content-Length` or `Transfer-Encoding` (review finding 2).
    #[error("streamed · would change the framing")]
    StreamedFraming,
    /// The rules before it used up the work one request may cost.
    #[error("work limit reached for this request")]
    WorkLimit,
}

/// The byte range of `region` in `msg` (never out of bounds, possibly
/// empty).
pub fn region_range(msg: &HttpMessage, region: ReplaceIn) -> Range<usize> {
    let raw = msg.as_bytes();
    let len = raw.len();
    let head_end = len.saturating_sub(msg.body().len());
    let head = raw.get(..head_end).unwrap_or_default();
    let nl = head.iter().position(|b| *b == b'\n').unwrap_or(head_end);
    match region {
        ReplaceIn::Request => 0..len,
        ReplaceIn::Body => head_end..len,
        ReplaceIn::FirstLine => {
            let end = if nl > 0 && head.get(nl - 1) == Some(&b'\r') {
                nl - 1
            } else {
                nl
            };
            0..end
        }
        ReplaceIn::Headers => {
            let start = (nl + 1).min(head_end);
            let mut end = head_end;
            // Leave out the empty line that ends the head.
            if head.ends_with(b"\r\n\r\n") {
                end -= 2;
            } else if head.ends_with(b"\n\n") {
                end -= 1;
            }
            start..end.max(start)
        }
    }
}

/// Why a body rule must not run on `msg`, if it must not.
fn body_unsafe(msg: &HttpMessage) -> Option<RuleSkip> {
    if msg.names_transfer_encoding() {
        return Some(RuleSkip::Chunked);
    }
    let coding = msg.header_value("content-encoding")?;
    let coding = String::from_utf8_lossy(coding).trim().to_ascii_lowercase();
    if coding.is_empty() || coding == "identity" {
        return None;
    }
    Some(RuleSkip::Encoded(coding.chars().take(24).collect()))
}

/// The head lines of `msg` that frame its body: every line after the
/// start-line whose name (the ASCII letters before the first `:`, any
/// case or spelling, as [`HttpMessage::names_transfer_encoding`] reads
/// them) is `Content-Length` or names `Transfer-Encoding`. Two heads with
/// the same lines frame a body the same way.
pub fn framing_lines(msg: &HttpMessage) -> Vec<Vec<u8>> {
    let raw = msg.as_bytes();
    let head = raw
        .get(..raw.len().saturating_sub(msg.body().len()))
        .unwrap_or(raw);
    head.split(|b| *b == b'\n')
        .skip(1)
        .filter(|line| {
            let name = line.split(|b| *b == b':').next().unwrap_or(line);
            let letters: Vec<u8> = name
                .iter()
                .filter(|b| b.is_ascii_alphabetic())
                .map(u8::to_ascii_lowercase)
                .collect();
            letters == b"contentlength"
                || letters
                    .windows(b"transferencoding".len())
                    .any(|w| w == b"transferencoding")
        })
        .map(|line| line.strip_suffix(b"\r").unwrap_or(line).to_vec())
        .collect()
}

/// `msg` with every match of `pattern` in `region` replaced by `with`
/// (`literal`: copied as is; else `$1` / `${name}` expand), `Ok(None)` when
/// nothing changed.
///
/// The body is only searched when its bytes are the body a rule means: a
/// `body` rule on a chunked, encoded or `streamed` request is a skip; a
/// `request` rule there searches the head only (review finding 3: never a
/// chunk-size line or compressed bytes), and is a skip, named, when only
/// the body would have matched.
pub fn replace_in(
    msg: &HttpMessage,
    region: ReplaceIn,
    pattern: &Regex,
    with: &[u8],
    literal: bool,
    streamed: bool,
) -> Result<Option<HttpMessage>, RuleSkip> {
    let body_skip = if streamed {
        Some(RuleSkip::Streamed)
    } else if matches!(region, ReplaceIn::Body | ReplaceIn::Request) {
        body_unsafe(msg)
    } else {
        None
    };
    let raw = msg.as_bytes();
    let range = match (region, &body_skip) {
        (ReplaceIn::Body, Some(why)) => return Err(why.clone()),
        // The head only: the body's bytes are not what the rule means.
        (ReplaceIn::Request, Some(_)) => 0..raw.len().saturating_sub(msg.body().len()),
        _ => region_range(msg, region),
    };
    let Some(part) = raw.get(range.clone()) else {
        return Ok(None);
    };
    let Some(replaced) = replace_capped(pattern, part, with, literal) else {
        return Err(RuleSkip::TooLarge);
    };
    if replaced == part {
        if region == ReplaceIn::Request {
            if let Some(why) = body_skip {
                let body = raw.get(range.end..).unwrap_or_default();
                if pattern.is_match(body) {
                    return Err(why);
                }
            }
        }
        return Ok(None);
    }
    let mut out = Vec::with_capacity(raw.len() - part.len() + replaced.len());
    out.extend_from_slice(raw.get(..range.start).unwrap_or_default());
    out.extend_from_slice(&replaced);
    out.extend_from_slice(raw.get(range.end..).unwrap_or_default());
    Ok(Some(HttpMessage::request(out)))
}

// ---- the proxy's rewriter -----------------------------------------------------

/// What the rules did this session, for Settings' status line.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RuleStats {
    /// Requests a rule changed.
    pub rewritten: u64,
    /// Per rule id: how often it was skipped and the last reason.
    pub skipped: HashMap<String, (u64, String)>,
}

#[derive(Debug, Default)]
struct Counters {
    rewritten: AtomicU64,
    skipped: Mutex<HashMap<String, (u64, String)>>,
}

/// The proxy's match-and-replace step ([`RequestRewriter`]): the enabled
/// proxy rules of a [`SharedHooks`], run as the `proxy` tool over every
/// buffered request. Cheap to clone; the pause switch and the counters
/// are shared.
#[derive(Debug, Clone)]
pub struct ProxyRules {
    hooks: SharedHooks,
    scope: Option<crate::scope::SharedScope>,
    vars: Option<crate::vars::SharedVars>,
    paused: Arc<AtomicBool>,
    counters: Arc<Counters>,
}

impl ProxyRules {
    /// Rules from `hooks`; `in_scope` rules read `scope` (without one they
    /// never apply).
    pub fn new(hooks: SharedHooks, scope: Option<crate::scope::SharedScope>) -> Self {
        Self {
            hooks,
            scope,
            vars: None,
            paused: Arc::default(),
            counters: Arc::default(),
        }
    }

    /// Fills a `host`-filtered `set_header` rule's `{{name}}` from `vars`.
    #[must_use]
    pub fn with_vars(mut self, vars: crate::vars::SharedVars) -> Self {
        self.vars = Some(vars);
        self
    }

    /// Pauses every rule (session only) or resumes them.
    pub fn set_paused(&self, paused: bool) {
        self.paused.store(paused, Ordering::Relaxed);
    }

    /// True while paused.
    pub fn paused(&self) -> bool {
        self.paused.load(Ordering::Relaxed)
    }

    /// The session's counts.
    pub fn stats(&self) -> RuleStats {
        RuleStats {
            rewritten: self.counters.rewritten.load(Ordering::Relaxed),
            skipped: self
                .counters
                .skipped
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .clone(),
        }
    }

    /// Runs the rules over `request` to `target` (also the Settings test:
    /// the same code path, no counters touched).
    pub fn preview(
        set: &HookSet,
        target: &crate::net::Target,
        scope: Option<&crate::scope::Scope>,
        request: &HttpMessage,
    ) -> super::PreSend {
        let cx = HookCx {
            tool: &ToolSource::Proxy,
            target,
            vars: None,
            scope,
            streamed: false,
        };
        set.pre_send(request, &cx)
    }
}

impl RequestRewriter for ProxyRules {
    fn rewrite(
        &self,
        ctx: &ExchangeContext,
        request: &HttpMessage,
        streamed: bool,
    ) -> Option<Rewritten> {
        if self.paused() {
            return None;
        }
        let set = self.hooks.get();
        if !set.has_enabled_proxy_rule() {
            return None;
        }
        let scope = self.scope.as_ref().map(crate::scope::SharedScope::get);
        let cx = HookCx {
            tool: &ToolSource::Proxy,
            target: &ctx.target,
            vars: self.vars.as_ref(),
            scope: scope.as_deref(),
            streamed,
        };
        let out = self.hooks.pre_send(request, &cx);
        if !out.skipped.is_empty() {
            let mut skipped = self
                .counters
                .skipped
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            for s in &out.skipped {
                // Bounded by the rule count (ids of loaded hooks).
                if skipped.len() < MAX_PROXY_RULES || skipped.contains_key(&s.hook) {
                    let e = skipped.entry(s.hook.clone()).or_insert((0, String::new()));
                    e.0 = e.0.saturating_add(1);
                    e.1.clone_from(&s.reason);
                }
            }
        }
        if out.applied.is_empty() || out.request.as_bytes() == request.as_bytes() {
            return None;
        }
        self.counters.rewritten.fetch_add(1, Ordering::Relaxed);
        Some(Rewritten {
            request: out.request,
            rules: out.applied,
        })
    }
}

impl HookSet {
    /// True when an enabled proxy rule that may run exists (the proxy's
    /// early out; a project rule waiting for consent does not count).
    pub fn has_enabled_proxy_rule(&self) -> bool {
        self.active_proxy_rules().next().is_some()
    }

    /// The enabled proxy rules that run (not waiting for consent).
    pub fn active_proxy_rules(&self) -> impl Iterator<Item = (super::HookOrigin, &Hook)> {
        self.proxy_rules()
            .filter(|(o, h)| h.enabled && (*o == super::HookOrigin::Global || self.is_consented(h)))
    }

    /// The project's proxy rules waiting for the user's consent on this
    /// machine, on or off (review finding 1).
    pub fn waiting_for_consent(&self) -> impl Iterator<Item = &Hook> {
        self.project
            .hooks
            .iter()
            .filter(|h| h.names_proxy() && !self.consented.contains(&h.id))
    }

    /// The proxy rules, on or off, in run order with their file.
    pub fn proxy_rules(&self) -> impl Iterator<Item = (super::HookOrigin, &Hook)> {
        self.iter().filter(|(_, h)| h.is_proxy_rule())
    }
}

// ---- consent (review finding 1) ---------------------------------------------

/// The item name of proxy rule `id` in the
/// [`ConsentStore`](crate::project::consent::ConsentStore).
pub fn consent_item(id: &str) -> String {
    format!("proxy-rule:{id}")
}

/// What a project's proxy rule is allowed for: the fingerprint of its
/// content as the editor writes it, on or off left out (a toggle is not a
/// new rule). `None` for a hook the editor cannot show; such a hook is
/// fingerprinted by its id and summary.
pub fn consent_fingerprint(hook: &Hook) -> String {
    match RuleSpec::from_hook(hook) {
        Some(spec) => spec.consent_fingerprint(),
        None => crate::project::consent::fingerprint(&[
            b"proxy-rule/v1",
            hook.id.as_bytes(),
            hook.summary().as_bytes(),
        ]),
    }
}

/// A project proxy rule waiting for consent, as the question lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WaitingRule {
    /// Its id.
    pub id: String,
    /// Its name, else what it does.
    pub title: String,
    /// What it changes (`remove Accept-Encoding`, `replace /a/ → b in body`).
    pub change: String,
    /// It is on in the file (only those are asked about at open).
    pub enabled: bool,
    /// Only in-scope requests / only this host, when set.
    pub limits: Option<String>,
    /// The fingerprint a grant records.
    pub fingerprint: String,
}

impl WaitingRule {
    /// The question's line for it: `Swap role · replace "user" → "admin" in body · in scope`.
    pub fn line(&self) -> String {
        let mut s = format!("{} · {}", self.title, self.change);
        if let Some(l) = &self.limits {
            s.push_str(" · ");
            s.push_str(l);
        }
        s
    }
}

/// What a rule changes, in words, for the consent question.
fn change_words(hook: &Hook) -> String {
    match &hook.action {
        HookAction::SetHeader { name, value } => {
            let v: String = value.chars().take(40).collect();
            format!("set header {name}: {v}")
        }
        HookAction::RemoveHeader { name } => format!("remove header {name}"),
        HookAction::Replace {
            source,
            with,
            region,
            literal,
            ..
        } => {
            let src: String = source.chars().take(40).collect();
            let with: String = String::from_utf8_lossy(with).chars().take(40).collect();
            let pat = if *literal {
                format!("\"{src}\"")
            } else {
                format!("/{src}/")
            };
            format!("replace {pat} → \"{with}\" in {}", region.as_str())
        }
        HookAction::Flag { .. } | HookAction::Script { .. } => hook.summary(),
    }
}

/// The question's entry for project proxy rule `h`.
fn waiting_rule(h: &Hook) -> WaitingRule {
    let mut limits = Vec::new();
    if h.in_scope {
        limits.push("in scope only".to_owned());
    }
    if let Some(host) = &h.host {
        limits.push(format!("host {}", host.label()));
    }
    WaitingRule {
        id: h.id.clone(),
        title: h.title().chars().take(super::MAX_NAME).collect(),
        change: change_words(h),
        enabled: h.enabled,
        limits: (!limits.is_empty()).then(|| limits.join(", ")),
        fingerprint: consent_fingerprint(h),
    }
}

/// The project's proxy rules waiting for consent in `set`, in file order.
pub fn waiting_rules(set: &HookSet) -> Vec<WaitingRule> {
    set.waiting_for_consent().map(waiting_rule).collect()
}

/// Fills `set.consented` from `allows(item, fingerprint)` and gives the
/// project's proxy rules still waiting, in file order. Run on every load
/// of the project file, so an id whose content changed asks again.
pub fn gate_project_rules(
    set: &mut HookSet,
    allows: impl Fn(&str, &str) -> bool,
) -> Vec<WaitingRule> {
    let consented = set
        .project
        .hooks
        .iter()
        .filter(|h| h.names_proxy() && allows(&consent_item(&h.id), &consent_fingerprint(h)))
        .map(|h| h.id.clone())
        .collect();
    set.consented = consented;
    waiting_rules(set)
}

// ---- authoring --------------------------------------------------------------

/// What a rule does, as the editor holds it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RuleAction {
    /// Set the first header of that name (added when absent).
    SetHeader {
        /// The header name.
        name: String,
        /// Its value.
        value: String,
    },
    /// Remove every header of that name.
    RemoveHeader {
        /// The header name.
        name: String,
    },
    /// Replace every match.
    Replace {
        /// Where it searches.
        region: ReplaceIn,
        /// The pattern (text when `literal`).
        pattern: String,
        /// The replacement.
        with: String,
        /// The pattern is text, the replacement copied as is.
        literal: bool,
        /// Fix `Content-Length` afterwards.
        fix_length: bool,
    },
}

/// One proxy rule as the Settings editor writes it: one `[[hook]]` table
/// with `on = "pre-send"` and `tools` naming `proxy`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuleSpec {
    /// Its id (unique in its file).
    pub id: String,
    /// Its display name.
    pub name: Option<String>,
    /// Whether it runs.
    pub enabled: bool,
    /// Only requests in the project scope.
    pub in_scope: bool,
    /// Only requests to this host (`api.example.com`, `*.example.com`).
    pub host: Option<String>,
    /// The other tools it also runs for (kept as written; `proxy` is
    /// always added).
    pub also: Vec<String>,
    /// What it does.
    pub action: RuleAction,
}

impl RuleSpec {
    /// The rule as written in its file, when `hook` is a proxy rule the
    /// editor can show (not a script).
    pub fn from_hook(hook: &Hook) -> Option<Self> {
        let action = match &hook.action {
            HookAction::SetHeader { name, value } => RuleAction::SetHeader {
                name: name.clone(),
                value: value.clone(),
            },
            HookAction::RemoveHeader { name } => RuleAction::RemoveHeader { name: name.clone() },
            HookAction::Replace {
                source,
                with,
                fix_length,
                region,
                literal,
                ..
            } => RuleAction::Replace {
                region: *region,
                pattern: source.clone(),
                with: String::from_utf8_lossy(with).into_owned(),
                literal: *literal,
                fix_length: *fix_length,
            },
            HookAction::Flag { .. } | HookAction::Script { .. } => return None,
        };
        Some(Self {
            id: hook.id.clone(),
            name: hook.name.clone(),
            enabled: hook.enabled,
            in_scope: hook.in_scope,
            host: hook.host.as_ref().map(super::HostFilter::label),
            also: hook
                .tools
                .iter()
                .flatten()
                .filter(|t| *t != "proxy")
                .cloned()
                .collect(),
            action,
        })
    }

    /// The `[[hook]]` table (keys in a fixed, readable order).
    pub fn to_table(&self) -> toml_edit::Table {
        use toml_edit::{value, Array, InlineTable, Table};
        let mut t = Table::new();
        t.insert("id", value(self.id.as_str()));
        if let Some(n) = &self.name {
            t.insert("name", value(n.as_str()));
        }
        t.insert("on", value("pre-send"));
        t.insert("enabled", value(self.enabled));
        let mut tools = Array::new();
        tools.push("proxy");
        for x in &self.also {
            tools.push(x.as_str());
        }
        t.insert("tools", value(tools));
        if self.in_scope {
            t.insert("in_scope", value(true));
        }
        if let Some(h) = &self.host {
            t.insert("host", value(h.as_str()));
        }
        match &self.action {
            RuleAction::SetHeader { name, value: v } => {
                let mut i = InlineTable::new();
                i.insert("name", name.as_str().into());
                i.insert("value", v.as_str().into());
                t.insert("set_header", value(i));
            }
            RuleAction::RemoveHeader { name } => {
                t.insert("remove_header", value(name.as_str()));
            }
            RuleAction::Replace {
                region,
                pattern,
                with,
                literal,
                fix_length,
            } => {
                let mut i = InlineTable::new();
                i.insert("in", region.as_str().into());
                i.insert("pattern", pattern.as_str().into());
                i.insert("with", with.as_str().into());
                if *literal {
                    i.insert("literal", true.into());
                }
                i.insert("fix_length", (*fix_length).into());
                t.insert("replace", value(i));
            }
        }
        t
    }

    /// The fingerprint a consent records for this rule: its table as
    /// written, `enabled` left out.
    pub fn consent_fingerprint(&self) -> String {
        let mut spec = self.clone();
        spec.enabled = false;
        crate::project::consent::fingerprint(&[
            b"proxy-rule/v1",
            spec.to_table().to_string().as_bytes(),
        ])
    }

    /// The rule as the loader reads it: `Err` with the loader's words (a
    /// bad regex, a header name with a space) when it would not load.
    pub fn check(&self) -> Result<Hook, String> {
        let mut doc = toml_edit::DocumentMut::new();
        let mut aot = toml_edit::ArrayOfTables::new();
        aot.push(self.to_table());
        doc.insert("hook", toml_edit::Item::ArrayOfTables(aot));
        match HookFile::from_toml(&doc.to_string()) {
            Ok(mut f) => f.hooks.pop().ok_or_else(|| "no rule".to_owned()),
            Err(super::HookError::Invalid(mut p)) if p.len() == 1 => {
                Err(p.pop().map(|p| p.why).unwrap_or_default())
            }
            Err(e) => Err(e.to_string()),
        }
    }
}

/// The id of the shipped rule that removes `Accept-Encoding`.
pub const NO_GZIP: &str = "no-gzip";

/// The rules HEXE ships, off: listed in Settings until a file defines the
/// same id (turning one on writes it to a file, so it is one rule model).
pub fn builtin_rules() -> Vec<RuleSpec> {
    vec![RuleSpec {
        id: NO_GZIP.to_owned(),
        name: Some("Remove Accept-Encoding".to_owned()),
        enabled: false,
        in_scope: false,
        host: None,
        also: Vec::new(),
        action: RuleAction::RemoveHeader {
            name: "Accept-Encoding".to_owned(),
        },
    }]
}
