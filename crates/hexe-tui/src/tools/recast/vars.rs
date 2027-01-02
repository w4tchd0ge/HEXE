//! `{{name}}` highlighting in a group member's request (Q3, `recast.md`
//! §B.4): each placeholder the cast would substitute is drawn as an editor
//! mark that never changes bytes ([`OverlayKind::Placeholder`]), underlined
//! `info` when an earlier member of the group captures it, bold underlined
//! `warn` when not; with the caret on a `warn` one the status line says why
//! (`! no item captures csrf`). Lens shell only, only for a tab in a group.
//!
//! Recomputed with the change marks (once per edit, never in `render`),
//! keyed by the shown buffer and the group's mode and captures. The scan is
//! linear and bounded: at most [`MAX_SCAN`] bytes and
//! [`hexe_core::send::MAX_PLACEHOLDERS`] placeholders.

use hexe_core::http::{HttpMessage, Span};
use hexe_core::recast::{var_state, GroupMode, VarState};

use super::{display_text, Recast};
use crate::editor::{Overlay, OverlayKind};
use crate::toast::ToastLevel;
use crate::tools::ToolCx;

/// Largest request scanned for placeholders (a larger one shows none).
pub(crate) const MAX_SCAN: usize = 1024 * 1024;

/// Cells a placeholder name takes in the status line at most.
const NAME_CELLS: u16 = 24;

/// One placeholder in a member's request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct VarMark {
    /// `{{ … }}` in the request bytes.
    pub start: usize,
    /// One past its closing `}}`.
    pub end: usize,
    /// The name, escaped and cut for display.
    pub name: String,
    /// What the cast reads for it.
    pub state: VarState,
}

impl VarMark {
    /// The status-line caveats for a placeholder the cast cannot fill,
    /// longest first (the fitter takes the first that fits); none for a
    /// captured one.
    pub(crate) fn caveats(&self) -> Vec<String> {
        let n = &self.name;
        // Every form names the placeholder and why (the shortest is what a
        // narrow status line keeps).
        let (long, short) = match self.state {
            VarState::Captured => return Vec::new(),
            VarState::Nowhere => (format!("! no item captures {n}"), "no capture"),
            VarState::NotEarlier => (format!("! no earlier item captures {n}"), "not yet"),
            VarState::NotAtOnce => (format!("! {{{{{n}}}}} not available at once"), "at once"),
            VarState::OneRequest => (
                format!("! one request · {{{{{n}}}}} sent as written"),
                "one request",
            ),
        };
        vec![long, format!("! {n}: {short}")]
    }
}

/// The variables of `request`, member `tab` of a group cast with `mode`.
pub(crate) fn marks_for(
    request: &HttpMessage,
    mode: GroupMode,
    members: &[hexe_core::recast::GroupMember],
    tab: hexe_core::recast::TabId,
) -> Vec<VarMark> {
    if request.len() > MAX_SCAN {
        return Vec::new();
    }
    request
        .variables()
        .into_iter()
        .map(|p| VarMark {
            start: p.span.start,
            end: p.span.end,
            name: display_text(p.name, NAME_CELLS),
            state: var_state(mode, members, tab, p.name),
        })
        .collect()
}

/// What the group state is, as a cache key: mode and every member's tab and
/// capture names, in order.
fn group_key(mode: GroupMode, members: &[hexe_core::recast::GroupMember]) -> String {
    let mut key = format!("{mode:?}");
    for m in members {
        key.push_str(&format!("|{}", m.tab.0));
        for c in &m.captures {
            key.push(':');
            key.push_str(&c.name);
        }
    }
    key
}

/// What a cache of a request's variables is keyed by: its buffer and what
/// of it the user wrote.
pub(crate) type Ident = ((usize, usize), Vec<Span>);

fn ident(msg: &HttpMessage) -> Ident {
    (super::buf(msg), msg.typed_spans().to_vec())
}

/// The `{{name}}`s that came with the request and are sent as text, each
/// once.
fn plain_names(msg: &HttpMessage) -> Vec<String> {
    if msg.len() > MAX_SCAN {
        return Vec::new();
    }
    let mut out: Vec<String> = Vec::new();
    for p in msg.plain_names() {
        if !out.iter().any(|n| n == p.name) {
            out.push(p.name.to_owned());
        }
    }
    out
}

/// The note for names that came with the request, longest form first; its
/// last form is what a note of its own is shortened to.
pub(crate) fn plain_caveats(names: &[String]) -> Option<Vec<String>> {
    let (first, rest) = names.split_first()?;
    let name = display_text(first, NAME_CELLS);
    let which = match rest.len() {
        0 => format!("{{{{{name}}}}}"),
        n => format!("{{{{{name}}}}} +{n}"),
    };
    Some(vec![
        format!("{which} came with the request · sent as text"),
        format!("{which} · sent as text"),
        format!("{which} is text"),
    ])
}

impl Recast {
    /// `recast.make_variable`: the recorded `{{name}}` at the caret (else
    /// the first) is the user's from now on and fills like one typed.
    pub(super) fn make_variable(&mut self, cx: &mut ToolCx) {
        let Some(id) = self.set.active_id() else {
            return;
        };
        let made = self
            .tabs
            .get_mut(&id)
            .and_then(|ui| ui.request.make_variable());
        let Some(name) = made else {
            cx.toast(
                "No text like {{name}} came with this request",
                ToastLevel::Info,
            );
            return;
        };
        self.commit_edit(id);
        let name = display_text(&name, NAME_CELLS);
        cx.toast(
            format!("{{{{{name}}}}} is a variable now · undo takes it back"),
            ToastLevel::Success,
        );
    }

    /// Recomputes every tab's placeholder marks (see the module docs).
    pub(super) fn sync_vars(&mut self) {
        for (id, ui) in &mut self.tabs {
            let now = ident(ui.request.message());
            if ui.plain_key.as_ref() != Some(&now) {
                ui.plain = plain_names(ui.request.message());
                ui.plain_key = Some(now);
            }
            let group = self.set.group_of(*id);
            let Some(g) = group else {
                if ui.vars_key.is_some() || !ui.vars.is_empty() {
                    ui.vars_key = None;
                    ui.vars.clear();
                    ui.request.set_marks(Vec::new());
                }
                continue;
            };
            let shown = ui.request.message();
            let key = (ident(shown), group_key(g.mode(), g.members()));
            if ui.vars_key.as_ref() == Some(&key) {
                continue;
            }
            ui.vars = marks_for(shown, g.mode(), g.members(), *id);
            let overlays = ui
                .vars
                .iter()
                .map(|v| Overlay {
                    span: Span::new(v.start, v.end),
                    kind: OverlayKind::Placeholder {
                        captured: v.state.is_captured(),
                    },
                })
                .collect();
            ui.request.set_marks(overlays);
            ui.vars_key = Some(key);
        }
    }
}

/// The caveats for the caret at `caret` in a request with `vars`: the first
/// placeholder the caret is in (or right after) that the cast cannot fill.
pub(crate) fn caret_caveats(vars: &[VarMark], caret: usize) -> Vec<String> {
    vars.iter()
        .find(|v| v.start <= caret && caret <= v.end)
        .map(VarMark::caveats)
        .unwrap_or_default()
}
