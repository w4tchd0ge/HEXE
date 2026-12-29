//! Anchors (`tour.md` §6.1): what a step lights, named after something the
//! frame **already records** — a hit target, or a named region a surface
//! notes while it draws ([`crate::hit::HitMap::name`]). A step never stores
//! a position; [`resolve`] finds the anchor in the frame being drawn, so it
//! moves with a resize or another width level.

use ratatui::layout::Rect;

use super::model::ActionMatcher;
use crate::action::Action;
use crate::hit::{HitMap, HitTarget};

/// A region a surface names while it draws (a cheap note; no work in
/// render beyond pushing it: `Copy`, so a note never allocates, QA-1861).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Region {
    /// The Traffic list's rows.
    List,
    /// The selected row of the Traffic list.
    SelectedRow,
    /// A row of the Traffic list, by its history id (its path is looked up
    /// only while a step lights a row by path: [`Scene::rows`]).
    Row(u64),
    /// The lens context line (row 0).
    ContextLine,
    /// The shown view's name, which opens the navigation menu: the left
    /// panel's first row, or without a panel the start of the view's line.
    ViewTitle,
    /// The status line (the last row).
    StatusLine,
    /// The waiting line under the top bar (`docs/ux/no-dashboard.md`).
    Waiting,
    /// The brief view's `+N` fold line.
    FoldLine,
    /// The help overlay.
    Help,
    /// The Space menu.
    SpaceMenu,
    /// The navigation menu.
    GoMenu,
    /// The command palette.
    Palette,
    /// The Map lens's first pane (the surface tree, U8).
    Map,
    /// The Map lens's surface tree (U8, `map.md` tutorial checklist).
    MapTree,
    /// The Map lens's card slot (beside the tree, its peek or opened).
    MapCard,
    /// The first unseen row on screen in the Map's tree.
    MapUnseen,
    /// A row of the Map's tree, by its index in the tree's rows (EG5
    /// review §10 item 14: `row:<path>` lights the row of that path, its
    /// path looked up only while a step lights a row by its path, as for
    /// [`Region::Row`]).
    MapRow(u64),
    /// The Map card's Next section (U9): its rule and rows.
    CardNext,
    /// The Map card's Facts section (EG5, `entity-graph.md` §9): its rule
    /// and rows (when, by which tools and under which scope rule).
    CardFacts,
    /// The insertion-point legend line under the request.
    InsertionLegend,
    /// Where a running scan shows (the rail's bench row from 150 columns,
    /// the status line's chip below).
    ScanActivity,
    /// The request pane of the shown exchange (Traffic or Recast).
    Request,
    /// The response pane of the shown exchange.
    Response,
    /// The peek's response.
    PeekResponse,
    /// The request body's first line.
    RequestBody,
    /// The response body.
    ResponseBody,
    /// Recast's change marks (the first marked line of the request, Q3).
    ChangeMarks,
    /// The selected scan task (Jobs › scans).
    SelectedTask,
    /// The highlighted evidence in an issue's response.
    Evidence,
    /// The Settings search field.
    SettingsSearch,
    /// The Settings Keymap section row.
    KeymapSection,
    /// The Settings Tutorial section row (Q8).
    TutorialSection,
    /// The selected match-and-replace rule row in Settings › Proxy (MR).
    RuleRow,
    /// The tutorial callout itself (tests).
    Callout,
    /// The active tool's area (first-visit tours, Q8).
    Tool,
    /// The live tip's strip (Q8).
    TipStrip,
    /// A plugin tab's own row (TV4): the context line, where the `◇` and
    /// the plugin's name say who owns the view.
    PluginStrip,
    /// The insertion reveal's Structural strip label (SC4,
    /// `insertion-structural.md` §2): its click opens the families menu.
    StructuralStrip,
    /// The insertion reveal's Inside strip (SC7,
    /// `insertion-layered.md` §2): its label opens the all-points menu.
    InsideStrip,
    /// The typed Edit command's command line (playtest G2).
    EditPreview,
    /// The typed Edit command's first group header (playtest G2).
    EditGroup,
    /// The typed Edit command's `Raw arguments` field (playtest G2).
    EditRaw,
}

/// The fixed names, as the data spells them.
const NAMES: &[(&str, Region)] = &[
    ("list", Region::List),
    ("edit command preview", Region::EditPreview),
    ("edit command group", Region::EditGroup),
    ("edit command raw", Region::EditRaw),
    ("selected row", Region::SelectedRow),
    ("context line", Region::ContextLine),
    ("view title", Region::ViewTitle),
    ("status line", Region::StatusLine),
    ("waiting line", Region::Waiting),
    ("fold line", Region::FoldLine),
    ("help overlay", Region::Help),
    ("space menu", Region::SpaceMenu),
    ("go menu", Region::GoMenu),
    ("palette", Region::Palette),
    ("map", Region::Map),
    ("map tree", Region::MapTree),
    ("map card", Region::MapCard),
    ("unseen row", Region::MapUnseen),
    ("card next", Region::CardNext),
    ("card facts", Region::CardFacts),
    ("insertion legend", Region::InsertionLegend),
    ("scan activity", Region::ScanActivity),
    ("request", Region::Request),
    ("response", Region::Response),
    ("peek response", Region::PeekResponse),
    ("request body line", Region::RequestBody),
    ("response body", Region::ResponseBody),
    ("change marks", Region::ChangeMarks),
    ("selected task", Region::SelectedTask),
    ("evidence highlight", Region::Evidence),
    ("settings search field", Region::SettingsSearch),
    ("keymap section", Region::KeymapSection),
    ("tutorial section", Region::TutorialSection),
    ("rule row", Region::RuleRow),
    ("callout", Region::Callout),
    ("tool", Region::Tool),
    ("tip strip", Region::TipStrip),
    ("plugin strip", Region::PluginStrip),
    ("structural strip", Region::StructuralStrip),
    ("inside strip", Region::InsideStrip),
];

/// What a step lights.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Anchor {
    /// `region:<name>`: a named region.
    Region(Region),
    /// `row:selected` or `row:<path>`: a Traffic list row, or the Map
    /// tree's row of that path (its first: a path's method rows follow it).
    Row(Option<String>),
    /// `button:<action>[ <label>]`: a button, label or menu row running
    /// the action (whose menu label matches `label`, [`label_matches`]).
    Button(ActionMatcher, Option<String>),
    /// `hint:<action>`: the status line's hint for the action.
    Hint(ActionMatcher),
    /// `context:<action>`: an item of the context line (row 0) running the
    /// action (the filter prompt, a chip, the view switch, an attempt).
    Context(ActionMatcher),
    /// `point:<label>`: a revealed insertion point.
    Point(String),
}

impl Anchor {
    /// Parses `kind:argument`.
    pub fn parse(s: &str) -> Result<Self, String> {
        let (kind, arg) = s
            .split_once(':')
            .ok_or_else(|| format!("anchor `{s}` is not kind:argument"))?;
        let arg = arg.trim();
        Ok(match kind.trim() {
            "region" => Anchor::Region(
                NAMES
                    .iter()
                    .find(|(n, _)| *n == arg)
                    .map(|(_, r)| *r)
                    .ok_or_else(|| format!("unknown region `{arg}`"))?,
            ),
            "row" if arg == "selected" => Anchor::Row(None),
            "row" if arg.starts_with('/') => Anchor::Row(Some(arg.to_owned())),
            "button" => {
                let (id, label) = match arg.split_once(' ') {
                    Some((id, l)) => (id, Some(l.trim().to_owned())),
                    None => (arg, None),
                };
                Anchor::Button(ActionMatcher::parse(id)?, label)
            }
            "hint" => Anchor::Hint(ActionMatcher::parse(arg)?),
            "context" => Anchor::Context(ActionMatcher::parse(arg)?),
            "point" if !arg.is_empty() => Anchor::Point(arg.to_owned()),
            _ => return Err(format!("unknown anchor `{s}`")),
        })
    }

    /// The actions this anchor names (the test checks each exists).
    #[cfg_attr(not(test), allow(dead_code))] // the tutorial test
    pub fn action(&self) -> Option<&ActionMatcher> {
        match self {
            Anchor::Button(a, _) | Anchor::Hint(a) | Anchor::Context(a) => Some(a),
            _ => None,
        }
    }

    /// True if this anchor lights the menu row that runs `action` and reads
    /// `label` (`button:<action>[ <label>]`).
    pub fn lights_row(&self, action: &Action, label: &str) -> bool {
        matches!(self, Anchor::Button(m, want)
            if m.matches(action) && want.as_ref().is_none_or(|w| label_matches(label, w)))
    }
}

/// What [`resolve`] looks into besides the hit map: the open context
/// menu's rows and the revealed insertion points' labels, which the hit map
/// records by index only.
#[derive(Debug, Clone, Default)]
pub struct Scene {
    /// `(level, row, action, label)` of the open context menu's rows.
    pub menu_rows: Vec<(usize, usize, Action, String)>,
    /// Labels of the revealed insertion points, by index.
    pub points: Vec<String>,
    /// `(history id, path)` of the Traffic list's rows, filled only while
    /// the step lights a row by its path.
    pub rows: Vec<(u64, String)>,
    /// The screen.
    pub screen: Rect,
    /// The context line's row below the screen's top (1 under the lens
    /// shell's stats bar).
    pub context_row: u16,
}

/// True when the menu label `have` is the row a step names with `want`:
/// `have` contains `want`, or, for a `want` ending in `$`, ends with it.
/// Case is ignored. The `$` form tells `Quick scan for Reflected input`
/// from `Quick scan for Reflected input: unencoded syntax characters`
/// (CQ-16).
pub fn label_matches(have: &str, want: &str) -> bool {
    let have = have.to_lowercase();
    let want = want.to_lowercase();
    match want.strip_suffix('$') {
        Some(tail) => have.trim_end().ends_with(tail.trim_end()),
        None => have.contains(&want),
    }
}

/// The cells `anchor` covers in this frame, if it is on screen.
pub fn resolve(anchor: &Anchor, hits: &HitMap, scene: &Scene) -> Option<Rect> {
    let status_row = scene.screen.bottom().saturating_sub(1);
    let last = |want: &dyn Fn(&Rect, &HitTarget) -> bool| {
        hits.lowered()
            .rev()
            .find(|(r, t)| want(r, t))
            .map(|(r, _)| r)
    };
    let action_of = |t: &HitTarget| match t {
        HitTarget::Button(a) | HitTarget::ReleaseButton(a) => Some((**a).clone()),
        HitTarget::Label { press, .. } => Some((**press).clone()),
        _ => None,
    };
    match anchor {
        Anchor::Region(region) => named(hits, region),
        Anchor::Row(None) => named(hits, &Region::SelectedRow),
        Anchor::Row(Some(path)) => {
            let ids: Vec<u64> = scene
                .rows
                .iter()
                .filter(|(_, p)| p.starts_with(path.as_str()))
                .map(|(id, _)| *id)
                .collect();
            hits.named()
                .iter()
                .rev()
                .find(|(_, r)| matches!(r, Region::Row(id) if ids.contains(id)))
                // The Map's tree: the topmost row of the path (an opened
                // path's method rows carry the same path below it).
                .or_else(|| {
                    hits.named()
                        .iter()
                        .find(|(_, r)| matches!(r, Region::MapRow(i) if ids.contains(i)))
                })
                .map(|(r, _)| *r)
        }
        Anchor::Hint(m) => {
            last(&|r, t| r.y == status_row && action_of(t).is_some_and(|a| m.matches(&a)))
        }
        Anchor::Context(m) => {
            let row = scene.screen.y + scene.context_row;
            // A view's page on the left bar takes its chips off the line
            // (Traffic's filters): the control stands there then.
            last(&|r, t| r.y == row && action_of(t).is_some_and(|a| m.matches(&a))).or_else(|| {
                last(&|r, t| {
                    r.y > row
                        && r.y != status_row
                        && r.right() <= scene.screen.x + scene.screen.width / 3
                        && action_of(t).is_some_and(|a| m.matches(&a))
                })
            })
        }
        Anchor::Button(m, label) => {
            let menu = scene
                .menu_rows
                .iter()
                .find(|(_, _, a, l)| anchor.lights_row(a, l));
            if let Some((level, row, _, _)) = menu {
                return last(&|_, t| {
                    *t == HitTarget::MenuRow {
                        level: *level,
                        row: *row,
                    }
                });
            }
            if label.is_some() {
                return None;
            }
            last(&|r, t| r.y != status_row && action_of(t).is_some_and(|a| m.matches(&a)))
                .or_else(|| last(&|_, t| action_of(t).is_some_and(|a| m.matches(&a))))
        }
        Anchor::Point(label) => {
            let index = scene.points.iter().position(|p| p == label)?;
            hits.lowered()
                .filter(|(_, t)| t.point_index() == Some(index))
                .map(|(r, _)| r)
                .reduce(|a, b| a.union(b))
        }
    }
}

fn named(hits: &HitMap, region: &Region) -> Option<Rect> {
    hits.named()
        .iter()
        .rev()
        .find(|(_, r)| r == region)
        .map(|(r, _)| *r)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// CQ-16: three rows contain "Reflected input"; a step names one.
    #[test]
    fn a_label_ending_in_a_dollar_names_the_row_that_ends_there() {
        let plain = "Quick scan for Reflected input";
        let context = "Quick scan for Reflected input: unencoded syntax characters";
        assert!(label_matches(plain, "reflected"));
        assert!(label_matches(context, "reflected"));
        assert!(label_matches(plain, "Reflected input$"));
        assert!(!label_matches(context, "reflected input$"));
        assert!(!label_matches(
            "Quick scan for Reflected header",
            "reflected input$"
        ));
    }

    /// Which row of an open list a step lights: by its action, and by its
    /// label when the step names one.
    #[test]
    fn a_button_anchor_lights_the_menu_row_it_names() {
        let lights = |anchor: &str, label: &str| {
            Anchor::parse(anchor)
                .unwrap_or_else(|e| panic!("{e}"))
                .lights_row(&Action::InsertionScan { check: 3 }, label)
        };
        let named = "button:insertion.scan reflected input$";
        assert!(lights(named, "Quick scan for Reflected input"));
        assert!(!lights(named, "Quick scan for Reflected header"));
        assert!(lights("button:insertion.scan", "Quick scan for LDAP"));
        assert!(!lights("button:recast.cast", "Cast"));
        assert!(!lights("hint:insertion.scan", "Quick scan for LDAP"));
    }

    /// QA-1861's budget: a named region is `Copy` and at most two words, so
    /// the notes every frame records (a row of the Traffic list each, with
    /// the tutorial off too) never allocate or clone a URL.
    #[test]
    fn a_named_region_never_allocates() {
        fn copy<T: Copy>() {}
        copy::<Region>();
        assert!(std::mem::size_of::<Region>() <= 16);
        // The path is looked up from the scene, only for a row lit by path.
        let mut hits = HitMap::new();
        hits.name(Rect::new(0, 3, 80, 1), Region::Row(7));
        let scene = Scene::default();
        assert_eq!(
            resolve(&Anchor::Row(Some("/x".into())), &hits, &scene),
            None,
            "no rows looked up: nothing lit by path"
        );
    }

    #[test]
    fn anchors_parse_and_resolve_against_the_frame() {
        let mut hits = HitMap::new();
        let screen = Rect::new(0, 0, 80, 24);
        hits.name(Rect::new(0, 2, 80, 20), Region::List);
        hits.name(Rect::new(0, 5, 80, 1), Region::Row(11));
        hits.push(
            Rect::new(70, 23, 6, 1),
            HitTarget::Button(Box::new(Action::Help)),
        );
        hits.push(
            Rect::new(10, 0, 5, 1),
            HitTarget::Button(Box::new(Action::Search)),
        );
        let scene = Scene {
            screen,
            rows: vec![(4, "/account".into()), (11, "/api/v1/cart".into())],
            ..Scene::default()
        };
        let r = |s: &str| {
            resolve(
                &Anchor::parse(s).unwrap_or_else(|e| panic!("{e}")),
                &hits,
                &scene,
            )
        };
        assert_eq!(r("region:list"), Some(Rect::new(0, 2, 80, 20)));
        assert_eq!(r("row:/api/v1/cart"), Some(Rect::new(0, 5, 80, 1)));
        assert_eq!(r("row:/nope"), None);
        assert_eq!(r("row:/account"), None, "id 4 is not on screen");
        assert_eq!(r("hint:app.help"), Some(Rect::new(70, 23, 6, 1)));
        assert_eq!(r("context:nav.search"), Some(Rect::new(10, 0, 5, 1)));
        assert_eq!(r("context:app.help"), None, "the hint is not on row 0");
        assert_eq!(r("button:app.help"), Some(Rect::new(70, 23, 6, 1)));
        assert_eq!(r("region:fold line"), None);
        assert!(Anchor::parse("pixel:3,4").is_err());
        // EG5 §10 item 14: a Map tree row by its path, the first of them
        // (the path's own row, not a method row under it).
        let mut tree = HitMap::new();
        tree.name(Rect::new(0, 4, 60, 1), Region::MapRow(3));
        tree.name(Rect::new(0, 5, 60, 1), Region::MapRow(4));
        tree.name(Rect::new(0, 6, 60, 1), Region::MapRow(5));
        let map_scene = Scene {
            screen,
            rows: vec![
                (3, "/api/v1/users/42".into()),
                (4, "/api/v1/users/42".into()),
                (5, "/api/v1/users/9001".into()),
            ],
            ..Scene::default()
        };
        let at = |s: &str| {
            resolve(
                &Anchor::parse(s).unwrap_or_else(|e| panic!("{e}")),
                &tree,
                &map_scene,
            )
        };
        assert_eq!(at("row:/api/v1/users/42"), Some(Rect::new(0, 4, 60, 1)));
        assert_eq!(at("row:/api/v1/users/9001"), Some(Rect::new(0, 6, 60, 1)));
        assert_eq!(at("row:/api/v1/cart"), None);
        assert!(Anchor::parse("region:nowhere").is_err());
    }
}
