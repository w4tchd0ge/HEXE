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

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use hexe_core::history::{HistoryOutcome, HistorySummary, MimeKind};
use hexe_core::http::display::is_hidden_char;
use unicode_width::UnicodeWidthChar;

use super::actions::HistoryColumn;

/// Replaces every character that must not reach the terminal raw with
/// `·`: controls (C0, DEL, C1), bidi and zero-width formatting, and
/// anything that is not one or two cells wide (combining marks), so a
/// hostile URL can neither emit escapes nor reorder or hide text.
pub fn clean(s: &str) -> String {
    s.chars()
        .map(|c| if is_hidden_char(c) { '·' } else { c })
        .collect()
}

/// A note where one line fits: its first line, cleaned, and how many more
/// it has (`ask Sam first +2 lines`). The note itself is in its window.
pub fn note_line(note: &str) -> String {
    let mut lines = note.trim().lines();
    let first = clean(lines.next().unwrap_or_default().trim_end());
    match lines.count() {
        0 => first,
        1 => format!("{first} +1 line"),
        n => format!("{first} +{n} lines"),
    }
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
        HistoryColumn::Comment => r.comment.as_deref().map(note_line).unwrap_or_default(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_note_shows_its_first_line_and_how_many_more() {
        for (note, line) in [
            ("ask Sam", "ask Sam"),
            ("ask Sam\nfirst", "ask Sam +1 line"),
            ("\n ask Sam \r\n\nfirst\n", "ask Sam +2 lines"),
            ("a\u{202e}b\nc", "a·b +1 line"),
            ("", ""),
        ] {
            assert_eq!(note_line(note), line, "{note:?}");
        }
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
            rewritten_by: None,
            wire: Default::default(),
            tags: Vec::new(),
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
