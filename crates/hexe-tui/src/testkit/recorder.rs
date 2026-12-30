//! Frame recorder (eye candy GIFs): runs a scenario with the clock stepped
//! at 30 fps and dumps each frame's cells (symbol, true-colour fg and bg,
//! bold/italic/underline/reverse/dim) as JSON for
//! `scripts/eyecandy-gif.py`, which renders the GIF.
//!
//! The JSON: `{"name", "config", "fps", "cols", "rows", "fg", "bg",
//! "frames": [[row, …], …]}`, each row a list of cells
//! `[symbol, "#rrggbb", "#rrggbb", flags]` (flags: 1 bold, 2 italic,
//! 4 underline, 8 reverse, 16 dim). A reset colour is the theme's text
//! or background.

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier};
use serde_json::{json, Value};

use super::App;

/// Milliseconds between two recorded frames (30 fps).
pub const FRAME_MS: u64 = 33;

/// Frames of a recorded scenario.
#[derive(Debug)]
pub struct Recorder {
    crop: Rect,
    fg: Color,
    bg: Color,
    /// Milliseconds between two frames.
    step: u64,
    frames: Vec<Value>,
}

impl Recorder {
    /// Records the `crop` region of frames drawn with `app`'s theme.
    pub fn new(app: &App, crop: Rect) -> Self {
        Self {
            crop,
            fg: app.state.theme.text,
            bg: app.state.theme.bg,
            step: FRAME_MS,
            frames: Vec::new(),
        }
    }

    /// Records the `crop` region of frames drawn with `theme` (a screen
    /// that is not the app's: the startup prompt).
    pub fn themed(theme: &crate::theme::Theme, crop: Rect) -> Self {
        Self {
            crop,
            fg: theme.text,
            bg: theme.bg,
            step: FRAME_MS,
            frames: Vec::new(),
        }
    }

    /// Records a frame every `ms` (20 for a motion: a GIF counts in 10 ms,
    /// and 60 fps has no whole number of them).
    pub fn every(mut self, ms: u64) -> Self {
        self.step = ms.max(1);
        self
    }

    /// Records `buf` as the next frame.
    pub fn frame_of(&mut self, buf: &Buffer) {
        let frame = self.cells(buf);
        self.frames.push(frame);
    }

    /// Frames recorded.
    pub fn len(&self) -> usize {
        self.frames.len()
    }

    /// True before the first frame.
    pub fn is_empty(&self) -> bool {
        self.frames.is_empty()
    }

    /// Records the app's current frame.
    pub fn frame(&mut self, app: &App) {
        let frame = self.cells(app.buffer());
        self.frames.push(frame);
    }

    /// Records `n` frames, stepping the app's clock one frame before each.
    pub fn run(&mut self, app: &mut App, n: usize) {
        for _ in 0..n {
            app.tick(self.step);
            self.frame(app);
        }
    }

    /// Records for `ms` milliseconds (stepping the clock).
    pub fn run_ms(&mut self, app: &mut App, ms: u64) {
        let n = usize::try_from(ms.div_ceil(self.step)).unwrap_or(0);
        self.run(app, n);
    }

    /// The recording as JSON, named `name`, with `config` the setting it
    /// was made with.
    pub fn json(&self, name: &str, config: &str) -> Value {
        json!({
            "name": name,
            "config": config,
            "fps": 1000 / self.step,
            "cols": self.crop.width,
            "rows": self.crop.height,
            "fg": hex(self.fg, "#c8ccd4"),
            "bg": hex(self.bg, "#16181d"),
            "frames": self.frames,
        })
    }

    /// The crop of `buf` as rows of cells.
    fn cells(&self, buf: &Buffer) -> Value {
        let area = self.crop.intersection(buf.area);
        let rows: Vec<Value> = (area.top()..area.bottom())
            .map(|y| {
                let row: Vec<Value> = (area.left()..area.right())
                    .map(|x| {
                        let c = &buf[(x, y)];
                        let m = c.modifier;
                        let flags = u8::from(m.contains(Modifier::BOLD))
                            | u8::from(m.contains(Modifier::ITALIC)) << 1
                            | u8::from(m.contains(Modifier::UNDERLINED)) << 2
                            | u8::from(m.contains(Modifier::REVERSED)) << 3
                            | u8::from(m.contains(Modifier::DIM)) << 4;
                        json!([
                            c.symbol(),
                            hex(c.fg, &hex(self.fg, "#c8ccd4")),
                            hex(c.bg, &hex(self.bg, "#16181d")),
                            flags
                        ])
                    })
                    .collect();
                Value::Array(row)
            })
            .collect();
        Value::Array(rows)
    }
}

/// `c` as `#rrggbb`; `fallback` for a reset or indexed colour.
fn hex(c: Color, fallback: &str) -> String {
    match c {
        Color::Rgb(r, g, b) => format!("#{r:02x}{g:02x}{b:02x}"),
        _ => fallback.to_owned(),
    }
}
