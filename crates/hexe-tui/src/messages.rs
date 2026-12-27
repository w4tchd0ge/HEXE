//! Messages: this session's errors and warnings, readable again from the
//! status line in any view (`docs/ux/no-dashboard.md`).
//!
//! A toast stays a few seconds; what it said is kept here. The list is for
//! the open session only: nothing is written to disk. It is bounded in
//! number ([`MAX_MESSAGES`]) and in size ([`MAX_TEXT`]), a repeated message
//! counts instead of filling it, and the text (which can quote a target or
//! a plugin) is masked by [`hexe_core::redact::redact_text`] and escaped
//! before it is kept.

use std::collections::VecDeque;

use hexe_core::tree::{ActionKind, ContextName, NodeKey, NodeSpec, NodeState, Role, TreeText};

use crate::action::{Action, Category};
use crate::toast::ToastLevel;

/// Most messages kept; the oldest goes first.
pub const MAX_MESSAGES: usize = 200;
/// Longest text kept (chars, escapes included).
pub const MAX_TEXT: usize = 600;
/// Most of a text looked at (bytes): the mask needs whole words, so it
/// runs before the cut.
const MAX_READ: usize = 8 * 1024;

/// A command of the Messages panel ([`Action::Messages`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MessagesCmd {
    /// Open the panel (close it when it is open).
    Show,
    /// Name the log file and copy its path.
    ShowLog,
    /// Copy the selected message.
    Copy,
    /// Close the panel.
    Close,
}

impl MessagesCmd {
    /// Every command, in palette order.
    pub fn all() -> [Self; 4] {
        [Self::Show, Self::ShowLog, Self::Copy, Self::Close]
    }

    /// Keymap id, palette title and category.
    pub fn meta(self) -> (&'static str, &'static str, Category) {
        let (id, title) = match self {
            Self::Show => ("messages.show", "Show messages"),
            Self::ShowLog => ("messages.show_log", "Messages: show the log file"),
            Self::Copy => ("messages.copy", "Messages: copy the selected one"),
            Self::Close => ("messages.close", "Messages: close"),
        };
        (id, title, Category::Navigation)
    }
}

/// One message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Message {
    /// Its number this session (its node's key).
    pub id: u64,
    /// When it last came (`14:41`).
    pub at: String,
    /// `Warn` or `Error`.
    pub level: ToastLevel,
    /// What it said: masked, escaped and capped. Untrusted text.
    pub text: String,
    /// How often it came in a row.
    pub times: u32,
}

/// The session's messages, newest last.
#[derive(Debug, Default)]
pub struct Messages {
    items: VecDeque<Message>,
    next: u64,
    /// Messages up to this number were shown in the panel.
    read: u64,
}

impl Messages {
    /// Keeps a warning or an error said at `at`; other levels are not
    /// kept. The same message again counts on the last one. Whether the
    /// list has a new row.
    pub fn record(&mut self, text: &str, level: ToastLevel, at: String) -> bool {
        if !matches!(level, ToastLevel::Warn | ToastLevel::Error) {
            return false;
        }
        let text = clean(text);
        if text.is_empty() {
            return false;
        }
        self.next = self.next.saturating_add(1);
        if let Some(last) = self.items.back_mut() {
            if last.level == level && last.text == text {
                last.times = last.times.saturating_add(1);
                last.at = at;
                // News again: it counts as unread.
                last.id = self.next;
                return false;
            }
        }
        while self.items.len() >= MAX_MESSAGES {
            self.items.pop_front();
        }
        self.items.push_back(Message {
            id: self.next,
            at,
            level,
            text,
            times: 1,
        });
        true
    }

    /// The messages, newest first.
    pub fn newest_first(&self) -> impl Iterator<Item = &Message> {
        self.items.iter().rev()
    }

    /// Message `row` of [`Self::newest_first`].
    pub fn get(&self, row: usize) -> Option<&Message> {
        self.newest_first().nth(row)
    }

    /// How many there are.
    pub fn len(&self) -> usize {
        self.items.len()
    }

    /// Whether there is none.
    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    /// How many were not read yet, and the gravest level among them.
    pub fn unread(&self) -> Option<(usize, ToastLevel)> {
        let new = || self.items.iter().filter(|m| m.id > self.read);
        let n = new().count();
        let error = new().any(|m| m.level == ToastLevel::Error);
        (n > 0).then_some((
            n,
            if error {
                ToastLevel::Error
            } else {
                ToastLevel::Warn
            },
        ))
    }

    /// Everything is read now.
    pub fn mark_read(&mut self) {
        self.read = self.next;
    }
}

/// `text` as it may be kept: one line, credentials masked, control and
/// direction characters escaped, at most [`MAX_TEXT`] chars.
fn clean(text: &str) -> String {
    let mut end = text.len().min(MAX_READ);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    // Masked before the lines are joined: a header's value ends with its
    // line.
    let masked = hexe_core::redact::redact_text(&text[..end]);
    let line = masked.split_whitespace().collect::<Vec<_>>().join(" ");
    let shown = crate::ui::escape::escaped_text(&line);
    if shown.chars().count() <= MAX_TEXT {
        return shown;
    }
    let mut cut: String = shown.chars().take(MAX_TEXT - 1).collect();
    cut.push('…');
    cut
}

/// The open panel (its overlay's state).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MessagesPanel {
    /// The selected row (newest first).
    pub selected: usize,
    /// The first row shown.
    pub top: usize,
    /// What `Show log file` answered, while it stands.
    pub log: Option<String>,
}

impl MessagesPanel {
    /// A row came in above the others: the same message stays selected,
    /// and what a scrolled list shows stays put.
    pub fn row_added(&mut self, len: usize, visible: usize) {
        self.selected = self.selected.saturating_add(1);
        if self.top > 0 {
            self.top = self.top.saturating_add(1);
        }
        self.reveal(len, visible);
    }

    /// Moves the selection by `delta` among `len` rows, `visible` at once.
    pub fn step(&mut self, delta: isize, len: usize, visible: usize) {
        self.selected = self
            .selected
            .saturating_add_signed(delta)
            .min(len.saturating_sub(1));
        self.reveal(len, visible);
    }

    /// Scrolls so the selected row shows.
    pub fn reveal(&mut self, len: usize, visible: usize) {
        let visible = visible.max(1);
        self.selected = self.selected.min(len.saturating_sub(1));
        if self.selected < self.top {
            self.top = self.selected;
        } else if self.selected >= self.top + visible {
            self.top = self.selected + 1 - visible;
        }
        self.top = self.top.min(len.saturating_sub(visible));
    }
}

/// `Region "Messages"` (`#messages-panel`) for the open panel: the list
/// (each message's text untrusted) and the three buttons. `offer` makes a
/// node action for the button of that key under the region.
pub fn region(
    messages: &Messages,
    panel: &MessagesPanel,
    mut offer: impl FnMut(&'static str, &Action, ActionKind) -> hexe_core::tree::NodeAction,
) -> NodeSpec {
    let mut list = NodeSpec::new(
        NodeKey::slot("list"),
        Role::List,
        TreeText::hexe("Messages"),
    )
    .context(ContextName::new(crate::keymap::Context::List.name()));
    for (i, m) in messages.newest_first().enumerate() {
        let kind = if m.level == ToastLevel::Error {
            "error"
        } else {
            "warning"
        };
        let mut item = NodeSpec::new(
            NodeKey::Slot(format!("message-{}", m.id).into()),
            Role::ListItem,
            TreeText::target(m.text.clone()),
        )
        .value(TreeText::hexe(if m.times > 1 {
            format!("{} {kind} ×{}", m.at, m.times)
        } else {
            format!("{} {kind}", m.at)
        }));
        if i == panel.selected {
            item = item.state(NodeState::SELECTED);
        }
        list = list.child(item);
    }
    let mut region = NodeSpec::new(
        NodeKey::slot("messages-panel"),
        Role::Region,
        TreeText::hexe("Messages"),
    )
    .child(list);
    for (key, label, cmd) in [
        ("log", "Show log file", MessagesCmd::ShowLog),
        ("copy", "Copy", MessagesCmd::Copy),
        ("close", "Close", MessagesCmd::Close),
    ] {
        let action = offer(key, &Action::Messages(cmd), ActionKind::Secondary);
        region = region.child(
            NodeSpec::new(NodeKey::slot(key), Role::Button, TreeText::hexe(label)).action(action),
        );
    }
    region
}

#[cfg(test)]
#[path = "messages_tests.rs"]
mod tests;
