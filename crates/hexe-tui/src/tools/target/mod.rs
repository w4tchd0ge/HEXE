//! Target (G1, B6 UI, S2): the site map, the services from nmap scans and
//! the scope editor, a Target › Site map and Target › Scope plus a
//! Services view. Spec: `docs/ux/target.md`.
//!
//! A one-row strip picks the view (`Site map` | `Services` | `Scope`), as
//! Proxy's does. **Services** ([`services`]) is a host → service tree
//! beside a detail pane, fed by nmap imports into the project's asset
//! store.
//!
//! **Site map** has four panes in reading order: the **Site map** tree
//! (left), **Contents** (the history rows under the selected item, a
//! [`HistoryTable`] narrowed to the item's origin and path), and the
//! read-only **Request** and **Response** of the selected row. The tree is
//! a [`tree::Tree`] over the engine-built `hexe_core::sitemap::SiteMap`,
//! kept current from `HistoryAdded` notices.
//!
//! Keyboard (tree chain `[List, Sitemap, Target]`): `↑↓ j k PgUp PgDn
//! Home End g G` move; `→`/`l` expand (or go to the first child), `←`/`h`
//! collapse (or go to the parent), Enter toggles, `*` expands everything
//! below; `/` opens the filter (Enter keeps, Esc restores, blur keeps),
//! `x` clears filters; `a` adds the item (and what is below it) to scope,
//! `e` excludes it, `u` undoes the last scope change (50 deep, session
//! only); the first enabled include asks once (`interaction.md` §3 rule 8). Contents (`[List, Target]`): list keys, Enter opens the
//! request, `Ctrl+R` / `Alt+I` send the row. Scope (`[List, ScopeRules,
//! Target]`): `a` / `e` add an include / exclude rule, Enter or `F2`
//! edits, Space enables or disables, `Del` removes (asks first).
//!
//! Mouse: click selects; a click on an item's arrow or a double click
//! expands or collapses it; double click on a Contents row opens its
//! request and on a rule edits it; chips and strip labels are buttons;
//! headers sort Contents; the wheel scrolls the hovered pane; right click
//! opens the item, row or rule menu.
//!
//! Scope edits go through [`TargetApi::set_scope`]: they apply at once to
//! intercept, the history's in-scope filter and tools, and are saved to
//! the project. With no enabled include rule everything no exclude rule
//! matches counts as in scope ([`Scope::in_scope_or_everything`], T1);
//! the views say so.
//!
//! Layout (`target.md` §2, T5): below 80 columns, and when stacked
//! message panes would get fewer than 4 rows, panes share a slot as a
//! [deck](crate::tools::deck) whose titles are click targets.

pub mod actions;
mod api;
pub(crate) mod api_form;
mod api_import;
pub mod args;
pub mod batch;
pub(crate) mod card;
mod card_ops;
mod card_render;
pub(crate) mod cert_names;
mod change;
pub mod creds;
pub(crate) mod edit_command;
pub(crate) mod edit_command_render;
pub(crate) mod kinds;
pub(crate) mod nodes;
#[cfg(test)]
mod nodes_tests;
mod origins;
pub(crate) mod page;
pub(crate) mod remove;
pub(crate) mod remove_form;
mod render;
pub mod run;
pub mod scan;
pub(crate) mod scope;
pub mod services;
pub(crate) mod shares;
mod shares_nodes;
mod shares_render;
pub(crate) mod surface;
mod surface_ops;
mod surface_render;
#[cfg(test)]
pub(crate) mod tests;
mod tree;
mod url_actions;

use std::sync::Arc;
use std::time::Instant;

use hexe_core::assets::ImportOutcome;
use hexe_core::scope::{HostMatcher, PathMatcher, Protocol, Scope, ScopeRule};
use hexe_core::sitemap::ScopeView;
use ratatui::layout::{Position, Rect};
use ratatui::Frame;

use self::actions::{ServiceToggle, TargetCmd, TreeToggle};
pub use self::api::TargetApi;
use self::change::{Change, ItemRule, NoRemove};
use self::scope::{
    rule_at, rule_count, rule_text, same_matcher, FormOutcome, PathKind, PathPrompt, RuleForm,
    RuleKind, RulesView,
};
use self::services::{text as svc_text, Services};
use self::tree::Tree;
pub(crate) use self::url_actions::plain_request;
use super::proxy::columns;
use super::proxy::filter::LineInput;
use super::{
    Hint, PaneSet, PaneSpec, RenderCx, Split, ToolCx, ToolId, ToolView, HINT_FILTER, HINT_PIVOT,
    HINT_TO_RECAST,
};
use crate::action::{Action, MouseAt};
use crate::dialog::{Dialog, DialogId, Questions};
use crate::engine::actions::ActionsReply;
use crate::engine::assets::AssetsReply;
use crate::engine::scope_file::FileError;
use crate::engine::{EngineNotice, RequestId};
use crate::hit::{HitMap, HitTarget, LayoutNote};
use crate::keymap::Context;
use crate::menu::{Entry, Item, Menu, MenuTarget};
use crate::toast::ToastLevel;
use crate::tools::recast::input::InputOutcome;
use crate::tools::tab::TabId;
use crate::tools::AppRequest;
use crate::ui::target_text::{fit_target, WRAPPED};

/// The replay confirm's checkbox (L7): carry a same-origin session.
/// The replay confirm's Logger line (gives way to the session line).
const REPLAY_LOGGER: &str = "Responses show in Logger as tool:ffuf";
/// (L7 UX review 2: say what leaves, not how it is picked.)
const REPLAY_SESSION: &str = "Send my session (Cookie/Authorization) with each request";

/// Scope view pane.
const RULES: usize = 0;

/// Services view panes.
const SVC_TREE: usize = 0;
const SVC_DETAIL: usize = 1;

/// Credentials view pane (S6).
const CREDS: usize = 0;

/// Layout-note slots (editors use their pane index).
const SLOT_RULES: usize = 12;
const SLOT_SVC_TREE: usize = 13;
const SLOT_SVC_DETAIL: usize = 14;
const SLOT_CREDS: usize = 15;
/// The URL table's row area (L6).
const SLOT_SVC_URLS: usize = 16;
/// The Services view's whole body (the URL table's wide or narrow form).
const SLOT_SVC_BODY: usize = 17;
/// Layout slot: the Map lens's surface tree rows (U8).
const SLOT_SURF_ROWS: usize = 19;
/// Layout slot: the frame was drawn under the lens shell (U8).
const SLOT_LENS: usize = 20;
/// MAP-SRC: the file browser's listing rows.
const SLOT_SHARE_ROWS: usize = 21;
/// The Map lens's surface panes (U8): the tree, the card slot.
const SURF_TREE: usize = 0;
/// See [`SURF_TREE`].
const SURF_CARD: usize = 1;
/// The card's request preview (U9, `map.md` §7.5; a focus stop while drawn).
const SURF_PREVIEW: usize = 2;
/// The Map's opened exchange: its request pane (U9, G13; hit-target panes
/// past the peek's 3 and 4).
const EX_REQUEST: usize = 5;
/// The Map's opened exchange: its response pane.
const EX_RESPONSE: usize = 6;
/// Layout slot: the card's section lines (U9).
const SLOT_CARD_ROWS: usize = 21;
/// Layout slot: the typed Edit command's fields area (G2).
const SLOT_EDIT_FIELDS: usize = 22;

/// Toast when a host has no address and no validated name to copy.
const NO_COPYABLE_NAME: &str = "No address or verified name to copy";

/// `why` with its first letter upper-cased (a reason used as a toast).
fn sentence(why: &str) -> String {
    let mut c = why.chars();
    match c.next() {
        Some(f) => f.to_uppercase().chain(c).collect(),
        None => String::new(),
    }
}

/// Create finding from SMB result without an nxc result (a whole toast,
/// UX §15.17 #3: the same from `Alt+F`, the row and the palette).
pub const NO_SMB_RESULT: &str = "No SMB result yet · run an nxc action first";
/// Create finding from SMB result when nothing is risky (a whole toast).
pub const SMB_NOTHING_RISKY: &str = "Nothing to record · nxc found nothing risky";

/// The toast when a service's results could not be read (S5).
fn unreadable_results(why: &str) -> String {
    format!(
        "Can't read this service's results · {}",
        columns::fit(&svc_text::esc(why), 30)
    )
}

/// `about 40 s` / `about 2 min`: how long `n` paced requests take.
fn replay_estimate(n: usize, interval: std::time::Duration) -> String {
    let secs = interval
        .as_millis()
        .saturating_mul(u128::try_from(n).unwrap_or(u128::MAX))
        / 1000;
    if secs < 60 {
        format!("about {} s", secs.max(1))
    } else {
        format!("about {} min", (secs + 30) / 60)
    }
}

/// `9 500`: thousands grouped with a space.
fn thousands(n: usize) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(' ');
        }
        out.push(c);
    }
    out
}

/// Reason on rule entries with no rule selected.
const NO_RULE: &str = "no rule selected";

const SCOPE_PANES: &[PaneSpec] = &[PaneSpec {
    title: "Scope",
    context: Context::List,
    // CQ-4: one true story. With no rule the proxy side reads the scope
    // as "everything" (`Scope::in_scope_or_everything`) and Recast sends a
    // cast or a group to any host without a scope question, while whatever
    // sends on its own reads it strictly: Ritual, Quick Cast and tool runs
    // ask first, Scanner checks and the Apprentice are refused.
    empty: &[
        "No scope rules",
        "The proxy, intercept, filters and Recast take every host",
        "Ritual, Quick Cast and tools ask before each run",
        "Scanner checks and the Apprentice need an include rule",
        "{target.rule.add_include} adds one · or use Add to scope in Site map",
    ],
    hints: RULE_HINTS,
}];

const SERVICES_PANES: &[PaneSpec] = &[
    PaneSpec {
        title: "Services",
        context: Context::List,
        empty: &[
            // The `Scan with nmap` / `Import scan…` lines are the two
            // buttons below now (L9), so they are not repeated here (L1/L4).
            "No scanned hosts yet",
            "Hosts, ports and banners appear here",
            "nmap -sV -oX scan.xml <targets>",
        ],
        hints: SERVICE_HINTS,
    },
    PaneSpec {
        title: "Details",
        context: Context::List,
        empty: &["Nothing selected", "Hosts and services show here"],
        hints: SERVICE_HINTS,
    },
];

const CREDS_PANES: &[PaneSpec] = &[PaneSpec {
    title: "Credentials",
    context: Context::List,
    empty: &[
        "No credentials yet",
        "{target.creds.add} adds one · secrets go to the OS keychain",
        "Service actions that log in pick one when they run",
    ],
    hints: CREDS_HINTS,
}];

/// The Map lens's surface panes (U8, `map.md` §4, §5).
const SURFACE_PANES: &[PaneSpec] = &[
    PaneSpec {
        title: "Map",
        context: Context::MapTree,
        empty: &["No hosts yet", "Browse through {proxy.listener}"],
        hints: SURFACE_TREE_HINTS,
    },
    PaneSpec {
        title: "Card",
        context: Context::MapCard,
        empty: &["Nothing selected"],
        hints: SURFACE_CARD_HINTS,
    },
    PaneSpec {
        title: "Preview",
        context: Context::MapCard,
        empty: &["No request here"],
        hints: SURFACE_PREVIEW_HINTS,
    },
];

/// The surface tree's hints (`map.md` §5): preview, include, exclude, run,
/// traffic, pivot, filter. The pane's verbs `include` and `run` outrank
/// `^G go to · F8 mode` (L12, U8 review).
/// MAP-E2 follow-up (QA-3084): the hosts page's hints while it has the keys.
const PAGE_HINTS: &[Hint] = &[
    Hint::new(Action::Confirm, "its rows"),
    Hint::new(Action::Target(TargetCmd::Include), "include").lead(),
    Hint::new(Action::Target(TargetCmd::Exclude), "exclude"),
    Hint::new(Action::Target(TargetCmd::RunAction), "run").lead(),
    HINT_FILTER,
];

/// MAP-SRC: the file browser's hints.
const SHARE_HINTS: &[Hint] = &[
    Hint::new(Action::Confirm, "open"),
    Hint::new(Action::Target(TargetCmd::Collapse), "up"),
    Hint::new(
        Action::Target(TargetCmd::Share(actions::ShareCmd::Relist)),
        "re-list",
    )
    .lead(),
    Hint::new(
        Action::Target(TargetCmd::Share(actions::ShareCmd::Download)),
        "download",
    ),
    Hint::new(Action::Search, "find").lead(),
    Hint::new(Action::Cancel, "back"),
];

const SURFACE_TREE_HINTS: &[Hint] = &[
    Hint::new(Action::Confirm, "open"),
    Hint::new(Action::Target(TargetCmd::Include), "include").lead(),
    Hint::new(Action::Target(TargetCmd::Exclude), "exclude"),
    Hint::new(Action::Target(TargetCmd::RunAction), "run").lead(),
    Hint::new(Action::Target(TargetCmd::MapShowInTraffic), "traffic"),
    HINT_PIVOT,
    HINT_FILTER,
];

/// The surface tree's hints under 100 cells (mock 11: `Enter preview · v
/// peek · a include · r run`). The peek is the only way to read the
/// previews there, so `v peek` is kept (it outlasts `^P palette`, L12); the
/// pane's verbs outrank `^G go to · F8 mode`.
const SURFACE_NARROW_HINTS: &[Hint] = &[
    Hint::new(Action::Confirm, "open"),
    Hint::new(Action::Target(TargetCmd::MapPeek), "peek").kept(),
    Hint::new(Action::Target(TargetCmd::Include), "include").lead(),
    Hint::new(Action::Target(TargetCmd::RunAction), "run").lead(),
    Hint::new(Action::Target(TargetCmd::Exclude), "exclude"),
    Hint::new(Action::Target(TargetCmd::MapShowInTraffic), "traffic"),
    HINT_PIVOT,
    HINT_FILTER,
];

/// [`SURFACE_TREE_HINTS`] on a service whose results can make a finding
/// (ST0.d, QA-2776: `M-f finding` after `r run`).
const SURFACE_TREE_FINDING_HINTS: &[Hint] = &[
    Hint::new(Action::Confirm, "open"),
    Hint::new(Action::Target(TargetCmd::Include), "include").lead(),
    Hint::new(Action::Target(TargetCmd::Exclude), "exclude"),
    Hint::new(Action::Target(TargetCmd::RunAction), "run").lead(),
    HINT_FINDING.lead(),
    Hint::new(Action::Target(TargetCmd::MapShowInTraffic), "traffic"),
    HINT_PIVOT,
    HINT_FILTER,
];

/// [`SURFACE_NARROW_HINTS`] on a service whose results can make a finding
/// (ST0.d).
const SURFACE_NARROW_FINDING_HINTS: &[Hint] = &[
    Hint::new(Action::Confirm, "open"),
    Hint::new(Action::Target(TargetCmd::MapPeek), "peek").kept(),
    Hint::new(Action::Target(TargetCmd::RunAction), "run").lead(),
    HINT_FINDING.lead(),
    Hint::new(Action::Target(TargetCmd::Include), "include").lead(),
    Hint::new(Action::Target(TargetCmd::Exclude), "exclude"),
    Hint::new(Action::Target(TargetCmd::MapShowInTraffic), "traffic"),
    HINT_PIVOT,
    HINT_FILTER,
];

/// [`SURFACE_PEEK_HINTS`] on a service whose results can make a finding
/// (ST0.d).
const SURFACE_PEEK_FINDING_HINTS: &[Hint] = &[
    Hint::new(Action::Target(TargetCmd::MapPeek), "close peek").kept(),
    Hint::new(Action::Target(TargetCmd::RunAction), "run").lead(),
    HINT_FINDING.lead(),
    Hint::new(Action::Confirm, "open"),
];

/// The tree's hints while an action runs on many services (ST0.d,
/// QA-2776; L10 UX §15.32 #1): `stop batch` leads.
const SURFACE_BATCH_HINTS: &[Hint] = &[
    Hint::new(Action::Target(TargetCmd::ServicesBatchStop), "stop batch"),
    Hint::new(Action::Confirm, "open"),
    Hint::new(Action::Target(TargetCmd::Include), "include").lead(),
    Hint::new(Action::Target(TargetCmd::RunAction), "run").lead(),
    Hint::new(Action::Target(TargetCmd::Exclude), "exclude"),
    Hint::new(Action::Target(TargetCmd::MapShowInTraffic), "traffic"),
    HINT_PIVOT,
    HINT_FILTER,
];

/// [`SURFACE_BATCH_HINTS`] under 100 cells (`v peek` kept, as the tree's).
const SURFACE_BATCH_NARROW_HINTS: &[Hint] = &[
    Hint::new(Action::Target(TargetCmd::ServicesBatchStop), "stop batch"),
    Hint::new(Action::Confirm, "open"),
    Hint::new(Action::Target(TargetCmd::MapPeek), "peek").kept(),
    Hint::new(Action::Target(TargetCmd::Include), "include").lead(),
    Hint::new(Action::Target(TargetCmd::RunAction), "run").lead(),
    Hint::new(Action::Target(TargetCmd::Exclude), "exclude"),
    HINT_FILTER,
];

/// [`SURFACE_BATCH_HINTS`] while the peek is open (`v close peek` kept).
const SURFACE_BATCH_PEEK_HINTS: &[Hint] = &[
    Hint::new(Action::Target(TargetCmd::ServicesBatchStop), "stop batch"),
    Hint::new(Action::Target(TargetCmd::MapPeek), "close peek").kept(),
    Hint::new(Action::Target(TargetCmd::RunAction), "run").lead(),
    Hint::new(Action::Confirm, "open"),
];

/// The surface tree's hints while its peek is open (`v close peek` kept,
/// then `r run`, mock 12).
const SURFACE_PEEK_HINTS: &[Hint] = &[
    Hint::new(Action::Target(TargetCmd::MapPeek), "close peek").kept(),
    Hint::new(Action::Target(TargetCmd::RunAction), "run").lead(),
    Hint::new(Action::Confirm, "open"),
];

/// The surface tree's hints on a path row with requests (UA2, MAP-05): the
/// pivots to a ready request lead (`^R recast · t traffic · . pivot`),
/// before the scope keys.
const SURFACE_PATH_HINTS: &[Hint] = &[
    Hint::new(Action::Confirm, "open"),
    Hint::new(Action::SendToRecast, "recast").lead(),
    Hint::new(Action::Target(TargetCmd::MapShowInTraffic), "traffic").lead(),
    HINT_PIVOT.lead(),
    Hint::new(Action::Target(TargetCmd::Include), "include"),
    Hint::new(Action::Target(TargetCmd::Exclude), "exclude"),
    Hint::new(Action::Target(TargetCmd::RunAction), "run"),
    HINT_FILTER,
];

/// [`SURFACE_PATH_HINTS`] on a path with nothing to run on.
const SURFACE_PATH_HINTS_NO_RUN: &[Hint] = &[
    Hint::new(Action::Confirm, "open"),
    Hint::new(Action::SendToRecast, "recast").lead(),
    Hint::new(Action::Target(TargetCmd::MapShowInTraffic), "traffic").lead(),
    HINT_PIVOT.lead(),
    Hint::new(Action::Target(TargetCmd::Include), "include"),
    Hint::new(Action::Target(TargetCmd::Exclude), "exclude"),
    HINT_FILTER,
];

/// [`SURFACE_PATH_HINTS`] under 100 cells: the three pivots are kept so
/// they hold their room at 80 cells (UA2 UX: `v peek`, `^P palette` and
/// `Space menu` give way first; the peek stays on `v` and in the menu).
const SURFACE_PATH_NARROW_HINTS: &[Hint] = &[
    Hint::new(Action::Confirm, "open"),
    Hint::new(Action::SendToRecast, "recast").kept(),
    Hint::new(Action::Target(TargetCmd::MapShowInTraffic), "traffic").kept(),
    HINT_PIVOT.kept(),
    Hint::new(Action::Target(TargetCmd::MapPeek), "peek"),
    Hint::new(Action::Target(TargetCmd::Include), "include"),
    Hint::new(Action::Target(TargetCmd::RunAction), "run"),
    Hint::new(Action::Target(TargetCmd::Exclude), "exclude"),
    HINT_FILTER,
];

/// [`SURFACE_PATH_NARROW_HINTS`] on a path with nothing to run on.
const SURFACE_PATH_NARROW_HINTS_NO_RUN: &[Hint] = &[
    Hint::new(Action::Confirm, "open"),
    Hint::new(Action::SendToRecast, "recast").kept(),
    Hint::new(Action::Target(TargetCmd::MapShowInTraffic), "traffic").kept(),
    HINT_PIVOT.kept(),
    Hint::new(Action::Target(TargetCmd::MapPeek), "peek"),
    Hint::new(Action::Target(TargetCmd::Include), "include"),
    Hint::new(Action::Target(TargetCmd::Exclude), "exclude"),
    HINT_FILTER,
];

/// [`SURFACE_TREE_HINTS`] on a row with nothing to run on (QA-2226).
const SURFACE_TREE_HINTS_NO_RUN: &[Hint] = &[
    Hint::new(Action::Confirm, "open"),
    Hint::new(Action::Target(TargetCmd::Include), "include").lead(),
    Hint::new(Action::Target(TargetCmd::Exclude), "exclude"),
    Hint::new(Action::Target(TargetCmd::MapShowInTraffic), "traffic"),
    HINT_PIVOT,
    HINT_FILTER,
];

/// [`SURFACE_NARROW_HINTS`] on a row with nothing to run on (QA-2226).
const SURFACE_NARROW_HINTS_NO_RUN: &[Hint] = &[
    Hint::new(Action::Confirm, "open"),
    Hint::new(Action::Target(TargetCmd::MapPeek), "peek").kept(),
    Hint::new(Action::Target(TargetCmd::Include), "include").lead(),
    Hint::new(Action::Target(TargetCmd::Exclude), "exclude"),
    Hint::new(Action::Target(TargetCmd::MapShowInTraffic), "traffic"),
    HINT_PIVOT,
    HINT_FILTER,
];

/// [`SURFACE_PEEK_HINTS`] on a row with nothing to run on (QA-2226).
const SURFACE_PEEK_HINTS_NO_RUN: &[Hint] = &[
    Hint::new(Action::Target(TargetCmd::MapPeek), "close peek").kept(),
    Hint::new(Action::Confirm, "open"),
];

/// The card's hints on a node, request or finding row (`map.md` §5 says
/// `open or run`; the verb follows the selected row, U9 fix round: `Enter
/// open · Esc back · t traffic · . pivot`; `Esc back` kept).
pub(super) const SURFACE_CARD_HINTS: &[Hint] = &[
    Hint::new(Action::Confirm, "open"),
    Hint::new(Action::Cancel, "back").kept(),
    Hint::new(Action::Target(TargetCmd::MapShowInTraffic), "traffic"),
    HINT_PIVOT,
];

/// The card's hints on a row whose `Enter` runs it (a Next row).
pub(super) const SURFACE_CARD_RUN_HINTS: &[Hint] = &[
    Hint::new(Action::Confirm, "run"),
    Hint::new(Action::Cancel, "back").kept(),
    Hint::new(Action::Target(TargetCmd::MapShowInTraffic), "traffic"),
    HINT_PIVOT,
];

/// The card's hints on a disabled row (`Enter` says why).
pub(super) const SURFACE_CARD_WHY_HINTS: &[Hint] = &[
    Hint::new(Action::Confirm, "why"),
    Hint::new(Action::Cancel, "back").kept(),
    Hint::new(Action::Target(TargetCmd::MapShowInTraffic), "traffic"),
    HINT_PIVOT,
];

/// The card's hints on a row with masked values (QA-2253; `reveal` shows
/// once `map.reveal_value` has a chord).
pub(super) const SURFACE_CARD_MASKED_HINTS: &[Hint] = &[
    Hint::new(Action::Confirm, "open"),
    Hint::new(Action::Target(TargetCmd::MapRevealValue), "reveal").lead(),
    Hint::new(Action::Cancel, "back").kept(),
    Hint::new(Action::Target(TargetCmd::MapShowInTraffic), "traffic"),
    HINT_PIVOT,
];

/// The card's hints while its error state shows (`Enter` tries again).
pub(super) const SURFACE_CARD_RETRY_HINTS: &[Hint] = &[
    Hint::new(Action::Confirm, "retry"),
    Hint::new(Action::Cancel, "back").kept(),
];

/// The card preview's hints (§5: `Enter open exchange · Esc back · raw`).
const SURFACE_PREVIEW_HINTS: &[Hint] = &[
    Hint::new(Action::Confirm, "open exchange"),
    Hint::new(Action::Cancel, "back").kept(),
    Hint::new(Action::View(crate::action::ViewCmd::Raw), "raw"),
];

/// The Map's opened exchange (`Esc back` kept).
const SURFACE_EXCHANGE_HINTS: &[Hint] = &[
    Hint::new(Action::Cancel, "back").kept(),
    HINT_TO_RECAST,
    Hint::new(Action::SendToRitual, "ritual"),
];

const CREDS_HINTS: &[Hint] = &[
    Hint::new(Action::Target(TargetCmd::CredAdd), "add"),
    Hint::new(Action::Target(TargetCmd::CredEdit), "edit"),
    Hint::new(Action::Target(TargetCmd::CredTest), "test"),
    Hint::new(Action::Target(TargetCmd::CredDelete), "delete"),
];

const NO_CRED_HINTS: &[Hint] = &[Hint::new(Action::Target(TargetCmd::CredAdd), "add")];

/// While the keychain is unavailable: no `add`, `check again` first.
const UNAVAILABLE_HINTS: &[Hint] = &[
    Hint::new(Action::Target(TargetCmd::CredRecheck), "check again"),
    Hint::new(Action::Target(TargetCmd::CredEdit), "edit"),
    Hint::new(Action::Target(TargetCmd::CredDelete), "delete"),
];

/// Unavailable, nothing selected.
const UNAVAILABLE_NO_CRED_HINTS: &[Hint] = &[Hint::new(
    Action::Target(TargetCmd::CredRecheck),
    "check again",
)];

/// Reason on Add / Test unlock while the keychain is unavailable.
const NO_KEYCHAIN: &str = "keychain unavailable";

/// Reason on credential entries with nothing selected.
const NO_CRED: &str = "no credential selected";

const HINT_IMPORT_SCAN: Hint = Hint::new(Action::Target(TargetCmd::ServicesImport), "import");

/// `n scan`: Scan with nmap (L9).
const HINT_SCAN: Hint = Hint::new(Action::Target(TargetCmd::ServicesScan), "scan");

const SERVICE_HINTS: &[Hint] = &[HINT_FILTER, HINT_IMPORT_SCAN];

/// While an action runs on many services (L10 UX §15.32 #1): Stop leads.
const BATCH_HINTS: &[Hint] = &[
    Hint::new(Action::Target(TargetCmd::ServicesBatchStop), "stop batch"),
    HINT_FILTER,
    HINT_IMPORT_SCAN,
];

/// No host yet: the two ways to get some (L9).
const EMPTY_SERVICE_HINTS: &[Hint] = &[HINT_SCAN, HINT_IMPORT_SCAN];

/// `M-f finding`: the selected service's results can make a finding
/// (UX §15.17 #10, TLS and SMB alike).
const HINT_FINDING: Hint = Hint::new(
    Action::Findings(crate::action::FindingsCmd::CreateFrom),
    "finding",
);

/// `r run`: open the Run ▸ menu on the selected service (L12).
const HINT_RUN: Hint = Hint::new(Action::Target(TargetCmd::RunAction), "run");

/// A plain service is selected (no finding, not HTTP): `r` runs on it.
const SERVICE_RUN_HINTS: &[Hint] = &[HINT_FILTER, HINT_PIVOT, HINT_RUN, HINT_IMPORT_SCAN];

/// A service whose results can make a finding.
const SERVICE_FINDING_HINTS: &[Hint] = &[
    HINT_FILTER,
    HINT_PIVOT,
    HINT_RUN,
    HINT_FINDING,
    HINT_IMPORT_SCAN,
];

/// While an HTTP service is selected.
const HTTP_SERVICE_HINTS: &[Hint] = &[
    HINT_FILTER,
    HINT_PIVOT,
    HINT_RUN,
    Hint::new(Action::Target(TargetCmd::ServicesShowInSiteMap), "site map"),
    // S5: the example request (UX §15.14 #3), before import so it stays
    // in the 80×24 bar (§15.15 F11).
    Hint::new(Action::SendToRecast, "recast"),
    HINT_IMPORT_SCAN,
];

/// An HTTP service whose results can make a finding.
const HTTP_SERVICE_FINDING_HINTS: &[Hint] = &[
    HINT_FILTER,
    HINT_PIVOT,
    HINT_RUN,
    Hint::new(Action::Target(TargetCmd::ServicesShowInSiteMap), "site map"),
    Hint::new(Action::SendToRecast, "recast"),
    HINT_FINDING,
    HINT_IMPORT_SCAN,
];

/// `u undo`, offered while the undo stack is not empty.
const HINT_UNDO: Hint = Hint::new(Action::Target(TargetCmd::UndoScope), "undo");

const RULE_HINTS: &[Hint] = &[
    Hint::new(Action::Target(TargetCmd::RuleAddInclude), "include"),
    Hint::new(Action::Target(TargetCmd::RuleAddExclude), "exclude"),
    Hint::new(Action::Target(TargetCmd::RuleToggle), "toggle"),
    Hint::new(Action::Target(TargetCmd::RuleRemove), "remove"),
];

const RULE_UNDO_HINTS: &[Hint] = &[
    Hint::new(Action::Target(TargetCmd::RuleAddInclude), "include"),
    Hint::new(Action::Target(TargetCmd::RuleAddExclude), "exclude"),
    Hint::new(Action::Target(TargetCmd::RuleToggle), "toggle"),
    Hint::new(Action::Target(TargetCmd::RuleRemove), "remove"),
    HINT_UNDO,
];

const NO_RULE_HINTS: &[Hint] = &[
    Hint::new(Action::Target(TargetCmd::RuleAddInclude), "include"),
    Hint::new(Action::Target(TargetCmd::RuleAddExclude), "exclude"),
];

const NO_RULE_UNDO_HINTS: &[Hint] = &[
    Hint::new(Action::Target(TargetCmd::RuleAddInclude), "include"),
    Hint::new(Action::Target(TargetCmd::RuleAddExclude), "exclude"),
    HINT_UNDO,
];

/// Most scope changes Undo scope change can take back (session only).
pub const UNDO_DEPTH: usize = 50;

/// Longest `{what}` in the add and exclude toasts (§5.2: 44 cells with
/// the glyph and the undo suffix).
const WHAT_ADDED: u16 = 20;
/// Longest `{what}` in the "already" toasts.
const WHAT_ALREADY: u16 = 23;

const FIELD_HINTS: &[Hint] = &[Hint::new(Action::Cancel, "cancel")];

/// While the discovered-URL table has the keys (L6).
const URL_HINTS: &[Hint] = &[
    HINT_TO_RECAST,
    // UA2 fix round: the way back outranks the filter, so it stays at 80.
    Hint::new(Action::Cancel, "back").kept(),
    HINT_FILTER,
    Hint::new(Action::Target(TargetCmd::UrlsGroup), "group"),
    Hint::new(Action::Target(TargetCmd::UrlsSort), "sort"),
    Hint::new(Action::Target(TargetCmd::UrlsMark), "mark"),
];

/// Which Target view the strip shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum View {
    /// The site map.
    SiteMap,
    /// Hosts and services from nmap imports (S2).
    Services,
    /// The scope rules.
    Scope,
    /// The project's stored credentials (S6).
    Credentials,
    /// The entity-graph view (M9b): a focused node and its typed neighbours.
    Graph,
}

/// A Target-drawn modal; traps every action while open.
#[derive(Debug)]
enum Modal {
    /// Add or edit a rule.
    Rule(Box<RuleForm>),
    /// Import or export path.
    Path(Box<PathPrompt>),
    /// Add or edit a credential (S6).
    Cred(Box<creds::CredForm>),
    /// Edit a run's arguments (L5 "Edit command…").
    Args(Box<args::ArgsEditor>),
    /// Edit a run's command with typed fields (playtest G2).
    Edit(Box<edit_command::EditCommand>),
    /// Scan with nmap (L9).
    Scan(Box<scan::ScanForm>),
    /// "Add which origins as services?" (L8, more than one origin).
    Origins(Box<origins::OriginAsk>),
    /// "Remove…" on the Map (playtest J2).
    Remove(Box<remove_form::RemoveForm>),
    /// Where an API description's operations go (OPENAPI).
    Api(Box<api_form::ApiForm>),
}

/// What a confirmation dialog is about.
#[derive(Debug, Clone, PartialEq)]
enum Pending {
    /// Replay this service's ffuf hits through hexe (S5), or only the URLs
    /// with these ids (L6 "Replay selected…").
    Replay(hexe_core::assets::ServiceId, Option<Vec<i64>>),
    /// Remove these rules.
    Remove(Vec<(RuleKind, ScopeRule)>),
    /// Add the selected item (or its host, `host_only`) as the first
    /// enabled include rule (T2).
    StartScope {
        /// Add host to scope rather than Add to scope.
        host_only: bool,
    },
    /// Add this host (named elsewhere: HEXE's browser's refused list) as the
    /// first enabled include rule.
    StartScopeHost(String),
    /// HEXE's browser asks to add this host (and its subdomains): the
    /// answer goes back on the ask's `decided` (BX4).
    FromBrowser(Box<crate::engine::bridge::ScopeAsk>),
    /// Add a Services host's addresses as the first enabled include rules
    /// (with its tool name as chosen).
    StartHostScope(hexe_core::assets::HostId, NameChoice),
    /// `Also put <name> in scope?` for this host (L3/L5 review M1).
    HostName(hexe_core::assets::HostId),
    /// Delete this credential (S6).
    DeleteCred(hexe_core::creds::CredentialId),
    /// `N URLs on <origin> match no service`: Add as service / Skip (L8).
    Origin,
    /// `Already imported · ffuf.json`: Import again (L8 UX review 4).
    ImportAgain(String),
    /// Remove this from the Map (playtest J1).
    MapRemove(Box<remove::RemovePlan>),
    /// The hosts-file preview (QA-2914): `Copy` copies this line, the
    /// one the dialog listed, or (`command`) the command that adds it.
    HostsCopy {
        /// The line as shown.
        line: Box<hexe_core::assets::hosts_line::HostsLine>,
        /// The command, not the bare line.
        command: bool,
    },
}

/// The include rules for a host HEXE's browser names (G2, D9): `Exact`,
/// plus `*.host` with `subdomains` (a wildcard alone leaves the apex out).
fn browser_rules(
    host: &str,
    subdomains: bool,
) -> Result<Vec<ScopeRule>, hexe_core::scope::ScopeError> {
    let mut rules = vec![ScopeRule {
        host: HostMatcher::literal(host)?,
        ..ScopeRule::default()
    }];
    if subdomains {
        rules.push(ScopeRule {
            host: format!("*.{host}").parse()?,
            ..ScopeRule::default()
        });
    }
    Ok(rules)
}

/// How a browser's ask names what it adds: `shop.example`, or
/// `shop.example and its subdomains` (the host cleaned for display).
fn browser_what(host: &str, subdomains: bool) -> String {
    let host = columns::clean(host);
    if subdomains {
        format!("{host} and its subdomains")
    } else {
        host
    }
}

/// [`browser_what`] for the dialog, at most `max` cells: the host is cut,
/// never the fixed words, and the cut keeps its tail labels (the domain
/// that owns it), so `target-corp.com.qqqq….attacker.net` still reads as
/// attacker.net and `and its subdomains` always shows (BX4 review).
fn browser_what_fit(host: &str, subdomains: bool, max: usize) -> String {
    const SUFFIX: &str = " and its subdomains";
    let host = columns::clean(host);
    let room = if subdomains {
        max.saturating_sub(SUFFIX.len())
    } else {
        max
    };
    let chars: Vec<char> = host.chars().collect();
    let host = if chars.len() <= room || room < 12 {
        host
    } else {
        // A short head, then as much of the tail as fits.
        let head = 6;
        let tail = room - head - 1;
        let h: String = chars[..head].iter().collect();
        let t: String = chars[chars.len() - tail..].iter().collect();
        format!("{h}…{t}")
    };
    if subdomains {
        format!("{host}{SUFFIX}")
    } else {
        host
    }
}

/// Most cells of the name in `Also put <name> in scope?`: the title is one
/// row of a 58-cell dialog.
const PTR_TITLE_CELLS: u16 = 35;

/// What `a` does with a host's PTR or certificate tool name (M1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum NameChoice {
    /// Ask `Also put <name> in scope?`.
    Ask,
    /// Add the name with the addresses.
    Both,
    /// Add the addresses only.
    AddressOnly,
}

/// The Target tool.
#[derive(Debug)]
pub struct Target {
    view: View,
    /// MAP-SRC: the file browser of a listed share, while it stands in
    /// the rows' and the card's place.
    browser: Option<Box<shares::Browser>>,
    scope_panes: PaneSet,
    services_panes: PaneSet,
    creds_panes: PaneSet,
    /// The Map lens's surface panes (U8): tree, card.
    surface_panes: PaneSet,
    /// The Map lens's surface tree (U8): under the lens shell it stands in
    /// for Site map, Services and Graph.
    surface: surface::Surface,
    /// The Map lens's node card (U9).
    card: card::CardState,
    /// The Map's tree │ card split (percent of the columns; `None` keeps the
    /// width level's default, L3), persisted in `[layout.target]`.
    surface_pct: Option<u16>,
    /// An engine was at hand once: the Map's rows are built off the UI
    /// thread from then on (QA-2201).
    engine_seen: bool,
    /// The last frame showed a card still to be asked for (it went stale
    /// while hidden: the rows build before the Map is first drawn): the
    /// next tick asks (ST0.c).
    card_kick: bool,
    /// The node the last kick was for: one kick per node, so a card that
    /// cannot be asked for (no engine, a refused read) does not keep a
    /// tick due every frame.
    card_kicked: Option<hexe_core::graph::view::EntityRef>,
    /// A frame has drawn this tab (sticky). Until then live traffic does
    /// not rebuild the Map's rows: each build shares the site map, and a
    /// hidden Map rebuilt on every row kept the rows arriving out of it
    /// (ST0.c; the old `lens` flag held the same until the first draw).
    drawn: bool,
    /// A pivot's node waiting for the Map's tree to be built (UA2, MENU-01):
    /// selected once the rows land; `true` also opens its Run ▸.
    pending_node: Option<surface_ops::PendingNode>,
    /// The data under the Map changed since the last rows were asked for
    /// (QA-EG2-2): the next build sent carries it.
    rows_changed: bool,
    /// A build sent after a data change has not landed yet: its landing
    /// asks the card again (QA-EG2-2). A fold, a filter or a reveal alone
    /// rebuilds the same data and leaves the card and its cache alone.
    reask_on_land: bool,
    /// A pivot placed a node since the last frame: the `Run ▸` the `→ run a
    /// tool on …` pivot asks for right after opens the Run list (UA2).
    just_placed: bool,
    /// A pivot's host or service was not on the Map (UA2 review): the
    /// `Run ▸` the `→ run a tool on …` pivot asks for right after must not
    /// open on whatever row is selected instead. Cleared by that Run or the
    /// next frame.
    pivot_missed: bool,
    /// BX3: the host HEXE's browser asked the Map to show, until it is
    /// placed or found missing (a miss toasts `… not mapped yet`).
    pub(super) from_browser: Option<String>,
    /// The terminal's width level, as the app last drew it.
    level: crate::shell::levels::Level,
    /// The service whose `Run ▸` rows the last menu showed (QA-2206): a
    /// row's `RunEntry(n)` is an index into that service's rows, so under
    /// the Map lens it fires only while the selection is still that
    /// service (the tree may rebuild under an open menu).
    run_menu_for: Option<(hexe_core::assets::HostId, hexe_core::assets::ServiceId)>,
    /// A hosts-file copy waiting for a service's results (playtest I3:
    /// the Map lens reads them only when asked, so the first use asks
    /// and finishes when they land).
    hosts_pending: Option<cert_names::HostsPending>,
    /// A Map removal the engine is working on, and what it names
    /// (playtest J1).
    removing: Option<(RequestId, String)>,
    /// OPENAPI: the response being read, and the import being filed.
    api_import: api_import::Asked,
    /// A restore of the last removal in flight.
    restoring: Option<RequestId>,
    /// The stored removals asked for (their list opens on the answer).
    listing_removals: Option<RequestId>,
    /// A lift of stored removals in flight.
    lifting: Option<RequestId>,
    /// A removal of this session can still be restored.
    can_restore: bool,
    /// The Credentials view (S6).
    creds: creds::CredsView,
    tree: Tree,
    /// The Services view (S2).
    services: Services,
    /// The selected service's `Run ▸` rows and runs in flight (S3).
    run: run::RunRows,
    /// nmap scans being set up and in flight (L9).
    scans: scan::Scans,
    /// One action on many services: set up and running (L10).
    batch: batch::Batches,
    /// The `[wordlists]` entry the open wordlist prompt is for, and
    /// whether it replaces an unusable one (L3 `Choose file…`).
    wordlist_for: Option<(String, bool)>,
    /// The site map filter field, while open.
    filter: Option<LineInput>,
    /// The filter text when the field opened (Esc restores it).
    filter_before: String,
    rules: RulesView,
    modal: Option<Modal>,
    /// Remove and start-scope confirmations not answered yet, by dialog id.
    pending: Questions<Pending>,
    /// Where the scope is saved (shown under the rules).
    scope_path: Option<String>,
    /// The project folder is known to be gone (CQ-1): the scope header
    /// says so instead of `Saved to …`.
    project_gone: bool,
    /// Scopes before each Target scope change, latest last (at most
    /// [`UNDO_DEPTH`]).
    undo: Vec<Scope>,
    /// Row areas of the last frame (keyboard menus open there).
    tree_area: Option<Rect>,
    rules_area: Option<Rect>,
    services_area: Option<Rect>,
    creds_area: Option<Rect>,
    /// `[target] url_template` (L7): ticks "Replay with session".
    url_template: hexe_core::recast::template::TemplateMode,
    /// Row area of the URL table (L6).
    urls_area: Option<Rect>,
    /// `Import scan…` asking about ffuf origins that match no service
    /// (L8), one dialog at a time.
    origins: Option<origins::OriginAsk>,
    /// The path of the import in flight that may ask about origins (L8),
    /// and whether it imports an ffuf report again.
    origins_path: Option<(String, bool)>,
    /// The controls the last frame drew (ST5: listed by the next frame's
    /// and the dispatcher's tree, `nodes`).
    controls: Vec<Action>,
    /// The Map's hosts page on the left bar (MAP-E2).
    pub(crate) page: page::Page,
}

impl Default for Target {
    fn default() -> Self {
        Self {
            view: View::SiteMap,
            scope_panes: PaneSet::new(SCOPE_PANES, Split::Rows(&[100])),
            services_panes: PaneSet::new(SERVICES_PANES, Split::Cols(&[55, 45])),
            creds_panes: PaneSet::new(CREDS_PANES, Split::Rows(&[100])),
            surface_panes: PaneSet::new(SURFACE_PANES, Split::Cols(&[50, 50])),
            surface: surface::Surface::default(),
            card: card::CardState::default(),
            surface_pct: None,
            engine_seen: false,
            card_kick: false,
            card_kicked: None,
            drawn: false,
            pending_node: None,
            rows_changed: false,
            reask_on_land: false,
            just_placed: false,
            pivot_missed: false,
            from_browser: None,
            level: crate::shell::levels::Level::default(),
            run_menu_for: None,
            hosts_pending: None,
            removing: None,
            api_import: Default::default(),
            restoring: None,
            listing_removals: None,
            lifting: None,
            can_restore: false,
            creds: creds::CredsView::default(),
            tree: Tree::default(),
            services: Services::default(),
            run: run::RunRows::default(),
            scans: scan::Scans::default(),
            batch: batch::Batches::default(),
            wordlist_for: None,
            filter: None,
            filter_before: String::new(),
            rules: RulesView::default(),
            modal: None,
            pending: Questions::default(),
            scope_path: None,
            project_gone: false,
            undo: Vec::new(),
            tree_area: None,
            rules_area: None,
            services_area: None,
            creds_area: None,
            url_template: hexe_core::recast::template::TemplateMode::default(),
            urls_area: None,
            origins: None,
            origins_path: None,
            controls: Vec::new(),
            page: page::Page::default(),
            browser: None,
        }
    }
}

/// The best entity-graph node name for a Services host (M9b): its first
/// hostname, else its first address. Must match what history rows store as
/// `host` so the graph derivation finds request edges.
fn graph_host_name(host: &hexe_core::assets::Host) -> String {
    host.hostnames
        .first()
        .map(|h| h.name.clone())
        .or_else(|| host.addresses.first().map(ToString::to_string))
        .unwrap_or_default()
}

/// An import's toast (L8) through `ToastFit`: the first of `texts` that
/// fits, with the key that shows Services when not on Target.
fn import_toast(texts: Vec<String>, level: ToastLevel) -> AppRequest {
    AppRequest::ToastFit {
        texts,
        level,
        action: Box::new(Action::Target(TargetCmd::ShowServices)),
        verb: "shows them",
        quiet_on: Some(ToolId::Target),
        background: false,
    }
}

/// The engine as the Target API, if attached.
fn api_of(cx: &ToolCx) -> Option<crate::engine::EngineHandle> {
    cx.engine().cloned()
}

/// The cell a keyboard-opened menu appears at: row `i` of a list whose
/// first shown row is `top`, drawn in `area`.
fn row_cell(area: Option<Rect>, i: Option<usize>, top: usize) -> Option<Position> {
    let area = area?;
    let shown = u16::try_from(i?.checked_sub(top)?).ok()?;
    (shown < area.height).then(|| Position::new(area.x.saturating_add(2), area.y + shown))
}

impl Target {
    // ---- read access (rendering) -----------------------------------------

    /// The scope as last seen.
    fn scope(&self) -> &Scope {
        self.tree.view().scope()
    }

    /// The selected rule, if any.
    fn selected_rule(&self) -> Option<(RuleKind, usize, &ScopeRule)> {
        let (kind, i) = rule_at(self.scope(), self.rules.selected?)?;
        Some((kind, i, kind.list(self.scope()).get(i)?))
    }

    // ---- syncing ---------------------------------------------------------

    /// The actions or `[wordlists]` changed (config reload): the Run rows
    /// are asked for again at once, without moving the selection.
    pub fn on_actions_config(&mut self, api: Option<&dyn TargetApi>) {
        self.run.invalidate();
        if let (Some(h), Some(s)) = self.services.selection() {
            self.run.want(h, s, api);
        }
    }

    /// Asks for what the selection shows: its Run rows, the pinned
    /// service's results, the Map's extras and card.
    fn sync(&mut self, api: Option<&dyn TargetApi>, _now: Instant) {
        if let (Some(h), Some(s)) = self.services.selection() {
            self.run.want(h, s, api);
        }
        // U8: the Map's extras are asked for once it shows, and its card;
        // ST0.d: on a service row its results and observations too (the
        // `finding` hint and the `Show discovered URLs` row read them; a
        // path row leaves them to its `r` menu, as before).
        self.share_sync(api);
        if self.surface_on() {
            self.page_sync(api, None);
            self.surface.want_extras(api);
            self.card_sync(api);
            if self
                .surface
                .selected_row()
                .is_some_and(|r| matches!(r.kind, surface::RowKind::Service(..)))
            {
                self.services.sync_selected(api);
            }
            return;
        }
        self.services.sync(api);
    }

    /// Engine notices, with `api` for follow-ups (the engine, or a fake).
    ///
    /// QA-2260: whatever the notice, the Map card is synced after it. A
    /// landed card changes the preview's subject, a landed tree the
    /// selected node, an invalidation drops the reply in flight: each needs
    /// a follow-up read *now*, not at the next key (the card, the preview
    /// and a drilled-in card used to wait for input, `Loading…` on screen).
    pub fn on_notice(
        &mut self,
        notice: &EngineNotice,
        api: Option<&dyn TargetApi>,
        cx: &mut ToolCx,
    ) {
        self.on_notice_inner(notice, api, cx);
        // A decoded body one of the opened exchange's viewers asked for.
        if let Some(l) = self.card.subject_loaded_mut() {
            l.request.on_engine(notice);
            if let Some(p) = l.response.as_mut() {
                p.on_engine(notice);
            }
        }
        self.share_notice(notice, api, cx);
        self.share_sync(api);
        if self.surface_on() {
            self.page_sync(api, None);
            self.card_sync(api);
        }
    }

    fn on_notice_inner(
        &mut self,
        notice: &EngineNotice,
        api: Option<&dyn TargetApi>,
        cx: &mut ToolCx,
    ) {
        let now = cx.now();
        if cx.engine().is_some() {
            self.engine_seen = true;
        }
        if matches!(notice, EngineNotice::ProjectGone(_)) {
            self.project_gone = true;
        }
        // QA-EG2-2: the data under the Map changed; the build that reads it
        // asks the card again when it lands.
        if matches!(
            notice,
            EngineNotice::HistoryAdded { .. }
                | EngineNotice::HistoryUpdated { .. }
                | EngineNotice::FindingsChanged(_)
                | EngineNotice::FindingsResync
                | EngineNotice::Surface { .. }
                | EngineNotice::JobImported { .. }
                | EngineNotice::BrowserCaptured(_)
                | EngineNotice::Sitemap { .. }
                | EngineNotice::ScopeChanged
                | EngineNotice::Assets { .. }
                | EngineNotice::HistoryChanged { .. }
                | EngineNotice::Resync(_)
        ) {
            self.rows_changed = true;
        }
        // U8: the surface tree's own notices (the Map lens).
        if matches!(
            notice,
            EngineNotice::Surface { .. }
                | EngineNotice::SurfaceRows { .. }
                | EngineNotice::FindingsChanged(_)
                | EngineNotice::FindingsResync
        ) {
            if self.surface_on()
                || matches!(
                    notice,
                    EngineNotice::Surface { .. } | EngineNotice::SurfaceRows { .. }
                )
            {
                self.surface_notice(notice, api, cx);
            } else {
                // QA-2220: read again when the Map shows.
                self.surface.extras_stale();
            }
            return;
        }
        match notice {
            EngineNotice::HistoryAdded { summary, .. } => {
                self.tree.on_added_with(summary, now, api);
            }
            // CQ-5: a pending row got its end. Its path is in the tree
            // since it appeared, counted without a response; the end
            // changes the counts on every node above it (status class,
            // MIME, 404, static), so the map is built again (QA-CQ4-6; one
            // rebuild at a time, further ends fold into the next).
            EngineNotice::HistoryUpdated { .. }
            | EngineNotice::HistoryChanged { .. }
            | EngineNotice::Resync(_) => {
                self.tree.request_rebuild(api);
            }
            EngineNotice::Sitemap { request, result } => {
                self.tree.on_map(*request, result, api, now);
            }
            EngineNotice::ScopeChanged => {
                // Scope verdicts are part of the Run rows.
                self.run.invalidate();
                self.batch.invalidate_host();
                if let Some(a) = api {
                    let view = a.scope_view();
                    if view.scope() != self.tree.view().scope() {
                        self.tree.on_scope(view, api);
                    }
                    self.rules.clamp(rule_count(self.scope()));
                }
            }
            EngineNotice::ScopeImported { request, result } => {
                self.on_imported(*request, result, api, cx);
            }
            EngineNotice::ScopeExported { request, result } => {
                self.on_exported(*request, result, cx);
            }
            EngineNotice::HistoryRecord { request, result } => {
                // U9: the card's preview record.
                self.card.on_record(*request, result);
            }
            EngineNotice::Assets { request, result } => {
                self.on_assets(*request, result, api, cx);
            }
            // U9: the example project's seed filed its tool-found path (an
            // ffuf import): the services and the Map's extras are read again.
            EngineNotice::Example(
                crate::engine::example::ExampleUpdate::Seeded(_)
                | crate::engine::example::ExampleUpdate::Degraded(_),
            ) => {
                if let Some(a) = api {
                    self.services.request_load(a);
                }
                self.surface.extras_stale();
                if self.surface_on() {
                    self.surface.want_extras(api);
                }
            }
            EngineNotice::Actions { request, result } => {
                if self.batch.on_reply(*request, result, cx) {
                    // L10: the pick menu or the batch confirm.
                } else if let Some(start) = self.scans.on_reply(*request, result, cx) {
                    self.scan_started(start, cx);
                } else {
                    if let Ok(ActionsReply::WordlistChecked { result, .. }) = result {
                        self.on_wordlist_checked(*request, result, cx);
                    }
                    self.run.on_reply(*request, result, api, cx);
                    // F3: `Run again from here…` opens the editor first.
                    self.open_run_edit();
                }
            }
            EngineNotice::Jobs { request, result } => {
                let error = result.as_ref().err().map(String::as_str);
                self.run.on_jobs_reply(*request, error, cx);
                self.scans.on_jobs_reply(*request, error, cx);
                self.batch.on_jobs_reply(*request, result, api, cx);
            }
            // L10 (QA-471): a batch whose job ends were missed re-reads them.
            EngineNotice::JobsResync => self.batch.on_jobs_resync(api),
            // QA-2979: a tool check the card was answered without ended:
            // its action rows are read again.
            EngineNotice::ToolsChecked => self.card_invalidate(),
            EngineNotice::Creds { request, result } => self.on_creds(*request, result, cx),
            // A finished job may have filed URLs or a TLS result (S5).
            EngineNotice::JobChanged(job) => {
                // L10: a batch's progress and summary.
                self.batch.on_job(job, api, cx);
                if !job.state.is_finished() {
                    return;
                }
                if let Some(s) = job.service_id {
                    self.services.invalidate_results(s);
                }
                // Playtest F4: a job that filed hosts or services into the
                // Map (from anywhere) reloads them, as an nmap import does.
                if let (Some(a), Some(f)) = (api, job.import.as_ref().and_then(|i| i.filed())) {
                    if f.hosts_new + f.services_new + f.names > 0 {
                        self.services.request_load(a);
                    }
                }
                // QA-2220: its output may have filed URLs (asked at once
                // under the Map, else when it shows).
                self.surface.extras_stale();
            }
            // L1: a finished nmap job went into the assets.
            EngineNotice::JobImported { result, .. } => {
                self.surface.extras_stale();
                self.on_job_imported(result, api);
            }
            // BX6: HEXE's browser captured endpoints (never-requested
            // paths) and storage: the Map's extras are read again.
            EngineNotice::BrowserCaptured(_) => self.surface.extras_stale(),
            // EG5: a world read-API answer. Each asker keeps its own request
            // ids and says whether the answer was its: the Map card first,
            // then the Graph view (focus, roots, its facts card).
            EngineNotice::Entity { request, result } => {
                self.card_on_entity(*request, result, api, now, cx.held());
                return;
            }
            // EG5 (P6): the world changed; the card and the Graph view
            // each re-ask live when it touches what they show.
            EngineNotice::GraphChanged { .. } => {
                if let Some(n) = crate::tools::live::GraphNotice::of(notice) {
                    self.card_graph_changed(n, now);
                }
                return;
            }
            _ => return,
        }
        self.services.set_scope(self.tree.view().scope());
        if self.surface_on() {
            self.surface_notice(notice, api, cx);
        } else if matches!(notice, EngineNotice::ScopeChanged) {
            // F-KB-04 (ux-loop iter 2): a rule removed in the Scope view
            // rebuilds the surface's marks once it shows again (the card
            // kept `host · in scope` after the last rule went).
            self.surface.mark_stale(now);
        }
        self.sync(api, now);
    }

    /// A finished nmap job's import (L1): the Services view reloads
    /// (hosts, services and the import list). The toast is the job's end
    /// toast (Jobs, `notify::import_toast`), so the job is told once.
    fn on_job_imported(
        &mut self,
        result: &Result<Box<ImportOutcome>, String>,
        api: Option<&dyn TargetApi>,
    ) {
        if let (Ok(o), Some(a)) = (result, api) {
            if matches!(o.as_ref(), ImportOutcome::Imported(_)) {
                self.services.request_load(a);
            }
        }
    }

    /// An asset store reply: the nmap import's (toast, prompt, reload) or
    /// one of the Services view's loads.
    fn on_assets(
        &mut self,
        request: RequestId,
        result: &Result<AssetsReply, String>,
        api: Option<&dyn TargetApi>,
        cx: &mut ToolCx,
    ) {
        // Playtest J1: a Map removal or its restore.
        if self.on_removed(request, result, api, cx) || self.on_api(request, result, api, cx) {
            return;
        }
        // L8: a Tab completion of the import prompt.
        if let Some(Modal::Path(p)) = self.modal.as_mut() {
            if p.complete.waits_for(request) {
                p.complete.on_notice(request, result, &mut p.input);
                return;
            }
        }
        if let Some(at) = self
            .services
            .replaying
            .iter()
            .position(|(r, _)| *r == request)
        {
            self.services.replaying.remove(at);
            match result {
                Ok(AssetsReply::Replayed {
                    report,
                    skipped,
                    session,
                    ..
                }) => {
                    let skipped = skipped + report.out_of_scope;
                    if report.cancelled {
                        cx.toast(
                            format!("Stopped · sent {} · Logger", report.sent),
                            ToastLevel::Info,
                        );
                        return;
                    }
                    if report.gave_up {
                        cx.toast(
                            format!(
                                "Replay stopped · {} failures in a row · sent {} · Logger",
                                hexe_core::actions::replay::MAX_FAILURES_IN_A_ROW,
                                report.sent
                            ),
                            ToastLevel::Warn,
                        );
                        return;
                    }
                    let mut text = format!("Replayed {}", report.sent);
                    if *session > 0 {
                        text.push_str(" with session");
                    }
                    if report.failed > 0 {
                        text.push_str(&format!(" · {} failed", report.failed));
                    }
                    if skipped > 0 {
                        text.push_str(&format!(" · {skipped} skipped"));
                    }
                    text.push_str(" · Logger");
                    let level = if report.failed > 0 {
                        ToastLevel::Warn
                    } else {
                        ToastLevel::Success
                    };
                    cx.toast(text, level);
                }
                Ok(_) => {}
                Err(e) => cx.toast(
                    format!("Replay failed · {}", columns::fit(&svc_text::esc(e), 30)),
                    ToastLevel::Error,
                ),
            }
            return;
        }
        let Some(at) = self.services.importing.iter().position(|r| *r == request) else {
            if self.services.on_reply(request, result) {
                // L6: found URLs become `◌` nodes of the site map.
                if let Ok(AssetsReply::Results { urls, .. }) = result {
                    self.discover_urls(urls);
                }
                // Playtest I3: a hosts-file copy that waited for these.
                self.hosts_pending_landed(cx);
            }
            // L1: a `[ Show in Services ]` whose hosts a later scan listed
            // again (they are its now) says so.
            if let Some((_, 0)) = self.services.revealed.take() {
                cx.toast(
                    "Its hosts were listed again by a later import",
                    ToastLevel::Info,
                );
            }
            return;
        };
        self.services.importing.remove(at);
        let prompt = match self.modal.as_mut() {
            Some(Modal::Path(p)) if p.waiting == Some(request) => Some(p),
            _ => None,
        };
        match result {
            Ok(AssetsReply::Imported(batch)) => {
                let reload = batch.imported().next().is_some();
                let refused = svc_text::batch_refusals(batch);
                match batch.files.as_slice() {
                    [hexe_core::assets::FileOutcome::Imported(r)]
                        if r.format != hexe_core::assets::ImportFormat::FfufJson =>
                    {
                        cx.toast(svc_text::imported_toast(r), ToastLevel::Success);
                    }
                    [hexe_core::assets::FileOutcome::Imported(r)] => {
                        let (texts, level) = svc_text::ffuf_toast(r);
                        cx.request(import_toast(texts, level));
                    }
                    [hexe_core::assets::FileOutcome::Duplicate(r)]
                        if r.format == hexe_core::assets::ImportFormat::FfufJson
                            && prompt.is_some() =>
                    {
                        // L8 UX review 4: an ffuf report can be imported
                        // again (its skipped origins asked about again).
                        let path = prompt
                            .as_ref()
                            .map(|p| p.input.text().trim().to_owned())
                            .unwrap_or_default();
                        let name = columns::fit(&svc_text::esc(&r.file_name), 40);
                        let dialog = Dialog::confirm(
                            ToolId::Target,
                            format!("Already imported · {name}"),
                            vec![
                                "Import again: its origins with no service are asked about again"
                                    .to_owned(),
                                "Its Imports row is reused".to_owned(),
                            ],
                            "R or Enter imports again · Esc closes".to_owned(),
                            "Import again",
                            false,
                        )
                        .with_cancel("Close")
                        .with_confirm_key('r')
                        .with_status("R import again · Esc close")
                        .sized_to_content();
                        self.pending.ask(&dialog, Pending::ImportAgain(path));
                        cx.request(AppRequest::Confirm(Box::new(dialog)));
                    }
                    [hexe_core::assets::FileOutcome::Duplicate(r)] => {
                        cx.toast(svc_text::duplicate_toast(r), ToastLevel::Info);
                    }
                    _ => {
                        let (texts, level) = svc_text::batch_toast(batch);
                        cx.request(import_toast(texts, level));
                    }
                }
                // Files a batch refused stay in the prompt, so they can
                // be looked at; everything else closes it.
                match (prompt, refused) {
                    (Some(p), Some(why)) => {
                        p.waiting = None;
                        p.error = Some(why);
                    }
                    (Some(_), None) => self.modal = None,
                    (None, _) => {}
                }
                if let (true, Some(a)) = (reload, api) {
                    self.services.request_load(a);
                }
                if reload {
                    // QA-2220: an ffuf report filed discovered URLs; the
                    // Map reads them again (at once while it shows).
                    self.surface.extras_stale();
                    if self.surface_on() {
                        self.surface.want_extras(api);
                    }
                }
            }
            Ok(AssetsReply::NeedsOrigins(origins, total)) => {
                // L8: ask (one dialog, or one checklist for several), then
                // import again with the answers.
                let (path, again) = self.origins_path.take().unwrap_or_default();
                if origins.is_empty() || path.is_empty() {
                    if let Some(p) = prompt {
                        p.waiting = None;
                    }
                    return;
                }
                let view = api.map(|a| a.scope_view());
                let mut ask = origins::OriginAsk::new(path, again, origins.clone(), view.as_ref());
                ask.total = (*total).max(origins.len());
                if origins.len() == 1 {
                    self.origins = Some(ask);
                    self.ask_origin(cx);
                } else {
                    // The prompt waits behind the checklist, hidden.
                    if let Some(Modal::Path(p)) = self.modal.take() {
                        ask.prompt = Some(p);
                    }
                    self.modal = Some(Modal::Origins(Box::new(ask)));
                }
            }
            Ok(_) => {}
            Err(e) => {
                // The prompt stays open with the reason, so the path can be
                // fixed; the toast says it even if the prompt was closed.
                if let Some(p) = prompt {
                    p.waiting = None;
                    p.error = Some(svc_text::refused_line(e));
                }
                cx.toast(svc_text::refused_toast(e), ToastLevel::Error);
            }
        }
    }

    // ---- scope edits -----------------------------------------------------

    /// The scope to edit: the engine's (authoritative), else the last seen.
    fn current_scope(&self, api: Option<&dyn TargetApi>) -> Scope {
        match api {
            Some(a) => a.scope_view().scope().clone(),
            None => self.scope().clone(),
        }
    }

    /// Applies `scope` everywhere; false (with a toast) without an engine.
    fn apply_scope(&mut self, scope: Scope, api: Option<&dyn TargetApi>, cx: &mut ToolCx) -> bool {
        let Some(a) = api else {
            cx.toast("The engine is still starting · try again", ToastLevel::Info);
            return false;
        };
        // The file would not load again past the limits (QA G1).
        if let Err(e) = scope.check_limits() {
            cx.toast(
                columns::fit(&columns::clean(&e.to_string()), 60),
                ToastLevel::Error,
            );
            return false;
        }
        a.set_scope(scope.clone());
        self.services.set_scope(&scope);
        self.run.invalidate();
        self.tree
            .on_scope(ScopeView::new(Arc::new(scope), true), api);
        self.rules.clamp(rule_count(self.scope()));
        true
    }

    /// Applies `scope` as a Target scope change: the scope before it goes
    /// on the undo stack (T3). False (with a toast) if it was not applied.
    fn commit(&mut self, scope: Scope, api: Option<&dyn TargetApi>, cx: &mut ToolCx) -> bool {
        let before = self.current_scope(api);
        if !self.apply_scope(scope, api, cx) {
            return false;
        }
        self.undo.push(before);
        if self.undo.len() > UNDO_DEPTH {
            self.undo.remove(0);
        }
        true
    }

    /// Undo scope change: the scope before the last Target change.
    fn undo_scope(&mut self, api: Option<&dyn TargetApi>, cx: &mut ToolCx) {
        let Some(before) = self.undo.pop() else {
            cx.toast("Nothing to undo", ToastLevel::Info);
            return;
        };
        if self.apply_scope(before.clone(), api, cx) {
            cx.toast("Scope change undone", ToastLevel::Info);
        } else {
            self.undo.push(before);
        }
    }

    /// The rule for the selected item: its host (`host_only`), or its
    /// protocol, host, port and path; and what to call it. The host is
    /// taken literally (a recorded `*` or `*.test` never becomes a
    /// wildcard). An include takes the item and what is below it, never a
    /// sibling sharing the prefix (`/api` is not `/api-internal`); an
    /// exclude takes the plain prefix (wider is the safe side). Bare items
    /// (`*`) and paths that normalise to another item (`/x/..`) are
    /// refused rather than widened to the whole site.
    fn item_rule(&self, host_only: bool, kind: RuleKind) -> Result<ItemRule, String> {
        let id = self
            .tree
            .selected_id()
            .ok_or_else(|| "Select a site map item first".to_owned())?;
        let map = self.tree.map();
        let origin = map
            .origin_of(id)
            .ok_or_else(|| "Select a site map item first".to_owned())?;
        let bad = |_| "This item cannot be a scope rule".to_owned();
        let rule = ScopeRule {
            host: HostMatcher::literal(&origin.host).map_err(bad)?,
            ..ScopeRule::default()
        };
        if host_only {
            return Ok(ItemRule {
                rule,
                what: columns::clean(&origin.host),
                origin: origin.clone(),
                base: String::new(),
            });
        }
        let protocol = match origin.scheme {
            hexe_core::net::Scheme::Http => Protocol::Http,
            hexe_core::net::Scheme::Https => Protocol::Https,
        };
        let mut rule = rule
            .with_protocol(protocol)
            .with_ports(&origin.port.to_string())
            .map_err(bad)?;
        if map.node(id).is_some_and(|n| n.is_bare()) {
            return Err("This item has no path · select its origin instead".to_owned());
        }
        let path = map.path(id);
        if !path.is_empty() {
            let odd = |_| "This path is not canonical · add a rule in Scope".to_owned();
            rule.path = match kind {
                RuleKind::Include => PathMatcher::subtree(&path).map_err(odd)?,
                RuleKind::Exclude => PathMatcher::canonical_node_path(&path)
                    .and_then(|p| p.parse())
                    .map_err(odd)?,
            };
        }
        // `{what}` is `host[:port]/path`, without the scheme (§5.2).
        let url = map.url(id);
        let what = url.split_once("://").map_or(url.as_str(), |(_, rest)| rest);
        // An origin reads as `host[:port]`, not `host/`.
        let what = if path.is_empty() {
            what.trim_end_matches('/')
        } else {
            what
        };
        Ok(ItemRule {
            rule,
            what: columns::clean(what),
            origin: origin.clone(),
            base: path,
        })
    }

    /// Add (or exclude) the selected item or its host. The first enabled
    /// include asks first (T2) unless `confirmed`.
    fn scope_item(
        &mut self,
        kind: RuleKind,
        host_only: bool,
        confirmed: bool,
        api: Option<&dyn TargetApi>,
        cx: &mut ToolCx,
    ) {
        let item = match self.item_rule(host_only, kind) {
            Ok(r) => r,
            Err(e) => {
                cx.toast(e, ToastLevel::Info);
                return;
            }
        };
        let scope = self.current_scope(api);
        // QA-60: an exclude wins over any include, so adding one changes
        // nothing for the item; say so rather than "Already in scope".
        if kind == RuleKind::Include && item.excluded_by(&scope) {
            cx.toast(Change::Blocked.text(), ToastLevel::Info);
            return;
        }
        // T9: already covered by an enabled rule, a broader one included.
        if item.covered_by(&scope, kind) {
            let change = match kind {
                RuleKind::Include => Change::AlreadyIn(&item.what),
                RuleKind::Exclude => Change::AlreadyOut(&item.what),
            };
            cx.toast(change.text(), ToastLevel::Info);
            return;
        }
        let start = if host_only {
            (TargetCmd::IncludeHost, Pending::StartScope { host_only })
        } else {
            (TargetCmd::Include, Pending::StartScope { host_only })
        };
        self.add_rules(kind, vec![item.rule], &item.what, confirmed, start, api, cx);
    }

    /// Adds (or enables) `rules` as `kind` rules and toasts `what`, with
    /// the Site map's safeguards, shared by Site map and Services: the
    /// first enabled include asks first (T2, §5.2.1) unless `confirmed`
    /// (`start` is the trigger and what confirming re-runs), the change
    /// goes on the undo stack (T3), toasts per §5.2.3.
    #[allow(clippy::too_many_arguments)] // one shared path, called twice
    fn add_rules(
        &mut self,
        kind: RuleKind,
        rules: Vec<ScopeRule>,
        what: &str,
        confirmed: bool,
        start: (TargetCmd, Pending),
        api: Option<&dyn TargetApi>,
        cx: &mut ToolCx,
    ) -> bool {
        let mut scope = self.current_scope(api);
        if kind == RuleKind::Include && scope.is_empty() && !confirmed {
            if api.is_none() {
                cx.toast("The engine is still starting · try again", ToastLevel::Info);
                return false;
            }
            let (cmd, pending) = start;
            let dialog = Dialog::affirm(
                ToolId::Target,
                "Start the target scope?",
                vec![
                    format!("Only {} will be in scope", fit_target(what, WRAPPED)),
                    "Intercept and the scope filters follow it at once".to_owned(),
                    "Tools may run there without asking".to_owned(),
                ],
                ("adds it", "cancels"),
                "Add to scope",
                Action::Target(cmd),
            )
            .wrapping();
            self.pending.ask(&dialog, pending);
            cx.request(AppRequest::Confirm(Box::new(dialog)));
            return false;
        }
        let list = kind.list_mut(&mut scope);
        for rule in rules {
            match list.iter_mut().find(|r| same_matcher(r, &rule)) {
                Some(r) => r.enabled = true,
                None => list.push(rule),
            }
        }
        if !self.commit(scope, api, cx) {
            return false;
        }
        let change = match kind {
            RuleKind::Include => Change::Added(what),
            RuleKind::Exclude => Change::Excluded(what),
        };
        change.toast(cx);
        true
    }

    /// Adds `host` (taken literally, host-wide) as an include through the
    /// shared path ([`Self::add_rules`]: the first include asks, undoable),
    /// for a host named elsewhere (Q10: HEXE's browser's refused list).
    pub fn include_host(
        &mut self,
        host: &str,
        confirmed: bool,
        api: Option<&dyn TargetApi>,
        cx: &mut ToolCx,
    ) {
        let Ok(matcher) = HostMatcher::literal(host) else {
            cx.toast("This host cannot be a scope rule", ToastLevel::Info);
            return;
        };
        let rule = ScopeRule {
            host: matcher,
            ..ScopeRule::default()
        };
        let what = columns::clean(host);
        let scope = self.current_scope(api);
        match scope.host_status(host) {
            hexe_core::scope::ScopeStatus::InScope => {
                cx.toast(Change::AlreadyIn(&what).text(), ToastLevel::Info);
                return;
            }
            hexe_core::scope::ScopeStatus::Excluded => {
                cx.toast(Change::Blocked.text(), ToastLevel::Info);
                return;
            }
            hexe_core::scope::ScopeStatus::OutOfScope => {}
        }
        self.add_rules(
            RuleKind::Include,
            vec![rule],
            &what,
            confirmed,
            (
                TargetCmd::IncludeHost,
                Pending::StartScopeHost(host.to_owned()),
            ),
            api,
            cx,
        );
    }

    /// G2 (BX4): HEXE's browser asks to include `ask.host` (with
    /// `ask.subdomains`, also `*.host`). Unlike [`Self::include_host`] this
    /// **always** asks: the browser is not the operator's hand in HEXE. The
    /// ask is answered at once (on screen, already in, excluded, not a
    /// rule); the operator's decision follows on `ask.decided`.
    /// BX6 (`credential.offer`, `docs/ux/hexglass.md` §9.5): Target ›
    /// Credentials with its add form prefilled from the browser's token
    /// (Token, the label and host offered); the operator saves it or `Esc`
    /// drops it with the secret. Answers the ask at once.
    pub fn offer_from_browser(
        &mut self,
        ask: &crate::engine::bridge::CredAsk,
        api: Option<&dyn TargetApi>,
        cx: &mut ToolCx,
    ) {
        use crate::engine::bridge::CredAnswer;
        if ask.reply.is_closed() {
            return;
        }
        if api.is_none() || self.modal.is_some() {
            ask.reply.send(CredAnswer::Busy);
            return;
        }
        self.creds_command(TargetCmd::ShowCredentials, api, cx);
        if self.creds.unavailable() {
            cx.toast_keys(
                "From the browser · a token, but no keychain · {target.creds.recheck} checks again",
                ToastLevel::Warn,
            );
            ask.reply.send(CredAnswer::NoKeychain);
            return;
        }
        self.modal = Some(Modal::Cred(Box::new(creds::CredForm::offered(
            &ask.label,
            &ask.host,
            &ask.secret,
        ))));
        cx.toast(
            "From the browser · a token for a credential · save it, or Esc drops it",
            ToastLevel::Info,
        );
        ask.reply.send(CredAnswer::Asking);
    }

    pub fn ask_from_browser(
        &mut self,
        ask: crate::engine::bridge::ScopeAsk,
        api: Option<&dyn TargetApi>,
        cx: &mut ToolCx,
    ) {
        use crate::engine::bridge::ScopeAnswer;
        use hexe_core::scope::ScopeStatus;
        let Ok(rules) = browser_rules(&ask.host, ask.subdomains) else {
            ask.reply.send(ScopeAnswer::NotARule);
            return;
        };
        if api.is_none() {
            ask.reply.send(ScopeAnswer::Busy);
            return;
        }
        let scope = self.current_scope(api);
        // With subdomains, in scope means the wildcard is there too.
        let wildcard_in = rules.get(1).is_none_or(|w| {
            scope
                .include
                .iter()
                .any(|r| r.enabled && same_matcher(r, w))
        });
        match scope.host_status(&ask.host) {
            ScopeStatus::Excluded => {
                ask.reply.send(ScopeAnswer::Excluded);
                return;
            }
            ScopeStatus::InScope if wildcard_in => {
                ask.reply.send(ScopeAnswer::AlreadyIn);
                return;
            }
            _ => {}
        }
        let what = browser_what_fit(&ask.host, ask.subdomains, 44);
        let effect = if scope.is_empty() {
            "Only it will be in scope · tools run there unasked"
        } else {
            "Intercept and the scope filters follow it at once"
        };
        let mut dialog = Dialog::confirm(
            ToolId::Target,
            "Add to scope?",
            vec![
                "HEXE's browser asks to add".to_owned(),
                what,
                effect.to_owned(),
            ],
            "Tab, Enter adds it · Esc cancels".to_owned(),
            "Add to scope",
            false,
        );
        // It arrives on its own: a key meant for HEXE cannot answer it.
        dialog.accelerators = false;
        dialog.grace = crate::tools::ritual::SCOPE_GRACE;
        // Cancel is the default: an Enter meant for a field in HEXE, even
        // after the grace, must not widen scope (BX4 review).
        dialog.selected = crate::dialog::Button::Cancel;
        self.pending
            .ask(&dialog, Pending::FromBrowser(Box::new(ask.clone())));
        cx.request(AppRequest::Confirm(Box::new(dialog)));
        ask.reply.send(ScopeAnswer::Asking);
    }

    /// The operator said yes to HEXE's browser: the rules go in (undoable,
    /// the usual toast). True when the scope changed.
    fn include_from_browser(
        &mut self,
        ask: &crate::engine::bridge::ScopeAsk,
        api: Option<&dyn TargetApi>,
        cx: &mut ToolCx,
    ) -> bool {
        let Ok(rules) = browser_rules(&ask.host, ask.subdomains) else {
            return false;
        };
        let what = browser_what(&ask.host, ask.subdomains);
        self.add_rules(
            RuleKind::Include,
            rules,
            &what,
            true,
            (
                TargetCmd::IncludeHost,
                Pending::StartScopeHost(ask.host.clone()),
            ),
            api,
            cx,
        )
    }

    /// Add host to scope / Exclude host from scope in Services: the
    /// selected host's every address (a host without one: its validated
    /// names that are not PTR records). A PTR name never becomes a rule.
    fn scope_host(
        &mut self,
        kind: RuleKind,
        host: Option<hexe_core::assets::HostId>,
        confirmed: bool,
        name_choice: NameChoice,
        api: Option<&dyn TargetApi>,
        cx: &mut ToolCx,
    ) {
        use hexe_core::assets::{validate, HostnameSource};
        use hexe_core::scope::ScopeStatus;
        let found = match host {
            Some(id) => self.services.hosts().iter().find(|h| h.id == id),
            None => self.services.selection().0,
        };
        let Some(h) = found.cloned() else {
            cx.toast("Select a host or service first", ToastLevel::Info);
            return;
        };
        let targets: Vec<String> = if h.addresses.is_empty() {
            h.hostnames
                .iter()
                .filter(|n| n.source != HostnameSource::Ptr && svc_text::is_valid(n))
                .filter_map(|n| validate::hostname(&n.name).ok())
                .collect()
        } else {
            // QA-142: with the addresses, the name tools are pointed at
            // when the tester gave it (user) or the scan reported it. A
            // PTR or certificate name is the target's to choose: `a` asks
            // first (L3/L5 review M1, user decision); `e` never adds it.
            let mut t: Vec<String> = h.addresses.iter().map(ToString::to_string).collect();
            match svc_text::tool_name(&h) {
                Some((name, HostnameSource::User | HostnameSource::Scan)) => {
                    if !t.contains(&name) {
                        t.push(name);
                    }
                }
                Some((name, source)) if kind == RuleKind::Include => {
                    let scope = self.current_scope(api);
                    let status = scope.target_status(&name);
                    match name_choice {
                        _ if status != ScopeStatus::OutOfScope => {}
                        NameChoice::Ask => {
                            let from = if source == HostnameSource::Ptr {
                                "From a PTR record"
                            } else {
                                "From a certificate"
                            };
                            let shown = fit_target(&name, PTR_TITLE_CELLS);
                            let mut lines = vec![
                                format!("{from} · unverified · tools target it"),
                                "Address only: runs against the name ask first".to_owned(),
                            ];
                            if shown.contains('…') {
                                lines.insert(0, fit_target(&name, WRAPPED));
                            }
                            let dialog = Dialog::confirm(
                                ToolId::Target,
                                format!("Also put {shown} in scope?"),
                                lines,
                                "Enter adds both · O address only · Esc cancels".to_owned(),
                                "Add both",
                                false,
                            )
                            .with_extra("Address only", 'o')
                            .wrapping();
                            self.pending.ask(&dialog, Pending::HostName(h.id));
                            cx.request(AppRequest::Confirm(Box::new(dialog)));
                            return;
                        }
                        NameChoice::Both => t.push(name),
                        NameChoice::AddressOnly => {}
                    }
                }
                _ => {}
            }
            t
        };
        // The addresses decide whether the host can come in at all: one
        // the scope excludes keeps tools off it, whatever its name says.
        let addresses = h
            .addresses
            .len()
            .max(usize::from(h.addresses.is_empty()) * targets.len());
        if targets.is_empty() {
            cx.toast("No address to add · add a rule in Scope", ToastLevel::Info);
            return;
        }
        let what = match targets.len() {
            1 => targets.join(""),
            n => format!("{} +{}", targets.first().map_or("", String::as_str), n - 1),
        };
        let scope = self.current_scope(api);
        let status = |t: &String| scope.target_status(t);
        if kind == RuleKind::Include
            && targets
                .iter()
                .take(addresses)
                .all(|t| status(t) == ScopeStatus::Excluded)
        {
            cx.toast(Change::Blocked.text(), ToastLevel::Info);
            return;
        }
        let todo: Vec<&String> = targets
            .iter()
            .filter(|t| match kind {
                // Ones an exclude takes out stay out (it wins anyway).
                RuleKind::Include => status(t) == ScopeStatus::OutOfScope,
                RuleKind::Exclude => status(t) != ScopeStatus::Excluded,
            })
            .collect();
        if todo.is_empty() {
            let change = match kind {
                RuleKind::Include => Change::AlreadyIn(&what),
                RuleKind::Exclude => Change::AlreadyOut(&what),
            };
            cx.toast(change.text(), ToastLevel::Info);
            return;
        }
        let mut rules = Vec::with_capacity(todo.len());
        for t in todo {
            match HostMatcher::literal(t) {
                Ok(m) => rules.push(ScopeRule {
                    host: m,
                    ..ScopeRule::default()
                }),
                Err(_) => {
                    cx.toast("This host cannot be a scope rule", ToastLevel::Info);
                    return;
                }
            }
        }
        let start = (
            TargetCmd::IncludeHost,
            Pending::StartHostScope(h.id, name_choice),
        );
        self.add_rules(
            kind,
            rules,
            &columns::clean(&what),
            confirmed,
            start,
            api,
            cx,
        );
    }

    /// The include rules Remove from scope would take out for the selected
    /// item (its prefix rule, and the host rule for an origin), with what
    /// to call the item; or why there are none.
    fn removable(&self, scope: &Scope) -> Result<(Vec<(RuleKind, ScopeRule)>, String), NoRemove> {
        let item = self
            .item_rule(false, RuleKind::Include)
            .map_err(NoRemove::Item)?;
        let is_origin = self
            .tree
            .selected_id()
            .and_then(|id| self.tree.map().node(id))
            .is_some_and(|n| n.is_origin());
        let host = self.item_rule(true, RuleKind::Include).ok().map(|i| i.rule);
        let found: Vec<(RuleKind, ScopeRule)> = scope
            .include
            .iter()
            .filter(|r| {
                same_matcher(r, &item.rule)
                    || (is_origin && host.as_ref().is_some_and(|h| same_matcher(r, h)))
            })
            .map(|r| (RuleKind::Include, r.clone()))
            .collect();
        if !found.is_empty() {
            return Ok((found, item.what));
        }
        // "Broader" only when an include rule really takes the item in;
        // an exclude-only scope leaves it in by policy, not by a rule
        // (QA-62).
        Err(if self.tree.view().is_unconstrained() {
            NoRemove::NoRules
        } else if item.included_by_a_rule(scope) {
            NoRemove::Broader
        } else {
            NoRemove::NoRule
        })
    }

    /// Remove from scope: the include rules Add to scope would have made
    /// for this item (its prefix rule, and the host rule for an origin).
    fn remove_item(&mut self, api: Option<&dyn TargetApi>, cx: &mut ToolCx) {
        let scope = self.current_scope(api);
        let (found, what) = match self.removable(&scope) {
            Ok(f) => f,
            Err(why) => {
                cx.toast(why.toast(), ToastLevel::Info);
                return;
            }
        };
        let n = found.len();
        let s = if n == 1 { "" } else { "s" };
        let mut message: Vec<String> = found.iter().map(|(_, r)| rule_text(r)).collect();
        message.truncate(2);
        message.push(format!("{} leaves scope at once", columns::fit(&what, 40)));
        let dialog = Dialog::destructive(
            ToolId::Target,
            format!("Remove {n} scope rule{s}?"),
            message,
            ("removes", "keeps them"),
            "Remove",
            Action::Target(TargetCmd::RemoveFromScope),
        );
        self.pending.ask(&dialog, Pending::Remove(found));
        cx.request(AppRequest::Confirm(Box::new(dialog)));
    }

    fn remove_rule(&mut self, cx: &mut ToolCx) {
        let Some((kind, _, rule)) = self.selected_rule() else {
            cx.toast("Select a scope rule first", ToastLevel::Info);
            return;
        };
        let rule = rule.clone();
        // T15: the consequence, by kind.
        let effect = match kind {
            RuleKind::Include => "Its URLs leave scope at once",
            RuleKind::Exclude => "Its URLs come back into scope at once",
        };
        let message = vec![
            format!("{}: {}", kind.word(), rule_text(&rule)),
            effect.to_owned(),
        ];
        let dialog = Dialog::destructive(
            ToolId::Target,
            "Remove scope rule?",
            message,
            ("removes", "keeps it"),
            "Remove",
            Action::Target(TargetCmd::RuleRemove),
        );
        self.pending
            .ask(&dialog, Pending::Remove(vec![(kind, rule)]));
        cx.request(AppRequest::Confirm(Box::new(dialog)));
    }

    fn toggle_rule(&mut self, api: Option<&dyn TargetApi>, cx: &mut ToolCx) {
        let Some((kind, i, rule)) = self.selected_rule() else {
            cx.toast("Select a scope rule first", ToastLevel::Info);
            return;
        };
        let rule = rule.clone();
        let mut scope = self.current_scope(api);
        let list = kind.list_mut(&mut scope);
        // The engine's list may have moved on: find the rule by value.
        let at = match list.get(i) {
            Some(r) if *r == rule => Some(i),
            _ => list.iter().position(|r| *r == rule),
        };
        let Some(r) = at.and_then(|j| list.get_mut(j)) else {
            cx.toast("That rule changed meanwhile · try again", ToastLevel::Info);
            return;
        };
        r.enabled = !r.enabled;
        let on = r.enabled;
        if self.commit(scope, api, cx) {
            Change::Toggled(on).toast(cx);
        }
    }

    fn open_form(&mut self, kind: Option<RuleKind>, cx: &mut ToolCx) {
        self.view = View::Scope;
        let form = match kind {
            Some(k) => RuleForm::new(k),
            None => match self.selected_rule() {
                Some((k, i, r)) => RuleForm::edit(k, i, r),
                None => {
                    cx.toast("Select a scope rule first", ToastLevel::Info);
                    return;
                }
            },
        };
        self.modal = Some(Modal::Rule(Box::new(form)));
    }

    /// Saves the open rule form, or shows why it cannot.
    fn submit_form(&mut self, api: Option<&dyn TargetApi>, cx: &mut ToolCx) {
        let Some(Modal::Rule(form)) = self.modal.as_mut() else {
            return;
        };
        let rule = match form.build() {
            Ok(r) => r,
            Err((field, e)) => {
                form.focus(field);
                form.error = Some((field, e));
                return;
            }
        };
        let kind = form.kind;
        let original = form.original.clone();
        let editing = form.editing;
        let mut scope = self.current_scope(api);
        let list = kind.list_mut(&mut scope);
        let saved = match (editing, original) {
            (Some(i), Some(orig)) => {
                let at = match list.get(i) {
                    Some(r) if *r == orig => Some(i),
                    _ => list.iter().position(|r| *r == orig),
                };
                match at.and_then(|j| list.get_mut(j)) {
                    Some(slot) => {
                        *slot = rule;
                        at
                    }
                    None => {
                        list.push(rule);
                        Some(list.len() - 1)
                    }
                }
            }
            _ => {
                list.push(rule);
                Some(list.len() - 1)
            }
        };
        let flat = match kind {
            RuleKind::Include => saved,
            RuleKind::Exclude => saved.map(|j| scope.include.len() + j),
        };
        if self.commit(scope, api, cx) {
            self.modal = None;
            self.rules.selected = flat;
            Change::Saved(kind).toast(cx);
        }
    }

    /// Sends the open import / export prompt's path to the engine; the
    /// answer arrives as a notice (the prompt waits for it).
    fn submit_path(&mut self, api: Option<&dyn TargetApi>) {
        let Some(Modal::Path(p)) = self.modal.as_mut() else {
            return;
        };
        let path = p.input.text().trim().to_owned();
        if path.is_empty() {
            p.error = Some("Type a file path".to_owned());
            p.stale = false;
            return;
        }
        let Some(a) = api else {
            p.error = Some("The engine is still starting".to_owned());
            p.stale = false;
            return;
        };
        p.error = None;
        p.stale = false;
        p.complete.edited();
        p.waiting = Some(match p.kind {
            PathKind::ScopeImport => a.import(path),
            PathKind::ScopeExport => a.export(path, a.scope_view().scope().clone()),
            PathKind::ScanImport => {
                // Tracked outside the prompt too: Esc may close it while
                // the engine works, and the reply still toasts and reloads.
                // L8: ffuf origins with no service are asked about first.
                self.origins_path = Some((path.clone(), false));
                let id = a.assets_import(path, None);
                self.services.importing.push(id);
                id
            }
            // L3: checked off the UI thread (a file, absolute after `~`).
            PathKind::Wordlist => a.actions_check_wordlist(path),
            PathKind::Api => a.assets_read_api(path),
        });
    }

    /// Asks about the one unknown origin (L8): `12 URLs on
    /// https://app.test:443 match no service`, `[ Add as service ]`
    /// `[ Skip ]`; marked when out of scope (QA-354). The prompt behind
    /// it is hidden while it is open.
    fn ask_origin(&mut self, cx: &mut ToolCx) {
        let Some(ask) = self.origins.as_ref() else {
            return;
        };
        let Some(o) = ask.origins.first() else {
            return;
        };
        let label = columns::clean(&o.label());
        let urls = if o.urls == 1 {
            "1 URL".to_owned()
        } else {
            format!(
                "{} URLs",
                thousands(usize::try_from(o.urls).unwrap_or(usize::MAX))
            )
        };
        let scheme = if o.https { "https" } else { "http" };
        let add = format!(
            "Add:  host {}, service {}/tcp {scheme} (ffuf import)",
            columns::fit(&columns::clean(&o.host), 60),
            o.port
        );
        let skip = "Skip: leave its URLs out (counted on the import)".to_owned();
        // Aligned: the dialog centres each line, so both get one width.
        let w = columns::cells(&add).max(columns::cells(&skip));
        let pad = |t: String| {
            let n = w.saturating_sub(columns::cells(&t));
            format!("{t}{}", " ".repeat(n))
        };
        let mut message = vec![pad(add), pad(skip)];
        if let Some(why) = ask.warn.first().copied().flatten() {
            message.push(format!(
                "! {} is {why} · adding it changes no scope; tools still ask",
                columns::fit(&columns::clean(&o.host), 60)
            ));
        }
        let dialog = Dialog::confirm(
            ToolId::Target,
            format!("{urls} on {label} match no service"),
            message,
            "Enter adds it · Esc skips".to_owned(),
            "Add as service",
            false,
        )
        .with_cancel("Skip")
        .with_status(origins::STATUS_ONE)
        .sized_to_content();
        self.pending.ask(&dialog, Pending::Origin);
        cx.request(AppRequest::Confirm(Box::new(dialog)));
    }

    /// The answer about the one unknown origin: add it or skip it, then
    /// import with that answer.
    fn answer_origin(&mut self, add: bool, api: Option<&dyn TargetApi>, cx: &mut ToolCx) {
        let Some(ask) = self.origins.take() else {
            return;
        };
        let chosen = if add {
            ask.origins.iter().map(|o| o.key()).collect()
        } else {
            Vec::new()
        };
        self.submit_origins(ask, chosen, api, cx);
    }

    /// Imports `ask`'s path again with the origins to `add` (the rest are
    /// skipped); the prompt (if open) waits for it.
    fn submit_origins(
        &mut self,
        ask: origins::OriginAsk,
        add: Vec<(String, u16)>,
        api: Option<&dyn TargetApi>,
        cx: &mut ToolCx,
    ) {
        let Some(a) = api else {
            cx.toast("The engine is still starting · try again", ToastLevel::Info);
            if let Some(Modal::Path(p)) = self.modal.as_mut() {
                p.waiting = None;
            }
            return;
        };
        let id = if ask.again {
            a.assets_import_again(ask.path, Some(add))
        } else {
            a.assets_import(ask.path, Some(add))
        };
        self.services.importing.push(id);
        if let Some(Modal::Path(p)) = self.modal.as_mut() {
            if p.kind == PathKind::ScanImport {
                p.waiting = Some(id);
            }
        }
    }

    fn on_imported(
        &mut self,
        request: RequestId,
        result: &Result<Box<Scope>, FileError>,
        api: Option<&dyn TargetApi>,
        cx: &mut ToolCx,
    ) {
        let Some(Modal::Path(p)) = self.modal.as_mut() else {
            return;
        };
        if p.waiting != Some(request) {
            return;
        }
        p.waiting = None;
        let imported = match result {
            Ok(s) => s,
            Err(e) => {
                p.error = Some(scope::file_error_copy(e, p.input.text(), true));
                return;
            }
        };
        let mut scope = self.current_scope(api);
        let mut added = 0;
        for kind in [RuleKind::Include, RuleKind::Exclude] {
            let list = kind.list_mut(&mut scope);
            for r in kind.list(imported) {
                if !list.iter().any(|x| same_matcher(x, r)) {
                    list.push(r.clone());
                    added += 1;
                }
            }
        }
        self.modal = None;
        if added == 0 {
            cx.toast("Nothing new to import", ToastLevel::Info);
            return;
        }
        if self.commit(scope, api, cx) {
            Change::Imported(added).toast(cx);
        }
    }

    fn on_exported(
        &mut self,
        request: RequestId,
        result: &Result<std::path::PathBuf, FileError>,
        cx: &mut ToolCx,
    ) {
        let Some(Modal::Path(p)) = self.modal.as_mut() else {
            return;
        };
        if p.waiting != Some(request) {
            return;
        }
        p.waiting = None;
        match result {
            Ok(path) => {
                let name = path
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default();
                self.modal = None;
                cx.toast(
                    format!("Exported to {}", columns::fit(&columns::clean(&name), 30)),
                    ToastLevel::Success,
                );
            }
            Err(e) => p.error = Some(scope::file_error_copy(e, p.input.text(), false)),
        }
    }

    // ---- actions ---------------------------------------------------------

    fn handle_modal(&mut self, action: &Action, api: Option<&dyn TargetApi>, cx: &mut ToolCx) {
        // Playtest J2: the "Remove…" form takes its own clicks and keys.
        if matches!(self.modal, Some(Modal::Remove(_))) {
            self.remove_form_action(action, api, cx);
            return;
        }
        if matches!(self.modal, Some(Modal::Api(_))) {
            self.api_form_action(action, api, cx);
            return;
        }
        // Mouse: a field click focuses it; buttons send Confirm / Cancel.
        if let Action::Target(TargetCmd::FormField(n)) = action {
            if let Some(Modal::Rule(f)) = self.modal.as_mut() {
                let field = scope::Field::at(usize::from(*n));
                if field == scope::Field::Protocol && f.focus == field {
                    f.handle(&Action::Key(crate::keymap::KeyChord::new(
                        crate::keymap::Mods::NONE,
                        crate::keymap::chord::Key::Right,
                    )));
                }
                f.focus(field);
            }
            if let Some(Modal::Args(e)) = self.modal.as_mut() {
                e.focus_field(usize::from(*n));
            }
            // L8: a click on a checklist row toggles it.
            if let Some(Modal::Origins(ask)) = self.modal.as_mut() {
                ask.handle(action);
            }
            if let Some(Modal::Cred(f)) = self.modal.as_mut() {
                let field = creds::CredField::at(usize::from(*n));
                if field == creds::CredField::Kind && f.focus == field {
                    f.handle(&Action::Key(crate::keymap::KeyChord::new(
                        crate::keymap::Mods::NONE,
                        crate::keymap::chord::Key::Right,
                    )));
                }
                f.focus(field);
            }
            return;
        }
        let Some(modal) = self.modal.as_mut() else {
            return;
        };
        match modal {
            Modal::Rule(form) => match form.handle(action) {
                FormOutcome::Submit => self.submit_form(api, cx),
                FormOutcome::Cancel => self.modal = None,
                FormOutcome::Edited | FormOutcome::Ignored => {}
            },
            Modal::Path(p) => {
                if p.waiting.is_some() && !matches!(action, Action::Cancel) {
                    return;
                }
                // L8, rule 12: the prompt's field is a `Field(Path)`, so
                // Tab completes it (off the UI thread); with nothing to
                // complete it does nothing (the prompt has one field).
                if crate::dispatch::completes(&crate::ui::roles::field::PATH, action) {
                    let text = p.input.text().to_owned();
                    p.complete.ask(&text, |t| api.map(|a| a.assets_complete(t)));
                    return;
                }
                match p.input.handle(action) {
                    InputOutcome::Commit => self.submit_path(api),
                    InputOutcome::Cancel => self.modal = None,
                    InputOutcome::Edited => {
                        p.stale = p.error.is_some();
                        p.complete.edited();
                    }
                    InputOutcome::Ignored => {}
                }
            }
            Modal::Args(editor) => {
                let outcome = if *action == Action::Target(TargetCmd::ArgsReset) {
                    editor.reset()
                } else {
                    editor.handle(action)
                };
                match outcome {
                    args::ArgsOutcome::Open => {}
                    args::ArgsOutcome::Cancel => {
                        self.modal = None;
                        self.run.resume(cx);
                    }
                    args::ArgsOutcome::Apply(list) => {
                        self.modal = None;
                        self.run.apply_edit(list, api, cx);
                    }
                }
            }
            // H2: the typed Edit command of a "Scan with nmap…" confirm.
            Modal::Edit(dialog) if dialog.form_run().is_some() => {
                let outcome = dialog.handle(action);
                let args = match outcome {
                    edit_command::Outcome::Open => return,
                    edit_command::Outcome::Menu(i) => {
                        let m = dialog.choices_menu(i);
                        cx.request(AppRequest::OpenOverlay(Box::new(
                            crate::app::Overlay::Menu(m),
                        )));
                        return;
                    }
                    edit_command::Outcome::Cancel => {
                        self.modal = None;
                        let start = self.scans.resume(cx);
                        self.scan_started(start, cx);
                        return;
                    }
                    edit_command::Outcome::Reset | edit_command::Outcome::Save(None, _) => None,
                    edit_command::Outcome::Once(args, _)
                    | edit_command::Outcome::Save(Some(args), _) => Some(args),
                };
                let literal = match (args, dialog.form_run()) {
                    (Some(args), Some(run)) => match run.options_for(&args) {
                        Ok(opts) => opts.args,
                        Err(why) => {
                            cx.toast(format!("Not changed · {}", why.message), ToastLevel::Warn);
                            return;
                        }
                    },
                    _ => None,
                };
                self.modal = None;
                let start = self.scans.edited(literal, cx);
                self.scan_started(start, cx);
            }
            Modal::Edit(dialog) => match dialog.handle(action) {
                edit_command::Outcome::Open => {}
                edit_command::Outcome::Cancel => {
                    self.modal = None;
                    self.run.resume(cx);
                }
                edit_command::Outcome::Reset => {
                    // F3: the folder typed stays (Reset is the command's).
                    self.run.set_from(dialog.path_value());
                    self.modal = None;
                    self.run.apply_edit(None, api, cx);
                }
                edit_command::Outcome::Save(args, wordlist) => {
                    self.run.set_from(dialog.path_value());
                    self.modal = None;
                    self.run.apply_edit_with(args, wordlist, false, api, cx);
                }
                edit_command::Outcome::Once(args, wordlist) => {
                    self.run.set_from(dialog.path_value());
                    self.modal = None;
                    self.run
                        .apply_edit_with(Some(args), wordlist, true, api, cx);
                }
                edit_command::Outcome::Menu(i) => {
                    let m = dialog.choices_menu(i);
                    cx.request(AppRequest::OpenOverlay(Box::new(
                        crate::app::Overlay::Menu(m),
                    )));
                }
            },
            Modal::Origins(ask) => {
                let outcome = ask.handle(action);
                if outcome != origins::ListOutcome::Open {
                    let add = ask.chosen(outcome);
                    if let Some(Modal::Origins(ask)) = self.modal.take() {
                        let mut ask = *ask;
                        self.modal = ask.prompt.take().map(Modal::Path);
                        self.submit_origins(ask, add, api, cx);
                    }
                }
            }
            // Handled above.
            Modal::Remove(_) | Modal::Api(_) => {}
            Modal::Scan(form) => match form.handle(action) {
                scan::FormOutcome::Open => {}
                scan::FormOutcome::Cancel => {
                    self.modal = None;
                    self.scans.cancel_waiting();
                }
                scan::FormOutcome::Review => self.review_scan(api, cx),
            },
            Modal::Cred(form) => match form.handle(action) {
                creds::FormHandled::NoCopy => cx.toast(creds::NO_COPY, ToastLevel::Info),
                creds::FormHandled::Outcome(FormOutcome::Submit) => self.submit_cred(api, cx),
                creds::FormHandled::Outcome(FormOutcome::Cancel) => self.modal = None,
                creds::FormHandled::Outcome(_) => {}
            },
        }
    }

    fn command(&mut self, cmd: TargetCmd, api: Option<&dyn TargetApi>, cx: &mut ToolCx) {
        // UA2 review: the pivot's node was not found (its toast said so);
        // its Run ▸ never opens on another row.
        if cmd == TargetCmd::RunAction && std::mem::take(&mut self.pivot_missed) {
            return;
        }
        if cmd == TargetCmd::ImportApi {
            self.close_filter(true);
            self.modal = Some(Modal::Path(Box::new(PathPrompt::api())));
            return;
        }
        if self.surface_on() && self.surface_command(cmd, api, cx) {
            return;
        }
        // L6 QA: with the URL table in the tree's place, the tree's keys
        // (`a`, `e`, `u`, `*`) do not act on a tree that is not shown.
        if self.hidden_tree_key(cmd) {
            cx.toast("Esc back to Services first", ToastLevel::Info);
            return;
        }
        if cmd.is_services() {
            self.services_command(cmd, api, cx);
            return;
        }
        if cmd.is_creds() {
            self.creds_command(cmd, api, cx);
            return;
        }
        let services = self.view == View::Services;
        match cmd {
            TargetCmd::RunEntry(n) | TargetCmd::RunEntryWith(n, _) => {
                let cred = match cmd {
                    TargetCmd::RunEntryWith(_, k) => Some(k),
                    _ => None,
                };
                if let (Some(h), Some(s)) = self.services.selection() {
                    self.run.run(n, cred, h, s, api, cx);
                } else {
                    cx.toast(run::NO_SERVICE_SELECTED, ToastLevel::Info);
                }
                return;
            }
            TargetCmd::RunAction => {
                self.open_run_menu(cx);
                return;
            }
            TargetCmd::RunResume => {
                self.run.resume(cx);
                return;
            }
            TargetCmd::RunWordlist(k) => {
                self.run.pick_wordlist(k, api, cx);
                return;
            }
            // The scope verbs act on the Services selection there (§15.9).
            TargetCmd::IncludeHost | TargetCmd::ExcludeHost if services => {
                let kind = if cmd == TargetCmd::IncludeHost {
                    RuleKind::Include
                } else {
                    RuleKind::Exclude
                };
                self.scope_host(kind, None, false, NameChoice::Ask, api, cx);
                return;
            }
            TargetCmd::UndoScope if services => {
                self.undo_scope(api, cx);
                return;
            }
            _ => {}
        }
        self.services.close_field(true);
        let map_view = !cmd.wants_scope_view()
            && !matches!(
                cmd,
                TargetCmd::ShowScope
                    | TargetCmd::FormField(_)
                    | TargetCmd::UndoScope
                    | TargetCmd::RuleToggleAt(_)
                    | TargetCmd::RunAction
            );
        if map_view && self.view != View::SiteMap {
            self.view = View::SiteMap;
            // ST0.c: a Map command from Scope or Credentials acts on the
            // Map it now shows.
            if self.surface_on() && self.surface_command(cmd, api, cx) {
                return;
            }
        }
        match cmd {
            TargetCmd::ShowSiteMap => self.close_filter(true),
            TargetCmd::ShowScope => {
                self.close_filter(true);
                self.view = View::Scope;
                self.rules.clamp(rule_count(self.scope()));
            }
            TargetCmd::ShowGraph => {
                self.close_filter(true);
                self.view = View::Graph;
            }
            // The Map's own (`surface_command`); nothing off the Map.
            TargetCmd::Expand
            | TargetCmd::Collapse
            | TargetCmd::ExpandAll
            | TargetCmd::CollapseAll
            | TargetCmd::ToggleRow(_) => {}
            TargetCmd::Filter(t) => {
                if t == TreeToggle::Clear {
                    self.filter_before.clear();
                    if let Some(f) = self.filter.as_mut() {
                        *f = LineInput::default();
                    }
                }
                self.tree.toggle_filter(t);
                // T14: a chip that changes nothing still answers.
                if t == TreeToggle::InScope
                    && self.tree.filter.is_on(t)
                    && self.tree.view().is_unconstrained()
                {
                    cx.toast("No scope rules · every item stays", ToastLevel::Info);
                }
            }
            TargetCmd::Include => self.scope_item(RuleKind::Include, false, false, api, cx),
            TargetCmd::IncludeHost => self.scope_item(RuleKind::Include, true, false, api, cx),
            TargetCmd::Exclude => self.scope_item(RuleKind::Exclude, false, false, api, cx),
            TargetCmd::ExcludeHost => self.scope_item(RuleKind::Exclude, true, false, api, cx),
            TargetCmd::RemoveFromScope => self.remove_item(api, cx),
            TargetCmd::UndoScope => self.undo_scope(api, cx),
            TargetCmd::RuleToggleAt(i) => {
                self.view = View::Scope;
                self.rules.selected = usize::try_from(i).ok();
                self.rules.clamp(rule_count(self.scope()));
                self.toggle_rule(api, cx);
            }
            TargetCmd::RuleAddInclude => self.open_form(Some(RuleKind::Include), cx),
            TargetCmd::RuleAddExclude => self.open_form(Some(RuleKind::Exclude), cx),
            TargetCmd::RuleEdit => self.open_form(None, cx),
            TargetCmd::RuleToggle => {
                self.view = View::Scope;
                self.toggle_rule(api, cx);
            }
            TargetCmd::RuleRemove => {
                self.view = View::Scope;
                self.remove_rule(cx);
            }
            TargetCmd::Import | TargetCmd::Export => {
                self.view = View::Scope;
                self.rules.clamp(rule_count(self.scope()));
                self.modal = Some(Modal::Path(Box::new(PathPrompt::new(
                    cmd == TargetCmd::Import,
                ))));
            }
            TargetCmd::Rebuild => {
                self.tree.request_rebuild(api);
                cx.toast("Rebuilding the site map", ToastLevel::Info);
            }
            TargetCmd::FormField(_) => {}
            // The app turns it into a request with the row's id; the Map's
            // own rows are no responses.
            TargetCmd::ImportApi | TargetCmd::ImportApiResponse => {}
            // Handled by `services_command` above.
            TargetCmd::ShowServices
            | TargetCmd::ServicesImport
            | TargetCmd::ServicesReload
            | TargetCmd::ServicesExpand
            | TargetCmd::ServicesCollapse
            | TargetCmd::ServicesExpandAll
            | TargetCmd::ServicesCollapseAll
            | TargetCmd::ServicesFilter(_)
            | TargetCmd::ServicesOnlyName
            | TargetCmd::ServicesShowInSiteMap
            | TargetCmd::ServicesCopyHost
            | TargetCmd::ServicesCopyHostPort
            | TargetCmd::ServicesCopyName
            | TargetCmd::ServicesToggleRow(_)
            | TargetCmd::ServicesShowImport(_)
            | TargetCmd::ServicesExampleRequest
            | TargetCmd::ServicesReplayHits
            | TargetCmd::ServicesStopReplay
            | TargetCmd::ServicesTlsFinding
            | TargetCmd::ServicesSmbFinding
            | TargetCmd::ServicesCopyHostsLine
            | TargetCmd::ServicesCopyHostsCommand
            | TargetCmd::UrlsOpen
            | TargetCmd::UrlsBack
            | TargetCmd::UrlsGroup
            | TargetCmd::UrlsSort
            | TargetCmd::UrlsSortBy(_)
            | TargetCmd::UrlsNextNew
            | TargetCmd::UrlsPrevNew
            | TargetCmd::UrlsMark
            | TargetCmd::UrlsChip(_)
            | TargetCmd::UrlsReplaySelected
            | TargetCmd::UrlsShowInSiteMap
            | TargetCmd::ServicesScan
            | TargetCmd::RescanHost(_)
            | TargetCmd::ServicesBatch
            | TargetCmd::BatchPick(_)
            | TargetCmd::BatchHost(_)
            | TargetCmd::ServicesBatchStop => {}
            // The open scan form's own (`handle_modal`); nothing without it.
            TargetCmd::ScanProfile(_) => {}
            // The open Edit command's own (`handle_modal`); nothing without it.
            TargetCmd::EditApply
            | TargetCmd::EditOnce
            | TargetCmd::EditResetField
            | TargetCmd::EditResetAll
            | TargetCmd::EditNextGroup
            | TargetCmd::EditPrevGroup
            | TargetCmd::EditFoldGroup
            | TargetCmd::EditFocusRaw
            | TargetCmd::EditCancel
            | TargetCmd::EditClick(_)
            | TargetCmd::EditFoldAt(_)
            | TargetCmd::EditResetAt(_)
            | TargetCmd::EditPick(_) => {}
            // Handled before the site map's routing above.
            TargetCmd::RunAction
            | TargetCmd::RunEntry(_)
            | TargetCmd::RunEntryWith(..)
            | TargetCmd::RunWordlist(_)
            | TargetCmd::RunResume
            | TargetCmd::ArgsReset => {}
            // Handled by `creds_command` above.
            TargetCmd::ShowCredentials
            | TargetCmd::CredAdd
            | TargetCmd::CredEdit
            | TargetCmd::CredDelete
            | TargetCmd::CredTest
            | TargetCmd::CredRecheck => {}
            // U8: the Map lens's own (`surface_command` above); nothing
            // off the Map.
            TargetCmd::MapPeek
            | TargetCmd::MapFocusCard
            | TargetCmd::MapScrollTo(_)
            | TargetCmd::MapBack
            | TargetCmd::MapForward
            | TargetCmd::MapCrumb(_)
            | TargetCmd::MapRevealValue
            | TargetCmd::MapRevealAt(_)
            | TargetCmd::MapCopyCertName
            | TargetCmd::MapFindSubdomains
            | TargetCmd::MapRemove
            | TargetCmd::MapRestore
            | TargetCmd::MapRemoveMatching
            | TargetCmd::MapRestoreRemoved
            | TargetCmd::MapLiftRemoval(_)
            | TargetCmd::MapPlaces
            | TargetCmd::MapHosts
            | TargetCmd::MapKind(_)
            | TargetCmd::MapSeen(_)
            | TargetCmd::MapInsertionPoints
            | TargetCmd::MapSelectRow(_)
            | TargetCmd::MapHostsScroll(_)
            | TargetCmd::Share(_)
            | TargetCmd::MapCardRetry => {}
            TargetCmd::MapShowInTraffic => {
                cx.toast("Show in Traffic is the Map lens's", ToastLevel::Info);
            }
        }
    }

    // ---- credentials (S6) ------------------------------------------------

    /// A Credentials command; it shows the Credentials view first.
    fn creds_command(&mut self, cmd: TargetCmd, api: Option<&dyn TargetApi>, cx: &mut ToolCx) {
        self.close_filter(true);
        self.services.close_field(true);
        self.view = View::Credentials;
        if !self.creds.loaded() && !self.creds.busy() {
            if let Some(a) = api {
                self.creds.request(a.creds_list());
            }
        }
        // QA-2403: the greyed `+ Add` takes the click and says why and
        // what would make it work (the whole plain reason, never a cut
        // D-Bus string); it needs no engine to say so.
        if cmd == TargetCmd::CredAdd && self.creds.unavailable() {
            let (line, _) = creds::status_line(self.creds.status.as_ref(), 200);
            let why = line
                .trim_start_matches("! ")
                .trim_start_matches("Keychain unavailable · ");
            cx.toast_keys(
                format!(
                    "Can't add a credential: {why} · start a keychain (gnome-keyring, \
                     KeePassXC with Secret Service, KWallet), then {{target.creds.recheck}} \
                     checks again"
                ),
                ToastLevel::Warn,
            );
            return;
        }
        let Some(api) = api else {
            if cmd != TargetCmd::ShowCredentials {
                cx.toast("The engine is still starting · try again", ToastLevel::Info);
            }
            return;
        };
        let selected = self.creds.selected().cloned();
        match cmd {
            TargetCmd::ShowCredentials => {}
            TargetCmd::CredAdd => {
                self.modal = Some(Modal::Cred(Box::default()));
            }
            TargetCmd::CredEdit => match selected {
                Some(r) => self.modal = Some(Modal::Cred(Box::new(creds::CredForm::edit(&r)))),
                None => cx.toast("Select a credential first", ToastLevel::Info),
            },
            TargetCmd::CredRecheck => {
                if !self.creds.busy() {
                    self.creds.request(api.creds_list());
                }
                cx.toast("Checking the keychain…", ToastLevel::Info);
            }
            TargetCmd::CredTest if self.creds.unavailable() => {
                cx.toast_keys(
                    "Keychain unavailable · {target.creds.recheck} checks again",
                    ToastLevel::Warn,
                );
            }
            TargetCmd::CredTest => match selected {
                Some(r) => {
                    self.creds.testing(api.creds_test(r.id));
                    cx.toast("Asking the keychain · it may prompt", ToastLevel::Info);
                }
                None => cx.toast("Select a credential first", ToastLevel::Info),
            },
            TargetCmd::CredDelete => {
                let Some(r) = selected else {
                    cx.toast("Select a credential first", ToastLevel::Info);
                    return;
                };
                let mut dialog = Dialog::destructive(
                    ToolId::Target,
                    "Delete credential?",
                    vec![
                        format!(
                            "{} · {} · {}",
                            columns::clean(&r.label),
                            r.kind.title(),
                            columns::clean(&r.who())
                        ),
                        "Its secret is removed from the OS keychain. Actions that used it ask for another one.".to_owned(),
                    ],
                    ("deletes", "keeps it"),
                    "Delete",
                    Action::Target(TargetCmd::CredDelete),
                );
                // QA-181: the sentence wraps inside the dialog's padding.
                dialog.paragraphs = true;
                self.pending.ask(&dialog, Pending::DeleteCred(r.id));
                cx.request(AppRequest::Confirm(Box::new(dialog)));
            }
            _ => {}
        }
    }

    /// What a credential info dialog of `Run ▸` asked for (UX §16.1
    /// fix-now 5).
    fn info_follow(&mut self, f: run::InfoFollow, api: Option<&dyn TargetApi>, cx: &mut ToolCx) {
        use run::InfoFollow;
        match f {
            InfoFollow::OpenCredentials => {
                self.creds_command(TargetCmd::ShowCredentials, api, cx);
            }
            InfoFollow::AddCredential { hosts, host, kind } => {
                self.creds_command(TargetCmd::ShowCredentials, api, cx);
                let mut form = creds::CredForm::with_hosts(&hosts);
                form.for_host = Some(host);
                if let Some(k) = kind {
                    form.kind = k;
                }
                self.modal = Some(Modal::Cred(Box::new(form)));
            }
            InfoFollow::ChooseWordlist { name, replace } => {
                self.wordlist_for = Some((name, replace));
                self.modal = Some(Modal::Path(Box::new(PathPrompt::wordlist())));
            }
            InfoFollow::EditCredential { id, field } => {
                self.creds_command(TargetCmd::ShowCredentials, api, cx);
                // The Run rows came from the same list the view holds once
                // it has loaded; until then, ask and say so.
                match self.creds.refs.iter().position(|r| r.id == id) {
                    Some(i) => {
                        self.creds.list.selected = Some(i);
                        let mut form = self
                            .creds
                            .refs
                            .get(i)
                            .map(creds::CredForm::edit)
                            .unwrap_or_default();
                        form.focus(field);
                        self.modal = Some(Modal::Cred(Box::new(form)));
                    }
                    None => cx.toast_keys(
                        "Loading credentials · pick it in the list, then {target.creds.edit}",
                        ToastLevel::Info,
                    ),
                }
            }
        }
    }

    /// Saves the open credential form (the reply closes it).
    fn submit_cred(&mut self, api: Option<&dyn TargetApi>, cx: &mut ToolCx) {
        let Some(Modal::Cred(form)) = self.modal.as_mut() else {
            return;
        };
        let (draft, secret) = match form.build() {
            Ok(v) => v,
            Err((field, e)) => {
                form.focus(field);
                form.error = Some((field, e));
                return;
            }
        };
        let Some(api) = api else {
            cx.toast("The engine is still starting · try again", ToastLevel::Info);
            return;
        };
        let req = match (form.editing, secret) {
            (Some(id), secret) => api.creds_update(id, draft, secret),
            (None, Some(secret)) => api.creds_add(draft, secret),
            (None, None) => return,
        };
        form.waiting = Some(req);
        self.creds.saving(req);
    }

    /// A `Creds` reply.
    fn on_creds(
        &mut self,
        request: RequestId,
        result: &Result<crate::engine::creds::CredsReply, String>,
        cx: &mut ToolCx,
    ) {
        use creds::ReplyEffect;
        match self.creds.on_reply(request, result) {
            ReplyEffect::NotOurs => return,
            ReplyEffect::Changed(toast) => {
                if let Some(t) = toast {
                    cx.toast(t, ToastLevel::Success);
                }
            }
            ReplyEffect::Saved(t) => {
                let mut toast = t;
                if let Some(Modal::Cred(f)) = &self.modal {
                    if f.waiting == Some(request) {
                        // Opened from a `needs credentials` row: say it
                        // can run now (UX §16.1 fix-now 5).
                        if let (None, Some(host), Some(r)) =
                            (f.editing, &f.for_host, self.creds.selected())
                        {
                            toast = format!(
                                "Added {} · Run ▸ on {host} can use it",
                                columns::fit(&columns::clean(&r.label), 24)
                            );
                        }
                        self.modal = None;
                    }
                }
                cx.toast(toast, ToastLevel::Success);
            }
            ReplyEffect::SaveFailed(e) => match self.modal.as_mut() {
                Some(Modal::Cred(f)) if f.waiting == Some(request) => {
                    f.waiting = None;
                    let field = f.focus;
                    f.error = Some((field, e));
                }
                _ => cx.toast(columns::fit(&e, 42), ToastLevel::Error),
            },
            ReplyEffect::Failed(e) => cx.toast(columns::fit(&e, 42), ToastLevel::Error),
        }
        // The Run rows list the credentials.
        self.run.invalidate();
    }

    fn creds_menu(&self) -> Menu {
        let any = self.creds.selected().is_some();
        let down = self.creds.unavailable();
        let mut items: Vec<Entry> = Vec::new();
        if down {
            items.push(
                Item::new(Action::Target(TargetCmd::CredRecheck))
                    .label("Check again")
                    .into(),
            );
        }
        items.push(
            Item::new(Action::Target(TargetCmd::CredAdd))
                .label("Add…")
                .enabled_if(!down, NO_KEYCHAIN)
                .into(),
        );
        items.push(
            Item::new(Action::Target(TargetCmd::CredEdit))
                .label("Edit…")
                .enabled_if(any, NO_CRED)
                .into(),
        );
        let test = Item::new(Action::Target(TargetCmd::CredTest)).label("Test unlock");
        items.push(if down {
            test.enabled_if(false, NO_KEYCHAIN).into()
        } else {
            test.enabled_if(any, NO_CRED).into()
        });
        items.push(Entry::Separator);
        items.push(
            Item::new(Action::Target(TargetCmd::CredDelete))
                .label("Delete…")
                .enabled_if(any, NO_CRED)
                .into(),
        );
        Menu::new(items)
    }

    // ---- services (S2) ---------------------------------------------------

    /// A Services command; it shows the Services view first (Show in Site
    /// map then moves on to the site map).
    fn services_command(&mut self, cmd: TargetCmd, api: Option<&dyn TargetApi>, cx: &mut ToolCx) {
        self.close_filter(true);
        self.view = View::Services;
        // L6: the discovered-URL table's own commands, and the ones it
        // takes over while it has the keys.
        if self.urls_command(cmd, api, cx) {
            return;
        }
        let s = &mut self.services;
        match cmd {
            TargetCmd::ShowServices => {
                if let (false, false, Some(a)) = (s.loaded(), s.busy(), api) {
                    s.request_load(a);
                }
            }
            TargetCmd::ServicesImport => {
                s.close_field(true);
                self.modal = Some(Modal::Path(Box::new(PathPrompt::scan())));
            }
            TargetCmd::ServicesScan => {
                s.close_field(true);
                self.scans.refresh(api);
                let scope = self.current_scope(api);
                self.modal = Some(Modal::Scan(Box::new(scan::ScanForm::new(&scope))));
            }
            TargetCmd::RescanHost(k) => self.rescan_host(k, api, cx),
            TargetCmd::ServicesReload => match api {
                Some(a) => {
                    s.request_load(a);
                    cx.toast("Reloading services", ToastLevel::Info);
                }
                None => cx.toast("The engine is still starting · try again", ToastLevel::Info),
            },
            TargetCmd::ServicesExpand => s.expand(),
            TargetCmd::ServicesCollapse => s.collapse(),
            TargetCmd::ServicesExpandAll => {
                s.expand_all();
            }
            TargetCmd::ServicesCollapseAll => s.collapse_all(),
            TargetCmd::ServicesFilter(t) => {
                if t == ServiceToggle::Clear {
                    s.field_before.clear();
                    if let Some(f) = s.field.as_mut() {
                        *f = LineInput::default();
                    }
                }
                s.toggle_filter(t);
                // Tools' reading: no include rule, nothing is in scope.
                if t == ServiceToggle::InScope && s.filter.in_scope && s.scope().is_empty() {
                    cx.toast("No include rule · add one in Scope", ToastLevel::Info);
                }
            }
            TargetCmd::ServicesOnlyName => {
                if !s.only_name() {
                    cx.toast("Select a service with a name first", ToastLevel::Info);
                }
            }
            TargetCmd::ServicesShowInSiteMap => self.show_in_site_map(cx),
            // Only an address or a validated name is ever copied; a host
            // with neither (only a crafted project has one) copies nothing.
            TargetCmd::ServicesCopyHost => match s.selection() {
                (Some(h), _) if svc_text::host_name(h).is_empty() => {
                    cx.toast(NO_COPYABLE_NAME, ToastLevel::Info);
                }
                (Some(h), _) => cx.request(AppRequest::Copy {
                    text: svc_text::host_name(h),
                    what: "host",
                }),
                _ => cx.toast("Select a host or service first", ToastLevel::Info),
            },
            TargetCmd::ServicesCopyName => match s.selection() {
                (Some(h), _) => match svc_text::tool_name(h) {
                    Some((name, _)) => cx.request(AppRequest::Copy {
                        text: name,
                        what: "name",
                    }),
                    None => cx.toast("This host has no name tools target", ToastLevel::Info),
                },
                _ => cx.toast("Select a host or service first", ToastLevel::Info),
            },
            TargetCmd::ServicesCopyHostPort => match s.selection() {
                (Some(h), Some(_)) if svc_text::host_name(h).is_empty() => {
                    cx.toast(NO_COPYABLE_NAME, ToastLevel::Info);
                }
                (Some(h), Some(v)) => cx.request(AppRequest::Copy {
                    text: svc_text::host_port(h, v),
                    what: "host:port",
                }),
                _ => cx.toast("Select a service first", ToastLevel::Info),
            },
            TargetCmd::ServicesShowImport(id) => {
                // Read again (the import may have just landed), then show
                // its hosts (`Services::show_import`).
                s.close_field(true);
                self.services_panes.set_focus(SVC_TREE);
                let id = hexe_core::assets::ImportId(id);
                match api {
                    Some(a) => {
                        self.services.reveal = Some(id);
                        self.services.revealed = None;
                        self.services.request_load(a);
                    }
                    None => {
                        self.services.show_import(id);
                    }
                }
            }
            TargetCmd::ServicesToggleRow(i) => {
                s.close_field(true);
                self.services_panes.set_focus(SVC_TREE);
                self.services
                    .toggle(usize::try_from(i).unwrap_or(usize::MAX));
            }
            TargetCmd::ServicesExampleRequest => self.example_request(cx),
            TargetCmd::ServicesReplayHits => self.ask_replay(None, api, cx),
            TargetCmd::ServicesStopReplay => self.stop_replay(api, cx),
            TargetCmd::ServicesTlsFinding => self.tls_finding(cx),
            TargetCmd::ServicesSmbFinding => self.smb_finding(cx),
            TargetCmd::ServicesCopyHostsLine => self.copy_hosts_line(false, api, cx),
            TargetCmd::ServicesCopyHostsCommand => self.copy_hosts_line(true, api, cx),
            TargetCmd::ServicesBatch => {
                s.close_field(true);
                if !s.loaded() {
                    if let (false, Some(a)) = (s.busy(), api) {
                        s.request_load(a);
                    }
                    cx.toast("Services are loading · try again", ToastLevel::Info);
                    return;
                }
                // ST0.d (QA-2776): the services the Map's own filter shows.
                let Some(shown) = self.surface.shown_services(&self.tree.filter) else {
                    self.surface_rebuild(api, Some(cx));
                    cx.toast("The Map is updating · try again", ToastLevel::Info);
                    return;
                };
                let svc = &self.services;
                let pairs: Vec<(hexe_core::assets::Host, hexe_core::assets::Service)> = shown
                    .iter()
                    .filter_map(|id| {
                        let s = svc.service(*id)?;
                        Some((svc.host(s.host_id)?.clone(), s.clone()))
                    })
                    .collect();
                let in_scope = |h: &hexe_core::assets::Host| {
                    svc.host_scope(h) == hexe_core::scope::ScopeStatus::InScope
                };
                let filter = self.tree.filter.describe_services();
                self.batch.start(pairs, filter, in_scope, api, cx);
            }
            TargetCmd::BatchPick(n) => self.batch_pick(batch::Source::Shown, n, api, cx),
            TargetCmd::BatchHost(n) => match self.services.selection() {
                (Some(h), None) => {
                    let source = batch::Source::Host(h.id);
                    self.batch_pick(source, n, api, cx);
                }
                _ => cx.toast("Select a host in Services first", ToastLevel::Info),
            },
            TargetCmd::ServicesBatchStop => self.batch.stop(api, cx),
            _ => {}
        }
    }

    /// A batch choice was picked (L10): prepared on every service, or a
    /// disabled one explains itself (a missing tool: the install dialog).
    fn batch_pick(
        &mut self,
        source: batch::Source,
        n: u16,
        api: Option<&dyn TargetApi>,
        cx: &mut ToolCx,
    ) {
        let Err(b) = self.batch.pick(source, n, api, cx) else {
            return;
        };
        match self.services.selection().0.cloned() {
            Some(host) if matches!(b.why, hexe_core::actions::BlockReason::ToolMissing { .. }) => {
                let (d, button) = run::blocked_dialog(&b.label, &b.tool, &b.why, &host, None);
                self.run.show_info(d, button, cx);
            }
            _ => cx.toast(
                format!("Not run · {}", run::short_reason(&b.why)),
                ToastLevel::Info,
            ),
        }
    }

    /// The scan form's Enter (L9): the selected profile on the typed
    /// targets; a refusal stays in the form.
    fn review_scan(&mut self, api: Option<&dyn TargetApi>, cx: &mut ToolCx) {
        let Some(Modal::Scan(form)) = self.modal.as_ref() else {
            return;
        };
        // QA-371: a pasted list bigger than the field's cap is cut, often
        // mid-address. Say so plainly rather than validating the cut-off
        // token (which read as an "invalid target").
        if form.target.truncated() {
            if let Some(Modal::Scan(f)) = self.modal.as_mut() {
                f.waiting = false;
                f.error = Some(scan::too_long_error());
            }
            return;
        }
        let (profile, targets) = (form.selected(), form.targets());
        let scope = self.current_scope(api);
        let start = self.scans.start(profile, targets, None, scope, api, cx);
        self.scan_started(start, cx);
    }

    /// `Rescan host ▸` row `k` (L9): that profile on the selected host's
    /// addresses.
    fn rescan_host(&mut self, k: u8, api: Option<&dyn TargetApi>, cx: &mut ToolCx) {
        let Some(profile) = hexe_core::actions::SCAN_PROFILES.get(usize::from(k)) else {
            return;
        };
        let Some(host) = self.services.selection().0.cloned() else {
            cx.toast("Select a host in Services first", ToastLevel::Info);
            return;
        };
        let targets = hexe_core::actions::host_targets(&host);
        if targets.is_empty() {
            cx.toast("This host has no address to scan", ToastLevel::Info);
            return;
        }
        let scope = self.current_scope(api);
        let start = self
            .scans
            .start(profile, targets, Some(host.id), scope, api, cx);
        self.scan_started(start, cx);
    }

    /// Where a scan run got to (L9): the confirm is up (the form closes),
    /// nmap is being looked up (the form says so), nmap is missing (the
    /// usual install dialog), or why not (in the form, else a toast).
    fn scan_started(&mut self, start: scan::Start, cx: &mut ToolCx) {
        let form = match self.modal.as_mut() {
            Some(Modal::Scan(f)) => Some(f),
            _ => None,
        };
        match start {
            scan::Start::Asked if self.scans.is_waiting() => {
                if let Some(f) = form {
                    f.waiting = true;
                    f.error = None;
                }
            }
            scan::Start::Asked => {
                if form.is_some() {
                    self.modal = None;
                }
            }
            scan::Start::Refused(why) => match form {
                Some(f) => {
                    f.waiting = false;
                    f.error = Some(why);
                }
                // `192.0.2.20 is excluded from scope` fits a toast whole.
                None => cx.toast(
                    columns::fit(
                        why.strip_suffix(" · will not run").unwrap_or(&why),
                        run::TOAST_TEXT,
                    ),
                    ToastLevel::Warn,
                ),
            },
            scan::Start::Missing(hint) => {
                if form.is_some() {
                    self.modal = None;
                }
                let why = hexe_core::actions::BlockReason::ToolMissing {
                    tool: "nmap".to_owned(),
                    hint,
                };
                let (d, (text, what)) = run::info_dialog("nmap", "nmap", &why, ToolId::Target);
                self.run.show_info(d, run::InfoButton::Copy(text, what), cx);
            }
        }
    }

    /// Send example request to Recast (S5, L7): the selected HTTP
    /// service's `/` opens in a new Recast tab through the same session
    /// template builder as a discovered URL ([`Action::SendUrlToRecast`]);
    /// nothing is sent (rule 9).
    fn example_request(&self, cx: &mut ToolCx) {
        match self.services.selection() {
            (Some(h), Some(s)) => match hexe_core::actions::example_url(h, s) {
                Ok(url) => cx.request(AppRequest::Run(Box::new(Action::SendUrlToRecast {
                    url,
                    host_id: h.id,
                    method: None,
                }))),
                Err(hexe_core::actions::BlockReason::NotApplicable) => {
                    cx.toast("Not an HTTP service", ToastLevel::Info);
                }
                Err(why) => cx.toast(
                    format!(
                        "No example request · {}",
                        columns::fit(&why.to_string(), 26)
                    ),
                    ToastLevel::Info,
                ),
            },
            _ => cx.toast("Select an HTTP service first", ToastLevel::Info),
        }
    }

    /// Stop replaying ffuf hits (L7, S5 fold F1): cancels the selected
    /// service's running replay; its done toast says `Stopped · sent N`.
    fn stop_replay(&mut self, api: Option<&dyn TargetApi>, cx: &mut ToolCx) {
        let Some(svc) = self.services.selection().1 else {
            cx.toast("Select a service first", ToastLevel::Info);
            return;
        };
        let id = svc.id;
        if !self.services.is_replaying(id) {
            cx.toast("No replay runs for this service", ToastLevel::Info);
            return;
        }
        match api {
            Some(a) if a.assets_stop_replay(id) => {
                cx.toast("Stopping the replay…", ToastLevel::Info);
            }
            // Not started yet on the engine side, or already done: the
            // reply arrives anyway.
            _ => cx.toast("The replay is ending", ToastLevel::Info),
        }
    }

    /// Replay ffuf hits (S5): asks first, naming how many URLs go out, how
    /// long that takes and how many the scope or the cap skips; the engine
    /// plans again against the scope as it is when the answer comes.
    fn ask_replay(&mut self, only: Option<Vec<i64>>, api: Option<&dyn TargetApi>, cx: &mut ToolCx) {
        let id = match (&self.services.urls, self.services.selection().1) {
            (Some(t), _) if only.is_some() => t.service,
            (_, Some(svc)) => svc.id,
            _ => {
                cx.toast("Select a service first", ToastLevel::Info);
                return;
            }
        };
        // One replay per service at a time, so the pacing holds.
        if self.services.is_replaying(id) {
            cx.toast("Already replaying this service's hits", ToastLevel::Info);
            return;
        }
        let Some(results) = self.services.results(id) else {
            cx.toast("Still loading this service's URLs", ToastLevel::Info);
            return;
        };
        if let Some(e) = &results.error {
            cx.toast(unreadable_results(e), ToastLevel::Warn);
            return;
        }
        if results.urls.is_empty() {
            cx.toast("No URLs to replay · run ffuf first", ToastLevel::Info);
            return;
        }
        if api.is_none() {
            cx.toast("The engine is still starting · try again", ToastLevel::Info);
            return;
        }
        let scope = self.current_scope(api);
        let subset: Vec<hexe_core::assets::DiscoveredUrl>;
        let list = match &only {
            Some(ids) => {
                // A set, not `Vec::contains`: this runs on the UI thread
                // with up to 10 000 marks against 10 000 URLs.
                let ids: std::collections::HashSet<i64> = ids.iter().copied().collect();
                subset = results
                    .urls
                    .iter()
                    .filter(|u| ids.contains(&u.id))
                    .cloned()
                    .collect();
                if subset.is_empty() {
                    cx.toast("Select or mark URLs to replay", ToastLevel::Info);
                    return;
                }
                &subset[..]
            }
            None => &results.urls[..],
        };
        let plan = hexe_core::actions::plan_replay(list, &scope);
        use hexe_core::actions::ReplaySkip;
        let out = plan.skipped_for(ReplaySkip::OutOfScope);
        let excluded = plan.skipped_for(ReplaySkip::Excluded);
        let over = plan.skipped_for(ReplaySkip::OverLimit);
        let as_is = plan.skipped_for(ReplaySkip::NotAsIs);
        let n = plan.items.len();
        if n == 0 {
            let why = if as_is > 0 && out + excluded == 0 {
                "Nothing to replay · open them in Recast".to_owned()
            } else {
                format!("Nothing to replay · {} not in scope", out + excluded)
            };
            cx.toast(why, ToastLevel::Info);
            return;
        }
        let interval = hexe_core::actions::replay::DEFAULT_REPLAY_INTERVAL;
        let mut message = vec![
            format!(
                "hexe sends a GET to each every {} ms ({})",
                interval.as_millis(),
                replay_estimate(n, interval)
            ),
            REPLAY_LOGGER.to_owned(),
        ];
        if out + excluded > 0 {
            message.push(format!("Skipped: {out} not in scope, {excluded} excluded"));
        }
        if as_is > 0 {
            message.push(format!(
                "Skipped: {as_is} only an API description names (open them in Recast)"
            ));
        }
        // Its own line: appended to the Skipped one it is cut at 80×24.
        if over > 0 {
            message.push(format!(
                "Not sent: {} over the {} cap",
                thousands(over),
                hexe_core::actions::replay::MAX_REPLAY
            ));
        }
        // L7 UX review 2: where the session would go, next to the box.
        let origins = plan.origins();
        if let Some((scheme, host, port)) = origins.first() {
            let first = hexe_core::net::Target::new(*scheme, host.clone(), *port).to_string();
            let more = match origins.len() {
                0 | 1 => String::new(),
                k => format!(" +{}", k - 1),
            };
            // Second, under the pacing: a dialog keeps four lines, and
            // this one must never be the one left out; the Logger line
            // gives way instead (the toasts name Logger too).
            message.insert(
                1,
                format!(
                    "Real traffic with your session goes to {}{more}",
                    fit_target(&svc_text::esc(&first), WRAPPED)
                ),
            );
            if message.len() > 4 {
                message.retain(|m| m != REPLAY_LOGGER);
            }
        }
        let plural = if n == 1 { "" } else { "s" };
        let (title, action) = match &only {
            Some(_) => (
                format!("Replay {n} selected URL{plural} through hexe?"),
                Action::Target(TargetCmd::UrlsReplaySelected),
            ),
            None => (
                format!("Replay {n} ffuf hit{plural} through hexe?"),
                Action::Target(TargetCmd::ServicesReplayHits),
            ),
        };
        let mut dialog = Dialog::affirm(
            ToolId::Target,
            title,
            message,
            ("replays them", "cancels"),
            "Replay",
            action,
        )
        .with_check(REPLAY_SESSION);
        // L7 UX review 2: the session line and box are long; wrap rather
        // than cut them.
        dialog.paragraphs = true;
        // L7: ticked when `[target] url_template` carries sessions.
        if let Some(c) = dialog.check.as_mut() {
            c.checked = self.url_template == hexe_core::recast::template::TemplateMode::Session;
        }
        self.pending.ask(&dialog, Pending::Replay(id, only));
        cx.request(AppRequest::Confirm(Box::new(dialog)));
    }

    /// What Create finding takes in the Services view (S5, V3): the
    /// selected service's newest weak sslscan result, prefilled (title,
    /// severity, CWEs, asset, the job as evidence). `Err`: the toast's
    /// reason.
    fn tls_finding_source(&self) -> Result<super::findings::source::FindingSource, &'static str> {
        let (Some(h), Some(svc)) = self.services.selection() else {
            return Err("select a service with a TLS scan");
        };
        let Some(results) = self.services.results(svc.id) else {
            return Err("still loading this service's results");
        };
        if results.error.is_some() {
            return Err("can't read this service's results");
        }
        let Some(rec) = results.weak_tls() else {
            return Err(if results.tls.is_empty() {
                "no TLS scan yet · run sslscan first"
            } else {
                "the last TLS scan found nothing weak"
            });
        };
        let host = svc_text::host_name(h);
        let at = hexe_core::assets::TlsFindingTarget {
            host: host.clone(),
            port: svc.port,
            service: svc_text::service_name(svc),
        };
        let draft = rec
            .finding_draft(&at, "")
            .ok_or("the last TLS scan found nothing weak")?;
        let target = hexe_core::net::Target::new(hexe_core::net::Scheme::Https, host, svc.port);
        Ok(super::findings::source::FindingSource::job(
            rec.job_id.0,
            "sslscan run".to_owned(),
            target,
            draft,
        ))
    }

    /// Create finding from TLS result (S5): straight through Findings' own
    /// create path, as V3's Create finding from this (`Alt+F`) does: no
    /// confirm (the draft can be edited, duplicate hints catch repeats).
    /// The hosts-file line of the selection (playtest I3): the host's
    /// scanned address and the names of the newest TLS result's
    /// certificate (the selected service's; on a host row, the first of
    /// its services that has one). `Err`: the toast's reason.
    fn hosts_line(&self) -> Result<hexe_core::assets::hosts_line::HostsLine, String> {
        use hexe_core::assets::hosts_line::{cert_names, HostsLine};
        let (Some(h), svc) = self.services.selection() else {
            return Err("select a service with a TLS scan".to_owned());
        };
        let cert_of = |id| {
            self.services
                .results(id)
                .and_then(|r| r.tls.first())
                .and_then(|rec| rec.result.cert.as_ref())
        };
        let cert = match svc {
            Some(s) => cert_of(s.id),
            None => self.services.services_of(h.id).find_map(|s| cert_of(s.id)),
        };
        let Some(cert) = cert else {
            return Err("no TLS scan with a certificate yet · run sslscan first".to_owned());
        };
        // The scanned address, never a name: the line maps names to it.
        let Some(address) = h.addresses.first() else {
            return Err("this host has no scanned address".to_owned());
        };
        let names = cert_names(cert);
        HostsLine::new(*address, names.iter().map(String::as_str)).map_err(|e| e.to_string())
    }

    fn tls_finding(&mut self, cx: &mut ToolCx) {
        match self.tls_finding_source() {
            Ok(src) => cx.request(AppRequest::CreateFinding(Box::new(src))),
            Err(why) => cx.toast(sentence(why), ToastLevel::Info),
        }
    }

    /// What Create finding from SMB result takes (S7): the selected
    /// service's SMB results folded over every nxc run, prefilled (title,
    /// worst severity, CWEs, asset, the run of the worst issue as
    /// evidence). `Err`: the toast's reason.
    fn smb_finding_source(&self) -> Result<super::findings::source::FindingSource, &'static str> {
        let (Some(h), Some(svc)) = self.services.selection() else {
            return Err("select a service with an SMB result");
        };
        let Some(results) = self.services.results(svc.id) else {
            return Err("still loading this service's results");
        };
        if results.error.is_some() {
            return Err("can't read this service's results");
        }
        if results.smb.is_empty() {
            return Err(NO_SMB_RESULT);
        }
        let host = svc_text::host_name(h);
        let draft = results
            .smb
            .finding_draft(svc.id, &host, svc.port, "")
            .ok_or(SMB_NOTHING_RISKY)?;
        let job = results.smb.issues().first().map_or(0, |i| i.job_id.0);
        let target = hexe_core::net::Target::new(hexe_core::net::Scheme::Http, host, svc.port);
        Ok(super::findings::source::FindingSource::job(
            job,
            "nxc run".to_owned(),
            target,
            draft,
        ))
    }

    /// Create finding from SMB result (S7): as the TLS one, through
    /// Findings' own create path with no confirm.
    fn smb_finding(&mut self, cx: &mut ToolCx) {
        match self.smb_finding_source() {
            Ok(src) => cx.request(AppRequest::CreateFinding(Box::new(src))),
            Err(why) => cx.toast(sentence(why), ToastLevel::Info),
        }
    }

    /// Copy URL in the Services view: the selected HTTP service's URL.
    fn copy_service_url(&self, cx: &mut ToolCx) {
        match self.services.selection() {
            (Some(h), Some(s)) => match svc_text::service_url(h, s) {
                Some(url) => cx.request(AppRequest::Copy {
                    text: url,
                    what: "URL",
                }),
                None => cx.toast("Not an HTTP service", ToastLevel::Info),
            },
            _ => cx.toast("Select an HTTP service first", ToastLevel::Info),
        }
    }

    /// Shows the selected HTTP service's origin in the site map (the first
    /// of its addresses and validated names that has one), clearing site
    /// map filters that hide it.
    fn show_in_site_map(&mut self, cx: &mut ToolCx) {
        let origins = match self.services.selection() {
            (Some(h), Some(s)) if svc_text::is_http(s) => svc_text::origins(h, s),
            (Some(_), Some(_)) => {
                cx.toast("Not an HTTP service", ToastLevel::Info);
                return;
            }
            _ => {
                cx.toast("Select an HTTP service first", ToastLevel::Info);
                return;
            }
        };
        let found = origins
            .into_iter()
            .find(|o| self.tree.map().locate(o, "").is_some());
        match found {
            Some(o) => {
                // The service's row on the Map (its paths are below it); a
                // Map filter that would hide it clears first.
                self.close_filter(true);
                if self.tree.filter.is_active() {
                    self.tree.toggle_filter(TreeToggle::Clear);
                }
                let api = api_of(cx);
                let node = hexe_core::graph::NodeId::Service {
                    host: o.host.clone(),
                    port: o.port,
                };
                self.show_node(node, api.as_ref().map(|a| a as &dyn TargetApi), cx);
            }
            None => cx.toast(
                "Not in the site map yet · browse it first",
                ToastLevel::Info,
            ),
        }
    }

    /// Keys of the Services view.
    fn services_dispatch(&mut self, action: &Action, cx: &mut ToolCx) -> bool {
        if self.urls_on() && self.urls_dispatch(action, cx) {
            return true;
        }
        let focus = self.services_panes.focus();
        let s = &mut self.services;
        if focus == SVC_TREE && s.field.is_some() {
            return match action {
                Action::Key(chord) => {
                    use crate::keymap::chord::Key;
                    if chord.mods == crate::keymap::Mods::NONE {
                        match chord.key {
                            Key::Enter => {
                                s.close_field(true);
                                return true;
                            }
                            Key::Up | Key::Down => {
                                s.move_by(if chord.key == Key::Up { -1 } else { 1 });
                                return true;
                            }
                            _ => {}
                        }
                    }
                    let Some(field) = s.field.as_mut() else {
                        return false;
                    };
                    match field.key(chord) {
                        Some(changed) => {
                            if changed {
                                let text = field.text().to_owned();
                                s.set_text(&text);
                            }
                            true
                        }
                        None => false,
                    }
                }
                Action::Paste(text) => {
                    let first = text.lines().next().unwrap_or_default();
                    if let Some(f) = s.field.as_mut() {
                        f.insert_str(first);
                        let t = f.text().to_owned();
                        s.set_text(&t);
                    }
                    true
                }
                Action::Cancel => {
                    s.close_field(false);
                    true
                }
                Action::Confirm => {
                    s.close_field(true);
                    true
                }
                _ => false,
            };
        }
        if *action == Action::Search {
            self.services_panes.set_focus(SVC_TREE);
            self.services.open_field();
            return true;
        }
        if focus == SVC_DETAIL {
            let page = i64::from(s.detail_area.0.max(1));
            let delta = match action {
                Action::ScrollUp => -1,
                Action::ScrollDown => 1,
                Action::PageUp => -page,
                Action::PageDown => page,
                Action::ScrollTop => i64::MIN / 2,
                Action::ScrollBottom => i64::MAX / 2,
                _ => return false,
            };
            let lines = services::render::detail_lines(self, self.services.detail_area.1).len();
            self.services.detail_scroll_by(delta, lines);
            return true;
        }
        match action {
            Action::ScrollUp => s.move_by(-1),
            Action::ScrollDown => s.move_by(1),
            Action::PageUp => s.page_by(-1),
            Action::PageDown => s.page_by(1),
            Action::ScrollTop => s.select(0),
            Action::ScrollBottom => s.select(usize::MAX),
            Action::Confirm => match s.selected() {
                // L6: the URLs row opens the table.
                Some(_) if self.tree_row_opens_urls(cx) => {}
                Some(i) => self.services.toggle(i),
                None => return false,
            },
            _ => return false,
        }
        true
    }

    /// The menu for the Services selection.
    fn services_menu(&self) -> Menu {
        use self::services::menu;
        let m = self.services_menu_rows();
        // L10 UX §15.32 #1: while a batch runs every Services menu starts
        // with its Stop row (the view menu has it in place of the Run row).
        match (self.services.selection(), self.batch.running_tool()) {
            ((Some(_), _), Some(tool)) => {
                let mut entries = vec![menu::stop_row(tool), Entry::Separator];
                entries.extend(m.entries().iter().cloned());
                Menu::new(entries)
            }
            _ => m,
        }
    }

    /// [`Self::services_menu`] without the running batch's Stop row.
    fn services_menu_rows(&self) -> Menu {
        use self::services::menu;
        match self.services.selection() {
            (Some(h), Some(s)) => menu::service_menu(
                h,
                s,
                vec![
                    self.run.group(h, s),
                    menu::result_rows(
                        s,
                        self.services.results(s.id),
                        self.services.is_replaying(s.id),
                    ),
                    menu::scope_rows(!self.undo.is_empty()),
                ],
                menu::SERVICE_HOOKS,
            ),
            (Some(h), None) => {
                let reason = match hexe_core::actions::host_targets(h).is_empty() {
                    true => Some(scan::NO_ADDRESS),
                    false => self.scans.row_reason(),
                };
                let http = self
                    .services
                    .services_of(h.id)
                    .filter(|s| svc_text::is_http(s))
                    .count();
                menu::host_menu(
                    h,
                    menu::scope_rows(!self.undo.is_empty()),
                    scan::rescan_rows(reason),
                    self.batch.host_group(h, http),
                )
            }
            _ => menu::view_menu(!self.services.hosts().is_empty(), self.batch.running_tool()),
        }
    }

    /// Run action on service… (palette): the selected service's menu,
    /// opened at its `Run ▸` row, as `M-M` would.
    fn open_run_menu(&mut self, cx: &mut ToolCx) {
        if self.view != View::Services || self.services.selection().1.is_none() {
            cx.toast(run::NO_SERVICE_SELECTED, ToastLevel::Info);
            return;
        }
        let api = api_of(cx);
        self.menu_refresh(api.as_ref().map(|a| a as &dyn TargetApi));
        // The service's menu, also from the URL table (L6, `r`).
        let mut m = self.services_menu();
        m.chain = self.focus_chain();
        m.target = Some(MenuTarget::Keyboard);
        m.select_first();
        cx.request(AppRequest::OpenOverlay(Box::new(
            crate::app::Overlay::Menu(m),
        )));
    }

    /// A menu is opening over Services (QA-145): the Run rows are asked
    /// for again, so a tool installed or a wordlist created since shows.
    pub fn menu_refresh(&mut self, api: Option<&dyn TargetApi>) {
        if self.view != View::Services {
            return;
        }
        // L9: `Rescan host ▸` says whether nmap is installed.
        self.scans.refresh(api);
        // L10: the host's `Run on this host's HTTP services ▸` rows.
        if let (Some(h), None) = self.services.selection() {
            let h = h.clone();
            let svcs: Vec<hexe_core::assets::Service> =
                self.services.services_of(h.id).cloned().collect();
            let in_scope = self.services.host_scope(&h) == hexe_core::scope::ScopeStatus::InScope;
            self.batch.want_host(&h, svcs, in_scope, true, api);
        }
        if let (Some(h), Some(s)) = self.services.selection() {
            let (h, s) = (h.clone(), s.clone());
            self.run_menu_for = Some((h.id, s.id));
            self.run.refresh(&h, &s, api);
        } else {
            self.run_menu_for = None;
        }
    }

    /// The answer to a wordlist prompt's path check (L3): a usable file is
    /// saved as the `[wordlists]` entry through the J5 writer; otherwise
    /// the prompt says why and stays open.
    fn on_wordlist_checked(
        &mut self,
        request: RequestId,
        result: &Result<std::path::PathBuf, &'static str>,
        cx: &mut ToolCx,
    ) {
        let Some(Modal::Path(p)) = self.modal.as_mut() else {
            return;
        };
        if p.kind != PathKind::Wordlist || p.waiting != Some(request) {
            return;
        }
        p.waiting = None;
        match result {
            Err(why) => p.error = Some(format!("Not a wordlist · {why}")),
            Ok(path) => {
                let Some((name, replace)) = self.wordlist_for.take() else {
                    self.modal = None;
                    return;
                };
                let Some(path) = path.to_str() else {
                    p.error = Some("Not a wordlist · the path is not UTF-8".to_owned());
                    self.wordlist_for = Some((name, replace));
                    return;
                };
                let path = path.to_owned();
                self.modal = None;
                cx.request(AppRequest::SaveWordlist {
                    name,
                    path,
                    replace,
                });
            }
        }
    }

    /// Closes the filter field: `keep` keeps the text (Enter, blur), else
    /// the text it opened with comes back (Esc).
    fn close_filter(&mut self, keep: bool) {
        if self.filter.take().is_some() && !keep {
            let before = std::mem::take(&mut self.filter_before);
            self.tree.set_text(&before);
        }
    }

    fn open_filter(&mut self) {
        self.view = View::SiteMap;
        self.filter_before = self.tree.filter.text.clone();
        self.filter = Some(LineInput::with_text(&self.tree.filter.text));
    }

    /// Copy URL and Send to Recast of the selected service, and the open
    /// URL table's row verbs.
    fn row_action(&mut self, action: &Action, cx: &mut ToolCx) -> bool {
        if self.view == View::Scope || self.view == View::Credentials {
            return false;
        }
        if self.urls_on() && self.url_row_action(action, cx) {
            return true;
        }
        match action {
            Action::CopyUrl => self.copy_service_url(cx),
            // S5: Send to Recast is the example request.
            Action::SendToRecast => self.example_request(cx),
            _ => return false,
        }
        true
    }

    /// Pointer actions; they carry their own pane.
    fn pointer(&mut self, action: &Action, api: Option<&dyn TargetApi>, cx: &mut ToolCx) -> bool {
        match action {
            Action::Click(at) | Action::DoubleClick(at) | Action::TripleClick(at) => {
                let double = !matches!(action, Action::Click(_));
                match (self.view, &at.target) {
                    (
                        View::Scope,
                        Some(HitTarget::Row {
                            pane: RULES, row, ..
                        }),
                    ) => {
                        self.rules.selected = usize::try_from(*row).ok();
                        self.rules.clamp(rule_count(self.scope()));
                        if double {
                            self.open_form(None, cx);
                        }
                    }
                    (View::Scope, Some(HitTarget::Pane { .. })) => {}
                    (
                        View::Credentials,
                        Some(HitTarget::Row {
                            pane: CREDS, row, ..
                        }),
                    ) => {
                        self.creds.list.selected = usize::try_from(*row).ok();
                        self.creds.list.clamp(self.creds.refs.len());
                        if double {
                            self.creds_command(TargetCmd::CredEdit, api, cx);
                        }
                    }
                    (View::Credentials, Some(HitTarget::Pane { .. })) => {}
                    (View::Services, Some(HitTarget::Row { pane, row, .. }))
                        if self.services.urls.is_some() && *pane == self.services.table_pane() =>
                    {
                        self.url_click(*row, double, cx);
                    }
                    (
                        View::Services,
                        Some(HitTarget::Row {
                            pane: SVC_TREE,
                            row,
                            ..
                        }),
                    ) => {
                        self.services.close_field(true);
                        self.services_panes.set_focus(SVC_TREE);
                        let i = usize::try_from(*row).unwrap_or(usize::MAX);
                        if double {
                            self.services.select(i);
                            if !self.tree_row_opens_urls(cx) {
                                self.services.toggle(i);
                            }
                        } else {
                            self.services.select(i);
                        }
                    }
                    (View::Services, Some(HitTarget::Pane { pane, .. })) => {
                        if *pane != SVC_TREE {
                            self.services.close_field(true);
                        }
                        if self.services.urls.is_some() && *pane != self.services.table_pane() {
                            self.services.with_urls(|t, _| t.field = None);
                        }
                        self.services_panes.set_focus(*pane);
                    }
                    _ => return false,
                }
                true
            }
            _ => false,
        }
    }

    /// Everything the tool does, with `api` the engine or a fake (tests).
    pub fn handle_with(
        &mut self,
        action: &Action,
        api: Option<&dyn TargetApi>,
        cx: &mut ToolCx,
    ) -> super::Handled {
        use super::Handled;
        let now = cx.now();
        if self.modal.is_some() {
            if matches!(action, Action::Quit | Action::CommandPalette) {
                return Handled::No;
            }
            self.handle_modal(action, api, cx);
            self.rules_into_view();
            self.sync(api, now);
            return Handled::Yes;
        }
        let handled = self.dispatch(action, api, cx);
        // Lens (UA1, MAP-01): the URL table is the Services view's; a move
        // to another view closes it, so it never comes back stale (nor
        // hides the surface's keys) when a row selects a service again.
        if self.view != View::Services && self.services.urls.is_some() {
            self.services.close_urls();
        }
        if self.view == View::Scope && !matches!(action, Action::Scroll { .. }) {
            self.rules_into_view();
        }
        self.sync(api, now);
        if handled {
            Handled::Yes
        } else {
            Handled::No
        }
    }

    fn dispatch(&mut self, action: &Action, api: Option<&dyn TargetApi>, cx: &mut ToolCx) -> bool {
        if let Action::Target(cmd) = action {
            self.command(*cmd, api, cx);
            return true;
        }
        // L7: the app runs it in Recast (the engine builds the session
        // template); Target never answers it itself.
        if matches!(
            action,
            Action::SendUrlToRecast { .. } | Action::SendUrlToRitual { .. }
        ) {
            return false;
        }
        if self.surface_on() {
            if self.surface_dispatch(action, api, cx) {
                return true;
            }
            return self.surface_row_action(action, cx);
        }
        if self.pointer(action, api, cx) {
            return true;
        }
        if matches!(
            action,
            Action::SendToRecast
                | Action::SendToRitual
                | Action::CopyUrl
                | Action::CopyAsCurl
                | Action::CopyAsHttp
        ) {
            return self.row_action(action, cx);
        }
        if matches!(action, Action::FocusNext | Action::FocusPrev) {
            self.close_filter(true);
            self.services.close_field(true);
            let panes = self.panes_mut();
            if *action == Action::FocusNext {
                panes.focus_next();
            } else {
                panes.focus_prev();
            }
            return true;
        }
        if self.view == View::Services {
            return self.services_dispatch(action, cx);
        }
        if self.view == View::Credentials {
            let n = self.creds.refs.len();
            let page = i64::from(self.creds.list.view_rows.max(1));
            let l = &mut self.creds.list;
            match action {
                Action::ScrollUp => l.move_by(-1, n),
                Action::ScrollDown => l.move_by(1, n),
                Action::PageUp => l.move_by(-page, n),
                Action::PageDown => l.move_by(page, n),
                Action::ScrollTop => l.selected = (n > 0).then_some(0),
                Action::ScrollBottom => l.selected = n.checked_sub(1),
                Action::Confirm => self.creds_command(TargetCmd::CredEdit, api, cx),
                _ => return false,
            }
            self.creds_into_view();
            return true;
        }
        if self.view == View::Scope {
            let n = rule_count(self.scope());
            let page = i64::from(self.rules.view_rows.max(1));
            match action {
                Action::ScrollUp => self.rules.move_by(-1, n),
                Action::ScrollDown => self.rules.move_by(1, n),
                Action::PageUp => self.rules.move_by(-page, n),
                Action::PageDown => self.rules.move_by(page, n),
                Action::ScrollTop => self.rules.selected = (n > 0).then_some(0),
                Action::ScrollBottom => self.rules.selected = n.checked_sub(1),
                Action::Confirm => self.open_form(None, cx),
                _ => return false,
            }
            return true;
        }
        // Off the Map only Scope, Credentials and the URL table (above).
        false
    }

    // ---- menus -----------------------------------------------------------

    /// `Undo scope change`, disabled while there is nothing to undo.
    fn undo_entry(&self) -> Entry {
        Item::new(Action::Target(TargetCmd::UndoScope))
            .label("Undo scope change")
            .enabled_if(!self.undo.is_empty(), "nothing to undo")
            .into()
    }

    fn rule_menu(&self) -> Menu {
        let rule = self.selected_rule();
        let any = rule.is_some();
        let toggle = if rule.is_some_and(|(_, _, r)| !r.enabled) {
            "Enable"
        } else {
            "Disable"
        };
        Menu::new(vec![
            Item::new(Action::Target(TargetCmd::RuleEdit))
                .label("Edit…")
                .enabled_if(any, NO_RULE)
                .into(),
            Item::new(Action::Target(TargetCmd::RuleToggle))
                .label(toggle)
                .enabled_if(any, NO_RULE)
                .into(),
            Item::new(Action::Target(TargetCmd::RuleRemove))
                .label("Remove…")
                .enabled_if(any, NO_RULE)
                .into(),
            self.undo_entry(),
            Entry::Separator,
            Item::new(Action::Target(TargetCmd::RuleAddInclude))
                .label("Add include rule…")
                .into(),
            Item::new(Action::Target(TargetCmd::RuleAddExclude))
                .label("Add exclude rule…")
                .into(),
            Entry::Separator,
            Item::new(Action::Target(TargetCmd::Import))
                .label("Import…")
                .into(),
            Item::new(Action::Target(TargetCmd::Export))
                .label("Export…")
                .into(),
        ])
    }

    /// The flat rule index shown on screen line `line` of the rule list
    /// (headers take lines), for menus anchored at the selected rule.
    fn rule_line(&self, i: usize) -> usize {
        let inc = self.scope().include.len();
        // "Include" header (and its "None" / "None enabled" note, shown
        // while no include is enabled), its rules, a blank, "Exclude"
        // header.
        let note = usize::from(self.scope().is_empty());
        if i < inc {
            i + 1 + note
        } else {
            i + 3 + note
        }
    }

    /// Scrolls the rule list so the selected rule is shown.
    /// Keeps the selected credential in view.
    fn creds_into_view(&mut self) {
        let Some(sel) = self.creds.list.selected else {
            return;
        };
        let page = usize::from(self.creds.list.view_rows.max(1));
        let l = &mut self.creds.list;
        if sel < l.offset {
            l.offset = sel;
        } else if sel >= l.offset + page {
            l.offset = sel + 1 - page;
        }
    }

    fn rules_into_view(&mut self) {
        let Some(sel) = self.rules.selected else {
            return;
        };
        // F-KB-03 (ux-loop iter 2): before the first layout the page size
        // is unknown (0); scrolling then to a one-row page hid the
        // `Include (n)` heading on the first draw. The draw clamps later.
        if self.rules.view_rows == 0 {
            return;
        }
        let line = self.rule_line(sel);
        let page = usize::from(self.rules.view_rows);
        if line <= self.rules.offset {
            // Keep the group's header in view with its first rule.
            self.rules.offset = line.saturating_sub(1);
        } else if line >= self.rules.offset + page {
            self.rules.offset = line + 1 - page;
        }
    }
}

/// A pane's own chain, as if no form were open: also for text drawn
/// behind a form (QA-182: the Credentials teaching lines name the list's
/// keys, not the form's).
fn base_chain(t: &Target, pane: usize) -> Vec<Context> {
    let mut chain = match (t.view, pane) {
        (View::Services, p) if t.services.urls.is_some() && p == t.services.table_pane() => {
            match t.services.urls.as_ref().is_some_and(|u| u.field.is_some()) {
                true => vec![Context::TextInput, Context::List, Context::Services],
                false => vec![Context::ServiceUrls, Context::List, Context::Services],
            }
        }
        (View::Services, SVC_TREE) if t.services.field.is_some() => {
            vec![Context::TextInput, Context::List, Context::Services]
        }
        (View::Services, _) => vec![Context::List, Context::Services],
        (View::Scope, _) => vec![Context::List, Context::ScopeRules],
        (View::Credentials, _) => vec![Context::List, Context::Credentials],
        // Off the Map only with the URL table open, which is Services'.
        (View::SiteMap | View::Graph, _) => vec![Context::List, Context::Services],
    };
    chain.push(Context::Target);
    chain
}

/// What the app knows about the Target tab: its title, keymap context,
/// `[layout.target]` key, lens placements and menu rows
/// (`docs/arch/tabs-and-views.md` section 6.3).
pub static DESCRIPTOR: crate::tools::descriptor::TabDescriptor = {
    use crate::action::Action;
    use crate::action::Category;
    use crate::action::TargetCmd;
    use crate::config::schema::SectionId;
    use crate::keymap::Context;
    use crate::shell::lens::Lens;
    use crate::shell::lens::LensView;
    use crate::tools::descriptor::{Count, GoList, LensPlacement, PaletteEntry, TabDescriptor};
    use crate::tools::ToolId;
    use std::borrow::Cow;

    const LENS: &[LensPlacement] = &[
        LensPlacement::home(
            Lens::Map,
            Action::SelectTab(ToolId::Target.tab()),
            Count::Tool,
        ),
        LensPlacement::view(
            Lens::Map,
            LensView::Surface,
            "surface",
            Action::Target(TargetCmd::ShowSiteMap),
        ),
        LensPlacement::view(
            Lens::Map,
            LensView::Scope,
            "scope",
            Action::Target(TargetCmd::ShowScope),
        ),
        LensPlacement::view(
            Lens::Map,
            LensView::Creds,
            "creds",
            Action::Target(TargetCmd::ShowCredentials),
        ),
    ];
    const PALETTE: &[PaletteEntry] = &[PaletteEntry::counted(
        GoList::Tabs,
        3,
        "Target",
        Action::SelectTab(ToolId::Target.tab()),
        Count::Tool,
    )];
    TabDescriptor {
        title: Cow::Borrowed("Target"),
        keymap_context: Some(Context::Target),
        layout_key: Cow::Borrowed("target"),
        category: Some(Category::Target),
        settings_section: Some(SectionId::Wordlists),
        lens: Cow::Borrowed(LENS),
        bench: None,
        palette: Cow::Borrowed(PALETTE),
    }
};

impl ToolView for Target {
    fn id(&self) -> ToolId {
        ToolId::Target
    }

    fn tool_context(&self) -> Option<Context> {
        DESCRIPTOR.keymap_context
    }

    fn tree(&self) -> crate::dispatch::LensTree {
        // ST5: the Map lens (and Target's other views) on the tree.
        nodes::lens_tree(self)
    }

    fn side_page(&self) -> Option<crate::shell::bars::SidePage> {
        // MAP-E2: the hosts stand on the left bar while the Map shows.
        self.page_offered().then(|| crate::shell::bars::SidePage {
            entries: page::ENTRIES.to_vec(),
        })
    }

    fn side_entry(
        &self,
        id: &str,
        at: hexe_core::tree::NodeId,
        resolve: &mut Vec<(hexe_core::tree::NodeId, hexe_core::tree::ActionName, Action)>,
    ) -> Option<hexe_core::tree::NodeSpec> {
        page::entry(self, id, at, resolve)
    }

    fn side_focus(&mut self) -> bool {
        if self.modal.is_some() || !self.page_offered() {
            return false;
        }
        self.card.exchange = false;
        self.surface_panes.set_focus(SURF_TREE);
        self.page.keys = true;
        true
    }

    fn side_item<'a>(
        &'a self,
        id: &str,
        node: &'a crate::tree::Node,
        view: &'a crate::dispatch::View,
        cx: &'a RenderCx<'a>,
    ) -> Option<crate::ui::roles::bar::BarItem<'a>> {
        page::item(self, id, node, view, cx)
    }

    fn panes(&self) -> &PaneSet {
        if self.surface_on() {
            return &self.surface_panes;
        }
        // Off the Map, its views show the URL table (ST0.c).
        match self.view {
            View::SiteMap | View::Services | View::Graph => &self.services_panes,
            View::Scope => &self.scope_panes,
            View::Credentials => &self.creds_panes,
        }
    }

    fn panes_mut(&mut self) -> &mut PaneSet {
        if self.surface_on() {
            return &mut self.surface_panes;
        }
        match self.view {
            View::SiteMap | View::Services | View::Graph => &mut self.services_panes,
            View::Scope => &mut self.scope_panes,
            View::Credentials => &mut self.creds_panes,
        }
    }

    fn pane_rects(&self, area: Rect) -> Vec<Rect> {
        if self.surface_on() {
            return surface_render::pane_rects(self, area, self.level);
        }
        render::pane_rects(self, area)
    }

    fn pane_chain(&self, pane: usize) -> Vec<Context> {
        if self.modal.is_some() {
            return vec![Context::TextInput, Context::Target];
        }
        if self.surface_on() {
            return self.surface_chain(pane);
        }
        base_chain(self, pane)
    }

    fn focused_editor(&self) -> Option<super::FocusedEditor<'_>> {
        // The opened exchange's focused viewer, or the preview's out of
        // its glance (copy, Send to Transmuter).
        let preview =
            self.surface_panes.focus() == SURF_PREVIEW && self.card.preview_panes().is_some();
        if !(self.surface_on() && (self.card.exchange || preview)) || self.modal.is_some() {
            return None;
        }
        let l = self
            .card
            .subject()
            .and_then(|id| self.card.loaded_for(id))?;
        let pane = if self.card.exchange_pane == 0 {
            Some(&l.request)
        } else {
            l.response.as_ref()
        }?;
        Some(super::FocusedEditor {
            editor: pane.editor(),
            context: crate::config::EditorContext::Other,
            stem: "map-exchange",
        })
    }

    fn text_field(&mut self) -> Option<crate::ui::roles::field::TextField<'_>> {
        use crate::ui::roles::field::{help, TextField};
        if self.modal.is_some() {
            return match self.modal.as_mut()? {
                Modal::Rule(f) => {
                    let focus = f.focus;
                    f.input_mut(focus).map(TextField::from)
                }
                Modal::Path(p) => Some(TextField::new(&mut p.input, help::PATH)),
                Modal::Cred(f) => {
                    let focus = f.focus;
                    // QA-179: the secret refuses line breaks inline.
                    let own = focus == creds::CredField::Secret;
                    f.input_mut(focus)
                        .map(|i| TextField::from(i).own_paste(own))
                }
                Modal::Args(e) => match e.focus {
                    args::ArgsFocus::Field(i) => e.fields.get_mut(i).map(TextField::from),
                    args::ArgsFocus::Reset => None,
                },
                Modal::Edit(e) => e.text_field(),
                Modal::Scan(f) => (f.focus == scan::ScanFocus::Target)
                    .then(|| TextField::new(&mut f.target, help::HOSTS)),
                Modal::Origins(_) => None,
                Modal::Remove(f) => f.text_field(),
                Modal::Api(f) => Some(TextField::new(&mut f.address, help::LINE)),
            };
        }
        if self.surface_on() {
            let pane = self.surface_panes.focus();
            if self.card.exchange || pane == SURF_PREVIEW {
                return self.bar_field();
            }
            if pane != SURF_TREE {
                return None;
            }
            if self.filter.is_none() {
                return self.share_field();
            }
            let f = self.filter.as_mut()?;
            return Some(TextField::new(f, help::SEARCH));
        }
        if self.urls_focused() {
            let t = self.services.urls.as_mut()?;
            return t.field.as_mut().map(|f| TextField::new(f, help::SEARCH));
        }
        if matches!(self.view, View::Scope | View::Credentials)
            || self.services_panes.focus() != SVC_TREE
        {
            return None;
        }
        let f = self.services.field.as_mut()?;
        Some(TextField::new(f, help::SEARCH))
    }

    fn focused_title(&self) -> &'static str {
        // The status bar names an open prompt (review should-fix 5).
        match &self.modal {
            Some(Modal::Path(p)) => return p.title(),
            Some(Modal::Args(_) | Modal::Edit(_)) => return "Edit command",
            Some(Modal::Scan(_)) => return scan::TITLE,
            Some(Modal::Origins(_)) => return origins::TITLE,
            Some(Modal::Remove(_)) => return remove_form::TITLE,
            Some(Modal::Api(_)) => return api_form::TITLE,
            _ => {}
        }
        if self.surface_on() {
            if self.card.exchange {
                return "Exchange";
            }
            return match self.surface_panes.focus() {
                SURF_CARD => "Card",
                SURF_PREVIEW => "Preview",
                _ => "Map",
            };
        }
        if self.view == View::Scope {
            return "Scope";
        }
        if self.view == View::Credentials {
            return "Credentials";
        }
        if self.urls_focused() {
            return "Discovered URLs";
        }
        SERVICES_PANES
            .get(self.services_panes.focus())
            .map_or("", |s| s.title)
    }

    fn hints(&self) -> &'static [Hint] {
        if self.surface_on() {
            return self.surface_hints();
        }
        let undo = !self.undo.is_empty();
        match self.view {
            // Space and Del only with a selected rule (hint rule 6).
            View::Scope if self.selected_rule().is_none() && undo => NO_RULE_UNDO_HINTS,
            View::Scope if self.selected_rule().is_none() => NO_RULE_HINTS,
            View::Scope if undo => RULE_UNDO_HINTS,
            View::Scope => RULE_HINTS,
            View::Credentials if self.creds.unavailable() && self.creds.selected().is_none() => {
                UNAVAILABLE_NO_CRED_HINTS
            }
            View::Credentials if self.creds.unavailable() => UNAVAILABLE_HINTS,
            View::Credentials if self.creds.selected().is_none() => NO_CRED_HINTS,
            View::Credentials => CREDS_HINTS,
            View::Services if self.services.field.is_some() => FIELD_HINTS,
            View::Services
                if self.urls_focused()
                    && self
                        .services
                        .urls
                        .as_ref()
                        .is_some_and(|t| t.field.is_some()) =>
            {
                FIELD_HINTS
            }
            View::Services if self.urls_on() => URL_HINTS,
            View::Services if self.batch.running_tool().is_some() => BATCH_HINTS,
            View::Services => {
                let finding = crate::tools::Sources::finding_source(self).is_ok();
                match self.services.selection() {
                    (_, Some(s)) if svc_text::is_http(s) && finding => HTTP_SERVICE_FINDING_HINTS,
                    (_, Some(s)) if svc_text::is_http(s) => HTTP_SERVICE_HINTS,
                    (_, Some(_)) if finding => SERVICE_FINDING_HINTS,
                    // A plain service selected: `r` runs on it (L12).
                    (_, Some(_)) => SERVICE_RUN_HINTS,
                    _ if self.services.hosts().is_empty() => EMPTY_SERVICE_HINTS,
                    _ => SERVICE_HINTS,
                }
            }
            View::SiteMap | View::Graph => &[],
        }
    }

    fn point_at(&mut self, at: &MouseAt, cx: &mut ToolCx) {
        if self.surface_on() {
            self.surface_point(at);
            return;
        }
        let api = api_of(cx);
        let api = api.as_ref().map(|a| a as &dyn TargetApi);
        match (self.view, &at.target) {
            (
                View::Scope,
                Some(HitTarget::Row {
                    pane: RULES, row, ..
                }),
            ) => {
                self.rules.selected = usize::try_from(*row).ok();
                self.rules.clamp(rule_count(self.scope()));
            }
            (
                View::Credentials,
                Some(HitTarget::Row {
                    pane: CREDS, row, ..
                }),
            ) => {
                self.creds.list.selected = usize::try_from(*row).ok();
                self.creds.list.clamp(self.creds.refs.len());
            }
            (View::Services, Some(HitTarget::Row { pane, row, .. }))
                if self.services.urls.is_some() && *pane == self.services.table_pane() =>
            {
                let i = usize::try_from(*row).unwrap_or(usize::MAX);
                self.services.with_urls(|t, u| t.select(i, u));
            }
            (
                View::Services,
                Some(HitTarget::Row {
                    pane: SVC_TREE,
                    row,
                    ..
                }),
            ) => {
                self.services
                    .select(usize::try_from(*row).unwrap_or(usize::MAX));
            }
            _ => {}
        }
        self.sync(api, cx.now());
    }

    fn context_menu(&self, at: &MenuTarget) -> Option<Menu> {
        if self.modal.is_some()
            || self.filter.is_some()
            || self.services.field.is_some()
            || self
                .services
                .urls
                .as_ref()
                .is_some_and(|t| t.field.is_some())
        {
            return None;
        }
        // U8: the Map lens's surface tree (its pivots lead, from the app).
        if self.surface_on() {
            if let MenuTarget::Pointer(p) = at {
                if matches!(p.target, Some(HitTarget::Button(_))) {
                    return None;
                }
            }
            // A message of the opened exchange, or of the preview out of
            // its glance: the message role's menu (send-to, clipboard,
            // Show in Traffic, Save to file, the view switch).
            let shown = if self.card.exchange {
                self.card.subject().and_then(|id| self.card.loaded_for(id))
            } else {
                self.card.preview_panes()
            };
            if let Some(l) = shown {
                let side = match at {
                    MenuTarget::Pointer(p) => match p.target {
                        Some(HitTarget::Pane { pane, .. }) if pane == EX_REQUEST => Some(0),
                        Some(HitTarget::Pane { pane, .. }) if pane == EX_RESPONSE => Some(1),
                        _ => None,
                    },
                    MenuTarget::Keyboard => (self.card.exchange
                        || self.surface_panes.focus() == SURF_PREVIEW)
                        .then_some(self.card.exchange_pane),
                };
                let pane = match side {
                    Some(0) => Some(&l.request),
                    Some(_) => l.response.as_ref(),
                    None => None,
                };
                if let Some(pane) = pane {
                    return Some(crate::ui::roles::message::menu(
                        pane,
                        &l.exchange(),
                        Vec::new(),
                    ));
                }
            }
            // Playtest I3: a certificate name of the card has its own
            // menu (a right click selected the row first, `point_at`).
            if let Some(m) = self.cert_menu() {
                let on_card = match at {
                    // The row under the pointer is the selected name.
                    MenuTarget::Pointer(p) => match p.target {
                        Some(HitTarget::Row {
                            pane: SURF_CARD,
                            row,
                            ..
                        }) => {
                            let (gen, i) = card::row_of_hit(row);
                            self.card.remap(gen, i) == self.card.sel
                        }
                        _ => false,
                    },
                    MenuTarget::Keyboard => true,
                };
                if on_card {
                    return Some(m);
                }
            }
            return self.surface_menu();
        }
        if self.view == View::Credentials {
            if let MenuTarget::Pointer(p) = at {
                if matches!(p.target, Some(HitTarget::Button(_))) {
                    return None;
                }
            }
            let m = self.creds_menu();
            return Some(
                match row_cell(
                    self.creds_area,
                    self.creds.list.selected,
                    self.creds.list.offset,
                ) {
                    Some(p) => m.at(p),
                    None => m,
                },
            );
        }
        if self.view == View::Services {
            // L6: the URL table's row menu.
            let on_table = match at {
                MenuTarget::Pointer(p) => matches!(
                    p.target,
                    Some(HitTarget::Row { pane, .. }) if self.services.urls.is_some()
                        && pane == self.services.table_pane()
                ),
                _ => self.urls_on(),
            };
            if on_table {
                let m = self.url_menu();
                let cell = self
                    .services
                    .urls
                    .as_ref()
                    .and_then(|t| row_cell(self.urls_area, t.selected(), t.offset()));
                return Some(match (at, cell) {
                    (MenuTarget::Keyboard, Some(p)) => m.at(p),
                    _ => m,
                });
            }
            // A right click on a row selected it first (`point_at`).
            if let MenuTarget::Pointer(p) = at {
                if matches!(p.target, Some(HitTarget::Button(_))) {
                    return None;
                }
                if matches!(p.target, Some(HitTarget::Row { .. })) {
                    return Some(self.services_menu());
                }
            }
            let m = self.services_menu();
            return Some(
                match row_cell(
                    self.services_area,
                    self.services.selected(),
                    self.services.offset(),
                ) {
                    Some(p) => m.at(p),
                    None => m,
                },
            );
        }
        if let MenuTarget::Pointer(p) = at {
            match (&p.target, self.view) {
                (Some(HitTarget::Row { .. }), View::Scope) => return Some(self.rule_menu()),
                (Some(HitTarget::Button(_)), _) => return None,
                _ => {}
            }
        }
        if self.view == View::Scope {
            let m = self.rule_menu();
            let line = self.rules.selected.map(|i| self.rule_line(i));
            return Some(match row_cell(self.rules_area, line, self.rules.offset) {
                Some(p) => m.at(p),
                None => m,
            });
        }
        None
    }

    fn handle(&mut self, action: &Action, cx: &mut ToolCx) -> super::Handled {
        let api = api_of(cx);
        let api = api.as_ref().map(|a| a as &dyn TargetApi);
        self.handle_with(action, api, cx)
    }

    fn scroll_pane(&mut self, pane: usize, delta: i32, _wheel: &Action, cx: &mut ToolCx) {
        // G2: the wheel scrolls the typed Edit command's fields.
        if let Some(Modal::Edit(e)) = self.modal.as_mut() {
            e.scroll_by(delta);
            return;
        }
        if self.modal.is_some() {
            return;
        }
        if self.browsing() {
            self.share_scroll(delta);
            return;
        }
        if self.surface_on() {
            // The wheel scrolls the pane under it, never a selection (§11).
            match pane {
                SURF_TREE => self.surface.scroll_by(delta),
                SURF_CARD => {
                    // P6 rule 4: a wheel burst holds a live refresh.
                    self.card.live.wheel.note(cx.now());
                    self.card.scroll_by(delta);
                }
                _ => self.card_preview_wheel(pane, delta, cx),
            }
            return;
        }
        match (self.view, pane) {
            (View::Services, p)
                if self.services.urls.is_some() && p == self.services.table_pane() =>
            {
                self.services.with_urls(|t, _| t.scroll_by(delta));
            }
            (View::Services, SVC_TREE) => self.services.scroll_by(delta),
            (View::Services, _) => {
                let lines = services::render::detail_lines(self, self.services.detail_area.1).len();
                self.services.detail_scroll_by(i64::from(delta), lines);
            }
            (View::Scope, _) => {
                let lines = render::rule_lines(self.scope());
                let next = i64::try_from(self.rules.offset)
                    .unwrap_or(0)
                    .saturating_add(i64::from(delta));
                let max = lines.saturating_sub(usize::from(self.rules.view_rows.max(1)));
                self.rules.offset = usize::try_from(next.max(0)).unwrap_or(0).min(max);
            }
            (View::Credentials, _) => {
                let lines = self.creds.refs.len();
                let next = i64::try_from(self.creds.list.offset)
                    .unwrap_or(0)
                    .saturating_add(i64::from(delta));
                let max = lines.saturating_sub(usize::from(self.creds.list.view_rows.max(1)));
                self.creds.list.offset = usize::try_from(next.max(0)).unwrap_or(0).min(max);
            }
            // Off the Map only with the URL table open, under Services.
            (View::SiteMap | View::Graph, _) => {}
        }
    }

    fn focus_at_edge(&self, forward: bool) -> bool {
        if !self.surface_on() {
            let panes = self.panes();
            let n = panes.specs().len();
            return if forward {
                panes.focus() + 1 >= n
            } else {
                panes.focus() == 0
            };
        }
        if self.card.exchange {
            return false;
        }
        let last = if !self.card_visible() {
            SURF_TREE
        } else if self.card.preview_shown {
            SURF_PREVIEW
        } else {
            SURF_CARD
        };
        if forward {
            self.surface_panes.focus() >= last
        } else {
            self.surface_panes.focus() == SURF_TREE
        }
    }

    fn focus_edge(&mut self, first: bool) {
        if !self.surface_on() {
            let n = self.panes().specs().len();
            let pane = if first { 0 } else { n.saturating_sub(1) };
            let _ = self.focus_pane(pane);
            return;
        }
        let pane = if first || !self.card_visible() {
            SURF_TREE
        } else if self.card.preview_shown {
            SURF_PREVIEW
        } else {
            SURF_CARD
        };
        self.surface_panes.set_focus(pane);
    }

    // ---- U9: the tree │ card splitter (`map.md` §3.4) ----------------------

    crate::tools::resizable_self!();
    crate::tools::lens_data_self!();
    crate::tools::lifecycle_self!();
    crate::tools::modal_self!();
    crate::tools::tutorial_self!();
    crate::tools::sources_self!();

    #[cfg(test)]
    fn as_any(&self) -> Option<&dyn std::any::Any> {
        Some(self)
    }

    #[cfg(test)]
    fn as_any_mut(&mut self) -> Option<&mut dyn std::any::Any> {
        Some(self)
    }

    fn on_layout(&mut self, hits: &HitMap, index: TabId) -> bool {
        let mut changed = self.layout(hits, index);
        // ST5: the controls this frame drew become nodes of the next
        // frame's and the dispatcher's tree (`nodes`).
        let area = hits.notes_for(index).find_map(|(slot, note)| match note {
            LayoutNote::Area(r) if slot == SLOT_LENS => Some(r),
            _ => None,
        });
        if let Some(area) = area {
            let found = nodes::discovered(hits, area);
            if found != self.controls {
                self.controls = found;
                changed = true;
            }
        }
        changed
    }

    fn on_engine(&mut self, notice: &EngineNotice, cx: &mut ToolCx) {
        let api = api_of(cx);
        let api = api.as_ref().map(|a| a as &dyn TargetApi);
        self.on_notice(notice, api, cx);
    }

    fn receive(&mut self, request: &AppRequest, cx: &mut ToolCx) -> bool {
        // M9b: a FocusNode/FocusService pivot shows Target › Graph focused on
        // the node.
        // UA2 (MENU-01, MAP-02): under the lens shell the Graph view is the
        // Map's surface, so the node is selected in the tree (or stood on in
        // the card) instead, never silently left unshown.
        if let AppRequest::ShowGraphNode(node) = request {
            let handle = api_of(cx);
            let api = handle.as_ref().map(|h| h as &dyn TargetApi);
            self.show_node((**node).clone(), api, cx);
            return true;
        }
        // BX3: a host from HEXE's browser, selected on the Map when it is
        // there (a miss says `not mapped yet`; nothing is created).
        if let AppRequest::MapHost(host) = request {
            let handle = api_of(cx);
            let api = handle.as_ref().map(|h| h as &dyn TargetApi);
            self.from_browser = Some(host.clone());
            let node = hexe_core::graph::NodeId::Host(host.clone());
            // One shell since ST0 (rule 11): the lens shows the node.
            self.show_node(node, api, cx);
            return true;
        }
        // OPENAPI: the API description in a response.
        if let AppRequest::ImportApi(id) = request {
            let handle = api_of(cx);
            let api = handle.as_ref().map(|h| h as &dyn TargetApi);
            self.read_api_response(*id, api, cx);
            return true;
        }
        // M9c: an Orchestrate pivot fires a service action on the carried
        // host/service through the existing Run ▸ runner (scope-confirmed).
        // F3: `Run again from here…` on a found URL (Jobs › Results): the
        // service it was found on, its action, started in the URL's
        // folder; the typed dialog opens on it, nothing runs before the
        // confirm.
        if let AppRequest::RunFromHere(from) = request {
            let handle = api_of(cx);
            let api = handle.as_ref().map(|h| h as &dyn TargetApi);
            self.run_from_here((**from).clone(), api, cx);
            return true;
        }
        if let AppRequest::OrchestrateRun(target) = request {
            let handle = api_of(cx);
            let api = handle.as_ref().map(|h| h as &dyn TargetApi);
            self.orchestrate_with((**target).clone(), api, cx);
            return true;
        }
        // BX6: a token from HEXE's browser: the add form, prefilled.
        if let AppRequest::CredentialFromBrowser(ask) = request {
            let handle = api_of(cx);
            let api = handle.as_ref().map(|h| h as &dyn TargetApi);
            self.offer_from_browser(ask, api, cx);
            return true;
        }
        // BX4: HEXE's browser asks (always a question).
        if let AppRequest::IncludeHostFromBrowser(ask) = request {
            let handle = api_of(cx);
            let api = handle.as_ref().map(|h| h as &dyn TargetApi);
            self.ask_from_browser((**ask).clone(), api, cx);
            return true;
        }
        // Q10: Add to scope from HEXE's browser's refused-hosts list.
        if let AppRequest::IncludeHost(host) = request {
            let handle = api_of(cx);
            let api = handle.as_ref().map(|h| h as &dyn TargetApi);
            self.include_host(host, false, api, cx);
            return true;
        }
        false
    }

    fn render(
        &self,
        index: TabId,
        area: Rect,
        frame: &mut Frame,
        hits: &mut HitMap,
        cx: &RenderCx,
    ) {
        hits.note(index, SLOT_LENS, LayoutNote::Area(area));
        // ST5: the frame's tree (rows of the windows this frame can show,
        // the controls the last frame drew); every press below is placed
        // as its node (`nodes::Placer`).
        let windows = nodes::Windows {
            map: (self.surface.offset(), usize::from(area.height)),
            hosts: (self.services.offset(), usize::from(area.height)),
            urls: self
                .services
                .urls
                .as_ref()
                .map_or((0, 0), |u| (u.offset(), usize::from(area.height))),
            shares: self
                .browser
                .as_ref()
                .map_or((0, 0), |b| (b.offset, usize::from(area.height))),
        };
        let built = nodes::build(self, &windows, cx.show_focus, &self.controls);
        let root = hexe_core::tree::NodeSpec::new(
            crate::dispatch::root_key(),
            hexe_core::tree::Role::Window,
            hexe_core::tree::TreeText::hexe("HEXE"),
        )
        .child(built.spec.clone());
        let tree = crate::tools::lens_tree::Nodes::new(root, built.resolve.clone());
        let hits = &mut nodes::Placer::new(hits, &tree, &built, index);
        // U8: under the lens shell Site map, Services and Graph are the
        // Map's surface view (the tree records `region:map`).
        if surface_render::shown(self, cx) {
            surface_render::render(self, index, area, frame, hits, cx);
            render::render_modal_only(self, index, area, frame, hits, cx);
            return;
        }
        // Q6: the tutorial's `region:map` (Scope, Credentials, the URL
        // table).
        hits.name(area, crate::tutorial::anchor::Region::Map);
        render::render(self, index, area, frame, hits, cx);
    }
}

impl crate::tools::Sources for Target {
    fn save_source(&self) -> Option<crate::app::save_file::SaveSource> {
        // The shown exchange's messages as stored (the message role).
        if !self.surface_on() || !(self.card.exchange || self.card.preview_shown) {
            return None;
        }
        let id = self.card.subject()?;
        self.card.loaded_for(id)?.exchange().save_source()
    }

    fn finding_source(&self) -> Result<super::findings::source::FindingSource, &'static str> {
        // S5 (UX §15.14 #8): in Services, Create finding from this
        // (`Alt+F`) takes the selected service's newest weak TLS result.
        if self.urls_on() {
            return self.url_finding_source();
        }
        // UA2 (UX): a Map path's finding rows record the request its card
        // previews (the newest one, or the one picked in the card).
        if self.surface_on() {
            if let Some(src) = self.path_finding_source() {
                return src;
            }
        }
        if self.view == View::Services {
            // S7 (UX §15.17 #3): an SMB service, or one with nxc results,
            // takes the SMB path, so its reasons talk about nxc, never
            // sslscan. A weak TLS result still wins over SMB results that
            // show nothing risky or are missing (QA S7): there is
            // something to record and it is the only thing.
            let Some(svc) = self.services.selection().1 else {
                return self.tls_finding_source();
            };
            let results = self.services.results(svc.id);
            let smb = svc_text::is_smb(svc) || results.is_some_and(|r| !r.smb.is_empty());
            let tls_instead = results.is_some_and(|r| !r.weak_smb() && r.weak_tls().is_some());
            if smb && !tls_instead {
                return self.smb_finding_source();
            }
            return self.tls_finding_source();
        }
        Err(super::findings::source::NO_SOURCE)
    }

    fn graph_node(&self) -> Option<hexe_core::graph::view::EntityRef> {
        use hexe_core::graph::NodeId;
        // The Map's selected row as the card asks it (a method row is its
        // method endpoint, EG5).
        if self.surface_on() {
            return self.card_ref();
        }
        match self.view {
            // A selected Services host / service is a host / service node
            // (M9b): its pivots reach requests to it and open-port enrichment.
            View::Services => {
                let (host, service) = self.services.selection();
                let host = host?;
                let name = graph_host_name(host);
                Some(hexe_core::graph::view::EntityRef::from_node(
                    match service {
                        Some(svc) => NodeId::Service {
                            host: name,
                            port: svc.port,
                        },
                        None => NodeId::Host(name),
                    },
                ))
            }
            _ => None,
        }
    }

    fn adjust_pivots(
        &self,
        entity: &hexe_core::graph::view::EntityRef,
        pivots: &mut [hexe_core::graph::Pivot],
    ) {
        if self.surface_on() {
            self.surface_adjust_pivots(entity, pivots);
        }
    }

    fn edit_entity(&self) -> Option<hexe_core::graph::view::EntityRef> {
        // EG5b: the lens edits the card on screen (the drilled node when
        // the trail grew), else the selected tree row.
        if self.surface_on() {
            if self.card_visible() && self.card.current() {
                if let Some(s) = self.card.shown.as_ref() {
                    return Some(s.key.clone());
                }
            }
            return self.card_ref();
        }
        self.graph_node()
    }

    fn menu_edit(&self) -> Option<crate::tools::MenuEdit> {
        // EG5b review: only an entity's own menu (the Map's card and tree)
        // carries `Edit`; the Services menu is an action list (`Run ▸`,
        // scope, copy) and does not.
        if !self.surface_on() {
            return None;
        }
        let entity = self
            .edit_entity()
            .filter(hexe_core::graph::view::ref_may_edit)?;
        let block = self
            .card
            .shown
            .as_ref()
            .filter(|s| s.key == entity)
            .and_then(|s| s.edit_block);
        use hexe_core::graph::view::EditPart;
        Some(crate::tools::MenuEdit {
            tags: block.and_then(|b| b.blocks(EditPart::Tags)),
            note: block.and_then(|b| b.blocks(EditPart::Note)),
        })
    }
}

impl crate::tools::TutorialFacts for Target {
    fn tutorial_facts(&self) -> crate::tutorial::check::ToolFacts {
        if !self.surface_on() {
            return crate::tutorial::check::ToolFacts::default();
        }
        let selection = self.surface.selected_row().map(|r| {
            let label = match (&r.kind, r.at.as_ref()) {
                (surface::RowKind::Path { .. }, Some(at)) if !at.path.is_empty() => at.path.clone(),
                _ => r.label.clone(),
            };
            crate::tutorial::check::Selected { id: None, label }
        });
        // The visible rows, so `select <path>` can pick one (their index is
        // the id `go_to_id` selects; U9 tutorial).
        let rows = self
            .surface
            .rows()
            .iter()
            .enumerate()
            .take(crate::tutorial::check::MAX_ROW_FACTS)
            .map(|(i, r)| crate::tutorial::check::RowFact {
                id: u64::try_from(i).ok(),
                status: None,
                path: r
                    .at
                    .as_ref()
                    .map_or_else(|| r.label.clone(), |a| a.path.clone()),
                expanded: r.expanded,
            })
            .collect();
        // EG5b: `entity has tag` reads the card on screen.
        let entity_tagged = self.card_visible()
            && self.card.current()
            && self.card.shown.as_ref().is_some_and(|s| s.tagged);
        crate::tutorial::check::ToolFacts {
            view: self.card_view_name().to_owned(),
            entity_tagged,
            selection,
            list: Some(crate::tutorial::check::ListFacts {
                shown: None,
                total: None,
                rows: Some(rows),
                editing: self.filter.is_some(),
                ..Default::default()
            }),
            ..Default::default()
        }
    }

    fn untagged_busy_host_on_screen(&self) -> bool {
        self.card_visible()
            && self.card.current()
            && self
                .card
                .shown
                .as_ref()
                .is_some_and(|s| s.untagged_busy_host)
    }

    fn intrusive_on_screen(&self) -> bool {
        self.card_visible()
            && self.card.current()
            && self.card.shown.as_ref().is_some_and(|s| {
                s.lines.iter().any(|l| {
                    matches!(l, card::Line::Row { act: card::Act::Run(p), .. } if p.intrusive())
                })
            })
    }
}

impl crate::tools::Modal for Target {
    fn modal_keys(&self, wide: bool) -> Option<&'static str> {
        match &self.modal {
            Some(Modal::Origins(_)) if wide => Some(origins::STATUS),
            Some(Modal::Origins(_)) => Some(origins::STATUS_SHORT),
            _ => None,
        }
    }

    fn modal_open(&self) -> bool {
        self.modal.is_some()
    }

    fn modal_hosts_cards(&self) -> bool {
        matches!(self.modal, Some(Modal::Edit(_)))
    }

    fn on_dialog(&mut self, id: DialogId, confirmed: bool, cx: &mut ToolCx) {
        self.on_dialog_checked(id, confirmed, false, cx);
    }

    fn on_dialog_checked(&mut self, id: DialogId, confirmed: bool, checked: bool, cx: &mut ToolCx) {
        let api = api_of(cx);
        let api = api.as_ref().map(|a| a as &dyn TargetApi);
        self.on_dialog_with_checked(id, confirmed, checked, api, cx);
    }

    fn on_dialog_extra(&mut self, id: DialogId, n: u8, cx: &mut ToolCx) {
        let api = api_of(cx);
        let api = api.as_ref().map(|a| a as &dyn TargetApi);
        self.on_dialog_extra_with(id, n, api, cx);
    }

    fn menu_opening(&mut self, cx: &mut ToolCx) {
        let api = api_of(cx);
        self.menu_refresh(api.as_ref().map(|a| a as &dyn TargetApi));
    }
}

impl crate::tools::Lifecycle for Target {
    fn deadline(&self) -> Option<Instant> {
        [
            self.tree.deadline(),
            self.surface.deadline().filter(|_| self.surface_on()),
            self.card_kick.then(Instant::now),
            self.card.live_deadline().filter(|_| self.surface_on()),
            // MAP-SRC: the spinner of a listing or a download under way.
            self.browser
                .as_ref()
                .filter(|b| b.busy())
                .map(|_| Instant::now() + std::time::Duration::from_millis(120)),
        ]
        .into_iter()
        .flatten()
        .min()
    }

    fn on_tick(&mut self, now: Instant, cx: &mut ToolCx) {
        let api = api_of(cx);
        let api = api.as_ref().map(|a| a as &dyn TargetApi);
        if api.is_some() {
            self.engine_seen = true;
        }
        self.card_kick = false;
        self.share_tick();
        let held = cx.held();
        let tree_due = self.tree.deadline().is_some_and(|d| d <= now);
        let applied = self.tree.tick_with(now, api);
        if self.surface_on() {
            // Only once the waiting rows are in the map: a build started
            // while they wait would share the map again and keep them out.
            if tree_due && applied && self.drawn {
                self.surface.touch(now);
            }
            self.surface_tick(now, api, Some(cx));
            // EG5 (P6): a parked live card answer, the `+` marks, the hint.
            self.card_live_tick(now, held);
        }
        self.sync(api, now);
    }

    fn on_attach(&mut self, cx: &mut ToolCx) {
        let api = api_of(cx);
        let api = api.as_ref().map(|a| a as &dyn TargetApi);
        if let Some(a) = api {
            self.scope_path = a.scope_path();
            self.tree.on_scope(a.scope_view(), None);
            self.services.set_scope(self.tree.view().scope());
            self.rules.clamp(rule_count(self.scope()));
            self.services.request_load(a);
        }
        self.tree.request_rebuild(api);
    }

    fn on_hide(&mut self, cx: &mut ToolCx) {
        // MAP-SRC: leaving the Map ends the leave to list without asking.
        let api = api_of(cx);
        self.share_close(api.as_ref().map(|a| a as &dyn TargetApi));
    }

    fn on_show(&mut self, cx: &mut ToolCx) {
        // MAP-E2: the Map comes back with its hosts page.
        self.page.places = false;
        let api = api_of(cx);
        let api = api.as_ref().map(|a| a as &dyn TargetApi);
        if !self.tree.loaded() && !self.tree.busy() {
            self.tree.request_rebuild(api);
        }
        if let (false, false, Some(a)) = (self.services.loaded(), self.services.busy(), api) {
            self.services.request_load(a);
        }
    }

    fn config_applied(&mut self, config: &std::sync::Arc<crate::config::Config>, _cx: &mut ToolCx) {
        self.url_template = config.settings.target.url_template;
    }

    fn actions_config(&mut self, cx: &mut ToolCx) {
        let api = api_of(cx);
        let api = api.as_ref().map(|a| a as &dyn TargetApi);
        self.on_actions_config(api);
    }
}

impl crate::tools::LensData for Target {
    fn menu_count(&self) -> Option<u64> {
        // U8: the Map lens counts the surface tree's hosts once built.
        if self.surface.loaded() {
            return u64::try_from(self.surface.host_count()).ok();
        }
        // Q1: the Map lens counts the requested hosts (as its context line).
        let map = self.tree.map();
        let hosts = map
            .roots()
            .iter()
            .filter(|r| map.node(**r).is_some_and(|n| n.is_requested()))
            .count();
        u64::try_from(hosts).ok()
    }

    fn context_line<'a>(&'a self, cx: &RenderCx) -> crate::shell::context_line::ContextLine<'a> {
        if surface_render::shown(self, cx) {
            return surface_render::context_line(self, cx);
        }
        render::context_line(self, cx)
    }

    fn strip_row(&self) -> bool {
        true
    }

    fn set_level(&mut self, level: crate::shell::levels::Level) {
        self.level = level;
        if level.has_exchange() {
            // The card sits beside the tree from 100 cells (§9); crossing a
            // level keeps the focused kind of pane.
            if self.surface.card_open {
                self.surface_panes.set_focus(SURF_CARD);
            }
            self.surface.card_open = false;
            self.surface.peek = false;
        } else if !self.card_shown() && self.surface_panes.focus() != SURF_TREE {
            // QA-3007: under 100 cells the card slot is not drawn beside the
            // tree, so a focus left on it (shrinking the window) ate the
            // tree's keys until Esc. The tree takes the focus back.
            self.surface_panes.set_focus(SURF_TREE);
        }
    }

    fn exchange_line(
        &self,
        now: std::time::SystemTime,
    ) -> Option<crate::shell::exchange_line::ExchangeLine> {
        if !self.surface_on() || !self.card.exchange {
            return None;
        }
        let id = self.card_subject()?;
        let summary = self.card.loaded_for(id).map(|l| &l.record.summary);
        crate::tools::peek::exchange_line_of(summary, Some(id), now)
    }

    fn go_to_id(
        &mut self,
        id: hexe_core::history::HistoryId,
        cx: &mut crate::tools::ToolCx,
    ) -> crate::tools::GoTo {
        // The Map's rows have no history ids: the tutorial's `select`
        // names a row by its index in `tutorial_facts` (U9).
        if !self.surface_on() {
            return crate::tools::GoTo::Unsupported;
        }
        let _ = cx;
        match usize::try_from(id.0) {
            Ok(i) if i < self.surface.rows().len() => {
                self.surface.select(i);
                self.sync_pins();
                crate::tools::GoTo::Found
            }
            _ => crate::tools::GoTo::NotInFilter,
        }
    }

    fn space_act_rows(&self) -> Option<Vec<(Action, &'static str)>> {
        self.surface_on().then(|| self.surface_act_rows())
    }

    fn space_tool_rows(&self) -> Vec<(Action, &'static str)> {
        vec![
            (Action::Target(TargetCmd::ServicesScan), "scan with nmap…"),
            (Action::Target(TargetCmd::ServicesImport), "import scan…"),
            (Action::Target(TargetCmd::ImportApi), "import API spec…"),
        ]
    }
}

impl crate::tools::Resizable for Target {
    fn split_panes(&self) -> &crate::tools::PaneSet {
        ToolView::panes(self)
    }

    fn split_panes_mut(&mut self) -> &mut crate::tools::PaneSet {
        ToolView::panes_mut(self)
    }

    fn split_ratio(&self) -> Vec<u16> {
        if self.surface_on() {
            return vec![self.surface_pct.unwrap_or(0)];
        }
        self.panes().current_ratio()
    }

    fn restore_split_ratio(&mut self, ratio: &[u16]) {
        if self.surface_on() {
            self.surface_pct = ratio
                .first()
                .copied()
                .and_then(crate::tools::peek::list_pct);
        }
    }

    // ST0.c: the Map's tree │ card is the one split Target resizes; Scope,
    // Credentials and the URL table are one pane each.
    fn split_boundary_horizontal(&self, _boundary: usize, _area: Rect) -> bool {
        false
    }

    fn resize_split(&mut self, boundary: usize, delta_cells: i32, area: Rect) {
        if self.surface_on() && boundary == 0 && self.level.has_exchange() {
            self.surface_pct = Some(crate::shell::levels::resize(
                self.level,
                area.width,
                self.surface_pct,
                delta_cells,
            ));
        }
    }

    fn resize_focused_split(&mut self, delta_cells: i32, area: Rect) {
        let d = if self.surface_panes.focus() == SURF_TREE {
            delta_cells
        } else {
            -delta_cells
        };
        self.resize_split(0, d, area);
    }

    fn toggle_split(&mut self) {}

    fn reset_split(&mut self, _boundary: usize) {
        if self.surface_on() {
            self.surface_pct = None;
        }
    }

    fn no_split_reason(&self) -> &'static str {
        if self.surface_on() && !self.level.has_exchange() {
            return "the tree alone under 100 columns · the peek keeps its size";
        }
        "one pane here"
    }

    // PL2, ST0.c: `services` is the retired classic Services split. It is
    // kept as the first view so a save clears what an older hexe wrote for
    // it (its `[layout.target.services]` tree and the `[layout.target]`
    // pair) and never writes it again; an old file still loads (its tree is
    // ignored with a log line). The Map's tree │ card share is `map`.
    fn layout_views(&self) -> &'static [&'static str] {
        &["services", "map"]
    }

    fn view_tree(&self, view: usize) -> Option<&crate::tools::layout::LayoutTree> {
        // Never resized any more, so always the default: saving it removes
        // the old table.
        (view == 0).then(|| self.services_panes.layout())
    }

    fn view_tree_mut(&mut self, _view: usize) -> Option<&mut crate::tools::layout::LayoutTree> {
        None
    }

    fn view_pair(&self, view: usize) -> (Option<crate::tools::Orientation>, Option<Vec<u16>>) {
        match view {
            1 => (
                None,
                self.surface_pct.map(|p| vec![p, 100u16.saturating_sub(p)]),
            ),
            _ => (None, None),
        }
    }

    fn apply_view_pair(
        &mut self,
        view: usize,
        orientation: Option<crate::tools::Orientation>,
        ratio: Option<&[u16]>,
    ) {
        match view {
            0 => self.apply_split(orientation, ratio),
            1 => {
                if let Some(p) = ratio.and_then(|r| r.first()) {
                    self.surface_pct = crate::tools::peek::list_pct(*p);
                }
            }
            _ => {}
        }
    }

    fn split_persist(&self) -> (Option<crate::tools::Orientation>, Option<Vec<u16>>) {
        // Three values: the tree's percent, the card's, and a 0 marking the
        // Map's split (the form an earlier hexe wrote in `[layout.target]`).
        (
            None,
            self.surface_pct
                .map(|p| vec![p, 100u16.saturating_sub(p), 0]),
        )
    }

    fn apply_split(
        &mut self,
        _orientation: Option<crate::tools::Orientation>,
        ratio: Option<&[u16]>,
    ) {
        // Only the Map's 0-marked form: an old Services pair is ignored.
        match ratio {
            Some(&[p, _, 0]) => self.surface_pct = crate::tools::peek::list_pct(p),
            Some(r) => tracing::debug!(ratio = ?r, "old Services split ignored (ST0.c)"),
            None => {}
        }
    }
}

impl Target {
    /// F3 `Run again from here…`: the job's service action on its
    /// service, started in `from.path`; the typed Edit command opens on
    /// it once its rows are in.
    pub fn run_from_here(
        &mut self,
        from: crate::tools::RunFrom,
        api: Option<&dyn TargetApi>,
        cx: &mut ToolCx,
    ) {
        let service = self
            .services
            .services()
            .iter()
            .find(|s| s.id == from.service && s.host_id == from.host)
            .cloned();
        let host = self
            .services
            .hosts()
            .iter()
            .find(|h| h.id == from.host)
            .cloned();
        let (Some(host), Some(service)) = (host, service) else {
            cx.toast(
                "That service is not in the Map any more · run the tool from Run a tool…",
                ToastLevel::Info,
            );
            return;
        };
        self.view = View::Services;
        self.run
            .run_from_here(from.action_id, host, service, from.path, api, cx);
    }

    /// M9c orchestration-from-node: switch to Services and fire `target`'s
    /// service action through the existing Run ▸ runner, with `api` the engine
    /// or a fake. The scope-confirm / argv-review / job path is the ordinary
    /// one — there is no second runner.
    pub fn orchestrate_with(
        &mut self,
        target: hexe_core::graph::OrchestrateTarget,
        api: Option<&dyn TargetApi>,
        cx: &mut ToolCx,
    ) {
        self.view = View::Services;
        self.run
            .run_action_by_id(target.action_id, target.host, target.service, api, cx);
    }

    /// The answer to the confirmation `id` (remove rules, or start the
    /// scope), with `api` the engine or a fake.
    #[cfg_attr(not(test), allow(dead_code))] // state tests answer through it
    pub fn on_dialog_with(
        &mut self,
        id: DialogId,
        confirmed: bool,
        api: Option<&dyn TargetApi>,
        cx: &mut ToolCx,
    ) {
        self.on_dialog_with_checked(id, confirmed, false, api, cx);
    }

    /// L5: `Edit command…` opens the argument editor (after the confirm's
    /// button, or F3's `Run again from here…`, which opens it first).
    /// G2: typed fields when the action declares options and its command
    /// reads back into them; else the list.
    fn open_run_edit(&mut self) {
        let Some(e) = self.run.take_edit() else {
            return;
        };
        let typed = e.def.as_ref().and_then(|def| {
            edit_command::EditCommand::new(edit_command::EditSetup {
                prepared: e.prepared.clone(),
                def: std::sync::Arc::clone(def),
                wordlists: e.wordlists.clone(),
                job_root: e.job_root.clone(),
            })
        });
        self.modal = Some(match typed {
            Some(t) => Modal::Edit(Box::new(t)),
            None => Modal::Args(Box::new(args::ArgsEditor::new(
                &e.label, &e.program, &e.args, e.defaults, e.def,
            ))),
        });
    }

    /// Extra button `n` of dialog `id` (L3/L5: `Choose file…`,
    /// `Wordlist…`), with `api` the engine or a fake.
    pub fn on_dialog_extra_with(
        &mut self,
        id: DialogId,
        n: u8,
        api: Option<&dyn TargetApi>,
        cx: &mut ToolCx,
    ) {
        // MAP-SRC: `Account…` on a browse confirm.
        if self.share_dialog_extra(id, api, cx) {
            return;
        }
        // H2: `Edit command…` on a "Scan with nmap…" confirm.
        if let Some(ask) = self.scans.answer_extra(id, n) {
            match ask.dialog() {
                Some(e) => self.modal = Some(Modal::Edit(Box::new(e))),
                None => {
                    cx.toast(
                        "This command does not fit the nmap fields · run it as shown",
                        ToastLevel::Info,
                    );
                    let start = self.scans.resume(cx);
                    self.scan_started(start, cx);
                }
            }
            return;
        }
        if self.run.answer_extra(id, n, api, cx) {
            if let Some(f) = self.run.take_follow() {
                self.info_follow(f, api, cx);
            }
            self.open_run_edit();
            return;
        }
        // `Address only` of `Also put <name> in scope?` (M1); `Skip all`
        // of an import's unknown origins (L8).
        // Any other question of ours has no extras: an extra cancels it.
        let answer = self.pending.answer(id);
        if answer == Some(Pending::Origin) {
            self.answer_origin(false, api, cx);
            return;
        }
        if let Some(Pending::HostName(host)) = answer {
            if n == 0 {
                self.scope_host(
                    RuleKind::Include,
                    Some(host),
                    false,
                    NameChoice::AddressOnly,
                    api,
                    cx,
                );
            }
        }
    }

    /// [`Self::on_dialog_with`] with the dialog's checkbox (the Run
    /// confirmations' "don't ask again", S3).
    pub fn on_dialog_with_checked(
        &mut self,
        id: DialogId,
        confirmed: bool,
        checked: bool,
        api: Option<&dyn TargetApi>,
        cx: &mut ToolCx,
    ) {
        if self.share_dialog(id, confirmed, api) {
            return;
        }
        if self.run.answer(id, confirmed, checked, api, cx) {
            if let Some(f) = self.run.take_follow() {
                self.info_follow(f, api, cx);
            }
            return;
        }
        if self.scans.answer(id, confirmed, api, cx) {
            return;
        }
        if self.batch.answer(id, confirmed, checked, api, cx) {
            return;
        }
        let rules = match self.pending.answer(id) {
            Some(Pending::Remove(rules)) => rules,
            Some(Pending::StartScope { host_only }) => {
                if confirmed {
                    self.scope_item(RuleKind::Include, host_only, true, api, cx);
                }
                return;
            }
            Some(Pending::StartScopeHost(host)) => {
                if confirmed {
                    self.include_host(&host, true, api, cx);
                }
                return;
            }
            Some(Pending::FromBrowser(ask)) => {
                let added = confirmed && self.include_from_browser(&ask, api, cx);
                ask.decided.send(added);
                return;
            }
            Some(Pending::StartHostScope(host, name)) => {
                if confirmed {
                    self.scope_host(RuleKind::Include, Some(host), true, name, api, cx);
                }
                return;
            }
            Some(Pending::HostName(host)) => {
                if confirmed {
                    self.scope_host(
                        RuleKind::Include,
                        Some(host),
                        false,
                        NameChoice::Both,
                        api,
                        cx,
                    );
                }
                return;
            }
            Some(Pending::MapRemove(plan)) => {
                if confirmed {
                    self.map_remove_confirmed(*plan, api, cx);
                }
                return;
            }
            Some(Pending::DeleteCred(id)) => {
                if let (true, Some(a)) = (confirmed, api) {
                    self.creds.deleting(a.creds_delete(id));
                }
                return;
            }
            Some(Pending::Origin) => {
                self.answer_origin(confirmed, api, cx);
                return;
            }
            Some(Pending::ImportAgain(path)) => {
                if let (true, Some(a)) = (confirmed, api) {
                    self.origins_path = Some((path.clone(), true));
                    let id = a.assets_import_again(path, None);
                    self.services.importing.push(id);
                    match self.modal.as_mut() {
                        Some(Modal::Path(p)) if p.kind == PathKind::ScanImport => {
                            p.waiting = Some(id);
                        }
                        _ => {}
                    }
                }
                return;
            }
            Some(Pending::Replay(service, only)) => {
                let busy = self.services.replaying.iter().any(|(_, s)| *s == service);
                if let (true, false, Some(a)) = (confirmed, busy, api) {
                    self.services
                        .replaying
                        .push((a.assets_replay(service, only, checked), service));
                    let text = if checked {
                        "Replaying with session · Logger shows them"
                    } else {
                        "Replaying ffuf hits · Logger shows them"
                    };
                    cx.toast(text, ToastLevel::Info);
                }
                return;
            }
            Some(Pending::HostsCopy { line, command }) => {
                self.hosts_preview_answered(&line, command, confirmed, cx);
                return;
            }
            None => return,
        };
        if !confirmed {
            return;
        }
        let mut scope = self.current_scope(api);
        let mut removed = 0;
        for (kind, rule) in &rules {
            let list = kind.list_mut(&mut scope);
            if let Some(i) = list.iter().position(|r| r == rule) {
                list.remove(i);
                removed += 1;
            }
        }
        if removed == 0 {
            cx.toast("Those rules were already gone", ToastLevel::Info);
            return;
        }
        if self.commit(scope, api, cx) {
            Change::Removed(removed).toast(cx);
        }
    }

    /// Layout feedback of the last frame (see [`ToolView::on_layout`]).
    fn layout(&mut self, hits: &HitMap, index: TabId) -> bool {
        let mut changed = false;
        // U8: Site map, Services and Graph are the Map's surface view; the
        // first frame that shows it asks for its rows.
        self.just_placed = false;
        self.pivot_missed = false;
        if !self.drawn && hits.notes_for(index).any(|(slot, _)| slot == SLOT_LENS) {
            self.drawn = true;
            changed = true;
            if self.surface_on() && !self.surface.unasked() {
                // Built before it showed: the traffic since is not in it.
                self.surface.mark_stale(Instant::now());
            }
        }
        if self.surface_on() && self.surface.unasked() {
            changed = true;
            if self.engine_seen {
                // The next tick sends the build (layout has no engine at
                // hand; the rows never build on the UI thread).
                self.surface.mark_stale(Instant::now());
            } else {
                self.surface_rebuild(None, None);
            }
        }
        // MAP-SRC: the rows the file browser's listing drew.
        if let Some(b) = self.browser.as_mut() {
            let rows = hits.notes_for(index).find_map(|(slot, note)| match note {
                LayoutNote::Area(r) if slot == SLOT_SHARE_ROWS => Some(usize::from(r.height)),
                _ => None,
            });
            if let Some(rows) = rows.filter(|r| *r != b.view_rows) {
                b.view_rows = rows;
                b.keep_in_view();
                changed = true;
            }
        }
        if self.surface_on() {
            // MAP-E2: whether the hosts page was drawn on the left bar,
            // and its host rows (the rows pane lists one host then).
            let page_rows = hits.notes_for(index).find_map(|(slot, note)| match note {
                LayoutNote::Area(r) if slot == page::NOTE => Some(r.height),
                _ => None,
            });
            let on_rail = page_rows.is_some() && self.page_offered();
            self.page.on_rail = on_rail;
            self.page.rows = page_rows.unwrap_or(0);
            if self.surface.set_host_only(on_rail) {
                changed = true;
                if !on_rail {
                    self.page.keys = false;
                }
            }
            let first = self.surface.tops_window(usize::from(self.page.rows));
            self.surface
                .note_tops_drawn(first, usize::from(self.page.rows));
            self.surface.note_drawn();
            let standing = self.card.standing().cloned();
            if self.card_visible()
                && self.card.pending.is_none()
                && !self.card.current()
                && standing.is_some()
                && standing != self.card_kicked
            {
                self.card_kick = true;
                self.card_kicked = standing;
            }
            // U9: whether the card's preview was drawn (a Tab stop).
            let shown = !self.card.exchange
                && hits
                    .notes_for(index)
                    .any(|(slot, _)| slot == SLOT_CARD_ROWS)
                && self.card.subject().is_some();
            if shown != self.card.preview_shown {
                self.card.preview_shown = shown;
            }
            if !shown && self.surface_panes.focus() == SURF_PREVIEW {
                self.surface_panes.set_focus(SURF_CARD);
            }
        }
        for (slot, note) in hits.notes_for(index) {
            match (slot, note) {
                (SLOT_SURF_ROWS, LayoutNote::Area(r)) => {
                    changed |= self.surface.set_view_rows(r.height);
                    self.tree_area = Some(r);
                }
                (SLOT_CARD_ROWS, LayoutNote::Area(r)) => {
                    changed |= self.card.set_view(r.height, r.width);
                }
                (pane @ (EX_REQUEST | EX_RESPONSE), LayoutNote::Editor(view)) => {
                    self.card_editor_view(pane, view);
                }
                (SLOT_EDIT_FIELDS, LayoutNote::Area(r)) => {
                    if let Some(Modal::Edit(e)) = self.modal.as_mut() {
                        changed |= e.set_view(r.width, r.height);
                    }
                }
                (SLOT_RULES, LayoutNote::Area(r)) => {
                    let first = self.rules.view_rows == 0;
                    changed |= self.rules.view_rows != r.height;
                    self.rules.view_rows = r.height;
                    self.rules_area = Some(r);
                    if first {
                        // The page is known now: the selected rule shows
                        // with its heading (F-KB-03).
                        self.rules_into_view();
                    }
                }
                (SLOT_SVC_TREE, LayoutNote::Area(r)) => {
                    changed |= self.services.set_view_rows(r.height);
                    self.services_area = Some(r);
                }
                (SLOT_CREDS, LayoutNote::Area(r)) => {
                    changed |= self.creds.list.view_rows != r.height;
                    self.creds.list.view_rows = r.height;
                    self.creds_area = Some(r);
                }
                (SLOT_SVC_URLS, LayoutNote::Area(r)) => {
                    changed |= self
                        .services
                        .with_urls(|t, _| t.set_view_rows(r.height))
                        .unwrap_or(false);
                    self.urls_area = Some(r);
                }
                (SLOT_SVC_BODY, LayoutNote::Area(r)) => {
                    let wide = self.services.urls_wide();
                    self.services.body_width = r.width;
                    // The table moved pane: focus goes with it.
                    if self.services.urls.is_some() && wide != self.services.urls_wide() {
                        let pane = self.services.table_pane();
                        self.services_panes.set_focus(pane);
                        changed = true;
                    }
                }
                (SLOT_SVC_DETAIL, LayoutNote::Area(r)) => {
                    let area = (r.height, r.width);
                    changed |= self.services.detail_area != area;
                    self.services.detail_area = area;
                }
                _ => {}
            }
        }
        changed
    }
}
