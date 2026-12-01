//! The lens shell's **rail** (`docs/ux/shell.md` L10, U5; brief mock 1):
//! the left column of the three-column form (`W` ≥ 150), 17 cells plus
//! its `│` separator, full height above the status line.
//!
//! ```text
//!  ◆ temporary       row 0: the project, on `surface` (click: Open project…)
//!                    (blank, beside the list's column header)
//! ▸ Traffic     20   the lenses, counts right-aligned (`0`, unknown `–`: text_disabled)
//!   Held         0
//!   …
//!                    (two blank rows)
//!   Bench            label (text_muted)
//! ▸ /api/v1/cart 3   work in progress; empty: `nothing pinned`
//!                    fill
//! ▸ Apprentice   2   the bottom-placed lens (AP3): handoffs that need you
//!   ● T1 · local     state dot in the tier colour, tier, `local` / `remote`
//!                    (two blank rows)
//!   Proxy            label (text_muted)
//!   ● 127.0.0.1      `●` in `ok`
//!     :8080
//!   Intercept off    `Intercept on · N` in warn bold
//! ```
//!
//! Exactly one row is active (the shown lens, or for a Recast / Ritual /
//! Scanner tab its bench item): `selection` background, bold, `▸`; the
//! `▸` is `accent` only while the rail has focus (L6). In 16 colours and
//! `none` the band is reverse video only while the rail has focus.
//!
//! The model ([`Rail`]) is built from state by the app (counts the state
//! already keeps; nothing is queried or counted here); [`render`] is pure
//! and records one hit target per row, each running a palette action: a
//! lens row `Go to <lens>`, a bench item its tab, the project row Open
//! project…, the proxy block Go to Held (never the intercept toggle).
//!
//! **Give-way** when the terminal is short (L10): the spacer rows, bench
//! rows down to one (then `+N more`), the Apprentice block's state row
//! folds into its name row (`● Apprentice 2`, AP3), the `Proxy` label, then
//! the proxy block shrinks to `● Intercept off`. The lens rows never drop.

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};

use super::lens::Lens;
use crate::action::{Action, InterceptCmd};
use crate::hit::{HitMap, HitTarget};
use crate::theme::Theme;
use crate::tools::BenchItem;
use crate::ui::{ellipsize, width};

/// Most cells the project name takes on row 0 (L10).
pub const PROJECT_MAX: u16 = 15;

/// The layout-note slot of the rail's rectangle (the app reads it for the
/// wheel over the bench).
pub const RAIL_NOTE: usize = usize::MAX - 7;

/// The rail's session state (L10: hidden per session; no `[ui]` key).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RailState {
    /// `shell.rail_toggle` hid it.
    pub hidden: bool,
    /// It has focus (Tab order rail → list → exchange).
    pub focused: bool,
    /// Bench rows scrolled away.
    pub bench_scroll: usize,
    /// Where it was drawn last frame (`None`: not drawn).
    pub area: Option<Rect>,
}

/// The rail's model: what it shows, from state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rail {
    /// The project name (hidden-character safe), empty for none.
    pub project: String,
    /// The lenses with their live counts (`None`: not counted yet).
    pub lenses: Vec<(Lens, Option<u64>)>,
    /// The shown lens, when the active tool has one.
    pub active_lens: Option<Lens>,
    /// The bench (L10 order: Recast tabs, Ritual attacks, Scanner tasks).
    pub bench: Vec<BenchItem>,
    /// The bench item shown now (an index into [`Self::bench`]).
    pub active_bench: Option<usize>,
    /// Bench rows scrolled away (the wheel over the bench).
    pub bench_scroll: usize,
    /// The proxy listener (`127.0.0.1:8080`).
    pub listener: String,
    /// The listener accepts connections.
    pub listening: bool,
    /// Intercept is on.
    pub intercept: bool,
    /// Items in the intercept queue.
    pub pending: usize,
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
    /// A bench item.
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

    /// The active row: the shown bench item, else the shown lens.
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

/// How many rows each part of the rail gets in `height` rows (give-way).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Plan {
    top_blank: u16,
    mid_blank: u16,
    bench_label: bool,
    bench_rows: u16,
    proxy_label: bool,
    /// 3: `● host` / `:port` / intercept; 1: `● Intercept off`.
    block: u16,
    /// The Apprentice block: 2 (name, state), 1 (folded), 0 (none).
    app: u16,
    /// Blank rows between the Apprentice block and the Proxy label.
    app_gap: u16,
}

impl Plan {
    fn fixed(&self, lenses: u16) -> u16 {
        1 + self.top_blank
            + lenses
            + self.mid_blank
            + u16::from(self.bench_label)
            + self.app
            + self.app_gap
            + u16::from(self.proxy_label)
            + self.block
    }
}

/// The give-way plan for `height` rows with `lenses` lens rows and
/// `items` bench items (L10).
fn plan(height: u16, lenses: u16, items: usize, apprentice: bool) -> Plan {
    let mut p = Plan {
        top_blank: 1,
        mid_blank: 2,
        bench_label: true,
        bench_rows: 1,
        proxy_label: true,
        block: 3,
        app: if apprentice { 2 } else { 0 },
        app_gap: if apprentice { 2 } else { 0 },
    };
    let fits = |p: &Plan| p.fixed(lenses) + p.bench_rows <= height;
    let steps: [fn(&mut Plan); 12] = [
        |p| p.mid_blank = 1,
        |p| p.app_gap = p.app_gap.min(1),
        |p| p.top_blank = 0,
        |p| p.app_gap = 0,
        // AP3: the state row folds into the name row before the Proxy
        // label gives way.
        |p| p.app = p.app.min(1),
        |p| p.proxy_label = false,
        |p| p.mid_blank = 0,
        |p| p.block = 1,
        |p| p.bench_label = false,
        |p| p.bench_rows = 0,
        |p| p.block = 0,
        |p| p.app = 0,
    ];
    for step in steps {
        if fits(&p) {
            break;
        }
        step(&mut p);
    }
    // The bench takes the fill (what is left after the fixed rows).
    if p.bench_rows > 0 {
        p.bench_rows = height.saturating_sub(p.fixed(lenses)).max(1);
    }
    let _ = items;
    p
}

/// Draws `rail` into `area` (the rail's 17 columns, rows 0..h-2) and
/// records its hit targets. Pure.
pub fn render(rail: &Rail, area: Rect, buf: &mut Buffer, hits: &mut HitMap, theme: &Theme) {
    if area.width == 0 || area.height == 0 {
        return;
    }
    buf.set_style(area, theme.base());
    hits.note(RAIL_NOTE, 0, crate::hit::LayoutNote::Area(area));
    let lenses = u16::try_from(rail.lenses.len()).unwrap_or(u16::MAX);
    let p = plan(
        area.height,
        lenses,
        rail.bench.len(),
        rail.apprentice.is_some(),
    );
    let mut y = area.y;
    let bottom = area.bottom();
    let row = |y: u16| Rect::new(area.x, y, area.width, 1);

    // Row 0: ` ◆ project` on `surface`.
    let top = row(y);
    buf.set_style(top, Style::default().bg(theme.surface).fg(theme.text));
    let name = ellipsize(&rail.project, PROJECT_MAX.min(area.width.saturating_sub(3)));
    let line = Line::from(vec![
        Span::styled(" ◆ ", theme.muted()),
        Span::styled(name, Style::default().fg(theme.text_muted)),
    ]);
    buf.set_line(area.x, y, &line, area.width);
    hits.push(top, HitTarget::Button(Box::new(Action::ProjectOpen)));
    y = y.saturating_add(1).saturating_add(p.top_blank);

    // The lenses.
    for (lens, count) in &rail.lenses {
        if y >= bottom {
            return;
        }
        let active = rail.active() == Some(Stop::Lens(*lens));
        // L10: every lens row has a count; `0` and an unknown `–` (not
        // counted yet) are both `text_disabled`.
        let count = Some(count.map_or_else(
            || (UNKNOWN_COUNT.to_owned(), true),
            |n| (n.to_string(), n == 0),
        ));
        draw_row(
            lens.title(),
            count,
            active,
            rail.focused,
            row(y),
            buf,
            theme,
        );
        hits.push(row(y), HitTarget::Button(Box::new(lens.go_action())));
        y += 1;
    }
    y = y.saturating_add(p.mid_blank);

    // The bench.
    if p.bench_label && y < bottom {
        buf.set_line(
            area.x,
            y,
            &Line::from(Span::styled("  Bench", theme.muted())),
            area.width,
        );
        y += 1;
    }
    let block_rows = u16::from(p.proxy_label) + p.block;
    let app_rows = p.app + p.app_gap;
    let bench_end = bottom.saturating_sub(block_rows + app_rows);
    if p.bench_rows > 0 && y < bench_end {
        if rail.bench.is_empty() {
            buf.set_line(
                area.x,
                y,
                &Line::from(Span::styled(
                    "  nothing pinned",
                    Style::default().fg(theme.text_disabled),
                )),
                area.width,
            );
        } else {
            let rows = usize::from(bench_end - y);
            let n = rail.bench.len();
            let scroll = rail.bench_scroll.min(n.saturating_sub(1));
            // QA-1800: a group heading takes a row of its own, so count
            // rows, not items, when deciding what fits and `+N more`.
            let cost = |item: &BenchItem| 1 + usize::from(item.heading.is_some());
            let rest = rail.bench.iter().skip(scroll);
            let more = rest.clone().map(cost).sum::<usize>() > rows;
            let budget = if more { rows.saturating_sub(1) } else { rows };
            let mut used = 0;
            let shown = rest
                .take_while(|item| {
                    used += cost(item);
                    used <= budget
                })
                .count();
            for (i, item) in rail.bench.iter().enumerate().skip(scroll).take(shown) {
                if y >= bench_end {
                    break;
                }
                // Q3 (recast.md §B.5): a group is a muted heading (`▼ name`
                // expanded, `▶ (3) name` collapsed, the glyph in the
                // heading) with its members indented under it, in order; a
                // click on the heading shows its item and collapses or
                // expands the group.
                if let Some(head) = &item.heading {
                    let name = ellipsize(head, area.width.saturating_sub(3));
                    buf.set_line(
                        area.x,
                        y,
                        &Line::from(Span::styled(format!("  {name}"), theme.muted())),
                        area.width,
                    );
                    hits.push(
                        row(y),
                        HitTarget::Button(Box::new(Action::Shell(
                            super::quick_menu::ShellCmd::BenchHeading(i),
                        ))),
                    );
                    y += 1;
                    if y >= bench_end {
                        break;
                    }
                }
                let active = rail.active() == Some(Stop::Bench(i));
                let state = item.state.clone().map(|s| (s, false));
                let indent = if item.member { "  " } else { "" };
                let mark = if item.marked { "+ " } else { "" };
                let title = format!("{indent}{mark}{}", item.title);
                draw_row(&title, state, active, rail.focused, row(y), buf, theme);
                // The tutorial's scan step lights a scan task here (Q7).
                if matches!(item.open, Action::Scanner(_)) {
                    hits.name(row(y), crate::tutorial::anchor::Region::ScanActivity);
                }
                hits.push(
                    row(y),
                    HitTarget::Button(Box::new(Action::Shell(super::quick_menu::ShellCmd::Bench(
                        i,
                    )))),
                );
                y += 1;
            }
            if more && y < bench_end {
                let left = n - scroll - shown;
                buf.set_line(
                    area.x,
                    y,
                    &Line::from(Span::styled(format!("  +{left} more"), theme.muted())),
                    area.width,
                );
                // QA-1802 (L10 as built): the Space menu's `bench` row is a
                // jump (it focuses this rail), so `+N more` opens the menu
                // that lists every bench item: the navigation menu (Q1).
                hits.push(
                    row(y),
                    HitTarget::Button(Box::new(Action::Shell(super::quick_menu::ShellCmd::GoMenu))),
                );
            }
        }
    }

    // The Apprentice block, above the proxy block (AP3); never over a lens
    // row (they never drop).
    if let Some(app) = rail.apprentice.filter(|_| p.app > 0) {
        let top = bottom.saturating_sub(block_rows + app_rows);
        if top >= y && top < bottom {
            draw_apprentice(rail, app, p.app, top, area, buf, hits, theme);
        }
    }

    // The proxy block, at the bottom.
    let mut y = bottom.saturating_sub(block_rows);
    let block = Rect::new(area.x, y, area.width, block_rows);
    if p.proxy_label {
        buf.set_line(
            area.x,
            y,
            &Line::from(Span::styled("  Proxy", theme.muted())),
            area.width,
        );
        y += 1;
    }
    let dot = if rail.listening {
        Span::styled("●", Style::default().fg(theme.ok))
    } else {
        Span::styled("○", theme.muted())
    };
    let intercept = if rail.intercept {
        Span::styled(
            format!("Intercept on · {}", rail.pending),
            Style::default().fg(theme.warn).add_modifier(Modifier::BOLD),
        )
    } else {
        Span::styled("Intercept off", Style::default().fg(theme.text))
    };
    // `Intercept on · N` is wider than the indent leaves: the indent gives
    // way first, never the count.
    let indent = " ".repeat(usize::from(
        2u16.min(area.width.saturating_sub(width(&intercept.content))),
    ));
    let clean = crate::tools::proxy::columns::clean(&rail.listener);
    let (host, port) = match clean.rfind(':') {
        Some(i) if !clean.ends_with(']') => (
            clean.get(..i).unwrap_or_default().to_owned(),
            clean.get(i..).unwrap_or_default().to_owned(),
        ),
        _ => (clean.clone(), String::new()),
    };
    let room = area.width.saturating_sub(4);
    if p.block >= 3 {
        let lines = [
            Line::from(vec![
                Span::raw("  "),
                dot,
                Span::raw(" "),
                Span::styled(ellipsize(&host, room), Style::default().fg(theme.text)),
            ]),
            Line::from(vec![
                Span::raw("    "),
                Span::styled(ellipsize(&port, room), Style::default().fg(theme.text)),
            ]),
            Line::from(vec![Span::raw(indent), intercept]),
        ];
        for l in lines {
            if y < bottom {
                buf.set_line(area.x, y, &l, area.width);
            }
            y += 1;
        }
    } else if p.block == 1 && y < bottom {
        let l = Line::from(vec![Span::raw("  "), dot, Span::raw(" "), intercept]);
        buf.set_line(area.x, y, &l, area.width);
    }
    if block.height > 0 {
        hits.push(
            block,
            HitTarget::Button(Box::new(Action::Intercept(InterceptCmd::ShowIntercept))),
        );
    }
}

/// A lens count not known yet (the engine has not counted it): `–`.
pub const UNKNOWN_COUNT: &str = "–";
/// The Apprentice block from row `y`: `rows` 2 draws the name row and the
/// state row, 1 the folded `● Apprentice 2`. The name row runs Go to
/// Apprentice; the state row opens the window.
#[allow(clippy::too_many_arguments)] // one call site; the parts are the layout
fn draw_apprentice(
    rail: &Rail,
    app: RailApprentice,
    rows: u16,
    y: u16,
    area: Rect,
    buf: &mut Buffer,
    hits: &mut HitMap,
    theme: &Theme,
) {
    let row = |y: u16| Rect::new(area.x, y, area.width, 1);
    let active = rail.active() == Some(Stop::Lens(Lens::Apprentice));
    // What needs the user: the handoffs, and what waits in the run panel.
    let needs = app.needs + app.run.map_or(0, |r| r.waiting);
    let count = Some((needs.to_string(), needs == 0));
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
    if y >= area.bottom() {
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

    fn rail(items: usize) -> Rail {
        Rail {
            project: "temporary".into(),
            lenses: Lens::top().map(|l| (l, Some(0))).collect(),
            active_lens: Some(Lens::Traffic),
            bench: (0..items)
                .map(|i| BenchItem {
                    title: format!("/item/{i}"),
                    state: (i == 0).then(|| "↻".to_owned()),
                    open: Action::RecastSelectTab(i),
                    heading: None,
                    member: false,
                    marked: false,
                })
                .collect(),
            active_bench: None,
            bench_scroll: 0,
            listener: "127.0.0.1:8080".into(),
            listening: true,
            intercept: false,
            pending: 0,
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
        assert_eq!(rows[36], "▸ Apprentice   2 ");
        assert_eq!(rows[37], "  ● T1 · local   ");
        assert_eq!(rows[38].trim(), "");
        assert_eq!(rows[39].trim(), "");
        assert_eq!(rows[40], "  Proxy          ");
        assert_eq!(
            hits.hit(3, 36),
            Some(&HitTarget::Button(Box::new(Lens::Apprentice.go_action())))
        );
        assert_eq!(
            hits.hit(3, 37),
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
            assert_eq!(rows[37].trim_end(), want, "{tier:?}");
        }
        let mut r = with_apprentice(0, RailTier::T1, 0);
        r.apprentice = r.apprentice.map(|a| RailApprentice { remote: true, ..a });
        let (rows, _) = draw(&r, 44);
        assert_eq!(rows[37].trim_end(), "  ● T1 · remote");
    }

    #[test]
    fn the_apprentice_block_folds_before_the_proxy_label_goes() {
        let r = with_apprentice(3, RailTier::T1, 2);
        let mut folded_seen = false;
        for h in 10..=44u16 {
            let (rows, _) = draw(&r, h);
            let folded = rows.iter().any(|l| l.starts_with("  ● Apprentice"));
            let full = rows.iter().any(|l| l.starts_with("  Apprentice"));
            let proxy_label = rows.iter().any(|l| l.trim() == "Proxy");
            let lens_rows = rows
                .iter()
                .filter(|l| Lens::top().any(|x| l.contains(x.title())))
                .count();
            assert_eq!(lens_rows, 6, "h={h}: lens rows never drop\n{rows:#?}");
            if full {
                assert!(
                    proxy_label,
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
        render(r, area, &mut buf, &mut hits, &Theme::default());
        let rows = (0..h)
            .map(|y| {
                (0..17)
                    .map(|x| buf[(x, y)].symbol().to_owned())
                    .collect::<String>()
            })
            .collect();
        (rows, hits)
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
        assert_eq!(rows[9].trim(), "");
        assert_eq!(rows[10], "  Bench          ");
        assert_eq!(rows[11], "  nothing pinned ");
        assert_eq!(rows[40], "  Proxy          ");
        assert_eq!(rows[41], "  ● 127.0.0.1    ");
        assert_eq!(rows[42], "    :8080        ");
        assert_eq!(rows[43], "  Intercept off  ");
    }

    #[test]
    fn bench_items_list_with_their_state_and_overflow() {
        let mut r = rail(3);
        r.active_bench = Some(1);
        r.active_lens = None;
        let (rows, hits) = draw(&r, 44);
        assert_eq!(rows[11], "  /item/0      ↻ ");
        assert_eq!(rows[12], "▸ /item/1        ");
        let b = hits.hit(3, 12);
        assert_eq!(
            b,
            Some(&HitTarget::Button(Box::new(Action::Shell(
                super::super::quick_menu::ShellCmd::Bench(1)
            ))))
        );
        // Lens row 2 is no longer active.
        assert!(rows[2].starts_with("  Traffic"));
        // Short: the bench shows what fits and `+N more`.
        let r = rail(40);
        let (rows, _) = draw(&r, 30);
        assert!(
            rows.iter().any(|l| l.trim_start().starts_with('+')),
            "{rows:#?}"
        );
    }

    /// QA-1800: a Q3 group heading takes a bench row; the bench must still
    /// say `+N more` when that pushes an item out, never drop it silently.
    #[test]
    fn a_group_heading_never_hides_a_bench_item_without_more() {
        for n in 1..=12usize {
            for h in 16..=44u16 {
                let mut r = rail(n);
                r.bench[0].heading = Some("▼ login flow".into());
                r.bench[0].member = true;
                if n > 1 {
                    r.bench[1].member = true;
                }
                let (rows, _) = draw(&r, h);
                let drawn = (0..n)
                    .filter(|i| {
                        rows.iter()
                            .any(|l| l.trim_start().starts_with(&format!("/item/{i} ")))
                    })
                    .count();
                let more = rows.iter().any(|l| l.trim_start().starts_with('+'));
                assert!(
                    drawn == n || more,
                    "n={n} h={h}: {drawn} drawn, no +N more\n{rows:#?}"
                );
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
        // 15 rows (60×16): the proxy block is still there, in some form.
        let (rows, _) = draw(&rail(5), 15);
        assert!(
            rows.iter().any(|l| l.contains("Intercept off")),
            "{rows:#?}"
        );
    }

    #[test]
    fn the_proxy_block_opens_held_never_the_toggle() {
        let (_, hits) = draw(&rail(0), 44);
        for y in 40..44 {
            assert_eq!(
                hits.hit(5, y),
                Some(&HitTarget::Button(Box::new(Action::Intercept(
                    InterceptCmd::ShowIntercept
                ))))
            );
        }
        assert_eq!(
            hits.hit(2, 0),
            Some(&HitTarget::Button(Box::new(Action::ProjectOpen)))
        );
    }

    #[test]
    fn arrows_walk_lenses_then_the_bench() {
        let r = rail(2);
        assert_eq!(r.step(1), Some(Stop::Lens(Lens::Held)));
        assert_eq!(r.step(-1), Some(Stop::Lens(Lens::Traffic)));
        assert_eq!(r.step(6), Some(Stop::Bench(0)));
        assert_eq!(r.step(100), Some(Stop::Bench(1)));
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
        render(&r, area, &mut buf, &mut HitMap::new(), &theme);
        let row = |y: u16| (0..17).map(|x| buf[(x, y)].symbol()).collect::<String>();
        assert_eq!(row(2), "  Traffic     20 ");
        assert_eq!(row(5), "  Findings     – ");
        assert_eq!(row(6), "  Signals      0 ");
        assert_eq!(buf[(15, 5)].fg, theme.text_disabled, "unknown");
        assert_eq!(buf[(15, 6)].fg, theme.text_disabled, "zero");
        assert_eq!(buf[(15, 2)].fg, theme.text, "a count");
    }

    #[test]
    fn intercept_on_reads_warn_with_the_count() {
        let mut r = rail(0);
        r.intercept = true;
        r.pending = 3;
        let (rows, _) = draw(&r, 44);
        assert_eq!(rows[43], " Intercept on · 3");
    }
}
