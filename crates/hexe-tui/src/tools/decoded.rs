//! A response pane's **decoded view** (playtest E6,
//! `docs/ux/message-views.md` §1): the head as received, the body with
//! chunk framing and content codings undone. One [`DecodedPane`] per
//! response viewer (Traffic › proxy, Traffic › all, each Recast tab).
//!
//! It is a view and nothing else. The pane's read-only viewer is given a
//! derived message ([`hexe_core::http::decode::decoded_view`], marked with
//! [`HttpMessage::with_decoded_body`]); the record the host holds is never
//! touched, and everything that takes "the response" (Send to …, Scry,
//! findings, save) reads the record. While the viewer shows bytes the wire
//! did not carry the host's rule says so ([`DecodedPane::label`],
//! [`names`]).
//!
//! Decoding is CPU work bounded by [`DEFAULT_VIEW_LIMIT`]: it runs on the
//! engine's blocking pool ([`crate::engine::EngineHandle::decode_view`])
//! and the viewer keeps the raw bytes until the answer lands; an answer
//! for another message is dropped. Without an engine (unit tests, the
//! moment before it attaches) the bounded decode runs in place.

use hexe_core::http::decode::DEFAULT_VIEW_LIMIT;
use hexe_core::http::decode::{decoded_view, DecodeLimits, DecodeStatus, DecodedView};
use hexe_core::http::HttpMessage;

use crate::action::Action;
use crate::editor::Editor;
use crate::engine::{EngineHandle, RequestId};

/// The switch item's label.
pub const SWITCH: &str = "decoded";
/// The toast for `view.decoded` while only the peek is open.
pub const PEEK_TOAST: &str = "The peek shows brief or raw · Enter for decoded";
/// The toast for `view.decoded` with no message view open.
pub const NO_VIEW_TOAST: &str = "Open an exchange · its response has the view";
/// The toast when the view is on and the shown response has no coding.
pub const NOTHING_TOAST: &str = "Decoded view · this body has no coding to undo";
/// The toast when the view goes on.
pub const ON_TOAST: &str = "Decoded view · a view, the stored bytes stay";
/// The toast when the view goes off.
pub const OFF_TOAST: &str = "Raw view · the bytes as received";
/// What follows the label on the rule while it fits.
const DIFFER: &str = "bytes on the wire differ";

/// The bounds of a view's decode.
pub fn limits() -> DecodeLimits {
    DecodeLimits {
        max_output: DEFAULT_VIEW_LIMIT,
    }
}

/// Which wire message a view belongs to: where its bytes live, how many,
/// and a few of them (an address can be reused, a length repeats).
type Key = (usize, usize, u64);

fn key_of(msg: &HttpMessage) -> Key {
    use std::hash::{Hash, Hasher};
    let raw = msg.as_bytes();
    let mut h = std::collections::hash_map::DefaultHasher::new();
    raw.get(..raw.len().min(64)).hash(&mut h);
    raw.get(raw.len().saturating_sub(64)..).hash(&mut h);
    (raw.as_ptr() as usize, raw.len(), h.finish())
}

/// A size for the label (`4.0 MiB`, `256 KiB`).
fn size(bytes: u64) -> String {
    if bytes >= 1024 * 1024 {
        format!("{:.1} MiB", bytes as f64 / (1024.0 * 1024.0))
    } else {
        format!("{} KiB", bytes / 1024)
    }
}

/// What the pane settled on for one wire message.
#[derive(Debug, Clone)]
struct Shown {
    key: Key,
    /// The derived message the viewer shows; `None`: nothing to decode,
    /// the viewer keeps the raw bytes.
    view: Option<HttpMessage>,
    /// `decoded view (gzip)`.
    label: Option<String>,
    /// The bytes the viewer was given at most.
    limit: usize,
}

/// One response viewer's decoded view.
#[derive(Debug, Default)]
pub struct DecodedPane {
    on: bool,
    pending: Option<(RequestId, Key)>,
    shown: Option<Shown>,
}

impl DecodedPane {
    /// Switches the view; the next [`Self::sync`] applies it.
    pub fn set(&mut self, on: bool) {
        self.on = on;
    }

    /// True while the viewer of `wire` holds its decoded view (so the host
    /// must not put the raw bytes back).
    pub fn shows(&self, wire: &HttpMessage) -> bool {
        self.on
            && self
                .shown
                .as_ref()
                .is_some_and(|s| s.view.is_some() && s.key == key_of(wire))
    }

    /// True if the view is on, `wire` is settled and it had nothing to
    /// decode (the toggle's toast says so).
    pub fn nothing_to_decode(&self, wire: &HttpMessage) -> bool {
        self.on
            && self
                .shown
                .as_ref()
                .is_some_and(|s| s.view.is_none() && s.key == key_of(wire))
    }

    /// The rule's label while the viewer of `wire` shows decoded bytes:
    /// `decoded view (gzip)`.
    pub fn label(&self, wire: Option<&HttpMessage>) -> Option<&str> {
        let wire = wire?;
        self.shown
            .as_ref()
            .filter(|s| self.on && s.view.is_some() && s.key == key_of(wire))
            .and_then(|s| s.label.as_deref())
    }

    /// Brings `editor` (the read-only viewer of `wire`, already holding
    /// `wire` cut to `limit` bytes or an earlier view of it) in line with
    /// the switch: asks for the view of a new message, puts a settled view
    /// back after the host rebuilt its viewer, and restores the raw bytes
    /// when the view goes off. Cheap when nothing changed.
    pub fn sync(
        &mut self,
        wire: Option<&HttpMessage>,
        editor: Option<&mut Editor>,
        engine: Option<&EngineHandle>,
        limit: usize,
    ) {
        let (Some(wire), Some(ed)) = (wire, editor) else {
            self.pending = None;
            return;
        };
        if !self.on {
            self.pending = None;
            self.shown = None;
            if ed.message().body_is_decoded() {
                set_keeping_view(ed, wire.first_bytes(limit));
            }
            return;
        }
        let key = key_of(wire);
        if let Some(s) = self.shown.as_ref().filter(|s| {
            // A view cut for a smaller viewer is decoded again.
            s.key == key && (s.limit == limit || s.view.is_none())
        }) {
            if let Some(view) = s.view.as_ref().filter(|_| !ed.message().body_is_decoded()) {
                set_keeping_view(ed, view.clone());
            }
            return;
        }
        if self.pending.is_some_and(|(_, k)| k == key) {
            return;
        }
        // Another message: whatever was settled or asked for is stale.
        self.shown = None;
        self.pending = None;
        if ed.message().body_is_decoded() {
            set_keeping_view(ed, wire.first_bytes(limit));
        }
        let d = wire.body_detection();
        if wire.body().is_empty() || (!d.is_encoded() && !d.chunked) {
            self.shown = Some(Shown {
                key,
                view: None,
                label: None,
                limit,
            });
            return;
        }
        match engine {
            Some(e) => self.pending = Some((e.decode_view(wire.clone()), key)),
            None => {
                let view = decoded_view(wire, &limits());
                self.apply(key, &view, ed, limit);
            }
        }
    }

    /// The engine's answer to request `request`. True if it was this
    /// pane's and `editor` now shows the view. An answer nobody waits for
    /// (the row changed, the view went off) is dropped.
    pub fn on_decoded(
        &mut self,
        request: RequestId,
        view: Option<&DecodedView>,
        editor: Option<&mut Editor>,
        limit: usize,
    ) -> bool {
        let Some((_, key)) = self.pending.filter(|(id, _)| *id == request) else {
            return false;
        };
        self.pending = None;
        let (Some(view), Some(ed), true) = (view, editor, self.on) else {
            return false;
        };
        self.apply(key, view, ed, limit);
        true
    }

    fn apply(&mut self, key: Key, view: &DecodedView, ed: &mut Editor, limit: usize) {
        if !view.differs() {
            self.shown = Some(Shown {
                key,
                view: None,
                label: None,
                limit,
            });
            return;
        }
        let mut notes = vec![view.steps_text()];
        match &view.status {
            DecodeStatus::Complete => {}
            DecodeStatus::Truncated { limit } => notes.push(format!("cut at {}", size(*limit))),
            DecodeStatus::Unsupported(_) => notes.push("stopped: unsupported coding".to_owned()),
            DecodeStatus::Failed(_) => notes.push("stopped: corrupt stream".to_owned()),
        }
        if view.message.len() > limit {
            notes.push(format!("first {} shown", size(limit as u64)));
        }
        let msg = view.message.first_bytes(limit);
        set_keeping_view(ed, msg.clone());
        self.shown = Some(Shown {
            key,
            view: Some(msg),
            label: Some(format!("decoded view ({})", notes.join(", "))),
            limit,
        });
    }
}

/// Gives `ed` another message; its options (view mode, line numbers,
/// wrap) are the viewer's own and stay.
pub(crate) fn set_keeping_view(ed: &mut Editor, msg: HttpMessage) {
    let opts = ed.options();
    ed.set_message(msg);
    ed.set_options(opts);
}

/// The pane's names for its rule, fullest first, while it shows a decoded
/// view: `Response · decoded view (gzip) · bytes on the wire differ`,
/// `Response · decoded view (gzip) · ≠ wire`, `Response · decoded view ≠
/// wire`, `Response · decoded ≠ wire`: every step keeps the cue that the
/// view is not the wire (QA E6; `!=` with plain glyphs). Without a label:
/// the plain name.
pub fn names(name: &str, label: Option<&str>, plain: bool) -> Vec<String> {
    let ne = if plain { "!=" } else { "≠" };
    match label {
        Some(label) => vec![
            format!("{name} · {label} · {DIFFER}"),
            format!("{name} · {label} · {ne} wire"),
            format!("{name} · decoded view {ne} wire"),
            format!("{name} · decoded {ne} wire"),
        ],
        None => vec![name.to_owned()],
    }
}

/// Puts the request's `Pretty view` row among the editor's view toggles,
/// before `Line wrap`: the tool's own commands and Send to stay first.
pub fn add_pretty(entries: &mut Vec<crate::menu::Entry>, on: bool) {
    let at = entries
        .iter()
        .position(|e| matches!(e, crate::menu::Entry::Item(i) if i.action == Action::ToggleWrap))
        .unwrap_or(entries.len());
    entries.insert(at, pretty_entry(on));
}

/// The message pane menu's row for the pretty view (ticked while it is
/// on).
fn pretty_entry(on: bool) -> crate::menu::Entry {
    crate::menu::Item::new(Action::View(crate::action::ViewCmd::Pretty))
        .label("Pretty view")
        .checked(on)
        .into()
}

/// The response pane menu's rows for the views (ticked while on): the
/// mouse's way to them where the rule has no room for the switch items.
pub fn menu_entries(on: bool, pretty: bool) -> [crate::menu::Entry; 3] {
    [
        pretty_entry(pretty),
        crate::menu::Item::new(Action::View(crate::action::ViewCmd::Decoded))
            .label("Decoded view")
            .checked(on)
            .into(),
        crate::menu::Entry::Separator,
    ]
}

/// A rule's view switch with its `decoded` item given the room it can
/// have. `room` is the title's cells beside a switch. With the view off
/// the item (and `pretty`, which goes first) is drawn only where it costs
/// the title nothing (the palette and the pane's menu still reach it);
/// with a marked view on (`on`: decoded or pretty) the label comes
/// first: the full switch if one of `titles` still fits, else `raw` and
/// the lit item alone.
pub fn fit_switch<'a>(
    switch: Vec<(&'a str, Action, bool)>,
    titles: &[String],
    on: bool,
    room: impl Fn(&[(&'a str, Action, bool)]) -> u16,
) -> Vec<(&'a str, Action, bool)> {
    let best = |sw: &[(&'a str, Action, bool)]| {
        let room = room(sw);
        titles.iter().position(|t| crate::ui::width(t) <= room)
    };
    if on {
        // The richest title wins; the switch gives way to it, down to
        // `raw` alone (the way back; the palette and the menu still reach
        // the rest). Ties keep the fuller switch.
        let short: Vec<_> = switch
            .iter()
            .filter(|(l, _, lit)| *lit || *l == "raw")
            .cloned()
            .collect();
        let back: Vec<_> = switch
            .iter()
            .filter(|(l, _, _)| *l == "raw")
            .cloned()
            .collect();
        let rank = |sw: &[(&'a str, Action, bool)]| best(sw).unwrap_or(usize::MAX);
        let (full, s, b) = (rank(&switch), rank(&short), rank(&back));
        return if full <= s && full <= b && full != usize::MAX {
            switch
        } else if s <= b && s != usize::MAX {
            short
        } else {
            back
        };
    }
    let pretty = crate::tools::peek::PRETTY;
    let without = |gone: &[&str]| -> Vec<_> {
        switch
            .iter()
            .filter(|(l, _, _)| !gone.contains(l))
            .cloned()
            .collect()
    };
    let least = without(&[SWITCH, pretty]);
    [switch.clone(), without(&[pretty]), without(&[SWITCH])]
        .into_iter()
        .find(|sw| best(sw) == best(&least))
        .unwrap_or(least)
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use super::*;
    use crate::editor::EditorOptions;

    fn gzip(data: &[u8]) -> Vec<u8> {
        let mut enc = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        if let Err(e) = enc.write_all(data) {
            panic!("{e}");
        }
        match enc.finish() {
            Ok(v) => v,
            Err(e) => panic!("{e}"),
        }
    }

    fn gz_response(text: &[u8]) -> HttpMessage {
        let mut raw =
            b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Encoding: gzip\r\n\r\n"
                .to_vec();
        raw.extend_from_slice(&gzip(text));
        HttpMessage::response(raw)
    }

    fn viewer(msg: &HttpMessage) -> Editor {
        Editor::new(msg.clone()).with_options(EditorOptions {
            read_only: true,
            line_numbers: true,
            ..EditorOptions::default()
        })
    }

    #[test]
    fn on_shows_the_decoded_body_and_off_puts_the_wire_bytes_back() {
        let wire = gz_response(br#"{"ok":true}"#);
        let stored = wire.as_bytes().to_vec();
        let mut ed = viewer(&wire);
        let mut pane = DecodedPane::default();
        pane.sync(Some(&wire), Some(&mut ed), None, 1 << 20);
        assert_eq!(ed.message().as_bytes(), stored.as_slice(), "off: raw");
        assert_eq!(pane.label(Some(&wire)), None);
        pane.set(true);
        pane.sync(Some(&wire), Some(&mut ed), None, 1 << 20);
        assert!(ed.message().body_is_decoded());
        assert!(ed.message().as_bytes().ends_with(br#"{"ok":true}"#));
        assert!(ed.message().as_bytes().starts_with(
            b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Encoding: gzip\r\n\r\n"
        ));
        assert_eq!(pane.label(Some(&wire)), Some("decoded view (gzip)"));
        assert!(pane.shows(&wire));
        assert!(ed.options().line_numbers, "the viewer's options stay");
        // The stored message is what it was.
        assert_eq!(wire.as_bytes(), stored.as_slice());
        // The host rebuilt its viewer from the record: the view comes back.
        let mut ed = viewer(&wire);
        pane.sync(Some(&wire), Some(&mut ed), None, 1 << 20);
        assert!(ed.message().body_is_decoded());
        pane.set(false);
        pane.sync(Some(&wire), Some(&mut ed), None, 1 << 20);
        assert_eq!(ed.message().as_bytes(), stored.as_slice());
        assert!(!ed.message().body_is_decoded());
        assert!(!pane.shows(&wire));
    }

    #[test]
    fn a_plain_body_has_nothing_to_decode() {
        let wire =
            HttpMessage::response(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok".to_vec());
        let mut ed = viewer(&wire);
        let mut pane = DecodedPane::default();
        pane.set(true);
        pane.sync(Some(&wire), Some(&mut ed), None, 1 << 20);
        assert!(!ed.message().body_is_decoded());
        assert!(pane.nothing_to_decode(&wire));
        assert_eq!(pane.label(Some(&wire)), None);
        assert_eq!(names("Response", None, false), ["Response"]);
    }

    #[test]
    fn a_bomb_and_a_corrupt_stream_are_bounded_and_named() {
        // 8 MiB of zeros in a few kB: cut at the bound, then at the pane's.
        let wire = gz_response(&vec![b'0'; 8 * 1024 * 1024]);
        let mut ed = viewer(&wire);
        let mut pane = DecodedPane::default();
        pane.set(true);
        pane.sync(Some(&wire), Some(&mut ed), None, 64 * 1024);
        assert_eq!(ed.message().len(), 64 * 1024);
        assert_eq!(
            pane.label(Some(&wire)),
            Some("decoded view (gzip, cut at 4.0 MiB, first 64 KiB shown)")
        );
        // Half a stream: what decoded is shown and the label says it stopped.
        let mut raw = gz_response(&b"hello world ".repeat(4000))
            .as_bytes()
            .to_vec();
        raw.truncate(raw.len() - 20);
        let wire = HttpMessage::response(raw);
        let mut ed = viewer(&wire);
        pane.sync(Some(&wire), Some(&mut ed), None, 1 << 20);
        assert_eq!(
            pane.label(Some(&wire)),
            Some("decoded view (gzip, stopped: corrupt stream)")
        );
        assert!(ed.message().body().starts_with(b"hello world "));
    }

    #[test]
    fn another_message_drops_the_old_view() {
        let a = gz_response(b"first");
        let b = HttpMessage::response(b"HTTP/1.1 204 No Content\r\n\r\n".to_vec());
        let mut pane = DecodedPane::default();
        pane.set(true);
        let mut ed = viewer(&a);
        pane.sync(Some(&a), Some(&mut ed), None, 1 << 20);
        assert!(pane.shows(&a));
        let mut ed = viewer(&b);
        pane.sync(Some(&b), Some(&mut ed), None, 1 << 20);
        assert!(!pane.shows(&a) && !pane.shows(&b));
        assert_eq!(ed.message().as_bytes(), b.as_bytes());
        // No message at all: nothing is pending, nothing panics.
        pane.sync(None, None, None, 1 << 20);
    }

    #[test]
    fn the_rule_names_give_way_in_three_steps() {
        assert_eq!(
            names("Response", Some("decoded view (gzip)"), false),
            [
                "Response · decoded view (gzip) · bytes on the wire differ",
                "Response · decoded view (gzip) · ≠ wire",
                "Response · decoded view ≠ wire",
                "Response · decoded ≠ wire",
            ]
        );
        // Plain glyphs: the cue in ASCII.
        assert_eq!(
            names("Response", Some("decoded view"), true)
                .last()
                .map(String::as_str),
            Some("Response · decoded != wire")
        );
    }
}
