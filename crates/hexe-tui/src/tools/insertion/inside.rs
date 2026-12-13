//! The Inside strip of insertion-reveal mode (SC7,
//! `docs/ux/insertion-layered.md` §2–§6): points *inside* an encoded value
//! (a JSON field in `cookie=base64(json)`, a JWT claim, a GraphQL argument)
//! are **layered** points whose span is the whole carrier value, so they
//! are never painted in the text; they live in one strip row under the
//! Structural one, one chip per point. This module holds the strip's layout
//! (give-way, `+N more`, `capped 256`, the compact form, the 16-colour and
//! `none` forms) and the decoded path the legend, the dropdown and Ritual
//! name. Pure: no state, no I/O.

use hexe_core::insertion::{ChainEncoding, Context, Encoding, InsertionPoint};
use hexe_core::transmuter::Transform;
use ratatui::text::{Line, Span as TextSpan};

use super::structural::{cells, chip_style_of};
use crate::theme::{Depth, Theme};

/// The strip's label (also its click target: the all-points menu).
pub const LABEL: &str = "Inside";

/// True for a layered point (its encoding is a chain).
pub fn is_layered(point: &InsertionPoint) -> bool {
    matches!(point.encoding, Encoding::Chain(_))
}

/// True when a layered point no longer rebuilds its carrier: the carrier's
/// bytes changed since the point was made (an edit), so placing a payload
/// would send the old document back. Never true for an ordinary point.
pub fn is_stale(point: &InsertionPoint) -> bool {
    match &point.encoding {
        Encoding::Chain(c) => point.encoding.apply(&c.inner_value()) != point.base_value,
        _ => false,
    }
}

/// A chip of the strip: one layered point.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Chip {
    /// The point's index in the view's layered list.
    pub index: usize,
    /// The point's name (`prefs>lang`, `sub`, `user.id`).
    pub name: String,
    /// It is hot.
    pub hot: bool,
    /// It is marked.
    pub marked: bool,
    /// A plugin found it (`ᵖ`).
    pub plugin: bool,
}

/// What the strip draws, and where each clickable item sits (cells from
/// the strip's left edge).
#[derive(Debug, Clone, PartialEq)]
pub struct Layout {
    /// The line to draw.
    pub line: Line<'static>,
    /// The `Inside` label (or the compact `Inside ▸ N`), if drawn: opens
    /// the all-points menu.
    pub label: Option<(u16, u16)>,
    /// The `+N more` chip, if drawn: opens the all-points menu.
    pub more: Option<(u16, u16)>,
    /// Each drawn chip: `(x, width, chip index)`.
    pub chips: Vec<(u16, u16, usize)>,
    /// The compact form is drawn.
    pub compact: bool,
}

/// The text of one chip (without its leading gap).
fn chip_text(chip: &Chip, depth: Depth) -> String {
    let name = crate::tools::proxy::columns::clean(&chip.name);
    let mark = if chip.marked { " [+]" } else { "" };
    match depth {
        Depth::None => {
            let name = if chip.plugin {
                format!("{name} p")
            } else {
                name
            };
            if chip.hot {
                format!("[>{name}<]{mark}")
            } else {
                format!("[ {name} ]{mark}")
            }
        }
        Depth::C16 => {
            let p = if chip.plugin { " p" } else { "" };
            format!("{name}{p}{mark}")
        }
        _ => {
            let p = if chip.plugin { "ᵖ" } else { "" };
            format!("{name}{p}{mark}")
        }
    }
}

/// The capped end chip.
fn capped_text() -> String {
    format!("capped {}", hexe_core::plugin::MAX_DETECTED_POINTS)
}

/// The strip for `chips` in `width` cells (§2 give-way): the label and
/// every chip; else every chip without the label; else the label and chips
/// dropped whole from the right behind a `+N more` chip (at least one chip
/// stays; the label and the chip both open the all-points menu);
/// `compact` (narrow lens), or not even that fitting, draws only
/// `Inside ▸ N`. `capped` ends the strip with a muted `capped 256`.
pub fn layout(chips: &[Chip], width: u16, compact: bool, capped: bool, theme: &Theme) -> Layout {
    let depth = theme.depth();
    let texts: Vec<String> = chips.iter().map(|c| chip_text(c, depth)).collect();
    let chip_w = |i: usize| -> u16 { texts.get(i).map_or(0, |t| 2u16.saturating_add(cells(t))) };
    let label_w = 1 + cells(LABEL);
    let cap_w = if capped {
        2u16.saturating_add(cells(&capped_text()))
    } else {
        0
    };
    let more = |hidden: usize| format!("+{hidden} more");
    let all_w = (0..chips.len())
        .map(chip_w)
        .fold(cap_w, u16::saturating_add);
    let with_label = compact || label_w.saturating_add(all_w) <= width || all_w > width;
    let label_used = if with_label { label_w } else { 0 };
    let need = |shown: usize| -> u16 {
        let hidden = chips.len() - shown;
        let used = (0..shown)
            .map(chip_w)
            .fold(label_used.saturating_add(cap_w), u16::saturating_add);
        used.saturating_add(if hidden > 0 {
            2u16.saturating_add(cells(&more(hidden)))
        } else {
            0
        })
    };
    let mut shown = chips.len();
    while shown > 1 && need(shown) > width {
        shown -= 1;
    }
    if compact || chips.is_empty() || need(shown) > width {
        let text = format!(" {LABEL} ▸ {}", chips.len());
        let w = cells(&text).min(width);
        return Layout {
            line: Line::from(TextSpan::styled(text, theme.muted())),
            label: Some((0, w)),
            more: None,
            chips: Vec::new(),
            compact: true,
        };
    }
    let mut spans: Vec<TextSpan<'static>> = Vec::new();
    if with_label {
        spans.push(TextSpan::styled(format!(" {LABEL}"), theme.muted()));
    }
    let mut x = label_used;
    let mut hits = Vec::new();
    for (i, (chip, text)) in chips.iter().zip(&texts).enumerate().take(shown) {
        spans.push(TextSpan::raw("  "));
        let start = x.saturating_add(2);
        spans.push(TextSpan::styled(
            text.clone(),
            chip_style_of(chip.hot, theme),
        ));
        let w = cells(text);
        hits.push((start, w, i));
        x = start.saturating_add(w);
    }
    let mut more_at = None;
    let hidden = chips.len() - shown;
    if hidden > 0 {
        let text = more(hidden);
        let start = x.saturating_add(2);
        spans.push(TextSpan::raw("  "));
        spans.push(TextSpan::styled(text.clone(), theme.muted()));
        more_at = Some((start, cells(&text)));
        x = start.saturating_add(cells(&text));
    }
    if capped {
        spans.push(TextSpan::raw("  "));
        spans.push(TextSpan::styled(capped_text(), theme.muted()));
    }
    let _ = x;
    Layout {
        line: Line::from(spans),
        label: with_label.then_some((0, label_w)),
        more: more_at,
        chips: hits,
        compact: false,
    }
}

// ---- the decoded path -------------------------------------------------------

/// A layered point's decoded path (§3): the carrier's name, the layers and
/// inner names between, and the inner point's own name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Path {
    /// The carrier's name as the legend's subject (`prefs`, `sub`,
    /// `header.alg`, `user.id`).
    pub subject: String,
    /// Between the subject and the end: every level's layer words, and for
    /// a deeper level the name it goes through.
    pub middle: Vec<String>,
    /// The inner point's own name (`lang`, `sub`, `alg`, `user(id)`).
    pub last: String,
}

impl Path {
    /// `prefs › base64 › json › lang` (`>` with `ascii`).
    pub fn text(&self, ascii: bool) -> String {
        let sep = if ascii { " > " } else { " › " };
        let mut parts = vec![self.subject.as_str()];
        parts.extend(self.middle.iter().map(String::as_str));
        parts.push(self.last.as_str());
        parts.join(sep)
    }

    /// The collapsed form `prefs › … › lang` (middle layers as `…`).
    pub fn short(&self, ascii: bool) -> String {
        let sep = if ascii { " > " } else { " › " };
        if self.middle.is_empty() {
            return format!("{}{sep}{}", self.subject, self.last);
        }
        let dots = if ascii { "..." } else { "…" };
        format!("{}{sep}{dots}{sep}{}", self.subject, self.last)
    }
}

/// A transform's word in a path (`base64`, `base64url`, `url`).
fn word(t: &Transform) -> String {
    let id = t.id();
    if id.starts_with("base64url") {
        "base64url".to_owned()
    } else if id.starts_with("base64") {
        "base64".to_owned()
    } else if id.starts_with("url-") {
        "url".to_owned()
    } else {
        id.trim_end_matches("-encode").to_owned()
    }
}

/// The kind of a decoded document (`json`, or `form` for `k=v&k=v`).
fn doc_kind(inner: &[u8]) -> &'static str {
    match inner.iter().find(|b| !b.is_ascii_whitespace()) {
        Some(b'{' | b'[') => "json",
        _ => "form",
    }
}

/// A JWT segment is base64url whatever variant re-encodes it (a segment
/// without `-`/`_` round-trips through standard base64 too), so its layer
/// is named for the alphabet the token uses (QA-2804).
fn jwt_words(mut words: Vec<String>) -> Vec<String> {
    for w in &mut words {
        if w == "base64" {
            *w = "base64url".to_owned();
        }
    }
    words
}

/// One level's words: its layers outermost first, then the document kind.
fn level_words(c: &ChainEncoding, graphql: bool) -> Vec<String> {
    let mut out: Vec<String> = c.layers.steps.iter().rev().map(word).collect();
    if graphql {
        if matches!(
            c.inner_encoding,
            Encoding::GraphqlString { json: true } | Encoding::JsonString
        ) {
            out.push("json".to_owned());
        }
        out.push("graphql".to_owned());
    } else {
        out.push(doc_kind(&c.inner).to_owned());
    }
    out
}

/// The layer words of a layered point, every level (`base64`, `json`);
/// empty for an ordinary point.
pub fn layer_words(point: &InsertionPoint) -> Vec<String> {
    let graphql = point.context == Context::GraphqlField;
    let mut out = Vec::new();
    let mut enc = &point.encoding;
    while let Encoding::Chain(c) = enc {
        out.extend(level_words(c, graphql));
        enc = &c.inner_encoding;
    }
    if point.context == Context::JwtClaim {
        return jwt_words(out);
    }
    out
}

/// `base64 › json` (`>` with `ascii`), the payload's layers.
pub fn layers_text(point: &InsertionPoint, ascii: bool) -> String {
    let sep = if ascii { " > " } else { " › " };
    layer_words(point).join(sep)
}

/// The decoded path of a layered point; `None` for an ordinary one.
pub fn path(point: &InsertionPoint) -> Option<Path> {
    let Encoding::Chain(first) = &point.encoding else {
        return None;
    };
    Some(match &point.context {
        Context::JwtClaim => Path {
            subject: point.name.clone(),
            middle: jwt_words(level_words(first, false)),
            last: point
                .name
                .strip_prefix("header.")
                .unwrap_or(&point.name)
                .to_owned(),
        },
        Context::GraphqlField => Path {
            subject: point.name.clone(),
            middle: level_words(first, true),
            last: match point.name.rsplit_once('.') {
                Some((field, arg)) => format!("{field}({arg})"),
                None => point.name.clone(),
            },
        },
        _ => {
            // Nested encodings: `<carrier>><inner>>…`, one name per level.
            let mut names = point.name.split('>');
            let subject = names.next().unwrap_or_default().to_owned();
            let names: Vec<&str> = names.collect();
            let mut middle = Vec::new();
            let mut enc = &point.encoding;
            let mut level = 0usize;
            while let Encoding::Chain(c) = enc {
                if level > 0 {
                    if let Some(n) = names.get(level - 1) {
                        middle.push((*n).to_owned());
                    }
                }
                middle.extend(level_words(c, false));
                enc = &c.inner_encoding;
                level += 1;
            }
            let last = names
                .last()
                .map_or_else(|| point.name.clone(), |n| (*n).to_owned());
            Path {
                subject,
                middle,
                last,
            }
        }
    })
}

/// The carrier's name: the part before the first `>` for a nested point,
/// the whole name otherwise.
pub fn carrier_name(point: &InsertionPoint) -> String {
    point.name.split('>').next().unwrap_or_default().to_owned()
}

/// The legend's muted clause for a layered point (§3): what a send keeps.
pub fn clause(point: &InsertionPoint) -> String {
    match &point.context {
        Context::JwtClaim if point.name.starts_with("header.") => {
            "keeps claims and signature".to_owned()
        }
        Context::JwtClaim => "keeps header and signature".to_owned(),
        Context::GraphqlField => "escaped for both layers".to_owned(),
        _ => format!("rebuilds {} on send", carrier_name(point)),
    }
}

/// The decoded inner value (what the point holds now), for the legend.
pub fn decoded_value(point: &InsertionPoint) -> Vec<u8> {
    match &point.encoding {
        Encoding::Chain(c) => c.inner_value(),
        _ => point.base_value.clone(),
    }
}

/// `cookie prefs`: a point's context word and name (Ritual's replace toast).
pub fn described(point: &InsertionPoint) -> String {
    let taxonomy = point.context.taxonomy();
    let word = taxonomy
        .split(['.', ':'])
        .next()
        .unwrap_or(taxonomy.as_str())
        .to_owned();
    format!("{word} {}", point.name)
}

#[cfg(test)]
mod unit {
    use super::*;
    use base64::Engine as _;
    use hexe_core::http::HttpMessage;
    use hexe_core::insertion::DiscoverOptions;

    fn layered(raw: &str) -> Vec<InsertionPoint> {
        hexe_core::plugin::discover_all_points_with_builtins(
            None,
            &HttpMessage::request(raw.as_bytes().to_vec()),
            DiscoverOptions {
                headers: true,
                host: true,
                structural: false,
            },
        )
        .layered
    }

    #[test]
    fn a_base64_json_cookie_reads_as_a_path() {
        let c = base64::engine::general_purpose::STANDARD.encode(r#"{"lang":"en"}"#);
        let raw = format!("GET / HTTP/1.1\r\nHost: a\r\nCookie: prefs={c}\r\n\r\n");
        let points = layered(&raw);
        let p = points.first().unwrap_or_else(|| panic!("no layered point"));
        let path = path(p).unwrap_or_else(|| panic!("no path"));
        assert_eq!(path.text(false), "prefs › base64 › json › lang");
        assert_eq!(path.text(true), "prefs > base64 > json > lang");
        assert_eq!(path.short(false), "prefs › … › lang");
        assert_eq!(clause(p), "rebuilds prefs on send");
        assert_eq!(layers_text(p, false), "base64 › json");
        assert_eq!(decoded_value(p), b"en");
        assert!(!is_stale(p));
        let mut edited = p.clone();
        edited.base_value.push(b'!');
        assert!(is_stale(&edited));
    }

    #[test]
    fn a_jwt_claim_names_its_layer_base64url() {
        let seg = |s: &str| base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(s);
        let raw = format!(
            "GET / HTTP/1.1\r\nHost: a\r\nAuthorization: Bearer {}.{}.c2ln\r\n\r\n",
            seg(r#"{"alg":"HS256","typ":"JWT"}"#),
            seg(r#"{"sub":"alice"}"#)
        );
        let points = layered(&raw);
        let sub = points
            .iter()
            .find(|p| p.name == "sub")
            .unwrap_or_else(|| panic!("no sub"));
        let path = path(sub).unwrap_or_else(|| panic!("no path"));
        assert_eq!(path.text(false), "sub › base64url › json › sub");
        assert_eq!(layers_text(sub, false), "base64url › json");
    }

    #[test]
    fn the_give_way_keeps_a_chip_and_counts_the_rest() {
        let theme = Theme::default();
        let chips: Vec<Chip> = (0..10)
            .map(|i| Chip {
                index: i,
                name: format!("prefs>k{i}"),
                hot: false,
                marked: false,
                plugin: false,
            })
            .collect();
        let l = layout(&chips, 38, false, false, &theme);
        assert!(!l.compact);
        assert!(l.more.is_some());
        assert!(!l.chips.is_empty());
        let all = layout(&chips, 400, false, true, &theme);
        assert_eq!(all.chips.len(), 10);
        assert!(all.more.is_none());
        let tiny = layout(&chips, 12, false, false, &theme);
        assert!(tiny.compact);
    }
}
