//! kitty **Unicode placeholders** (renderer audit D4): the cells that show
//! a picture transmitted with a *virtual* placement
//! ([`super::kitty::encode_virtual`]). Each cell holds U+10EEEE plus three
//! combining marks (row, column, the id's top byte) and the id's low byte
//! as an indexed foreground colour, as the kitty graphics protocol
//! specifies. They are ordinary text in ratatui's buffer, so the picture
//! moves with its cells, is clipped by whatever clips them (a tmux pane, an
//! overlay drawn over them) and goes away when they are overwritten. That
//! makes them the placement that works inside tmux, where a direct
//! placement lands at the outer terminal's cursor.
//!
//! Ids here are `top << 24 | low` with `low` in `16..=255`: a 256-colour
//! foreground survives tmux whatever it knows about true colour, and
//! colours 0–15 are left out because the SGR writer rewrites those.

use std::sync::atomic::{AtomicU32, Ordering};

use ratatui::buffer::Buffer;
use ratatui::layout::{Position, Rect};
use ratatui::style::Color;

/// The placeholder character.
pub const PLACEHOLDER: char = '\u{10EEEE}';

/// Most rows or columns a placeholder grid can number ([`DIACRITICS`]).
pub const MAX_SIDE: u16 = 297;

/// Low bytes used for ids (`16..=255`).
const LOW: u32 = 240;

/// The first id's top byte is `h`, so ours are recognisable in a kitty
/// debug log.
static NEXT: AtomicU32 = AtomicU32::new(0x68 * LOW);

/// A fresh id for a picture shown through placeholders: the low byte in
/// `16..=255`, the middle bytes zero, any top byte (61 440 ids, then they
/// repeat).
pub fn next_id() -> u32 {
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    let low = 16 + n % LOW;
    let top = (n / LOW) % 256;
    top << 24 | low
}

/// The foreground colour that carries `id`'s low byte.
pub fn fg(id: u32) -> Color {
    Color::Indexed((id & 0xff) as u8)
}

/// True if `symbol` is a placeholder cell.
pub fn is(symbol: &str) -> bool {
    symbol.starts_with(PLACEHOLDER)
}

/// The text of the placeholder cell at (`row`, `col`) of picture `id`:
/// U+10EEEE, then the row, column and top-byte marks. `None` past
/// [`MAX_SIDE`].
pub fn symbol(row: u16, col: u16, id: u32) -> Option<String> {
    let mark = |n: usize| DIACRITICS.get(n).copied();
    let mut s = String::with_capacity(16);
    s.push(PLACEHOLDER);
    s.push(mark(usize::from(row))?);
    s.push(mark(usize::from(col))?);
    s.push(mark((id >> 24) as usize)?);
    Some(s)
}

/// Writes picture `id`'s placeholder grid into `buf` at `rect` (the
/// background stays what it was). Cells past [`MAX_SIDE`] rows or columns
/// keep what they hold.
pub fn draw(id: u32, rect: Rect, buf: &mut Buffer) {
    let fg = fg(id);
    for dy in 0..rect.height.min(MAX_SIDE) {
        for dx in 0..rect.width.min(MAX_SIDE) {
            let Some(s) = symbol(dy, dx, id) else {
                continue;
            };
            if let Some(cell) = buf.cell_mut(Position::new(rect.x + dx, rect.y + dy)) {
                cell.set_symbol(&s).set_fg(fg);
            }
        }
    }
}

/// The marks that number rows, columns and the id's top byte, in order
/// (0, 1, 2, …): the table the kitty graphics protocol specifies
/// (`rowcolumn-diacritics.txt`, combining class 230 marks of Unicode 6.0
/// without decompositions).
#[rustfmt::skip]
pub const DIACRITICS: [char; 297] = [
    '\u{0305}', '\u{030D}', '\u{030E}', '\u{0310}', '\u{0312}', '\u{033D}', '\u{033E}', '\u{033F}',
    '\u{0346}', '\u{034A}', '\u{034B}', '\u{034C}', '\u{0350}', '\u{0351}', '\u{0352}', '\u{0357}',
    '\u{035B}', '\u{0363}', '\u{0364}', '\u{0365}', '\u{0366}', '\u{0367}', '\u{0368}', '\u{0369}',
    '\u{036A}', '\u{036B}', '\u{036C}', '\u{036D}', '\u{036E}', '\u{036F}', '\u{0483}', '\u{0484}',
    '\u{0485}', '\u{0486}', '\u{0487}', '\u{0592}', '\u{0593}', '\u{0594}', '\u{0595}', '\u{0597}',
    '\u{0598}', '\u{0599}', '\u{059C}', '\u{059D}', '\u{059E}', '\u{059F}', '\u{05A0}', '\u{05A1}',
    '\u{05A8}', '\u{05A9}', '\u{05AB}', '\u{05AC}', '\u{05AF}', '\u{05C4}', '\u{0610}', '\u{0611}',
    '\u{0612}', '\u{0613}', '\u{0614}', '\u{0615}', '\u{0616}', '\u{0617}', '\u{0657}', '\u{0658}',
    '\u{0659}', '\u{065A}', '\u{065B}', '\u{065D}', '\u{065E}', '\u{06D6}', '\u{06D7}', '\u{06D8}',
    '\u{06D9}', '\u{06DA}', '\u{06DB}', '\u{06DC}', '\u{06DF}', '\u{06E0}', '\u{06E1}', '\u{06E2}',
    '\u{06E4}', '\u{06E7}', '\u{06E8}', '\u{06EB}', '\u{06EC}', '\u{0730}', '\u{0732}', '\u{0733}',
    '\u{0735}', '\u{0736}', '\u{073A}', '\u{073D}', '\u{073F}', '\u{0740}', '\u{0741}', '\u{0743}',
    '\u{0745}', '\u{0747}', '\u{0749}', '\u{074A}', '\u{07EB}', '\u{07EC}', '\u{07ED}', '\u{07EE}',
    '\u{07EF}', '\u{07F0}', '\u{07F1}', '\u{07F3}', '\u{0816}', '\u{0817}', '\u{0818}', '\u{0819}',
    '\u{081B}', '\u{081C}', '\u{081D}', '\u{081E}', '\u{081F}', '\u{0820}', '\u{0821}', '\u{0822}',
    '\u{0823}', '\u{0825}', '\u{0826}', '\u{0827}', '\u{0829}', '\u{082A}', '\u{082B}', '\u{082C}',
    '\u{082D}', '\u{0951}', '\u{0953}', '\u{0954}', '\u{0F82}', '\u{0F83}', '\u{0F86}', '\u{0F87}',
    '\u{135D}', '\u{135E}', '\u{135F}', '\u{17DD}', '\u{193A}', '\u{1A17}', '\u{1A75}', '\u{1A76}',
    '\u{1A77}', '\u{1A78}', '\u{1A79}', '\u{1A7A}', '\u{1A7B}', '\u{1A7C}', '\u{1B6B}', '\u{1B6D}',
    '\u{1B6E}', '\u{1B6F}', '\u{1B70}', '\u{1B71}', '\u{1B72}', '\u{1B73}', '\u{1CD0}', '\u{1CD1}',
    '\u{1CD2}', '\u{1CDA}', '\u{1CDB}', '\u{1CE0}', '\u{1DC0}', '\u{1DC1}', '\u{1DC3}', '\u{1DC4}',
    '\u{1DC5}', '\u{1DC6}', '\u{1DC7}', '\u{1DC8}', '\u{1DC9}', '\u{1DCB}', '\u{1DCC}', '\u{1DD1}',
    '\u{1DD2}', '\u{1DD3}', '\u{1DD4}', '\u{1DD5}', '\u{1DD6}', '\u{1DD7}', '\u{1DD8}', '\u{1DD9}',
    '\u{1DDA}', '\u{1DDB}', '\u{1DDC}', '\u{1DDD}', '\u{1DDE}', '\u{1DDF}', '\u{1DE0}', '\u{1DE1}',
    '\u{1DE2}', '\u{1DE3}', '\u{1DE4}', '\u{1DE5}', '\u{1DE6}', '\u{1DFE}', '\u{20D0}', '\u{20D1}',
    '\u{20D4}', '\u{20D5}', '\u{20D6}', '\u{20D7}', '\u{20DB}', '\u{20DC}', '\u{20E1}', '\u{20E7}',
    '\u{20E9}', '\u{20F0}', '\u{2CEF}', '\u{2CF0}', '\u{2CF1}', '\u{2DE0}', '\u{2DE1}', '\u{2DE2}',
    '\u{2DE3}', '\u{2DE4}', '\u{2DE5}', '\u{2DE6}', '\u{2DE7}', '\u{2DE8}', '\u{2DE9}', '\u{2DEA}',
    '\u{2DEB}', '\u{2DEC}', '\u{2DED}', '\u{2DEE}', '\u{2DEF}', '\u{2DF0}', '\u{2DF1}', '\u{2DF2}',
    '\u{2DF3}', '\u{2DF4}', '\u{2DF5}', '\u{2DF6}', '\u{2DF7}', '\u{2DF8}', '\u{2DF9}', '\u{2DFA}',
    '\u{2DFB}', '\u{2DFC}', '\u{2DFD}', '\u{2DFE}', '\u{2DFF}', '\u{A66F}', '\u{A67C}', '\u{A67D}',
    '\u{A6F0}', '\u{A6F1}', '\u{A8E0}', '\u{A8E1}', '\u{A8E2}', '\u{A8E3}', '\u{A8E4}', '\u{A8E5}',
    '\u{A8E6}', '\u{A8E7}', '\u{A8E8}', '\u{A8E9}', '\u{A8EA}', '\u{A8EB}', '\u{A8EC}', '\u{A8ED}',
    '\u{A8EE}', '\u{A8EF}', '\u{A8F0}', '\u{A8F1}', '\u{AAB0}', '\u{AAB2}', '\u{AAB3}', '\u{AAB7}',
    '\u{AAB8}', '\u{AABE}', '\u{AABF}', '\u{AAC1}', '\u{FE20}', '\u{FE21}', '\u{FE22}', '\u{FE23}',
    '\u{FE24}', '\u{FE25}', '\u{FE26}', '\u{10A0F}', '\u{10A38}', '\u{1D185}', '\u{1D186}', '\u{1D187}',
    '\u{1D188}', '\u{1D189}', '\u{1D1AA}', '\u{1D1AB}', '\u{1D1AC}', '\u{1D1AD}', '\u{1D242}', '\u{1D243}',
    '\u{1D244}',
];
