//! Map sources (MAP-SRC, `docs/ux/map.md` §32): the file browser of a
//! listed share, the state and what the keys and the mouse do to it.
//!
//! Entering a share row of the Map (`shares.open`, `nav.confirm`,
//! `target.expand`, a double click) puts a [`Browser`] in place of the
//! rows and the card: the folder beside this one │ the folder │ what the
//! selected entry is. Everything it shows was **read from the store**
//! ([`Call::Open`], [`Call::Flat`]): walking listed folders, the chips and
//! a find send nothing. Three things start a tool, and each goes through
//! the engine's gate first ([`Call::Prepare`], then [`Call::Submit`];
//! rule 9): opening a folder nobody listed, `shares.relist` and
//! `shares.download`. What the gate still needs is asked in a dialog that
//! shows the exact command: a share's first listing once per host, share
//! and account, a download for every file.
//!
//! Names, sizes and times are the target's: they are escaped for display
//! and carried as untrusted text in the tree ([`super::shares_nodes`]).

use std::collections::HashMap;

use hexe_core::assets::{Host, Service, ServiceId};
use hexe_core::jobs::JobId;
use hexe_core::rtree::browse::{Needs, Prepared};
use hexe_core::rtree::store::Filter;
use hexe_core::rtree::{Change, EntryKind, Hit, Node, Root, RootId};

use super::actions::{ShareChip, ShareCmd};
use super::surface::{clean, RowKind};
use super::{Target, TargetApi};
use crate::action::Action;
use crate::dialog::{Dialog, DialogId};
use crate::engine::rtree::{Ask, BrowseAs, RtreeReply, Want};
use crate::engine::{EngineNotice, RequestId};
use crate::hit::HitTarget;
use crate::line_input::LineInput;
use crate::toast::ToastLevel;
use crate::tools::{AppRequest, ToolCx, ToolId};

/// The listing's pane number in a row's press (no pane of the Map's set:
/// the browser stands in the tree pane's place).
pub const SHARE_LIST: usize = 8;
/// The parent column's pane number in a row's press.
pub const SHARE_PARENT: usize = 9;
/// Most entries of one folder the browser holds (the store's window).
pub const WINDOW: usize = 2_000;
/// Most hits of a chip or a find.
pub const FLAT: usize = 500;

/// One call on the remote tree ([`TargetApi::rtree`]).
#[derive(Debug, Clone)]
pub enum Call {
    /// The roots (shares) of a service.
    Roots(ServiceId),
    /// A folder and its children, by path, from the store.
    Open(RootId, Vec<String>),
    /// A chip's or a find's flat answer, from the store.
    Flat(Filter),
    /// Check one browse run; nothing is sent.
    Prepare(Box<Ask>),
    /// Queue a prepared run (`true`: confirmed in the dialog just now).
    Submit(Box<Prepared>, bool),
}

/// What a browse run is for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Intent {
    /// List the folder at `path`; `enter`: go into it when it arrives.
    List {
        /// The share it is on.
        root: RootId,
        /// The folder, from the share's top.
        path: Vec<String>,
        /// Go into it when the listing lands (the user pressed "open").
        enter: bool,
    },
    /// Download the file at `path`.
    Get {
        /// The share it is on.
        root: RootId,
        /// The file, from the share's top.
        path: Vec<String>,
        /// Its size as the listing said.
        size: Option<u64>,
    },
}

impl Intent {
    fn path(&self) -> &[String] {
        match self {
            Self::List { path, .. } | Self::Get { path, .. } => path,
        }
    }

    fn root(&self) -> RootId {
        match self {
            Self::List { root, .. } | Self::Get { root, .. } => *root,
        }
    }
}

/// A run waiting for its confirmation.
#[derive(Debug, Clone)]
pub struct Asking {
    /// The open dialog.
    pub dialog: DialogId,
    /// What it is for.
    pub intent: Intent,
    /// The checked run.
    pub prepared: Box<Prepared>,
    /// The question as the dialog words it: its title, then its lines
    /// (who, what it does, what the source says about the run). Kept so
    /// the tree can say it too (MAP-SRC2).
    pub question: Vec<String>,
}

/// A folder as the store has it: its share, its path, itself, its children.
pub type Peek = (RootId, Vec<String>, Option<Node>, Vec<Node>);

/// The file browser of one share.
#[derive(Debug, Clone)]
pub struct Browser {
    /// The host.
    pub host: Host,
    /// Its SMB service.
    pub service: Service,
    /// The host's label on the Map (escaped).
    pub host_label: String,
    /// Its address as tools are pointed at it (UNC paths, evidence).
    pub address: String,
    /// The key of the Map row the browser was opened from.
    pub from: Option<super::surface::SKey>,
    /// The service's shares, by name.
    pub roots: Vec<Root>,
    /// The share being browsed.
    pub root: RootId,
    /// The shown folder, as names from the share's top.
    pub path: Vec<String>,
    /// The shown folder itself (`None` until the store answered).
    pub dir: Option<Node>,
    /// Its entries, folders first.
    pub rows: Vec<Node>,
    /// The selected row of what the listing shows.
    pub sel: usize,
    /// The first drawn row.
    pub offset: usize,
    /// Rows the listing draws (from the last frame).
    pub view_rows: usize,
    /// The folders beside the shown one (its parent's children).
    pub beside: Vec<Node>,
    /// The selected folder's own entries, from the store: what opening it
    /// will show (its share, its path, itself, its children).
    pub peek: Option<Peek>,
    /// What the listing shows.
    pub chip: ShareChip,
    /// A chip's or the find's hits.
    pub hits: Vec<Hit>,
    /// The find field while it is open.
    pub find: Option<LineInput>,
    /// The find's text (kept when the field closes).
    pub find_text: String,
    /// Who the next run logs in as.
    pub account: BrowseAs,
    /// The account's name as shown (`CORP\svc_backup`, `guest`).
    pub account_label: String,
    /// The accounts the confirm can switch to (stored credentials).
    pub accounts: Vec<(BrowseAs, String)>,
    /// Checks under way: what each was asked for.
    pub checking: Vec<(RequestId, Intent, bool)>,
    /// The open confirmation.
    pub asking: Option<Asking>,
    /// Submitted runs whose job id has not arrived.
    pub queued: Vec<(RequestId, Intent)>,
    /// Running jobs and what each is for.
    pub jobs: HashMap<JobId, Intent>,
    /// The name to select once the folder's rows arrive (coming back up).
    pub select_name: Option<String>,
    /// The spinner's frame.
    pub frame: usize,
    /// The current year (UTC), so this year's times read `14 Dec 02:00`.
    pub year: i64,
}

impl Browser {
    /// The browsed share.
    pub fn share(&self) -> Option<&Root> {
        self.roots.iter().find(|r| r.id == self.root)
    }

    /// The share's name.
    pub fn share_name(&self) -> &str {
        self.share().map_or("", |r| r.name.as_str())
    }

    /// The kind of root (share, export, ftp root).
    pub fn kind(&self) -> hexe_core::rtree::RootKind {
        self.share()
            .map_or(hexe_core::rtree::RootKind::SmbShare, |r| r.kind)
    }

    /// True while the listing is a flat answer (a chip or the find).
    pub fn flat(&self) -> bool {
        self.chip != ShareChip::All
    }

    /// How many rows the listing has.
    pub fn len(&self) -> usize {
        if self.flat() {
            self.hits.len()
        } else {
            self.rows.len()
        }
    }

    /// The selected entry.
    pub fn selected(&self) -> Option<&Node> {
        if self.flat() {
            self.hits.get(self.sel).map(|h| &h.node)
        } else {
            self.rows.get(self.sel)
        }
    }

    /// The selected entry's path from the share's top.
    pub fn selected_path(&self) -> Option<Vec<String>> {
        let mut path = if self.flat() {
            self.hits.get(self.sel)?.dir.clone()
        } else {
            self.path.clone()
        };
        path.push(self.selected()?.name.clone());
        Some(path)
    }

    /// The share row `i` of the listing is on. A find runs over every
    /// share of the project, so a hit names its own.
    fn row_root(&self, i: usize) -> RootId {
        if self.flat() {
            self.hits.get(i).map_or(self.root, |h| h.node.root)
        } else {
            self.root
        }
    }

    /// Where the selected entry is: its share, if that is one of this
    /// service's, and its path. What an action on the entry works on
    /// (RT2): never the open share with a hit's path.
    pub fn aim(&self) -> Option<(Option<&Root>, Vec<String>)> {
        let id = self.row_root(self.sel);
        Some((
            self.roots.iter().find(|r| r.id == id),
            self.selected_path()?,
        ))
    }

    /// True while a listing of the folder at `path` of `root` is under way.
    pub fn listing(&self, root: RootId, path: &[String]) -> bool {
        let is = |i: &Intent| matches!(i, Intent::List { root: r, path: p, .. } if *r == root && p == path);
        self.jobs.values().any(is)
            || self.queued.iter().any(|(_, i)| is(i))
            || self.checking.iter().any(|(_, i, _)| is(i))
    }

    /// True while the file at `path` of `root` is being downloaded.
    pub fn fetching(&self, root: RootId, path: &[String]) -> bool {
        let is = |i: &Intent| matches!(i, Intent::Get { root: r, path: p, .. } if *r == root && p == path);
        self.jobs.values().any(is) || self.queued.iter().any(|(_, i)| is(i))
    }

    /// True while anything runs (the spinner ticks).
    pub fn busy(&self) -> bool {
        !self.jobs.is_empty() || !self.queued.is_empty() || !self.checking.is_empty()
    }

    /// Keeps the selection in the window (after the window changed).
    pub fn keep_in_view(&mut self) {
        self.clamp();
    }

    /// Keeps the selection in the window.
    fn clamp(&mut self) {
        let len = self.len();
        self.sel = self.sel.min(len.saturating_sub(1));
        let rows = self.view_rows.max(1);
        if self.sel < self.offset {
            self.offset = self.sel;
        } else if self.sel >= self.offset + rows {
            self.offset = self.sel + 1 - rows;
        }
        self.offset = self.offset.min(len.saturating_sub(rows));
    }

    fn move_by(&mut self, delta: i64) {
        let len = self.len();
        if len == 0 {
            return;
        }
        let at = i64::try_from(self.sel).unwrap_or(i64::MAX);
        let last = i64::try_from(len - 1).unwrap_or(i64::MAX);
        self.sel = usize::try_from(at.saturating_add(delta).clamp(0, last)).unwrap_or(0);
        self.clamp();
    }

    /// The identity of the account, as the store keys it.
    pub fn identity(&self) -> String {
        self.account_label.to_lowercase()
    }

    /// What the account may do on the share (`read`, `read · write`,
    /// `no access`), if a tool said.
    pub fn access_word(&self) -> Option<&'static str> {
        let me = self.identity();
        let share = self.share()?;
        let a = share
            .access
            .iter()
            .find(|a| a.identity == me)
            .or_else(|| share.access.first())?;
        Some(match (a.read, a.write) {
            (true, true) => "read · write",
            (true, false) => "read",
            (false, true) => "write",
            (false, false) => "no access",
        })
    }
}

/// The label of a stored credential as an account (`CORP\svc_backup`).
fn cred_label(c: &hexe_core::creds::CredentialRef) -> String {
    if c.domain.is_empty() {
        c.username.clone()
    } else {
        format!("{}\\{}", c.domain, c.username)
    }
}

/// A path for display and copy, in the shape of the root's kind: a UNC
/// for a share (`\\\\host\\share\\a\\b`), `nfs://host/export/a`,
/// `ftp://host/a`.
pub fn location(
    kind: hexe_core::rtree::RootKind,
    host: &str,
    root: &str,
    path: &[String],
) -> String {
    hexe_core::rtree::browse::display_path(kind, host, root, path)
}

/// The label of the path fact for roots of `kind`.
pub fn location_label(kind: hexe_core::rtree::RootKind) -> &'static str {
    match kind {
        hexe_core::rtree::RootKind::SmbShare => "UNC",
        _ => "URL",
    }
}

/// Seconds since the epoch as `14 Dec 02:00` (this `year`) or
/// `2 Mar 2025`, UTC.
pub fn when(secs: i64, year: i64) -> String {
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    // Days to a civil date (Howard Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    let month = MONTHS[usize::try_from(m - 1).unwrap_or(0).min(11)];
    if y == year {
        format!("{d:>2} {month} {:02}:{:02}", rem / 3_600, rem % 3_600 / 60)
    } else {
        format!("{d:>2} {month} {y}")
    }
}

/// The year of `secs` since the epoch (UTC).
pub fn year_of(secs: i64) -> i64 {
    let z = secs.div_euclid(86_400) + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    yoe + era * 400 + i64::from(mp >= 10)
}

/// Now, by the clock tests hold still: the browser leaves the year out of this
/// year's dates, so a snapshot must not change on 1 January.
fn now_secs() -> i64 {
    crate::tools::wall_now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(0))
}

impl Target {
    /// The share the selected Map row stands for.
    pub(super) fn share_row(&self) -> Option<&Root> {
        match self.surface.selected_row()?.kind {
            RowKind::Share { share, .. } => self.surface.shares().get(share),
            _ => None,
        }
    }

    /// True while the file browser shows.
    pub(super) fn browsing(&self) -> bool {
        self.browser.is_some() && self.surface_on()
    }

    /// The find field of the open folder while it has the keys.
    pub(super) fn share_field(&mut self) -> Option<crate::ui::roles::field::TextField<'_>> {
        use crate::ui::roles::field::{help, TextField};
        if !self.share_typing() {
            return None;
        }
        let f = self.browser.as_mut()?.find.as_mut()?;
        Some(TextField::new(f, help::SEARCH))
    }

    /// True while the browser's find field has the keys.
    pub(super) fn share_typing(&self) -> bool {
        self.browsing() && self.browser.as_ref().is_some_and(|b| b.find.is_some())
    }

    /// `shares.*`.
    pub(super) fn share_command(
        &mut self,
        cmd: ShareCmd,
        api: Option<&dyn TargetApi>,
        cx: &mut ToolCx,
    ) {
        if cmd == ShareCmd::Open {
            self.share_open(api, cx);
            return;
        }
        if self.browser.is_none() {
            cx.toast(
                "Open a share or export first · its Map row",
                ToastLevel::Info,
            );
            return;
        }
        match cmd {
            ShareCmd::Open => {}
            ShareCmd::Close => self.share_close(api),
            ShareCmd::Up => self.share_up(api),
            ShareCmd::Relist => {
                let Some(b) = self.browser.as_ref() else {
                    return;
                };
                if b.flat() {
                    // As its button: the rows are no folder.
                    cx.toast(
                        "These rows are from several folders · open one first",
                        ToastLevel::Info,
                    );
                    return;
                }
                let (root, path) = (b.root, b.path.clone());
                self.share_ask(
                    Intent::List {
                        root,
                        path,
                        enter: false,
                    },
                    api,
                    cx,
                );
            }
            ShareCmd::Download => self.share_download(api, cx),
            ShareCmd::CopyPath => {
                let Some(b) = self.browser.as_ref() else {
                    return;
                };
                let text = match b.aim() {
                    Some((Some(r), path)) => location(r.kind, &b.address, &r.name, &path),
                    Some((None, _)) => {
                        elsewhere(b, cx);
                        return;
                    }
                    None => location(b.kind(), &b.address, b.share_name(), &b.path),
                };
                cx.request(AppRequest::Copy { text, what: "path" });
            }
            ShareCmd::Show(chip) => self.share_show(chip, api),
            ShareCmd::Crumb(n) => {
                let n = usize::from(n);
                if let Some(b) = self.browser.as_mut() {
                    if n < b.path.len() {
                        let below = b.path.get(n).cloned();
                        b.path.truncate(n);
                        b.select_name = below;
                    }
                    b.chip = ShareChip::All;
                }
                self.share_reload(api);
            }
            ShareCmd::Parent(n) => {
                let n = usize::try_from(n).unwrap_or(usize::MAX);
                let Some(b) = self.browser.as_mut() else {
                    return;
                };
                if b.path.is_empty() {
                    // The share's top: the column lists the shares.
                    if let Some(r) = b.roots.get(n) {
                        b.root = r.id;
                    }
                } else if let Some(name) = b.beside.get(n).map(|x| x.name.clone()) {
                    b.path.pop();
                    b.path.push(name);
                }
                b.chip = ShareChip::All;
                b.sel = 0;
                b.offset = 0;
                self.share_reload(api);
            }
            ShareCmd::Select(n) => {
                if let Some(b) = self.browser.as_mut() {
                    b.sel = usize::try_from(n).unwrap_or(usize::MAX);
                    b.clamp();
                }
                self.share_peek(api);
            }
        }
    }

    /// Opens the browser on the selected share row. From the store: no
    /// request is sent.
    fn share_open(&mut self, api: Option<&dyn TargetApi>, cx: &mut ToolCx) {
        let Some(row) = self.surface.selected_row() else {
            return;
        };
        let RowKind::Share {
            host, svc, share, ..
        } = row.kind
        else {
            cx.toast(
                "Select a share or export first · its Map row",
                ToastLevel::Info,
            );
            return;
        };
        let from = row.key.clone();
        let tree = self.surface.tree();
        let Some(h) = tree.hosts.get(host) else {
            return;
        };
        let asset = h
            .services
            .get(svc)
            .and_then(|s| s.asset)
            .and_then(|id| self.services.services().iter().find(|a| a.id == id))
            .cloned();
        let host_asset = asset
            .as_ref()
            .and_then(|a| self.services.hosts().iter().find(|x| x.id == a.host_id))
            .cloned();
        let (Some(service), Some(host_asset)) = (asset, host_asset) else {
            return;
        };
        let Some(root) = self.surface.shares().get(share).cloned() else {
            return;
        };
        if let Some(t) = super::surface::share_not_disk(&root) {
            cx.toast(
                format!(
                    "{} is not a disk share ({}) · nothing to browse",
                    clean(&root.name),
                    clean(t)
                ),
                ToastLevel::Info,
            );
            return;
        }
        let roots: Vec<Root> = self
            .surface
            .shares()
            .iter()
            .filter(|r| r.service == service.id)
            .cloned()
            .collect();
        // The account picker comes from the root's source: the view
        // knows no protocol (MAP-SRC2).
        let logins = api.and_then(|a| a.browse_logins(root.kind));
        let mut accounts: Vec<(BrowseAs, String)> = logins
            .iter()
            .flat_map(|l| l.fixed.iter())
            .map(|(login, word)| {
                use hexe_core::rtree::source::FixedLogin as F;
                let who = match login {
                    F::Null => BrowseAs::Null,
                    F::Guest => BrowseAs::Guest,
                    F::Anonymous => BrowseAs::Anonymous,
                };
                (who, (*word).to_owned())
            })
            .collect();
        let fixed = accounts.len();
        if let (Some(a), Some(l)) = (api, logins) {
            for c in a.browse_accounts() {
                if l.credentials.contains(&c.kind) {
                    accounts.push((BrowseAs::Credential(c.id), cred_label(&c)));
                }
            }
        }
        if accounts.is_empty() {
            // No engine (a state test): the share's two fixed logins.
            accounts = vec![
                (BrowseAs::Guest, "guest".to_owned()),
                (BrowseAs::Null, "null".to_owned()),
            ];
        }
        // The account that read the share last, when it is one we have.
        let known = root.access.iter().find(|a| a.read).map(|a| &a.identity);
        let (account, account_label) = accounts
            .iter()
            .find(|(_, l)| known.is_some_and(|k| *k == l.to_lowercase()))
            .or_else(|| accounts.get(fixed.max(1)).filter(|_| fixed >= 2))
            .or_else(|| accounts.first())
            .cloned()
            .unwrap_or((BrowseAs::Guest, "guest".to_owned()));
        let label = h.label.clone();
        self.browser = Some(Box::new(Browser {
            address: host_asset
                .addresses
                .first()
                .map_or_else(|| label.clone(), ToString::to_string),
            host: host_asset,
            service,
            host_label: label,
            from,
            roots,
            root: root.id,
            path: Vec::new(),
            dir: None,
            rows: Vec::new(),
            sel: 0,
            offset: 0,
            view_rows: 0,
            beside: Vec::new(),
            peek: None,
            chip: ShareChip::All,
            hits: Vec::new(),
            find: None,
            find_text: String::new(),
            account,
            account_label,
            accounts,
            checking: Vec::new(),
            asking: None,
            queued: Vec::new(),
            jobs: HashMap::new(),
            select_name: None,
            frame: 0,
            year: year_of(now_secs()),
        }));
        self.filter = None;
        self.page.keys = false;
        self.surface_panes.set_focus(super::SURF_TREE);
        self.share_reload(api);
        // Nothing in the store yet: its first listing is asked for (the
        // dialog shows the command; nothing is sent before the answer).
        if !root.listed && root.access.iter().any(|a| a.read) {
            self.share_ask(
                Intent::List {
                    root: root.id,
                    path: Vec::new(),
                    enter: false,
                },
                api,
                cx,
            );
        }
    }

    /// Back to the services: the browser goes, and with it the session's
    /// leave to list this host's shares without asking.
    pub(super) fn share_close(&mut self, api: Option<&dyn TargetApi>) {
        if self.browser.take().is_some() {
            if let Some(a) = api {
                a.rtree_leave(None);
            }
        }
    }

    /// After a state change: another host shown (or the Map left) closes
    /// the browser.
    pub(super) fn share_sync(&mut self, api: Option<&dyn TargetApi>) {
        let Some(b) = self.browser.as_ref() else {
            return;
        };
        let same_host = self
            .surface
            .selected_row()
            .and_then(|r| r.key.as_ref())
            .zip(b.from.as_ref())
            .is_some_and(|(now, from)| now.host == from.host);
        if !self.surface_on() || !same_host {
            self.share_close(api);
        }
    }

    /// Reads the shown folder, the one beside it and the share's counts
    /// again. From the store.
    pub(super) fn share_reload(&mut self, api: Option<&dyn TargetApi>) {
        let Some(b) = self.browser.as_ref() else {
            return;
        };
        let Some(a) = api else {
            return;
        };
        a.rtree(Call::Roots(b.service.id));
        a.rtree(Call::Open(b.root, b.path.clone()));
        if let Some((_, up)) = b.path.split_last() {
            a.rtree(Call::Open(b.root, up.to_vec()));
        }
        match b.chip {
            ShareChip::All => {}
            ShareChip::Changed => {
                a.rtree(Call::Flat(Filter::Changed(b.root)));
            }
            ShareChip::Interesting => {
                a.rtree(Call::Flat(Filter::Interesting(b.root)));
            }
            ShareChip::NotOpened => {
                a.rtree(Call::Flat(Filter::NotOpened(b.root)));
            }
            ShareChip::Find => {
                a.rtree(Call::Flat(Filter::Find(b.find_text.clone())));
            }
        }
    }

    /// Reads what opening the selected folder would show. From the store.
    fn share_peek(&mut self, api: Option<&dyn TargetApi>) {
        let Some(b) = self.browser.as_mut() else {
            return;
        };
        let want = b
            .selected()
            .filter(|n| n.kind == EntryKind::Dir && n.listed.is_some())
            .and_then(|_| Some((b.row_root(b.sel), b.selected_path()?)));
        match want {
            Some((root, path)) => {
                if b.peek
                    .as_ref()
                    .is_some_and(|(r, p, ..)| *r == root && *p == path)
                {
                    return;
                }
                b.peek = None;
                if let Some(a) = api {
                    a.rtree(Call::Open(root, path));
                }
            }
            None => b.peek = None,
        }
    }

    fn share_show(&mut self, chip: ShareChip, api: Option<&dyn TargetApi>) {
        let Some(b) = self.browser.as_mut() else {
            return;
        };
        if b.chip == chip {
            return;
        }
        b.chip = chip;
        b.hits.clear();
        b.sel = 0;
        b.offset = 0;
        b.peek = None;
        if chip != ShareChip::Find {
            b.find = None;
        }
        self.share_reload(api);
    }

    /// Up one folder; at the share's top, back to the services.
    fn share_up(&mut self, api: Option<&dyn TargetApi>) {
        let Some(b) = self.browser.as_mut() else {
            return;
        };
        if b.flat() {
            b.chip = ShareChip::All;
            b.find = None;
            b.sel = 0;
            self.share_reload(api);
            return;
        }
        match b.path.pop() {
            Some(left) => {
                b.select_name = Some(left);
                b.rows = std::mem::take(&mut b.beside);
                b.dir = None;
                b.peek = None;
                self.share_reload(api);
            }
            None => self.share_close(api),
        }
    }

    /// `nav.confirm` / `target.expand` on the selected entry: a listed
    /// folder opens from the store; one nobody listed is listed (after its
    /// confirmation); a file shows what it is (the details column has it);
    /// a hit of a chip opens its folder with the entry selected.
    fn share_enter(&mut self, api: Option<&dyn TargetApi>, cx: &mut ToolCx) {
        let Some(b) = self.browser.as_mut() else {
            return;
        };
        let Some(node) = b.selected().cloned() else {
            return;
        };
        if b.flat() {
            let Some(hit) = b.hits.get(b.sel).cloned() else {
                return;
            };
            // Its place: the folder it is in, the entry selected.
            if let Some(r) = b.roots.iter().find(|r| r.id == hit.node.root) {
                b.root = r.id;
            } else {
                elsewhere(b, cx);
                return;
            }
            b.peek = None;
            b.path = hit.dir;
            b.chip = ShareChip::All;
            b.find = None;
            b.select_name = Some(hit.node.name);
            b.dir = None;
            b.rows.clear();
            b.beside.clear();
            self.share_reload(api);
            return;
        }
        if node.kind != EntryKind::Dir {
            if node.download.is_none() {
                cx.toast(
                    "A file · Download… asks, then keeps it as evidence",
                    ToastLevel::Info,
                );
            }
            return;
        }
        let mut path = b.path.clone();
        path.push(node.name.clone());
        if node.listed.is_none() {
            // Not in the store: one request, after the gate.
            let root = b.root;
            if b.listing(root, &path) {
                return;
            }
            self.share_ask(
                Intent::List {
                    root,
                    path,
                    enter: true,
                },
                api,
                cx,
            );
            return;
        }
        // From the store: the rows the peek already holds show at once.
        b.beside = std::mem::take(&mut b.rows);
        b.path = path.clone();
        b.sel = 0;
        b.offset = 0;
        match b.peek.take() {
            Some((r, p, dir, rows)) if r == b.root && p == path => {
                b.dir = dir;
                b.rows = rows;
            }
            _ => b.dir = None,
        }
        self.share_reload(api);
        self.share_peek(api);
    }

    fn share_download(&mut self, api: Option<&dyn TargetApi>, cx: &mut ToolCx) {
        let Some(b) = self.browser.as_ref() else {
            return;
        };
        let Some(node) = b.selected() else {
            return;
        };
        if node.kind == EntryKind::Dir {
            cx.toast(
                "Select a file · folders are not downloaded",
                ToastLevel::Info,
            );
            return;
        }
        if node.gone() {
            cx.toast(
                "Gone at the last listing · nothing to download",
                ToastLevel::Info,
            );
            return;
        }
        let Some((root, path)) = b.aim() else {
            return;
        };
        let Some(root) = root.map(|r| r.id) else {
            elsewhere(b, cx);
            return;
        };
        if b.fetching(root, &path) {
            return;
        }
        let size = node.size;
        self.share_ask(Intent::Get { root, path, size }, api, cx);
    }

    /// Hands `intent` to the engine's gate. Nothing is sent here: the
    /// answer says what the run still needs.
    fn share_ask(&mut self, intent: Intent, api: Option<&dyn TargetApi>, cx: &mut ToolCx) {
        let Some(b) = self.browser.as_mut() else {
            return;
        };
        let Some(a) = api else {
            cx.toast(
                "The engine is not running · nothing was sent",
                ToastLevel::Warn,
            );
            return;
        };
        let want = match &intent {
            Intent::List { path, .. } => Want::List(path.clone()),
            Intent::Get { path, size, .. } => Want::Get {
                path: path.clone(),
                size: *size,
            },
        };
        let Some((kind, share)) = b
            .roots
            .iter()
            .find(|r| r.id == intent.root())
            .map(|r| (r.kind, r.name.clone()))
        else {
            cx.toast(
                "The share is not in the project any more · nothing was sent",
                ToastLevel::Warn,
            );
            return;
        };
        let ask = Ask {
            host: b.host.clone(),
            service: b.service.clone(),
            kind,
            share,
            account: b.account,
            want,
        };
        if let Some(id) = a.rtree(Call::Prepare(Box::new(ask))) {
            b.checking.push((id, intent, false));
        }
    }

    /// The gate's answer: run at once when nothing is left to ask, else
    /// the dialog with the exact command.
    pub(super) fn share_prepared(
        &mut self,
        intent: Intent,
        prepared: Box<Prepared>,
        api: Option<&dyn TargetApi>,
        cx: &mut ToolCx,
    ) {
        let Some(b) = self.browser.as_mut() else {
            return;
        };
        if prepared.needs() == Needs::Nothing {
            if let Some(id) = api.and_then(|a| a.rtree(Call::Submit(prepared, false))) {
                b.queued.push((id, intent));
                // No dialog says it this time.
                if crate::tools::jobs::goes_direct(cx) {
                    cx.toast("Connects directly · not proxied", ToastLevel::Info);
                }
            }
            return;
        }
        let mut d = confirm(b, &intent, &prepared);
        crate::tools::jobs::note_direct(&mut d, cx);
        let mut question = vec![d.title.clone()];
        question.extend(d.message.iter().cloned());
        b.asking = Some(Asking {
            dialog: d.id,
            intent,
            prepared,
            question,
        });
        cx.request(AppRequest::Confirm(Box::new(d)));
    }

    /// A dialog's answer, if the dialog was the browser's.
    pub(super) fn share_dialog(
        &mut self,
        id: DialogId,
        confirmed: bool,
        api: Option<&dyn TargetApi>,
    ) -> bool {
        let Some(b) = self.browser.as_mut() else {
            return false;
        };
        if b.asking.as_ref().is_none_or(|a| a.dialog != id) {
            return false;
        }
        let Some(asked) = b.asking.take() else {
            return true;
        };
        if confirmed {
            if let Some(req) = api.and_then(|a| a.rtree(Call::Submit(asked.prepared, true))) {
                b.queued.push((req, asked.intent));
            }
        }
        true
    }

    /// The confirm's `Account` button: the next account, checked again.
    pub(super) fn share_dialog_extra(
        &mut self,
        id: DialogId,
        api: Option<&dyn TargetApi>,
        cx: &mut ToolCx,
    ) -> bool {
        let Some(b) = self.browser.as_mut() else {
            return false;
        };
        if b.asking.as_ref().is_none_or(|a| a.dialog != id) {
            return false;
        }
        let Some(asked) = b.asking.take() else {
            return true;
        };
        let at = b.accounts.iter().position(|(a, _)| *a == b.account);
        let next = at.map_or(0, |i| (i + 1) % b.accounts.len().max(1));
        if let Some((a, l)) = b.accounts.get(next).cloned() {
            b.account = a;
            b.account_label = l;
        }
        self.share_ask(asked.intent, api, cx);
        true
    }

    /// The keys and the mouse while the browser shows. Returns false for
    /// what it leaves to the Map (the palette, the lenses).
    pub(super) fn share_dispatch(
        &mut self,
        action: &Action,
        api: Option<&dyn TargetApi>,
        cx: &mut ToolCx,
    ) -> bool {
        use crate::keymap::chord::Key;
        if self.share_typing() {
            let changed = match action {
                Action::Key(chord)
                    if chord.mods == crate::keymap::Mods::NONE
                        && matches!(chord.key, Key::Up | Key::Down) =>
                {
                    if let Some(b) = self.browser.as_mut() {
                        b.move_by(if chord.key == Key::Up { -1 } else { 1 });
                    }
                    return true;
                }
                // In a text field Enter and Esc may arrive as keys.
                Action::Key(chord)
                    if chord.mods == crate::keymap::Mods::NONE && chord.key == Key::Enter =>
                {
                    return self.share_dispatch(&Action::Confirm, api, cx);
                }
                Action::Key(chord)
                    if chord.mods == crate::keymap::Mods::NONE && chord.key == Key::Esc =>
                {
                    return self.share_dispatch(&Action::Cancel, api, cx);
                }
                Action::Key(chord) => {
                    let Some(f) = self.browser.as_mut().and_then(|b| b.find.as_mut()) else {
                        return false;
                    };
                    match f.key(chord) {
                        Some(true) => true,
                        Some(false) => return true,
                        None => return false,
                    }
                }
                Action::Paste(text) => {
                    let first = text.lines().next().unwrap_or_default();
                    if let Some(f) = self.browser.as_mut().and_then(|b| b.find.as_mut()) {
                        f.insert_str(first);
                    }
                    true
                }
                Action::Cancel => {
                    // The field closes; an empty find goes back to the folder.
                    let empty = self
                        .browser
                        .as_mut()
                        .map(|b| {
                            b.find = None;
                            b.find_text.trim().is_empty()
                        })
                        .unwrap_or(true);
                    if empty {
                        self.share_show(ShareChip::All, api);
                    }
                    return true;
                }
                Action::Confirm => {
                    if let Some(b) = self.browser.as_mut() {
                        b.find = None;
                    }
                    return true;
                }
                Action::Click(_) | Action::DoubleClick(_) | Action::TripleClick(_) => false,
                _ => return false,
            };
            if changed {
                if let Some(b) = self.browser.as_mut() {
                    b.find_text = b
                        .find
                        .as_ref()
                        .map(|f| f.text().to_owned())
                        .unwrap_or_default();
                    b.sel = 0;
                    b.offset = 0;
                    if let Some(a) = api {
                        a.rtree(Call::Flat(Filter::Find(b.find_text.clone())));
                    }
                }
                return true;
            }
        }
        match action {
            Action::Click(at) | Action::DoubleClick(at) | Action::TripleClick(at) => {
                let double = !matches!(action, Action::Click(_));
                match &at.target {
                    Some(HitTarget::Row {
                        pane: SHARE_LIST,
                        row,
                        ..
                    }) => {
                        if let Some(b) = self.browser.as_mut() {
                            b.find = None;
                            b.sel = usize::try_from(*row).unwrap_or(usize::MAX);
                            b.clamp();
                        }
                        self.page.keys = false;
                        if double {
                            self.share_enter(api, cx);
                        } else {
                            self.share_peek(api);
                        }
                        true
                    }
                    Some(HitTarget::Row {
                        pane: SHARE_PARENT,
                        row,
                        ..
                    }) => {
                        self.share_command(ShareCmd::Parent(*row), api, cx);
                        true
                    }
                    Some(HitTarget::Pane { .. }) => {
                        self.page.keys = false;
                        true
                    }
                    _ => false,
                }
            }
            Action::ScrollUp => self.share_move(-1, api),
            Action::ScrollDown => self.share_move(1, api),
            Action::PageUp | Action::PageDown => {
                let page = self
                    .browser
                    .as_ref()
                    .map_or(1, |b| i64::try_from(b.view_rows.max(1)).unwrap_or(1));
                self.share_move(
                    if *action == Action::PageUp {
                        -page
                    } else {
                        page
                    },
                    api,
                )
            }
            Action::ScrollTop => self.share_move(i64::MIN / 2, api),
            Action::ScrollBottom => self.share_move(i64::MAX / 2, api),
            Action::Confirm | Action::Target(crate::action::TargetCmd::Expand) => {
                self.share_enter(api, cx);
                true
            }
            Action::Target(crate::action::TargetCmd::Collapse) | Action::Cancel => {
                self.share_up(api);
                true
            }
            Action::Search | Action::Find(crate::action::FindCmd::Open) => {
                if let Some(b) = self.browser.as_mut() {
                    b.find = Some(LineInput::with_text(&b.find_text));
                }
                self.share_show(ShareChip::Find, api);
                true
            }
            Action::FocusNext | Action::FocusPrev => {
                // The page and the browser are the two stops.
                if self.surface.host_only() {
                    self.page.keys = !self.page.keys;
                }
                true
            }
            _ => false,
        }
    }

    fn share_move(&mut self, delta: i64, api: Option<&dyn TargetApi>) -> bool {
        if let Some(b) = self.browser.as_mut() {
            b.move_by(delta);
        }
        self.share_peek(api);
        true
    }

    /// The wheel over the listing: the rows move, the selection stays.
    pub(super) fn share_scroll(&mut self, delta: i32) {
        let Some(b) = self.browser.as_mut() else {
            return;
        };
        let max = b.len().saturating_sub(b.view_rows.max(1));
        let at = i64::try_from(b.offset).unwrap_or(0) + i64::from(delta);
        b.offset = usize::try_from(at.max(0)).unwrap_or(0).min(max);
    }

    /// Engine notices for the browser.
    pub(super) fn share_notice(
        &mut self,
        notice: &EngineNotice,
        api: Option<&dyn TargetApi>,
        cx: &mut ToolCx,
    ) {
        let Some(b) = self.browser.as_mut() else {
            return;
        };
        match notice {
            EngineNotice::Rtree { request, result } => {
                let checked = b
                    .checking
                    .iter()
                    .position(|(r, ..)| r == request)
                    .map(|i| b.checking.remove(i));
                let queued = b
                    .queued
                    .iter()
                    .position(|(r, _)| r == request)
                    .map(|i| b.queued.remove(i));
                match result {
                    Ok(reply) => self.share_reply(reply.clone(), checked, queued, api, cx),
                    Err(why) => {
                        if checked.is_some() || queued.is_some() {
                            cx.toast(
                                format!("Not sent · {}", crate::tools::proxy::columns::clean(why)),
                                ToastLevel::Warn,
                            );
                        }
                    }
                }
            }
            EngineNotice::JobChanged(job) if job.state.is_finished() => {
                let Some(intent) = b.jobs.remove(&job.id) else {
                    return;
                };
                let name = intent
                    .path()
                    .last()
                    .map(|n| crate::tools::proxy::columns::clean(n))
                    .or_else(|| {
                        let r = b.roots.iter().find(|r| r.id == intent.root())?;
                        Some(crate::tools::proxy::columns::clean(&r.name))
                    })
                    .unwrap_or_default();
                let failed = job
                    .error
                    .as_deref()
                    .map(crate::tools::proxy::columns::clean)
                    .or_else(|| {
                        (job.state != hexe_core::jobs::JobState::Done)
                            .then(|| "the run failed · Jobs has its output".to_owned())
                    });
                match (&intent, failed) {
                    (_, Some(why)) => cx.toast(format!("{name} · {why}"), ToastLevel::Warn),
                    (Intent::Get { .. }, None) => {
                        cx.toast(format!("{name} · stored as evidence"), ToastLevel::Success);
                    }
                    (
                        Intent::List {
                            root,
                            path,
                            enter: true,
                        },
                        None,
                    ) => {
                        // Still on it: go in, as the press asked.
                        let on_it = !b.flat()
                            && b.root == *root
                            && b.selected_path().as_deref() == Some(path.as_slice())
                            && self.page_keys_off();
                        if on_it {
                            if let Some(b) = self.browser.as_mut() {
                                b.beside = std::mem::take(&mut b.rows);
                                b.path = path.clone();
                                b.dir = None;
                                b.sel = 0;
                                b.offset = 0;
                                b.peek = None;
                            }
                        }
                    }
                    (Intent::List { .. }, None) => {}
                }
                self.share_reload(api);
                self.share_peek(api);
            }
            _ => {}
        }
    }

    fn page_keys_off(&self) -> bool {
        !self.keys_on_page()
    }

    fn share_reply(
        &mut self,
        reply: RtreeReply,
        checked: Option<(RequestId, Intent, bool)>,
        queued: Option<(RequestId, Intent)>,
        api: Option<&dyn TargetApi>,
        cx: &mut ToolCx,
    ) {
        let Some(b) = self.browser.as_mut() else {
            return;
        };
        match reply {
            RtreeReply::Roots { service, roots } => {
                if service == Some(b.service.id) && !roots.is_empty() {
                    b.roots = roots;
                }
            }
            RtreeReply::Opened {
                root,
                path,
                node,
                rows,
            } => {
                let aimed = b.selected_path().as_deref() == Some(path.as_slice())
                    && b.row_root(b.sel) == root;
                if root == b.root && path == b.path {
                    b.dir = node.map(|n| *n);
                    b.rows = rows;
                    if let Some(name) = b.select_name.take() {
                        if let Some(i) = b.rows.iter().position(|n| n.name == name) {
                            b.sel = i;
                        }
                    }
                    b.clamp();
                    self.share_peek(api);
                } else if root == b.root
                    && b.path
                        .split_last()
                        .is_some_and(|(_, up)| up == path.as_slice())
                {
                    b.beside = rows;
                } else if aimed {
                    b.peek = Some((root, path, node.map(|n| *n), rows));
                }
            }
            RtreeReply::Flat { filter, hits } => {
                let mine = match (&filter, b.chip) {
                    (Filter::Changed(r), ShareChip::Changed)
                    | (Filter::Interesting(r), ShareChip::Interesting)
                    | (Filter::NotOpened(r), ShareChip::NotOpened) => *r == b.root,
                    (Filter::Find(q), ShareChip::Find) => *q == b.find_text,
                    _ => false,
                };
                if mine {
                    b.hits = hits;
                    b.clamp();
                }
            }
            RtreeReply::Prepared(p) => {
                if let Some((_, intent, _)) = checked {
                    self.share_prepared(intent, p, api, cx);
                }
            }
            RtreeReply::Submitted { job, .. } => {
                if let Some((_, intent)) = queued {
                    b.jobs.insert(job, intent);
                }
            }
            RtreeReply::Children { .. } | RtreeReply::Node { .. } => {}
        }
    }

    /// The spinner's tick.
    pub(super) fn share_tick(&mut self) {
        if let Some(b) = self.browser.as_mut() {
            if b.busy() {
                b.frame = b.frame.wrapping_add(1);
            }
        }
    }
}

/// The selected hit is on another service's share: where to go for it.
fn elsewhere(b: &Browser, cx: &mut ToolCx) {
    let name = b.hits.get(b.sel).map_or("", |h| h.root_name.as_str());
    cx.toast(
        format!(
            "On {} · open it on the Map",
            crate::tools::proxy::columns::clean(name)
        ),
        ToastLevel::Info,
    );
}

/// The confirmation of a run: what is asked, as whom, the exact command.
/// The share, the address and the path are the prepared run's, never what
/// the browser happens to show.
fn confirm(b: &Browser, intent: &Intent, p: &Prepared) -> Dialog {
    let clean = crate::tools::proxy::columns::clean;
    let share = clean(p.share());
    let noun = p.kind().noun();
    let host = &b.host_label;
    let scope = if p.needs() == Needs::ScopeOverride {
        "NOT in scope · this run only"
    } else {
        "in scope"
    };
    let who = format!("As {} · {scope}", clean(&b.account_label));
    let (title, lines, verb) = match intent {
        Intent::List { path, .. } => (
            if path.is_empty() {
                format!("Browse {share} on {host}?")
            } else {
                format!(
                    "List {} on {host}?",
                    clean(path.last().map_or("", String::as_str))
                )
            },
            vec![
                who,
                "Lists one folder per press. No file is read.".to_owned(),
                if p.needs() == Needs::ScopeOverride {
                    "Asked every time while the host is out of scope.".to_owned()
                } else {
                    format!("Asked once for this {noun}, until you leave the host.")
                },
            ],
            "Browse",
        ),
        Intent::Get { path, size, .. } => {
            let name = clean(path.last().map_or("", String::as_str));
            let size = size.map(fsize).unwrap_or_else(|| "size unknown".to_owned());
            (
                format!("Download {name}?"),
                vec![
                    who,
                    format!("Reads the file ({size}) from the {noun}."),
                    match hexe_core::rtree::evidence::evidence_rel(
                        &p.address().to_string(),
                        p.share(),
                        path,
                    ) {
                        Some(rel) => format!(
                            "Kept as evidence with its SHA-256: evidence/{}",
                            clean(&rel.display().to_string())
                        ),
                        None => "Kept as evidence with its SHA-256.".to_owned(),
                    },
                    "Asked for every file.".to_owned(),
                ],
                "Download",
            )
        }
    };
    // What the source wants said before this run (MAP-SRC2: an FTP login
    // is not encrypted; what else nxc does on an NFS call). Dialog lines
    // are node text, so agents and screen readers get them too.
    let mut lines = lines;
    lines.extend(p.notices().iter().map(|n| clean(n)));
    let mut d = Dialog::confirm(ToolId::Target, title, lines, String::new(), verb, false)
        .with_command(p.display_command(), Vec::new());
    if b.accounts.len() > 1 {
        d = d.with_extra("Account…", 'a');
    }
    d
}

/// The word of a change mark.
pub fn change_word(c: Change) -> &'static str {
    match c {
        Change::New => "new",
        Change::Gone => "gone",
        Change::Changed => "changed",
    }
}

/// How a cell or a detail is toned.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Cue {
    /// The row's text.
    #[default]
    Plain,
    /// Muted.
    Quiet,
    /// `warn`.
    Warn,
    /// Something runs (`accent`).
    Busy,
    /// `ok`.
    Good,
}

/// The flag before a name.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Flag {
    /// Nothing.
    #[default]
    None,
    /// `◆`: the name looks worth a look.
    Interest,
    /// `↓`: downloaded as evidence.
    Downloaded,
}

/// One row of the listing as it is shown (escaped).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Shown {
    /// The name (a folder's ends in its separator; a hit's has its folder before).
    pub name: String,
    /// A folder.
    pub dir: bool,
    /// The size cell (`38.2 KiB`, `4 items`, `—`, `denied`, `⠋ listing`).
    pub size: String,
    /// Its tone.
    pub size_cue: Cue,
    /// The time cell.
    pub modified: String,
    /// The gutter mark.
    pub mark: Option<Change>,
    /// The flag.
    pub flag: Flag,
    /// Gone at the last listing: struck and dimmed.
    pub gone: bool,
}

/// What stands in the listing's body.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Body {
    /// The rows.
    Rows,
    /// The folder is being listed and the store has nothing for it yet.
    Listing,
    /// The server refused the folder (its status, escaped).
    Denied(String),
    /// Nobody listed the folder.
    Unlisted,
    /// Listed, and empty.
    Empty,
    /// A chip or a find without a hit.
    NoHits,
}

/// One line of the details column.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Detail {
    /// Its label (dropped when the column is narrow).
    pub label: &'static str,
    /// Its value (escaped); wraps under itself.
    pub value: String,
    /// Its tone.
    pub cue: Cue,
    /// A path: it breaks after `\` and `/`.
    pub path: bool,
}

/// `n` bytes for a size cell: `212 KiB`, `4.4 GiB`.
pub fn fsize(n: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KiB", "MiB", "GiB", "TiB"];
    let mut v = n as f64;
    let mut u = 0;
    while v >= 1024.0 && u + 1 < UNITS.len() {
        v /= 1024.0;
        u += 1;
    }
    if u == 0 {
        format!("{n} B")
    } else if v < 100.0 {
        format!("{:.1} {}", (v * 10.0).floor() / 10.0, UNITS[u])
    } else {
        format!("{} {}", v.floor(), UNITS[u])
    }
}

fn stamp(at_us: i64, year: i64) -> String {
    when(at_us.div_euclid(1_000_000), year).trim().to_owned()
}

impl Browser {
    /// The spinner's glyph now.
    pub fn spinner(&self) -> char {
        crate::render_view::SPINNER[self.frame % crate::render_view::SPINNER.len()]
    }

    /// Row `i` of the listing and its path from the share's top.
    pub fn entry(&self, i: usize) -> Option<(&Node, Vec<String>)> {
        if self.flat() {
            let h = self.hits.get(i)?;
            let mut p = h.dir.clone();
            p.push(h.node.name.clone());
            Some((&h.node, p))
        } else {
            let n = self.rows.get(i)?;
            let mut p = self.path.clone();
            p.push(n.name.clone());
            Some((n, p))
        }
    }

    /// Row `i` as shown.
    pub fn shown(&self, i: usize) -> Option<Shown> {
        let clean = crate::tools::proxy::columns::clean;
        let (n, path) = self.entry(i)?;
        let dir = n.kind == EntryKind::Dir;
        let mut sep = self.kind().separator();
        let mut name = if self.flat() {
            let mut s = String::new();
            // A find runs over every listed share: say which.
            if self.chip == ShareChip::Find {
                if let Some(h) = self.hits.get(i) {
                    // A hit names its root, not its kind: a root that is
                    // a path reads with the path's separator.
                    if h.root_name.starts_with('/') {
                        sep = '/';
                    }
                    s.push_str(&clean(&h.root_name));
                    if !h.root_name.ends_with(sep) {
                        s.push(sep);
                    }
                }
            }
            s.push_str(&clean(&path.join(&sep.to_string())));
            s
        } else {
            clean(&n.name)
        };
        if dir {
            name.push(sep);
        }
        let (size, size_cue) = if dir {
            if self.listing(self.row_root(i), &path) {
                (format!("{} listing", self.spinner()), Cue::Busy)
            } else if n.denied.is_some() {
                ("denied".to_owned(), Cue::Warn)
            } else if n.listed.is_some() {
                (
                    match n.children {
                        1 => "1 item".to_owned(),
                        c => format!("{c} items"),
                    },
                    Cue::Quiet,
                )
            } else {
                ("—".to_owned(), Cue::Quiet)
            }
        } else if self.fetching(self.row_root(i), &path) {
            (format!("{} fetching", self.spinner()), Cue::Busy)
        } else {
            (n.size.map(fsize).unwrap_or_default(), Cue::Plain)
        };
        Some(Shown {
            name,
            dir,
            size,
            size_cue,
            modified: n.mtime.map(|m| when(m, self.year)).unwrap_or_default(),
            mark: n.change,
            flag: if n.download.is_some() {
                Flag::Downloaded
            } else if n.interest.is_some() && !n.gone() {
                Flag::Interest
            } else {
                Flag::None
            },
            gone: n.gone(),
        })
    }

    /// What the listing's body shows.
    pub fn body(&self) -> Body {
        if self.flat() {
            return if self.hits.is_empty() {
                Body::NoHits
            } else {
                Body::Rows
            };
        }
        if !self.rows.is_empty() {
            return Body::Rows;
        }
        if self.listing(self.root, &self.path) {
            return Body::Listing;
        }
        match &self.dir {
            Some(d) if d.denied.is_some() => Body::Denied(crate::tools::proxy::columns::clean(
                d.denied.as_deref().unwrap_or_default(),
            )),
            Some(d) if d.listed.is_some() => Body::Empty,
            _ => Body::Unlisted,
        }
    }

    /// The line under the listing: where the selection is, and where the
    /// rows came from.
    pub fn footer(&self) -> (String, String, Cue) {
        let clean = crate::tools::proxy::columns::clean;
        let left = match self.len() {
            0 => String::new(),
            n => format!("{} of {n}", self.sel + 1),
        };
        if self.listing(self.root, &self.path) {
            return (
                left,
                format!(
                    "{} listing as {} · one request",
                    self.spinner(),
                    clean(&self.account_label)
                ),
                Cue::Busy,
            );
        }
        if self.flat() {
            let what = match self.chip {
                ShareChip::Find => {
                    "found in every listed share · from the store, no request".to_owned()
                }
                _ => format!(
                    "over the whole {} · from the store, no request",
                    self.kind().noun()
                ),
            };
            return (left, what, Cue::Quiet);
        }
        let right = match self.dir.as_ref().and_then(|d| d.listed.as_ref()) {
            Some(l) => {
                let who = l
                    .identity
                    .as_deref()
                    .map(|i| format!(" as {}", clean(i)))
                    .unwrap_or_default();
                let cut = match l.outcome {
                    hexe_core::rtree::Outcome::Partial => " · not the whole folder",
                    _ => "",
                };
                format!(
                    "listed {} by {}{who}{cut} · from the store, no request",
                    stamp(l.at_us, self.year),
                    clean(&l.tool)
                )
            }
            None if self.dir.as_ref().is_some_and(|d| d.denied.is_some()) => {
                "the server refused the listing · nothing is in the store".to_owned()
            }
            None => "not listed yet · nothing was sent".to_owned(),
        };
        (left, right, Cue::Quiet)
    }

    /// The details column: the selected entry (or the folder itself when
    /// it has no rows), title first.
    pub fn details(&self) -> (String, Vec<Detail>) {
        let clean = crate::tools::proxy::columns::clean;
        let host = self.address.clone();
        let d = |label, value: String, cue| Detail {
            label,
            value,
            cue,
            path: false,
        };
        let Some((n, path)) = self.entry(self.sel) else {
            // The folder itself.
            let mut out = Vec::new();
            if let Some(dir) = &self.dir {
                if let Some(why) = &dir.denied {
                    out.push(d("Listing", format!("denied · {}", clean(why)), Cue::Warn));
                    out.push(d(
                        "Account",
                        format!("as {}", clean(&self.account_label)),
                        Cue::Quiet,
                    ));
                }
            }
            out.push(Detail {
                label: location_label(self.kind()),
                value: clean(&location(self.kind(), &host, self.share_name(), &self.path)),
                cue: Cue::Quiet,
                path: true,
            });
            let title = self
                .path
                .last()
                .map_or_else(|| clean(self.share_name()), |p| clean(p));
            return (title, out);
        };
        let mut out = Vec::new();
        let dir = n.kind == EntryKind::Dir;
        if let Some(c) = n.change {
            let (text, cue) = match c {
                Change::New => ("new at the last listing".to_owned(), Cue::Good),
                Change::Gone => (
                    "gone at the last listing · stays until the next".to_owned(),
                    Cue::Warn,
                ),
                Change::Changed => {
                    let mut was = Vec::new();
                    if let Some(s) = n.was_size.filter(|s| Some(*s) != n.size) {
                        was.push(fsize(s));
                    }
                    if let Some(m) = n.was_mtime.filter(|m| Some(*m) != n.mtime) {
                        was.push(when(m, self.year).trim().to_owned());
                    }
                    (
                        if was.is_empty() {
                            "changed at the last listing".to_owned()
                        } else {
                            format!("changed · was {}", was.join(" · "))
                        },
                        Cue::Warn,
                    )
                }
            };
            out.push(d("Change", text, cue));
        }
        if !dir {
            if let Some(s) = n.size {
                out.push(d("Size", format!("{} · {s} bytes", fsize(s)), Cue::Plain));
            }
        }
        if let Some(m) = n.mtime {
            out.push(d(
                "Modified",
                format!("{} UTC", when(m, self.year).trim()),
                Cue::Plain,
            ));
        }
        if let Some(f) = &n.first_seen {
            out.push(d("First seen", stamp(f.at_us, self.year), Cue::Plain));
        }
        if let Some(i) = n.interest {
            let why = match i {
                hexe_core::rtree::interest::Interest::Creds => {
                    "the name looks like credentials or keys"
                }
                hexe_core::rtree::interest::Interest::Config => "the name looks like configuration",
                hexe_core::rtree::interest::Interest::Backup => {
                    "the name looks like a backup or a dump"
                }
            };
            out.push(d("Kind", format!("◆ {} · {why}", i.word()), Cue::Warn));
        }
        if dir {
            if self.listing(self.row_root(self.sel), &path) {
                out.push(d(
                    "Listing",
                    format!("{} on its way", self.spinner()),
                    Cue::Busy,
                ));
            } else if let Some(why) = &n.denied {
                out.push(d("Listing", format!("denied · {}", clean(why)), Cue::Warn));
                out.push(d(
                    "Account",
                    format!("as {}", clean(&self.account_label)),
                    Cue::Quiet,
                ));
            } else if let Some(l) = &n.listed {
                let who = l
                    .identity
                    .as_deref()
                    .map(|i| format!(" as {}", clean(i)))
                    .unwrap_or_default();
                out.push(d(
                    "Listed",
                    format!("{} by {}{who}", stamp(l.at_us, self.year), clean(&l.tool)),
                    Cue::Plain,
                ));
                out.push(d("Holds", format!("{} entries", n.children), Cue::Plain));
                if n.stale() {
                    out.push(d(
                        "Stale",
                        "its time moved since it was listed".to_owned(),
                        Cue::Warn,
                    ));
                }
            } else {
                out.push(d(
                    "Listing",
                    "not opened · opening it lists it (one request)".to_owned(),
                    Cue::Quiet,
                ));
            }
        } else if self.fetching(self.row_root(self.sel), &path) {
            out.push(d(
                "Contents",
                format!("{} downloading…", self.spinner()),
                Cue::Busy,
            ));
        } else if let Some(dl) = &n.download {
            // A file longer than its listed size is kept as it came, so
            // say both sizes. An export's listed size is rounded.
            let when = stamp(dl.at_us, self.year);
            let exact = self
                .roots
                .iter()
                .find(|r| r.id == n.root)
                .is_some_and(|r| r.kind.exact_sizes());
            let (line, cue) = match n.size {
                Some(s) if exact && s != dl.len => {
                    let (mut listed, mut got) = (fsize(s), fsize(dl.len));
                    if listed == got {
                        (listed, got) = (format!("{s} bytes"), format!("{} bytes", dl.len));
                    }
                    (
                        format!("↓ downloaded {when} UTC · listed {listed}, received {got}"),
                        Cue::Warn,
                    )
                }
                _ => (format!("↓ downloaded {when} UTC"), Cue::Good),
            };
            out.push(d("Contents", line, cue));
            out.push(Detail {
                label: "SHA-256",
                value: clean(&dl.sha256),
                cue: Cue::Quiet,
                path: true,
            });
            out.push(Detail {
                label: "Evidence",
                value: format!("evidence/{}", clean(&dl.file)),
                cue: Cue::Quiet,
                path: true,
            });
        } else {
            out.push(d(
                "Contents",
                "not downloaded · a download asks, then keeps the file as evidence".to_owned(),
                Cue::Quiet,
            ));
        }
        let id = self.row_root(self.sel);
        match self.roots.iter().find(|r| r.id == id) {
            Some(r) => out.push(Detail {
                label: location_label(r.kind),
                value: clean(&location(r.kind, &host, &r.name, &path)),
                cue: Cue::Quiet,
                path: true,
            }),
            // Its address is not known here: no path is better than one
            // with this host in it.
            None => out.push(d(
                "Where",
                "on another service · open it on the Map".to_owned(),
                Cue::Quiet,
            )),
        }
        let mut title = clean(&n.name);
        if dir {
            title.push(self.kind().separator());
        }
        (title, out)
    }
}
