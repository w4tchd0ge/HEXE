//! Menus of the Services view (right click, `nav.context_menu`).
//!
//! A service's menu starts with the groups the Target tool passes (S3's
//! `Run ▸` submenu built from the action registry, S5's [`result_rows`]),
//! then the scope rows:
//! Add host to scope, Exclude host from scope, Undo scope change), then
//! the groups its [`ServiceMenuHook`]s give, then the built-in rows (show
//! in site map, narrow the filter, copy, import). A host's menu starts
//! with the scope rows, then `Rescan host ▸` (L9).

use hexe_core::assets::{Host, Service};

use super::text;
use crate::action::Action;
use crate::menu::{Entry, Item, Menu, Submenu};
use crate::tools::target::actions::TargetCmd;

/// Builds menu entries for one service (a group of rows; separators are
/// added between groups).
pub type ServiceMenuHook = fn(&Host, &Service) -> Vec<Entry>;

/// Extra groups after the tool's own, in order (none built in).
pub const SERVICE_HOOKS: &[ServiceMenuHook] = &[];
/// Reason on rows that need an HTTP service.
pub const NOT_HTTP: &str = "not an HTTP service";
/// Reason on rows that need a service while a host is selected.
pub const NO_SERVICE: &str = "select a service";
/// Reason on rows that need a service name.
const NO_NAME: &str = "no service name";

fn cmd(c: TargetCmd, label: impl Into<String>) -> Item {
    Item::new(Action::Target(c)).label(label)
}

/// The menu of a service row (or of a row below it): `groups`, then
/// `hooks`, then the built-in rows.
pub fn service_menu(
    host: &Host,
    service: &Service,
    groups: Vec<Vec<Entry>>,
    hooks: &[ServiceMenuHook],
) -> Menu {
    let mut entries: Vec<Entry> = Vec::new();
    for group in groups {
        entries.extend(group);
        entries.push(Entry::Separator);
    }
    for hook in hooks {
        entries.extend(hook(host, service));
        entries.push(Entry::Separator);
    }
    let http = text::is_http(service);
    entries.push(
        cmd(TargetCmd::ServicesShowInSiteMap, "Show in Site map")
            .enabled_if(http, NOT_HTTP)
            .into(),
    );
    let only = match text::service_name(service) {
        Some(n) => format!("Only {} services", text::esc_fit(&n, 20)),
        None => "Only services with this name".to_owned(),
    };
    entries.push(
        cmd(TargetCmd::ServicesOnlyName, only)
            .enabled_if(service.name.is_some(), NO_NAME)
            .into(),
    );
    entries.push(Entry::Separator);
    entries.extend(copy_rows(host, true));
    entries.push(
        Item::new(Action::CopyUrl)
            .label("Copy URL")
            .enabled_if(http, NOT_HTTP)
            .into(),
    );
    entries.push(Entry::Separator);
    entries.push(cmd(TargetCmd::ServicesImport, "Import scan…").into());
    Menu::new(entries)
}

/// `Copy address`, `Copy address:port` (a service only) and, when tools
/// target a name, `Copy name` (review should-fix 2: named for what they
/// copy). A host without an address copies its validated name as its
/// "address" (`Copy host`).
fn copy_rows(host: &Host, service: bool) -> Vec<Entry> {
    let (one, port) = if host.addresses.is_empty() {
        ("Copy host", "Copy host:port")
    } else {
        ("Copy address", "Copy address:port")
    };
    let mut rows = vec![
        cmd(TargetCmd::ServicesCopyHost, one).into(),
        cmd(TargetCmd::ServicesCopyHostPort, port)
            .enabled_if(service, NO_SERVICE)
            .into(),
    ];
    if let Some((name, _)) = text::tool_name(host).filter(|_| !host.addresses.is_empty()) {
        rows.push(
            cmd(
                TargetCmd::ServicesCopyName,
                format!("Copy name · {}", text::esc_fit(&name, 24)),
            )
            .into(),
        );
    }
    rows
}

/// The menu of a host row, `scope` (the scope rows) first, then
/// `Rescan host ▸` with the nmap profiles `rescan` (L9) and `batch`, the
/// `Run on this host's HTTP services ▸` submenu (L10).
pub fn host_menu(host: &Host, scope: Vec<Entry>, rescan: Vec<Entry>, batch: Entry) -> Menu {
    let mut entries = scope;
    entries.push(Entry::Separator);
    entries.push(Submenu::new(crate::tools::target::scan::RESCAN, rescan).into());
    entries.push(batch);
    entries.push(Entry::Separator);
    entries.extend(copy_rows(host, false));
    entries.extend(vec![
        Entry::Separator,
        cmd(TargetCmd::ServicesExpandAll, "Expand every host").into(),
        cmd(TargetCmd::ServicesCollapseAll, "Collapse everything").into(),
        Entry::Separator,
        cmd(TargetCmd::ServicesImport, "Import scan…").into(),
        cmd(TargetCmd::ServicesReload, "Reload services").into(),
    ]);
    Menu::new(entries)
}

/// Reason on `Replay ffuf hits` with nothing to replay.
pub const NO_URLS: &str = "no URLs yet";
/// Reason on `Create finding from TLS result` without a TLS scan.
pub const NO_TLS: &str = "no TLS scan yet";
/// Reason on it when the newest scan found nothing weak.
pub const TLS_FINE: &str = "nothing weak found";
/// Reason on `Create finding from SMB result` without an nxc result.
pub const NO_SMB: &str = "no SMB result yet";
/// Reason on it when the SMB results show nothing risky.
pub const SMB_FINE: &str = "nothing risky found";
/// Reason on both when the service's results could not be read.
pub const UNAVAILABLE: &str = "results unavailable";
/// Reason on `Replay ffuf hits` while one runs.
pub const REPLAYING: &str = "replaying…";
/// Reason while the service's results load.
pub const LOADING: &str = "loading…";

/// The S5 (and S7) rows of a service menu: the example request (HTTP services;
/// the live `Send to Recast` binding in the key column), then what its
/// job results offer. A disabled result row explains itself: activating
/// it runs the action, whose toast says what to do next (UX §15.14 #1).
pub fn result_rows(
    service: &Service,
    results: Option<&super::Results>,
    replaying: bool,
) -> Vec<Entry> {
    let http = text::is_http(service);
    let replay = match results {
        _ if replaying => Some(REPLAYING),
        None => Some(LOADING),
        Some(r) if r.error.is_some() => Some(UNAVAILABLE),
        Some(r) if r.urls.is_empty() => Some(NO_URLS),
        Some(_) => None,
    };
    let tls = match results {
        None => Some(LOADING),
        Some(r) if r.error.is_some() => Some(UNAVAILABLE),
        Some(r) if r.tls.is_empty() => Some(NO_TLS),
        Some(r) if r.weak_tls().is_none() => Some(TLS_FINE),
        Some(_) => None,
    };
    let explained = |item: Item, why: Option<&'static str>| match why {
        Some(w) => item.disabled_explained(w),
        None => item,
    };
    // S7: the SMB row only on SMB services (or ones with nxc results).
    let smb = match results {
        None => Some(LOADING),
        Some(r) if r.error.is_some() => Some(UNAVAILABLE),
        Some(r) if r.smb.is_empty() => Some(NO_SMB),
        Some(r) if !r.weak_smb() => Some(SMB_FINE),
        Some(_) => None,
    };
    let smb_row: Option<Entry> =
        (text::is_smb(service) || results.is_some_and(|r| !r.smb.is_empty())).then(|| {
            explained(
                cmd(
                    TargetCmd::ServicesSmbFinding,
                    "Create finding from SMB result",
                ),
                smb,
            )
            .into()
        });
    let mut rows = vec![
        Item::new(Action::SendToRecast)
            .label("Send example request to Recast")
            .enabled_if(http, NOT_HTTP)
            .into(),
        // L7 (S5 fold F1): while a replay runs, the row stops it.
        if replaying {
            cmd(TargetCmd::ServicesStopReplay, "Stop replaying ffuf hits").into()
        } else {
            explained(
                cmd(
                    TargetCmd::ServicesReplayHits,
                    "Replay ffuf hits through hexe…",
                ),
                replay,
            )
            .into()
        },
        explained(
            Item::new(Action::Findings(crate::action::FindingsCmd::CreateFrom))
                .label("Create finding from TLS result"),
            tls,
        )
        .into(),
    ];
    rows.extend(smb_row);
    // Playtest I3: only on a service whose TLS scan read a certificate.
    let has_cert =
        results.is_some_and(|r| r.tls.first().is_some_and(|rec| rec.result.cert.is_some()));
    if has_cert {
        rows.push(
            Submenu::new(
                HOSTS_FILE,
                vec![
                    cmd(TargetCmd::ServicesCopyHostsLine, "Copy hosts-file line").into(),
                    cmd(
                        TargetCmd::ServicesCopyHostsCommand,
                        "Copy command to add it",
                    )
                    .into(),
                ],
            )
            .into(),
        );
    }
    rows
}

/// The submenu of the hosts-file copies (playtest I3).
pub const HOSTS_FILE: &str = "Hosts file";

/// The scope rows of a host or service menu: the Site map's verbs, on
/// every address of the host. `undo`: something to undo.
pub fn scope_rows(undo: bool) -> Vec<Entry> {
    vec![
        cmd(TargetCmd::IncludeHost, "Add host to scope").into(),
        cmd(TargetCmd::ExcludeHost, "Exclude host from scope").into(),
        cmd(TargetCmd::UndoScope, "Undo scope change")
            .enabled_if(undo, "nothing to undo")
            .into(),
    ]
}

/// `Stop <tool> on services` while an action runs on many services
/// (L10); `tool` is escaped and cut by the batch already.
pub fn stop_row(tool: &str) -> Entry {
    cmd(
        TargetCmd::ServicesBatchStop,
        format!("Stop {tool} on services"),
    )
    .into()
}

/// The menu with nothing selected (empty list, or a click on no row);
/// `running`: the tool of the action running on many services (L10), so
/// the menu offers Stop.
pub fn view_menu(any: bool, running: Option<&str>) -> Menu {
    let batch: Entry = match running {
        Some(tool) => stop_row(tool),
        None => cmd(TargetCmd::ServicesBatch, "Run action on matching services…")
            .enabled_if(any, "no hosts")
            .starts_tool()
            .into(),
    };
    Menu::new(vec![
        cmd(TargetCmd::ServicesScan, "Scan with nmap…").into(),
        cmd(TargetCmd::ServicesImport, "Import scan…").into(),
        cmd(TargetCmd::ImportApi, "Import API description…").into(),
        cmd(TargetCmd::ServicesReload, "Reload services").into(),
        Entry::Separator,
        batch,
        Entry::Separator,
        cmd(TargetCmd::ServicesExpandAll, "Expand every host")
            .enabled_if(any, "no hosts")
            .into(),
        cmd(TargetCmd::ServicesCollapseAll, "Collapse everything")
            .enabled_if(any, "no hosts")
            .into(),
    ])
}
