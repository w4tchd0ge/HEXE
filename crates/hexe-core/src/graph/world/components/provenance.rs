//! Who reported an entity, and when.

use crate::graph::world::component::Component;
use crate::graph::world::systems::Registry;

/// Most entries a [`Provenance`] keeps (further sources are dropped).
pub const MAX_PROVENANCE: usize = 64;

/// One source that reported an entity, with its first and last report.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceSpan {
    /// The source (`proxy`, `nmap`, `ffuf`, a plugin id).
    pub source: String,
    /// First report, Unix milliseconds.
    pub first: i64,
    /// Latest report, Unix milliseconds.
    pub last: i64,
}

/// Who reported an entity. `merge` is a union by source, widening each span.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Provenance {
    /// One entry per source, in first-reported order.
    pub sources: Vec<SourceSpan>,
}

impl Provenance {
    /// A single report by `source` at `at` (Unix milliseconds).
    pub fn once(source: &str, at: i64) -> Self {
        Self {
            sources: vec![SourceSpan {
                source: source.to_owned(),
                first: at,
                last: at,
            }],
        }
    }
}

impl Component for Provenance {
    const NAME: &'static str = "provenance";

    fn merge(&mut self, newer: Self) {
        for span in newer.sources {
            let cap_left = self.sources.len() < MAX_PROVENANCE;
            match self.sources.iter_mut().find(|s| s.source == span.source) {
                Some(known) => {
                    known.first = known.first.min(span.first);
                    known.last = known.last.max(span.last);
                }
                None if cap_left => self.sources.push(span),
                None => {}
            }
        }
    }
}

/// Registers [`Provenance`].
pub(super) fn register(r: &mut Registry) {
    r.component::<Provenance>().titled("Sources");
}
