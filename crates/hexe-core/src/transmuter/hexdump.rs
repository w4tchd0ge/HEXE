//! Classic `hexdump -C`-style view: offset, 16 hex bytes, printable ASCII.

use std::fmt::Write as _;

const ROW: usize = 16;

/// Renders `input` as a hex dump, one line per 16 bytes (`\n`-terminated).
pub(super) fn dump(input: &[u8]) -> Vec<u8> {
    let mut out = String::with_capacity(input.len() * 4 + 16);
    for (row, chunk) in input.chunks(ROW).enumerate() {
        // Writing to a String cannot fail.
        let _ = write!(out, "{:08x}  ", row * ROW);
        for col in 0..ROW {
            match chunk.get(col) {
                Some(b) => {
                    let _ = write!(out, "{b:02x} ");
                }
                None => out.push_str("   "),
            }
            if col == 7 {
                out.push(' ');
            }
        }
        out.push_str(" |");
        out.extend(chunk.iter().map(|&b| {
            if b.is_ascii_graphic() || b == b' ' {
                char::from(b)
            } else {
                '.'
            }
        }));
        out.push_str("|\n");
    }
    out.into_bytes()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layout() {
        let out = String::from_utf8(dump(b"Hello, world!\n\x00\xffABCDEFG")).unwrap();
        assert_eq!(
            out,
            "00000000  48 65 6c 6c 6f 2c 20 77  6f 72 6c 64 21 0a 00 ff  |Hello, world!...|\n\
             00000010  41 42 43 44 45 46 47                              |ABCDEFG|\n"
        );
    }

    #[test]
    fn empty() {
        assert!(dump(b"").is_empty());
    }
}
