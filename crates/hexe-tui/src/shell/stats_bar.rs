//! The lens shell's top stats bar (`docs/design/lens-shell-bench-statsbar.md`
//! Part 2): the entries of the panel above the rail and the body
//! ([`super::top_panel`] says how many rows it has), left to right
//!
//! ```text
//!  intercept on │ held 3 │ 1.2 Mb/s ▁▁▂▃▅▇▅▃▂▁… │ ram 182 MB ▂▂▃… │ findings 4 · 2 new │ ◆ acme-shop │ 14:07
//! ```
//!
//! **Sampling.** [`StatsBar::sample`] runs once a second on the app's
//! timer (`AppState::tick`): it takes the proxy's byte totals, hexe's
//! resident memory, the scanner issue counts and the wall clock, pushes one
//! value into each fixed 60-slot [`Ring`], and says whether anything the bar
//! draws changed. Only then does the app redraw, so an idle app with steady
//! numbers draws nothing on the timer.
//!
//! **Rendering** ([`render`]) reads the rings' derived [`Shown`] values and
//! nothing else: no lock, no I/O. Segments are fitted to the width from
//! their real cell widths: while the row does not fit, the RAM sparkline,
//! the traffic sparkline, the clock, RAM and the project name go, in that
//! order; intercept, held, the traffic number and findings always stay
//! (the findings' `· M new` shortens to `+M` before anything of theirs is
//! cut).

use std::time::{Duration, Instant, SystemTime};

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::Style;
use ratatui::text::Span;

use hexe_core::tree::BarEdge;

use super::bars::BarLayout;
use super::glyphs::{Glyph, Glyphs};
use crate::action::{Action, InterceptCmd};
use crate::hit::{HitMap, LayoutNote};
use crate::theme::Theme;
use crate::ui::roles::bar::{BarItem, Form};

/// Samples kept per ring (about the last minute).
pub const RING: usize = 60;
/// Cells of a sparkline.
pub const SPARK_CELLS: usize = 20;
/// Samples per sparkline cell (their mean is drawn).
const PER_CELL: usize = RING / SPARK_CELLS;
/// How often the bar samples.
pub const SAMPLE_EVERY: Duration = Duration::from_secs(1);
/// The [`crate::ui::SCREEN_NOTE`] slot carrying the findings segment's
/// cells (the findings menu opens under them).
pub const FINDINGS_SLOT: usize = 18;
/// Cells the project name may take.
const PROJECT_MAX: u16 = 24;
/// Bytes in a displayed megabyte (`ram N MB`): decimal, like the
/// megabits of the throughput segment.
const MB: u64 = 1_000_000;

/// A fixed ring of the last [`RING`] samples; the oldest is overwritten.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ring {
    buf: [u64; RING],
    /// Where the next sample goes.
    next: usize,
    /// How many slots hold a sample (at most [`RING`]).
    len: usize,
}

impl Default for Ring {
    fn default() -> Self {
        Self {
            buf: [0; RING],
            next: 0,
            len: 0,
        }
    }
}

impl Ring {
    /// Adds `v`, overwriting the oldest sample once full.
    pub fn push(&mut self, v: u64) {
        if let Some(slot) = self.buf.get_mut(self.next) {
            *slot = v;
        }
        self.next = (self.next + 1) % RING;
        self.len = (self.len + 1).min(RING);
    }

    /// How many samples it holds.
    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.len
    }

    /// The samples, oldest first.
    pub fn samples(&self) -> impl Iterator<Item = u64> + '_ {
        let start = (self.next + RING - self.len) % RING;
        (0..self.len).filter_map(move |i| self.buf.get((start + i) % RING).copied())
    }

    /// The largest sample (0 when empty).
    pub fn max(&self) -> u64 {
        self.samples().max().unwrap_or(0)
    }

    /// The sparkline levels (0 to 7): cell `c` is the mean of three
    /// samples of the last minute, newest at the right, scaled to the
    /// ring's maximum. Cells with no sample yet are level 0.
    pub fn cells(&self) -> [u8; SPARK_CELLS] {
        let mut out = [0u8; SPARK_CELLS];
        let max = u128::from(self.max());
        if max == 0 {
            return out;
        }
        // Slot `RING - len + i` holds the i-th oldest sample.
        let first = RING - self.len;
        let mut sums = [(0u128, 0u128); SPARK_CELLS];
        for (i, v) in self.samples().enumerate() {
            let cell = (first + i) / PER_CELL;
            if let Some((sum, n)) = sums.get_mut(cell) {
                *sum += u128::from(v);
                *n += 1;
            }
        }
        for (level, (sum, n)) in out.iter_mut().zip(sums) {
            if n == 0 {
                continue;
            }
            // Rounded mean / max × 7.
            let scaled = (sum * 7 * 2 + max * n) / (max * n * 2);
            *level = u8::try_from(scaled.min(7)).unwrap_or(7);
        }
        out
    }
}

/// One reading of what the bar shows, taken by the app on the timer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Raw {
    /// Proxy client bytes `(up, down)` since the engine started.
    pub bytes: (u64, u64),
    /// hexe's resident bytes, when known.
    pub resident: Option<u64>,
    /// Scanner issues in the book.
    pub findings: usize,
    /// Of those, booked since the menu was last opened.
    pub unseen: usize,
    /// The book's newest entry (`seq`).
    pub newest_seq: u64,
    /// Proxy match-and-replace rules that are on (0 while paused; MR).
    pub rules: usize,
    /// Project proxy rules that are on but wait for consent (MR review).
    pub rules_waiting: usize,
    /// User extensions loaded in HEXE's browser (BX-E).
    pub ext: usize,
    /// An upstream proxy can be used; `true`: the last try failed.
    pub upstream: Option<bool>,
}

/// The chip's action: Settings › Upstream proxy.
pub(crate) fn open_upstream() -> Action {
    Action::Settings(crate::action::SettingsCmd::GoSection(
        crate::config::schema::SectionId::UpstreamProxy,
    ))
}

/// What the bar draws, derived from the rings at the last sample.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Shown {
    /// Throughput in tenths of Mb/s.
    pub tenths: u64,
    /// The traffic sparkline's levels.
    pub traffic: [u8; SPARK_CELLS],
    /// Resident memory in MB (`None`: not known; no RAM segment).
    pub ram_mb: Option<u64>,
    /// The RAM sparkline's levels.
    pub ram: [u8; SPARK_CELLS],
    /// `HH:MM`, or `HH:MM UTC` without a local offset; `None` before the
    /// first sample.
    pub clock: Option<String>,
    /// Scanner issues.
    pub findings: usize,
    /// Of those, unseen.
    pub unseen: usize,
    /// The book's newest `seq` at the last reading.
    pub newest_seq: u64,
    /// Proxy match-and-replace rules that are on (MR): the `M&R n` chip.
    pub rules: usize,
    /// Project proxy rules that are on but wait for consent (MR review):
    /// the chip adds `· n waiting`.
    pub rules_waiting: usize,
    /// User extensions loaded in HEXE's running browser (BX-E): the
    /// `ext n` chip.
    pub ext: usize,
    /// The `via proxy` chip: an upstream proxy can be used; `true`: the
    /// last try failed.
    pub upstream: Option<bool>,
}

/// A fake reading source for tests (the bar under `cfg(test)` never reads
/// the engine, so snapshots do not depend on the machine).
#[cfg(test)]
#[derive(Debug, Default)]
pub struct TestFeed {
    /// Proxy bytes `(up, down)`.
    pub bytes: std::sync::Mutex<(u64, u64)>,
    /// Resident bytes.
    pub resident: std::sync::Mutex<Option<u64>>,
}

/// The bar's state in `AppState`.
#[derive(Debug, Default)]
pub struct StatsBar {
    /// When the next sample is due (`None`: the sampler is not running;
    /// it starts when the engine attaches).
    pub due: Option<Instant>,
    traffic: Ring,
    ram: Ring,
    /// The byte total and the time of the last sample.
    last: Option<(u64, Instant)>,
    /// What the bar draws.
    pub shown: Shown,
    /// The book's `newest_seq` when the findings menu was last opened
    /// (session only): entries after it are unseen.
    pub seen_seq: u64,
    /// Tests: the reading source (zeros and no RAM when unset).
    #[cfg(test)]
    pub feed: Option<std::sync::Arc<TestFeed>>,
}

impl StatsBar {
    /// Takes one sample at `now` (`clock` already formatted). True when
    /// anything the bar draws changed.
    pub fn sample(&mut self, raw: Raw, now: Instant, clock: String) -> bool {
        let total = raw.bytes.0.saturating_add(raw.bytes.1);
        let rate = match self.last {
            Some((before, at)) => bits_per_second(total.saturating_sub(before), now - at),
            None => 0,
        };
        self.last = Some((total, now));
        self.traffic.push(rate);
        if let Some(r) = raw.resident {
            self.ram.push(r);
        }
        let shown = Shown {
            tenths: rate.saturating_add(50_000) / 100_000,
            traffic: self.traffic.cells(),
            ram_mb: raw.resident.map(|r| r / MB),
            ram: self.ram.cells(),
            clock: Some(clock),
            findings: raw.findings,
            unseen: raw.unseen,
            newest_seq: raw.newest_seq,
            rules: raw.rules,
            rules_waiting: raw.rules_waiting,
            ext: raw.ext,
            upstream: raw.upstream,
        };
        let changed = shown != self.shown;
        self.shown = shown;
        changed
    }

    /// Takes new finding counts between samples (an issue notice). True
    /// when what the bar draws changed.
    pub fn set_findings(&mut self, findings: usize, unseen: usize, newest_seq: u64) -> bool {
        let changed = (self.shown.findings, self.shown.unseen) != (findings, unseen);
        self.shown.findings = findings;
        self.shown.unseen = unseen;
        self.shown.newest_seq = newest_seq;
        changed
    }

    /// The traffic ring (tests).
    #[cfg(test)]
    pub fn traffic(&self) -> &Ring {
        &self.traffic
    }
}

/// `bytes` over `elapsed` as bits per second (0 over no time).
pub fn bits_per_second(bytes: u64, elapsed: Duration) -> u64 {
    let ms = elapsed.as_millis();
    if ms == 0 {
        return 0;
    }
    let bits = u128::from(bytes) * 8 * 1000 / ms;
    u64::try_from(bits).unwrap_or(u64::MAX)
}

/// `HH:MM` of `wall` at `offset` seconds east of UTC; `HH:MM UTC` when the
/// local offset is not known.
pub fn clock(wall: SystemTime, offset: Option<i32>) -> String {
    let secs = wall
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let secs = i64::try_from(secs).unwrap_or(0) + i64::from(offset.unwrap_or(0));
    let day = secs.rem_euclid(86_400);
    let (h, m) = (day / 3600, day % 3600 / 60);
    match offset {
        Some(_) => format!("{h:02}:{m:02}"),
        None => format!("{h:02}:{m:02} UTC"),
    }
}

/// The calendar date of `wall` at `offset` seconds east of UTC as
/// `YYYY-MM-DD` (the UTC date when the local offset is not known).
pub fn date(wall: SystemTime, offset: Option<i32>) -> String {
    let offset = offset
        .and_then(|s| time::UtcOffset::from_whole_seconds(s).ok())
        .unwrap_or(time::UtcOffset::UTC);
    let d = time::OffsetDateTime::from(wall).to_offset(offset).date();
    format!("{:04}-{:02}-{:02}", d.year(), u8::from(d.month()), d.day())
}

/// The local UTC offset read once at startup, before any thread
/// ([`set_local_offset`]); `None` when it could not be read.
static LOCAL_OFFSET: std::sync::OnceLock<Option<i32>> = std::sync::OnceLock::new();

/// Records the local UTC offset (seconds east), read in `main` before the
/// runtime starts any thread (a later read fails on unix).
pub fn set_local_offset(offset: Option<i32>) {
    let _ = LOCAL_OFFSET.set(offset);
}

#[cfg(test)]
thread_local! {
    /// What [`local_offset`] answers on this test thread (UTC unless pinned).
    pub static TEST_OFFSET: std::cell::Cell<Option<i32>> = const { std::cell::Cell::new(Some(0)) };
}

/// The local UTC offset in seconds east, when known. Tests run on UTC.
pub fn local_offset() -> Option<i32> {
    #[cfg(test)]
    {
        TEST_OFFSET.get()
    }
    #[cfg(not(test))]
    {
        LOCAL_OFFSET.get().copied().flatten()
    }
}

/// A part of the bar that yields to fit, in [`DROP_ORDER`]: each is a
/// yield step of its entry ([`crate::ui::roles::bar`], ranked by its place
/// in that order).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Part {
    /// The RAM sparkline.
    RamSpark,
    /// The traffic sparkline.
    TrafficSpark,
    /// The clock.
    Clock,
    /// The RAM figure.
    Ram,
    /// The project name.
    Project,
}

/// The order parts yield in when the row is too narrow; then the
/// findings' `· M new` shortens to `+M`. Intercept, held, the traffic
/// number and findings never go.
pub const DROP_ORDER: [Part; 5] = [
    Part::RamSpark,
    Part::TrafficSpark,
    Part::Clock,
    Part::Ram,
    Part::Project,
];

/// The yield rank of `part` (its place in [`DROP_ORDER`], from 1).
fn rank(part: Part) -> u16 {
    DROP_ORDER
        .iter()
        .position(|p| *p == part)
        .map_or(0, |i| u16::try_from(i + 1).unwrap_or(u16::MAX))
}

/// The findings' `· M new` → `+M` step: after every part.
const RANK_SHORT_FINDINGS: u16 = 6;

/// Everything [`render`] draws, built by the app from state.
#[derive(Debug, Clone)]
pub struct Bar {
    /// Intercept is on.
    pub intercept: bool,
    /// Requests held by intercept.
    pub held: usize,
    /// The sampled values.
    pub shown: Shown,
    /// The project's display name (`None`: no project segment).
    pub project: Option<String>,
    /// The glyphs (plain: no sparklines).
    pub glyphs: Glyphs,
}

/// The sparkline of `levels` in a panel `rows` rows high, clear of what is
/// above and below it: three rows have air on both sides of the full
/// blocks; two have none above, so the graph stops an eighth short of the
/// cell's top; one has none at all and draws dots that leave the bottom of
/// the cell free. `None` in plain glyphs.
fn spark(glyphs: Glyphs, levels: &[u8], rows: u16) -> Option<String> {
    match rows {
        0 | 1 => glyphs.spark_low(levels),
        2 => {
            let levels: Vec<u8> = levels.iter().map(|l| (l.min(&7) * 6 + 3) / 7).collect();
            glyphs.spark(&levels)
        }
        _ => glyphs.spark(levels),
    }
}

/// The entries of `bar` that have something to show now, with their
/// forms (widest first), in [`super::bars::ENTRIES`] order, for a panel
/// `rows` rows high.
fn entries(bar: &Bar, rows: u16, theme: &Theme) -> Vec<(&'static str, Vec<Form<'static>>)> {
    use crate::ui::roles::bar::Form as F;
    let muted = theme.muted();
    let text = Style::default().fg(theme.text);
    let hot = theme.accented();
    let s = &bar.shown;
    let mut out: Vec<(&'static str, Vec<Form<'static>>)> = Vec::new();
    // Intercept: the word changes with the state (survives no colour).
    out.push((
        "intercept",
        vec![F::line(
            vec![if bar.intercept {
                Span::styled("intercept on", hot)
            } else {
                Span::styled("intercept off", muted)
            }],
            Some(Action::ToggleIntercept),
            0,
        )],
    ));
    out.push((
        "held",
        vec![F::line(
            if bar.held > 0 {
                vec![Span::styled(format!("held {}", bar.held), hot)]
            } else {
                vec![Span::styled("held ", muted), Span::styled("0", text)]
            },
            Some(Action::Intercept(InterceptCmd::ShowIntercept)),
            0,
        )],
    ));
    // MR: traffic is being altered; in `warn` so it is never missed.
    if s.rules > 0 || s.rules_waiting > 0 {
        let words = if s.rules_waiting > 0 {
            format!("M&R {} · {} waiting", s.rules, s.rules_waiting)
        } else {
            format!("M&R {}", s.rules)
        };
        out.push((
            "rules",
            vec![F::line(
                vec![Span::styled(words, Style::default().fg(theme.warn))],
                Some(Action::Rules(crate::action::RulesCmd::Open)),
                0,
            )],
        ));
    }
    // Requests leave through another machine: in `warn`, and in `danger`
    // while that fails (nothing goes direct instead).
    if let Some(failed) = s.upstream {
        let (words, fg) = if failed {
            ("proxy failed", theme.danger)
        } else {
            ("via proxy", theme.warn)
        };
        out.push((
            "upstream",
            vec![F::line(
                vec![Span::styled(words, Style::default().fg(fg))],
                Some(open_upstream()),
                0,
            )],
        ));
    }
    // BX-E: code the user added runs in HEXE's browser; in `warn` like
    // M&R, and a click opens the list.
    if s.ext > 0 {
        out.push((
            "ext",
            vec![F::line(
                vec![Span::styled(
                    format!("ext {}", s.ext),
                    Style::default().fg(theme.warn),
                )],
                Some(Action::BrowserExt(crate::action::BrowserExtCmd::Open)),
                0,
            )],
        ));
    }
    let number = vec![
        Span::styled(format!("{}.{}", s.tenths / 10, s.tenths % 10), text),
        Span::styled(" Mb/s", muted),
    ];
    let mut traffic = Vec::new();
    if let Some(line) = spark(bar.glyphs, &s.traffic, rows) {
        let mut full = number.clone();
        full.push(Span::styled(format!(" {line}"), muted));
        traffic.push(F::line(full, None, 0));
    }
    traffic.push(F::line(number, None, rank(Part::TrafficSpark)));
    out.push(("traffic", traffic));
    if let Some(mb) = s.ram_mb {
        let number = vec![
            Span::styled("ram ", muted),
            Span::styled(mb.to_string(), text),
            Span::styled(" MB", muted),
        ];
        let mut ram = Vec::new();
        if let Some(line) = spark(bar.glyphs, &s.ram, rows) {
            let mut full = number.clone();
            full.push(Span::styled(format!(" {line}"), muted));
            ram.push(F::line(full, None, 0));
        }
        ram.push(F::line(number, None, rank(Part::RamSpark)));
        ram.push(F::gone(rank(Part::Ram)));
        out.push(("ram", ram));
    }
    let press = Some(Action::Shell(super::quick_menu::ShellCmd::FindingsMenu));
    let findings = if s.unseen > 0 {
        let dot = bar.glyphs.glyph(Glyph::Dot);
        vec![
            F::line(
                vec![Span::styled(
                    format!("findings {} {dot} {} new", s.findings, s.unseen),
                    hot,
                )],
                press.clone(),
                0,
            ),
            F::line(
                vec![Span::styled(
                    format!("findings {} +{}", s.findings, s.unseen),
                    hot,
                )],
                press,
                RANK_SHORT_FINDINGS,
            ),
        ]
    } else {
        vec![F::line(
            vec![
                Span::styled("findings ", muted),
                Span::styled(s.findings.to_string(), text),
            ],
            press,
            0,
        )]
    };
    out.push(("findings", findings));
    if let Some(name) = &bar.project {
        out.push((
            "project",
            vec![
                F::line(
                    vec![
                        Span::styled(format!("{} ", bar.glyphs.glyph(Glyph::Project)), muted),
                        Span::styled(crate::ui::project_name(name, PROJECT_MAX), text),
                    ],
                    None,
                    0,
                ),
                F::gone(rank(Part::Project)),
            ],
        ));
    }
    if let Some(c) = &s.clock {
        out.push((
            "clock",
            vec![
                F::line(vec![Span::styled(c.clone(), text)], None, 0),
                F::gone(rank(Part::Clock)),
            ],
        ));
    }
    out
}

/// One slot's entries: their ids and their items, in packed order.
type Slot = (Vec<&'static str>, Vec<BarItem<'static>>);

/// The entries of `bar` placed by `layout` into the three slots, as the
/// bar role packs them (hidden entries left out).
fn slots(bar: &Bar, layout: &BarLayout, rows: u16, theme: &Theme) -> [Slot; 3] {
    let items = entries(bar, rows, theme)
        .into_iter()
        .filter_map(|(id, forms)| {
            let def = super::bars::entry(BarEdge::Top, id)?;
            let item = BarItem {
                id: super::bars::entry_id(BarEdge::Top, id),
                forms,
            };
            Some((def, (id, item)))
        })
        .collect();
    let (slots, _) = layout.arrange(items);
    slots.map(|v| v.into_iter().map(|(_, t)| t).unzip())
}

/// The parts yielded to fit `bar` in `width` with the default placement
/// (tests, the fitting rule).
#[cfg(test)]
pub fn dropped_at(bar: &Bar, width: u16, theme: &Theme) -> Vec<Part> {
    let slots = slots(bar, &BarLayout::default(), 1, theme);
    let packed = crate::ui::roles::bar::pack(
        BarEdge::Top,
        Rect::new(0, 0, width, 1),
        [&slots[0].1, &slots[1].1, &slots[2].1],
    );
    let mut ranks: Vec<u16> = Vec::new();
    for (s, (_, items)) in slots.iter().enumerate() {
        for (i, item) in items.iter().enumerate() {
            let at = packed
                .slots
                .get(s)
                .and_then(|p| p.get(i))
                .map_or(0, |p| p.form);
            ranks.extend(item.forms.iter().take(at + 1).skip(1).map(|f| f.rank));
        }
    }
    ranks.sort_unstable();
    ranks
        .into_iter()
        .filter_map(|r| DROP_ORDER.get(usize::from(r).checked_sub(1)?).copied())
        .collect()
}

/// Draws `bar` into `panel` ([`super::top_panel::rows`] rows), its entries
/// placed by `layout` and packed by the bar role on the panel's entry row.
/// An entry answers the pointer on every row of the panel. Records the
/// findings entry's cells ([`FINDINGS_SLOT`]; the findings menu opens under
/// them). Pure.
pub fn render(
    bar: &Bar,
    layout: &BarLayout,
    panel: Rect,
    buf: &mut Buffer,
    hits: &mut HitMap,
    theme: &Theme,
) {
    if panel.height == 0 || panel.width == 0 {
        return;
    }
    super::top_panel::paint(panel, buf, hits, theme);
    let row = super::top_panel::entry_row(panel);
    let slots = slots(bar, layout, panel.height, theme);
    let look = crate::ui::roles::bar::Look {
        sep: format!(" {} ", bar.glyphs.glyph(Glyph::Separator)),
        sep_style: Style::default().fg(theme.border),
        reach: Some((panel.y, panel.height)),
    };
    let packed = crate::ui::roles::bar::render(
        BarEdge::Top,
        row,
        [&slots[0].1, &slots[1].1, &slots[2].1],
        &look,
        buf,
        hits,
    );
    for (s, (ids, _)) in slots.iter().enumerate() {
        for (i, id) in ids.iter().enumerate() {
            if *id != "findings" {
                continue;
            }
            let rect = packed
                .slots
                .get(s)
                .and_then(|p| p.get(i))
                .and_then(|p| p.rect);
            if let Some(cells) = rect.filter(|r| r.width > 0) {
                hits.note(
                    crate::ui::SCREEN_NOTE,
                    FINDINGS_SLOT,
                    LayoutNote::Area(cells),
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Playtest B6: the date follows the offset across midnight, and is the
    /// UTC date when the offset is unknown or out of range.
    #[test]
    fn the_date_is_local_and_falls_back_to_utc() {
        let at = |secs: u64| SystemTime::UNIX_EPOCH + Duration::from_secs(secs);
        // 2026-12-12 23:30:00 UTC.
        let late = at(1_797_118_200);
        assert_eq!(date(late, Some(0)), "2026-12-12");
        assert_eq!(date(late, None), "2026-12-12");
        assert_eq!(date(late, Some(3600)), "2026-12-13");
        assert_eq!(date(late, Some(-86_399)), "2026-12-11");
        assert_eq!(date(late, Some(i32::MAX)), "2026-12-12");
        assert_eq!(date(at(0), Some(-1)), "1969-12-31");
        assert_eq!(date(at(951_782_400), Some(0)), "2000-02-29");
        // The clock tests and captures are drawn with.
        assert_eq!(date(crate::tools::wall_now(), local_offset()), "2026-11-18");
    }

    #[test]
    fn a_ring_is_fixed_size_and_overwrites_the_oldest() {
        let mut r = Ring::default();
        assert_eq!(r.len(), 0);
        assert_eq!(r.max(), 0);
        for v in 1..=RING as u64 {
            r.push(v);
        }
        assert_eq!(r.len(), RING);
        assert_eq!(r.samples().next(), Some(1));
        r.push(1000);
        r.push(1001);
        assert_eq!(r.len(), RING, "fixed size");
        let s: Vec<u64> = r.samples().collect();
        assert_eq!(s.first(), Some(&3), "the two oldest were overwritten");
        assert_eq!(s.last(), Some(&1001));
        assert_eq!(r.max(), 1001);
    }

    #[test]
    fn sparkline_cells_are_means_of_three_scaled_to_the_max() {
        let mut r = Ring::default();
        assert_eq!(r.cells(), [0; SPARK_CELLS], "empty: all lowest");
        // Three samples: the newest cell only, mean 7 of max 7 → level 7.
        r.push(7);
        r.push(7);
        r.push(7);
        let c = r.cells();
        assert_eq!(c[SPARK_CELLS - 1], 7);
        assert!(c[..SPARK_CELLS - 1].iter().all(|&l| l == 0));
        // A full ring: cell i holds samples 3i..3i+3 of 0..60.
        let mut r = Ring::default();
        for v in 0..RING as u64 {
            r.push(v);
        }
        let c = r.cells();
        // Cell 0: mean of 0,1,2 = 1 of max 59 → 0.12 → 0.
        assert_eq!(c[0], 0);
        // Last cell: mean of 57,58,59 = 58 of 59 → 6.88 → 7.
        assert_eq!(c[SPARK_CELLS - 1], 7);
        // Middle: cell 10 = mean 31 of 59 → 3.68 → 4.
        assert_eq!(c[10], 4);
        // Monotone.
        assert!(c.windows(2).all(|w| w[0] <= w[1]));
    }

    #[test]
    fn throughput_comes_from_byte_deltas() {
        assert_eq!(bits_per_second(125_000, Duration::from_secs(1)), 1_000_000);
        assert_eq!(
            bits_per_second(125_000, Duration::from_millis(500)),
            2_000_000
        );
        assert_eq!(bits_per_second(5, Duration::ZERO), 0);
        let mut bar = StatsBar::default();
        let t0 = Instant::now();
        let raw = |up: u64, down: u64| Raw {
            bytes: (up, down),
            ..Raw::default()
        };
        assert!(
            bar.sample(raw(0, 0), t0, "14:00".into()),
            "the clock appears"
        );
        assert_eq!(bar.shown.tenths, 0);
        // 150 000 bytes in a second: 1.2 Mb/s.
        assert!(bar.sample(raw(50_000, 100_000), t0 + SAMPLE_EVERY, "14:00".into()));
        assert_eq!(bar.shown.tenths, 12);
        assert_eq!(bar.traffic().len(), 2);
        // Counters that went back (a restart) read as no traffic.
        bar.sample(raw(0, 0), t0 + SAMPLE_EVERY * 2, "14:00".into());
        assert_eq!(bar.shown.tenths, 0);
    }

    #[test]
    fn an_unchanged_sample_draws_nothing_new() {
        let mut bar = StatsBar::default();
        let t0 = Instant::now();
        assert!(bar.sample(Raw::default(), t0, "14:00".into()));
        for i in 1..=10 {
            assert!(
                !bar.sample(Raw::default(), t0 + SAMPLE_EVERY * i, "14:00".into()),
                "idle second {i} changed nothing drawn"
            );
        }
        assert!(bar.sample(Raw::default(), t0 + SAMPLE_EVERY * 11, "14:01".into()));
        assert!(!bar.set_findings(0, 0, 0));
        assert!(bar.set_findings(2, 1, 2));
    }

    #[test]
    fn the_clock_is_local_or_says_utc() {
        let at = SystemTime::UNIX_EPOCH + Duration::from_secs(1_795_010_400 + 7 * 60);
        assert_eq!(clock(at, Some(0)), "14:07");
        assert_eq!(clock(at, Some(3600)), "15:07");
        assert_eq!(clock(at, Some(-15 * 3600)), "23:07");
        assert_eq!(clock(at, None), "14:07 UTC");
    }
}
