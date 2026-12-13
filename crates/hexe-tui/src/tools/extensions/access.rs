//! Extensions' part of plugin manifests, capabilities and consent (PC6,
//! `docs/ux/plugin-views.md` §13.2, §13.6, §13.7, §13.11): enabling a
//! row that is not loaded, the `access` block's cursor and buttons,
//! autoload, rescan, and the toasts of what the engine carried out.
//!
//! The consent dialog itself is the app's (`consent_app`): this tab only
//! sends [`AppRequest::PluginConsent`](crate::tools::AppRequest) from a
//! user's enable or review, never on its own.

use hexe_core::plugin::Capability;

use crate::engine::plugin_packages::{Answered, ConsentInfo, Decision, PkgKind};
use crate::engine::plugins::PluginRow;
use crate::toast::ToastLevel;
use crate::tools::settings::plugin::plugin_toast;
use crate::tools::{AppRequest, ToolCx};

use super::actions::ExtensionsCmd;
use super::Extensions;

/// What an access row shows (§13.6).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AccessState {
    /// Never answered for these files: `– requested`.
    Requested,
    /// Answered for older files: `– … asks again`.
    AsksAgain,
    /// `✓ granted` with `[ Revoke ]`.
    Granted,
    /// `✗ refused` with `[ Grant… ]`.
    Refused,
    /// `send` / `exec` before their item: `✗ not available`.
    NotAvailable,
}

/// The access rows of `row`: each requested capability and its state, in
/// manifest order. Empty for a script, a built-in or an invalid folder.
pub(crate) fn access_rows(row: &PluginRow) -> Vec<(Capability, AccessState)> {
    let Some(pkg) = row.pkg.as_deref().filter(|p| p.is_directory()) else {
        return Vec::new();
    };
    let loaded = !matches!(row.state, "UNLOADED" | "INVALID");
    pkg.requested
        .iter()
        .map(|c| {
            let st = if !c.available() {
                AccessState::NotAvailable
            } else if pkg.granted.contains(c) {
                AccessState::Granted
            } else if loaded {
                AccessState::Refused
            } else {
                match pkg.answered {
                    Answered::No => AccessState::Requested,
                    Answered::Stale => AccessState::AsksAgain,
                    Answered::Current => AccessState::Refused,
                }
            };
            (c.clone(), st)
        })
        .collect()
}

/// The list row's tag (§13.2): `asks`, `changed` or `partial`.
pub(crate) fn tag(row: &PluginRow) -> Option<&'static str> {
    let pkg = row.pkg.as_deref().filter(|p| p.is_directory())?;
    let loaded = !matches!(row.state, "UNLOADED" | "INVALID");
    if pkg.changed_since_load() || (!loaded && pkg.answered == Answered::Stale) {
        return Some("changed");
    }
    if !loaded && pkg.asks() {
        return Some("asks");
    }
    let partial = loaded
        && (!pkg.refused.is_empty()
            || pkg
                .requested
                .iter()
                .any(|c| c.available() && !pkg.granted.contains(c)));
    partial.then_some("partial")
}

impl Extensions {
    /// The access rows of the selected plugin.
    pub(crate) fn selected_access(&self) -> Vec<(Capability, AccessState)> {
        self.selected_row().map(access_rows).unwrap_or_default()
    }

    /// What the palette shows for the three access actions now (§13.13):
    /// titles that name the selected plugin (and the capability under
    /// the cursor), and for an action that cannot run the reason its row
    /// is disabled with. The plugin id is cleaned and cut like a title.
    pub(crate) fn access_palette_rows(&self) -> crate::tools::PaletteRows {
        use crate::action::Action;
        let id_of = |c: ExtensionsCmd| Action::Extensions(c).id();
        let (review, revoke, autoload) = (
            id_of(ExtensionsCmd::ReviewAccess),
            id_of(ExtensionsCmd::Revoke),
            id_of(ExtensionsCmd::Autoload),
        );
        let mut titles = Vec::new();
        let mut off = Vec::new();
        let Some(row) = self.selected_row() else {
            off.extend([
                (review, "nothing to review"),
                (revoke, "select a granted capability"),
                (autoload, "select a plugin"),
            ]);
            return (titles, off);
        };
        let who = crate::ui::kit::form::chrome(&row.id, 20);
        let dir = row.pkg.as_deref().filter(|p| p.is_directory());
        let loaded = row.state != "UNLOADED";
        // Review: something ungranted this build can grant.
        let reviewable = dir.is_some_and(|p| !(loaded && p.changed_since_load()))
            && ConsentInfo::for_row(row, loaded)
                .is_some_and(|i| i.asks.iter().any(Capability::available));
        if reviewable {
            titles.push((review, format!("Review access of {who}…")));
        } else if dir.is_some_and(|p| loaded && p.changed_since_load()) {
            off.push((review, "reload to review first"));
        } else {
            off.push((review, "nothing to review"));
        }
        // Revoke: the granted capability under the detail cursor.
        let rows = access_rows(row);
        match self
            .access_cursor
            .and_then(|n| rows.get(n))
            .filter(|(_, st)| *st == AccessState::Granted)
        {
            Some((cap, _)) => titles.push((revoke, format!("Revoke {cap} of {who}"))),
            None => off.push((revoke, "select a granted capability")),
        }
        // Autoload: the reasons of §13.7.
        match row.pkg.as_deref().filter(|p| p.kind != PkgKind::Native) {
            None => off.push((autoload, "built in · always loaded")),
            Some(p) if matches!(p.kind, PkgKind::Script { .. }) => {
                off.push((autoload, "needs a plugin.toml"));
            }
            Some(p) if !p.is_directory() => off.push((autoload, "invalid manifest")),
            Some(p) if p.autoload => titles.push((autoload, format!("Autoload off for {who}"))),
            Some(_) if row.state != "ENABLED" => off.push((autoload, "enable it first")),
            Some(p) if p.changed_since_load() => off.push((autoload, "reload to review first")),
            Some(_) => titles.push((autoload, format!("Autoload on for {who}"))),
        }
        (titles, off)
    }

    /// The access row the detail cursor is on (PC6).
    pub(crate) fn access_cursor(&self) -> Option<usize> {
        self.access_cursor
    }

    /// Says `what` about plugin `id` once request `request` is carried
    /// out.
    fn when_done(&mut self, request: crate::engine::notice::RequestId, id: &str, what: String) {
        self.pending.push((request, id.to_owned(), what));
        if self.pending.len() > 16 {
            self.pending.remove(0);
        }
    }

    /// The toast promised for `request`, if it is one of ours.
    pub(crate) fn done(&mut self, request: crate::engine::notice::RequestId) -> Option<String> {
        let at = self.pending.iter().position(|p| p.0 == request)?;
        let (_, id, what) = self.pending.remove(at);
        Some(plugin_toast(&id, &what))
    }

    /// Forgets request `request` (it failed; the failure is said).
    pub(crate) fn failed(&mut self, request: crate::engine::notice::RequestId) {
        self.pending.retain(|p| p.0 != request);
    }

    /// Enables a row that is not loaded, or asks first (§13.4): the
    /// first route of `extensions.enable`. False when `row` is loaded (the
    /// ordinary enable applies).
    pub(crate) fn enable_unloaded(&mut self, row: &PluginRow, cx: &mut ToolCx) -> bool {
        let Some(pkg) = row.pkg.as_deref() else {
            return false;
        };
        match row.state {
            "INVALID" => {
                cx.toast(plugin_toast(&row.id, "invalid manifest"), ToastLevel::Error);
                return true;
            }
            "UNLOADED" => {}
            _ => return false,
        }
        // The question needs no engine: the answer does (the app says so).
        if matches!(pkg.kind, PkgKind::Directory { .. }) && pkg.asks() {
            if pkg.grants_unreadable {
                cx.toast(
                    plugin_toast(&row.id, "grants not saved · not enabled"),
                    ToastLevel::Error,
                );
            } else if let Some(info) = ConsentInfo::for_row(row, false) {
                cx.request(AppRequest::PluginConsent(Box::new(info)));
            }
            return true;
        }
        let Some(engine) = cx.engine() else {
            cx.toast(
                "Plugins unavailable · hexe is still starting",
                ToastLevel::Warn,
            );
            return true;
        };
        match &pkg.kind {
            PkgKind::Script { stem } => {
                engine.plugins().enable_script(stem.clone());
            }
            // A native is never `UNLOADED`: nothing to load from a file.
            PkgKind::Native => return false,
            PkgKind::Directory { .. } if pkg.asks() => {
                if pkg.grants_unreadable {
                    cx.toast(
                        plugin_toast(&row.id, "grants not saved · not enabled"),
                        ToastLevel::Error,
                    );
                } else if let Some(info) = ConsentInfo::for_row(row, false) {
                    cx.request(AppRequest::PluginConsent(Box::new(info)));
                }
            }
            PkgKind::Directory { .. } => {
                engine
                    .plugins()
                    .enable_package(row.id.clone(), pkg.hash, Decision::Answered);
            }
        }
        true
    }

    /// `extensions.review_access`: the consent dialog for what the
    /// selected plugin does not hold (on a running plugin, `Allow more
    /// for …?`; on one not loaded, the enable question).
    fn review_access(&mut self, row: &PluginRow, cx: &mut ToolCx) {
        let say = |cx: &mut ToolCx, what: &str, level| cx.toast(plugin_toast(&row.id, what), level);
        let Some(pkg) = row.pkg.as_deref().filter(|p| p.is_directory()) else {
            say(cx, "nothing to review", ToastLevel::Info);
            return;
        };
        let loaded = row.state != "UNLOADED";
        if loaded && pkg.changed_since_load() {
            say(cx, "reload to review first", ToastLevel::Warn);
            return;
        }
        if pkg.grants_unreadable {
            say(cx, "grants not saved · not enabled", ToastLevel::Error);
            return;
        }
        let info =
            ConsentInfo::for_row(row, loaded).filter(|i| i.asks.iter().any(Capability::available));
        match info {
            Some(info) => cx.request(AppRequest::PluginConsent(Box::new(info))),
            None => say(cx, "nothing to review", ToastLevel::Info),
        }
    }

    /// `extensions.revoke` on the capability under the cursor.
    fn revoke(&mut self, row: &PluginRow, cx: &mut ToolCx) {
        let rows = access_rows(row);
        let cap = self
            .access_cursor
            .and_then(|n| rows.get(n))
            .filter(|(_, st)| *st == AccessState::Granted)
            .map(|(c, _)| c.clone());
        let Some(cap) = cap else {
            cx.toast(
                "Revoke access · select a granted capability",
                ToastLevel::Info,
            );
            return;
        };
        let Some(engine) = cx.engine() else {
            return;
        };
        let request = engine.plugins().revoke(row.id.clone(), cap.clone());
        self.when_done(request, &row.id, format!("{cap} revoked"));
    }

    /// `extensions.autoload`: on (pinned to the running files) or off.
    fn autoload(&mut self, row: &PluginRow, cx: &mut ToolCx) {
        let say = |cx: &mut ToolCx, what: &str, level| cx.toast(plugin_toast(&row.id, what), level);
        let Some(pkg) = row.pkg.as_deref().filter(|p| p.kind != PkgKind::Native) else {
            say(cx, "built in · always loaded", ToastLevel::Info);
            return;
        };
        if matches!(pkg.kind, PkgKind::Script { .. }) {
            say(cx, "autoload needs a plugin.toml", ToastLevel::Info);
            return;
        }
        if !pkg.is_directory() {
            say(cx, "invalid manifest", ToastLevel::Error);
            return;
        }
        let on = !pkg.autoload;
        if on && row.state != "ENABLED" {
            say(cx, "enable it first", ToastLevel::Warn);
            return;
        }
        if on && pkg.changed_since_load() {
            say(cx, "reload to review first", ToastLevel::Warn);
            return;
        }
        let Some(engine) = cx.engine() else {
            return;
        };
        let request = engine.plugins().set_autoload(row.id.clone(), on);
        let what = match (on, pkg.loaded_hash.or(pkg.hash)) {
            (true, Some(h)) => format!("autoload on · pinned {}", h.short()),
            (true, None) => "autoload on".to_owned(),
            (false, _) => "autoload off".to_owned(),
        };
        self.when_done(request, &row.id, what);
    }

    /// Runs PC6 command `cmd` on `row`; false for any other command.
    pub(crate) fn access_command(
        &mut self,
        cmd: ExtensionsCmd,
        row: &PluginRow,
        cx: &mut ToolCx,
    ) -> bool {
        match cmd {
            ExtensionsCmd::ReviewAccess => self.review_access(row, cx),
            ExtensionsCmd::Revoke => self.revoke(row, cx),
            ExtensionsCmd::Autoload => self.autoload(row, cx),
            ExtensionsCmd::AccessRow(n) => {
                let rows = access_rows(row);
                self.access_cursor = Some(usize::from(n)).filter(|n| *n < rows.len());
                self.cmd_cursor = None;
                self.press_access(row, cx);
            }
            _ => return false,
        }
        true
    }

    /// Presses the button of the access row under the cursor: `[ Revoke ]`
    /// on a granted one, `[ Grant… ]` on a refused one; nothing else.
    pub(crate) fn press_access(&mut self, row: &PluginRow, cx: &mut ToolCx) {
        let rows = access_rows(row);
        match self.access_cursor.and_then(|n| rows.get(n)).map(|r| r.1) {
            Some(AccessState::Granted) => self.revoke(row, cx),
            Some(AccessState::Refused) => self.review_access(row, cx),
            _ => {}
        }
    }

    /// Moves the detail cursor by `delta` over the access rows, then the
    /// command rows (§13.6 "as the commands block"); false when it did
    /// not move, so the pane scrolls instead.
    pub(crate) fn move_detail_cursor(&mut self, delta: i32) -> bool {
        let n_access = self.selected_access().len();
        let n_cmds = self
            .selected_row()
            .map_or(0, |r| self.commands_of(&r.id).count());
        match (self.access_cursor, self.cmd_cursor) {
            (Some(a), _) if delta > 0 => {
                if a + 1 < n_access {
                    self.access_cursor = Some(a + 1);
                } else if n_cmds > 0 {
                    self.access_cursor = None;
                    self.cmd_cursor = Some(0);
                } else {
                    return false;
                }
            }
            (Some(a), _) => {
                if a == 0 {
                    return false;
                }
                self.access_cursor = Some(a - 1);
            }
            (None, Some(0)) if delta < 0 && n_access > 0 => {
                self.cmd_cursor = None;
                self.access_cursor = Some(n_access - 1);
            }
            (None, None) if delta > 0 && n_access > 0 => self.access_cursor = Some(0),
            _ => return self.move_cmd_cursor(delta),
        }
        self.reveal = true;
        true
    }

    /// Warns once per load about registrations the plugin tried without
    /// the access (§13.9): `K refused · not granted` / `· not declared` /
    /// `· no plugin.toml`.
    pub(crate) fn warn_refusals(&mut self, cx: &mut ToolCx) {
        let mut seen = std::collections::HashMap::new();
        for row in &self.plugins {
            let Some(pkg) = row.pkg.as_deref() else {
                continue;
            };
            let total: usize = pkg
                .refused
                .iter()
                .map(|r| usize::try_from(r.count).unwrap_or(usize::MAX))
                .fold(0, usize::saturating_add);
            if total == 0 {
                continue;
            }
            seen.insert(row.id.clone(), total);
            if self.refusals_said.contains_key(&row.id) {
                continue;
            }
            let why = match pkg.refused.first().map(|r| r.reason.as_str()) {
                Some("needs a plugin.toml") => "no plugin.toml",
                Some("not declared in plugin.toml") => "not declared",
                _ => "not granted",
            };
            cx.toast(
                plugin_toast(&row.id, &format!("{total} refused · {why}")),
                ToastLevel::Warn,
            );
        }
        self.refusals_said = seen;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::plugin_packages::PackageInfo;
    use hexe_core::plugin::package::PluginHash;

    pub(crate) fn dir_row(state: &'static str, requested: Vec<Capability>) -> PluginRow {
        PluginRow {
            id: "acme.oast".into(),
            name: "Acme OAST".into(),
            version: "0.3.0".into(),
            source: "Rhai",
            api_version: "1.6".into(),
            state,
            description: "Oracle provider for Acme's interaction server".into(),
            surfaces: vec!["oracle", "settings"],
            fault: None,
            operations: Vec::new(),
            refused_operations: Vec::new(),
            pkg: Some(Box::new(PackageInfo {
                kind: PkgKind::Directory {
                    folder: "acme-oast".into(),
                },
                invalid: None,
                requested,
                granted: Vec::new(),
                answered: Answered::No,
                autoload: false,
                autoload_lost: false,
                hash: Some(PluginHash([0x9f; 32])),
                loaded_hash: None,
                refused: Vec::new(),
                settings_fields: 2,
                grants_unreadable: false,
            })),
        }
    }

    #[test]
    fn access_states_follow_the_answer() {
        let mut row = dir_row(
            "UNLOADED",
            vec![
                Capability::Secrets,
                Capability::HistoryRead,
                Capability::Exec,
            ],
        );
        let st: Vec<_> = access_rows(&row).into_iter().map(|r| r.1).collect();
        assert_eq!(
            st,
            [
                AccessState::Requested,
                AccessState::Requested,
                AccessState::NotAvailable
            ]
        );
        assert_eq!(tag(&row), Some("asks"));
        if let Some(p) = row.pkg.as_deref_mut() {
            p.answered = Answered::Stale;
        }
        assert_eq!(access_rows(&row)[0].1, AccessState::AsksAgain);
        assert_eq!(tag(&row), Some("changed"));
        row.state = "ENABLED";
        if let Some(p) = row.pkg.as_deref_mut() {
            p.answered = Answered::Current;
            p.granted = vec![Capability::Secrets];
            p.loaded_hash = p.hash;
        }
        let st: Vec<_> = access_rows(&row).into_iter().map(|r| r.1).collect();
        assert_eq!(
            st,
            [
                AccessState::Granted,
                AccessState::Refused,
                AccessState::NotAvailable
            ]
        );
        assert_eq!(tag(&row), Some("partial"));
    }

    #[test]
    fn a_plugin_that_asks_nothing_has_no_tag_and_no_rows() {
        let row = dir_row("UNLOADED", Vec::new());
        assert!(access_rows(&row).is_empty());
        assert_eq!(tag(&row), None);
    }
}
