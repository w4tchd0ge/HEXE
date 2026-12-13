//! Text for the Oracle surfaces: the hostile-content cleaner, fitting,
//! UTC clocks, server names and every toast (`oracle.md` §7–§12).
//!
//! Everything an interaction carries is server-controlled (and relays what
//! a target sent), so every such string goes through [`clean`] before it
//! reaches a cell: control characters (C0, C1, DEL), bidi controls,
//! zero-width and other format characters, LS/PS, tag characters and
//! anything not one or two cells wide (combining marks) become `·`, using
//! the editor's own escape set ([`is_hidden_char`]). Toasts never carry
//! server text at all: only counts, kinds and local names.

use std::time::{SystemTime, UNIX_EPOCH};

use hexe_core::http::display::is_hidden_char;
use unicode_width::UnicodeWidthChar;

// What was copied: the app's clipboard (E2) toasts `Copied <what>`, or
// says where the copy went when it stayed in hexe (oracle.md §7).
/// Copied: a new payload.
pub const COPIED: &str = "new Oracle payload";
/// Copied: a new payload as a URL.
pub const COPIED_URL: &str = "new payload as URL";
/// Copied: an existing payload (a row).
pub const COPIED_ROW: &str = "payload";
/// Copied: a new payload with custom data.
pub const COPIED_CUSTOM: &str = "payload with custom data";
/// Toast: nothing copied, no client yet.
pub const NOT_READY_COPY: &str = "Oracle not ready · nothing copied";
/// Toast: a payload was inserted in an editor.
pub const INSERTED: &str = "Inserted Oracle payload";
/// Toast: a payload URL was inserted in an editor.
pub const INSERTED_URL: &str = "Inserted Oracle payload URL";
/// Toast: insert in a read-only editor copied instead.
pub const READ_ONLY: &str = "Read-only · copied a payload instead";
/// Toast: nothing inserted, no client yet.
pub const NOT_READY_INSERT: &str = "Oracle not ready · nothing inserted";
/// Toast: insert with no editor focused (`{oast.copy_payload}` is filled
/// with the live key).
pub const NO_EDITOR: &str = "Focus an editor to insert · {oast.copy_payload} copies";
/// Toast tail after `Recast #<n> · ` when an HTTP callback goes to
/// Recast (§4.2 R2).
pub const RECAST_CAUTION: &str = "Send adds a hit from you";
/// Toast: a requested poll brought nothing new.
pub const POLLED_NONE: &str = "Polled · no new interactions";
/// Toast: a requested poll failed (the error is in the header).
pub const POLL_FAILED: &str = "Poll failed · see header";
/// Toast: startup warning, plain http.
pub const INSECURE_HTTP: &str = "Oracle over plain http · see event log";
/// Toast: startup warning, certificate checks off.
pub const INSECURE_TLS: &str = "Oracle TLS checks off · see event log";
/// Toast: startup warning, both.
pub const INSECURE_BOTH: &str = "Oracle config is insecure · see log";
/// Toast: the custom data is invalid.
pub const CUSTOM_INVALID: &str = "Letters and digits only, up to 16";
/// Toast: Oracle is still starting.
pub const STARTING: &str = "Oracle starting";

/// Public interactsh domains (the privacy notice labels them).
pub const PUBLIC_SERVERS: [&str; 6] = [
    "oast.fun",
    "oast.pro",
    "oast.live",
    "oast.site",
    "oast.online",
    "oast.me",
];

/// Log line: plain http to a remote server (§12.1).
pub const LOG_PLAIN_HTTP: &str = "Oracle: server_url uses plain http. The poll secret, the auth token and every interaction cross the network unencrypted. Use https unless the server runs on this machine.";
/// Log line: certificate checks off (§12.1).
pub const LOG_NO_CERT_CHECK: &str = "Oracle: accept_invalid_certs is on. Anyone on the path to the server can read and change interactions and see your token. Use it only for a self-hosted server with a self-signed certificate.";

/// `n` capped at `99+`.
pub fn count(n: u64) -> String {
    if n > 99 {
        "99+".to_owned()
    } else {
        n.to_string()
    }
}

/// The hit toast: `3 Oracle hits · {oast.show} shows it`.
pub fn hits_toast(n: u64) -> String {
    let s = if n == 1 { "" } else { "s" };
    format!("{} Oracle hit{s} · {{oast.show}} shows it", count(n))
}

/// The "while away" toast: `12 hits while away · {oast.show} shows it`.
pub fn away_toast(n: u64) -> String {
    let s = if n == 1 { "" } else { "s" };
    format!("{} hit{s} while away · {{oast.show}} shows it", count(n))
}

/// Replaces every character that must not reach the terminal raw with
/// `·` (see the module docs).
pub fn clean(s: &str) -> String {
    s.chars()
        .map(|c| if is_hidden_char(c) { '·' } else { c })
        .collect()
}

/// Width of `s` in cells.
pub fn cells(s: &str) -> usize {
    s.chars().map(|c| c.width().unwrap_or(0)).sum()
}

/// `s` cut to at most `max` cells, ending in `…` when cut.
pub fn fit(s: &str, max: usize) -> String {
    if cells(s) <= max {
        return s.to_owned();
    }
    if max == 0 {
        return String::new();
    }
    let mut out = String::new();
    let mut w = 0;
    for c in s.chars() {
        let cw = c.width().unwrap_or(0);
        if w + cw > max - 1 {
            break;
        }
        out.push(c);
        w += cw;
    }
    out.push('…');
    out
}

/// `s` cut from the left to at most `max` cells (`…example.internal`):
/// the end is what identifies a host name.
pub fn fit_left(s: &str, max: usize) -> String {
    if cells(s) <= max {
        return s.to_owned();
    }
    if max == 0 {
        return String::new();
    }
    let mut kept: Vec<char> = Vec::new();
    let mut w = 0;
    for c in s.chars().rev() {
        let cw = c.width().unwrap_or(0);
        if w + cw > max - 1 {
            break;
        }
        kept.push(c);
        w += cw;
    }
    kept.reverse();
    format!("…{}", kept.into_iter().collect::<String>())
}

/// `s` cut in the middle to at most `max` cells (`c58bd…7x.oast.fun`), so
/// both ends of a payload stay readable.
pub fn fit_middle(s: &str, max: usize) -> String {
    if cells(s) <= max {
        return s.to_owned();
    }
    if max < 3 {
        return fit(s, max);
    }
    let room = max - 1;
    let head = room / 2;
    let tail = room - head;
    let left = fit_exact(s.chars(), head);
    let right: String = {
        let mut v: Vec<char> = fit_exact(s.chars().rev(), tail).chars().collect();
        v.reverse();
        v.into_iter().collect()
    };
    format!("{left}…{right}")
}

/// The longest prefix of `chars` within `max` cells.
fn fit_exact(chars: impl Iterator<Item = char>, max: usize) -> String {
    let mut out = String::new();
    let mut w = 0;
    for c in chars {
        let cw = c.width().unwrap_or(0);
        if w + cw > max {
            break;
        }
        out.push(c);
        w += cw;
    }
    out
}

/// `s` padded (or cut) to exactly `w` cells; numbers right-aligned.
pub fn pad(s: &str, w: usize, right: bool) -> String {
    let s = fit(s, w);
    let gap = w.saturating_sub(cells(&s));
    if right {
        format!("{}{s}", " ".repeat(gap))
    } else {
        format!("{s}{}", " ".repeat(gap))
    }
}

/// Seconds since the epoch (0 before it).
fn secs(t: SystemTime) -> u64 {
    t.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// `HH:MM:SS` (UTC).
pub fn clock(t: SystemTime) -> String {
    let day = secs(t) % 86_400;
    format!("{:02}:{:02}:{:02}", day / 3600, day % 3600 / 60, day % 60)
}

/// `MM-DD HH:MM:SS` (UTC).
pub fn date_clock(t: SystemTime) -> String {
    let (_, m, d) = civil(secs(t) / 86_400);
    format!("{m:02}-{d:02} {}", clock(t))
}

/// `Nov 17 10:02`: a month name, the day and the minute, in UTC (U9: the
/// Map card's `Seen`, imports and jobs).
pub fn month_day_minute(t: SystemTime) -> String {
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let (_, m, d) = civil(secs(t) / 86_400);
    let name = MONTHS
        .get(usize::try_from(m).unwrap_or(1).saturating_sub(1))
        .copied()
        .unwrap_or("Jan");
    let c = clock(t);
    format!("{name} {d} {}", c.get(..5).unwrap_or(&c))
}

/// Whether `t` falls on the same UTC day as `now`.
pub fn same_day(t: SystemTime, now: SystemTime) -> bool {
    secs(t) / 86_400 == secs(now) / 86_400
}

/// (year, month, day) of a day number since 1970-01-01 (proleptic
/// Gregorian; H. Hinnant's `civil_from_days`).
fn civil(days: u64) -> (i64, u32, u32) {
    let z = i64::try_from(days).unwrap_or(0) + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    (
        y,
        u32::try_from(m).unwrap_or(1),
        u32::try_from(d).unwrap_or(1),
    )
}

/// The parts of a configured server URL: scheme (lowercase, `https` when
/// none), host, and port if one was written.
fn url_parts(url: &str) -> (String, String, Option<u16>) {
    let url = url.trim();
    let (scheme, rest) = match url.split_once("://") {
        Some((s, r)) => (s.to_ascii_lowercase(), r),
        None => ("https".to_owned(), url),
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let authority = authority.rsplit('@').next().unwrap_or_default();
    let (host, port) = if let Some(v6) = authority.strip_prefix('[') {
        match v6.split_once(']') {
            Some((h, p)) => (
                h.to_owned(),
                p.strip_prefix(':').and_then(|p| p.parse().ok()),
            ),
            None => (v6.to_owned(), None),
        }
    } else {
        match authority.rsplit_once(':') {
            Some((h, p)) if p.bytes().all(|b| b.is_ascii_digit()) && !p.is_empty() => {
                (h.to_owned(), p.parse().ok())
            }
            _ => (authority.to_owned(), None),
        }
    };
    (scheme, host.to_ascii_lowercase(), port)
}

/// Where a configured server URL points: whether it is https, the host
/// (lowercase, not cleaned: it is used, not shown) and the port (the
/// scheme's default when none is written).
pub fn server_endpoint(url: &str) -> (bool, String, u16) {
    let (scheme, host, port) = url_parts(url);
    let https = scheme != "http";
    (https, host, port.unwrap_or(if https { 443 } else { 80 }))
}

/// The server as the header names it: the host, with a non-default port
/// (`oast.fun`, `oracle.internal:8443`). Cleaned.
pub fn server_host(url: &str) -> String {
    let (scheme, host, port) = url_parts(url);
    let default = if scheme == "http" { 80 } else { 443 };
    let host = clean(&host);
    match port {
        Some(p) if p != default => {
            if host.contains(':') {
                format!("[{host}]:{p}")
            } else {
                format!("{host}:{p}")
            }
        }
        _ => host,
    }
}

/// Whether `url` talks plain http to a host that is not this machine
/// (`localhost`, `127.0.0.0/8`, `::1`).
pub fn plain_http_remote(url: &str) -> bool {
    let (scheme, host, _) = url_parts(url);
    if scheme != "http" {
        return false;
    }
    let loopback = host == "localhost"
        || host.ends_with(".localhost")
        || host
            .parse::<std::net::IpAddr>()
            .is_ok_and(|ip| ip.is_loopback());
    !loopback
}

/// Whether the host of `url` is a known public interactsh server.
pub fn is_public(url: &str) -> bool {
    let (_, host, _) = url_parts(url);
    let host = host.trim_end_matches('.');
    PUBLIC_SERVERS
        .iter()
        .any(|d| host == *d || host.ends_with(&format!(".{d}")))
}

/// `…` plus the last `n` characters of `id` (the part that tells
/// interactsh payloads apart). Cleaned.
pub fn tail(id: &str, n: usize) -> String {
    let chars: Vec<char> = id.chars().collect();
    if chars.len() <= n {
        return clean(id);
    }
    let start = chars.len() - n;
    format!("…{}", clean(&chars[start..].iter().collect::<String>()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn at(s: u64) -> SystemTime {
        UNIX_EPOCH + Duration::from_secs(s)
    }

    /// §14 #16: every toast in the spec fits 44 cells with the longest
    /// default labels (`Alt+Shift+C`, `Alt+C`) and the `99+` cap.
    #[test]
    fn every_toast_fits_44_cells() {
        let fill = |t: &str| {
            t.replace("{oast.show}", "Alt+Shift+C")
                .replace("{oast.copy_payload}", "Alt+C")
        };
        let mut all: Vec<String> = [
            COPIED,
            COPIED_URL,
            COPIED_ROW,
            NOT_READY_COPY,
            INSERTED,
            INSERTED_URL,
            READ_ONLY,
            NOT_READY_INSERT,
            NO_EDITOR,
            POLLED_NONE,
            POLL_FAILED,
            INSECURE_HTTP,
            INSECURE_TLS,
            INSECURE_BOTH,
            CUSTOM_INVALID,
            STARTING,
            crate::engine::OAST_OFF,
        ]
        .iter()
        .map(|t| fill(t))
        .collect();
        // Up to four-digit tab numbers.
        all.push(format!("Recast #9999 · {RECAST_CAUTION}"));
        for n in [1, 3, 99, 100, 12_345] {
            all.push(fill(&hits_toast(n)));
            all.push(fill(&away_toast(n)));
        }
        for t in &all {
            assert!(cells(t) <= 44, "{t:?} is {} cells", cells(t));
            assert!(!t.contains('{'), "unfilled: {t}");
        }
        assert_eq!(fill(&hits_toast(1)), "1 Oracle hit · Alt+Shift+C shows it");
        // 44, the cap, under the tool's older, longer name.
        assert_eq!(fill(&hits_toast(500)).chars().count(), 38);
        assert_eq!(
            fill(&away_toast(12)),
            "12 hits while away · Alt+Shift+C shows it"
        );
    }

    #[test]
    fn hostile_characters_become_dots() {
        let nasty = "a\u{1b}[31mb\u{202e}c\u{200b}d\u{301}e\u{2028}f\u{e0041}g\u{9b}h\u{7f}";
        let c = clean(nasty);
        assert_eq!(c, "a·[31mb·c·d·e·f·g·h·");
        assert!(c.chars().all(|ch| !ch.is_control()));
    }

    #[test]
    fn fitting_cuts_where_it_should() {
        assert_eq!(fit("abcdef", 4), "abc…");
        assert_eq!(fit("abc", 3), "abc");
        assert_eq!(fit_left("oracle.example.internal", 12), "…le.internal");
        assert_eq!(fit_middle("abcdefghij", 7), "abc…hij");
        assert_eq!(fit_middle("abc", 7), "abc");
        assert_eq!(pad("7", 3, true), "  7");
        assert_eq!(tail("c58bduhe008dovpvhvugmz6kfa5gdtrb7x", 8), "…5gdtrb7x");
    }

    #[test]
    fn clocks_are_utc() {
        // 2023-11-14 22:13:20 UTC.
        assert_eq!(clock(at(1_700_000_000)), "22:13:20");
        assert_eq!(date_clock(at(1_700_000_000)), "11-14 22:13:20");
        assert_eq!(date_clock(at(0)), "01-01 00:00:00");
        // 2024-02-29 (leap day).
        assert_eq!(date_clock(at(1_709_164_800)), "02-29 00:00:00");
        assert!(same_day(at(1_700_000_000), at(1_700_006_399)));
        assert!(!same_day(at(1_700_000_000), at(1_700_006_400)));
    }

    #[test]
    fn server_names_drop_scheme_and_default_port() {
        assert_eq!(server_host("https://oast.fun"), "oast.fun");
        assert_eq!(server_host("oast.fun/"), "oast.fun");
        assert_eq!(server_host("https://oast.fun:443/x"), "oast.fun");
        assert_eq!(server_host("http://127.0.0.1:8080"), "127.0.0.1:8080");
        assert_eq!(server_host("http://Oracle.Example:80"), "oracle.example");
        assert_eq!(server_host("https://u:p@h.example:8443"), "h.example:8443");
        assert_eq!(server_host("http://[::1]:9000"), "[::1]:9000");
        assert_eq!(server_host("https://a\u{1b}b.example"), "a·b.example");
    }

    #[test]
    fn plain_http_is_flagged_only_off_this_machine() {
        assert!(plain_http_remote("http://oast.example"));
        assert!(plain_http_remote("HTTP://10.0.0.5:8080"));
        assert!(!plain_http_remote("http://localhost:8080"));
        assert!(!plain_http_remote("http://127.0.0.9"));
        assert!(!plain_http_remote("http://[::1]:80"));
        assert!(!plain_http_remote("https://oast.example"));
        assert!(!plain_http_remote("oast.example"));
    }

    #[test]
    fn public_servers_are_recognised() {
        assert!(is_public("https://oast.fun"));
        assert!(is_public("oast.pro"));
        assert!(is_public("https://x.oast.live."));
        assert!(!is_public("https://notoast.fun"));
        assert!(!is_public("https://oracle.example"));
    }
}
