//! Settings › Proxy › Match and replace (MR, `docs/ux/settings.md` §19):
//! the proxy's rules as a list under the Proxy settings, the rule form and
//! the rule test.
//!
//! **Model.** A rule is a pre-send hook whose `tools` names `proxy`, in
//! `hooks.toml` (the user's, then the project's; one rule model, decision
//! of 2026-12-15). The list reads the engine's hook set, the session's
//! counts and the pause switch ([`RulesView`]); rows are the files' rules
//! in run order, then the shipped rules no file defines yet (`no-gzip`,
//! off). Writes go to the engine ([`super::SettingsApi::rule_edit`]), which
//! edits the one table (comments kept), checks the file still loads,
//! writes it and reloads; a turned-on shipped rule is written to the file
//! new rules go to.
//!
//! **Form.** [`RuleForm`] holds the fields; [`RuleForm::spec`] makes the
//! [`RuleSpec`] and `check` runs the loader over it, so a bad regex is the
//! loader's own words, inline, and nothing is saved. The form's tree and
//! layout are in [`super::rules_form`].
//!
//! **Test.** [`test_rule`] runs the form's rule alone over the request
//! selected in Traffic (as the client sent it), through the proxy's own
//! code path ([`ProxyRules::preview`]): what changed (line by line), or
//! why the rule was skipped, or that it did not match. Request bytes are
//! the target's text: escaped, never interpreted.

use std::sync::Arc;

use hexe_core::hooks::rules::{builtin_rules, ProxyRules, RuleAction, RuleSpec, RuleStats};
use hexe_core::hooks::{HookFile, HookOrigin, HookSet, ReplaceIn};
use hexe_core::http::HttpMessage;
use hexe_core::net::Target;

use crate::tools::recast::input::LineInput;

/// Largest request the Settings test runs on (the UI thread runs it).
pub const TEST_MAX: usize = 1 << 20;
/// Changed lines the test shows (each side).
pub const TEST_LINES: usize = 4;

/// What Settings reads of the engine's rules (a cheap snapshot).
#[derive(Debug, Clone, Default)]
pub struct RulesView {
    /// The hooks as loaded.
    pub set: Arc<HookSet>,
    /// The session's counts.
    pub stats: RuleStats,
    /// Every rule is paused (session only).
    pub paused: bool,
    /// Where a new rule goes (the project's file when a project is open).
    pub default_origin: Option<HookOrigin>,
    /// The files that did not load, with why.
    pub not_loaded: Vec<(HookOrigin, String)>,
    /// The project scope (the test of an `in_scope` rule).
    pub scope: Option<Arc<hexe_core::scope::Scope>>,
}

/// Settings' rule state: the last read of the engine, the rows made from
/// it, the open form and the request a test runs on.
#[derive(Debug, Clone, Default)]
pub struct RulesState {
    /// The engine's rules as last read.
    pub view: RulesView,
    /// The list's rows ([`rows`] of `view`).
    pub rows: Vec<RuleRow>,
    /// The open form.
    pub form: Option<RuleForm>,
    /// The request the test runs on (handed over by the app on a test).
    pub sample: Option<Sample>,
}

impl RulesState {
    /// Takes a new read of the engine.
    pub fn refresh(&mut self, view: RulesView) {
        self.rows = rows(&view);
        self.view = view;
    }
}

/// One row of the rule list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuleRow {
    /// Its file; `None` for a shipped rule no file defines.
    pub origin: Option<HookOrigin>,
    /// Its id.
    pub id: String,
    /// Its name, else what it does.
    pub title: String,
    /// What it does (`remove Accept-Encoding`).
    pub summary: String,
    /// It runs.
    pub enabled: bool,
    /// Only in-scope requests.
    pub in_scope: bool,
    /// Its host filter.
    pub host: Option<String>,
    /// The rule as the form edits it (`None`: a script hook, edited in
    /// its file only).
    pub spec: Option<RuleSpec>,
    /// How often it was skipped this session, and the last reason.
    pub skipped: Option<(u64, String)>,
    /// A project rule waiting for the user's consent on this machine (MR
    /// review): it rewrites nothing until allowed.
    pub waiting: bool,
}

impl RuleRow {
    /// The file label of the row (`project`, `global`, `built-in`).
    pub fn file(&self) -> &'static str {
        self.origin.map_or("built-in", HookOrigin::label)
    }
}

/// The rows of `view`: the files' rules in run order, then the shipped
/// rules no file defines.
pub fn rows(view: &RulesView) -> Vec<RuleRow> {
    let mut out: Vec<RuleRow> = view
        .set
        .proxy_rules()
        .map(|(origin, h)| RuleRow {
            origin: Some(origin),
            id: h.id.clone(),
            title: h.name.clone().unwrap_or_else(|| h.summary()),
            summary: h.summary(),
            enabled: h.enabled,
            in_scope: h.in_scope,
            host: h.host.as_ref().map(hexe_core::hooks::HostFilter::label),
            spec: RuleSpec::from_hook(h),
            skipped: view.stats.skipped.get(&h.id).cloned(),
            waiting: origin == HookOrigin::Project && !view.set.is_consented(h),
        })
        .collect();
    for spec in builtin_rules() {
        if out.iter().any(|r| r.id == spec.id) {
            continue;
        }
        let Ok(hook) = spec.check() else { continue };
        out.push(RuleRow {
            origin: None,
            id: spec.id.clone(),
            title: hook.name.clone().unwrap_or_else(|| hook.summary()),
            summary: hook.summary(),
            enabled: false,
            in_scope: false,
            host: None,
            spec: Some(spec),
            skipped: None,
            waiting: false,
        });
    }
    out
}

/// The status line under the list: `3 rules · 1 on · 12 rewritten`.
pub fn status_line(view: &RulesView, rows: &[RuleRow]) -> String {
    let on = rows.iter().filter(|r| r.enabled && !r.waiting).count();
    let waiting = rows.iter().filter(|r| r.waiting).count();
    let rules = if rows.len() == 1 { "rule" } else { "rules" };
    let mut s = format!(
        "{} {rules} · {on} on · {} rewritten",
        rows.len(),
        view.stats.rewritten
    );
    if waiting > 0 {
        s.push_str(&format!(" · {waiting} waiting for consent"));
    }
    if view.paused {
        s.push_str(" · paused");
    }
    s
}

/// What a rule does, as the form's `Action` choice.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Does {
    /// Replace matches of a pattern.
    Replace,
    /// Set (or add) a header.
    SetHeader,
    /// Remove a header.
    RemoveHeader,
}

impl Does {
    /// Every choice, in form order.
    pub const ALL: [Does; 3] = [Does::Replace, Does::SetHeader, Does::RemoveHeader];

    /// As the form shows it.
    pub fn label(self) -> &'static str {
        match self {
            Does::Replace => "replace",
            Does::SetHeader => "set header",
            Does::RemoveHeader => "remove header",
        }
    }
}

/// A field of the rule form.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Field {
    /// The display name.
    Name,
    /// What it does.
    Does,
    /// Where a replace searches.
    In,
    /// The pattern.
    Match,
    /// The replacement.
    With,
    /// The pattern is text, not a regex.
    Literal,
    /// Fix `Content-Length` afterwards.
    FixLength,
    /// The header's name.
    Header,
    /// The header's value.
    Value,
    /// The host filter.
    Host,
    /// Only in-scope requests.
    InScope,
    /// The file a new rule goes to.
    File,
}

impl Field {
    /// Every field, in form order (a click names one by its index).
    pub const ALL: [Field; 12] = [
        Field::Name,
        Field::Does,
        Field::In,
        Field::Match,
        Field::With,
        Field::Literal,
        Field::FixLength,
        Field::Header,
        Field::Value,
        Field::Host,
        Field::InScope,
        Field::File,
    ];

    /// Its label.
    pub fn label(self) -> &'static str {
        match self {
            Field::Name => "Name",
            Field::Does => "Action",
            Field::In => "In",
            Field::Match => "Match",
            Field::With => "Replace with",
            Field::Literal => "Literal",
            Field::FixLength => "Fix length",
            Field::Header => "Header",
            Field::Value => "Value",
            Field::Host => "Host",
            Field::InScope => "In scope only",
            Field::File => "File",
        }
    }

    /// Its node key in the form's tree.
    pub fn key(self) -> &'static str {
        match self {
            Field::Name => "name",
            Field::Does => "action",
            Field::In => "in",
            Field::Match => "match",
            Field::With => "with",
            Field::Literal => "literal",
            Field::FixLength => "fix-length",
            Field::Header => "header",
            Field::Value => "value",
            Field::Host => "host",
            Field::InScope => "in-scope",
            Field::File => "file",
        }
    }

    /// Its index in [`Field::ALL`].
    pub fn index(self) -> u8 {
        let i = Field::ALL.iter().position(|f| *f == self).unwrap_or(0);
        u8::try_from(i).unwrap_or(0)
    }

    /// True for the fields typed as text.
    pub fn typed(self) -> bool {
        matches!(
            self,
            Field::Name | Field::Match | Field::With | Field::Header | Field::Value | Field::Host
        )
    }

    /// True for the on/off fields.
    pub fn boxed(self) -> bool {
        matches!(self, Field::Literal | Field::FixLength | Field::InScope)
    }
}

/// What the test found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TestOutcome {
    /// Nothing selected in Traffic to test on.
    NoRequest,
    /// The selected request is too large to test here.
    TooLarge,
    /// The rule does not load (the loader's words).
    Invalid(String),
    /// The rule changed the request: the removed and added lines (escaped)
    /// and the sizes before and after.
    Changed {
        /// Lines only in the request before (at most [`TEST_LINES`]).
        before: Vec<String>,
        /// Lines only in the request after.
        after: Vec<String>,
        /// More changed lines than shown.
        more: bool,
        /// Bytes before and after.
        sizes: (usize, usize),
    },
    /// The rule applied but was skipped, with why (`chunked`).
    Skipped(String),
    /// The rule did not change the request.
    NoChange,
}

/// The rule form (add, or edit one rule).
#[derive(Debug, Clone)]
pub struct RuleForm {
    /// The rule edited: its file and id (`None`: a new rule, or a shipped
    /// rule written for the first time).
    pub editing: Option<(HookOrigin, String)>,
    /// Its id (kept on an edit; made from the name for a new rule).
    pub id: String,
    /// Whether it runs (kept on an edit; on for a new rule).
    pub enabled: bool,
    /// The other tools it also runs for (kept as written).
    pub also: Vec<String>,
    /// The name.
    pub name: LineInput,
    /// What it does.
    pub does: Does,
    /// Where a replace searches.
    pub region: ReplaceIn,
    /// The pattern.
    pub pattern: LineInput,
    /// The replacement.
    pub with: LineInput,
    /// The pattern is text.
    pub literal: bool,
    /// Fix `Content-Length` afterwards.
    pub fix_length: bool,
    /// The header name.
    pub header: LineInput,
    /// The header value.
    pub value: LineInput,
    /// The host filter (empty: every host).
    pub host: LineInput,
    /// Only in-scope requests.
    pub in_scope: bool,
    /// The file it is written to.
    pub origin: HookOrigin,
    /// The focused field.
    pub focus: Field,
    /// Why the last save was refused (inline, `danger`).
    pub error: Option<String>,
    /// The last test's outcome, and what it ran on (`#12 GET /login`).
    pub test: Option<(TestOutcome, String)>,
}

impl RuleForm {
    /// A new rule (a body replace, literal, length fixed) for `origin`.
    pub fn new(origin: HookOrigin) -> Self {
        Self {
            editing: None,
            id: String::new(),
            enabled: true,
            also: Vec::new(),
            name: LineInput::new(""),
            does: Does::Replace,
            region: ReplaceIn::Request,
            pattern: LineInput::new(""),
            with: LineInput::new(""),
            literal: true,
            fix_length: true,
            header: LineInput::new(""),
            value: LineInput::new(""),
            host: LineInput::new(""),
            in_scope: false,
            origin,
            focus: Field::Name,
            error: None,
            test: None,
        }
    }

    /// The form over `row` (a shipped rule is new, its id kept).
    pub fn edit(row: &RuleRow, default: HookOrigin) -> Option<Self> {
        let spec = row.spec.as_ref()?;
        let mut f = Self::new(row.origin.unwrap_or(default));
        f.editing = row.origin.map(|o| (o, row.id.clone()));
        f.id.clone_from(&spec.id);
        f.enabled = spec.enabled || row.origin.is_none();
        f.also.clone_from(&spec.also);
        f.name = LineInput::new(spec.name.as_deref().unwrap_or(""));
        f.in_scope = spec.in_scope;
        f.host = LineInput::new(spec.host.as_deref().unwrap_or(""));
        match &spec.action {
            RuleAction::SetHeader { name, value } => {
                f.does = Does::SetHeader;
                f.header = LineInput::new(name);
                f.value = LineInput::new(value);
            }
            RuleAction::RemoveHeader { name } => {
                f.does = Does::RemoveHeader;
                f.header = LineInput::new(name);
            }
            RuleAction::Replace {
                region,
                pattern,
                with,
                literal,
                fix_length,
            } => {
                f.does = Does::Replace;
                f.region = *region;
                f.pattern = LineInput::new(pattern);
                f.with = LineInput::new(with);
                f.literal = *literal;
                f.fix_length = *fix_length;
            }
        }
        Some(f)
    }

    /// The fields shown, in order (they follow the action; the file only
    /// for a rule not yet written).
    pub fn fields(&self) -> Vec<Field> {
        let mut v = vec![Field::Name, Field::Does];
        match self.does {
            Does::Replace => v.extend([
                Field::In,
                Field::Match,
                Field::With,
                Field::Literal,
                Field::FixLength,
            ]),
            Does::SetHeader => v.extend([Field::Header, Field::Value]),
            Does::RemoveHeader => v.push(Field::Header),
        }
        v.extend([Field::Host, Field::InScope]);
        if self.editing.is_none() {
            v.push(Field::File);
        }
        v
    }

    /// The text input of `field`, when it is typed.
    pub fn input(&self, field: Field) -> Option<&LineInput> {
        match field {
            Field::Name => Some(&self.name),
            Field::Match => Some(&self.pattern),
            Field::With => Some(&self.with),
            Field::Header => Some(&self.header),
            Field::Value => Some(&self.value),
            Field::Host => Some(&self.host),
            _ => None,
        }
    }

    /// The text input of `field`, mutable.
    pub fn input_mut(&mut self, field: Field) -> Option<&mut LineInput> {
        match field {
            Field::Name => Some(&mut self.name),
            Field::Match => Some(&mut self.pattern),
            Field::With => Some(&mut self.with),
            Field::Header => Some(&mut self.header),
            Field::Value => Some(&mut self.value),
            Field::Host => Some(&mut self.host),
            _ => None,
        }
    }

    /// The shown value of a field that is not typed.
    pub fn shown(&self, field: Field) -> String {
        let on = |b: bool| if b { "[x] on" } else { "[ ] off" }.to_owned();
        match field {
            Field::Does => self.does.label().to_owned(),
            Field::In => self.region.as_str().to_owned(),
            Field::Literal => on(self.literal),
            Field::FixLength => on(self.fix_length),
            Field::InScope => on(self.in_scope),
            Field::File => format!("{} hooks.toml", self.origin.label()),
            f => self
                .input(f)
                .map(|i| i.text().to_owned())
                .unwrap_or_default(),
        }
    }

    /// Moves the focus `by` fields (wrapping).
    pub fn move_focus(&mut self, by: isize) {
        let fields = self.fields();
        let n = fields.len();
        if n == 0 {
            return;
        }
        let at = fields.iter().position(|f| *f == self.focus).unwrap_or(0);
        let n = isize::try_from(n).unwrap_or(1);
        let next = (isize::try_from(at).unwrap_or(0) + by).rem_euclid(n);
        if let Some(f) = usize::try_from(next).ok().and_then(|i| fields.get(i)) {
            self.focus = *f;
        }
    }

    /// Steps the focused choice or flips the focused box (`forward` picks
    /// the next choice). False when the focused field is typed.
    pub fn step(&mut self, forward: bool, can_global: bool) -> bool {
        fn cycle<T: Copy + PartialEq>(all: &[T], now: T, forward: bool) -> T {
            let n = all.len();
            let at = all.iter().position(|v| *v == now).unwrap_or(0);
            let next = if forward {
                (at + 1) % n.max(1)
            } else {
                (at + n.max(1) - 1) % n.max(1)
            };
            all.get(next).copied().unwrap_or(now)
        }
        match self.focus {
            Field::Does => {
                self.does = cycle(&Does::ALL, self.does, forward);
                // A body replace fixes the length by default (decision 4).
                if self.does == Does::Replace {
                    self.fix_length = true;
                }
            }
            Field::In => self.region = cycle(&ReplaceIn::ALL, self.region, forward),
            Field::Literal => self.literal = !self.literal,
            Field::FixLength => self.fix_length = !self.fix_length,
            Field::InScope => self.in_scope = !self.in_scope,
            Field::File => {
                if can_global {
                    self.origin = match self.origin {
                        HookOrigin::Project => HookOrigin::Global,
                        HookOrigin::Global => HookOrigin::Project,
                    };
                }
            }
            _ => return false,
        }
        self.test = None;
        true
    }

    /// The rule as written (no check).
    pub fn spec(&self) -> RuleSpec {
        let text = |i: &LineInput| {
            let t = i.text().trim();
            (!t.is_empty()).then(|| t.to_owned())
        };
        let action = match self.does {
            Does::Replace => RuleAction::Replace {
                region: self.region,
                pattern: self.pattern.text().to_owned(),
                with: self.with.text().to_owned(),
                literal: self.literal,
                fix_length: self.fix_length,
            },
            Does::SetHeader => RuleAction::SetHeader {
                name: self.header.text().trim().to_owned(),
                value: self.value.text().to_owned(),
            },
            Does::RemoveHeader => RuleAction::RemoveHeader {
                name: self.header.text().trim().to_owned(),
            },
        };
        RuleSpec {
            id: self.id.clone(),
            name: text(&self.name),
            enabled: self.enabled,
            in_scope: self.in_scope,
            host: text(&self.host),
            also: self.also.clone(),
            action,
        }
    }

    /// The rule to save, with a fresh id for a new one (unique among
    /// `taken`), or why it would not load.
    pub fn checked(&self, taken: &[RuleRow]) -> Result<RuleSpec, String> {
        let mut spec = self.spec();
        if spec.id.is_empty() {
            spec.id = fresh_id(&self.name_or_action(), taken);
        } else if self.editing.is_none()
            && taken
                .iter()
                .any(|r| r.id == spec.id && r.origin == Some(self.origin))
        {
            return Err(format!(
                "{} hooks.toml already has a rule `{}`",
                self.origin.label(),
                spec.id
            ));
        }
        spec.check()?;
        Ok(spec)
    }

    /// What a new rule's id is made from: its name, else what it does.
    fn name_or_action(&self) -> String {
        let name = self.name.text().trim();
        if !name.is_empty() {
            return name.to_owned();
        }
        match self.does {
            Does::Replace => "replace".to_owned(),
            Does::SetHeader => format!("set-{}", self.header.text().trim()),
            Does::RemoveHeader => format!("remove-{}", self.header.text().trim()),
        }
    }
}

/// A hook id from `text` (`Swap role` → `swap-role`), unique among `taken`
/// (`swap-role-2`).
pub fn fresh_id(text: &str, taken: &[RuleRow]) -> String {
    let mut base = String::new();
    for c in text.chars() {
        if c.is_ascii_alphanumeric() {
            base.push(c.to_ascii_lowercase());
        } else if !base.ends_with('-') && !base.is_empty() {
            base.push('-');
        }
        if base.len() >= 40 {
            break;
        }
    }
    let base = base.trim_end_matches('-');
    let base = if base.is_empty() { "rule" } else { base };
    let free = |id: &str| !taken.iter().any(|r| r.id == id);
    if free(base) {
        return base.to_owned();
    }
    (2..10_000)
        .map(|n| format!("{base}-{n}"))
        .find(|id| free(id))
        .unwrap_or_else(|| format!("{base}-x"))
}

/// The request the test runs on: the bytes, where they go and what the
/// form calls it (`#12 GET /login`).
#[derive(Debug, Clone)]
pub struct Sample {
    /// The request as the client sent it.
    pub request: HttpMessage,
    /// Where it went.
    pub target: Target,
    /// Its label.
    pub label: String,
}

/// Runs `spec` alone over `sample` as the proxy would (enabled, whatever
/// the form says), with `scope` for an `in_scope` rule.
pub fn test_rule(
    spec: &RuleSpec,
    sample: Option<&Sample>,
    scope: Option<&hexe_core::scope::Scope>,
) -> TestOutcome {
    let Some(sample) = sample else {
        return TestOutcome::NoRequest;
    };
    if sample.request.len() > TEST_MAX {
        return TestOutcome::TooLarge;
    }
    let mut spec = spec.clone();
    spec.enabled = true;
    if spec.id.is_empty() {
        spec.id = "test".to_owned();
    }
    let hook = match spec.check() {
        Ok(h) => h,
        Err(e) => return TestOutcome::Invalid(e),
    };
    let set = HookSet {
        global: HookFile { hooks: vec![hook] },
        project: HookFile::default(),
        ..HookSet::default()
    };
    let out = ProxyRules::preview(&set, &sample.target, scope, &sample.request);
    if let Some(s) = out.skipped.first() {
        return TestOutcome::Skipped(s.reason.clone());
    }
    if out.applied.is_empty() || out.request.as_bytes() == sample.request.as_bytes() {
        return TestOutcome::NoChange;
    }
    let (before, after, more) = changed_lines(sample.request.as_bytes(), out.request.as_bytes());
    TestOutcome::Changed {
        before,
        after,
        more,
        sizes: (sample.request.len(), out.request.len()),
    }
}

/// `s`'s lines, without their line ends.
fn split_lines(s: &[u8]) -> Vec<&[u8]> {
    s.split(|c| *c == b'\n')
        .map(|l| l.strip_suffix(b"\r").unwrap_or(l))
        .collect()
}

/// The lines of `a` not in `b` and of `b` not in `a` (escaped, each side
/// at most [`TEST_LINES`]), and whether more differ: a line diff good
/// enough for a rewrite's preview (rules change lines in place).
///
/// Linear in the bytes (a set of each side's lines; review finding 4: the
/// old pairwise search froze the UI on a 1 MiB sample), no line copied,
/// and only the lines shown are escaped.
fn changed_lines(a: &[u8], b: &[u8]) -> (Vec<String>, Vec<String>, bool) {
    use std::collections::HashSet;
    let (la, lb) = (split_lines(a), split_lines(b));
    let (sa, sb): (HashSet<&[u8]>, HashSet<&[u8]>) =
        (la.iter().copied().collect(), lb.iter().copied().collect());
    // The first `TEST_LINES` lines of `x` not in `y`, and whether there
    // are more.
    let only = |x: &[&[u8]], y: &HashSet<&[u8]>| -> (Vec<String>, bool) {
        let mut out = Vec::new();
        let mut it = x.iter().filter(|l| !y.contains(*l));
        for l in it.by_ref().take(TEST_LINES) {
            out.push(crate::ui::escape::escaped_text(&String::from_utf8_lossy(l)));
        }
        (out, it.next().is_some())
    };
    let ((before, more_a), (after, more_b)) = (only(&la, &sb), only(&lb, &sa));
    (before, after, more_a || more_b)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The project file `toml`, its rules allowed on this machine.
    fn view(toml: &str) -> RulesView {
        let mut v = received(toml);
        let mut set = (*v.set).clone();
        set.consented = set.project.hooks.iter().map(|h| h.id.clone()).collect();
        v.set = Arc::new(set);
        v
    }

    /// The project file `toml` as received: nothing allowed yet.
    fn received(toml: &str) -> RulesView {
        let set = HookSet {
            global: HookFile::default(),
            project: HookFile::from_toml(toml).unwrap_or_else(|e| panic!("{e}")),
            ..HookSet::default()
        };
        RulesView {
            set: Arc::new(set),
            default_origin: Some(HookOrigin::Project),
            ..RulesView::default()
        }
    }

    const SWAP: &str = r#"
[[hook]]
id = "swap-role"
name = "Swap role"
on = "pre-send"
tools = ["proxy"]
replace = { in = "body", pattern = "role=user", with = "role=admin", literal = true }

[[hook]]
id = "recast-only"
on = "pre-send"
set_header = { name = "X-A", value = "1" }
"#;

    fn sample(raw: &str) -> Sample {
        Sample {
            request: HttpMessage::request(raw.as_bytes().to_vec()),
            target: Target {
                scheme: hexe_core::net::Scheme::Http,
                host: "shop.test".to_owned(),
                port: 80,
                sni_override: None,
            },
            label: "#1".to_owned(),
        }
    }

    #[test]
    fn rows_are_the_proxy_rules_then_the_shipped_ones() {
        let rows = rows(&view(SWAP));
        let ids: Vec<&str> = rows.iter().map(|r| r.id.as_str()).collect();
        assert_eq!(ids, ["swap-role", "no-gzip"]);
        assert_eq!(rows[0].file(), "project");
        assert_eq!(rows[1].file(), "built-in");
        assert!(!rows[1].enabled);
        assert_eq!(
            status_line(&view(SWAP), &rows),
            "2 rules · 1 on · 0 rewritten"
        );
    }

    /// MR review: a received project's rule is a row that waits, is not
    /// counted on, and the status line says so.
    #[test]
    fn a_received_rule_is_listed_as_waiting() {
        let v = received(SWAP);
        let rows = rows(&v);
        assert!(rows[0].waiting && rows[0].enabled);
        assert!(!rows[1].waiting, "a built-in never waits");
        assert_eq!(
            status_line(&v, &rows),
            "2 rules · 0 on · 0 rewritten · 1 waiting for consent"
        );
    }

    #[test]
    fn a_file_rule_with_a_shipped_id_hides_the_shipped_row() {
        let t = "[[hook]]\nid = \"no-gzip\"\non = \"pre-send\"\ntools = [\"proxy\"]\nenabled = true\nremove_header = \"Accept-Encoding\"\n";
        let rows = rows(&view(t));
        assert_eq!(rows.len(), 1);
        assert!(rows[0].enabled);
    }

    #[test]
    fn the_form_round_trips_a_rule_and_names_a_new_one() {
        let rows = rows(&view(SWAP));
        let Some(f) = RuleForm::edit(&rows[0], HookOrigin::Project) else {
            panic!("editable");
        };
        assert_eq!(f.does, Does::Replace);
        assert_eq!(f.region, ReplaceIn::Body);
        assert_eq!(f.checked(&rows).ok(), rows[0].spec.clone());
        let mut new = RuleForm::new(HookOrigin::Project);
        new.name = LineInput::new("Swap role");
        new.pattern = LineInput::new("a");
        assert_eq!(
            new.checked(&rows).map(|s| s.id).ok().as_deref(),
            Some("swap-role-2")
        );
    }

    #[test]
    fn a_bad_regex_is_the_loaders_words_and_not_saved() {
        let mut f = RuleForm::new(HookOrigin::Project);
        f.literal = false;
        f.pattern = LineInput::new("(");
        let Err(e) = f.checked(&[]) else {
            panic!("refused");
        };
        assert!(e.contains("regex") || e.contains("pattern"), "{e}");
    }

    #[test]
    fn the_fields_follow_the_action() {
        let mut f = RuleForm::new(HookOrigin::Project);
        assert!(f.fields().contains(&Field::Match));
        f.focus = Field::Does;
        assert!(f.step(true, true));
        assert_eq!(f.does, Does::SetHeader);
        assert!(f.fields().contains(&Field::Value));
        assert!(!f.fields().contains(&Field::Match));
        f.focus = Field::File;
        assert!(f.step(true, true));
        assert_eq!(f.origin, HookOrigin::Global);
        f.focus = Field::Name;
        assert!(!f.step(true, true));
        f.move_focus(-1);
        assert_eq!(f.focus, Field::File);
    }

    #[test]
    fn the_test_shows_what_changed_or_why_not() {
        let rows = rows(&view(SWAP));
        let Some(spec) = rows[0].spec.clone() else {
            panic!("spec");
        };
        let s = sample("POST / HTTP/1.1\r\nHost: shop.test\r\nContent-Length: 9\r\n\r\nrole=user");
        match test_rule(&spec, Some(&s), None) {
            TestOutcome::Changed {
                before,
                after,
                sizes,
                ..
            } => {
                assert!(before.contains(&"role=user".to_owned()), "{before:?}");
                assert!(after.contains(&"role=admin".to_owned()), "{after:?}");
                assert!(
                    after.contains(&"Content-Length: 10".to_owned()),
                    "{after:?}"
                );
                assert_eq!(sizes.1, sizes.0 + 2);
            }
            other => panic!("{other:?}"),
        }
        let chunked = sample(
            "POST / HTTP/1.1\r\nHost: shop.test\r\nTransfer-Encoding: chunked\r\n\r\n9\r\nrole=user\r\n0\r\n\r\n",
        );
        assert_eq!(
            test_rule(&spec, Some(&chunked), None),
            TestOutcome::Skipped("chunked".to_owned())
        );
        let other = sample("GET / HTTP/1.1\r\nHost: shop.test\r\n\r\n");
        assert_eq!(test_rule(&spec, Some(&other), None), TestOutcome::NoChange);
        assert_eq!(test_rule(&spec, None, None), TestOutcome::NoRequest);
        // In scope only, with no scope: never applies.
        let mut scoped = spec.clone();
        scoped.in_scope = true;
        assert_eq!(test_rule(&scoped, Some(&s), None), TestOutcome::NoChange);
    }

    #[test]
    fn target_text_in_the_test_is_escaped() {
        let spec = RuleSpec {
            id: "x".to_owned(),
            name: None,
            enabled: true,
            in_scope: false,
            host: None,
            also: Vec::new(),
            action: RuleAction::Replace {
                region: ReplaceIn::Headers,
                pattern: "q".to_owned(),
                with: "r".to_owned(),
                literal: true,
                fix_length: false,
            },
        };
        let s = sample("GET / HTTP/1.1\r\nX-Q: q\u{1b}[31m\r\n\r\n");
        let TestOutcome::Changed { after, .. } = test_rule(&spec, Some(&s), None) else {
            panic!("changed");
        };
        assert!(after.iter().all(|l| !l.contains('\u{1b}')), "{after:?}");
    }

    /// Review finding 4: the test's diff runs on the UI thread, so a
    /// 1 MiB sample of short, distinct lines (where the old line-by-line
    /// search was quadratic) must come back at once.
    #[test]
    fn a_large_sample_diffs_quickly() {
        let mut a = String::new();
        let mut i = 0u32;
        while a.len() < TEST_MAX - 64 {
            a.push_str(&format!("{i}\n"));
            i += 1;
        }
        // The same lines in reverse order, one changed.
        let mut lines: Vec<&str> = a.lines().rev().collect();
        lines[0] = "changed";
        let b = lines.join("\n") + "\n";
        let (tx, rx) = std::sync::mpsc::channel();
        let (a2, b2) = (a.clone(), b.clone());
        std::thread::spawn(move || {
            let _ = tx.send(changed_lines(a2.as_bytes(), b2.as_bytes()));
        });
        let Ok((before, after, more)) = rx.recv_timeout(std::time::Duration::from_secs(5)) else {
            panic!("the diff of a 1 MiB sample took more than 5 s");
        };
        assert_eq!(after, ["changed"]);
        assert_eq!(before.len(), 1, "{before:?}");
        assert!(!more);
    }

    #[test]
    fn fresh_ids_are_slugs_and_unique() {
        assert_eq!(fresh_id("  Swap  Role! ", &[]), "swap-role");
        assert_eq!(fresh_id("!!!", &[]), "rule");
    }
}
