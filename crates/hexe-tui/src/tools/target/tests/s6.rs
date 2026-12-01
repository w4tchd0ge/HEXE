//! Target › Credentials (S6): the list, the masked form, delete asking
//! first, test unlock, the keychain status, and the `Run ▸` credential
//! submenu. Keyboard, mouse and snapshots; no secret ever reaches the
//! screen, a toast or `Debug`.

use std::sync::Arc;

use hexe_core::actions::{ActionEntry, ActionRegistry, Availability, CredChoice};
use hexe_core::creds::{CredKind, CredentialId, CredentialRef};

use super::*;
use crate::engine::actions::ActionsReply;
use crate::engine::creds::{CredStatus, CredsDone, CredsReply};
use crate::menu::Entry;
use crate::tools::target::services::{fixture, Key as SvcKey};

const CANARY: &str = "S6-ui-Canary!9";

fn dialog(reqs: &[AppRequest]) -> &crate::dialog::Dialog {
    reqs.iter()
        .find_map(|r| match r {
            AppRequest::Confirm(d) => Some(d.as_ref()),
            _ => None,
        })
        .unwrap_or_else(|| panic!("no dialog in {reqs:?}"))
}

fn answer(t: &mut Target, api: &Fake, id: crate::dialog::DialogId, yes: bool) {
    let mut cx = cx_at(Instant::now());
    t.on_dialog_with(id, yes, Some(api), &mut cx);
}

fn cred(n: u8, label: &str, user: &str, domain: &str, hosts: &[&str]) -> CredentialRef {
    CredentialRef {
        id: CredentialId::from_bytes([n; 16]),
        label: label.into(),
        kind: CredKind::Password,
        username: user.into(),
        domain: domain.into(),
        key_file: None,
        hosts: hosts.iter().map(|h| (*h).to_owned()).collect(),
        has_secret: true,
        created: String::new(),
        updated: String::new(),
    }
}

fn refs() -> Vec<CredentialRef> {
    let mut token = cred(2, "api token", "", "", &[]);
    token.kind = CredKind::Token;
    let mut key = cred(3, "deploy key", "deploy", "", &["*.example"]);
    key.kind = CredKind::KeyFile;
    key.key_file = Some("/home/u/.ssh/id_ed25519".into());
    key.has_secret = false;
    vec![
        cred(
            1,
            "lab admin",
            "admin",
            "CORP",
            &["192.0.2.10", "192.0.2.11"],
        ),
        token,
        key,
    ]
}

fn reply(refs: Vec<CredentialRef>, status: CredStatus, done: CredsDone) -> CredsReply {
    CredsReply { refs, status, done }
}

/// The Credentials view with `refs` listed (as the engine answered).
fn listed(api: &Fake, refs: Vec<CredentialRef>, status: CredStatus) -> Target {
    let mut t = Target::default();
    act(&mut t, api, Action::Target(TargetCmd::ShowCredentials));
    assert_eq!(t.view, View::Credentials);
    let req = api.next.get();
    assert!(api.calls().contains(&Call::CredsList));
    notice(
        &mut t,
        api,
        EngineNotice::Creds {
            request: req,
            result: Ok(reply(refs, status, CredsDone::Listed)),
        },
    );
    t
}

fn ready() -> CredStatus {
    CredStatus::Ready("Secret Service")
}

#[test]
fn add_types_a_masked_secret_and_sends_it_once() {
    let api = Fake::default();
    let mut t = listed(&api, Vec::new(), ready());
    api.clear();
    cmd(&mut t, &api, TargetCmd::CredAdd);
    assert!(matches!(t.modal, Some(Modal::Cred(_))));
    type_in(&mut t, &api, "lab admin");
    act(&mut t, &api, Action::FocusNext); // kind
    act(&mut t, &api, Action::FocusNext); // user
    type_in(&mut t, &api, "admin");
    act(&mut t, &api, Action::FocusNext); // domain
    act(&mut t, &api, Action::FocusNext); // hosts
    type_in(&mut t, &api, "192.0.2.10");
    act(&mut t, &api, Action::FocusNext); // secret
    type_in(&mut t, &api, CANARY);
    // Copy and cut are refused there; nothing reaches the clipboard.
    let reqs = act(&mut t, &api, Action::Copy);
    assert_eq!(toasts(&reqs), [creds::NO_COPY]);
    assert!(!reqs.iter().any(|r| matches!(r, AppRequest::Copy { .. })));
    act(&mut t, &api, Action::Cut);
    assert!(!format!("{t:?}").contains(CANARY), "Debug of the tool");
    act(&mut t, &api, Action::Confirm);
    let calls = api.calls();
    let Some(Call::CredsAdd(draft, len)) = calls.last() else {
        panic!("{calls:?}");
    };
    assert_eq!(draft.label, "lab admin");
    assert_eq!(draft.username, "admin");
    assert_eq!(draft.hosts, "192.0.2.10");
    assert_eq!(*len, CANARY.len());
    // Waiting: the form stays (Saving…) until the reply closes it.
    assert!(matches!(&t.modal, Some(Modal::Cred(f)) if f.waiting.is_some()));
    let req = api.next.get();
    let added = cred(1, "lab admin", "admin", "", &["192.0.2.10"]);
    let reqs = notice(
        &mut t,
        &api,
        EngineNotice::Creds {
            request: req,
            result: Ok(reply(vec![added.clone()], ready(), CredsDone::Added(added))),
        },
    );
    assert!(t.modal.is_none());
    assert_eq!(toasts(&reqs), ["Added lab admin · secret in the keychain"]);
    assert_eq!(
        t.creds.selected().map(|r| r.label.as_str()),
        Some("lab admin")
    );
}

#[test]
fn a_failed_save_keeps_the_form_with_the_reason() {
    let api = Fake::default();
    let mut t = listed(&api, Vec::new(), ready());
    cmd(&mut t, &api, TargetCmd::CredAdd);
    // Empty label: refused in the form, nothing sent.
    api.clear();
    act(&mut t, &api, Action::Confirm);
    assert!(api.calls().is_empty());
    let Some(Modal::Cred(f)) = &t.modal else {
        panic!("form closed");
    };
    assert_eq!(f.error.as_ref().map(|e| e.0), Some(creds::CredField::Label));
    type_in(&mut t, &api, "x");
    act(&mut t, &api, Action::Target(TargetCmd::FormField(6)));
    type_in(&mut t, &api, "pw");
    act(&mut t, &api, Action::Confirm);
    let req = api.next.get();
    notice(
        &mut t,
        &api,
        EngineNotice::Creds {
            request: req,
            result: Err("keychain locked: prompt dismissed".into()),
        },
    );
    let Some(Modal::Cred(f)) = &t.modal else {
        panic!("form closed");
    };
    assert!(f.error.as_ref().is_some_and(|e| e.1.contains("locked")));
    assert!(f.waiting.is_none());
}

#[test]
fn edit_delete_and_test_go_through_the_selection() {
    let api = Fake::default();
    let mut t = listed(&api, refs(), ready());
    assert_eq!(t.creds.list.selected, Some(0));
    act(&mut t, &api, Action::ScrollDown);
    assert_eq!(
        t.creds.selected().map(|r| r.label.as_str()),
        Some("api token")
    );
    // Enter edits; an untouched secret keeps the stored one.
    act(&mut t, &api, Action::Confirm);
    api.clear();
    act(&mut t, &api, Action::Confirm);
    assert!(matches!(
        api.calls().as_slice(),
        [Call::CredsUpdate(id, _, None)] if *id == CredentialId::from_bytes([2; 16])
    ));
    t.modal = None;
    // Test unlock.
    api.clear();
    let reqs = cmd(&mut t, &api, TargetCmd::CredTest);
    assert_eq!(
        api.calls(),
        [Call::CredsTest(CredentialId::from_bytes([2; 16]))]
    );
    assert_eq!(toasts(&reqs), ["Asking the keychain · it may prompt"]);
    // Delete asks; Cancel keeps it, confirming deletes.
    api.clear();
    let reqs = cmd(&mut t, &api, TargetCmd::CredDelete);
    let d = dialog(&reqs).clone();
    assert_eq!(d.title, "Delete credential?");
    assert_eq!(
        d.selected,
        crate::dialog::Button::Cancel,
        "Cancel is the default"
    );
    answer(&mut t, &api, d.id, false);
    assert!(api.calls().is_empty());
    let reqs = cmd(&mut t, &api, TargetCmd::CredDelete);
    let d = dialog(&reqs).clone();
    answer(&mut t, &api, d.id, true);
    assert_eq!(
        api.calls(),
        [Call::CredsDelete(CredentialId::from_bytes([2; 16]))]
    );
}

#[test]
fn the_list_works_by_mouse_and_has_a_menu() {
    let api = Fake::default();
    let t = listed(&api, refs(), ready());
    let mut app = app_with(t, 80, 24);
    let (x, y) = app.find_text("deploy key");
    app.click(x, y);
    app.settle();
    assert!(app.screen().contains("▸ deploy key"), "{}", app.screen());
    let (x, y) = app.find_text("lab admin");
    app.right_click(x, y);
    app.settle();
    let screen = app.screen();
    for item in ["Add…", "Edit…", "Test unlock", "Delete…"] {
        assert!(screen.contains(item), "{item}: {screen}");
    }
    app.keys("esc");
    // The toolbar's `+ Add` opens the form (no engine: it says so).
    let (x, y) = app.find_text("+ Add");
    app.click(x, y);
    app.settle();
    assert!(app.toast().contains("engine") || app.screen().contains("Add credential"));
}

#[test]
fn an_unavailable_keychain_says_why_and_blocks_add() {
    let api = Fake::default();
    let why = "no D-Bus session bus (headless session?)";
    let mut t = listed(&api, Vec::new(), CredStatus::Unavailable(why.into()));
    let reqs = cmd(&mut t, &api, TargetCmd::CredAdd);
    assert!(t.modal.is_none());
    // QA-2403: the reason in full and what is needed.
    let t0 = &toasts(&reqs)[0];
    assert!(t0.starts_with("Can't add a credential: "), "{t0}");
    assert!(t0.contains("no D-Bus session bus"), "{t0}");
    assert!(t0.contains("gnome-keyring"), "{t0}");
    let app = app_with(t, 80, 24);
    assert!(app.screen().contains("! Keychain unavailable"));
    assert_screen!(app, "target_creds_unavailable");
}

#[test]
fn snapshots_s6() {
    for (w, h) in [(80, 24), (60, 16)] {
        let api = Fake::default();
        let app = app_with(listed(&api, refs(), ready()), w, h);
        assert_screen!(app, "target_creds_list");

        let api = Fake::default();
        let empty = app_with(listed(&api, Vec::new(), ready()), w, h);
        assert_screen!(empty, "target_creds_empty");

        // The form, mid-entry: the secret is bullets only.
        let api = Fake::default();
        let mut t = listed(&api, refs(), ready());
        cmd(&mut t, &api, TargetCmd::CredEdit);
        act(&mut t, &api, Action::Target(TargetCmd::FormField(6)));
        type_in(&mut t, &api, CANARY);
        let app = app_with(t, w, h);
        let screen = app.screen();
        assert!(!screen.contains(CANARY), "{screen}");
        assert!(
            screen.contains(&"•".repeat(CANARY.chars().count())),
            "{screen}"
        );
        assert_screen!(app, "target_creds_form");
    }
}

// ---- Run ▸ with a credential ---------------------------------------------------

fn nxc_entry() -> ActionEntry {
    let reg = ActionRegistry::builtin().unwrap();
    let def = reg
        .actions()
        .iter()
        .find(|d| d.tool == "nxc")
        .cloned()
        .unwrap_or_else(|| Arc::clone(&reg.actions()[0]));
    ActionEntry {
        def,
        availability: Availability::Present {
            path: "/opt/bin/nxc".into(),
            version: None,
        },
        blocked_reason: None,
        credentials: vec![
            CredChoice {
                id: CredentialId::from_bytes([1; 16]),
                label: "lab admin".into(),
                who: "CORP\\admin".into(),
                kind: CredKind::Password,
                for_host: true,
                blocked_reason: None,
            },
            CredChoice {
                id: CredentialId::from_bytes([2; 16]),
                label: "api token".into(),
                who: "—".into(),
                kind: CredKind::Token,
                for_host: false,
                blocked_reason: Some(hexe_core::actions::BlockReason::CredentialUnusable {
                    label: "api token".into(),
                    why: "it has no user name",
                }),
            },
        ],
    }
}

#[test]
fn a_credential_row_is_a_submenu_and_runs_with_the_pick() {
    let api = Fake::default();
    let mut t = Target {
        view: View::Services,
        ..Target::default()
    };
    let (hosts, svcs) = fixture::data();
    t.services.set_data(hosts, svcs);
    let svc = SvcKey::Service(hexe_core::assets::ServiceId(12));
    let pick = |t: &mut Target| {
        let i = t
            .services
            .rows()
            .iter()
            .position(|r| r.key == svc)
            .unwrap_or_else(|| panic!("{svc:?} not shown"));
        t.services.select(i);
    };
    pick(&mut t);
    t.services.expand();
    pick(&mut t);
    let (Some(h), Some(s)) = t.services.selection() else {
        panic!("no service selected");
    };
    let (h, s) = (h.clone(), s.clone());
    t.run.want(&h, &s, Some(&api));
    let asked = api.next.get();
    notice(
        &mut t,
        &api,
        EngineNotice::Actions {
            request: asked,
            result: Ok(ActionsReply::Entries {
                host: h.id,
                service: s.id,
                entries: vec![nxc_entry()],
                run: Box::default(),
            }),
        },
    );
    let group = t.run.group(&h, &s);
    let Some(Entry::Submenu(run)) = group.first() else {
        panic!("{group:?}");
    };
    let Some(Entry::Submenu(with)) = run.entries.first() else {
        panic!("{:?}", run.entries);
    };
    assert!(with.label.ends_with(" with"), "{}", with.label);
    let items: Vec<&crate::menu::Item> = with
        .entries
        .iter()
        .filter_map(|e| match e {
            Entry::Item(i) => Some(i),
            _ => None,
        })
        .collect();
    assert_eq!(items.len(), 2);
    assert!(items[0].label.starts_with("lab admin · CORP\\admin"));
    assert_eq!(items[0].tag, Some(run::FOR_HOST_TAG));
    assert_eq!(items[1].disabled, Some("credential unusable"));
    api.clear();
    act(&mut t, &api, Action::Target(TargetCmd::RunEntryWith(0, 0)));
    assert!(
        matches!(
            api.calls().as_slice(),
            [Call::ActionsPrepareWith(_, id)] if *id == CredentialId::from_bytes([1; 16])
        ),
        "{:?}",
        api.calls()
    );
    // The unusable one explains itself instead of preparing.
    api.clear();
    let reqs = act(&mut t, &api, Action::Target(TargetCmd::RunEntryWith(0, 1)));
    assert!(api.calls().is_empty());
    assert!(dialog(&reqs)
        .message
        .iter()
        .any(|m| m.contains("no user name")));
    // Without a pick and one usable credential, that one is used.
    api.clear();
    act(&mut t, &api, Action::Target(TargetCmd::RunEntry(0)));
    assert!(matches!(
        api.calls().as_slice(),
        [Call::ActionsPrepareWith(..)]
    ));
}

/// The run dialog names the credential and how its secret is passed; a
/// `secret_in_argv` action warns and never offers "don't ask again".
#[test]
fn the_run_dialog_names_the_credential_and_warns_about_argv() {
    use hexe_core::actions::{CredEnv, PrepareEnv, TrustedActions};
    use hexe_core::tools::AlwaysAllow;
    let reg = ActionRegistry::load(
        Some(
            r#"
            [[actions]]
            id = "u.argv"
            label = "argv login"
            tool = "nxc"
            class = "active"
            match = { any = true }
            args = ["smb", "{ip}", "-u", "{creds.user}", "-p", "{creds.password}"]
            secret_in_argv = true

            [[actions]]
            id = "u.file"
            label = "file login"
            tool = "nxc"
            class = "active"
            match = { any = true }
            args = ["smb", "{ip}", "-u", "{creds.user}", "-p", "{creds.file}"]
            "#,
        ),
        &std::collections::BTreeMap::new(),
    )
    .unwrap();
    let tools = std::collections::BTreeMap::from([(
        "nxc".to_owned(),
        Availability::Present {
            path: "/opt/bin/nxc".into(),
            version: None,
        },
    )]);
    let wordlists = std::collections::BTreeMap::new();
    let trusted = TrustedActions::new();
    let refs = refs();
    let env = PrepareEnv {
        session: None,
        policy: &AlwaysAllow,
        tools: &tools,
        wordlists: &wordlists,
        wordlist_problems: &std::collections::BTreeMap::new(),
        trusted: &trusted,
        creds: CredEnv {
            unavailable: None,
            refs: &refs,
            picked: Some(refs[0].id),
        },
    };
    let (hosts, svcs) = fixture::data();
    let svc = svcs.iter().find(|s| s.port == 443).unwrap();
    let host = hosts.iter().find(|h| h.id == svc.host_id).unwrap();
    for (id, argv) in [("u.argv", true), ("u.file", false)] {
        let p = reg.prepare(id, host, svc, &env).unwrap();
        let run::RunStart::Ask { dialog, .. } = run::RunConfirm::start(p, ToolId::Target) else {
            panic!("a first run asks");
        };
        let text = dialog.message.join("\n");
        assert!(
            text.contains("Credential: lab admin (CORP\\admin)"),
            "{text}"
        );
        assert_eq!(text.contains(run::ARGV_WARNING), argv, "{text}");
        assert_eq!(dialog.check.is_some(), !argv, "{id}: don't ask again");
        let cmd = dialog
            .code
            .as_ref()
            .map(|c| c.text.clone())
            .unwrap_or_default();
        let marker = if argv {
            "«cred:lab admin»"
        } else {
            "«cred-file:lab admin»"
        };
        assert!(cmd.contains(marker), "{cmd}");
    }
}

/// UX §16.1 fix-nows and the QA S6 round.
mod fixes;
