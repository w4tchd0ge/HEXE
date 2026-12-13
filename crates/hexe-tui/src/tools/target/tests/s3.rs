//! Service actions in Target › Services (S3): the `Run ▸` submenu from
//! the engine's rows (classes grouped, missing tools and blocked values
//! disabled with their reasons), a run through prepare, the confirmations
//! and the hand-off; the palette's "Run action on service…"; and the scope
//! verbs on a host (UX target.md §15.9 request 4).

use std::collections::BTreeMap;
use std::path::PathBuf;

use hexe_core::actions::{
    ActionRegistry, Availability, BlockReason, PrepareEnv, PreparedAction, TrustedActions,
};
use hexe_core::assets::{Host, Hostname, HostnameSource, Service, ServiceId};
use hexe_core::scope::{Scope, ScopeRule};
use hexe_core::tools::{AlwaysAllow, AlwaysConfirm, TargetPolicy};

use super::*;
use crate::engine::actions::ActionsReply;
use crate::menu::{Entry, MenuTarget};
use crate::tools::target::run;
use crate::tools::target::services::fixture;

/// An intrusive user action next to the built-ins.
const USER: &str = "[[actions]]\nid = \"u.spray\"\nlabel = \"nxc: spray\"\ntool = \"nxc\"\nclass = \"intrusive\"\nmatch = { any = true }\nargs = [\"smb\", \"{ip}\"]\n\n[[actions]]\nid = \"u.passive\"\nlabel = \"banner\"\ntool = \"nc\"\nclass = \"passive\"\nmatch = { any = true }\nargs = [\"-v\", \"{ip}\", \"{port}\"]\n";

pub(super) fn registry() -> ActionRegistry {
    ActionRegistry::load(Some(USER), &BTreeMap::new()).unwrap()
}

/// sslscan, nxc and nc installed; ffuf missing.
fn tools() -> BTreeMap<String, Availability> {
    let mut t = BTreeMap::new();
    for id in ["sslscan", "nxc", "nc"] {
        t.insert(
            id.to_owned(),
            Availability::Present {
                path: PathBuf::from(format!("/usr/bin/{id}")),
                version: Some(format!("{id} 1.0")),
            },
        );
    }
    t.insert(
        "ffuf".to_owned(),
        Availability::Missing {
            hint: "go install github.com/ffuf/ffuf/v2@latest".to_owned(),
        },
    );
    t
}

fn with_env<T>(policy: &dyn TargetPolicy, trusted: bool, f: impl FnOnce(&PrepareEnv) -> T) -> T {
    let tools = tools();
    let wordlists = BTreeMap::new();
    let mut t = TrustedActions::new();
    if trusted {
        for d in registry().actions() {
            if let Some(Availability::Present { path, .. }) = tools.get(&d.tool) {
                let key = hexe_core::actions::trust_key(d, path, None, None);
                t.trust(&d.id, &key, d.class);
            }
        }
    }
    f(&PrepareEnv {
        session: None,
        policy,
        tools: &tools,
        wordlists: &wordlists,
        wordlist_problems: &std::collections::BTreeMap::new(),
        trusted: &t,
        creds: hexe_core::actions::CredEnv::NONE,
    })
}

/// A Services Target with `hosts`/`svcs` and `label`'s row selected,
/// synced (so the Run rows were asked for).
pub(super) fn services_on(api: &Fake, hosts: Vec<Host>, svcs: Vec<Service>, label: &str) -> Target {
    let mut t = Target {
        view: View::Services,
        ..Target::default()
    };
    t.services.set_data(hosts, svcs);
    let rows = t.services.rows().len();
    let found = (0..rows).find(|&i| {
        t.services.select(i);
        match t.services.selection() {
            (Some(_), Some(s)) => format!("{}/{}", s.port, s.proto) == label,
            (Some(h), None) => h.label() == label,
            _ => false,
        }
    });
    let i = found.unwrap_or_else(|| panic!("{label} not shown"));
    t.services.select(i);
    t.sync(Some(api), Instant::now());
    t
}

/// The request id of the last call matching `want` (the fake numbers
/// requests 1, 2, … in call order; `clear` forgets calls, not numbers).
pub(super) fn last_id(api: &Fake, want: impl Fn(&Call) -> bool) -> RequestId {
    let calls = api.calls();
    let i = calls.iter().rposition(want).expect("call made");
    let before = api.next.get() - u64::try_from(calls.len()).unwrap();
    before + u64::try_from(i + 1).unwrap()
}

pub(super) fn fixture_on(api: &Fake, label: &str) -> Target {
    let (hosts, svcs) = fixture::data();
    services_on(api, hosts, svcs, label)
}

pub(super) fn selected(t: &Target) -> (Host, Service) {
    match t.services.selection() {
        (Some(h), Some(s)) => (h.clone(), s.clone()),
        _ => panic!("no service selected"),
    }
}

/// Answers the `actions_for` request with the real registry's rows.
pub(super) fn answer_rows(
    t: &mut Target,
    api: &Fake,
    policy: &dyn TargetPolicy,
) -> Vec<AppRequest> {
    let (h, s) = selected(t);
    let request = last_id(api, |c| matches!(c, Call::ActionsFor(_)));
    let entries = with_env(policy, false, |env| registry().actions_for(&s, &h, env));
    notice(
        t,
        api,
        EngineNotice::Actions {
            request,
            result: Ok(ActionsReply::Entries {
                host: h.id,
                service: s.id,
                entries,
                run: Box::default(),
            }),
        },
    )
}

pub(super) fn run_menu(t: &Target) -> Vec<Entry> {
    let m = t.context_menu(&MenuTarget::Keyboard).unwrap();
    match m.entries().first() {
        Some(Entry::Submenu(s)) if s.label == "Run" => s.entries.clone(),
        other => panic!("first row is not Run: {other:?}"),
    }
}

pub(super) fn row<'a>(rows: &'a [Entry], label: &str) -> &'a Entry {
    rows.iter()
        .find(|e| e.label().starts_with(label))
        .unwrap_or_else(|| {
            panic!(
                "{label} not in {:?}",
                rows.iter().map(Entry::label).collect::<Vec<_>>()
            )
        })
}

pub(super) fn prepared(
    policy: &dyn TargetPolicy,
    trusted: bool,
    id: &str,
    t: &Target,
) -> PreparedAction {
    let (h, s) = selected(t);
    with_env(policy, trusted, |env| registry().prepare(id, &h, &s, env)).unwrap()
}

pub(super) fn deliver_prepared(t: &mut Target, api: &Fake, p: PreparedAction) -> Vec<AppRequest> {
    let request = last_id(api, |c| matches!(c, Call::ActionsPrepare(_)));
    notice(
        t,
        api,
        EngineNotice::Actions {
            request,
            result: Ok(ActionsReply::Prepared {
                result: Box::new(Ok(p)),
                edit_refused: None,
            }),
        },
    )
}

// ---- the Run ▸ submenu ----------------------------------------------------------

#[test]
fn selecting_a_service_asks_for_its_rows_once() {
    let api = Fake::default();
    let mut t = fixture_on(&api, "443/tcp");
    let asked = |api: &Fake| {
        api.calls()
            .iter()
            .filter(|c| matches!(c, Call::ActionsFor(_)))
            .count()
    };
    assert_eq!(asked(&api), 1);
    assert!(api.calls().contains(&Call::ActionsFor(ServiceId(12))));
    // Before the answer: Run is disabled, checking.
    let m = t.context_menu(&MenuTarget::Keyboard).unwrap();
    assert_eq!(m.entries()[0].reason(), Some(run::CHECKING));
    t.sync(Some(&api), Instant::now());
    assert_eq!(asked(&api), 1, "same service: not asked again");
    // A scope change re-asks (verdicts are part of the rows).
    notice(&mut t, &api, EngineNotice::ScopeChanged);
    assert_eq!(asked(&api), 2);
}

#[test]
fn run_rows_group_classes_and_explain_disabled_rows() {
    let api = Fake::default();
    let mut t = fixture_on(&api, "443/tcp");
    answer_rows(&mut t, &api, &AlwaysAllow);
    let rows = run_menu(&t);
    let labels: Vec<&str> = rows.iter().map(Entry::label).collect();
    // passive, then active (ffuf, sslscan), then intrusive; separated.
    let sep = |i: usize| matches!(rows[i], Entry::Separator);
    assert!(labels[0].starts_with("banner · nc 1.0"), "{labels:?}");
    assert!(sep(1), "{labels:?}");
    let intrusive = rows
        .iter()
        .position(|e| matches!(e, Entry::Item(i) if i.tag == Some(run::INTRUSIVE_TAG)))
        .unwrap();
    assert!(sep(intrusive - 1), "{labels:?}");
    // The missing tool: disabled with the short reason; the install hint
    // is in its info dialog (s3_qa).
    let ffuf = row(&rows, "ffuf: common paths");
    assert_eq!(ffuf.reason(), Some("not installed"));
    // Installed: enabled, version shown.
    let ssl = row(&rows, "sslscan: protocols");
    assert!(ssl.enabled(), "{:?}", ssl.reason_text());
    assert!(ssl.label().contains("sslscan 1.0"));
}

#[test]
fn a_hostile_name_disables_host_rows_with_the_reason() {
    let api = Fake::default();
    // The mail host's only name is a hostile PTR: {host} rows are blocked.
    let (hosts, svcs) = fixture::data();
    let mut tls = svcs[3].clone();
    tls.id = ServiceId(99);
    tls.port = 465;
    tls.tunnel = Some(hexe_core::assets::Tunnel::Ssl);
    let mut svcs = svcs;
    svcs.push(tls);
    let mut t = services_on(&api, hosts, svcs, "465/tcp");
    answer_rows(&mut t, &api, &AlwaysAllow);
    let rows = run_menu(&t);
    let ssl = row(&rows, "sslscan: protocols");
    assert_eq!(ssl.reason(), Some("unsafe value"));
    // Activating it explains in a dialog and prepares nothing.
    let i = registry_index(&t, "tls.sslscan");
    api.clear();
    let reqs = cmd(&mut t, &api, TargetCmd::RunEntry(i));
    let [AppRequest::Confirm(d)] = reqs.as_slice() else {
        panic!("{reqs:?}");
    };
    let why = d.message.concat();
    assert!(why.contains("unsafe {host} value"), "{why}");
    assert!(why.contains("contains a control character"), "{why}");
    assert!(!why.chars().any(char::is_control), "{why:?}");
    assert!(api.calls().is_empty());
}

#[test]
fn no_matching_action_says_so() {
    let api = Fake::default();
    let (hosts, _) = fixture::data();
    let odd = fixture::service(77, 1, 9, "open", Some("discard"));
    let mut t = services_on(&api, hosts, vec![odd], "9/tcp");
    let (h, s) = selected(&t);
    let request = last_id(&api, |c| matches!(c, Call::ActionsFor(_)));
    notice(
        &mut t,
        &api,
        EngineNotice::Actions {
            request,
            result: Ok(ActionsReply::Entries {
                host: h.id,
                service: s.id,
                entries: Vec::new(),
                run: Box::default(),
            }),
        },
    );
    let m = t.context_menu(&MenuTarget::Keyboard).unwrap();
    assert_eq!(m.entries()[0].reason(), Some(run::NO_MATCH));
    assert_eq!(run::NO_MATCH, "no action matches this service");
}

/// The row index `RunEntry` carries for action `id` (the engine's order).
pub(super) fn registry_index(t: &Target, id: &str) -> u16 {
    let (h, s) = selected(t);
    let entries = with_env(&AlwaysAllow, false, |env| {
        registry().actions_for(&s, &h, env)
    });
    u16::try_from(entries.iter().position(|e| e.def.id == id).unwrap()).unwrap()
}

// ---- running --------------------------------------------------------------------

#[test]
fn a_trusted_in_scope_run_is_handed_off_with_its_command() {
    let api = Fake::default();
    let mut t = fixture_on(&api, "443/tcp");
    answer_rows(&mut t, &api, &AlwaysAllow);
    let i = registry_index(&t, "tls.sslscan");
    cmd(&mut t, &api, TargetCmd::RunEntry(i));
    assert_eq!(
        api.calls().last(),
        Some(&Call::ActionsPrepare("tls.sslscan".into()))
    );
    let p = prepared(&AlwaysAllow, true, "tls.sslscan", &t);
    let reqs = deliver_prepared(&mut t, &api, p);
    assert_eq!(toasts(&reqs), ["Queued sslscan · u shows it"]);
    // The job is the vetted command, unchanged.
    assert_eq!(
        api.calls().last(),
        Some(&Call::JobsSubmit(
            "tls.sslscan".into(),
            "/usr/bin/sslscan --no-colour --xml=- www.example:443".into()
        ))
    );
    // A refused submission says so; an accepted one is quiet.
    let request = last_id(&api, |c| matches!(c, Call::JobsSubmit(..)));
    let reqs = notice(
        &mut t,
        &api,
        EngineNotice::Jobs {
            request,
            result: Err("scope changed".into()),
        },
    );
    assert!(toasts(&reqs)[0].starts_with("Not queued · "), "{reqs:?}");
}

/// QA-210: a remembered edit the rules refuse is surfaced to the user
/// (a warning toast), not dropped with only a log line; the run still goes
/// ahead with the action's own command.
#[test]
fn a_refused_remembered_edit_is_surfaced() {
    let api = Fake::default();
    let mut t = fixture_on(&api, "443/tcp");
    answer_rows(&mut t, &api, &AlwaysAllow);
    let i = registry_index(&t, "tls.sslscan");
    cmd(&mut t, &api, TargetCmd::RunEntry(i));
    let p = prepared(&AlwaysAllow, true, "tls.sslscan", &t);
    let request = last_id(&api, |c| matches!(c, Call::ActionsPrepare(_)));
    let reqs = notice(
        &mut t,
        &api,
        EngineNotice::Actions {
            request,
            result: Ok(ActionsReply::Prepared {
                result: Box::new(Ok(p)),
                edit_refused: Some("adds -input-cmd".into()),
            }),
        },
    );
    let ts = toasts(&reqs);
    assert!(
        ts.iter().any(|t| t.contains("Saved command edit ignored")),
        "{ts:?}"
    );
    assert!(ts.iter().any(|t| t.contains("Queued sslscan")), "{ts:?}");
}

#[test]
fn the_job_request_carries_the_vetting() {
    let api = Fake::default();
    let t = fixture_on(&api, "443/tcp");
    let p = prepared(&AlwaysConfirm, true, "tls.sslscan", &t);
    let a = p
        .clone()
        .approve(hexe_core::actions::Approval {
            command_confirmed: true,
            scope_override: Some(hexe_core::actions::ScopeOverride::now(&p)),
        })
        .unwrap();
    let j = a.job_request();
    assert_eq!(&j.spec, p.spec());
    assert_eq!(j.meta.action_id, "tls.sslscan");
    assert_eq!(j.meta.hosts, ["192.0.2.10", "www.example"]);
    assert_eq!(j.meta.service_id, Some(ServiceId(12)));
    assert!(j.meta.scope.permits(), "the override is carried");
    let o = j.meta.scope.overridden.as_ref().unwrap();
    assert!(o.reason.contains("192.0.2.10"), "{}", o.reason);
    assert_eq!(j.meta.timeout, Some(p.timeout()));
    assert_ne!(j.meta.action_version, 0);
}

#[test]
fn first_run_asks_and_dont_ask_again_is_saved() {
    let api = Fake::default();
    let mut t = fixture_on(&api, "443/tcp");
    answer_rows(&mut t, &api, &AlwaysAllow);
    let i = registry_index(&t, "tls.sslscan");
    cmd(&mut t, &api, TargetCmd::RunEntry(i));
    let p = prepared(&AlwaysAllow, false, "tls.sslscan", &t);
    let reqs = deliver_prepared(&mut t, &api, p);
    let [AppRequest::Confirm(d)] = reqs.as_slice() else {
        panic!("{reqs:?}");
    };
    assert_eq!(d.title, "Run sslscan: protocols, ciphers, certificate?");
    assert!(d.check.is_some());
    let id = d.id;
    let mut cx = cx_at(Instant::now());
    t.on_dialog_with_checked(id, true, true, Some(&api), &mut cx);
    let calls = api.calls();
    let n = calls.len();
    assert_eq!(calls[n - 2], Call::ActionsTrust("tls.sslscan".into()));
    assert!(matches!(&calls[n - 1], Call::JobsSubmit(id, _) if id == "tls.sslscan"));
    assert_eq!(toasts(&cx.take_requests()), ["Queued sslscan · u shows it"]);
    // A cancelled one runs nothing.
    cmd(&mut t, &api, TargetCmd::RunEntry(i));
    let p = prepared(&AlwaysAllow, false, "tls.sslscan", &t);
    let reqs = deliver_prepared(&mut t, &api, p);
    let [AppRequest::Confirm(d)] = reqs.as_slice() else {
        panic!("{reqs:?}");
    };
    let mut cx = cx_at(Instant::now());
    t.on_dialog_with_checked(d.id, false, true, Some(&api), &mut cx);
    assert!(cx.take_requests().is_empty());
}

#[test]
fn out_of_scope_asks_for_the_override_destructively() {
    let api = Fake::default();
    let mut t = fixture_on(&api, "443/tcp");
    answer_rows(&mut t, &api, &AlwaysConfirm);
    let i = registry_index(&t, "tls.sslscan");
    cmd(&mut t, &api, TargetCmd::RunEntry(i));
    let p = prepared(&AlwaysConfirm, true, "tls.sslscan", &t);
    let reqs = deliver_prepared(&mut t, &api, p);
    let [AppRequest::Confirm(d)] = reqs.as_slice() else {
        panic!("{reqs:?}");
    };
    assert!(d.destructive && !d.accelerators && d.check.is_none());
    assert_eq!(d.selected, crate::dialog::Button::Cancel);
}

#[test]
fn a_blocked_prepare_toasts_why() {
    let api = Fake::default();
    let mut t = fixture_on(&api, "443/tcp");
    answer_rows(&mut t, &api, &AlwaysAllow);
    let i = registry_index(&t, "tls.sslscan");
    cmd(&mut t, &api, TargetCmd::RunEntry(i));
    let request = last_id(&api, |c| matches!(c, Call::ActionsPrepare(_)));
    let reqs = notice(
        &mut t,
        &api,
        EngineNotice::Actions {
            request,
            result: Ok(ActionsReply::Prepared {
                result: Box::new(Err(hexe_core::actions::Blocked {
                    action_id: "tls.sslscan".into(),
                    reason: BlockReason::ScopeDenied {
                        target: "192.0.2.10".into(),
                    },
                })),
                edit_refused: None,
            }),
        },
    );
    assert_eq!(toasts(&reqs), ["Not run · 192.0.2.10 excluded from scope"]);
}

#[test]
fn the_palette_entry_opens_the_service_menu_or_says_why_not() {
    let api = Fake::default();
    let mut t = fixture_on(&api, "443/tcp");
    let reqs = cmd(&mut t, &api, TargetCmd::RunAction);
    let [AppRequest::OpenOverlay(o)] = reqs.as_slice() else {
        panic!("{reqs:?}");
    };
    let crate::app::Overlay::Menu(m) = o.as_ref() else {
        panic!("not a menu");
    };
    assert_eq!(m.entries()[0].label(), "Run");
    assert_eq!(m.target, Some(MenuTarget::Keyboard));
    // On a host row: say what to select.
    let mut t = fixture_on(&api, "192.0.2.10");
    let reqs = cmd(&mut t, &api, TargetCmd::RunAction);
    assert_eq!(toasts(&reqs), [run::NO_SERVICE_SELECTED]);
}

// ---- scope from Services --------------------------------------------------------

/// A host with two addresses and a PTR name.
fn two_addresses() -> (Vec<Host>, Vec<Service>) {
    let mut h = fixture::host(
        5,
        Some("198.51.100.7"),
        vec![Hostname {
            name: "evil.example".into(),
            source: HostnameSource::Ptr,
            validated: true,
        }],
    );
    h.addresses.push("2001:db8::7".parse().unwrap());
    (
        vec![h],
        vec![fixture::service(50, 5, 80, "open", Some("http"))],
    )
}

#[test]
fn add_host_covers_every_address_never_the_ptr_name_and_undoes() {
    let api = Fake::default();
    let (hosts, svcs) = two_addresses();
    let mut t = services_on(&api, hosts, svcs, "80/tcp");
    // The PTR name tools target: asked first (L3/L5 review M1); Address
    // only, then the Site map's start-scope question.
    let reqs = act(&mut t, &api, Action::Target(TargetCmd::IncludeHost));
    let [AppRequest::Confirm(d)] = reqs.as_slice() else {
        panic!("{reqs:?}");
    };
    assert_eq!(d.title, "Also put evil.example in scope?");
    let mut cx = cx_at(Instant::now());
    t.on_dialog_extra_with(d.id, 0, Some(&api), &mut cx);
    let reqs = cx.take_requests();
    let [AppRequest::Confirm(d)] = reqs.as_slice() else {
        panic!("{reqs:?}");
    };
    assert_eq!(d.title, START);
    assert!(d.message[0].contains("198.51.100.7 +1"), "{:?}", d.message);
    let mut cx = cx_at(Instant::now());
    t.on_dialog_with(d.id, true, Some(&api), &mut cx);
    assert_eq!(
        toasts(&cx.take_requests()),
        ["In scope · 198.51.100.7 +1 · u undoes"]
    );
    let scope = api.last_scope();
    let hosts: Vec<String> = scope.include.iter().map(|r| r.host.to_string()).collect();
    assert_eq!(hosts, ["198.51.100.7", "2001:db8::7"], "{hosts:?}");
    assert!(!hosts.iter().any(|h| h.contains("evil")));
    // Again: the name is asked about again; the addresses are already in.
    let reqs = cmd(&mut t, &api, TargetCmd::IncludeHost);
    let [AppRequest::Confirm(d)] = reqs.as_slice() else {
        panic!("{reqs:?}");
    };
    let mut cx = cx_at(Instant::now());
    t.on_dialog_extra_with(d.id, 0, Some(&api), &mut cx);
    assert_eq!(
        toasts(&cx.take_requests()),
        ["Already in scope · 198.51.100.7 +1"]
    );
    // Exclude, then undo twice: back to empty.
    let reqs = cmd(&mut t, &api, TargetCmd::ExcludeHost);
    assert_eq!(toasts(&reqs), ["Excluded · 198.51.100.7 +1 · u undoes"]);
    assert_eq!(api.last_scope().exclude.len(), 2);
    let reqs = cmd(&mut t, &api, TargetCmd::UndoScope);
    assert_eq!(toasts(&reqs), ["Scope change undone"]);
    assert!(api.last_scope().exclude.is_empty());
    cmd(&mut t, &api, TargetCmd::UndoScope);
    assert!(api.last_scope().include.is_empty());
    assert_eq!(t.view, View::Services, "stays in Services");
}

#[test]
fn an_excluded_host_is_not_included_and_names_only_hosts_skip_ptr() {
    let api = Fake::default();
    *api.scope.borrow_mut() = Scope::new()
        .include(ScopeRule::host("192.0.2.0/24").unwrap())
        .exclude(ScopeRule::host("192.0.2.10").unwrap());
    let mut t = fixture_on(&api, "192.0.2.10");
    let reqs = cmd(&mut t, &api, TargetCmd::IncludeHost);
    assert_eq!(toasts(&reqs), ["Excluded by a rule · remove it first"]);
    // A host keyed by a user-given name: that name.
    let mut t = fixture_on(&api, "internal.example");
    let reqs = cmd(&mut t, &api, TargetCmd::IncludeHost);
    assert_eq!(toasts(&reqs), ["In scope · internal.example · u undoes"]);
    // A host whose only name is a PTR record and that has no address.
    let ptr_only = fixture::host(
        8,
        None,
        vec![Hostname {
            name: "ptr.example".into(),
            source: HostnameSource::Ptr,
            validated: true,
        }],
    );
    let mut t = services_on(&api, vec![ptr_only], Vec::new(), "ptr.example");
    let reqs = cmd(&mut t, &api, TargetCmd::IncludeHost);
    assert_eq!(toasts(&reqs), ["No address to add · add a rule in Scope"]);
    // The stored flag alone is not trusted: a "validated" name that is not
    // the validator's canonical form (a crafted project file) is skipped.
    let forged = fixture::host(
        9,
        None,
        vec![Hostname {
            name: "Forged.Example".into(),
            source: HostnameSource::User,
            validated: true,
        }],
    );
    let mut t = services_on(&api, vec![forged], Vec::new(), "Forged.Example");
    let reqs = cmd(&mut t, &api, TargetCmd::IncludeHost);
    assert_eq!(toasts(&reqs), ["No address to add · add a rule in Scope"]);
}

/// Keyboard and mouse in the real app (no engine attached): `a` and the
/// menu reach the Services scope verbs; the menu shows `Run ▸` first.
#[test]
fn keys_and_mouse_reach_run_and_the_scope_verbs() {
    // ST0.b: classic-only, delete with the classic shell (Services view; the lens draws Map › surface, map.md §1)
    let api = Fake::default();
    let t = fixture_on(&api, "22/tcp");
    let mut app = classic_app_with(t, 120, 40);
    app.keys("a");
    assert_eq!(app.toast(), "The engine is still starting · try again");
    let (x, y) = app.find_text("22/tcp");
    app.right_click(x, y);
    let screen = app.screen();
    assert!(screen.contains("Run"), "{screen}");
    assert!(screen.contains("Add host to scope"), "{screen}");
    assert!(screen.contains("Exclude host from scope"), "{screen}");
    app.keys("esc");
    // The palette entry opens the same menu, at Run.
    app.act(Action::Target(TargetCmd::RunAction));
    assert!(
        app.screen().contains("Undo scope change"),
        "{}",
        app.screen()
    );
    app.keys("esc");
    // The menu row runs the same verb as the key.
    app.keys("alt+m");
    let (x, y) = app.find_text("Exclude host from scope");
    app.click(x, y);
    assert_eq!(app.toast(), "The engine is still starting · try again");
}
