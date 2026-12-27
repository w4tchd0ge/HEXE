//! Scry tests: items and picks, comparing inline and through a fake
//! engine (stale replies, no engine yet, failures), stepping through
//! differences, the lists by key, then the whole UI through the testkit
//! (send-to from every source, mouse, menus, synced scrolling, snapshots
//! in colour, 16 colours and no colour) and one run on the real engine.

use crate::tools::Sources as _;
use std::cell::RefCell;
use std::time::Duration;

use hexe_core::compare::{ChangeKind, Mode, Side};
use hexe_core::http::{HttpMessage, Span};

use super::actions::ScryCmd;
use super::*;
use crate::action::Action;
use crate::engine::compare::{CompareJob, INLINE_MAX};
use crate::testkit::{assert_screen, App};
use crate::theme::Depth;
use crate::tools::tab::TabId;
use crate::tools::{AppRequest, CompareSource, Handled, ToolCx, ToolId, ToolView};

/// Records jobs; ids count up from 1.
#[derive(Default)]
struct FakeApi {
    jobs: RefCell<Vec<CompareJob>>,
}

impl ScryApi for FakeApi {
    fn compare(&self, job: CompareJob) -> RequestId {
        let mut jobs = self.jobs.borrow_mut();
        jobs.push(job);
        u64::try_from(jobs.len()).unwrap_or(u64::MAX)
    }
}

impl FakeApi {
    fn count(&self) -> usize {
        self.jobs.borrow().len()
    }

    /// Runs job `id` as the engine would.
    fn answer(&self, id: RequestId) -> Result<Box<Comparison>, String> {
        let jobs = self.jobs.borrow();
        let i = usize::try_from(id).unwrap_or(usize::MAX) - 1;
        jobs[i].run().map(Box::new).map_err(|e| e.to_string())
    }
}

const REQ_A: &str = "GET /account?id=17 HTTP/1.1\r\nHost: shop.test\r\nCookie: s=abc123\r\n\r\n";
const REQ_B: &str = "GET /account?id=18 HTTP/1.1\r\nHost: shop.test\r\nCookie: s=zz9\r\n\r\n";

fn act_with(c: &mut Scry, api: Option<&dyn ScryApi>, action: Action) -> Vec<AppRequest> {
    let mut cx = ToolCx::default();
    c.handle_with(&action, api, &mut cx);
    cx.take_requests()
}

fn act(c: &mut Scry, action: Action) -> Vec<AppRequest> {
    act_with(c, None, action)
}

fn cmd(c: &mut Scry, k: ScryCmd) -> Vec<AppRequest> {
    act(c, Action::Scry(k))
}

fn toasts(reqs: &[AppRequest]) -> Vec<String> {
    reqs.iter()
        .filter_map(|r| match r {
            AppRequest::Toast(t, _) | AppRequest::ToastWithKeys(t, _) => Some(t.clone()),
            _ => None,
        })
        .collect()
}

fn add(c: &mut Scry, text: &str) -> u32 {
    c.add(
        HttpMessage::request(text.as_bytes().to_vec()),
        "test".into(),
    )
    .0
}

fn two(a: &str, b: &str) -> Scry {
    let mut c = Scry::default();
    add(&mut c, a);
    add(&mut c, b);
    c
}

/// The selected (or caret) span of diff side `side`.
fn selection(c: &Scry, side: usize) -> Option<Span> {
    c.shown()?.editor(side)?.selection()
}

// ---- items and picks ----------------------------------------------------------

#[test]
fn sending_picks_the_two_newest() {
    let mut c = Scry::default();
    assert_eq!(add(&mut c, "a"), 1);
    assert_eq!((c.picked(0), c.picked(1)), (Some(1), None));
    add(&mut c, "b");
    assert_eq!((c.picked(0), c.picked(1)), (Some(1), Some(2)));
    add(&mut c, "c");
    assert_eq!((c.picked(0), c.picked(1)), (Some(2), Some(3)));
    assert_eq!(c.items()[2].label, "test");
}

#[test]
fn the_oldest_item_goes_past_the_cap() {
    let mut c = Scry::default();
    for i in 0..MAX_ITEMS + 3 {
        add(&mut c, &format!("item {i}"));
    }
    assert_eq!(c.items().len(), MAX_ITEMS);
    assert_eq!(c.items()[0].id, 4, "#1..#3 dropped");
    assert_eq!(c.picked(1), Some(u32::try_from(MAX_ITEMS + 3).unwrap_or(0)));
}

#[test]
fn previews_are_safe_first_lines() {
    assert_eq!(preview(b"GET / HTTP/1.1\r\nHost: x"), "GET / HTTP/1.1");
    assert_eq!(preview(b"a\x1b[31mb\tc"), "a·[31mb·c");
    assert_eq!(preview("x\u{202e}y".as_bytes()), "x·y");
    assert_eq!(preview(&[0xff, b'a']), "\u{fffd}a");
}

/// H3 UX #2: a status line drops its protocol so responses differ in the
/// first cells; requests (and lines that only look like one) stay whole.
#[test]
fn previews_drop_the_protocol_of_a_status_line() {
    assert_eq!(preview(b"HTTP/1.1 200 OK\r\nX: y"), "200 OK");
    assert_eq!(preview(b"HTTP/2 404 Not Found"), "404 Not Found");
    assert_eq!(preview(b"GET / HTTP/1.1"), "GET / HTTP/1.1");
    assert_eq!(preview(b"HTTP/1.1"), "HTTP/1.1", "no space: kept");
    assert_eq!(preview(b"HTTP/1.1 "), "");
}

#[test]
fn list_keys_move_the_pick_and_enter_compares_words() {
    let mut c = two("one", "two");
    add(&mut c, "three");
    // List 1 is focused: up moves its pick from #2 to #1.
    act(&mut c, Action::ScrollUp);
    assert_eq!(c.picked(0), Some(1));
    act(&mut c, Action::ScrollUp);
    assert_eq!(c.picked(0), Some(1), "clamped at the top");
    act(&mut c, Action::ScrollBottom);
    assert_eq!(c.picked(0), Some(3));
    act(&mut c, Action::ScrollTop);
    // Tab to list 2, which keeps its own pick.
    act(&mut c, Action::FocusNext);
    act(&mut c, Action::ScrollUp);
    assert_eq!((c.picked(0), c.picked(1)), (Some(1), Some(2)));
    act(&mut c, Action::Confirm);
    let s = c.shown().unwrap_or_else(|| panic!("compared"));
    assert_eq!(s.ids, [1, 2]);
    assert_eq!(s.result.mode, Mode::Words);
}

#[test]
fn a_paste_into_a_list_adds_an_item() {
    let mut c = Scry::default();
    let reqs = act(&mut c, Action::Paste("pasted bytes".into()));
    assert_eq!(toasts(&reqs), ["Added #1"]);
    assert_eq!(c.items()[0].label, "Pasted");
    assert_eq!(c.items()[0].msg.as_bytes(), b"pasted bytes");
}

#[test]
fn remove_swap_and_clear() {
    let mut c = two("left", "right");
    add(&mut c, "third");
    // List 1 picks #2: removing it picks the next row (#3).
    let reqs = cmd(&mut c, ScryCmd::Remove);
    assert_eq!(toasts(&reqs), ["Removed #2"]);
    assert_eq!(c.items().len(), 2);
    assert_eq!((c.picked(0), c.picked(1)), (Some(3), Some(3)));
    act(&mut c, Action::ScrollTop);
    cmd(&mut c, ScryCmd::Compare(Mode::Bytes));
    assert_eq!(c.shown().map(|s| s.ids), Some([1, 3]));
    // Swap swaps the picks and compares again the same way.
    cmd(&mut c, ScryCmd::Swap);
    assert_eq!((c.picked(0), c.picked(1)), (Some(3), Some(1)));
    assert_eq!(
        c.shown().map(|s| (s.ids, s.result.mode)),
        Some(([3, 1], Mode::Bytes))
    );
    // With a diff focused and nothing compared there is nothing to remove.
    let shown = c.shown.take();
    c.panes.set_focus(DIFF1);
    let reqs = cmd(&mut c, ScryCmd::Remove);
    assert_eq!(toasts(&reqs), ["Pick an item in a list first"]);
    c.shown = shown;
    let reqs = cmd(&mut c, ScryCmd::Clear);
    assert_eq!(toasts(&reqs), ["Cleared 2 items"], "UX #7");
    assert!(c.items().is_empty() && c.shown().is_none());
    assert_eq!(add(&mut c, "again"), 4, "numbers are never reused");
}

/// QA-93: when the cap drops an item the comparison on screen is of, the
/// comparison is cleared (no stale panes, no stepping through it) and the
/// send says so.
#[test]
fn the_cap_clears_a_comparison_of_a_dropped_item() {
    let mut c = two("a b", "a c");
    cmd(&mut c, ScryCmd::Compare(Mode::Words));
    assert_eq!(c.shown().map(|s| s.ids), Some([1, 2]));
    for i in 3..=MAX_ITEMS {
        let (_, cleared) = c.add(
            HttpMessage::request(format!("{i}").into_bytes()),
            "t".into(),
        );
        assert!(!cleared, "#{i}: #1 and #2 still there");
    }
    assert!(c.shown().is_some());
    let mut cx = ToolCx::default();
    let src = CompareSource {
        bytes: HttpMessage::request(b"more".to_vec()),
        label: "t".into(),
        origin: None,
        pasted: false,
    };
    assert!(c.receive(&AppRequest::SendToScry(src), &mut cx));
    assert_eq!(
        toasts(&cx.take_requests()),
        [format!(
            "Sent to Scry #{} · comparison cleared",
            MAX_ITEMS + 1
        )]
    );
    assert!(c.shown().is_none(), "#1 is gone");
    let reqs = cmd(&mut c, ScryCmd::NextDiff);
    assert!(
        toasts(&reqs)[0].starts_with("No comparison yet"),
        "{reqs:?}"
    );
    // A running comparison of a dropped item is abandoned too.
    let api = FakeApi::default();
    let big = "x ".repeat(INLINE_MAX);
    let mut c = two(&big, &format!("{big}y"));
    act_with(
        &mut c,
        Some(&api),
        Action::Scry(ScryCmd::Compare(Mode::Words)),
    );
    assert!(c.comparing());
    for i in 0..MAX_ITEMS - 1 {
        add(&mut c, &format!("{i}"));
    }
    assert!(!c.comparing(), "the job's items were dropped");
    let mut cx = ToolCx::default();
    c.on_compared(1, &api.answer(1), &mut cx);
    assert!(c.shown().is_none(), "its late answer is ignored");
}

/// QA-93: *Remove item* with a diff focused removes the item that side
/// shows, and removing a compared item clears the comparison.
#[test]
fn remove_from_a_diff_removes_its_item_and_clears_the_comparison() {
    let mut c = two("left", "right");
    add(&mut c, "third");
    act(&mut c, Action::ScrollTop);
    cmd(&mut c, ScryCmd::Compare(Mode::Words));
    assert_eq!(c.shown().map(|s| s.ids), Some([1, 3]));
    c.panes.set_focus(DIFF2);
    let reqs = cmd(&mut c, ScryCmd::Remove);
    assert_eq!(toasts(&reqs), ["Removed #3 · comparison cleared"]);
    assert_eq!(c.items().iter().map(|i| i.id).collect::<Vec<_>>(), [1, 2]);
    assert!(c.shown().is_none());
    // Removing an item that is not compared leaves the comparison.
    add(&mut c, "fourth");
    cmd(&mut c, ScryCmd::Compare(Mode::Words));
    assert_eq!(c.shown().map(|s| s.ids), Some([2, 4]));
    c.panes.set_focus(LIST1);
    act(&mut c, Action::ScrollTop);
    let reqs = cmd(&mut c, ScryCmd::Remove);
    assert_eq!(toasts(&reqs), ["Removed #1"]);
    assert!(c.shown().is_some());
}

/// QA-91: items sent while Scry is off screen (its lists never laid
/// out) show from the top once it is, and a list never scrolls past the
/// rows it can fill.
#[test]
fn items_sent_off_screen_show_from_the_top() {
    let mut app = App::sized(120, 40);
    for i in 1..=5 {
        send(&mut app, &format!("GET /item{i} HTTP/1.1"), "x");
    }
    app.act(Action::SelectTab(TabId(7)));
    app.settle();
    let screen = app.screen();
    for i in 1..=5 {
        assert_eq!(
            screen.matches(&format!("/item{i} ")).count(),
            2,
            "#{i} in both lists:\n{screen}"
        );
    }
    let mut c = Scry::default();
    for i in 0..20 {
        add(&mut c, &format!("{i}"));
    }
    assert_eq!(c.top, [0, 0], "height unknown: from the top");
    c.rows = [5, 5];
    for list in [0, 1] {
        c.reveal(list);
    }
    assert_eq!(c.top, [14, 15], "the picks (#19, #20) at the bottom");
    // A stale offset deeper than the list can fill is pulled back.
    c.top = [40, 40];
    c.reveal(0);
    assert_eq!(c.top[0], 15);
}

/// QA-91: the wheel scrolls a list away from its pick and a redraw keeps
/// that scroll (only a new height shows the pick again).
#[test]
fn the_list_wheel_scroll_survives_redraws() {
    let mut app = scry_app(120, 40);
    for i in 1..=30 {
        send(&mut app, &format!("GET /item{i} HTTP/1.1"), "x");
    }
    app.settle();
    assert!(!app.screen().contains("/item1 "), "{}", app.screen());
    let (x, y) = app.find_text("/item30 ");
    app.wheel(x, y, -30);
    app.settle();
    assert!(app.screen().contains("/item1 "), "{}", app.screen());
}

// ---- comparing ------------------------------------------------------------------

#[test]
fn small_items_compare_inline_and_step_through_differences() {
    let mut c = two(REQ_A, REQ_B);
    let reqs = cmd(&mut c, ScryCmd::Compare(Mode::Words));
    assert_eq!(
        toasts(&reqs),
        ["2 differences · {scry.next_diff} steps through"]
    );
    let s = c.shown().unwrap_or_else(|| panic!("shown"));
    assert_eq!(s.result.hunks.len(), 2);
    assert!(s
        .result
        .hunks
        .iter()
        .all(|h| h.kind == ChangeKind::Modified));
    // The first difference is selected on both sides.
    let at = |text: &str, needle: &str| {
        let i = text.find(needle).unwrap_or(usize::MAX);
        Span::new(i, i + needle.len())
    };
    assert_eq!(selection(&c, 0), Some(at(REQ_A, "17")));
    assert_eq!(selection(&c, 1), Some(at(REQ_B, "18")));
    cmd(&mut c, ScryCmd::NextDiff);
    assert_eq!(selection(&c, 0), Some(at(REQ_A, "abc123")));
    assert_eq!(selection(&c, 1), Some(at(REQ_B, "zz9")));
    assert_eq!(toasts(&cmd(&mut c, ScryCmd::NextDiff)), ["Last difference"]);
    cmd(&mut c, ScryCmd::PrevDiff);
    assert_eq!(c.shown().and_then(|s| s.current), Some(0));
    assert_eq!(
        toasts(&cmd(&mut c, ScryCmd::PrevDiff)),
        ["First difference"]
    );
}

#[test]
fn removed_text_puts_the_other_side_at_the_gap() {
    let mut c = two("keep this and that", "keep that");
    cmd(&mut c, ScryCmd::Compare(Mode::Words));
    let s = c.shown().unwrap_or_else(|| panic!("shown"));
    assert_eq!(s.result.hunks[0].kind, ChangeKind::Removed);
    assert_eq!(selection(&c, 0), Some(Span::new(5, 14)), "this and ");
    assert_eq!(selection(&c, 1), None, "only a caret");
    assert_eq!(
        c.shown().and_then(|s| s.editor(1)).map(Editor::cursor),
        Some(5)
    );
}

#[test]
fn identical_items_say_so() {
    let mut c = two("same", "same");
    let reqs = cmd(&mut c, ScryCmd::Compare(Mode::Bytes));
    assert_eq!(toasts(&reqs), ["Items are identical"]);
    assert_eq!(
        toasts(&cmd(&mut c, ScryCmd::NextDiff)),
        ["Items are identical"]
    );
}

#[test]
fn comparing_needs_two_picks() {
    let mut c = Scry::default();
    let reqs = cmd(&mut c, ScryCmd::Compare(Mode::Words));
    assert_eq!(toasts(&reqs), ["Needs two items · Send to Scry adds one"]);
    let reqs = cmd(&mut c, ScryCmd::NextDiff);
    assert_eq!(toasts(&reqs), ["No comparison yet · {scry.words} compares"]);
}

#[test]
fn large_items_go_to_the_engine_and_stale_replies_are_dropped() {
    let big_a = "a ".repeat(INLINE_MAX);
    let big_b = format!("{}b", "a ".repeat(INLINE_MAX));
    let mut c = two(&big_a, &big_b);
    let api = FakeApi::default();
    act_with(
        &mut c,
        Some(&api),
        Action::Scry(ScryCmd::Compare(Mode::Words)),
    );
    assert_eq!(api.count(), 1);
    assert!(c.comparing());
    // A second request supersedes the first.
    act_with(
        &mut c,
        Some(&api),
        Action::Scry(ScryCmd::Compare(Mode::Bytes)),
    );
    assert_eq!(api.count(), 2);
    let mut cx = ToolCx::default();
    c.on_compared(1, &api.answer(1), &mut cx);
    assert!(c.comparing() && c.shown().is_none(), "stale reply dropped");
    c.on_compared(2, &api.answer(2), &mut cx);
    assert!(!c.comparing());
    let s = c.shown().unwrap_or_else(|| panic!("shown"));
    assert_eq!(s.result.mode, Mode::Bytes);
    assert_eq!(s.result.hunks.len(), 1);
    assert_eq!(s.result.hunks[0].kind, ChangeKind::Added);
}

#[test]
fn without_an_engine_the_job_waits_for_attach() {
    let big = "x".repeat(INLINE_MAX + 1);
    let mut c = two(&big, "y");
    cmd(&mut c, ScryCmd::Compare(Mode::Bytes));
    assert!(c.comparing());
    let api = FakeApi::default();
    c.dispatch(Some(&api));
    assert_eq!(api.count(), 1);
    c.dispatch(Some(&api));
    assert_eq!(api.count(), 1, "sent once");
}

#[test]
fn a_failed_job_says_why() {
    let big = "x".repeat(INLINE_MAX + 1);
    let mut c = two(&big, "y");
    let api = FakeApi::default();
    act_with(
        &mut c,
        Some(&api),
        Action::Scry(ScryCmd::Compare(Mode::Words)),
    );
    let mut cx = ToolCx::default();
    c.on_compared(1, &Err("item 1 is 9 bytes; the limit is 8".into()), &mut cx);
    assert_eq!(c.failed(), Some("item 1 is 9 bytes; the limit is 8"));
    assert_eq!(
        toasts(&cx.take_requests()),
        ["Not compared · see the comparison"]
    );
}

/// The shared `view.hex` / `view.raw` of every message view work here
/// too: hex on both sides, then text again; `view.hex` twice stays hex.
#[test]
fn the_shared_view_hex_and_raw_switch_both_sides() {
    use crate::action::ViewCmd;
    let mut c = two("abc", "abd");
    cmd(&mut c, ScryCmd::Compare(Mode::Bytes));
    let modes = |c: &Scry| -> Vec<Option<ViewMode>> {
        (0..2)
            .map(|side| {
                c.shown()
                    .and_then(|s| s.editor(side))
                    .map(|e| e.options().mode)
            })
            .collect()
    };
    for _ in 0..2 {
        act(&mut c, Action::View(ViewCmd::Hex));
        assert_eq!(modes(&c), [Some(ViewMode::Hex); 2]);
    }
    act(&mut c, Action::View(ViewCmd::Raw));
    assert_eq!(modes(&c), [Some(ViewMode::Text); 2]);
    // The tool's own toggle still works from either state.
    cmd(&mut c, ScryCmd::CycleView);
    assert_eq!(modes(&c), [Some(ViewMode::Hex); 2]);
}

#[test]
fn the_view_switches_both_sides_to_hex_and_back() {
    let mut c = two("abc", "abd");
    cmd(&mut c, ScryCmd::Compare(Mode::Bytes));
    cmd(&mut c, ScryCmd::CycleView);
    for side in 0..2 {
        let mode = c
            .shown()
            .and_then(|s| s.editor(side))
            .map(|e| e.options().mode);
        assert_eq!(mode, Some(ViewMode::Hex));
    }
    cmd(&mut c, ScryCmd::CycleView);
    let mode = c
        .shown()
        .and_then(|s| s.editor(1))
        .map(|e| e.options().mode);
    assert_eq!(mode, Some(ViewMode::Text));
}

#[test]
fn the_diffs_are_read_only() {
    let mut c = two("abc", "abd");
    cmd(&mut c, ScryCmd::Compare(Mode::Bytes));
    c.panes.set_focus(DIFF2);
    let reqs = act(&mut c, Action::Paste("x".into()));
    assert_eq!(toasts(&reqs), ["Read-only message"]);
    assert_eq!(
        c.shown()
            .and_then(|s| s.editor(1))
            .map(|e| e.message().len()),
        Some(3)
    );
}

#[test]
fn a_list_row_sends_a_copy_and_menus_name_palette_actions() {
    let mut c = two("a", "b");
    let src = c.compare_source(ComparePart::Request);
    assert_eq!(src.map(|s| s.label), Some("Copy of #1".into()));
    assert_eq!(c.compare_source(ComparePart::Response), None);
    let menu = c
        .context_menu(&MenuTarget::Keyboard)
        .unwrap_or_else(|| panic!("menu"));
    for a in [
        Action::Scry(ScryCmd::Compare(Mode::Words)),
        Action::Scry(ScryCmd::Compare(Mode::Bytes)),
        Action::Scry(ScryCmd::Swap),
        Action::Scry(ScryCmd::Remove),
        Action::Scry(ScryCmd::Clear),
    ] {
        assert!(menu.item(&a).is_some_and(|i| i.disabled.is_none()), "{a:?}");
    }
    c.panes.set_focus(DIFF1);
    let menu = c
        .context_menu(&MenuTarget::Keyboard)
        .unwrap_or_else(|| panic!("menu"));
    assert_eq!(
        menu.item(&Action::Scry(ScryCmd::NextDiff))
            .and_then(|i| i.disabled),
        Some(NO_COMPARISON)
    );
    // UX #10: a diff sends on to Scry too (after Send to Transmuter).
    cmd(&mut c, ScryCmd::Compare(Mode::Bytes));
    let menu = c
        .context_menu(&MenuTarget::Keyboard)
        .unwrap_or_else(|| panic!("menu"));
    assert!(menu
        .item(&Action::SendToScry)
        .is_some_and(|i| i.disabled.is_none()));
}

#[test]
fn spans_follow_both_sides() {
    let mut c = two("alpha beta gamma", "alpha gamma delta");
    cmd(&mut c, ScryCmd::Compare(Mode::Words));
    let s = c.shown().unwrap_or_else(|| panic!("shown"));
    let left = s.result.spans(Side::Left);
    let right = s.result.spans(Side::Right);
    assert_eq!((left.len(), right.len()), (1, 1));
    assert_eq!(left[0].kind, ChangeKind::Removed);
    assert_eq!(right[0].kind, ChangeKind::Added);
    let ov = s
        .editor(0)
        .map(|e| e.overlays().to_vec())
        .unwrap_or_default();
    assert_eq!(
        ov[0].kind,
        OverlayKind::Change {
            kind: ChangeKind::Removed,
            current: true
        }
    );
}

#[test]
fn unknown_actions_fall_through() {
    let mut c = Scry::default();
    assert_eq!(
        c.handle_with(&Action::Quit, None, &mut ToolCx::default()),
        Handled::No
    );
    c.panes.set_focus(DIFF1);
    assert_eq!(
        c.handle_with(&Action::Copy, None, &mut ToolCx::default()),
        Handled::No
    );
}

#[test]
fn layout_stacks_items_below_80_columns() {
    use ratatui::layout::Rect;
    // >= 80 cols: Item 1 / Item 2 sit side by side (different x, shared y).
    let wide = super::render::layout(Rect::new(0, 0, 120, 24), None);
    assert_ne!(wide.lists[0].x, wide.lists[1].x, "wide lists side by side");
    assert_eq!(wide.lists[0].y, wide.lists[1].y);
    assert_ne!(wide.diffs[0].x, wide.diffs[1].x, "wide diffs side by side");
    // < 80 cols with height to spare: both regions stack (shared x, different
    // y) so each spans the full width and a request line fits instead of being
    // cut to ~30 cells (M1).
    let narrow = super::render::layout(Rect::new(0, 0, 70, 24), None);
    assert_eq!(narrow.lists[0].x, narrow.lists[1].x, "narrow lists stacked");
    assert_ne!(narrow.lists[0].y, narrow.lists[1].y);
    assert_eq!(narrow.lists[0].width, 70);
    assert_eq!(narrow.diffs[0].width, 70);
    assert_eq!(narrow.diffs[0].x, narrow.diffs[1].x, "narrow diffs stacked");
    assert_ne!(narrow.diffs[0].y, narrow.diffs[1].y);
    // Narrow but short (minimum height): the tall diffs still stack full width,
    // but the short lists row stays side by side rather than collapsing each
    // half to bare borders.
    let short = super::render::layout(Rect::new(0, 0, 70, 16), None);
    assert_ne!(
        short.lists[0].x, short.lists[1].x,
        "short lists stay side by side"
    );
    assert_eq!(
        short.diffs[0].x, short.diffs[1].x,
        "short diffs still stack"
    );
    assert_eq!(short.diffs[0].width, 70);
}

/// U1 × M1 merge: under the lens shell only side-by-side halves give a cell to
/// the `│` separator — stacked halves keep x and the full width — and the
/// lists/diffs gutter is on the lists row's end (classic: its last row, lens:
/// the diffs' rule), not between the stacked Item 1 and Item 2 lists.
#[test]
fn stacked_halves_are_not_carved_and_the_gutter_is_below_both_lists() {
    use crate::shell::Geometry;
    use ratatui::layout::Rect;
    let area = Rect::new(0, 0, 70, 24);
    let lens = super::render::layout_in(area, None, Geometry::Drawn);
    for pair in [lens.lists, lens.diffs] {
        assert_eq!((pair[1].x, pair[1].width), (0, 70), "{pair:?}");
    }
    // Side by side (short lists row) still carves the separator cell.
    let short = super::render::layout_in(Rect::new(0, 0, 70, 16), None, Geometry::Drawn);
    assert_eq!(short.lists[1].x, short.lists[0].right() + 1);
    let c = super::Scry::default();
    for shell in [Geometry::Flush, Geometry::Drawn] {
        let l = super::render::layout_in(area, None, shell);
        let g = super::render::gutters(&c, area, shell);
        let want = if shell.is_drawn() {
            l.diffs[0].y
        } else {
            l.lists[1].bottom() - 1
        };
        assert_eq!(g, vec![(0, Rect::new(0, want, 70, 1))], "{shell:?}");
    }
}

#[test]
fn stacked_lists_gutter_sits_below_both_lists() {
    use ratatui::layout::Rect;
    // M1 regression (found by the lens-shell QA lane): below 80 cols the lists
    // stack, so the lists/diffs resize gutter must sit at the end of the lists
    // row — below Item 2 — not on the Item 1 / Item 2 border. It previously
    // derived its row from Item 1's list height alone.
    let c = two("a", "b");
    let area = Rect::new(0, 0, 70, 24);
    let l = super::render::layout_in(area, None, crate::shell::Geometry::Flush);
    assert_ne!(
        l.lists[0].y, l.lists[1].y,
        "precondition: lists stacked at 70x24"
    );
    let g = super::render::gutters(&c, area, crate::shell::Geometry::Flush);
    assert_eq!(g.len(), 1, "one lists/diffs gutter");
    let gy = g[0].1.y;
    assert_eq!(gy, l.bar.y.saturating_sub(1), "gutter on the bar row");
    assert!(
        gy + 1 >= l.lists[1].bottom(),
        "gutter below both lists: gy={gy} item2={:?}",
        l.lists[1]
    );
}

// ---- the whole UI -----------------------------------------------------------------

fn scry_app(w: u16, h: u16) -> App {
    let mut app = App::sized(w, h);
    app.act(Action::SelectTab(TabId(7)));
    assert_eq!(app.active(), ToolId::Scry);
    app
}

fn send(app: &mut App, text: &str, label: &str) {
    app.request(AppRequest::SendToScry(CompareSource {
        bytes: HttpMessage::request(text.as_bytes().to_vec()),
        label: label.into(),
        origin: None,
        pasted: false,
    }));
}

#[test]
fn empty_scry_teaches_the_next_step() {
    for (w, h) in [(80, 24), (200, 60)] {
        let app = scry_app(w, h);
        assert_eq!(app.chain(), [Context::List, Context::Scry]);
        let screen = app.screen();
        assert!(screen.contains("Nothing to compare yet"), "{screen}");
        assert!(
            screen.contains("Use Send to Scry on two messages"),
            "{screen}"
        );
        assert_screen!(app, "scry_empty");
    }
}

#[test]
fn a_word_comparison_on_screen() {
    for (w, h) in [(80, 24), (200, 60)] {
        let mut app = scry_app(w, h);
        send(&mut app, REQ_A, "Proxy #3 · request");
        assert_eq!(app.toast(), "Sent to Scry #1 · goes to Scry");
        send(&mut app, REQ_B, "Recast › Request");
        let screen = app.screen();
        assert!(screen.contains("Alt+W words · Alt+B bytes"), "{screen}");
        app.keys("alt+w");
        assert_eq!(app.toast(), "2 differences · Alt+→ steps through");
        let screen = app.screen();
        assert!(screen.contains("Item 1 diff · #1 · 66 B"), "{screen}");
        assert!(screen.contains(" 1/2 "), "{screen}");
        assert_screen!(app, "scry_words");
        app.keys("alt+right");
        assert!(app.screen().contains(" 2/2 "), "{}", app.screen());
    }
}

#[test]
fn narrow_scry_stacks_items_full_width() {
    // Below 80 columns Item 1 / Item 2 stack top-over-bottom so each spans the
    // full width and a request line is readable (M1), instead of each pane
    // being cut to ~30 cells side by side.
    let mut app = scry_app(70, 24);
    send(&mut app, REQ_A, "Proxy #3 · request");
    send(&mut app, REQ_B, "Recast › Request");
    app.keys("alt+w");
    assert_screen!(app, "scry_narrow_stacked");
}

#[test]
fn differences_are_readable_without_colour() {
    let mut app = scry_app(80, 24);
    send(&mut app, "keep this and that", "a");
    send(&mut app, "keep that too", "b");
    app.keys("alt+w");
    insta::assert_snapshot!("scry_marks_80x24_c16", app.styled_at(Depth::C16));
    insta::assert_snapshot!("scry_marks_80x24_no_color", app.styled_at(Depth::None));
    // UX #1: modified is underlined in truecolor too (shape, not only hue).
    insta::assert_snapshot!(
        "scry_marks_80x24_truecolor",
        app.styled_at(Depth::TrueColor)
    );
}

/// H3 UX #3: the bar names the current difference's kind after the
/// stepper (the selection band hides its fill).
#[test]
fn the_bar_names_the_current_difference() {
    let mut app = scry_app(80, 24);
    send(&mut app, "alpha beta gamma", "a");
    send(&mut app, "alpha gamma delta", "b");
    app.keys("alt+w");
    assert!(app.screen().contains(" ▸  Removed "), "{}", app.screen());
    app.keys("alt+right");
    assert!(app.screen().contains(" ▸  Added "), "{}", app.screen());
}

/// H3 UX #2: list rows show `200 OK` and size the size column to the
/// widest size shown, so the source label survives at 80 columns.
#[test]
fn response_rows_are_told_apart_at_80_columns() {
    let mut app = scry_app(80, 24);
    send(
        &mut app,
        "HTTP/1.1 200 OK\r\nA: 1\r\n\r\nshort",
        "Proxy #3 · response",
    );
    send(
        &mut app,
        "HTTP/1.1 200 OK\r\nA: 1\r\n\r\nlonger body",
        "Proxy #4 · response",
    );
    let screen = app.screen();
    assert!(screen.contains("200 OK  Proxy #3"), "{screen}");
    assert!(!screen.contains("HTTP/1.1 200"), "{screen}");
    assert_screen!(app, "scry_responses");
}

#[test]
fn the_mouse_picks_compares_steps_and_scrolls_both_sides() {
    let mut app = scry_app(80, 24);
    let long_a: String = (0..60).map(|i| format!("line {i}\n")).collect();
    let long_b = long_a.replace("line 50", "line fifty");
    send(&mut app, "first", "a");
    send(&mut app, &long_a, "b");
    send(&mut app, &long_b, "c");
    // Click #2 in the Item 1 list (picks it), then Bytes.
    let (x, y) = app.find(|t| {
        matches!(
            t,
            HitTarget::Row {
                pane: LIST1,
                row: 1,
                ..
            }
        )
    });
    app.click(x, y);
    let (x, y) = app
        .find(|t| *t == HitTarget::Button(Box::new(Action::Scry(ScryCmd::Compare(Mode::Bytes)))));
    app.click(x, y);
    let screen = app.screen();
    assert!(screen.contains("Item 1 diff · #2"), "{screen}");
    assert!(screen.contains("Item 2 diff · #3"), "{screen}");
    // The first difference (line 50) is scrolled into view on both sides.
    assert!(screen.contains("line 5"), "{screen}");
    assert!(screen.contains("fifty"), "{screen}");
    // The wheel over the right side scrolls both up.
    let (x, y) = app.pane(DIFF2);
    app.wheel(x, y, -20);
    let screen = app.screen();
    assert!(!screen.contains("fifty"), "{screen}");
    assert!(!screen.contains("line 50"), "left scrolled too: {screen}");
    // ▸ steps (here: stays on the only difference and says so).
    let (x, y) = app.find(|t| *t == HitTarget::Button(Box::new(Action::Scry(ScryCmd::NextDiff))));
    app.click(x, y);
    assert_eq!(app.toast(), "Last difference");
    // Double-click a row compares words.
    let (x, y) = app.find(|t| {
        matches!(
            t,
            HitTarget::Row {
                pane: LIST2,
                row: 0,
                ..
            }
        )
    });
    app.dbl(x, y);
    assert!(
        app.screen().contains("Item 2 diff · #1"),
        "{}",
        app.screen()
    );
}

#[test]
fn page_keys_in_a_diff_scroll_both_sides() {
    let mut app = scry_app(80, 24);
    let long_a: String = (0..80).map(|i| format!("row {i}\n")).collect();
    let long_b = long_a.replace("row 2\n", "row two\n");
    send(&mut app, &long_a, "a");
    send(&mut app, &long_b, "b");
    app.keys("alt+w tab tab");
    assert_eq!(app.chain(), [Context::Editor, Context::Scry]);
    app.keys("pagedown pagedown");
    let screen = app.screen();
    assert!(
        !screen.contains("row 2\n") && !screen.contains("row two"),
        "{screen}"
    );
    let left = screen.lines().filter(|l| l.contains("row 2")).count();
    assert!(left >= 1, "both sides moved together: {screen}");
}

#[test]
fn right_click_on_a_row_opens_the_list_menu() {
    let mut app = scry_app(80, 24);
    send(&mut app, "a", "a");
    send(&mut app, "b", "b");
    let (x, y) = app.find(|t| {
        matches!(
            t,
            HitTarget::Row {
                pane: LIST2,
                row: 0,
                ..
            }
        )
    });
    app.right_click(x, y);
    assert_screen!(app, "scry_list_menu");
    let (x, y) = app.find_text("Swap item 1 and item 2");
    app.click(x, y);
    let c = app.screen();
    assert!(
        c.contains("Item 1 · #1") && c.contains("Item 2 · #1"),
        "{c}"
    );
}

#[test]
fn send_to_scry_from_a_recast_editor_and_its_menu() {
    let mut app = App::sized(100, 30);
    app.act(Action::SelectTab(TabId(2))).keys("ctrl+n");
    app.type_text("GET /?q=1 HTTP/1.1");
    app.act(Action::SendToScry);
    assert_eq!(app.toast(), "Sent to Scry #1 · goes to Scry");
    assert_eq!(app.active(), ToolId::Recast, "never switches by itself");
    // A selection, via the editor menu.
    app.keys("shift+home alt+m");
    let (x, y) = app.find_text("Send to Scry");
    app.click(x, y);
    assert_eq!(app.toast(), "Sent to Scry #2 · goes to Scry");
    app.act(Action::SelectTab(TabId(7)));
    app.resize(200, 40);
    let screen = app.screen();
    assert!(screen.contains("Recast › Request · selection"), "{screen}");
    // A response cannot come from a request editor.
    app.act(Action::SelectTab(TabId(2)));
    app.act(Action::SendResponseToScry);
    assert_eq!(app.toast(), "No response yet · send the request first");
}

#[test]
fn send_to_scry_with_nothing_focused_says_so() {
    let mut app = App::sized(80, 24);
    app.act(Action::SelectTab(ToolId::Extensions.tab()));
    app.act(Action::SendToScry);
    assert_eq!(app.toast(), "Nothing to send · select a message or a row");
}

#[test]
fn scry_actions_from_another_tool_go_there() {
    let mut app = App::sized(80, 24);
    send(&mut app, "a b", "a");
    send(&mut app, "a c", "b");
    app.act(Action::SelectTab(ToolId::Extensions.tab()));
    app.act(Action::Scry(ScryCmd::Compare(Mode::Words)));
    assert_eq!(app.active(), ToolId::Scry);
    assert!(
        app.screen().contains("Item 2 diff · #2"),
        "{}",
        app.screen()
    );
}

/// H3: a pair too large for the UI thread runs on the real engine; the UI
/// stays live and says `Comparing…` until the reply lands.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn large_items_compare_on_the_engine_not_the_ui_thread() {
    use crate::testkit::RealEngine;
    let mut rig = RealEngine::start().await;
    let mut app = App::sized(80, 24);
    app.attach(&rig);
    app.act(Action::SelectTab(TabId(7)));
    let a = "word ".repeat(200_000);
    let b = a.replacen("word", "WORD", 1);
    send(&mut app, &a, "a");
    send(&mut app, &b, "b");
    let started = crate::testkit::cpu::Work::start();
    app.keys("alt+w");
    assert!(
        started.cpu() < Duration::from_secs(1),
        "comparing waited for the work: {:?}",
        started.cpu()
    );
    assert!(app.screen().contains("Comparing…"), "{}", app.screen());
    app.wait_for_screen(&mut rig, " 1/1 ").await;
    assert!(app.screen().contains("WORD"), "{}", app.screen());
    rig.shutdown(Duration::from_secs(5)).await;
}

/// Scry: the Scry tab's diffs switch to the shared unified layout and
/// back; the side-by-side view is unchanged.
#[test]
fn the_layout_switches_to_unified_and_back() {
    let mut app = scry_app(80, 24);
    send(&mut app, "keep\nthis line\nend\n", "a");
    send(&mut app, "keep\nthat line\nend\n", "b");
    app.keys("alt+w");
    assert!(app.screen().contains("Item 1 diff"), "{}", app.screen());
    app.act(Action::Scry(ScryCmd::Layout));
    let screen = app.screen();
    assert!(screen.contains("Unified diff · #1 ↔ #2"), "{screen}");
    assert!(screen.contains("- this line"), "{screen}");
    assert!(screen.contains("+ that line"), "{screen}");
    assert!(!screen.contains("Item 1 diff"), "{screen}");
    app.act(Action::Scry(ScryCmd::Layout));
    assert!(app.screen().contains("Item 1 diff"), "{}", app.screen());
}

// ---- UA2 (SCRY-02): an item leads back to its exchange --------------------------

fn origin(id: i64, source: hexe_core::history::ToolSource) -> Option<crate::tools::CompareOrigin> {
    Some(crate::tools::CompareOrigin {
        id: hexe_core::history::HistoryId(id),
        source: Some(source),
    })
}

fn list_menu_of(c: &Scry) -> Menu {
    c.context_menu(&MenuTarget::Keyboard)
        .unwrap_or_else(|| panic!("menu"))
}

fn reason(m: &Menu, a: &Action) -> Option<Option<&'static str>> {
    m.item(a).map(|i| i.disabled)
}

/// An item from a Traffic row: its menu is titled with it and offers Show
/// in Traffic and the sends, which ask the app for the row (never send);
/// it pivots as the request.
#[test]
fn an_exchange_item_shows_in_traffic_and_sends_on() {
    use hexe_core::history::{HistoryId, ToolSource};
    let mut c = Scry::default();
    c.add_from(
        HttpMessage::response(b"HTTP/1.1 200 OK\r\n\r\n".to_vec()),
        "Proxy #7 · response".into(),
        origin(7, ToolSource::Proxy),
    );
    let m = list_menu_of(&c);
    assert_eq!(m.title.as_deref(), Some("#1 · Proxy #7 · response"));
    for a in [
        Action::Scry(ScryCmd::ShowInTraffic),
        Action::SendToRecast,
        Action::SendToRitual,
    ] {
        assert_eq!(reason(&m, &a), Some(None), "{a:?}");
    }
    assert_eq!(
        m.item(&Action::Scry(ScryCmd::ShowInTraffic))
            .map(|i| i.label.clone()),
        Some("Show in Traffic".into())
    );
    assert_eq!(
        c.graph_node().and_then(|e| e.to_node()),
        Some(hexe_core::graph::NodeId::Request(HistoryId(7)))
    );
    let reqs = cmd(&mut c, ScryCmd::ShowInTraffic);
    assert!(
        matches!(reqs.as_slice(), [AppRequest::ShowInTraffic { id: HistoryId(7), filter: Some(f), mark: None }] if f.is_empty()),
        "{reqs:?}"
    );
    assert_eq!(c.menu_default(), Some(Action::Scry(ScryCmd::ShowInTraffic)));
    let reqs = act(&mut c, Action::SendToRecast);
    assert!(
        matches!(reqs.as_slice(), [AppRequest::Run(a)] if **a == Action::Pivot(Box::new(
            hexe_core::graph::PivotAction::SendToRecast(HistoryId(7))
        ))),
        "{reqs:?}"
    );
    let reqs = act(&mut c, Action::SendToRitual);
    assert!(
        matches!(reqs.as_slice(), [AppRequest::Run(a)] if **a == Action::Pivot(Box::new(
            hexe_core::graph::PivotAction::SendToRitual(HistoryId(7))
        ))),
        "{reqs:?}"
    );
    // A copy of the item keeps where it came from.
    let copy = c.compare_source(ComparePart::Request);
    assert_eq!(
        copy.and_then(|s| s.origin).map(|o| o.id),
        Some(HistoryId(7))
    );
}

/// A pasted item: the source rows say `pasted text` (menu and toast); a row
/// Traffic › proxy does not list can still be sent on.
#[test]
fn a_pasted_item_says_why_it_cannot_lead_back() {
    use hexe_core::history::ToolSource;
    let mut c = Scry::default();
    act(&mut c, Action::Paste("GET / HTTP/1.1".into()));
    let m = list_menu_of(&c);
    assert_eq!(m.title.as_deref(), Some("#1 · Pasted"));
    for a in [
        Action::Scry(ScryCmd::ShowInTraffic),
        Action::SendToRecast,
        Action::SendToRitual,
    ] {
        assert_eq!(reason(&m, &a), Some(Some(PASTED)), "{a:?}");
    }
    assert_eq!(c.graph_node(), None);
    assert_eq!(
        toasts(&cmd(&mut c, ScryCmd::ShowInTraffic)),
        ["#1 · pasted text"]
    );
    assert_eq!(
        toasts(&act(&mut c, Action::SendToRecast)),
        ["#1 · pasted text"]
    );
    // A Recast row: no Traffic › proxy row, but an exchange to send on.
    c.add_from(
        HttpMessage::request(b"GET /r HTTP/1.1\r\n\r\n".to_vec()),
        "Logger #9 · request".into(),
        origin(9, ToolSource::Recast),
    );
    c.panes.set_focus(LIST2);
    let m = list_menu_of(&c);
    // QA-2465: Traffic › all lists it, so it shows there too.
    assert_eq!(
        reason(&m, &Action::Scry(ScryCmd::ShowInTraffic)),
        Some(None)
    );
    assert_eq!(reason(&m, &Action::SendToRecast), Some(None));
    assert_eq!(
        c.finding_source().err(),
        Some(FINDING_VIA_TRAFFIC),
        "a true reason (UX)"
    );
    // An editor selection from outside Traffic.
    c.add(
        HttpMessage::request(b"x".to_vec()),
        "Recast › Request".into(),
    );
    let m = list_menu_of(&c);
    assert_eq!(reason(&m, &Action::SendToRecast), Some(Some(NO_EXCHANGE)));
}

/// QA (UA2 review): an item is told pasted by its kind, not its label: a
/// copy of a pasted item still says `pasted text`, and an item merely
/// labelled `Pasted` (a sender's label) does not.
#[test]
fn a_copy_of_a_pasted_item_is_still_pasted() {
    let mut c = Scry::default();
    act(&mut c, Action::Paste("GET / HTTP/1.1".into()));
    let copy = c.compare_source(ComparePart::Request).expect("a copy");
    assert!(copy.pasted);
    assert!(c.receive(&AppRequest::SendToScry(copy), &mut ToolCx::default()));
    c.panes.set_focus(LIST2);
    let m = list_menu_of(&c);
    assert_eq!(m.title.as_deref(), Some("#2 · Copy of #1"));
    assert_eq!(reason(&m, &Action::SendToRecast), Some(Some(PASTED)));
    // A label is not a kind.
    let src = CompareSource {
        bytes: HttpMessage::request(b"x".to_vec()),
        label: "Pasted".into(),
        origin: None,
        pasted: false,
    };
    assert!(c.receive(&AppRequest::SendToScry(src), &mut ToolCx::default()));
    let m = list_menu_of(&c);
    assert_eq!(reason(&m, &Action::SendToRecast), Some(Some(NO_EXCHANGE)));
}

/// The acceptance run: a Traffic response sent to Scry, `.` on its
/// item: the menu has Show in Traffic, and running it lands on that row.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn show_in_traffic_lands_on_the_row_the_item_came_from() {
    use crate::testkit::{echo_origin, roundtrip, RealEngine};
    let mut rig = RealEngine::start().await;
    let origin = echo_origin().await;
    let mut app = App::sized(120, 40);
    app.attach(&rig);
    let proxy = rig.proxy_addr().await;
    for path in ["/ua2-one", "/ua2-two"] {
        let req = format!(
            "GET http://{origin}{path} HTTP/1.1\r\nHost: {origin}\r\nConnection: close\r\n\r\n"
        );
        roundtrip(proxy, req.as_bytes()).await;
        app.wait_for_screen(&mut rig, path).await;
    }
    let (x, y) = app.find_text("/ua2-one");
    app.click(x, y);
    // The row's exchange is loaded: Scry takes the response from it.
    for _ in 0..crate::testkit::engine::polls(25) {
        let tool = app.state.tools.get(ToolId::Proxy.index());
        if tool.is_some_and(|t| {
            crate::tools::sources_of(t.as_ref())
                .compare_source(ComparePart::Response)
                .is_some()
        }) {
            break;
        }
        app.pump(&mut rig, Duration::from_millis(25)).await;
    }
    let want = app
        .state
        .tools
        .get(ToolId::Proxy.index())
        .and_then(|t| crate::tools::sources_of(t.as_ref()).graph_node())
        .and_then(|e| e.to_node());
    let Some(hexe_core::graph::NodeId::Request(want)) = want else {
        panic!("a row selected: {want:?}");
    };
    app.act(Action::SendResponseToScry);
    assert!(
        app.toast().starts_with("Sent to Scry #1"),
        "{}",
        app.toast()
    );
    // Away from the row, then to Scry and its item's menu.
    let (x, y) = app.find_text("/ua2-two");
    app.click(x, y);
    app.act(Action::SelectTab(TabId(7)));
    app.act(Action::PivotOpen);
    app.pump(&mut rig, Duration::from_millis(300)).await;
    app.settle();
    let Some(crate::app::Overlay::Menu(m)) = &app.state.overlay else {
        panic!("a menu: {}", app.screen());
    };
    let title = m.title.clone().unwrap_or_default();
    assert!(
        title.contains(&want.to_string()),
        "titled with the item: {title}"
    );
    assert!(
        m.item(&Action::Scry(ScryCmd::ShowInTraffic))
            .is_some_and(|i| i.disabled.is_none()),
        "Show in Traffic: {:?}",
        m.actions()
    );
    // UA2 (UX): a keyboard `.` starts on Show in Traffic, so `Enter` right
    // away goes back (it used to add a duplicate through `→ Send to
    // Scry`, which is not offered here at all, QA-2465).
    assert_eq!(
        m.selected_action(),
        Some(Action::Scry(ScryCmd::ShowInTraffic)),
        "{}",
        app.screen()
    );
    assert!(
        !m.actions().iter().any(|a| matches!(
            a,
            Action::Pivot(p) if matches!(**p, hexe_core::graph::PivotAction::SendToScry(_))
        )),
        "{:?}",
        m.actions()
    );
    app.keys("enter");
    let selected = |app: &App| {
        let tool = app.state.tools.get(ToolId::Logger.index());
        tool.and_then(|t| crate::tools::sources_of(t.as_ref()).graph_node())
            .and_then(|e| e.to_node())
    };
    let node = hexe_core::graph::NodeId::Request(want);
    for _ in 0..crate::testkit::engine::polls(25) {
        if selected(&app).as_ref() == Some(&node) {
            break;
        }
        app.pump(&mut rig, Duration::from_millis(25)).await;
    }
    // Traffic › all (the Logger) lists every tool's rows.
    assert_eq!(
        app.active(),
        ToolId::Logger,
        "{} | {}",
        app.toast(),
        app.screen()
    );
    assert_eq!(selected(&app).as_ref(), Some(&node), "{}", app.screen());
    let tool = app.state.tools.get(ToolId::Logger.index());
    assert_eq!(tool.map(|t| t.panes().focus()), Some(0), "the list focused");
    // QA-2464: the row deleted, the item's Show in Traffic and Send to
    // Recast both say it no longer exists.
    rig.engine.handle().delete_history(vec![want]);
    // The list has read its rows again and selects another one.
    for _ in 0..crate::testkit::engine::polls(25) {
        if selected(&app).is_some_and(|n| n != node) {
            break;
        }
        app.pump(&mut rig, Duration::from_millis(25)).await;
    }
    app.act(Action::SelectTab(TabId(7)));
    app.act(Action::Scry(ScryCmd::ShowInTraffic));
    app.wait_for_screen(&mut rig, "no longer exists").await;
    assert_eq!(
        app.toast(),
        format!("{want} no longer exists"),
        "{}",
        app.screen()
    );
    app.act(Action::SelectTab(TabId(7)));
    app.act(Action::SendToRecast);
    app.wait_for_screen(&mut rig, "That request no longer exists")
        .await;
    assert_eq!(
        app.toast(),
        "That request no longer exists",
        "{}",
        app.screen()
    );
    rig.shutdown(Duration::from_secs(3)).await;
}

/// ST5 lane C: Scry on the semantic tree (`tree.rs`, schema in
/// `docs/ux/scry.md` §11): the chain is the pane chain in every
/// state, the snapshot, and the drawn controls are nodes.
mod scry_tree {
    use super::*;
    use crate::dispatch::View as TreeView;

    fn view_of(c: &Scry) -> TreeView {
        TreeView::ported(c.tree())
    }

    /// Behaviour unchanged: the tree's focus path gives the pane chain.
    #[test]
    fn the_chain_is_the_pane_chain_in_every_state() {
        let mut c = two(REQ_A, REQ_B);
        cmd(&mut c, ScryCmd::Compare(Mode::Words));
        for pane in [LIST1, LIST2, DIFF1, DIFF2] {
            c.panes.set_focus(pane);
            let v = view_of(&c);
            assert_eq!(v.tree().problems(), [], "pane {pane}: build problems");
            assert_eq!(v.chain(), c.focus_chain(), "pane {pane}");
        }
        let empty = Scry::default();
        assert_eq!(view_of(&empty).chain(), empty.focus_chain(), "empty");
        cmd(&mut c, ScryCmd::Layout);
        assert_eq!(view_of(&c).chain(), c.focus_chain(), "unified");
    }

    /// The tree of two compared items; nothing is offered to agents.
    #[test]
    fn tree_snapshot() {
        let mut c = two(REQ_A, REQ_B);
        cmd(&mut c, ScryCmd::Compare(Mode::Words));
        // The lists as a frame drew them (five rows each).
        c.areas = [Some(ratatui::layout::Rect::new(0, 0, 40, 5)); 2];
        let v = view_of(&c);
        for n in v.tree().preorder() {
            for a in &n.actions {
                assert_eq!(a.agent, hexe_core::tree::AgentExposure::Never, "{n:?}");
            }
        }
        insta::assert_snapshot!("tree__scry__two-items", crate::tree::snapshot(v.tree()));
    }

    /// The bar's buttons and the list rows drawn are nodes; a button's
    /// press is its action.
    #[test]
    fn the_drawn_controls_are_nodes() {
        let mut app = scry_app(120, 40);
        send(&mut app, "a b c", "one");
        send(&mut app, "a x c", "two");
        let (x, y) = app.find(|t| {
            *t == HitTarget::Button(Box::new(Action::Scry(ScryCmd::Compare(Mode::Words))))
        });
        assert!(app.hits().node_at(x, y).is_some(), "Words is a node");
        let (x, y) = app.find(|t| matches!(t, HitTarget::Row { .. }));
        assert!(app.hits().node_at(x, y).is_some(), "a row is a node");
    }
}
