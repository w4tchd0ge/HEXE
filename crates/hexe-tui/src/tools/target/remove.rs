//! Removing from the Map (playtest J1): a host with its services and
//! paths, one service, or one path with what is below it.
//!
//! `map.remove` acts on the selected tree row. It always asks first: the
//! dialog names what goes and how many children go with it, and says what
//! does **not** happen (the captured traffic stays in Traffic) and how the
//! row comes back (a later scan or request, or `map.restore` while the
//! project is open: one level of undo). Nothing is deleted on the UI
//! thread: the engine removes the asset rows and files the rules that keep
//! old traffic off the site map (`hexe_core::assets::RemoveTarget`), then
//! the hosts and the map are read again.

use hexe_core::assets::{Removal, RemoveTarget, StoredRemoval};
use hexe_core::sitemap::{NodeId, Origin, SiteMap};

use super::actions::TargetCmd;
use super::surface::{Row, RowKind};
use super::{Pending, Target, TargetApi};
use crate::action::Action;
use crate::dialog::Dialog;
use crate::engine::assets::AssetsReply;
use crate::engine::RequestId;
use crate::toast::ToastLevel;
use crate::tools::proxy::columns;
use crate::tools::{AppRequest, ToolCx, ToolId};

/// Most path rows counted for the dialog (then `N+`).
const COUNT_CAP: usize = 50_000;
/// The dialog line about history.
pub(crate) const TRAFFIC_STAYS: &str = "Captured traffic stays in Traffic, untouched";
/// The dialog line about coming back.
pub(crate) const COMES_BACK: &str = "It comes back when a scan or a new request finds it";
/// The dialog line about the undo.
pub(crate) const RESTORE_NOTE: &str = "Undo: Map menu › Remove from the Map › Restore…";
/// The menu rows.
pub(crate) const MENU_GROUP: &str = "Remove from the Map";
pub(crate) const MENU_REMOVE: &str = "This row…";
pub(crate) const MENU_RESTORE: &str = "Restore last removal";
pub(crate) const MENU_REMOVE_MATCHING: &str = "Entries by rule…";
pub(crate) const MENU_RESTORE_REMOVED: &str = "Restore removed entries…";
/// Why Restore is greyed.
pub(crate) const NOTHING_TO_RESTORE: &str = "nothing was removed";

/// What confirming a removal does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RemovePlan {
    /// What the engine is asked to remove.
    pub targets: Vec<RemoveTarget>,
    /// The row, for the toast (escaped, cut).
    pub what: String,
}

/// A count for the dialog: `214`, or `50,000+` at the cap.
fn counted(n: usize) -> String {
    let plus = if n >= COUNT_CAP { "+" } else { "" };
    format!("{}{plus}", thousands(n as u64))
}

/// `1930` as `1,930`.
pub(crate) fn thousands(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// `1 service` / `4 services`.
fn plural(n: &str, one: bool, word: &str) -> String {
    format!("{n} {word}{}", if one { "" } else { "s" })
}

/// Nodes below `roots` (the roots themselves when `own`), up to
/// [`COUNT_CAP`].
fn nodes_below(map: &SiteMap, roots: &[NodeId], own: bool) -> usize {
    let mut n = 0;
    let mut stack: Vec<(NodeId, bool)> = roots.iter().map(|r| (*r, own)).collect();
    while let Some((id, count)) = stack.pop() {
        let Some(node) = map.node(id) else { continue };
        if count {
            n += 1;
            if n >= COUNT_CAP {
                return COUNT_CAP;
            }
        }
        stack.extend(node.children().iter().map(|c| (*c, true)));
    }
    n
}

/// The site map nodes of `origins` at `path`.
fn located<'a>(
    map: &SiteMap,
    origins: impl Iterator<Item = &'a Origin>,
    path: &str,
) -> Vec<NodeId> {
    origins.filter_map(|o| map.locate(o, path)).collect()
}

impl Target {
    /// What removing the selected row means, and the dialog's first line
    /// (what goes with it); the reason when the row cannot be removed.
    pub(super) fn remove_plan(&self) -> Result<(RemovePlan, String, String), &'static str> {
        let row: &Row = self
            .surface
            .selected_row()
            .ok_or("Select a host, service or path first")?;
        let tree = self.surface.tree();
        let map = self.tree.map();
        let names_of = |h: &hexe_core::surface::SurfaceHost| {
            let mut v: Vec<String> = h.traffic.clone();
            v.extend(h.addresses.iter().cloned());
            for s in &h.services {
                v.extend(s.origins.iter().map(|o| o.host.clone()));
            }
            v.sort();
            v.dedup();
            v
        };
        let what = columns::fit(&row.label, 40);
        match row.kind {
            RowKind::Host(hi) => {
                let h = tree.hosts.get(hi).ok_or("That row is gone")?;
                let roots = located(map, h.services.iter().flat_map(|s| s.origins.iter()), "");
                let paths = nodes_below(map, &roots, false);
                let svcs = h.services.len();
                let goes = format!(
                    "Goes with {}{}{}{}",
                    plural(&svcs.to_string(), svcs == 1, "service"),
                    if h.asset.is_some() { ", " } else { " and " },
                    plural(&counted(paths), paths == 1, "path"),
                    if h.asset.is_some() {
                        " and their scan results"
                    } else {
                        ""
                    }
                );
                let plan = RemovePlan {
                    targets: vec![RemoveTarget::Host {
                        asset: h.asset,
                        names: names_of(h),
                    }],
                    what,
                };
                Ok((
                    plan,
                    format!("Remove host {}?", columns::fit(&row.label, 40)),
                    goes,
                ))
            }
            RowKind::Service(hi, si) => {
                let h = tree.hosts.get(hi).ok_or("That row is gone")?;
                let s = h.services.get(si).ok_or("That row is gone")?;
                let roots = located(map, s.origins.iter(), "");
                let paths = nodes_below(map, &roots, false);
                let goes = format!(
                    "Goes with {}{}",
                    plural(&counted(paths), paths == 1, "path"),
                    if s.asset.is_some() {
                        " and its scan results"
                    } else {
                        ""
                    }
                );
                let plan = RemovePlan {
                    targets: vec![RemoveTarget::Service {
                        asset: s.asset,
                        names: names_of(h),
                        port: s.port,
                    }],
                    what,
                };
                let title = format!(
                    "Remove service {} of {}?",
                    columns::fit(&row.label, 24),
                    columns::fit(&super::surface::clean(&h.label), 30)
                );
                Ok((plan, title, goes))
            }
            RowKind::Path { host, svc, .. } => {
                let at = row.at.as_ref().ok_or("That row is gone")?;
                let h = tree.hosts.get(host).ok_or("That row is gone")?;
                let s = h.services.get(svc).ok_or("That row is gone")?;
                let roots = located(map, at.origins.iter(), &at.path);
                let below = nodes_below(map, &roots, false);
                let goes = if below == 0 {
                    "Nothing is below it".to_owned()
                } else {
                    format!(
                        "Goes with the {} below it",
                        plural(&counted(below), below == 1, "path")
                    )
                };
                let shown = if at.path.is_empty() { "/" } else { &at.path };
                let plan = RemovePlan {
                    targets: vec![RemoveTarget::Path {
                        names: names_of(h),
                        port: s.port,
                        path: at.path.clone(),
                        subtree: true,
                    }],
                    what: columns::fit(&super::surface::clean(shown), 40),
                };
                let title = format!(
                    "Remove {} from the Map?",
                    columns::fit(&super::surface::clean(shown), 40)
                );
                Ok((plan, title, goes))
            }
            RowKind::Share { .. } => Err("A share goes with its service · select the service"),
            RowKind::Group(_) | RowKind::More(_) | RowKind::Full => {
                Err("Select a host, service or path first")
            }
        }
    }

    /// `map.remove`: asks, naming what goes.
    pub(super) fn map_remove(&mut self, cx: &mut ToolCx) {
        let (plan, title, goes) = match self.remove_plan() {
            Ok(p) => p,
            Err(why) => {
                cx.toast(why, ToastLevel::Info);
                return;
            }
        };
        let message = vec![
            goes,
            TRAFFIC_STAYS.to_owned(),
            COMES_BACK.to_owned(),
            RESTORE_NOTE.to_owned(),
        ];
        let dialog = Dialog::destructive(
            ToolId::Target,
            title,
            message,
            ("removes", "keeps it"),
            "Remove",
            Action::Target(TargetCmd::MapRemove),
        );
        self.pending
            .ask(&dialog, Pending::MapRemove(Box::new(plan)));
        cx.request(AppRequest::Confirm(Box::new(dialog)));
    }

    /// The dialog said Remove.
    pub(super) fn map_remove_confirmed(
        &mut self,
        plan: RemovePlan,
        api: Option<&dyn TargetApi>,
        cx: &mut ToolCx,
    ) {
        let Some(api) = api else {
            cx.toast("Not removed · no project is open", ToastLevel::Warn);
            return;
        };
        self.removing = Some((api.assets_remove(plan.targets), plan.what));
    }

    /// `map.restore`: puts the last removal back.
    pub(super) fn map_restore(&mut self, api: Option<&dyn TargetApi>, cx: &mut ToolCx) {
        if !self.can_restore {
            cx.toast("Nothing to restore · nothing was removed", ToastLevel::Info);
            return;
        }
        let Some(api) = api else {
            cx.toast("Not restored · no project is open", ToastLevel::Warn);
            return;
        };
        self.restoring = Some(api.assets_restore());
    }

    /// `map.restore_removed`: asks for the stored removals; their list
    /// opens as a menu when the answer lands.
    pub(super) fn list_removals(&mut self, api: Option<&dyn TargetApi>, cx: &mut ToolCx) {
        let Some(api) = api else {
            cx.toast("Nothing to restore · no project is open", ToastLevel::Warn);
            return;
        };
        self.listing_removals = Some(api.assets_removals());
    }

    /// A row of the removals list: lifts one stored removal, or all.
    pub(super) fn lift_removals(
        &mut self,
        at: Option<i64>,
        api: Option<&dyn TargetApi>,
        cx: &mut ToolCx,
    ) {
        let Some(api) = api else {
            cx.toast("Not restored · no project is open", ToastLevel::Warn);
            return;
        };
        self.lifting = Some(api.assets_lift_removals(at));
    }

    /// The list of stored removals as menu rows: newest first, each
    /// naming what, how many more rules and when; then Restore all.
    pub(super) fn removals_menu(list: &[StoredRemoval]) -> Vec<crate::menu::Entry> {
        use crate::menu::{Entry, Item};
        let mut rows: Vec<Entry> = Vec::with_capacity(list.len() + 2);
        for r in list {
            let n = r.rules.saturating_sub(1);
            let more = if n > 0 {
                format!(" +{}", thousands(n))
            } else {
                String::new()
            };
            rows.push(
                Item::new(Action::Target(TargetCmd::MapLiftRemoval(Some(
                    r.removed_us,
                ))))
                .label(format!(
                    "{}{more} · {}",
                    rule_text(&r.first),
                    when_text(r.removed_us)
                ))
                .into(),
            );
        }
        rows.push(Entry::Separator);
        let total: u64 = list.iter().map(|r| r.rules).sum();
        rows.push(
            Item::new(Action::Target(TargetCmd::MapLiftRemoval(None)))
                .label(format!(
                    "Restore all · {}",
                    plural(&thousands(total), total == 1, "rule")
                ))
                .into(),
        );
        rows
    }

    /// An `Assets` reply to a removal or a restore; false when it is not
    /// one of them.
    pub(super) fn on_removed(
        &mut self,
        request: RequestId,
        result: &Result<AssetsReply, String>,
        api: Option<&dyn TargetApi>,
        cx: &mut ToolCx,
    ) -> bool {
        // Playtest J2: the count of the open form's rule (an older text's
        // answer is not this request and is dropped by the Services path).
        if let Some(super::Modal::Remove(form)) = self.modal.as_mut() {
            use super::remove_form::Count;
            if form.count == Count::Counting(Some(request)) {
                form.count = match result {
                    Ok(AssetsReply::RemoveCount {
                        matched,
                        total,
                        capped,
                    }) => Count::Known {
                        matched: *matched,
                        total: *total,
                        capped: *capped,
                    },
                    Ok(_) => return true,
                    Err(e) => Count::Failed(e.clone()),
                };
                return true;
            }
        }
        if matches!(result, Ok(AssetsReply::RemoveCount { .. })) {
            return true;
        }
        if self.removing.as_ref().is_some_and(|(r, _)| *r == request) {
            let what = self.removing.take().map(|(_, w)| w).unwrap_or_default();
            match result {
                Ok(AssetsReply::Removed(took)) if took.is_empty() => {
                    cx.toast(
                        format!("Nothing to remove · {what} is already gone"),
                        ToastLevel::Info,
                    );
                }
                Ok(AssetsReply::Removed(took)) => {
                    self.can_restore = true;
                    cx.toast(
                        format!(
                            "Removed {what}{} · Restore last removal undoes it",
                            took_text(took)
                        ),
                        ToastLevel::Success,
                    );
                    self.reread_map(api);
                }
                Ok(_) => {}
                Err(e) => cx.toast(format!("Not removed · {e}"), ToastLevel::Error),
            }
            return true;
        }
        if self.listing_removals == Some(request) {
            self.listing_removals = None;
            match result {
                Ok(AssetsReply::Removals(list)) if list.is_empty() => {
                    cx.toast(
                        "Nothing to restore · no removal is stored",
                        ToastLevel::Info,
                    );
                }
                Ok(AssetsReply::Removals(list)) => {
                    cx.request(AppRequest::OpenMenu(Self::removals_menu(list)));
                }
                Ok(_) => {}
                Err(e) => cx.toast(format!("Removals not read · {e}"), ToastLevel::Error),
            }
            return true;
        }
        if self.lifting == Some(request) {
            self.lifting = None;
            match result {
                Ok(AssetsReply::Lifted(0)) => {
                    cx.toast(
                        "Nothing to restore · it was lifted already",
                        ToastLevel::Info,
                    );
                }
                Ok(AssetsReply::Lifted(n)) => {
                    // The session's undo is gone with the rules it kept.
                    self.can_restore = false;
                    cx.toast(
                        format!(
                            "Restored · {} lifted · the captured traffic shows again",
                            plural(&thousands(*n), *n == 1, "rule")
                        ),
                        ToastLevel::Success,
                    );
                    self.reread_map(api);
                }
                Ok(_) => {}
                Err(e) => cx.toast(format!("Not restored · {e}"), ToastLevel::Error),
            }
            return true;
        }
        if self.restoring == Some(request) {
            self.restoring = None;
            self.can_restore = false;
            match result {
                Ok(AssetsReply::Restored(Some(back))) => {
                    cx.toast(
                        format!("Restored the last removal{}", took_text(back)),
                        ToastLevel::Success,
                    );
                    self.reread_map(api);
                }
                Ok(AssetsReply::Restored(None)) => {
                    cx.toast("Nothing to restore · nothing was removed", ToastLevel::Info);
                }
                Ok(_) => {}
                Err(e) => cx.toast(format!("Not restored · {e}"), ToastLevel::Error),
            }
            return true;
        }
        false
    }

    /// `map.remove_matching` (playtest J2): opens "Remove…" and asks for
    /// the first count.
    pub(super) fn open_remove_form(&mut self, api: Option<&dyn TargetApi>) {
        self.close_filter(true);
        self.surface_panes.set_focus(super::SURF_TREE);
        let form = super::remove_form::RemoveForm::new(&self.tree.filter);
        self.modal = Some(super::Modal::Remove(Box::new(form)));
        self.remove_form_count(api);
    }

    /// Counts the form's rule as it stands (or sets its inline reason).
    fn remove_form_count(&mut self, api: Option<&dyn TargetApi>) {
        use super::remove_form::Count;
        let Some(super::Modal::Remove(form)) = self.modal.as_mut() else {
            return;
        };
        if let Some(spec) = form.count_spec() {
            form.count = match api {
                Some(a) => Count::Counting(Some(a.assets_remove_count(spec))),
                None => Count::Failed("no project is open".to_owned()),
            };
        }
    }

    /// A key or click while "Remove…" is open.
    pub(super) fn remove_form_action(
        &mut self,
        action: &Action,
        api: Option<&dyn TargetApi>,
        cx: &mut ToolCx,
    ) {
        use super::remove_form::FormOutcome;
        let Some(super::Modal::Remove(form)) = self.modal.as_mut() else {
            return;
        };
        match form.handle(action) {
            FormOutcome::Open => {}
            FormOutcome::Changed => self.remove_form_count(api),
            FormOutcome::Say(what) => cx.toast(what, ToastLevel::Info),
            FormOutcome::Cancel => self.modal = None,
            FormOutcome::Remove(spec, n) => {
                let Some(api) = api else {
                    cx.toast("Not removed · no project is open", ToastLevel::Warn);
                    return;
                };
                let what = if spec == hexe_core::surface::entries::EntrySpec::Everything {
                    "everything".to_owned()
                } else {
                    match n {
                        1 => "1 entry".to_owned(),
                        n => format!("{} entries", thousands(n)),
                    }
                };
                self.removing = Some((api.assets_remove_matching(spec), what));
                self.modal = None;
            }
        }
    }

    /// Reads the hosts, the extras and the site map again after the store
    /// changed under them.
    pub(super) fn reread_map(&mut self, api: Option<&dyn TargetApi>) {
        if let Some(api) = api {
            self.services.request_load(api);
        }
        self.surface.extras_stale();
        self.surface.want_extras(api);
        self.tree.request_rebuild(api);
        self.card_invalidate();
    }
}

/// ` · 1 host, 4 services, 12 found URLs` (empty when only traffic rules
/// were filed).
/// A stored rule in words: `Everything`, `a.test`, `a.test:443`,
/// `a.test:443/x` (`and below` with what is below). Host and path are
/// target-controlled text: escaped and cut.
fn rule_text(r: &hexe_core::assets::RemovedRule) -> String {
    let host = r.host.as_deref().map(crate::ui::escape::escaped_text);
    let path = r.path.as_deref().map(crate::ui::escape::escaped_text);
    let text = match (host, r.port, path) {
        (None, ..) => "Everything".to_owned(),
        (Some(h), None, _) => h,
        (Some(h), Some(p), None) => format!("{h}:{p}"),
        (Some(h), Some(p), Some(path)) => {
            let path = if path.is_empty() {
                "/".to_owned()
            } else {
                path
            };
            let below = if r.subtree { " and below" } else { "" };
            format!("{h}:{p}{path}{below}")
        }
    };
    columns::fit(&text, 48)
}

/// When a removal was filed: `YYYY-MM-DD HH:MM` (UTC).
fn when_text(us: i64) -> String {
    let secs = u64::try_from(us.div_euclid(1_000_000)).unwrap_or(0);
    super::services::text::stamp(std::time::UNIX_EPOCH + std::time::Duration::from_secs(secs))
}

fn took_text(t: &Removal) -> String {
    let mut parts = Vec::new();
    for (n, word) in [
        (t.hosts, "host"),
        (t.services, "service"),
        (t.urls, "found URL"),
        (t.facts, "scan result"),
    ] {
        if n > 0 {
            parts.push(plural(&thousands(n), n == 1, word));
        }
    }
    if parts.is_empty() {
        String::new()
    } else {
        format!(" · {}", parts.join(", "))
    }
}

#[cfg(test)]
mod unit {
    use super::*;

    #[test]
    fn counts_read_with_separators_and_a_plus_at_the_cap() {
        assert_eq!(thousands(0), "0");
        assert_eq!(thousands(999), "999");
        assert_eq!(thousands(1_930), "1,930");
        assert_eq!(thousands(1_234_567), "1,234,567");
        assert_eq!(counted(214), "214");
        assert_eq!(counted(COUNT_CAP), "50,000+");
    }

    #[test]
    fn the_toast_names_only_what_went() {
        let t = Removal {
            hosts: 1,
            services: 4,
            urls: 0,
            facts: 1,
            rules: 2,
        };
        assert_eq!(took_text(&t), " · 1 host, 4 services, 1 scan result");
        assert_eq!(took_text(&Removal::default()), "");
    }
}
