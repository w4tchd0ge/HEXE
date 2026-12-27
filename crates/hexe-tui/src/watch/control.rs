//! Full control (`--fully-controlled`): the requests that act, on the tree
//! watch's socket. A socket thread queues a [`Request`]; the event loop runs
//! it on the UI thread ([`AppState::control_run`]) and answers after the
//! next drawn frame, so what a client reads next shows what it did.
//!
//! Everything the person at the keyboard can do, an agent can do here: any
//! action a node offers (not only [`crate::a11y::allow`]'s table), keys,
//! text, clicks, so confirms and consents too. Keys and clicks take
//! [`crate::app::process_event`], actions [`AppState::apply`]: the same
//! checks in the engine as for the person, no more and no less.
//!
//! Only on this socket (0600, same uid by `SO_PEERCRED`), never on the
//! Apprentice's TCP port, which any local process can open.

use std::io;
use std::sync::mpsc::SyncSender;

use crossterm::event::{Event, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use hexe_core::tree::NodeId;
use ratatui::backend::TestBackend;
use ratatui::Terminal;
use serde::Deserialize;

use crate::app::{process_event, AppState};
use crate::hit::{ClickTracker, Clock, HitMap};

/// Requests waiting for the UI thread at most.
pub const MAX_PENDING: usize = 16;

/// What a client asks for.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(tag = "req", rename_all = "snake_case", deny_unknown_fields)]
pub enum Input {
    /// Run `action` on `node` (its id, 16 hex digits).
    Act {
        /// The node's id.
        node: String,
        /// The action's name, as the node lists it.
        action: String,
    },
    /// Press keys, in the keymap's syntax (`ctrl+t j enter`).
    Key {
        /// The chords, separated by spaces.
        keys: String,
    },
    /// Type text (a newline is Enter).
    Type {
        /// The text.
        text: String,
    },
    /// Click a cell (0-based, as `screen` shows them).
    Click {
        /// The column.
        x: u16,
        /// The row.
        y: u16,
        /// The right button.
        #[serde(default)]
        right: bool,
    },
    /// The screen as text (dialogs and menus are not tree nodes yet).
    Screen {},
}

/// The requests of [`Input`], by name.
pub const NAMES: &[&str] = &["act", "key", "type", "click", "screen"];

/// The answer: the screen's text for `screen`, else nothing to add.
pub type Answer = Result<Option<String>, String>;

/// One request and where its answer goes.
#[derive(Debug)]
pub struct Request {
    /// What to do.
    pub input: Input,
    /// Where the answer goes.
    pub reply: SyncSender<Answer>,
}

impl AppState {
    /// Runs one request on the UI thread.
    pub(crate) fn control_run<C: Clock>(
        &mut self,
        input: &Input,
        hits: &mut HitMap,
        clicks: &mut ClickTracker<C>,
        draw: &mut dyn FnMut(&AppState) -> io::Result<HitMap>,
    ) -> io::Result<Answer> {
        let events = match input {
            Input::Act { node, action } => {
                return Ok(self.control_act(node, action).map(|()| None))
            }
            Input::Screen {} => return Ok(Ok(Some(self.control_screen()))),
            Input::Key { keys } => match crate::keyscript::parse(keys) {
                Ok(c) if c.is_empty() => return Ok(Err("no key given".into())),
                Ok(chords) => chords.iter().map(crate::keyscript::chord_event).collect(),
                Err(e) => return Ok(Err(e.to_string())),
            },
            Input::Type { text } => crate::keyscript::text_events(text),
            Input::Click { x, y, right } => {
                if self.screen.is_none_or(|s| *x >= s.width || *y >= s.height) {
                    return Ok(Err(format!("no cell {x},{y} on the screen")));
                }
                let button = if *right {
                    MouseButton::Right
                } else {
                    MouseButton::Left
                };
                [MouseEventKind::Down(button), MouseEventKind::Up(button)]
                    .into_iter()
                    .map(|kind| {
                        Event::Mouse(MouseEvent {
                            kind,
                            column: *x,
                            row: *y,
                            modifiers: KeyModifiers::NONE,
                        })
                    })
                    .collect()
            }
        };
        self.watch.agent = true;
        let mut result = Ok(());
        for event in events {
            // As for typed keys: what follows a quit or an external editor
            // is not for this screen.
            if self.should_quit || self.external.is_some() {
                break;
            }
            result = process_event(self, event, hits, clicks, draw);
            if result.is_err() {
                break;
            }
        }
        self.watch.agent = false;
        result.map(|()| Ok(None))
    }

    /// Runs any action a shown, enabled node offers.
    fn control_act(&mut self, node: &str, name: &str) -> Result<(), String> {
        let id = u64::from_str_radix(node.trim(), 16)
            .map(NodeId)
            .map_err(|_| format!("`{node}` is not a node id"))?;
        // The nodes are behind it: the person could not press them either.
        if self.overlay.is_some() || self.mode.is_some() {
            return Err(
                "a dialog, a menu or a mode is open: read `screen`, then use `key`, `type` or `click`"
                    .into(),
            );
        }
        let view = self.window_view().ok_or("no view is shown")?;
        let action = crate::a11y::allow::resolve_any(&view, id, name).map_err(|r| r.to_string())?;
        self.watch.agent = true;
        self.apply(action);
        self.watch.agent = false;
        self.dirty = true;
        Ok(())
    }

    /// The current state drawn on a scratch terminal, as text.
    // `TestBackend`'s I/O never fails (it writes to an in-memory buffer), so
    // this cannot error; `expect` keeps the Err arm from being dead code.
    fn control_screen(&self) -> String {
        let (w, h) = self.screen.map_or((80, 24), |r| (r.width, r.height));
        let mut term = Terminal::new(TestBackend::new(w, h)).expect("TestBackend::new never fails");
        term.draw(|f| {
            crate::ui::render(self, f);
        })
        .expect("drawing to a TestBackend never fails");
        crate::docs_shots::svg::plain_text(term.backend().buffer())
    }
}
