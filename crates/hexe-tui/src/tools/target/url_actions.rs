//! What the discovered-URL table does (L6, `docs/ux/target.md` §15.23):
//! open and close it, its commands, its keys while focused, its menu,
//! and the requests it hands over (Recast, Ritual, a finding, the site
//! map). Nothing here sends a request: Recast and Ritual get preloaded
//! tabs (rule 9) and a replay asks first.

use hexe_core::assets::{validate, DiscoveredUrl, HostId};
use hexe_core::http::HttpMessage;
use hexe_core::sitemap::Origin;

use super::actions::{ServiceToggle, TargetCmd, UrlSort};
use super::services::urls::UrlRow;
use super::services::Key;
use super::{svc_text, Target, View};
use crate::action::Action;
use crate::menu::{Entry, Item, Menu, Submenu};
use crate::toast::ToastLevel;
use crate::tools::findings::source::FindingSource;
use crate::tools::proxy::filter::LineInput;
use crate::tools::{AppRequest, ToolCx};

/// Reason on URL rows with no URL selected (a group, or nothing).
const NO_URL: &str = "select a URL";

/// The plain `GET` for `url` and where it connects: the one builder for a
/// URL a tool found, whoever lists it (Target's discovered URLs, a Jobs
/// result row; playtest F1). `Err`: why not, for a toast.
///
/// QA-214: the Host header and the connection are built exactly like Send
/// to Recast (L7's `UrlSpot`): `Host` names the URL's authority and, with
/// an asset `host`, the connection pins its scanned address, so the tabs
/// agree. Without one (a job that was not run on a service) the
/// connection goes to the URL's own host.
pub(crate) fn plain_request(
    url: &str,
    host: Option<&hexe_core::assets::Host>,
) -> Result<(HttpMessage, hexe_core::net::Target), &'static str> {
    let spot =
        hexe_core::recast::template::UrlSpot::for_url(url, host).map_err(|_| "not a valid URL")?;
    let request = hexe_core::recast::template::plain_get(&spot);
    Ok((request, spot.target))
}

/// The method an API description opens `u` with, when nothing else found it
/// (OPENAPI).
fn described_method(
    u: &hexe_core::assets::DiscoveredUrl,
) -> Option<hexe_core::graph::world::Method> {
    u.first_described()
        .map(|m| hexe_core::graph::world::Method::new(m.as_bytes()))
}

impl Target {
    /// True while the URL table takes the keys: it is open and focused,
    /// or it has the tree's place (narrow), where every pane belongs to
    /// it.
    pub(super) fn urls_on(&self) -> bool {
        self.view == View::Services
            && self.services.urls.is_some()
            && (!self.services.urls_wide()
                || self.services_panes.focus() == self.services.table_pane())
    }

    /// True when the URL table has focus.
    pub(super) fn urls_focused(&self) -> bool {
        self.view == View::Services
            && self.services.urls.is_some()
            && self.services_panes.focus() == self.services.table_pane()
    }

    /// Opens the selected service's URL table and focuses it.
    pub(super) fn open_urls(&mut self, cx: &mut ToolCx) {
        let Some(id) = self.services.selection().1.map(|s| s.id) else {
            cx.toast("Select a service first", ToastLevel::Info);
            return;
        };
        if self.services.open_urls(id) {
            // The table is Services' (a path row under a scanned service
            // pins it with the view on Site map): off the Map, only
            // Services draws it (ST0.c).
            self.view = View::Services;
            let pane = self.services.table_pane();
            self.services_panes.set_focus(pane);
            self.services.detail_offset = 0;
        }
    }

    /// Closes the URL table, back to the tree on the service's URLs row.
    pub(super) fn urls_back(&mut self) {
        self.services.close_urls();
        self.services_panes.set_focus(super::SVC_TREE);
        self.services.detail_offset = 0;
        // Lens (UA1, MAP-01): back to the Map's tree, on the service row
        // the surface kept selected.
        self.surface_panes.set_focus(super::SURF_TREE);
    }

    /// The selected URL of the open table.
    fn selected_url(&self) -> Option<&DiscoveredUrl> {
        let t = self.services.urls.as_ref()?;
        t.selected_url(self.services.table_urls())
    }

    /// The asset host of the open table's service.
    fn table_host(&self) -> Option<HostId> {
        let t = self.services.urls.as_ref()?;
        self.services.service(t.service).map(|s| s.host_id)
    }

    /// True for a tree key while the table hides the tree (narrow form):
    /// scope verbs on the host, undo, expand or collapse every host.
    pub(super) fn hidden_tree_key(&self, cmd: TargetCmd) -> bool {
        self.urls_on()
            && !self.services.urls_wide()
            && matches!(
                cmd,
                TargetCmd::IncludeHost
                    | TargetCmd::ExcludeHost
                    | TargetCmd::UndoScope
                    | TargetCmd::ServicesExpandAll
                    | TargetCmd::ServicesCollapseAll
            )
    }

    /// The table's commands; false if `cmd` is not one (or not one while
    /// the table is open).
    pub(super) fn urls_command(
        &mut self,
        cmd: TargetCmd,
        api: Option<&dyn super::TargetApi>,
        cx: &mut ToolCx,
    ) -> bool {
        let on = self.urls_on();
        match cmd {
            TargetCmd::UrlsOpen => {
                self.open_urls(cx);
                return true;
            }
            TargetCmd::UrlsBack => {
                self.urls_back();
                return true;
            }
            // Left: out of an open group, else back to the tree.
            TargetCmd::ServicesCollapse if on => {
                let group = self.services.urls.as_ref().and_then(|t| {
                    t.enclosing_group().or_else(|| match t.selected_row() {
                        Some(UrlRow::Group { open: true, .. }) => t.selected(),
                        _ => None,
                    })
                });
                match group {
                    Some(i) => {
                        self.services.with_urls(|t, u| t.toggle_group(i, u));
                    }
                    None => self.urls_back(),
                }
                return true;
            }
            // Right: opens a closed group.
            TargetCmd::ServicesExpand if on => {
                self.services.with_urls(|t, u| {
                    if let Some(UrlRow::Group { open: false, .. }) = t.selected_row() {
                        if let Some(i) = t.selected() {
                            t.toggle_group(i, u);
                        }
                    }
                });
                return true;
            }
            TargetCmd::ServicesFilter(ServiceToggle::Clear) if on => {
                self.services.with_urls(|t, u| {
                    t.filter = Default::default();
                    t.field_before.clear();
                    if let Some(f) = t.field.as_mut() {
                        *f = LineInput::default();
                    }
                    t.refresh(u);
                });
                return true;
            }
            TargetCmd::ServicesShowInSiteMap if on => {
                self.url_in_site_map(cx);
                return true;
            }
            TargetCmd::UrlsGroup
            | TargetCmd::UrlsSort
            | TargetCmd::UrlsSortBy(_)
            | TargetCmd::UrlsNextNew
            | TargetCmd::UrlsPrevNew
            | TargetCmd::UrlsMark
            | TargetCmd::UrlsChip(_)
            | TargetCmd::UrlsReplaySelected
            | TargetCmd::UrlsShowInSiteMap => {}
            _ => return false,
        }
        if self.services.urls.is_none() {
            cx.toast("Open a service's URLs first", ToastLevel::Info);
            return true;
        }
        match cmd {
            // The head says `grouped` and `sort …` (UX §15.24 #1, #3): no
            // toast, so the status bar keeps its hints.
            TargetCmd::UrlsGroup => {
                self.services.with_urls(|t, u| {
                    t.grouped = !t.grouped;
                    t.refresh(u);
                });
            }
            TargetCmd::UrlsSort | TargetCmd::UrlsSortBy(_) => {
                self.services.with_urls(|t, u| {
                    t.sort = match cmd {
                        TargetCmd::UrlsSortBy(s) => s,
                        _ => t.sort.next(),
                    };
                    t.refresh(u);
                });
            }
            TargetCmd::UrlsNextNew | TargetCmd::UrlsPrevNew => {
                let forward = cmd == TargetCmd::UrlsNextNew;
                let found = self.services.with_urls(|t, u| t.jump_new(forward, u));
                if found == Some(false) {
                    let any = {
                        let urls = self.services.table_urls();
                        let last = super::services::urls::last_job(urls);
                        urls.iter().any(|u| super::services::urls::is_new(u, last))
                    };
                    let text = match (any, forward) {
                        (false, _) => "No URL is new in the last run",
                        (true, true) => "No new URL below",
                        (true, false) => "No new URL above",
                    };
                    cx.toast(text, ToastLevel::Info);
                }
            }
            TargetCmd::UrlsMark => {
                self.services.with_urls(|t, u| t.mark(u));
            }
            TargetCmd::UrlsChip(c) => {
                self.services.with_urls(|t, u| {
                    t.filter.toggle(c);
                    t.refresh(u);
                });
            }
            TargetCmd::UrlsReplaySelected => {
                let ids: Vec<i64> = self
                    .services
                    .urls
                    .as_ref()
                    .map(|t| {
                        t.targets(self.services.table_urls())
                            .iter()
                            .map(|u| u.id)
                            .collect()
                    })
                    .unwrap_or_default();
                if ids.is_empty() {
                    cx.toast("Select or mark URLs to replay", ToastLevel::Info);
                } else {
                    self.ask_replay(Some(ids), api, cx);
                }
            }
            TargetCmd::UrlsShowInSiteMap => self.url_in_site_map(cx),
            _ => {}
        }
        true
    }

    /// Show in Site map for the selected URL (a group: its first): its
    /// node, added as a `◌` "not requested" one if the map has none.
    pub(super) fn url_in_site_map(&mut self, cx: &mut ToolCx) {
        let url = self.services.urls.as_ref().and_then(|t| {
            let urls = self.services.table_urls();
            match t.selected_row()? {
                UrlRow::Url { index, .. } => urls.get(*index),
                UrlRow::Group { members, .. } => members.first().and_then(|i| urls.get(*i)),
            }
        });
        let Some(parsed) = url.and_then(|u| validate::http_url(&u.url).ok()) else {
            cx.toast("Select a URL first", ToastLevel::Info);
            return;
        };
        let origin = Origin::new(parsed.scheme, &parsed.host, parsed.port);
        if self.tree.discover_path(&origin, &parsed.target).is_none() {
            cx.toast(
                "Not in the site map · it is rebuilding or full",
                ToastLevel::Info,
            );
            return;
        }
        // Back to the Map, on the URL's path row (its folders open); a Map
        // filter that would hide it clears first.
        self.close_filter(true);
        if self.tree.filter.is_active() {
            self.tree.toggle_filter(super::actions::TreeToggle::Clear);
        }
        self.urls_back();
        self.view = View::SiteMap;
        let path = parsed.target.split(['?', '#']).next().unwrap_or_default();
        let path = if path == "/" { "" } else { path };
        if let Some(mut key) = self.surface.host_key_named(&origin.host) {
            key.port = Some(origin.port);
            key.path = Some(path.to_owned());
            self.surface.reveal_deep(key);
        }
        let api = super::api_of(cx);
        self.surface_rebuild(api.as_ref().map(|a| a as &dyn super::TargetApi), Some(cx));
    }

    /// Adds the URLs of a results reply to the site map as `◌` nodes.
    pub(super) fn discover_urls(&mut self, urls: &[DiscoveredUrl]) {
        let found = urls.iter().filter_map(|u| {
            let p = validate::http_url(&u.url).ok()?;
            let path = p.target.split(['?', '#']).next().unwrap_or_default();
            let path = if path == "/" { "" } else { path };
            Some((Origin::new(p.scheme, &p.host, p.port), path.to_owned()))
        });
        self.tree.discover(found.collect::<Vec<_>>());
    }

    /// The Ritual request for `url` on asset host `host`: the service's
    /// example request with the URL's path and query (S5's `GET /`
    /// builder). Recast goes through L7's session template instead
    /// ([`Action::SendUrlToRecast`], built by the engine). `Err`: why not,
    /// for a toast.
    pub(super) fn url_request(
        &self,
        url: &str,
        host: HostId,
    ) -> Result<(HttpMessage, hexe_core::net::Target), &'static str> {
        let u = validate::http_url(url).map_err(|_| "not a valid URL")?;
        let h = self.services.host(host).ok_or("its host is gone")?;
        // Keep the clear error when no HTTP service owns the URL's port.
        self.services
            .services_of(host)
            .find(|s| s.port == u.port && svc_text::is_http(s))
            .ok_or("no HTTP service on its port")?;
        plain_request(url, Some(h))
    }

    /// Enter (and a double click) on the table: a group opens or closes,
    /// a URL goes to Recast.
    pub(super) fn url_enter(&mut self, cx: &mut ToolCx) {
        let group = match self.services.urls.as_ref().and_then(|t| t.selected_row()) {
            Some(UrlRow::Group { .. }) => self.services.urls.as_ref().and_then(|t| t.selected()),
            Some(UrlRow::Url { .. }) => None,
            None => return,
        };
        match group {
            Some(i) => {
                self.services.with_urls(|t, u| t.toggle_group(i, u));
            }
            None => self.url_to_recast(cx),
        }
    }

    /// Send to Recast for the selected URL: [`Action::SendUrlToRecast`].
    fn url_to_recast(&self, cx: &mut ToolCx) {
        match (self.selected_url(), self.table_host()) {
            (Some(u), Some(host_id)) => {
                cx.request(AppRequest::Run(Box::new(Action::SendUrlToRecast {
                    url: u.url.clone(),
                    host_id,
                    method: described_method(u),
                })))
            }
            _ => cx.toast("Select a URL first", ToastLevel::Info),
        }
    }

    /// Send, copy and Ritual of the table; false if `action` is not one.
    pub(super) fn url_row_action(&mut self, action: &Action, cx: &mut ToolCx) -> bool {
        match action {
            Action::SendToRecast => self.url_to_recast(cx),
            Action::CopyUrl => match self.selected_url() {
                Some(u) => cx.request(AppRequest::Copy {
                    text: u.url.clone(),
                    what: "URL",
                }),
                None => cx.toast("Select a URL first", ToastLevel::Info),
            },
            Action::SendToRitual => {
                let (Some(u), Some(host)) = (self.selected_url(), self.table_host()) else {
                    cx.toast("Select a URL first", ToastLevel::Info);
                    return true;
                };
                if let Some(method) = described_method(u) {
                    cx.request(AppRequest::Run(Box::new(Action::SendUrlToRitual {
                        url: u.url.clone(),
                        host_id: host,
                        method,
                    })));
                    return true;
                }
                match self.url_request(&u.url, host) {
                    Ok((request, target)) => cx.request(AppRequest::SendToRitual {
                        request,
                        target,
                        positions: Vec::new(),
                    }),
                    Err(why) => cx.toast(format!("Not sent to Ritual · {why}"), ToastLevel::Info),
                }
            }
            _ => return false,
        }
        true
    }

    /// Create finding from this for the selected URL: the job that found
    /// it as evidence, prefilled.
    pub(super) fn url_finding_source(&self) -> Result<FindingSource, &'static str> {
        let u = self.selected_url().ok_or(NO_URL)?;
        let job = u.job_id.ok_or(if u.only_described() {
            "only an API description names it · no job to cite"
        } else if u.import_id.is_some() {
            "an ffuf import found it · no job run to cite"
        } else {
            "no job recorded for this URL"
        })?;
        let target = validate::http_url(&u.url)
            .map_err(|_| "not a valid URL")?
            .net_target();
        let draft = u.finding_draft("").ok_or("not a valid URL")?;
        Ok(FindingSource::job(
            job.0,
            "ffuf run".to_owned(),
            target,
            draft,
        ))
    }

    /// Keys while the table is on (see [`Self::urls_on`]); false if not
    /// one of its keys.
    pub(super) fn urls_dispatch(&mut self, action: &Action, cx: &mut ToolCx) -> bool {
        let focused = self.urls_focused();
        // The filter field.
        if focused
            && self
                .services
                .urls
                .as_ref()
                .is_some_and(|t| t.field.is_some())
        {
            let handled = self.services.with_urls(|t, u| match action {
                Action::Key(chord) => {
                    use crate::keymap::chord::Key as K;
                    if chord.mods == crate::keymap::Mods::NONE {
                        match chord.key {
                            K::Enter => {
                                t.field = None;
                                return true;
                            }
                            K::Up | K::Down => {
                                t.move_by(if chord.key == K::Up { -1 } else { 1 }, u);
                                return true;
                            }
                            _ => {}
                        }
                    }
                    let Some(field) = t.field.as_mut() else {
                        return false;
                    };
                    match field.key(chord) {
                        Some(changed) => {
                            if changed {
                                t.filter.text = field.text().to_owned();
                                t.refresh(u);
                            }
                            true
                        }
                        None => false,
                    }
                }
                Action::Paste(text) => {
                    let first = text.lines().next().unwrap_or_default();
                    if let Some(f) = t.field.as_mut() {
                        f.insert_str(first);
                        t.filter.text = f.text().to_owned();
                        t.refresh(u);
                    }
                    true
                }
                Action::Cancel => {
                    t.field = None;
                    t.filter.text = std::mem::take(&mut t.field_before);
                    t.refresh(u);
                    true
                }
                Action::Confirm => {
                    t.field = None;
                    true
                }
                _ => false,
            });
            return handled == Some(true);
        }
        if *action == Action::Cancel {
            self.urls_back();
            return true;
        }
        if !focused {
            return false;
        }
        match action {
            Action::Search => {
                self.services.with_urls(|t, _| {
                    t.field_before = t.filter.text.clone();
                    t.field = Some(LineInput::with_text(&t.filter.text));
                });
            }
            Action::Confirm => self.url_enter(cx),
            Action::ScrollUp => {
                self.services.with_urls(|t, u| t.move_by(-1, u));
            }
            Action::ScrollDown => {
                self.services.with_urls(|t, u| t.move_by(1, u));
            }
            Action::PageUp => {
                self.services.with_urls(|t, u| t.page_by(-1, u));
            }
            Action::PageDown => {
                self.services.with_urls(|t, u| t.page_by(1, u));
            }
            Action::ScrollTop => {
                self.services.with_urls(|t, u| t.select(0, u));
            }
            Action::ScrollBottom => {
                self.services.with_urls(|t, u| t.select(usize::MAX, u));
            }
            _ => return false,
        }
        self.services.detail_offset = 0;
        true
    }

    /// A click (`double`: a double click) on row `row` of the table.
    pub(super) fn url_click(&mut self, row: u64, double: bool, cx: &mut ToolCx) {
        let pane = self.services.table_pane();
        self.services_panes.set_focus(pane);
        let i = usize::try_from(row).unwrap_or(usize::MAX);
        self.services.with_urls(|t, u| {
            t.field = None;
            t.select(i, u);
        });
        self.services.detail_offset = 0;
        if double {
            self.url_enter(cx);
        }
    }

    /// Enter or a double click on a tree row: the `URLs` row opens the
    /// table; true if it did.
    pub(super) fn tree_row_opens_urls(&mut self, cx: &mut ToolCx) -> bool {
        if let Some(Key::Group(_, super::services::Group::Urls)) = self.services.selected_key() {
            self.open_urls(cx);
            return true;
        }
        false
    }

    /// The menu of the table's selected row.
    pub(super) fn url_menu(&self) -> Menu {
        let t = self.services.urls.as_ref();
        let urls = self.services.table_urls();
        let url = t.and_then(|t| t.selected_url(urls)).is_some();
        let group = matches!(t.and_then(|t| t.selected_row()), Some(UrlRow::Group { .. }));
        let marked = t.map_or(0, |t| t.marked.len());
        let targets = t.map_or(0, |t| t.targets(urls).len());
        let replay = match marked {
            0 if group => format!("Replay these {targets}…"),
            0 => "Replay selected…".to_owned(),
            n => format!("Replay {n} marked…"),
        };
        let is_marked = t.is_some_and(|t| {
            t.selected_url(urls)
                .is_some_and(|u| t.marked.contains(&u.id))
        });
        let finding = self.url_finding_source().is_ok();
        let cmd = |c: TargetCmd, label: &str| Item::new(Action::Target(c)).label(label);
        let grouped = t.is_some_and(|t| t.grouped);
        let current = t.map_or(UrlSort::Path, |t| t.sort);
        let sorts: Vec<Entry> = UrlSort::ALL
            .iter()
            .map(|s| {
                let mark = if *s == current { "✓ " } else { "  " };
                cmd(TargetCmd::UrlsSortBy(*s), &format!("{mark}{}", s.label())).into()
            })
            .collect();
        Menu::new(vec![
            Item::new(Action::SendToRecast)
                .label("Send to Recast")
                .enabled_if(url, NO_URL)
                .into(),
            Item::new(Action::SendToRitual)
                .label("Send to Ritual")
                .enabled_if(url, NO_URL)
                .into(),
            Entry::Separator,
            Item::new(Action::CopyUrl)
                .label("Copy URL")
                .enabled_if(url, NO_URL)
                .into(),
            cmd(TargetCmd::UrlsShowInSiteMap, "Show in Site map")
                .enabled_if(url || group, NO_URL)
                .into(),
            Item::new(Action::Findings(crate::action::FindingsCmd::CreateFrom))
                .label("Create finding from this")
                .enabled_if(finding, NO_URL)
                .into(),
            Entry::Separator,
            cmd(
                TargetCmd::UrlsMark,
                if is_marked { "Unmark" } else { "Mark" },
            )
            .enabled_if(url || group, NO_URL)
            .into(),
            cmd(TargetCmd::UrlsReplaySelected, &replay)
                .enabled_if(targets > 0, NO_URL)
                .into(),
            Entry::Separator,
            cmd(
                TargetCmd::UrlsGroup,
                if grouped {
                    "Ungroup"
                } else {
                    "Group by status and size"
                },
            )
            .into(),
            Entry::Submenu(Submenu::new("Sort by", sorts)),
            Entry::Separator,
            cmd(TargetCmd::UrlsBack, "Back to Services").into(),
        ])
    }

    /// The tree's own focus after the table closed (tests).
    #[cfg(test)]
    pub(super) fn tree_focused(&self) -> bool {
        self.services_panes.focus() == super::SVC_TREE
    }
}
