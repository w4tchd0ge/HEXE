//! Target actions (G1, S2): the site map tree, its filters, scope edits
//! from the tree, the scope rule list and the Services view. They live in
//! [`Action::Target`](crate::action::Action) so the palette lists each one
//! with its live binding (`docs/ux/target.md` §7).

use crate::action::Category;

/// A site map filter toggle.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TreeToggle {
    /// Only items in scope (and the ones above them).
    InScope,
    /// Hide items whose every request answered 404.
    Hide404,
    /// Hide items whose every response is a static asset.
    HideStatic,
    /// Clear the text and every toggle.
    Clear,
}

/// A Services filter toggle (S2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ServiceToggle {
    /// Services whose state includes `open`.
    Open,
    /// Services whose state includes `closed`.
    Closed,
    /// Services whose state includes `filtered`.
    Filtered,
    /// Only hosts in scope for tools.
    InScope,
    /// Clear the text and every toggle.
    Clear,
}

/// A status or "new" chip of the discovered-URL table (L6). Status chips
/// add up (`2xx` and `401/403` shows both); `new` narrows further.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum UrlChip {
    /// 2xx answers.
    Ok,
    /// 3xx answers.
    Redirect,
    /// 401 and 403 answers.
    Denied,
    /// 5xx answers.
    ServerError,
    /// URLs the last run found first.
    New,
}

impl UrlChip {
    /// Every chip, in bar order.
    pub const ALL: [UrlChip; 5] = [
        Self::Ok,
        Self::Redirect,
        Self::Denied,
        Self::ServerError,
        Self::New,
    ];

    /// The chip's label.
    pub fn label(self) -> &'static str {
        match self {
            Self::Ok => "2xx",
            Self::Redirect => "3xx",
            Self::Denied => "401/403",
            Self::ServerError => "5xx",
            Self::New => "new",
        }
    }
}

/// How the discovered-URL table is sorted (L6).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum UrlSort {
    /// By status, then path.
    Status,
    /// By size, then path.
    Size,
    /// By word count, then path.
    Words,
    /// By line count, then path.
    Lines,
    /// By content type, then path.
    Type,
    /// By path, digits as numbers (`/p2` before `/p10`).
    #[default]
    Path,
    /// Newest found first.
    Newest,
}

impl UrlSort {
    /// What `s` steps through, in order.
    pub const CYCLE: [UrlSort; 4] = [Self::Status, Self::Size, Self::Path, Self::Newest];

    /// Every sort, in the `Sort by ▸` submenu's order.
    pub const ALL: [UrlSort; 7] = [
        Self::Path,
        Self::Newest,
        Self::Status,
        Self::Size,
        Self::Words,
        Self::Lines,
        Self::Type,
    ];

    /// The next sort of the `s` cycle (a header-only sort goes to the
    /// first).
    pub fn next(self) -> Self {
        let i = Self::CYCLE.iter().position(|s| *s == self);
        match i {
            Some(i) => Self::CYCLE[(i + 1) % Self::CYCLE.len()],
            None => Self::CYCLE[0],
        }
    }

    /// The word the toast and the head use.
    pub fn label(self) -> &'static str {
        match self {
            Self::Status => "status",
            Self::Size => "size",
            Self::Words => "words",
            Self::Lines => "lines",
            Self::Type => "type",
            Self::Path => "path",
            Self::Newest => "newest",
        }
    }
}

/// Something the user can do in Target.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TargetCmd {
    /// Show the site map view.
    ShowSiteMap,
    /// Show the scope rule view.
    ShowScope,
    /// Expand the selected item, or go to its first child.
    Expand,
    /// Collapse the selected item, or go to its parent.
    Collapse,
    /// Expand the selected item and everything below it.
    ExpandAll,
    /// Collapse every item.
    CollapseAll,
    /// A site map filter toggle.
    Filter(TreeToggle),
    /// Add an include rule for the selected item's host (any port, path).
    IncludeHost,
    /// Add an include rule for the selected item's URL prefix.
    Include,
    /// Add an exclude rule for the selected item's host.
    ExcludeHost,
    /// Add an exclude rule for the selected item's URL prefix.
    Exclude,
    /// Remove the include rules Add to scope made for the selected item.
    RemoveFromScope,
    /// Restore the scope as it was before the last Target scope change.
    UndoScope,
    /// Open the form for a new include rule.
    RuleAddInclude,
    /// Open the form for a new exclude rule.
    RuleAddExclude,
    /// Edit the selected rule.
    RuleEdit,
    /// Enable or disable the selected rule.
    RuleToggle,
    /// Remove the selected rule (asks first).
    RuleRemove,
    /// Import rules from a TOML or scope-export JSON file.
    Import,
    /// Export the rules to a TOML or scope-export JSON file.
    Export,
    /// Build the site map from the history again.
    Rebuild,
    /// Open the selected service's menu at its `Run ▸` group (S3).
    RunAction,
    /// Run row `n` of the selected service's `Run ▸` submenu (menu only,
    /// not bindable: the rows are per service; reach them from the palette
    /// with [`TargetCmd::RunAction`]).
    RunEntry(u16),
    /// Expand or collapse tree row `n` (arrow click; not bindable).
    ToggleRow(u64),
    /// Focus field `n` of the open form (click; not bindable).
    FormField(u8),
    /// Select rule `n` and enable or disable it (box click; not bindable).
    RuleToggleAt(u64),
    /// Show the Services view (S2).
    ShowServices,
    /// Import an nmap XML or grepable scan file (asks for the path).
    ServicesImport,
    /// Scan with nmap: the form with the scope's hosts and the profiles
    /// (L9).
    ServicesScan,
    /// Select profile `n` of the open scan form (click; not bindable).
    ScanProfile(u8),
    /// Rescan the selected host with profile `n` (the host menu's
    /// `Rescan host ▸`; menu only, not bindable).
    RescanHost(u8),
    /// Read hosts, services and imports from the project again.
    ServicesReload,
    /// Expand the selected host or service, or go to its first child.
    ServicesExpand,
    /// Collapse the selected host or service, or go to its parent.
    ServicesCollapse,
    /// Expand every host.
    ServicesExpandAll,
    /// Collapse every host and service.
    ServicesCollapseAll,
    /// A Services filter toggle.
    ServicesFilter(ServiceToggle),
    /// Narrow the Services filter to the selected service's name.
    ServicesOnlyName,
    /// Show the selected HTTP service's origin in the site map.
    ServicesShowInSiteMap,
    /// Copy the selected host's address (or validated name).
    ServicesCopyHost,
    /// Copy the selected service as `host:port`.
    ServicesCopyHostPort,
    /// Copy the name tools target on the selected host (review
    /// should-fix 2).
    ServicesCopyName,
    /// Expand or collapse Services row `n` (arrow click; not bindable).
    ServicesToggleRow(u64),
    /// Show the hosts import `n` listed (a job's `[ Show in Services ]`,
    /// L1; not bindable).
    ServicesShowImport(i64),
    /// Open a Recast tab with a `GET /` for the selected HTTP service
    /// (S5; nothing is sent).
    ServicesExampleRequest,
    /// Request the selected service's ffuf hits again through hexe, into
    /// history (asks first; S5).
    ServicesReplayHits,
    /// Stop the selected service's running replay (L7, S5 fold F1).
    ServicesStopReplay,
    /// Create a finding from the selected service's latest weak TLS result
    /// (V3's create path, no confirm; S5).
    ServicesTlsFinding,
    /// Create a finding from the selected service's risky SMB results
    /// (V3's create path, no confirm; S7).
    ServicesSmbFinding,
    /// Copy `<address> <name> [<name>…]` for the hosts file, from the
    /// selected service's TLS certificate names (playtest I3; copies only).
    ServicesCopyHostsLine,
    /// Copy the shell command that appends that line to `/etc/hosts`
    /// (playtest I3; HEXE never runs it).
    ServicesCopyHostsCommand,
    /// Run row `n` of the `Run ▸` submenu with credential `k` of its
    /// credential list (S6; menu only, not bindable).
    RunEntryWith(u16, u16),
    /// Prepare the run being confirmed again with wordlist `k` of the
    /// configured ones (L3; the confirm's `Wordlist…` menu only, not
    /// bindable).
    RunWordlist(u16),
    /// Show the run confirm again after `Wordlist…` or `Edit command…`
    /// closed without a choice (review should-fix 1; not bindable).
    RunResume,
    /// Reset the open argument editor to the action's own command (L5;
    /// its `↺ Reset` row, click; not bindable).
    ArgsReset,
    /// Open the selected service's discovered-URL table (L6; Enter on its
    /// `URLs` row).
    UrlsOpen,
    /// Close the discovered-URL table, back to the tree (Esc, left).
    UrlsBack,
    /// Group the URL rows by status and size, or ungroup them.
    UrlsGroup,
    /// Step the URL sort: status, size, path, newest.
    UrlsSort,
    /// Sort the URLs by a column (a header click, the `Sort by ▸`
    /// submenu, the palette).
    UrlsSortBy(UrlSort),
    /// Select the next URL new in the last run.
    UrlsNextNew,
    /// Select the previous URL new in the last run.
    UrlsPrevNew,
    /// Mark or unmark the selected URL (a group: all of it) for a
    /// multi-row action, and move down.
    UrlsMark,
    /// A URL table chip.
    UrlsChip(UrlChip),
    /// Request the marked URLs (else the selected row's) again through
    /// hexe, into history (asks first).
    UrlsReplaySelected,
    /// Show the selected URL in the site map (a `◌` node until it is
    /// requested).
    UrlsShowInSiteMap,
    /// Run one action on every service the Services filter shows (L10):
    /// pick the action, then one confirm for all of them.
    ServicesBatch,
    /// Run choice `n` of the `Run action on matching services…` pick menu
    /// (L10; menu only, not bindable).
    BatchPick(u16),
    /// Run choice `n` of the host menu's `Run on this host's HTTP
    /// services ▸` (L10; menu only, not bindable).
    BatchHost(u16),
    /// Stop the action running on many services: cancel its jobs not
    /// ended yet (L10).
    ServicesBatchStop,
    /// Show the Credentials view (S6).
    ShowCredentials,
    /// Show the entity-graph view (M9b).
    ShowGraph,
    /// Add a credential (opens the form).
    CredAdd,
    /// Edit the selected credential.
    CredEdit,
    /// Delete the selected credential and its keychain entry (asks first).
    CredDelete,
    /// Read the selected credential's secret from the keychain and drop it
    /// (the keychain may ask to be unlocked).
    CredTest,
    /// Probe the keychain and re-read the list (after starting or
    /// unlocking a keyring; UX §16.1 fix-now 1).
    CredRecheck,
    /// Map lens (U8): peek the selected row's card under the tree (under
    /// 100 cells), or move focus between the tree and the card.
    MapPeek,
    /// Map lens (U8, `map.md` G7): the selected host's, service's or
    /// path's requests in Traffic.
    MapShowInTraffic,
    /// Map lens (U8): focus the card (palette; `Enter` opens it).
    MapFocusCard,
    /// Scroll the Map tree so row `n` sits mid-view (a minimap cell's
    /// click; not bindable).
    #[allow(dead_code)] // the minimap is a scroll bar since playtest A3
    MapScrollTo(u64),
    /// Map hosts page (MAP-E2): `← Places`, the left bar shows the places
    /// again and the hosts go back into the Map's rows.
    MapPlaces,
    /// Map hosts page (MAP-E2): the hosts on the left bar again; the keys
    /// go to them.
    MapHosts,
    /// Map hosts page (MAP-E2): check or uncheck a kind of service.
    MapKind(super::kinds::Kind),
    /// Map (MAP-E2): list every path, the visited ones, or the ones only
    /// found.
    MapSeen(super::kinds::Seen),
    /// Map (MAP-E2): the insertion points of the selected path's newest
    /// request, in Recast (opens a tab; sends nothing).
    MapInsertionPoints,
    /// Map sources (MAP-SRC): the file browser of a listed share.
    Share(ShareCmd),
    /// Select row `n` of the Map (a row's own node action; a click is the
    /// row's press; not bindable).
    MapSelectRow(u64),
    /// Scroll the Map's hosts page one step (`true`: down; the wheel; not
    /// bindable).
    MapHostsScroll(bool),
    /// Map lens (U9): back one node in the card's breadcrumb trail.
    MapBack,
    /// Map lens (U9): forward one node in the card's breadcrumb trail.
    MapForward,
    /// Go to depth `n` of the card's breadcrumb trail (a crumb's click; not
    /// bindable).
    MapCrumb(usize),
    /// Map lens (U9, QA-2253): reveal (or mask again) the selected card
    /// row's masked values for the session.
    MapRevealValue,
    /// Reveal the masked values of the card row a click's note names (its
    /// [`super::card::row_hit`] id; not bindable).
    MapRevealAt(u64),
    /// Map lens (playtest I3): copy the selected certificate name of the
    /// card (copies only).
    MapCopyCertName,
    /// Map lens (playtest I4): open the Run a tool form for subfinder on
    /// the selected certificate name's domain (never runs it).
    MapFindSubdomains,
    /// Map lens (playtest J1): remove the selected host, service or path
    /// from the Map (asks first; captured traffic stays in history).
    MapRemove,
    /// Map lens (playtest J1): put back what the last removal took.
    MapRestore,
    /// Map lens (playtest J2): open "Remove…" (everything, the filter's
    /// entries, by status code, by text or regex over the path).
    MapRemoveMatching,
    /// Read an API description from a file (OPENAPI): asks for the path,
    /// then for the server address; sends nothing.
    ImportApi,
    /// The same from the selected Traffic row's, or issue's, response.
    ImportApiResponse,
    /// Map lens (playtest J1/J2 follow-up): list the stored removals (they
    /// outlive the session) to restore one or all.
    MapRestoreRemoved,
    /// A row of that list: lift the removal filed at this time (`None`:
    /// every one). Not bindable; the list's rows run it.
    MapLiftRemoval(Option<i64>),
    /// Read the standing node's card again after it failed (the error
    /// state's click; not bindable, `nav.confirm` does it by key).
    MapCardRetry,
    /// Edit command (playtest G2): save the typed command for the project
    /// and go back to the run confirm with it (never runs it).
    EditApply,
    /// Edit command: use the typed command for this run only (back to the
    /// run confirm; nothing saved).
    EditOnce,
    /// Edit command: put the focused field back to its default.
    EditResetField,
    /// Edit command: back to the action's own command (forgets the saved
    /// edit).
    EditResetAll,
    /// Edit command: focus the next group's first field.
    EditNextGroup,
    /// Edit command: focus the previous group's first field.
    EditPrevGroup,
    /// Edit command: fold or unfold the focused field's group.
    EditFoldGroup,
    /// Edit command: focus `Raw arguments`.
    EditFocusRaw,
    /// Edit command: back to the run confirm, nothing changed.
    EditCancel,
    /// Edit command: a click on field `n` (`n` = the option count is Raw
    /// arguments): focus it; a checkbox toggles, a choice opens its menu.
    /// Not bindable.
    EditClick(u16),
    /// Edit command: a click on group header `n`: fold or unfold it. Not
    /// bindable.
    EditFoldAt(u16),
    /// Edit command: a click on field `n`'s `↺`: its default. Not bindable.
    EditResetAt(u16),
    /// Edit command: choice `n` of the open field's menu. Not bindable.
    EditPick(u16),
}

/// What the Map's file browser can do (MAP-SRC, `docs/ux/map.md` §32).
/// Only [`ShareCmd::Relist`], [`ShareCmd::Download`] and opening a folder
/// nobody listed start a tool, and each asks first (rule 9).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ShareCmd {
    /// Open the file browser on the selected share row (from the store).
    Open,
    /// Back to the services.
    Close,
    /// Up one folder (at the share's top: back to the services).
    Up,
    /// List the shown folder again (one request, after its confirmation).
    Relist,
    /// Download the selected file as evidence (asks for every file).
    Download,
    /// Copy the selected entry's UNC path.
    CopyPath,
    /// Which entries the listing shows.
    Show(ShareChip),
    /// Go to folder `n` of the path (0: the share's top; a crumb's click).
    Crumb(u16),
    /// Go to row `n` of the parent column (a click).
    Parent(u64),
    /// Select row `n` of the listing (a row's own node action).
    Select(u64),
}

/// The file browser's chips: the folder, or a flat answer over the share.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum ShareChip {
    /// The shown folder.
    #[default]
    All,
    /// Everything a re-list marked `+ − ~`.
    Changed,
    /// Names that often hold secrets.
    Interesting,
    /// Folders nobody has listed.
    NotOpened,
    /// The find's hits, over every listed share.
    Find,
}

impl ShareChip {
    /// The chips of the bar, in order.
    pub const BAR: [ShareChip; 4] = [Self::All, Self::Changed, Self::Interesting, Self::NotOpened];

    /// Its word on the bar.
    pub fn word(self) -> &'static str {
        match self {
            Self::All => "all",
            Self::Changed => "changed",
            Self::Interesting => "interesting",
            Self::NotOpened => "not opened",
            Self::Find => "find",
        }
    }
}

impl TargetCmd {
    /// Every bindable command, in palette order.
    pub fn all() -> Vec<TargetCmd> {
        vec![
            Self::ShowSiteMap,
            Self::ShowScope,
            Self::Include,
            Self::IncludeHost,
            Self::Exclude,
            Self::ExcludeHost,
            Self::RemoveFromScope,
            Self::UndoScope,
            Self::Expand,
            Self::Collapse,
            Self::ExpandAll,
            Self::CollapseAll,
            Self::Filter(TreeToggle::InScope),
            Self::Filter(TreeToggle::Hide404),
            Self::Filter(TreeToggle::HideStatic),
            Self::Filter(TreeToggle::Clear),
            Self::RuleAddInclude,
            Self::RuleAddExclude,
            Self::RuleEdit,
            Self::RuleToggle,
            Self::RuleRemove,
            Self::Import,
            Self::Export,
            Self::Rebuild,
            Self::ShowServices,
            Self::ServicesScan,
            Self::ServicesImport,
            Self::ServicesReload,
            Self::ServicesExpand,
            Self::ServicesCollapse,
            Self::ServicesExpandAll,
            Self::ServicesCollapseAll,
            Self::ServicesFilter(ServiceToggle::Open),
            Self::ServicesFilter(ServiceToggle::Closed),
            Self::ServicesFilter(ServiceToggle::Filtered),
            Self::ServicesFilter(ServiceToggle::InScope),
            Self::ServicesFilter(ServiceToggle::Clear),
            Self::ServicesOnlyName,
            Self::ServicesShowInSiteMap,
            Self::ServicesCopyHost,
            Self::ServicesCopyHostPort,
            Self::ServicesCopyName,
            Self::RunAction,
            Self::ServicesExampleRequest,
            Self::ServicesReplayHits,
            Self::ServicesStopReplay,
            Self::ServicesTlsFinding,
            Self::ServicesSmbFinding,
            Self::ServicesCopyHostsLine,
            Self::ServicesCopyHostsCommand,
            Self::ServicesBatch,
            Self::ServicesBatchStop,
            Self::UrlsOpen,
            Self::UrlsBack,
            Self::UrlsGroup,
            Self::UrlsSort,
            Self::UrlsSortBy(UrlSort::Path),
            Self::UrlsSortBy(UrlSort::Newest),
            Self::UrlsSortBy(UrlSort::Status),
            Self::UrlsSortBy(UrlSort::Size),
            Self::UrlsSortBy(UrlSort::Words),
            Self::UrlsSortBy(UrlSort::Lines),
            Self::UrlsSortBy(UrlSort::Type),
            Self::UrlsNextNew,
            Self::UrlsPrevNew,
            Self::UrlsMark,
            Self::UrlsChip(UrlChip::Ok),
            Self::UrlsChip(UrlChip::Redirect),
            Self::UrlsChip(UrlChip::Denied),
            Self::UrlsChip(UrlChip::ServerError),
            Self::UrlsChip(UrlChip::New),
            Self::UrlsReplaySelected,
            Self::UrlsShowInSiteMap,
            Self::ShowCredentials,
            Self::ShowGraph,
            Self::CredAdd,
            Self::CredEdit,
            Self::CredDelete,
            Self::CredTest,
            Self::CredRecheck,
            Self::MapPeek,
            Self::MapPlaces,
            Self::MapHosts,
            Self::MapKind(super::kinds::Kind::Http),
            Self::MapKind(super::kinds::Kind::Smb),
            Self::MapKind(super::kinds::Kind::Ssh),
            Self::MapKind(super::kinds::Kind::Database),
            Self::MapKind(super::kinds::Kind::Mail),
            Self::MapKind(super::kinds::Kind::Remote),
            Self::MapKind(super::kinds::Kind::Other),
            Self::MapSeen(super::kinds::Seen::All),
            Self::MapSeen(super::kinds::Seen::Visited),
            Self::MapSeen(super::kinds::Seen::Found),
            Self::MapInsertionPoints,
            Self::Share(ShareCmd::Open),
            Self::Share(ShareCmd::Close),
            Self::Share(ShareCmd::Up),
            Self::Share(ShareCmd::Relist),
            Self::Share(ShareCmd::Download),
            Self::Share(ShareCmd::CopyPath),
            Self::Share(ShareCmd::Show(ShareChip::All)),
            Self::Share(ShareCmd::Show(ShareChip::Changed)),
            Self::Share(ShareCmd::Show(ShareChip::Interesting)),
            Self::Share(ShareCmd::Show(ShareChip::NotOpened)),
            Self::MapShowInTraffic,
            Self::MapFocusCard,
            Self::MapBack,
            Self::MapForward,
            Self::MapRevealValue,
            Self::MapCopyCertName,
            Self::MapFindSubdomains,
            Self::MapRemove,
            Self::MapRestore,
            Self::ImportApi,
            Self::ImportApiResponse,
            Self::MapRemoveMatching,
            Self::MapRestoreRemoved,
            Self::EditApply,
            Self::EditOnce,
            Self::EditResetField,
            Self::EditResetAll,
            Self::EditNextGroup,
            Self::EditPrevGroup,
            Self::EditFoldGroup,
            Self::EditFocusRaw,
            Self::EditCancel,
        ]
    }

    /// True for commands of the Credentials view (S6).
    pub fn is_creds(self) -> bool {
        matches!(
            self,
            Self::ShowCredentials
                | Self::CredAdd
                | Self::CredEdit
                | Self::CredDelete
                | Self::CredTest
                | Self::CredRecheck
        )
    }

    /// True for commands of the Services view (S2).
    pub fn is_services(self) -> bool {
        matches!(
            self,
            Self::ShowServices
                | Self::ServicesImport
                | Self::ServicesScan
                | Self::RescanHost(_)
                | Self::ServicesReload
                | Self::ServicesExpand
                | Self::ServicesCollapse
                | Self::ServicesExpandAll
                | Self::ServicesCollapseAll
                | Self::ServicesFilter(_)
                | Self::ServicesOnlyName
                | Self::ServicesShowInSiteMap
                | Self::ServicesCopyHost
                | Self::ServicesCopyHostPort
                | Self::ServicesCopyName
                | Self::ServicesToggleRow(_)
                | Self::ServicesShowImport(_)
                | Self::ServicesExampleRequest
                | Self::ServicesReplayHits
                | Self::ServicesStopReplay
                | Self::ServicesTlsFinding
                | Self::ServicesSmbFinding
                | Self::ServicesCopyHostsLine
                | Self::ServicesCopyHostsCommand
                | Self::ServicesBatch
                | Self::BatchPick(_)
                | Self::BatchHost(_)
                | Self::ServicesBatchStop
                | Self::UrlsOpen
                | Self::UrlsBack
                | Self::UrlsGroup
                | Self::UrlsSort
                | Self::UrlsSortBy(_)
                | Self::UrlsNextNew
                | Self::UrlsPrevNew
                | Self::UrlsMark
                | Self::UrlsChip(_)
                | Self::UrlsReplaySelected
                | Self::UrlsShowInSiteMap
        )
    }

    /// True for commands that act on the scope view (the app shows it
    /// first when one runs from elsewhere).
    pub fn wants_scope_view(self) -> bool {
        matches!(
            self,
            Self::RuleAddInclude
                | Self::RuleAddExclude
                | Self::RuleEdit
                | Self::RuleToggle
                | Self::RuleRemove
                | Self::Import
                | Self::Export
        )
    }

    /// Keymap id, palette title and category.
    pub fn meta(self) -> (&'static str, &'static str, Category) {
        use Category as C;
        let (id, title) = match self {
            Self::ShowSiteMap => return ("target.show_site_map", "Show site map", C::Navigation),
            Self::ShowScope => return ("target.show_scope", "Show scope rules", C::Navigation),
            Self::Expand => ("target.expand", "Expand site map item"),
            Self::Collapse => ("target.collapse", "Collapse site map item"),
            Self::ExpandAll => ("target.expand_all", "Expand everything below site map item"),
            Self::CollapseAll => ("target.collapse_all", "Collapse the whole site map"),
            Self::Filter(TreeToggle::InScope) => (
                "target.filter.in_scope",
                "Toggle site map filter: only in scope",
            ),
            Self::Filter(TreeToggle::Hide404) => (
                "target.filter.hide_404",
                "Toggle site map filter: hide not found",
            ),
            Self::Filter(TreeToggle::HideStatic) => (
                "target.filter.hide_static",
                "Toggle site map filter: hide static",
            ),
            Self::Filter(TreeToggle::Clear) => ("target.filter.clear", "Clear site map filters"),
            Self::IncludeHost => ("target.scope.include_host", "Add host to scope"),
            Self::Include => ("target.scope.include", "Add to scope"),
            Self::ExcludeHost => ("target.scope.exclude_host", "Exclude host from scope"),
            Self::Exclude => ("target.scope.exclude", "Exclude from scope"),
            Self::RemoveFromScope => ("target.scope.remove", "Remove from scope"),
            Self::UndoScope => ("target.scope.undo", "Undo scope change"),
            Self::RuleAddInclude => ("target.rule.add_include", "Add include rule"),
            Self::RuleAddExclude => ("target.rule.add_exclude", "Add exclude rule"),
            Self::RuleEdit => ("target.rule.edit", "Edit scope rule"),
            Self::RuleToggle => ("target.rule.toggle", "Enable or disable scope rule"),
            Self::RuleRemove => ("target.rule.remove", "Remove scope rule"),
            Self::Import => ("target.scope.import", "Import scope rules"),
            Self::Export => ("target.scope.export", "Export scope rules"),
            Self::Rebuild => ("target.rebuild", "Rebuild site map"),
            Self::ShowServices => return ("target.show_services", "Show services", C::Navigation),
            Self::ServicesImport => ("target.services.import", "Import scan…"),
            Self::ServicesScan => ("target.services.scan", "Scan with nmap…"),
            Self::RescanHost(_) => ("target.services.rescan_host", "Rescan host with nmap"),
            Self::ServicesReload => ("target.services.reload", "Reload services"),
            Self::ServicesExpand => ("target.services.expand", "Expand host or service"),
            Self::ServicesCollapse => ("target.services.collapse", "Collapse host or service"),
            Self::ServicesExpandAll => ("target.services.expand_all", "Expand every host"),
            Self::ServicesCollapseAll => (
                "target.services.collapse_all",
                "Collapse every host and service",
            ),
            Self::ServicesFilter(ServiceToggle::Open) => (
                "target.services.filter.open",
                "Toggle services filter: open",
            ),
            Self::ServicesFilter(ServiceToggle::Closed) => (
                "target.services.filter.closed",
                "Toggle services filter: closed",
            ),
            Self::ServicesFilter(ServiceToggle::Filtered) => (
                "target.services.filter.filtered",
                "Toggle services filter: filtered",
            ),
            Self::ServicesFilter(ServiceToggle::InScope) => (
                "target.services.filter.in_scope",
                "Toggle services filter: only in scope",
            ),
            Self::ServicesFilter(ServiceToggle::Clear) => {
                ("target.services.filter.clear", "Clear services filters")
            }
            Self::ServicesOnlyName => (
                "target.services.only_name",
                "Show only services with this name",
            ),
            Self::ServicesShowInSiteMap => (
                "target.services.show_in_site_map",
                "Show service in site map",
            ),
            // Ids kept (keymap.toml), titles say what is copied (L3/L5
            // review should-fix 2).
            Self::ServicesCopyHost => ("target.services.copy_host", "Copy address"),
            Self::ServicesCopyHostPort => ("target.services.copy_host_port", "Copy address:port"),
            Self::ServicesCopyName => ("target.services.copy_name", "Copy name"),
            Self::ServicesExampleRequest => (
                "target.services.example_request",
                "Send example request to Recast",
            ),
            Self::ServicesReplayHits => (
                "target.services.replay_hits",
                "Replay ffuf hits through hexe…",
            ),
            Self::ServicesStopReplay => ("target.services.stop_replay", "Stop replaying ffuf hits"),
            Self::ServicesTlsFinding => (
                "target.services.tls_finding",
                "Create finding from TLS result",
            ),
            Self::ServicesCopyHostsLine => {
                ("target.services.copy_hosts_line", "Copy hosts-file line")
            }
            Self::ServicesCopyHostsCommand => (
                "target.services.copy_hosts_command",
                "Copy command to add the hosts-file line",
            ),
            Self::ServicesSmbFinding => (
                "target.services.smb_finding",
                "Create finding from SMB result",
            ),
            Self::ServicesBatch => (
                "target.services.run_on_matching",
                "Run action on matching services…",
            ),
            Self::ServicesBatchStop => (
                "target.services.stop_batch",
                "Stop action on matching services",
            ),
            Self::BatchPick(_) => ("target.batch_pick", "Run action on these services"),
            Self::BatchHost(_) => ("target.batch_host", "Run action on host's HTTP services"),
            Self::ServicesToggleRow(_) => {
                return (
                    "mouse.target_services_toggle",
                    "Expand or collapse",
                    C::Mouse,
                )
            }
            Self::ServicesShowImport(_) => {
                return ("mouse.target_services_show_import", "Show in Map", C::Mouse)
            }
            Self::UrlsOpen => ("target.urls.open", "Show discovered URLs"),
            Self::UrlsBack => ("target.urls.back", "Back from URLs to services"),
            Self::UrlsGroup => ("target.urls.group", "Group URLs by status and size"),
            Self::UrlsSort => ("target.urls.sort", "Sort URLs: next order"),
            Self::UrlsNextNew => ("target.urls.next_new", "Next new URL"),
            Self::UrlsPrevNew => ("target.urls.prev_new", "Previous new URL"),
            Self::UrlsMark => ("target.urls.mark", "Mark URL for Replay selected"),
            Self::UrlsChip(UrlChip::Ok) => ("target.urls.filter.2xx", "Toggle URL filter: 2xx"),
            Self::UrlsChip(UrlChip::Redirect) => {
                ("target.urls.filter.3xx", "Toggle URL filter: 3xx")
            }
            Self::UrlsChip(UrlChip::Denied) => {
                ("target.urls.filter.denied", "Toggle URL filter: 401/403")
            }
            Self::UrlsChip(UrlChip::ServerError) => {
                ("target.urls.filter.5xx", "Toggle URL filter: 5xx")
            }
            Self::UrlsChip(UrlChip::New) => ("target.urls.filter.new", "Toggle URL filter: new"),
            Self::UrlsReplaySelected => ("target.urls.replay", "Replay selected URLs…"),
            Self::UrlsShowInSiteMap => ("target.urls.show_in_site_map", "Show URL in site map"),
            Self::UrlsSortBy(UrlSort::Path) => ("target.urls.sort_by.path", "Sort URLs by path"),
            Self::UrlsSortBy(UrlSort::Newest) => {
                ("target.urls.sort_by.newest", "Sort URLs by newest")
            }
            Self::UrlsSortBy(UrlSort::Status) => {
                ("target.urls.sort_by.status", "Sort URLs by status")
            }
            Self::UrlsSortBy(UrlSort::Size) => ("target.urls.sort_by.size", "Sort URLs by size"),
            Self::UrlsSortBy(UrlSort::Words) => ("target.urls.sort_by.words", "Sort URLs by words"),
            Self::UrlsSortBy(UrlSort::Lines) => ("target.urls.sort_by.lines", "Sort URLs by lines"),
            Self::UrlsSortBy(UrlSort::Type) => ("target.urls.sort_by.type", "Sort URLs by type"),
            Self::RunAction => ("target.run_action", "Run action on service…"),
            Self::RunEntry(_) => ("target.run_entry", "Run service action"),
            Self::RunEntryWith(..) => (
                "target.run_entry_with",
                "Run service action with credential",
            ),
            Self::RunWordlist(_) => ("target.run_wordlist", "Run with wordlist"),
            Self::RunResume => ("target.run_resume", "Back to the run confirmation"),
            Self::ShowCredentials => {
                return ("target.show_credentials", "Show credentials", C::Navigation)
            }
            Self::ShowGraph => return ("target.show_graph", "Show entity graph", C::Navigation),
            Self::CredAdd => ("target.creds.add", "Add credential…"),
            Self::CredEdit => ("target.creds.edit", "Edit credential…"),
            Self::CredDelete => ("target.creds.delete", "Delete credential…"),
            Self::CredTest => ("target.creds.test", "Test credential unlock"),
            Self::CredRecheck => ("target.creds.recheck", "Check the keychain again"),
            // U8: the Map lens's own ids (`map.md` §17; provisional keys).
            Self::MapPeek => ("map.peek", "Peek the Map card"),
            Self::MapShowInTraffic => ("map.show_in_traffic", "Show these requests in Traffic"),
            Self::MapFocusCard => ("map.focus_card", "Focus the Map card"),
            Self::MapScrollTo(_) => {
                return ("mouse.map_scroll_to", "Scroll the Map tree", C::Mouse)
            }
            Self::MapPlaces => ("map.places", "Map: back to Places on the left bar"),
            Self::MapHosts => ("map.hosts", "Map: hosts on the left bar"),
            Self::MapKind(k) => {
                use super::kinds::Kind as K;
                match k {
                    K::Http => ("map.kind.http", "Map: show or hide http(s) services"),
                    K::Smb => ("map.kind.smb", "Map: show or hide smb services"),
                    K::Ssh => ("map.kind.ssh", "Map: show or hide ssh services"),
                    K::Database => ("map.kind.database", "Map: show or hide database services"),
                    K::Mail => ("map.kind.mail", "Map: show or hide mail services"),
                    K::Remote => ("map.kind.remote", "Map: show or hide rdp/vnc services"),
                    K::Other => ("map.kind.other", "Map: show or hide other services"),
                }
            }
            Self::MapSeen(s) => {
                use super::kinds::Seen as S;
                match s {
                    S::All => ("map.seen.all", "Map: list every path"),
                    S::Visited => ("map.seen.visited", "Map: list visited paths only"),
                    S::Found => ("map.seen.found", "Map: list found paths only"),
                }
            }
            Self::MapInsertionPoints => (
                "map.insertion_points",
                "Insertion points of the selected path's request",
            ),
            Self::Share(c) => {
                use ShareChip as F;
                use ShareCmd as S;
                match c {
                    S::Open => ("shares.open", "Browse the selected share"),
                    S::Close => ("shares.close", "Shares: back to the services"),
                    S::Up => ("shares.up", "Shares: up one folder"),
                    S::Relist => ("shares.relist", "Shares: list this folder again"),
                    S::Download => ("shares.download", "Shares: download the selected file…"),
                    S::CopyPath => ("shares.copy_path", "Shares: copy the selected path"),
                    S::Show(F::All) => ("shares.show.all", "Shares: show the folder"),
                    S::Show(F::Changed) => ("shares.show.changed", "Shares: show what changed"),
                    S::Show(F::Interesting) => {
                        ("shares.show.interesting", "Shares: show interesting names")
                    }
                    S::Show(F::NotOpened) => (
                        "shares.show.not_opened",
                        "Shares: show folders not opened yet",
                    ),
                    S::Show(F::Find) => {
                        return (
                            "mouse.shares_find",
                            "Shares: show the find's hits",
                            C::Mouse,
                        )
                    }
                    S::Crumb(_) => {
                        return ("mouse.shares_crumb", "Go to a folder of the path", C::Mouse)
                    }
                    S::Parent(_) => {
                        return (
                            "mouse.shares_parent",
                            "Go to a folder beside this one",
                            C::Mouse,
                        )
                    }
                    S::Select(_) => return ("mouse.shares_select", "Select", C::Mouse),
                }
            }
            Self::MapSelectRow(_) => return ("mouse.map_select_row", "Select", C::Mouse),
            Self::MapHostsScroll(true) => {
                return (
                    "mouse.map_hosts_scroll_down",
                    "Scroll the Map's hosts down",
                    C::Mouse,
                )
            }
            Self::MapHostsScroll(false) => {
                return (
                    "mouse.map_hosts_scroll_up",
                    "Scroll the Map's hosts up",
                    C::Mouse,
                )
            }
            Self::MapBack => ("map.back", "Back one node in the Map card"),
            Self::MapForward => ("map.forward", "Forward one node in the Map card"),
            Self::MapCrumb(_) => return ("mouse.map_crumb", "Go to a Map card crumb", C::Mouse),
            Self::MapRevealValue => ("map.reveal_value", "Reveal a masked value on the Map card"),
            Self::MapCopyCertName => ("map.copy_cert_name", "Copy the selected certificate name"),
            Self::MapFindSubdomains => (
                "map.find_subdomains",
                "Find subdomains of the selected certificate name…",
            ),
            Self::MapRemove => ("map.remove", "Remove from the Map…"),
            Self::MapRestore => ("map.restore", "Restore the last removal from the Map"),
            Self::MapRemoveMatching => ("map.remove_matching", "Remove entries from the Map…"),
            Self::ImportApi => ("target.import_api", "Import API description…"),
            Self::ImportApiResponse => (
                "target.import_api_response",
                "Import API description from this response",
            ),
            Self::MapRestoreRemoved => ("map.restore_removed", "Restore removed entries…"),
            Self::MapLiftRemoval(_) => ("map.lift_removal", "Restore a removed entry"),
            Self::MapRevealAt(_) => {
                return (
                    "mouse.map_reveal",
                    "Reveal a masked Map card value",
                    C::Mouse,
                )
            }
            Self::MapCardRetry => {
                return ("mouse.map_card_retry", "Read the Map card again", C::Mouse)
            }
            Self::ToggleRow(_) => return ("mouse.target_toggle", "Expand or collapse", C::Mouse),
            Self::FormField(_) => return ("mouse.target_field", "Focus field", C::Mouse),
            Self::ScanProfile(_) => {
                return ("mouse.target_scan_profile", "Pick scan profile", C::Mouse)
            }
            Self::ArgsReset => return ("mouse.target_args_reset", "Reset the command", C::Mouse),
            Self::EditApply => ("edit_command.apply", "Edit command: save for the project"),
            Self::EditOnce => ("edit_command.once", "Edit command: use for this run only"),
            Self::EditResetField => ("edit_command.reset_field", "Edit command: reset the field"),
            Self::EditResetAll => (
                "edit_command.reset_all",
                "Edit command: back to the action's command",
            ),
            Self::EditNextGroup => ("edit_command.next_group", "Edit command: next group"),
            Self::EditPrevGroup => ("edit_command.prev_group", "Edit command: previous group"),
            Self::EditFoldGroup => ("edit_command.fold_group", "Edit command: fold the group"),
            Self::EditFocusRaw => ("edit_command.focus_raw", "Edit command: raw arguments"),
            Self::EditCancel => ("edit_command.cancel", "Edit command: cancel"),
            Self::EditClick(_) => return ("mouse.edit_command_field", "Focus field", C::Mouse),
            Self::EditFoldAt(_) => return ("mouse.edit_command_fold", "Fold the group", C::Mouse),
            Self::EditResetAt(_) => {
                return ("mouse.edit_command_reset", "Reset the field", C::Mouse)
            }
            Self::EditPick(_) => return ("mouse.edit_command_pick", "Pick a value", C::Mouse),
            Self::RuleToggleAt(_) => {
                return (
                    "mouse.target_rule_toggle",
                    "Enable or disable rule",
                    C::Mouse,
                )
            }
        };
        (id, title, C::Target)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn ids_are_unique_and_namespaced() {
        let all = TargetCmd::all();
        let ids: HashSet<_> = all.iter().map(|c| c.meta().0).collect();
        assert_eq!(ids.len(), all.len());
        assert!(all.iter().all(|c| c.meta().0.starts_with("target.")
            || c.meta().0.starts_with("map.")
            || c.meta().0.starts_with("shares.")
            || c.meta().0.starts_with("edit_command.")));
        assert!(all.iter().all(|c| c.meta().2 != Category::Mouse));
        assert!(!all.contains(&TargetCmd::ToggleRow(0)), "not bindable");
        assert!(
            !all.contains(&TargetCmd::ServicesToggleRow(0)),
            "not bindable"
        );
        // Services commands never pull the scope view up.
        assert!(all
            .iter()
            .filter(|c| c.is_services())
            .all(|c| !c.wants_scope_view()));
    }
}
