//! "Your setup" captures (FIRSTRUN, `docs/ux/first-run.md`): the card as
//! the first start opens it, with a scanner row focused (its sentence,
//! then its checks) and with the eye-candy preview, at the standard
//! sizes. The check list is the shipped one, as the engine's catalogue
//! lists it.

use super::{sc, Scenario};
use crate::action::Action;
use crate::app::Overlay;
use crate::setup::{Row, SetupCmd};
use crate::testkit::App;
use crate::theme::{ColorSetting, Depth};

/// The card as the first start opens it, in truecolor.
fn open(app: &mut App) {
    app.state.theme_inputs.color = ColorSetting::Fixed(Depth::TrueColor);
    app.state.theme_inputs.background = None;
    app.state.rebuild_theme();
    app.state.open_setup(true);
    if let Some(Overlay::Setup(card)) = &mut app.state.overlay {
        card.values.active = false;
        card.opened = card.values;
        card.facts.catalog = Some(crate::ui::setup::builtin_catalog_for_capture());
    }
    app.state.dirty = true;
    app.settle();
}

fn first_start(app: &mut App) {
    open(app);
}

fn active(app: &mut App) {
    open(app);
    app.act(Action::Setup(SetupCmd::Row(Row::Active)));
}

fn eye_candy(app: &mut App) {
    open(app);
    app.act(Action::Setup(SetupCmd::Row(Row::EyeCandy)));
}

/// Every "Your setup" scenario.
pub fn scenarios() -> Vec<Scenario> {
    let inv = "ovl-setup";
    vec![
        sc("setup", "first-start", inv, first_start),
        sc("setup", "active-checks", inv, active),
        sc("setup", "eye-candy", inv, eye_candy),
    ]
}
