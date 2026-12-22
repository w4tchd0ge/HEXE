//! Playtest K1: the method picker (`recast.md` §E), by key and by mouse.
//! The bar's `[ POST ▾ ]`, the request menu's `Change method` row and the
//! palette action open one picker; a pick is one undo step.

use super::*;
use crate::action::MethodPick;

const FORM: &[u8] = b"POST /login?next=%2F HTTP/1.1\r\nHost: shop.test\r\nContent-Type: application/x-www-form-urlencoded\r\nContent-Length: 17\r\n\r\nuser=alice&pass=x";

fn lens_at(r: Recast, w: u16, h: u16) -> App {
    let mut app = App::with_state(app_with(r), w, h);
    app.lens();
    app
}

fn recast(app: &App) -> &Recast {
    match app
        .state
        .tools
        .get(ToolId::Recast.index())
        .and_then(|t| t.as_any())
        .and_then(|a| a.downcast_ref::<Recast>())
    {
        Some(r) => r,
        None => panic!("no Recast"),
    }
}

fn request(r: &Recast) -> String {
    String::from_utf8_lossy(active(r).request().as_bytes()).into_owned()
}

fn pick(r: &mut Recast, method: &'static str) -> Vec<String> {
    let mut c = cx();
    r.handle(&Action::RecastSetMethod(MethodPick::Named(method)), &mut c);
    toasts(&c.take_requests())
}

#[test]
fn a_form_post_becomes_a_get_and_one_undo_brings_it_back() {
    let mut r = tab_with(FORM);
    assert_eq!(
        pick(&mut r, "GET"),
        ["Method GET · form body is now the query"]
    );
    assert_eq!(
        request(&r),
        "GET /login?next=%2F&user=alice&pass=x HTTP/1.1\r\nHost: shop.test\r\n\r\n"
    );
    // One undo step, whichever pane has focus when it is asked for.
    r.panes.set_focus(REQUEST);
    r.handle(&Action::Undo, &mut cx());
    assert_eq!(active(&r).request().as_bytes(), FORM);
    r.handle(&Action::Redo, &mut cx());
    assert!(request(&r).starts_with("GET /login?next=%2F&user=alice&pass=x "));
    // And back: the query is the form body again, the length stated (Auto
    // length is on by default, B7).
    assert_eq!(
        pick(&mut r, "POST"),
        ["Method POST · query is now a form body"]
    );
    assert_eq!(
        request(&r),
        "POST /login HTTP/1.1\r\nHost: shop.test\r\nContent-Type: application/x-www-form-urlencoded\r\nContent-Length: 26\r\n\r\nnext=%2F&user=alice&pass=x"
    );
}

#[test]
fn content_length_follows_the_tabs_auto_length() {
    let mut r = tab_with(b"GET /s?q=1 HTTP/1.1\r\nHost: shop.test\r\n\r\n");
    r.handle(&Action::RecastAutoContentLength, &mut cx());
    assert!(!active(&r).options().update_content_length);
    pick(&mut r, "PUT");
    assert_eq!(
        request(&r),
        "PUT /s HTTP/1.1\r\nHost: shop.test\r\nContent-Type: application/x-www-form-urlencoded\r\n\r\nq=1",
        "as written: no Content-Length is added with the switch off"
    );
}

#[test]
fn a_json_body_is_kept_and_the_same_method_changes_nothing() {
    let mut r = one_tab();
    let before = request(&r);
    assert_eq!(pick(&mut r, "POST"), ["The request already uses POST"]);
    assert_eq!(request(&r), before);
    assert_eq!(pick(&mut r, "DELETE"), ["Method DELETE · the body is kept"]);
    assert_eq!(request(&r), before.replacen("POST", "DELETE", 1));
    assert_eq!(pick(&mut r, "PATCH"), ["Method PATCH"]);
}

#[test]
fn the_brief_view_shows_the_change_too() {
    let mut r = one_tab();
    r.set_req_view(crate::tools::peek::MsgView::Brief);
    assert!(r.brief_shown());
    assert_eq!(pick(&mut r, "PUT"), ["Method PUT"]);
    assert!(request(&r).starts_with("PUT /api/login "));
    assert!(r.brief_shown(), "a named action does not leave the view");
}

#[test]
fn with_no_request_the_picker_says_so() {
    let mut r = Recast::default();
    let mut c = cx();
    r.handle(&Action::RecastMethodMenu, &mut c);
    let reqs = c.take_requests();
    assert_eq!(toasts(&reqs), [NO_REQUEST]);
    assert!(!reqs.iter().any(|q| matches!(q, AppRequest::OpenMenu(_))));
    // A request with no request line has no method to change.
    let mut r = tab_with(b"");
    let mut c = cx();
    r.handle(&Action::RecastMethodMenu, &mut c);
    assert_eq!(
        toasts(&c.take_requests()),
        ["The request has no request line"]
    );
}

#[test]
fn the_picker_ticks_the_requests_method_and_is_in_the_request_menu() {
    let mut r = one_tab();
    let mut c = cx();
    r.handle(&Action::RecastMethodMenu, &mut c);
    let rows = c
        .take_requests()
        .into_iter()
        .find_map(|q| match q {
            AppRequest::OpenMenu(rows) => Some(rows),
            _ => None,
        })
        .unwrap_or_default();
    let labels: Vec<String> = rows
        .iter()
        .filter_map(|e| match e {
            Entry::Item(i) => Some(format!(
                "{}{}",
                if i.checked == Some(true) { "✓" } else { "" },
                i.label
            )),
            _ => None,
        })
        .collect();
    assert_eq!(
        labels,
        [
            "GET",
            "✓POST",
            "PUT",
            "PATCH",
            "DELETE",
            "HEAD",
            "OPTIONS",
            "Custom…"
        ]
    );
    // The request pane's menu carries the same rows under one row.
    r.panes.set_focus(REQUEST);
    let Some(menu) = r.context_menu(&MenuTarget::Keyboard) else {
        panic!("a menu");
    };
    let sub = menu.entries().iter().find_map(|e| match e {
        Entry::Submenu(s) if s.label == "Change method" => Some(s),
        _ => None,
    });
    let Some(sub) = sub else {
        panic!("no Change method row");
    };
    assert_eq!(sub.note.as_deref(), Some("POST"));
    assert_eq!(sub.entries, rows);
    // The response pane's menu does not.
    r.panes.set_focus(RESPONSE);
    let Some(menu) = r.context_menu(&MenuTarget::Keyboard) else {
        panic!("a menu");
    };
    assert!(!menu.entries().iter().any(|e| e.label() == "Change method"));
}

#[test]
fn a_custom_method_is_typed_and_a_bad_one_keeps_the_field_open() {
    let mut r = one_tab();
    r.handle(&Action::RecastSetMethod(MethodPick::Custom), &mut cx());
    assert!(matches!(r.modal, Some(Modal::Method { .. })));
    assert_eq!(r.focus_chain(), [Context::TextInput, Context::Recast]);
    // The current method is selected: typing replaces it.
    for c in "A B".chars() {
        r.handle(&key(c), &mut cx());
    }
    let mut c = cx();
    r.handle(&Action::Confirm, &mut c);
    assert_eq!(
        toasts(&c.take_requests()),
        ["Method not changed · no spaces or controls"]
    );
    assert!(matches!(r.modal, Some(Modal::Method { .. })), "still open");
    assert!(request(&r).starts_with("POST /api/login "));
    r.handle(&Action::SelectAll, &mut cx());
    for c in "PROPFIND".chars() {
        r.handle(&key(c), &mut cx());
    }
    let mut c = cx();
    r.handle(&Action::Confirm, &mut c);
    assert_eq!(toasts(&c.take_requests()), ["Method PROPFIND"]);
    assert!(r.modal.is_none());
    assert!(request(&r).starts_with("PROPFIND /api/login HTTP/1.1\r\n"));
    // Esc leaves the request alone.
    r.handle(&Action::RecastSetMethod(MethodPick::Custom), &mut cx());
    r.handle(&key('X'), &mut cx());
    r.handle(&Action::Cancel, &mut cx());
    assert!(r.modal.is_none());
    assert!(request(&r).starts_with("PROPFIND "));
}

/// Every toast of the picker fits the 44 cells a Recast toast has.
#[test]
fn method_toasts_fit() {
    let mut r = tab_with(FORM);
    for m in ["OPTIONS", "POST", "OPTIONS", "DELETE", "PATCH", "PATCH"] {
        for t in pick(&mut r, m) {
            assert!(crate::ui::width(&t) <= TOAST_CELLS, "{t:?}");
        }
    }
    let long = "X".repeat(64);
    match r.try_set_method(long.as_bytes()) {
        Ok(t) => assert!(crate::ui::width(&t) <= TOAST_CELLS, "{t:?}"),
        Err(e) => panic!("{e}"),
    }
    for bad in ["", "A B", &"X".repeat(65)] {
        match r.try_set_method(bad.as_bytes()) {
            Err(why) => {
                let t = format!("Method not changed · {why}");
                assert!(crate::ui::width(&t) <= TOAST_CELLS, "{t:?}");
            }
            Ok(t) => panic!("{bad:?} accepted: {t}"),
        }
    }
}

#[test]
fn the_bar_button_opens_the_picker_and_a_click_on_a_row_sets_the_method() {
    let mut app = lens_at(tab_with(FORM), 120, 40);
    let (x, y) = app.find_text("POST ▾");
    assert_eq!(y, app.below_bar(2), "the action bar");
    assert_eq!(
        app.hits().hit(x + 2, y),
        Some(&HitTarget::Button(Box::new(Action::RecastMethodMenu)))
    );
    app.click(x + 2, y);
    insta::assert_snapshot!("recast_method_picker_120x40", app.screen());
    let (mx, my) = app.find_text("OPTIONS");
    app.click(mx + 1, my);
    assert!(
        request(recast(&app)).starts_with("OPTIONS /login?next=%2F&user=alice&pass=x HTTP/1.1"),
        "{}",
        request(recast(&app))
    );
    assert!(app.screen().contains("OPTIONS ▾"), "{}", app.screen());
    // By keyboard: the action, then the menu's own keys. QA K1: the
    // picker opens on the request's own method, so Enter keeps it.
    app.act(Action::RecastMethodMenu);
    assert!(
        app.screen()
            .contains(crate::tools::recast::method::FORM_NOTE),
        "{}",
        app.screen()
    );
    app.keys("enter");
    assert!(request(recast(&app)).starts_with("OPTIONS "));
    assert_eq!(app.toast(), "The request already uses OPTIONS");
    app.act(Action::RecastMethodMenu);
    app.keys("up up up up up enter");
    assert!(
        request(recast(&app)).starts_with("POST /login HTTP/1.1"),
        "{}",
        request(recast(&app))
    );
}

#[test]
fn the_picker_and_the_custom_field_at_80x24() {
    let mut app = lens_at(tab_with(FORM), 80, 24);
    assert!(app.screen().contains("POST ▾"), "{}", app.screen());
    app.act(Action::RecastMethodMenu);
    insta::assert_snapshot!("recast_method_picker_80x24", app.screen());
    let (x, y) = app.find_text("Custom…");
    app.click(x + 1, y);
    app.type_text("TRACE");
    insta::assert_snapshot!("recast_method_custom_80x24", app.screen());
    app.keys("enter");
    assert!(
        request(recast(&app)).starts_with("TRACE /login?next=%2F HTTP/1.1"),
        "{}",
        request(recast(&app))
    );
}

/// The method is a frequent control: the rare ones on the right give way
/// before it does (§A.3); the menu row and the palette still reach the
/// picker when it is gone.
#[test]
fn the_method_button_outlasts_the_rare_controls() {
    let r = tab_with(FORM);
    let buttons = super::bar::buttons(&r, true, None, None, true);
    let kept = |w: u16| -> Vec<String> {
        super::bar::layout(w, &buttons)
            .into_iter()
            .map(|(_, _, l)| l)
            .collect()
    };
    let has = |k: &[String], l: &str| k.iter().any(|x| x == l);
    assert!(has(&kept(80), "POST ▾"), "{:?}", kept(80));
    assert!(!has(&kept(12), "POST ▾"), "{:?}", kept(12));
    for w in 10..=160 {
        let k = kept(w);
        if !has(&k, "POST ▾") {
            for rare in ["+ New", "Cast Settings", "Group…"] {
                assert!(!has(&k, rare), "{w}: {rare} outlasted the method: {k:?}");
            }
        }
    }
    // A method the request holds is shown escaped and cut.
    let odd = tab_with(b"VERYLONGMETHODNAME / HTTP/1.1\r\n\r\n");
    assert_eq!(odd.method_button().as_deref(), Some("VERYLON… ▾"));
}
