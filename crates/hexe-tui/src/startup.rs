//! The startup prompt (`[startup] mode = "prompt"`, the default): before
//! the app starts, hexe asks which project to open (a recent or known
//! one, a typed path, a new name, or a temporary project) in the project
//! picker's `Startup` mode (`docs/ux/projects.md` §11).
//!
//! It runs before [`crate::app::run`] on the same terminal guard, which it
//! hands over, so the screen does not flicker between the two. Input goes
//! through the keymap (`[palette]` context) and the frame's hit map into
//! [`Action`]s like everywhere else; rendering is
//! [`crate::ui::render_startup`]. The picked project is opened (and
//! locked) on the blocking pool while the picker shows `Checking…`; a
//! refusal shows inline, the typed text kept, as in the in-app pickers.
//!
//! `Esc` (with nothing typed), `Ctrl+Q`, SIGTERM/SIGHUP or a closed
//! terminal end hexe without opening anything.

use std::io::{self, Stdout};
use std::path::{Path, PathBuf};

use anyhow::Context as _;
use futures::StreamExt as _;
use ratatui::Terminal;

use crate::action::Action;
use crate::app::{AppState, Overlay};
use crate::config::Config;
use crate::engine::ProjectRefusal;
use crate::hit::{self, ClickTracker, HitMap, HitTarget, SystemClock};
use crate::project::{self, ProjectInfo, Session};
use crate::project_picker::{Mode, Outcome, ProjectPicker, Refusal, Target};
use crate::terminal::clamp::ClampedBackend;
use crate::terminal::reader::InputReader;
use crate::terminal::sgr::SgrWriter;
use crate::terminal::{self, TerminalGuard};

/// What the prompt's state machine wants next.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    /// Keep asking.
    Stay,
    /// Open this (on the blocking pool), then start.
    Open(Target),
    /// End hexe without opening a project.
    Quit,
}

/// The prompt: an [`AppState`] used for its theme, keymap and labels, with
/// the startup picker as its overlay.
pub struct Prompt {
    /// Theme, keymap, mouse settings and the picker overlay.
    pub state: AppState,
    /// What the picker offers (no project open).
    pub info: ProjectInfo,
    /// The label of the pick being opened.
    pending: Option<String>,
}

impl Prompt {
    /// A fresh prompt over `info`.
    pub fn new(config: &Config, info: ProjectInfo) -> Self {
        let mut state = AppState::from_config(config);
        state.project = info.clone();
        state.overlay = Some(Overlay::Projects(ProjectPicker::new(Mode::Startup)));
        Self {
            state,
            info,
            pending: None,
        }
    }

    fn picker(&mut self) -> Option<&mut ProjectPicker> {
        match &mut self.state.overlay {
            Some(Overlay::Projects(p)) => Some(p),
            _ => None,
        }
    }

    /// Handles one action.
    pub fn handle(&mut self, action: &Action) -> Step {
        // A click beside the box does nothing here: there is nothing
        // under it to go back to.
        if let Action::Click(at) | Action::DoubleClick(at) | Action::TripleClick(at) = action {
            if at.target == Some(HitTarget::Backdrop) {
                return Step::Stay;
            }
        }
        let opening = self.pending.is_some();
        let scroll = self.state.mouse.scroll_lines;
        let info = self.info.clone();
        let Some(picker) = self.picker() else {
            return Step::Quit;
        };
        if opening {
            // Opening takes a moment and cannot be cancelled half-way.
            return Step::Stay;
        }
        // `Esc` clears a typed text first; with nothing typed it quits.
        if matches!(action, Action::Cancel) && !picker.query.is_empty() {
            picker.query.clear();
            picker.selected = 0;
            picker.refusal = None;
            return Step::Stay;
        }
        match picker.handle(action, &info, scroll) {
            Outcome::Open => Step::Stay,
            Outcome::Close | Outcome::Quit => Step::Quit,
            Outcome::Pick(target) => {
                picker.start_check();
                self.pending = Some(target.label.clone());
                Step::Open(target)
            }
        }
    }

    /// The pick could not be opened: shown inline, the text kept.
    pub fn refused(&mut self, why: ProjectRefusal) {
        let label = self.pending.take().unwrap_or_default();
        tracing::info!(refusal = ?why, "startup project refused");
        let info = self.info.clone();
        if let Some(p) = self.picker() {
            p.refuse(Refusal { why, label });
            p.select_create(&info);
        }
    }
}

type Term = Terminal<ClampedBackend<SgrWriter<Stdout>>>;

fn draw(term: &mut Term, prompt: &Prompt) -> io::Result<HitMap> {
    let mut hits = HitMap::new();
    term.draw(|f| hits = crate::ui::render_startup(&prompt.state, f))?;
    Ok(hits)
}

/// Shows the prompt for the data directory `data` and opens what the user
/// picks. `Ok(None)`: the user quit. The guard is handed on to the app.
pub async fn run(config: &Config, data: &Path) -> anyhow::Result<Option<(Session, TerminalGuard)>> {
    terminal::install_panic_hook();
    terminal::set_motion_tracking(config.settings.mouse.hover);
    let dir = data.to_path_buf();
    let info = tokio::task::spawn_blocking(move || project::prompt_info(&dir))
        .await
        .unwrap_or_default();
    let mut prompt = Prompt::new(config, info);
    let guard = tokio::task::block_in_place(TerminalGuard::new)
        .context("failed to initialise the terminal")?;
    crossterm::style::force_color_output(true);
    let mut term = Terminal::new(ClampedBackend::new(SgrWriter::new(io::stdout())))
        .context("failed to create the terminal backend")?;
    let mut events = InputReader::spawn().context("failed to start reading terminal input")?;
    let mut clicks = ClickTracker::new(SystemClock, hit::click_config(&prompt.state.mouse));
    let mut signals = Signals::install()?;
    let mut opening: Option<tokio::task::JoinHandle<Result<Session, ProjectRefusal>>> = None;
    let chain = prompt.state.chain();
    let mut hits = draw(&mut term, &prompt)?;
    loop {
        tokio::select! {
            event = events.next() => {
                let Some(Ok(event)) = event else {
                    // The terminal went away.
                    return Ok(None);
                };
                let Some(action) = crate::input::translate(
                    event,
                    &prompt.state.keymap,
                    &chain,
                    &hits,
                    &mut clicks,
                    false,
                ) else {
                    continue;
                };
                if let Action::Resize { .. } = action {
                    term.autoresize()?;
                } else {
                    match prompt.handle(&action) {
                        Step::Stay => {}
                        Step::Quit => return Ok(None),
                        Step::Open(target) => {
                            let data = data.to_path_buf();
                            opening = Some(tokio::task::spawn_blocking(move || {
                                project::open_target(&data, &target)
                            }));
                        }
                    }
                }
            }
            done = async {
                match opening.as_mut() {
                    Some(task) => task.await,
                    None => std::future::pending().await,
                }
            } => {
                opening = None;
                match done {
                    Ok(Ok(session)) => {
                        // Nothing may reach the terminal from this backend
                        // after the app's first frame.
                        terminal::release_backend(term);
                        return Ok(Some((session, guard)));
                    }
                    Ok(Err(why)) => prompt.refused(why),
                    Err(e) => prompt.refused(ProjectRefusal::Other {
                        path: PathBuf::from(data),
                        reason: e.to_string(),
                    }),
                }
            }
            () = signals.next() => {
                if let Some(task) = opening.take() {
                    // A project opened meanwhile is released (and a
                    // temporary one deleted) rather than left locked.
                    if let Ok(Ok(session)) = task.await {
                        project::discard_if_temporary(session, Some(data));
                    }
                }
                return Ok(None);
            }
        }
        hits = draw(&mut term, &prompt)?;
    }
}

/// SIGTERM and SIGHUP end the prompt (SIGINT cannot arrive in raw mode:
/// `Ctrl+C` is a key).
struct Signals {
    #[cfg(unix)]
    terminate: tokio::signal::unix::Signal,
    #[cfg(unix)]
    hangup: tokio::signal::unix::Signal,
    // SIGQUIT must restore the terminal like the others (QA-942).
    #[cfg(unix)]
    quit: tokio::signal::unix::Signal,
}

impl Signals {
    fn install() -> anyhow::Result<Self> {
        #[cfg(unix)]
        {
            use tokio::signal::unix::{signal, SignalKind};
            Ok(Self {
                terminate: signal(SignalKind::terminate())
                    .context("failed to install SIGTERM handler")?,
                hangup: signal(SignalKind::hangup()).context("failed to install SIGHUP handler")?,
                quit: signal(SignalKind::quit()).context("failed to install SIGQUIT handler")?,
            })
        }
        #[cfg(not(unix))]
        {
            Ok(Self {})
        }
    }

    async fn next(&mut self) {
        #[cfg(unix)]
        {
            tokio::select! {
                _ = self.terminate.recv() => {}
                _ = self.quit.recv() => {}
                _ = self.hangup.recv() => terminal::detach_stderr_after_hangup(),
            }
        }
        #[cfg(not(unix))]
        std::future::pending::<()>().await
    }
}

#[cfg(test)]
mod tests;
