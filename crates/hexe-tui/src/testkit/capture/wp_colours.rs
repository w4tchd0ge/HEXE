//! "Your colours" captures (`docs/ux/onboarding.md` §7): the first-start
//! card previewing (a) graphite-light with its default plum accent, (b)
//! nightshade with berry, (c) a custom accent adjusted for graphite, at
//! the standard sizes. The card is opened as at the first start and driven
//! through its own controls, so the app behind it is the live preview.

use super::{sc, Scenario};
use crate::action::Action;
use crate::app::Overlay;
use crate::onboarding::colours::{ColCmd, ColoursChoice};
use crate::testkit::App;
use crate::theme::accent::AccentChoice;
use crate::theme::{ColorSetting, Depth, ThemeChoice};

/// The card as the first start opens it, in truecolor.
fn open(app: &mut App) {
    app.state.theme_inputs.color = ColorSetting::Fixed(Depth::TrueColor);
    app.state.theme_inputs.background = None;
    app.state.rebuild_theme();
    app.state.overlay = Some(Overlay::Colours(ColoursChoice::new(
        ThemeChoice::Auto,
        AccentChoice::Default,
        true,
    )));
    app.state.dirty = true;
    app.settle();
}

fn light_plum(app: &mut App) {
    open(app);
    app.act(Action::Colours(ColCmd::Palette(2)));
}

fn nightshade_berry(app: &mut App) {
    open(app);
    app.act(Action::Colours(ColCmd::Palette(3)));
    app.act(Action::Colours(ColCmd::Accent(3)));
}

fn custom(app: &mut App) {
    open(app);
    app.act(Action::Colours(ColCmd::Palette(1)));
    app.act(Action::Colours(ColCmd::Accent(7)));
    app.type_text("#3355cc");
}

/// Every "Your colours" scenario.
pub fn scenarios() -> Vec<Scenario> {
    let inv = "Your colours";
    vec![
        sc("colours", "graphite-light-plum", inv, light_plum),
        sc("colours", "nightshade-berry", inv, nightshade_berry),
        sc("colours", "custom-accent", inv, custom),
    ]
}
