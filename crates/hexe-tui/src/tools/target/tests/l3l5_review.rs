//! L3/L5 review fixes (docs/ux/target.md §15.21, user decision on target
//! names): `a` asks before taking a PTR or certificate name in scope;
//! Esc in `Edit command…` or `Wordlist…` returns to the confirm; the copy
//! rows say what they copy; paths break after `/`; an argument with a
//! space warns once.

use hexe_core::assets::{Hostname, HostnameSource};
use hexe_core::scope::{Scope, ScopeRule, ScopeStatus};
use hexe_core::tools::AlwaysAllow;

use super::s3::*;
use super::*;
use crate::dialog::Dialog;
use crate::menu::MenuTarget;
use crate::tools::target::args::{ArgsEditor, ArgsOutcome};
use crate::tools::target::services::fixture;

/// A host at 192.0.2.50 whose only name is `name` from `source`, one
/// http service on 80, selected on the host row; the scope already has an
/// unrelated include (so `a` does not ask to start it).
fn named_host(api: &Fake, name: &str, source: HostnameSource) -> Target {
    *api.scope.borrow_mut() = Scope::new().include(ScopeRule::host("198.51.100.0/24").unwrap());
    let h = fixture::host(
        50,
        Some("192.0.2.50"),
        vec![Hostname {
            name: name.to_owned(),
            source,
            validated: true,
        }],
    );
    let s = fixture::service(500, 50, 80, "open", Some("http"));
    services_on(api, vec![h], vec![s], "192.0.2.50")
}

fn asked(reqs: &[AppRequest]) -> Dialog {
    match reqs {
        [AppRequest::Confirm(d)] => (**d).clone(),
        other => panic!("{other:?}"),
    }
}

fn includes(api: &Fake) -> Vec<String> {
    api.last_scope()
        .include
        .iter()
        .map(|r| r.host.to_string())
        .collect()
}

/// M1 (user decision): a PTR tool name is added only when the user says
/// so, both ways, and the detail offers it.
#[test]
fn a_on_a_ptr_named_host_asks_and_add_both_takes_the_name_in() {
    let api = Fake::default();
    let mut t = named_host(&api, "ptr.example", HostnameSource::Ptr);
    let d = asked(&cmd(&mut t, &api, TargetCmd::IncludeHost));
    assert_eq!(d.title, "Also put ptr.example in scope?");
    assert_eq!(
        d.message[0],
        "From a PTR record · unverified · tools target it"
    );
    assert_eq!(
        d.buttons().iter().map(|(_, l)| *l).collect::<Vec<_>>(),
        ["Add both", "Address only", "Cancel"]
    );
    assert_eq!(d.extras_clash(), None);
    let mut cx = cx_at(Instant::now());
    t.on_dialog_with(d.id, true, Some(&api), &mut cx);
    let hosts = includes(&api);
    assert!(hosts.iter().any(|h| h.contains("192.0.2.50")), "{hosts:?}");
    assert!(hosts.iter().any(|h| h.contains("ptr.example")), "{hosts:?}");
    notice(&mut t, &api, EngineNotice::ScopeChanged);
    let (h, _) = t.services.selection();
    let h = h.unwrap().clone();
    assert_eq!(t.services.host_scope(&h), ScopeStatus::InScope);
    assert_eq!(t.services.scope_gap(&h), None);
}

#[test]
fn a_on_a_certificate_named_host_can_add_the_address_only() {
    // ST0.b: classic-only, delete with the classic shell (Services view; the lens draws Map › surface, map.md §1)
    let api = Fake::default();
    let mut t = named_host(&api, "cert.example", HostnameSource::Cert);
    let d = asked(&cmd(&mut t, &api, TargetCmd::IncludeHost));
    assert_eq!(d.title, "Also put cert.example in scope?");
    assert_eq!(
        d.message[0],
        "From a certificate · unverified · tools target it"
    );
    // `Address only` is the extra button.
    let mut cx = cx_at(Instant::now());
    t.on_dialog_extra_with(d.id, 0, Some(&api), &mut cx);
    let hosts = includes(&api);
    assert!(hosts.iter().any(|h| h.contains("192.0.2.50")), "{hosts:?}");
    assert!(
        !hosts.iter().any(|h| h.contains("cert.example")),
        "{hosts:?}"
    );
    // The detail names the gap and how to close it; `a` asks again.
    notice(&mut t, &api, EngineNotice::ScopeChanged);
    let (h, _) = t.services.selection();
    let h = h.unwrap().clone();
    assert_eq!(t.services.scope_gap(&h).as_deref(), Some("cert.example"));
    let d = asked(&cmd(&mut t, &api, TargetCmd::IncludeHost));
    assert_eq!(d.title, "Also put cert.example in scope?");
    // Cancel changes nothing.
    let before = includes(&api);
    let mut cx = cx_at(Instant::now());
    t.on_dialog_with(d.id, false, Some(&api), &mut cx);
    assert_eq!(includes(&api), before);
    let app = super::classic_app_with(t, 120, 30);
    assert!(
        app.screen().contains("so runs ask · a adds it"),
        "{}",
        app.screen()
    );
    assert!(
        app.screen().contains("cert.example not in scope · tools"),
        "{}",
        app.screen()
    );
    // With the scope chip on, the list says why the host is hidden.
    let mut t = named_host(&api, "cert.example", HostnameSource::Cert);
    *api.scope.borrow_mut() = Scope::new().include(ScopeRule::host("192.0.2.50").unwrap());
    notice(&mut t, &api, EngineNotice::ScopeChanged);
    t.services.filter.in_scope = true;
    assert_eq!(t.services.hidden_by_name_gap(), 1);
    // The gap line tells the user to clear the scope filter to reach them
    // (L12: `turn off scope to pick them`), since they are hidden. Rendered
    // wide so the one-line note is not cut to the tree pane.
    let app = super::classic_app_with(t, 200, 40);
    assert!(
        app.screen().contains("turn off scope to pick them"),
        "{}",
        app.screen()
    );
    // QA-209: at 80x24 the note wraps over two rows instead of being cut, so
    // the "turn off scope to pick them" hint is still readable in full.
    let mut t = named_host(&api, "cert.example", HostnameSource::Cert);
    *api.scope.borrow_mut() = Scope::new().include(ScopeRule::host("192.0.2.50").unwrap());
    notice(&mut t, &api, EngineNotice::ScopeChanged);
    t.services.filter.in_scope = true;
    let app = super::classic_app_with(t, 80, 24);
    let screen = app.screen();
    assert!(
        screen.contains("address in scope, not the name"),
        "{screen}"
    );
    assert!(
        screen.contains("turn off scope to pick them"),
        "cut at 80 cols:\n{screen}"
    );
}

/// A user or scan name is still added without a question.
#[test]
fn a_user_name_is_added_without_asking() {
    let api = Fake::default();
    let mut t = named_host(&api, "app.example", HostnameSource::User);
    let reqs = cmd(&mut t, &api, TargetCmd::IncludeHost);
    assert!(
        !reqs.iter().any(|r| matches!(r, AppRequest::Confirm(_))),
        "{reqs:?}"
    );
    assert!(includes(&api).iter().any(|h| h.contains("app.example")));
}

/// Should-fix 2: the copy rows say what they copy, and the name tools
/// target can be copied.
#[test]
fn copy_rows_name_the_address_and_the_name() {
    let api = Fake::default();
    let mut t = named_host(&api, "ptr.example", HostnameSource::Ptr);
    let m = t.context_menu(&MenuTarget::Keyboard).unwrap();
    let labels: Vec<String> = m.entries().iter().map(|e| e.label().to_owned()).collect();
    assert!(labels.contains(&"Copy address".to_owned()), "{labels:?}");
    assert!(
        labels.contains(&"Copy name · ptr.example".to_owned()),
        "{labels:?}"
    );
    let reqs = cmd(&mut t, &api, TargetCmd::ServicesCopyName);
    assert!(
        matches!(reqs.as_slice(), [AppRequest::Copy { text, what: "name" }] if text == "ptr.example"),
        "{reqs:?}"
    );
}

/// Should-fix 1: with nothing paused, resuming asks nothing.
#[test]
fn resuming_without_a_paused_confirm_does_nothing() {
    let api = Fake::default();
    let mut t = fixture_on(&api, "443/tcp");
    answer_rows(&mut t, &api, &AlwaysAllow);
    let reqs = cmd(&mut t, &api, TargetCmd::RunResume);
    assert!(reqs.is_empty(), "{reqs:?}");
}

/// Should-fix 7: a space in a new argument warns once; Enter again keeps
/// it.
#[test]
fn an_argument_with_a_space_warns_once() {
    let def = hexe_core::actions::ActionRegistry::builtin()
        .unwrap()
        .get("http.ffuf.common")
        .unwrap()
        .clone();
    let base = def.args_text();
    let mut args = base.clone();
    args.push("-fc 404".to_owned());
    let mut e = ArgsEditor::new("ffuf", "/usr/bin/ffuf", &args, base, Some(def));
    assert_eq!(e.apply(), ArgsOutcome::Open);
    let warning = e.warning.clone().unwrap();
    assert!(
        warning.starts_with(&format!("argument {} has a space", args.len())),
        "{warning}"
    );
    assert!(matches!(e.apply(), ArgsOutcome::Apply(Some(a)) if a == args));
}

/// M3 / should-fix 3: a long path breaks after a `/`, never inside the
/// file name; arguments stay whole.
#[test]
fn command_rows_break_paths_after_slashes() {
    let rows = crate::ui::overlay::command_rows(
        "/usr/bin/ffuf -w /usr/share/seclists/Discovery/Web-Content/common.txt -ac",
        "$ ",
        40,
    );
    assert_eq!(
        rows,
        [
            "$ /usr/bin/ffuf -w /usr/share/seclists/",
            "  Discovery/Web-Content/common.txt -ac"
        ]
    );
    // A row too narrow for the whole path still breaks only after `/`.
    let rows = crate::ui::overlay::command_rows(
        "/usr/bin/ffuf -w /usr/share/seclists/Discovery/Web-Content/common.txt -ac",
        "$ ",
        30,
    );
    assert!(rows.iter().any(|r| r.contains("common.txt")), "{rows:?}");
    assert!(rows.iter().all(|r| crate::ui::width(r) <= 30), "{rows:?}");
    let joined: String = rows
        .iter()
        .map(|r| r.get(2..).unwrap_or_default())
        .collect();
    assert_eq!(
        joined,
        "/usr/bin/ffuf -w /usr/share/seclists/Discovery/Web-Content/common.txt -ac"
    );
}

/// QA-201: the run confirm masks NSE `--script-args` secrets as the job
/// shows them, and says the tool still gets them.
#[test]
fn the_confirm_masks_script_arg_secrets() {
    use hexe_core::actions::{ActionRegistry, Availability, CredEnv, PrepareEnv, TrustedActions};
    use std::collections::BTreeMap;
    let reg = ActionRegistry::load(
        Some(
            r#"
[[actions]]
id = "u.smbenum"
label = "nmap: smb users"
tool = "nmap"
class = "active"
match = { any = true }
args = ["-p", "{port}", "--script", "smb-enum-users", "--script-args", "smbuser=admin,smbpass=Hunter2pw", "{ip}"]
"#,
        ),
        &BTreeMap::new(),
    )
    .unwrap();
    let api = Fake::default();
    let t = named_host(&api, "app.example", HostnameSource::User);
    let h = t.services.selection().0.unwrap().clone();
    let s = fixture::service(500, 50, 80, "open", Some("http"));
    let mut tools = BTreeMap::new();
    tools.insert(
        "nmap".to_owned(),
        Availability::Present {
            path: std::path::PathBuf::from("/usr/bin/nmap"),
            version: None,
        },
    );
    let trusted = TrustedActions::new();
    let env = PrepareEnv {
        session: None,
        policy: &AlwaysAllow,
        tools: &tools,
        wordlists: &BTreeMap::new(),
        wordlist_problems: &BTreeMap::new(),
        trusted: &trusted,
        creds: CredEnv::NONE,
    };
    let p = reg.prepare("u.smbenum", &h, &s, &env).unwrap();
    assert!(p.masks_secrets());
    let crate::tools::target::run::RunStart::Ask { dialog, .. } =
        crate::tools::target::run::RunConfirm::start(p.clone(), ToolId::Target)
    else {
        panic!("not asked");
    };
    let command = dialog.command().unwrap();
    assert!(!command.contains("Hunter2pw"), "{command}");
    assert!(command.contains("«redacted»"), "{command}");
    assert!(dialog
        .code
        .as_ref()
        .unwrap()
        .after
        .contains(&crate::tools::target::run::SECRETS_NOTE.to_owned()));
    // The argv the tool gets keeps the secret; the job's line masks it.
    assert!(p.spec().args.iter().any(|a| a.contains("Hunter2pw")));
    assert!(!p.redacted_command().contains("Hunter2pw"));
}
