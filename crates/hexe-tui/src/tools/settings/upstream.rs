//! Settings › Upstream proxy (`docs/ux/upstream-proxy.md` §6), besides its
//! schema rows: the rules, one row each, edited as one line through the
//! same input, live check, write and undo as every setting (they are one
//! list key of `config.toml`); the proxies' passwords, which go straight to
//! the keychain (like the API key: masked, never shown, never in a file, a
//! `Debug` or a log); and the test, which talks to the proxies only.

use std::sync::{Arc, Mutex, PoisonError};

use hexe_core::creds::Secret;
use hexe_core::net::upstream::{without_password, ProxyAddr, UpstreamRule};
use ratatui::layout::Rect;
use ratatui::style::Style;
use ratatui::text::Span;

use super::actions::{ButtonId, SettingsCmd};
use super::api_key::KeyInput;
use super::model::{self, Row, Val};
use super::{Input, Origin, Settings, SettingsApi, Target, Write};
use crate::action::Action;
use crate::config::edit::{EditOp, EditValue};
use crate::config::schema::{self, Setting};
use crate::engine::upstream::{PasswordView, TestLine, UpstreamNotice};
use crate::engine::RequestId;
use crate::theme::Theme;
use crate::toast::ToastLevel;
use crate::tools::recast::input::{InputOutcome, LineInput};
use crate::tools::{Handled, ToolCx};
use crate::ui::{ellipsize, width};

/// The add row.
pub const ADD_RULE: &str = "+ add rule";
/// The test button.
pub const TEST: &str = "[ Test the proxies ]";
/// The one place that says what the setting does not reach.
const DIRECT: &str = "Always direct: Oracle, the model, plugins, nmap and other tools";
/// Shown while `[proxy] upstream_tls_verify` is off and a proxy may carry
/// `https`: whoever runs it could answer for any server.
const READABLE: &str = "! Certificate checks are off (Proxy): the proxy could read HTTPS";
/// The footer of a rule for an address.
const ADDRESS_RULE: &str = "Names are not looked up · one that would go direct is refused";

/// One rule as the section draws it.
#[derive(Debug)]
pub(super) struct RuleView {
    /// Its text, without a password somebody wrote into it.
    pub(super) shown: String,
    /// Why the loader refuses it.
    problem: Option<String>,
    /// It sends an address, or a network, through a proxy.
    address: bool,
}

/// The rules read from a raw value.
type ReadRules = (Option<String>, Arc<Vec<RuleView>>);

/// The section's state besides `config.toml`.
#[derive(Debug, Default)]
pub struct UpstreamState {
    /// The proxies with a user name, as the engine last said.
    passwords: Vec<PasswordView>,
    /// The masked field and whose password it is.
    pub(super) input: Option<(Arc<ProxyAddr>, KeyInput)>,
    /// Keychain writes on their way.
    pending: Vec<RequestId>,
    /// The last test: `None` before one, empty while it runs.
    test: Option<Vec<TestLine>>,
    /// The rules last read, and from what: they are drawn every frame, and
    /// reading compiles their patterns.
    rules: Mutex<Option<ReadRules>>,
}

/// `[upstream_proxy] rules`.
fn rules_setting() -> Option<&'static Setting> {
    schema::find(&["upstream_proxy"], "rules")
}

/// True for the key whose rows are drawn one per item here.
pub(super) fn is_rules(s: &Setting) -> bool {
    s.is(&["upstream_proxy"], "rules")
}

/// True for `http` and `https`: a proxy address.
pub(super) fn is_address(s: &Setting) -> bool {
    s.is(&["upstream_proxy"], "http") || s.is(&["upstream_proxy"], "https")
}

/// The text of `s` as it may be shown: a proxy address without its password.
pub(super) fn shown_text(s: &Setting, text: &str) -> String {
    if is_address(s) || is_rules(s) {
        without_password(text, "•••")
    } else {
        text.to_owned()
    }
}

/// [`shown_text`] of a value.
pub(super) fn shown_value(s: &Setting, v: Val) -> Val {
    match v {
        Val::Str(text) if is_address(s) => Val::Str(shown_text(s, &text)),
        v => v,
    }
}

/// The rows after the schema's.
pub(super) fn rows(t: &Settings, out: &mut Vec<Row>) {
    out.push(Row::Button(ButtonId::TestUpstream, TEST));
    match &t.upstream.test {
        Some(lines) if lines.is_empty() => out.push(Row::Note {
            text: "testing…".to_owned(),
            warn: false,
        }),
        Some(lines) => out.extend(lines.iter().map(|l| Row::Note {
            text: format!("{} {}", if l.ok { "✓" } else { "✗" }, l.text),
            warn: !l.ok,
        })),
        None => {}
    }
    if !t.upstream.passwords.is_empty() {
        out.push(Row::Blank);
        out.push(Row::Heading("Passwords"));
        out.extend((0..t.upstream.passwords.len()).map(Row::UpstreamPassword));
    }
    out.push(Row::Blank);
    out.push(Row::Heading("Rules · the first match wins"));
    out.extend((0..t.rule_views().len()).map(Row::UpstreamRule));
    out.push(Row::Button(ButtonId::AddUpstreamRule, ADD_RULE));
    out.push(Row::Blank);
    out.push(Row::Note {
        text: DIRECT.to_owned(),
        warn: false,
    });
    if t.config.as_ref().is_some_and(|c| {
        !c.settings.proxy.upstream_tls_verify && c.settings.upstream_proxy.may_proxy_https()
    }) {
        out.push(Row::Note {
            text: READABLE.to_owned(),
            warn: true,
        });
    }
}

impl Settings {
    fn rules_array(&self) -> toml_edit::Array {
        let raw = rules_setting().and_then(|s| self.current_raw(s));
        match raw.map(|r| r.trim().parse::<toml_edit::Value>()) {
            Some(Ok(toml_edit::Value::Array(a))) => a,
            _ => toml_edit::Array::new(),
        }
    }

    /// The rules as the file has them.
    pub fn upstream_rules(&self) -> Vec<String> {
        self.rules_array()
            .iter()
            .map(|v| {
                v.as_str()
                    .map_or_else(|| v.to_string().trim().to_owned(), str::to_owned)
            })
            .collect()
    }

    /// The rules as they are drawn, read once per change.
    pub(super) fn rule_views(&self) -> Arc<Vec<RuleView>> {
        let raw = rules_setting().and_then(|s| self.current_raw(s));
        let mut read = self
            .upstream
            .rules
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if let Some((from, views)) = read.as_ref() {
            if *from == raw {
                return views.clone();
            }
        }
        let views = self.upstream_rules().into_iter().map(|text| {
            let rule = text.parse::<UpstreamRule>();
            RuleView {
                shown: without_password(&text, "•••"),
                address: rule.as_ref().is_ok_and(UpstreamRule::guards_addresses),
                problem: rule.err().map(|e| e.to_string()),
            }
        });
        let views = Arc::new(views.collect::<Vec<_>>());
        *read = Some((raw, views.clone()));
        views
    }

    /// The write of the rule list changed by `change`; the other rules keep
    /// their place and their comments.
    fn rules_op(&self, change: impl FnOnce(&mut Vec<RuleItem>)) -> Option<(Target, EditOp)> {
        let s = rules_setting()?;
        let raw = edit_rules(&self.rules_array(), change);
        let op = if raw == "[]" {
            EditOp::Remove
        } else {
            EditOp::Set(EditValue::Lines(raw))
        };
        Some((Target::of(s), op))
    }

    /// What the open rule input writes; an emptied rule is removed.
    pub(super) fn rule_input_op(&self, i: usize, text: &str) -> Option<(Target, EditOp)> {
        let text = text.trim().to_owned();
        self.rules_op(|a| {
            if i >= a.len() {
                if !text.is_empty() {
                    let item = RuleItem::new(text, a.last());
                    a.push(item);
                }
            } else if text.is_empty() {
                a.remove(i);
            } else if let Some(item) = a.get_mut(i) {
                let decor = item.value.decor().clone();
                item.value = text.into();
                *item.value.decor_mut() = decor;
            }
        })
    }

    /// Opens the input of rule `i` (one past the end: a new one).
    pub(super) fn open_upstream_rule(&mut self, i: usize, cx: &mut ToolCx) {
        if let Some(why) = self.read_only_reason() {
            cx.toast(
                ellipsize(&format!("Read-only · {why}"), 44),
                ToastLevel::Info,
            );
            return;
        }
        // A click on the add row opens it without selecting it.
        let own = |r: &Row| match r {
            Row::UpstreamRule(n) => *n == i,
            Row::Button(b, _) => {
                *b == ButtonId::AddUpstreamRule && i >= self.upstream_rules().len()
            }
            _ => false,
        };
        if let Some(at) = self.rows(self.section).iter().position(own) {
            self.row = at;
        }
        let Some(s) = rules_setting() else { return };
        let target = Target::of(s);
        // A password does not belong there: saving takes it out.
        let text = self
            .upstream_rules()
            .get(i)
            .map(|r| without_password(r, ""))
            .unwrap_or_default();
        self.input = Some(Input {
            expect: self.expect_of(&target),
            target,
            line: LineInput::selected(&text),
            error: None,
            conflict: None,
            adding: None,
            rule: Some(i),
        });
    }

    /// Opens the input of a new rule.
    pub(super) fn add_upstream_rule(&mut self, cx: &mut ToolCx) {
        self.open_upstream_rule(self.upstream_rules().len(), cx);
    }

    fn write_rules(
        &mut self,
        op: Option<(Target, EditOp)>,
        say: &str,
        api: Option<&dyn SettingsApi>,
        cx: &mut ToolCx,
    ) -> bool {
        let Some((target, op)) = op else { return false };
        let w = Write {
            expect: self.expect_of(&target),
            target,
            op,
            origin: Origin::OneShot,
            also: Vec::new(),
            say: Some(say.to_owned()),
        };
        self.commit(w, api, cx)
    }

    /// Removes rule `i` (undo brings it back).
    pub(super) fn remove_upstream_rule(
        &mut self,
        i: usize,
        api: Option<&dyn SettingsApi>,
        cx: &mut ToolCx,
    ) {
        let op = self.rules_op(|a| {
            if i < a.len() {
                a.remove(i);
            }
        });
        self.write_rules(op, "Rule removed", api, cx);
        self.clamp_row();
    }

    /// Moves rule `i` one up or down; the selection follows it.
    pub(super) fn move_upstream_rule(
        &mut self,
        i: usize,
        up: bool,
        api: Option<&dyn SettingsApi>,
        cx: &mut ToolCx,
    ) {
        let to = if up { i.checked_sub(1) } else { Some(i + 1) };
        let Some(to) = to.filter(|to| *to < self.upstream_rules().len()) else {
            return;
        };
        let op = self.rules_op(|a| {
            if i.max(to) < a.len() {
                a.swap(i, to);
            }
        });
        if self.write_rules(op, "Rule moved", api, cx) {
            self.row = if up { self.row - 1 } else { self.row + 1 };
            self.keep_visible();
        }
    }

    /// The open input of rule `i` and its error.
    pub(super) fn rule_input(&self, i: usize) -> Option<(&LineInput, Option<&str>)> {
        self.input
            .as_ref()
            .filter(|n| n.rule == Some(i))
            .map(|n| (&n.line, n.error.as_deref()))
    }

    /// What is under rule row `i` (one past the end: the add row): the
    /// input's error, or what the loader says about the rule.
    pub(super) fn rule_problem(&self, i: usize) -> Option<String> {
        if let Some((_, error)) = self.rule_input(i) {
            return error.map(str::to_owned);
        }
        self.rule_views().get(i)?.problem.clone()
    }

    // ---- passwords ---------------------------------------------------------

    /// Password row `i`: whose it is and what it says (never the password).
    pub(super) fn upstream_password(&self, i: usize) -> Option<(String, String, bool)> {
        let p = self.upstream.passwords.get(i)?;
        let value = match (p.set, &p.problem) {
            (Some(true), _) => "set".to_owned(),
            (None, _) => "checking…".to_owned(),
            (_, Some(why)) => format!("not set · {}", model::escape(why)),
            _ => "not set · requests to it are refused".to_owned(),
        };
        let user = p.proxy.user.as_deref().unwrap_or_default();
        Some((
            model::escape(&format!("{user} at {}", p.proxy.label())),
            value,
            p.set == Some(true),
        ))
    }

    /// Re-reads what is known about the passwords (never a password).
    pub(super) fn refresh_upstream(&mut self, api: Option<&dyn SettingsApi>) {
        if let Some(p) = api.and_then(SettingsApi::upstream_passwords) {
            self.upstream.passwords = p;
            if let Some((proxy, _)) = &self.upstream.input {
                // Its proxy went from the setting: nothing to save it for.
                if !self.upstream.passwords.iter().any(|v| v.proxy == *proxy) {
                    self.upstream.input = None;
                }
            }
            self.clamp_row();
        }
    }

    /// The section with the password field of a proxy open and `typed` in it.
    #[cfg(test)]
    pub(crate) fn typing_upstream_password(typed: &str) -> Self {
        let proxy: ProxyAddr = "http://me@127.0.0.1:3128".parse().expect("a proxy");
        let proxy = Arc::new(proxy);
        let mut line = LineInput::secret();
        line.insert(typed);
        let mut t = Self {
            section: super::SectionId::UpstreamProxy,
            ..Self::default()
        };
        t.upstream.passwords = vec![PasswordView {
            proxy: proxy.clone(),
            set: Some(false),
            problem: None,
        }];
        t.upstream.input = Some((proxy, KeyInput { line }));
        let row = |r: &Row| matches!(r, Row::UpstreamPassword(_));
        t.row = t.rows(t.section).iter().position(row).expect("its row");
        t.panes.set_focus(super::FIELDS);
        t
    }

    /// `Enter` on a password row: the masked field.
    pub(super) fn open_upstream_password(&mut self, i: usize, cx: &mut ToolCx) {
        if self.preview {
            cx.toast("Preview · nothing is saved", ToastLevel::Info);
            return;
        }
        if let Some(p) = self.upstream.passwords.get(i) {
            let input = KeyInput {
                line: LineInput::secret(),
            };
            self.upstream.input = Some((p.proxy.clone(), input));
        }
    }

    /// The masked field of password row `i`, if it is open.
    pub(super) fn upstream_password_input(&self, i: usize) -> Option<&LineInput> {
        let (proxy, input) = self.upstream.input.as_ref()?;
        let row = self.upstream.passwords.get(i)?;
        (row.proxy == *proxy).then_some(&input.line)
    }

    fn save_password(
        &mut self,
        proxy: &ProxyAddr,
        password: Option<Secret>,
        api: Option<&dyn SettingsApi>,
        cx: &mut ToolCx,
    ) {
        match api.and_then(|a| a.set_upstream_password(proxy, password)) {
            Some(request) => self.upstream.pending.push(request),
            None => cx.toast("The keychain is not available now", ToastLevel::Warn),
        }
    }

    /// `Del` on a password row: removes it from the keychain, after a
    /// question whose default is Cancel.
    pub(super) fn ask_remove_password(&mut self, i: usize, cx: &mut ToolCx) {
        if self.preview {
            cx.toast("Preview · nothing is saved", ToastLevel::Info);
            return;
        }
        let Some(p) = self.upstream.passwords.get(i) else {
            return;
        };
        if p.set != Some(true) {
            cx.toast("No password to remove", ToastLevel::Info);
            return;
        }
        let proxy = p.proxy.clone();
        let d = crate::dialog::Dialog::destructive(
            crate::tools::ToolId::Settings,
            "Remove the proxy password?",
            vec![
                "It is deleted from the keychain".to_owned(),
                "Requests through this proxy are refused until you set it again".to_owned(),
            ],
            ("removes it", "keeps it"),
            "Remove password",
            Action::Settings(SettingsCmd::Reset),
        );
        self.questions
            .ask(&d, super::Pending::RemoveUpstreamPassword(proxy));
        cx.request(crate::tools::AppRequest::Confirm(Box::new(d)));
    }

    /// The question's answer was yes.
    pub(super) fn remove_password_now(
        &mut self,
        proxy: &ProxyAddr,
        api: Option<&dyn SettingsApi>,
        cx: &mut ToolCx,
    ) {
        self.save_password(proxy, None, api, cx);
    }

    /// An action while the masked field is open: it takes every key.
    pub(super) fn upstream_password_action(
        &mut self,
        action: &Action,
        api: Option<&dyn SettingsApi>,
        cx: &mut ToolCx,
    ) -> Handled {
        let Some((proxy, input)) = self.upstream.input.as_mut() else {
            return Handled::No;
        };
        match input.line.handle(action) {
            InputOutcome::Commit => {
                let password = Secret::new(input.line.text().to_owned());
                let proxy = proxy.clone();
                // Dropping the field wipes its buffer.
                self.upstream.input = None;
                if !password.expose().is_empty() {
                    self.save_password(&proxy, Some(password), api, cx);
                }
            }
            InputOutcome::Cancel => self.upstream.input = None,
            InputOutcome::Edited => {}
            InputOutcome::Ignored => {
                if matches!(action, Action::Click(_) | Action::DoubleClick(_)) {
                    self.upstream.input = None;
                    return Handled::No;
                }
            }
        }
        Handled::Yes
    }

    // ---- the test and the engine's answers ----------------------------------

    /// `[ Test the proxies ]`.
    pub(super) fn test_upstream(&mut self, api: Option<&dyn SettingsApi>, cx: &mut ToolCx) {
        if self.preview {
            cx.toast("Preview · nothing is tested", ToastLevel::Info);
        } else if api.is_some_and(SettingsApi::test_upstream) {
            self.upstream.test = Some(Vec::new());
        } else {
            cx.toast("No proxy is set", ToastLevel::Info);
        }
    }

    /// The engine's notices for the section.
    pub(super) fn upstream_notice(
        &mut self,
        notice: &UpstreamNotice,
        api: Option<&dyn SettingsApi>,
        cx: &mut ToolCx,
    ) {
        // Lines above the selection may come or go: it stays on its row.
        let selected = self.selected();
        match notice {
            UpstreamNotice::Changed => self.upstream.test = None,
            UpstreamNotice::Tested(lines) => self.upstream.test = Some(lines.clone()),
            UpstreamNotice::PasswordSaved {
                request,
                set,
                result,
            } => {
                let mine = self.upstream.pending.iter().position(|r| r == request);
                if let Some(at) = mine {
                    self.upstream.pending.remove(at);
                    match (result, set) {
                        (Ok(()), true) => {
                            cx.toast("Password saved in the keychain", ToastLevel::Success);
                        }
                        (Ok(()), false) => {
                            cx.toast("Password removed from the keychain", ToastLevel::Info);
                        }
                        (Err(why), _) => cx.toast(
                            ellipsize(&format!("Password not saved · {}", model::escape(why)), 80),
                            ToastLevel::Error,
                        ),
                    }
                }
            }
        }
        self.refresh_upstream(api);
        if self.section == schema::SectionId::UpstreamProxy {
            if let Some(at) =
                selected.and_then(|r| self.rows(self.section).iter().position(|x| *x == r))
            {
                self.row = at;
                self.keep_visible();
            }
        }
    }
}

/// One rule of the list as the file has it. TOML's trees keep a comment at
/// the end of a line with the *next* item; here it stays with its own, so
/// removing or moving a rule takes only its own comment along.
#[derive(Debug, Clone)]
struct RuleItem {
    /// What stands before it (line break, indentation, comments above).
    lead: String,
    value: toml_edit::Value,
    /// The comment behind it on its line.
    tail: String,
}

impl RuleItem {
    /// A new last rule, laid out as `after`.
    fn new(text: String, after: Option<&Self>) -> Self {
        let lead = after
            .and_then(|a| a.lead.rfind('\n').and_then(|at| a.lead.get(at..)))
            .unwrap_or_default();
        Self {
            lead: lead.to_owned(),
            value: text.into(),
            tail: String::new(),
        }
    }
}

/// What stands between two items: the first one's comment, and the rest.
fn split_comment(between: &str) -> (&str, &str) {
    if between.trim_start_matches([' ', '\t']).starts_with('#') {
        between.split_at(between.find('\n').unwrap_or(between.len()))
    } else {
        ("", between)
    }
}

/// `array` changed by `change`, as TOML text.
fn edit_rules(array: &toml_edit::Array, change: impl FnOnce(&mut Vec<RuleItem>)) -> String {
    let mut items: Vec<RuleItem> = Vec::with_capacity(array.len());
    for v in array {
        let between = v.decor().prefix().and_then(|p| p.as_str()).unwrap_or("");
        let (tail, lead) = match items.last() {
            Some(_) => split_comment(between),
            None => ("", between),
        };
        if let Some(before) = items.last_mut() {
            before.tail = tail.to_owned();
        }
        items.push(RuleItem {
            lead: lead.to_owned(),
            value: v.clone(),
            tail: String::new(),
        });
    }
    let (tail, end) = split_comment(array.trailing().as_str().unwrap_or(""));
    if let Some(last) = items.last_mut() {
        last.tail = tail.to_owned();
    }
    change(&mut items);
    if items.is_empty() {
        return "[]".to_owned();
    }
    let mut out = toml_edit::Array::new();
    // A comment ends at a line break, wherever its rule went.
    let join = |tail: &str, next: &str| {
        let line = if tail.is_empty() || next.starts_with('\n') {
            ""
        } else {
            "\n"
        };
        format!("{tail}{line}{next}")
    };
    let mut before = String::new();
    for mut item in items {
        let suffix = item
            .value
            .decor()
            .suffix()
            .and_then(|s| s.as_str())
            .unwrap_or("")
            .to_owned();
        *item.value.decor_mut() = toml_edit::Decor::new(join(&before, &item.lead), suffix);
        out.push_formatted(item.value);
        before = item.tail;
    }
    out.set_trailing(join(&before, end));
    out.set_trailing_comma(array.trailing_comma());
    if !out.to_string().contains('\n') {
        // One line holds no comment, so its spacing can be redone.
        out.fmt();
    }
    out.to_string().trim().to_owned()
}

/// Draws rule row `i`.
pub(super) fn rule_spans(
    t: &Settings,
    i: usize,
    base: Style,
    r: Rect,
    theme: &Theme,
    spans: &mut Vec<Span<'static>>,
) {
    let lead = format!("{:>2}  ", i + 1);
    let room = r.width.saturating_sub(3 + width(&lead) + 1);
    spans.push(Span::styled(lead, base.fg(theme.text_muted)));
    match t.rule_input(i) {
        Some((line, _)) => super::render::push_input(spans, line, room.max(8), base, theme),
        None => {
            let rules = t.rule_views();
            let text = rules
                .get(i)
                .map(|r| model::escape(&r.shown))
                .unwrap_or_default();
            spans.push(Span::styled(ellipsize(&text, room), base.fg(theme.text)));
        }
    }
}

/// Path, text and hints of the footer for the section's own rows.
pub(super) fn footer(t: &Settings, row: &Row) -> Option<(String, String, Vec<String>)> {
    let own = |s: &str| s.to_owned();
    Some(match row {
        Row::UpstreamRule(_) | Row::Button(ButtonId::AddUpstreamRule, _) => (
            own("[upstream_proxy] rules"),
            own("<host>[:<ports>] [http|https] <proxy, or direct>"),
            if t.input.is_some() {
                vec![
                    own("*.corp.test direct"),
                    own("10.0.0.0/8 socks5://jump:1080"),
                ]
            } else if matches!(row, Row::UpstreamRule(i)
                if t.rule_views().get(*i).is_some_and(|r| r.address))
            {
                vec![own(ADDRESS_RULE)]
            } else {
                vec![own("Loopback targets go direct unless a rule matches")]
            },
        ),
        Row::UpstreamPassword(_) => (
            own("keychain"),
            own("The password for this user and proxy · never in config.toml"),
            vec![own("It cannot be shown again")],
        ),
        Row::Button(ButtonId::TestUpstream, _) => (
            own("[upstream_proxy]"),
            own("Connects to each proxy, and sends nothing to a target"),
            Vec::new(),
        ),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn array(text: &str) -> toml_edit::Array {
        match text.parse::<toml_edit::Value>().unwrap() {
            toml_edit::Value::Array(a) => a,
            other => panic!("{other:?}"),
        }
    }

    const LIST: &str =
        "[\n  # first\n  \"a direct\", # one\n  \"b direct\", # two\n  \"c direct\" # three\n]";

    #[test]
    fn each_rule_keeps_its_own_comment() {
        let same = edit_rules(&array(LIST), |_| {});
        assert_eq!(same, LIST);
        let removed = edit_rules(&array(LIST), |a| drop(a.remove(1)));
        assert!(removed.contains("# one") && removed.contains("# three"));
        assert!(!removed.contains("# two"), "{removed}");
        // Every order still reads, with the comment behind its rule.
        for (i, to) in [(0, 1), (1, 2), (0, 2)] {
            let moved = edit_rules(&array(LIST), |a| a.swap(i, to));
            assert_eq!(array(&moved).len(), 3, "{moved}");
            for (rule, comment) in [("a direct", "# one"), ("b direct", "# two")] {
                let line = moved.lines().find(|l| l.contains(rule)).unwrap();
                assert!(line.contains(comment), "{moved}");
            }
        }
        let added = edit_rules(&array(LIST), |a| {
            let item = RuleItem::new("d direct".into(), a.last());
            a.push(item);
        });
        assert_eq!(array(&added).len(), 4, "{added}");
        assert!(added.contains("# three"), "{added}");
        for i in 0..3 {
            let one = edit_rules(&array(LIST), |a| *a = vec![a[i].clone()]);
            assert_eq!(array(&one).len(), 1, "{one}");
        }
    }

    #[test]
    fn a_list_on_one_line_stays_tidy() {
        let a = array("[\"a direct\", \"b direct\"]");
        let removed = edit_rules(&a, |a| drop(a.remove(0)));
        assert_eq!(removed, "[\"b direct\"]");
        let added = edit_rules(&toml_edit::Array::new(), |a| {
            a.push(RuleItem::new("a direct".into(), None));
        });
        assert_eq!(added, "[\"a direct\"]");
        assert_eq!(edit_rules(&a, Vec::clear), "[]");
    }
}
