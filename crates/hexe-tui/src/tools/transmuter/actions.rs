//! Transmuter actions (G2): pickers, smart decode, views and one palette
//! action per catalog transform. They live in
//! [`Action::Transmuter`](crate::action::Action) so the palette lists each one
//! with its live binding (`docs/ux/transmuter.md` §6).

use std::sync::LazyLock;

use hexe_core::transmuter::{Direction, Transform};

use super::recipe::cmd::RecipeCmd;
use crate::action::Category;

/// Which transform list a picker shows (the three transform buttons).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Picker {
    /// Decoders.
    Decode,
    /// Encoders (and the hex dump).
    Encode,
    /// Digests.
    Hash,
}

impl Picker {
    /// Every picker, in bar order.
    pub const ALL: [Picker; 3] = [Picker::Decode, Picker::Encode, Picker::Hash];

    /// The transforms it lists, in catalog order.
    pub fn transforms(self) -> impl Iterator<Item = Transform> {
        let want = match self {
            Picker::Decode => Direction::Decode,
            Picker::Encode => Direction::Encode,
            Picker::Hash => Direction::Hash,
        };
        Transform::CATALOG
            .iter()
            .copied()
            .filter(move |t| t.direction() == want)
    }

    /// The button and submenu label.
    pub fn label(self) -> &'static str {
        match self {
            Picker::Decode => "Decode as",
            Picker::Encode => "Encode as",
            Picker::Hash => "Hash with",
        }
    }
}

/// How a panel shows its bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum PanelView {
    /// Editable text (non-UTF-8 as `\xNN`).
    #[default]
    Text,
    /// Read-only hex dump.
    Hex,
    /// The decoded JWT (header, payload, signature); only offered when the
    /// panel holds one.
    Jwt,
}

impl PanelView {
    /// Every view, in bar order.
    pub const ALL: [PanelView; 3] = [PanelView::Text, PanelView::Hex, PanelView::Jwt];

    /// The bar chip.
    pub fn label(self) -> &'static str {
        match self {
            PanelView::Text => "Text",
            PanelView::Hex => "Hex",
            PanelView::Jwt => "JWT",
        }
    }
}

/// Something done to one panel (a click on its bar; the panel is focused
/// first, then the command runs).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PanelCmd {
    /// Open a picker.
    Picker(Picker),
    /// Smart decode.
    Smart,
    /// Switch the view.
    View(PanelView),
    /// Remove the transform that made this panel (and every panel below).
    Remove,
    /// A control of the panel's find bar.
    Find(crate::action::FindCmd),
    /// Focus it (the `▲` / `▼` rows).
    Focus,
}

/// Something the user can do in Transmuter.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TransmuterCmd {
    /// Open a picker for the focused panel.
    Picker(Picker),
    /// Guess a decoding chain for the focused panel and run it.
    SmartDecode,
    /// Show the focused panel as text, hex or JWT.
    View(PanelView),
    /// Text → hex → JWT (when there is one) → text.
    CycleView,
    /// Apply a transform to the focused panel (replaces the panels below).
    Apply(Transform),
    /// Remove the focused panel's transform and the panels below it.
    RemoveStep,
    /// Empty the input and remove every transform.
    Clear,
    /// Show the recipe view (TX-T8).
    ShowRecipe,
    /// Show the panels view.
    ShowPanels,
    /// A recipe-view command (`transmuter.recipe.*`).
    Recipe(RecipeCmd),
    /// A click on panel `panel`'s bar (not bindable).
    On {
        /// Panel index, input first.
        panel: u8,
        /// What to do.
        cmd: PanelCmd,
    },
}

/// `(transform, id, palette title)` per catalog transform.
static APPLY: LazyLock<Vec<(Transform, &'static str, &'static str)>> = LazyLock::new(|| {
    Transform::CATALOG
        .iter()
        .map(|t| {
            // Leaked once per catalog entry (28 short strings, for the
            // life of the process): action ids are `&'static str`.
            let id: &'static str =
                Box::leak(format!("transmuter.apply.{}", t.id()).into_boxed_str());
            let title: &'static str = Box::leak(format!("Apply {}", t.title()).into_boxed_str());
            (*t, id, title)
        })
        .collect()
});

impl TransmuterCmd {
    /// Every bindable command, in palette order.
    pub fn all() -> Vec<TransmuterCmd> {
        let mut v = vec![
            Self::Picker(Picker::Decode),
            Self::Picker(Picker::Encode),
            Self::Picker(Picker::Hash),
            Self::SmartDecode,
            Self::View(PanelView::Text),
            Self::View(PanelView::Hex),
            Self::View(PanelView::Jwt),
            Self::CycleView,
            Self::RemoveStep,
            Self::Clear,
        ];
        v.extend(Transform::CATALOG.iter().copied().map(Self::Apply));
        v.extend([Self::ShowRecipe, Self::ShowPanels]);
        v.extend(RecipeCmd::all().into_iter().map(Self::Recipe));
        v
    }

    /// True for the commands that work from any tool: they show
    /// Transmuter first (the view switch and every recipe command).
    pub fn shows_tool(self) -> bool {
        // Every recipe command from another tool (the palette) shows the
        // recipe view and runs there.
        matches!(self, Self::ShowRecipe | Self::ShowPanels | Self::Recipe(_))
    }

    /// Keymap id, palette title and category.
    pub fn meta(self) -> (&'static str, &'static str, Category) {
        use Category as C;
        let (id, title) = match self {
            Self::Picker(Picker::Decode) => ("transmuter.decode_as", "Decode as"),
            Self::Picker(Picker::Encode) => ("transmuter.encode_as", "Encode as"),
            Self::Picker(Picker::Hash) => ("transmuter.hash", "Hash with"),
            Self::SmartDecode => ("transmuter.smart_decode", "Smart decode"),
            Self::View(PanelView::Text) => ("transmuter.view_text", "Show panel as text"),
            Self::View(PanelView::Hex) => ("transmuter.view_hex", "Show panel as hex"),
            Self::View(PanelView::Jwt) => ("transmuter.view_jwt", "Show panel as JWT"),
            Self::CycleView => ("transmuter.view_cycle", "Switch text, hex and JWT view"),
            Self::RemoveStep => ("transmuter.remove_step", "Remove transform"),
            Self::Clear => ("transmuter.clear", "Clear Transmuter"),
            Self::Apply(t) => APPLY
                .iter()
                .find(|(x, _, _)| *x == t)
                .map_or(("transmuter.apply", "Apply transform"), |(_, id, title)| {
                    (*id, *title)
                }),
            Self::ShowRecipe => ("transmuter.show_recipe", "Recipe view"),
            Self::ShowPanels => ("transmuter.show_panels", "Panels view"),
            Self::Recipe(c) => return c.meta(),
            Self::On { .. } => {
                return (
                    "mouse.transmuter_panel",
                    "Transmuter panel button",
                    C::Mouse,
                )
            }
        };
        (id, title, C::Transmuter)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pickers_cover_the_catalog_once() {
        let n: usize = Picker::ALL.iter().map(|p| p.transforms().count()).sum();
        assert_eq!(n, Transform::CATALOG.len());
        for t in Transform::CATALOG {
            let n = Picker::ALL
                .iter()
                .filter(|p| p.transforms().any(|x| x == *t))
                .count();
            assert_eq!(n, 1, "{}", t.id());
        }
    }

    #[test]
    fn apply_ids_follow_transform_ids() {
        let t = Transform::Base64Decode;
        assert_eq!(
            TransmuterCmd::Apply(t).meta(),
            (
                "transmuter.apply.base64-decode",
                "Apply Base64 decode",
                Category::Transmuter
            )
        );
        // Stable across calls (one leak per transform, not per call).
        assert!(std::ptr::eq(
            TransmuterCmd::Apply(t).meta().0,
            TransmuterCmd::Apply(t).meta().0
        ));
    }
}
