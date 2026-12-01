//! Overlays over the Traffic lens: the quick menus, the palette, help,
//! context and pivot menus, toasts, confirm dialogs, the go-to-id prompt
//! and the lens and project menus.

use super::shell::traffic;
use super::{sc, skip, Scenario, Skipped};
use crate::action::Action;
use crate::shell::quick_menu::ShellCmd;
use crate::testkit::App;
use crate::toast::ToastLevel;
use crate::tools::proxy::actions::HistoryAction;
use crate::tools::AppRequest;

fn space(app: &mut App) {
    traffic(app);
    app.act(Action::Shell(ShellCmd::SpaceMenu));
}

fn go(app: &mut App) {
    traffic(app);
    app.act(Action::Shell(ShellCmd::GoMenu));
}

fn mode(app: &mut App) {
    traffic(app);
    app.act(Action::Shell(ShellCmd::ModeMenu));
}

fn mark_rows(app: &mut App) {
    traffic(app);
    app.act(Action::Shell(ShellCmd::MarkRows));
    app.act(Action::Shell(ShellCmd::MarkToggle));
    app.act(Action::ScrollDown);
    app.act(Action::ScrollDown);
    app.act(Action::Shell(ShellCmd::MarkToggle));
}

fn resize_mode(app: &mut App) {
    traffic(app);
    app.act(Action::Shell(ShellCmd::ResizePanes));
}

fn palette(app: &mut App) {
    traffic(app);
    app.act(Action::CommandPalette);
}

fn palette_query(app: &mut App) {
    traffic(app);
    app.act(Action::CommandPalette);
    app.type_text("send to rec");
}

fn palette_nomatch(app: &mut App) {
    traffic(app);
    app.act(Action::CommandPalette);
    app.type_text("zzqxv");
}

fn help(app: &mut App) {
    traffic(app);
    app.act(Action::Help);
}

fn help_filter(app: &mut App) {
    traffic(app);
    app.act(Action::Help);
    app.type_text("filter");
}

fn row_menu(app: &mut App) {
    traffic(app);
    app.act(Action::ContextMenu);
}

fn lens_menu(app: &mut App) {
    traffic(app);
    app.act(Action::LensMenu);
}

fn toast(level: ToastLevel, text: &str, app: &mut App) {
    traffic(app);
    app.request(AppRequest::Toast(text.into(), level));
}

fn toast_info(app: &mut App) {
    toast(ToastLevel::Success, "Copied URL", app);
}

fn toast_error(app: &mut App) {
    toast(
        ToastLevel::Error,
        "Could not save the project: disk full (os error 28)",
        app,
    );
}

fn confirm_delete(app: &mut App) {
    traffic(app);
    app.act(Action::History(HistoryAction::Delete));
}

fn quit(app: &mut App) {
    traffic(app);
    app.act(Action::Quit);
}

fn go_to_id(app: &mut App) {
    traffic(app);
    app.act(Action::Shell(ShellCmd::GoToId));
    app.type_text("17");
}

fn copy_as(app: &mut App) {
    traffic(app);
    app.act(Action::Shell(ShellCmd::CopyAs));
}

fn project_menu(app: &mut App) {
    traffic(app);
    app.act(Action::ProjectOpen);
}

fn project_new(app: &mut App) {
    traffic(app);
    app.act(Action::ProjectNew);
}

pub fn scenarios() -> Vec<Scenario> {
    vec![
        sc("overlay", "space-menu", "ovl-space-menu", space),
        sc("overlay", "go-menu", "ovl-go-menu", go),
        sc("overlay", "mode-menu", "ovl-mode-menu", mode),
        sc(
            "mode",
            "mark-rows",
            "mode-mark-rows, shell-mode-bar",
            mark_rows,
        ),
        sc(
            "mode",
            "resize-panes",
            "mode-resize, shell-mode-bar",
            resize_mode,
        ),
        sc("overlay", "palette-empty", "ovl-palette", palette),
        sc("overlay", "palette-query", "ovl-palette", palette_query),
        sc("overlay", "palette-nomatch", "ovl-palette", palette_nomatch),
        sc("overlay", "help", "ovl-help", help),
        sc("overlay", "help-filtered", "ovl-help", help_filter),
        sc(
            "overlay",
            "row-menu",
            "traffic-row-menu, ovl-context-menu",
            row_menu,
        ),
        sc("overlay", "lens-menu", "menu-lens", lens_menu),
        sc("overlay", "copy-as", "menu-copy-as", copy_as),
        sc("overlay", "go-to-id", "ovl-prompt-line", go_to_id),
        sc("toast", "success", "shell-toast", toast_info),
        sc("toast", "error", "shell-toast", toast_error),
        sc(
            "dialog",
            "history-delete",
            "dlg-history-delete, dlg-widget",
            confirm_delete,
        ),
        sc("dialog", "quit", "dlg-quit", quit),
        sc("overlay", "projects-open", "ovl-projects", project_menu),
        sc("overlay", "projects-new", "ovl-projects", project_new),
    ]
}

pub fn skipped() -> Vec<Skipped> {
    vec![skip(
        "overlay",
        "pivot-menu",
        "menu-pivot",
        "pivots are the engine graph's reply; without an engine the row menu has no pivot section (overlay__row-menu)",
    )]
}
