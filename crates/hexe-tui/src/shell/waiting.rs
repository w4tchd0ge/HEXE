//! The waiting line: one row under the top bar that says what waits in a
//! project opened again (`docs/ux/no-dashboard.md`).
//!
//! ```text
//! Waiting for you   1 new finding   1 payload called back   2 jobs stopped            ✕
//!  ← Recast 3   1 new finding   1 called back   2 stopped                             ✕
//! ```
//!
//! It is for coming back, not a permanent bar: a word leaves when the user
//! has dealt with it or has been at its place, the row goes with the last
//! word or with `✕`, and it is never there during the first start, the
//! tutorial or the example. It takes a row of the layout, so it covers
//! nothing, and it never takes the focus: each word is a node action and a
//! palette action. Following a word only opens the place.

use hexe_core::project::left::LeftOff;
use hexe_core::tree::{ActionKind, NodeAction, NodeKey, NodeSpec, Role, TreeText};
use hexe_core::waiting::{LastSession, Waiting, Waits};
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};

use crate::action::{Action, Category};
use crate::engine::RequestId;
use crate::hit::{HitMap, HitTarget};
use crate::theme::Theme;
use crate::tools::findings::actions::new_word;
use crate::tools::ToolId;

/// Screen width from which the words are written out.
pub const WIDE: u16 = 100;
/// Free cells a preview needs.
const PREVIEW_MIN: u16 = 18;
/// Longest name on the way back.
const BACK_CELLS: u16 = 16;

/// A command of the waiting line ([`Action::Waiting`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum WaitingCmd {
    /// Bring the line back after `✕`.
    Show,
    /// Back to where the user was before following a word.
    Back,
    /// To the newest finding waiting for a decision.
    Findings,
    /// To the payloads that called back.
    Signals,
    /// To the work that was stopped.
    Jobs,
    /// Put the line away for this session.
    Close,
}

impl WaitingCmd {
    /// Every command, in palette order.
    pub fn all() -> [Self; 6] {
        [
            Self::Show,
            Self::Back,
            Self::Findings,
            Self::Signals,
            Self::Jobs,
            Self::Close,
        ]
    }

    /// Keymap id, palette title and category.
    pub fn meta(self) -> (&'static str, &'static str, Category) {
        let (id, title) = match self {
            Self::Show => ("waiting.show", "What waits"),
            Self::Back => ("waiting.back", "What waits: back to where you were"),
            Self::Findings => (
                "waiting.findings",
                concat!("What waits: ", new_word!(lower), " findings"),
            ),
            Self::Signals => ("waiting.signals", "What waits: payloads called back"),
            Self::Jobs => ("waiting.jobs", "What waits: stopped jobs"),
            Self::Close => ("waiting.close", "What waits: close the line"),
        };
        (id, title, Category::Navigation)
    }

    /// The kinds of waiting things, in the line's order.
    pub const KINDS: [Self; 3] = [Self::Findings, Self::Signals, Self::Jobs];

    /// What of `w` this word counts.
    pub fn of(self, w: &Waiting) -> Option<&Waits> {
        match self {
            Self::Findings => Some(&w.findings),
            Self::Signals => Some(&w.hits),
            Self::Jobs => Some(&w.jobs),
            Self::Show | Self::Back | Self::Close => None,
        }
    }

    /// The word after the number.
    fn word(self, n: u64, wide: bool) -> &'static str {
        match (self, wide, n == 1) {
            (Self::Findings, _, true) => concat!(new_word!(lower), " finding"),
            (Self::Findings, _, false) => concat!(new_word!(lower), " findings"),
            (Self::Signals, true, true) => "payload called back",
            (Self::Signals, true, false) => "payloads called back",
            (Self::Signals, false, _) => "called back",
            (Self::Jobs, true, true) => "job stopped",
            (Self::Jobs, true, false) => "jobs stopped",
            (Self::Jobs, false, _) => "stopped",
            (Self::Show | Self::Back | Self::Close, ..) => "",
        }
    }
}

/// A place to go back to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Place {
    /// Its name in `left.json`.
    pub key: String,
    /// What opens it.
    pub action: Action,
    /// HEXE's own name for it (`Recast 3`).
    pub label: String,
}

/// The line's state in the app.
#[derive(Debug, Default)]
pub struct WaitingState {
    /// What waits, as the engine last counted it, less what was dealt with.
    pub counts: Waiting,
    /// Closed with `✕`.
    pub closed: bool,
    /// Where the user was before following a word.
    pub back: Option<Place>,
    /// The last session and the start of this one.
    pub last: LastSession,
    /// Where the project is now, as saved.
    pub left: LeftOff,
    /// Hits up to this one can be on the line; the ones after it came
    /// while the user was here. `None` until the first poll is in.
    pub hits_upto: Option<i64>,
    /// The newest hit known.
    pub hits_newest: Option<i64>,
    /// The count asked for last.
    pub request: Option<RequestId>,
    /// Something changed while that count was on its way: ask again then.
    pub again: bool,
    /// That count was asked for after the first poll.
    pub polled: bool,
    /// The user has been at the hits since that count was asked for.
    pub hits_stale: bool,
    /// The first poll that worked is in.
    pub after_poll: bool,
    /// The user has been at the stopped tools.
    pub tools_seen: bool,
    /// The user has been at the stopped scans.
    pub scans_seen: bool,
    /// The tip about the line was offered.
    pub tip: bool,
    /// The word whose place is shown, and the tool it is.
    pub at: Option<(WaitingCmd, ToolId)>,
    /// HEXE is closing: `left.json` has its last state.
    pub ended: bool,
}

/// What the line shows this frame.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Line<'a> {
    /// The counts.
    pub counts: &'a Waiting,
    /// The way back, once a word was followed.
    pub back: Option<&'a str>,
    /// The word under the pointer: its preview shows.
    pub over: Option<WaitingCmd>,
}

impl Line<'_> {
    /// The words shown, with their counts.
    fn words(&self) -> impl Iterator<Item = (WaitingCmd, &Waits)> {
        WaitingCmd::KINDS
            .into_iter()
            .filter_map(|k| k.of(self.counts).filter(|w| w.count > 0).map(|w| (k, w)))
    }
}

/// Draws the line into `row`.
pub fn render(line: &Line<'_>, row: Rect, buf: &mut Buffer, hits: &mut HitMap, theme: &Theme) {
    let row = row.intersection(buf.area);
    if row.width < 8 || row.height == 0 {
        return;
    }
    let base = Style::default().bg(theme.surface_raised).fg(theme.text);
    buf.set_style(row, base);
    for x in row.x..row.right() {
        buf[(x, row.y)].set_symbol(" ");
    }
    let button = |hits: &mut HitMap, x: u16, w: u16, cmd: WaitingCmd| {
        hits.push(
            Rect::new(x, row.y, w, 1),
            HitTarget::Button(Box::new(Action::Waiting(cmd))),
        );
    };
    let close = row.right().saturating_sub(3);
    buf.set_string(close, row.y, " ✕ ", base.fg(theme.text_muted));
    button(hits, close, 3, WaitingCmd::Close);

    let wide = row.width >= WIDE;
    let texts: Vec<(WaitingCmd, String, &str, Option<&str>)> = line
        .words()
        .map(|(k, w)| {
            let n = if w.count > 999 {
                "999+".to_owned()
            } else {
                w.count.to_string()
            };
            (k, n, k.word(w.count, wide), w.preview.as_deref())
        })
        .collect();
    let gap: u16 = if row.width >= 80 { 3 } else { 2 };
    let words_w: u16 = texts
        .iter()
        .map(|(_, n, word, _)| crate::ui::width(n) + 1 + crate::ui::width(word) + gap)
        .sum();
    let mut x = row.x + 1;
    if let Some(back) = line.back {
        let room = close
            .saturating_sub(x)
            .saturating_sub(words_w)
            .saturating_sub(2 + gap)
            .min(BACK_CELLS);
        let name = if room >= 4 {
            crate::ui::ellipsize(back, room)
        } else {
            String::new()
        };
        let text = format!("← {name}");
        let text = text.trim_end();
        buf.set_string(x, row.y, text, base.fg(theme.accent));
        let w = crate::ui::width(text);
        button(hits, x, w, WaitingCmd::Back);
        x += w + gap;
    } else if wide {
        let head = "Waiting for you";
        buf.set_string(x, row.y, head, base.fg(theme.text_muted));
        x += crate::ui::width(head) + gap;
    }
    let mut preview = None;
    for (kind, n, word, about) in &texts {
        let (nw, ww) = (crate::ui::width(n), crate::ui::width(word));
        let w = nw + 1 + ww;
        if x + w > close {
            break;
        }
        buf.set_string(
            x,
            row.y,
            n,
            base.fg(theme.warn).add_modifier(Modifier::BOLD),
        );
        buf.set_string(x + nw + 1, row.y, word, base);
        button(hits, x, w, *kind);
        if line.over == Some(*kind) {
            preview = *about;
        }
        x += w + gap;
    }
    // The newest one's name, where there is room: never at the cost of a
    // word, and never moving one.
    let free = close.saturating_sub(x);
    if let Some(p) = preview.filter(|_| free >= PREVIEW_MIN) {
        let text = crate::ui::ellipsize(&crate::ui::escape::escaped_text(p), free - 1);
        buf.set_string(x, row.y, text, base.fg(theme.text_muted));
    }
}

/// `Region "Waiting"` (`#waiting`): the way back, one button per word with
/// its count (the newest one's name, untrusted, as its description) and
/// the close button.
pub fn region(
    line: &Line<'_>,
    mut offer: impl FnMut(&'static str, &Action) -> NodeAction,
) -> NodeSpec {
    let mut region = NodeSpec::new(
        NodeKey::slot("waiting"),
        Role::Region,
        TreeText::hexe("Waiting"),
    );
    if let Some(back) = line.back {
        region = region.child(
            NodeSpec::new(
                NodeKey::slot("back"),
                Role::Button,
                TreeText::hexe(format!("Back to {back}")),
            )
            .action(offer("back", &Action::Waiting(WaitingCmd::Back))),
        );
    }
    for (kind, w) in line.words() {
        let key = match kind {
            WaitingCmd::Findings => "findings",
            WaitingCmd::Signals => "signals",
            _ => "jobs",
        };
        let mut node = NodeSpec::new(
            NodeKey::slot(key),
            Role::Button,
            TreeText::hexe(kind.word(w.count, true)),
        )
        .value(TreeText::hexe(w.count.to_string()))
        .action(offer(key, &Action::Waiting(kind)));
        if let Some(p) = &w.preview {
            node = node.description(TreeText::target(p.clone()));
        }
        region = region.child(node);
    }
    region.child(
        NodeSpec::new(
            NodeKey::slot("close"),
            Role::Button,
            TreeText::hexe("Close"),
        )
        .action(offer("close", &Action::Waiting(WaitingCmd::Close))),
    )
}

/// The kind of node action a word's press is.
pub fn action_kind(cmd: WaitingCmd) -> ActionKind {
    match cmd {
        WaitingCmd::Close => ActionKind::Secondary,
        _ => ActionKind::Navigation,
    }
}

/// One of each kind waiting (tests and captures).
#[cfg(test)]
pub(crate) fn sample() -> Waiting {
    Waiting {
        findings: Waits::new(1, Some("Reflected input in q".to_owned())),
        hits: Waits::new(1, Some("dns from 192.0.2.7".to_owned())),
        jobs: Waits::new(2, Some("nmap · shop.test".to_owned())),
        ..Waiting::default()
    }
}

#[cfg(test)]
#[path = "waiting_tests.rs"]
mod tests;
