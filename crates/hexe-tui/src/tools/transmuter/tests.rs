//! Transmuter tests: the chain model and the off-thread job bookkeeping (with
//! a fake engine), then the whole UI through the testkit (keys, mouse,
//! menus, send-to, snapshots) and one run on the real engine.

use std::cell::RefCell;
use std::time::Duration;

use hexe_core::transmuter::{Base64Variant, Transform};

use super::actions::{PanelCmd, PanelView, Picker, TransmuterCmd};
use super::render::bar_items;
use super::*;
use crate::action::Action;
use crate::engine::transmute::TransmuteJob;
use crate::testkit::{assert_screen, App};
use crate::tools::tab::TabId;
use crate::tools::{AppRequest, Handled, Lifecycle, ToolCx, ToolId, ToolView};

const B64_DECODE: Transform = Transform::Base64Decode;
const B64_ENCODE: Transform = Transform::Base64Encode {
    variant: Base64Variant::Standard,
};
const JWT: &str =
    "eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9.eyJzdWIiOiIxMjM0IiwiZXhwIjoxMDAwfQ.c2lnbmF0dXJl";

/// Records jobs; ids count up from 1.
#[derive(Default)]
struct FakeApi {
    jobs: RefCell<Vec<TransmuteJob>>,
}

impl TransmuterApi for FakeApi {
    fn transmute(&self, job: TransmuteJob) -> RequestId {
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
    fn answer(&self, id: RequestId) -> Result<Box<TransmuteOutput>, String> {
        let jobs = self.jobs.borrow();
        let i = usize::try_from(id).unwrap_or(usize::MAX) - 1;
        Ok(Box::new(jobs[i].run()))
    }
}

fn act(d: &mut Transmuter, action: Action) -> (Handled, Vec<AppRequest>) {
    let mut cx = ToolCx::default();
    let h = d.handle_with(&action, &mut cx);
    (h, cx.take_requests())
}

fn cmd(d: &mut Transmuter, c: TransmuterCmd) -> Vec<AppRequest> {
    act(d, Action::Transmuter(c)).1
}

fn paste(d: &mut Transmuter, text: &str) {
    act(d, Action::Paste(text.to_owned()));
}

fn text(d: &Transmuter, i: usize) -> String {
    String::from_utf8_lossy(d.panels()[i].bytes()).into_owned()
}

fn toasts(reqs: &[AppRequest]) -> Vec<String> {
    reqs.iter()
        .filter_map(|r| match r {
            AppRequest::Toast(t, _) | AppRequest::ToastWithKeys(t, _) => Some(t.clone()),
            _ => None,
        })
        .collect()
}

// ---- the chain --------------------------------------------------------

#[test]
fn a_transform_adds_a_panel_and_edits_recompute_below() {
    let mut d = Transmuter::default();
    paste(&mut d, "aGk=");
    cmd(&mut d, TransmuterCmd::Apply(B64_DECODE));
    assert_eq!(d.panels().len(), 2);
    assert_eq!(text(&d, 1), "hi");
    assert_eq!(d.panels()[1].state(), &State::Ready);
    assert_eq!(d.focus(), 1, "the new output is focused");
    cmd(&mut d, TransmuterCmd::Apply(Transform::HexEncode));
    assert_eq!(text(&d, 2), "6869");
    // Editing the input recomputes both outputs.
    d.set_focus(0);
    act(&mut d, Action::SelectAll);
    paste(&mut d, "eW8=");
    assert_eq!(text(&d, 1), "yo");
    assert_eq!(text(&d, 2), "796f");
    // Editing a middle panel recomputes only below it.
    d.set_focus(1);
    act(&mut d, Action::SelectAll);
    paste(&mut d, "A");
    assert_eq!(text(&d, 0), "eW8=");
    assert_eq!(text(&d, 2), "41");
}

#[test]
fn a_new_transform_replaces_the_panels_below_and_the_same_one_keeps_them() {
    let mut d = Transmuter::default();
    paste(&mut d, "aGk=");
    cmd(&mut d, TransmuterCmd::Apply(B64_DECODE));
    cmd(&mut d, TransmuterCmd::Apply(Transform::HexEncode));
    d.set_focus(0);
    cmd(&mut d, TransmuterCmd::Apply(B64_DECODE));
    assert_eq!(d.panels().len(), 3, "same transform: chain kept");
    assert_eq!(d.focus(), 1);
    d.set_focus(0);
    cmd(&mut d, TransmuterCmd::Apply(Transform::Md5));
    assert_eq!(
        d.panels().len(),
        2,
        "different transform: panels below replaced"
    );
    assert_eq!(text(&d, 1), "9a2fc0017af31b9194a45fb6819e6daa");
}

#[test]
fn a_failing_step_says_why_and_blocks_the_panels_below() {
    let mut d = Transmuter::default();
    paste(&mut d, "hi");
    cmd(&mut d, TransmuterCmd::Apply(B64_ENCODE));
    cmd(&mut d, TransmuterCmd::Apply(Transform::HexDecode));
    cmd(&mut d, TransmuterCmd::Apply(Transform::Md5));
    assert_eq!(text(&d, 1), "aGk=");
    match d.panels()[2].state() {
        State::Failed(r) => assert!(r.starts_with("Hex decode: invalid hex digit"), "{r}"),
        other => panic!("{other:?}"),
    }
    assert_eq!(d.panels()[3].state(), &State::Blocked);
    assert!(d.panels()[3].bytes().is_empty());
    // Fixing the input heals the chain.
    d.set_focus(0);
    act(&mut d, Action::SelectAll);
    paste(&mut d, "\u{1}");
    assert_eq!(text(&d, 1), "AQ==");
    assert!(matches!(d.panels()[2].state(), State::Failed(_)));
    d.set_focus(1);
    act(&mut d, Action::SelectAll);
    paste(&mut d, "4142");
    assert_eq!(text(&d, 2), "AB");
    assert_eq!(d.panels()[3].state(), &State::Ready);
}

#[test]
fn remove_step_drops_the_transform_that_made_the_panel() {
    let mut d = Transmuter::default();
    paste(&mut d, "aGk=");
    cmd(&mut d, TransmuterCmd::Apply(B64_DECODE));
    cmd(&mut d, TransmuterCmd::Apply(Transform::HexEncode));
    // Focused: Output 2; removes Hex encode.
    cmd(&mut d, TransmuterCmd::RemoveStep);
    assert_eq!(d.panels().len(), 2);
    assert_eq!(d.focus(), 1);
    assert_eq!(d.panels()[1].transform(), None);
    // On the input it removes the input's own transform.
    d.set_focus(0);
    cmd(&mut d, TransmuterCmd::RemoveStep);
    assert_eq!(d.panels().len(), 1);
    let reqs = cmd(&mut d, TransmuterCmd::RemoveStep);
    assert_eq!(toasts(&reqs), ["No transform to remove"]);
    // The ✕ on a panel's title does the same for that panel.
    cmd(&mut d, TransmuterCmd::Apply(B64_DECODE));
    cmd(
        &mut d,
        TransmuterCmd::On {
            panel: 1,
            cmd: PanelCmd::Remove,
        },
    );
    assert_eq!(d.panels().len(), 1);
}

#[test]
fn the_stack_holds_at_most_max_panels() {
    let mut d = Transmuter::default();
    paste(&mut d, "x");
    for _ in 0..MAX_PANELS + 3 {
        cmd(&mut d, TransmuterCmd::Apply(Transform::HexEncode));
        let last = d.panels().len() - 1;
        d.set_focus(last);
    }
    assert_eq!(d.panels().len(), MAX_PANELS);
    let reqs = cmd(&mut d, TransmuterCmd::Apply(Transform::HexEncode));
    assert_eq!(
        toasts(&reqs),
        ["Transmuter holds 10 panels · remove a transform"]
    );
}

#[test]
fn smart_decode_builds_the_chain_and_says_so() {
    let mut d = Transmuter::default();
    paste(&mut d, "aGVsbG8gd29ybGQ%3D");
    let reqs = cmd(&mut d, TransmuterCmd::SmartDecode);
    assert_eq!(d.panels().len(), 3);
    assert_eq!(text(&d, 2), "hello world");
    assert_eq!(d.focus(), 2);
    assert_eq!(toasts(&reqs), ["Smart decode · 2 steps"]);
    // Nothing to decode.
    let mut d = Transmuter::default();
    paste(&mut d, "plain words");
    let reqs = cmd(&mut d, TransmuterCmd::SmartDecode);
    assert_eq!(d.panels().len(), 1);
    assert_eq!(toasts(&reqs), ["Nothing to decode · no known encoding"]);
}

#[test]
fn a_jwt_gets_the_jwt_view() {
    let mut d = Transmuter::default();
    paste(&mut d, JWT);
    assert!(d.panels()[0].has_jwt());
    assert_eq!(d.hints(), JWT_HINTS);
    let reqs = cmd(&mut d, TransmuterCmd::SmartDecode);
    assert_eq!(toasts(&reqs), ["Looks like a JWT · showing the JWT view"]);
    assert_eq!(d.panels()[0].view(), PanelView::Jwt);
    let shown = String::from_utf8_lossy(d.panels()[0].editor().message().as_bytes()).into_owned();
    assert!(shown.starts_with("Header · alg HS256 · typ JWT"), "{shown}");
    assert!(
        shown.contains("exp  1970-01-01T00:16:40Z · expired"),
        "{shown}"
    );
    // Read-only, and copy acts on what is shown.
    let (h, reqs) = act(&mut d, Action::Paste("x".into()));
    assert_eq!(h, Handled::Yes);
    assert_eq!(toasts(&reqs), ["The JWT view is read-only"]);
    // Cycle: JWT → text → hex → JWT.
    cmd(&mut d, TransmuterCmd::CycleView);
    assert_eq!(d.panels()[0].view(), PanelView::Text);
    cmd(&mut d, TransmuterCmd::CycleView);
    assert_eq!(d.panels()[0].view(), PanelView::Hex);
    cmd(&mut d, TransmuterCmd::CycleView);
    assert_eq!(d.panels()[0].view(), PanelView::Jwt);
    // Editing it away drops the JWT view.
    cmd(&mut d, TransmuterCmd::View(PanelView::Text));
    act(&mut d, Action::SelectAll);
    paste(&mut d, "nope");
    assert!(!d.panels()[0].has_jwt());
    let reqs = cmd(&mut d, TransmuterCmd::View(PanelView::Jwt));
    assert_eq!(toasts(&reqs), ["No JWT in this panel"]);
    // Without a JWT the cycle skips it.
    cmd(&mut d, TransmuterCmd::CycleView);
    cmd(&mut d, TransmuterCmd::CycleView);
    assert_eq!(d.panels()[0].view(), PanelView::Text);
}

#[test]
fn the_hex_view_is_read_only_and_names_the_way_back() {
    let mut d = Transmuter::default();
    paste(&mut d, "hi");
    cmd(&mut d, TransmuterCmd::View(PanelView::Hex));
    let (_, reqs) = act(&mut d, Action::Paste("x".into()));
    assert_eq!(text(&d, 0), "hi");
    assert!(matches!(
        reqs.first(),
        Some(AppRequest::ToastWithKeys(t, _)) if t == "Hex view is read-only · {transmuter.view_cycle} shows text"
    ));
}

#[test]
fn pickers_open_as_a_menu_and_any_action_forgets_them() {
    let mut d = Transmuter::default();
    paste(&mut d, "aGk=");
    let (h, _) = act(
        &mut d,
        Action::Transmuter(TransmuterCmd::Picker(Picker::Hash)),
    );
    assert_eq!(h, Handled::Instead(Action::ContextMenu));
    let menu = d.context_menu(&MenuTarget::Keyboard).map(|m| m.actions());
    assert_eq!(
        menu,
        Some(
            [
                Transform::Md5,
                Transform::Sha1,
                Transform::Sha256,
                Transform::Sha512
            ]
            .map(|t| Action::Transmuter(TransmuterCmd::Apply(t)))
            .to_vec()
        )
    );
    // The app runs ContextMenu through the tool first: it is forgotten.
    act(&mut d, Action::ContextMenu);
    let panel = d.context_menu(&MenuTarget::Keyboard);
    assert!(panel.is_some_and(|m| m
        .actions()
        .contains(&Action::Transmuter(TransmuterCmd::Clear))));
}

#[test]
fn the_panel_menu_has_pickers_views_and_editing() {
    let mut d = Transmuter::default();
    paste(&mut d, "aGk=");
    let Some(m) = d.context_menu(&MenuTarget::Keyboard) else {
        panic!("no menu");
    };
    let labels: Vec<&str> = m.entries().iter().map(Entry::label).collect();
    assert_eq!(
        labels,
        [
            "Decode as",
            "Encode as",
            "Hash with",
            "Smart decode",
            "",
            "View",
            "Remove transform",
            "Send to the input",
            "",
            "Cut",
            "Copy",
            "Paste",
            "Select all",
            "",
            "Line wrap",
            "Clear Transmuter"
        ]
    );
    let remove = m.item(&Action::Transmuter(TransmuterCmd::RemoveStep));
    assert_eq!(remove.and_then(|i| i.disabled), Some(NO_TRANSFORM));
    let send = m.item(&Action::SendToTransmuter);
    assert_eq!(send.and_then(|i| i.disabled), Some(IS_INPUT));
    let jwt = m.item(&Action::Transmuter(TransmuterCmd::View(PanelView::Jwt)));
    assert_eq!(jwt.and_then(|i| i.disabled), Some(NO_JWT));
    crate::menu::tests::assert_in_palette(&m);
}

// ---- off the UI thread ----------------------------------------------------

/// Input over [`INLINE_MAX`].
fn big(len: usize) -> String {
    "A".repeat(len)
}

#[test]
fn large_jobs_go_to_the_engine_after_a_pause_one_at_a_time() {
    let api = FakeApi::default();
    let mut d = Transmuter::default();
    let mut cx = ToolCx::default();
    let t0 = cx.now();
    paste(&mut d, &big(INLINE_MAX + 1));
    cmd(&mut d, TransmuterCmd::Apply(Transform::HexEncode));
    assert_eq!(d.panels()[1].state(), &State::Pending);
    assert_eq!(api.count(), 0, "debounced");
    assert!(d.deadline().is_some());
    d.tick_with(t0, Some(&api));
    assert_eq!(api.count(), 0, "not due yet");
    d.tick_with(t0 + Duration::from_millis(500), Some(&api));
    assert_eq!(api.count(), 1);
    assert!(d.deadline().is_none(), "nothing due while one is in flight");
    // Typing while it runs: wanted, not sent.
    d.set_focus(0);
    paste(&mut d, "B");
    d.tick_with(t0 + Duration::from_secs(5), Some(&api));
    assert_eq!(api.count(), 1, "one job in flight at a time");
    // The first answer is stale: dropped, and the newer job is sent.
    let first = api.answer(1);
    d.on_decoded(1, &first, Some(&api), &mut cx);
    assert_eq!(d.panels()[1].state(), &State::Pending);
    assert!(d.panels()[1].bytes().is_empty());
    assert_eq!(api.count(), 2);
    // A reply to nothing we asked for changes nothing.
    d.on_decoded(99, &first, Some(&api), &mut cx);
    assert_eq!(d.panels()[1].state(), &State::Pending);
    // The current answer lands.
    let second = api.answer(2);
    d.on_decoded(2, &second, Some(&api), &mut cx);
    assert_eq!(d.panels()[1].state(), &State::Ready);
    assert_eq!(d.panels()[1].bytes().len(), (INLINE_MAX + 2) * 2);
    assert!(text(&d, 1).ends_with("4142"));
}

#[test]
fn an_inline_edit_upstream_supersedes_a_running_job() {
    let api = FakeApi::default();
    let mut d = Transmuter::default();
    let mut cx = ToolCx::default();
    let t0 = cx.now();
    paste(&mut d, &big(INLINE_MAX + 1));
    cmd(&mut d, TransmuterCmd::Apply(Transform::Sha256));
    d.tick_with(t0 + Duration::from_secs(1), Some(&api));
    assert_eq!(api.count(), 1);
    // Shrink the input below the limit: computed here at once.
    d.set_focus(0);
    act(&mut d, Action::SelectAll);
    paste(&mut d, "x");
    assert_eq!(
        text(&d, 1),
        "2d711642b726b04401627ca9fbac32f5c8530fb1903cc4db02258717921a4881"
    );
    // The old job's answer is dropped.
    let stale = api.answer(1);
    d.on_decoded(1, &stale, Some(&api), &mut cx);
    assert_eq!(
        text(&d, 1),
        "2d711642b726b04401627ca9fbac32f5c8530fb1903cc4db02258717921a4881"
    );
}

#[test]
fn an_edit_below_a_running_job_keeps_the_panels_above_it() {
    let api = FakeApi::default();
    let mut d = Transmuter::default();
    let mut cx = ToolCx::default();
    let t0 = cx.now();
    paste(&mut d, &big(INLINE_MAX + 1));
    cmd(&mut d, TransmuterCmd::Apply(Transform::HexEncode));
    d.set_focus(1);
    cmd(&mut d, TransmuterCmd::Apply(Transform::Md5));
    d.tick_with(t0 + Duration::from_secs(1), Some(&api));
    assert_eq!(api.count(), 1);
    // Edit Output 2 by hand while the job from the input runs.
    d.set_focus(2);
    paste(&mut d, "z");
    let out = api.answer(1);
    d.on_decoded(1, &out, Some(&api), &mut cx);
    // Output 1 (above the edit) is applied; the job from Output 1 is sent.
    assert_eq!(d.panels()[1].state(), &State::Ready);
    assert_eq!(api.count(), 2);
    let out = api.answer(2);
    d.on_decoded(2, &out, Some(&api), &mut cx);
    assert_eq!(d.panels()[2].state(), &State::Ready);
    assert_eq!(text(&d, 2).len(), 32);
}

#[test]
fn without_an_engine_a_large_job_waits_for_attach() {
    let api = FakeApi::default();
    let mut d = Transmuter::default();
    let t0 = ToolCx::default().now();
    paste(&mut d, &big(INLINE_MAX + 1));
    cmd(&mut d, TransmuterCmd::Apply(Transform::HexEncode));
    d.tick_with(t0 + Duration::from_secs(1), None);
    assert!(d.deadline().is_none(), "no busy timer without an engine");
    d.dispatch(Some(&api));
    assert_eq!(api.count(), 1);
}

#[test]
fn engine_failures_mark_the_waiting_panels() {
    let api = FakeApi::default();
    let mut d = Transmuter::default();
    let mut cx = ToolCx::default();
    let t0 = cx.now();
    paste(&mut d, &big(INLINE_MAX + 1));
    cmd(&mut d, TransmuterCmd::Apply(Transform::HexEncode));
    d.tick_with(t0 + Duration::from_secs(1), Some(&api));
    d.on_decoded(1, &Err("task panicked".into()), Some(&api), &mut cx);
    assert!(matches!(d.panels()[1].state(), State::Failed(r) if r.contains("task panicked")));
    assert_eq!(
        toasts(&cx.take_requests()),
        ["Transmuter job failed · see the panel"]
    );
}

#[test]
fn decompression_always_goes_to_the_engine() {
    let api = FakeApi::default();
    let mut d = Transmuter::default();
    paste(&mut d, "tiny");
    cmd(&mut d, TransmuterCmd::Apply(Transform::GzipDecode));
    assert_eq!(d.panels()[1].state(), &State::Pending);
    d.tick_with(ToolCx::default().now() + Duration::from_secs(1), Some(&api));
    assert_eq!(api.count(), 1);
}

/// QA G2: picking a different transform below a running job used to drop
/// its whole reply (the steps no longer matched), so the panel between
/// stayed `working…` with stale bytes and the queued job ran on them.
#[test]
fn a_transform_picked_below_a_running_job_still_gets_the_panels_above() {
    let api = FakeApi::default();
    let mut d = Transmuter::default();
    let mut cx = ToolCx::default();
    let t0 = cx.now();
    paste(&mut d, &big(INLINE_MAX + 1));
    cmd(&mut d, TransmuterCmd::Apply(Transform::HexEncode));
    cmd(&mut d, TransmuterCmd::Apply(Transform::Md5));
    d.tick_with(t0 + Duration::from_secs(1), Some(&api));
    assert_eq!(api.count(), 1);
    // While it runs, Output 1 gets another transform.
    d.set_focus(1);
    cmd(&mut d, TransmuterCmd::Apply(Transform::Sha1));
    let out = api.answer(1);
    d.on_decoded(1, &out, Some(&api), &mut cx);
    assert_eq!(d.panels()[1].state(), &State::Ready);
    assert_eq!(d.panels()[1].bytes().len(), (INLINE_MAX + 1) * 2);
    // The job from Output 1 runs on its fresh bytes.
    assert_eq!(api.count(), 2);
    assert_eq!(api.jobs.borrow()[1].input.as_bytes(), d.panels()[1].bytes());
    let out = api.answer(2);
    d.on_decoded(2, &out, Some(&api), &mut cx);
    assert_eq!(d.panels()[2].state(), &State::Ready);
    assert_eq!(text(&d, 2).len(), 40, "SHA-1 hex");
}

/// QA G2: removing the last transform while a job from the input runs
/// used to drop its reply, leaving the panels it fed `working…` for good.
#[test]
fn removing_a_transform_below_a_running_job_keeps_its_result_above() {
    let api = FakeApi::default();
    let mut d = Transmuter::default();
    let mut cx = ToolCx::default();
    let t0 = cx.now();
    paste(&mut d, &big(INLINE_MAX + 1));
    cmd(&mut d, TransmuterCmd::Apply(Transform::HexEncode));
    cmd(&mut d, TransmuterCmd::Apply(Transform::Md5));
    d.tick_with(t0 + Duration::from_secs(1), Some(&api));
    // ✕ on Output 2 (removes Md5) while the job runs.
    cmd(
        &mut d,
        TransmuterCmd::On {
            panel: 2,
            cmd: PanelCmd::Remove,
        },
    );
    assert_eq!(d.panels().len(), 2);
    let out = api.answer(1);
    d.on_decoded(1, &out, Some(&api), &mut cx);
    assert_eq!(d.panels()[1].state(), &State::Ready);
    assert_eq!(d.panels()[1].bytes().len(), (INLINE_MAX + 1) * 2);
    assert_eq!(api.count(), 1, "nothing left to run");
}

/// QA G2: a job queued below a running one used to be sent even when the
/// running one failed the panel it starts from; it then ran on the empty
/// failed panel and marked everything below Ready.
#[test]
fn a_queued_job_from_a_panel_that_just_failed_is_not_sent() {
    let api = FakeApi::default();
    let mut d = Transmuter::default();
    let mut cx = ToolCx::default();
    let t0 = cx.now();
    // Input (big, not hex) -> Hex decode fails -> Md5 -> Sha1.
    paste(&mut d, &big(INLINE_MAX + 1).replace('A', "z"));
    d.set_focus(0);
    cmd(&mut d, TransmuterCmd::Apply(Transform::HexDecode));
    cmd(&mut d, TransmuterCmd::Apply(Transform::Md5));
    cmd(&mut d, TransmuterCmd::Apply(Transform::Sha1));
    d.tick_with(t0 + Duration::from_secs(1), Some(&api));
    let sent = api.count();
    // Edit Output 2 while the job from the input runs.
    d.set_focus(2);
    paste(&mut d, "q");
    let out = api.answer(u64::try_from(sent).unwrap_or(1));
    d.on_decoded(u64::try_from(sent).unwrap_or(1), &out, Some(&api), &mut cx);
    assert!(matches!(d.panels()[1].state(), State::Failed(_)));
    assert_eq!(d.panels()[2].state(), &State::Blocked);
    assert_eq!(api.count(), sent, "nothing sent from a blocked panel");
    assert_eq!(d.panels()[3].state(), &State::Blocked);
    assert!(d.panels()[3].bytes().is_empty());
}

/// QA G2: typing in a panel while its smart decode waits (debounce or in
/// flight) used to turn it into a plain recompute: the smart decode the
/// user asked for silently never happened.
#[test]
fn an_edit_during_a_pending_smart_decode_keeps_it_smart() {
    let api = FakeApi::default();
    let mut d = Transmuter::default();
    let mut cx = ToolCx::default();
    let t0 = cx.now();
    // Big enough for the engine: base64 of a long text.
    let b64 = Transform::Base64Encode {
        variant: Base64Variant::Standard,
    }
    .apply("hello world ".repeat(2000).as_bytes())
    .unwrap_or_default();
    paste(&mut d, &String::from_utf8_lossy(&b64));
    cmd(&mut d, TransmuterCmd::SmartDecode);
    assert_eq!(api.count(), 0, "debounced");
    // The caret is after the paste: a trailing newline (still base64).
    paste(&mut d, "\n");
    d.tick_with(t0 + Duration::from_secs(1), Some(&api));
    assert_eq!(api.count(), 1);
    assert_eq!(api.jobs.borrow()[0].steps, Steps::Smart);
    let out = api.answer(1);
    d.on_decoded(1, &out, Some(&api), &mut cx);
    assert_eq!(d.panels().len(), 2);
    assert!(text(&d, 1).starts_with("hello world"));
}

#[test]
fn clear_says_so_and_the_input_title_drops_zero_bytes() {
    let mut d = Transmuter::default();
    paste(&mut d, "x");
    let reqs = cmd(&mut d, TransmuterCmd::Clear);
    assert_eq!(toasts(&reqs), ["Transmuter cleared"]);
    let mut app = transmuter_app(80, 24);
    let screen = app.screen();
    assert!(screen.contains("▸ Input "), "{screen}");
    assert!(!screen.contains("Input · 0 B"), "{screen}");
    // An empty output keeps its size: there `0 B` is a result.
    d.set_focus(0);
    cmd(&mut d, TransmuterCmd::Apply(Transform::HexDecode));
    assert_eq!(d.panels()[1].state(), &State::Ready);
    app.act(Action::Transmuter(TransmuterCmd::Apply(
        Transform::HexDecode,
    )));
    assert!(
        app.screen().contains("Output 1 · Hex decode · 0 B"),
        "{}",
        app.screen()
    );
}

/// UX review 8.2 #1: a stray Send to Transmuter must not wipe typed input:
/// it is one undoable edit of the Input, and undo recomputes the chain.
#[test]
fn send_to_transmuter_is_undoable_in_the_input() {
    let mut app = App::sized(100, 30);
    app.act(Action::SelectTab(TabId(6)));
    app.type_text("aGk=");
    app.keys("alt+d b enter");
    assert!(app.screen().contains("Output 1 · Base64 decode · 2 B"));
    app.act(Action::SelectTab(TabId(2))).keys("ctrl+n");
    app.type_text("GET / HTTP/1.1");
    app.keys("alt+shift+d");
    app.act(Action::SelectTab(TabId(6)));
    let screen = app.screen();
    assert!(screen.contains("GET / HTTP/1.1"), "{screen}");
    assert!(screen.contains("▸ Input"), "{screen}");
    app.keys("ctrl+z");
    let screen = app.screen();
    assert!(screen.contains("Input · 4 B"), "{screen}");
    assert!(screen.contains("aGk="), "{screen}");
    assert!(
        screen.contains("Output 1 · Base64 decode · 2 B"),
        "{screen}"
    );
    assert!(screen.contains("hi"), "{screen}");
}

/// UX review 8.2 #4: sending from a Transmuter panel names the input, and
/// the panel menu has the mouse twin (disabled on the Input itself).
#[test]
fn send_from_a_transmuter_panel_goes_to_the_input() {
    let mut app = transmuter_app(100, 30);
    app.type_text("aGk=");
    app.keys("alt+d b enter");
    app.keys("alt+shift+d");
    assert_eq!(app.toast(), "Sent 2 B to the input");
    assert!(app.screen().contains("Input · 2 B"), "{}", app.screen());
    // The Input's menu (the send focused it): disabled with its reason.
    assert!(app.screen().contains("▸ Input"), "{}", app.screen());
    app.keys("alt+m");
    let screen = app.screen();
    assert!(screen.contains("Send to the input"), "{screen}");
    assert!(screen.contains("this is the input"), "{screen}");
}

/// QA G2 (open question 7.1, decided in 8.1 #4): panels are editors and
/// `[editor]` is innermost, so an `[editor]` binding on a Transmuter chord
/// (the planned `M-D` decompressed view) would silently shadow it. Guard:
/// every Transmuter default stays reachable under the Transmuter chain.
#[test]
fn no_editor_binding_shadows_the_transmuter_keys() {
    let km = crate::keymap::Keymap::defaults().expect("default keymap parses");
    let chain = [Context::Editor, Context::Transmuter];
    for action in [
        Action::Transmuter(TransmuterCmd::Picker(Picker::Decode)),
        Action::Transmuter(TransmuterCmd::Picker(Picker::Encode)),
        Action::Transmuter(TransmuterCmd::Picker(Picker::Hash)),
        Action::Transmuter(TransmuterCmd::SmartDecode),
        Action::Transmuter(TransmuterCmd::CycleView),
        Action::SendToTransmuter,
    ] {
        assert!(
            !km.bindings_for(&action, &chain).is_empty(),
            "{} is unreachable in Transmuter",
            action.id()
        );
    }
}

// ---- layout ---------------------------------------------------------------

#[test]
fn the_window_keeps_the_focused_panel_on_screen() {
    // Everything fits.
    assert_eq!(
        window(3, 2, 0, 22),
        Window {
            start: 0,
            count: 3,
            scrolls: false
        }
    );
    // 5 panels in 22 rows: 3 shown (2 rows for ▲ ▼), focus followed.
    assert_eq!(window(5, 0, 0, 22).count, 3);
    assert_eq!(window(5, 4, 0, 22).start, 2);
    assert_eq!(window(5, 1, 2, 22).start, 1);
    assert_eq!(window(5, 3, 2, 22).start, 2, "a visible focus keeps top");
    // Tiny areas still show one panel.
    assert_eq!(window(4, 3, 0, 5).count, 1);
    assert_eq!(window(0, 0, 0, 0).count, 1);
}

#[test]
fn bars_shorten_their_labels_before_dropping_anything() {
    let mut d = Transmuter::default();
    paste(&mut d, "x");
    let p = &d.panels()[0];
    let texts = |w| -> Vec<String> { bar_items(p, w).into_iter().map(|b| b.text).collect() };
    assert_eq!(
        texts(76),
        [
            " Text ",
            " Hex ",
            " Decode as ▾ ",
            " Encode as ▾ ",
            " Hash with ▾ ",
            " Smart decode "
        ]
    );
    assert_eq!(
        texts(56),
        [
            " Text ",
            " Hex ",
            " Decode ▾ ",
            " Encode ▾ ",
            " Hash ▾ ",
            " Smart "
        ]
    );
    assert_eq!(texts(30).len(), 3, "the rightmost go first");
}

#[test]
fn size_labels() {
    assert_eq!(size_label(0), "0 B");
    assert_eq!(size_label(1023), "1023 B");
    assert_eq!(size_label(4096), "4.0 KiB");
    assert_eq!(size_label(10 * 1024 * 1024), "10.0 MiB");
}

// ---- the whole UI ---------------------------------------------------------

fn transmuter_app(w: u16, h: u16) -> App {
    let mut app = App::sized(w, h);
    app.act(Action::SelectTab(TabId(6)));
    assert_eq!(app.active(), ToolId::Transmuter);
    app
}

#[test]
fn empty_transmuter_teaches_the_next_step() {
    let mut app = transmuter_app(80, 24);
    assert_eq!(app.chain(), [Context::Editor, Context::Transmuter]);
    let screen = app.screen();
    assert!(screen.contains("Nothing to decode yet"), "{screen}");
    assert!(
        screen.contains("Alt+Shift+D sends a selection from any message"),
        "{screen}"
    );
    assert_screen!(app, "transmuter_empty");
    app.resize(60, 16);
    assert_screen!(app, "transmuter_empty");
}

#[test]
fn keyboard_chain_with_picker_menus() {
    let mut app = transmuter_app(80, 24);
    app.type_text("aGVsbG8=");
    // Alt+D opens Decode as at its button; `b` jumps to Base64 decode (the
    // first of the two `b` rows, Base32 decode being the second), `Enter`
    // runs it.
    app.keys("alt+d");
    assert_screen!(app, "transmuter_decode_picker");
    app.keys("b enter");
    let screen = app.screen();
    assert!(
        screen.contains("Output 1 · Base64 decode · 5 B"),
        "{screen}"
    );
    assert!(screen.contains("hello"), "{screen}");
    // Alt+E on the output, then Hex encode via the menu's arrow keys.
    app.keys("alt+e");
    app.keys("h enter");
    let screen = app.screen();
    assert!(screen.contains("Output 2 · Hex encode · 10 B"), "{screen}");
    assert!(screen.contains("68656c6c6f"), "{screen}");
    assert_screen!(app, "transmuter_chain");
    // The status bar names the Transmuter keys.
    assert!(screen.contains("M-S smart"), "{screen}");
    app.resize(60, 16);
    assert_screen!(app, "transmuter_chain");
}

#[test]
fn mouse_drives_pickers_views_and_scrolling() {
    let mut app = transmuter_app(80, 24);
    // Long enough for smart decode (short base64 collides with words).
    app.type_text("aGVsbG8gd29ybGQ=");
    // Click Decode as, then release on Base64 decode.
    let (x, y) = app.find_text("Decode as ▾");
    app.click(x + 1, y);
    let (x, y) = app.find_text("Base64 decode");
    app.click(x, y);
    assert!(
        app.screen().contains("Output 1 · Base64 decode · 11 B"),
        "{}",
        app.screen()
    );
    // Hex chip on the output.
    let (x, y) = app.find(|t| {
        *t == HitTarget::Button(Box::new(Action::Transmuter(TransmuterCmd::On {
            panel: 1,
            cmd: PanelCmd::View(PanelView::Hex),
        })))
    });
    app.click(x, y);
    assert!(
        app.screen().contains("00000000  68 65 6c 6c"),
        "{}",
        app.screen()
    );
    // Smart decode on the input by click.
    let (x, y) = app.find(|t| {
        *t == HitTarget::Button(Box::new(Action::Transmuter(TransmuterCmd::On {
            panel: 0,
            cmd: PanelCmd::Smart,
        })))
    });
    app.click(x, y);
    assert_eq!(app.toast(), "Smart decode · 1 step");
    // The ✕ removes the output (release on the same cell).
    let (x, y) = app.find_text("✕");
    app.click(x, y);
    assert!(!app.screen().contains("Output 1"), "{}", app.screen());
}

#[test]
fn panels_scroll_into_view_at_60x16() {
    let mut app = transmuter_app(60, 16);
    app.type_text("x");
    for _ in 0..4 {
        app.keys("alt+e h enter");
    }
    let screen = app.screen();
    assert!(screen.contains("more above"), "{screen}");
    assert!(screen.contains("Output 4 · Hex encode"), "{screen}");
    assert_screen!(app, "transmuter_scrolled");
    // Clicking `▲` focuses the panel just above the window.
    let (x, y) = app.find_text("▲");
    app.click(x, y);
    let screen = app.screen();
    assert!(screen.contains("▸ Output 2"), "{screen}");
    // The classic strip row (TX-T8) leaves room for one panel between
    // the two arrows.
    assert!(screen.contains("▼ 2 more below"), "{screen}");
    // Tab past the last panel wraps to the input.
    app.keys("tab tab tab");
    assert!(app.screen().contains("▸ Input"), "{}", app.screen());
}

#[test]
fn right_click_opens_the_panel_menu() {
    let mut app = transmuter_app(80, 24);
    app.type_text("aGk=");
    let (x, y) = app.pane(0);
    app.right_click(x, y);
    assert_screen!(app, "transmuter_panel_menu");
    app.keys("esc");
}

#[test]
fn jwt_view_on_screen() {
    let mut app = transmuter_app(100, 30);
    app.paste(JWT);
    app.keys("alt+s");
    let screen = app.screen();
    assert!(screen.contains("Input · 84 B · JWT"), "{screen}");
    assert!(screen.contains("\"sub\": \"1234\""), "{screen}");
    assert_screen!(app, "transmuter_jwt");
}

#[test]
fn send_to_transmuter_from_recast_takes_the_selection_or_everything() {
    let mut app = App::sized(100, 30);
    app.act(Action::SelectTab(TabId(2))).keys("ctrl+n");
    app.type_text("GET /?q=aGk%3D HTTP/1.1");
    // No selection: the whole message.
    app.keys("alt+shift+d");
    assert_eq!(app.toast(), "Sent 23 B to Transmuter · goes to Transmuter");
    assert_eq!(app.active(), ToolId::Recast, "never switches by itself");
    // A selection: just those bytes (`aGk%3D`), via the editor's menu.
    app.keys("end");
    for _ in 0..9 {
        app.keys("left");
    }
    for _ in 0..6 {
        app.keys("shift+left");
    }
    app.keys("alt+m");
    let (x, y) = app.find_text("Send to Transmuter");
    app.click(x, y);
    assert_eq!(app.toast(), "Sent 6 B to Transmuter · goes to Transmuter");
    app.act(Action::SelectTab(TabId(6)));
    let screen = app.screen();
    assert!(screen.contains("Input · 6 B"), "{screen}");
    assert!(screen.contains("aGk%3D"), "{screen}");
    // From the palette.
    app.act(Action::SelectTab(TabId(2)));
    app.act(Action::SendToTransmuter);
    assert_eq!(app.toast(), "Sent 6 B to Transmuter · goes to Transmuter");
}

#[test]
fn send_to_transmuter_with_no_editor_says_so() {
    let mut app = App::sized(80, 24);
    app.act(Action::SelectTab(ToolId::Extensions.tab()));
    app.act(Action::SendToTransmuter);
    assert_eq!(app.toast(), "Nothing to send · select text in a message");
}

#[test]
fn a_sent_message_runs_through_the_existing_chain() {
    let mut app = transmuter_app(80, 24);
    app.type_text("x");
    app.keys("alt+e h enter");
    app.request(AppRequest::SendToTransmuter {
        bytes: b"AB".to_vec(),
        from_transmuter: false,
    });
    assert!(app.screen().contains("4142"), "{}", app.screen());
}

/// QA G2 regression (the ten-MiB flake): the app built tool contexts on
/// the wall clock, so the debounce deadline was `real now + 120 ms` while
/// ticks ran on the app's clock. Whenever setup took longer than the
/// test's tick (a loaded machine), the job was never sent and the panel
/// stayed `working…` for good. Real time passing must not matter.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_debounce_follows_the_app_clock() {
    use crate::testkit::RealEngine;
    let mut rig = RealEngine::start().await;
    let mut app = App::sized(80, 24);
    app.attach(&rig);
    app.act(Action::SelectTab(TabId(6)));
    app.request(AppRequest::SendToTransmuter {
        bytes: vec![b'a'; INLINE_MAX + 1],
        from_transmuter: false,
    });
    // Wall time passes (a slow setup); the app's (fake) clock does not.
    std::thread::sleep(Duration::from_millis(400));
    app.act(Action::Transmuter(TransmuterCmd::Apply(
        Transform::HexEncode,
    )));
    app.tick(200);
    app.wait_for_screen(&mut rig, "Output 1 · Hex encode · 32.0 KiB")
        .await;
    rig.shutdown(Duration::from_secs(5)).await;
}

/// G2-UI: a 10 MiB input through the real engine. The UI stays live (the
/// chain is pending right after the action) and the result arrives as a
/// notice.
///
/// QA G2 (flake under a loaded `cargo test --workspace`): the root cause
/// was the clock (see `the_debounce_follows_the_app_clock`); besides,
/// responsiveness is proved without the wall clock (the job is on the
/// engine and the UI handles and draws further actions before its notice
/// is applied), and completion gets a deadline sized for a debug build on
/// a busy machine. H3 QA: it still timed out at times under heavy load,
/// so the input is 2 MiB (128 times the inline limit: the same proof for
/// a fifth of the debug-build work).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_large_input_runs_on_the_engine_not_the_ui_thread() {
    use crate::testkit::RealEngine;
    let mut rig = RealEngine::start().await;
    let mut app = App::sized(80, 24);
    app.attach(&rig);
    app.act(Action::SelectTab(TabId(6)));
    app.request(AppRequest::SendToTransmuter {
        bytes: vec![b'a'; 2 * 1024 * 1024],
        from_transmuter: false,
    });
    app.act(Action::Transmuter(TransmuterCmd::Apply(
        Transform::HexEncode,
    )));
    // Nothing ran inline: the output waits, and the debounce sends it.
    assert!(app.screen().contains("working…"), "{}", app.screen());
    app.tick(500);
    assert!(
        app.screen().contains("Output 1 · Hex encode · working…"),
        "{}",
        app.screen()
    );
    // The job is out; the UI still takes actions and draws them (its
    // reply only lands through the notice channel, pumped below).
    app.act(Action::FocusPrev);
    assert!(app.screen().contains("▸ Input"), "{}", app.screen());
    app.act(Action::FocusNext);
    assert!(app.screen().contains("▸ Output 1"), "{}", app.screen());
    assert!(app.screen().contains("working…"), "{}", app.screen());
    app.wait_for_screen_within(
        &mut rig,
        "Output 1 · Hex encode · 4.0 MiB",
        Duration::from_secs(120),
    )
    .await;
    rig.shutdown(Duration::from_secs(5)).await;
}

// ---- find and replace (PT042-A P6) ------------------------------------------------

fn tool(app: &App) -> &Transmuter {
    app.state
        .tools
        .get(ToolId::Transmuter.index())
        .and_then(|t| t.as_any())
        .and_then(|a| a.downcast_ref::<Transmuter>())
        .unwrap_or_else(|| panic!("no Transmuter"))
}

/// Ctrl+F in a panel opens the message role's bar there; replace is an edit
/// (the chain below runs again, one undo takes it back) and hex is read.
#[test]
fn a_panel_has_find_and_replace() {
    let mut app = App::sized(120, 40);
    app.act(Action::SelectTab(ToolId::Transmuter.tab()))
        .act(Action::Transmuter(TransmuterCmd::ShowPanels))
        .settle();
    app.type_text("one two one");
    app.act(Action::Transmuter(TransmuterCmd::Apply(B64_ENCODE)))
        .settle();
    app.act(Action::Transmuter(TransmuterCmd::On {
        panel: 0,
        cmd: PanelCmd::Focus,
    }));
    app.keys("ctrl+f")
        .type_text("one")
        .keys("tab")
        .type_text("1");
    assert!(
        app.screen().contains("1/2") || app.screen().contains("2/2"),
        "{}",
        app.screen()
    );
    assert_eq!(app.chain(), [Context::TextInput, Context::Transmuter]);
    assert_screen!(app, "transmuter_find");
    let (x, y) = app.find_text(" All ");
    app.click(x + 1, y).settle();
    assert_eq!(tool(&app).panels[0].bytes(), b"1 two 1");
    assert_eq!(tool(&app).panels[1].bytes(), b"MSB0d28gMQ==");
    app.keys("esc ctrl+z").settle();
    assert_eq!(tool(&app).panels[0].bytes(), b"one two one");
    // The output's bar is its own; hex is find only.
    app.act(Action::Transmuter(TransmuterCmd::On {
        panel: 1,
        cmd: PanelCmd::View(PanelView::Hex),
    }));
    app.keys("ctrl+f").type_text("d");
    assert!(tool(&app).panels[1].typing());
    assert!(!tool(&app).panels[0].find().open());
    assert!(!app.screen().contains("replace with"), "{}", app.screen());
}
