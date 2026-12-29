//! The lens shell's **rail**, the left bar (`docs/ux/shell.md` L10, U5;
//! slots F13, `docs/arch/semantic-tree.md` §8.2): the left column of the
//! screen from 100 cells, as wide in every view
//! ([`super::levels::rail_width`]) plus its `│` ([`super::panel_edge`]),
//! full height above the status line.
//!
//! ```text
//!  Traffic ▾         the view's title (click: the navigation menu)
//!  ◆ temporary       top slot: the project, on `surface` (click: Open project…)
//!                    (blank, beside the list's column header)
//! ▸ Traffic     20   the lenses, counts right-aligned (`0`, unknown `–`: text_disabled)
//!   Held         0
//!   …
//!                    (blank)
//!   Bench            label (text_muted)
//!   Recast       0   one row per Bench tool, its item count right-aligned
//!   Ritual       0
//!   Scanner      0
//!                    (free rows)
//! ▸ Apprentice   2   bottom slot (AP3, F11): handoffs that need you
//!   ● T1 · local     state dot in the tier colour, tier, `local` / `remote`
//! ```
//!
//! Exactly one row is active (the shown lens, or the Bench tool on
//! screen): `selection` background, bold, `▸`; the
//! `▸` is `accent` only while the rail has focus (L6). In 16 colours and
//! `none` the band is reverse video only while the rail has focus.
//!
//! The model ([`Rail`]) is built from state by the app (counts the state
//! already keeps; nothing is queried or counted here); [`render`] is pure:
//! each entry (project, lenses, bench, apprentice) is a bar item placed by
//! `[ui.bars.left]` and packed by the bar role, and records one hit target
//! per row, each running a palette action: a lens row `Go to <lens>`, a
//! Bench row its tool (navigation only: it never creates an item), the
//! project row Open project…. F3 removed the proxy block: intercept and
//! Held are the top bar's.
//!
//! **Give-way** when the terminal is short (the bar role's yield ranks):
//! the blank rows, the Apprentice block's state row folds into its name
//! row (`● Apprentice 2`, AP3), the Bench label, the Bench rows, the
//! Apprentice block. The lens rows and the project row never drop.

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};

use super::lens::Lens;
use crate::action::Action;
use crate::hit::{HitMap, HitTarget};
use crate::theme::Theme;
use crate::tools::ToolId;
use crate::ui::{ellipsize, width};

/// Most cells the project name takes on row 0 (L10).
pub const PROJECT_MAX: u16 = 15;

/// The layout-note slot of the rail's rectangle (the app reads it for the
/// wheel and presses over the rail).
pub const RAIL_NOTE: usize = usize::MAX - 7;

/// The slot of [`RAIL_NOTE`] a page's focused text field records its
/// caret cell under (a 1×1 area; slot 0 is the rail's rectangle).
pub const CARET_SLOT: usize = 1;

/// The rail's session state (L10: hidden per session; no `[ui]` key).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RailState {
    /// `shell.rail_toggle` hid it.
    pub hidden: bool,
    /// It has focus (Tab order rail → list → exchange).
    pub focused: bool,
    /// Where it was drawn last frame (`None`: not drawn).
    pub area: Option<Rect>,
    /// The width the user gave it, in cells (`None`: its own,
    /// [`super::levels::rail_width`]); saved with the layouts.
    pub width: Option<u16>,
    /// A drag of its edge in progress.
    pub drag: Option<super::panel_edge::EdgeDrag>,
}

/// The rail's model: what it shows, from state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rail {
    /// The shown view's name: the title row ([`AppState::view_title`]).
    ///
    /// [`AppState::view_title`]: crate::app::AppState::view_title
    pub title: String,
    /// The project name (hidden-character safe), empty for none.
    pub project: String,
    /// The lenses with their live counts (`None`: not counted yet).
    pub lenses: Vec<(Lens, Option<u64>)>,
    /// The shown lens, when the active tool has one.
    pub active_lens: Option<Lens>,
    /// The Bench: one entry per tool of [`super::bench::BENCH`], in its
    /// order, with the tool's item count.
    pub bench: Vec<(ToolId, usize)>,
    /// The Bench tool on screen (an index into [`Self::bench`]).
    pub active_bench: Option<usize>,
    /// The rail has focus (its `▸` is accent, its band reverse in 16/none).
    pub focused: bool,
    /// The Apprentice block above Proxy (AP3; `None`: not drawn).
    pub apprentice: Option<RailApprentice>,
}

/// The Apprentice's state on the rail (apprentice.md §7 "Rail block").
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RailTier {
    /// The server never ran or stopped (`○ off`).
    Off,
    /// Halted this session (`○ halted`).
    Halted,
    /// Running at Tier 1 (`● T1`, `info`).
    T1,
    /// Running at Tier 2 (`● T2`, `warn`; reverse + bold without colour).
    T2,
}

/// The rail's Apprentice block: the name row and the state row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RailApprentice {
    /// Handoffs that need the user (`0` in `text_disabled`).
    pub needs: usize,
    /// The server's state.
    pub tier: RailTier,
    /// A model endpoint off loopback (`remote` in `warn`, never dropped).
    pub remote: bool,
    /// The Tier-3 autonomous run, while one is starting or active (AT9):
    /// the block never reads `off` then, whatever the server's state.
    pub run: Option<RailRun>,
}

/// The autonomous run on the rail: `● run · 2 wait`, `● run · paused`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RailRun {
    /// Requests waiting for the operator in the run panel.
    pub waiting: usize,
    /// The run is paused.
    pub paused: bool,
}

/// One rail row's place, for the app's arrow keys (L10: arrows move the
/// active row and open it at once).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stop {
    /// A lens row.
    Lens(Lens),
    /// A Bench tool's row.
    Bench(usize),
}

impl Rail {
    /// The rows the arrow keys walk, in order: the lenses, then the bench.
    pub fn stops(&self) -> Vec<Stop> {
        self.lenses
            .iter()
            .map(|(l, _)| Stop::Lens(*l))
            .chain((0..self.bench.len()).map(Stop::Bench))
            .chain(self.apprentice.map(|_| Stop::Lens(Lens::Apprentice)))
            .collect()
    }

    /// The active row: the shown Bench tool, else the shown lens.
    pub fn active(&self) -> Option<Stop> {
        self.active_bench
            .map(Stop::Bench)
            .or(self.active_lens.map(Stop::Lens))
    }

    /// The row `delta` steps from the active one (clamped), if any.
    pub fn step(&self, delta: i32) -> Option<Stop> {
        let stops = self.stops();
        if stops.is_empty() {
            return None;
        }
        let at = self
            .active()
            .and_then(|a| stops.iter().position(|s| *s == a));
        let next = match at {
            Some(i) => {
                let n = i64::try_from(i).unwrap_or(0) + i64::from(delta);
                usize::try_from(n.clamp(0, stops.len() as i64 - 1)).unwrap_or(0)
            }
            None if delta < 0 => stops.len() - 1,
            None => 0,
        };
        stops.get(next).copied()
    }

    /// What opening `stop` runs (the row's click and palette action).
    pub fn action(&self, stop: Stop) -> Option<Action> {
        match stop {
            Stop::Lens(l) => Some(l.go_action()),
            Stop::Bench(i) => (i < self.bench.len())
                .then_some(Action::Shell(super::quick_menu::ShellCmd::Bench(i))),
        }
    }
}

/// Yield ranks of the rail's steps (the bar role takes the lowest first,
/// after the blank gap rows): the Apprentice block folds, the Bench label
/// goes, the Bench rows go, the Apprentice block goes. The project row and
/// the lens rows never go.
const RANK_APP_FOLD: u16 = 1;
const RANK_BENCH_LABEL: u16 = 2;
const RANK_BENCH: u16 = 3;
const RANK_APP: u16 = 4;

/// Draws `rail` into `area` (the rail's columns, rows 0..h-2): its entries
/// placed by `layout` (F13: project, lenses and the Bench at the top, the
/// Apprentice block on the bottom edge) and packed by the bar role, each
/// recording its hit targets. With a view's `page` (F9) the page's items
/// replace the places entries, except those placed at the bottom. Pure.
pub fn render<'a>(
    rail: &'a Rail,
    layout: &super::bars::BarLayout,
    page: Option<Vec<(super::bars::EntryDef, crate::ui::roles::bar::BarItem<'a>)>>,
    area: Rect,
    buf: &mut Buffer,
    hits: &mut HitMap,
    theme: &'a Theme,
) {
    if area.width == 0 || area.height == 0 {
        return;
    }
    buf.set_style(area, theme.base());
    hits.note(RAIL_NOTE, 0, crate::hit::LayoutNote::Area(area));
    draw_title(&rail.title, Rect { height: 1, ..area }, buf, hits, theme);
    let below = Rect {
        y: area.y + 1,
        height: area.height - 1,
        ..area
    };
    render_entries(rail, layout, page, below, buf, hits, theme);
}

/// The rail's entries, below its title: the view's own page, or the places.
fn render_entries<'a>(
    rail: &'a Rail,
    layout: &super::bars::BarLayout,
    page: Option<Vec<(super::bars::EntryDef, crate::ui::roles::bar::BarItem<'a>)>>,
    area: Rect,
    buf: &mut Buffer,
    hits: &mut HitMap,
    theme: &'a Theme,
) {
    use crate::ui::roles::bar::{BarItem, Form, Size};
    use hexe_core::tree::BarEdge;
    if area.is_empty() {
        return;
    }
    let lenses = u16::try_from(rail.lenses.len()).unwrap_or(u16::MAX);
    let bench = u16::try_from(rail.bench.len()).unwrap_or(u16::MAX).max(1);
    let item = |id: &'static str, forms: Vec<Form<'a>>| {
        super::bars::entry(BarEdge::Left, id).map(|def| {
            (
                def,
                BarItem {
                    id: super::bars::entry_id(BarEdge::Left, id),
                    forms,
                },
            )
        })
    };
    let mut items = Vec::new();
    items.extend(item(
        "project",
        vec![Form::draw(Size::Rows(1), 0, |r, buf, hits| {
            draw_project(rail, r, buf, hits, theme);
        })],
    ));
    items.extend(item(
        "lenses",
        vec![Form::draw(Size::Rows(lenses), 0, |r, buf, hits| {
            draw_lenses(rail, r, buf, hits, theme);
        })],
    ));
    items.extend(item(
        "bench",
        vec![
            Form::draw(Size::Rows(bench + 1), 0, |r, buf, hits| {
                draw_bench(rail, true, r, buf, hits, theme);
            }),
            Form::draw(Size::Rows(bench), RANK_BENCH_LABEL, |r, buf, hits| {
                draw_bench(rail, false, r, buf, hits, theme);
            }),
            Form::gone(RANK_BENCH),
        ],
    ));
    if let Some(app) = rail.apprentice {
        items.extend(item(
            "apprentice",
            vec![
                Form::draw(Size::Rows(2), 0, move |r, buf, hits| {
                    draw_apprentice(rail, app, 2, r, buf, hits, theme);
                }),
                Form::draw(Size::Rows(1), RANK_APP_FOLD, move |r, buf, hits| {
                    draw_apprentice(rail, app, 1, r, buf, hits, theme);
                }),
                Form::gone(RANK_APP),
            ],
        ));
    }
    if let Some(page) = page {
        items.retain(|(d, _)| layout.place(d).slot == hexe_core::tree::SlotPos::End);
        items.extend(page);
    }
    let (slots, _) = layout.arrange(items);
    let [a, b, c] = slots.map(|v| v.into_iter().map(|(_, i)| i).collect::<Vec<_>>());
    let look = crate::ui::roles::bar::Look {
        sep: String::new(),
        sep_style: Style::default(),
        reach: None,
    };
    crate::ui::roles::bar::render(BarEdge::Left, area, [&a, &b, &c], &look, buf, hits);
}

/// The title row, ` Traffic ▾`: the shown view's name, first on the rail in
/// every view. A press anywhere on it opens the navigation menu.
fn draw_title(name: &str, row: Rect, buf: &mut Buffer, hits: &mut HitMap, theme: &Theme) {
    buf.set_style(row, Style::default().bg(theme.surface).fg(theme.text));
    let line = Line::from(super::context_line::title_spans(name, row.width, theme));
    buf.set_line(row.x, row.y, &line, row.width);
    hits.push(row, super::context_line::title_press());
    place_title(row, hits);
    // The lens menu opens under the title wherever it stands.
    use super::context_line::{CHIP_SLOT, CONTEXT_NOTE};
    hits.note(CONTEXT_NOTE, CHIP_SLOT, crate::hit::LayoutNote::Area(row));
}

/// Records that the view's title stands at `at`: its node, and where the
/// tutorial points.
pub(crate) fn place_title(at: Rect, hits: &mut HitMap) {
    hits.place(at, title_id(), crate::ui::roles::Part::Body);
    hits.name(at, crate::tutorial::anchor::Region::ViewTitle);
}

/// The first row of a view's own page: the way back to the places.
pub(crate) fn back_line(theme: &Theme) -> Line<'static> {
    Line::from(vec![
        Span::styled(" ← ", theme.accented()),
        Span::styled("Places", Style::default().fg(theme.text)),
    ])
}

/// The view title's node, `#view-title`, wherever the title is drawn.
pub fn title_id() -> hexe_core::tree::NodeId {
    hexe_core::tree::NodeId::root(&crate::dispatch::root_key())
        .child(&hexe_core::tree::NodeKey::slot("view-title"))
}

/// The project row: ` ◆ project` on `surface` (click: Open project…).
fn draw_project(rail: &Rail, top: Rect, buf: &mut Buffer, hits: &mut HitMap, theme: &Theme) {
    let top = Rect { height: 1, ..top };
    buf.set_style(top, Style::default().bg(theme.surface).fg(theme.text));
    let name = ellipsize(&rail.project, PROJECT_MAX.min(top.width.saturating_sub(3)));
    let line = Line::from(vec![
        Span::styled(" ◆ ", theme.muted()),
        Span::styled(name, Style::default().fg(theme.text_muted)),
    ]);
    buf.set_line(top.x, top.y, &line, top.width);
    hits.push(top, HitTarget::Button(Box::new(Action::ProjectOpen)));
}

/// The lens rows, one per lens, in `area`.
fn draw_lenses(rail: &Rail, area: Rect, buf: &mut Buffer, hits: &mut HitMap, theme: &Theme) {
    for ((lens, count), y) in rail.lenses.iter().zip(area.y..area.bottom()) {
        let row = Rect::new(area.x, y, area.width, 1);
        let active = rail.active() == Some(Stop::Lens(*lens));
        // L10: every lens row has a count; `0` and an unknown `–` (not
        // counted yet) are both `text_disabled`.
        let count = Some(count.map_or_else(
            || (UNKNOWN_COUNT.to_owned(), true),
            |n| (crate::ui::compact_count(n), n == 0),
        ));
        draw_row(lens.title(), count, active, rail.focused, row, buf, theme);
        hits.push(row, HitTarget::Button(Box::new(lens.go_action())));
    }
}

/// The Bench: its label (when `label`), then one row per tool.
fn draw_bench(
    rail: &Rail,
    label: bool,
    area: Rect,
    buf: &mut Buffer,
    hits: &mut HitMap,
    theme: &Theme,
) {
    let mut y = area.y;
    if label && y < area.bottom() {
        buf.set_line(
            area.x,
            y,
            &Line::from(Span::styled("  Bench", theme.muted())),
            area.width,
        );
        y += 1;
    }
    for (i, (tool, count)) in rail.bench.iter().enumerate() {
        if y >= area.bottom() {
            break;
        }
        let row = Rect::new(area.x, y, area.width, 1);
        let active = rail.active() == Some(Stop::Bench(i));
        // Like a lens count: `0` in `text_disabled`, the only cue here
        // that the tool is empty.
        let count_cell = Some((compact(*count), *count == 0));
        draw_row(
            tool.title(),
            count_cell,
            active,
            rail.focused,
            row,
            buf,
            theme,
        );
        // The tutorial's scan step lights the Scanner row while it holds a
        // scan (Q7).
        if *tool == ToolId::Scanner && *count > 0 {
            hits.name(row, crate::tutorial::anchor::Region::ScanActivity);
        }
        hits.push(
            row,
            HitTarget::Button(Box::new(Action::Shell(super::quick_menu::ShellCmd::Bench(
                i,
            )))),
        );
        y += 1;
    }
}

/// A rail count ([`crate::ui::compact_count`], playtest E4).
fn compact(n: usize) -> String {
    crate::ui::compact_count(u64::try_from(n).unwrap_or(u64::MAX))
}

/// A lens count not known yet (the engine has not counted it): `–`.
pub const UNKNOWN_COUNT: &str = "–";
/// The Apprentice block in `area`: `rows` 2 draws the name row and the
/// state row, 1 the folded `● Apprentice 2`. The name row runs Go to
/// Apprentice; the state row opens the window.
fn draw_apprentice(
    rail: &Rail,
    app: RailApprentice,
    rows: u16,
    area: Rect,
    buf: &mut Buffer,
    hits: &mut HitMap,
    theme: &Theme,
) {
    let y = area.y;
    let row = |y: u16| Rect::new(area.x, y, area.width, 1);
    let active = rail.active() == Some(Stop::Lens(Lens::Apprentice));
    // What needs the user: the handoffs, and what waits in the run panel.
    let needs = app.needs + app.run.map_or(0, |r| r.waiting);
    let count = Some((compact(needs), needs == 0));
    let (dot, dot_style) = match (app.run, app.tier) {
        // An active run sends: the Tier-2 colour, whatever the server does.
        (Some(_), _) => ("●", Style::default().fg(theme.warn)),
        (None, RailTier::T1) => ("●", Style::default().fg(theme.info)),
        (None, RailTier::T2) => ("●", Style::default().fg(theme.warn)),
        (None, RailTier::Off | RailTier::Halted) => ("○", theme.muted()),
    };
    let go = HitTarget::Button(Box::new(Lens::Apprentice.go_action()));
    if rows < 2 {
        // Folded: `● Apprentice 2`; the dot keeps the tier's colour (and, at
        // Tier 2 without colour, reverse video).
        let r = row(y);
        let title = format!("{dot} {}", Lens::Apprentice.title());
        draw_row(&title, count, active, rail.focused, r, buf, theme);
        if !active && area.width > 3 {
            let st = if (app.tier == RailTier::T2 || app.run.is_some()) && theme.reverse_states() {
                dot_style.add_modifier(Modifier::REVERSED)
            } else {
                dot_style
            };
            buf.set_string(area.x + 2, y, dot, st);
        }
        hits.push(r, go);
        return;
    }
    draw_row(
        Lens::Apprentice.title(),
        count,
        active,
        rail.focused,
        row(y),
        buf,
        theme,
    );
    hits.push(row(y), go);
    let y = y + 1;
    if y >= area.bottom() || rows < 2 {
        return;
    }
    let tier_style = match app.tier {
        RailTier::T1 => Style::default().fg(theme.info).add_modifier(Modifier::BOLD),
        // The tier is the trust cue: Tier 2 is reverse + bold where colour
        // cannot carry it (apprentice.md §9).
        RailTier::T2 if theme.reverse_states() => Style::default()
            .fg(theme.warn)
            .add_modifier(Modifier::BOLD | Modifier::REVERSED),
        RailTier::T2 => Style::default().fg(theme.warn).add_modifier(Modifier::BOLD),
        RailTier::Off | RailTier::Halted => theme.muted(),
    };
    let word = match app.tier {
        RailTier::T1 => "T1",
        RailTier::T2 => "T2",
        RailTier::Off => "off",
        RailTier::Halted => "halted",
    };
    let mut spans = vec![
        Span::raw("  "),
        Span::styled(dot, dot_style),
        Span::raw(" "),
        Span::styled(word, tier_style),
    ];
    if let Some(run) = app.run {
        // The run is the state: `● run · 2 wait`, `● run · paused`, `● run ·
        // remote` (17 cells hold no more; the lens and the chip say the rest).
        let loud = if theme.reverse_states() {
            Style::default()
                .fg(theme.warn)
                .add_modifier(Modifier::BOLD | Modifier::REVERSED)
        } else {
            Style::default().fg(theme.warn).add_modifier(Modifier::BOLD)
        };
        let tail = if run.waiting > 0 {
            Span::styled(format!("{} wait", run.waiting), loud)
        } else if run.paused {
            Span::styled("paused", Style::default().fg(theme.warn))
        } else if app.remote {
            Span::styled("remote", loud)
        } else {
            Span::styled("local", theme.muted())
        };
        spans = vec![
            Span::raw("  "),
            Span::styled(dot, dot_style),
            Span::raw(" "),
            Span::styled("run", loud),
            Span::styled(" · ", theme.muted()),
            tail,
        ];
    } else if matches!(app.tier, RailTier::T1 | RailTier::T2) {
        spans.push(Span::styled(" · ", theme.muted()));
        spans.push(if app.remote {
            Span::styled(
                "remote",
                Style::default().fg(theme.warn).add_modifier(Modifier::BOLD),
            )
        } else {
            Span::styled("local", theme.muted())
        });
    }
    buf.set_line(area.x, y, &Line::from(spans), area.width);
    // The state row opens what it names: the run panel while a run is
    // active, else the window.
    let open = if app.run.is_some() {
        crate::apprentice::ApprenticeCmd::Tier3Show
    } else {
        crate::apprentice::ApprenticeCmd::Toggle
    };
    hits.push(
        row(y),
        HitTarget::Button(Box::new(Action::Apprentice(open))),
    );
}

/// One lens or bench row: `▸ Title     20`, the count (or state)
/// right-aligned one cell from the edge.
fn draw_row(
    title: &str,
    count: Option<(String, bool)>,
    active: bool,
    focused: bool,
    rect: Rect,
    buf: &mut Buffer,
    theme: &Theme,
) {
    let reverse = theme.reverse_states();
    // The band: `selection` in colour; reverse in 16/none only while the
    // rail has focus (L6: one reverse bar on screen).
    let band = active && (focused || !reverse);
    let base = if band {
        theme.selected().add_modifier(Modifier::BOLD)
    } else if active {
        Style::default().fg(theme.text).add_modifier(Modifier::BOLD)
    } else {
        Style::default().fg(theme.text)
    };
    if band {
        buf.set_style(rect, base);
    }
    let marker = if active && focused {
        theme
            .tint(base, theme.accent, band)
            .add_modifier(Modifier::BOLD)
    } else {
        theme.tint(base, theme.text_muted, band)
    };
    let count_text = count.as_ref().map(|(c, _)| c.clone()).unwrap_or_default();
    let count_w = width(&count_text);
    // `▸ ` + title + a space + count + one cell.
    let room = rect
        .width
        .saturating_sub(2)
        .saturating_sub(count_w)
        .saturating_sub(if count_w > 0 { 2 } else { 1 });
    let title = ellipsize(&crate::tools::proxy::columns::clean(title), room);
    let mut spans = vec![
        Span::styled(if active { "▸" } else { " " }, marker),
        Span::styled(" ", base),
        Span::styled(title.clone(), base),
    ];
    let used = 2u16.saturating_add(width(&title));
    let pad = rect
        .width
        .saturating_sub(1)
        .saturating_sub(count_w)
        .saturating_sub(used);
    spans.push(Span::styled(" ".repeat(usize::from(pad)), base));
    if let Some((c, zero)) = count {
        let st = if zero {
            theme.tint(base, theme.text_disabled, band)
        } else {
            base
        };
        spans.push(Span::styled(c, st));
    }
    buf.set_line(rect.x, rect.y, &Line::from(spans), rect.width);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A rail whose Recast holds `items` items (Ritual and Scanner none).
    fn rail(items: usize) -> Rail {
        Rail {
            title: "Traffic".into(),
            project: "temporary".into(),
            lenses: Lens::top().map(|l| (l, Some(0))).collect(),
            active_lens: Some(Lens::Traffic),
            bench: vec![
                (ToolId::Recast, items),
                (ToolId::Ritual, 0),
                (ToolId::Scanner, 0),
            ],
            active_bench: None,
            focused: false,
            apprentice: None,
        }
    }

    fn with_apprentice(items: usize, tier: RailTier, needs: usize) -> Rail {
        let mut r = rail(items);
        r.apprentice = Some(RailApprentice {
            run: None,
            needs,
            tier,
            remote: false,
        });
        r
    }

    #[test]
    fn mock_c_apprentice_block_sits_above_proxy() {
        let mut r = with_apprentice(1, RailTier::T1, 2);
        r.active_lens = Some(Lens::Apprentice);
        let (rows, hits) = draw(&r, 44);
        // F11: on the bottom edge, no blank rows under it.
        assert_eq!(rows[41].trim(), "");
        assert_eq!(rows[42], "▸ Apprentice   2 ");
        assert_eq!(rows[43], "  ● T1 · local   ");
        assert_eq!(
            hits.hit(3, 42),
            Some(&HitTarget::Button(Box::new(Lens::Apprentice.go_action())))
        );
        assert_eq!(
            hits.hit(3, 43),
            Some(&HitTarget::Button(Box::new(Action::Apprentice(
                crate::apprentice::ApprenticeCmd::Toggle
            ))))
        );
        // Traffic is no longer the active row; the arrows reach the block.
        assert!(rows[2].starts_with("  Traffic"));
        assert_eq!(r.stops().last(), Some(&Stop::Lens(Lens::Apprentice)));
    }

    #[test]
    fn the_apprentice_block_says_its_state_in_words() {
        for (tier, want) in [
            (RailTier::T2, "  ● T2 · local"),
            (RailTier::Off, "  ○ off"),
            (RailTier::Halted, "  ○ halted"),
        ] {
            let (rows, _) = draw(&with_apprentice(0, tier, 0), 44);
            assert_eq!(rows[43].trim_end(), want, "{tier:?}");
        }
        let mut r = with_apprentice(0, RailTier::T1, 0);
        r.apprentice = r.apprentice.map(|a| RailApprentice { remote: true, ..a });
        let (rows, _) = draw(&r, 44);
        assert_eq!(rows[43].trim_end(), "  ● T1 · remote");
    }

    #[test]
    fn the_apprentice_block_folds_before_the_bench_label_goes() {
        let r = with_apprentice(3, RailTier::T1, 2);
        let mut folded_seen = false;
        for h in 10..=44u16 {
            let (rows, _) = draw(&r, h);
            let folded = rows.iter().any(|l| l.starts_with("  ● Apprentice"));
            let full = rows.iter().any(|l| l.starts_with("  Apprentice"));
            let bench_label = rows.iter().any(|l| l.trim() == "Bench");
            let lens_rows = rows
                .iter()
                .filter(|l| Lens::top().any(|x| l.contains(x.title())))
                .count();
            assert_eq!(lens_rows, 6, "h={h}: lens rows never drop\n{rows:#?}");
            if full {
                assert!(
                    bench_label,
                    "h={h}: the fold goes before the label\n{rows:#?}"
                );
            }
            folded_seen |= folded;
        }
        assert!(folded_seen, "some height folds the block");
        // Every height draws without a panic.
        for h in 0..=44u16 {
            let _ = draw(&r, h);
        }
    }

    fn draw(r: &Rail, h: u16) -> (Vec<String>, HitMap) {
        let area = Rect::new(0, 0, 17, h);
        let mut buf = Buffer::empty(area);
        let mut hits = HitMap::new();
        render_entries(
            r,
            &super::super::bars::BarLayout::default(),
            None,
            area,
            &mut buf,
            &mut hits,
            &Theme::default(),
        );
        let rows = (0..h)
            .map(|y| {
                (0..17)
                    .map(|x| buf[(x, y)].symbol().to_owned())
                    .collect::<String>()
            })
            .collect();
        (rows, hits)
    }

    /// The title is the first row, whatever page is under it, and one press
    /// target from edge to edge.
    #[test]
    fn the_title_stands_over_the_entries() {
        let area = Rect::new(0, 0, 22, 12);
        let mut buf = Buffer::empty(area);
        let mut hits = HitMap::new();
        let bars = super::super::bars::BarLayout::default();
        let theme = Theme::default();
        render(&rail(0), &bars, None, area, &mut buf, &mut hits, &theme);
        let row = |y: u16| -> String { (0..22).map(|x| buf[(x, y)].symbol()).collect() };
        assert_eq!(row(0).trim_end(), " Traffic ▾");
        assert_eq!(row(1).trim_end(), " ◆ temporary");
        for x in [0, 21] {
            assert_eq!(
                hits.hit(x, 0),
                Some(&super::super::context_line::title_press())
            );
        }
    }

    #[test]
    fn mock_1_rows_at_44_rows() {
        let mut r = rail(0);
        r.lenses[0].1 = Some(20);
        r.lenses[2].1 = Some(1);
        let (rows, _) = draw(&r, 44);
        assert_eq!(rows[0], " ◆ temporary     ");
        assert_eq!(rows[1].trim(), "");
        assert_eq!(rows[2], "▸ Traffic     20 ");
        assert_eq!(rows[3], "  Held         0 ");
        assert_eq!(rows[4], "  Map          1 ");
        assert_eq!(rows[7], "  Jobs         0 ");
        assert_eq!(rows[8].trim(), "");
        assert_eq!(rows[9], "  Bench          ");
        assert_eq!(rows[10], "  Recast       0 ");
        assert_eq!(rows[11], "  Ritual       0 ");
        assert_eq!(rows[12], "  Scanner      0 ");
        // F3: no proxy block under the bench.
        assert!(rows[13..].iter().all(|l| l.trim().is_empty()), "{rows:#?}");
    }

    #[test]
    fn the_bench_is_one_row_per_tool_with_its_count() {
        let mut r = rail(12);
        r.active_bench = Some(1);
        r.active_lens = None;
        let (rows, hits) = draw(&r, 44);
        // However many items a tool holds, it has one row.
        assert_eq!(rows[10], "  Recast      12 ");
        assert_eq!(rows[11], "▸ Ritual       0 ");
        assert_eq!(rows[12], "  Scanner      0 ");
        assert_eq!(rows[13].trim(), "");
        for (i, y) in (10..13).enumerate() {
            assert_eq!(
                hits.hit(3, y),
                Some(&HitTarget::Button(Box::new(Action::Shell(
                    super::super::quick_menu::ShellCmd::Bench(i)
                ))))
            );
        }
        // Lens row 2 is no longer active.
        assert!(rows[2].starts_with("  Traffic"));
        // Nothing else is listed under the label: no item, no placeholder.
        let listed = rows[10..44].iter().filter(|l| !l.trim().is_empty()).count();
        assert_eq!(listed, 3, "{rows:#?}");
    }

    /// A zero count is `text_disabled`, as on a lens row; a real count is
    /// `text`.
    #[test]
    fn an_empty_bench_tool_shows_a_disabled_zero() {
        let mut r = rail(2);
        r.active_lens = None;
        let area = Rect::new(0, 0, 17, 44);
        let mut buf = Buffer::empty(area);
        let theme = Theme::default();
        let layout = super::super::bars::BarLayout::default();
        render_entries(
            &r,
            &layout,
            None,
            area,
            &mut buf,
            &mut HitMap::new(),
            &theme,
        );
        assert_eq!(buf[(15, 10)].fg, theme.text, "Recast 2");
        assert_eq!(buf[(15, 11)].fg, theme.text_disabled, "Ritual 0");
    }

    /// The Bench rows are fixed: the spacers give way so all three stay
    /// whole at every height the shell draws the rail at (16 rows less the
    /// status line and a tip strip).
    #[test]
    fn every_bench_row_fits_down_to_the_smallest_terminal() {
        for apprentice in [false, true] {
            for h in 12..=44u16 {
                let r = if apprentice {
                    with_apprentice(1, RailTier::T1, 0)
                } else {
                    rail(1)
                };
                let (rows, _) = draw(&r, h);
                for name in ["Recast", "Ritual", "Scanner"] {
                    assert_eq!(
                        rows.iter()
                            .filter(|l| l.trim_start_matches('▸').trim_start().starts_with(name))
                            .count(),
                        1,
                        "h={h} apprentice={apprentice}: {name}\n{rows:#?}"
                    );
                }
            }
        }
    }

    #[test]
    fn give_way_keeps_every_lens_row_down_to_the_minimum() {
        for h in 1..=44u16 {
            let (rows, _) = draw(&rail(5), h);
            let lens_rows = rows
                .iter()
                .filter(|l| Lens::top().any(|x| l.contains(x.title())))
                .count();
            assert_eq!(lens_rows, 6.min(usize::from(h.saturating_sub(1))), "h={h}");
        }
    }

    /// F3: the rail has no proxy block at any height; Held stays reachable
    /// from the top bar (`#stats/held`) and the lens row.
    #[test]
    fn the_rail_has_no_proxy_block() {
        for h in 1..=44u16 {
            let (rows, hits) = draw(&with_apprentice(0, RailTier::T1, 0), h);
            assert!(
                !rows
                    .iter()
                    .any(|l| l.contains("Proxy") || l.contains("Intercept")),
                "h={h}\n{rows:#?}"
            );
            for y in 0..h {
                assert_ne!(
                    hits.hit(5, y),
                    Some(&HitTarget::Button(Box::new(Action::Intercept(
                        crate::action::InterceptCmd::ShowIntercept
                    )))),
                    "h={h} y={y}"
                );
            }
        }
        let (_, hits) = draw(&rail(0), 44);
        assert_eq!(
            hits.hit(2, 0),
            Some(&HitTarget::Button(Box::new(Action::ProjectOpen)))
        );
    }

    #[test]
    fn arrows_walk_lenses_then_the_bench() {
        let r = rail(0);
        assert_eq!(r.step(1), Some(Stop::Lens(Lens::Held)));
        assert_eq!(r.step(-1), Some(Stop::Lens(Lens::Traffic)));
        assert_eq!(r.step(6), Some(Stop::Bench(0)));
        assert_eq!(r.step(100), Some(Stop::Bench(2)));
        assert_eq!(
            r.action(Stop::Bench(1)),
            Some(Action::Shell(super::super::quick_menu::ShellCmd::Bench(1)))
        );
        assert_eq!(r.action(Stop::Bench(5)), None);
    }

    /// U5 review: every lens row carries a count; `0` and an unknown `–`
    /// are `text_disabled`, a real count is `text`.
    #[test]
    fn every_lens_row_has_a_count_zero_and_unknown_disabled() {
        let mut r = rail(0);
        r.lenses[0].1 = Some(20);
        r.lenses[3].1 = None;
        r.active_lens = None;
        let area = Rect::new(0, 0, 17, 44);
        let mut buf = Buffer::empty(area);
        let theme = Theme::default();
        let layout = super::super::bars::BarLayout::default();
        render_entries(
            &r,
            &layout,
            None,
            area,
            &mut buf,
            &mut HitMap::new(),
            &theme,
        );
        let row = |y: u16| (0..17).map(|x| buf[(x, y)].symbol()).collect::<String>();
        assert_eq!(row(2), "  Traffic     20 ");
        assert_eq!(row(5), "  Findings     – ");
        assert_eq!(row(6), "  Signals      0 ");
        assert_eq!(buf[(15, 5)].fg, theme.text_disabled, "unknown");
        assert_eq!(buf[(15, 6)].fg, theme.text_disabled, "zero");
        assert_eq!(buf[(15, 2)].fg, theme.text, "a count");
    }
}
