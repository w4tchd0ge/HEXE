//! The live-refresh model: the gate, the merge, held and throttled
//! updates, selection and scroll following the entity, the badge, the
//! hint, the press capture, property tests, and a reference view driven
//! end to end with synthetic notices (the pattern the Graph view and the
//! Map card adopt).

use std::time::{Duration, Instant};

use hexe_core::graph::world::components::{Port, Service};
use hexe_core::graph::world::RelKind;
use hexe_core::graph::ComponentMask;
use proptest::prelude::*;

use super::*;
use crate::engine::EngineNotice;

/// A row keyed by its number, carrying a value that may change between
/// answers (a count, a status).
#[derive(Debug, Clone, PartialEq, Eq)]
struct Row {
    key: u32,
    value: u32,
}

impl LiveRow for Row {
    type Key = u32;

    fn key(&self) -> u32 {
        self.key
    }
}

fn rows(keys: &[u32]) -> Vec<Row> {
    keys.iter().map(|&key| Row { key, value: 0 }).collect()
}

fn keys(list: &LiveList<Row>) -> Vec<u32> {
    list.rows().map(|r| r.key).collect()
}

fn notice(version: u64, touched: ComponentMask, building: bool) -> EngineNotice {
    EngineNotice::GraphChanged {
        version,
        touched,
        building,
    }
}

fn services() -> ComponentMask {
    ComponentMask::new().with::<Service>().with_entities()
}

const HOLD: Gesture = Gesture {
    button_down: true,
    ..Gesture::IDLE
};

// ---- the gate ----------------------------------------------------------

#[test]
fn the_gate_refreshes_when_the_version_moves_and_the_mask_meets() {
    let t0 = Instant::now();
    let mut gate = RefreshGate::new(services());
    let svc = notice(5, ComponentMask::new().with::<Service>(), false);
    let ports = notice(6, ComponentMask::new().with::<Port>(), false);
    assert!(gate.on_notice(GraphNotice::of(&svc).unwrap(), t0));
    // The same version again: nothing moved.
    assert!(!gate.on_notice(GraphNotice::of(&svc).unwrap(), t0));
    // Moved, but nothing the view shows.
    assert!(!gate.on_notice(GraphNotice::of(&ports).unwrap(), t0));
    // An older version (a late notice) is not news.
    let old = notice(4, ComponentMask::everything(), false);
    assert!(!gate.on_notice(GraphNotice::of(&old).unwrap(), t0));
    // A rebuild touches everything.
    let rebuilt = notice(9, ComponentMask::everything(), false);
    assert!(gate.on_notice(GraphNotice::of(&rebuilt).unwrap(), t0));
    // Another view's dependencies.
    gate.set_deps(ComponentMask::new().with_relation(RelKind::FoundOn));
    assert!(gate.deps().has_relation(&RelKind::FoundOn));
    let found = notice(
        10,
        ComponentMask::new().with_relation(RelKind::FoundOn),
        false,
    );
    assert!(gate.on_notice(GraphNotice::of(&found).unwrap(), t0));
    assert_eq!(GraphNotice::of(&EngineNotice::FindingsResync), None);
}

#[test]
fn the_end_of_the_build_refreshes_once_and_the_hint_waits_400_ms() {
    let t0 = Instant::now();
    let mut gate = RefreshGate::new(services());
    let quiet = ComponentMask::new().with::<Port>();
    assert!(!gate.on_notice(
        GraphNotice::of(&notice(1, quiet.clone(), true)).unwrap(),
        t0
    ));
    assert!(gate.building());
    assert!(!gate.hint_visible(t0 + Duration::from_millis(399)));
    assert_eq!(gate.hint_due(t0), Some(t0 + HINT_DELAY));
    assert!(gate.hint_visible(t0 + HINT_DELAY));
    // Still building: the start time is the first notice's.
    gate.on_notice(
        GraphNotice::of(&notice(2, quiet.clone(), true)).unwrap(),
        t0 + Duration::from_millis(300),
    );
    assert!(gate.hint_visible(t0 + HINT_DELAY));
    // The end: one refresh, even with nothing the view shows touched, and
    // the hint is gone.
    let end = notice(2, ComponentMask::new(), false);
    assert!(gate.on_notice(GraphNotice::of(&end).unwrap(), t0 + Duration::from_secs(1)));
    assert!(!gate.hint_visible(t0 + Duration::from_secs(2)));
    assert!(!gate.on_notice(GraphNotice::of(&end).unwrap(), t0 + Duration::from_secs(2)));
}

#[test]
fn a_short_build_never_shows_the_hint() {
    let t0 = Instant::now();
    let mut gate = RefreshGate::new(services());
    gate.on_notice(GraphNotice::of(&notice(1, services(), true)).unwrap(), t0);
    gate.on_notice(
        GraphNotice::of(&notice(2, services(), false)).unwrap(),
        t0 + Duration::from_millis(200),
    );
    assert!(!gate.hint_visible(t0 + Duration::from_secs(5)));
    assert_eq!(gate.hint_due(t0), None);
}

#[test]
fn gestures_hold_and_a_wheel_burst_lasts_300_ms() {
    assert!(!Gesture::IDLE.holds());
    for g in [
        Gesture {
            button_down: true,
            ..Gesture::IDLE
        },
        Gesture {
            dragging: true,
            ..Gesture::IDLE
        },
        Gesture {
            wheel: true,
            ..Gesture::IDLE
        },
        Gesture {
            text_entry: true,
            ..Gesture::IDLE
        },
        Gesture {
            dialog: true,
            ..Gesture::IDLE
        },
        Gesture {
            menu: true,
            ..Gesture::IDLE
        },
        Gesture {
            selecting: true,
            ..Gesture::IDLE
        },
    ] {
        assert!(g.holds(), "{g:?}");
    }
    let t0 = Instant::now();
    let mut wheel = WheelBurst::default();
    assert!(!wheel.active(t0));
    wheel.note(t0);
    assert!(wheel.active(t0 + Duration::from_millis(299)));
    assert!(!wheel.active(t0 + WHEEL_HOLD));
    assert_eq!(wheel.ends(t0), Some(t0 + WHEEL_HOLD));
}

// ---- the merge ---------------------------------------------------------

#[test]
fn merge_keeps_survivors_in_place_and_puts_new_rows_in_their_sorted_place() {
    // Services by port: 22, 443, 8080 shown; a scan adds 80 and drops 22.
    let merged = merge::<Row>(
        &[22, 443, 8080],
        rows(&[80, 443, 3000, 8080]),
        Placement::Sorted,
    );
    let got: Vec<u32> = merged.rows.iter().map(|r| r.key).collect();
    assert_eq!(got, [80, 443, 3000, 8080]);
    assert_eq!(merged.new, [true, false, true, false]);
    // A new answer that reorders survivors does not reorder them.
    let merged = merge::<Row>(&[1, 2, 3], rows(&[3, 9, 1, 2]), Placement::Sorted);
    let got: Vec<u32> = merged.rows.iter().map(|r| r.key).collect();
    assert_eq!(got, [1, 2, 3, 9]);
    // Append puts every new row last.
    let merged = merge::<Row>(&[22, 443], rows(&[80, 443, 22]), Placement::Append);
    let got: Vec<u32> = merged.rows.iter().map(|r| r.key).collect();
    assert_eq!(got, [22, 443, 80]);
    // A repeated key keeps its first row.
    let merged = merge::<Row>(&[], rows(&[5, 5, 6]), Placement::Sorted);
    assert_eq!(merged.rows.len(), 2);
}

#[test]
fn survivors_take_their_new_values() {
    let mut list = LiveList::new(Placement::Sorted);
    list.reset(rows(&[1, 2]));
    list.offer(vec![Row { key: 1, value: 7 }, Row { key: 2, value: 8 }]);
    list.tick(Gesture::IDLE, Instant::now());
    let values: Vec<u32> = list.rows().map(|r| r.value).collect();
    assert_eq!(values, [7, 8]);
}

// ---- held and throttled updates ---------------------------------------

#[test]
fn an_update_is_held_through_a_gesture_and_applied_right_after() {
    let t0 = Instant::now();
    let mut list = LiveList::new(Placement::Sorted);
    list.reset(rows(&[1, 2]));
    list.offer(rows(&[1, 2, 3]));
    assert_eq!(list.tick(HOLD, t0), None, "held while the button is down");
    assert_eq!(keys(&list), [1, 2]);
    assert!(list.has_pending());
    let applied = list.tick(Gesture::IDLE, t0).unwrap();
    assert_eq!(applied.added, 1);
    assert_eq!(keys(&list), [1, 2, 3]);
    assert!(!list.has_pending());
}

#[test]
fn at_most_two_refreshes_a_second_and_the_last_one_is_applied() {
    let t0 = Instant::now();
    let mut list = LiveList::new(Placement::Sorted);
    list.reset(rows(&[0]));
    let mut applied = 0;
    // A burst: an answer every 10 ms for a second.
    for i in 1..=100u32 {
        let now = t0 + Duration::from_millis(u64::from(i) * 10);
        list.offer(rows(&(0..=i).collect::<Vec<_>>()));
        if list.tick(Gesture::IDLE, now).is_some() {
            applied += 1;
        }
    }
    assert!(applied <= 3, "{applied} refreshes in one second");
    // The last answer is applied once its gap has passed.
    let due = list.next_due(t0 + Duration::from_secs(1)).unwrap();
    assert!(list.tick(Gesture::IDLE, due).is_some());
    assert_eq!(list.len(), 101);
}

#[test]
fn reset_drops_a_parked_answer() {
    let mut list = LiveList::new(Placement::Sorted);
    list.reset(rows(&[1]));
    list.offer(rows(&[1, 2]));
    list.reset(rows(&[7, 8]));
    assert_eq!(list.tick(Gesture::IDLE, Instant::now()), None);
    assert_eq!(keys(&list), [7, 8]);
    assert_eq!(list.selected(), Some(0));
}

// ---- selection and scroll follow the entity ---------------------------

#[test]
fn the_selected_row_stays_selected_at_the_same_screen_row() {
    let t0 = Instant::now();
    let mut list = LiveList::new(Placement::Sorted);
    list.set_viewport(3);
    list.reset(rows(&[10, 20, 30, 40, 50]));
    list.scroll_to(1);
    list.select(2); // 30, the second screen row
    let screen_row = list.selected().unwrap() - list.scroll();
    // Two rows land above it.
    list.offer(rows(&[5, 10, 15, 20, 30, 40, 50]));
    let applied = list.tick(Gesture::IDLE, t0).unwrap();
    assert_eq!(applied.selection, SelectionChange::Kept);
    assert_eq!(list.selected_key(), Some(30));
    assert_eq!(list.selected().unwrap() - list.scroll(), screen_row);
}

#[test]
fn a_vanished_selection_falls_to_the_nearest_row_above_then_below() {
    let t0 = Instant::now();
    let mut list = LiveList::new(Placement::Sorted);
    list.reset(rows(&[1, 2, 3, 4]));
    list.select(2); // 3
    list.offer(rows(&[1, 4]));
    let applied = list.tick(Gesture::IDLE, t0).unwrap();
    assert_eq!(
        applied.selection,
        SelectionChange::Fell {
            from: 3,
            to: Some(1)
        }
    );
    assert_eq!(list.selected_key(), Some(1));
    // Nothing above: below.
    list.select(0);
    list.offer(rows(&[4]));
    let applied = list.tick(Gesture::IDLE, t0 + APPLY_GAP).unwrap();
    assert_eq!(
        applied.selection,
        SelectionChange::Fell {
            from: 1,
            to: Some(4)
        }
    );
    // Nothing at all.
    list.offer(Vec::new());
    let applied = list.tick(Gesture::IDLE, t0 + APPLY_GAP * 2).unwrap();
    assert_eq!(
        applied.selection,
        SelectionChange::Fell { from: 4, to: None }
    );
    assert_eq!(list.selected(), None);
    assert!(list.is_empty());
    assert_eq!(applied.removed, 1);
}

#[test]
fn without_a_selection_the_top_row_stays_on_top() {
    let mut list = LiveList::new(Placement::Sorted);
    list.set_viewport(2);
    list.reset(rows(&[1, 2, 3, 4]));
    list.selected = None;
    list.scroll_to(2); // 3 on top
    list.offer(rows(&[0, 1, 2, 3, 4]));
    list.tick(Gesture::IDLE, Instant::now());
    assert_eq!(list.row(list.scroll()).map(|r| r.key), Some(3));
}

// ---- new marks and the badge ------------------------------------------

#[test]
fn new_rows_carry_a_mark_until_a_key_or_8_seconds() {
    let t0 = Instant::now();
    let mut list = LiveList::new(Placement::Sorted);
    list.reset(rows(&[1, 3]));
    list.offer(rows(&[1, 2, 3]));
    list.tick(Gesture::IDLE, t0);
    assert!(!list.is_new(0) && list.is_new(1) && !list.is_new(2));
    assert_eq!(list.next_due(t0), Some(t0 + NEW_MARK_FOR));
    list.tick(Gesture::IDLE, t0 + NEW_MARK_FOR);
    assert!(!list.is_new(1), "expired");
    // A key clears them at once.
    list.offer(rows(&[1, 2, 3, 4]));
    list.tick(Gesture::IDLE, t0 + NEW_MARK_FOR + APPLY_GAP);
    assert!(list.is_new(3));
    list.acknowledge();
    assert!(!list.is_new(3));
    // A surviving row keeps its mark through the next refresh.
    list.offer(rows(&[1, 2, 3, 4, 5]));
    list.tick(Gesture::IDLE, t0 + NEW_MARK_FOR + APPLY_GAP * 2);
    list.offer(rows(&[1, 2, 3, 4, 5, 6]));
    list.tick(Gesture::IDLE, t0 + NEW_MARK_FOR + APPLY_GAP * 3);
    assert!(list.is_new(4) && list.is_new(5));
}

#[test]
fn the_badge_counts_unseen_new_rows_off_screen_and_clears_in_view() {
    let t0 = Instant::now();
    let mut list = LiveList::new(Placement::Sorted);
    list.set_viewport(2);
    list.reset(rows(&[10, 20, 30]));
    list.scroll_to(1); // 20, 30 shown; selection on 10 would pull it back
    list.selected = Some(1);
    list.offer(rows(&[5, 10, 20, 30, 40, 50]));
    list.tick(Gesture::IDLE, t0);
    // 20 stays at screen row 0: 5 and 10 above, 40, 50 below.
    assert_eq!(list.row(list.scroll()).map(|r| r.key), Some(20));
    assert_eq!(list.badge(), Badge { above: 1, below: 2 });
    // Scrolling 40 and 50 into view sees them.
    list.scroll_to(list.index_of(&40).unwrap());
    assert_eq!(list.badge(), Badge { above: 1, below: 0 });
    // The badge button: to the first new row, selection unchanged.
    let selected = list.selected_key();
    list.show_new();
    assert_eq!(list.row(list.scroll()).map(|r| r.key), Some(5));
    assert_eq!(list.selected_key(), selected);
    assert!(list.badge().is_empty());
}

// ---- a click acts on the row it pressed --------------------------------

#[test]
fn a_click_acts_on_the_row_under_the_press() {
    let t0 = Instant::now();
    let mut list = LiveList::new(Placement::Sorted);
    list.reset(rows(&[10, 20, 30]));
    assert_eq!(list.press(1), Some(20));
    assert_eq!(list.pressed(), Some(&20));
    // An update lands before the release (the view applied it anyway).
    list.offer(rows(&[5, 10, 20, 30]));
    list.tick(Gesture::IDLE, t0);
    assert_eq!(
        list.row(1).map(|r| r.key),
        Some(10),
        "another row is there now"
    );
    assert_eq!(list.release(), Some((20, Some(2))));
    assert_eq!(list.release(), None, "taken");
    // A pressed row that went away.
    list.press(0);
    list.offer(rows(&[10]));
    list.tick(Gesture::IDLE, t0 + APPLY_GAP);
    assert_eq!(list.release(), Some((5, None)));
}

// ---- properties --------------------------------------------------------

/// Distinct keys in a random order.
fn answer() -> impl Strategy<Value = Vec<u32>> {
    proptest::collection::hash_set(0u32..40, 0..24)
        .prop_flat_map(|set| Just(set.into_iter().collect::<Vec<_>>()).prop_shuffle())
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(256))]

    #[test]
    fn merge_never_reorders_survivors_and_lists_exactly_the_new_answer(
        old in answer(),
        new in answer(),
        append in any::<bool>(),
    ) {
        let placement = if append { Placement::Append } else { Placement::Sorted };
        let merged = merge::<Row>(&old, rows(&new), placement);
        let got: Vec<u32> = merged.rows.iter().map(|r| r.key).collect();
        let mut a = got.clone();
        let mut b = new.clone();
        a.sort_unstable();
        b.sort_unstable();
        prop_assert_eq!(a, b, "exactly the new answer's rows");
        let survivors_now: Vec<u32> = got.iter().copied().filter(|k| old.contains(k)).collect();
        let survivors_before: Vec<u32> = old.iter().copied().filter(|k| new.contains(k)).collect();
        prop_assert_eq!(survivors_now, survivors_before, "survivors keep their order");
        for (key, is_new) in got.iter().zip(&merged.new) {
            prop_assert_eq!(*is_new, !old.contains(key));
        }
    }

    #[test]
    fn the_selection_follows_its_key(
        old in answer(),
        new in answer(),
        pick in 0usize..24,
        viewport in 1usize..8,
    ) {
        let mut list = LiveList::new(Placement::Sorted);
        list.set_viewport(viewport);
        list.reset(rows(&old));
        list.select(pick);
        let before = list.selected_key();
        list.offer(rows(&new));
        let applied = list.tick(Gesture::IDLE, Instant::now()).unwrap();
        match before {
            Some(key) if new.contains(&key) => {
                prop_assert_eq!(list.selected_key(), Some(key));
                prop_assert_eq!(applied.selection, SelectionChange::Kept);
            }
            Some(key) => {
                let fell_to = list.selected_key();
                prop_assert_eq!(applied.selection, SelectionChange::Fell { from: key, to: fell_to });
                prop_assert_eq!(fell_to.is_none(), new.is_empty());
            }
            None => prop_assert!(old.is_empty()),
        }
        if let Some(sel) = list.selected() {
            prop_assert!(sel >= list.scroll() && sel < list.scroll() + viewport, "on screen");
        }
    }

    #[test]
    fn any_chunking_of_held_updates_ends_as_the_last_one(
        start in answer(),
        offers in proptest::collection::vec(answer(), 1..6),
        ticks in proptest::collection::vec(0usize..3, 0..6),
    ) {
        let t0 = Instant::now();
        // Every answer arrives during a gesture, ticked any number of times.
        let mut chunked = LiveList::new(Placement::Sorted);
        chunked.reset(rows(&start));
        for (i, offer) in offers.iter().enumerate() {
            chunked.offer(rows(offer));
            for _ in 0..ticks.get(i).copied().unwrap_or(1) {
                prop_assert_eq!(chunked.tick(HOLD, t0), None);
            }
        }
        chunked.tick(Gesture::IDLE, t0);
        // Only the last answer, applied directly.
        let mut direct = LiveList::new(Placement::Sorted);
        direct.reset(rows(&start));
        direct.offer(rows(offers.last().unwrap()));
        direct.tick(Gesture::IDLE, t0);
        prop_assert_eq!(keys(&chunked), keys(&direct));
        prop_assert_eq!(chunked.selected_key(), direct.selected_key());
        prop_assert_eq!(chunked.scroll(), direct.scroll());
    }

    #[test]
    fn applied_in_any_chunks_the_rows_are_the_last_answers(
        start in answer(),
        offers in proptest::collection::vec((answer(), 0u64..800), 1..8),
    ) {
        // Some intermediate answers are applied (the gap passed), some are
        // replaced while parked: the rows end as the last answer's set.
        let mut now = Instant::now();
        let mut list = LiveList::new(Placement::Sorted);
        list.reset(rows(&start));
        for (offer, wait) in &offers {
            list.offer(rows(offer));
            now += Duration::from_millis(*wait);
            list.tick(Gesture::IDLE, now);
        }
        list.tick(Gesture::IDLE, now + APPLY_GAP);
        let mut a = keys(&list);
        let mut b = offers.last().map(|(o, _)| o.clone()).unwrap_or_default();
        a.sort_unstable();
        b.sort_unstable();
        prop_assert_eq!(a, b);
    }

    #[test]
    fn held_updates_are_never_lost(
        start in answer(),
        steps in proptest::collection::vec((answer(), any::<bool>(), 0u64..400), 1..12),
    ) {
        let mut now = Instant::now();
        let mut list = LiveList::new(Placement::Sorted);
        list.reset(rows(&start));
        let mut last = start.clone();
        for (offer, hold, wait) in &steps {
            list.offer(rows(offer));
            last = offer.clone();
            now += Duration::from_millis(*wait);
            list.tick(if *hold { HOLD } else { Gesture::IDLE }, now);
        }
        // The gesture ends; the view ticks when it is due.
        if let Some(due) = list.next_due(now) {
            now = now.max(due);
        }
        list.tick(Gesture::IDLE, now + APPLY_GAP);
        prop_assert!(!list.has_pending());
        let mut a = keys(&list);
        a.sort_unstable();
        last.sort_unstable();
        prop_assert_eq!(a, last);
    }

    #[test]
    fn with_one_consistent_order_any_chain_of_merges_is_the_last_answer(
        chain in proptest::collection::vec(proptest::collection::btree_set(0u32..40, 0..24), 1..6),
    ) {
        let mut list = LiveList::new(Placement::Sorted);
        let mut now = Instant::now();
        list.reset(Vec::new());
        for answer in &chain {
            list.offer(rows(&answer.iter().copied().collect::<Vec<_>>()));
            now += APPLY_GAP;
            list.tick(Gesture::IDLE, now);
        }
        let last: Vec<u32> = chain.last().unwrap().iter().copied().collect();
        prop_assert_eq!(keys(&list), last);
    }
}

// ---- the reference view ------------------------------------------------

/// A view that shows the services of one host live: the pattern the
/// integration lane follows. It holds a gate and a list, asks its query
/// (here: records the ask) when the gate says so, parks the answer, and
/// applies it from its tick with the gesture it knows.
struct ServicesView {
    gate: RefreshGate,
    list: LiveList<Row>,
    /// Re-asks issued (a real view calls `EngineHandle::graph()`).
    asks: Vec<u64>,
    /// Whether the view's menu is open (one gesture input).
    menu_open: bool,
    /// Mouse button state (another).
    button_down: bool,
    wheel: WheelBurst,
}

impl ServicesView {
    fn open(first: Vec<Row>) -> Self {
        let mut list = LiveList::new(Placement::Sorted);
        list.set_viewport(4);
        list.reset(first);
        Self {
            gate: RefreshGate::new(services()),
            list,
            asks: Vec::new(),
            menu_open: false,
            button_down: false,
            wheel: WheelBurst::default(),
        }
    }

    /// `ToolView::notice`.
    fn notice(&mut self, notice: &EngineNotice, now: Instant) {
        if let Some(n) = GraphNotice::of(notice) {
            if self.gate.on_notice(n, now) {
                self.asks.push(n.version);
            }
        }
    }

    /// The reply to an ask (`EngineNotice::Graph`).
    fn answer(&mut self, rows: Vec<Row>) {
        self.list.offer(rows);
    }

    /// `ToolView::tick`.
    fn tick(&mut self, now: Instant) -> Option<Applied<u32>> {
        let gesture = Gesture {
            button_down: self.button_down,
            menu: self.menu_open,
            wheel: self.wheel.active(now),
            ..Gesture::IDLE
        };
        self.list.tick(gesture, now)
    }

    /// The context-line text (rendering stays a pure read of state).
    fn context_line(&self, now: Instant) -> String {
        let mut parts = Vec::new();
        if self.gate.hint_visible(now) {
            parts.push("↻ reading history".to_owned());
        }
        let badge = self.list.badge();
        if badge.below > 0 {
            parts.push(format!("{} new ↓", badge.below));
        }
        if badge.above > 0 {
            parts.push(format!("{} new ↑", badge.above));
        }
        parts.join(" · ")
    }

    /// The rows as drawn: marker column and key.
    fn lines(&self) -> Vec<String> {
        (0..self.list.len())
            .map(|i| {
                let mark = if self.list.selected() == Some(i) {
                    '▸'
                } else if self.list.is_new(i) {
                    '+'
                } else {
                    ' '
                };
                format!("{mark} {}", self.list.row(i).map_or(0, |r| r.key))
            })
            .collect()
    }
}

#[test]
fn the_reference_view_follows_the_world_without_moving_the_cursor() {
    let t0 = Instant::now();
    let ms = |n: u64| t0 + Duration::from_millis(n);
    let mut view = ServicesView::open(rows(&[22, 443, 8080]));
    view.list.select(1); // 443

    // The world is still reading history; the hint waits 400 ms.
    view.notice(&notice(3, ComponentMask::new().with::<Port>(), true), ms(0));
    assert!(view.asks.is_empty(), "ports are not shown here");
    assert_eq!(view.context_line(ms(100)), "");
    assert_eq!(view.context_line(ms(450)), "↻ reading history");

    // A scan adds port 80 (a service and an entity): one ask.
    view.notice(&notice(4, services(), true), ms(500));
    assert_eq!(view.asks, [4]);
    // The answer arrives while the menu is open: held.
    view.menu_open = true;
    view.answer(rows(&[22, 80, 443, 8080]));
    assert_eq!(view.tick(ms(520)), None);
    assert_eq!(view.lines(), ["  22", "▸ 443", "  8080"]);
    // The menu closes: applied at once. The new row lands above 443, which
    // stays selected on the same screen row (the view scrolls by one).
    view.menu_open = false;
    let applied = view.tick(ms(530)).unwrap();
    assert_eq!(applied.added, 1);
    assert_eq!(view.list.selected_key(), Some(443));
    assert_eq!(view.list.selected().unwrap() - view.list.scroll(), 1);
    assert_eq!(view.lines(), ["  22", "+ 80", "▸ 443", "  8080"]);

    // A click pressed on 8080; a refresh lands before the release (the
    // button is down, so it is held anyway); the click acts on 8080.
    view.button_down = true;
    let at = view.list.index_of(&8080).unwrap();
    view.list.press(at);
    view.notice(&notice(5, services(), true), ms(600));
    view.answer(rows(&[21, 22, 80, 443, 8080]));
    assert_eq!(view.tick(ms(1100)), None, "held while the button is down");
    view.button_down = false;
    assert_eq!(view.list.release().map(|(k, _)| k), Some(8080));
    assert!(view.tick(ms(1100)).is_some(), "applied right after");

    // Ten more rows below the viewport: the badge says so, no reorder.
    view.notice(&notice(6, services(), true), ms(1200));
    let mut many = vec![21, 22, 80, 443, 8080];
    many.extend(9000..9010);
    view.answer(rows(&many));
    assert_eq!(view.tick(ms(1300)), None, "inside the half-second gap");
    let due = view.list.next_due(ms(1300)).unwrap();
    assert_eq!(due, ms(1600));
    view.tick(due).unwrap();
    assert!(view.context_line(due).contains("new ↓"));

    // The build ends: one quiet refresh, the hint goes.
    let end = notice(6, ComponentMask::new(), false);
    view.notice(&end, ms(2000));
    assert_eq!(view.asks, [4, 5, 6, 6]);
    assert!(!view.context_line(ms(2000)).contains("reading history"));
    // A key clears the `+` marks.
    view.list.acknowledge();
    assert!(view.lines().iter().all(|l| !l.starts_with('+')));
}
