//! The Map lens's node card in the Target tool (U9, `docs/ux/map.md`
//! §7–§11): asking for the standing node's card off the UI thread, landing
//! it, the preview's record, drill-in / back / forward with the
//! tree-follows rule, running a row through its ordinary path, the opened
//! exchange hosted in the Map, and the card's keys and clicks.

use std::time::Instant;

use hexe_core::graph::view::EntityRef;
use hexe_core::graph::{NodeId, PivotAction};
use hexe_core::history::HistoryId;

use super::actions::TargetCmd;
use super::card::{build, Act, LandCx, Line};
use super::surface::{RowKind, SKey};
use super::{
    sentence, Target, TargetApi, EX_REQUEST, EX_RESPONSE, SURF_CARD, SURF_PREVIEW, SURF_TREE,
};
use crate::action::{Action, MouseAt};
use crate::engine::graph::EntityReply;
use crate::engine::RequestId;
use crate::hit::HitTarget;
use crate::toast::ToastLevel;
use crate::tools::live::{Gesture, GraphNotice};
use crate::tools::proxy::HistoryApi;
use crate::tools::{AppRequest, ToolCx};

/// The toast while the card on screen is not the standing node's yet.
pub const LOADING_TOAST: &str = "Loading the card · press again when it shows";
/// The toast for a click on a row of a card that has since been replaced.
pub const CARD_CHANGED_TOAST: &str = "The card changed · click the row again";
/// `map.back` with no trail.
pub const NOTHING_BACK_TOAST: &str = "Nothing to go back to";
/// `map.forward` with nothing ahead (QA-2259).
pub const NOTHING_FORWARD_TOAST: &str = "Nothing to go forward to · back first";
/// `map.reveal_value` on a row with no masked value.
pub const NOTHING_MASKED_TOAST: &str = "Nothing masked on this row";
/// The line a click on the `N new ↓` badge carries in its row hit (P6:
/// the badge is a button that scrolls to the first new line).
pub const BADGE_LINE: usize = (u32::MAX - 1) as usize;

impl Target {
    /// True while the card is on screen (beside the tree, its peek, or
    /// opened over the body).
    pub(super) fn card_visible(&self) -> bool {
        self.surface_on()
            && (self.level.has_exchange() || self.surface.peek || self.surface.card_open)
    }

    /// What the card asks the world about for the tree's selected row
    /// (EG5): its host, port or path (the world joins a host's names
    /// itself, P1), and for a method row (`PathAt::method`, P2) that
    /// method's own endpoint.
    pub(super) fn card_ref(&self) -> Option<EntityRef> {
        let node = self.surface_graph_node()?;
        let row = self.surface.selected_row()?;
        if let (RowKind::Path { .. }, Some(m), NodeId::Endpoint { origin, path }) = (
            &row.kind,
            row.at.as_ref().and_then(|a| a.method.as_deref()),
            &node,
        ) {
            if let Ok(r) = EntityRef::parse(&format!("endpoint:{m} {origin}{path}")) {
                return Some(r);
            }
        }
        Some(EntityRef::from_node(node))
    }

    /// Keeps the card on the standing node: follows the tree's selection
    /// (resetting the trail), asks for a missing card and the preview's
    /// record, off the UI thread.
    pub(super) fn card_sync(&mut self, api: Option<&dyn TargetApi>) {
        if !self.surface_on() {
            return;
        }
        let key = self.card_ref();
        if self.card.follow_tree(key) && self.surface_panes.focus() == SURF_PREVIEW {
            self.surface_panes.set_focus(SURF_CARD);
        }
        if !self.card_visible() {
            return;
        }
        let Some(api) = api else { return };
        if let Some(key) = self.card.want() {
            if let Some(id) = api.graph_entity_card(key.clone()) {
                self.card.sent(id, key);
            }
        }
        if let Some(id) = self.card.want_record() {
            let request = HistoryApi::load(api, id);
            self.card.load = Some((request, id));
        }
    }

    /// An `EngineNotice::Entity` for the card: lands it (a live re-ask's
    /// answer is parked and applied between frames, P6, and held while
    /// `held`, the app's [`ToolCx::held`], says so); false if it was not
    /// the card's (the Graph view's, or stale: dropped).
    pub(super) fn card_on_entity(
        &mut self,
        request: RequestId,
        result: &Result<EntityReply, String>,
        api: Option<&dyn TargetApi>,
        now: Instant,
        held: Gesture,
    ) -> bool {
        let Some((key, live)) = self.card.take_reply(request) else {
            return false;
        };
        match result {
            Ok(EntityReply::Card { card, .. }) => {
                let cx = self.land_cx(&key, card, api);
                let mut shown = build(card, &cx);
                shown.key = key;
                if live && self.card.current() {
                    let gesture = self.card_gesture(now, held);
                    self.card.land_live(shown, now, gesture);
                } else {
                    self.card.land(shown);
                }
            }
            Ok(_) => {}
            // A live re-ask that failed keeps the card on screen (the next
            // change asks again); a first read shows the error state.
            Err(e) if live && self.card.current() => {
                tracing::debug!(error = %e, "live card refresh failed");
            }
            Err(e) => self.card.failed(key, e.clone()),
        }
        true
    }

    /// A world-changed notice (P6): the card re-asks its node live when
    /// what changed meets what it shows (gated, at most as often as the
    /// engine coalesces).
    pub(super) fn card_graph_changed(&mut self, n: GraphNotice<'_>, now: Instant) {
        self.card.graph_changed(n, now);
    }

    /// What the user is in the middle of (P6 rule 4): what the app sees
    /// (`held`: a mouse button down, a menu or dialog of the app's open,
    /// [`ToolCx::held`]) and what the Target tool knows (a wheel burst over
    /// the card, a dialog, the filter being typed, the opened exchange whose
    /// text may be being selected).
    pub(super) fn card_gesture(&self, now: Instant, held: Gesture) -> Gesture {
        Gesture {
            wheel: held.wheel || self.card.live.wheel.active(now),
            dialog: held.dialog || self.modal.is_some(),
            text_entry: held.text_entry || self.filter.is_some(),
            selecting: held.selecting || self.card.exchange,
            ..held
        }
    }

    /// The card's live tick (P6): applies a parked answer, expires the
    /// `+` marks, shows the reading-history hint; true when it changed.
    /// `held` is what the app sees ([`Self::card_gesture`]).
    pub(super) fn card_live_tick(&mut self, now: Instant, held: Gesture) -> bool {
        if !self.surface_on() {
            return false;
        }
        let gesture = self.card_gesture(now, held);
        self.card.live_tick(now, gesture)
    }

    /// Lands `card` (a store-half card, wrapped) as if the engine answered
    /// (tests, no engine).
    #[cfg(test)]
    pub(crate) fn card_land_for_test(&mut self, card: hexe_core::graph::Card) {
        self.card_land_entity_for_test(super::card::wrap_old(&card));
    }

    /// Lands a world card as if the engine answered (tests, no engine).
    #[cfg(test)]
    pub(crate) fn card_land_entity_for_test(&mut self, card: hexe_core::graph::view::EntityCard) {
        self.card_sync(None);
        let key = self
            .card
            .standing()
            .cloned()
            .unwrap_or_else(|| card.entity.clone());
        let cx = self.land_cx(&key, &card, None);
        let mut shown = build(&card, &cx);
        shown.key = key;
        self.card.land(shown);
    }

    /// Puts `record` in the card's preview (tests, no engine).
    #[cfg(test)]
    pub(crate) fn card_record_for_test(&mut self, record: hexe_core::history::HistoryRecord) {
        self.card.set_record(Box::new(record));
    }

    /// The card's view state (tests).
    #[cfg(test)]
    pub(crate) fn card_state(&self) -> &super::card::CardState {
        &self.card
    }

    /// The card's view state, mutably (tests).
    #[cfg(test)]
    pub(crate) fn card_state_mut(&mut self) -> &mut super::card::CardState {
        &mut self.card
    }

    /// What the tree knows about the standing node (its exact `Req`, a
    /// host's services' counts).
    fn land_cx(
        &self,
        key: &EntityRef,
        card: &hexe_core::graph::view::EntityCard,
        api: Option<&dyn TargetApi>,
    ) -> LandCx {
        let mut cx = LandCx {
            // QA-2914: opened certificate names stay open over a re-read.
            names_open: self.card.names_open(key),
            ..LandCx::default()
        };
        // P4: a canary's label lives in the Canary tab (read once, here).
        if let Some(api) = api {
            for s in &card.sections {
                for r in &s.rows {
                    if let hexe_core::graph::view::EntityRow::Canary(c) = r {
                        if let Some(label) = api.canary_label(&c.canary) {
                            cx.canary_labels.insert(c.canary.clone(), label);
                        }
                    }
                }
            }
        }
        if !self.card.trail.is_empty() {
            return cx;
        }
        let Some(row) = self.surface.selected_row() else {
            return cx;
        };
        if self.card_ref().as_ref() != Some(key) {
            return cx;
        }
        cx.tree_node = true;
        cx.requests = row.req;
        cx.folder = is_folder(row);
        if let RowKind::Host(hi) = row.kind {
            cx.services = self.surface.service_counts(hi, self.tree.map());
            // QA-2263, QA-2273: the services the tree synthesised from
            // traffic stay listed next to the scanned ones (a host with
            // an import kept only the imported service on its card).
            if let Some(h) = self.surface.tree().hosts.get(hi) {
                cx.traffic_services = h
                    .services
                    .iter()
                    .filter(|s| s.asset.is_none())
                    .map(|s| {
                        let name = s
                            .name
                            .clone()
                            .or_else(|| s.origins.first().map(|o| o.scheme.as_str().to_owned()))
                            .unwrap_or_default();
                        (s.port, name)
                    })
                    .collect();
            }
        }
        cx
    }

    /// The data under the cards changed: the cache goes, the standing
    /// node's card is asked again (the old one stays on screen).
    pub(super) fn card_invalidate(&mut self) {
        // P6: the card on screen is re-read live (undimmed, applied
        // between frames); anything else is asked again as before.
        self.card.refresh_live();
    }

    /// `Enter` in the card on the selected row (§7.3, §8): drill, open,
    /// run through the ordinary path, or toast a disabled row's reason.
    /// Runs nothing while the card on screen is not the standing node's.
    pub(super) fn card_confirm(&mut self, api: Option<&dyn TargetApi>, cx: &mut ToolCx) {
        // The error state: `Enter` reads the card again.
        if self.card.error_here().is_some() {
            self.card_retry(api);
            return;
        }
        if !self.card.current() || self.card.loading() {
            cx.toast(LOADING_TOAST, ToastLevel::Info);
            return;
        }
        let Some(act) = self.card.selected_line().and_then(Line::act).cloned() else {
            return;
        };
        self.card_run(act, api, cx);
    }

    fn card_run(&mut self, act: Act, api: Option<&dyn TargetApi>, cx: &mut ToolCx) {
        match act {
            Act::Drill { node, title } => self.drill(node, title, api, cx),
            Act::Request(_) => self.open_exchange(cx),
            Act::Finding(id) => run_pivot(PivotAction::OpenFinding(id), cx),
            Act::Run(p) => {
                // A Send/Scan row acts on the previewed request (its label
                // names it).
                let subject = self.card.subject();
                let action = match (p.action, subject) {
                    (PivotAction::SendToRecast(_), Some(id)) => PivotAction::SendToRecast(id),
                    (PivotAction::SendToRitual(_), Some(id)) => PivotAction::SendToRitual(id),
                    (PivotAction::SendToScry(_), Some(id)) => PivotAction::SendToScry(id),
                    (PivotAction::RevealInsertion(_), Some(id)) => PivotAction::RevealInsertion(id),
                    (a, _) => a,
                };
                run_pivot(action, cx);
            }
            // QA-2979: a tool still being looked for says why it waits;
            // the card is asked again when the check ends.
            Act::Disabled(why) if why.ends_with(hexe_core::graph::TOOL_CHECKING) => cx.toast(
                format!("{} · the row updates when done", sentence(&why)),
                ToastLevel::Info,
            ),
            Act::Disabled(why) => cx.toast(sentence(&why), ToastLevel::Info),
            Act::Traffic | Act::MoreRequests => self.command(TargetCmd::MapShowInTraffic, api, cx),
            Act::MoreFindings => run_id("findings.show", cx),
            Act::Urls => {
                self.sync_pins();
                self.command(TargetCmd::UrlsOpen, api, cx);
            }
            // Playtest F4: that job, selected, its output shown.
            Act::Job(id) => cx.request(AppRequest::ShowJob(hexe_core::jobs::JobId(id))),
            // MAP-03: the row unfolds its whole command under it (or
            // says the file recorded none); `Enter` again folds it.
            Act::Import => {
                self.card.toggle_unfold();
            }
            // P4: the canary opens in the Canary tab (the tab cannot pick
            // a hit by endpoint, so only the tab opens).
            Act::Canary(_) => run_id("canary.show", cx),
            // EG5b: the Tags / Note row opens its dialog on this card's entity.
            Act::Edit(cmd) => {
                if let Some(entity) = self.card.shown.as_ref().map(|s| s.key.clone()) {
                    cx.request(AppRequest::EditEntity { cmd, entity });
                }
            }
            // Playtest I3: a certificate name opens its menu (the copies).
            Act::CertName { .. } => run_id("nav.context_menu", cx),
            // QA-2914: `+N more` lists every name, `show fewer` folds.
            Act::Names { .. } => {
                self.card.toggle_names();
            }
        }
    }

    /// Re-centres the Map on `node` (§8): a node in the tree selects its
    /// row (ancestors open; the trail resets); any other grows the trail.
    fn drill(
        &mut self,
        node: EntityRef,
        title: String,
        api: Option<&dyn TargetApi>,
        cx: &mut ToolCx,
    ) {
        // A host or service (old node or entity) is its tree row.
        if let Some(key) = node.to_node().and_then(|n| self.tree_key_of(&n)) {
            if self.surface.reveal(key) {
                self.surface_rebuild(api, Some(cx));
            }
            self.sync_pins();
            return;
        }
        if matches!(
            node.node(),
            Some(NodeId::Request(_) | NodeId::Finding(_) | NodeId::InsertionPoint { .. })
        ) {
            return;
        }
        if self.card.push(node, title) {
            self.card_sync(api);
        }
    }

    /// The tree key of a host, service or endpoint node (`None`: not in the
    /// tree, or another kind).
    fn tree_key_of(&self, node: &NodeId) -> Option<SKey> {
        match node {
            NodeId::Host(h) => self.surface.host_key_named(h),
            NodeId::Service { host, port } => {
                let mut k = self.surface.host_key_named(host)?;
                k.port = Some(*port);
                Some(k)
            }
            NodeId::Endpoint { .. } => None,
            _ => None,
        }
    }

    /// Opens the previewed request's exchange over the body (§7.5).
    fn open_exchange(&mut self, cx: &mut ToolCx) {
        if self.card.subject().is_none() {
            cx.toast("No request here", ToastLevel::Info);
            return;
        }
        self.card.exchange = true;
        self.card.exchange_pane = 0;
    }

    /// `Esc` in the card: closes the exchange, leaves the preview, goes
    /// back one node, else gives the tree the focus (and closes an opened
    /// card under 100 cells).
    pub(super) fn card_cancel(&mut self, api: Option<&dyn TargetApi>) {
        if self.card.exchange {
            self.card.exchange = false;
            return;
        }
        if self.surface_panes.focus() == SURF_PREVIEW {
            self.surface_panes.set_focus(SURF_CARD);
            return;
        }
        if self.card.back() {
            self.card_sync(api);
            return;
        }
        self.surface.card_open = false;
        self.surface_panes.set_focus(SURF_TREE);
    }

    /// Back / forward / a crumb (`map.back`, `map.forward`, `GRAPH_CRUMB`
    /// for the card).
    pub(super) fn card_nav(
        &mut self,
        cmd: TargetCmd,
        api: Option<&dyn TargetApi>,
        cx: &mut ToolCx,
    ) {
        let moved = match cmd {
            TargetCmd::MapBack => self.card.back(),
            TargetCmd::MapForward => self.card.forward(),
            TargetCmd::MapCrumb(d) => self.card.go_to_depth(d),
            _ => false,
        };
        if moved {
            self.card.exchange = false;
            self.card_sync(api);
        } else if cmd == TargetCmd::MapBack {
            cx.toast(NOTHING_BACK_TOAST, ToastLevel::Info);
        } else if cmd == TargetCmd::MapForward {
            // QA-2259: forward has its own words.
            cx.toast(NOTHING_FORWARD_TOAST, ToastLevel::Info);
        }
    }

    /// `map.reveal_value` on the selected row, or a click on a masked
    /// row's note (`MapRevealAt`, keyed by the card it was drawn for):
    /// shows the row's masked values for the session, or masks them again
    /// (QA-2253). The raw bytes never change; they stay in the request.
    pub(super) fn card_reveal(&mut self, cmd: TargetCmd, cx: &mut ToolCx) {
        let line = match cmd {
            TargetCmd::MapRevealAt(row) => {
                let (gen, i) = super::card::row_of_hit(row);
                let Some(i) = self.card.remap(gen, i) else {
                    cx.toast(CARD_CHANGED_TOAST, ToastLevel::Info);
                    return;
                };
                self.surface_panes.set_focus(SURF_CARD);
                self.card.select(i);
                Some(i)
            }
            _ => self.card.sel,
        };
        match line.and_then(|i| self.card.toggle_reveal(i)) {
            Some(_) => {}
            None => cx.toast(NOTHING_MASKED_TOAST, ToastLevel::Info),
        }
    }

    /// Reads the standing node's card again after it failed.
    pub(super) fn card_retry(&mut self, api: Option<&dyn TargetApi>) {
        if self.card.retry() {
            self.surface_panes.set_focus(SURF_CARD);
            self.card_sync(api);
        }
    }

    /// The card's status hints: the verb follows the selected row (`run`
    /// on a row `Enter` runs, `why` on a disabled one, `open` otherwise;
    /// `retry` on the error state; U9 fix round, from the live keymap).
    pub(super) fn card_hints(&self) -> &'static [crate::tools::Hint] {
        if self.card.error_here().is_some() {
            return super::SURFACE_CARD_RETRY_HINTS;
        }
        let line = self.card.selected_line();
        match line.and_then(Line::act) {
            Some(Act::Run(_)) => super::SURFACE_CARD_RUN_HINTS,
            // MAP-03: an import row unfolds (`more`) and folds (`fold`).
            Some(Act::Import) if self.card.sel.is_some_and(|i| self.card.is_unfolded(i)) => {
                CARD_FOLD_HINTS
            }
            Some(Act::Import) => CARD_UNFOLD_HINTS,
            Some(Act::Disabled(_)) => super::SURFACE_CARD_WHY_HINTS,
            Some(Act::CertName { .. }) => CARD_NAME_HINTS,
            Some(Act::Names { open: false }) => CARD_NAMES_MORE_HINTS,
            Some(Act::Names { open: true }) => CARD_NAMES_FEWER_HINTS,
            _ if line.and_then(Line::mask).is_some() => super::SURFACE_CARD_MASKED_HINTS,
            _ => super::SURFACE_CARD_HINTS,
        }
    }

    /// The card's (and its preview's and the opened exchange's) actions
    /// while it has focus; false to let the tree's routing see them.
    pub(super) fn card_dispatch(
        &mut self,
        action: &Action,
        api: Option<&dyn TargetApi>,
        cx: &mut ToolCx,
    ) -> bool {
        if self.card.exchange {
            return self.exchange_dispatch(action, api, cx);
        }
        let preview = self.surface_panes.focus() == SURF_PREVIEW;
        // A find field of the preview's panes has the keys (Enter, Esc
        // and Tab are the bar's).
        if preview && self.bar_typing() && self.message_dispatch(action, cx) {
            return true;
        }
        // P6 rule 6: the next key clears the `+` marks.
        self.card.acknowledge();
        match action {
            Action::Cancel => self.card_cancel(api),
            Action::Confirm if preview => self.open_exchange(cx),
            // Enter in the preview's panes (the editor's context hands it
            // on as a key; they are read-only) opens the exchange too.
            Action::Key(c)
                if preview
                    && c.key == crate::keymap::chord::Key::Enter
                    && c.mods == crate::keymap::Mods::NONE =>
            {
                self.open_exchange(cx)
            }
            Action::Confirm => self.card_confirm(api, cx),
            Action::View(v) => return self.preview_view(*v, cx),
            Action::MessageView { response, view } => {
                return self.preview_pane_view(*response, *view, cx)
            }
            // Out of the brief glance the preview is the message role's
            // panes: the caret, a selection, a drag and the exchange verbs
            // are theirs.
            Action::Drag { .. } | Action::DragEnd { .. } if self.card.preview_panes().is_some() => {
                return self.message_dispatch(action, cx)
            }
            _ if preview && self.card.preview_panes().is_some() => {
                return self.message_dispatch(action, cx)
            }
            Action::ScrollUp | Action::ScrollDown | Action::PageUp | Action::PageDown
                if preview =>
            {
                let (d, n) = match action {
                    Action::ScrollUp => (-1, 1),
                    Action::ScrollDown => (1, 1),
                    Action::PageUp => (-10, 10),
                    _ => (10, 10),
                };
                let _ = n;
                self.preview_scroll(d);
            }
            Action::ScrollUp => self.card.move_by(-1),
            Action::ScrollDown => self.card.move_by(1),
            Action::PageUp => self.card.move_by(-10),
            Action::PageDown => self.card.move_by(10),
            Action::ScrollTop => self.card.move_by(i64::MIN / 2),
            Action::ScrollBottom => self.card.move_by(i64::MAX / 2),
            _ => return false,
        }
        true
    }

    /// The wheel over the preview (or the opened exchange's viewers).
    pub(super) fn card_preview_wheel(&mut self, over: usize, d: i32, cx: &mut ToolCx) {
        if self.card.exchange || self.card.preview_panes().is_some() {
            // The message under the pointer, else the focused one.
            let pane = match over {
                EX_REQUEST => 0,
                EX_RESPONSE => 1,
                _ => self.card.exchange_pane,
            };
            if let Some(p) = self
                .card
                .subject_loaded_mut()
                .and_then(|l| l.pane_mut(pane))
            {
                let a = if d < 0 {
                    Action::ScrollUp
                } else {
                    Action::ScrollDown
                };
                for _ in 0..d.unsigned_abs().min(50) {
                    p.handle(&a, cx);
                }
            }
            return;
        }
        self.preview_scroll(d);
    }

    /// Scrolls the preview's request (and response) brief by `d` lines.
    fn preview_scroll(&mut self, d: i32) {
        let Some(id) = self.card.subject() else {
            return;
        };
        let lines = self.card.loaded_for(id).map_or(0, |l| {
            crate::tools::brief::line_count(
                l.request.editor().message(),
                &hexe_core::http::brief::FoldList::default(),
            )
        });
        self.card.peek.scroll_by(0, d, lines, Some(id));
        let rlines = self
            .card
            .loaded_for(id)
            .and_then(|l| l.response.as_ref())
            .map_or(0, |e| {
                crate::tools::brief::line_count(
                    e.editor().message(),
                    &hexe_core::http::brief::FoldList::default(),
                )
            });
        self.card.peek.scroll_by(1, d, rlines, Some(id));
    }

    /// The preview's switch (one for both messages): `brief` is the
    /// glance (Traffic's peek component, §7.5); `raw` and `hex` show both
    /// messages through the message role's panes in that view, `decoded`
    /// the response's decoded view.
    fn preview_view(&mut self, v: crate::action::ViewCmd, cx: &mut ToolCx) -> bool {
        use crate::action::ViewCmd;
        use crate::tools::peek::PeekView;
        match v {
            ViewCmd::Peek => return false,
            ViewCmd::Brief => {
                self.card.peek.view = PeekView::Brief;
                self.card.exchange_pane = 0;
            }
            ViewCmd::Raw | ViewCmd::Hex | ViewCmd::Decoded | ViewCmd::Pretty => {
                self.card.peek.view = PeekView::Raw;
                let Some(l) = self.card.subject_loaded_mut() else {
                    return true;
                };
                // `decoded` is the response's; with none recorded the
                // request's pane says so.
                let only_response = v == ViewCmd::Decoded && l.response.is_some();
                for response in [false, true] {
                    if only_response && !response {
                        continue;
                    }
                    if let Some(p) = l.pane_mut(usize::from(response)) {
                        p.handle(&Action::MessageView { response, view: v }, cx);
                    }
                }
            }
        }
        true
    }

    /// A view switch item of one previewed message (its node's `view.*`):
    /// the request's `brief` is the glance, any other leaves it.
    fn preview_pane_view(
        &mut self,
        response: bool,
        view: crate::action::ViewCmd,
        cx: &mut ToolCx,
    ) -> bool {
        use crate::tools::peek::PeekView;
        if !response && view == crate::action::ViewCmd::Brief {
            self.card.peek.view = PeekView::Brief;
            return true;
        }
        let Some(p) = self
            .card
            .subject_loaded_mut()
            .and_then(|l| l.pane_mut(usize::from(response)))
        else {
            return false;
        };
        let took = p.handle(&Action::MessageView { response, view }, cx);
        if took {
            self.card.peek.view = PeekView::Raw;
        }
        took
    }

    /// The opened exchange's keys: `Esc` back, `Tab` between the messages,
    /// a view switch item to its side's viewer, a drag to the viewer it
    /// began in, the rest to the focused one (the message role's panes).
    fn exchange_dispatch(
        &mut self,
        action: &Action,
        api: Option<&dyn TargetApi>,
        cx: &mut ToolCx,
    ) -> bool {
        // A find field of the focused viewer has the keys (Enter, Esc and
        // Tab are the bar's).
        if self.bar_typing() && self.message_dispatch(action, cx) {
            return true;
        }
        match action {
            Action::Cancel => {
                self.card_cancel(api);
                return true;
            }
            Action::FocusNext | Action::FocusPrev => {
                self.card.exchange_pane = 1 - self.card.exchange_pane.min(1);
                return true;
            }
            _ => {}
        }
        self.message_dispatch(action, cx)
    }

    /// The find field of the shown message with the keys.
    pub(super) fn bar_field(&mut self) -> Option<crate::ui::roles::field::TextField<'_>> {
        if !self.bar_typing() {
            return None;
        }
        let first = self.card.exchange_pane == 0;
        let l = self.card.subject_loaded_mut()?;
        if first {
            l.request.text_field()
        } else {
            l.response.as_mut()?.text_field()
        }
    }

    /// True while a find field of the focused message pane (the opened
    /// exchange's, or the preview's out of its glance) has the keys.
    pub(super) fn bar_typing(&self) -> bool {
        if !self.card.exchange && self.card.preview_panes().is_none() {
            return false;
        }
        let pane = self.card.exchange_pane;
        self.card
            .subject()
            .and_then(|id| self.card.loaded_for(id))
            .and_then(|l| {
                if pane == 0 {
                    Some(&l.request)
                } else {
                    l.response.as_ref()
                }
            })
            .is_some_and(|p| p.typing())
    }

    /// An action on the shown exchange's panes (the opened exchange, or
    /// the preview out of its glance): a view switch item to its side, a
    /// drag to the pane it began in, the rest to the focused one.
    pub(super) fn message_dispatch(&mut self, action: &Action, cx: &mut ToolCx) -> bool {
        let pane = match action {
            Action::MessageView { response, .. } => usize::from(*response),
            // A press on a viewer's bottom bar: the keys go there.
            Action::PaneFind { response, .. } => {
                self.card.exchange_pane = usize::from(*response);
                if !self.card.exchange {
                    self.surface_panes.set_focus(SURF_PREVIEW);
                }
                usize::from(*response)
            }
            Action::Drag { from, .. } | Action::DragEnd { from, .. } => match from.target {
                Some(HitTarget::Pane { pane, .. }) if pane == EX_REQUEST => 0,
                Some(HitTarget::Pane { pane, .. }) if pane == EX_RESPONSE => 1,
                _ => return false,
            },
            _ => self.card.exchange_pane,
        };
        let Some(l) = self.card.subject_loaded_mut() else {
            return false;
        };
        if matches!(action, Action::ShowInTraffic) {
            return l.exchange().run(action, cx);
        }
        l.pane_mut(pane).is_some_and(|p| p.handle(action, cx))
    }

    /// A click in the card, its preview or the opened exchange; false when
    /// it is not theirs.
    pub(super) fn card_click(
        &mut self,
        at: &MouseAt,
        double: bool,
        api: Option<&dyn TargetApi>,
        cx: &mut ToolCx,
    ) -> bool {
        match &at.target {
            Some(HitTarget::Row {
                pane: SURF_CARD,
                row,
                ..
            }) => {
                self.close_filter(true);
                self.surface_panes.set_focus(SURF_CARD);
                // QA-2250: the row was drawn for card generation `gen`; a
                // card that landed since (another node, or the same node
                // re-read with rows moved) is not what was clicked.
                let (gen, i) = super::card::row_of_hit(*row);
                // P6: the `N new ↓` badge scrolls to the first new line.
                if i == BADGE_LINE {
                    self.card.show_new();
                    return true;
                }
                // P6 rule 3: a live refresh between the frame and the
                // click moved the line: the click acts on the line seen.
                let Some(i) = self.card.remap(gen, i) else {
                    cx.toast(CARD_CHANGED_TOAST, ToastLevel::Info);
                    return true;
                };
                self.card.acknowledge();
                let was = self.card.sel == Some(i);
                if !self.card.select(i) {
                    return true;
                }
                let act = self.card.selected_line().and_then(Line::act).cloned();
                // An action row runs on a click (a button); a node,
                // request or finding row is selected first, then opened by
                // a second click or a double click (§11).
                let runs_now = matches!(
                    act,
                    Some(
                        Act::Run(_)
                            | Act::Disabled(_)
                            | Act::Traffic
                            | Act::MoreRequests
                            | Act::MoreFindings
                            | Act::Urls
                            | Act::Job(_)
                            | Act::Canary(_)
                            | Act::Edit(_)
                            | Act::Names { .. }
                    )
                );
                if runs_now || double || was {
                    self.card_confirm(api, cx);
                }
                true
            }
            Some(HitTarget::Pane { pane, .. })
                if *pane == SURF_PREVIEW
                    || *pane == crate::tools::peek::PANE_REQUEST
                    || *pane == crate::tools::peek::PANE_RESPONSE =>
            {
                self.surface_panes.set_focus(SURF_PREVIEW);
                if double {
                    self.open_exchange(cx);
                }
                true
            }
            Some(HitTarget::Pane { pane, .. }) if *pane == EX_REQUEST || *pane == EX_RESPONSE => {
                if !self.card.exchange {
                    // The preview's panes: the click focuses the preview,
                    // a double click opens the exchange as on the glance.
                    self.surface_panes.set_focus(SURF_PREVIEW);
                    if double {
                        self.open_exchange(cx);
                        return true;
                    }
                }
                self.card.exchange_pane = usize::from(*pane == EX_RESPONSE);
                let pane = self.card.exchange_pane;
                if let Some(p) = self
                    .card
                    .subject_loaded_mut()
                    .and_then(|l| l.pane_mut(pane))
                {
                    p.point_at(at.column, at.row);
                }
                true
            }
            _ => false,
        }
    }

    /// The opened exchange's editor geometry, from the frame.
    pub(super) fn card_editor_view(&mut self, pane: usize, view: crate::editor::EditorView) {
        let Some(l) = self.card.subject_loaded_mut() else {
            return;
        };
        let k = match pane {
            EX_REQUEST => 0,
            EX_RESPONSE => 1,
            _ => return,
        };
        if let Some(p) = l.pane_mut(k) {
            p.set_layout(view);
        }
    }

    /// Send and copy verbs on an endpoint's previewed request (§6: the
    /// card's selected request, else the newest); false when the card has
    /// no request to act on.
    pub(super) fn card_request_action(&mut self, action: &Action, cx: &mut ToolCx) -> bool {
        if !matches!(action, Action::SendToRecast | Action::SendToRitual) {
            return false;
        }
        let Some(id) = self.card.subject().filter(|_| self.card.current()) else {
            return false;
        };
        let Some(l) = self.card.loaded_for(id) else {
            cx.toast(format!("Loading #{}…", id.0), ToastLevel::Info);
            return true;
        };
        let s = &l.record.summary;
        let target = hexe_core::net::Target::new(s.scheme, s.host.clone(), s.port);
        let request = l.record.request.clone();
        match action {
            Action::SendToRecast => cx.request(AppRequest::SendToRecast { request, target }),
            _ => cx.request(AppRequest::SendToRitual {
                request,
                target,
                positions: Vec::new(),
            }),
        }
        true
    }

    /// The card's facts the tutorial reads (`selection is`, `view is`).
    pub(super) fn card_view_name(&self) -> &'static str {
        if self.card.exchange {
            "exchange"
        } else {
            ""
        }
    }

    /// The previewed request's id (the exchange header).
    pub(super) fn card_subject(&self) -> Option<HistoryId> {
        self.card.subject()
    }
}

/// A folder row (QA-EG5-5): a path row that no request reached itself
/// (no methods of its own, not an unseen found path) with requests below.
pub(super) fn is_folder(row: &super::surface::Row) -> bool {
    matches!(row.kind, RowKind::Path { .. })
        && !row.unseen
        && row.req.is_some_and(|n| n > 0)
        && row.at.as_ref().is_some_and(|a| {
            a.method.is_none() && a.found_by.is_none() && a.methods.trim().is_empty()
        })
}

/// Runs `pivot` through the app's ordinary pivot path (never sends: a
/// Send pivot opens a preloaded tab; an Orchestrate one goes to the Run ▸
/// runner's confirm).
fn run_pivot(pivot: PivotAction, cx: &mut ToolCx) {
    cx.request(AppRequest::Run(Box::new(Action::Pivot(Box::new(pivot)))));
}

/// The card's hints on a folded import row (`Enter` unfolds its command,
/// MAP-03).
const CARD_UNFOLD_HINTS: &[crate::tools::Hint] = &[
    crate::tools::Hint::new(Action::Confirm, "more"),
    crate::tools::Hint::new(Action::Cancel, "back").kept(),
    crate::tools::Hint::new(Action::Target(TargetCmd::MapShowInTraffic), "traffic"),
    crate::tools::HINT_PIVOT,
];

/// The card's hints on an unfolded import row (`Enter` folds it again).
const CARD_FOLD_HINTS: &[crate::tools::Hint] = &[
    crate::tools::Hint::new(Action::Confirm, "fold"),
    crate::tools::Hint::new(Action::Cancel, "back").kept(),
    crate::tools::Hint::new(Action::Target(TargetCmd::MapShowInTraffic), "traffic"),
    crate::tools::HINT_PIVOT,
];

/// The card's hints on a certificate name (playtest I3: `Enter` opens
/// the copies).
const CARD_NAME_HINTS: &[crate::tools::Hint] = &[
    crate::tools::Hint::new(Action::Confirm, "copy…"),
    crate::tools::Hint::new(Action::Cancel, "back").kept(),
    crate::tools::HINT_PIVOT,
];

/// The card's hints on the `+N more` row of the certificate names
/// (QA-2914: `Enter` lists every name).
const CARD_NAMES_MORE_HINTS: &[crate::tools::Hint] = &[
    crate::tools::Hint::new(Action::Confirm, "show all"),
    crate::tools::Hint::new(Action::Cancel, "back").kept(),
    crate::tools::HINT_PIVOT,
];

/// The card's hints on the `show fewer` row under the opened names.
const CARD_NAMES_FEWER_HINTS: &[crate::tools::Hint] = &[
    crate::tools::Hint::new(Action::Confirm, "fold"),
    crate::tools::Hint::new(Action::Cancel, "back").kept(),
    crate::tools::HINT_PIVOT,
];

/// Runs the action with id `id` as if the user had.
fn run_id(id: &str, cx: &mut ToolCx) {
    if let Some(a) = Action::from_id(id) {
        cx.request(AppRequest::Run(Box::new(a)));
    }
}
