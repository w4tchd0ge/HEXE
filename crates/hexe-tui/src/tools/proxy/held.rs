//! Held, layout "Kinds": what the view shows of the queue besides the
//! messages themselves (`docs/ux/intercept.md` §2).
//!
//! Held messages are grouped by [`RequestKind`]: a [`Group`] is one row of
//! the kinds list. [`Groups`] follows the queue one message at a time, so a
//! flood costs one lookup a message and rows never change places while
//! their group lives. The rest is text: how long a browser has waited
//! ([`wait_text`]), what an edit changed ([`Change`]), what passes without
//! stopping ([`Passing`], a copy of the engine's, so drawing asks nobody).

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use hexe_core::http::HttpMessage;
use hexe_core::intercept::{
    InterceptId, InterceptKind, InterceptSummary, Pass, PassId, PassRule, RequestKind, SeenKind,
};

use super::columns;
use crate::apprentice::request_view::masked_len;

/// From here a wait is drawn in `warn`: browsers give up at some point, and
/// which one is not known.
pub const LONG_WAIT: Duration = Duration::from_secs(60);

/// Largest message whose changed lines are marked: they are found on the UI
/// thread after each edit. A larger one still names its first change.
const MARK_BYTES: usize = 64 * 1024;

/// Kinds remembered by number before the forgotten ones are let go.
const MAX_KIND_IDS: usize = 1000;

/// The held messages of one kind.
#[derive(Debug, Clone)]
pub struct Group {
    /// The kind's number in this view (buttons and nodes carry it).
    pub id: u32,
    /// The kind.
    pub kind: RequestKind,
    /// Its messages, oldest first (kept edits included).
    pub ids: Vec<InterceptId>,
}

/// The groups in the order their first message came.
#[derive(Debug, Default)]
pub struct Groups {
    list: Vec<Group>,
    numbers: HashMap<RequestKind, u32>,
    next: u32,
}

impl Groups {
    /// The groups, the one that has been there longest first.
    pub fn list(&self) -> &[Group] {
        &self.list
    }

    /// The number of `kind`, given now if it has none.
    pub fn number(&mut self, kind: &RequestKind) -> u32 {
        if let Some(n) = self.numbers.get(kind) {
            return *n;
        }
        if self.numbers.len() >= MAX_KIND_IDS {
            let list = &self.list;
            self.numbers.retain(|_, n| list.iter().any(|g| g.id == *n));
        }
        let n = self.next;
        self.next = self.next.wrapping_add(1);
        self.numbers.insert(kind.clone(), n);
        n
    }

    /// Position of the group of `kind`.
    pub fn position(&self, kind: &RequestKind) -> Option<usize> {
        let n = self.numbers.get(kind)?;
        self.list.iter().position(|g| g.id == *n)
    }

    /// The group numbered `id`.
    pub fn get(&self, id: u32) -> Option<&Group> {
        self.list.iter().find(|g| g.id == id)
    }

    /// `s` joined the queue.
    pub fn add(&mut self, s: &InterceptSummary) {
        if let Some(g) = self
            .position(&s.request_kind)
            .and_then(|i| self.list.get_mut(i))
        {
            let at = g.ids.partition_point(|id| *id < s.id);
            g.ids.insert(at, s.id);
            return;
        }
        let id = self.number(&s.request_kind);
        self.list.push(Group {
            id,
            kind: s.request_kind.clone(),
            ids: vec![s.id],
        });
    }

    /// `s` left the queue.
    pub fn remove(&mut self, s: &InterceptSummary) {
        let Some(i) = self.position(&s.request_kind) else {
            return;
        };
        if let Some(g) = self.list.get_mut(i) {
            g.ids.retain(|id| *id != s.id);
            if g.ids.is_empty() {
                self.list.remove(i);
            }
        }
    }

    /// Everything anew from `queue`.
    pub fn rebuild(&mut self, queue: &[InterceptSummary]) {
        self.list.clear();
        for s in queue {
            self.add(s);
        }
    }
}

/// One line of the kinds list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Line {
    /// Position of the group.
    pub group: usize,
    /// One message of it, listed under the group's line; `None`: the
    /// group's own line.
    pub member: Option<InterceptId>,
}

/// `9s`, `2m 10s`, `3h 05m`, `4d`.
pub fn wait_text(d: Duration) -> String {
    let s = d.as_secs();
    match s {
        0..=59 => format!("{s}s"),
        60..=3_599 => format!("{}m {:02}s", s / 60, s % 60),
        3_600..=359_999 => format!("{}h {:02}m", s / 3_600, s % 3_600 / 60),
        _ => format!("{}d", s / 86_400),
    }
}

/// How long since `since`, at `now` (nothing if the clock went back).
pub fn waited(since: SystemTime, now: SystemTime) -> Duration {
    now.duration_since(since).unwrap_or_default()
}

/// The text of a pass rule: `GET /api/poll`, `everything under /api/`.
pub fn rule_text(rule: &PassRule) -> String {
    let text = match rule {
        PassRule::Kind(k) => k.to_string(),
        PassRule::Under { folder, .. } => format!("everything under {folder}"),
        PassRule::Origin(origin) => {
            let host = origin.split_once("://").map_or(origin.as_str(), |(_, h)| h);
            format!("everything to {host}")
        }
        PassRule::Method(m) => format!("every {m}"),
        _ => "a rule".to_owned(),
    };
    columns::clean(&text)
}

/// What passes without stopping, as last read from the engine.
#[derive(Debug, Clone, Default)]
pub struct Passing {
    /// Requests for static files pass.
    pub statics: bool,
    /// Requests the rules let pass so far.
    pub by_rules: u64,
    /// Kinds nobody chose yet pass.
    pub new_kinds: bool,
    /// Requests that passed because their kind was new.
    pub passed_new: u64,
    /// The rules the user made.
    pub rules: Vec<Pass>,
    /// The kinds of request seen lately, numbered, the first seen first.
    pub seen: Vec<(u32, SeenKind)>,
}

impl Passing {
    /// The rule that lets `kind` pass, if one does.
    pub fn rule_for(&self, kind: &RequestKind) -> Option<&Pass> {
        self.rules.iter().find(|p| p.rule.matches(kind))
    }

    /// The rule for exactly `kind`.
    pub fn exact(&self, kind: &RequestKind) -> Option<PassId> {
        self.rules
            .iter()
            .find(|p| matches!(&p.rule, PassRule::Kind(k) if k == kind))
            .map(|p| p.id)
    }
}

/// What an edit changed, for the line under the message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Change {
    /// Places that changed (runs of changed lines); `None`: not counted,
    /// the message is too large.
    pub places: Option<usize>,
    /// The first changed line, from 1.
    pub line: usize,
    /// What stood there.
    pub old: String,
    /// What stands there now.
    pub new: String,
    /// The bytes of credential header values the change touches, before and
    /// after; `None` when it touches none.
    pub secret: Option<(usize, usize)>,
}

impl Change {
    /// The change from `old` to `new` with the lines to mark; `None` when
    /// they are equal.
    pub fn between(
        old: &HttpMessage,
        new: &HttpMessage,
    ) -> Option<(Self, Option<Arc<Vec<usize>>>)> {
        let (a, b) = (old.as_bytes(), new.as_bytes());
        if a == b {
            return None;
        }
        let marks = (a.len().max(b.len()) <= MARK_BYTES)
            .then(|| hexe_core::recast::marks::changed_lines(a, b))
            .flatten();
        let places = marks.as_ref().map(|m| {
            let breaks = m
                .iter()
                .zip(m.iter().skip(1))
                .filter(|(x, y)| x.saturating_add(1) != **y)
                .count();
            breaks + 1
        });
        let (start, a_end, b_end) = crate::external_editor::changed_lines(a, b);
        let secret = match (
            secret_bytes(old, start, a_end),
            secret_bytes(new, start, b_end),
        ) {
            (None, None) => None,
            (x, y) => Some((x.unwrap_or(0), y.unwrap_or(0))),
        };
        let line = b
            .get(..start)
            .unwrap_or_default()
            .iter()
            .filter(|c| **c == b'\n')
            .count()
            + 1;
        let (old, new) = trimmed(
            first_line(a.get(start..a_end).unwrap_or_default()),
            first_line(b.get(start..b_end).unwrap_or_default()),
        );
        let change = Self {
            places,
            line,
            old,
            new,
            secret,
        };
        Some((change, marks.filter(|m| !m.is_empty()).map(Arc::new)))
    }

    /// `1 change · line 10`, `3 changes · from line 2`.
    pub fn head(&self) -> String {
        match self.places {
            Some(1) => format!("1 change · line {}", self.line),
            Some(n) => format!("{n} changes · from line {}", self.line),
            None => format!("changed · from line {}", self.line),
        }
    }

    /// `"price":4200 → 1`; a side with nothing on it reads `(nothing)`.
    pub fn text(&self) -> String {
        let side = |s: &str| {
            if s.is_empty() {
                "(nothing)".to_owned()
            } else {
                s.to_owned()
            }
        };
        format!("{} → {}", side(&self.old), side(&self.new))
    }

    /// [`Self::text`] for the tree: a credential or a cookie is its length
    /// only (`docs/arch/semantic-tree.md` §12), whatever the screen shows.
    pub fn tree_text(&self) -> String {
        match self.secret {
            Some((old, new)) => format!("{} → {}", masked_len(old), masked_len(new)),
            None => self.text(),
        }
    }
}

/// How long the credential header values of `msg` are that share a line with
/// its bytes `start..end`; `None` without one.
fn secret_bytes(msg: &HttpMessage, start: usize, end: usize) -> Option<usize> {
    msg.headers()
        .iter()
        .filter(|h| h.line.start < end && start < h.line.end)
        .filter(|h| hexe_core::redact::secret_header_name(&msg.span_text(h.name)))
        .map(|h| h.value.len())
        .reduce(usize::saturating_add)
}

/// Most characters of each side of a change that are looked at.
const CHANGE_CHARS: usize = 400;

/// The first line of `bytes` as text, bounded.
fn first_line(bytes: &[u8]) -> String {
    let line = bytes.split(|b| *b == b'\n').next().unwrap_or_default();
    let line = line.strip_suffix(b"\r").unwrap_or(line);
    let line = line.get(..line.len().min(4 * CHANGE_CHARS)).unwrap_or(line);
    String::from_utf8_lossy(line)
        .chars()
        .take(CHANGE_CHARS)
        .collect()
}

/// Both sides without what they share: the end, and the start up to the
/// word the change is in (`"price":4200`, `1`). The name stays on the old
/// side alone.
fn trimmed(old: String, new: String) -> (String, String) {
    let (a, b): (Vec<char>, Vec<char>) = (old.chars().collect(), new.chars().collect());
    let same = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
    let left = a.len().min(b.len()).saturating_sub(same);
    let tail = a
        .iter()
        .rev()
        .zip(b.iter().rev())
        .take(left)
        .take_while(|(x, y)| x == y)
        .count();
    // Whole values: `4200 → 4100`, not `2 → 1`.
    let word = |c: &char| c.is_alphanumeric() || matches!(c, '.' | '-' | '_' | '%' | '"');
    let shared = a.get(..same).unwrap_or_default();
    let value = same - shared.iter().rev().take_while(|c| word(c)).count();
    let name = a
        .get(..value)
        .unwrap_or_default()
        .iter()
        .rposition(|c| c.is_whitespace() || matches!(c, ',' | '&' | '{' | '?' | ';'))
        .map_or(0, |i| i + 1)
        .max(value.saturating_sub(24));
    let tail_word = a
        .iter()
        .rev()
        .take(tail)
        .rev()
        .take_while(|c| word(c))
        .count();
    let tail = tail - tail_word;
    let part = |v: &[char], from: usize| -> String {
        let text: String = v
            .get(from..v.len().saturating_sub(tail))
            .unwrap_or_default()
            .iter()
            .collect();
        columns::clean(text.trim())
    };
    (part(&a, name), part(&b, value))
}

/// A held message's own request line, for a list of one kind: path and
/// query as they are written (cleaned).
pub fn path_of(s: &InterceptSummary) -> String {
    let path = s.url.split_once("://").map_or(s.url.as_str(), |(_, rest)| {
        rest.find(['/', '?'])
            .and_then(|i| rest.get(i..))
            .unwrap_or("/")
    });
    columns::clean(path)
}

/// True for a message on its way to the browser.
pub fn comes_back(kind: InterceptKind) -> bool {
    matches!(kind, InterceptKind::Response | InterceptKind::WsToClient)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    #[test]
    fn waits_read_in_two_units_at_most() {
        for (s, want) in [
            (0, "0s"),
            (59, "59s"),
            (60, "1m 00s"),
            (130, "2m 10s"),
            (3_599, "59m 59s"),
            (11_100, "3h 05m"),
            (400_000, "4d"),
        ] {
            assert_eq!(wait_text(Duration::from_secs(s)), want);
        }
        // A clock that went back is no wait, not a panic.
        let now = SystemTime::UNIX_EPOCH;
        assert_eq!(waited(now + Duration::from_secs(5), now), Duration::ZERO);
    }

    fn change(old: &str, new: &str) -> Change {
        let m = |s: &str| HttpMessage::request(s.as_bytes().to_vec());
        Change::between(&m(old), &m(new)).unwrap().0
    }

    #[test]
    fn a_change_names_the_value_and_its_line() {
        let head = "POST / HTTP/1.1\r\nHost: a\r\n\r\n";
        let c = change(
            &format!("{head}{{\"qty\":1,\"price\":4200}}"),
            &format!("{head}{{\"qty\":1,\"price\":4100}}"),
        );
        assert_eq!(c.head(), "1 change · line 4");
        assert_eq!(c.text(), "\"price\":4200 → 4100");
        // Two places; the first is named.
        let c = change(
            "GET /a HTTP/1.1\r\nHost: a\r\n\r\nx",
            "GET /b HTTP/1.1\r\nHost: a\r\n\r\ny",
        );
        assert_eq!(c.places, Some(2));
        assert_eq!(c.line, 1);
        // Something added, something taken away.
        assert!(
            change("GET / HTTP/1.1\r\n\r\n", "GET / HTTP/1.1\r\nX: 1\r\n\r\n")
                .text()
                .contains("X: 1")
        );
        assert!(change("ab", "").text().ends_with("(nothing)"));
    }

    /// The tree says how long a credential is, never what it is; the screen
    /// shows the change.
    #[test]
    fn a_changed_credential_is_its_length_in_the_tree() {
        let with = |v: &str| format!("GET / HTTP/1.1\r\nHost: a\r\nCookie: {v}\r\n\r\nbody");
        let c = change(&with("sid=old1"), &with("sid=newer2"));
        assert!(c.text().contains("newer2"));
        assert_eq!(c.tree_text(), "••• (8 B) → ••• (10 B)");
        // Taken away whole.
        let none = "GET / HTTP/1.1\r\nHost: a\r\n\r\nbody";
        let c = change(&with("sid=old1"), none);
        assert_eq!(c.tree_text(), "••• (8 B) → ••• (0 B)");
        // Another line: shown as it is.
        let c = change(&with("s"), &with("s").replace("Host: a", "Host: b"));
        assert_eq!(c.tree_text(), c.text());
    }

    #[test]
    fn equal_messages_have_no_change_and_large_ones_no_marks() {
        let m = |s: String| HttpMessage::request(s.into_bytes());
        assert!(Change::between(&m("a".into()), &m("a".into())).is_none());
        let big = "x\n".repeat(MARK_BYTES);
        let (c, marks) = Change::between(&m(big.clone()), &m(format!("{big}y"))).unwrap();
        assert_eq!((c.places, marks), (None, None));
    }

    proptest::proptest! {
        /// Any two byte strings: no panic, nothing a terminal would act on.
        #[test]
        fn any_change_can_be_drawn(
            a in proptest::collection::vec(proptest::prelude::any::<u8>(), 0..200),
            b in proptest::collection::vec(proptest::prelude::any::<u8>(), 0..200),
        ) {
            let (a, b) = (HttpMessage::request(a), HttpMessage::request(b));
            if let Some((c, _)) = Change::between(&a, &b) {
                proptest::prop_assert!(!c.text().chars().any(char::is_control));
            }
        }
    }
}
