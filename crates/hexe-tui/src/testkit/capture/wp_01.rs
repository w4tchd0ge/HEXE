//! WP-01 captures: six existing views at 120×40 in every new palette
//! (`graphite-light`, `nightshade`, `high-contrast`, `high-contrast-light`) and at colour
//! depth 16 on a dark and a light background and `none`. Each reuses the
//! existing scenario's setup, then rebuilds the theme the way
//! `[ui] theme` / `[ui] color` would. File stems are
//! `<view>__<state>-<look>__120x40`.

use super::{sc_at, Scenario};
use crate::testkit::App;
use crate::theme::{ColorSetting, Depth, PaletteId, ThemeChoice};

/// The one size the palette captures are drawn at.
const AT: &[(u16, u16)] = &[(120, 40)];

/// Runs the setup of the existing scenario `view__state`.
fn base(app: &mut App, view: &str, state: &str) {
    let found = super::scenarios()
        .into_iter()
        .find(|s| s.view == view && s.state == state);
    match found {
        Some(s) => (s.setup)(app),
        None => panic!("no scenario {view}__{state}"),
    }
}

/// `view__state` in `palette` at `depth`.
fn themed(app: &mut App, view: &str, state: &str, palette: PaletteId, depth: Depth) {
    base(app, view, state);
    app.state.theme_inputs.choice = ThemeChoice::Palette(palette);
    app.state.theme_inputs.color = ColorSetting::Fixed(depth);
    app.state.theme_inputs.background = None;
    app.state.rebuild_theme();
    app.state.dirty = true;
}

/// One module per view: a setup per look and the scenario list.
macro_rules! looks {
    ($($m:ident => $view:literal, $state:literal;)*) => {
        $(
            mod $m {
                use super::*;

                pub fn light(app: &mut App) {
                    themed(app, $view, $state, PaletteId::GraphiteLight, Depth::TrueColor);
                }
                pub fn nightshade(app: &mut App) {
                    themed(app, $view, $state, PaletteId::Nightshade, Depth::TrueColor);
                }
                pub fn hc(app: &mut App) {
                    themed(app, $view, $state, PaletteId::HighContrast, Depth::TrueColor);
                }
                pub fn hc_light(app: &mut App) {
                    themed(app, $view, $state, PaletteId::HighContrastLight, Depth::TrueColor);
                }
                pub fn c16(app: &mut App) {
                    themed(app, $view, $state, PaletteId::Graphite, Depth::C16);
                }
                pub fn c16_light(app: &mut App) {
                    themed(app, $view, $state, PaletteId::GraphiteLight, Depth::C16);
                }
                pub fn none(app: &mut App) {
                    themed(app, $view, $state, PaletteId::Graphite, Depth::None);
                }

                pub fn list() -> Vec<Scenario> {
                    let inv = "wp-01 palette";
                    vec![
                        sc_at($view, concat!($state, "-light"), inv, light, AT),
                        sc_at($view, concat!($state, "-nightshade"), inv, nightshade, AT),
                        sc_at($view, concat!($state, "-hc"), inv, hc, AT),
                        sc_at($view, concat!($state, "-hc-light"), inv, hc_light, AT),
                        sc_at($view, concat!($state, "-c16"), inv, c16, AT),
                        sc_at($view, concat!($state, "-c16-light"), inv, c16_light, AT),
                        sc_at($view, concat!($state, "-none"), inv, none, AT),
                    ]
                }
            }
        )*

        /// Every WP-01 scenario.
        pub fn scenarios() -> Vec<Scenario> {
            let mut v = Vec::new();
            $( v.extend($m::list()); )*
            v
        }
    };
}

looks! {
    traffic => "traffic", "populated";
    space_menu => "overlay", "space-menu";
    quit => "dialog", "quit";
    insertion => "insertion", "reveal";
    findings => "findings", "list";
    map => "map", "surface";
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every look renders with the theme it names (the setup's own theme
    /// changes are overridden last).
    #[test]
    fn each_look_sets_its_palette_and_depth() {
        let rt = super::super::runtime();
        let _guard = rt.enter();
        let mut app = App::sized(120, 40);
        app.lens();
        traffic::c16_light(&mut app);
        assert_eq!(app.state.theme.palette(), PaletteId::GraphiteLight);
        assert_eq!(app.state.theme.depth(), Depth::C16);
        let mut app = App::sized(120, 40);
        app.lens();
        traffic::hc(&mut app);
        assert_eq!(app.state.theme.palette(), PaletteId::HighContrast);
        assert_eq!(scenarios().len(), 42);
    }
}
