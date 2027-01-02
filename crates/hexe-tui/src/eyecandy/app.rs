//! The app's side of eye candy: before each frame it stamps the effect
//! clock and notices what is new since the last frame (a Traffic row, an
//! Oracle hit, a held request, a new finding, a toast, a focus or lens change), starting
//! one effect per change. Nothing here runs while eye candy is off.

use std::time::Instant;

use hexe_core::tree::{NodeId, NodeKey, Role};

use super::motion::Thing;
use super::{Kind, Target, Watch};
use crate::action::{Action, InterceptCmd};
use crate::app::{AppState, Overlay};
use crate::shell::lens::Lens;
use crate::tree::Node;

/// How long a new tag may take to show up before its effect is dropped (a
/// filter hides the row, the panel is shut).
const TAG_WAIT: std::time::Duration = std::time::Duration::from_secs(1);

impl AppState {
    /// Before a frame is drawn: stamps the effect clock and starts the
    /// effects for what changed since the last frame (coalesced: one per
    /// change per frame). A no-op with eye candy off.
    pub(crate) fn eyecandy_before_draw(&mut self) {
        let now = self.now();
        self.eyecandy.stamp(now);
        // Without colour there is nothing to fade with.
        if !self.eyecandy.effective() || self.theme.depth() == crate::theme::Depth::None {
            return;
        }
        self.eyecandy.prune(now);
        let watch = self.eyecandy_watch();
        let Some(old) = self.eyecandy.watch.replace(watch.clone()) else {
            // The first look sets the baseline: nothing plays for it.
            return;
        };
        if old.tip != watch.tip {
            // The rows beside the panel change with it.
            self.eyecandy.hold(Thing::Panel);
        }
        if old.asks || watch.asks {
            self.eyecandy.hold(Thing::Entry);
        }
        self.eyecandy_motion(&old.open, &watch.open, now);
        if old.lens != watch.lens {
            self.eyecandy
                .start(Kind::LensSwitch, vec![Target::Body], now);
        } else if !watch.overlay
            && (old.focus != watch.focus || (old.overlay && !old.open.contains(&Thing::Entry)))
        {
            // Not after an entry window: the user is back where they were,
            // and the window's own motion says so.
            let panes = self.eyecandy_focus_panes();
            if !panes.is_empty() {
                self.eyecandy
                    .start(Kind::Focus, vec![Target::PaneTop(panes)], now);
            }
        }
        // The row a view's tab list moved to (never on arriving in the
        // view: the switch has its own effect).
        if old.lens == watch.lens && old.row != watch.row {
            if let Some(id) = watch.row {
                self.eyecandy.cancel(&[Kind::TabShift]);
                self.eyecandy
                    .start(Kind::TabShift, vec![Target::Node(id)], now);
            }
        }
        if old.toast != watch.toast {
            self.eyecandy.cancel(&[Kind::ToastIn, Kind::ToastOut]);
            if let Some((expires, _)) = &watch.toast {
                self.eyecandy.start(Kind::ToastIn, vec![Target::Toast], now);
                if let Some(out) = expires.checked_sub(Kind::ToastOut.duration()) {
                    if out > now {
                        self.eyecandy
                            .start(Kind::ToastOut, vec![Target::Toast], out);
                    }
                }
            }
        }
        if watch.held > old.held {
            self.eyecandy.start(
                Kind::Held,
                vec![
                    Target::Button {
                        action: Action::Intercept(InterceptCmd::ShowIntercept),
                        bar: true,
                    },
                    Target::Button {
                        action: Lens::Held.go_action(),
                        bar: false,
                    },
                ],
                now,
            );
        }
        // A new finding (F15): the book's newest entry moved on. A book
        // that was only read from the project file has nothing unseen: no
        // news. The count may stand still (a full book drops its oldest).
        let news = watch.findings.0 > old.findings.0 && watch.findings.1 > 0;
        let glint_due = self
            .eyecandy
            .last_glint
            .is_none_or(|t| now.saturating_duration_since(t) >= super::GLINT_GAP);
        if news && glint_due {
            self.eyecandy.last_glint = Some(now);
            let entry = crate::shell::bars::entry_id(hexe_core::tree::BarEdge::Top, "findings");
            self.eyecandy
                .start(Kind::Glint, vec![Target::BarEdge(entry)], now);
        }
        if watch.signals > old.signals {
            let mut targets = vec![Target::Button {
                action: Lens::Signals.go_action(),
                bar: false,
            }];
            if let Some((n, id)) = self.eyecandy_newest(|k| numbered(k, "interaction-")) {
                if self.eyecandy.newest_signal.is_none_or(|seen| n > seen) {
                    self.eyecandy.newest_signal = Some(n);
                    targets.push(Target::Node(id));
                }
            }
            self.eyecandy.start(Kind::Signal, targets, now);
        }
        self.eyecandy_tagged(now);
        if old.lens == watch.lens && watch.tag_found > old.tag_found {
            let rows = self.eyecandy_rows(|_| true);
            self.eyecandy.start(Kind::TagFound, rows, now);
        }
        let gap_over = self
            .eyecandy
            .last_row
            .is_none_or(|t| now.saturating_duration_since(t) >= super::ROW_GAP);
        // A flood of traffic fades nothing: it would redraw the screen 30
        // times a second for as long as it lasts.
        let arrived = watch.history > old.history;
        if arrived && !self.eyecandy.row_may_fade(now) {
            return;
        }
        if watch.history > old.history && gap_over {
            let newest = self.eyecandy_newest(|k| match k {
                NodeKey::History(id) => u64::try_from(id.0).ok(),
                _ => None,
            });
            if let Some((n, id)) = newest {
                if self.eyecandy.newest_row.is_none_or(|seen| n > seen) {
                    self.eyecandy.newest_row = Some(n);
                    self.eyecandy.last_row = Some(now);
                    self.eyecandy
                        .start(Kind::NewRow, vec![Target::Node(id)], now);
                }
            }
        } else if watch.history > old.history {
            // Coalesced: the rows of this batch are faded with the next
            // one, so the count must still look new then.
            if let Some(w) = self.eyecandy.watch.as_mut() {
                w.history = old.history;
            }
        }
    }

    /// A tag was added (TAGS): once the row shows it, it is stamped on the
    /// row and on the exchange's line; several rows glow once together. Its
    /// entry in the left panel pulses, as soon as the panel lists it.
    fn eyecandy_tagged(&mut self, now: Instant) {
        let late = |since: Instant| now.saturating_duration_since(since) > TAG_WAIT;
        if let Some((ids, tag, since)) = self.eyecandy.tagged.take() {
            let shows = format!("#{}", crate::tools::proxy::columns::clean(&tag));
            let rows = self.eyecandy_rows(|n| {
                let says = n.description.as_ref();
                matches!(n.key, NodeKey::History(id) if ids.contains(&id))
                    && says.is_some_and(|d| d.text.contains(&shows))
            });
            if rows.is_empty() {
                self.eyecandy.tagged = (!late(since)).then_some((ids, tag, since));
            } else {
                let mut targets: Vec<Target> = rows
                    .into_iter()
                    .map(|t| match t {
                        Target::Node(id) => Target::Tags(id),
                        other => other,
                    })
                    .collect();
                let kind = if ids.len() > 1 {
                    Kind::TagFound
                } else {
                    Kind::TagStamp
                };
                // The exchange beside the list is the selected row's.
                let open = self.eyecandy_rows(|n| {
                    n.state.contains(hexe_core::tree::NodeState::SELECTED)
                        && matches!(n.key, NodeKey::History(id) if ids.contains(&id))
                });
                if !open.is_empty() {
                    targets.push(Target::Button {
                        action: Action::Tag(crate::tags::TagCmd::Edit),
                        bar: false,
                    });
                }
                self.eyecandy.start(kind, targets, now);
                self.eyecandy.tag_entry = Some((crate::tools::proxy::page::tag_key(&tag), now));
            }
        }
        if let Some((key, since)) = self.eyecandy.tag_entry.take() {
            match self.eyecandy_nodes(|n| n.key == key).pop() {
                Some(entry) => self.eyecandy.start(Kind::TagEntry, vec![entry], now),
                None => self.eyecandy.tag_entry = (!late(since)).then_some((key, since)),
            }
        }
    }

    /// The shown list rows that `which` picks.
    fn eyecandy_rows(&self, which: impl Fn(&Node) -> bool) -> Vec<Target> {
        self.eyecandy_nodes(|n| {
            matches!(n.key, NodeKey::History(_)) && n.role == Role::Row && which(n)
        })
    }

    fn eyecandy_nodes(&self, which: impl Fn(&Node) -> bool) -> Vec<Target> {
        let Some(view) = self.ui_view() else {
            return Vec::new();
        };
        let nodes = view.tree().preorder().filter(|n| which(n));
        nodes.map(|n| Target::Node(n.id)).collect()
    }

    /// What the app looks like now, as far as effects care.
    fn eyecandy_watch(&self) -> Watch {
        let title = self
            .active_tool()
            .map(|t| t.focused_title().to_owned())
            .unwrap_or_default();
        Watch {
            history: self.proxy.history.unwrap_or(0),
            held: self.proxy.pending,
            findings: (self.stats.shown.newest_seq, self.stats.shown.unseen),
            signals: self.oast_unseen,
            toast: self.toast.as_ref().map(|t| (t.expires, t.text.clone())),
            focus: (self.active, title),
            overlay: self.overlay.is_some(),
            lens: (self.active, self.lens_shown()),
            row: self.active_tool().and_then(|t| t.selected_row()),
            tip: self.tip_up(),
            asks: self.overlay.as_ref().is_some_and(Overlay::entry_asks),
            tag_found: self
                .active_tool()
                .and_then(|t| crate::tools::sources_of(t).tag_found())
                // Still reading: as before, so its landing is the change.
                .or(self.eyecandy.watch.as_ref().map(|w| w.tag_found))
                .unwrap_or(0),
            open: Thing::ALL
                .into_iter()
                .filter(|t| self.eyecandy_open(*t))
                .collect(),
        }
    }

    /// `thing` is open.
    fn eyecandy_open(&self, thing: Thing) -> bool {
        match thing {
            Thing::Panel => self.rail_shown(),
            Thing::Menu(kind) => {
                matches!(&self.overlay, Some(Overlay::Quick(q)) if q.kind == kind)
            }
            Thing::Entry => self.overlay.as_ref().is_some_and(Overlay::is_entry),
        }
    }

    /// Starts the motions of what opened or closed since the last frame.
    /// What gives way to something else over the screen goes at once, and so
    /// does the panel under an overlay, a view's own dialog or the tutorial.
    /// Under jump mode's labels everything stands still: a label is on the
    /// thing it goes to.
    fn eyecandy_motion(&mut self, was: &[Thing], open: &[Thing], now: Instant) {
        let held = self.eyecandy.take_held();
        let taught = self.tutorial_live() || self.tour_up();
        let asks = self
            .active_tool()
            .and_then(|t| t.modal())
            .is_some_and(|m| m.modal_open());
        let covered = self.overlay.is_some() || self.scry.is_some() || asks || taught;
        let labelled = self.jump.as_ref().is_some_and(|j| j.picking());
        for thing in Thing::ALL {
            let is = open.contains(&thing);
            let at_once = if thing.floats() {
                taught || (!is && covered)
            } else {
                covered
            };
            if at_once || labelled || held.contains(&thing) {
                self.eyecandy.still(thing);
            } else if was.contains(&thing) != is {
                self.eyecandy.go(thing, is, &self.theme, now);
            }
        }
    }

    /// The active view's focus path as node ids, deepest first (the pane
    /// the focus effect sweeps is the first one drawn as a pane).
    fn eyecandy_focus_panes(&self) -> Vec<NodeId> {
        let Some(view) = self.ui_view() else {
            return Vec::new();
        };
        view.focus().iter().rev().map(|n| n.id).collect()
    }

    /// The node of the active view whose key `number` maps to the highest
    /// number, with that number (the newest row of a list).
    fn eyecandy_newest(&self, number: impl Fn(&NodeKey) -> Option<u64>) -> Option<(u64, NodeId)> {
        let view = self.ui_view()?;
        view.tree()
            .preorder()
            .filter_map(|n| number(&n.key).map(|v| (v, n.id)))
            .max_by_key(|(v, _)| *v)
    }

    /// The loop's timer: true when an effect needs a frame (marks dirty).
    pub(crate) fn eyecandy_tick(&mut self, now: Instant) {
        if self.eyecandy.tick(now) {
            self.dirty = true;
        }
    }

    /// `{ui.eyecandy.toggle}`: turns eye candy on or off for this session
    /// (Settings › Display › Eye candy writes it to `config.toml`).
    pub(crate) fn eyecandy_toggle(&mut self) {
        let on = !self.eyecandy.configured();
        let reduced = self.eyecandy.reduced;
        self.eyecandy.configure(on, reduced);
        let text = match (on, self.eyecandy.effective()) {
            (true, true) => "Eye candy on",
            (true, false) => "Eye candy on · reduced motion keeps it off",
            (false, _) => "Eye candy off",
        };
        self.toast(text, crate::toast::ToastLevel::Info);
        self.dirty = true;
    }
}

/// `prefix` followed by a number, as a `Slot` key (`interaction-12`).
fn numbered(key: &NodeKey, prefix: &str) -> Option<u64> {
    match key {
        NodeKey::Slot(s) => s.strip_prefix(prefix)?.parse().ok(),
        _ => None,
    }
}
