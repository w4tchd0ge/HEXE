//! The tree snapshot format (`docs/arch/semantic-tree.md` §15): one line
//! per node in tree order, two spaces of indent per level.
//!
//! ```text
//! Role(detail) "label" = value — description [state, …] {action "Label" kind, …} ctx=… count=total@first entity=… #key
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
use hexe_core::tree::{AgentExposure, NodeKey, Origin, TreeText};

use super::build::{Node, Tree};

/// The text of `tree` in the snapshot format.
pub fn snapshot(tree: &Tree) -> String {
    let mut out = String::new();
    for n in tree.preorder() {
        line(&mut out, n, n.depth, false);
    }
    out
}

/// `node` and its descendants in the snapshot format, indented from
/// `node.depth - base` (the tree watch, `semantic-tree.md` §11). With
/// `redact`, a target's text is its byte length (see [`marked`]).
pub fn subtree(tree: &Tree, node: &Node, base: u16, redact: bool) -> String {
    let mut out = String::new();
    let mut stack = vec![node];
    while let Some(n) = stack.pop() {
        line(&mut out, n, n.depth.saturating_sub(base), redact);
        stack.extend(tree.children(n).iter().rev());
    }
    out
}

/// One node's line in the snapshot format at indent `depth` (no newline).
pub fn node_line(n: &Node, depth: u16, redact: bool) -> String {
    let mut out = String::new();
    line(&mut out, n, depth, redact);
    out.pop();
    out
}

/// A text as the snapshot writes it: `"HEXE's"`, `«target's»`,
/// `plugin(id)«plugin's»`. With `redact` every text but HEXE's own is
/// replaced by its byte length, `‹12 bytes›` / `plugin(id)‹12 bytes›` (no
/// untrusted text can forge it: it is always inside `«…»`, whose markers
/// it cannot contain).
pub fn marked(t: &TreeText, redact: bool) -> String {
    let mut out = String::new();
    text(&mut out, t, redact);
    out
}

/// A key's segment as the snapshot writes it. With `redact`, an entity's
/// ref (a host, a path: target text) and a plugin's own key are their
/// byte length.
pub fn key_text(key: &NodeKey, redact: bool) -> String {
    match key {
        NodeKey::Entity(e) if redact => format!("entity:‹{} bytes›", e.to_string().len()),
        // A plugin's key may carry what it read from a target (a row's host).
        NodeKey::Plugin { plugin, key } if redact => {
            format!("plugin:{}:‹{} bytes›", escape_untrusted(plugin), key.len())
        }
        k => escape_untrusted(&k.encoded()),
    }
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

fn text(out: &mut String, t: &TreeText, redact: bool) {
    // A plugin's text may be what it read from a target, and a future
    // origin is untrusted: with `redact` only HEXE's own text stays.
    if redact && t.origin != Origin::Hexe {
        match &t.origin {
            Origin::Plugin(id) => {
                let _ = write!(
                    out,
                    "plugin({})‹{} bytes›",
                    escape_untrusted(id),
                    t.text.len()
                );
            }
            _ => {
                let _ = write!(out, "‹{} bytes›", t.text.len());
            }
        }
        return;
    }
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

fn line(out: &mut String, n: &Node, depth: u16, redact: bool) {
    for _ in 0..depth {
        out.push_str("  ");
    }
    out.push_str(n.role.name());
    if let Some(d) = n.role.detail() {
        // An entity's ref is target text (a host, a path).
        if redact && matches!(n.role, hexe_core::tree::Role::EntityRef(_)) {
            let _ = write!(out, "(‹{} bytes›)", d.len());
        } else {
            let _ = write!(out, "({})", escape_untrusted(&d));
        }
    }
    out.push(' ');
    text(out, &n.label, redact);
    if let Some(v) = &n.value {
        out.push_str(" = ");
        text(out, v, redact);
    }
    if let Some(d) = &n.description {
        out.push_str(" — ");
        text(out, d, redact);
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
            text(out, &a.label, redact);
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
    if let Some(e) = &n.entity {
        // An entity's ref is target text (a host, a path).
        if redact {
            let _ = write!(out, " entity=‹{} bytes›", e.to_string().len());
        } else {
            let _ = write!(out, " entity={}", escape_untrusted(&e.to_string()));
        }
    }
    let _ = write!(out, " #{}", key_text(&n.key, redact));
    out.push('\n');
}
