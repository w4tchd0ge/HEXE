//! The tree watch on the UI thread: `[ui] tree_watch`, the frame hook and
//! the action hook. Each is a tree the frame or the dispatcher builds
//! anyway, a lock and a push; nothing here waits on a client (rule 5).

use super::{Frame, Kind, NodeRef, Source};
use crate::action::Action;
use crate::app::{AppState, Overlay};
use crate::toast::ToastLevel;

impl AppState {
    /// Applies `[ui] tree_watch` (at start and on a reload).
    pub(crate) fn watch_configure(&mut self, on: bool) {
        // `--fully-controlled` holds for the run, whatever the setting says.
        let on = on || self.watch.controlled();
        if let Some(why) = self.watch.configure(on) {
            tracing::warn!(%why, "tree watch not started");
            self.toast(format!("Tree watch not started · {why}"), ToastLevel::Warn);
        }
        self.dirty = true;
    }

    /// After a drawn frame: stores the window's tree for clients and turns
    /// what changed into events. Nothing is built while the watch is off.
    pub(crate) fn watch_drawn(&mut self) {
        let Some(shared) = self.watch.shared() else {
            return;
        };
        let Some(view) = self.window_view() else {
            return;
        };
        let tree = view.tree();
        let focus = view.focus();
        let mut events = Vec::new();
        let focused = focus.last().map(|n| n.id);
        if focused != self.watch.last.focus {
            if let Some(n) = focus.last() {
                events.push(Kind::Focus(NodeRef::of(tree, n)));
            }
        }
        let shown = focus.get(1).map(|n| n.id);
        if shown != self.watch.last.view {
            if let Some(n) = focus.get(1) {
                events.push(Kind::View(NodeRef::of(tree, n)));
            }
        }
        let overlay = self.overlay.as_ref().map(overlay_name);
        if overlay != self.watch.last.overlay {
            if let Some(o) = self.watch.last.overlay {
                events.push(Kind::Close(o));
            }
            if let Some(o) = overlay {
                events.push(Kind::Open(o));
            }
        }
        let toast = self.toast.as_ref().map(|t| (t.text.clone(), t.expires));
        if toast.is_some() && toast != self.watch.last.toast {
            if let Some(t) = &self.toast {
                events.push(Kind::Toast {
                    level: level_word(t.level),
                    text: t.text.clone(),
                });
            }
        }
        let frame = Frame {
            tree: tree.clone(),
            focus: focus.iter().map(|n| n.id).collect(),
            size: self.screen.map_or((0, 0), |r| (r.width, r.height)),
            at_ms: super::now_ms(),
            overlay,
        };
        for e in events {
            shared.push(e);
        }
        shared.set_frame(frame);
        self.watch.last.focus = focused;
        self.watch.last.view = shown;
        self.watch.last.overlay = overlay;
        self.watch.last.toast = toast;
    }

    /// Before `apply` runs `action`: records it as an event when the watch
    /// is on and it is the outermost action (or the palette's run one
    /// level down). Pointer motion, resizes and redraws are left out.
    pub(crate) fn watch_action(&mut self, action: &Action) {
        let palette = self.in_palette_run();
        let outer = self.watch.depth == 0 || (self.watch.depth == 1 && palette);
        if !outer
            || !self.watch.active()
            || matches!(
                action,
                Action::PointerMoved(_)
                    | Action::Resize { .. }
                    | Action::Redraw
                    | Action::FocusChanged(_)
            )
        {
            return;
        }
        let source = if palette {
            Source::Palette
        } else {
            self.watch.source.unwrap_or(Source::Other)
        };
        // A key under an overlay goes to the overlay, which is not a node
        // yet: no target rather than the view's focused node behind it.
        let behind = self.overlay.is_some() && matches!(source, Source::Key | Source::Other);
        let target = self.window_view().filter(|_| !behind).and_then(|view| {
            let tree = view.tree();
            let id = match source {
                Source::Mouse(node) => node,
                _ => view
                    .on_focus_path(action.id())
                    .map(|(id, _)| id)
                    .or_else(|| view.focus().last().map(|n| n.id)),
            }?;
            tree.get(id).map(|n| NodeRef::of(tree, n))
        });
        if let Some(shared) = self.watch.shared() {
            shared.push(Kind::Action {
                id: action.id(),
                source,
                target,
                agent: self.watch.agent,
            });
        }
    }
}

/// An overlay's name in events and snapshots.
pub(crate) fn overlay_name(o: &Overlay) -> &'static str {
    match o {
        Overlay::Palette(_) => "palette",
        Overlay::Dialog(_) => "dialog",
        Overlay::Menu(_) => "menu",
        Overlay::Projects(_) => "projects",
        Overlay::Help(_) => "help",
        Overlay::Walkthrough(_) => "walkthrough",
        Overlay::Terminal(_) => "terminal",
        Overlay::Colours(_) => "colours",
        Overlay::Setup(_) => "setup",
        Overlay::Apprentice(_) => "apprentice",
        Overlay::Quick(_) => "quick-menu",
        Overlay::GoToId(_) => "go-to-id",
        Overlay::Tutorial(_) => "tutorial",
        Overlay::CastForm(_) => "cast-form",
        Overlay::EntityEdit(_) => "entity-edit",
        Overlay::ScanParams(_) => "scan-params",
        Overlay::PortInUse(_) => "port-in-use",
        Overlay::Findings(_) => "findings-menu",
        Overlay::Messages(_) => "messages",
        Overlay::Consent(_) => "consent",
        Overlay::Field(_) => "text-field",
    }
}

fn level_word(l: ToastLevel) -> &'static str {
    match l {
        ToastLevel::Info => "info",
        ToastLevel::Success => "success",
        ToastLevel::Warn => "warn",
        ToastLevel::Error => "error",
    }
}
