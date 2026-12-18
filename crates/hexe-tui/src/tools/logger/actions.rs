//! Logger actions (G3). They live in
//! [`Action::Logger`](crate::action::Action) so the palette lists each one
//! with its live binding (`docs/ux/logger.md` §7). The table's sort, quick
//! filters, highlight and comment are the history table's
//! [`HistoryAction`](crate::action::HistoryAction)s, shared with Proxy
//! history.

use hexe_core::history::ToolSource;

use crate::action::Category;

/// A tool the Logger's source chips filter by.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum SourceChip {
    /// The intercepting proxy.
    Proxy,
    /// Recast sends.
    Recast,
    /// Ritual attack requests.
    Ritual,
    /// ffuf replay requests (a discovered-URL replay logs `tool:ffuf`;
    /// QA-194).
    Ffuf,
    /// Scanner probes.
    Scanner,
    /// Extensions.
    Extension,
}

impl SourceChip {
    /// Every chip, in filter-bar order.
    pub const ALL: [SourceChip; 6] = [
        Self::Proxy,
        Self::Recast,
        Self::Ritual,
        Self::Ffuf,
        Self::Scanner,
        Self::Extension,
    ];

    /// The history source it stands for.
    pub fn source(self) -> ToolSource {
        match self {
            Self::Proxy => ToolSource::Proxy,
            Self::Recast => ToolSource::Recast,
            Self::Ritual => ToolSource::Ritual,
            Self::Ffuf => ToolSource::Tool("ffuf".into()),
            Self::Scanner => ToolSource::Scanner,
            Self::Extension => ToolSource::Extension,
        }
    }

    /// Chip label (lowercase, as the `source:` term).
    pub fn label(self) -> &'static str {
        match self {
            Self::Proxy => "proxy",
            Self::Recast => "recast",
            Self::Ritual => "ritual",
            Self::Ffuf => "ffuf",
            Self::Scanner => "scanner",
            Self::Extension => "ext",
        }
    }
}

/// Something the user can do in the Logger.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LoggerCmd {
    /// Stop logging (new requests from every tool are left out of the
    /// Logger until it resumes), or resume.
    TogglePause,
    /// Clear the log (asks first): everything logged so far leaves the
    /// Logger. The tools keep their own items.
    Clear,
    /// Show what Clear and Pause left out again.
    ShowAll,
    /// Show only (or also) one tool's requests.
    Source(SourceChip),
}

impl LoggerCmd {
    /// Every bindable command, in palette order.
    pub fn all() -> Vec<LoggerCmd> {
        let mut v = vec![Self::TogglePause, Self::Clear, Self::ShowAll];
        v.extend(SourceChip::ALL.into_iter().map(Self::Source));
        v
    }

    /// Keymap id, palette title and category.
    pub fn meta(self) -> (&'static str, &'static str, Category) {
        let (id, title) = match self {
            Self::TogglePause => ("logger.pause_toggle", "Pause or resume logging"),
            Self::Clear => ("logger.clear", "Clear the log…"),
            Self::ShowAll => ("logger.show_all", "Show cleared and paused requests"),
            Self::Source(c) => match c {
                SourceChip::Proxy => ("logger.filter.proxy", "Toggle log filter: Proxy requests"),
                SourceChip::Recast => {
                    ("logger.filter.recast", "Toggle log filter: Recast requests")
                }
                SourceChip::Ritual => {
                    ("logger.filter.ritual", "Toggle log filter: Ritual requests")
                }
                SourceChip::Ffuf => ("logger.filter.ffuf", "Toggle log filter: ffuf replays"),
                SourceChip::Scanner => (
                    "logger.filter.scanner",
                    "Toggle log filter: Scanner requests",
                ),
                SourceChip::Extension => (
                    "logger.filter.extension",
                    "Toggle log filter: Extension requests",
                ),
            },
        };
        (id, title, Category::Logger)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_are_unique_and_namespaced() {
        let all = LoggerCmd::all();
        let ids: std::collections::HashSet<_> = all.iter().map(|c| c.meta().0).collect();
        assert_eq!(ids.len(), all.len());
        assert!(ids.iter().all(|id| id.starts_with("logger.")));
    }

    #[test]
    fn chips_name_their_source_term() {
        for c in SourceChip::ALL {
            let mut f = crate::tools::proxy::filter::HistoryFilter::default();
            f.set_text(&format!("source:{}", c.label()));
            assert_eq!(f.sources(), vec![c.source()], "{c:?}");
        }
    }
}
