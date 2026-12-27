//! ffuf origins that match no service (L8): what `Import scan…` asks
//! before it files an ffuf report. One origin is a confirm dialog (`Add as
//! service` / `Skip`); several are one checklist, "Add which origins as
//! services?" (all checked; Space toggles, A toggles all, Enter adds the
//! checked ones, Esc skips them all). An origin out of scope or excluded
//! is marked, never refused (QA-354): adding a service changes no scope
//! and every tool still asks first.

use hexe_core::assets::UnmatchedOrigin;
use hexe_core::scope::ScopeStatus;
use hexe_core::sitemap::ScopeView;

use super::actions::TargetCmd;
use super::scope::PathPrompt;
use crate::action::Action;
use crate::keymap::chord::Key;

/// The checklist's title.
pub const TITLE: &str = "Add which origins as services?";
/// What the status bar says while the checklist is open.
pub const STATUS: &str = "⏎ add · Space toggle · A all · Esc skip all";
/// [`STATUS`] where the bar is narrow (under 100 columns, QA-404).
pub const STATUS_SHORT: &str = "Space · A · ⏎ · Esc";
/// What the status bar says while the one-origin dialog is open.
pub const STATUS_ONE: &str = "⏎ add · Esc skip";

/// Why an origin is marked (QA-354): out of scope or excluded; `None` in
/// scope, or while the scope is empty (everything counts as in scope).
/// The origin's scheme and port count (QA-402): an exclude limited to
/// one port marks only that port's origin.
pub fn scope_warning(scope: &ScopeView, o: &UnmatchedOrigin) -> Option<&'static str> {
    if scope.is_unconstrained() {
        return None;
    }
    let scheme = if o.https {
        hexe_core::net::Scheme::Https
    } else {
        hexe_core::net::Scheme::Http
    };
    let url = hexe_core::scope::UrlParts::new(scheme, &o.host, o.port, "/");
    match scope.scope().url_status(&url) {
        ScopeStatus::InScope => None,
        ScopeStatus::OutOfScope => Some("out of scope"),
        ScopeStatus::Excluded => Some("excluded"),
    }
}

/// The origins of one import still to be decided.
#[derive(Debug)]
pub struct OriginAsk {
    /// What was typed (imported again with the answers).
    pub path: String,
    /// "Import again" of an ffuf report imported before.
    pub again: bool,
    /// The origins, the biggest first.
    pub origins: Vec<UnmatchedOrigin>,
    /// Per origin: why it is marked (QA-354).
    pub warn: Vec<Option<&'static str>>,
    /// Per origin: checked (added) in the checklist.
    pub checked: Vec<bool>,
    /// The checklist's selected row.
    pub selected: usize,
    /// The import prompt, set aside while the checklist is shown.
    pub prompt: Option<Box<PathPrompt>>,
    /// How many origins matched no service in all (more than offered
    /// when capped, QA-405).
    pub total: usize,
}

/// What a key did to the checklist.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ListOutcome {
    /// Still open.
    Open,
    /// Add the checked origins.
    Add,
    /// Skip every one.
    SkipAll,
}

impl OriginAsk {
    /// Every origin checked; `scope` marks those out of scope.
    pub fn new(
        path: String,
        again: bool,
        origins: Vec<UnmatchedOrigin>,
        scope: Option<&ScopeView>,
    ) -> Self {
        let warn = origins
            .iter()
            .map(|o| scope.and_then(|s| scope_warning(s, o)))
            .collect();
        let checked = vec![true; origins.len()];
        let total = origins.len();
        Self {
            total,
            path,
            again,
            origins,
            warn,
            checked,
            selected: 0,
            prompt: None,
        }
    }

    /// How many are checked.
    pub fn checked_count(&self) -> usize {
        self.checked.iter().filter(|c| **c).count()
    }

    /// The origins to add: the checked ones (none for `SkipAll`).
    pub fn chosen(&self, outcome: ListOutcome) -> Vec<(String, u16)> {
        if outcome != ListOutcome::Add {
            return Vec::new();
        }
        self.origins
            .iter()
            .zip(&self.checked)
            .filter(|(_, c)| **c)
            .map(|(o, _)| o.key())
            .collect()
    }

    fn toggle(&mut self, i: usize) {
        if let Some(c) = self.checked.get_mut(i) {
            *c = !*c;
        }
    }

    fn step(&mut self, down: bool) {
        let n = self.origins.len();
        if n == 0 {
            return;
        }
        self.selected = if down {
            (self.selected + 1).min(n - 1)
        } else {
            self.selected.saturating_sub(1)
        };
    }

    /// One action on the checklist.
    pub fn handle(&mut self, action: &Action) -> ListOutcome {
        match action {
            Action::Confirm => return ListOutcome::Add,
            Action::Cancel => return ListOutcome::SkipAll,
            Action::FocusNext => self.step(true),
            Action::FocusPrev => self.step(false),
            Action::Target(TargetCmd::FormField(n)) => {
                let i = usize::from(*n);
                if i < self.origins.len() {
                    self.selected = i;
                    self.toggle(i);
                }
            }
            Action::Key(c) if !c.mods.ctrl && !c.mods.alt && !c.mods.super_ => match c.key {
                Key::Enter => return ListOutcome::Add,
                Key::Esc => return ListOutcome::SkipAll,
                Key::Up | Key::Char('k') => self.step(false),
                Key::Down | Key::Char('j') | Key::Tab => self.step(true),
                Key::BackTab => self.step(false),
                Key::Home => self.selected = 0,
                Key::End => self.selected = self.origins.len().saturating_sub(1),
                Key::Char(' ') => self.toggle(self.selected),
                Key::Char('a' | 'A') => {
                    let all = self.checked.iter().all(|c| *c);
                    self.checked.iter_mut().for_each(|c| *c = !all);
                }
                _ => {}
            },
            _ => {}
        }
        ListOutcome::Open
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keymap::{KeyChord, Mods};

    fn o(host: &str, urls: u64) -> UnmatchedOrigin {
        UnmatchedOrigin {
            https: true,
            host: host.to_owned(),
            port: 443,
            urls,
        }
    }

    fn key(k: Key) -> Action {
        Action::Key(KeyChord::new(Mods::NONE, k))
    }

    #[test]
    fn the_checklist_toggles_and_chooses() {
        let mut a = OriginAsk::new(
            "x".into(),
            false,
            vec![o("a.test", 3), o("b.test", 1)],
            None,
        );
        assert_eq!(a.checked_count(), 2);
        assert_eq!(a.handle(&key(Key::Char(' '))), ListOutcome::Open);
        assert_eq!(a.chosen(ListOutcome::Add), [("b.test".to_owned(), 443)]);
        a.handle(&key(Key::Char('a')));
        assert_eq!(a.checked_count(), 2, "A checks all when some are off");
        a.handle(&key(Key::Char('a')));
        assert_eq!(a.checked_count(), 0, "and clears all when all are on");
        a.handle(&Action::Target(TargetCmd::FormField(1)));
        assert_eq!((a.selected, a.checked_count()), (1, 1));
        a.handle(&key(Key::Up));
        assert_eq!(a.selected, 0);
        assert_eq!(a.handle(&key(Key::Enter)), ListOutcome::Add);
        assert_eq!(a.handle(&Action::Cancel), ListOutcome::SkipAll);
        assert!(a.chosen(ListOutcome::SkipAll).is_empty());
    }

    /// QA-402: an exclude limited to one port marks only that port.
    #[test]
    fn a_port_exclude_marks_only_its_port() {
        use hexe_core::scope::{HostMatcher, PortMatcher, Scope, ScopeRule};
        let host = || HostMatcher::literal("127.0.0.1").unwrap_or_else(|_| unreachable!());
        let mut scope = Scope::default();
        scope.include.push(ScopeRule {
            host: host(),
            ..ScopeRule::default()
        });
        scope.exclude.push(ScopeRule {
            host: host(),
            port: PortMatcher::Ports(vec![(8443, 8443)]),
            ..ScopeRule::default()
        });
        let view = ScopeView::new(std::sync::Arc::new(scope), true);
        let at = |port: u16| UnmatchedOrigin {
            https: true,
            host: "127.0.0.1".to_owned(),
            port,
            urls: 1,
        };
        assert_eq!(scope_warning(&view, &at(8443)), Some("excluded"));
        assert_eq!(scope_warning(&view, &at(443)), None);
        assert_eq!(scope_warning(&view, &at(48502)), None);
    }

    /// QA-354: out of scope and excluded origins are marked, not refused.
    #[test]
    fn origins_out_of_scope_are_marked() {
        use hexe_core::scope::{HostMatcher, Scope, ScopeRule};
        let mut scope = Scope::default();
        scope.include.push(ScopeRule {
            host: HostMatcher::literal("in.test").unwrap_or_else(|_| unreachable!()),
            ..ScopeRule::default()
        });
        scope.exclude.push(ScopeRule {
            host: HostMatcher::literal("ex.test").unwrap_or_else(|_| unreachable!()),
            ..ScopeRule::default()
        });
        let view = ScopeView::new(std::sync::Arc::new(scope), true);
        let a = OriginAsk::new(
            "x".into(),
            false,
            vec![o("in.test", 1), o("out.test", 1), o("ex.test", 1)],
            Some(&view),
        );
        assert_eq!(a.warn, [None, Some("out of scope"), Some("excluded")]);
        assert_eq!(a.checked_count(), 3, "never unchecked or refused");
        let empty = ScopeView::new(std::sync::Arc::new(Scope::default()), true);
        assert_eq!(scope_warning(&empty, &o("out.test", 1)), None);
    }
}
