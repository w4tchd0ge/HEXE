//! A terminal frame ([`Buffer`]) as an SVG image, written by hand.
//!
//! The image is an exact cell grid: every cell is [`CELL_W`]×[`CELL_H`]
//! pixels and everything is placed on it by coordinates, so it looks the
//! same whatever monospace font the viewer has.
//!
//! - **Backgrounds**: one `<rect>` in the default background, then one
//!   `<path>` per other colour, its cells merged into as few rectangles as
//!   they make. Drawn with `shape-rendering="crispEdges"` on whole pixels:
//!   no seams.
//! - **Box-drawing and block characters** (U+2500–U+259F, the ones in
//!   [`box_shape`]) are drawn as geometry in the cell's foreground, never
//!   as font glyphs: borders, rails and bars join exactly, with any font
//!   and line height. A run of `─` is one rectangle.
//! - **Text**: adjacent cells of one style (single blanks included) are
//!   one `<text>` run with
//!   `textLength` (its cells × [`CELL_W`]) and
//!   `lengthAdjust="spacingAndGlyphs"`, so a fallback font is fitted to
//!   the grid. Wide characters and symbols outside the common ranges get
//!   their own element, so a font that draws them at another width cannot
//!   shift what follows.
//! - **Modifiers**: bold and italic are font attributes; underline and
//!   strike-through are drawn as lines; dim blends the foreground half way
//!   to the background; reversed swaps the two; hidden draws nothing.
//! - **Colours**: `Color::Reset` is the default foreground or background
//!   given by the caller (the theme's); indexed and named colours are
//!   xterm's values; RGB is itself.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use ratatui::buffer::Buffer;
use ratatui::style::{Color, Modifier};
use unicode_width::UnicodeWidthStr;

use crate::theme::color::{xterm_rgb, Rgb};

/// Width of a cell, in pixels.
pub const CELL_W: u32 = 9;
/// Height of a cell, in pixels.
pub const CELL_H: u32 = 19;
/// Font size, in pixels: a monospace advance of 0.6 em is one cell.
const FONT_SIZE: u32 = 15;
/// The text baseline, in pixels below the top of the cell.
const BASELINE: u32 = 14;
/// The font stack.
pub const FONT_FAMILY: &str =
    "'JetBrains Mono','DejaVu Sans Mono','Cascadia Mono',Menlo,Consolas,monospace";

/// Geometry is kept in eighths of a pixel (an eighth block of a 9 px cell
/// is 1.125 px wide).
const SUB: i32 = 8;
const W: i32 = CELL_W as i32 * SUB;
const H: i32 = CELL_H as i32 * SUB;
/// A light line: 1 px.
const LIGHT: i32 = SUB;
/// A heavy line: 3 px.
const HEAVY: i32 = 3 * SUB;

/// The colours `Color::Reset` stands for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Defaults {
    /// Default foreground.
    pub fg: Rgb,
    /// Default background.
    pub bg: Rgb,
}

impl Defaults {
    /// The defaults of `theme`: its body text on its screen background
    /// (xterm's white on black for a theme without colours).
    pub fn of(theme: &crate::theme::Theme) -> Self {
        let fg = rgb_of(theme.text).unwrap_or(Rgb(0xe5, 0xe5, 0xe5));
        let bg = rgb_of(theme.bg).unwrap_or(Rgb(0, 0, 0));
        Self { fg, bg }
    }
}

/// The RGB value of a terminal colour (`None`: `Reset`, the terminal's
/// own default).
pub fn rgb_of(color: Color) -> Option<Rgb> {
    let indexed = |i: u8| Some(xterm_rgb(i));
    match color {
        Color::Reset => None,
        Color::Rgb(r, g, b) => Some(Rgb(r, g, b)),
        Color::Indexed(i) => indexed(i),
        Color::Black => indexed(0),
        Color::Red => indexed(1),
        Color::Green => indexed(2),
        Color::Yellow => indexed(3),
        Color::Blue => indexed(4),
        Color::Magenta => indexed(5),
        Color::Cyan => indexed(6),
        Color::Gray => indexed(7),
        Color::DarkGray => indexed(8),
        Color::LightRed => indexed(9),
        Color::LightGreen => indexed(10),
        Color::LightYellow => indexed(11),
        Color::LightBlue => indexed(12),
        Color::LightMagenta => indexed(13),
        Color::LightCyan => indexed(14),
        Color::White => indexed(15),
    }
}

/// `a` half way to `b`.
fn blend(a: Rgb, b: Rgb) -> Rgb {
    let mid = |x: u8, y: u8| u8::try_from((u16::from(x) + u16::from(y)) / 2).unwrap_or(x);
    Rgb(mid(a.0, b.0), mid(a.1, b.1), mid(a.2, b.2))
}

/// A rectangle in eighths of a pixel.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Rect {
    x: i32,
    y: i32,
    w: i32,
    h: i32,
}

/// How a box-drawing or block character is drawn inside its cell.
#[derive(Debug, Clone, PartialEq, Eq)]
enum BoxShape {
    /// Filled rectangles, cell-relative, at `opacity` percent.
    Rects(Vec<Rect>, u8),
    /// A rounded corner joining a horizontal arm (to the right, else to
    /// the left) and a vertical one (down, else up).
    Arc {
        /// The horizontal arm goes right.
        right: bool,
        /// The vertical arm goes down.
        down: bool,
    },
}

/// Line weights of the four arms (left, right, up, down; 0 none, 1 light,
/// 2 heavy) of U+2500‥U+254B, four digits per character. `0000`: not a
/// plain junction (the dashed lines, handled apart).
const ARMS: &[u8] = b"1100220000110022\
00000000000000000000000000000000\
0101020101020202\
1001200110022002\
0110021001200220\
1010201010202020\
01110211012101120122022102120222\
10112011102110121022202120122022\
11012101120122011102210212022202\
11102110121022101120212012202220\
1111211112112211112111121122212112212112121222212212212212222222";

/// The arm weights of `c`, if it is a plain junction or half line.
fn arms(c: char) -> Option<[i32; 4]> {
    let code = u32::from(c);
    let quad: [u8; 4] = match code {
        0x2500..=0x254B => {
            let i = usize::try_from(code - 0x2500).ok()? * 4;
            ARMS.get(i..i + 4)?.try_into().ok()?
        }
        0x2574 => *b"1000",
        0x2575 => *b"0010",
        0x2576 => *b"0100",
        0x2577 => *b"0001",
        0x2578 => *b"2000",
        0x2579 => *b"0020",
        0x257A => *b"0200",
        0x257B => *b"0002",
        0x257C => *b"1200",
        0x257D => *b"0012",
        0x257E => *b"2100",
        0x257F => *b"0021",
        _ => return None,
    };
    if quad == *b"0000" {
        return None;
    }
    Some(quad.map(|d| i32::from(d - b'0')))
}

/// Thickness of a line of `weight`.
fn thick(weight: i32) -> i32 {
    match weight {
        0 => 0,
        1 => LIGHT,
        _ => HEAVY,
    }
}

/// `n` dashes along the cell, horizontal or vertical, of `weight`.
fn dashes(n: i32, vertical: bool, weight: i32) -> Vec<Rect> {
    let t = thick(weight);
    let len = if vertical { H } else { W };
    let seg = len / n;
    // Two thirds dash, one third gap, on whole pixels where they fit.
    let dash = (seg * 2 / 3 / SUB * SUB).max(SUB);
    (0..n)
        .map(|i| {
            let at = i * seg;
            if vertical {
                Rect {
                    x: (W - t) / 2,
                    y: at,
                    w: t,
                    h: dash,
                }
            } else {
                Rect {
                    x: at,
                    y: (H - t) / 2,
                    w: dash,
                    h: t,
                }
            }
        })
        .collect()
}

/// The shape of a box-drawing or block character; `None` for every other
/// character (and the few of the block not drawn here: double lines and
/// diagonals stay text).
fn box_shape(c: char) -> Option<BoxShape> {
    let full = |x: i32, y: i32, w: i32, h: i32| BoxShape::Rects(vec![Rect { x, y, w, h }], 100);
    if let Some([l, r, u, d]) = arms(c) {
        let (cx, cy) = (W / 2, H / 2);
        // Each arm runs past the centre by half the crossing line, so
        // corners are square and junctions solid.
        let across_h = thick(l.max(r)) / 2;
        let across_v = thick(u.max(d)) / 2;
        let mut rects = Vec::with_capacity(4);
        if l > 0 {
            let t = thick(l);
            rects.push(Rect {
                x: 0,
                y: cy - t / 2,
                w: cx + across_v,
                h: t,
            });
        }
        if r > 0 {
            let t = thick(r);
            rects.push(Rect {
                x: cx - across_v,
                y: cy - t / 2,
                w: W - (cx - across_v),
                h: t,
            });
        }
        if u > 0 {
            let t = thick(u);
            rects.push(Rect {
                x: cx - t / 2,
                y: 0,
                w: t,
                h: cy + across_h,
            });
        }
        if d > 0 {
            let t = thick(d);
            rects.push(Rect {
                x: cx - t / 2,
                y: cy - across_h,
                w: t,
                h: H - (cy - across_h),
            });
        }
        return Some(BoxShape::Rects(rects, 100));
    }
    let eighth_w = |n: i32| W * n / 8;
    let eighth_h = |n: i32| H * n / 8;
    let quadrants = |ul: bool, ur: bool, ll: bool, lr: bool| {
        let (hw, hh) = (W / 2, H / 2);
        let mut v = Vec::new();
        for (on, x, y) in [(ul, 0, 0), (ur, hw, 0), (ll, 0, hh), (lr, hw, hh)] {
            if on {
                v.push(Rect {
                    x,
                    y,
                    w: W - hw,
                    h: H - hh,
                });
            }
        }
        BoxShape::Rects(v, 100)
    };
    let code = u32::from(c);
    Some(match code {
        0x2504 => BoxShape::Rects(dashes(3, false, 1), 100),
        0x2505 => BoxShape::Rects(dashes(3, false, 2), 100),
        0x2506 => BoxShape::Rects(dashes(3, true, 1), 100),
        0x2507 => BoxShape::Rects(dashes(3, true, 2), 100),
        0x2508 => BoxShape::Rects(dashes(4, false, 1), 100),
        0x2509 => BoxShape::Rects(dashes(4, false, 2), 100),
        0x250A => BoxShape::Rects(dashes(4, true, 1), 100),
        0x250B => BoxShape::Rects(dashes(4, true, 2), 100),
        0x254C => BoxShape::Rects(dashes(2, false, 1), 100),
        0x254D => BoxShape::Rects(dashes(2, false, 2), 100),
        0x254E => BoxShape::Rects(dashes(2, true, 1), 100),
        0x254F => BoxShape::Rects(dashes(2, true, 2), 100),
        0x256D => BoxShape::Arc {
            right: true,
            down: true,
        },
        0x256E => BoxShape::Arc {
            right: false,
            down: true,
        },
        0x256F => BoxShape::Arc {
            right: false,
            down: false,
        },
        0x2570 => BoxShape::Arc {
            right: true,
            down: false,
        },
        0x2580 => full(0, 0, W, H / 2),
        // Lower one eighth … full block.
        0x2581..=0x2588 => {
            let n = i32::try_from(code - 0x2580).ok()?;
            full(0, H - eighth_h(n), W, eighth_h(n))
        }
        // Left seven eighths … left one eighth.
        0x2589..=0x258F => {
            let n = i32::try_from(0x2590 - code).ok()?;
            full(0, 0, eighth_w(n), H)
        }
        0x2590 => full(W / 2, 0, W - W / 2, H),
        0x2591 => BoxShape::Rects(
            vec![Rect {
                x: 0,
                y: 0,
                w: W,
                h: H,
            }],
            25,
        ),
        0x2592 => BoxShape::Rects(
            vec![Rect {
                x: 0,
                y: 0,
                w: W,
                h: H,
            }],
            50,
        ),
        0x2593 => BoxShape::Rects(
            vec![Rect {
                x: 0,
                y: 0,
                w: W,
                h: H,
            }],
            75,
        ),
        0x2594 => full(0, 0, W, eighth_h(1)),
        0x2595 => full(W - eighth_w(1), 0, eighth_w(1), H),
        0x2596 => quadrants(false, false, true, false),
        0x2597 => quadrants(false, false, false, true),
        0x2598 => quadrants(true, false, false, false),
        0x2599 => quadrants(true, false, true, true),
        0x259A => quadrants(true, false, false, true),
        0x259B => quadrants(true, true, true, false),
        0x259C => quadrants(true, true, false, true),
        0x259D => quadrants(false, true, false, false),
        0x259E => quadrants(false, true, true, false),
        0x259F => quadrants(false, true, true, true),
        _ => return None,
    })
}

/// Merges rectangles that sit side by side (same row band) and then those
/// stacked (same column band) into single ones. Overlaps along the merge
/// axis join too.
fn merge(mut rects: Vec<Rect>) -> Vec<Rect> {
    // Side by side.
    rects.sort_by_key(|r| (r.y, r.h, r.x));
    let mut rows: Vec<Rect> = Vec::with_capacity(rects.len());
    for r in rects {
        match rows.last_mut() {
            Some(p) if p.y == r.y && p.h == r.h && r.x <= p.x + p.w => {
                p.w = p.w.max(r.x + r.w - p.x);
            }
            _ => rows.push(r),
        }
    }
    // Stacked.
    rows.sort_by_key(|r| (r.x, r.w, r.y));
    let mut out: Vec<Rect> = Vec::with_capacity(rows.len());
    for r in rows {
        match out.last_mut() {
            Some(p) if p.x == r.x && p.w == r.w && r.y <= p.y + p.h => {
                p.h = p.h.max(r.y + r.h - p.y);
            }
            _ => out.push(r),
        }
    }
    out.sort_by_key(|r| (r.y, r.x));
    out
}

/// An eighth-of-a-pixel length in pixels, as short as it prints.
fn px(v: i32) -> String {
    if v % SUB == 0 {
        return (v / SUB).to_string();
    }
    let s = format!("{:.3}", f64::from(v) / f64::from(SUB));
    s.trim_end_matches('0').to_owned()
}

/// The path data of `rects` (merged).
fn path_data(rects: Vec<Rect>) -> String {
    let mut d = String::new();
    for r in merge(rects) {
        let _ = write!(
            d,
            "M{} {}h{}v{}h-{}z",
            px(r.x),
            px(r.y),
            px(r.w),
            px(r.h),
            px(r.w)
        );
    }
    d
}

/// Text for XML character data or a double-quoted attribute; characters
/// XML cannot carry become U+FFFD.
pub fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\t' | '\n' | '\r' => out.push(c),
            c if c < ' ' || c == '\u{7f}' || matches!(c, '\u{fffe}' | '\u{ffff}') => {
                out.push('\u{fffd}');
            }
            c => out.push(c),
        }
    }
    out
}

/// A character every monospace font draws one cell wide: these join a
/// text run; anything else gets its own element.
fn plain(c: char) -> bool {
    matches!(u32::from(c), 0x20..=0x7E | 0xA1..=0x17F | 0x2010..=0x2027 | 0x2030..=0x205E)
}

/// The style a text run is keyed on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct TextStyle {
    fg: Rgb,
    bold: bool,
    italic: bool,
}

/// A text run being collected.
struct Run {
    /// Column of its first cell.
    x: u32,
    style: TextStyle,
    text: String,
    /// Cells covered by `text`.
    cells: u32,
    /// Blank cells after `text`: one is kept as a space if more text of
    /// the style follows.
    gap: u32,
}

/// One resolved cell.
struct Cell<'a> {
    symbol: &'a str,
    /// Cells it covers (1 or 2).
    width: u32,
    fg: Rgb,
    bg: Rgb,
    modifier: Modifier,
}

/// The cells of row `y`, wide characters taking their two columns.
fn row_cells(buf: &Buffer, y: u16, defaults: Defaults) -> Vec<(u32, Cell<'_>)> {
    let area = buf.area;
    let mut out = Vec::with_capacity(usize::from(area.width));
    let mut skip = 0u32;
    for x in area.left()..area.right() {
        if skip > 0 {
            skip -= 1;
            continue;
        }
        let Some(cell) = buf.cell((x, y)) else {
            continue;
        };
        let symbol = cell.symbol();
        let width = u32::try_from(UnicodeWidthStr::width(symbol))
            .unwrap_or(1)
            .clamp(1, 2);
        skip = width - 1;
        let mut fg = rgb_of(cell.fg).unwrap_or(defaults.fg);
        let mut bg = rgb_of(cell.bg).unwrap_or(defaults.bg);
        if cell.modifier.contains(Modifier::REVERSED) {
            std::mem::swap(&mut fg, &mut bg);
        }
        if cell.modifier.contains(Modifier::DIM) {
            fg = blend(fg, bg);
        }
        out.push((
            u32::from(x - area.left()),
            Cell {
                symbol,
                width,
                fg,
                bg,
                modifier: cell.modifier,
            },
        ));
    }
    out
}

/// Everything the image is made of, collected cell by cell.
#[derive(Default)]
struct Parts {
    /// Background rectangles per colour.
    backgrounds: BTreeMap<String, Vec<Rect>>,
    /// Foreground geometry (box drawing, underlines) per colour and opacity.
    shapes: BTreeMap<(String, u8), Vec<Rect>>,
    /// Rounded corners: stroked paths per colour.
    arcs: BTreeMap<String, String>,
    /// The `<text>` elements.
    text: String,
}

impl Parts {
    fn flush(&mut self, run: Option<Run>, y: u32, defaults: Defaults) {
        let Some(run) = run else { return };
        self.text_element(run.x, y, run.cells, run.style, &run.text, defaults);
    }

    fn text_element(
        &mut self,
        x: u32,
        y: u32,
        cells: u32,
        style: TextStyle,
        text: &str,
        defaults: Defaults,
    ) {
        let _ = write!(
            self.text,
            "<text x=\"{}\" y=\"{}\" textLength=\"{}\" lengthAdjust=\"spacingAndGlyphs\"",
            x * CELL_W,
            y * CELL_H + BASELINE,
            cells * CELL_W
        );
        if style.fg != defaults.fg {
            let _ = write!(self.text, " fill=\"{}\"", style.fg);
        }
        if style.bold {
            self.text.push_str(" font-weight=\"bold\"");
        }
        if style.italic {
            self.text.push_str(" font-style=\"italic\"");
        }
        let _ = writeln!(self.text, ">{}</text>", escape(text));
    }
}

/// Renders `buf` as an SVG document. `cursor`: the cell of the visible
/// terminal cursor, drawn as a bar. `title`: the image's accessible name.
pub fn render(buf: &Buffer, cursor: Option<(u16, u16)>, defaults: Defaults, title: &str) -> String {
    let area = buf.area;
    let (cols, rows) = (u32::from(area.width), u32::from(area.height));
    let (width, height) = (cols * CELL_W, rows * CELL_H);
    let mut parts = Parts::default();
    for (row, y) in (area.top()..area.bottom()).enumerate() {
        let row = u32::try_from(row).unwrap_or(u32::MAX);
        let top = i32::try_from(row * CELL_H).unwrap_or(i32::MAX) * SUB;
        let mut run: Option<Run> = None;
        for (col, cell) in row_cells(buf, y, defaults) {
            let left = i32::try_from(col * CELL_W).unwrap_or(i32::MAX) * SUB;
            let span = i32::try_from(cell.width).unwrap_or(1) * W;
            if cell.bg != defaults.bg {
                parts
                    .backgrounds
                    .entry(cell.bg.to_string())
                    .or_default()
                    .push(Rect {
                        x: left,
                        y: top,
                        w: span,
                        h: H,
                    });
            }
            let hidden = cell.modifier.contains(Modifier::HIDDEN);
            // Lines under and through the cell, blank or not.
            if !hidden {
                let mut line = |y: i32| {
                    parts
                        .shapes
                        .entry((cell.fg.to_string(), 100))
                        .or_default()
                        .push(Rect {
                            x: left,
                            y: top + y,
                            w: span,
                            h: LIGHT,
                        });
                };
                if cell.modifier.contains(Modifier::UNDERLINED) {
                    line(H - 2 * SUB);
                }
                if cell.modifier.contains(Modifier::CROSSED_OUT) {
                    line(H / 2);
                }
            }
            let blank = hidden || cell.symbol.chars().all(|c| c == ' ');
            if blank {
                if let Some(r) = run.as_mut() {
                    r.gap += cell.width;
                }
                continue;
            }
            let mut chars = cell.symbol.chars();
            let single = match (chars.next(), chars.next()) {
                (Some(c), None) => Some(c),
                _ => None,
            };
            if let Some(shape) = single.and_then(box_shape) {
                parts.flush(run.take(), row, defaults);
                match shape {
                    BoxShape::Rects(rects, opacity) => {
                        let list = parts
                            .shapes
                            .entry((cell.fg.to_string(), opacity))
                            .or_default();
                        list.extend(rects.into_iter().map(|r| Rect {
                            x: r.x + left,
                            y: r.y + top,
                            ..r
                        }));
                    }
                    BoxShape::Arc { right, down } => {
                        let (cx, cy) = (left + W / 2, top + H / 2);
                        let r = W / 2;
                        let (x_end, x_bend) = if right {
                            (left + W, cx + r)
                        } else {
                            (left, cx - r)
                        };
                        let (y_end, y_bend) = if down {
                            (top + H, cy + r)
                        } else {
                            (top, cy - r)
                        };
                        let d = parts.arcs.entry(cell.fg.to_string()).or_default();
                        let _ = write!(
                            d,
                            "M{} {}V{}Q{} {} {} {}H{}",
                            px(cx),
                            px(y_end),
                            px(y_bend),
                            px(cx),
                            px(cy),
                            px(x_bend),
                            px(cy),
                            px(x_end)
                        );
                    }
                }
                continue;
            }
            let style = TextStyle {
                fg: cell.fg,
                bold: cell.modifier.contains(Modifier::BOLD),
                italic: cell.modifier.contains(Modifier::ITALIC),
            };
            let joins = cell.width == 1 && single.is_some_and(plain);
            if !joins {
                parts.flush(run.take(), row, defaults);
                parts.text_element(col, row, cell.width, style, cell.symbol, defaults);
                continue;
            }
            match run.as_mut() {
                // One blank inside a run is a space; a wider gap ends the
                // run, so no viewer's white-space handling can collapse it.
                Some(r) if r.style == style && r.gap <= 1 => {
                    if r.gap == 1 {
                        r.text.push(' ');
                    }
                    r.cells += r.gap + 1;
                    r.gap = 0;
                    r.text.push_str(cell.symbol);
                }
                _ => {
                    parts.flush(run.take(), row, defaults);
                    run = Some(Run {
                        x: col,
                        style,
                        text: cell.symbol.to_owned(),
                        cells: 1,
                        gap: 0,
                    });
                }
            }
        }
        parts.flush(run.take(), row, defaults);
    }

    let mut svg = String::with_capacity(parts.text.len() + 4096);
    let _ = writeln!(
        svg,
        "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 {width} {height}\" \
         width=\"{width}\" height=\"{height}\" role=\"img\" aria-label=\"{}\">",
        escape(title)
    );
    let _ = writeln!(svg, "<title>{}</title>", escape(title));
    let _ = writeln!(
        svg,
        "<rect width=\"{width}\" height=\"{height}\" fill=\"{}\"/>",
        defaults.bg
    );
    if !parts.backgrounds.is_empty() || !parts.shapes.is_empty() {
        svg.push_str("<g shape-rendering=\"crispEdges\">\n");
        for (color, rects) in parts.backgrounds {
            let _ = writeln!(svg, "<path fill=\"{color}\" d=\"{}\"/>", path_data(rects));
        }
        for ((color, opacity), rects) in parts.shapes {
            let _ = write!(svg, "<path fill=\"{color}\"");
            if opacity < 100 {
                let _ = write!(svg, " fill-opacity=\"0.{opacity:02}\"");
            }
            let _ = writeln!(svg, " d=\"{}\"/>", path_data(rects));
        }
        svg.push_str("</g>\n");
    }
    if !parts.arcs.is_empty() {
        svg.push_str("<g fill=\"none\" stroke-width=\"1\">\n");
        for (color, d) in parts.arcs {
            let _ = writeln!(svg, "<path stroke=\"{color}\" d=\"{d}\"/>");
        }
        svg.push_str("</g>\n");
    }
    if !parts.text.is_empty() {
        let _ = writeln!(
            svg,
            "<g font-family=\"{FONT_FAMILY}\" font-size=\"{FONT_SIZE}\" fill=\"{}\">",
            defaults.fg
        );
        svg.push_str(&parts.text);
        svg.push_str("</g>\n");
    }
    if let Some((x, y)) = cursor {
        let (cx, cy) = (
            u32::from(x.saturating_sub(area.left())),
            u32::from(y.saturating_sub(area.top())),
        );
        if cx < cols && cy < rows {
            let _ = writeln!(
                svg,
                "<rect x=\"{}\" y=\"{}\" width=\"2\" height=\"{CELL_H}\" fill=\"{}\" \
                 shape-rendering=\"crispEdges\"/>",
                cx * CELL_W,
                cy * CELL_H,
                defaults.fg
            );
        }
    }
    svg.push_str("</svg>\n");
    svg
}

/// The frame as plain text, one line per row (trailing spaces kept).
pub fn plain_text(buf: &Buffer) -> String {
    let mut out = String::new();
    for y in buf.area.top()..buf.area.bottom() {
        let mut hidden = 0usize;
        for x in buf.area.left()..buf.area.right() {
            if hidden > 0 {
                hidden -= 1;
                continue;
            }
            let Some(cell) = buf.cell((x, y)) else {
                continue;
            };
            let sym = cell.symbol();
            hidden = UnicodeWidthStr::width(sym).saturating_sub(1);
            out.push_str(sym);
        }
        out.push('\n');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::layout::Rect as Area;
    use ratatui::style::Style;

    const D: Defaults = Defaults {
        fg: Rgb(0xdd, 0xdd, 0xdd),
        bg: Rgb(0x10, 0x10, 0x10),
    };

    fn buf(w: u16, h: u16) -> Buffer {
        Buffer::empty(Area::new(0, 0, w, h))
    }

    fn texts(svg: &str) -> Vec<&str> {
        svg.lines().filter(|l| l.starts_with("<text")).collect()
    }

    #[test]
    fn the_document_is_a_scalable_cell_grid_with_one_background() {
        let svg = render(&buf(10, 3), None, D, "a <title> & \"more\"");
        assert!(svg.starts_with(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 90 57\" width=\"90\" height=\"57\""
        ));
        assert!(svg.contains("aria-label=\"a &lt;title&gt; &amp; &quot;more&quot;\""));
        assert_eq!(svg.matches("<rect").count(), 1);
        assert!(svg.contains("<rect width=\"90\" height=\"57\" fill=\"#101010\"/>"));
        // An empty frame has nothing else: no default-background rects.
        assert!(!svg.contains("<path") && !svg.contains("<text"));
        assert!(svg.ends_with("</svg>\n"));
    }

    #[test]
    fn adjacent_cells_of_one_style_are_one_run_on_the_grid() {
        let mut b = buf(24, 2);
        b.set_string(2, 1, "ab cd  ef", Style::default());
        b.set_string(12, 1, "gh", Style::default().fg(Color::Rgb(1, 2, 3)));
        b.set_string(15, 1, "ij   ", Style::default().fg(Color::Rgb(1, 2, 3)));
        let svg = render(&b, None, D, "t");
        assert_eq!(
            texts(&svg),
            [
                // One blank stays inside the run: x = 2 cells, 5 cells long.
                "<text x=\"18\" y=\"33\" textLength=\"45\" lengthAdjust=\"spacingAndGlyphs\">ab cd</text>",
                // A wider gap starts a new run at its own cell.
                "<text x=\"81\" y=\"33\" textLength=\"18\" lengthAdjust=\"spacingAndGlyphs\">ef</text>",
                // Another colour starts a run; trailing blanks are dropped.
                "<text x=\"108\" y=\"33\" textLength=\"45\" lengthAdjust=\"spacingAndGlyphs\" fill=\"#010203\">gh ij</text>",
            ]
        );
        assert!(svg.contains(&format!("font-family=\"{FONT_FAMILY}\"")));
        // No run depends on white-space handling.
        assert!(!svg.contains("  <") && !svg.contains("> "));
    }

    #[test]
    fn colours_resolve_reset_indexed_named_reversed_and_dim() {
        let mut b = buf(12, 1);
        b.set_string(0, 0, "a", Style::default().fg(Color::Indexed(208)));
        b.set_string(1, 0, "b", Style::default().fg(Color::Red));
        b.set_string(2, 0, "c", Style::default().add_modifier(Modifier::REVERSED));
        b.set_string(
            3,
            0,
            "d",
            Style::default()
                .fg(Color::Rgb(200, 100, 0))
                .bg(Color::Rgb(0, 100, 200))
                .add_modifier(Modifier::DIM),
        );
        b.set_string(4, 0, "e", Style::default().bg(Color::Reset));
        let svg = render(&b, None, D, "t");
        let t = texts(&svg);
        assert!(t[0].contains("fill=\"#ff8700\">a<"), "{}", t[0]);
        assert!(t[1].contains("fill=\"#cd0000\">b<"), "{}", t[1]);
        // Reversed: default background as text on a default-foreground cell.
        assert!(t[2].contains("fill=\"#101010\">c<"), "{}", t[2]);
        assert!(svg.contains("<path fill=\"#dddddd\" d=\"M18 0h9v19h-9z\"/>"));
        // Dim: half way from the foreground to the cell's background.
        assert!(t[3].contains("fill=\"#646464\">d<"), "{}", t[3]);
        assert!(svg.contains("<path fill=\"#0064c8\" d=\"M27 0h9v19h-9z\"/>"));
        // Reset is the default: no fill attribute, no background.
        assert!(
            t[4].ends_with("lengthAdjust=\"spacingAndGlyphs\">e</text>"),
            "{}",
            t[4]
        );
    }

    #[test]
    fn modifiers_become_font_attributes_and_drawn_lines() {
        let mut b = buf(8, 1);
        b.set_string(
            0,
            0,
            "bi",
            Style::default().add_modifier(Modifier::BOLD | Modifier::ITALIC),
        );
        b.set_string(
            3,
            0,
            "u u",
            Style::default().add_modifier(Modifier::UNDERLINED),
        );
        b.set_string(7, 0, "h", Style::default().add_modifier(Modifier::HIDDEN));
        let svg = render(&b, None, D, "t");
        let t = texts(&svg);
        assert!(t[0].contains("font-weight=\"bold\" font-style=\"italic\">bi<"));
        assert!(t[1].ends_with(">u u</text>"));
        // One 1 px line under the three cells (the blank one too).
        assert!(
            svg.contains("<path fill=\"#dddddd\" d=\"M27 17h27v1h-27z\"/>"),
            "{svg}"
        );
        assert_eq!(t.len(), 2, "hidden text is not drawn");
    }

    #[test]
    fn text_is_escaped() {
        let mut b = buf(12, 1);
        b.set_string(0, 0, "<a&b> \"q\"", Style::default());
        let svg = render(&b, None, D, "t");
        assert!(svg.contains(">&lt;a&amp;b&gt; &quot;q&quot;</text>"));
        assert_eq!(escape("a\u{1}b"), "a\u{fffd}b");
    }

    #[test]
    fn wide_and_unusual_characters_get_their_own_element() {
        let mut b = buf(12, 1);
        b.set_string(0, 0, "a漢b●c", Style::default());
        let svg = render(&b, None, D, "t");
        let t = texts(&svg);
        assert_eq!(t.len(), 5);
        assert!(t[0].starts_with("<text x=\"0\" y=\"14\" textLength=\"9\""));
        // The wide character covers two cells; what follows stays on the grid.
        assert!(
            t[1].starts_with("<text x=\"9\" y=\"14\" textLength=\"18\"") && t[1].contains(">漢<")
        );
        assert!(t[2].starts_with("<text x=\"27\"") && t[2].contains(">b<"));
        assert!(
            t[3].starts_with("<text x=\"36\" y=\"14\" textLength=\"9\"") && t[3].contains(">●<")
        );
        assert!(t[4].starts_with("<text x=\"45\""));
        assert_eq!(plain_text(&b), "a漢b●c      \n");
    }

    #[test]
    fn box_drawing_is_geometry_and_lines_merge() {
        let mut b = buf(4, 3);
        b.set_string(0, 0, "┌──┐", Style::default());
        b.set_string(0, 1, "│  │", Style::default());
        b.set_string(0, 2, "└──┘", Style::default());
        let svg = render(&b, None, D, "t");
        assert!(texts(&svg).is_empty(), "no font glyph for a border");
        assert!(svg.contains("<g shape-rendering=\"crispEdges\">"));
        // Four rectangles: the top and bottom lines (corner centre to corner
        // centre, 1 px high at the cell's middle) and the two sides.
        assert!(
            svg.contains(
                "<path fill=\"#dddddd\" d=\"M4 9h1v39h-1zM4 9h28v1h-28zM31 9h1v39h-1zM4 47h28v1h-28z\"/>"
            ),
            "{svg}"
        );
    }

    #[test]
    fn heavy_lines_blocks_shades_and_arcs() {
        // A heavy line is 3 px, centred.
        assert_eq!(
            box_shape('━'),
            Some(BoxShape::Rects(
                vec![
                    Rect {
                        x: 0,
                        y: 64,
                        w: 36,
                        h: 24
                    },
                    Rect {
                        x: 36,
                        y: 64,
                        w: 36,
                        h: 24
                    }
                ],
                100
            ))
        );
        // A heavy corner is square: each arm reaches past the centre.
        assert_eq!(
            box_shape('┏'),
            Some(BoxShape::Rects(
                vec![
                    Rect {
                        x: 24,
                        y: 64,
                        w: 48,
                        h: 24
                    },
                    Rect {
                        x: 24,
                        y: 64,
                        w: 24,
                        h: 88
                    }
                ],
                100
            ))
        );
        assert_eq!(
            box_shape('█'),
            Some(BoxShape::Rects(
                vec![Rect {
                    x: 0,
                    y: 0,
                    w: W,
                    h: H
                }],
                100
            ))
        );
        assert_eq!(
            box_shape('▌'),
            Some(BoxShape::Rects(
                vec![Rect {
                    x: 0,
                    y: 0,
                    w: 36,
                    h: H
                }],
                100
            ))
        );
        assert_eq!(
            box_shape('▏'),
            Some(BoxShape::Rects(
                vec![Rect {
                    x: 0,
                    y: 0,
                    w: 9,
                    h: H
                }],
                100
            ))
        );
        assert_eq!(
            box_shape('▀'),
            Some(BoxShape::Rects(
                vec![Rect {
                    x: 0,
                    y: 0,
                    w: W,
                    h: 76
                }],
                100
            ))
        );
        assert!(matches!(box_shape('░'), Some(BoxShape::Rects(_, 25))));
        assert!(matches!(box_shape('┄'), Some(BoxShape::Rects(v, 100)) if v.len() == 3));
        assert_eq!(
            box_shape('╭'),
            Some(BoxShape::Arc {
                right: true,
                down: true
            })
        );
        // Every junction of the table has the arms its name says.
        assert_eq!(arms('┼'), Some([1, 1, 1, 1]));
        assert_eq!(arms('╋'), Some([2, 2, 2, 2]));
        assert_eq!(arms('┣'), Some([0, 2, 2, 2]));
        assert_eq!(arms('┫'), Some([2, 0, 2, 2]));
        assert_eq!(arms('┳'), Some([2, 2, 0, 2]));
        assert_eq!(arms('┻'), Some([2, 2, 2, 0]));
        assert_eq!(arms('┤'), Some([1, 0, 1, 1]));
        assert_eq!(arms('┴'), Some([1, 1, 1, 0]));
        assert_eq!(arms('╿'), Some([0, 0, 2, 1]));
        assert_eq!(ARMS.len(), 0x4C * 4);
        // Double lines and letters stay text.
        assert_eq!(box_shape('═'), None);
        assert_eq!(box_shape('a'), None);

        let mut b = buf(3, 1);
        b.set_string(0, 0, "╭▒▏", Style::default());
        let svg = render(&b, None, D, "t");
        assert!(
            svg.contains("<path stroke=\"#dddddd\" d=\"M4.5 19V14Q4.5 9.5 9 9.5H9\"/>"),
            "{svg}"
        );
        assert!(svg.contains("<path fill=\"#dddddd\" fill-opacity=\"0.50\" d=\"M9 0h9v19h-9z\"/>"));
        assert!(svg.contains("d=\"M18 0h1.125v19h-1.125z\""));
    }

    #[test]
    fn backgrounds_merge_across_cells_and_rows() {
        let mut b = buf(6, 3);
        let s = Style::default().bg(Color::Rgb(0, 0, 255));
        b.set_string(1, 0, "    ", s);
        b.set_string(1, 1, "    ", s);
        b.set_string(0, 2, "  ", s);
        let svg = render(&b, None, D, "t");
        assert!(
            svg.contains("<path fill=\"#0000ff\" d=\"M9 0h36v38h-36zM0 38h18v19h-18z\"/>"),
            "{svg}"
        );
    }

    #[test]
    fn the_cursor_is_a_bar_at_its_cell() {
        let svg = render(&buf(4, 2), Some((2, 1)), D, "t");
        assert!(svg.contains("<rect x=\"18\" y=\"19\" width=\"2\" height=\"19\" fill=\"#dddddd\""));
        // Off the frame: not drawn.
        let svg = render(&buf(4, 2), Some((9, 9)), D, "t");
        assert_eq!(svg.matches("<rect").count(), 1);
    }
}
