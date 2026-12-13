//! The discovered-URL table (L6, `docs/ux/target.md` §15.23): opened
//! from a service's `URLs` row in the tree's place (or beside it from 160
//! columns), back with Esc or left; the `/` filter and chips, soft-404
//! grouping, sorts, jumps between new URLs, marks and Replay selected;
//! the row menu (Recast through `SendUrlToRecast`, Ritual, Copy URL, Show
//! in Site map as a `◌` node, Create finding); keys and mouse in the real
//! app; snapshots at 80×24, 120×40 and 200×60 with the empty and
//! filtered-empty states.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use hexe_core::assets::{DiscoveredUrl, HostId, ServiceId, UrlTally};
use hexe_core::jobs::JobId;

use super::*;
use crate::menu::Entry;
use crate::tools::findings::source::SourceExchange;
use crate::tools::tab::TabId;
use crate::tools::target::actions::{UrlChip, UrlSort};
use crate::tools::target::services::urls::UrlRow;
use crate::tools::target::services::{fixture, url_render, Group, Key, Results};

const SVC: ServiceId = ServiceId(12);

fn at(mins: u64) -> SystemTime {
    UNIX_EPOCH + Duration::from_secs(1_793_527_200 + mins * 60)
}

/// A hit on `www.example:443` (job 7 finds it first unless `old`).
fn hit(id: i64, path: &str, status: u16, len: u64, old: bool) -> DiscoveredUrl {
    DiscoveredUrl {
        import_id: None,
        id,
        service_id: SVC,
        url: format!("https://www.example{path}"),
        status: Some(status),
        length: Some(len),
        words: Some(len / 7),
        lines: Some(len / 60 + 1),
        content_type: Some(if path.ends_with(".json") {
            "application/json".to_owned()
        } else {
            "text/html; charset=utf-8".to_owned()
        }),
        redirect: None,
        job_id: Some(JobId(7)),
        first_seen: at(if old { 10 } else { 30 }),
        last_seen: at(30),
    }
}

/// Twelve hits: three 403 soft 404s of 1 234 bytes, a 401, a redirect,
/// 200s (two found by an earlier run), a 500 and a hostile path.
fn hits() -> Vec<DiscoveredUrl> {
    let mut admin = hit(5, "/admin", 301, 169, false);
    admin.redirect = Some("https://www.example/admin/\u{1b}[2J".to_owned());
    let mut v = vec![
        hit(1, "/p2", 200, 5_120, true),
        hit(2, "/p10", 200, 9_001, true),
        hit(3, "/api/users.json", 200, 412, false),
        hit(4, "/login", 401, 50, false),
        admin,
        hit(6, "/.git/config", 403, 1_234, false),
        hit(7, "/.htaccess", 403, 1_234, false),
        hit(8, "/server-status", 403, 1_234, false),
        hit(9, "/boom", 500, 12, false),
        hit(10, "/robots.txt", 200, 68, false),
        hit(11, "/x%E2%80%AEgpj.exe", 200, 3, false),
        hit(12, "/backup.zip", 200, 1_048_576, false),
    ];
    v.sort_by(|a, b| hexe_core::assets::natural_cmp(&a.url, &b.url));
    v
}

fn results(urls: Vec<DiscoveredUrl>) -> Results {
    Results {
        urls,
        tally: Some(UrlTally {
            foreign_hosts: Vec::new(),
            job_id: Some(JobId(7)),
            kept: 12,
            invalid: 2,
            foreign: 15,
            capped: 0,
        }),
        ..Results::default()
    }
}

/// Services with 443/tcp expanded, its URLs row selected and loaded.
fn on_urls_row(urls: Vec<DiscoveredUrl>) -> Target {
    let mut t = Target {
        view: View::Services,
        ..Target::default()
    };
    let (hosts, svcs) = fixture::data();
    t.services.set_data(hosts, svcs);
    t.services.set_imports(fixture::imports());
    select_key(&mut t, Key::Service(SVC));
    t.services.expand();
    select_key(&mut t, Key::Group(SVC, Group::Urls));
    t.services.set_results(SVC, results(urls));
    t
}

fn select_key(t: &mut Target, key: Key) {
    let i = t
        .services
        .rows()
        .iter()
        .position(|r| r.key == key)
        .unwrap_or_else(|| panic!("{key:?} not shown"));
    t.services.select(i);
}

/// The table open (Enter on the URLs row).
fn table() -> (Target, Fake) {
    let api = Fake::default();
    let mut t = on_urls_row(hits());
    act(&mut t, &api, Action::Confirm);
    assert!(t.services.urls.is_some(), "Enter opens the table");
    (t, api)
}

/// The rows as `path` (URLs) or `▶ n × status` (groups).
fn shown(t: &Target) -> Vec<String> {
    let urls = t.services.table_urls();
    t.services
        .urls
        .as_ref()
        .unwrap()
        .rows()
        .iter()
        .map(|r| match r {
            UrlRow::Url { index, nested } => format!(
                "{}{}",
                if *nested { "  " } else { "" },
                url_render::shown_path(&urls[*index])
            ),
            UrlRow::Group { key, members, open } => format!(
                "{} {} × {}",
                if *open { "▼" } else { "▶" },
                members.len(),
                key.0.unwrap_or(0)
            ),
        })
        .collect()
}

fn selected_path(t: &Target) -> String {
    let urls = t.services.table_urls();
    let table = t.services.urls.as_ref().unwrap();
    table
        .selected_url(urls)
        .map(url_render::shown_path)
        .unwrap_or_default()
}

fn select_path(t: &mut Target, path: &str) {
    let i = shown(t)
        .iter()
        .position(|p| p.trim() == path)
        .unwrap_or_else(|| panic!("{path} not shown in {:?}", shown(t)));
    let urls = t.services.table_urls().to_vec();
    t.services.urls.as_mut().unwrap().select(i, &urls);
}

// ---- open and back ----------------------------------------------------------

#[test]
fn enter_on_the_urls_row_opens_the_table_and_esc_or_left_goes_back() {
    let (mut t, api) = table();
    assert_eq!(
        url_render::breadcrumb_in(&t.services, false),
        "Services › 192.0.2.10:443 › URLs"
    );
    // Narrow (no frame yet): in the tree's place, focused, keys of its own.
    assert!(t.tree_focused() && t.urls_focused());
    assert_eq!(
        t.pane_chain(SVC_TREE),
        [
            Context::ServiceUrls,
            Context::List,
            Context::Services,
            Context::Target
        ]
    );
    assert_eq!(t.focused_title(), "Discovered URLs");
    assert_eq!(selected_path(&t), "/.git/config");
    act(&mut t, &api, Action::Cancel);
    assert!(t.services.urls.is_none());
    assert_eq!(
        t.services.selected_key(),
        Some(Key::Group(SVC, Group::Urls)),
        "back on the URLs row"
    );
    // Left goes back too; the palette command opens it.
    act(&mut t, &api, Action::Target(TargetCmd::UrlsOpen));
    assert!(t.services.urls.is_some());
    act(&mut t, &api, Action::Target(TargetCmd::ServicesCollapse));
    assert!(t.services.urls.is_none());
    // Wide: beside the tree, in the detail pane.
    t.services.body_width = 200;
    act(&mut t, &api, Action::Target(TargetCmd::UrlsOpen));
    assert_eq!(t.services.table_pane(), SVC_DETAIL);
    assert!(t.urls_focused());
    // Focus on the tree: tree keys are the tree's again.
    act(&mut t, &api, Action::FocusPrev);
    assert!(!t.urls_on());
    act(&mut t, &api, Action::ScrollUp);
    assert!(t.services.urls.is_some(), "the table stays open");
}

// ---- filter, chips, grouping, sort ---------------------------------------------

#[test]
fn the_filter_takes_field_words_and_text() {
    let (mut t, api) = table();
    act(&mut t, &api, Action::Search);
    assert_eq!(
        t.pane_chain(SVC_TREE)[0],
        Context::TextInput,
        "typing goes to the field"
    );
    type_in(&mut t, &api, "status:200,403 size:!1234");
    assert_eq!(
        shown(&t),
        [
            "/api/users.json",
            "/backup.zip",
            "/p2",
            "/p10",
            "/robots.txt",
            "/x%E2%80%AEgpj.exe"
        ]
    );
    act(&mut t, &api, Action::Confirm);
    assert!(t.services.urls.as_ref().unwrap().field.is_none());
    // Esc in the field restores the text it opened with.
    act(&mut t, &api, Action::Search);
    type_in(&mut t, &api, " type:json");
    assert_eq!(shown(&t), ["/api/users.json"]);
    act(&mut t, &api, Action::Cancel);
    assert_eq!(shown(&t).len(), 6);
    assert!(t.services.urls.is_some(), "Esc in the field stays");
    // `x` clears filters.
    act(
        &mut t,
        &api,
        Action::Target(TargetCmd::ServicesFilter(ServiceToggle::Clear)),
    );
    assert_eq!(shown(&t).len(), 12);
    act(&mut t, &api, Action::Search);
    type_in(&mut t, &api, "words:>100 boom");
    assert!(shown(&t).is_empty());
}

#[test]
fn chips_add_up_and_new_narrows() {
    let (mut t, api) = table();
    for c in [UrlChip::Denied, UrlChip::ServerError] {
        act(&mut t, &api, Action::Target(TargetCmd::UrlsChip(c)));
    }
    assert_eq!(
        shown(&t),
        [
            "/.git/config",
            "/.htaccess",
            "/boom",
            "/login",
            "/server-status"
        ]
    );
    act(
        &mut t,
        &api,
        Action::Target(TargetCmd::UrlsChip(UrlChip::Denied)),
    );
    act(
        &mut t,
        &api,
        Action::Target(TargetCmd::UrlsChip(UrlChip::Ok)),
    );
    act(
        &mut t,
        &api,
        Action::Target(TargetCmd::UrlsChip(UrlChip::New)),
    );
    // /p2 and /p10 were found by an earlier run.
    assert_eq!(
        shown(&t),
        [
            "/api/users.json",
            "/backup.zip",
            "/boom",
            "/robots.txt",
            "/x%E2%80%AEgpj.exe"
        ]
    );
}

#[test]
fn g_groups_soft_404s_and_enter_opens_a_group() {
    let (mut t, api) = table();
    act(&mut t, &api, Action::Target(TargetCmd::UrlsGroup));
    assert_eq!(shown(&t)[0], "▶ 3 × 403");
    assert_eq!(shown(&t).len(), 10);
    let urls = t.services.table_urls().to_vec();
    t.services.urls.as_mut().unwrap().select(0, &urls);
    // Enter on a group opens it (nothing goes to Recast).
    let reqs = act(&mut t, &api, Action::Confirm);
    assert!(reqs.is_empty(), "{reqs:?}");
    assert_eq!(
        shown(&t)[..4],
        [
            "▼ 3 × 403",
            "  /.git/config",
            "  /.htaccess",
            "  /server-status"
        ]
    );
    // Left from a member closes its group, then goes back.
    act(&mut t, &api, Action::ScrollDown);
    act(&mut t, &api, Action::Target(TargetCmd::ServicesCollapse));
    assert_eq!(shown(&t)[0], "▶ 3 × 403");
    assert!(t.services.urls.is_some());
    // Right opens it again.
    act(&mut t, &api, Action::Target(TargetCmd::ServicesExpand));
    assert_eq!(shown(&t)[0], "▼ 3 × 403");
    // The head says so, not a toast (UX §15.24 #1).
    let head = |t: &Target| {
        url_render::head_text(
            t.services.urls.as_ref().unwrap(),
            t.services.table_urls(),
            None,
        )
    };
    assert_eq!(head(&t), "URLs · 12 · grouped · sort path");
    let reqs = act(&mut t, &api, Action::Target(TargetCmd::UrlsGroup));
    assert!(toasts(&reqs).is_empty(), "{reqs:?}");
    assert_eq!(head(&t), "URLs · 12 · sort path");
}

#[test]
fn s_cycles_the_sort_and_headers_pick_one() {
    let (mut t, api) = table();
    let mut firsts = Vec::new();
    for _ in 0..4 {
        let reqs = act(&mut t, &api, Action::Target(TargetCmd::UrlsSort));
        assert!(toasts(&reqs).is_empty(), "{reqs:?}");
        let table = t.services.urls.as_ref().unwrap();
        let head = url_render::head_text(table, t.services.table_urls(), None);
        firsts.push((head, shown(&t)[0].clone()));
    }
    assert_eq!(
        firsts,
        [
            (
                "URLs · 12 · sort newest".to_owned(),
                "/.git/config".to_owned()
            ),
            (
                "URLs · 12 · sort status".to_owned(),
                "/api/users.json".to_owned()
            ),
            (
                "URLs · 12 · sort size".to_owned(),
                "/x%E2%80%AEgpj.exe".to_owned()
            ),
            (
                "URLs · 12 · sort path".to_owned(),
                "/.git/config".to_owned()
            ),
        ]
    );
    // Every sort is in the palette (Words, Lines, Type too: UX §15.24 #6).
    for sort in UrlSort::ALL {
        assert!(TargetCmd::all().contains(&TargetCmd::UrlsSortBy(sort)));
    }
    act(
        &mut t,
        &api,
        Action::Target(TargetCmd::UrlsSortBy(UrlSort::Words)),
    );
    assert_eq!(t.services.urls.as_ref().unwrap().sort, UrlSort::Words);
    assert_eq!(shown(&t)[0], "/x%E2%80%AEgpj.exe");
}

#[test]
fn n_and_p_jump_between_new_urls() {
    let (mut t, api) = table();
    select_path(&mut t, "/login");
    act(&mut t, &api, Action::Target(TargetCmd::UrlsNextNew));
    // /p2 and /p10 are old; /robots.txt is the next new one.
    assert_eq!(selected_path(&t), "/robots.txt");
    act(&mut t, &api, Action::Target(TargetCmd::UrlsNextNew));
    act(&mut t, &api, Action::Target(TargetCmd::UrlsNextNew));
    assert_eq!(selected_path(&t), "/x%E2%80%AEgpj.exe");
    let reqs = act(&mut t, &api, Action::Target(TargetCmd::UrlsNextNew));
    assert_eq!(toasts(&reqs), ["No new URL below"]);
    act(&mut t, &api, Action::Target(TargetCmd::UrlsPrevNew));
    assert_eq!(selected_path(&t), "/server-status");
    let (mut t, api) = {
        let api = Fake::default();
        let mut old = hits();
        for u in &mut old {
            u.first_seen = at(1);
        }
        let mut t = on_urls_row(old);
        act(&mut t, &api, Action::Confirm);
        (t, api)
    };
    let reqs = act(&mut t, &api, Action::Target(TargetCmd::UrlsNextNew));
    assert_eq!(toasts(&reqs), ["No URL is new in the last run"]);
}

// ---- marks, replay, the menu ---------------------------------------------------

#[test]
fn space_marks_rows_and_replay_selected_replays_only_them() {
    let (mut t, api) = table();
    select_path(&mut t, "/admin");
    act(&mut t, &api, Action::Target(TargetCmd::UrlsMark));
    assert_eq!(selected_path(&t), "/api/users.json", "moves down");
    act(&mut t, &api, Action::Target(TargetCmd::UrlsMark));
    act(&mut t, &api, Action::Target(TargetCmd::UrlsMark));
    act(&mut t, &api, Action::ScrollUp);
    act(&mut t, &api, Action::Target(TargetCmd::UrlsMark));
    let marked = &t.services.urls.as_ref().unwrap().marked;
    assert_eq!(marked.len(), 2, "{marked:?}");
    *api.scope.borrow_mut() = Scope::new().include(ScopeRule::host("www.example").unwrap());
    let m = t.url_menu();
    let labels: Vec<&str> = m.entries().iter().map(Entry::label).collect();
    assert!(labels.contains(&"Replay 2 marked…"), "{labels:?}");
    // QA-213: the detail's "Marked" line names the menu item that exists for
    // marked rows (`Replay 2 marked…`), not the nothing-marked one.
    let mut lines = Vec::new();
    crate::tools::target::services::url_render::detail_lines(&t.services, &mut lines);
    let detail: String = lines
        .iter()
        .map(crate::tools::target::services::render::DLine::text)
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        detail.contains("Replay 2 marked… in the menu"),
        "detail hint wrong: {detail}"
    );
    assert!(
        !detail.contains("Replay selected…"),
        "detail still names the nothing-marked item: {detail}"
    );
    let reqs = act(&mut t, &api, Action::Target(TargetCmd::UrlsReplaySelected));
    let d = reqs
        .iter()
        .find_map(|r| match r {
            AppRequest::Confirm(d) => Some(d.clone()),
            _ => None,
        })
        .expect("asks first");
    assert_eq!(d.title, "Replay 2 selected URLs through hexe?");
    assert!(api
        .calls()
        .iter()
        .all(|c| !matches!(c, Call::AssetsReplaySome(..))));
    let mut cx = cx_at(Instant::now());
    t.on_dialog_with(d.id, true, Some(&api), &mut cx);
    assert!(api
        .calls()
        .contains(&Call::AssetsReplaySome(SVC, vec![5, 3])));
    assert!(t.services.is_replaying(SVC));
    // Without marks a group's members are what Replay takes.
    let (mut t, api) = table();
    act(&mut t, &api, Action::Target(TargetCmd::UrlsGroup));
    let labels: Vec<String> = t
        .url_menu()
        .entries()
        .iter()
        .map(|e| e.label().to_owned())
        .collect();
    assert!(labels.contains(&"Replay these 3…".to_owned()), "{labels:?}");
}

/// QA (L6): Replay selected plans only the chosen URLs against the scope
/// (an excluded path is skipped and named), and refuses with the reason
/// when none of them is in scope; nothing is sent without the answer.
#[test]
fn replay_selected_goes_through_the_scope_gate() {
    let (mut t, api) = table();
    select_path(&mut t, "/admin");
    act(&mut t, &api, Action::Target(TargetCmd::UrlsMark));
    select_path(&mut t, "/login");
    act(&mut t, &api, Action::Target(TargetCmd::UrlsMark));
    *api.scope.borrow_mut() = Scope::new()
        .include(ScopeRule::host("www.example").unwrap())
        .exclude(
            ScopeRule::host("www.example")
                .unwrap()
                .with_path("/admin")
                .unwrap(),
        );
    let reqs = act(&mut t, &api, Action::Target(TargetCmd::UrlsReplaySelected));
    let d = reqs
        .iter()
        .find_map(|r| match r {
            AppRequest::Confirm(d) => Some(d.clone()),
            _ => None,
        })
        .expect("asks first");
    assert_eq!(d.title, "Replay 1 selected URL through hexe?");
    assert!(
        d.message
            .iter()
            .any(|l| l == "Skipped: 0 not in scope, 1 excluded"),
        "{:?}",
        d.message
    );
    // The engine still gets the ids the user chose: it plans again
    // against the scope as it is then and checks each URL before sending.
    let mut cx = cx_at(Instant::now());
    t.on_dialog_with(d.id, true, Some(&api), &mut cx);
    assert!(api
        .calls()
        .contains(&Call::AssetsReplaySome(SVC, vec![5, 4])));

    // Nothing in scope: no dialog, no replay, the reason.
    let (mut t, api) = table();
    select_path(&mut t, "/admin");
    act(&mut t, &api, Action::Target(TargetCmd::UrlsMark));
    *api.scope.borrow_mut() = Scope::new().include(ScopeRule::host("other.example").unwrap());
    let reqs = act(&mut t, &api, Action::Target(TargetCmd::UrlsReplaySelected));
    assert!(reqs.iter().all(|r| !matches!(r, AppRequest::Confirm(_))));
    assert_eq!(toasts(&reqs), ["Nothing to replay · 1 not in scope"]);
    assert!(api
        .calls()
        .iter()
        .all(|c| !matches!(c, Call::AssetsReplaySome(..) | Call::AssetsReplay(_))));
}

#[test]
fn enter_and_ctrl_r_send_the_url_to_recast_through_send_url_to_recast() {
    let (mut t, api) = table();
    select_path(&mut t, "/admin");
    for a in [Action::Confirm, Action::SendToRecast] {
        let reqs = act(&mut t, &api, a);
        let [AppRequest::Run(run)] = reqs.as_slice() else {
            panic!("{reqs:?}");
        };
        assert_eq!(
            **run,
            Action::SendUrlToRecast {
                url: "https://www.example/admin".to_owned(),
                host_id: HostId(1),
            }
        );
        // L7: Target leaves it to the app, which runs it in Recast (the
        // engine builds the session template; Recast's tests cover it).
        let mut cx = cx_at(Instant::now());
        assert_eq!(t.handle_with(run, Some(&api), &mut cx), Handled::No);
        assert!(cx.take_requests().is_empty());
    }
    // Nothing went to the engine (rule 9).
    assert!(api.calls().iter().all(|c| !matches!(
        c,
        Call::AssetsReplay(_) | Call::AssetsReplaySome(..) | Call::JobsSubmit(..)
    )));
}

#[test]
fn the_row_menu_copies_sends_to_ritual_and_creates_a_finding() {
    let (mut t, api) = table();
    select_path(&mut t, "/login");
    let m = t.url_menu();
    let labels: Vec<&str> = m.entries().iter().map(Entry::label).collect();
    for want in [
        "Send to Recast",
        "Send to Ritual",
        "Copy URL",
        "Show in Site map",
        "Create finding from this",
        "Mark",
        "Replay selected…",
        "Group by status and size",
        "Sort by",
        "Back to Services",
    ] {
        assert!(labels.contains(&want), "{want} in {labels:?}");
    }
    // `Sort by ▸` lists every sort, the active one ticked.
    let sub = m
        .entries()
        .iter()
        .find_map(|e| match e {
            Entry::Submenu(s) if s.label == "Sort by" => Some(s),
            _ => None,
        })
        .expect("Sort by ▸");
    let subs: Vec<&str> = sub.entries.iter().map(Entry::label).collect();
    assert_eq!(
        subs,
        ["✓ path", "  newest", "  status", "  size", "  words", "  lines", "  type"]
    );
    let reqs = act(&mut t, &api, Action::CopyUrl);
    assert!(
        matches!(reqs.as_slice(), [AppRequest::Copy { text, what: "URL" }] if text == "https://www.example/login"),
        "{reqs:?}"
    );
    let reqs = act(&mut t, &api, Action::SendToRitual);
    let [AppRequest::SendToRitual {
        request, positions, ..
    }] = reqs.as_slice()
    else {
        panic!("{reqs:?}");
    };
    assert!(positions.is_empty());
    assert!(String::from_utf8_lossy(request.as_bytes()).starts_with("GET /login HTTP/1.1\r\n"));
    // Create finding from this: the job as evidence, prefilled.
    let src = t.finding_source().expect("a source");
    assert!(matches!(
        src.exchange,
        SourceExchange::Job { job_id: 7, .. }
    ));
    let d = src.draft("tester");
    assert_eq!(d.title, "Discovered /login (401)");
    assert_eq!(
        d.assets[0].url.as_deref(),
        Some("https://www.example/login")
    );
    assert_eq!(d.assets[0].service_ref.as_deref(), Some("12"));
    assert!(d.description.contains("job #7"), "{}", d.description);
    assert!(d.tags.contains("ffuf"));
    // A group is not a URL.
    act(&mut t, &api, Action::Target(TargetCmd::UrlsGroup));
    let urls = t.services.table_urls().to_vec();
    t.services.urls.as_mut().unwrap().select(0, &urls);
    assert_eq!(t.finding_source().err(), Some("select a URL"));
    let reqs = act(&mut t, &api, Action::CopyUrl);
    assert_eq!(toasts(&reqs), ["Select a URL first"]);
}

/// QA-214: Send to Ritual builds the `Host` header and the connection like
/// Send to Recast (L7's `UrlSpot`) — the URL's authority in `Host`, the
/// scanned address in the connection — so a URL on the IP of a named host
/// no longer puts the name in `Host` the way reusing the example request
/// did (`Host: localhost` vs Recast's `Host: 127.0.0.1`).
#[test]
fn ritual_uses_the_same_host_spelling_as_recast() {
    let t = on_urls_row(hits());
    // A URL whose authority is host 1's scanned address, as an ffuf hit on
    // `192.0.2.10` would be, though the host is also named `www.example`.
    let (request, target) = t
        .url_request("https://192.0.2.10/api/x6.json", HostId(1))
        .expect("a request");
    let head = String::from_utf8_lossy(request.as_bytes());
    assert!(head.starts_with("GET /api/x6.json HTTP/1.1\r\n"), "{head}");
    assert!(head.contains("\r\nHost: 192.0.2.10\r\n"), "{head}");
    assert!(
        !head.contains("www.example"),
        "the name must not reach Host: {head}"
    );
    // The connection pins the scanned address, as Recast does.
    assert_eq!(target.host, "192.0.2.10");
}

#[test]
fn show_in_site_map_adds_a_not_requested_node() {
    let (mut t, api) = table();
    select_path(&mut t, "/.git/config");
    act(&mut t, &api, Action::Target(TargetCmd::UrlsShowInSiteMap));
    assert_eq!(t.view, View::SiteMap);
    let id = t.tree.selected_id().expect("selected");
    assert_eq!(t.tree.map().url(id), "https://www.example/.git/config");
    assert!(!t.tree.map().node(id).unwrap().is_requested());
    // A results reply files every URL as a `◌` node, kept across rebuilds.
    let mut t = on_urls_row(Vec::new());
    let id = api.next.get() + 1;
    t.services.invalidate_results(SVC);
    t.services.sync(Some(&api));
    assert!(api.calls().contains(&Call::AssetsResults(SVC)));
    notice(
        &mut t,
        &api,
        EngineNotice::Assets {
            request: id,
            result: Ok(crate::engine::assets::AssetsReply::Results {
                service: SVC,
                urls: hits(),
                tls: Vec::new(),
                smb: Vec::new(),
                tally: None,
            }),
        },
    );
    let o = hexe_core::sitemap::Origin::new(Scheme::Https, "www.example", 443);
    let n = t.tree.map().locate(&o, "/server-status").expect("◌ node");
    assert!(!t.tree.map().node(n).unwrap().is_requested());
}

// ---- the real app: keys, mouse, snapshots ------------------------------------------

#[test]
fn keys_and_mouse_in_the_app() {
    // ST0.b: classic-only, delete with the classic shell (Services view; the lens draws Map › surface, map.md §1)
    let mut app = classic_app_with(on_urls_row(hits()), 120, 40);
    app.keys("enter");
    assert!(
        app.screen().contains("Services › 192.0.2.10:443 › URLs"),
        "{}",
        app.screen()
    );
    // g groups, s sorts (the table's keys win over the list's and the
    // tree's).
    app.keys("g");
    assert!(app.screen().contains("▶ 3 URLs"), "{}", app.screen());
    assert!(app.screen().contains("· grouped"), "{}", app.screen());
    app.keys("g s");
    assert!(app.screen().contains("· sort newest"), "{}", app.screen());
    // Space marks.
    app.keys("space");
    assert!(app.screen().contains("1 marked"), "{}", app.screen());
    // A chip click narrows, a header click sorts.
    let (x, y) = app.find(|h| {
        *h == HitTarget::Button(Box::new(Action::Target(TargetCmd::UrlsChip(
            UrlChip::Denied,
        ))))
    });
    app.click(x, y);
    assert!(!app.screen().contains("/robots.txt"), "{}", app.screen());
    let (x, y) = app.find(|h| {
        *h == HitTarget::Button(Box::new(Action::Target(TargetCmd::UrlsSortBy(
            UrlSort::Size,
        ))))
    });
    app.click(x, y);
    assert!(app.screen().contains("Size▾"), "{}", app.screen());
    app.keys("x");
    assert!(app.screen().contains("/robots.txt"), "{}", app.screen());
    // A click selects, a double click sends to Recast.
    let (x, y) = app.find_text("/robots.txt");
    app.click(x, y);
    let line = app
        .screen()
        .lines()
        .nth(usize::from(y))
        .unwrap_or_default()
        .to_owned();
    assert!(line.contains('▸'), "{line}");
    app.dbl(x, y);
    // L7: it reaches Recast, which asks the engine (absent here).
    assert!(
        app.toast().contains("engine is still starting"),
        "{}",
        app.toast()
    );
    // Right click opens the row menu.
    app.act(Action::SelectTab(TabId(4)));
    let (x, y) = app.find_text("/boom");
    app.right_click(x, y);
    assert!(
        app.screen().contains("Create finding from this"),
        "{}",
        app.screen()
    );
    app.keys("esc esc");
    assert!(
        app.screen().contains("URLs · 12"),
        "Esc closed the menu, then the table: {}",
        app.screen()
    );
}

#[test]
fn snapshots_l6() {
    // ST0.b: classic-only, delete with the classic shell (Services view; the lens draws Map › surface, map.md §1)
    for (w, h) in [(80, 24), (120, 40), (200, 60)] {
        let mut app = classic_app_with(on_urls_row(hits()), w, h);
        app.keys("enter");
        app.settle();
        assert!(!app.screen().contains('\u{1b}'));
        assert!(!app.screen().contains('\u{202e}'));
        assert_screen!(app, "target_l6_urls");
        app.keys("g");
        app.settle();
        assert_screen!(app, "target_l6_urls_grouped");
        app.keys("/").type_text("status:302");
        app.settle();
        assert_screen!(app, "target_l6_urls_no_match");
    }
    for (w, h) in [(80, 24), (200, 60)] {
        let mut t = on_urls_row(Vec::new());
        let mut r = results(Vec::new());
        r.tally = None;
        t.services.set_results(SVC, r);
        let mut app = classic_app_with(t, w, h);
        app.keys("enter");
        app.settle();
        assert_screen!(app, "target_l6_urls_empty");
    }
}

#[test]
fn not_requested_nodes_show_in_the_site_map() {
    let (mut t, api) = table();
    select_path(&mut t, "/admin");
    act(&mut t, &api, Action::Target(TargetCmd::UrlsShowInSiteMap));
    let mut app = app_with(t, 80, 24);
    app.settle();
    assert!(app.screen().contains("admin"), "{}", app.screen());
    assert!(app.screen().contains('◌'), "{}", app.screen());
    assert_screen!(app, "target_l6_site_map_discovered");
}

/// L6 QA: in the narrow form the tree's own keys do not act on the tree
/// the table hides; in the wide form (tree shown) they still do.
#[test]
fn hidden_tree_keys_do_nothing_in_the_narrow_form() {
    let (mut t, api) = table();
    for c in [
        TargetCmd::IncludeHost,
        TargetCmd::ExcludeHost,
        TargetCmd::UndoScope,
        TargetCmd::ServicesExpandAll,
        TargetCmd::ServicesCollapseAll,
    ] {
        let reqs = act(&mut t, &api, Action::Target(c));
        assert_eq!(toasts(&reqs), ["Esc back to Services first"], "{c:?}");
    }
    assert!(api.calls().iter().all(|c| !matches!(c, Call::SetScope(_))));
    assert!(t.services.urls.is_some());
    t.services.body_width = 200;
    let reqs = act(&mut t, &api, Action::Target(TargetCmd::ServicesExpandAll));
    assert!(toasts(&reqs)
        .iter()
        .all(|s| s != "Esc back to Services first"));
}

/// L6 QA: `◌`-only origins are not counted as hosts, and a `◌` node's
/// Contents say it was never requested.
#[test]
fn not_requested_origins_are_not_hosts_and_say_why() {
    // ST0.b: classic-only, delete with the classic shell (Services view; the lens draws Map › surface, map.md §1)
    let (mut t, api) = table();
    select_path(&mut t, "/admin");
    act(&mut t, &api, Action::Target(TargetCmd::UrlsShowInSiteMap));
    let app = classic_app_with(t, 120, 40);
    let screen = app.screen();
    assert!(screen.contains("┏ ▸ Site map ━"), "{screen}");
    assert!(!screen.contains("1 host"), "{screen}");
    assert!(
        screen.contains("Not requested yet · found by ffuf"),
        "{screen}"
    );
}

/// UX §15.24 #2: from 160 columns the selected URL's details sit under
/// the table, with their buttons.
#[test]
fn the_wide_form_stacks_the_detail_under_the_table() {
    // ST0.b: classic-only, delete with the classic shell (Services view; the lens draws Map › surface, map.md §1)
    let mut app = classic_app_with(on_urls_row(hits()), 200, 60);
    app.keys("enter");
    app.settle();
    let screen = app.screen();
    assert!(
        screen.contains("URL         https://www.example/.git/config"),
        "{screen}"
    );
    let (x, y) = app.find_text(url_render::MAP_BUTTON);
    app.click(x + 2, y);
    assert!(app.screen().contains("┏ ▸ Site map"), "{}", app.screen());
}
