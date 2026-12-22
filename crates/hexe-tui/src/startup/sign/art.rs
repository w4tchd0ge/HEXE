//! Her art: the HEXE logo (`assets/start-sign.txt`), as rows of
//! characters and as the half cells the grains live on.

/// Columns of the art.
pub const W: usize = 31;
/// Rows of the art.
pub const ROWS: usize = 9;
/// Rows that are letters; the rest are the drips under them.
pub const BODY: usize = 5;

/// The art, one string per row.
const TEXT: &str = include_str!("../../../assets/start-sign.txt");

/// The character at column `x` of row `y` (a space outside the art).
pub fn at(x: usize, y: usize) -> char {
    if x >= W {
        return ' ';
    }
    TEXT.lines()
        .nth(y)
        .and_then(|l| l.chars().nth(x))
        .unwrap_or(' ')
}

/// The art as a grid of characters, every row [`W`] wide.
pub fn grid() -> Vec<Vec<char>> {
    (0..ROWS)
        .map(|y| {
            let mut row: Vec<char> = TEXT.lines().nth(y).unwrap_or("").chars().take(W).collect();
            row.resize(W, ' ');
            row
        })
        .collect()
}

/// True for the characters that fill their half cells fully.
pub fn solid(ch: char) -> bool {
    matches!(ch, '█' | '▀' | '▄')
}

/// How much of a cell `ch` covers (`▓` 0.75, `▒` 0.5, `░` 0.27).
pub fn shade(ch: char) -> f32 {
    match ch {
        '▓' => 0.75,
        '▒' => 0.5,
        '░' => 0.27,
        _ => 1.0,
    }
}

/// Which halves of its cell `ch` fills: (upper, lower).
pub fn halves(ch: char) -> (bool, bool) {
    match ch {
        ' ' => (false, false),
        '▀' => (true, false),
        '▄' => (false, true),
        _ => (true, true),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_art_is_nine_rows_of_block_characters() {
        let g = grid();
        assert_eq!(g.len(), ROWS);
        assert!(g.iter().all(|r| r.len() == W));
        assert!(g.iter().flatten().all(|c| " █▓▒░▀▄".contains(*c)));
        assert_eq!(at(1, 0), '█');
        assert_eq!(at(99, 0), ' ');
    }
}
