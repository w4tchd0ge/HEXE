//! [`App`]: the whole UI driven through the real input path on a
//! [`TestBackend`].
//!
//! Every input goes through [`crate::app::process_event`], the function the
//! event loop calls: keymap / hit-test → [`Action`] → [`AppState::apply`],
//! including the redraw-before-mouse rule. After each step the driver
//! delivers due [`FakeEngine`] notices through the real notice channel and
//! [`crate::app::apply_notices`], then draws if state is dirty, as the
//! loop does after a batch. Time is a [`FakeClock`] shared by the click
//! tracker, the app's input clock ([`AppState::clock`], dialog grace)
//! and [`App::tick`]; it only moves when a test moves it (clicks
//! advance it past the double-click window so separate gestures never
//! merge).
//!
//! Fidelity limits: every event is its own batch (the loop coalesces up to
//! 64), so the redraw-before-mouse path never has a dirty state to draw;
//! batching and wheel coalescing are tested against `process_event`
//! directly in `app.rs`. Key chords arrive as a kitty-protocol terminal
//! reports them (see [`keys`]). Scripted engine notices bypass any engine
//! handle, so tools that query the engine see none (see [`super::engine`]).

use std::io;
use std::time::Instant;

use crossterm::event::{Event, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::backend::TestBackend;
use ratatui::buffer::Buffer;
use ratatui::Terminal;
use tokio::sync::mpsc;

use super::engine::{FakeEngine, RealEngine};
use super::keys;
use super::style;
use crate::action::Action;
use crate::app::{self, AppState};
use crate::engine::notice::{self, EngineNotice, NoticeTx};
use crate::hit::tests::FakeClock;
use crate::hit::{self, ClickTracker, HitMap, HitTarget};
use crate::keymap::{Context, KeyChord, Keymap};
use crate::tools::{AppRequest, ToolId, ToolView};
use crate::ui;

/// Default terminal size: the 120x40 snapshot size.
pub const DEFAULT_SIZE: (u16, u16) = (120, 40);

/// Milliseconds the clock moves after each mouse gesture, past any
/// double-click window.
const GESTURE_GAP_MS: u64 = 1_000;

/// Most extra draws [`App::settle`] makes while layout feedback keeps state
/// dirty.
const SETTLE_DRAWS: usize = 4;

/// Most rounds of scripted replies triggering further replies in one step.
const REPLY_ROUNDS: usize = 8;

/// The UI under test (see the module docs).
pub struct App {
    /// Application state; read and adjust freely between steps.
    pub state: AppState,
    /// Scripted engine notices.
    pub engine: FakeEngine,
    term: Terminal<TestBackend>,
    hits: HitMap,
    clock: FakeClock,
    clicks: ClickTracker<FakeClock>,
    notice_tx: NoticeTx,
    notice_rx: mpsc::Receiver<EngineNotice>,
    /// Frames drawn so far (every draw, including redraw-before-mouse).
    draws: usize,
    /// Actions dispatched from keys, in order.
    actions: Vec<Action>,
}

impl std::fmt::Debug for App {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("App")
            .field("size", &self.size())
            .field("draws", &self.draws)
            .field("actions", &self.actions)
            .finish_non_exhaustive()
    }
}

impl Default for App {
    fn default() -> Self {
        Self::new()
    }
}

impl App {
    /// Default keymap and settings at [`DEFAULT_SIZE`], first frame drawn.
    pub fn new() -> Self {
        Self::sized(DEFAULT_SIZE.0, DEFAULT_SIZE.1)
    }

    /// Default keymap and settings at `w`x`h`, drawn with the lens shell,
    /// the app's only shell.
    pub fn sized(w: u16, h: u16) -> Self {
        let keymap = match Keymap::defaults() {
            Ok(k) => k,
            Err(e) => panic!("default keymap: {e}"),
        };
        let mut state = AppState::new(keymap);
        let shell = crate::shell::Shell::Lens;
        state.theme_inputs.shell = shell;
        state.theme = std::mem::take(&mut state.theme).with_shell(shell);
        Self::with_state(state, w, h)
    }

    /// `state` at `w`x`h` (e.g. [`AppState::from_config`], or with a tool
    /// swapped in), first frame drawn.
    pub fn with_state(state: AppState, w: u16, h: u16) -> Self {
        let clock = FakeClock::new();
        let clicks = ClickTracker::new(clock.clone(), hit::click_config(&state.mouse));
        let term = match Terminal::new(TestBackend::new(w, h)) {
            Ok(t) => t,
            Err(e) => panic!("test terminal: {e}"),
        };
        let (notice_tx, notice_rx) = notice::channel(notice::UI_CHANNEL_CAPACITY);
        let mut app = Self {
            state,
            engine: FakeEngine::new(),
            term,
            hits: HitMap::new(),
            clock,
            clicks,
            notice_tx,
            notice_rx,
            draws: 0,
            actions: Vec::new(),
        };
        app.draw();
        app
    }

    /// Switches to the lens shell (as `[ui] shell = "lens"` would, U1) and
    /// redraws.
    pub fn lens(&mut self) -> &mut Self {
        let shell = crate::shell::Shell::Lens;
        self.state.theme_inputs.shell = shell;
        self.state.theme = std::mem::take(&mut self.state.theme).with_shell(shell);
        self.draw();
        self.settle()
    }

    /// Draws plain glyphs (as `[ui] glyphs = "plain"` would, U3) and
    /// redraws.
    pub fn plain_glyphs(&mut self) -> &mut Self {
        let g = crate::shell::glyphs::GlyphSetting::Plain;
        self.state.theme_inputs.glyphs = g;
        self.state.theme =
            std::mem::take(&mut self.state.theme).with_glyphs(crate::shell::glyphs::Glyphs::Plain);
        self.draw();
        self.settle()
    }

    // ---- input ----------------------------------------------------------

    /// Presses each chord of a key script (`"ctrl+t j j enter"`, keymap
    /// syntax; see [`keys`]).
    pub fn keys(&mut self, script: &str) -> &mut Self {
        for chord in keys::parse_script(script) {
            self.key(chord);
        }
        self
    }

    /// Presses one chord.
    pub fn key(&mut self, chord: KeyChord) -> &mut Self {
        let event = keys::chord_event(&chord);
        let action = match &event {
            Event::Key(k) => crate::input::key_action(
                k,
                &self.state.keymap,
                &self.state.chain(),
                self.state.capturing_keys(),
            ),
            _ => None,
        };
        self.event_as(event, action);
        self
    }

    /// Delivers a raw crossterm event (a key the chord syntax cannot
    /// write, such as a bare modifier), as the terminal would.
    pub fn raw_event(&mut self, event: Event) -> &mut Self {
        self.event_as(event, None);
        self
    }

    /// Types `text` character by character (no keymap syntax; `\n` is
    /// Enter). Each character still goes through the keymap, as typing
    /// does.
    pub fn type_text(&mut self, text: &str) -> &mut Self {
        for ev in keys::text_events(text) {
            let action = match &ev {
                Event::Key(k) => KeyChord::from_key_event(k).map(|c| {
                    self.state
                        .keymap
                        .lookup(&self.state.chain(), &c)
                        .cloned()
                        .unwrap_or(Action::Key(c))
                }),
                _ => None,
            };
            self.event_as(ev, action);
        }
        self
    }

    /// A left click (press + release) at column `x`, row `y`.
    pub fn click(&mut self, x: u16, y: u16) -> &mut Self {
        self.mouse(MouseEventKind::Down(MouseButton::Left), x, y);
        self.mouse(MouseEventKind::Up(MouseButton::Left), x, y);
        self.clock.advance(GESTURE_GAP_MS);
        self
    }

    /// A double click at `x`,`y`.
    pub fn dbl(&mut self, x: u16, y: u16) -> &mut Self {
        for _ in 0..2 {
            self.mouse(MouseEventKind::Down(MouseButton::Left), x, y);
            self.mouse(MouseEventKind::Up(MouseButton::Left), x, y);
            self.clock.advance(1);
        }
        self.clock.advance(GESTURE_GAP_MS);
        self
    }

    /// A right click at `x`,`y`.
    pub fn right_click(&mut self, x: u16, y: u16) -> &mut Self {
        self.mouse(MouseEventKind::Down(MouseButton::Right), x, y);
        self.mouse(MouseEventKind::Up(MouseButton::Right), x, y);
        self.clock.advance(GESTURE_GAP_MS);
        self
    }

    /// Only the left button going down (for release-only buttons).
    pub fn press(&mut self, x: u16, y: u16) -> &mut Self {
        self.mouse(MouseEventKind::Down(MouseButton::Left), x, y)
    }

    /// Only the left button coming up.
    pub fn release(&mut self, x: u16, y: u16) -> &mut Self {
        self.mouse(MouseEventKind::Up(MouseButton::Left), x, y);
        self.clock.advance(GESTURE_GAP_MS);
        self
    }

    /// A left-button drag from `from` to `to`, one drag event per cell
    /// along the row, then down the column, then the release.
    pub fn drag(&mut self, from: (u16, u16), to: (u16, u16)) -> &mut Self {
        self.mouse(MouseEventKind::Down(MouseButton::Left), from.0, from.1);
        let (mut x, mut y) = from;
        while (x, y) != to {
            if x != to.0 {
                x = if to.0 > x { x + 1 } else { x - 1 };
            } else {
                y = if to.1 > y { y + 1 } else { y - 1 };
            }
            self.mouse(MouseEventKind::Drag(MouseButton::Left), x, y);
        }
        self.mouse(MouseEventKind::Up(MouseButton::Left), to.0, to.1);
        self.clock.advance(GESTURE_GAP_MS);
        self
    }

    /// E6: a drag from `from` to `to` through the real hit map, then
    /// `ctrl+c`; what landed on hexe's own clipboard (`None`: nothing was
    /// copied). The clipboard is emptied first, so an older copy never
    /// passes for this one.
    pub fn drag_copy(&mut self, from: (u16, u16), to: (u16, u16)) -> Option<String> {
        self.state.clipboard = crate::clipboard::Clipboard::default();
        self.drag(from, to);
        self.keys("ctrl+c");
        self.state.clipboard.internal().map(str::to_owned)
    }

    /// E6: a left press at `from`, then `n` drag events at `to` (each one
    /// past a pane edge scrolls a row), then the release there.
    pub fn drag_repeat(&mut self, from: (u16, u16), to: (u16, u16), n: usize) -> &mut Self {
        self.mouse(MouseEventKind::Down(MouseButton::Left), from.0, from.1);
        for _ in 0..n {
            self.mouse(MouseEventKind::Drag(MouseButton::Left), to.0, to.1);
        }
        self.mouse(MouseEventKind::Up(MouseButton::Left), to.0, to.1);
        self.clock.advance(GESTURE_GAP_MS);
        self
    }

    /// A triple click at `x`,`y`.
    pub fn triple(&mut self, x: u16, y: u16) -> &mut Self {
        for _ in 0..3 {
            self.mouse(MouseEventKind::Down(MouseButton::Left), x, y);
            self.mouse(MouseEventKind::Up(MouseButton::Left), x, y);
            self.clock.advance(1);
        }
        self.clock.advance(GESTURE_GAP_MS);
        self
    }

    /// `notches` wheel events at `x`,`y`: positive scrolls down, negative up.
    pub fn wheel(&mut self, x: u16, y: u16, notches: i32) -> &mut Self {
        let kind = if notches < 0 {
            MouseEventKind::ScrollUp
        } else {
            MouseEventKind::ScrollDown
        };
        for _ in 0..notches.unsigned_abs() {
            self.mouse(kind, x, y);
        }
        self
    }

    /// Pointer motion to `x`,`y` (no button).
    pub fn hover(&mut self, x: u16, y: u16) -> &mut Self {
        self.mouse(MouseEventKind::Moved, x, y)
    }

    /// A bracketed paste.
    pub fn paste(&mut self, text: &str) -> &mut Self {
        self.event(Event::Paste(text.to_owned()))
    }

    /// Resizes the terminal to `w`x`h` and delivers the resize event.
    pub fn resize(&mut self, w: u16, h: u16) -> &mut Self {
        self.term.backend_mut().resize(w, h);
        self.event(Event::Resize(w, h))
    }

    /// Terminal focus gained (`true`) or lost.
    pub fn focus(&mut self, gained: bool) -> &mut Self {
        self.event(if gained {
            Event::FocusGained
        } else {
            Event::FocusLost
        })
    }

    /// Moves the clock `ms` forward and runs what fell due (toast expiry,
    /// tool timers), as the loop's deadline timer does.
    ///
    /// Toasts are stamped with the real `Instant::now()`, which the fake
    /// clock starts at, so a toast expires after `tick(duration + ε)`
    /// unless the test itself ran for longer than ε.
    pub fn tick(&mut self, ms: u64) -> &mut Self {
        self.clock.advance(ms);
        self.sync_clock();
        let now = self.now();
        // Timers may re-arm at once; bound the catch-up.
        for _ in 0..16 {
            match self.state.next_deadline() {
                Some(d) if d <= now => self.state.tick(now),
                _ => break,
            }
        }
        self.after_step(None);
        self
    }

    /// The driver's current time.
    pub fn now(&self) -> Instant {
        use crate::hit::Clock;
        self.clock.now()
    }

    /// Keeps the app's input clock (dialog grace) on the fake clock.
    fn sync_clock(&mut self) {
        self.state.clock = Some(self.now());
    }

    /// Delivers `notice` through the notice channel now.
    pub fn notice(&mut self, notice: EngineNotice) -> &mut Self {
        self.engine.push(notice);
        self.after_step(None);
        self
    }

    /// Runs an app request (send-to-tool, toast, overlay) as if a tool had
    /// asked for it.
    pub fn request(&mut self, request: AppRequest) -> &mut Self {
        self.sync_clock();
        self.state.run_requests_for_test(vec![request]);
        self.after_step(None);
        self
    }

    /// Replaces the tool with `tool`'s id (e.g. a preloaded Recast).
    pub fn install(&mut self, tool: Box<dyn ToolView>) -> &mut Self {
        // A plugin tab answers `id()` with Extensions: it must not take a
        // built-in's slot.
        assert!(
            tool.plugin_spec().is_none(),
            "install() replaces a built-in tool; register a plugin tab instead"
        );
        let i = tool.id().index();
        if let Some(slot) = self.state.tools.get_mut(i) {
            *slot = tool;
        }
        self.state.dirty = true;
        self.after_step(None);
        self
    }

    /// Applies an action directly, skipping the keymap and hit-test (for
    /// actions with no default binding). Prefer [`App::keys`].
    pub fn act(&mut self, action: Action) -> &mut Self {
        self.sync_clock();
        self.state.apply(action.clone());
        self.after_step(Some(action));
        self
    }

    /// Draws again while layout feedback leaves state dirty (at most a few
    /// frames). The loop would draw these on the next wake-up.
    pub fn settle(&mut self) -> &mut Self {
        for _ in 0..SETTLE_DRAWS {
            if !self.state.dirty {
                break;
            }
            self.draw();
        }
        self
    }

    // ---- real engine ----------------------------------------------------

    /// Attaches a running engine's handle, as the loop does once
    /// `Engine::start` finished.
    pub fn attach(&mut self, rig: &RealEngine) -> &mut Self {
        self.state.attach_engine(rig.engine.handle());
        self.after_step(None);
        self
    }

    /// Applies the rig's notices until none arrives for `quiet` (longer on a
    /// busy machine, [`super::engine::Quiet`]), drawing after each batch.
    /// A test that knows what must come waits for that instead
    /// ([`Self::wait_for_screen`]).
    pub async fn pump(&mut self, rig: &mut RealEngine, quiet: std::time::Duration) -> &mut Self {
        let quiet = super::engine::Quiet::new(quiet);
        while let Some(n) = quiet.next(&mut rig.rx).await {
            rig.seen.push(n.clone());
            self.sync_clock();
            app::apply_notices(&mut self.state, n, &mut rig.rx);
            self.redraw_if_dirty();
        }
        self
    }

    /// Applies the rig's notices until the screen contains `text`; panics
    /// with the screen after [`super::engine::WAIT`].
    pub async fn wait_for_screen(&mut self, rig: &mut RealEngine, text: &str) -> &mut Self {
        self.wait_for_screen_within(rig, text, super::engine::WAIT)
            .await
    }

    /// [`Self::wait_for_screen`] with its own deadline, for work whose
    /// duration scales with machine load (megabytes through a debug build).
    pub async fn wait_for_screen_within(
        &mut self,
        rig: &mut RealEngine,
        text: &str,
        within: std::time::Duration,
    ) -> &mut Self {
        let deadline = tokio::time::Instant::now() + within;
        while !self.screen().contains(text) {
            match tokio::time::timeout_at(deadline, rig.rx.recv()).await {
                Ok(Some(n)) => {
                    rig.seen.push(n.clone());
                    self.sync_clock();
                    app::apply_notices(&mut self.state, n, &mut rig.rx);
                    self.redraw_if_dirty();
                    self.settle();
                }
                Ok(None) => panic!("notice channel closed waiting for {text:?}"),
                Err(_) => panic!("{text:?} never appeared; screen:\n{}", self.screen()),
            }
        }
        self
    }

    // ---- output ---------------------------------------------------------

    /// The last frame as text, one line per row (trailing spaces kept).
    pub fn screen(&self) -> String {
        style::plain_text(self.buffer())
    }

    /// The last frame's buffer.
    pub fn buffer(&self) -> &Buffer {
        self.term.backend().buffer()
    }

    /// The current state rendered with [`style::trace_theme`], as text plus
    /// the theme token of every cell run (see [`style`]). Draws on a
    /// scratch terminal: the driver's frame and hit map are untouched.
    pub fn styled(&mut self) -> String {
        self.styled_with(style::trace_theme())
    }

    /// [`Self::styled`] with the state styles of `depth` (A6: reverse
    /// video in 16 colours and no-colour mode).
    pub fn styled_at(&mut self, depth: crate::theme::Depth) -> String {
        self.styled_with(style::trace_theme_at(depth))
    }

    /// The current state rendered with `theme` as text plus style runs.
    /// With a real theme only colours that match the tracer get token
    /// names; no-colour mode (all `default`) shows just the modifiers.
    pub fn styled_with(&mut self, theme: crate::theme::Theme) -> String {
        let (w, h) = self.size();
        // The shell is not a colour: the trace keeps the state's (U1).
        let mut theme = theme
            .with_shell(self.state.theme.shell)
            .with_glyphs(self.state.theme.glyphs);
        // Nor are these two (K5, K6): the trace keeps the state's.
        theme.dim_unfocused = self.state.theme.dim_unfocused;
        theme.menu_icons = self.state.theme.menu_icons;
        let theme = std::mem::replace(&mut self.state.theme, theme);
        let mut term = match Terminal::new(TestBackend::new(w, h)) {
            Ok(t) => t,
            Err(e) => panic!("test terminal: {e}"),
        };
        let state = &self.state;
        let drawn = term.draw(|f| {
            let _ = ui::render(state, f);
        });
        self.state.theme = theme;
        if let Err(e) = drawn {
            panic!("draw: {e}");
        }
        style::styled_text(term.backend().buffer())
    }

    /// Terminal size.
    pub fn size(&self) -> (u16, u16) {
        let a = self.buffer().area;
        (a.width, a.height)
    }

    /// Where the last frame put the terminal cursor (the test backend keeps
    /// the position while the cursor is hidden: compare with what you
    /// expect).
    pub fn cursor(&mut self) -> Option<(u16, u16)> {
        self.term.get_cursor_position().ok().map(|p| (p.x, p.y))
    }

    /// Row `y` of a screen whose top bar is one row high, on this screen:
    /// further down by the rows the bar's panel has more. Tests that name a
    /// row near the top count from it (0 the bar, 1 the context line).
    pub fn below_bar<T: std::ops::Add<Output = T> + From<u8>>(&self, y: T) -> T {
        let more = self.state.context_row().saturating_sub(1);
        y + T::from(u8::try_from(more).unwrap_or(0))
    }

    /// Collapses the left panel, for a test of a view that wants the
    /// terminal's cells for itself.
    pub fn no_panel(&mut self) -> &mut Self {
        self.state.rail.hidden = true;
        self.state.dirty = true;
        self.settle()
    }

    /// The left panel's rows, runs of blanks inside a row drawn as two
    /// (`▸ Recast  2`), so a test reads the same at every width.
    pub fn panel_rows(&self) -> Vec<String> {
        let panel = usize::from(self.state.rail.area.map_or(0, |r| r.width));
        let squeeze = |row: String| {
            let mut out = String::new();
            let mut blanks = 0;
            for c in row.trim_end().chars() {
                blanks = if c == ' ' { blanks + 1 } else { 0 };
                if blanks <= 2 {
                    out.push(c);
                }
            }
            out
        };
        self.screen()
            .lines()
            // Not the status line under the panel.
            .take(usize::from(self.size().1.saturating_sub(1)))
            .map(|l| squeeze(l.chars().take(panel).collect()))
            .collect()
    }

    /// The last frame's hit regions.
    pub fn hits(&self) -> &HitMap {
        &self.hits
    }

    /// Frames drawn so far.
    pub fn draws(&self) -> usize {
        self.draws
    }

    /// Actions dispatched from keys so far.
    pub fn actions(&self) -> &[Action] {
        &self.actions
    }

    /// The focus chain the next key is looked up in.
    pub fn chain(&self) -> Vec<Context> {
        self.state.chain()
    }

    /// How many toasts were shown so far.
    pub fn toasts_shown(&self) -> usize {
        self.state.toasts_shown
    }

    /// The toast text, or empty.
    pub fn toast(&self) -> String {
        self.state
            .toast
            .as_ref()
            .map(|t| t.text.clone())
            .unwrap_or_default()
    }

    /// The active built-in tool. Panics while a plugin tab (or no tab) is
    /// active: it is no built-in, and calling it Proxy would hide that
    /// ([`Driver::active_tab`] names any tab).
    pub fn active(&self) -> ToolId {
        match self.state.active_builtin() {
            Some(tool) => tool,
            None => panic!(
                "the active tab {:?} is not a built-in tool",
                self.state.active
            ),
        }
    }

    /// The active tab's slot, built-in or plugin.
    pub fn active_tab(&self) -> crate::tools::tab::TabId {
        self.state.active
    }

    /// A cell inside the first hit region whose target satisfies `want`
    /// (row-major scan); panics if there is none.
    pub fn find(&self, want: impl Fn(&HitTarget) -> bool) -> (u16, u16) {
        let (w, h) = self.size();
        for y in 0..h {
            for x in 0..w {
                if self.hits.hit(x, y).is_some_and(&want) {
                    return (x, y);
                }
            }
        }
        panic!("no such hit target on screen:\n{}", self.screen());
    }

    /// The first cell where `text` starts on screen; panics if absent.
    pub fn find_text(&self, text: &str) -> (u16, u16) {
        for (y, line) in self.screen().lines().enumerate() {
            if let Some(byte) = line.find(text) {
                let x = unicode_width::UnicodeWidthStr::width(line.get(..byte).unwrap_or(""));
                return (
                    u16::try_from(x).unwrap_or(u16::MAX),
                    u16::try_from(y).unwrap_or(u16::MAX),
                );
            }
        }
        panic!("{text:?} not on screen:\n{}", self.screen());
    }

    /// The first cell where `text` starts on screen inside pane `pane` of
    /// the active tool (the hit target at that cell is the pane); panics
    /// if absent.
    pub fn find_text_in(&self, text: &str, pane: usize) -> (u16, u16) {
        let tool = self.state.active;
        for (y, line) in self.screen().lines().enumerate() {
            let y = u16::try_from(y).unwrap_or(u16::MAX);
            for (byte, _) in line.match_indices(text) {
                let x = unicode_width::UnicodeWidthStr::width(line.get(..byte).unwrap_or(""));
                let x = u16::try_from(x).unwrap_or(u16::MAX);
                if self.hits.hit(x, y) == Some(&HitTarget::Pane { tool, pane }) {
                    return (x, y);
                }
            }
        }
        panic!("{text:?} not in pane {pane}:\n{}", self.screen());
    }

    /// A cell two in from the top-left corner of pane `pane` of the active
    /// tool (inside the border).
    pub fn pane(&self, pane: usize) -> (u16, u16) {
        let tool = self.state.active;
        let first = self.find(|t| *t == HitTarget::Pane { tool, pane });
        (first.0 + 2, first.1 + 2)
    }

    // ---- plumbing -------------------------------------------------------

    fn mouse(&mut self, kind: MouseEventKind, x: u16, y: u16) -> &mut Self {
        self.event(Event::Mouse(MouseEvent {
            kind,
            column: x,
            row: y,
            modifiers: KeyModifiers::NONE,
        }))
    }

    /// Delivers a raw terminal event.
    pub fn event(&mut self, event: Event) -> &mut Self {
        self.event_as(event, None);
        self
    }

    fn event_as(&mut self, event: Event, action: Option<Action>) {
        self.sync_clock();
        let term = &mut self.term;
        let draws = &mut self.draws;
        let mut draw = |s: &AppState| -> io::Result<HitMap> {
            *draws += 1;
            let mut hits = HitMap::new();
            match term.draw(|f| hits = ui::render(s, f)) {
                Ok(_) => Ok(hits),
                Err(never) => match never {},
            }
        };
        if let Err(e) = app::process_event(
            &mut self.state,
            event,
            &mut self.hits,
            &mut self.clicks,
            &mut draw,
        ) {
            panic!("process_event: {e}");
        }
        if let Some(a) = &action {
            self.actions.push(a.clone());
        }
        self.after_step(action);
    }

    /// Delivers due scripted notices, then draws if dirty. Replies can make
    /// `when` conditions true, so this repeats (a bounded number of rounds)
    /// until nothing more is due.
    fn after_step(&mut self, action: Option<Action>) {
        self.sync_clock();
        let mut action = action;
        for _ in 0..REPLY_ROUNDS {
            let due = self.engine.due(action.take().as_ref(), &self.state);
            if due.is_empty() {
                break;
            }
            for n in due {
                if !self.notice_tx.offer(n) {
                    panic!("fake engine overflowed the notice channel");
                }
            }
            // A batch is capped; deliver the rest as the loop would.
            while let Ok(n) = self.notice_rx.try_recv() {
                app::apply_notices(&mut self.state, n, &mut self.notice_rx);
            }
        }
        self.redraw_if_dirty();
    }

    fn redraw_if_dirty(&mut self) {
        if !self.state.dirty {
            return;
        }
        // As the loop draws (QA-2302): again at once while the frame's own
        // layout feedback left the state dirty.
        let Self {
            term, state, draws, ..
        } = self;
        let drawn = app::draw_settled(state, &mut |s| {
            let mut hits = HitMap::new();
            if let Err(e) = term.draw(|f| hits = ui::render(s, f)) {
                panic!("draw: {e}");
            }
            *draws += 1;
            Ok(hits)
        });
        match drawn {
            Ok(hits) => self.hits = hits,
            Err(e) => panic!("draw: {e}"),
        }
    }

    fn draw(&mut self) {
        self.state.eyecandy_before_draw();
        let mut hits = HitMap::new();
        let state = &self.state;
        if let Err(e) = self.term.draw(|f| hits = ui::render(state, f)) {
            panic!("draw: {e}");
        }
        self.draws += 1;
        self.state.drawn(&hits);
        self.hits = hits;
    }
}
