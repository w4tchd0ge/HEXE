//! Playtest J2 under the lens shell: "Remove…" counts a rule live (the
//! engine's answer, never an older text's), says a bad rule inline, and
//! removes only what its count showed. By keyboard and mouse.

use std::time::Instant;

use hexe_core::assets::Removal;
use hexe_core::surface::entries::EntrySpec;

use super::super::super::remove::{MENU_GROUP, MENU_REMOVE_MATCHING};
use super::super::super::remove_form::{Count, Rule, COUNTING, NOTHING, TITLE, WAIT_COUNT};
use super::super::super::tests::{Call, Fake};
use super::super::super::{Modal, TargetApi};
use super::*;
use crate::engine::assets::AssetsReply;
use crate::engine::EngineNotice;
use crate::tools::{AppRequest, ToolCx};

fn act(t: &mut Target, api: &Fake, action: Action) -> Vec<String> {
    let mut cx = ToolCx::at(None, Instant::now());
    let _ = t.handle_with(&action, Some(api as &dyn TargetApi), &mut cx);
    cx.take_requests()
        .iter()
        .filter_map(|r| match r {
            AppRequest::Toast(t, _) => Some(t.clone()),
            _ => None,
        })
        .collect()
}

fn key(t: &mut Target, api: &Fake, k: crate::keymap::chord::Key) -> Vec<String> {
    act(
        t,
        api,
        Action::Key(crate::keymap::KeyChord::new(crate::keymap::Mods::NONE, k)),
    )
}

fn type_text(t: &mut Target, api: &Fake, text: &str) {
    for c in text.chars() {
        key(t, api, crate::keymap::chord::Key::Char(c));
    }
}

fn reply(t: &mut Target, api: &Fake, request: u64, r: Result<AssetsReply, String>) -> Vec<String> {
    let mut cx = ToolCx::at(None, Instant::now());
    t.on_notice(
        &EngineNotice::Assets { request, result: r },
        Some(api),
        &mut cx,
    );
    cx.take_requests()
        .iter()
        .filter_map(|r| match r {
            AppRequest::Toast(t, _) => Some(t.clone()),
            _ => None,
        })
        .collect()
}

fn form(t: &Target) -> &super::super::super::remove_form::RemoveForm {
    match &t.modal {
        Some(Modal::Remove(f)) => f,
        _ => panic!("the form is not open"),
    }
}

fn counted(api: &Fake) -> Vec<EntrySpec> {
    api.calls()
        .into_iter()
        .filter_map(|c| match c {
            Call::RemoveCount(s) => Some(s),
            _ => None,
        })
        .collect()
}

fn known(matched: u64, total: u64) -> Result<AssetsReply, String> {
    Ok(AssetsReply::RemoveCount {
        matched,
        total,
        capped: false,
    })
}

/// The count follows the typing: each valid text is counted, the answer
/// to an older text is dropped, Enter waits for the count on screen, and
/// the removal asks the engine with the rule as typed.
#[test]
fn the_count_is_live_and_enter_removes_what_it_showed() {
    let api = Fake::default();
    let mut t = mock_target();
    act(&mut t, &api, Action::Target(TargetCmd::MapRemoveMatching));
    assert_eq!(form(&t).rule, Rule::Status, "no filter: the status rule");
    assert!(counted(&api).is_empty(), "an empty field asks nothing");
    type_text(&mut t, &api, "40");
    assert!(counted(&api).is_empty(), "40 is no status code yet");
    assert_eq!(
        form(&t).count_line(),
        ("40 is not a status code (100 to 599)".to_owned(), true)
    );
    type_text(&mut t, &api, "4");
    assert_eq!(counted(&api), [EntrySpec::Status("404".into())]);
    let first = api.next.get();
    assert_eq!(form(&t).count_line().0, COUNTING);
    // Enter before the count: nothing is removed.
    assert_eq!(
        key(&mut t, &api, crate::keymap::chord::Key::Enter),
        [WAIT_COUNT]
    );
    // The text changes; the first answer is late and dropped.
    type_text(&mut t, &api, " 403");
    let second = api.next.get();
    assert_ne!(first, second);
    reply(&mut t, &api, first, known(999, 1_930));
    assert_eq!(form(&t).count_line().0, COUNTING, "an older text's count");
    reply(&mut t, &api, second, known(214, 1_930));
    assert_eq!(form(&t).count_line().0, "removes 214 of 1,930 entries");
    // Enter removes with the rule as typed; the form closes.
    assert!(key(&mut t, &api, crate::keymap::chord::Key::Enter).is_empty());
    assert!(t.modal.is_none());
    assert!(api
        .calls()
        .contains(&Call::RemoveMatching(EntrySpec::Status("404 403".into()))));
    let took = Removal {
        urls: 12,
        rules: 214,
        ..Removal::default()
    };
    let said = reply(&mut t, &api, api.next.get(), Ok(AssetsReply::Removed(took)));
    assert_eq!(
        said,
        ["Removed 214 entries · 12 found URLs · Restore last removal undoes it"]
    );
    assert!(api.calls().contains(&Call::Rebuild));
}

/// A rule that names nothing removes nothing; a failed count is said; a
/// regex error is inline and never reaches the engine; Esc closes.
#[test]
fn nothing_matching_and_bad_rules_remove_nothing() {
    let api = Fake::default();
    let mut t = mock_target();
    act(&mut t, &api, Action::Target(TargetCmd::MapRemoveMatching));
    type_text(&mut t, &api, "500");
    reply(&mut t, &api, api.next.get(), known(0, 23));
    assert_eq!(form(&t).count_line().0, "matches none of 23 entries");
    assert_eq!(
        key(&mut t, &api, crate::keymap::chord::Key::Enter),
        [NOTHING]
    );
    assert!(t.modal.is_some());
    // Down twice: the regex rule, its own (empty) field.
    key(&mut t, &api, crate::keymap::chord::Key::Down);
    key(&mut t, &api, crate::keymap::chord::Key::Down);
    assert_eq!(form(&t).rule, Rule::Regex);
    api.clear();
    type_text(&mut t, &api, "(a");
    assert!(counted(&api).is_empty(), "{:?}", api.calls());
    assert_eq!(
        form(&t).count_line(),
        ("unclosed group at 0".to_owned(), true)
    );
    assert!(key(&mut t, &api, crate::keymap::chord::Key::Enter).is_empty());
    assert!(t.modal.is_some(), "Enter on a bad rule does nothing");
    type_text(&mut t, &api, ")");
    assert_eq!(counted(&api), [EntrySpec::Regex("(a)".into())]);
    reply(
        &mut t,
        &api,
        api.next.get(),
        Err("assets are not available".into()),
    );
    assert_eq!(
        form(&t).count,
        Count::Failed("assets are not available".into())
    );
    key(&mut t, &api, crate::keymap::chord::Key::Esc);
    assert!(t.modal.is_none());
    assert!(!api
        .calls()
        .iter()
        .any(|c| matches!(c, Call::RemoveMatching(_))));
}

/// With a filter on, the form opens on the filter's rule and counts it at
/// once; Everything says what else goes.
#[test]
fn the_view_rule_carries_the_maps_filter() {
    let api = Fake::default();
    let mut t = mock_target();
    t.tree.filter.text = "api".into();
    t.tree.filter.hide_404 = true;
    act(&mut t, &api, Action::Target(TargetCmd::MapRemoveMatching));
    assert_eq!(form(&t).rule, Rule::View);
    let want = EntrySpec::View {
        text: "api".into(),
        in_scope: false,
        hide_404: true,
        hide_static: false,
    };
    assert_eq!(counted(&api), std::slice::from_ref(&want));
    let Count::Counting(Some(id)) = form(&t).count else {
        panic!("{:?}", form(&t).count);
    };
    reply(&mut t, &api, id, known(6, 23));
    assert_eq!(form(&t).count_line().0, "removes 6 of 23 entries");
    key(&mut t, &api, crate::keymap::chord::Key::Up);
    assert_eq!(form(&t).rule, Rule::Everything);
    reply(&mut t, &api, api.next.get(), known(23, 23));
    assert_eq!(
        form(&t).count_line().0,
        "removes all 23 entries, and every host and service"
    );
    key(&mut t, &api, crate::keymap::chord::Key::Enter);
    assert!(api
        .calls()
        .contains(&Call::RemoveMatching(EntrySpec::Everything)));
    let said = reply(
        &mut t,
        &api,
        api.next.get(),
        Ok(AssetsReply::Removed(Removal {
            hosts: 2,
            services: 7,
            urls: 2,
            facts: 0,
            rules: 1,
        })),
    );
    assert_eq!(
        said,
        ["Removed everything · 2 hosts, 7 services, 2 found URLs · Restore last removal undoes it"]
    );
}

/// The form on screen at 80×24 and 160×45; rules by click, typing in the
/// field, the buttons by mouse; the action is in the palette and the
/// row's menu, with no default chord.
#[test]
fn the_form_by_keys_and_mouse() {
    for (w, h) in [(80, 24), (160, 45)] {
        let mut t = mock_target();
        select(&mut t, "shop.acme.test");
        let mut a = lens_app(t, w, h);
        let (x, y) = a.find_text("shop.acme.test");
        a.right_click(x, y);
        a.settle();
        let (mx, my) = a.find_text(MENU_GROUP);
        a.click(mx, my);
        a.settle();
        let (mx, my) = a.find_text(MENU_REMOVE_MATCHING);
        a.click(mx, my);
        a.settle();
        let screen = a.screen();
        assert!(screen.contains(TITLE), "{screen}");
        assert!(screen.contains("Codes ›"), "{screen}");
        assert!(screen.contains("no filter is on"), "{screen}");
        // Typing goes to the field; a bad list is said inline.
        a.type_text("9xx");
        a.settle();
        assert!(
            a.screen().contains("9xx is not a status class"),
            "{}",
            a.screen()
        );
        assert_screen!(a, "map_remove_form");
        // QA J2: with an error and no count `[ Remove ]` is drawn disabled.
        let (bx, by) = a.find_text("[ Remove ]");
        let fg = a.buffer().cell((bx + 2, by)).map(|c| c.fg);
        assert_eq!(fg, Some(a.state.theme.text_disabled));
        // A click picks another rule: its field and placeholder show.
        let (x, y) = a.find_text("By regex over the path");
        a.click(x, y);
        a.settle();
        assert!(a.screen().contains("Regex ›"), "{}", a.screen());
        // A click on the greyed rule changes nothing.
        let (x, y) = a.find_text("Shown by the filter");
        a.click(x, y);
        a.settle();
        assert!(a.screen().contains("Regex ›"), "{}", a.screen());
        // Mouse: Cancel closes.
        let (x, y) = a.find_text("[ Cancel ]");
        a.click(x, y);
        a.settle();
        assert!(!a.screen().contains(TITLE));
        // Keyboard: the palette action opens it, Esc closes it.
        a.act(Action::Target(TargetCmd::MapRemoveMatching));
        a.settle();
        assert!(a.screen().contains(TITLE));
        a.keys("esc");
        assert!(!a.screen().contains(TITLE));
    }
    let a = lens_app(mock_target(), 120, 40);
    let keymap = crate::keymap::Keymap::defaults().unwrap();
    let action = Action::Target(TargetCmd::MapRemoveMatching);
    assert!(Action::all().contains(&action));
    assert!(keymap.bindings_for(&action, &a.chain()).is_empty());
}
