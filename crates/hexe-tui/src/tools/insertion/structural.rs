//! The Structural strip of insertion-reveal mode (SC4,
//! `docs/ux/insertion-structural.md` §2–§6): the structural points (method,
//! whole path, appended header / parameter / member / field, raw JSON
//! value, names and keys) are not painted in the editor, where they would
//! bracket the same bytes twice; they live in one extra row under the text,
//! one chip per **family**. This module holds the family table, the strip's
//! layout (give-way, compact form, the 16-colour and `none` forms) and the
//! legend's clause. Pure: no state, no I/O.

use hexe_core::insertion::{Context, InsertionPoint};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span as TextSpan};

use crate::theme::{Depth, Theme};

/// The strip's label (also its click target: the families menu).
pub const LABEL: &str = "Structural";

/// A chip of the strip: one family of structural points, in request order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Family {
    /// `method`.
    Method,
    /// `path.full`.
    Path,
    /// `path.suffix`.
    Suffix,
    /// `header.append`.
    Header,
    /// `param.append`.
    Param,
    /// `body.json.append`.
    Member,
    /// `body.form.append`.
    Field,
    /// `body.json.raw`.
    Raw,
    /// `param.name`, `body.form.name`, `body.json.key`.
    Names,
    /// `body.xml.prolog`: the zero-width spot before an XML root element
    /// (SC7 review S3; it has no bytes to paint in the editor).
    Prolog,
}

impl Family {
    /// The family of a structural point's context, if it is one.
    pub fn of(context: &Context) -> Option<Self> {
        Some(match context {
            Context::Method => Self::Method,
            Context::PathFull => Self::Path,
            Context::PathSuffix => Self::Suffix,
            Context::HeaderAppend => Self::Header,
            Context::ParamAppend => Self::Param,
            Context::BodyJsonAppend(_) => Self::Member,
            Context::BodyFormAppend => Self::Field,
            Context::BodyJsonRaw(_) => Self::Raw,
            Context::ParamName | Context::BodyFormName | Context::BodyJsonKey => Self::Names,
            Context::BodyXmlProlog => Self::Prolog,
            _ => return None,
        })
    }

    /// The chip's short word (the legend spells the taxonomy label).
    pub fn word(self) -> &'static str {
        match self {
            Self::Method => "method",
            Self::Path => "path",
            Self::Suffix => "/suffix",
            Self::Header => "+header",
            Self::Param => "+param",
            Self::Member => "+member",
            Self::Field => "+field",
            Self::Raw => "raw",
            Self::Names => "names",
            Self::Prolog => "prolog",
        }
    }

    /// True for the append families Ritual cannot place a point at yet
    /// (§5.4: their Ritual-run rows are disabled with a reason).
    pub fn is_append(self) -> bool {
        matches!(
            self,
            Self::Header | Self::Param | Self::Member | Self::Field
        )
    }
}

/// True if `point` is an append point Ritual cannot place yet.
pub fn is_append_point(point: &InsertionPoint) -> bool {
    Family::of(&point.context).is_some_and(Family::is_append)
}

/// One family on the strip: its points are `start..start + count` of the
/// view's structural list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Chip {
    /// The family.
    pub family: Family,
    /// Its first point in the structural list.
    pub start: usize,
    /// How many points it has.
    pub count: usize,
    /// One of them is hot.
    pub hot: bool,
    /// One of them is marked.
    pub marked: bool,
}

/// What the strip draws, and where each clickable item sits (cells from
/// the strip's left edge).
#[derive(Debug, Clone, PartialEq)]
pub struct StripLayout {
    /// The line to draw.
    pub line: Line<'static>,
    /// The `Structural` label (or the compact `Structural ▸ N`, or the
    /// `▸ N` cue for chips the give-way dropped), if drawn: the families
    /// menu's click target.
    pub label: Option<(u16, u16)>,
    /// Each drawn chip: `(x, width, chip index)`.
    pub chips: Vec<(u16, u16, usize)>,
    /// The compact form is drawn (the label opens the families menu).
    pub compact: bool,
}

/// `×N`, `×99+` above 99, nothing for one.
fn count_text(n: usize) -> String {
    match n {
        0 | 1 => String::new(),
        2..=99 => format!(" ×{n}"),
        _ => " ×99+".to_owned(),
    }
}

/// The text of one chip (without its leading gap).
fn chip_text(chip: &Chip, depth: Depth) -> (String, String) {
    let mark = if chip.marked { " [+]" } else { "" };
    let word = if depth == Depth::None {
        if chip.hot {
            format!("[>{}<]{mark}", chip.family.word())
        } else {
            format!("[ {} ]{mark}", chip.family.word())
        }
    } else {
        format!("{}{mark}", chip.family.word())
    };
    (word, count_text(chip.count))
}

/// Cell width of a plain string.
pub(super) fn cells(s: &str) -> u16 {
    u16::try_from(TextSpan::raw(s).width()).unwrap_or(u16::MAX)
}

/// The strip for `chips` in `width` cells (§2 give-way): everything with
/// the label; else without the label; else chips dropped whole from the
/// right (the first, `method`, stays) behind a `▸ N` cue when it fits;
/// `compact` (narrow lens, or not even
/// the first chip fits) draws only `Structural ▸ N`.
pub fn layout(chips: &[Chip], width: u16, compact: bool, theme: &Theme) -> StripLayout {
    let depth = theme.depth();
    let texts: Vec<(String, String)> = chips.iter().map(|c| chip_text(c, depth)).collect();
    let chip_w = |i: usize| -> u16 {
        texts.get(i).map_or(0, |(w, n)| {
            2u16.saturating_add(cells(w)).saturating_add(cells(n))
        })
    };
    let label_w = 1 + cells(LABEL);
    let all: u16 = (0..chips.len()).map(chip_w).fold(0, u16::saturating_add);
    // UX should-fix 2: chips dropped from the right leave a `▸ N` cue (the
    // families menu's click target, where the label was).
    let cue = |hidden: usize| format!("  ▸ {hidden}");
    let mut shown = chips.len();
    let mut with_label = true;
    if !compact && label_w.saturating_add(all) > width {
        with_label = false;
        let mut used = all;
        let need = |shown: usize, used: u16| {
            let hidden = chips.len() - shown;
            used.saturating_add(if hidden > 0 { cells(&cue(hidden)) } else { 0 })
        };
        while shown > 1 && need(shown, used) > width {
            shown -= 1;
            used = used.saturating_sub(chip_w(shown));
        }
    }
    let too_narrow = !compact && !with_label && chip_w(0) > width;
    if compact || too_narrow || chips.is_empty() {
        let text = format!(" {LABEL} ▸ {}", chips.len());
        let w = cells(&text).min(width);
        return StripLayout {
            line: Line::from(TextSpan::styled(text, theme.muted())),
            label: Some((0, w)),
            chips: Vec::new(),
            compact: true,
        };
    }
    let mut spans: Vec<TextSpan<'static>> = Vec::new();
    let mut x: u16 = 0;
    let mut label = None;
    if with_label {
        spans.push(TextSpan::styled(format!(" {LABEL}"), theme.muted()));
        label = Some((0, label_w));
        x = label_w;
    }
    let mut hits = Vec::new();
    for (i, (chip, (word, count))) in chips.iter().zip(&texts).enumerate().take(shown) {
        spans.push(TextSpan::raw("  "));
        let start = x.saturating_add(2);
        spans.push(TextSpan::styled(word.clone(), chip_style(chip, theme)));
        if !count.is_empty() {
            spans.push(TextSpan::styled(count.clone(), theme.muted()));
        }
        let w = cells(word).saturating_add(cells(count));
        hits.push((start, w, i));
        x = start.saturating_add(w);
    }
    let hidden = chips.len().saturating_sub(shown);
    let text = cue(hidden);
    if hidden > 0 && x.saturating_add(cells(&text)) <= width {
        // The cue opens the families menu, as the label does (it starts
        // after its two-cell gap).
        label = Some((x.saturating_add(2), cells(&text).saturating_sub(2)));
        spans.push(TextSpan::styled(text, theme.muted()));
    }
    StripLayout {
        line: Line::from(spans),
        label,
        chips: hits,
        compact: false,
    }
}

/// True when the whole strip, its label included, fits `width` (SC7 §6:
/// with an Inside strip under it, a Structural strip that does not fit
/// takes its compact form so the label stays on screen).
pub fn full_fits(chips: &[Chip], width: u16, theme: &Theme) -> bool {
    let depth = theme.depth();
    let all = chips
        .iter()
        .map(|c| {
            let (w, n) = chip_text(c, depth);
            2u16.saturating_add(cells(&w)).saturating_add(cells(&n))
        })
        .fold(1 + cells(LABEL), u16::saturating_add);
    all <= width
}

/// A chip's style (§6): `text`; the hot one on `insertion` (reverse video
/// in 16 colours; in `none` the `[>…<]` brackets are the cue, no attribute).
fn chip_style(chip: &Chip, theme: &Theme) -> Style {
    chip_style_of(chip.hot, theme)
}

/// A chip's style by whether it is hot (shared with the Inside strip).
pub(super) fn chip_style_of(hot: bool, theme: &Theme) -> Style {
    let base = Style::default().fg(theme.text);
    if !hot {
        return base;
    }
    match theme.depth() {
        Depth::None => Style::default(),
        Depth::C16 => base.add_modifier(Modifier::REVERSED),
        _ => Style::default().bg(theme.insertion).fg(theme.insertion_fg),
    }
}

/// The legend's muted clause for a structural point (§4): what Enter will
/// do to the request.
pub fn clause(point: &InsertionPoint) -> &'static str {
    match &point.context {
        Context::Method => "replaces the method, body and framing kept",
        Context::PathFull => "replaces the whole path",
        Context::PathSuffix => "appends after the path",
        Context::HeaderAppend => "adds one header line",
        Context::ParamAppend if point.name.is_empty() => "adds a query pair",
        Context::ParamAppend => "adds a second copy",
        Context::BodyFormAppend => "adds one field",
        Context::BodyJsonAppend(_) => "adds one member",
        Context::BodyJsonRaw(_) => "replaces the whole value, quotes included",
        Context::BodyXmlProlog => "inserts before the root element",
        _ => "attacks the name, not the value",
    }
}

/// The legend's subject after the label (§4): the method or path, the
/// parameter or key name, the object's json-path (`$`, `$.user`); empty
/// for `header.append`. `path` is the request's path (for `path.suffix`).
pub fn subject(point: &InsertionPoint, path: &str) -> String {
    match &point.context {
        Context::Method | Context::PathFull => {
            String::from_utf8_lossy(&point.base_value).into_owned()
        }
        Context::PathSuffix => path.to_owned(),
        Context::HeaderAppend | Context::BodyXmlProlog => String::new(),
        Context::BodyJsonAppend(p) if p.is_empty() => "$".to_owned(),
        Context::BodyJsonAppend(p) => format!("$.{p}"),
        _ => point.name.clone(),
    }
}
