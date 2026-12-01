//! History table columns: responsive widths and cell text.
//!
//! Every row starts with a 3-cell prefix: the selection marker `▸`, the
//! highlight dot `●` (in the highlight colour) and the comment marker `*`.
//! Then the columns follow in [`HistoryColumn::ALL`] order, one space
//! apart.
//!
//! **Priority (narrow widths).** `#`, Method, Host, URL and Status are
//! always shown. Optional columns are added in [`HistoryColumn::BY_PRIORITY`]
//! order while they fit at their minimum width: Length, MIME, Time, Title,
//! Took, TLS, Tool, Comment. Left-over width goes to Host (up to 24), Title
//! (up to 32), Comment (up to 24), then URL.
//!
//! Cell text never contains control characters (they become `·`), so
//! traffic cannot inject terminal escapes into the table.

use std::collections::BTreeSet;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use hexe_core::history::{HistoryOutcome, HistorySummary, MimeKind};
use hexe_core::http::display::is_hidden_char;
use unicode_width::UnicodeWidthChar;

use super::actions::HistoryColumn;

/// Cells before the first column: selection marker, highlight, comment.
pub const PREFIX: u16 = 3;

/// Minimum width of a column. The sorted column also fits its header plus
/// the sort arrow, so the arrow never truncates the header (only the
/// sorted one pays the cell, so URL keeps its room).
fn min_width(c: HistoryColumn, id_digits: u16, sorted: HistoryColumn) -> u16 {
    let base = base_width(c, id_digits);
    if c == sorted {
        let header = u16::try_from(cells(c.header())).unwrap_or(u16::MAX);
        base.max(header.saturating_add(1))
    } else {
        base
    }
}

/// Minimum width of a column's values.
fn base_width(c: HistoryColumn, id_digits: u16) -> u16 {
    match c {
        HistoryColumn::Id => id_digits.max(2),
        HistoryColumn::Method => 6,
        HistoryColumn::Host => 12,
        HistoryColumn::Url => 18,
        HistoryColumn::Status => 6,
        HistoryColumn::Length => 6,
        HistoryColumn::Mime => 6,
        HistoryColumn::Title => 10,
        HistoryColumn::Tls => 3,
        HistoryColumn::Time => 8,
        HistoryColumn::Duration => 6,
        HistoryColumn::Tool => 8,
        HistoryColumn::Comment => 14,
    }
}

/// How far flexible columns grow before URL takes the rest.
fn grow_cap(c: HistoryColumn) -> u16 {
    match c {
        HistoryColumn::Host => 20,
        HistoryColumn::Title => 32,
        HistoryColumn::Comment => 24,
        _ => 0,
    }
}

/// Whether a column's text is right-aligned (numbers).
pub fn right_aligned(c: HistoryColumn) -> bool {
    matches!(
        c,
        HistoryColumn::Id | HistoryColumn::Length | HistoryColumn::Duration
    )
}

/// The columns shown at `width` cells (prefix included) with `hidden`
/// optional columns hidden and the table sorted by `sorted`, as
/// `(column, width)` in display order.
pub fn layout(
    width: u16,
    hidden: &BTreeSet<HistoryColumn>,
    id_digits: u16,
    sorted: HistoryColumn,
) -> Vec<(HistoryColumn, u16)> {
    layout_with(&PROXY_LAYOUT, width, hidden, id_digits, sorted)
}

/// Which columns a history table shows, in which order, and which go
/// first when space is short.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ColumnSet {
    /// Shown at every width.
    pub required: &'static [HistoryColumn],
    /// Optional columns, highest priority first.
    pub by_priority: &'static [HistoryColumn],
    /// Display order of every column.
    pub order: &'static [HistoryColumn],
}

/// Proxy history's columns (the standard order).
pub const PROXY_LAYOUT: ColumnSet = ColumnSet {
    required: &HistoryColumn::REQUIRED,
    by_priority: &HistoryColumn::BY_PRIORITY,
    order: &HistoryColumn::ALL,
};

/// [`layout`] for any [`ColumnSet`].
pub fn layout_with(
    set: &ColumnSet,
    width: u16,
    hidden: &BTreeSet<HistoryColumn>,
    id_digits: u16,
    sorted: HistoryColumn,
) -> Vec<(HistoryColumn, u16)> {
    let avail = width.saturating_sub(PREFIX);
    let mut shown: Vec<HistoryColumn> = set.required.to_vec();
    let cost = |cols: &[HistoryColumn]| -> u16 {
        cols.iter()
            .map(|c| min_width(*c, id_digits, sorted))
            .sum::<u16>()
            .saturating_add(u16::try_from(cols.len().saturating_sub(1)).unwrap_or(u16::MAX))
    };
    for &c in set.by_priority {
        if hidden.contains(&c) {
            continue;
        }
        let mut with = shown.clone();
        with.push(c);
        if cost(&with) > avail {
            // Strict priority: a column never shows while a higher one
            // does not fit.
            break;
        }
        shown = with;
    }
    shown.sort_by_key(|c| set.order.iter().position(|o| o == c).unwrap_or(usize::MAX));
    let mut widths: Vec<(HistoryColumn, u16)> = shown
        .iter()
        .map(|c| (*c, min_width(*c, id_digits, sorted)))
        .collect();
    // Required columns that do not fit: Host, then URL give way (down to
    // a floor), so the short required columns (Status) stay whole rather
    // than being clipped at the right edge (logger.md §10 #1).
    let mut deficit = cost(&shown).saturating_sub(avail);
    for (shrink, floor) in [(HistoryColumn::Host, 6), (HistoryColumn::Url, 8)] {
        if let Some((_, w)) = widths.iter_mut().find(|(c, _)| *c == shrink) {
            let cut = w.saturating_sub(floor).min(deficit);
            *w -= cut;
            deficit -= cut;
        }
    }
    let mut spare = avail.saturating_sub(cost(&shown));
    for grow in [
        HistoryColumn::Host,
        HistoryColumn::Title,
        HistoryColumn::Comment,
    ] {
        if let Some((_, w)) = widths.iter_mut().find(|(c, _)| *c == grow) {
            let add = grow_cap(grow).saturating_sub(*w).min(spare);
            *w += add;
            spare -= add;
        }
    }
    if let Some((_, w)) = widths.iter_mut().find(|(c, _)| *c == HistoryColumn::Url) {
        *w += spare;
    }
    widths
}

/// Replaces every character that must not reach the terminal raw with
/// `·`: controls (C0, DEL, C1), bidi and zero-width formatting, and
/// anything that is not one or two cells wide (combining marks), so a
/// hostile URL can neither emit escapes nor reorder or hide text.
pub fn clean(s: &str) -> String {
    s.chars()
        .map(|c| if is_hidden_char(c) { '·' } else { c })
        .collect()
}

/// `s` cut to at most `max` cells (one pass), ending in `…` when cut.
pub fn fit(s: &str, max: u16) -> String {
    let max = usize::from(max);
    let mut out = String::new();
    let mut w = 0;
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        let cw = c.width().unwrap_or(0);
        let last = chars.peek().is_none();
        // Keep one cell for the ellipsis unless this is the last char.
        let limit = if last { max } else { max.saturating_sub(1) };
        if w + cw > limit {
            if w < max {
                out.push('…');
            }
            return out;
        }
        out.push(c);
        w += cw;
    }
    out
}

/// Width of `s` in cells.
pub fn cells(s: &str) -> usize {
    s.chars().map(|c| c.width().unwrap_or(0)).sum()
}

/// `s` padded (or cut) to exactly `w` cells.
pub fn pad(s: &str, w: u16, right: bool) -> String {
    let s = fit(s, w);
    let gap = usize::from(w).saturating_sub(cells(&s));
    if right {
        format!("{}{s}", " ".repeat(gap))
    } else {
        format!("{s}{}", " ".repeat(gap))
    }
}

/// `n` bytes for titles and captions: `117 B`, `244 KiB`, `1.2 MiB`
/// (`editor.md` §7: KiB from 1 KiB, MiB from 1 MiB, one decimal below 10).
pub fn size(n: u64) -> String {
    const KIB: u64 = 1024;
    const MIB: u64 = 1024 * 1024;
    let one = |v: f64, unit: &str| {
        if v < 10.0 && (v * 10.0).floor() % 10.0 != 0.0 {
            format!("{:.1} {unit}", (v * 10.0).floor() / 10.0)
        } else {
            format!("{} {unit}", v.floor())
        }
    };
    if n >= MIB {
        one(n as f64 / MIB as f64, "MiB")
    } else if n >= KIB {
        one(n as f64 / KIB as f64, "KiB")
    } else {
        format!("{n} B")
    }
}

/// `n` bytes, short: `512`, `12345`, `123K`, `1.2M`.
pub fn bytes(n: u64) -> String {
    if n < 100_000 {
        n.to_string()
    } else if n < 10_000_000 {
        format!("{}K", n / 1024)
    } else {
        format!("{:.1}M", n as f64 / (1024.0 * 1024.0))
    }
}

/// A duration, short: `85ms`, `1.2s`, `75s`.
pub fn took(d: Duration) -> String {
    let ms = d.as_millis();
    if ms < 1000 {
        format!("{ms}ms")
    } else if ms < 10_000 {
        format!("{:.1}s", d.as_secs_f64())
    } else {
        format!("{}s", d.as_secs())
    }
}

/// `HH:MM:SS` (UTC) of `t`.
pub fn clock(t: SystemTime) -> String {
    let secs = t.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let day = secs % 86_400;
    format!("{:02}:{:02}:{:02}", day / 3600, day % 3600 / 60, day % 60)
}

/// Short MIME label (≤ 6 cells).
fn mime(m: MimeKind) -> &'static str {
    match m {
        MimeKind::Multipart => "multi",
        other => other.as_str(),
    }
}

/// What the Status column shows for `r`.
pub fn status_text(r: &HistorySummary) -> String {
    match (r.status, r.outcome) {
        (Some(s), _) => s.to_string(),
        (None, HistoryOutcome::Failed) => "ERR".into(),
        // CQ-5: on its way, no answer yet (a word, not a colour).
        (None, HistoryOutcome::Pending) => "wait".into(),
        (None, HistoryOutcome::RequestDropped | HistoryOutcome::ResponseDropped) => "drop".into(),
        (None, _) => "—".into(),
    }
}

/// Host with the port when it is not the scheme's default.
pub fn host_text(r: &HistorySummary) -> String {
    let host = if r.host.contains(':') {
        format!("[{}]", r.host)
    } else {
        r.host.clone()
    };
    if r.port == r.scheme.default_port() {
        clean(&host)
    } else {
        clean(&format!("{host}:{}", r.port))
    }
}

/// The Host cell fitted to `w` cells: when cut, the host name is cut and
/// a non-default `:port` kept (`127.0.0…:18090`), because the port is what
/// tells two local targets apart.
pub fn host_fitted(r: &HistorySummary, w: u16) -> String {
    let full = host_text(r);
    if cells(&full) <= usize::from(w) || r.port == r.scheme.default_port() {
        return full;
    }
    let port = format!(":{}", r.port);
    let pw = u16::try_from(cells(&port)).unwrap_or(u16::MAX);
    // Keep at least two cells of the name (one character and the `…`).
    if pw.saturating_add(2) > w {
        return full;
    }
    let name = full.strip_suffix(port.as_str()).unwrap_or(&full);
    format!("{}{port}", fit(name, w - pw))
}

/// The text of column `c` for row `r` (unpadded, cleaned).
pub fn cell(c: HistoryColumn, r: &HistorySummary) -> String {
    match c {
        HistoryColumn::Id => r.id.0.to_string(),
        HistoryColumn::Host => host_text(r),
        HistoryColumn::Method => clean(&r.method),
        HistoryColumn::Url => clean(&r.url),
        HistoryColumn::Status => status_text(r),
        HistoryColumn::Length => r.response_len.map(bytes).unwrap_or_default(),
        HistoryColumn::Mime => r.mime.map(mime).unwrap_or_default().to_owned(),
        HistoryColumn::Title => r.title.as_deref().map(clean).unwrap_or_default(),
        HistoryColumn::Tls => if r.tls { "✓" } else { "" }.to_owned(),
        HistoryColumn::Time => clock(r.started),
        HistoryColumn::Duration => r.timings.total.map(took).unwrap_or_default(),
        HistoryColumn::Tool => clean(&r.source.to_string()),
        HistoryColumn::Comment => r.comment.as_deref().map(clean).unwrap_or_default(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(l: &[(HistoryColumn, u16)]) -> Vec<&'static str> {
        l.iter().map(|(c, _)| c.header()).collect()
    }

    /// G3 UX §10 #1: when the required columns do not fit, Host then URL
    /// shrink so the row still fits and Status stays whole (the Logger at
    /// 60 columns has a Tool column Proxy history does not).
    #[test]
    fn host_and_url_give_way_so_required_columns_fit() {
        let logger = crate::tools::logger::render::COLUMNS;
        for width in 40..=70u16 {
            let l = layout_with(&logger, width, &BTreeSet::new(), 2, HistoryColumn::Id);
            let used: u16 = l.iter().map(|(_, w)| *w).sum::<u16>()
                + u16::try_from(l.len().saturating_sub(1)).unwrap_or(0);
            let status = l.iter().find(|(c, _)| *c == HistoryColumn::Status);
            assert_eq!(status.map(|(_, w)| *w), Some(6), "{width}: {l:?}");
            if width >= 44 {
                assert!(used <= width - PREFIX, "{width}: {l:?}");
            }
        }
    }

    #[test]
    fn required_columns_survive_the_minimum_width_and_widths_add_up() {
        let none = BTreeSet::new();
        for width in [56u16, 76, 116, 196] {
            let l = layout(width, &none, 4, HistoryColumn::Id);
            for c in HistoryColumn::REQUIRED {
                assert!(l.iter().any(|(x, _)| *x == c), "{width}: {c:?}");
            }
            let used: u16 = l.iter().map(|(_, w)| *w).sum::<u16>() + l.len() as u16 - 1 + PREFIX;
            assert!(used <= width, "{width}: {used}");
            if width >= 76 {
                assert_eq!(used, width, "{width}: fills the row");
            }
        }
        assert_eq!(
            names(&layout(56, &none, 4, HistoryColumn::Id)),
            ["#", "Host", "Method", "URL", "Status"]
        );
        assert_eq!(
            names(&layout(76, &none, 4, HistoryColumn::Id)),
            ["#", "Host", "Method", "URL", "Status", "Length", "MIME", "UTC"]
        );
        assert_eq!(
            layout(196, &none, 4, HistoryColumn::Id).len(),
            HistoryColumn::ALL.len()
        );
    }

    #[test]
    fn hidden_columns_free_room_for_the_next() {
        assert!(!names(&layout(83, &BTreeSet::new(), 4, HistoryColumn::Id)).contains(&"Title"));
        let hidden: BTreeSet<_> = [HistoryColumn::Time].into();
        let l = layout(83, &hidden, 4, HistoryColumn::Id);
        assert!(!names(&l).contains(&"UTC"));
        assert!(names(&l).contains(&"Title"));
    }

    #[test]
    fn fit_and_clean_are_cell_exact() {
        assert_eq!(fit("abcdef", 4), "abc…");
        assert_eq!(fit("abcd", 4), "abcd");
        assert_eq!(fit("日本語", 4), "日…");
        assert_eq!(fit("x", 0), "");
        assert_eq!(pad("ab", 4, true), "  ab");
        assert_eq!(clean("a\x1b[31mb\u{9b}c"), "a·[31mb·c");
        // Bidi overrides, zero-width and combining characters too.
        assert_eq!(clean("/\u{202e}gpj.exe\u{200b}x\u{301}"), "/·gpj.exe·x·");
        let long = "a".repeat(100_000);
        assert_eq!(cells(&fit(&long, 10)), 10);
    }

    /// UX B7 #8: the sorted header plus its arrow always fits.
    #[test]
    fn sortable_headers_fit_their_arrow() {
        for c in HistoryColumn::ALL {
            if super::super::table::sort_column(c).is_some() {
                for width in [56u16, 80, 120] {
                    let l = layout(width, &BTreeSet::new(), 2, c);
                    if let Some((_, w)) = l.iter().find(|(x, _)| *x == c) {
                        assert!(usize::from(*w) > cells(c.header()), "{c:?} at {width}");
                    }
                }
            }
        }
    }

    /// UX B7 #13: a cut host keeps its port.
    #[test]
    fn a_cut_host_keeps_its_port() {
        use hexe_core::history::{EntryTimings, HistoryId, ToolSource};
        use hexe_core::net::Scheme;
        let r = HistorySummary {
            id: HistoryId(1),
            source: ToolSource::Proxy,
            exchange_id: None,
            started: UNIX_EPOCH,
            completed: None,
            timings: EntryTimings::default(),
            client_addr: None,
            scheme: Scheme::Http,
            host: "127.0.0.1".into(),
            port: 18090,
            method: "GET".into(),
            url: "/".into(),
            http_version: None,
            status: None,
            request_len: 0,
            response_len: None,
            mime: None,
            media_type: None,
            title: None,
            has_params: false,
            tls: false,
            outcome: HistoryOutcome::Completed,
            error: None,
            request_truncated: false,
            response_truncated: false,
            oversize: false,
            comment: None,
            highlight: None,
            uuid: None,
            parent_id: None,
            origin_ref: None,
            session_id: None,
            listener_port: None,
        };
        assert_eq!(host_fitted(&r, 20), "127.0.0.1:18090");
        assert_eq!(host_fitted(&r, 14), "127.0.0…:18090");
        assert_eq!(cells(&host_fitted(&r, 14)), 14);
        let mut v6 = r.clone();
        v6.host = "2001:db8::1".into();
        assert_eq!(host_fitted(&v6, 12), "[2001…:18090");
        let mut d = r;
        d.port = 80;
        d.host = "very-long-host.example.com".into();
        assert_eq!(
            host_fitted(&d, 10),
            "very-long-host.example.com",
            "cut by the caller"
        );
    }

    #[test]
    fn short_formats() {
        assert_eq!(bytes(512), "512");
        assert_eq!(bytes(250_000), "244K");
        assert_eq!(bytes(52_428_800), "50.0M");
        // QA-15: titles use B, KiB and MiB (`5120K B` was a bug).
        assert_eq!(size(117), "117 B");
        assert_eq!(size(1024), "1 KiB");
        assert_eq!(size(1536), "1.5 KiB");
        assert_eq!(size(250_000), "244 KiB");
        assert_eq!(size(5 * 1024 * 1024), "5 MiB");
        assert_eq!(size(1_310_720), "1.2 MiB");
        assert_eq!(size(52_428_800), "50 MiB");
        assert_eq!(took(Duration::from_millis(85)), "85ms");
        assert_eq!(took(Duration::from_millis(1234)), "1.2s");
        assert_eq!(clock(UNIX_EPOCH + Duration::from_secs(3_661)), "01:01:01");
    }
}
