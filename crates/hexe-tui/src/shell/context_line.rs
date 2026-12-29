//! The lens shell's **context line** (`docs/ux/shell.md` L7, U2): row 0,
//! on `surface`. It replaces the classic tool tab bar, every sub-tab strip,
//! the filter-bar row and the Traffic list's own pane rule.
//!
//! ```text
//!  Traffic  all  proxy  sockets   / filter…      2xx 3xx 4xx 5xx static scope  20 flows
//!  └ chip   └ view switcher       └ filter       └ quick-filter chips          └ count
//! ```
//!
//! A tool describes its line as data ([`ContextLine`], built by
//! [`crate::tools::LensData::context_line`] from state, never from a scan);
//! [`fit`] picks what is drawn with the **give-way** rules (each element is
//! dropped as a whole unit, never half a word; the count never drops), and
//! [`render`] draws it and records one hit region per element. Every hit
//! region runs an [`Action`] that is also a palette row.
//!
//! Give-way, first to go first (L7): the ` flows` suffix; a view switcher
//! collapses to the active view (a menu on click); the three-cell gaps
//! narrow to two; quick-filter chips, rightmost first, a **lasting** chip
//! (Traffic's `static` `scope`: state the status chips do not carry) after
//! the plain ones (U5 review); the idle filter
//! prompt; crumbs, rightmost first; a tab strip goes to its overflow
//! window, then to the active tab; the inner view group collapses; an
//! active filter text truncates (its text keeps 10 cells); badges; the
//! inner group and the switcher drop; only then does an active filter
//! drop. The chip and the count are the last two things left. Recast's line (a [`TargetSlot`]) follows its
//! own order: the tabs collapse, the active title truncates (not below 8
//! cells), the history position drops, the URL loses its scheme, then the
//! path truncates with `…`; the host and port are always whole and the
//! target never drops. Recast's **attempts strip** ([`Attempts`], Q2,
//! `recast.md` §A.5) stands where the history position stood: older
//! attempts give way first (`‹ 4 more`), then the word `attempts`, then
//! every attempt but the shown one, then the strip falls back to the old
//! `3/3` trail. The ` flows` suffix goes first but takes leftover room
//! back: once later steps have made room it is drawn again (mock 1 at the
//! 62-cell list: `static scope   20 flows`).

use ratatui::buffer::Buffer;
use ratatui::layout::{Position, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};

use crate::action::Action;
use crate::hit::{HitMap, HitTarget, LayoutNote};
use crate::theme::Theme;
use crate::tools::recast::input::LineInput;

/// An open one-line field shown on the context line: Recast's
/// [`LineInput`] (with its selection), or a plain text and caret (the
/// history tables' filter fields).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Field<'a> {
    /// A Recast-style input.
    Line(&'a LineInput),
    /// Text with a caret (a char index). Every field is a [`LineInput`]
    /// since E8, so only this module's tests still build it.
    #[cfg_attr(not(test), allow(dead_code))]
    Text {
        /// The text (no control characters).
        text: &'a str,
        /// The caret, in chars.
        caret: usize,
    },
}

impl Field<'_> {
    fn text(&self) -> &str {
        match self {
            Field::Line(i) => i.text(),
            Field::Text { text, .. } => text,
        }
    }

    /// The field in `cells` columns (padded) and the caret column; hidden
    /// characters are drawn as `·` (one cell each, so the caret stays put).
    fn spans(&self, cells: u16, base: Style, theme: &Theme) -> (Vec<Span<'static>>, u16) {
        match self {
            Field::Line(i) => crate::tools::recast::render::input_spans(i, cells, base, theme),
            Field::Text { text, caret } => {
                use unicode_width::UnicodeWidthChar;
                // `clean` maps char for char, so the caret index holds.
                let chars: Vec<char> = crate::tools::proxy::columns::clean(text).chars().collect();
                let caret = (*caret).min(chars.len());
                let cw = |c: &char| u16::try_from(c.width().unwrap_or(0)).unwrap_or(0);
                // Keep the caret visible: the window ends at the caret (one
                // cell kept for it) when the text is long; measured in cells,
                // not chars, so wide characters cannot push it out (QA, U2).
                let room = cells.saturating_sub(1).max(1);
                let mut start = caret;
                let mut used: u16 = 0;
                while start > 0 {
                    let w = cw(&chars[start - 1]);
                    if used.saturating_add(w) > room {
                        break;
                    }
                    used = used.saturating_add(w);
                    start -= 1;
                }
                let mut shown = String::new();
                let mut shown_w: u16 = 0;
                for c in chars.iter().skip(start) {
                    let w = cw(c);
                    if shown_w.saturating_add(w) > cells {
                        break;
                    }
                    shown_w = shown_w.saturating_add(w);
                    shown.push(*c);
                }
                let caret_x = used;
                let pad = cells.saturating_sub(shown_w);
                (
                    vec![
                        Span::styled(shown, base),
                        Span::styled(" ".repeat(usize::from(pad)), base),
                    ],
                    caret_x,
                )
            }
        }
    }
}
use crate::ui::{ellipsize, width};

/// The layout-note slot the context line records its anchors under (the
/// app opens the lens menu under the chip and the view menu under the
/// switcher, a crumb's menu at its crumb): slot [`CHIP_SLOT`],
/// [`SWITCHER_SLOT`] and from [`CRUMB_SLOT`] one per drawn crumb.
pub const CONTEXT_NOTE: usize = usize::MAX - 2;
/// [`CONTEXT_NOTE`] slot of the chip's rectangle.
pub const CHIP_SLOT: usize = 0;
/// [`CONTEXT_NOTE`] slot of the view switcher's rectangle.
pub const SWITCHER_SLOT: usize = 1;
/// [`CONTEXT_NOTE`] slot of the first crumb's rectangle; crumb `i` is at
/// `CRUMB_SLOT + i`, for the first [`ANCHORED_CRUMBS`].
pub const CRUMB_SLOT: usize = 2;
/// Crumbs that record an anchor (the Traffic list folds at most seven
/// columns).
pub const ANCHORED_CRUMBS: usize = 8;
/// Anchor slots in all ([`CHIP_SLOT`] … the last crumb's).
pub const ANCHOR_SLOTS: usize = CRUMB_SLOT + ANCHORED_CRUMBS;

/// Fewest cells an active filter's text (not counting its `/ ` key) is cut
/// to (L7); it drops only after everything but the chip and the count.
pub const MIN_FILTER: u16 = 10;
/// Shortest a collapsed tab title is cut to (Recast's line, L7).
pub const MIN_TITLE: u16 = 8;
/// The mark after anything on the context line that opens a menu (the lens
/// chip, a collapsed view word; UX-01-01): `▾`. A control that switches
/// directly has none.
pub const MENU_MARK: &str = "▾";

/// A state marker after a switcher item (`↻ ✗ •`, shell.md §2.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Marker {
    /// `↻`: sending / running (`accent`).
    Sending,
    /// `✗`: the last send or attack failed (`danger`).
    Failed,
    /// `•`: unsent edits (`warn`).
    Edited,
    /// `⏸`: paused (`text_muted`).
    Paused,
    /// `?`: waiting for a confirm (`text_muted`).
    Asking,
}

impl Marker {
    fn glyph(self) -> &'static str {
        match self {
            Marker::Sending => "↻",
            Marker::Failed => "✗",
            Marker::Edited => "•",
            Marker::Paused => "⏸",
            Marker::Asking => "?",
        }
    }

    fn style(self, theme: &Theme) -> Style {
        match self {
            Marker::Sending => Style::default().fg(theme.accent),
            Marker::Failed => Style::default().fg(theme.danger),
            Marker::Edited => Style::default().fg(theme.warn),
            Marker::Paused | Marker::Asking => theme.muted(),
        }
    }
}

/// One item of a view switcher or tab strip.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    /// The label (already free of hidden characters).
    pub label: String,
    /// A state marker after the label.
    pub marker: Option<Marker>,
    /// A count after the label (`Intercept 3`), `warn` bold while inactive.
    pub badge: Option<String>,
    /// The shown view / tab.
    pub active: bool,
    /// What a press runs (a palette action for views).
    pub press: Action,
    /// What the second press of a double click runs (tabs: rename).
    pub double: Option<Action>,
    /// What a middle press runs (tabs: close).
    pub middle: Option<Action>,
}

impl Item {
    /// A view item: a press runs `press`.
    pub fn view(label: impl Into<String>, active: bool, press: Action) -> Self {
        Self {
            label: label.into(),
            marker: None,
            badge: None,
            active,
            press,
            double: None,
            middle: None,
        }
    }

    /// `self` with a state marker.
    pub fn marked(mut self, marker: Option<Marker>) -> Self {
        self.marker = marker;
        self
    }

    /// `self` as a tab: a double click runs `double`, a middle press `middle`.
    pub fn tab(mut self, double: Action, middle: Action) -> Self {
        self.double = Some(double);
        self.middle = Some(middle);
        self
    }

    /// The padded text with the label cut to `max` cells (`None`: whole).
    fn text(&self, max: Option<u16>) -> String {
        let label = match max {
            Some(m) => ellipsize(&self.label, m),
            None => self.label.clone(),
        };
        let mut s = format!(" {label}");
        if let Some(m) = self.marker {
            s.push(' ');
            s.push_str(m.glyph());
        }
        if let Some(b) = &self.badge {
            s.push(' ');
            s.push_str(b);
        }
        s.push(' ');
        s
    }

    fn spans(&self, max: Option<u16>, theme: &Theme) -> Vec<Span<'static>> {
        let style = if self.active {
            theme.active_subtab()
        } else {
            theme.muted()
        };
        let label = match max {
            Some(m) => ellipsize(&self.label, m),
            None => self.label.clone(),
        };
        let mut spans = vec![Span::styled(format!(" {label}"), style)];
        if let Some(m) = self.marker {
            let st = if self.active {
                style.patch(m.style(theme))
            } else {
                m.style(theme)
            };
            spans.push(Span::styled(" ", style));
            spans.push(Span::styled(m.glyph(), st));
        }
        if let Some(b) = &self.badge {
            let st = if self.active {
                style
            } else {
                Style::default().fg(theme.warn).add_modifier(Modifier::BOLD)
            };
            spans.push(Span::styled(" ", style));
            spans.push(Span::styled(b.clone(), st));
        }
        spans.push(Span::styled(" ", style));
        spans
    }

    fn hit(&self) -> HitTarget {
        match (&self.double, &self.middle) {
            (Some(d), Some(m)) => HitTarget::Label {
                press: Box::new(self.press.clone()),
                double: Box::new(d.clone()),
                middle: Box::new(m.clone()),
            },
            _ => HitTarget::Button(Box::new(self.press.clone())),
        }
    }
}

/// A tab strip's overflow controls: `‹` runs `prev`, `›` runs `next`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TabNav {
    /// Previous tab.
    pub prev: Action,
    /// Next tab.
    pub next: Action,
}

/// The view switcher (L7 item 2): today's sub-tabs as the lens's views, or
/// a tool's own tabs (Recast tabs, Ritual attacks).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Switcher {
    /// The items, in order.
    pub items: Vec<Item>,
    /// Tabs (an overflow window with `‹ ›` before collapsing); `None` for
    /// views, which collapse straight to the active one.
    pub tabs: Option<TabNav>,
    /// The `+` (new tab) control pinned after the items.
    pub plus: Option<Action>,
    /// The views collapse only after the quick-filter chips (the Map: its
    /// `scope` and `creds` views are the only visible way to Scope and
    /// Credentials, so they outrank `hide:404 hide:static`; U8 review).
    pub late: bool,
}

impl Switcher {
    /// A view switcher over `items`.
    pub fn views(items: Vec<Item>) -> Self {
        Self {
            items,
            tabs: None,
            plus: None,
            late: false,
        }
    }

    fn active(&self) -> Option<usize> {
        self.items.iter().position(|i| i.active)
    }
}

/// A crumb (L7 item 3): a constant of the shown view (`127.0.0.1:9000`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Crumb {
    /// Its text (`text`).
    pub text: String,
    /// What a click runs.
    pub action: Option<Action>,
}

/// The filter slot (L7 item 4).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FilterSlot<'a> {
    /// No filter: the prompt `/ filter…` with the live key of `nav.search`.
    Idle {
        /// The key label (`/`).
        key: String,
    },
    /// A filter is set: its text (state; truncates before it drops).
    Active {
        /// The key label (`/`).
        key: String,
        /// The filter text, clean.
        text: String,
    },
    /// The field is open: `prefix` then the field with its caret.
    Editing {
        /// Shown before the field (`/ `, `Comment 12: `).
        prefix: String,
        /// The field.
        input: Field<'a>,
        /// Shown in the empty field.
        placeholder: &'static str,
        /// The field has focus (draw the caret).
        focused: bool,
    },
}

/// Marks an active filter chip (UX-02-04): state in every colour mode.
pub const ON_GLYPH: &str = "● ";

/// The cells of [`ON_GLYPH`] while a filter chip of a steady line
/// ([`ContextLine::steady`]) is off.
const OFF_GLYPH: &str = "  ";

/// A quick-filter chip (L7 item 5).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuickChip {
    /// The label (`2xx`, `static`).
    pub label: String,
    /// The rows it is about, after the label; gives way before any chip.
    pub count: Option<String>,
    /// Turned on.
    pub on: bool,
    /// Kept after the other chips (`clear`, a running toggle).
    pub sticky: bool,
    /// A command chip (`clear`, `pause`) rather than a filter.
    pub command: bool,
    /// Dropped after the plain chips, before the sticky ones (`static`
    /// `scope` outlast `2xx`…`5xx`, U5 review).
    pub lasting: bool,
    /// Never given way: the tutorial step on screen tells the user to
    /// click it (QA-2052); crumbs and the rest go first.
    pub held: bool,
    /// Starts a new group: two blank cells before it instead of one
    /// (`5xx  static`, mock 3).
    pub group: bool,
    /// Comes and goes with the filter (`clear`): drawn before the other
    /// chips, so the ones after it stay where they are.
    pub passing: bool,
    /// What a click runs.
    pub action: Action,
}

impl QuickChip {
    /// A filter chip.
    pub fn filter(label: impl Into<String>, on: bool, action: Action) -> Self {
        Self {
            label: label.into(),
            count: None,
            on,
            sticky: false,
            command: false,
            lasting: false,
            held: false,
            group: false,
            passing: false,
            action,
        }
    }

    /// A command chip (`clear`), kept after the filter chips.
    pub fn command(label: impl Into<String>, action: Action) -> Self {
        Self {
            label: label.into(),
            count: None,
            on: false,
            sticky: true,
            command: true,
            lasting: false,
            held: false,
            group: false,
            passing: false,
            action,
        }
    }

    /// `self` starting a new group of chips.
    pub fn grouped(mut self) -> Self {
        self.group = true;
        self
    }

    /// `self` drawn before the other chips (see [`QuickChip::passing`]).
    pub fn passing(mut self) -> Self {
        self.passing = true;
        self
    }

    /// `self` dropped after the plain chips (see [`QuickChip::lasting`]).
    pub fn lasting(mut self) -> Self {
        self.lasting = true;
        self
    }
}

/// A muted, inert label before a group of chips (`from proxy recast …`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ChipLabel {
    /// Its text (`text_disabled`).
    pub text: &'static str,
    /// How many of the first chips it labels.
    pub chips: usize,
}

/// How a badge is drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BadgeKind {
    /// An accent chip (`3 new ↓`, a control).
    Accent,
    /// A warning state (`paused`), `warn` bold.
    Warn,
    /// A quiet passing state (`updating…`), `text_muted`.
    Quiet,
}

/// A state badge before the count (`3 new ↓`, `paused`): state, so it
/// outlasts the chips, the prompt and the crumbs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Badge {
    /// Its text.
    pub text: String,
    /// Its look.
    pub kind: BadgeKind,
    /// What a click runs.
    pub action: Option<Action>,
}

/// The count at the right edge (L7 item 5): `20 flows`, `12 of 20 flows`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Count {
    /// Rows shown (after the filter).
    pub shown: u64,
    /// Rows in all, when a filter hides some.
    pub total: Option<u64>,
    /// The suffix noun, given way first (`flows`).
    pub noun: &'static str,
}

impl Count {
    /// `n` rows, nothing filtered.
    pub fn of(n: u64, noun: &'static str) -> Self {
        Self {
            shown: n,
            total: None,
            noun,
        }
    }

    /// The noun for this count: `1 flow`, `2 flows`, `1 canary`.
    fn noun_text(&self) -> String {
        if self.shown != 1 || self.total.is_some_and(|t| t != 1) {
            return self.noun.to_owned();
        }
        if let Some(stem) = self.noun.strip_suffix("ies") {
            format!("{stem}y")
        } else {
            self.noun.strip_suffix('s').unwrap_or(self.noun).to_owned()
        }
    }

    /// `20`, `12 of 20`; from 10,000 up each number is a
    /// [`crate::ui::compact_count`] (`12.3k of 48.0k`, playtest E4). The
    /// exact numbers stay reachable: the position beside it keeps the
    /// row's own number exact.
    fn number(&self) -> String {
        use crate::ui::compact_count;
        match self.total {
            Some(t) if t != self.shown => {
                format!("{} of {}", compact_count(self.shown), compact_count(t))
            }
            _ => compact_count(self.shown),
        }
    }

    /// Cells the number may still grow by when a filter narrows the rows
    /// (`20` → `20 of 20`): kept free beside filter chips, so switching
    /// one on does not push them aside.
    fn spare(&self) -> u16 {
        use crate::ui::{compact_count, width};
        let total = width(&compact_count(self.total.unwrap_or(self.shown)));
        let most = total.saturating_mul(2).saturating_add(width(" of "));
        most.saturating_sub(width(&self.number()))
    }
}

/// Recast's target (L7 "Recast's line"): `to https://host:port/path`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TargetSlot<'a> {
    /// `https://` (given way before the path is cut).
    pub scheme: String,
    /// `host:port`, always whole.
    pub authority: String,
    /// A path (cut inside with `…` last).
    pub path: String,
    /// No target yet: this warning instead of the URL.
    pub unset: Option<String>,
    /// The field while the target is edited (`Ctrl+L`).
    pub editing: Option<Field<'a>>,
    /// The field has focus (draw the caret).
    pub focused: bool,
    /// What a click runs (`recast.edit_target`).
    pub action: Action,
}

/// The trailing fact at the right edge (Recast's history position `3/3`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Trail {
    /// Its text.
    pub text: String,
    /// What a click runs.
    pub action: Option<Action>,
}

/// What one attempt in Recast's attempts strip shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AttemptState {
    /// A response with this status.
    Status(u16),
    /// The attempt failed (`✗`).
    Failed,
    /// The attempt is in flight (`↻`).
    Sending,
    /// The unsent draft (`draft`).
    Draft,
}

/// One attempt of Recast's attempts strip: `2 400`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Attempt {
    /// Its number (1-based; ignored for the draft).
    pub n: usize,
    /// What it shows.
    pub state: AttemptState,
    /// It is the attempt on screen.
    pub active: bool,
    /// What a click runs (`recast.history_select`).
    pub action: Action,
    /// It is Scry's anchor A (drawn with an `A` badge after its status).
    pub anchor: bool,
}

/// Recast's attempts strip (Q2, `recast.md` §A.5): every cast of the item
/// with its status, the shown one marked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Attempts {
    /// The attempts, oldest first (the draft last).
    pub items: Vec<Attempt>,
    /// What the `‹ N more` marker runs (a step back).
    pub back: Action,
}

impl Attempts {
    /// Index of the attempt on screen (the newest when none is marked).
    fn active(&self) -> usize {
        self.items
            .iter()
            .position(|a| a.active)
            .unwrap_or(self.items.len().saturating_sub(1))
    }
}

/// Everything a tool's context line shows, as data (pure, from state).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContextLine<'a> {
    /// The chip: the lens title, or the tool's name when it has no lens.
    pub chip: &'static str,
    /// The lens shown, when the tool has one (L13).
    pub lens: Option<super::lens::Lens>,
    /// The view switcher or tab strip.
    pub switcher: Option<Switcher>,
    /// A tool's own inner views, after a `│` (Oracle: Interactions,
    /// Payloads).
    pub inner: Vec<Item>,
    /// Constants of the shown view.
    pub crumbs: Vec<Crumb>,
    /// The first of them that are a control with no other place on screen
    /// (Traffic's `4 hosts ▾`): they outlast every idle chip, and an
    /// active filter text is cut before they go.
    pub crumbs_held: usize,
    /// Shorter forms of the last crumb, widest first: tried before it drops
    /// (QA-2758: the Oracle server line keeps its health and markers).
    pub crumb_forms: Vec<String>,
    /// The last crumb is worth more than the inner view tab: the tab goes
    /// before the crumb shortens (QA-3011: why Oracle stopped).
    pub crumb_first: bool,
    /// The filter prompt, text or field.
    pub filter: Option<FilterSlot<'a>>,
    /// Quick-filter chips, right-aligned.
    pub chips: Vec<QuickChip>,
    /// A muted label before the first chips (Logger's `from` before its
    /// source chips), dropped with the last of them.
    pub chip_label: Option<ChipLabel>,
    /// The `on` filter chips that give way for room are counted in one
    /// `● +N` chip that opens the view menu, where they are listed (QA-2754:
    /// an active filter never hides rows silently).
    pub chip_fold: bool,
    /// Switching a chip on moves none of the others (Traffic, P-DE-16):
    /// a chip is as wide off as on and the count has room to grow.
    pub steady: bool,
    /// State badges before the count.
    pub badges: Vec<Badge>,
    /// The count at the right edge.
    pub count: Option<Count>,
    /// Recast's target.
    pub target: Option<TargetSlot<'a>>,
    /// Recast's history position, right edge (the fallback of `attempts`).
    pub trail: Option<Trail>,
    /// Recast's attempts strip, right edge (Q2); when it no longer fits,
    /// the `trail` shows instead.
    pub attempts: Option<Attempts>,
    /// Where you are, for the status line's left segment (L12: `11/20`).
    pub position: Option<String>,
    /// The tool draws row 0 itself for now (a rename field it owns).
    pub owned: bool,
    /// The rail is shown: its first row is the view's title, so the line
    /// draws no chip.
    pub rail: bool,
}

impl<'a> ContextLine<'a> {
    /// A line with only the chip.
    pub fn chip(chip: &'static str) -> Self {
        Self {
            chip,
            lens: None,
            switcher: None,
            inner: Vec::new(),
            crumbs: Vec::new(),
            crumbs_held: 0,
            crumb_forms: Vec::new(),
            crumb_first: false,
            filter: None,
            chips: Vec::new(),
            chip_label: None,
            chip_fold: false,
            steady: false,
            badges: Vec::new(),
            count: None,
            target: None,
            trail: None,
            attempts: None,
            position: None,
            owned: false,
            rail: false,
        }
    }

    /// A line for `lens` with its views, `active` shown.
    pub fn lens(lens: super::lens::Lens, active: Option<super::lens::LensView>) -> Self {
        let views = lens.views();
        let mut line = Self::chip(lens.title());
        line.lens = Some(lens);
        if !views.is_empty() {
            line.switcher = Some(Switcher::views(
                views
                    .iter()
                    .map(|v| Item::view(v.label(), Some(*v) == active, v.action()))
                    .collect(),
            ));
        }
        line
    }
}

/// How the switcher (or the inner group) is drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// Every item.
    Full,
    /// A tab strip's overflow window around the active tab, with `‹ ›`.
    Window,
    /// Only the active item; a click opens the view menu.
    Active,
    /// Not drawn.
    Gone,
}

/// What [`fit`] decided to draw.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Plan {
    /// Room is kept for the count to grow ([`Count::spare`]).
    pub steady: bool,
    /// An idle filter chip keeps the cells of its mark
    /// ([`ContextLine::steady`]); they go before any chip does.
    pub mark_room: bool,
    /// The chips' own counts ([`QuickChip::count`]).
    pub chip_counts: bool,
    /// The count's ` flows` suffix.
    pub noun: bool,
    /// Chips dropped so far (in [`chip_drop_order`]).
    pub chips_dropped: usize,
    /// The idle filter prompt.
    pub prompt: bool,
    /// The idle filter prompt is its key alone (`/`, UX-02-04).
    pub prompt_short: bool,
    /// Crumbs kept (from the left).
    pub crumbs: usize,
    /// The last crumb's shorter form in use (0: its own text; `n`: the
    /// `n`th of [`ContextLine::crumb_forms`]).
    pub crumb_form: usize,
    /// The switcher.
    pub switch: Mode,
    /// The inner group.
    pub inner: Mode,
    /// The active filter (or open field) cut to this many cells.
    pub filter_max: Option<u16>,
    /// The active filter text is shown.
    pub filter: bool,
    /// Badges are shown.
    pub badges: bool,
    /// The collapsed active tab's title cut to this many cells.
    pub title_max: Option<u16>,
    /// The trail (history position) is shown.
    pub trail: bool,
    /// The attempts strip is shown (else the trail stands in for it).
    pub attempts: bool,
    /// Oldest attempts hidden behind `‹ N more`.
    pub attempts_hidden: usize,
    /// The word `attempts` is shown.
    pub attempts_word: bool,
    /// Only the shown attempt is left.
    pub attempts_active_only: bool,
    /// The target keeps its scheme.
    pub scheme: bool,
    /// The target's path cut to this many cells.
    pub path_max: Option<u16>,
    /// Groups stand three cells apart where neither side is padded (a
    /// crumb before the filter, a chip before the count, as in the mocks);
    /// two once room is short.
    pub roomy: bool,
}

impl Plan {
    /// Everything drawn.
    pub fn full(line: &ContextLine) -> Self {
        Self {
            steady: line.steady && line.chips.iter().any(|c| !c.command),
            mark_room: line.steady,
            chip_counts: true,
            roomy: true,
            noun: true,
            chips_dropped: 0,
            prompt: true,
            prompt_short: false,
            crumbs: line.crumbs.len(),
            crumb_form: 0,
            switch: Mode::Full,
            inner: Mode::Full,
            filter_max: None,
            filter: true,
            badges: true,
            title_max: None,
            trail: true,
            attempts: true,
            attempts_hidden: 0,
            attempts_word: true,
            attempts_active_only: false,
            scheme: true,
            path_max: None,
        }
    }
}

/// A chip's give-way rank, lowest dropped first (UX-02-04, ux-loop iter
/// 2): idle lasting chips (`static`, `scope`), then the idle plain ones
/// (the status group), then every chip that is **on** (state is named on
/// screen), then the sticky ones (`clear`).
fn chip_rank(c: &QuickChip) -> u8 {
    if c.sticky {
        3
    } else if c.on {
        2
    } else if c.lasting {
        0
    } else {
        1
    }
}

/// The order chips drop in: by [`chip_rank`], each rank rightmost first,
/// except the idle lasting chips, which go in line order (`static` before
/// `scope`, UX-02-04).
pub fn chip_drop_order(chips: &[QuickChip]) -> Vec<usize> {
    let mut order = Vec::with_capacity(chips.len());
    for r in 0..=3 {
        let of_rank = |i: &usize| !chips[*i].held && chip_rank(&chips[*i]) == r;
        if r == 0 {
            order.extend((0..chips.len()).filter(of_rank));
        } else {
            order.extend((0..chips.len()).rev().filter(of_rank));
        }
    }
    order
}

/// Idle lasting chips: they go before the idle prompt does (UX-02-04).
fn idle_lasting(chips: &[QuickChip]) -> usize {
    chips
        .iter()
        .filter(|c| !c.held && chip_rank(c) == 0)
        .count()
}

/// How many [`chip_step`]s drop the idle plain chips.
fn idle_plain_steps(chips: &[QuickChip]) -> usize {
    let end = chips
        .iter()
        .filter(|c| !c.held && chip_rank(c) <= 1)
        .count();
    let mut at = idle_lasting(chips);
    let mut steps = 0;
    while at < end {
        at = chip_step(chips, at);
        steps += 1;
    }
    steps
}

/// Chips dropped after one more chip step: next to go in
/// [`chip_drop_order`], except that when lasting chips stand beside them
/// the idle plain chips go as one unit (the status group `2xx 3xx 4xx
/// 5xx`, never half of it; U5 review).
fn chip_step(chips: &[QuickChip], dropped: usize) -> usize {
    let lasting = idle_lasting(chips);
    let plain = chips
        .iter()
        .filter(|c| !c.held && chip_rank(c) == 1)
        .count();
    let grouped = chips.iter().any(|c| c.lasting && !c.sticky && !c.held);
    let next = if grouped && dropped >= lasting && dropped < lasting + plain {
        lasting + plain
    } else {
        dropped + 1
    };
    next.min(chips.iter().filter(|c| !c.held).count())
}

/// One drawn element.
#[derive(Debug, Clone)]
struct Part {
    spans: Vec<Span<'static>>,
    /// Blank cells before it.
    gap: u16,
    hit: Option<HitTarget>,
    /// Caret column inside the part, when it holds a focused field.
    caret: Option<u16>,
    /// The anchor slot it records ([`CHIP_SLOT`], [`SWITCHER_SLOT`],
    /// [`CRUMB_SLOT`] …).
    anchor: Option<usize>,
}

impl Part {
    fn new(spans: Vec<Span<'static>>, gap: u16, hit: Option<HitTarget>) -> Self {
        Self {
            spans,
            gap,
            hit,
            caret: None,
            anchor: None,
        }
    }

    fn width(&self) -> u16 {
        spans_w(&self.spans)
    }
}

fn spans_w(spans: &[Span]) -> u16 {
    spans
        .iter()
        .map(|s| width(&s.content))
        .fold(0u16, u16::saturating_add)
}

fn total(parts: &[Part]) -> u16 {
    parts
        .iter()
        .map(|p| p.gap.saturating_add(p.width()))
        .fold(0u16, u16::saturating_add)
}

/// The two sides of a built line.
struct Built {
    left: Vec<Part>,
    right: Vec<Part>,
}

impl Built {
    /// Cells it needs: both sides, at least two blank cells between them
    /// and one at the right edge.
    fn width(&self) -> u16 {
        let l = total(&self.left);
        let r = total(&self.right);
        let between = if self.right.is_empty() { 0 } else { 2 };
        l.saturating_add(r)
            .saturating_add(between)
            .saturating_add(1)
    }
}

/// The view's title in at most `room` cells: ` Traffic ▾`. The same look
/// wherever it stands: the rail's first row, or without a rail the start of
/// the view's own line. The mark stands outside the accent block, so the
/// hover cue shows on it; the name is cut before the mark.
pub(crate) fn title_spans(name: &str, room: u16, theme: &Theme) -> Vec<Span<'static>> {
    let name = ellipsize(name, room.saturating_sub(2 + width(MENU_MARK)));
    vec![
        Span::styled(format!(" {name} "), theme.active_tab()),
        Span::styled(MENU_MARK, theme.muted()),
    ]
}

/// What a press on the view's title runs: the navigation menu.
pub(crate) fn title_press() -> HitTarget {
    HitTarget::Button(Box::new(Action::Shell(super::quick_menu::ShellCmd::GoMenu)))
}

/// The switcher's parts in `room` cells under `mode`.
fn switcher_parts(
    sw: &Switcher,
    mode: Mode,
    title_max: Option<u16>,
    room: u16,
    theme: &Theme,
) -> Vec<Part> {
    let mut out = Vec::new();
    let plus = |empty: bool| {
        sw.plus.as_ref().map(|a| {
            let label = if empty { " + New tab " } else { " + " };
            Part::new(
                vec![Span::styled(label, theme.accented())],
                0,
                Some(HitTarget::Button(Box::new(a.clone()))),
            )
        })
    };
    if sw.items.is_empty() {
        if mode != Mode::Gone {
            out.extend(plus(true));
        }
        return out;
    }
    let active = sw.active().unwrap_or(0);
    let item_part = |i: usize, it: &Item| {
        let mut p = Part::new(it.spans(None, theme), 0, Some(it.hit()));
        if i == active {
            p.anchor = Some(SWITCHER_SLOT);
        }
        p
    };
    match mode {
        Mode::Gone => {}
        Mode::Full => {
            out.extend(sw.items.iter().enumerate().map(|(i, it)| item_part(i, it)));
            out.extend(plus(false));
        }
        Mode::Window => {
            let widths: Vec<u16> = sw.items.iter().map(|i| width(&i.text(None))).collect();
            let plus_w = sw.plus.as_ref().map_or(0, |_| width(" + "));
            let s = crate::ui::strip(&widths, active, room.saturating_sub(plus_w));
            if s.overflow {
                let prev = sw.tabs.as_ref().map(|t| t.prev.clone());
                let next = sw.tabs.as_ref().map(|t| t.next.clone());
                let left = if s.first > 0 { "‹ " } else { "  " };
                out.push(Part::new(
                    vec![Span::styled(left, theme.accented())],
                    0,
                    prev.filter(|_| s.first > 0)
                        .map(|a| HitTarget::Button(Box::new(a))),
                ));
                for (i, it) in sw.items.iter().enumerate().take(s.last + 1).skip(s.first) {
                    out.push(item_part(i, it));
                }
                let more = s.last + 1 < sw.items.len();
                out.push(Part::new(
                    vec![Span::styled(
                        if more { " ›" } else { "  " },
                        theme.accented(),
                    )],
                    0,
                    next.filter(|_| more)
                        .map(|a| HitTarget::Button(Box::new(a))),
                ));
            } else {
                out.extend(sw.items.iter().enumerate().map(|(i, it)| item_part(i, it)));
            }
            out.extend(plus(false));
        }
        Mode::Active => {
            if let Some(it) = sw.items.get(active) {
                // UX-01-01: a collapsed switcher opens the view menu, so its
                // word ends in `▾` (a menu opener); inline words have none.
                let mut spans = it.spans(title_max, theme);
                spans.push(Span::styled(MENU_MARK, theme.muted()));
                spans.push(Span::raw(" "));
                let mut p = Part::new(
                    spans,
                    0,
                    Some(HitTarget::Button(Box::new(Action::ViewMenu))),
                );
                p.anchor = Some(SWITCHER_SLOT);
                out.push(p);
            }
            out.extend(plus(false));
        }
    }
    out
}

/// The inner group's parts (after `│`).
fn inner_parts(items: &[Item], mode: Mode, theme: &Theme) -> Vec<Part> {
    if items.is_empty() || mode == Mode::Gone {
        return Vec::new();
    }
    let mut out = vec![Part::new(
        vec![Span::styled("│", Style::default().fg(theme.border))],
        1,
        None,
    )];
    match mode {
        Mode::Full | Mode::Window => {
            for it in items {
                out.push(Part::new(it.spans(None, theme), 0, Some(it.hit())));
            }
        }
        Mode::Active => {
            if let Some(it) = items.iter().find(|i| i.active).or(items.first()) {
                let mut spans = it.spans(None, theme);
                spans.push(Span::styled(MENU_MARK, theme.muted()));
                spans.push(Span::raw(" "));
                out.push(Part::new(
                    spans,
                    0,
                    Some(HitTarget::Button(Box::new(Action::ViewMenu))),
                ));
            }
        }
        Mode::Gone => {}
    }
    out
}

/// Natural cells of an open field: the text and its caret, or the
/// placeholder.
fn field_natural(input: &Field, placeholder: &str) -> u16 {
    // A `LineInput` holds no control characters (it drops them on insert).
    width(input.text())
        .saturating_add(1)
        .max(width(placeholder))
}

/// The filter slot's part, cut to `max` cells (`None`: whole); `None` when
/// it is not drawn under `plan`.
fn filter_part(slot: &FilterSlot, plan: &Plan, max: Option<u16>, theme: &Theme) -> Option<Part> {
    let key_style = Style::default().fg(theme.key).add_modifier(Modifier::BOLD);
    let hit = Some(HitTarget::Button(Box::new(Action::Search)));
    match slot {
        FilterSlot::Idle { key } => plan.prompt.then(|| {
            let mut spans = vec![Span::styled(key.clone(), key_style)];
            if !plan.prompt_short {
                spans.push(Span::styled(
                    " filter…",
                    Style::default().fg(theme.text_disabled),
                ));
            }
            Part::new(spans, 2, hit)
        }),
        FilterSlot::Active { key, text } => plan.filter.then(|| {
            let lead = width(key).saturating_add(1);
            let shown = match max {
                Some(m) => ellipsize(text, m.saturating_sub(lead).max(1)),
                None => text.clone(),
            };
            Part::new(
                vec![
                    Span::styled(format!("{key} "), key_style),
                    Span::styled(shown, Style::default().fg(theme.text)),
                ],
                2,
                hit,
            )
        }),
        FilterSlot::Editing {
            prefix,
            input,
            placeholder,
            focused,
        } => {
            let pw = width(prefix);
            let natural = pw.saturating_add(field_natural(input, placeholder));
            // An open field takes the cells it is given (it grows into the
            // room the rest leaves, `render`), at least one.
            let cells = max.unwrap_or(natural).max(pw.saturating_add(1));
            let field = cells.saturating_sub(pw);
            let base = Style::default().fg(theme.text);
            let mut spans = vec![Span::styled(prefix.clone(), theme.accented())];
            let caret = if input.text().is_empty() {
                let shown = ellipsize(placeholder, field);
                let pad = field.saturating_sub(width(&shown));
                spans.push(Span::styled(
                    shown,
                    Style::default().fg(theme.text_disabled),
                ));
                spans.push(Span::raw(" ".repeat(usize::from(pad))));
                0
            } else {
                let (fs, caret) = input.spans(field, base, theme);
                spans.extend(fs);
                caret
            };
            let mut p = Part::new(spans, 2, hit);
            if *focused {
                p.caret = Some(pw.saturating_add(caret));
            }
            Some(p)
        }
    }
}

/// The target's part, compact (F2): `host` for HTTPS on 443, the port or
/// `http ` said only when they differ, shortened by `plan`. An open field
/// is led by `to ` and, with `max`, cut to that many cells; an unset
/// target by `target `.
fn target_part(t: &TargetSlot, plan: &Plan, max: Option<u16>, theme: &Theme) -> Part {
    let hit = Some(HitTarget::Button(Box::new(t.action.clone())));
    if let Some(input) = &t.editing {
        // UX-03-06 #3 (F-KC-08): Ritual names the field (`target `) and shows
        // the key that commits it, so the edit is never a bare, unlabelled
        // box on the context line; Recast keeps its terse `to …`.
        let ritual = matches!(t.action, Action::Ritual(_));
        let lead = if ritual { "target " } else { "to " };
        let keys = if ritual { " Enter" } else { "" };
        let reserve = width(lead).saturating_add(width(keys));
        let natural = field_natural(input, "");
        let field = max.map_or(natural, |m| m.saturating_sub(reserve)).max(1);
        let base = Style::default()
            .fg(theme.text)
            .add_modifier(Modifier::UNDERLINED);
        let (fs, caret) = input.spans(field, base, theme);
        let mut spans = vec![Span::styled(lead, theme.muted())];
        spans.extend(fs);
        if !keys.is_empty() {
            spans.push(Span::styled(keys, theme.muted()));
        }
        let mut p = Part::new(spans, 1, hit);
        if t.focused {
            p.caret = Some(width(lead).saturating_add(caret));
        }
        return p;
    }
    if let Some(warn) = &t.unset {
        let lead = Span::styled("target ", theme.muted());
        let text = match max {
            Some(m) => ellipsize(warn, m.saturating_sub(7).max(1)),
            None => warn.clone(),
        };
        return Part::new(
            vec![lead, Span::styled(text, Style::default().fg(theme.warn))],
            1,
            hit,
        );
    }
    let mut url = String::new();
    if plan.scheme {
        url.push_str(&t.scheme);
    }
    url.push_str(&t.authority);
    let path = match plan.path_max {
        Some(0) => String::new(),
        Some(m) => ellipsize(&t.path, m),
        None => t.path.clone(),
    };
    url.push_str(&path);
    Part::new(
        vec![Span::styled(url, Style::default().fg(theme.text))],
        1,
        hit,
    )
}

/// Builds the line under `plan` in `avail` cells.
fn build(line: &ContextLine, plan: &Plan, avail: u16, theme: &Theme) -> Built {
    // Left side, without the switcher first (a tab window takes what the
    // rest leaves it).
    let mut chip = Part::new(
        title_spans(line.chip, u16::MAX, theme),
        0,
        Some(title_press()),
    );
    chip.anchor = Some(CHIP_SLOT);
    let mut inner = inner_parts(&line.inner, plan.inner, theme);
    let switched = line.switcher.is_some() && plan.switch != Mode::Gone;
    // First on the line (the title is on the left panel): the panel's edge
    // is the line's `│`.
    if line.rail && !switched && !inner.is_empty() {
        inner.remove(0);
    }
    let mut tail: Vec<Part> = Vec::new();
    let kept: Vec<&Crumb> = line.crumbs.iter().take(plan.crumbs).collect();
    let last_crumb = line.crumbs.len().checked_sub(1);
    let sep = |s: &'static str| {
        Part::new(
            vec![Span::styled(s, Style::default().fg(theme.border))],
            0,
            None,
        )
    };
    for (i, c) in kept.iter().enumerate() {
        // A ` · ` (in `border`) keeps the first crumb from reading as one
        // more view (mock 1: `all · 127.0.0.1:9000`); the view item's own
        // padding is its leading space.
        let gap = if i > 0 {
            tail.push(sep(" · "));
            0
        } else if switched || !inner.is_empty() {
            tail.push(sep("· "));
            0
        } else {
            2
        };
        // QA-2758: the last crumb in its shorter form, as the plan says.
        let text = match plan.crumb_form.checked_sub(1) {
            Some(n) if Some(i) == last_crumb => line.crumb_forms.get(n).unwrap_or(&c.text).clone(),
            _ => c.text.clone(),
        };
        let mut p = Part::new(
            vec![Span::styled(text, Style::default().fg(theme.text))],
            gap,
            c.action.clone().map(|a| HitTarget::Button(Box::new(a))),
        );
        p.anchor = (i < ANCHORED_CRUMBS).then_some(CRUMB_SLOT + i);
        tail.push(p);
    }
    if let Some(f) = &line.filter {
        let mut p = filter_part(f, plan, plan.filter_max, theme);
        if let Some(p) = p.as_mut().filter(|_| plan.roomy && !kept.is_empty()) {
            p.gap = 3;
        }
        tail.extend(p);
    }
    if let Some(t) = &line.target {
        tail.push(target_part(t, plan, plan.filter_max, theme));
    }
    // Right after the chip (no switcher, no inner group) the chip's own
    // padding is one of the two blank cells (Held: ` Held  proxy …`).
    if !switched && inner.is_empty() {
        if let Some(first) = tail.first_mut() {
            first.gap = first.gap.min(1);
        }
    }

    // Right side: badges, chips, count (or the trail).
    let mut right: Vec<Part> = Vec::new();
    // The last right part ends in a padding cell of its own (an accent
    // badge), so a roomy gap after it is two cells, not three.
    let mut padded = false;
    if plan.badges {
        for b in &line.badges {
            padded = b.kind == BadgeKind::Accent;
            let style = match b.kind {
                BadgeKind::Accent => theme.active_tab(),
                BadgeKind::Warn => Style::default().fg(theme.warn).add_modifier(Modifier::BOLD),
                BadgeKind::Quiet => Style::default().fg(theme.text_muted),
            };
            let text = if b.kind == BadgeKind::Accent {
                format!(" {} ", b.text)
            } else {
                b.text.clone()
            };
            let gap = if right.is_empty() { 0 } else { 2 };
            right.push(Part::new(
                vec![Span::styled(text, style)],
                gap,
                b.action.clone().map(|a| HitTarget::Button(Box::new(a))),
            ));
        }
    }
    let dropped: Vec<usize> = chip_drop_order(&line.chips)
        .into_iter()
        .take(plan.chips_dropped)
        .collect();
    let mut first_chip = true;
    // The group label goes before the first kept chip it labels, and goes
    // with the last of them.
    let mut label = line
        .chip_label
        .as_ref()
        .filter(|l| (0..l.chips.min(line.chips.len())).any(|i| !dropped.contains(&i)));
    let (passing, staying): (Vec<_>, Vec<_>) =
        line.chips.iter().enumerate().partition(|(_, c)| c.passing);
    for (i, c) in passing.into_iter().chain(staying) {
        if dropped.contains(&i) {
            continue;
        }
        if let Some(l) = label.filter(|l| i < l.chips && !c.passing) {
            let gap = if right.is_empty() { 0 } else { 2 };
            right.push(Part::new(
                vec![Span::styled(
                    l.text,
                    Style::default().fg(theme.text_disabled),
                )],
                gap,
                None,
            ));
            first_chip = false;
            label = None;
        }
        let style = if c.command {
            Style::default().fg(theme.key).add_modifier(Modifier::BOLD)
        } else if c.on {
            Style::default()
                .fg(theme.key)
                .add_modifier(Modifier::BOLD | Modifier::REVERSED)
        } else {
            theme.muted()
        };
        // A filter chip of a steady line brings its own two cells for the
        // mark, so it stands one cell closer to what is before it.
        let own = u16::from(plan.mark_room && !c.command);
        let gap = match (right.is_empty(), first_chip || c.group) {
            (true, _) => 0,
            (false, true) => 2 - own,
            (false, false) => 1 - own,
        };
        first_chip = false;
        padded = false;
        // UX-02-04: an active filter chip is named by a glyph too, never
        // by colour alone (`● 4xx`).
        let mark = match (c.command, c.on) {
            (false, true) => ON_GLYPH,
            (false, false) if plan.mark_room => OFF_GLYPH,
            _ => "",
        };
        let mut label = format!("{mark}{}", c.label);
        if let Some(n) = c.count.as_ref().filter(|_| plan.chip_counts) {
            label.push(' ');
            label.push_str(n);
        }
        right.push(Part::new(
            vec![Span::styled(label, style)],
            gap,
            Some(HitTarget::Button(Box::new(c.action.clone()))),
        ));
    }
    // QA-2754: the active filters that gave way, counted, one click from
    // the view menu that lists them.
    let folded = dropped
        .iter()
        .filter(|i| line.chips.get(**i).is_some_and(|c| c.on && !c.command))
        .count();
    if line.chip_fold && folded > 0 {
        let gap = if right.is_empty() { 0 } else { 2 };
        padded = false;
        right.push(Part::new(
            vec![Span::styled(
                format!("{ON_GLYPH}+{folded}"),
                Style::default()
                    .fg(theme.key)
                    .add_modifier(Modifier::BOLD | Modifier::REVERSED),
            )],
            gap,
            Some(HitTarget::Button(Box::new(Action::ViewMenu))),
        ));
    }
    if let Some(c) = &line.count {
        let mut spans = vec![Span::styled(
            c.number(),
            Style::default().fg(theme.text).add_modifier(Modifier::BOLD),
        )];
        if plan.noun && !c.noun.is_empty() {
            spans.push(Span::styled(format!(" {}", c.noun_text()), theme.muted()));
        }
        let gap: u16 = match (right.is_empty(), plan.roomy && !padded) {
            (true, _) => 0,
            (false, true) => 3,
            (false, false) => 2,
        };
        let gap = gap.saturating_add(if plan.steady { c.spare() } else { 0 });
        // Not a control until the Space menu's `Go to id…` exists (U6): a
        // click that only says "not available" is a false affordance.
        right.push(Part::new(spans, gap, None));
    }
    let strip = line.attempts.as_ref().filter(|_| plan.attempts);
    if let Some(a) = strip {
        let after = !right.is_empty();
        right.extend(attempt_parts(a, plan, after, theme));
    }
    if let Some(t) = line
        .trail
        .as_ref()
        .filter(|_| plan.trail && strip.is_none())
    {
        let gap = if right.is_empty() { 0 } else { 2 };
        right.push(Part::new(
            vec![Span::styled(t.text.clone(), theme.muted())],
            gap,
            t.action.clone().map(|a| HitTarget::Button(Box::new(a))),
        ));
    }

    // With the rail shown the chip is not drawn (the rail's first row is the
    // view's title); the first element keeps the chip's padding cell.
    let chip = (!line.rail).then_some(chip);
    if chip.is_none() && !switched && inner.is_empty() {
        if let Some(first) = tail.first_mut() {
            first.gap = first.gap.max(1);
        }
    }
    // The switcher gets what the rest leaves (a tab window adapts to it).
    let others = Built {
        left: chip
            .iter()
            .cloned()
            .chain(inner.iter().cloned())
            .chain(tail.iter().cloned())
            .collect(),
        right: right.clone(),
    };
    let room = avail.saturating_sub(others.width());
    let switch = line
        .switcher
        .as_ref()
        .map(|s| switcher_parts(s, plan.switch, plan.title_max, room, theme))
        .unwrap_or_default();
    let mut left: Vec<Part> = chip.into_iter().collect();
    left.extend(switch);
    left.extend(inner);
    left.extend(tail);
    Built { left, right }
}

/// The attempts strip's parts under `plan`; `after` when parts precede it.
fn attempt_parts(a: &Attempts, plan: &Plan, after: bool, theme: &Theme) -> Vec<Part> {
    let mut out: Vec<Part> = Vec::new();
    let lead = |out: &Vec<Part>, inner: u16| -> u16 {
        match (out.is_empty(), after) {
            (true, true) => 2,
            (true, false) => 0,
            (false, _) => inner,
        }
    };
    let active = a.active();
    let button = |it: &Attempt| Some(HitTarget::Button(Box::new(it.action.clone())));
    if plan.attempts_active_only {
        if let Some(it) = a.items.get(active) {
            let g = lead(&out, 2);
            out.push(Part::new(attempt_spans(it, theme), g, button(it)));
        }
        return out;
    }
    if plan.attempts_word {
        let g = lead(&out, 2);
        out.push(Part::new(
            vec![Span::styled("attempts", theme.muted())],
            g,
            None,
        ));
    }
    let hidden = plan.attempts_hidden.min(active);
    if hidden > 0 {
        let g = lead(&out, 1);
        out.push(Part::new(
            vec![Span::styled(format!("‹ {hidden} more"), theme.accented())],
            g,
            Some(HitTarget::Button(Box::new(a.back.clone()))),
        ));
    }
    for (i, it) in a.items.iter().enumerate().skip(hidden) {
        // One cell after the word, two between attempts (mock 3).
        let inner = if i == hidden && hidden == 0 && plan.attempts_word {
            1
        } else {
            2
        };
        let g = lead(&out, inner);
        out.push(Part::new(attempt_spans(it, theme), g, button(it)));
    }
    out
}

/// `2 400`: the number in `text`, the status in its `http.status_*` colour,
/// bold; the shown attempt underlined as well (16 colours / `none`: the
/// underline is the cue).
fn attempt_spans(it: &Attempt, theme: &Theme) -> Vec<Span<'static>> {
    let bold = |c| Style::default().fg(c).add_modifier(Modifier::BOLD);
    let (text, style) = match it.state {
        AttemptState::Status(code) => {
            let c = match code {
                200..=299 => theme.ok,
                300..=399 => theme.info,
                400..=499 => theme.warn,
                _ => theme.danger,
            };
            (code.to_string(), bold(c))
        }
        AttemptState::Failed => ("✗".to_owned(), bold(theme.danger)),
        AttemptState::Sending => (
            crate::tools::recast::render::SENDING_GLYPH.to_owned(),
            theme.accented(),
        ),
        AttemptState::Draft => ("draft".to_owned(), Style::default().fg(theme.warn)),
    };
    let mark = |s: Style| {
        if it.active {
            s.add_modifier(Modifier::BOLD | Modifier::UNDERLINED)
        } else {
            s
        }
    };
    if it.state == AttemptState::Draft {
        return vec![Span::styled(text, mark(style))];
    }
    let mut spans = vec![
        Span::styled(it.n.to_string(), mark(Style::default().fg(theme.text))),
        Span::styled(" ", mark(Style::default())),
        Span::styled(text, mark(style)),
    ];
    if it.anchor {
        // Scry: this attempt is anchor A (a glyph, not colour alone).
        spans.push(Span::styled(" ", Style::default()));
        spans.push(Span::styled(
            "A",
            Style::default()
                .bg(theme.accent)
                .fg(theme.accent_fg)
                .add_modifier(Modifier::BOLD),
        ));
    }
    spans
}

/// The steps of the give-way order that apply to `line`, in order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Step {
    Steady,
    MarkRoom,
    ChipCounts,
    Noun,
    CrumbForm,
    Tighten,
    Chip,
    PromptShort,
    Prompt,
    Crumb,
    Window,
    Collapse,
    InnerCollapse,
    FilterCut,
    FilterDrop,
    TitleCut,
    Trail,
    AttemptOlder,
    AttemptWord,
    AttemptActive,
    AttemptGone,
    Scheme,
    PathCut,
    Badges,
    InnerGone,
    SwitchGone,
}

fn steps(line: &ContextLine) -> Vec<Step> {
    let tabs = line.switcher.as_ref().is_some_and(|s| s.tabs.is_some());
    let mut v = Vec::new();
    if line.steady {
        v.push(Step::Steady);
    }
    if line.count.as_ref().is_some_and(|c| !c.noun.is_empty()) {
        v.push(Step::Noun);
    }
    // A view switcher shows only the active view before any quick filter
    // goes (mock 3 at 80 columns: `Traffic  all · …  static scope   20`);
    // a tab strip (Recast, Ritual) keeps its place after the crumbs.
    let late = line.switcher.as_ref().is_some_and(|s| s.late);
    if line.switcher.is_some() && !tabs && !late {
        v.push(Step::Collapse);
    }
    v.push(Step::Tighten);
    // UX-02-04 (ux-loop iter 2, shell.md L7): decoration and idle things
    // give way before controls: the folded crumbs (also in the row and
    // view menus), the idle prompt down to its key, the idle `static`
    // `scope`, the idle prompt, and only then the quick filters (an active
    // chip last of all).
    // A crumb with shorter forms is state (QA-2758: Oracle's server and
    // health): it shortens and drops only once the inner group has
    // collapsed (below).
    let forms = !line.crumbs.is_empty() && !line.crumb_forms.is_empty();
    let held = if forms {
        0
    } else {
        line.crumbs_held.min(line.crumbs.len())
    };
    if !forms {
        v.extend(std::iter::repeat_n(Step::Crumb, line.crumbs.len() - held));
    }
    let idle = matches!(line.filter, Some(FilterSlot::Idle { .. }));
    if idle {
        v.push(Step::PromptShort);
    }
    if line.chips.iter().any(|c| c.count.is_some()) {
        v.push(Step::ChipCounts);
    }
    if line.steady {
        v.push(Step::MarkRoom);
    }
    let lasting = idle_lasting(&line.chips);
    v.extend(std::iter::repeat_n(Step::Chip, lasting));
    if idle {
        v.push(Step::Prompt);
    }
    let mut left = line.chips.len().saturating_sub(lasting);
    if held > 0 {
        let plain = idle_plain_steps(&line.chips);
        v.extend(std::iter::repeat_n(Step::Chip, plain));
        left = left.saturating_sub(plain);
        if matches!(line.filter, Some(FilterSlot::Active { .. })) {
            v.push(Step::FilterCut);
        }
        v.extend(std::iter::repeat_n(Step::Crumb, held));
    }
    v.extend(std::iter::repeat_n(Step::Chip, left));
    if line.switcher.is_some() && !tabs && late {
        v.push(Step::Collapse);
    }
    if line.switcher.is_some() && tabs {
        v.push(Step::Window);
        v.push(Step::Collapse);
    }
    if !line.inner.is_empty() {
        v.push(Step::InnerCollapse);
    }
    if forms {
        if line.crumb_first && !line.inner.is_empty() {
            v.push(Step::InnerGone);
        }
        v.extend(std::iter::repeat_n(Step::CrumbForm, line.crumb_forms.len()));
        // The view tab (also in the pane's own strip) goes before the state.
        if !line.inner.is_empty() {
            v.push(Step::InnerGone);
        }
        v.extend(std::iter::repeat_n(Step::Crumb, line.crumbs.len()));
    }
    if line.target.is_some() {
        // Recast's line: the target never drops.
        if tabs {
            v.push(Step::TitleCut);
        }
        if let Some(a) = &line.attempts {
            v.extend(std::iter::repeat_n(Step::AttemptOlder, a.active()));
            v.push(Step::AttemptWord);
            v.push(Step::AttemptActive);
            v.push(Step::AttemptGone);
        }
        if line.trail.is_some() {
            v.push(Step::Trail);
        }
        v.push(Step::Scheme);
        v.push(Step::PathCut);
        // An open target field scrolls to its caret: it is cut like an
        // open filter field (QA, U2 review: a long URL being edited pushed
        // the caret off the line).
        if line.target.as_ref().is_some_and(|t| t.editing.is_some()) {
            v.push(Step::FilterCut);
        }
    } else if line.trail.is_some() {
        v.push(Step::Trail);
    }
    if matches!(
        line.filter,
        Some(FilterSlot::Active { .. } | FilterSlot::Editing { .. })
    ) {
        v.push(Step::FilterCut);
    }
    if !line.badges.is_empty() {
        v.push(Step::Badges);
    }
    if !line.inner.is_empty() {
        v.push(Step::InnerGone);
    }
    if line.switcher.is_some() {
        v.push(Step::SwitchGone);
    }
    // An active filter text is state (L7): it outlasts everything but the
    // chip and the count, which are the last two things left.
    if matches!(line.filter, Some(FilterSlot::Active { .. })) {
        v.push(Step::FilterDrop);
    }
    v
}

/// The widest form of `line` that fits `avail` cells, by the give-way order
/// (see the module docs). The chip and the count are never dropped; when
/// even they do not fit, [`render`] clips.
pub fn fit(line: &ContextLine, avail: u16, theme: &Theme) -> Plan {
    let plan = fit_steps(line, avail, theme);
    // The noun and the roomy gaps went first, but take leftover room back
    // (mock 1 at the 62-cell list: `/ filter…   static scope   20 flows`).
    let has_noun = line.count.as_ref().is_some_and(|c| !c.noun.is_empty());
    let back = [
        Plan {
            noun: has_noun,
            roomy: true,
            ..plan
        },
        Plan {
            noun: has_noun,
            ..plan
        },
    ];
    back.into_iter()
        .filter(|p| *p != plan)
        .find(|p| build(line, p, avail, theme).width() <= avail)
        .unwrap_or(plan)
}

/// [`fit`]'s walk down the give-way steps.
fn fit_steps(line: &ContextLine, avail: u16, theme: &Theme) -> Plan {
    let mut plan = Plan::full(line);
    let need = |p: &Plan| build(line, p, avail, theme).width();
    if need(&plan) <= avail {
        return plan;
    }
    for step in steps(line) {
        let over = need(&plan).saturating_sub(avail);
        match step {
            Step::Steady => plan.steady = false,
            Step::MarkRoom => plan.mark_room = false,
            Step::ChipCounts => plan.chip_counts = false,
            Step::Noun => plan.noun = false,
            Step::Tighten => plan.roomy = false,
            Step::Chip => plan.chips_dropped = chip_step(&line.chips, plan.chips_dropped),
            Step::PromptShort => plan.prompt_short = true,
            Step::Prompt => plan.prompt = false,
            Step::CrumbForm => plan.crumb_form += 1,
            Step::Crumb => plan.crumbs = plan.crumbs.saturating_sub(1),
            Step::Window => plan.switch = Mode::Window,
            Step::Collapse => plan.switch = Mode::Active,
            Step::InnerCollapse => plan.inner = Mode::Active,
            Step::FilterCut => {
                let now = filter_width(line, &plan, theme);
                // The text keeps `MIN_FILTER` cells; the key or prefix in
                // front of it is extra (QA-1625).
                let min = filter_lead(line).saturating_add(MIN_FILTER);
                plan.filter_max = Some(now.saturating_sub(over).max(min));
            }
            Step::FilterDrop => plan.filter = false,
            Step::TitleCut => {
                let now = active_title_width(line);
                plan.title_max = Some(now.saturating_sub(over).max(MIN_TITLE));
            }
            Step::Trail => plan.trail = false,
            Step::AttemptOlder => plan.attempts_hidden += 1,
            Step::AttemptWord => plan.attempts_word = false,
            Step::AttemptActive => plan.attempts_active_only = true,
            Step::AttemptGone => plan.attempts = false,
            Step::Scheme => plan.scheme = false,
            Step::PathCut => {
                let now = line.target.as_ref().map_or(0, |t| width(&t.path));
                plan.path_max = Some(now.saturating_sub(over));
            }
            Step::Badges => plan.badges = false,
            Step::InnerGone => plan.inner = Mode::Gone,
            Step::SwitchGone => plan.switch = Mode::Gone,
        }
        if need(&plan) <= avail {
            return plan;
        }
    }
    plan
}

/// Cells the filter (or the target field) takes under `plan`.
fn filter_width(line: &ContextLine, plan: &Plan, theme: &Theme) -> u16 {
    if let Some(f) = &line.filter {
        return filter_part(f, plan, plan.filter_max, theme).map_or(0, |p| p.width());
    }
    line.target
        .as_ref()
        .map_or(0, |t| target_part(t, plan, plan.filter_max, theme).width())
}

/// Cells in front of the filter's (or the target field's) text: the key
/// and its space, the field's prefix, or `to `.
fn filter_lead(line: &ContextLine) -> u16 {
    match &line.filter {
        Some(FilterSlot::Active { key, .. }) => width(key).saturating_add(1),
        Some(FilterSlot::Editing { prefix, .. }) => width(prefix),
        Some(FilterSlot::Idle { .. }) => 0,
        None => line.target.as_ref().map_or(0, |_| 3),
    }
}

/// Cells of the active tab's title.
fn active_title_width(line: &ContextLine) -> u16 {
    line.switcher
        .as_ref()
        .and_then(|s| s.items.iter().find(|i| i.active))
        .map_or(0, |i| width(&i.label))
}

/// Draws `line` into the one-row `area` and records its hit regions and
/// anchors; returns the caret cell of an open, focused field. Pure: reads
/// the line, writes the buffer and the hit map.
pub fn render(
    line: &ContextLine,
    area: Rect,
    buf: &mut Buffer,
    hits: &mut HitMap,
    theme: &Theme,
) -> Option<Position> {
    if area.height == 0 || area.width == 0 {
        return None;
    }
    let row = Rect { height: 1, ..area };
    let bar = Style::default().bg(theme.surface).fg(theme.text);
    for x in row.left()..row.right() {
        if let Some(cell) = buf.cell_mut((x, row.y)) {
            cell.reset();
            cell.set_symbol(" ");
            cell.set_style(bar);
        }
    }
    let mut plan = fit(line, area.width, theme);
    let mut built = build(line, &plan, area.width, theme);
    // An open field takes the room the rest leaves, so it reads as one
    // control and the caret has somewhere to go.
    let spare = area.width.saturating_sub(built.width());
    if spare > 0 && field_open(line) {
        let now = filter_width(line, &plan, theme);
        plan.filter_max = Some(now.saturating_add(spare));
        built = build(line, &plan, area.width, theme);
    }
    let right_w = total(&built.right);
    let right_x = area.right().saturating_sub(1).saturating_sub(right_w);
    let left_end = if built.right.is_empty() {
        area.right()
    } else {
        right_x.saturating_sub(2).max(area.x)
    };
    let mut x = area.x;
    let mut caret = None;
    for p in &built.left {
        x = x.saturating_add(p.gap);
        if x >= left_end {
            break;
        }
        let w = place(p, x, row.y, left_end - x, buf, hits);
        if let Some(c) = p.caret {
            caret = Some(x.saturating_add(c));
            hits.text_field(Rect::new(x, row.y, w, 1));
        }
        if let Some(slot) = p.anchor {
            hits.note(
                CONTEXT_NOTE,
                slot,
                LayoutNote::Area(Rect::new(x, row.y, w, 1)),
            );
            if slot == CHIP_SLOT {
                let at = Rect::new(x, row.y, w, 1);
                super::rail::place_title(at, hits);
            }
        }
        x = x.saturating_add(w);
    }
    let mut rx = right_x.max(x);
    for p in &built.right {
        rx = rx.saturating_add(p.gap);
        if rx >= area.right() {
            break;
        }
        let w = place(p, rx, row.y, area.right() - rx, buf, hits);
        rx = rx.saturating_add(w);
    }
    caret
        .filter(|c| *c < left_end)
        .map(|c| Position::new(c, row.y))
}

/// True while `line` holds an open field (the filter or Recast's target).
fn field_open(line: &ContextLine) -> bool {
    matches!(line.filter, Some(FilterSlot::Editing { .. }))
        || line.target.as_ref().is_some_and(|t| t.editing.is_some())
}

/// Draws `p` at `x` in at most `room` cells, records its hit; returns the
/// cells drawn.
fn place(p: &Part, x: u16, y: u16, room: u16, buf: &mut Buffer, hits: &mut HitMap) -> u16 {
    let line = Line::from(p.spans.clone());
    let (end, _) = buf.set_line(x, y, &line, room);
    let w = end.saturating_sub(x);
    if let Some(hit) = &p.hit {
        if w > 0 {
            hits.push(Rect::new(x, y, w, 1), hit.clone());
        }
    }
    w
}

/// The line as plain text in `avail` cells (tests and the status line's
/// measurements).
#[cfg(test)]
pub fn text(line: &ContextLine, avail: u16, theme: &Theme) -> String {
    let mut buf = Buffer::empty(Rect::new(0, 0, avail, 1));
    let mut hits = HitMap::new();
    let _ = render(line, Rect::new(0, 0, avail, 1), &mut buf, &mut hits, theme);
    let mut s = String::new();
    for x in 0..avail {
        s.push_str(buf[(x, 0)].symbol());
    }
    s.trim_end().to_owned()
}

#[cfg(test)]
mod tests;
