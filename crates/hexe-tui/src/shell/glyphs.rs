//! The lens shell's new glyphs and their plain fallbacks (`docs/ux/shell.md`
//! L15; `[ui] glyphs`, L17 decision 4).
//!
//! | Glyph | Meaning | Plain |
//! |---|---|---|
//! | `▏▎▍▌▋▊▉█` | size-bar steps, 8 per cell | `#` per started cell |
//! | `▀` | minimap cell (fg upper slice, bg lower) | minimap not drawn |
//! | `┄` | dashed rule inside one pane (U4) | `-` |
//! | `▄` | the Map's status bar (reserved, U8) | the worst class in text |
//! | `▎` | change mark (later merge) | `*` |
//! | `▁▂▃▄▅▆▇█` | sparkline steps (the stats bar) | sparkline not drawn |
//! | `⠤⠶⠿` | sparkline steps of a one-row stats bar (air below) | sparkline not drawn |
//! | `▄` `▀` | the top bar panel's upper and lower edge (half a row) | not drawn |
//!
//! WP-01 (REDESIGN §2.5, A-539): [`Glyph`] names **every** glyph of the
//! redesign with its plain pair, and [`Glyphs::glyph`] is the one way to
//! draw one; the functions above delegate to it, views adopt it in their
//! own packages.
//!
//! Like the shell, the resolved [`Glyphs`] ride on the
//! [`Theme`](crate::theme::Theme) ([`crate::theme::Theme::glyphs`]), so
//! render paths read them from `cx.theme` and stay pure.

use crate::theme::TermEnv;

/// A full size-bar cell (8 steps).
pub const BAR_FULL: char = '█';
/// Partial size-bar cells, 1 to 7 eighths.
pub const BAR_EIGHTHS: [char; 7] = ['▏', '▎', '▍', '▌', '▋', '▊', '▉'];
/// The plain size bar: one per started cell.
pub const BAR_PLAIN: char = '#';
/// Sparkline steps, lowest first (the stats bar's traffic and RAM).
pub const SPARK: [char; 8] = ['▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'];
/// Sparkline steps for a bar one row high, lowest first: braille dots that
/// leave the cell's lowest quarter empty, so the graph stands clear of the
/// row below and of the bar's underline.
pub const SPARK_LOW: [char; 3] = ['⠤', '⠶', '⠿'];
/// The top edge of the top bar panel: the band fills the lower half.
pub const PANEL_TOP: &str = "▄";
/// The lower edge of the top bar panel: the band fills the upper half.
pub const PANEL_BOTTOM: &str = "▀";
/// A minimap cell: two list slices (upper = fg, lower = bg).
pub const MINIMAP: &str = "▀";
/// The dashed rule between a stacked request and response (U4).
pub const DASHED_RULE: &str = "┄";
/// [`DASHED_RULE`] in plain glyphs.
pub const DASHED_RULE_PLAIN: &str = "-";

/// `[ui] glyphs`: which glyphs the lens shell draws.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Hash)]
pub enum GlyphSetting {
    /// Plain on the Linux console (`TERM=linux`) or a non-UTF-8 locale,
    /// else Unicode.
    #[default]
    Auto,
    /// Always the block and box glyphs.
    Unicode,
    /// Always the ASCII fallbacks.
    Plain,
}

/// The accepted `[ui] glyphs` spellings, for messages.
pub const GLYPH_VALUES: &str = r#""auto", "unicode" or "plain""#;

impl GlyphSetting {
    /// Parses a `[ui] glyphs` value; `None` for anything else.
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "auto" => Some(Self::Auto),
            "unicode" => Some(Self::Unicode),
            "plain" => Some(Self::Plain),
            _ => None,
        }
    }

    /// The glyphs to draw in `env`.
    pub fn resolve(self, env: &TermEnv) -> Glyphs {
        match self {
            Self::Unicode => Glyphs::Unicode,
            Self::Plain => Glyphs::Plain,
            Self::Auto if env.term.as_deref() == Some("linux") => Glyphs::Plain,
            Self::Auto if env.locale.as_deref().is_some_and(|l| !is_utf8_locale(l)) => {
                Glyphs::Plain
            }
            Self::Auto => Glyphs::Unicode,
        }
    }
}

impl GlyphSetting {
    /// [`Self::resolve`] with the glyphs of a terminal the user chose (Q9):
    /// `auto` takes them, except that a non-UTF-8 locale still draws plain.
    pub fn resolve_hinted(self, env: &TermEnv, chosen: Option<Glyphs>) -> Glyphs {
        match (self, chosen) {
            (Self::Auto, Some(g)) => {
                if env.locale.as_deref().is_some_and(|l| !is_utf8_locale(l)) {
                    Glyphs::Plain
                } else {
                    g
                }
            }
            _ => self.resolve(env),
        }
    }
}

/// True if a locale name (`en_US.UTF-8`, `C.utf8`) names UTF-8.
fn is_utf8_locale(l: &str) -> bool {
    let l = l.to_ascii_lowercase();
    l.contains("utf-8") || l.contains("utf8")
}

/// The glyphs drawn (resolved from [`GlyphSetting`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Hash)]
pub enum Glyphs {
    /// Block and box glyphs.
    #[default]
    Unicode,
    /// ASCII fallbacks; the minimap is not drawn.
    Plain,
}

impl Glyphs {
    /// True when the minimap may be drawn (it has no plain form).
    pub fn minimap(self) -> bool {
        self == Self::Unicode
    }

    /// The dashed rule glyph.
    pub fn dashed_rule(self) -> &'static str {
        self.glyph(Glyph::DashedRule)
    }

    /// `g` in these glyphs: its Unicode form, or its plain ASCII form
    /// (REDESIGN §2.5). The one way to draw a glyph (WP-01; views adopt it
    /// in their own packages).
    pub fn glyph(self, g: Glyph) -> &'static str {
        let (unicode, plain) = g.forms();
        match self {
            Self::Unicode => unicode,
            Self::Plain => plain,
        }
    }

    /// Spinner frame `frame` (wraps): braille dots, or `-\|/` plain.
    #[allow(dead_code)] // adopted by later packages
    pub fn spinner(self, frame: usize) -> &'static str {
        const UNICODE: [&str; 8] = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧"];
        const PLAIN: [&str; 4] = ["-", "\\", "|", "/"];
        match self {
            Self::Unicode => UNICODE[frame % UNICODE.len()],
            Self::Plain => PLAIN[frame % PLAIN.len()],
        }
    }
}

/// Defines [`Glyph`], [`Glyph::ALL`] and the forms from one table, so a
/// glyph can never be missing from `ALL` or lack a plain form.
macro_rules! glyph_table {
    ($( $(#[$doc:meta])* $variant:ident => ($unicode:expr, $plain:expr); )*) => {
        /// Every glyph of REDESIGN §2.5, one meaning each, with its plain
        /// fallback ([`Glyphs::glyph`]).
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        #[allow(dead_code)] // adopted by later packages
        pub enum Glyph {
            $( $(#[$doc])* $variant, )*
        }

        impl Glyph {
            /// Every glyph, in REDESIGN §2.5 order (built from the same
            /// table as the enum, so it is exhaustive).
            #[allow(dead_code)] // tests
            pub const ALL: &'static [Glyph] = &[$(Glyph::$variant),*];

            /// `(unicode, plain)`.
            const fn forms(self) -> (&'static str, &'static str) {
                match self {
                    $(Glyph::$variant => ($unicode, $plain),)*
                }
            }
        }
    };
}

glyph_table! {
    /// `━` the focused pane's rule.
    RuleFocused => ("━", "=");
    /// `─` an unfocused rule.
    Rule => ("─", "-");
    /// `┄` the dashed rule between a stacked request and response (U4).
    DashedRule => (DASHED_RULE, DASHED_RULE_PLAIN);
    /// `│` column separator, status segment separator.
    Separator => ("│", "|");
    /// `▸` focus marker, selected row.
    Focus => ("▸", ">");
    /// `›` opens a submenu.
    Submenu => ("›", ">");
    /// `›` breadcrumb separator.
    Crumb => ("›", "/");
    /// `›` a clipped line end.
    Clipped => ("›", ">");
    /// `‹` more items off-screen to the left (clickable).
    MoreLeft => ("‹", "<");
    /// `›` more items off-screen to the right (clickable).
    MoreRight => ("›", ">");
    /// `·` separator inside a segment.
    Dot => ("·", "-");
    /// `…` cut text.
    Ellipsis => ("…", "...");
    /// `▾` opens a menu (dropdown, chip menu).
    Dropdown => ("▾", "v");
    /// `▲` the list is sorted ascending by this column (QA-2755).
    SortAsc => ("▲", "^");
    /// `▼` the list is sorted descending by this column.
    SortDesc => ("▼", "v");
    /// `↓` content below the fold (`↓ N more`).
    MoreBelow => ("↓", "v");
    /// `↑` content above the fold (`↑ N above`).
    MoreAbove => ("↑", "^");
    /// `●` in scope; also the proxy dot.
    ScopeIn => ("●", "*");
    /// `○` partly in scope.
    ScopePartly => ("○", "o");
    /// `×` excluded.
    ScopeExcluded => ("×", "x");
    /// `✓` ok.
    Ok => ("✓", "ok");
    /// `!` caveat or warning.
    Warn => ("!", "!");
    /// `✗` error or failed.
    Error => ("✗", "x");
    /// `↻` running / in flight (only).
    Running => ("↻", "~");
    /// `←` "rerun of / from #N" (`←N`).
    RerunOf => ("←", "<-");
    /// `■` cancelled / stop.
    Cancelled => ("■", "#");
    /// `+` marked (Mark rows, insertion).
    Marked => ("+", "+");
    /// A favourite (an operation the user marked).
    Favourite => ("★", "*");
    /// The mark offered on something that is no favourite.
    FavouriteOff => ("☆", "o");
    /// `•` unsent edits.
    Unsent => ("•", "*");
    /// `◆` the open project.
    Project => ("◆", "@");
    /// `◇` plugin-provided.
    Plugin => ("◇", "<>");
    /// `▎` change mark.
    ChangeMark => ("▎", "*");
    /// `+` diff gutter: added.
    DiffAdd => ("+", "+");
    /// `−` diff gutter: removed.
    DiffRemove => ("−", "-");
    /// `~` diff gutter: changed.
    DiffChange => ("~", "~");
    /// `█` a full size-bar cell (partial cells: [`Glyphs::bar`]).
    BarFull => ("█", "#");
    /// `▀` minimap cell; plain draws nothing (`""`), the minimap is off.
    Minimap => (MINIMAP, "");
    /// `»` a tab in editor text.
    Tab => ("»", ">");
    /// `│` a scroll bar's track (playtest A3).
    ScrollTrack => ("│", "|");
    /// `─` a horizontal scroll bar's track.
    ScrollTrackH => ("─", "-");
    /// `█` a scroll bar's thumb.
    ScrollThumb => ("█", "#");
    /// `□` menu icon: copy (playtest K6; the menu icons are one cell in
    /// both forms, `menu::icons`).
    IconCopy => ("□", "=");
    /// `▣` menu icon: paste.
    IconPaste => ("▣", "\"");
    /// `↦` menu icon: send to another tool (not `→`, which leads the
    /// pivot rows' labels).
    IconSend => ("↦", ">");
    /// `↓` menu icon: save, export, download.
    IconSave => ("↓", "v");
    /// `−` menu icon: delete, remove, clear.
    IconDelete => ("−", "-");
    /// `≡` menu icon: filter, search.
    IconFilter => ("≡", "%");
    /// `↗` menu icon: open, show, go to.
    IconOpen => ("↗", "^");
}

impl Glyphs {
    /// A sparkline of `levels` (0 lowest, 7 highest; higher is clamped),
    /// one cell each; `None` in plain glyphs, where none is drawn.
    pub fn spark(self, levels: &[u8]) -> Option<String> {
        match self {
            Self::Unicode => Some(
                levels
                    .iter()
                    .map(|&l| SPARK[usize::from(l).min(SPARK.len() - 1)])
                    .collect(),
            ),
            Self::Plain => None,
        }
    }

    /// [`Self::spark`] in [`SPARK_LOW`]'s three steps (a one-row bar).
    pub fn spark_low(self, levels: &[u8]) -> Option<String> {
        match self {
            Self::Unicode => Some(
                levels
                    .iter()
                    .map(|&l| match l {
                        0..=2 => SPARK_LOW[0],
                        3..=5 => SPARK_LOW[1],
                        _ => SPARK_LOW[2],
                    })
                    .collect(),
            ),
            Self::Plain => None,
        }
    }

    /// A bar of `steps` eighths, padded with spaces to `cells` cells (at
    /// most `cells * 8` steps are drawn).
    pub fn bar(self, steps: u32, cells: u16) -> String {
        let cells_n = u32::from(cells);
        let steps = steps.min(cells_n.saturating_mul(8));
        let mut out = String::with_capacity(usize::from(cells) * 3);
        match self {
            Self::Unicode => {
                let full = steps / 8;
                let rest = steps % 8;
                for _ in 0..full {
                    out.push(BAR_FULL);
                }
                if rest > 0 {
                    let i = usize::try_from(rest - 1).unwrap_or(0);
                    out.push(BAR_EIGHTHS.get(i).copied().unwrap_or(BAR_FULL));
                }
            }
            Self::Plain => {
                for _ in 0..steps.div_ceil(8) {
                    out.push(BAR_PLAIN);
                }
            }
        }
        let used = out.chars().count();
        for _ in used..usize::from(cells) {
            out.push(' ');
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env(term: Option<&str>, locale: Option<&str>) -> TermEnv {
        TermEnv {
            term: term.map(str::to_owned),
            locale: locale.map(str::to_owned),
            ..TermEnv::default()
        }
    }

    #[test]
    fn auto_is_plain_on_the_console_and_non_utf8_locales() {
        let a = GlyphSetting::Auto;
        assert_eq!(
            a.resolve(&env(Some("linux"), Some("en_US.UTF-8"))),
            Glyphs::Plain
        );
        assert_eq!(a.resolve(&env(Some("xterm"), Some("C"))), Glyphs::Plain);
        assert_eq!(
            a.resolve(&env(Some("xterm"), Some("de_DE.ISO-8859-1"))),
            Glyphs::Plain
        );
        assert_eq!(
            a.resolve(&env(Some("xterm"), Some("C.utf8"))),
            Glyphs::Unicode
        );
        assert_eq!(
            a.resolve(&env(Some("xterm-256color"), None)),
            Glyphs::Unicode
        );
        assert_eq!(
            GlyphSetting::Unicode.resolve(&env(Some("linux"), Some("C"))),
            Glyphs::Unicode
        );
        assert_eq!(GlyphSetting::Plain.resolve(&env(None, None)), Glyphs::Plain);
        assert_eq!(GlyphSetting::parse("plain"), Some(GlyphSetting::Plain));
        assert_eq!(GlyphSetting::parse("ascii"), None);
    }

    #[test]
    fn sparklines_are_eighth_blocks_and_absent_in_plain() {
        assert_eq!(
            Glyphs::Unicode.spark(&[0, 1, 3, 7, 9]).as_deref(),
            Some("▁▂▄██")
        );
        assert_eq!(Glyphs::Plain.spark(&[0, 7]), None);
        assert_eq!(
            Glyphs::Unicode.spark_low(&[0, 2, 3, 6, 9]).as_deref(),
            Some("⠤⠤⠶⠿⠿")
        );
        assert_eq!(Glyphs::Plain.spark_low(&[0, 7]), None);
    }

    #[test]
    fn bars_are_eighths_or_hashes() {
        let u = Glyphs::Unicode;
        assert_eq!(u.bar(0, 4), "    ");
        assert_eq!(u.bar(1, 4), "▏   ");
        assert_eq!(u.bar(2, 4), "▎   ");
        assert_eq!(u.bar(19, 4), "██▍ ");
        assert_eq!(u.bar(32, 4), "████");
        assert_eq!(u.bar(99, 4), "████", "capped at the cells");
        let p = Glyphs::Plain;
        assert_eq!(p.bar(1, 4), "#   ");
        assert_eq!(p.bar(8, 4), "#   ");
        assert_eq!(p.bar(9, 4), "##  ");
        assert_eq!(p.bar(32, 4), "####");
        assert!(!p.minimap() && u.minimap());
        assert_eq!(p.dashed_rule(), "-");
        assert_eq!(u.dashed_rule(), "┄");
    }

    /// WP-01 (A-539): every glyph has a one-cell Unicode form and an ASCII
    /// plain form (empty only for the minimap, which plain does not draw).
    #[test]
    fn every_glyph_has_a_single_width_unicode_and_an_ascii_plain_form() {
        use unicode_width::UnicodeWidthStr;
        let mut seen = std::collections::HashSet::new();
        assert_eq!(Glyph::ALL.len(), 49);
        for &g in Glyph::ALL {
            assert!(seen.insert(g), "{g:?} listed twice");
            let u = Glyphs::Unicode.glyph(g);
            let p = Glyphs::Plain.glyph(g);
            assert_eq!(u.chars().count(), 1, "{g:?} {u:?}");
            assert_eq!(UnicodeWidthStr::width(u), 1, "{g:?} {u:?}");
            assert!(p.is_ascii(), "{g:?} {p:?}");
            assert!(p.chars().all(|c| !c.is_ascii_control()), "{g:?}");
            assert_eq!(p.is_empty(), g == Glyph::Minimap, "{g:?}");
        }
        for i in 0..16 {
            assert_eq!(UnicodeWidthStr::width(Glyphs::Unicode.spinner(i)), 1);
            assert!(Glyphs::Plain.spinner(i).is_ascii());
        }
        assert_eq!(Glyphs::Unicode.glyph(Glyph::Focus), "▸");
        assert_eq!(Glyphs::Plain.glyph(Glyph::Crumb), "/");
        assert_eq!(Glyphs::Plain.glyph(Glyph::Ellipsis), "...");
        assert_eq!(Glyphs::Plain.spinner(5), "\\");
    }
}
