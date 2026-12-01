//! Scope changes made in Target (`target.md` §5): the rule a site map item
//! makes, whether an enabled rule already covers it (T9), why Remove from
//! scope has nothing to remove (T16), and the §5.2 toast table, each toast
//! at most 44 cells with its glyph and the undo suffix.

use hexe_core::scope::{PathMatcher, Protocol, Scope, ScopeRule, UrlParts};
use hexe_core::sitemap::Origin;

use super::actions::TargetCmd;
use super::scope::RuleKind;
use super::{WHAT_ADDED, WHAT_ALREADY};
use crate::action::Action;
use crate::toast::ToastLevel;
use crate::tools::proxy::columns;
use crate::tools::{AppRequest, ToolCx};

/// The rule a site map item makes, and what the toasts call the item.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ItemRule {
    /// The rule.
    pub rule: ScopeRule,
    /// `host[:port]/path` (or the host), cleaned for the terminal.
    pub what: String,
    /// The item's origin.
    pub origin: Origin,
    /// The item's path (empty for an origin or a host rule).
    pub base: String,
}

impl ItemRule {
    /// True if an enabled `kind` rule of `scope` already takes in
    /// everything this rule would (a broader rule included, T9).
    pub fn covered_by(&self, scope: &Scope, kind: RuleKind) -> bool {
        kind.list(scope)
            .iter()
            .filter(|r| r.enabled)
            .any(|r| self.covered_by_rule(r, kind))
    }

    /// True if an enabled include rule takes in the item's own URL. With
    /// none, the item is in scope only by the "no include" policy, so
    /// Remove from scope has `no rule` to point at (QA-62).
    pub fn included_by_a_rule(&self, scope: &Scope) -> bool {
        let url = self.url_path();
        let o = &self.origin;
        scope.include.iter().filter(|r| r.enabled).any(|r| {
            Scope::new()
                .include(r.clone())
                .is_in_scope(&UrlParts::new(o.scheme, &o.host, o.port, url))
        })
    }

    /// The item's path as a URL path (`/` for an origin).
    fn url_path(&self) -> &str {
        if self.base.is_empty() {
            "/"
        } else {
            self.base.as_str()
        }
    }

    /// True if an enabled exclude takes out the item itself (QA-60): an
    /// include cannot bring it back, since the exclude wins.
    pub fn excluded_by(&self, scope: &Scope) -> bool {
        let excludes = scope.exclude.iter().filter(|r| r.enabled).cloned();
        let only = excludes.fold(Scope::new().include(ScopeRule::default()), Scope::exclude);
        let o = &self.origin;
        !only.is_in_scope(&UrlParts::new(o.scheme, &o.host, o.port, self.url_path()))
    }

    /// True if `r` takes in every URL this rule does. Protocol and port
    /// are compared as constraints, paths by their shape
    /// ([`path_covers`]); the host is then checked on the item's path and
    /// a path below it.
    fn covered_by_rule(&self, r: &ScopeRule, kind: RuleKind) -> bool {
        let c = &self.rule;
        if c.protocol == Protocol::Any && r.protocol != Protocol::Any {
            return false;
        }
        if c.port.is_any() && !r.port.is_any() {
            return false;
        }
        if !path_covers(&r.path, &c.path) {
            return false;
        }
        let one = match kind {
            RuleKind::Include => Scope::new().include(r.clone().enabled(true)),
            RuleKind::Exclude => Scope::new()
                .include(ScopeRule::default())
                .exclude(r.clone().enabled(true)),
        };
        let base = if self.base.is_empty() {
            "/"
        } else {
            self.base.as_str()
        };
        let below = format!("{}/x", base.trim_end_matches('/'));
        [base, below.as_str()].iter().all(|p| {
            let o = &self.origin;
            let inside = one.is_in_scope(&UrlParts::new(o.scheme, &o.host, o.port, p));
            match kind {
                RuleKind::Include => inside,
                RuleKind::Exclude => !inside,
            }
        })
    }
}

/// True if every path `item` takes in is also taken in by `rule`, judged
/// by shape alone (§14 #1): an any-path rule covers everything; a prefix
/// or a subtree rule covers an item that lies inside it. A hand-written
/// regex never counts as covering, even when it matches sample paths
/// (`re:/static(/x)?$` matches `/static` and `/static/x` but not
/// `/static/y`): an `Already excluded` must never be wrong, and a
/// redundant rule is harmless.
pub fn path_covers(rule: &PathMatcher, item: &PathMatcher) -> bool {
    let item_root = item.subtree_root();
    match rule {
        PathMatcher::Any => true,
        PathMatcher::Prefix(p) => match item {
            PathMatcher::Any => p == "/",
            PathMatcher::Prefix(q) => q.starts_with(p.as_str()),
            // `/api` and everything below `/api/` start with the prefix.
            PathMatcher::Regex(_) => item_root.is_some_and(|q| q.starts_with(p.as_str())),
        },
        PathMatcher::Regex(_) => {
            let Some(root) = rule.subtree_root() else {
                return false;
            };
            let below = format!("{}/", root.trim_end_matches('/'));
            match item {
                PathMatcher::Any => false,
                // A plain prefix also takes `/api-x`: inside only below `/api/`.
                PathMatcher::Prefix(q) => q.starts_with(&below),
                PathMatcher::Regex(_) => {
                    item_root.is_some_and(|q| q == root || q.starts_with(&below))
                }
            }
        }
    }
}

/// Why Remove from scope has nothing to remove.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NoRemove {
    /// No item is selected, or it cannot be a rule (the reason).
    Item(String),
    /// No rule is enabled: everything is in scope.
    NoRules,
    /// A broader rule includes it.
    Broader,
    /// Nothing includes it.
    NoRule,
}

impl NoRemove {
    /// The palette's toast.
    pub fn toast(&self) -> String {
        match self {
            Self::Item(e) => e.clone(),
            Self::NoRules => "No scope rules · nothing to remove".to_owned(),
            Self::Broader => "Included by a broader rule · exclude it".to_owned(),
            Self::NoRule => "No rule adds this item".to_owned(),
        }
    }

    /// The menu row's disabled reason (T16).
    pub fn reason(&self) -> &'static str {
        match self {
            Self::Item(_) => "no item selected",
            Self::Broader => "broader rule",
            Self::NoRules | Self::NoRule => "no rule",
        }
    }
}

/// A scope change, for its toast (§5.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Change<'a> {
    /// Add to scope / Add host to scope.
    Added(&'a str),
    /// Exclude / Exclude host.
    Excluded(&'a str),
    /// Already included.
    AlreadyIn(&'a str),
    /// Already excluded.
    AlreadyOut(&'a str),
    /// Add to scope on an item an enabled exclude takes out (QA-60).
    Blocked,
    /// Rules removed.
    Removed(usize),
    /// A rule enabled (`true`) or disabled.
    Toggled(bool),
    /// A rule saved from the form.
    Saved(RuleKind),
    /// Rules imported.
    Imported(usize),
}

impl Change<'_> {
    /// The toast without the undo suffix.
    pub fn text(self) -> String {
        let plural = |n: usize| if n == 1 { "" } else { "s" };
        match self {
            Self::Added(w) => format!("In scope · {}", columns::fit(w, WHAT_ADDED)),
            Self::Excluded(w) => format!("Excluded · {}", columns::fit(w, WHAT_ADDED)),
            Self::AlreadyIn(w) => format!("Already in scope · {}", columns::fit(w, WHAT_ALREADY)),
            Self::AlreadyOut(w) => {
                format!("Already excluded · {}", columns::fit(w, WHAT_ALREADY))
            }
            Self::Blocked => "Excluded by a rule · remove it first".to_owned(),
            Self::Removed(n) => format!("Removed {n} scope rule{}", plural(n)),
            Self::Toggled(true) => "Scope rule enabled".to_owned(),
            Self::Toggled(false) => "Scope rule disabled".to_owned(),
            Self::Saved(RuleKind::Include) => "Include rule saved".to_owned(),
            Self::Saved(RuleKind::Exclude) => "Exclude rule saved".to_owned(),
            Self::Imported(n) => format!("Imported {n} scope rule{}", plural(n)),
        }
    }

    /// Its level.
    pub fn level(self) -> ToastLevel {
        match self {
            Self::AlreadyIn(_) | Self::AlreadyOut(_) | Self::Blocked | Self::Toggled(_) => {
                ToastLevel::Info
            }
            _ => ToastLevel::Success,
        }
    }

    /// True if Undo scope change takes it back (its toast names the key).
    pub fn undoable(self) -> bool {
        !matches!(
            self,
            Self::AlreadyIn(_) | Self::AlreadyOut(_) | Self::Blocked
        )
    }

    /// Queues the toast; an undoable one ends in ` · u undoes` (the live
    /// key of Undo scope change, dropped while it is unbound).
    pub fn toast(self, cx: &mut ToolCx) {
        if self.undoable() {
            cx.request(AppRequest::ToastWithKey {
                text: self.text(),
                level: self.level(),
                action: Box::new(Action::Target(TargetCmd::UndoScope)),
                verb: "undoes",
            });
        } else {
            cx.toast(self.text(), self.level());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::toast::{with_key, BUDGET};
    use unicode_width::UnicodeWidthStr;

    /// §5.2 / T3: every template, with the widest `{what}`, the largest
    /// counts and the `u` key, fits 44 cells including the level glyph.
    #[test]
    fn every_scope_toast_fits_44_cells() {
        let wide = "x".repeat(300);
        let wide_cjk = "宽".repeat(100);
        let mut all = Vec::new();
        for w in [wide.as_str(), wide_cjk.as_str()] {
            all.extend([
                Change::Added(w),
                Change::Excluded(w),
                Change::AlreadyIn(w),
                Change::AlreadyOut(w),
            ]);
        }
        all.extend([
            Change::Blocked,
            Change::Removed(1),
            Change::Removed(hexe_core::scope::MAX_RULES),
            Change::Toggled(true),
            Change::Toggled(false),
            Change::Saved(RuleKind::Include),
            Change::Saved(RuleKind::Exclude),
            Change::Imported(hexe_core::scope::MAX_RULES),
        ]);
        for c in all {
            let text = c.text();
            let shown = if c.undoable() {
                let full = format!("{text} · u undoes");
                assert_eq!(with_key(&text, c.level(), Some("u"), "undoes"), full);
                full
            } else {
                text
            };
            let cells = c.level().glyph().width() + shown.width();
            assert!(cells <= BUDGET, "{shown:?} is {cells} cells");
        }
        assert_eq!(
            Change::Added("127.0.0.1:42333/404").text(),
            "In scope · 127.0.0.1:42333/404"
        );
    }
}
