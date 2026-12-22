//! The app's part of match and replace (MR, `docs/ux/settings.md` §19):
//! the rule commands run in Settings (shown first), the test with the
//! request selected in Traffic handed over, and `traffic.show_original`
//! in Traffic. The `M&R n` chip follows every change at once.

use super::AppState;
use crate::action::{Action, RulesCmd};
use crate::tools::{AppRequest, ToolId};

impl AppState {
    /// Runs rule command `cmd` where it belongs.
    pub(super) fn rules_action(&mut self, cmd: RulesCmd) {
        match cmd {
            RulesCmd::ShowOriginal => {
                if self.active != ToolId::Proxy.tab() {
                    self.select_tool(ToolId::Proxy.tab());
                }
                let _ = self.run_in(ToolId::Proxy, &Action::Rules(cmd));
            }
            RulesCmd::Test => {
                let sample = self
                    .tools
                    .builtin(ToolId::Proxy)
                    .and_then(|t| crate::tools::sources_of(t).rule_test_source());
                self.run_requests(vec![AppRequest::RuleTest(sample.map(Box::new))], 0);
            }
            _ => {
                if self.active != ToolId::Settings.tab() {
                    self.select_tool(ToolId::Settings.tab());
                }
                let _ = self.run_in(ToolId::Settings, &Action::Rules(cmd));
            }
        }
        self.rules_chip_follow();
    }

    /// The engine found project proxy rules waiting for consent (MR review
    /// finding 1): Settings asks, without switching tabs. The notice of
    /// the first load can arrive before the app holds the engine, and
    /// another dialog may be open: the question then waits for the next
    /// tick where neither is so ([`Self::rules_consent_tick`]).
    pub(super) fn rules_consent_ask(&mut self) {
        // Settings says `No` while it has no engine to ask.
        self.rules_consent_pending = self.overlay.is_some()
            || self.run_in(ToolId::Settings, &Action::Rules(RulesCmd::AskConsent))
                == crate::tools::Handled::No;
        self.rules_chip_follow();
    }

    /// Asks the question [`Self::rules_consent_ask`] deferred, once it can.
    pub(crate) fn rules_consent_tick(&mut self) {
        if self.rules_consent_pending && self.overlay.is_none() {
            self.rules_consent_ask();
        }
    }
}
