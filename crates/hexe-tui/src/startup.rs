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
//! The HEXE sign over the picker ([`sign`], `docs/ux/projects.md` §12) is
//! a state machine the loop advances between frames. While it starts,
//! `Esc`, `Enter`, `Space` and a left click only skip the start; five
//! quick clicks on it start an easter egg. It is visual only: the tree
//! ([`tree`]) is the same in every one of its states.
//!
//! `Esc` (with nothing typed), `Ctrl+Q`, SIGTERM/SIGHUP or a closed
//! terminal end hexe without opening anything.

use std::io::{self, Stdout};
use std::path::{Path, PathBuf};
use std::time::Instant;

use anyhow::Context as _;
use futures::StreamExt as _;
use hexe_core::tree::{NodeId, NodeKey, NodeSpec, Role, TreeText};
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::Terminal;

use crate::action::Action;
use crate::app::{AppState, Overlay};
use crate::config::Config;
use crate::engine::ProjectRefusal;
use crate::hit::{self, ClickTracker, HitMap, HitTarget, SystemClock};
use crate::keymap::chord::Key;
use crate::keymap::Mods;
use crate::project::{self, ProjectInfo, Session};
use crate::project_picker::{Mode, Outcome, ProjectPicker, Refusal, Target};
use crate::terminal::clamp::ClampedBackend;
use crate::terminal::reader::InputReader;
use crate::terminal::sgr::SgrWriter;
use crate::terminal::{self, TerminalGuard};
use crate::theme::sign::Kit;
use crate::theme::Depth;
use crate::tree::{Tree, TreeBuilder};
use sign::{Event, Sign, Under};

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

/// The file under the data directory that remembers which effects the
/// sign has not shown yet.
const SIGN_STATE: &str = "start-sign.state";

fn root_key() -> NodeKey {
    NodeKey::Slot("startup".into())
}

fn sign_key() -> NodeKey {
    NodeKey::Slot("sign".into())
}

/// The sign's node in the startup tree.
pub fn sign_node() -> NodeId {
    NodeId::root(&root_key()).child(&sign_key())
}

/// The startup screen's semantic tree: the window and the sign in it,
/// one node with HEXE's own label and no action. The sign's animation
/// is no part of it: the tree is the same whatever the sign shows.
// Nothing exports a tree before a project is open; the tests hold the
// schema until the prompt joins the export.
#[cfg_attr(not(test), allow(dead_code))]
pub fn tree() -> Tree {
    let sign = NodeSpec::new(
        sign_key(),
        Role::Custom {
            widget: "sign".into(),
        },
        TreeText::hexe("HEXE"),
    );
    let root = NodeSpec::new(root_key(), Role::Window, TreeText::hexe("hexe")).child(sign);
    TreeBuilder::new().build(root)
}

/// True when the sign may move: eye candy is on (`[ui] eyecandy`,
/// FIRSTRUN D3: off keeps the sign still), nothing asks for reduced motion
/// and the terminal has colour.
pub fn motion(config: &Config, state: &AppState) -> bool {
    config.settings.ui.eyecandy
        && !config.settings.ui.reduced_motion
        && !crate::eyecandy::reduced_motion_env()
        && state.theme.depth() != Depth::None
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
    /// The moving sign; `None` without motion (the still sign is drawn).
    pub sign: Option<Sign>,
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
            sign: None,
        }
    }

    /// Starts the moving sign for a screen of `area`, with `under` living
    /// in it and `seed` for everything random. Nothing happens when the
    /// screen is too small for it.
    pub fn animate(&mut self, area: Rect, under: Under, seed: u64) {
        self.sign = crate::ui::start_geom(&self.state, area)
            .map(|geom| Sign::new(Kit::new(&self.state.theme), geom, under, seed));
    }

    /// Before a frame: lays the sign out for `area` and the picker's
    /// size. A screen too small for it ends the animation for good.
    pub fn fit(&mut self, area: Rect) {
        if self.sign.is_none() {
            return;
        }
        match crate::ui::start_geom(&self.state, area) {
            Some(geom) => {
                if let Some(sign) = &mut self.sign {
                    sign.event(Event::Resize(geom));
                }
            }
            None => self.sign = None,
        }
    }

    /// The sign's part in an action: true when the sign took it.
    fn sign_takes(&mut self, action: &Action) -> bool {
        let Some(sign) = &mut self.sign else {
            return false;
        };
        let click = match action {
            Action::Click(at) | Action::DoubleClick(at) | Action::TripleClick(at) => Some(at),
            _ => None,
        };
        let space = matches!(
            action,
            Action::Key(chord) if chord.key == Key::Char(' ') && chord.mods == Mods::NONE
        );
        let skips = click.is_some() || space || matches!(action, Action::Confirm | Action::Cancel);
        if sign.state().starting() {
            // The start: these four only skip it. Other keys wait for
            // the picker; leaving always works.
            if skips {
                sign.event(Event::Skip);
                return true;
            }
            return !sign.picker_visible() && !matches!(action, Action::Quit);
        }
        if sign.arriving() && skips {
            // A repeat of the key that skipped: not a pick yet.
            return true;
        }
        if let Some(at) = click {
            if at.target == Some(HitTarget::Node(sign_node())) {
                sign.event(Event::Click {
                    x: at.column,
                    y: at.row,
                });
                return true;
            }
        }
        false
    }

    fn picker(&mut self) -> Option<&mut ProjectPicker> {
        match &mut self.state.overlay {
            Some(Overlay::Projects(p)) => Some(p),
            _ => None,
        }
    }

    /// Handles one action.
    pub fn handle(&mut self, action: &Action) -> Step {
        if self.sign_takes(action) {
            return Step::Stay;
        }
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
                if let Some(sign) = &mut self.sign {
                    // Everything calms down while the project opens.
                    sign.event(Event::Opened);
                }
                Step::Open(target)
            }
        }
    }

    /// The pick could not be opened: shown inline, the text kept.
    pub fn refused(&mut self, why: ProjectRefusal) {
        let label = self.pending.take().unwrap_or_default();
        tracing::info!(refusal = ?why, "startup project refused");
        if let Some(sign) = &mut self.sign {
            sign.event(Event::Refused);
        }
        let info = self.info.clone();
        if let Some(p) = self.picker() {
            p.refuse(Refusal { why, label });
            p.select_create(&info);
        }
    }
}

type Term = Terminal<ClampedBackend<SgrWriter<Stdout>>>;

/// Draws a frame; returns its hit map and, while a pick is being
/// opened, the frame itself (what the app fades out of).
fn draw(term: &mut Term, prompt: &mut Prompt) -> io::Result<(HitMap, Option<Buffer>)> {
    let size = term.size()?;
    prompt.fit(Rect::new(0, 0, size.width, size.height));
    let mut hits = HitMap::new();
    let done =
        term.draw(|f| hits = crate::ui::render_startup(&prompt.state, prompt.sign.as_ref(), f))?;
    let last = (prompt.pending.is_some() && prompt.sign.is_some()).then(|| done.buffer.clone());
    Ok((hits, last))
}

/// What the prompt hands on to the app.
pub struct Started {
    /// The opened project.
    pub session: Session,
    /// The terminal guard.
    pub guard: TerminalGuard,
    /// The prompt's last frame, when the sign was moving: the app's
    /// first frames fade out of it.
    pub outro: Option<Buffer>,
}

/// A seed nobody chose: different at every start.
fn fresh_seed() -> u64 {
    use std::hash::{BuildHasher as _, Hasher as _};
    std::collections::hash_map::RandomState::new()
        .build_hasher()
        .finish()
}

/// Shows the prompt for the data directory `data` and opens what the user
/// picks. `Ok(None)`: the user quit. The guard is handed on to the app.
pub async fn run(config: &Config, data: &Path) -> anyhow::Result<Option<Started>> {
    terminal::install_panic_hook();
    terminal::set_motion_tracking(config.settings.mouse.hover);
    let dir = data.to_path_buf();
    let seed = fresh_seed();
    // Off the UI thread: the project list, and which effect is next.
    let (info, under) = tokio::task::spawn_blocking(move || {
        let info = project::prompt_info(&dir);
        (info, sign::choose(Some(&dir.join(SIGN_STATE)), seed))
    })
    .await
    .unwrap_or_else(|_| (ProjectInfo::default(), sign::choose(None, seed)));
    let mut prompt = Prompt::new(config, info);
    let guard = tokio::task::block_in_place(TerminalGuard::new)
        .context("failed to initialise the terminal")?;
    crossterm::style::force_color_output(true);
    let mut term = Terminal::new(ClampedBackend::new(SgrWriter::new(io::stdout())))
        .context("failed to create the terminal backend")?;
    if motion(config, &prompt.state) {
        let size = term.size()?;
        prompt.animate(Rect::new(0, 0, size.width, size.height), under, seed);
    }
    let mut events = InputReader::spawn().context("failed to start reading terminal input")?;
    let mut clicks = ClickTracker::new(SystemClock, hit::click_config(&prompt.state.mouse));
    let mut signals = Signals::install()?;
    let mut opening: Option<tokio::task::JoinHandle<Result<Session, ProjectRefusal>>> = None;
    let chain = prompt.state.chain();
    let (mut hits, mut last) = draw(&mut term, &mut prompt)?;
    let mut stepped = Instant::now();
    // When the sign's next frame is due.
    let mut due = stepped;
    loop {
        let frame = prompt.sign.as_ref().map(|_| due);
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
                        // after the app's first frame. The app starts at
                        // once: the sign's way out is drawn over it.
                        terminal::release_backend(term);
                        return Ok(Some(Started { session, guard, outro: last }));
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
            () = async {
                match frame {
                    Some(at) => tokio::time::sleep_until(at.into()).await,
                    None => std::future::pending().await,
                }
            } => {}
        }
        let now = Instant::now();
        if let Some(sign) = &mut prompt.sign {
            sign.advance(now.duration_since(stepped));
        }
        stepped = now;
        (hits, last) = draw(&mut term, &mut prompt)?;
        if let Some(sign) = &prompt.sign {
            // A terminal that is slow to take a frame (a thin line) gets
            // fewer frames, so that input never waits behind drawing.
            let cost = now.elapsed();
            due = Instant::now() + sign.frame().max(cost * SLOW_FRAMES);
        }
    }
}

/// A frame that took this long to write waits this many times as long
/// before the next one.
const SLOW_FRAMES: u32 = 3;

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

pub mod sign;

#[cfg(test)]
mod tests;
