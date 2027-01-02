//! The bench: Recast (empty, a request, after a cast, groups, Cast
//! Settings, insertion points), Ritual, Transmuter, Scry.

use hexe_core::compare::Mode;
use hexe_core::http::HttpMessage;
use hexe_core::net::{Scheme, Target};

use super::{sc, skip, Scenario, Skipped};
use crate::action::{Action, MethodPick, RitualCmd};
use crate::testkit::App;
use crate::tools::cast_settings::actions::CastSettingsCmd;
use crate::tools::insertion::actions::InsertionCmd;
use crate::tools::recast::group_actions::GroupCmd;
use crate::tools::ritual::actions::RitualView;
use crate::tools::scry::actions::ScryCmd;
use crate::tools::transmuter::actions::TransmuterCmd;
use crate::tools::transmuter::recipe::cmd::{Click, RecipeCmd, StepPart};
use crate::tools::{AppRequest, CompareSource, ToolId};

/// The shop's cart request.
pub const CART: &str = "POST /api/v1/cart HTTP/1.1\r\nHost: 127.0.0.1:9000\r\nUser-Agent: Mozilla/5.0 (X11; Linux x86_64) Firefox/131.0\r\nAccept: */*\r\nCookie: sid=c0ffee1234\r\nContent-Type: application/json\r\nContent-Length: 45\r\n\r\n{\"sku\":\"A-1001\",\"qty\":3,\"coupon\":\"WELCOME10\"}";

/// The shop on loopback.
pub fn shop() -> Target {
    Target::new(Scheme::Http, "127.0.0.1", 9000)
}

fn recast_empty(app: &mut App) {
    app.act(Action::SwitchToRecast);
}

/// Recast with the cart request in a fresh tab.
pub fn recast_request(app: &mut App) {
    app.request(AppRequest::SendToRecast {
        request: HttpMessage::request(CART.as_bytes().to_vec()),
        target: shop(),
    });
    app.act(Action::SwitchToRecast);
    quiet(app);
}

/// Lets the "Sent to …" toast of a setup's send expire.
pub fn quiet(app: &mut App) {
    app.tick(10_000);
}

fn recast_response(app: &mut App) {
    app.install(Box::new(crate::tools::recast::tests::tab_with_response()));
    app.act(Action::SwitchToRecast);
}

fn recast_attempts(app: &mut App) {
    app.install(Box::new(crate::tools::recast::tests::tabs_for_scry()));
    app.act(Action::SwitchToRecast);
    app.act(Action::RecastTabPrev);
}

fn recast_group(app: &mut App) {
    recast_request(app);
    app.act(Action::RecastGroup(GroupCmd::Dialog));
}

/// The rename tab dialog: a modal with a one-line Name field.
fn recast_rename(app: &mut App) {
    recast_request(app);
    app.act(Action::RecastRenameTab);
}

/// The custom method dialog: a modal with a one-line Method field.
fn recast_method(app: &mut App) {
    recast_request(app);
    app.act(Action::RecastSetMethod(MethodPick::Custom));
}

fn recast_cast_settings(app: &mut App) {
    recast_response(app);
    app.act(Action::CastSettings(CastSettingsCmd::Toggle));
}

fn recast_cast_settings_options(app: &mut App) {
    recast_response(app);
    app.act(Action::CastSettings(CastSettingsCmd::Toggle));
    app.act(Action::CastSettings(CastSettingsCmd::ViewOptions));
}

fn recast_menu(app: &mut App) {
    recast_request(app);
    app.act(Action::ContextMenu);
}

fn recast_target_edit(app: &mut App) {
    recast_request(app);
    app.act(Action::RecastEditTarget);
}

fn insertion(app: &mut App) {
    recast_request(app);
    app.act(Action::Insertion(InsertionCmd::Toggle));
    app.act(Action::Insertion(InsertionCmd::Next));
    app.act(Action::Insertion(InsertionCmd::Next));
}

fn insertion_checks(app: &mut App) {
    insertion(app);
    app.act(Action::Insertion(InsertionCmd::Open));
}

fn ritual_empty(app: &mut App) {
    app.act(Action::SelectTab(ToolId::Ritual.tab()));
}

fn ritual_positions(app: &mut App) {
    let start = CART.find("A-1001").unwrap_or(0);
    let coupon = CART.find("WELCOME10").unwrap_or(0);
    app.request(AppRequest::SendToRitual {
        request: HttpMessage::request(CART.as_bytes().to_vec()),
        target: shop(),
        positions: vec![start..start + 6, coupon..coupon + 9],
    });
    app.act(Action::SelectTab(ToolId::Ritual.tab()));
    quiet(app);
}

fn ritual_payloads(app: &mut App) {
    ritual_positions(app);
    app.act(Action::Ritual(RitualCmd::Show(RitualView::Payloads)));
}

fn ritual_options(app: &mut App) {
    ritual_positions(app);
    app.act(Action::Ritual(RitualCmd::Show(RitualView::Options)));
}

fn ritual_results(app: &mut App) {
    app.install(Box::new(
        crate::tools::ritual::tests::results_with_response(),
    ));
    app.act(Action::SelectTab(ToolId::Ritual.tab()));
}

fn transmuter_empty(app: &mut App) {
    app.act(Action::SelectTab(ToolId::Transmuter.tab()));
}

const JWT: &[u8] = b"eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9.eyJzdWIiOiJhbGljZSIsInJvbGUiOiJ1c2VyIiwiaWF0IjoxNzk1MDA5MjAwfQ.c2lnbmF0dXJlLW5vdC1yZWFs";

fn transmuter_input(app: &mut App) {
    app.request(AppRequest::SendToTransmuter {
        bytes: b"WELCOME10%3D%3D%20%26%20admin%3Dtrue".to_vec(),
        from_transmuter: false,
    });
    app.act(Action::SelectTab(ToolId::Transmuter.tab()));
    quiet(app);
}

fn transmuter_chain(app: &mut App) {
    app.request(AppRequest::SendToTransmuter {
        bytes: JWT.to_vec(),
        from_transmuter: false,
    });
    app.act(Action::SelectTab(ToolId::Transmuter.tab()));
    quiet(app);
    app.act(Action::Transmuter(TransmuterCmd::SmartDecode));
}

/// The recipe view with a cookie that is still URL-encoded: step 1 fails,
/// step 2 has not run.
fn transmuter_recipe(app: &mut App) {
    app.act(Action::SelectTab(ToolId::Transmuter.tab()));
    app.act(Action::Transmuter(TransmuterCmd::ShowRecipe));
    app.request(AppRequest::SendToTransmuter {
        bytes: b"eyJ1c2VyIjoiZGVtbyIsInJvbGUiOiJhZG1pbiJ9Cg%3D%3D".to_vec(),
        from_transmuter: false,
    });
    for op in ["base64-decode", "hex-decode"] {
        app.act(recipe(RecipeCmd::Add(op)));
    }
    quiet(app);
}

/// The same mended: every step shows what it made.
fn transmuter_recipe_ready(app: &mut App) {
    transmuter_recipe(app);
    app.act(recipe(RecipeCmd::DeleteStep));
    app.act(recipe(RecipeCmd::Add("url-decode")));
    app.act(recipe(RecipeCmd::MoveUp));
    app.act(recipe(RecipeCmd::Click(Click::Step {
        step: 1,
        part: StepPart::Grip,
    })));
    app.act(recipe(RecipeCmd::Add("json-beautify")));
    quiet(app);
}

fn transmuter_recipe_empty(app: &mut App) {
    app.act(Action::SelectTab(ToolId::Transmuter.tab()));
    app.act(Action::Transmuter(TransmuterCmd::ShowRecipe));
}

fn recipe(c: RecipeCmd) -> Action {
    Action::Transmuter(TransmuterCmd::Recipe(c))
}

fn send_compare(app: &mut App, text: &str, label: &str) {
    app.request(AppRequest::SendToScry(CompareSource {
        bytes: HttpMessage::response(text.as_bytes().to_vec()),
        label: label.into(),
        origin: None,
        pasted: false,
    }));
}

fn replay_empty(app: &mut App) {
    app.act(Action::SelectTab(ToolId::Replay.tab()));
}

fn replay_answers(app: &mut App) {
    app.install(Box::new(crate::tools::replay::tests::answered()));
    replay_empty(app);
}

fn replay_form(app: &mut App) {
    app.install(Box::new(crate::tools::replay::tests::with_form()));
    replay_empty(app);
}

fn scry_empty(app: &mut App) {
    app.act(Action::SelectTab(ToolId::Scry.tab()));
}

fn scry_two(app: &mut App) {
    send_compare(
        app,
        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\n\r\n{\"id\":42,\"name\":\"Alice\",\"role\":\"user\"}",
        "Proxy #7 · response",
    );
    send_compare(
        app,
        "HTTP/1.1 403 Forbidden\r\nContent-Type: application/json\r\n\r\n{\"error\":\"forbidden\"}",
        "Proxy #8 · response",
    );
    app.act(Action::SelectTab(ToolId::Scry.tab()));
    quiet(app);
    app.act(Action::Scry(ScryCmd::Compare(Mode::Words)));
}

pub fn scenarios() -> Vec<Scenario> {
    vec![
        sc("recast", "empty", "recast", recast_empty),
        sc(
            "recast",
            "request",
            "recast, recast-action-bar",
            recast_request,
        ),
        sc("recast", "response", "recast", recast_response),
        sc(
            "recast",
            "attempts",
            "recast-attempts, recast-tabs",
            recast_attempts,
        ),
        sc("recast", "group-dialog", "dlg-recast-group", recast_group),
        sc(
            "recast",
            "rename-dialog",
            "dlg-recast-rename",
            recast_rename,
        ),
        sc(
            "recast",
            "method-dialog",
            "dlg-recast-method",
            recast_method,
        ),
        sc(
            "recast",
            "cast-settings",
            "cast-settings",
            recast_cast_settings,
        ),
        sc(
            "recast",
            "cast-settings-options",
            "cast-settings",
            recast_cast_settings_options,
        ),
        sc("recast", "menu", "recast-menu", recast_menu),
        sc("recast", "target-edit", "recast-target", recast_target_edit),
        sc("insertion", "reveal", "mode-insertion", insertion),
        sc(
            "insertion",
            "checks-menu",
            "menu-insertion-checks",
            insertion_checks,
        ),
        sc("ritual", "empty", "ritual-positions", ritual_empty),
        sc(
            "ritual",
            "positions",
            "ritual-positions, ritual-view-strip",
            ritual_positions,
        ),
        sc("ritual", "payloads", "ritual-payloads", ritual_payloads),
        sc("ritual", "options", "ritual-options", ritual_options),
        sc("ritual", "results", "ritual-results", ritual_results),
        sc("transmuter", "empty", "transmuter", transmuter_empty),
        sc("transmuter", "input", "transmuter", transmuter_input),
        sc("transmuter", "smart-decode", "transmuter", transmuter_chain),
        sc(
            "transmuter",
            "recipe-empty",
            "transmuter-recipe",
            transmuter_recipe_empty,
        ),
        sc(
            "transmuter",
            "recipe-broken",
            "transmuter-recipe",
            transmuter_recipe,
        ),
        sc(
            "transmuter",
            "recipe",
            "transmuter-recipe",
            transmuter_recipe_ready,
        ),
        sc("scry", "empty", "scry", scry_empty),
        sc("scry", "two-items", "scry", scry_two),
        sc("replay", "empty", "replay", replay_empty),
        sc("replay", "answers", "replay", replay_answers),
        sc("replay", "new-identity", "replay", replay_form),
    ]
}

pub fn skipped() -> Vec<Skipped> {
    vec![skip(
        "recast",
        "failed-send",
        "recast",
        "a failed cast needs the tab's private send state (Recast tests' fail()) or a live engine; Traffic › failed-row shows a failed exchange",
    )]
}
