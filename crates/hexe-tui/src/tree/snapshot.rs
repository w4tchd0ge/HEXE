//! The tree snapshot format (`docs/arch/semantic-tree.md` §15): one line
//! per node in tree order, two spaces of indent per level.
//!
//! ```text
//! Role(detail) "label" = value — description [state, …] {action "Label" kind, …} ctx=… count=total@first #key
//! ```
//!
//! Only the parts a node has are written. HEXE's own text is quoted
//! (`"Cast"`); a target's text is marked `«…»`; a plugin's is
//! `plugin(<id>)«…»`. Every text, the role detail and the key go through
//! [`escape_untrusted`], so no text can forge a line, a marker or the
//! indent. Size-independent: one file per scenario, written by tests as
//! insta snapshots and by `scripts/capture-ui.sh` as
//! [`capture_file_name`] (from ST2 on).

use std::fmt::Write as _;

use hexe_core::http::display::is_hidden_char;
use hexe_core::tree::{AgentExposure, Origin, TreeText};

use super::build::{Node, Tree};

/// The text of `tree` in the snapshot format.
pub fn snapshot(tree: &Tree) -> String {
    let mut out = String::new();
    for n in tree.preorder() {
        line(&mut out, n);
    }
    out
}

/// `tree__<view>__<scenario>.txt`, or `None` unless both names are
/// non-empty `[a-z0-9-]` (an `_` would blur the `__` separators).
pub fn capture_file_name(view: &str, scenario: &str) -> Option<String> {
    let ok = |s: &str| {
        !s.is_empty()
            && s.bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
    };
    (ok(view) && ok(scenario)).then(|| format!("tree__{view}__{scenario}.txt"))
}

/// `text` with nothing that could reach a terminal raw or forge the
/// snapshot's structure: `\` doubled, ASCII controls as `\xNN`, hidden
/// characters (zero-width, bidi, formatting, no width) and box-drawing /
/// block characters as `\u{…}`, and the format's own quote and marker
/// characters (`"`, `«`, `»`) as `\u{…}`.
pub fn escape_untrusted(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            c if c.is_ascii_control() => {
                let _ = write!(out, "\\x{:02X}", c as u32);
            }
            '"' | '«' | '»' | '\u{2500}'..='\u{259F}' => {
                let _ = write!(out, "\\u{{{:X}}}", c as u32);
            }
            c if is_hidden_char(c) => {
                let _ = write!(out, "\\u{{{:X}}}", c as u32);
            }
            c => out.push(c),
        }
    }
    out
}

fn text(out: &mut String, t: &TreeText) {
    let body = escape_untrusted(&t.text);
    match &t.origin {
        Origin::Hexe => {
            let _ = write!(out, "\"{body}\"");
        }
        Origin::Target => {
            let _ = write!(out, "«{body}»");
        }
        Origin::Plugin(id) => {
            let _ = write!(out, "plugin({})«{body}»", escape_untrusted(id));
        }
        // A future origin is untrusted until it says otherwise.
        _ => {
            let _ = write!(out, "?«{body}»");
        }
    }
}

fn line(out: &mut String, n: &Node) {
    for _ in 0..n.depth {
        out.push_str("  ");
    }
    out.push_str(n.role.name());
    if let Some(d) = n.role.detail() {
        let _ = write!(out, "({})", escape_untrusted(&d));
    }
    out.push(' ');
    text(out, &n.label);
    if let Some(v) = &n.value {
        out.push_str(" = ");
        text(out, v);
    }
    if let Some(d) = &n.description {
        out.push_str(" — ");
        text(out, d);
    }
    if !n.state.is_empty() {
        out.push_str(" [");
        for (i, w) in n.state.words().enumerate() {
            if i > 0 {
                out.push_str(", ");
            }
            out.push_str(w);
        }
        out.push(']');
    }
    if !n.actions.is_empty() {
        out.push_str(" {");
        for (i, a) in n.actions.iter().enumerate() {
            if i > 0 {
                out.push_str(", ");
            }
            out.push_str(&escape_untrusted(a.name.as_str()));
            out.push(' ');
            text(out, &a.label);
            out.push(' ');
            out.push_str(a.kind.word());
            if a.agent != AgentExposure::Never {
                let _ = write!(out, " agent={}", a.agent.word());
            }
        }
        out.push('}');
    }
    if let Some(c) = &n.context {
        let _ = write!(out, " ctx={}", escape_untrusted(c.as_str()));
    }
    if let Some(c) = n.count {
        let _ = write!(out, " count={}@{}", c.total, c.first_shown);
    }
    let _ = write!(out, " #{}", escape_untrusted(&n.key.encoded()));
    out.push('\n');
}
