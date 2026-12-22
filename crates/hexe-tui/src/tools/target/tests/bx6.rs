//! BX6 Save as credential (`docs/ux/hexglass.md` §9.5): a token from HEXE's
//! browser opens Target › Credentials' add form prefilled (Token, label,
//! host, the masked secret); nothing is saved until the operator saves it;
//! `Esc` drops it; under another dialog or with no keychain nothing opens.

use super::*;
use crate::engine::bridge::{CredAnswer, CredAsk, OnceReply};
use crate::engine::creds::{CredStatus, CredsDone, CredsReply};
use hexe_core::creds::{CredKind, Secret};

const TOKEN: &str = "eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiJCWDYtY2FuYXJ5In0.c2ln";

fn listed(api: &Fake, status: CredStatus) -> Target {
    let mut t = Target::default();
    act(&mut t, api, Action::Target(TargetCmd::ShowCredentials));
    let req = api.next.get();
    notice(
        &mut t,
        api,
        EngineNotice::Creds {
            request: req,
            result: Ok(CredsReply {
                refs: Vec::new(),
                status,
                done: CredsDone::Listed,
            }),
        },
    );
    t
}

fn offer(t: &mut Target, api: &Fake) -> (CredAnswer, Vec<AppRequest>) {
    let (reply, mut rx) = OnceReply::new();
    let ask = CredAsk {
        host: "shop.example".into(),
        label: "token · shop.example".into(),
        secret: Secret::new(TOKEN.to_owned()),
        reply,
    };
    let mut cx = cx_at(Instant::now());
    t.offer_from_browser(&ask, Some(api), &mut cx);
    let answer = rx.try_recv().unwrap_or_else(|e| panic!("no answer: {e}"));
    (answer, cx.take_requests())
}

#[test]
fn a_token_opens_the_add_form_prefilled_and_saves_only_on_confirm() {
    let api = Fake::default();
    let mut t = listed(&api, CredStatus::Ready("Secret Service"));
    api.clear();
    let (answer, reqs) = offer(&mut t, &api);
    assert_eq!(answer, CredAnswer::Asking);
    assert_eq!(t.view, View::Credentials);
    assert!(matches!(t.modal, Some(Modal::Cred(_))));
    assert_eq!(
        toasts(&reqs),
        ["From the browser · a token for a credential · save it, or Esc drops it"]
    );
    assert!(
        !api.calls().iter().any(|c| matches!(c, Call::CredsAdd(..))),
        "nothing saved yet"
    );
    assert!(!format!("{t:?}").contains(TOKEN), "Debug of the tool");
    let app = app_with(t, 80, 24);
    assert!(!app.screen().contains("eyJhbGci"), "{}", app.screen());
    assert_screen!(app, "glass_capture_credential");
    // The operator saves: one add, Token, the label and host offered.
    let mut t = listed(&api, CredStatus::Ready("Secret Service"));
    offer(&mut t, &api);
    api.clear();
    act(&mut t, &api, Action::Confirm);
    let calls = api.calls();
    let Some(Call::CredsAdd(draft, len)) = calls.last() else {
        panic!("{calls:?}");
    };
    assert_eq!(draft.label, "token · shop.example");
    assert_eq!(draft.kind, Some(CredKind::Token));
    assert_eq!(draft.hosts, "shop.example");
    assert_eq!(*len, TOKEN.len());
}

#[test]
fn esc_drops_the_offer_and_saves_nothing() {
    let api = Fake::default();
    let mut t = listed(&api, CredStatus::Ready("Secret Service"));
    offer(&mut t, &api);
    api.clear();
    act(&mut t, &api, Action::Cancel);
    assert!(t.modal.is_none());
    assert!(
        !api.calls().iter().any(|c| matches!(c, Call::CredsAdd(..))),
        "{:?}",
        api.calls()
    );
}

#[test]
fn a_dialog_or_no_keychain_opens_nothing() {
    let api = Fake::default();
    let mut t = listed(&api, CredStatus::Ready("Secret Service"));
    offer(&mut t, &api);
    // The first form is still open: busy, and it is untouched.
    let (answer, _) = offer(&mut t, &api);
    assert_eq!(answer, CredAnswer::Busy);
    let mut t = listed(&api, CredStatus::Unavailable("no D-Bus session bus".into()));
    let (answer, reqs) = offer(&mut t, &api);
    assert_eq!(answer, CredAnswer::NoKeychain);
    assert!(t.modal.is_none());
    assert!(toasts(&reqs)[0].contains("no keychain"), "{reqs:?}");
}
