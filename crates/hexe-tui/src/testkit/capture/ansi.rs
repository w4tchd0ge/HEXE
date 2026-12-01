//! Buffer → text and buffer → ANSI for the capture harness.

use ratatui::buffer::Buffer;
use ratatui::style::{Color, Modifier};
use unicode_width::UnicodeWidthStr;

/// Cells of row `y` that start a glyph (wide glyphs counted once).
fn glyphs(buf: &Buffer, y: u16) -> impl Iterator<Item = &ratatui::buffer::Cell> {
    let mut hidden = 0usize;
    (buf.area.left()..buf.area.right()).filter_map(move |x| {
        if hidden > 0 {
            hidden -= 1;
            return None;
        }
        let cell = &buf[(x, y)];
        hidden = UnicodeWidthStr::width(cell.symbol()).saturating_sub(1);
        Some(cell)
    })
}

/// The buffer as plain text, one line per row, trailing spaces trimmed.
pub fn plain(buf: &Buffer) -> String {
    let mut out = String::new();
    for y in buf.area.top()..buf.area.bottom() {
        let line: String = glyphs(buf, y).map(|c| c.symbol()).collect();
        out.push_str(line.trim_end_matches(' '));
        out.push('\n');
    }
    out
}

/// SGR parameters of a foreground (`base` 30) or background (`base` 40)
/// colour; `None` for the terminal default.
fn colour(c: Color, base: u8) -> Option<String> {
    let basic = |n: u8| Some(format!("{}", base + n));
    let bright = |n: u8| Some(format!("{}", base + 60 + n));
    match c {
        Color::Reset => None,
        Color::Black => basic(0),
        Color::Red => basic(1),
        Color::Green => basic(2),
        Color::Yellow => basic(3),
        Color::Blue => basic(4),
        Color::Magenta => basic(5),
        Color::Cyan => basic(6),
        Color::Gray => basic(7),
        Color::DarkGray => bright(0),
        Color::LightRed => bright(1),
        Color::LightGreen => bright(2),
        Color::LightYellow => bright(3),
        Color::LightBlue => bright(4),
        Color::LightMagenta => bright(5),
        Color::LightCyan => bright(6),
        Color::White => bright(7),
        Color::Rgb(r, g, b) => Some(format!("{};2;{r};{g};{b}", base + 8)),
        Color::Indexed(i) => Some(format!("{};5;{i}", base + 8)),
    }
}

/// The SGR sequence for a cell's style (empty for the default style).
fn style_sgr(fg: Color, bg: Color, m: Modifier) -> String {
    let mut p: Vec<String> = Vec::new();
    for (flag, code) in [
        (Modifier::BOLD, "1"),
        (Modifier::DIM, "2"),
        (Modifier::ITALIC, "3"),
        (Modifier::UNDERLINED, "4"),
        (Modifier::SLOW_BLINK, "5"),
        (Modifier::RAPID_BLINK, "6"),
        (Modifier::REVERSED, "7"),
        (Modifier::HIDDEN, "8"),
        (Modifier::CROSSED_OUT, "9"),
    ] {
        if m.contains(flag) {
            p.push(code.to_owned());
        }
    }
    p.extend(colour(fg, 30));
    p.extend(colour(bg, 40));
    if p.is_empty() {
        String::new()
    } else {
        format!("\x1b[{}m", p.join(";"))
    }
}

/// The buffer as ANSI text: an SGR sequence wherever the style changes,
/// a reset at the end of every line (`less -R`, `cat` in a terminal).
pub fn sgr(buf: &Buffer) -> String {
    let mut out = String::new();
    for y in buf.area.top()..buf.area.bottom() {
        let mut cur: Option<(Color, Color, Modifier)> = None;
        for cell in glyphs(buf, y) {
            let st = (cell.fg, cell.bg, cell.modifier);
            if cur != Some(st) {
                if cur.is_some() {
                    out.push_str("\x1b[0m");
                }
                out.push_str(&style_sgr(st.0, st.1, st.2));
                cur = Some(st);
            }
            out.push_str(cell.symbol());
        }
        out.push_str("\x1b[0m\n");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::layout::Rect;
    use ratatui::style::Style;

    #[test]
    fn styles_become_sgr_and_lines_reset() {
        let mut buf = Buffer::empty(Rect::new(0, 0, 4, 1));
        buf.set_string(
            0,
            0,
            "ab",
            Style::default()
                .fg(Color::Rgb(1, 2, 3))
                .bg(Color::Indexed(7))
                .add_modifier(Modifier::BOLD),
        );
        buf.set_string(2, 0, "c", Style::default().fg(Color::LightRed));
        let s = sgr(&buf);
        assert_eq!(
            s,
            "\x1b[1;38;2;1;2;3;48;5;7mab\x1b[0m\x1b[91mc\x1b[0m \x1b[0m\n"
        );
        assert_eq!(plain(&buf), "abc\n");
    }
}
