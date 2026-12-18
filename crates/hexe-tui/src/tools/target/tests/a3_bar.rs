//! Playtest A3 "everywhere": the scope rule list and the Credentials list
//! draw the shared scroll bar; a drag, a track press and the wheel scroll
//! them (the view only, never the selection or the scope).

use hexe_core::creds::{CredKind, CredentialId, CredentialRef};

use super::*;
use crate::engine::creds::{CredStatus, CredsDone, CredsReply};
use crate::hit::{ScrollBar, ScrollOwner};
use crate::ui::kit::scrollbar;

fn bar(app: &App) -> Option<(ratatui::layout::Rect, ScrollBar)> {
    app.hits()
        .regions()
        .iter()
        .rev()
        .find_map(|(r, t)| match t {
            HitTarget::ScrollBar(b) if matches!(b.owner, ScrollOwner::Pane { .. }) => {
                Some((*r, **b))
            }
            _ => None,
        })
}

fn thumb(track: ratatui::layout::Rect, b: &ScrollBar) -> (u16, u16) {
    let t = scrollbar::thumb(track.height, b.total, b.view, b.offset)
        .unwrap_or_else(|| panic!("no thumb for {b:?}"));
    (track.x, track.y + t.pos)
}

/// The Scope view with 40 include rules.
fn many_rules() -> Target {
    let api = Fake::default();
    let mut t = Target::default();
    let mut s = Scope::new();
    for i in 0..40 {
        s.include.push(
            ScopeRule::host(&format!("host-number-{i}.shop.test"))
                .unwrap()
                .with_path("/a/rather/long/path/that/will/be/cut/at/eighty/columns")
                .unwrap(),
        );
    }
    *api.scope.borrow_mut() = s;
    notice(&mut t, &api, EngineNotice::ScopeChanged);
    t.view = View::Scope;
    t
}

#[test]
fn the_scope_rule_list_has_a_bar_that_drags_and_pages() {
    let mut app = app_with(many_rules(), 80, 24);
    let (track, b) = bar(&app).unwrap_or_else(|| panic!("no bar:\n{}", app.screen()));
    assert_eq!(
        b.total, 43,
        "two headings, a blank and 40 rules (no note: all enabled)"
    );
    assert_screen!(app, "a3_scope_rules_bar");
    app.drag(thumb(track, &b), (track.x, track.bottom() + 2));
    let (track, end) = bar(&app).unwrap_or_else(|| panic!("no bar"));
    assert_eq!(end.offset + end.view, end.total, "the last page");
    assert!(app.screen().contains("host-number-39"), "{}", app.screen());
    app.click(track.x, track.y);
    let (_, paged) = bar(&app).unwrap_or_else(|| panic!("no bar"));
    assert_eq!(paged.offset, end.offset - end.view, "one page up");
    let wide = app_with(many_rules(), 140, 40);
    assert!(bar(&wide).is_some());
    assert_screen!(wide, "a3_scope_rules_bar");
}

fn cred(n: u8) -> CredentialRef {
    CredentialRef {
        id: CredentialId::from_bytes([n; 16]),
        label: format!("credential {n}"),
        kind: CredKind::Password,
        username: format!("user{n}"),
        domain: String::new(),
        key_file: None,
        hosts: vec!["192.0.2.10".into(), "a-long-host-name.shop.test".into()],
        has_secret: true,
        created: String::new(),
        updated: String::new(),
    }
}

#[test]
fn the_credentials_list_has_a_bar_that_drags() {
    let api = Fake::default();
    let mut t = Target::default();
    act(&mut t, &api, Action::Target(TargetCmd::ShowCredentials));
    let req = api.next.get();
    notice(
        &mut t,
        &api,
        EngineNotice::Creds {
            request: req,
            result: Ok(CredsReply {
                refs: (1..=30).map(cred).collect(),
                status: CredStatus::Ready("Secret Service"),
                done: CredsDone::Listed,
            }),
        },
    );
    let mut app = app_with(t, 80, 24);
    let (track, b) = bar(&app).unwrap_or_else(|| panic!("no bar:\n{}", app.screen()));
    assert_eq!((b.total, b.offset), (30, 0));
    assert_screen!(app, "a3_credentials_bar");
    app.drag(thumb(track, &b), (track.x, track.bottom() + 2));
    let (_, end) = bar(&app).unwrap_or_else(|| panic!("no bar"));
    assert_eq!(end.offset + end.view, end.total);
    assert!(app.screen().contains("credential 30"), "{}", app.screen());
}
