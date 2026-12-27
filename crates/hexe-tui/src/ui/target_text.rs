//! Where traffic goes, as a question shows it. A host's owner is its last
//! labels and its port comes last, and a target can choose the start (a
//! redirect, a PTR record, a certificate name). So a host too wide for its
//! room is cut in the middle, never at the right, and a path gives way
//! before the host does.

use unicode_width::UnicodeWidthChar;

use super::{ellipsize, ellipsize_left, width};
use crate::tools::proxy::columns;

/// Most cells of a target in a line that wraps
/// ([`crate::dialog::Dialog::wrapping`]): a few rows, so a host of any
/// length leaves the buttons on screen.
pub(crate) const WRAPPED: u16 = 156;

/// Below this many cells a cut host shows only its end.
const HEAD_FROM: u16 = 20;

/// `target` (`[scheme://]host[:port][/path]`) in at most `max` cells,
/// hidden characters as `·`: whole when it fits; else the path is cut at
/// its end, and a host still too wide loses its middle (`https://acc…
/// login.evil.test:8443`). Every cut shows as `…`.
pub(crate) fn fit_target(target: &str, max: u16) -> String {
    let s = columns::clean(target);
    if width(&s) <= max {
        return s;
    }
    if max == 0 {
        return String::new();
    }
    let start = s.find("://").map_or(0, |i| i + 3);
    let end = s
        .get(start..)
        .and_then(|r| r.find(['/', '?', '#']))
        .map_or(s.len(), |i| start + i);
    let (place, path) = s.split_at(end);
    if path.is_empty() {
        return middle(place, max);
    }
    let used = width(place);
    if used < max {
        return format!("{place}{}", ellipsize(path, max - used));
    }
    // One cell says the path is cut too.
    format!("{}…", middle(place, max - 1))
}

/// `s` in at most `max` cells: a short head, `…`, then as much of the end
/// as fits.
fn middle(s: &str, max: u16) -> String {
    if width(s) <= max {
        return s.to_owned();
    }
    let room = if max < HEAD_FROM {
        0
    } else {
        usize::from(max / 4)
    };
    let mut cut = 0;
    let mut used = 0;
    for (i, c) in s.char_indices() {
        used += c.width().unwrap_or(0);
        if used > room {
            break;
        }
        cut = i + c.len_utf8();
    }
    let (head, rest) = s.split_at(cut);
    format!(
        "{head}{}",
        ellipsize_left(rest, max.saturating_sub(width(head)))
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const LONG: &str = "accounts.trusted.example.session-7f3a9c2e41b8d605.login.evil.test";

    #[test]
    fn a_target_that_fits_is_whole_and_escaped() {
        assert_eq!(fit_target("http://a.test:81/x", 18), "http://a.test:81/x");
        assert_eq!(fit_target("a\u{202e}b\u{1b}.test", 40), "a·b·.test");
        assert_eq!(fit_target("", 0), "");
        assert_eq!(fit_target("a.test", 0), "");
    }

    #[test]
    fn the_path_gives_way_before_the_host() {
        assert_eq!(
            fit_target("http://a.test:81/one/two/three", 22),
            "http://a.test:81/one/…"
        );
        assert_eq!(fit_target("http://a.test:81/one", 17), "http://a.test:81…");
    }

    /// Every width that has room for them shows the last labels and the
    /// port, with and without a scheme and a path, and never overflows.
    #[test]
    fn a_long_host_keeps_its_last_labels_and_port() {
        for scheme in ["", "https://"] {
            for path in ["", "/", "/a/long/path?with=a&query=in-it"] {
                let whole = format!("{scheme}{LONG}:8443{path}");
                for max in 24..=width(&whole) {
                    let shown = fit_target(&whole, max);
                    assert!(width(&shown) <= max, "{max}: {shown}");
                    assert!(shown.contains("evil.test:8443"), "{max}: {shown}");
                    assert_eq!(shown == whole, max == width(&whole), "{max}: {shown}");
                    assert!(shown == whole || shown.contains('…'), "{max}: {shown}");
                }
            }
        }
    }
}
