//! Settings › Proxy › Match and replace, the tool side (MR,
//! `docs/ux/settings.md` §19): the rows under the Proxy settings, the
//! rule commands (add, edit, toggle, delete, move, test, pause) and the
//! form's keys. The model is [`super::rules`], the form's tree and layout
//! [`super::rules_form`].

use hexe_core::hooks::HookOrigin;
use ratatui::layout::Rect;
use ratatui::style::Style;
use ratatui::text::Span;

use super::actions::ButtonId;
use super::model::Row;
use super::rules::{test_rule, Field, RuleForm};
use super::rules_actions::RulesCmd;
use super::{Settings, SettingsApi, FIELDS};
use crate::action::Action;
use crate::config::schema::SectionId;
use crate::engine::user_hooks::RuleEdit;
use crate::hit::HitTarget;
use crate::keymap::chord::Key;
use crate::keymap::{KeyChord, Mods};
use crate::theme::Theme;
use crate::toast::ToastLevel;
use crate::tools::recast::input::InputOutcome;
use crate::tools::{Handled, ToolCx};
use crate::ui::{ellipsize, width};

/// The list's heading under the Proxy settings.
pub const HEADING: &str = "Match and replace";
/// What the list is, under its heading.
pub const ABOUT: &str = "Rules rewrite requests the proxy forwards, before scope and intercept";

/// The rows of the rule list (see the module header).
pub(super) fn rows(t: &Settings, out: &mut Vec<Row>) {
    out.push(Row::Blank);
    out.push(Row::Heading(HEADING));
    out.push(Row::Note {
        text: ABOUT.to_owned(),
        warn: false,
    });
    for (origin, why) in &t.rules.view.not_loaded {
        out.push(Row::Note {
            text: format!(
                "! {} hooks.toml did not load · its rules do not run · {}",
                origin.label(),
                crate::ui::one_line_reason(why)
            ),
            warn: true,
        });
    }
    let waiting = t.rules.rows.iter().filter(|r| r.waiting).count();
    if waiting > 0 {
        out.push(Row::Note {
            text: format!(
                "! {waiting} project rule{} wait{} for your consent on this machine · \
                 {} nothing until allowed",
                if waiting == 1 { "" } else { "s" },
                if waiting == 1 { "s" } else { "" },
                if waiting == 1 {
                    "it changes"
                } else {
                    "they change"
                },
            ),
            warn: true,
        });
    }
    out.extend((0..t.rules.rows.len()).map(Row::Rule));
    if waiting > 0 {
        out.push(Row::Button(
            ButtonId::AllowRules,
            "[ Allow project rules… ]",
        ));
    }
    out.push(Row::Button(ButtonId::AddRule, "[ Add rule ]"));
    out.push(Row::Button(
        ButtonId::PauseRules,
        if t.rules.view.paused {
            "[ Resume all ]"
        } else {
            "[ Pause all ]"
        },
    ));
    out.push(Row::Note {
        text: super::rules::status_line(&t.rules.view, &t.rules.rows),
        warn: t.rules.view.paused,
    });
}

/// Rule row `i`'s spans after the marker: the box (a click flips it), the
/// id, the name, then the file, `scope`, the host and a skip warning.
#[allow(clippy::too_many_arguments)] // the row painter's inputs
pub(super) fn row_spans(
    t: &Settings,
    i: usize,
    base: Style,
    label_w: u16,
    r: Rect,
    hits: &mut super::tree::Hits<'_>,
    theme: &Theme,
    spans: &mut Vec<Span<'static>>,
) {
    let Some(rule) = t.rules.rows.get(i) else {
        return;
    };
    hits.control(
        Rect::new(r.x + 3, r.y, 4, 1),
        HitTarget::Button(Box::new(Action::Rules(RulesCmd::ToggleAt(i)))),
    );
    let paused = t.rules.view.paused;
    spans.push(Span::styled(
        if rule.enabled { "[x] " } else { "[ ] " },
        base.fg(theme.text),
    ));
    // The id column fits the longest id (8 to 18 cells).
    let longest = t
        .rules
        .rows
        .iter()
        .map(|r| width(&crate::ui::escape::escaped_text(&r.id)))
        .max()
        .unwrap_or(8);
    let id_w = longest.clamp(8, 18).min(label_w.max(8));
    let id = crate::ui::escape::escaped_text(&rule.id);
    spans.push(Span::styled(
        format!("{:<w$}", ellipsize(&id, id_w), w = usize::from(id_w)),
        base.fg(if rule.enabled && !paused {
            theme.text
        } else {
            theme.text_muted
        }),
    ));
    let mut right = rule.file().to_owned();
    if rule.waiting {
        right.push_str(" · waiting for consent");
    }
    if rule.in_scope {
        right.push_str(" · scope");
    }
    if let Some(h) = &rule.host {
        right.push_str(" · ");
        right.push_str(&crate::ui::escape::escaped_text(h));
    }
    let skipped = rule
        .skipped
        .as_ref()
        .map(|(n, why)| format!("! skipped {n} · {why}  "));
    // The name and the facts share what is left; the facts get at most
    // half of it, the name the rest.
    let free = r.width.saturating_sub(3 + 4 + id_w + 2 + 2);
    let right = ellipsize(&right, (free / 2).max(8));
    let skipped = skipped.map(|s| ellipsize(&s, (free / 2).saturating_sub(width(&right)).max(4)));
    let right_w = width(&right) + skipped.as_ref().map_or(0, |s| width(s));
    let room = free.saturating_sub(right_w).clamp(4, 36);
    let title = crate::ui::escape::escaped_text(&rule.title);
    spans.push(Span::styled("  ", base));
    spans.push(Span::styled(
        format!("{:<w$}", ellipsize(&title, room), w = usize::from(room)),
        base.patch(theme.muted()),
    ));
    spans.push(Span::styled("  ", base));
    if let Some(s) = skipped {
        spans.push(Span::styled(s, base.fg(theme.warn)));
    }
    spans.push(Span::styled(right, base.patch(theme.muted())));
}

impl Settings {
    /// Reads the engine's rules again (the list, the counts, the pause).
    pub(super) fn refresh_rules(&mut self, api: Option<&dyn SettingsApi>) {
        if let Some(view) = api.and_then(SettingsApi::proxy_rules) {
            self.rules.refresh(view);
            if self.section == SectionId::Proxy {
                self.clamp_row();
            }
        }
    }

    /// The selected rule row's index.
    pub(super) fn selected_rule(&self) -> Option<usize> {
        match self.selected() {
            Some(Row::Rule(i)) => Some(i),
            _ => None,
        }
    }

    /// Selects the row of rule `id` (else the first rule, else Add rule).
    fn select_rule(&mut self, id: Option<&str>) {
        let rows = self.rows(SectionId::Proxy);
        let at = rows
            .iter()
            .position(|r| {
                matches!(r, Row::Rule(i)
                    if id.is_some_and(|id| self.rules.rows.get(*i).is_some_and(|x| x.id == id)))
            })
            .or_else(|| rows.iter().position(|r| matches!(r, Row::Rule(_))))
            .or_else(|| {
                rows.iter()
                    .position(|r| matches!(r, Row::Button(ButtonId::AddRule, _)))
            });
        if let Some(n) = at {
            self.select_row(n);
        }
    }

    /// Goes to Settings › Proxy, on the rule list.
    fn rules_open(&mut self, api: Option<&dyn SettingsApi>) {
        self.refresh_rules(api);
        self.open_section(SectionId::Proxy, api);
        self.panes.set_focus(FIELDS);
        if self.selected_rule().is_none() {
            self.select_rule(None);
        }
    }

    /// A rule command (the palette, a click, the form's buttons).
    pub(super) fn rules_command(
        &mut self,
        cmd: RulesCmd,
        api: Option<&dyn SettingsApi>,
        cx: &mut ToolCx,
    ) -> Handled {
        self.refresh_rules(api);
        match cmd {
            RulesCmd::Open => self.rules_open(api),
            RulesCmd::Add => {
                self.rules_open(api);
                self.rule_form_open(true, api, cx);
            }
            RulesCmd::Edit | RulesCmd::Test => {
                if self.section != SectionId::Proxy || self.selected_rule().is_none() {
                    self.rules_open(api);
                    cx.toast("Select a rule, then run it again", ToastLevel::Info);
                    return Handled::Yes;
                }
                self.rule_form_open(false, api, cx);
                if cmd == RulesCmd::Test {
                    self.rule_test();
                }
            }
            RulesCmd::Toggle | RulesCmd::Delete | RulesCmd::MoveUp | RulesCmd::MoveDown => {
                let Some(i) = self
                    .selected_rule()
                    .filter(|_| self.section == SectionId::Proxy)
                else {
                    self.rules_open(api);
                    cx.toast("Select a rule, then run it again", ToastLevel::Info);
                    return Handled::Yes;
                };
                match cmd {
                    RulesCmd::Toggle => self.rule_toggle(i, api, cx),
                    RulesCmd::Delete => self.rule_delete(false, api, cx),
                    _ => self.rule_move(cmd == RulesCmd::MoveUp, api, cx),
                }
            }
            RulesCmd::ToggleAt(i) => {
                self.panes.set_focus(FIELDS);
                if let Some(n) = self
                    .rows(SectionId::Proxy)
                    .iter()
                    .position(|r| *r == Row::Rule(i))
                {
                    self.select_row(n);
                }
                self.rule_toggle(i, api, cx);
            }
            RulesCmd::PauseAll => self.rules_pause(api, cx),
            RulesCmd::AllowProject => {
                self.rules_open(api);
                self.rules_consent(false, api, cx);
            }
            // No engine yet: the app asks again once it has one.
            RulesCmd::AskConsent if api.is_none() => return Handled::No,
            RulesCmd::AskConsent => self.rules_consent(true, api, cx),
            // Traffic's switch (the app runs it there); the form's own
            // commands with no form open.
            RulesCmd::ShowOriginal | RulesCmd::Save | RulesCmd::Field(_) => {}
        }
        Handled::Yes
    }

    /// Opens the form: a new rule (`add`), else the selected rule.
    pub(super) fn rule_form_open(
        &mut self,
        add: bool,
        api: Option<&dyn SettingsApi>,
        cx: &mut ToolCx,
    ) {
        self.refresh_rules(api);
        let Some(origin) = self.rules.view.default_origin else {
            cx.toast(
                "No hooks.toml here · open a project first",
                ToastLevel::Warn,
            );
            return;
        };
        if add {
            self.rules.form = Some(RuleForm::new(origin));
            return;
        }
        let Some(row) = self.selected_rule().and_then(|i| self.rules.rows.get(i)) else {
            return;
        };
        match RuleForm::edit(row, origin) {
            Some(f) => self.rules.form = Some(f),
            None => cx.toast(
                "A script rule is edited in its hooks.toml",
                ToastLevel::Info,
            ),
        }
    }

    /// Runs the open form's rule on the request the app handed over.
    fn rule_test(&mut self) {
        let sample = self.rules.sample.clone();
        let scope = self.rules.view.scope.clone();
        let Some(form) = self.rules.form.as_mut() else {
            return;
        };
        let outcome = test_rule(&form.spec(), sample.as_ref(), scope.as_deref());
        let label = sample.map(|s| s.label).unwrap_or_default();
        form.test = Some((outcome, label));
    }

    /// Writes the open form, or says inline why not.
    fn rule_save(&mut self, api: Option<&dyn SettingsApi>, cx: &mut ToolCx) {
        let Some(form) = self.rules.form.as_mut() else {
            return;
        };
        let spec = match form.checked(&self.rules.rows) {
            Ok(s) => s,
            Err(e) => {
                form.error = Some(e);
                return;
            }
        };
        let (origin, replace) = match &form.editing {
            Some((o, id)) => (*o, Some(id.clone())),
            None => (form.origin, None),
        };
        let id = spec.id.clone();
        let edit = RuleEdit::Upsert {
            rule: Box::new(spec),
            replace,
        };
        match api.map(|a| a.rule_edit(origin, edit)) {
            Some(Ok(())) => {
                self.rules.form = None;
                cx.toast(
                    format!("Rule {id} saved · {} hooks.toml", origin.label()),
                    ToastLevel::Info,
                );
            }
            Some(Err(e)) => form.error = Some(format!("Not saved · {e}")),
            None => form.error = Some("Not saved · the engine is not running".to_owned()),
        }
    }

    /// Turns rule row `i` on or off: a file's rule in place, a shipped
    /// rule by writing it (on) to the file new rules go to.
    pub(super) fn rule_toggle(&mut self, i: usize, api: Option<&dyn SettingsApi>, cx: &mut ToolCx) {
        let Some(row) = self.rules.rows.get(i).cloned() else {
            return;
        };
        let Some(api) = api else {
            cx.toast("The engine is not running", ToastLevel::Warn);
            return;
        };
        let on = !row.enabled;
        let done = match (row.origin, row.spec) {
            (Some(origin), _) => api.rule_set_enabled(origin, &row.id, on).map(|()| origin),
            (None, Some(mut spec)) => match self.rules.view.default_origin {
                Some(origin) => {
                    spec.enabled = true;
                    api.rule_edit(
                        origin,
                        RuleEdit::Upsert {
                            rule: Box::new(spec),
                            replace: None,
                        },
                    )
                    .map(|()| origin)
                }
                None => Err("no hooks.toml in this session".to_owned()),
            },
            (None, None) => return,
        };
        match done {
            Ok(origin) => {
                self.refresh_rules(Some(api));
                cx.toast(
                    format!(
                        "Rule {} {} · {} hooks.toml",
                        row.id,
                        if on { "on" } else { "off" },
                        origin.label()
                    ),
                    ToastLevel::Info,
                );
            }
            Err(e) => cx.toast(
                format!("Rule {} not changed · {e}", row.id),
                ToastLevel::Warn,
            ),
        }
    }

    /// Deletes the selected rule; asks first (`confirmed` is the answer).
    pub(super) fn rule_delete(
        &mut self,
        confirmed: bool,
        api: Option<&dyn SettingsApi>,
        cx: &mut ToolCx,
    ) {
        let row = match (&self.rules.form, self.selected_rule()) {
            (Some(f), _) => f.editing.clone(),
            (None, Some(i)) => self
                .rules
                .rows
                .get(i)
                .and_then(|r| r.origin.map(|o| (o, r.id.clone()))),
            (None, None) => return,
        };
        let Some((origin, id)) = row else {
            cx.toast(
                "A built-in rule is not in a file · turn it off instead",
                ToastLevel::Info,
            );
            return;
        };
        if confirmed {
            self.rule_delete_now(origin, &id, api, cx);
            return;
        }
        let d = crate::dialog::Dialog::destructive(
            crate::tools::ToolId::Settings,
            format!("Delete rule {id}?"),
            vec![
                format!("It is removed from the {} hooks.toml", origin.label()),
                "Requests the proxy forwards are no longer changed by it".to_owned(),
            ],
            ("deletes it", "keeps it"),
            "Delete rule",
            Action::Rules(RulesCmd::Delete),
        );
        self.questions
            .ask(&d, super::Pending::DeleteRule(origin, id));
        cx.request(crate::tools::AppRequest::Confirm(Box::new(d)));
    }

    /// Deletes rule `id` of `origin`'s file now.
    pub(super) fn rule_delete_now(
        &mut self,
        origin: HookOrigin,
        id: &str,
        api: Option<&dyn SettingsApi>,
        cx: &mut ToolCx,
    ) {
        match api.map(|a| a.rule_edit(origin, RuleEdit::Remove(id.to_owned()))) {
            Some(Ok(())) => {
                if self
                    .rules
                    .form
                    .as_ref()
                    .is_some_and(|f| f.editing.as_ref().is_some_and(|(_, e)| e == id))
                {
                    self.rules.form = None;
                }
                cx.toast(
                    format!("Rule {id} deleted · {} hooks.toml", origin.label()),
                    ToastLevel::Info,
                );
            }
            Some(Err(e)) => cx.toast(format!("Rule {id} not deleted · {e}"), ToastLevel::Warn),
            None => cx.toast("The engine is not running", ToastLevel::Warn),
        }
    }

    /// Moves the selected rule one up (or down) within its file.
    pub(super) fn rule_move(&mut self, up: bool, api: Option<&dyn SettingsApi>, cx: &mut ToolCx) {
        let Some(i) = self.selected_rule() else {
            return;
        };
        let Some(row) = self.rules.rows.get(i) else {
            return;
        };
        let Some(origin) = row.origin else {
            cx.toast(
                "A built-in rule runs last · turn it on to move it",
                ToastLevel::Info,
            );
            return;
        };
        let other = if up {
            self.rules.rows.get(..i).and_then(|r| r.last())
        } else {
            self.rules.rows.get(i + 1..).and_then(|r| r.first())
        }
        .filter(|o| o.origin == Some(origin));
        let Some(other) = other else {
            cx.toast(
                format!(
                    "Already the {} rule of the {} hooks.toml",
                    if up { "first" } else { "last" },
                    origin.label()
                ),
                ToastLevel::Info,
            );
            return;
        };
        let (a, b) = (row.id.clone(), other.id.clone());
        match api.map(|api| api.rule_edit(origin, RuleEdit::Swap(a.clone(), b))) {
            Some(Ok(())) => {
                // The row follows the rule once the reload lands.
                self.move_row(if up { -1 } else { 1 });
            }
            Some(Err(e)) => cx.toast(format!("Rule {a} not moved · {e}"), ToastLevel::Warn),
            None => cx.toast("The engine is not running", ToastLevel::Warn),
        }
    }

    /// Asks to allow the project's proxy rules waiting for consent (MR
    /// review finding 1): those that are on when the engine found them at
    /// load (`arrived`: with an input grace, so a key meant for something
    /// else cannot answer), every waiting one when the user asked. `Not
    /// now` is the default; the rule text is the project file's, escaped.
    pub(super) fn rules_consent(
        &mut self,
        arrived: bool,
        api: Option<&dyn SettingsApi>,
        cx: &mut ToolCx,
    ) {
        let waiting: Vec<_> = api
            .map(SettingsApi::rules_waiting)
            .unwrap_or_default()
            .into_iter()
            .filter(|w| !arrived || w.enabled)
            .collect();
        if waiting.is_empty() {
            if !arrived {
                cx.toast("No project rule waits for consent", ToastLevel::Info);
            }
            return;
        }
        let d = consent_dialog(&waiting, arrived);
        self.questions.ask(
            &d,
            super::Pending::AllowRules(
                waiting
                    .iter()
                    .map(|w| (w.id.clone(), w.fingerprint.clone()))
                    .collect(),
            ),
        );
        cx.request(crate::tools::AppRequest::Confirm(Box::new(d)));
    }

    /// The answer to [`Self::rules_consent`].
    pub(super) fn rules_consent_answer(
        &mut self,
        allow: bool,
        rules: Vec<(String, String)>,
        api: Option<&dyn SettingsApi>,
        cx: &mut ToolCx,
    ) {
        if !allow {
            cx.toast(
                "Project rules stay off · Settings › Proxy › Allow project rules",
                ToastLevel::Info,
            );
            return;
        }
        let Some(api) = api else {
            cx.toast("The engine is not running", ToastLevel::Warn);
            return;
        };
        let n = rules.len();
        api.rules_allow(rules);
        cx.toast(
            format!(
                "{n} project rule{} allowed on this machine",
                if n == 1 { "" } else { "s" }
            ),
            ToastLevel::Info,
        );
    }

    /// Pauses every rule for the session, or resumes them.
    pub(super) fn rules_pause(&mut self, api: Option<&dyn SettingsApi>, cx: &mut ToolCx) {
        let Some(api) = api else {
            cx.toast("The engine is not running", ToastLevel::Warn);
            return;
        };
        let paused = !self.rules.view.paused;
        api.rules_set_paused(paused);
        self.refresh_rules(Some(api));
        cx.toast(
            if paused {
                "Proxy rules paused · requests pass unchanged this session"
            } else {
                "Proxy rules resumed"
            },
            ToastLevel::Info,
        );
    }

    /// The open form's handling of `action` (`None`: no form open).
    pub(super) fn rule_form_action(
        &mut self,
        action: &Action,
        api: Option<&dyn SettingsApi>,
        cx: &mut ToolCx,
    ) -> Option<Handled> {
        let form = self.rules.form.as_mut()?;
        let can_global = true;
        match action {
            Action::Cancel => self.rules.form = None,
            Action::Confirm
            | Action::Rules(RulesCmd::Save)
            | Action::Settings(super::SettingsCmd::Edit) => self.rule_save(api, cx),
            Action::Rules(RulesCmd::Test) => self.rule_test(),
            Action::Rules(RulesCmd::Delete) => self.rule_delete(false, api, cx),
            Action::Rules(RulesCmd::Field(n)) => {
                if let Some(f) = Field::ALL.get(usize::from(*n)) {
                    if form.fields().contains(f) {
                        // A press on a choice or a box changes it, as Space.
                        let again = form.focus == *f;
                        form.focus = *f;
                        if again || f.boxed() {
                            form.step(true, can_global);
                        }
                    }
                }
            }
            Action::FocusNext | Action::ScrollDown => form.move_focus(1),
            Action::FocusPrev | Action::ScrollUp => form.move_focus(-1),
            Action::Key(KeyChord {
                mods: Mods::NONE,
                key: Key::Down,
            }) => form.move_focus(1),
            Action::Key(KeyChord {
                mods: Mods::NONE,
                key: Key::Up,
            }) => form.move_focus(-1),
            Action::Settings(super::SettingsCmd::Toggle | super::SettingsCmd::NextValue) => {
                form.step(true, can_global);
            }
            Action::Settings(super::SettingsCmd::PrevValue) => {
                form.step(false, can_global);
            }
            _ if form.focus.typed() => {
                let focus = form.focus;
                let Some(input) = form.input_mut(focus) else {
                    return Some(Handled::Yes);
                };
                match input.handle(action) {
                    InputOutcome::Edited => {
                        form.error = None;
                        form.test = None;
                    }
                    InputOutcome::Commit => self.rule_save(api, cx),
                    InputOutcome::Cancel => self.rules.form = None,
                    InputOutcome::Ignored => return Some(swallow(action)),
                }
            }
            Action::Key(KeyChord { mods, key }) if *mods == Mods::NONE => match key {
                Key::Char(' ') | Key::Right => {
                    form.step(true, can_global);
                }
                Key::Left => {
                    form.step(false, can_global);
                }
                _ => {}
            },
            _ => return Some(swallow(action)),
        }
        Some(Handled::Yes)
    }

    /// True while the rule form is open.
    pub(super) fn rule_form_open_now(&self) -> bool {
        self.rules.form.is_some()
    }
}

/// Most rules the consent question lists by name.
const CONSENT_LISTED: usize = 4;

/// The consent question for `waiting` (see [`Settings::rules_consent`]).
pub(super) fn consent_dialog(
    waiting: &[hexe_core::hooks::rules::WaitingRule],
    arrived: bool,
) -> crate::dialog::Dialog {
    let n = waiting.len();
    let mut lines = vec![format!(
        "This project's hooks.toml has {n} proxy rule{} that would change requests the \
         proxy forwards. {} until you allow {} on this machine:",
        if n == 1 { "" } else { "s" },
        if n == 1 {
            "It does nothing"
        } else {
            "They do nothing"
        },
        if n == 1 { "it" } else { "them" },
    )];
    for w in waiting.iter().take(CONSENT_LISTED) {
        lines.push(format!("· {}", crate::ui::escape::escaped_text(&w.line())));
    }
    if n > CONSENT_LISTED {
        lines.push(format!(
            "and {} more · Settings › Proxy lists them",
            n - CONSENT_LISTED
        ));
    }
    lines.push(
        "An allowed rule runs until its content changes; a copied or received project \
         asks again. Not now: they stay off."
            .to_owned(),
    );
    let mut d = crate::dialog::Dialog::confirm(
        crate::tools::ToolId::Settings,
        "Allow this project's proxy rules?",
        Vec::new(),
        "Tab then Enter allows · Esc not now".to_owned(),
        "Allow",
        false,
    )
    .with_cancel("Not now")
    .sized_to_content();
    d.message = lines;
    d.paragraphs = true;
    d.accelerators = false;
    d.selected = crate::dialog::Button::Cancel;
    if arrived {
        d.grace = std::time::Duration::from_millis(600);
    }
    d
}

/// What the open form does with an action it has no use for: keys,
/// clicks and Settings commands stop at it; the rest (the palette, quit)
/// go on.
fn swallow(action: &Action) -> Handled {
    match action {
        Action::Key(_)
        | Action::Paste(_)
        | Action::Click(_)
        | Action::DoubleClick(_)
        | Action::ContextMenuAt(_)
        | Action::Settings(_)
        | Action::Rules(_)
        | Action::ScrollTop
        | Action::ScrollBottom
        | Action::PageUp
        | Action::PageDown => Handled::Yes,
        _ => Handled::No,
    }
}
