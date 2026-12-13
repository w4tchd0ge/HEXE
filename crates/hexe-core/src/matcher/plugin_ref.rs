//! SC7.b: a check member naming a plugin matcher (`type = "plugin:<id>"`).
//!
//! [`PluginMatcher`] is resolved at load time against a
//! [`PluginRegistry`] (the id must be registered and its plugin enabled)
//! and evaluates **through the registry** at run time, contained: a
//! panicking plugin matcher is disabled by the registry, and a matcher that
//! is gone (panicked, unloaded or disabled since the check loaded) misses
//! with the [`PLUGIN_UNAVAILABLE`] note, which the runner reads as
//! inconclusive — never as a claim, never as "nothing found".

use crate::plugin::PluginRegistry;

use super::hit::{HitRecord, SetSummary};
use super::{MatchCtx, Matcher, MatcherMeta, Verdict};

/// The `type` prefix that names a plugin matcher in a check.
pub const PLUGIN_TYPE_PREFIX: &str = "plugin:";

/// The set-summary note of a plugin matcher that could not judge.
pub const PLUGIN_UNAVAILABLE: &str = "the plugin matcher is not available";

/// A registered plugin matcher, evaluated through the registry.
#[derive(Clone)]
pub struct PluginMatcher {
    meta: MatcherMeta,
    registry: PluginRegistry,
}

impl PluginMatcher {
    /// Resolves the enabled matcher `id` on `registry`; `None` when no
    /// enabled plugin registers it.
    pub fn resolve(registry: &PluginRegistry, id: &str) -> Option<Self> {
        let found = registry.matcher(id)?;
        Some(Self {
            meta: found.meta().clone(),
            registry: registry.clone(),
        })
    }
}

impl PluginMatcher {
    /// True while an enabled plugin still registers this matcher.
    pub fn available(&self) -> bool {
        self.registry.matcher(self.meta.id.as_str()).is_some()
    }
}

impl std::fmt::Debug for PluginMatcher {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PluginMatcher")
            .field("id", &self.meta.id)
            .finish_non_exhaustive()
    }
}

impl Matcher for PluginMatcher {
    fn meta(&self) -> &MatcherMeta {
        &self.meta
    }

    fn evaluate(&self, ctx: &MatchCtx<'_>) -> Verdict {
        let id = self.meta.id.clone();
        match self.registry.evaluate_matcher(id.as_str(), ctx) {
            Some(v) => Verdict::new(id, v.matched, v.confidence, v.evidence),
            None => {
                let mut evidence = HitRecord::empty(id.clone(), 0.0);
                evidence.set_summary = Some(SetSummary {
                    total: ctx.test.len(),
                    matched: 0,
                    note: Some(PLUGIN_UNAVAILABLE.to_owned()),
                });
                Verdict::new(id, false, 0.0, evidence)
            }
        }
    }
}
