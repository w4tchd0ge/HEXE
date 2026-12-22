//! The Hooks menu (P0.3), app side: the loaded hooks in run order (the
//! global file's, then the project's), each a toggle row, a `Reload hooks`
//! row, the files that did not load named with why, and an empty state
//! that says where `hooks.toml` goes. A child of the app module so it
//! reaches the app's private helpers.
//!
//! A toggle goes through the engine (the set changes at once; only that
//! hook's `enabled` value is rewritten in its file) and the menu opens
//! again on the same row, so several hooks can be toggled in a row.

use hexe_core::hooks::{HookAction, HookOrigin, HookSet};

use super::verbs_app::vars_reason;
use super::{AppState, Overlay};
use crate::action::Action;
use crate::menu::{Entry, Item, Menu};
use crate::toast::ToastLevel;

/// The Hooks menu's inner width: the widest a menu is drawn.
const MENU_INNER: u16 = crate::ui::menu::MAX_WIDTH - 2;
/// Cells of a hook row's label: past the focus marker, the check column
/// and the right padding, so the menu never cuts it again.
const ROW_CELLS: u16 = MENU_INNER - 5;
/// Cells of a disabled hook's label, beside its muted `off`.
const OFF_CELLS: u16 = ROW_CELLS - 5;
/// Cells of a stopped script hook's label, beside its `stopped`.
const STOPPED_CELLS: u16 = ROW_CELLS - 9;
/// Cells of a header row (a file that did not load, the empty state).
const HEADER_CELLS: u16 = MENU_INNER - 3;
/// Cells a header row is drawn in: the menu's inner width past the focus
/// marker's indent (`ui::menu` cuts a header there).
const HEADER_DRAWN: u16 = MENU_INNER - 2;
/// A stopped script hook's state row (UX review, P0.5).
const STOPPED_ROW: &str = "    ! stopped · choose \"Reload hooks\" below to retry";
/// A toast's cells.
const TOAST_CELLS: u16 = 48;

/// `text` made safe to draw (control, bidi and zero-width characters as
/// visible escapes) and cut to `cells`.
fn fit(text: &str, cells: u16) -> String {
    crate::ui::ellipsize(&crate::ui::escape::escaped_text(text), cells)
}

/// One hook's row label, `id · pre-send · api.example.com · set X-Key`,
/// in `cells`: the host filter comes before the summary and the summary is
/// cut first, so the host is never the part lost. A script hook's summary
/// (`script name.rhai`) is what tells it apart, so there the host is cut
/// first and the script's name kept (UX review, P0.5) — and kept even when
/// the id is long or the hook stopped: the host gives way whole, then the
/// head is cut (QA-2459).
fn row_label(hook: &hexe_core::hooks::Hook, cells: u16) -> String {
    if let HookAction::Script { .. } = &hook.action {
        let head =
            crate::ui::escape::escaped_text(&format!("{} · {}", hook.id, hook.phase().label()));
        let summary = crate::ui::escape::escaped_text(&hook.summary());
        if let Some(host) = &hook.host {
            let host = crate::ui::escape::escaped_text(&host.label());
            let fixed = crate::ui::width(&head)
                .saturating_add(crate::ui::width(&summary))
                .saturating_add(6);
            let room = cells.saturating_sub(fixed);
            if room >= 1 {
                return format!("{head} · {} · {summary}", crate::ui::ellipsize(&host, room));
            }
            // No room for the host even cut: it gives way whole, below.
        }
        if crate::ui::width(&head)
            .saturating_add(3)
            .saturating_add(crate::ui::width(&summary))
            <= cells
        {
            return format!("{head} · {summary}");
        }
        let head_room = cells.saturating_sub(crate::ui::width(&summary).saturating_add(3));
        if head_room == 0 {
            // The name alone fills the row: it is what stays.
            return crate::ui::ellipsize(&summary, cells);
        }
        return format!("{} · {summary}", crate::ui::ellipsize(&head, head_room));
    }
    let mut head = format!("{} · {}", hook.id, hook.phase().label());
    if let Some(host) = &hook.host {
        head.push_str(" · ");
        head.push_str(&host.label());
    }
    let head = crate::ui::escape::escaped_text(&head);
    let summary = crate::ui::escape::escaped_text(&hook.summary());
    let room = cells.saturating_sub(crate::ui::width(&head).saturating_add(3));
    // Too little room for even a cut summary: the whole label is cut.
    if room < 4 {
        return crate::ui::ellipsize(&format!("{head} · {summary}"), cells);
    }
    format!("{head} · {}", crate::ui::ellipsize(&summary, room))
}

/// Most rows the reason of one broken file takes (the last one is cut).
const REASON_ROWS: usize = 8;

/// `why` over indented header rows of the menu's width, whole (QA-2451),
/// each problem of a file (`line 3, …; line 9, …`) starting a row, at most
/// [`REASON_ROWS`] rows (the last cut with `…` past that).
fn reason_rows(why: &str) -> Vec<Entry> {
    let why = crate::ui::escape::escaped_text(why);
    let mut rows: Vec<String> = Vec::new();
    for part in why.split("; line ").enumerate().map(|(i, p)| {
        if i == 0 {
            p.to_owned()
        } else {
            format!("line {p}")
        }
    }) {
        rows.extend(crate::ui::word_wrap(&part, HEADER_CELLS - 2));
    }
    if rows.len() > REASON_ROWS {
        rows.truncate(REASON_ROWS);
        if let Some(last) = rows.last_mut() {
            *last = crate::ui::ellipsize(&format!("{last} …"), HEADER_CELLS - 2);
        }
    }
    rows.into_iter()
        .map(|r| Entry::Header(format!("  {r}")))
        .collect()
}

/// `! project hooks.toml (<dir>) did not load` on one row: the folder is
/// shortened from the left with `…` when it does not fit (UX review, P0.5),
/// left out when even that has no room or no folder is known.
fn broken_head(origin: HookOrigin, dir: Option<&str>) -> String {
    let bare = format!("! {} hooks.toml did not load", origin.label());
    let Some(dir) = dir else {
        return bare;
    };
    let dir = crate::ui::escape::escaped_text(dir);
    let fixed = crate::ui::width(&bare).saturating_add(3);
    let room = HEADER_CELLS.saturating_sub(fixed);
    if room < 4 {
        return bare;
    }
    format!(
        "! {} hooks.toml ({}) did not load",
        origin.label(),
        crate::ui::ellipsize_left(&dir, room)
    )
}

/// The rows naming a file that did not load: which file, that none of its
/// hooks run until it is fixed, then why, whole, line number first
/// (QA-2451).
fn broken_rows(origin: HookOrigin, dir: Option<&str>, why: &str) -> Vec<Entry> {
    let why = vars_reason(why);
    let why = why.strip_prefix("TOML parse error at ").unwrap_or(&why);
    let mut rows = vec![
        Entry::Header(broken_head(origin, dir)),
        Entry::Header("  none of its hooks run until it is fixed".to_owned()),
        Entry::Header("  then Reload hooks".to_owned()),
    ];
    rows.extend(reason_rows(why));
    rows
}

/// The muted `flags N` chip for `n` unseen hook flags (none for 0).
pub(crate) fn flags_chip(n: u64) -> Option<String> {
    (n > 0).then(|| format!("flags {n}"))
}

/// `N flags not shown`: flags that never reached the UI (QA-2446).
pub(crate) fn flags_not_shown(n: u64) -> String {
    if n == 1 {
        "1 flag not shown".to_owned()
    } else {
        format!("{n} flags not shown")
    }
}

/// The Hooks menu over `set`, with the files that did not load (`broken`)
/// named first; `flags` unseen hook flags make a `flags N` chip beside the
/// title, and `dropped` flags that never reached the UI a header row.
#[cfg(test)]
pub(crate) fn hooks_menu(
    set: &HookSet,
    broken: &[(HookOrigin, String)],
    flags: u64,
    dropped: u64,
) -> Menu {
    hooks_menu_with(set, broken, &[], flags, dropped, 0)
}

/// A script hook's fault state under its row (P0.5): `! 1 fault · why`
/// (cut to fit) before it stops; once its faults stopped it for the
/// session, [`STOPPED_ROW`] and the last reason on a row of its own. None
/// without a fault.
fn fault_rows(hook: &hexe_core::hooks::Hook) -> Vec<Entry> {
    let HookAction::Script { script } = &hook.action else {
        return Vec::new();
    };
    let n = script.faults();
    if n == 0 {
        return Vec::new();
    }
    let why = script.last_fault().unwrap_or_default();
    if script.stopped() {
        return vec![
            Entry::Header(fit(STOPPED_ROW, HEADER_DRAWN)),
            Entry::Header(fit(&format!("      {why}"), HEADER_CELLS)),
        ];
    }
    let head = if n == 1 {
        "1 fault".to_owned()
    } else {
        format!("{n} faults")
    };
    vec![Entry::Header(fit(
        &format!("    ! {head} · {why}"),
        HEADER_CELLS,
    ))]
}

/// `N exchanges skipped this session · script hooks were busy`:
/// exchanges the script hooks' queue had no room for.
pub(crate) fn not_scripted(n: u64) -> String {
    if n == 1 {
        "1 exchange skipped this session · script hooks were busy".to_owned()
    } else {
        format!("{n} exchanges skipped this session · script hooks were busy")
    }
}

/// The muted row under [`not_scripted`]: what the skip means.
const NOT_SCRIPTED_WHY: &str = "no script saw them, so flags may be missing";

/// [`hooks_menu`], with `busy` exchanges the script hooks (P0.5) never
/// saw named in a header row and each broken file's folder (`dirs`) named.
pub(crate) fn hooks_menu_with(
    set: &HookSet,
    broken: &[(HookOrigin, String)],
    dirs: &[(HookOrigin, String)],
    flags: u64,
    dropped: u64,
    busy: u64,
) -> Menu {
    let mut entries: Vec<Entry> = Vec::new();
    if dropped > 0 {
        entries.push(Entry::Header(flags_not_shown(dropped)));
    }
    if busy > 0 {
        // Whole: the line is wider than the menu, so it breaks at its `·`.
        let line = not_scripted(busy);
        match line.split_once(" · ") {
            Some((count, why)) => {
                entries.push(Entry::Header(fit(&format!("{count} ·"), HEADER_DRAWN)));
                entries.push(Entry::Header(fit(&format!("  {why}"), HEADER_DRAWN)));
            }
            None => entries.push(Entry::Header(fit(&line, HEADER_DRAWN))),
        }
        entries.push(Entry::Header(NOT_SCRIPTED_WHY.to_owned()));
    }
    for (origin, why) in broken {
        let dir = dirs
            .iter()
            .find(|(o, _)| o == origin)
            .map(|(_, d)| d.as_str());
        entries.extend(broken_rows(*origin, dir, why));
    }
    for origin in [HookOrigin::Global, HookOrigin::Project] {
        let mut rows = set.iter().filter(|(o, _)| *o == origin).peekable();
        if rows.peek().is_none() {
            continue;
        }
        entries.push(Entry::Header(format!(
            "{} · runs in this order",
            origin.label()
        )));
        for (_, hook) in rows {
            let item = Item::new(Action::HookToggle {
                origin,
                id: hook.id.clone(),
            })
            .checked(hook.enabled);
            // An off hook says so in words, not only by a missing tick; so
            // does a script hook its faults stopped (P0.5).
            let stopped = matches!(&hook.action, HookAction::Script { script } if script.stopped());
            let item = if !hook.enabled {
                item.label(row_label(hook, OFF_CELLS)).note("off")
            } else if stopped {
                item.label(row_label(hook, STOPPED_CELLS)).note("stopped")
            } else {
                item.label(row_label(hook, ROW_CELLS))
            };
            entries.push(Entry::Item(item));
            entries.extend(fault_rows(hook));
        }
    }
    if set.is_empty() && broken.is_empty() {
        entries.push(Entry::Header(
            "No hooks yet. Create hooks.toml in the project".to_owned(),
        ));
        entries.push(Entry::Header(
            "folder or next to config.toml · docs/CONFIG.md".to_owned(),
        ));
    }
    entries.push(Entry::Separator);
    entries.push(Entry::Item(Item::new(Action::HooksReload)));
    let mut menu = Menu::new(entries);
    menu.title = Some("Hooks".to_owned());
    menu.title_note = flags_chip(flags);
    menu
}

/// `Hook <id> on`, the id cut so the toast fits its 48 cells.
pub(crate) fn toggled_toast(id: &str, on: bool, persists: bool) -> String {
    let state = if on { "on" } else { "off" };
    let tail = if persists {
        String::new()
    } else {
        " · this session only".to_owned()
    };
    let fixed = crate::ui::width(&format!("Hook  {state}{tail}"));
    let id = fit(id, TOAST_CELLS.saturating_sub(fixed));
    format!("Hook {id} {state}{tail}")
}

impl AppState {
    /// `Hooks…`: opens the Hooks menu (the first hook row highlighted).
    pub(crate) fn show_hooks(&mut self) {
        self.open_hooks_menu(None);
    }

    /// Opens the Hooks menu, highlighting the row of `select` when it is
    /// still there (else the first row).
    fn open_hooks_menu(&mut self, select: Option<&Action>) {
        let Some(engine) = self.engine.as_ref() else {
            self.toast("The engine is still starting", ToastLevel::Info);
            return;
        };
        let broken = engine.hooks_not_loaded();
        let dirs: Vec<(HookOrigin, String)> = broken
            .iter()
            .filter_map(|(o, _)| {
                let path = engine.hooks_path(*o)?;
                let dir = path.parent()?.display().to_string();
                Some((*o, dir))
            })
            .collect();
        let mut menu = hooks_menu_with(
            &engine.hooks(),
            &broken,
            &dirs,
            self.hook_flags_unseen,
            self.hook_flags_dropped,
            engine.hooks_scripts_dropped(),
        );
        menu.chain = self.tool_chain();
        if !select.is_some_and(|a| menu.select_action(a)) {
            menu.select_first();
        }
        self.overlay = Some(Overlay::Menu(menu));
        self.dirty = true;
    }

    /// A Hooks menu row: turns that hook on or off, toasts the new state
    /// and opens the menu again on the same row.
    pub(crate) fn hook_toggle(&mut self, origin: HookOrigin, id: &str) {
        let Some(engine) = self.engine.as_ref() else {
            self.toast("The engine is still starting", ToastLevel::Info);
            return;
        };
        let row = Action::HookToggle {
            origin,
            id: id.to_owned(),
        };
        let Some(on) = engine.hooks().get(origin, id).map(|h| !h.enabled) else {
            self.toast(
                fit(&format!("Hook {id} is gone · Reload hooks"), TOAST_CELLS),
                ToastLevel::Info,
            );
            self.open_hooks_menu(None);
            return;
        };
        let persists = engine.hooks_persist(origin);
        match engine.hook_set_enabled(origin, id, on) {
            Ok(()) => self.toast(toggled_toast(id, on, persists), ToastLevel::Info),
            Err(e) => self.toast(
                fit(&format!("Hook not changed · {e}"), TOAST_CELLS),
                ToastLevel::Warn,
            ),
        }
        self.open_hooks_menu(Some(&row));
    }

    /// `Reload hooks`: re-reads both files; the menu opens again with what
    /// they hold once the reload has landed ([`AppState::hooks_changed`]).
    pub(crate) fn hooks_reload(&mut self) {
        if let Some(engine) = self.engine.as_ref() {
            self.hooks_reopen = Some(engine.hooks_reloads());
            engine.hooks_reload();
            self.toast("Reloading hooks…", ToastLevel::Info);
        }
    }

    /// [`EngineNotice::HooksChanged`](crate::engine::EngineNotice): when it
    /// is the notice of the reload the menu asked for, the menu opens again
    /// (never over another window) and the toast names a file that did not
    /// load.
    pub(crate) fn hooks_changed(&mut self) {
        // MR: the `M&R n` chip counts the proxy rules that are on.
        self.rules_chip_follow();
        let (Some(asked), Some(engine)) = (self.hooks_reopen, self.engine.as_ref()) else {
            return;
        };
        if engine.hooks_reloads() <= asked {
            return; // a toggle's notice
        }
        self.hooks_reopen = None;
        let broken = engine.hooks_not_loaded().into_iter().next();
        if self.overlay.is_none() {
            self.open_hooks_menu(None);
            match broken {
                Some((origin, why)) => {
                    let why = vars_reason(&why);
                    let why = why.strip_prefix("TOML parse error at ").unwrap_or(&why);
                    self.toast(
                        fit(
                            &format!("{} hooks.toml failed · {why}", origin.label()),
                            TOAST_CELLS,
                        ),
                        ToastLevel::Warn,
                    );
                }
                None => self.toast("Hooks reloaded", ToastLevel::Info),
            }
        }
    }

    /// A post-receive hook's flag (P0.3): counted as unseen until the
    /// Extensions activity log is shown (the `flags N` chip outlives any
    /// toast), and a short toast naming the hook and the row unless another
    /// toast is showing (a flood of flags never hides an error); the
    /// activity log keeps every one.
    pub(crate) fn hook_flagged(&mut self, activity: &crate::engine::plugins::PluginActivity) {
        let (Some(hook), Some(row)) = (&activity.hook, activity.row) else {
            return;
        };
        // P0.5: a script hook's fault or capped output is a note, not a
        // flag: a warning toast unless one is showing (the activity log
        // and the Hooks menu keep it). The note that a hook stopped is
        // always announced: it replaces any toast short of an error (UX
        // review), so an earlier fault's toast cannot swallow it.
        if activity.findings.is_empty() && !activity.notes.is_empty() {
            let Some(note) = activity.notes.first() else {
                return;
            };
            let stop = note.starts_with(crate::engine::user_hooks::STOPPED_NOTE);
            let room = match &self.toast {
                None => true,
                Some(t) => stop && t.level < ToastLevel::Error,
            };
            if room {
                self.toast(
                    fit(&format!("Hook {hook} · {note}"), TOAST_CELLS),
                    ToastLevel::Warn,
                );
            }
            return;
        }
        if self.active != crate::tools::ToolId::Extensions.tab() {
            self.hook_flags_unseen = self.hook_flags_unseen.saturating_add(1);
            self.dirty = true;
        }
        if self.toast.is_some() {
            return;
        }
        let title = activity
            .findings
            .first()
            .map(|f| f.title.as_str())
            .unwrap_or_default();
        self.toast(
            fit(&format!("Hook {hook} · #{} · {title}", row.0), TOAST_CELLS),
            ToastLevel::Info,
        );
    }
}

#[cfg(test)]
#[path = "tests.rs"]
mod tests;
