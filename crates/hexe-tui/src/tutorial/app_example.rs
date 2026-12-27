//! The example project's app side (Q7, `docs/design/tour-demo.md` §2, §6).
//!
//! - **Entering** (`example.open`, or `tutorial.start` from another
//!   project) asks first, then ends the loop with
//!   [`ExampleExit::Enter`]: `main` closes the user's project normally
//!   (a temporary one is **kept**, never discarded) and restarts hexe into a
//!   fresh example project, the user's project as the way back.
//! - **Leaving** (`example.close`, and quitting, per the note's §1) ends
//!   the loop with [`ExampleExit::Leave`]: `main` discards the example
//!   project and restarts into the way back (or simply exits when there is
//!   none, `hexe --example`).
//! - **While in it** the engine's [`ExampleUpdate`]s keep [`ExampleState`]
//!   current; the tutorial's status-line slot reads
//!   [`crate::engine::example::LABEL`] only while the engine reports the
//!   loopback-only policy; actions that could leave the machine are
//!   refused with [`crate::engine::example::UNAVAILABLE`].

use std::path::PathBuf;

use super::*;
use crate::engine::example::{ExampleInfo, ExampleUpdate, LABEL, UNAVAILABLE};

/// The example project as the app knows it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ExampleState {
    /// The project to go back to (`None`: started with `hexe --example`).
    pub previous: Option<PathBuf>,
    /// The engine's last word (`None` until it reports).
    pub info: Option<ExampleInfo>,
    /// Start the tutorial once the session is recorded (entered from
    /// `tutorial.start`).
    pub tutorial_on_ready: bool,
}

/// What `main` does with the example project once the loop exits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExampleExit {
    /// Restart into a fresh example project (the tutorial starts there
    /// when `tutorial`).
    Enter {
        /// Start the tutorial in it.
        tutorial: bool,
    },
    /// Discard the example project and restart into the way back.
    Leave,
}

/// The example session's progress indicator (UX-02-03 #3).
pub const RECORDING: &str = "Recording the example session…";

/// `Open example project` cannot restart hexe here (no `exec`).
pub const NO_RESTART: &str = "This needs a restart · start hexe with --example";

/// What `[ Without sending ]` does, on the dialog it is on (QA-2406): two
/// lines, each short enough for the dialog at 80 columns.
pub const WITHOUT_SENDING_LINES: [&str; 2] = [
    "Without sending: no restart, the tutorial runs here",
    "and skips the chapters that send requests.",
];

impl AppState {
    /// This run is the example project.
    pub fn in_example(&self) -> bool {
        self.example.is_some()
    }

    /// The example project shows the full engagement (`false` in the
    /// tutorial's small one; `None` until the engine reports, and in any
    /// other project).
    pub fn example_full(&self) -> Option<bool> {
        Some(self.example.as_ref()?.info.as_ref()?.full)
    }

    /// The project quitting the example project goes back to, by the name
    /// it is shown under: its folder name, or `temporary` for a temporary
    /// project (whose folder is a timestamp and hex). `None`: not the
    /// example project, or it was started with `hexe --example` and
    /// quitting quits.
    pub fn example_way_back(&self) -> Option<String> {
        let previous = self.example.as_ref()?.previous.as_ref()?;
        let temporary = previous
            .parent()
            .and_then(std::path::Path::file_name)
            .is_some_and(|d| d == hexe_core::project::temporary::TEMPORARY_DIR);
        let name = if temporary {
            hexe_core::project::temporary::TEMPORARY_NAME.to_owned()
        } else {
            previous.file_name().map_or_else(
                || previous.display().to_string(),
                |n| n.to_string_lossy().into_owned(),
            )
        };
        Some(crate::ui::ellipsize(&sanitize_line(&name), 24))
    }

    /// The guarantee holds: the engine runs the example project and every
    /// client of it is loopback-only (never on the strength of a flag).
    pub fn example_offline(&self) -> bool {
        self.example
            .as_ref()
            .and_then(|e| e.info.as_ref())
            .is_some_and(|i| i.loopback_only)
    }

    /// This run is the example project (startup): the way back and whether
    /// the tutorial starts once the session is recorded.
    pub fn start_example(&mut self, previous: Option<PathBuf>, tutorial: bool) {
        self.example = Some(ExampleState {
            previous,
            info: None,
            tutorial_on_ready: tutorial,
        });
        // UX-03-03 #1: the example says what it is, never `Save project
        // as… keeps it` (the example refuses that action).
        if self
            .start_note
            .as_ref()
            .is_none_or(|(t, _)| t == crate::app::TEMPORARY_HINT)
        {
            self.show_start_note(crate::app::EXAMPLE_NOTE);
        }
        // QA-2050: a body edited here (the cart's `-3`) is cast with its
        // `Content-Length` right; each new Recast tab starts with Cast
        // Settings' fix on, shown there like any tab's option.
        for tool in self.tools.iter_mut().filter_map(|t| t.lifecycle_mut()) {
            tool.example_project();
        }
    }

    /// The engine's word about the example project.
    pub(super) fn example_notice(&mut self, update: &ExampleUpdate) {
        let Some(state) = self.example.as_mut() else {
            return;
        };
        state.info = Some(update.info().clone());
        // The tutorial's sending chapters play only here, and only while
        // the shop runs, is the only scope and the policy is loopback-only.
        let info = update.info();
        // Its steps name the small project's rows, so not in the full one.
        let caged = info.shop.is_some() && info.loopback_only && !info.full;
        let ritual = match update {
            ExampleUpdate::Seeded(i) if i.full => i.shop,
            _ => None,
        };
        if let Some(r) = self.tutorial.runner.as_mut() {
            r.example = caged;
        }
        let start = match update {
            ExampleUpdate::Seeded(_) | ExampleUpdate::Degraded(_) => {
                std::mem::take(&mut state.tutorial_on_ready)
            }
            ExampleUpdate::Ready(_) => false,
        };
        // The status line's slot: only while the policy holds.
        self.tutorial.label = self.example_offline().then(|| LABEL.to_owned());
        // The list fills within a second; until then, say what is coming.
        // UX-02-03 #3: a muted indicator on the status line's left until
        // the session is recorded (it held the hints as a toast).
        match update {
            ExampleUpdate::Ready(i) if i.shop.is_some() && i.seeded.is_none() => {
                self.progress = Some(RECORDING.to_owned());
            }
            _ => {
                if self.progress.as_deref() == Some(RECORDING) {
                    self.progress = None;
                }
            }
        }
        if let ExampleUpdate::Degraded(i) = update {
            if let Some(why) = &i.degraded {
                self.toast(why.clone(), ToastLevel::Warn);
            }
        }
        if let Some(shop) = ritual {
            self.example_ritual(shop);
        }
        if start && self.overlay.is_none() {
            self.tutorial_command(crate::tutorial::TutorialCmd::Start);
        }
        self.dirty = true;
    }

    /// The full example project's Ritual tab: a customer's number as the
    /// one position. Opened quietly, never started (rule 9).
    fn example_ritual(&mut self, shop: std::net::SocketAddr) {
        let (request, target, position) = crate::engine::engagement::ritual_request(shop);
        let mut cx = ToolCx::at(self.engine.clone(), self.now());
        if let Some(t) = self.tools.get_mut(ToolId::Ritual.index()) {
            t.receive(
                &crate::tools::AppRequest::SendToRitual {
                    request,
                    target,
                    positions: vec![position],
                },
                &mut cx,
            );
        }
    }

    /// `Without sending` in the tutorial's switch question: the tutorial
    /// runs in this project, its sending chapters skipped.
    pub(super) fn example_here(&mut self) {
        self.tutorial.here = true;
        self.tutorial_command(crate::tutorial::TutorialCmd::Start);
    }

    /// The rail's project row in the example project: `example :<port>`.
    pub fn example_rail_name(&self) -> Option<String> {
        let shop = self.example.as_ref()?.info.as_ref()?.shop?;
        Some(format!("example :{}", shop.port()))
    }

    /// `example.open`: asks, then restarts into the example project; from
    /// the tutorial's example project into the full one, and the other way
    /// for the tutorial.
    pub(super) fn example_open(&mut self, tutorial: bool) {
        let other = self.example_full() == Some(tutorial);
        if self.in_example() && !other {
            if tutorial {
                self.tutorial_command(crate::tutorial::TutorialCmd::Start);
            } else {
                self.toast("This is the example project", ToastLevel::Info);
            }
            return;
        }
        if !cfg!(unix) {
            self.toast(NO_RESTART, ToastLevel::Info);
            return;
        }
        // Preflight: loopback must be there for the shop (`tour-demo.md`
        // §10); a bind is a syscall, not a wait.
        if let Err(e) = std::net::TcpListener::bind(("127.0.0.1", 0)) {
            let why: String = e.to_string().chars().take(30).collect();
            self.toast(
                format!("The example project cannot start · {why}"),
                ToastLevel::Warn,
            );
            return;
        }
        let title = if tutorial {
            "Start the tutorial?"
        } else {
            "Open the example project?"
        };
        let mut message = Vec::new();
        if tutorial {
            message.push(if other {
                "The tutorial has a smaller example project of its own.".to_owned()
            } else {
                "The tutorial runs in the example project.".to_owned()
            });
        }
        message.push("HEXE restarts into it: a demo shop on this machine.".to_owned());
        if other {
            message.push("This example project and its traffic are discarded.".to_owned());
        } else if self.project.name.is_empty() {
            message.push("Close it to come back here.".to_owned());
        } else {
            let name = crate::ui::ellipsize(&sanitize_line(&self.project.name), 24);
            message.push(format!("{name} is closed and comes back after."));
        }
        // One statement about the open project (CQ-15): it comes back, so
        // a temporary one is not "deleted" by this restart.
        let held = self.held();
        message.extend(held.into_iter().filter(|h| h != crate::app::TEMPORARY_LOST));
        let keys = self.dialog_keys("restarts");
        let mut d = Dialog::confirm(ToolId::Proxy, title, message, keys, "Restart", false);
        if tutorial && !other {
            // Here, the chapters that send (Recast, Scan) are skipped.
            d = d.with_extra("Without sending", 'w');
            // QA-2406: the third button says what it does where it appears
            // (past the consequence cap, wrapped as a paragraph).
            d.message
                .extend(WITHOUT_SENDING_LINES.iter().map(|l| (*l).to_owned()));
        }
        d.purpose = dialog::Purpose::Example { tutorial };
        self.overlay = Some(Overlay::Dialog(d));
    }

    /// `example.close`: asks, then goes back.
    pub(super) fn example_close(&mut self) {
        if !self.in_example() {
            self.toast("This is not the example project", ToastLevel::Info);
            return;
        }
        let back = self
            .example
            .as_ref()
            .and_then(|e| e.previous.as_ref())
            .map(|p| p.display().to_string());
        let mut message = vec!["The example project and its traffic are discarded.".to_owned()];
        message.push(match &back {
            Some(p) => format!(
                "HEXE restarts into {}.",
                crate::ui::ellipsize(&sanitize_line(p), 40)
            ),
            None => "HEXE closes.".to_owned(),
        });
        let keys = self.dialog_keys("closes it");
        let mut d = Dialog::confirm(
            ToolId::Proxy,
            "Close the example project?",
            message,
            keys,
            "Close",
            false,
        );
        d.purpose = dialog::Purpose::LeaveExample;
        self.overlay = Some(Overlay::Dialog(d));
    }

    /// The key line of an example dialog: `Enter <verb> · Esc stays`.
    pub(super) fn dialog_keys(&self, verb: &str) -> String {
        let labels = self.labeler();
        let enter = labels
            .primary_full(&Action::Confirm, &[])
            .unwrap_or_else(|| "Enter".to_owned());
        let esc = labels
            .primary_full(&Action::Cancel, &[])
            .unwrap_or_else(|| "Esc".to_owned());
        format!("{enter} {verb} · {esc} stays")
    }

    /// A confirmed example dialog: end the loop for `main`.
    pub(super) fn example_confirmed(&mut self, exit: ExampleExit) {
        self.example_exit = Some(exit);
        self.should_quit = true;
    }

    /// Quitting the example project leaves it (the note's §1): the way
    /// back is restarted into.
    pub fn example_on_quit(&mut self) {
        if self.in_example() && self.example_exit.is_none() && self.switch_to.is_none() {
            self.example_exit = Some(ExampleExit::Leave);
        }
    }

    /// In the example project, an action that could leave the machine is
    /// not run: a toast says why (the engine refuses it as well).
    pub(super) fn example_refuses(&mut self, action: &Action) -> bool {
        if !self.in_example() {
            return false;
        }
        // The full example project's Oracle is in-process.
        if matches!(action, Action::Oast(_)) && self.example_full() == Some(true) {
            return false;
        }
        use crate::action::ApprenticeCmd;
        use crate::action::{JobsCmd, OastCmd};
        let what = match action {
            Action::Apprentice(
                ApprenticeCmd::Start | ApprenticeCmd::StartTier2 | ApprenticeCmd::Send,
            ) => "The Apprentice is",
            Action::Oast(
                OastCmd::CopyPayload
                | OastCmd::CopyPayloadUrl
                | OastCmd::CopyPayloadCustom
                | OastCmd::InsertPayload
                | OastCmd::InsertPayloadUrl,
            ) => "Oracle is",
            Action::Jobs(JobsCmd::New | JobsCmd::Rerun) => "External tools are",
            Action::ProjectSaveAs => "Save project as is",
            _ => return false,
        };
        self.toast(format!("{what} {UNAVAILABLE}"), ToastLevel::Info);
        true
    }
}
