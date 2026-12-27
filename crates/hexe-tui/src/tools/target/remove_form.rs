//! "Remove…" on the Map (playtest J2): everything, the entries the filter
//! shows, by status code, or by a text or a regular expression over the
//! path, with a live count of what would go before anything is removed.
//!
//! The form compiles the rule as it is typed (a bad status list or pattern
//! is said inline, nothing is asked) and asks the engine to count
//! (`TargetApi::assets_remove_count`): the entries are indexed and matched
//! off the UI thread, the answer of an older text is dropped. `Enter` or
//! `[ Remove ]` only acts on a count that is on screen for the rule as it
//! stands; the removal itself is J1's (`RemoveTarget`s through the store,
//! one undo, the captured traffic kept).

use hexe_core::surface::entries::EntrySpec;

use super::actions::TargetCmd;
use super::remove::thousands;
use super::tree::TreeFilter;
use crate::action::Action;
use crate::engine::RequestId;
use crate::keymap::chord::Key;
use crate::keymap::Mods;
use crate::tools::recast::input::{InputOutcome, LineInput};

/// The form's title.
pub(crate) const TITLE: &str = "Remove from the Map";
/// The key line.
pub(crate) const KEYS: &str = "↑↓ rule · type to narrow · Enter removes · Esc cancels";
/// The line under the count.
pub(crate) const STAYS: &str = "Captured traffic stays · Map menu › Remove from the Map › Restore…";
/// The count line while the engine counts.
pub(crate) const COUNTING: &str = "counting…";
/// Why the view rule is greyed.
pub(crate) const NO_FILTER: &str = "no filter is on";
/// `Enter` before the count of the rule as typed is on screen.
pub(crate) const WAIT_COUNT: &str = "Wait for the count · then Enter removes";
/// `Enter` on a rule that names nothing.
pub(crate) const NOTHING: &str = "Nothing matches · nothing to remove";

/// The rules, in row order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Rule {
    /// Every host, service and entry.
    Everything,
    /// The entries the Map's filter shows.
    View,
    /// By status code.
    Status,
    /// By a text in the path.
    Text,
    /// By a regular expression over the path.
    Regex,
}

impl Rule {
    /// Every rule, in row order.
    pub(crate) const ALL: [Rule; 5] = [
        Rule::Everything,
        Rule::View,
        Rule::Status,
        Rule::Text,
        Rule::Regex,
    ];

    /// The row's name.
    pub(crate) fn name(self) -> &'static str {
        match self {
            Rule::Everything => "Everything",
            Rule::View => "Shown by the filter",
            Rule::Status => "By status code",
            Rule::Text => "By text in the path",
            Rule::Regex => "By regex over the path",
        }
    }

    /// The row's note.
    pub(crate) fn note(self) -> &'static str {
        match self {
            Rule::Everything => "every host, service and entry",
            Rule::View => "the entries the Map's filter shows",
            Rule::Status => "404 · 403 404 · 500-599 · 4xx",
            Rule::Text => "case does not matter",
            Rule::Regex => "as typed · (?i) ignores case",
        }
    }

    /// The field's label and placeholder (none for the rules without a
    /// field).
    pub(crate) fn field(self) -> Option<(&'static str, &'static str)> {
        match self {
            Rule::Everything | Rule::View => None,
            Rule::Status => Some(("Codes ›", "404, 500-599 or 4xx")),
            Rule::Text => Some(("Text ›", "a part of the path, like /static/")),
            Rule::Regex => Some(("Regex ›", r"a pattern, like \.(png|css)$")),
        }
    }

    fn slot(self) -> Option<usize> {
        match self {
            Rule::Status => Some(0),
            Rule::Text => Some(1),
            Rule::Regex => Some(2),
            Rule::Everything | Rule::View => None,
        }
    }
}

/// What the engine last said about the rule as typed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Count {
    /// The rule cannot be counted (its inline reason).
    Invalid(String),
    /// Asked, not answered.
    Counting(Option<RequestId>),
    /// The answer.
    Known {
        /// Entries the rule names.
        matched: u64,
        /// Entries on the Map.
        total: u64,
        /// The Map has more entries than were counted.
        capped: bool,
    },
    /// The count failed.
    Failed(String),
}

/// What a key or click did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum FormOutcome {
    /// Still open, nothing to ask.
    Open,
    /// Still open; the rule changed: count again.
    Changed,
    /// Remove what the rule names (its count is on screen).
    Remove(EntrySpec, u64),
    /// Still open; say this.
    Say(&'static str),
    /// Closed.
    Cancel,
}

/// The "Remove…" form.
#[derive(Debug, Clone)]
pub(crate) struct RemoveForm {
    /// The selected rule.
    pub rule: Rule,
    /// The status, text and regex fields (each rule keeps its own text).
    pub inputs: [LineInput; 3],
    /// The Map's filter when the form opened.
    pub view: TreeFilter,
    /// The count of the rule as it stands.
    pub count: Count,
}

impl RemoveForm {
    /// The form over the Map's `view` filter: on the view rule when a
    /// filter is on (the likeliest wish), else on the status rule.
    pub(crate) fn new(view: &TreeFilter) -> Self {
        Self {
            rule: if view.is_active() {
                Rule::View
            } else {
                Rule::Status
            },
            inputs: [
                LineInput::default(),
                LineInput::default(),
                LineInput::default(),
            ],
            view: view.clone(),
            count: Count::Counting(None),
        }
    }

    /// The text field with the keys.
    pub(crate) fn text_field(&mut self) -> Option<crate::ui::roles::field::TextField<'_>> {
        use crate::ui::roles::field::{help, TextField};
        let help = if self.rule == Rule::Regex {
            help::REGEX
        } else {
            help::LINE
        };
        let i = self.rule.slot()?;
        self.inputs.get_mut(i).map(|f| TextField::new(f, help))
    }

    /// The selected rule's field.
    pub(crate) fn input(&self) -> Option<&LineInput> {
        self.rule.slot().and_then(|i| self.inputs.get(i))
    }

    /// Why `rule` cannot be picked.
    pub(crate) fn disabled(&self, rule: Rule) -> Option<&'static str> {
        (rule == Rule::View && !self.view.is_active()).then_some(NO_FILTER)
    }

    /// The view filter in words (`api · in scope · hide:404`).
    pub(crate) fn view_text(&self) -> String {
        let mut parts = Vec::new();
        let t = self.view.text.trim();
        if !t.is_empty() {
            parts.push(crate::tools::proxy::columns::clean(t));
        }
        for (on, word) in [
            (self.view.in_scope, "in scope"),
            (self.view.hide_404, "hide:404"),
            (self.view.hide_static, "hide:static"),
        ] {
            if on {
                parts.push(word.to_owned());
            }
        }
        parts.join(" · ")
    }

    /// The rule as typed.
    pub(crate) fn spec(&self) -> EntrySpec {
        let text = || {
            self.input()
                .map(|i| i.text().to_owned())
                .unwrap_or_default()
        };
        match self.rule {
            Rule::Everything => EntrySpec::Everything,
            Rule::View => EntrySpec::View {
                text: self.view.text.clone(),
                in_scope: self.view.in_scope,
                hide_404: self.view.hide_404,
                hide_static: self.view.hide_static,
            },
            Rule::Status => EntrySpec::Status(text()),
            Rule::Text => EntrySpec::Text(text()),
            Rule::Regex => EntrySpec::Regex(text()),
        }
    }

    /// The rule to count, or its inline reason set as the count. An empty
    /// field is no error yet: the placeholder says what to type.
    pub(crate) fn count_spec(&mut self) -> Option<EntrySpec> {
        if self.input().is_some_and(|i| i.text().trim().is_empty()) {
            self.count = Count::Invalid(String::new());
            return None;
        }
        let spec = self.spec();
        match spec.compile() {
            Ok(_) => {
                self.count = Count::Counting(None);
                Some(spec)
            }
            Err(why) => {
                self.count = Count::Invalid(why);
                None
            }
        }
    }

    /// The count line and whether it is an error.
    pub(crate) fn count_line(&self) -> (String, bool) {
        match &self.count {
            Count::Invalid(why) if why.is_empty() => (String::new(), false),
            Count::Invalid(why) => (why.clone(), true),
            Count::Counting(_) => (COUNTING.to_owned(), false),
            Count::Failed(why) => (format!("not counted · {why}"), true),
            Count::Known {
                matched,
                total,
                capped,
            } => {
                let plus = if *capped { "+" } else { "" };
                let total_text = format!("{}{plus}", thousands(*total));
                let entries = if *total == 1 { "entry" } else { "entries" };
                let line = match (self.rule, *matched) {
                    (Rule::Everything, _) => {
                        format!("removes all {total_text} {entries}, and every host and service")
                    }
                    (_, 0) => format!("matches none of {total_text} {entries}"),
                    (_, m) => format!("removes {} of {total_text} {entries}", thousands(m)),
                };
                (line, false)
            }
        }
    }

    fn pick(&mut self, rule: Rule) -> FormOutcome {
        if self.disabled(rule).is_some() || rule == self.rule {
            return FormOutcome::Open;
        }
        self.rule = rule;
        FormOutcome::Changed
    }

    fn step(&mut self, down: bool) -> FormOutcome {
        let n = Rule::ALL.len();
        let mut at = Rule::ALL.iter().position(|r| *r == self.rule).unwrap_or(0);
        for _ in 0..n {
            at = if down { (at + 1) % n } else { (at + n - 1) % n };
            let rule = Rule::ALL.get(at).copied().unwrap_or(Rule::Everything);
            if self.disabled(rule).is_none() {
                return self.pick(rule);
            }
        }
        FormOutcome::Open
    }

    /// True when `Enter` would remove: a count is on screen for the rule
    /// as it stands and it names something (QA J2: `[ Remove ]` is drawn
    /// disabled otherwise).
    pub(crate) fn can_remove(&self) -> bool {
        matches!(self.commit(), FormOutcome::Remove(..))
    }

    fn commit(&self) -> FormOutcome {
        match &self.count {
            Count::Known { matched, .. } if *matched > 0 || self.rule == Rule::Everything => {
                FormOutcome::Remove(self.spec(), *matched)
            }
            Count::Known { .. } => FormOutcome::Say(NOTHING),
            Count::Counting(_) => FormOutcome::Say(WAIT_COUNT),
            Count::Invalid(_) | Count::Failed(_) => FormOutcome::Open,
        }
    }

    /// Handles a key or click while open.
    pub(crate) fn handle(&mut self, action: &Action) -> FormOutcome {
        match action {
            Action::Target(TargetCmd::FormField(n)) => {
                return match Rule::ALL.get(usize::from(*n)) {
                    Some(r) => self.pick(*r),
                    None => FormOutcome::Open,
                };
            }
            Action::Key(c) if c.mods == Mods::NONE && c.key == Key::Up => return self.step(false),
            Action::Key(c) if c.mods == Mods::NONE && c.key == Key::Down => return self.step(true),
            Action::ScrollUp => return self.step(false),
            Action::ScrollDown => return self.step(true),
            _ => {}
        }
        let Some(slot) = self.rule.slot() else {
            return match action {
                Action::Confirm => self.commit(),
                Action::Cancel => FormOutcome::Cancel,
                Action::Key(c) if c.key == Key::Enter && c.mods == Mods::NONE => self.commit(),
                Action::Key(c) if c.key == Key::Esc => FormOutcome::Cancel,
                _ => FormOutcome::Open,
            };
        };
        let Some(input) = self.inputs.get_mut(slot) else {
            return FormOutcome::Open;
        };
        let before = input.text().to_owned();
        match input.handle(action) {
            InputOutcome::Commit => self.commit(),
            InputOutcome::Cancel => FormOutcome::Cancel,
            // A caret move is no new rule.
            InputOutcome::Edited if input.text() != before => FormOutcome::Changed,
            InputOutcome::Edited | InputOutcome::Ignored => FormOutcome::Open,
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)] // test code: failures should be loud
    use super::*;
    use crate::keymap::KeyChord;

    fn key(k: Key) -> Action {
        Action::Key(KeyChord::new(Mods::NONE, k))
    }

    fn typed(f: &mut RemoveForm, text: &str) {
        for c in text.chars() {
            assert_eq!(f.handle(&key(Key::Char(c))), FormOutcome::Changed);
        }
    }

    #[test]
    fn it_opens_on_the_view_rule_only_when_a_filter_is_on() {
        let f = RemoveForm::new(&TreeFilter::default());
        assert_eq!(f.rule, Rule::Status);
        assert_eq!(f.disabled(Rule::View), Some(NO_FILTER));
        let view = TreeFilter {
            text: "api".into(),
            hide_404: true,
            ..TreeFilter::default()
        };
        let f = RemoveForm::new(&view);
        assert_eq!(f.rule, Rule::View);
        assert_eq!(f.view_text(), "api · hide:404");
        assert_eq!(
            f.spec(),
            EntrySpec::View {
                text: "api".into(),
                in_scope: false,
                hide_404: true,
                hide_static: false
            }
        );
    }

    #[test]
    fn arrows_skip_the_greyed_rule_and_each_rule_keeps_its_text() {
        let mut f = RemoveForm::new(&TreeFilter::default());
        typed(&mut f, "404");
        assert_eq!(f.handle(&key(Key::Up)), FormOutcome::Changed);
        assert_eq!(f.rule, Rule::Everything, "the view rule is skipped");
        assert_eq!(f.handle(&key(Key::Up)), FormOutcome::Changed);
        assert_eq!(f.rule, Rule::Regex, "it wraps");
        typed(&mut f, "^/a");
        f.handle(&key(Key::Up));
        f.handle(&key(Key::Up));
        assert_eq!(f.spec(), EntrySpec::Status("404".into()));
        // A click picks a rule; one on the greyed rule does nothing.
        assert_eq!(
            f.handle(&Action::Target(TargetCmd::FormField(1))),
            FormOutcome::Open
        );
        assert_eq!(
            f.handle(&Action::Target(TargetCmd::FormField(4))),
            FormOutcome::Changed
        );
        assert_eq!(f.spec(), EntrySpec::Regex("^/a".into()));
    }

    #[test]
    fn a_bad_rule_is_said_inline_and_never_counted() {
        let mut f = RemoveForm::new(&TreeFilter::default());
        assert_eq!(f.count_spec(), None, "an empty field asks nothing");
        assert_eq!(f.count_line(), (String::new(), false));
        typed(&mut f, "40x");
        assert_eq!(f.count_spec(), None);
        assert_eq!(
            f.count_line(),
            ("40x is not a status code (100 to 599)".to_owned(), true)
        );
        f.handle(&Action::Target(TargetCmd::FormField(4)));
        typed(&mut f, "(a");
        assert_eq!(f.count_spec(), None);
        assert_eq!(f.count_line(), ("unclosed group at 0".to_owned(), true));
        assert_eq!(f.handle(&key(Key::Enter)), FormOutcome::Open);
        typed(&mut f, ")");
        assert_eq!(f.count_spec(), Some(EntrySpec::Regex("(a)".into())));
        assert_eq!(f.count_line(), (COUNTING.to_owned(), false));
    }

    #[test]
    fn enter_removes_only_a_count_that_is_on_screen() {
        let mut f = RemoveForm::new(&TreeFilter::default());
        typed(&mut f, "404");
        f.count_spec();
        assert_eq!(f.handle(&key(Key::Enter)), FormOutcome::Say(WAIT_COUNT));
        f.count = Count::Known {
            matched: 0,
            total: 1_930,
            capped: false,
        };
        assert_eq!(f.count_line().0, "matches none of 1,930 entries");
        assert_eq!(f.handle(&key(Key::Enter)), FormOutcome::Say(NOTHING));
        f.count = Count::Known {
            matched: 214,
            total: 1_930,
            capped: false,
        };
        assert_eq!(f.count_line().0, "removes 214 of 1,930 entries");
        assert_eq!(
            f.handle(&key(Key::Enter)),
            FormOutcome::Remove(EntrySpec::Status("404".into()), 214)
        );
        // Everything says so, capped totals carry a plus.
        f.handle(&Action::Target(TargetCmd::FormField(0)));
        f.count = Count::Known {
            matched: 200_000,
            total: 200_000,
            capped: true,
        };
        assert_eq!(
            f.count_line().0,
            "removes all 200,000+ entries, and every host and service"
        );
        assert_eq!(f.handle(&key(Key::Esc)), FormOutcome::Cancel);
    }
}
