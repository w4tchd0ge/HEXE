//! BX3 (`docs/ux/hexglass.md` §2.1): a host from HEXE's browser
//! (`hexe.go map`) selects its Map row; a host the Map does not have leaves
//! the Map unmoved and says `not mapped yet`, and nothing is created.

use super::*;
use crate::tools::{AppRequest, ToolCx, ToolView};

fn from_browser(t: &mut Target, host: &str) -> Vec<AppRequest> {
    let mut cx = ToolCx::default();
    assert!(t.receive(&AppRequest::MapHost(host.to_owned()), &mut cx));
    cx.take_requests()
}

#[test]
fn a_mapped_host_from_the_browser_is_selected() {
    let mut t = mock_target();
    let reqs = from_browser(&mut t, "shop.acme.test");
    assert_eq!(
        t.surface.selected_row().map(|r| r.label.as_str()),
        Some("shop.acme.test"),
        "{reqs:?}"
    );
    assert!(
        !reqs.iter().any(|r| matches!(r, AppRequest::Toast(..))),
        "{reqs:?}"
    );
    assert_eq!(t.from_browser, None);
}

#[test]
fn an_unmapped_host_from_the_browser_is_not_mapped_yet() {
    let mut t = mock_target();
    let rows = labels(&t);
    let reqs = from_browser(&mut t, "nowhere.test");
    assert!(
        reqs.iter().any(|r| matches!(r,
            AppRequest::Toast(text, _)
                if text == "From the browser · Map › nowhere.test not mapped yet")),
        "{reqs:?}"
    );
    assert_eq!(labels(&t), rows, "nothing created, nothing moved");
    assert_eq!(t.from_browser, None);
    // An ordinary pivot after it keeps its own words.
    let mut cx = ToolCx::default();
    t.receive(
        &AppRequest::ShowGraphNode(Box::new(hexe_core::graph::NodeId::Host(
            "else.test".to_owned(),
        ))),
        &mut cx,
    );
    assert!(cx.take_requests().iter().any(|r| matches!(r,
        AppRequest::Toast(text, _) if text.contains("is not on the Map"))));
}
