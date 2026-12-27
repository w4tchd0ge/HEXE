//! The stage: the real app on the example project, drawn on a
//! [`TestBackend`] and driven step by step.
//!
//! What runs is what `hexe --example` runs: the state [`app::start_state`]
//! builds from the default config, a real [`Engine`] with the demo shop on
//! loopback (it records the example session through its own proxy), and
//! every input through [`app::process_event`] (keymap / hit-test →
//! `Action` → state → render). The only stand-ins are the terminal (a
//! `TestBackend` of the scene's size) and the loop around it: this one
//! applies an event, the engine's notices and due timers, then draws, as
//! the event loop does.
//!
//! Time: the app's clock is the real clock plus an offset that only moves
//! forward. Pointer steps move it a second on (so two clicks are never a
//! double click, and a status-line button has always settled); `tick`
//! moves it by what the scene says, to expire a toast without waiting.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use crossterm::event::{Event, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::backend::TestBackend;
use ratatui::buffer::Buffer;
use ratatui::Terminal;
use tokio::sync::mpsc;
use unicode_width::UnicodeWidthStr;

use super::scene::{Step, Target, TuiScene};
use super::svg;
use crate::app::{self, AppState};
use crate::engine::notice::{self, EngineNotice};
use crate::engine::{self, Engine};
use crate::hit::{self, ClickTracker, Clock, HitMap};
use crate::keyscript;
use crate::project;
use crate::ui;

/// How long the example session may take to be recorded.
const READY: Duration = Duration::from_secs(60);

/// A shot is taken once the engine has been quiet this long.
const SETTLE: Duration = Duration::from_millis(250);

/// The longest a shot waits for the engine to go quiet.
const SETTLE_MAX: Duration = Duration::from_secs(5);

/// After each step the engine's answers are applied until it has been
/// quiet this long.
const STEP_QUIET: Duration = Duration::from_millis(40);

/// The longest a step waits for the engine to go quiet.
const STEP_MAX: Duration = Duration::from_secs(1);

/// How often a `wait_for` looks at the screen again.
const POLL: Duration = Duration::from_millis(50);

/// App time added before each pointer gesture (past the double-click
/// window and the status line's settle time).
const GESTURE_GAP_MS: u64 = 1_000;

/// The `config.toml` of a scene without tips: everything else default.
const NO_TIPS_CONFIG: &str = "[tutorial]\nmode = \"off\"\n";

/// The app's clock: the real one plus an offset the stage moves.
#[derive(Debug, Clone, Default)]
struct ShotClock(Arc<AtomicU64>);

impl ShotClock {
    fn offset(&self) -> Duration {
        Duration::from_millis(self.0.load(Ordering::Relaxed))
    }

    fn advance(&self, ms: u64) {
        self.0.fetch_add(ms, Ordering::Relaxed);
    }
}

impl Clock for ShotClock {
    fn now(&self) -> Instant {
        Instant::now() + self.offset()
    }
}

/// The app under the lights (see the module docs).
pub struct Stage {
    state: AppState,
    term: Terminal<TestBackend>,
    hits: HitMap,
    clock: ShotClock,
    clicks: ClickTracker<ShotClock>,
    engine: Option<Engine>,
    notices: mpsc::Receiver<EngineNotice>,
    session: Option<project::Session>,
    data_dir: PathBuf,
}

impl std::fmt::Debug for Stage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Stage").finish_non_exhaustive()
    }
}

/// Draws `state` on `term` and returns the frame's hit regions.
fn draw(term: &mut Terminal<TestBackend>, state: &AppState) -> std::io::Result<HitMap> {
    let mut hits = HitMap::new();
    match term.draw(|f| hits = ui::render(state, f)) {
        Ok(_) => Ok(hits),
        // The test backend cannot fail.
        Err(never) => match never {},
    }
}

impl Stage {
    /// Starts the app for `scene` on a fresh example project: a config
    /// directory with no keymap and no theme and at most
    /// [`NO_TIPS_CONFIG`] (so everything else is the default) and an
    /// empty data directory, both recreated here.
    /// Returns once the example session is recorded.
    pub async fn start(
        config_dir: &Path,
        data_dir: &Path,
        scene: &TuiScene,
    ) -> Result<Self, String> {
        for dir in [config_dir, data_dir] {
            if dir.exists() {
                std::fs::remove_dir_all(dir)
                    .map_err(|e| format!("cannot clear {}: {e}", dir.display()))?;
            }
            std::fs::create_dir_all(dir)
                .map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
        }
        if !scene.tips {
            // The one setting a scene changes: no live tip or first-visit
            // tour may cover a shot.
            let file = config_dir.join(crate::config::CONFIG_FILE);
            std::fs::write(&file, NO_TIPS_CONFIG)
                .map_err(|e| format!("cannot write {}: {e}", file.display()))?;
        }
        let config = crate::config::load_lenient(config_dir)
            .map_err(|e| format!("the default config does not load: {e}"))?;
        if let Some(e) = config.broken.first() {
            return Err(format!("the scene's config does not load: {e}"));
        }
        let session = project::open_example(data_dir)?;
        let start = app::SessionStart {
            paths: session.paths.clone(),
            info: session.info.clone(),
            // Never the first-run walkthrough or a first-start question.
            walkthrough: false,
            example: Some(app::ExampleStart {
                previous: None,
                tutorial: scene.tutorial,
                // The scenes name the twenty requests' rows.
                full: false,
            }),
            state_dir: Some(data_dir.to_path_buf()),
            ..app::SessionStart::default()
        };
        // Keys arrive as a kitty-protocol terminal reports them.
        let mut state = app::start_state(&config, &start, true);
        // A shot is the plain frame, never the middle of a fade.
        state.eyecandy.configure(false, false);
        // Copies stay inside the app: never the machine's clipboard.
        state.clipboard = crate::clipboard::Clipboard::default();
        // No terminal answered a graphics query: text only.
        state.set_graphics(None);
        let theme = &state.theme;
        if theme.depth() != crate::theme::Depth::TrueColor
            || theme.variant() != crate::theme::Variant::Dark
        {
            return Err(format!(
                "the theme is not the default dark truecolor one ({:?}, {:?})",
                theme.variant(),
                theme.depth()
            ));
        }
        let (w, h) = scene.size;
        let term = match Terminal::new(TestBackend::new(w, h)) {
            Ok(t) => t,
            Err(never) => match never {},
        };
        let clock = ShotClock::default();
        let clicks = ClickTracker::new(clock.clone(), hit::click_config(&state.mouse));
        let (notice_tx, notices) = notice::channel(notice::UI_CHANNEL_CAPACITY);
        let mut stage = Self {
            state,
            term,
            hits: HitMap::new(),
            clock,
            clicks,
            engine: None,
            notices,
            session: Some(session),
            data_dir: data_dir.to_path_buf(),
        };
        // The first frame is drawn before the engine is up, as in the app.
        stage.state.dirty = true;
        stage.redraw()?;
        let (options, passive) = app::start_engine_config(&config, &start);
        let engine = Engine::start_with(options, notice_tx, passive)
            .await
            .map_err(|e| format!("the engine did not start: {e}"))?;
        stage.state.attach_engine(engine.handle());
        stage.engine = Some(engine);
        stage.ready().await?;
        Ok(stage)
    }

    /// Waits until the scanner's checks are loaded and the example session
    /// is recorded, then until the engine is quiet.
    async fn ready(&mut self) -> Result<(), String> {
        let end = Instant::now() + READY;
        loop {
            self.pump(POLL, POLL).await?;
            let info = self.state.example.as_ref().and_then(|e| e.info.as_ref());
            if let Some(why) = info.and_then(|i| i.degraded.as_ref()) {
                return Err(format!("the example project is degraded: {why}"));
            }
            let seeded = info.is_some_and(|i| i.seeded.is_some());
            let checks = self
                .engine
                .as_ref()
                .is_some_and(|e| !e.handle().scanner_registry().is_empty());
            if seeded && checks {
                break;
            }
            if Instant::now() >= end {
                return Err(format!(
                    "the example session was not recorded within {} s; screen:\n{}",
                    READY.as_secs(),
                    self.screen()
                ));
            }
        }
        self.pump(SETTLE, SETTLE_MAX).await
    }

    /// Runs one step. A [`Step::Shot`] is the caller's: it is refused here.
    pub async fn step(&mut self, step: &Step) -> Result<(), String> {
        match step {
            Step::Keys(chords) => {
                for chord in chords {
                    self.event(keyscript::chord_event(chord))?;
                }
            }
            Step::Type(text) => {
                for ev in keyscript::text_events(text) {
                    self.event(ev)?;
                }
            }
            Step::Paste(text) => self.event(Event::Paste(text.clone()))?,
            Step::Click { at, count } => {
                let (x, y) = self.locate(at)?;
                self.clock.advance(GESTURE_GAP_MS);
                for _ in 0..*count {
                    self.mouse(MouseEventKind::Down(MouseButton::Left), x, y)?;
                    self.mouse(MouseEventKind::Up(MouseButton::Left), x, y)?;
                    self.clock.advance(1);
                }
            }
            Step::RightClick(at) => {
                let (x, y) = self.locate(at)?;
                self.clock.advance(GESTURE_GAP_MS);
                self.mouse(MouseEventKind::Down(MouseButton::Right), x, y)?;
                self.mouse(MouseEventKind::Up(MouseButton::Right), x, y)?;
            }
            Step::Hover(at) => {
                let (x, y) = self.locate(at)?;
                self.mouse(MouseEventKind::Moved, x, y)?;
            }
            Step::Wheel { at, by } => {
                let (x, y) = self.locate(at)?;
                let kind = if *by < 0 {
                    MouseEventKind::ScrollUp
                } else {
                    MouseEventKind::ScrollDown
                };
                for _ in 0..by.unsigned_abs() {
                    self.mouse(kind, x, y)?;
                }
            }
            Step::Drag { from, to } => {
                // Both ends are found on the screen as it is before the drag.
                let from = self.locate(from)?;
                let to = self.locate(to)?;
                self.clock.advance(GESTURE_GAP_MS);
                self.mouse(MouseEventKind::Down(MouseButton::Left), from.0, from.1)?;
                let (mut x, mut y) = from;
                while (x, y) != to {
                    if x != to.0 {
                        x = if to.0 > x { x + 1 } else { x - 1 };
                    } else {
                        y = if to.1 > y { y + 1 } else { y - 1 };
                    }
                    self.mouse(MouseEventKind::Drag(MouseButton::Left), x, y)?;
                }
                self.mouse(MouseEventKind::Up(MouseButton::Left), to.0, to.1)?;
            }
            Step::Resize(w, h) => {
                self.term.backend_mut().resize(*w, *h);
                self.event(Event::Resize(*w, *h))?;
            }
            Step::Wait(ms) => {
                let d = Duration::from_millis(*ms);
                return self.pump(d, d).await;
            }
            Step::WaitFor { text, timeout_ms } => {
                return self.wait_screen(text, true, *timeout_ms).await;
            }
            Step::WaitGone { text, timeout_ms } => {
                return self.wait_screen(text, false, *timeout_ms).await;
            }
            Step::Tick(ms) => {
                self.clock.advance(*ms);
                self.run_due();
                self.redraw()?;
            }
            Step::Shot(_) => return Err("a shot is not a step the stage runs".to_owned()),
        }
        self.pump(STEP_QUIET, STEP_MAX).await
    }

    /// Lets the engine go quiet, then returns the frame and the cell of
    /// the terminal cursor when it is shown.
    pub async fn shot(&mut self) -> Result<(Buffer, Option<(u16, u16)>), String> {
        self.pump(SETTLE, SETTLE_MAX).await?;
        let backend = self.term.backend();
        let cursor = backend.cursor_visible().then(|| {
            let p = backend.cursor_position();
            (p.x, p.y)
        });
        Ok((backend.buffer().clone(), cursor))
    }

    /// The colours `Color::Reset` stands for in the app's theme.
    pub fn defaults(&self) -> svg::Defaults {
        svg::Defaults::of(&self.state.theme)
    }

    /// The last frame as text.
    pub fn screen(&self) -> String {
        svg::plain_text(self.term.backend().buffer())
    }

    /// Shuts the engine down and deletes the example project.
    pub async fn finish(mut self) {
        self.state.before_exit();
        let writer = self.state.tutorial_finish();
        if let Some(engine) = self.engine.take() {
            engine.shutdown(engine::SHUTDOWN_BOUND).await;
        }
        if let Some(t) = writer {
            let join = tokio::task::spawn_blocking(move || t.join());
            let _ = tokio::time::timeout(Duration::from_secs(2), join).await;
        }
        if let Some(session) = self.session.take() {
            project::discard_if_temporary(session, Some(&self.data_dir));
        }
    }

    // ---- plumbing --------------------------------------------------------

    /// The cell a target names on the current screen.
    fn locate(&self, target: &Target) -> Result<(u16, u16), String> {
        let area = self.term.backend().buffer().area;
        match target {
            Target::Cell(x, y) => {
                if *x < area.width && *y < area.height {
                    Ok((*x, *y))
                } else {
                    Err(format!(
                        "the cell [{x}, {y}] is outside the {}x{} screen",
                        area.width, area.height
                    ))
                }
            }
            Target::Text { text, nth, dx, dy } => {
                let screen = self.screen();
                let found = screen
                    .lines()
                    .enumerate()
                    .flat_map(|(y, line)| {
                        line.match_indices(text.as_str()).map(move |(byte, _)| {
                            let x = UnicodeWidthStr::width(line.get(..byte).unwrap_or(""));
                            (x, y)
                        })
                    })
                    .nth(nth.saturating_sub(1));
                let Some((x, y)) = found else {
                    return Err(format!(
                        "the text {text:?} (occurrence {nth}) is not on screen:\n{screen}"
                    ));
                };
                let cell = |at: usize, by: i32, side: u16| {
                    i64::try_from(at)
                        .ok()
                        .map(|v| v + i64::from(by))
                        .and_then(|v| u16::try_from(v).ok())
                        .filter(|v| *v < side)
                };
                match (cell(x, *dx, area.width), cell(y, *dy, area.height)) {
                    (Some(x), Some(y)) => Ok((x, y)),
                    _ => Err(format!(
                        "{text:?} moved by ({dx}, {dy}) is outside the {}x{} screen",
                        area.width, area.height
                    )),
                }
            }
        }
    }

    fn mouse(&mut self, kind: MouseEventKind, x: u16, y: u16) -> Result<(), String> {
        self.event(Event::Mouse(MouseEvent {
            kind,
            column: x,
            row: y,
            modifiers: KeyModifiers::NONE,
        }))
    }

    /// One terminal event through the app's input path, then a frame.
    fn event(&mut self, event: Event) -> Result<(), String> {
        self.state.clock = Some(self.clock.now());
        let term = &mut self.term;
        app::process_event(
            &mut self.state,
            event,
            &mut self.hits,
            &mut self.clicks,
            &mut |s| draw(term, s),
        )
        .map_err(|e| format!("the event was not handled: {e}"))?;
        self.after()
    }

    /// What the loop does after a wake-up: an external editor is never
    /// started here, a quit ends the scene, a dirty state is drawn.
    fn after(&mut self) -> Result<(), String> {
        if self.state.take_external().is_some() {
            return Err("the step opened an external editor, which a scene cannot run".to_owned());
        }
        if self.state.should_quit {
            return Err("the step quit the app".to_owned());
        }
        self.redraw()
    }

    fn redraw(&mut self) -> Result<(), String> {
        if !self.state.dirty {
            return Ok(());
        }
        let term = &mut self.term;
        self.hits = app::draw_settled(&mut self.state, &mut |s| draw(term, s))
            .map_err(|e| format!("the frame was not drawn: {e}"))?;
        Ok(())
    }

    /// Runs the timers due at the app's time (toast expiry, tool timers).
    fn run_due(&mut self) {
        let now = self.clock.now();
        self.state.clock = Some(now);
        // A timer may re-arm at once: bounded.
        for _ in 0..16 {
            match self.state.next_deadline() {
                Some(d) if d <= now => self.state.tick(now),
                _ => break,
            }
        }
    }

    /// Applies the engine's notices and due timers, drawing after each,
    /// until no notice has come for `quiet` (at most `max`).
    async fn pump(&mut self, quiet: Duration, max: Duration) -> Result<(), String> {
        let end = Instant::now() + max;
        let mut quiet_until = Instant::now() + quiet;
        loop {
            self.run_due();
            self.after()?;
            let now = Instant::now();
            let until = end.min(quiet_until);
            if now >= until {
                return Ok(());
            }
            // The next timer, in real time; never a busy loop.
            let timer = self
                .state
                .next_deadline()
                .and_then(|d| d.checked_sub(self.clock.offset()))
                .map_or(until, |d| d.max(now + Duration::from_millis(5)))
                .min(until);
            tokio::select! {
                n = self.notices.recv() => match n {
                    Some(n) => {
                        self.state.clock = Some(self.clock.now());
                        app::apply_notices(&mut self.state, n, &mut self.notices);
                        quiet_until = Instant::now() + quiet;
                    }
                    None => return Err("the engine stopped".to_owned()),
                },
                () = tokio::time::sleep_until(timer.into()) => {}
            }
        }
    }

    /// Waits until `text` is (`present`) or is no longer on screen.
    async fn wait_screen(
        &mut self,
        text: &str,
        present: bool,
        timeout_ms: u64,
    ) -> Result<(), String> {
        let end = Instant::now() + Duration::from_millis(timeout_ms);
        loop {
            self.pump(POLL, POLL).await?;
            if self.screen().contains(text) == present {
                return Ok(());
            }
            if Instant::now() >= end {
                let what = if present {
                    "did not appear"
                } else {
                    "did not go away"
                };
                return Err(format!(
                    "{text:?} {what} within {timeout_ms} ms; screen:\n{}",
                    self.screen()
                ));
            }
        }
    }
}
